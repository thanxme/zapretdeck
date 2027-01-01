//! Safe DNS-over-HTTPS changes for the native DPI diagnostics page.
//!
//! Only Windows 11 / Server 2022 built-in DoH (`SetInterfaceDnsSettings` with
//! `DNS_INTERFACE_SETTINGS3`) is used; there are no `netsh`/PowerShell calls.
//! Every change is preceded by a resolver preflight probe and an automatic
//! backup saved in the action journal, then verified; on connectivity failure
//! the previous DNS configuration is restored automatically.

use super::action_log::{
    action_now, actions_update, actions_upsert, load_actions, new_action_id, ActionKind,
    ActionRecord, ActionStatus,
};
use super::platform::wide;
use super::{http_get_bytes, now_string};
use std::ffi::CStr;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

// ===================== Resolver presets =====================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DohResolver {
    pub id: String,
    pub name: String,
    pub v4: Vec<String>,
    pub v6: Vec<String>,
    pub doh_template: String,
}

impl DohResolver {
    pub fn all_servers(&self) -> String {
        let mut parts = Vec::new();
        if !self.v4.is_empty() {
            parts.push(self.v4.join(" "));
        }
        if !self.v6.is_empty() {
            parts.push(self.v6.join(" "));
        }
        parts.join(" · ")
    }
}

pub const RESOLVER_AUTO: &str = "auto";
pub const RESOLVER_CUSTOM: &str = "custom";

fn resolver(id: &str, name: &str, v4: &[&str], v6: &[&str], tpl: &str) -> DohResolver {
    DohResolver {
        id: id.to_string(),
        name: name.to_string(),
        v4: v4.iter().map(|s| s.to_string()).collect(),
        v6: v6.iter().map(|s| s.to_string()).collect(),
        doh_template: tpl.to_string(),
    }
}

/// Built-in resolver presets shown in the DoH picker.
pub fn preset_resolvers() -> Vec<DohResolver> {
    vec![
        resolver(
            "cloudflare",
            "Cloudflare",
            &["1.1.1.1", "1.0.0.1"],
            &["2606:4700:4700::1111", "2606:4700:4700::1001"],
            "https://cloudflare-dns.com/dns-query",
        ),
        resolver(
            "google",
            "Google",
            &["8.8.8.8", "8.8.4.4"],
            &["2001:4860:4860::8888", "2001:4860:4860::8844"],
            "https://dns.google/dns-query",
        ),
        resolver(
            "quad9",
            "Quad9",
            &["9.9.9.9", "149.112.112.112"],
            &["2620:fe::fe", "2620:fe::9"],
            "https://dns.quad9.net/dns-query",
        ),
        resolver(
            "adguard",
            "AdGuard DNS",
            &["94.140.14.14", "94.140.15.15"],
            &["2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff"],
            "https://dns.adguard-dns.com/dns-query",
        ),
    ]
}

pub fn preset_resolver(id: &str) -> Option<DohResolver> {
    preset_resolvers().into_iter().find(|r| r.id == id)
}

fn split_servers(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .collect()
}

fn parse_ip_list(s: &str, ipv6: bool) -> Vec<String> {
    split_servers(s)
        .into_iter()
        .filter(|p| match p.parse::<IpAddr>() {
            Ok(IpAddr::V4(_)) => !ipv6,
            Ok(IpAddr::V6(_)) => ipv6,
            Err(_) => false,
        })
        .collect()
}

/// Parses a custom resolver from UI fields. Returns `None` when there is no
/// usable server or the DoH URL is not HTTPS.
pub fn custom_resolver(v4: &str, v6: &str, doh_url: &str) -> Option<DohResolver> {
    let v4v = parse_ip_list(v4, false);
    let v6v = parse_ip_list(v6, true);
    let template = doh_url.trim();
    if (v4v.is_empty() && v6v.is_empty()) || !template.starts_with("https://") {
        return None;
    }
    if template.contains(char::is_whitespace) {
        return None;
    }
    Some(DohResolver {
        id: RESOLVER_CUSTOM.to_string(),
        name: "Custom".to_string(),
        v4: v4v,
        v6: v6v,
        doh_template: template.to_string(),
    })
}

/// Current state of one resolver preflight probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResolverProbe {
    pub udp_ok: bool,
    pub doh_ok: bool,
}

/// Tests that the resolver answers over UDP/53 and that its DoH endpoint
/// returns a valid answer for a test query. Network I/O: call from a worker.
pub fn probe_resolver(res: &DohResolver) -> ResolverProbe {
    let first_ip = res.v4.first().or_else(|| res.v6.first());
    let udp_ok = first_ip.map(|ip| udp_dns_probe(ip)).unwrap_or(false);
    let doh_ok = doh_dns_probe(&res.doh_template);
    ResolverProbe { udp_ok, doh_ok }
}

// ===================== DNS wire helpers =====================

const DNS_TEST_ID: u16 = 0x4d2a;
const DNS_TEST_NAME: &str = "example.com";

fn build_dns_query(id: u16, name: &str) -> Vec<u8> {
    let mut q = Vec::with_capacity(64);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&0x0100u16.to_be_bytes()); // standard query, recursion desired
    q.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT
    q.extend_from_slice(&[0u8; 6]); // AN/NS/AR counts
    for label in name.split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            continue;
        }
        q.push(bytes.len() as u8);
        q.extend_from_slice(bytes);
    }
    q.push(0);
    q.extend_from_slice(&1u16.to_be_bytes()); // QTYPE A
    q.extend_from_slice(&1u16.to_be_bytes()); // QCLASS IN
    q
}

fn parse_dns_reply_ok(buf: &[u8], id: u16) -> bool {
    if buf.len() < 12 {
        return false;
    }
    let rid = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    let ancount = u16::from_be_bytes([buf[6], buf[7]]);
    let qr = flags & 0x8000 != 0;
    let rcode = flags & 0x000f;
    rid == id && qr && rcode == 0 && ancount > 0
}

fn b64url(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    let mut i = 0;
    while i + 2 < data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | data[i + 2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
    }
    out
}

fn doh_url(template: &str, query_b64: &str) -> String {
    if template.contains("{?dns}") {
        template.replace("{?dns}", &format!("?dns={query_b64}"))
    } else if template.contains('?') {
        format!("{template}&dns={query_b64}")
    } else {
        format!("{template}?dns={query_b64}")
    }
}

fn udp_dns_probe(server: &str) -> bool {
    let is_v6 = server.contains(':');
    let bind = if is_v6 { "[::]:0" } else { "0.0.0.0:0" };
    let Ok(sock) = UdpSocket::bind(bind) else {
        return false;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(2500)));
    let _ = sock.set_write_timeout(Some(Duration::from_millis(2500)));
    let addr = if is_v6 {
        format!("[{server}]:53")
    } else {
        format!("{server}:53")
    };
    let query = build_dns_query(DNS_TEST_ID, DNS_TEST_NAME);
    if sock.send_to(&query, &addr).ok() != Some(query.len()) {
        return false;
    }
    let mut buf = [0u8; 512];
    match sock.recv_from(&mut buf) {
        Ok((n, _)) => parse_dns_reply_ok(&buf[..n], DNS_TEST_ID),
        Err(_) => false,
    }
}

fn doh_dns_probe(template: &str) -> bool {
    let template = template.trim();
    if !template.starts_with("https://") {
        return false;
    }
    let query = build_dns_query(DNS_TEST_ID, DNS_TEST_NAME);
    let url = doh_url(template, &b64url(&query));
    match http_get_bytes(
        &url,
        &[("accept", "application/dns-message")],
        Some("ZapretDeck"),
        4,
        4096,
    ) {
        Ok(bytes) => parse_dns_reply_ok(&bytes, DNS_TEST_ID),
        Err(_) => false,
    }
}

// ===================== Windows version =====================

#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform_id: u32,
    csd_version: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

/// Built-in DoH in the Windows DNS client exists in Windows 11 (22000+) and
/// Windows Server 2022 (20348+). Windows 10 release builds do not have it.
pub fn doh_supported() -> bool {
    let mut v: OsVersionInfoW = unsafe { std::mem::zeroed() };
    v.size = std::mem::size_of::<OsVersionInfoW>() as u32;
    let rc = unsafe { RtlGetVersion(&mut v) };
    rc == 0 && v.build >= 20348
}

// ===================== Adapters (IP Helper) =====================

#[repr(C)]
struct SocketAddress {
    sockaddr: *const std::ffi::c_void,
    sockaddr_len: i32,
}

#[repr(C)]
struct IpAdapterGatewayAddress {
    length: u32,
    next: *const IpAdapterGatewayAddress,
    address: SocketAddress,
}

#[repr(C)]
struct IpAdapterAddresses {
    length: u32,
    if_index: u32,
    next: *const IpAdapterAddresses,
    adapter_name: *const u8,
    first_unicast: *const std::ffi::c_void,
    first_anycast: *const std::ffi::c_void,
    first_multicast: *const std::ffi::c_void,
    first_dns_server: *const std::ffi::c_void,
    dns_suffix: *const u16,
    description: *const u16,
    friendly_name: *const u16,
    physical_address: [u8; 8],
    physical_address_length: u32,
    flags: u32,
    mtu: u32,
    if_type: u32,
    oper_status: u32,
    ipv6_if_index: u32,
    zone_indices: [u32; 16],
    first_prefix: *const std::ffi::c_void,
    transmit_link_speed: u64,
    receive_link_speed: u64,
    first_wins_server: *const std::ffi::c_void,
    first_gateway: *const IpAdapterGatewayAddress,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetAdaptersAddresses(
        family: u32,
        flags: u32,
        reserved: *mut std::ffi::c_void,
        addresses: *mut u8,
        size: *mut u32,
    ) -> u32;
    fn GetBestInterface(dest: u32, if_index: *mut u32) -> u32;
}

const AF_UNSPEC: u32 = 0;
const AF_INET: u16 = 2;
const AF_INET6: u16 = 23;
const GAA_FLAG_SKIP_ANYCAST: u32 = 0x0002;
const GAA_FLAG_SKIP_MULTICAST: u32 = 0x0004;
const GAA_FLAG_SKIP_DNS_SERVER: u32 = 0x0008;
const GAA_FLAG_INCLUDE_GATEWAYS: u32 = 0x0080;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const IF_OPER_STATUS_UP: u32 = 1;

unsafe fn read_wide_ptr(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

struct RawAdapter {
    if_index: u32,
    guid: String,
    name: String,
    description: String,
    if_type: u32,
    is_up: bool,
    has_gateway: bool,
}

fn read_adapters() -> Vec<RawAdapter> {
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64>;
    let mut rc;
    let mut attempts = 0;
    loop {
        buf = vec![0u64; (size as usize + 7) / 8];
        rc = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC,
                GAA_FLAG_SKIP_ANYCAST
                    | GAA_FLAG_SKIP_MULTICAST
                    | GAA_FLAG_SKIP_DNS_SERVER
                    | GAA_FLAG_INCLUDE_GATEWAYS,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            )
        };
        attempts += 1;
        if rc != ERROR_BUFFER_OVERFLOW || attempts >= 4 {
            break;
        }
    }
    if rc != 0 && rc != ERROR_BUFFER_OVERFLOW {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        let mut cur = buf.as_ptr() as *const IpAdapterAddresses;
        let mut guard = 0;
        while !cur.is_null() && guard < 128 {
            guard += 1;
            let a = &*cur;
            cur = a.next;
            let guid = if a.adapter_name.is_null() {
                String::new()
            } else {
                CStr::from_ptr(a.adapter_name as *const i8)
                    .to_string_lossy()
                    .to_string()
            };
            let guid = if guid.starts_with('{') {
                guid
            } else if guid.is_empty() {
                guid
            } else {
                format!("{{{guid}}}")
            };
            let mut has_gateway = false;
            if !a.first_gateway.is_null() {
                let g = &*a.first_gateway;
                if !g.address.sockaddr.is_null() {
                    let fam = *(g.address.sockaddr as *const u16);
                    has_gateway = fam == AF_INET || fam == AF_INET6;
                }
            }
            out.push(RawAdapter {
                if_index: a.if_index,
                guid,
                name: read_wide_ptr(a.friendly_name),
                description: read_wide_ptr(a.description),
                if_type: a.if_type,
                is_up: a.oper_status == IF_OPER_STATUS_UP,
                has_gateway,
            });
        }
    }
    out
}

fn best_interface() -> Option<u32> {
    let mut idx = 0u32;
    let rc = unsafe { GetBestInterface(0x0808_0808, &mut idx) };
    if rc == 0 {
        Some(idx)
    } else {
        None
    }
}

/// The physical Ethernet/Wi-Fi adapter currently carrying the default route.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveAdapter {
    pub guid: String,
    pub name: String,
    pub description: String,
    pub is_wifi: bool,
}

fn active_adapter_from(raw: &[RawAdapter]) -> Option<ActiveAdapter> {
    let usable = |a: &&RawAdapter| {
        a.is_up
            && a.has_gateway
            && super::netinfo::adapter_kind(a.if_type).is_some()
            && !super::netinfo::is_virtual_adapter(&a.description, &a.name, a.if_type)
            && !a.guid.is_empty()
    };
    let best = best_interface();
    let picked = best
        .and_then(|idx| raw.iter().find(|a| a.if_index == idx && usable(&a)))
        .or_else(|| raw.iter().find(usable))?;
    Some(ActiveAdapter {
        guid: picked.guid.clone(),
        name: picked.name.clone(),
        description: picked.description.clone(),
        is_wifi: picked.if_type == 71,
    })
}

pub fn active_adapter() -> Option<ActiveAdapter> {
    active_adapter_from(&read_adapters())
}

/// VPN / tunnel adapters that are up right now. VPNs install their own DNS and
/// split-DNS rules, so automatic DNS changes are not offered while one is up.
pub fn has_active_vpn() -> bool {
    const MARKERS: &[&str] = &[
        "warp",
        "wireguard",
        "wintun",
        "tap-windows",
        "openvpn",
        "tailscale",
        "zerotier",
        "anyconnect",
        "globalprotect",
        "fortinet",
        "fortissl",
        "pulse secure",
        "softether",
        "sing-box",
        "clash",
        "mihomo",
        "amnezia",
        "nordvpn",
        "hiddify",
        "flclash",
        "outline",
        " vpn",
        "(vpn",
        "vpn ",
    ];
    let skip = |hay: &str| {
        ["teredo", "isatap", "6to4", "iphttps", "pseudo", "loopback"]
            .iter()
            .any(|m| hay.contains(m))
    };
    read_adapters().iter().any(|a| {
        if !a.is_up || a.if_type == 24 {
            return false;
        }
        let hay = format!("{} {}", a.description, a.name).to_lowercase();
        if skip(&hay) {
            return false;
        }
        if a.if_type == 131 {
            return true;
        }
        MARKERS.iter().any(|m| hay.contains(m))
    })
}

#[link(name = "netapi32")]
extern "system" {
    fn NetGetJoinInformation(
        server: *const u16,
        name: *mut *mut u16,
        buf_type: *mut u32,
    ) -> u32;
    fn NetApiBufferFree(buffer: *mut std::ffi::c_void) -> u32;
}

/// True when the computer is joined to an Active Directory domain.
pub fn is_domain_joined() -> bool {
    let mut name: *mut u16 = std::ptr::null_mut();
    let mut status: u32 = 0;
    let rc = unsafe { NetGetJoinInformation(std::ptr::null(), &mut name, &mut status) };
    if rc == 0 && !name.is_null() {
        unsafe {
            NetApiBufferFree(name as *mut std::ffi::c_void);
        }
    }
    // NETSETUP_JOIN_STATUS: NetSetupDomainName = 3
    rc == 0 && status == 3
}

// ===================== Registry helpers =====================

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        key: *mut std::ffi::c_void,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn RegQueryValueExW(
        key: *mut std::ffi::c_void,
        value_name: *const u16,
        reserved: *mut u32,
        typ: *mut u32,
        data: *mut u8,
        cb_data: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: *mut std::ffi::c_void) -> i32;
}

const HKEY_LOCAL_MACHINE: *mut std::ffi::c_void = 0x8000_0002usize as *mut std::ffi::c_void;
const KEY_READ: u32 = 0x20019;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;

fn read_reg_sz(subkey: &str, value: &str) -> Option<String> {
    unsafe {
        let sub = wide(subkey);
        let mut hkey: *mut std::ffi::c_void = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0
            || hkey.is_null()
        {
            return None;
        }
        let val = wide(value);
        let mut typ = 0u32;
        let mut size = 0u32;
        let mut rc = RegQueryValueExW(
            hkey,
            val.as_ptr(),
            std::ptr::null_mut(),
            &mut typ,
            std::ptr::null_mut(),
            &mut size,
        );
        if rc != 0 || size == 0 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2 + 1];
        let mut size2 = (buf.len() * 2) as u32;
        rc = RegQueryValueExW(
            hkey,
            val.as_ptr(),
            std::ptr::null_mut(),
            &mut typ,
            buf.as_mut_ptr() as *mut u8,
            &mut size2,
        );
        RegCloseKey(hkey);
        if rc != 0 || (typ != REG_SZ && typ != REG_EXPAND_SZ) {
            return None;
        }
        let len = (size2 as usize / 2).min(buf.len());
        let mut end = 0usize;
        while end < len && buf[end] != 0 {
            end += 1;
        }
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn interface_key(ipv6: bool, guid: &str) -> String {
    let svc = if ipv6 { "Tcpip6" } else { "Tcpip" };
    format!("SYSTEM\\CurrentControlSet\\Services\\{svc}\\Parameters\\Interfaces\\{guid}")
}

/// Static DNS list from the registry, or `None` when the family uses DHCP.
fn static_dns_value(guid: &str, ipv6: bool) -> Option<String> {
    let key = interface_key(ipv6, guid);
    read_reg_sz(&key, "NameServer")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DnsEnvSnapshot {
    pub adapter: Option<ActiveAdapter>,
    pub domain_joined: bool,
    pub vpn_active: bool,
    pub static_dns: bool,
    pub doh_supported: bool,
}

/// Reads the local DNS environment needed to decide whether automatic DoH is
/// safe. No network access.
pub fn dns_environment() -> DnsEnvSnapshot {
    let adapter = active_adapter();
    let static_dns = adapter
        .as_ref()
        .map(|a| {
            static_dns_value(&a.guid, false).is_some() || static_dns_value(&a.guid, true).is_some()
        })
        .unwrap_or(false);
    DnsEnvSnapshot {
        adapter,
        domain_joined: is_domain_joined(),
        vpn_active: has_active_vpn(),
        static_dns,
        doh_supported: doh_supported(),
    }
}

// ===================== WinAPI: DNS settings =====================

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

fn parse_guid(s: &str) -> Option<Guid> {
    let t = s.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let data1 = u32::from_str_radix(parts[0], 16).ok()?;
    let data2 = u16::from_str_radix(parts[1], 16).ok()?;
    let data3 = u16::from_str_radix(parts[2], 16).ok()?;
    let p3 = parts[3].as_bytes();
    let p4 = parts[4].as_bytes();
    if p3.len() != 4 || p4.len() != 12 {
        return None;
    }
    let mut data4 = [0u8; 8];
    for i in 0..2 {
        data4[i] = u8::from_str_radix(std::str::from_utf8(&p3[i * 2..i * 2 + 2]).ok()?, 16).ok()?;
    }
    for i in 0..6 {
        data4[2 + i] =
            u8::from_str_radix(std::str::from_utf8(&p4[i * 2..i * 2 + 2]).ok()?, 16).ok()?;
    }
    Some(Guid {
        data1,
        data2,
        data3,
        data4,
    })
}

#[repr(C)]
struct DnsInterfaceSettings {
    version: u32,
    flags: u64,
    domain: *const u16,
    name_server: *const u16,
    search_list: *const u16,
    registration_enabled: u32,
    register_adapter_name: u32,
    enable_llmnr: u32,
    query_adapter_name: u32,
    profile_name_server: *const u16,
}

#[repr(C)]
struct DnsDohServerSettings {
    template: *const u16,
    flags: u64,
}

#[repr(C)]
struct DnsServerProperty {
    version: u32,
    server_index: u32,
    typ: u32,
    property: *const std::ffi::c_void,
}

#[repr(C)]
struct DnsInterfaceSettings3 {
    version: u32,
    flags: u64,
    domain: *const u16,
    name_server: *const u16,
    search_list: *const u16,
    registration_enabled: u32,
    register_adapter_name: u32,
    enable_llmnr: u32,
    query_adapter_name: u32,
    profile_name_server: *const u16,
    disable_unconstrained_queries: u32,
    supplemental_search_list: *const u16,
    c_server_properties: u32,
    server_properties: *const DnsServerProperty,
    c_profile_server_properties: u32,
    profile_server_properties: *const DnsServerProperty,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn SetInterfaceDnsSettings(
        interface: Guid,
        settings: *const std::ffi::c_void,
    ) -> u32;
}

const DNS_INTERFACE_VERSION1: u32 = 1;
const DNS_INTERFACE_VERSION3: u32 = 3;
const DNS_SETTING_IPV6: u64 = 0x0001;
const DNS_SETTING_NAMESERVER: u64 = 0x0002;
const DNS_SETTING_DOH: u64 = 0x1000;
const DNS_SERVER_PROPERTY_VERSION1: u32 = 1;
const DNS_SERVER_PROPERTY_DOH: u32 = 1;
const DNS_DOH_ENABLE: u64 = 0x0002;
const DNS_DOH_FALLBACK_TO_UDP: u64 = 0x0004;

fn set_dns_with_doh(
    guid: &str,
    ipv6: bool,
    servers: &[String],
    template: &str,
) -> Result<(), u32> {
    if servers.is_empty() {
        return Ok(());
    }
    let g = parse_guid(guid).ok_or(87u32)?; // ERROR_INVALID_PARAMETER
    let ns = wide(servers.join(" "));
    let tpl = wide(template);
    let doh: Vec<DnsDohServerSettings> = servers
        .iter()
        .map(|_| DnsDohServerSettings {
            template: tpl.as_ptr(),
            flags: DNS_DOH_ENABLE | DNS_DOH_FALLBACK_TO_UDP,
        })
        .collect();
    let props: Vec<DnsServerProperty> = doh
        .iter()
        .enumerate()
        .map(|(i, d)| DnsServerProperty {
            version: DNS_SERVER_PROPERTY_VERSION1,
            server_index: i as u32,
            typ: DNS_SERVER_PROPERTY_DOH,
            property: d as *const DnsDohServerSettings as *const std::ffi::c_void,
        })
        .collect();
    let mut s: DnsInterfaceSettings3 = unsafe { std::mem::zeroed() };
    s.version = DNS_INTERFACE_VERSION3;
    s.flags = DNS_SETTING_NAMESERVER
        | DNS_SETTING_DOH
        | if ipv6 { DNS_SETTING_IPV6 } else { 0 };
    s.name_server = ns.as_ptr();
    s.c_server_properties = props.len() as u32;
    s.server_properties = props.as_ptr();
    let rc = unsafe {
        SetInterfaceDnsSettings(g, &s as *const DnsInterfaceSettings3 as *const std::ffi::c_void)
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

fn set_dns_plain(guid: &str, ipv6: bool, servers: &[String]) -> Result<(), u32> {
    if servers.is_empty() {
        return Ok(());
    }
    let g = parse_guid(guid).ok_or(87u32)?;
    let ns = wide(servers.join(" "));
    let mut s: DnsInterfaceSettings3 = unsafe { std::mem::zeroed() };
    s.version = DNS_INTERFACE_VERSION3;
    s.flags = DNS_SETTING_NAMESERVER | if ipv6 { DNS_SETTING_IPV6 } else { 0 };
    s.name_server = ns.as_ptr();
    let rc = unsafe {
        SetInterfaceDnsSettings(g, &s as *const DnsInterfaceSettings3 as *const std::ffi::c_void)
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

/// Clears static DNS (and DoH policy) on one address family, returning it to
/// DHCP. Tries the documented V3 call first and falls back to V1 forms; the
/// registry value is checked afterwards so a silent no-op is treated as error.
fn reset_dns_family_dhcp(guid: &str, ipv6: bool) -> Result<(), String> {
    let g = parse_guid(guid).ok_or_else(|| "invalid adapter GUID".to_string())?;
    // Nothing static on this family: already using DHCP and no DoH policy.
    if static_dns_value(guid, ipv6).is_none() {
        return Ok(());
    }
    let empty = wide("");
    let fam = if ipv6 { DNS_SETTING_IPV6 } else { 0 };

    let mut s3: DnsInterfaceSettings3 = unsafe { std::mem::zeroed() };
    s3.version = DNS_INTERFACE_VERSION3;
    s3.flags = DNS_SETTING_NAMESERVER | DNS_SETTING_DOH | fam;
    s3.name_server = empty.as_ptr();
    let rc3 = unsafe {
        SetInterfaceDnsSettings(g, &s3 as *const DnsInterfaceSettings3 as *const std::ffi::c_void)
    };
    let mut last_rc = rc3;

    let cleared = || static_dns_value(guid, ipv6).is_none();
    if rc3 == 0 {
        std::thread::sleep(Duration::from_millis(120));
        if cleared() {
            return Ok(());
        }
    }

    let mut s1: DnsInterfaceSettings = unsafe { std::mem::zeroed() };
    s1.version = DNS_INTERFACE_VERSION1;
    s1.flags = DNS_SETTING_NAMESERVER | fam;
    s1.name_server = std::ptr::null();
    let rc1 = unsafe {
        SetInterfaceDnsSettings(g, &s1 as *const DnsInterfaceSettings as *const std::ffi::c_void)
    };
    if rc1 == 0 {
        std::thread::sleep(Duration::from_millis(120));
        if cleared() {
            return Ok(());
        }
    }
    if rc1 != 0 {
        last_rc = rc1;
    }

    let mut s1e: DnsInterfaceSettings = unsafe { std::mem::zeroed() };
    s1e.version = DNS_INTERFACE_VERSION1;
    s1e.flags = DNS_SETTING_NAMESERVER | fam;
    s1e.name_server = empty.as_ptr();
    let rce = unsafe {
        SetInterfaceDnsSettings(g, &s1e as *const DnsInterfaceSettings as *const std::ffi::c_void)
    };
    if rce == 0 {
        std::thread::sleep(Duration::from_millis(120));
        if cleared() {
            return Ok(());
        }
    }
    if rce != 0 {
        last_rc = rce;
    }
    Err(format!("reset_dns_failed(code {last_rc})"))
}

// ===================== Backup / apply / restore =====================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsBackup {
    pub guid: String,
    pub adapter_name: String,
    pub was_static_v4: bool,
    pub orig_v4: String,
    pub was_static_v6: bool,
    pub orig_v6: String,
}

#[cfg(test)]
impl DnsBackup {
    /// Human-readable "before" list; empty when DNS was assigned by DHCP.
    pub fn before_text(&self) -> String {
        let mut parts = Vec::new();
        if self.was_static_v4 && !self.orig_v4.is_empty() {
            parts.push(self.orig_v4.clone());
        }
        if self.was_static_v6 && !self.orig_v6.is_empty() {
            parts.push(self.orig_v6.clone());
        }
        parts.join(" · ")
    }
}

pub fn read_dns_backup(adapter: &ActiveAdapter) -> DnsBackup {
    let v4 = static_dns_value(&adapter.guid, false);
    let v6 = static_dns_value(&adapter.guid, true);
    DnsBackup {
        guid: adapter.guid.clone(),
        adapter_name: adapter.name.clone(),
        was_static_v4: v4.is_some(),
        orig_v4: v4.unwrap_or_default(),
        was_static_v6: v6.is_some(),
        orig_v6: v6.unwrap_or_default(),
    }
}

fn restore_backup(backup: &DnsBackup) -> Result<(), String> {
    let mut errors = Vec::new();
    if backup.was_static_v4 {
        if let Err(rc) = set_dns_plain(&backup.guid, false, &split_servers(&backup.orig_v4)) {
            errors.push(format!("ipv4:{rc}"));
        }
    } else if let Err(e) = reset_dns_family_dhcp(&backup.guid, false) {
        errors.push(e);
    }
    if backup.was_static_v6 {
        if let Err(rc) = set_dns_plain(&backup.guid, true, &split_servers(&backup.orig_v6)) {
            errors.push(format!("ipv6:{rc}"));
        }
    } else if let Err(e) = reset_dns_family_dhcp(&backup.guid, true) {
        errors.push(e);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn connectivity_ok(resolver: &DohResolver) -> bool {
    // The OS resolver must work for ordinary names after the change.
    let mut resolved = 0;
    for host in ["www.msftconnecttest.com", "www.msftncsi.com", "example.com"] {
        let ok = (host, 443u16)
            .to_socket_addrs()
            .map(|mut it| it.next().is_some())
            .unwrap_or(false);
        if ok {
            resolved += 1;
        }
    }
    if resolved == 0 {
        return false;
    }
    // And the chosen DoH endpoint must still be reachable.
    let ip = match resolver.v4.first().or_else(|| resolver.v6.first()) {
        Some(ip) => ip,
        None => return false,
    };
    let addr: Option<SocketAddr> = if ip.contains(':') {
        format!("[{ip}]:443").parse().ok()
    } else {
        format!("{ip}:443").parse().ok()
    };
    match addr {
        Some(addr) => TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok(),
        None => false,
    }
}

/// Result of applying a DoH change in a worker thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsApplyOutcome {
    Applied { record_id: String },
    AutoReverted { record_id: String, error: String },
    Failed { error: String },
}

/// Applies DoH on `adapter` with `resolver`. Blocking (preflight, apply,
/// delayed connectivity check): call from a worker thread. All failures after
/// touching Windows settings roll the previous configuration back.
pub fn apply_doh_change(
    adapter: &ActiveAdapter,
    resolver: &DohResolver,
    verdict_before: &str,
) -> DnsApplyOutcome {
    if resolver.v4.is_empty() && resolver.v6.is_empty() {
        return DnsApplyOutcome::Failed {
            error: "no_servers".into(),
        };
    }
    if !doh_dns_probe(&resolver.doh_template) {
        return DnsApplyOutcome::Failed {
            error: "doh_unavailable".into(),
        };
    }
    let backup = read_dns_backup(adapter);
    let id = new_action_id("dns");
    let record = ActionRecord {
        id: id.clone(),
        kind: ActionKind::DnsDoh,
        status: ActionStatus::Pending,
        created_at: action_now(),
        reverted_at: String::new(),
        adapter_name: adapter.name.clone(),
        adapter_guid: adapter.guid.clone(),
        was_static_v4: backup.was_static_v4,
        orig_v4: backup.orig_v4.clone(),
        was_static_v6: backup.was_static_v6,
        orig_v6: backup.orig_v6.clone(),
        resolver_id: resolver.id.clone(),
        resolver_name: resolver.name.clone(),
        new_v4: resolver.v4.join(" "),
        new_v6: resolver.v6.join(" "),
        doh_template: resolver.doh_template.clone(),
        verdict_before: verdict_before.to_string(),
        verdict_after: String::new(),
        last_error: String::new(),
    };
    // The backup must be persisted before Windows is touched.
    if let Err(e) = actions_upsert(&record) {
        return DnsApplyOutcome::Failed {
            error: format!("journal:{e}"),
        };
    }
    if let Err(rc) = set_dns_with_doh(&adapter.guid, false, &resolver.v4, &resolver.doh_template) {
        let _ = actions_update(&id, |r| {
            r.status = ActionStatus::Failed;
            r.reverted_at = now_string();
            r.last_error = format!("apply_ipv4_code_{rc}");
        });
        return DnsApplyOutcome::Failed {
            error: format!("apply_ipv4_code_{rc}"),
        };
    }
    if !resolver.v6.is_empty() {
        // IPv6 is best-effort: adapters without IPv6 connectivity may reject it,
        // while IPv4 DoH still works.
        let _ = set_dns_with_doh(&adapter.guid, true, &resolver.v6, &resolver.doh_template);
    }
    // First short check, then a delayed one; any failure rolls everything back.
    std::thread::sleep(Duration::from_millis(1200));
    let mut failure: Option<&'static str> = None;
    if !connectivity_ok(resolver) {
        failure = Some("connectivity_check_failed");
    } else {
        std::thread::sleep(Duration::from_millis(4500));
        if !connectivity_ok(resolver) {
            failure = Some("connectivity_check_failed");
        }
    }
    if let Some(err) = failure {
        let restore_err = restore_backup(&backup).err();
        let _ = actions_update(&id, |r| {
            r.status = ActionStatus::AutoReverted;
            r.reverted_at = now_string();
            r.last_error = restore_err
                .clone()
                .map(|e| format!("{err}; restore:{e}"))
                .unwrap_or_else(|| err.to_string());
        });
        return DnsApplyOutcome::AutoReverted {
            record_id: id,
            error: err.to_string(),
        };
    }
    let _ = actions_update(&id, |r| {
        r.status = ActionStatus::Applied;
        r.last_error.clear();
    });
    DnsApplyOutcome::Applied { record_id: id }
}

/// Restores the DNS configuration saved in an action record and marks it
/// reverted. Idempotent for already reverted records.
pub fn revert_action_record(id: &str) -> Result<(), String> {
    let records = load_actions();
    let Some(rec) = records.iter().find(|r| r.id == id) else {
        return Err("record_not_found".into());
    };
    if rec.kind != ActionKind::DnsDoh || !rec.is_active() {
        return Ok(());
    }
    let backup = DnsBackup {
        guid: rec.adapter_guid.clone(),
        adapter_name: rec.adapter_name.clone(),
        was_static_v4: rec.was_static_v4,
        orig_v4: rec.orig_v4.clone(),
        was_static_v6: rec.was_static_v6,
        orig_v6: rec.orig_v6.clone(),
    };
    match restore_backup(&backup) {
        Ok(()) => {
            actions_update(id, |r| {
                r.status = ActionStatus::Reverted;
                r.reverted_at = now_string();
                r.last_error.clear();
            })?;
            Ok(())
        }
        Err(e) => {
            let _ = actions_update(id, |r| {
                r.last_error = format!("restore:{e}");
            });
            Err(e)
        }
    }
}

/// Emergency fallback: resets the active adapter to automatic DNS (DHCP) even
/// if the original static server list is lost, and closes active records for
/// that adapter in the journal. Returns the adapter display name.
pub fn emergency_reset_dhcp() -> Result<String, String> {
    let adapter = active_adapter().ok_or_else(|| "no_active_adapter".to_string())?;
    reset_dns_family_dhcp(&adapter.guid, false)?;
    let _ = reset_dns_family_dhcp(&adapter.guid, true);
    let records = load_actions();
    for rec in records {
        if rec.kind == ActionKind::DnsDoh
            && rec.is_active()
            && rec.adapter_guid.eq_ignore_ascii_case(&adapter.guid)
        {
            let _ = actions_update(&rec.id, |r| {
                r.status = ActionStatus::Reverted;
                r.reverted_at = now_string();
                r.last_error = "reset_to_dhcp".into();
            });
        }
    }
    Ok(adapter.name)
}

// ===================== Opening Windows settings =====================

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> *mut std::ffi::c_void;
}

fn shell_open(uri: &str) -> bool {
    let op = wide("open");
    let file = wide(uri);
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    (r as isize) > 32
}

/// Opens the Windows DNS settings for the adapter type (Wi-Fi or Ethernet).
pub fn open_dns_settings(adapter: Option<&ActiveAdapter>) {
    let primary = match adapter {
        Some(a) if a.is_wifi => "ms-settings:network-wifi",
        Some(_) => "ms-settings:network-ethernet",
        None => "ms-settings:network-status",
    };
    if !shell_open(primary) {
        let _ = shell_open("ms-settings:network-status");
    }
}

/// Opens the general Network & Internet settings page.
pub fn open_network_settings() {
    let _ = shell_open("ms-settings:network-status");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_unique_ids_and_valid_endpoints() {
        let list = preset_resolvers();
        assert_eq!(list.len(), 4);
        let mut ids = std::collections::HashSet::new();
        for r in &list {
            assert!(ids.insert(r.id.clone()));
            assert!(!r.v4.is_empty());
            assert!(!r.v6.is_empty());
            assert!(r.v4.iter().all(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()));
            assert!(r.v6.iter().all(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok()));
            assert!(r.doh_template.starts_with("https://"));
            assert!(preset_resolver(&r.id).is_some());
        }
        assert!(preset_resolver("missing").is_none());
    }

    #[test]
    fn b64url_matches_rfc4648_vectors() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(b"foob"), "Zm9vYg");
        assert_eq!(b64url(b"fooba"), "Zm9vYmE");
        assert_eq!(b64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn dns_query_and_reply_validation() {
        let q = build_dns_query(0x1234, "example.com");
        assert_eq!(&q[0..2], &[0x12, 0x34]);
        assert_eq!(&q[4..6], &[0x00, 0x01]);
        assert_eq!(&q[12..13], &[7]);
        assert!(q.windows(12).any(|w| w == b"\x07example\x03com"));
        let mut reply = vec![0u8; 12];
        reply[0..2].copy_from_slice(&0x1234u16.to_be_bytes());
        reply[2..4].copy_from_slice(&0x8180u16.to_be_bytes());
        reply[6..8].copy_from_slice(&1u16.to_be_bytes());
        assert!(parse_dns_reply_ok(&reply, 0x1234));
        assert!(!parse_dns_reply_ok(&reply, 0x1235));
        assert!(!parse_dns_reply_ok(&reply[..8], 0x1234));
        let mut no_answers = reply.clone();
        no_answers[6..8].copy_from_slice(&0u16.to_be_bytes());
        assert!(!parse_dns_reply_ok(&no_answers, 0x1234));
        let mut nxdomain = reply.clone();
        nxdomain[3] = 0x83;
        assert!(!parse_dns_reply_ok(&nxdomain, 0x1234));
        let mut not_reply = reply;
        not_reply[2] = 0x01;
        assert!(!parse_dns_reply_ok(&not_reply, 0x1234));
    }

    #[test]
    fn doh_url_builder_supports_all_template_forms() {
        assert_eq!(
            doh_url("https://dns.example/dns-query", "QUJD"),
            "https://dns.example/dns-query?dns=QUJD"
        );
        assert_eq!(
            doh_url("https://dns.example/dns-query?x=1", "QUJD"),
            "https://dns.example/dns-query?x=1&dns=QUJD"
        );
        assert_eq!(
            doh_url("https://dns.example/dns-query{?dns}", "QUJD"),
            "https://dns.example/dns-query?dns=QUJD"
        );
    }

    #[test]
    fn custom_resolver_filters_by_family_and_requires_https() {
        let r = custom_resolver(
            "1.1.1.1, 8.8.8.8 bad 2001:4860:4860::8888",
            "2606:4700:4700::1111 not-an-ip 9.9.9.9",
            "https://dns.example/dns-query",
        )
        .expect("custom resolver");
        assert_eq!(r.id, RESOLVER_CUSTOM);
        assert_eq!(r.v4, vec!["1.1.1.1".to_string(), "8.8.8.8".to_string()]);
        assert_eq!(r.v6, vec!["2606:4700:4700::1111".to_string()]);
        assert!(custom_resolver("", "", "https://dns.example/dns-query").is_none());
        assert!(custom_resolver("1.1.1.1", "", "http://dns.example/dns-query").is_none());
        assert!(custom_resolver("1.1.1.1", "", "https://dns.example/dns query").is_none());
        assert!(custom_resolver("::1", "", "https://dns.example/dns-query").is_none());
    }

    #[test]
    fn guid_parsing_accepts_braced_and_plain_forms() {
        let a = parse_guid("{11111111-2222-3333-4444-555555555555}").expect("guid");
        assert_eq!(a.data1, 0x1111_1111);
        assert_eq!(a.data2, 0x2222);
        assert_eq!(a.data3, 0x3333);
        assert_eq!(a.data4, [0x44, 0x44, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55]);
        assert!(parse_guid("11111111-2222-3333-4444-555555555555").is_some());
        assert!(parse_guid("not-a-guid").is_none());
        assert!(parse_guid("{11111111-2222-3333-4444-55555555555z}").is_none());
    }

    #[test]
    fn dns_backup_before_text_prefers_static_values() {
        let dhcp = DnsBackup {
            guid: "g".into(),
            adapter_name: "Ethernet".into(),
            was_static_v4: false,
            orig_v4: String::new(),
            was_static_v6: false,
            orig_v6: String::new(),
        };
        assert_eq!(dhcp.before_text(), "");
        let mixed = DnsBackup {
            was_static_v4: true,
            orig_v4: "77.88.8.8 8.8.8.8".into(),
            was_static_v6: true,
            orig_v6: "2606:4700::1111".into(),
            ..dhcp
        };
        assert_eq!(mixed.before_text(), "77.88.8.8 8.8.8.8 · 2606:4700::1111");
    }

    #[test]
    fn split_servers_handles_commas_spaces_and_semicolons() {
        assert_eq!(
            split_servers("1.1.1.1, 1.0.0.1;8.8.8.8  9.9.9.9"),
            vec![
                "1.1.1.1".to_string(),
                "1.0.0.1".to_string(),
                "8.8.8.8".to_string(),
                "9.9.9.9".to_string()
            ]
        );
    }
}
