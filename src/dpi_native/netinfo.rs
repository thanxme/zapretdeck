//! Network/system information (test 0): public IP, Team Cymru info, Windows
//! adapters/DNS/DoH settings via WinAPI and registry, bypass-tool detection.
//! Mirrors `cli/netinfo.py` + `utils/system_check.py` of dpi-detector 4.2.4.
use super::config;
use super::dns;
use super::model::{IpInfo, NativeConfig, NetInfo, SystemDns};
use super::net::{self, ProxyCfg};
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Hkey = *mut c_void;
const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as usize as Hkey;
const KEY_READ: u32 = 0x20019;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_NO_MORE_ITEMS: i32 = 259;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(hkey: Hkey, subkey: *const u16, options: u32, sam: u32, result: *mut Hkey) -> i32;
    fn RegEnumKeyExW(
        hkey: Hkey, index: u32, name: *mut u16, name_len: *mut u32, reserved: *mut u32,
        class: *mut u16, class_len: *mut u32, last_write: *mut c_void,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: Hkey, name: *const u16, reserved: *mut u32, typ: *mut u32, data: *mut u8, size: *mut u32,
    ) -> i32;
    fn RegCloseKey(hkey: Hkey) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_open(path: &str) -> Option<Hkey> {
    let mut key: Hkey = std::ptr::null_mut();
    let p = wide(path);
    let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, p.as_ptr(), 0, KEY_READ, &mut key) };
    if rc == 0 && !key.is_null() { Some(key) } else { None }
}

fn reg_close(key: Hkey) {
    unsafe { RegCloseKey(key); }
}

fn reg_subkeys(key: Hkey) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(key, index, buf.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
        };
        if rc == ERROR_NO_MORE_ITEMS || rc != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    out
}

fn reg_query_raw(key: Hkey, name: &str) -> Option<(u32, Vec<u8>)> {
    let nw = wide(name);
    let mut typ = 0u32;
    let mut size = 0u32;
    let rc = unsafe { RegQueryValueExW(key, nw.as_ptr(), std::ptr::null_mut(), &mut typ, std::ptr::null_mut(), &mut size) };
    if rc != 0 && rc != ERROR_MORE_DATA {
        return None;
    }
    let mut buf = vec![0u8; size as usize + 2];
    let mut sz = buf.len() as u32;
    let rc = unsafe { RegQueryValueExW(key, nw.as_ptr(), std::ptr::null_mut(), &mut typ, buf.as_mut_ptr(), &mut sz) };
    if rc != 0 {
        return None;
    }
    buf.truncate(sz as usize);
    Some((typ, buf))
}

fn utf16_strings(buf: &[u8]) -> Vec<String> {
    if buf.len() < 2 {
        return Vec::new();
    }
    let units: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for u in units {
        if u == 0 {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(char::from_u32(u as u32).unwrap_or('\u{fffd}'));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn reg_strings(key: Hkey, name: &str) -> Vec<String> {
    match reg_query_raw(key, name) {
        Some((typ, buf)) if typ == 1 || typ == 2 || typ == 7 => utf16_strings(&buf),
        _ => Vec::new(),
    }
}

fn reg_dword(key: Hkey, name: &str) -> Option<u32> {
    match reg_query_raw(key, name) {
        Some((4, buf)) if buf.len() >= 4 => Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
        _ => None,
    }
}

fn reg_open_path(base: &str, sub: &str) -> Option<Hkey> {
    reg_open(&format!("{base}\\{sub}"))
}

// ===================== Windows version =====================

#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform_id: u32,
    csd: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

pub fn windows_build() -> u32 {
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0, minor: 0, build: 0, platform_id: 0, csd: [0; 128],
    };
    let rc = unsafe { RtlGetVersion(&mut info) };
    if rc == 0 { info.build } else { 0 }
}

fn windows_version_name(build: u32) -> &'static str {
    if build >= 22000 { "Windows 11" }
    else if build >= 20348 { "Windows Server 2022" }
    else if build >= 10240 { "Windows 10" }
    else if build >= 9600 { "Windows 8.1" }
    else if build >= 9200 { "Windows 8" }
    else { "Windows 7" }
}

// ===================== adapters / DNS / DoH =====================

const NET_CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";
const TCPIP_BASE: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const TCPIP6_BASE: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces";
const DNSCACHE_BASE: &str = r"SYSTEM\CurrentControlSet\Services\Dnscache\InterfaceSpecificParameters";

fn live_adapter_guids() -> Vec<String> {
    let Some(key) = reg_open(NET_CLASS) else {
        return Vec::new();
    };
    let out: Vec<String> = reg_subkeys(key).into_iter().map(|s| s.to_lowercase()).collect();
    reg_close(key);
    out
}

fn adapter_names() -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Some(key) = reg_open(NET_CLASS) else {
        return map;
    };
    for guid in reg_subkeys(key) {
        if let Some(ck) = reg_open_path(NET_CLASS, &format!("{guid}\\Connection")) {
            if let Some(name) = reg_strings(ck, "Name").into_iter().next() {
                map.insert(guid.to_lowercase(), name);
            }
            reg_close(ck);
        }
    }
    reg_close(key);
    map
}

fn windows_doh() -> Vec<String> {
    if windows_build() < 20348 {
        return Vec::new();
    }
    if let Some(pk) = reg_open(r"SOFTWARE\Policies\Microsoft\Windows NT\DNSClient") {
        let prohibit = reg_dword(pk, "DoHPolicy") == Some(1);
        reg_close(pk);
        if prohibit {
            return Vec::new();
        }
    }
    let mut out = Vec::new();
    let Some(key) = reg_open(DNSCACHE_BASE) else {
        return out;
    };
    for guid in reg_subkeys(key) {
        for folder in ["Doh", "Doh6"] {
            let path = format!("{DNSCACHE_BASE}\\{guid}\\DohInterfaceSettings\\{folder}");
            let Some(dk) = reg_open(&path) else {
                continue;
            };
            for ip in reg_subkeys(dk) {
                if let Some(ik) = reg_open_path(&path, &ip) {
                    if let Some(flags) = reg_dword(ik, "DohFlags") {
                        if flags & 0x0003 != 0 && !out.contains(&ip) {
                            out.push(ip);
                        }
                    }
                    reg_close(ik);
                }
            }
            reg_close(dk);
        }
    }
    reg_close(key);
    out
}

fn read_dns_entries(guid: &str) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for base in [TCPIP_BASE, TCPIP6_BASE] {
        let Some(k) = reg_open(&format!("{base}\\{guid}")) else {
            continue;
        };
        for (val, src) in [
            ("NameServer", "static"),
            ("DhcpNameServer", "dhcp"),
            ("Dhcpv6DNSServers", "dhcp"),
            ("ProfileNameServer", "dhcp"),
        ] {
            let Some((typ, buf)) = reg_query_raw(k, val) else {
                continue;
            };
            let mut cand: Vec<String> = Vec::new();
            if typ == 3 {
                // REG_BINARY: IPv6 addresses in 16-byte chunks.
                for chunk in buf.chunks_exact(16) {
                    let mut b = [0u8; 16];
                    b.copy_from_slice(chunk);
                    cand.push(Ipv6Addr::from(b).to_string());
                }
            } else {
                for item in utf16_strings(&buf) {
                    for s in item.split(|c: char| c == ',' || c.is_whitespace()) {
                        let s = s.trim();
                        if !s.is_empty() {
                            cand.push(s.to_string());
                        }
                    }
                }
            }
            for s in cand {
                if !s.is_empty() && !entries.iter().any(|(e, _)| *e == s) {
                    entries.push((s, src.to_string()));
                }
            }
        }
        reg_close(k);
    }
    entries
}

fn adapter_for_route(gw: &str, iface_ip: &str, live: &[String]) -> String {
    let Some(key) = reg_open(TCPIP_BASE) else {
        return String::new();
    };
    let subs: Vec<String> = reg_subkeys(key).into_iter().map(|s| s.to_lowercase()).collect();
    for sub in subs {
        if !live.iter().any(|g| g == &sub) {
            continue;
        }
        let Some(k) = reg_open_path(TCPIP_BASE, &sub) else {
            continue;
        };
        if !gw.is_empty() {
            for val in ["DhcpDefaultGateway", "DefaultGateway"] {
                for entry in reg_strings(k, val) {
                    if entry.split(',').next().unwrap_or("").trim() == gw {
                        reg_close(k);
                        reg_close(key);
                        return sub;
                    }
                }
            }
        }
        if !iface_ip.is_empty() {
            for val in ["DhcpIPAddress", "IPAddress"] {
                for entry in reg_strings(k, val) {
                    if entry.split(',').next().unwrap_or("").trim() == iface_ip {
                        reg_close(k);
                        reg_close(key);
                        return sub;
                    }
                }
            }
        }
        reg_close(k);
    }
    reg_close(key);
    String::new()
}

// ===================== IP Helper =====================

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MibIpForwardRow {
    dest: u32,
    mask: u32,
    policy: u32,
    next_hop: u32,
    if_index: u32,
    ftype: u32,
    proto: u32,
    age: u32,
    next_hop_as: u32,
    metric1: u32,
    metric2: u32,
    metric3: u32,
    metric4: u32,
    metric5: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MibIpAddrRow {
    addr: u32,
    if_index: u32,
    mask: u32,
    bcast: u32,
    reasm: u32,
    unused1: u16,
    wtype: u16,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetIpForwardTable(table: *mut u8, size: *mut u32, order: i32) -> u32;
    fn GetIpAddrTable(table: *mut u8, size: *mut u32, order: i32) -> u32;
    fn ConvertInterfaceIndexToLuid(if_index: u32, luid: *mut u64) -> u32;
    fn ConvertInterfaceLuidToGuid(luid: *const u64, guid: *mut [u8; 16]) -> u32;
}

fn ipv4_from_net_u32(v: u32) -> Ipv4Addr {
    Ipv4Addr::from(u32::from_be(v))
}

fn format_guid_bytes(b: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        d1, d2, d3, b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

struct RouteInfo {
    gateway: String,
    iface_ip: String,
    guid: String,
}

fn default_route() -> Option<RouteInfo> {
    unsafe {
        let mut size = 0u32;
        let rc = GetIpForwardTable(std::ptr::null_mut(), &mut size, 0);
        if rc != 122 || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if GetIpForwardTable(buf.as_mut_ptr(), &mut size, 0) != 0 {
            return None;
        }
        let n = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let mut best: Option<MibIpForwardRow> = None;
        for i in 0..n {
            let off = 4 + i * std::mem::size_of::<MibIpForwardRow>();
            if off + std::mem::size_of::<MibIpForwardRow>() > buf.len() {
                break;
            }
            let row = std::ptr::read_unaligned(buf.as_ptr().add(off) as *const MibIpForwardRow);
            if row.dest == 0 && row.mask == 0 {
                if best.map_or(true, |b| row.metric1 < b.metric1) {
                    best = Some(row);
                }
            }
        }
        let row = best?;
        let gw = if row.next_hop == 0 { String::new() } else { ipv4_from_net_u32(row.next_hop).to_string() };
        // Interface address by ifIndex.
        let mut iface_ip = String::new();
        let mut asize = 0u32;
        if GetIpAddrTable(std::ptr::null_mut(), &mut asize, 0) == 122 && asize > 0 {
            let mut abuf = vec![0u8; asize as usize];
            if GetIpAddrTable(abuf.as_mut_ptr(), &mut asize, 0) == 0 && abuf.len() >= 4 {
                let an = u32::from_le_bytes([abuf[0], abuf[1], abuf[2], abuf[3]]) as usize;
                for i in 0..an {
                    let off = 4 + i * std::mem::size_of::<MibIpAddrRow>();
                    if off + std::mem::size_of::<MibIpAddrRow>() > abuf.len() {
                        break;
                    }
                    let r = std::ptr::read_unaligned(abuf.as_ptr().add(off) as *const MibIpAddrRow);
                    if r.if_index == row.if_index {
                        iface_ip = ipv4_from_net_u32(r.addr).to_string();
                        break;
                    }
                }
            }
        }
        let mut luid = 0u64;
        let mut guid = String::new();
        if ConvertInterfaceIndexToLuid(row.if_index, &mut luid) == 0 {
            let mut g = [0u8; 16];
            if ConvertInterfaceLuidToGuid(&luid, &mut g) == 0 {
                guid = format_guid_bytes(&g);
            }
        }
        Some(RouteInfo { gateway: gw, iface_ip, guid })
    }
}

pub fn get_system_dns() -> SystemDns {
    let build = windows_build();
    let mut res = SystemDns::default();
    if build > 0 {
        res.os = Some(format!("{} ({build})", windows_version_name(build)));
    }
    res.doh = windows_doh();
    let live = live_adapter_guids();
    if live.is_empty() {
        return res;
    }
    let route = default_route();
    let gw = route.as_ref().map(|r| r.gateway.clone()).unwrap_or_default();
    let iface_ip = route.as_ref().map(|r| r.iface_ip.clone()).unwrap_or_default();
    let names = adapter_names();
    let mut active_guid = adapter_for_route(&gw, &iface_ip, &live);
    if active_guid.is_empty() {
        if let Some(r) = &route {
            let g = r.guid.to_lowercase();
            if live.iter().any(|l| l == &g) {
                active_guid = g;
            }
        }
    }
    if !active_guid.is_empty() {
        let active = read_dns_entries(&active_guid);
        if !active.is_empty() {
            res.active_name = names.get(&active_guid).cloned();
            res.active_ip = if iface_ip.is_empty() { None } else { Some(iface_ip) };
            let shown: std::collections::HashSet<String> = active.iter().map(|(ip, _)| ip.clone()).collect();
            let mut others: Vec<String> = live.iter().filter(|g| **g != active_guid).cloned().collect();
            others.sort();
            for g in others {
                for (ip, _src) in read_dns_entries(&g) {
                    if !shown.contains(&ip) {
                        let name = names.get(&g).cloned().unwrap_or_else(|| format!("{{{}}}", &g[..g.len().min(8)]));
                        res.other_static.push((ip, name));
                    }
                }
            }
            res.active = active;
            return res;
        }
    }
    res.fallback = true;
    let mut all = live.clone();
    all.sort();
    for g in all {
        for (ip, src) in read_dns_entries(&g) {
            if !res.active.iter().any(|(e, _)| *e == ip) {
                res.active.push((ip, src));
            }
        }
    }
    res
}

// ===================== public IP / Cymru / upstream =====================

fn valid_public_ip(text: &str, want_v6: bool) -> Option<String> {
    let cand = text.trim();
    let ip: IpAddr = cand.parse().ok()?;
    if ip.is_ipv6() != want_v6 {
        return None;
    }
    match ip {
        IpAddr::V4(v) => {
            if v.is_private() || v.is_loopback() || v.is_link_local() { None } else { Some(ip.to_string()) }
        }
        IpAddr::V6(v) => {
            if v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xFE00) == 0xFC00 { None } else { Some(ip.to_string()) }
        }
    }
}

/// Returns `(ip, ttlb_ms)` for IPv4 and IPv6. Each lookup tries all URLs in
/// parallel and returns the first valid public address of the expected family.
pub fn fetch_public_ips(proxy: Option<&ProxyCfg>, ipv6: bool) -> (Option<(String, u32)>, Option<(String, u32)>) {
    let lookup = |urls: Vec<String>, want_v6: bool| -> Option<(String, u32)> {
        let (tx, rx) = mpsc::channel::<Option<String>>();
        let t0 = Instant::now();
        let proxy_owned = proxy.cloned();
        for url in urls {
            let tx = tx.clone();
            let proxy_owned = proxy_owned.clone();
            std::thread::spawn(move || {
                let res = net::https_get_text(&url, Duration::from_millis(3500), proxy_owned.as_ref(), want_v6, false).ok();
                let ip = res.as_deref().and_then(|t| valid_public_ip(t, want_v6));
                let _ = tx.send(ip);
            });
        }
        drop(tx);
        // Wait for the first valid answer; all workers have 3.5 s timeout.
        let _ = ipv6;
        while let Ok(msg) = rx.recv() {
            if let Some(ip) = msg {
                return Some((ip, t0.elapsed().as_millis() as u32));
            }
        }
        None
    };
    let v4 = lookup(config::ip4_lookup_urls(), false);
    let v6 = lookup(config::ip6_lookup_urls(), true);
    (v4, v6)
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_date_like(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit) && b[8..].iter().all(u8::is_ascii_digit)
}

fn cymru_txt(qname: &str, proxy: Option<&ProxyCfg>, ipv6: bool) -> Option<String> {
    let (query, _tx) = dns::build_query(qname, 16);
    for url in config::cymru_doh_servers() {
        if let Ok(resp) = net::doh_post(&url, &query, Duration::from_secs(5), proxy, ipv6, false) {
            if resp.status == 200 {
                if let Some(t) = dns::parse_txt_response(&resp.body) {
                    return Some(t);
                }
            }
        }
    }
    None
}

pub fn fetch_ip_info(ip: &str, proxy: Option<&ProxyCfg>, ipv6: bool) -> IpInfo {
    let mut info = IpInfo::default();
    let Ok(ip_obj) = ip.parse::<IpAddr>() else {
        return info;
    };
    let qname = match ip_obj {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}.origin.asn.cymru.com", o[3], o[2], o[1], o[0])
        }
        IpAddr::V6(v6) => {
            let mut hex = String::new();
            for seg in v6.segments() {
                hex.push_str(&format!("{seg:04x}"));
            }
            let rev: Vec<String> = hex.chars().rev().map(|c| c.to_string()).collect();
            format!("{}.origin6.asn.cymru.com", rev.join("."))
        }
    };
    let Some(txt) = cymru_txt(&qname, proxy, ipv6) else {
        return info;
    };
    let fields: Vec<String> = txt.trim_matches('"').split('|').map(|s| s.trim().to_string()).collect();
    if let Some(first) = fields.first() {
        if let Some(asn) = first.split_whitespace().next() {
            info.asn = Some(asn.to_string());
        }
    }
    for f in fields.iter().skip(1) {
        if f.contains('/') && info.subnet.is_none() {
            info.subnet = Some(f.clone());
        } else if f.len() == 2 && f.chars().all(|c| c.is_ascii_uppercase()) && info.cc.is_none() {
            info.cc = Some(f.clone());
        }
    }
    if let Some(last) = fields.last() {
        let org = collapse_ws(last);
        if !org.is_empty() {
            info.org = Some(org);
        }
    }
    if let Some(asn) = info.asn.clone() {
        if let Some(txt2) = cymru_txt(&format!("AS{asn}.asn.cymru.com"), proxy, ipv6) {
            let f2: Vec<String> = txt2.trim_matches('"').split('|').map(|s| s.trim().to_string()).collect();
            let name = if f2.len() >= 3 { f2.last().cloned().unwrap_or_default() } else { f2.first().cloned().unwrap_or_default() };
            let name = collapse_ws(&name);
            if !name.is_empty() && !is_date_like(&name) {
                info.org = Some(name);
            }
        }
    }
    if info.org.as_deref().map(is_date_like).unwrap_or(false) {
        info.org = None;
    }
    info
}

fn is_tun_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("tun") || n.contains("xray") || n.contains("sing-box") || n.contains("singbox")
        || n.contains("wireguard") || n.contains("warp") || n.contains("tailscale")
        || n.contains("zerotier") || n.contains("mullvad")
}

// ===================== bypass tools =====================

pub const BYPASS_TOOLS: &[(&str, &[&str])] = &[
    ("zapret", &["nfqws", "tpws", "zapret", "dvtws", "dbproxy", "winws"]),
    ("GoodbyeDPI", &["goodbyedpi", "goodbye-dpi", "windivert"]),
    ("ByeDPI", &["byedpi"]),
    ("SpoofDPI", &["spoofdpi"]),
    ("DPI-Blocker", &["dpi-blocker", "dpiblocker"]),
    ("Green Tunnel", &["greentunnel", "green-tunnel"]),
    ("PowerTunnel", &["powertunnel"]),
    ("Hysteria2", &["hysteria"]),
    ("TROJAN", &["trojan", "trojan-go"]),
    ("NaiveProxy", &["naive"]),
    ("Wstunnel", &["wstunnel"]),
    ("UDP2RAW", &["udp2raw"]),
    ("dnscrypt-proxy", &["dnscrypt-proxy"]),
    ("xray", &["xray"]),
    ("FlClashX", &["flclashx", "flclashcore"]),
    ("AmneziaWG", &["amneziawg"]),
    ("Clash", &["mihomo", "clash-meta", "clash-verge", "clash_verge", "verge-mihomo"]),
    ("sing-box", &["sing-box"]),
    ("Hiddify", &["hiddify"]),
    ("Tailscale", &["tailscale"]),
    ("ZeroTier", &["zerotier"]),
    ("Mullvad", &["mullvad"]),
    ("WARP", &["warp-svc", "cloudflarewarp"]),
    ("NordVPN", &["nordvpn"]),
];

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
}

fn running_process_names() -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(0x2, 0);
        if snap.is_null() || snap == (-1isize as *mut c_void) {
            return names;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let end = entry.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(entry.sz_exe_file.len());
                let mut name = String::from_utf16_lossy(&entry.sz_exe_file[..end]).to_lowercase();
                if let Some(stripped) = name.strip_suffix(".exe") {
                    name = stripped.to_string();
                }
                if !name.is_empty() {
                    names.push(name);
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        crate::core::CloseHandle(snap as crate::core::Handle);
    }
    names
}

pub fn detect_bypass_tools() -> Vec<String> {
    let names = running_process_names();
    let mut found = Vec::new();
    for (tool, patterns) in BYPASS_TOOLS {
        if patterns.iter().any(|p| names.iter().any(|n| n == p)) {
            found.push(tool.to_string());
        }
    }
    found
}

// ===================== test 0 orchestration =====================

pub fn run_net_info(cfg: &NativeConfig, _cancel: &std::sync::atomic::AtomicBool) -> NetInfo {
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let mut system = get_system_dns();
    let mut bypass = detect_bypass_tools();
    let (v4_res, v6_res) = fetch_public_ips(proxy.as_ref(), cfg.ipv6);
    let mut info = NetInfo::default();
    if v4_res.is_none() && v6_res.is_none() {
        info.no_public_ip = true;
        let mut v4 = IpInfo::default();
        v4.timed_out = true;
        let mut v6 = IpInfo::default();
        v6.timed_out = true;
        info.v4 = Some(v4);
        info.v6 = Some(v6);
    } else {
        // Cymru info for found IPs in parallel.
        let v4_full = v4_res.as_ref().map(|(ip, ttlb)| {
            let mut ii = fetch_ip_info(ip, proxy.as_ref(), cfg.ipv6);
            ii.ip = Some(ip.clone());
            ii.ttlb_ms = Some(*ttlb);
            ii
        });
        let v6_full = v6_res.as_ref().map(|(ip, ttlb)| {
            let mut ii = fetch_ip_info(ip, proxy.as_ref(), cfg.ipv6);
            ii.ip = Some(ip.clone());
            ii.ttlb_ms = Some(*ttlb);
            ii
        });
        if let Some(v) = &v4_full {
            if let Some(ip) = &v.ip {
                info.ipv4 = Some(ip.clone());
            }
        }
        if let Some(v) = &v6_full {
            if let Some(ip) = &v.ip {
                info.ipv6 = Some(ip.clone());
            }
        }
        info.v4 = v4_full;
        info.v6 = v6_full;
    }

    // Upstream resolver: query local/relay system DNS or the gateway.
    let mut candidates: Vec<String> = Vec::new();
    for (ip, _) in &system.active {
        if dns::is_local_or_relay_ip(ip) && !candidates.contains(ip) {
            candidates.push(ip.clone());
        }
    }
    if let Some(route) = default_route() {
        if dns::is_local_or_relay_ip(&route.gateway) && !candidates.contains(&route.gateway) {
            candidates.push(route.gateway.clone());
        }
    }
    for cand in candidates {
        if let Some(up) = dns::probe_resolver_ip(&cand, Duration::from_secs(2), None) {
            let up_info = fetch_ip_info(&up, proxy.as_ref(), cfg.ipv6);
            let org = up_info.org.unwrap_or_default();
            let a_name = system.active_name.clone().unwrap_or_default();
            let label = if is_tun_name(&a_name) { "Upstream VPN" } else { "Резолвер роутера" };
            system.upstream = Some(if org.is_empty() { up } else { format!("{up} ({org})") });
            system.upstream_label = Some(label.to_string());
            break;
        }
    }

    // AmneziaWG is shown only when WARP/Amnezia adapter names are present.
    let names_l = {
        let mut s = system.active_name.clone().unwrap_or_default().to_lowercase();
        for (_, n) in &system.other_static {
            s.push(' ');
            s.push_str(&n.to_lowercase());
        }
        s
    };
    bypass.retain(|t| t != "AmneziaWG" || names_l.contains("warp") || names_l.contains("amnezia"));

    info.dns = system.active.iter().map(|(ip, _)| ip.clone()).collect();
    info.bypass = bypass;
    info.system = system;
    info
}
