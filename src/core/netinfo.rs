//! Network identification for per-network strategy memory (2.3).
//!
//! Detects the network the machine is currently using:
//! - Wi-Fi: SSID via the native WLAN API (`wlanapi.dll`, no `netsh`);
//! - Ethernet / USB tethering: adapter friendly name + default gateway IP/MAC;
//! - VPN, tunnel and virtual adapters are ignored; if the default route goes
//!   through a VPN, the best physical adapter with a default gateway is used.
//!
//! Nothing is sent over the network: the network id is a local SHA-256 prefix
//! of the network key, and all data stays in `%APPDATA%\ZapretDeck`.

use super::*;

pub const NET_KIND_WIFI: &str = "wifi";
pub const NET_KIND_ETHERNET: &str = "ethernet";

/// The network the machine is currently using (or was using at `updated_at`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetIdentity {
    /// Short local identifier: first 16 hex chars of SHA-256(kind + key).
    pub id: String,
    /// Display name: Wi-Fi SSID or adapter friendly name.
    pub name: String,
    /// `"wifi"` or `"ethernet"`.
    pub kind: String,
    /// Extra UI hint for the current network (for example "шлюз 192.168.1.1").
    pub detail: String,
}

/// Local network id. Wi-Fi is keyed by SSID, Ethernet by adapter name,
/// gateway IP and gateway MAC, so the same router keeps the same id while a
/// different network on the same adapter gets its own entry.
pub fn network_id(kind: &str, key: &str) -> String {
    let digest = sha256_hex(format!("{kind}\u{1f}{key}").as_bytes());
    digest.chars().take(16).collect()
}

/// Adapter description/friendly-name markers of virtual, VPN and tunnel
/// adapters that must never be treated as the user's physical network.
const VIRTUAL_MARKERS: &[&str] = &[
    "virtual",
    "vmware",
    "virtualbox",
    "hyper-v",
    "vethernet",
    "tap-windows",
    "tap adapter",
    "wintun",
    "wireguard",
    "openvpn",
    "tailscale",
    "zerotier",
    "anyconnect",
    "fortinet",
    "fortissl",
    "juniper",
    "pulse secure",
    "globalprotect",
    "softether",
    "clash",
    "sing-box",
    "cloudflare warp",
    "loopback",
    "bluetooth",
    "teredo",
    "isatap",
    "6to4",
    "npcap",
    "wan miniport",
    "ras async",
    "kernel debug",
    " vpn",
    "(vpn",
    "vpn ",
];

/// Minimal information about one adapter, separated from WinAPI for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub friendly: String,
    pub description: String,
    pub kind: String,
    pub if_index: u32,
    pub is_up: bool,
    pub has_gateway: bool,
    pub gateway: String,
    pub virtual_adapter: bool,
}

/// Maps `IfType` from `GetAdaptersAddresses` to a network kind.
/// 6 = Ethernet CSMA/CD, 71 = IEEE 802.11 (Wi-Fi). Everything else is not a
/// candidate for network identification.
pub fn adapter_kind(if_type: u32) -> Option<&'static str> {
    match if_type {
        6 => Some(NET_KIND_ETHERNET),
        71 => Some(NET_KIND_WIFI),
        _ => None,
    }
}

/// Whether an adapter is virtual/VPN/tunnel and must be skipped.
pub fn is_virtual_adapter(description: &str, friendly: &str, if_type: u32) -> bool {
    // Loopback (24), PPP (23), tunnel (131) and unknown/other types are never
    // physical network candidates.
    if matches!(if_type, 23 | 24 | 131) || adapter_kind(if_type).is_none() {
        return true;
    }
    let hay = format!("{} {}", description, friendly).to_lowercase();
    VIRTUAL_MARKERS.iter().any(|marker| hay.contains(marker))
}

fn usable_adapter(a: &AdapterInfo) -> bool {
    !a.virtual_adapter
        && a.is_up
        && a.has_gateway
        && (a.kind == NET_KIND_WIFI || a.kind == NET_KIND_ETHERNET)
}

/// Picks the adapter that represents the current network. `best_if_index` is
/// the interface of the default route (`GetBestInterface`): when it is a
/// physical adapter with a gateway it wins; when the default route goes
/// through a VPN or another virtual adapter, the first physical adapter with
/// a default gateway is used. Adapters without a gateway (isolated LANs) are
/// not treated as the current network.
pub fn pick_effective_adapter<'a>(
    adapters: &'a [AdapterInfo],
    best_if_index: Option<u32>,
) -> Option<&'a AdapterInfo> {
    if let Some(idx) = best_if_index {
        if let Some(a) = adapters
            .iter()
            .find(|a| a.if_index == idx && usable_adapter(a))
        {
            return Some(a);
        }
    }
    adapters.iter().find(|a| usable_adapter(a))
}

/// Builds the identity from an adapter and (for Wi-Fi) its SSID.
pub fn derive_identity(
    adapter: &AdapterInfo,
    ssid: Option<&str>,
    gateway_mac: &str,
) -> NetIdentity {
    if adapter.kind == NET_KIND_WIFI {
        if let Some(ssid) = ssid.filter(|s| !s.is_empty()) {
            return NetIdentity {
                id: network_id(NET_KIND_WIFI, ssid),
                name: ssid.to_string(),
                kind: NET_KIND_WIFI.to_string(),
                detail: adapter.friendly.clone(),
            };
        }
    }
    let key = format!(
        "{}|{}|{}",
        adapter.friendly, adapter.gateway, gateway_mac
    );
    NetIdentity {
        id: network_id(&adapter.kind, &key),
        name: adapter.friendly.clone(),
        kind: adapter.kind.clone(),
        detail: if adapter.gateway.is_empty() {
            String::new()
        } else {
            format!("шлюз {}", adapter.gateway)
        },
    }
}

// ===================== WinAPI: IP Helper =====================

#[repr(C)]
struct SockAddrIn {
    family: u16,
    port: u16,
    addr: [u8; 4],
    zero: [u8; 8],
}

#[repr(C)]
struct SocketAddress {
    sockaddr: *const core::ffi::c_void,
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
    if_index: u32,
    next: *const IpAdapterAddresses,
    adapter_name: *const u8,
    first_unicast: *const core::ffi::c_void,
    first_anycast: *const core::ffi::c_void,
    first_multicast: *const core::ffi::c_void,
    first_dns_server: *const core::ffi::c_void,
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
    first_prefix: *const core::ffi::c_void,
    transmit_link_speed: u64,
    receive_link_speed: u64,
    first_wins_server: *const core::ffi::c_void,
    first_gateway: *const IpAdapterGatewayAddress,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetAdaptersAddresses(
        family: u32,
        flags: u32,
        reserved: *mut core::ffi::c_void,
        addresses: *mut u8,
        size: *mut u32,
    ) -> u32;
    fn GetBestInterface(dest: u32, if_index: *mut u32) -> u32;
    fn SendARP(dest_ip: u32, src_ip: u32, mac: *mut u8, mac_len: *mut u32) -> u32;
}

const AF_INET: u32 = 2;
const GAA_FLAG_SKIP_ANYCAST: u32 = 0x0002;
const GAA_FLAG_SKIP_MULTICAST: u32 = 0x0004;
const GAA_FLAG_SKIP_DNS_SERVER: u32 = 0x0008;
const GAA_FLAG_INCLUDE_GATEWAYS: u32 = 0x0080;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const IF_OPER_STATUS_UP: u32 = 1;
/// 8.8.8.8 as the network-order u32 used by `GetBestInterface`/`inet_addr`.
const DEST_ANY: u32 = 0x0808_0808;

unsafe fn read_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

/// Raw adapter snapshot used by `current_network` (includes the gateway IP as
/// a network-order u32 for `SendARP`).
struct RawAdapter {
    info: AdapterInfo,
    gateway_raw: Option<u32>,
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
                AF_INET,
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
            let description = read_wide(a.description);
            let friendly = read_wide(a.friendly_name);
            let Some(kind) = adapter_kind(a.if_type) else {
                continue;
            };
            let mut gateway = String::new();
            let mut gateway_raw = None;
            let mut gw = a.first_gateway;
            let mut gw_guard = 0;
            while !gw.is_null() && gw_guard < 16 {
                gw_guard += 1;
                let g = &*gw;
                gw = g.next;
                let sa = g.address.sockaddr as *const SockAddrIn;
                if !sa.is_null() && (*sa).family == AF_INET as u16 {
                    let o = (*sa).addr;
                    gateway = format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3]);
                    gateway_raw = Some(u32::from_ne_bytes(o));
                    break;
                }
            }
            let virtual_adapter = is_virtual_adapter(&description, &friendly, a.if_type);
            out.push(RawAdapter {
                info: AdapterInfo {
                    friendly,
                    description,
                    kind: kind.to_string(),
                    if_index: a.if_index,
                    is_up: a.oper_status == IF_OPER_STATUS_UP,
                    has_gateway: !gateway.is_empty(),
                    gateway,
                    virtual_adapter,
                },
                gateway_raw,
            });
        }
    }
    out
}

fn best_interface() -> Option<u32> {
    let mut idx = 0u32;
    let rc = unsafe { GetBestInterface(DEST_ANY, &mut idx) };
    if rc == 0 {
        Some(idx)
    } else {
        None
    }
}

fn gateway_mac(gateway_raw: Option<u32>) -> String {
    let Some(ip) = gateway_raw else {
        return String::new();
    };
    let mut mac = [0u8; 8];
    let mut len: u32 = 6;
    let rc = unsafe { SendARP(ip, 0, mac.as_mut_ptr(), &mut len) };
    if rc != 0 || len == 0 || len > 8 {
        return String::new();
    }
    let mut parts = Vec::new();
    for b in mac.iter().take(len as usize) {
        parts.push(format!("{b:02x}"));
    }
    parts.join("-")
}

// ===================== WinAPI: WLAN (SSID) =====================

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[link(name = "wlanapi")]
extern "system" {
    fn WlanOpenHandle(
        client_version: u32,
        reserved: *mut core::ffi::c_void,
        negotiated_version: *mut u32,
        handle: *mut *mut core::ffi::c_void,
    ) -> u32;
    fn WlanCloseHandle(handle: *mut core::ffi::c_void, reserved: *mut core::ffi::c_void) -> u32;
    fn WlanEnumInterfaces(
        handle: *mut core::ffi::c_void,
        reserved: *mut core::ffi::c_void,
        list: *mut *mut core::ffi::c_void,
    ) -> u32;
    fn WlanQueryInterface(
        handle: *mut core::ffi::c_void,
        interface_guid: *const WlanGuid,
        opcode: u32,
        reserved: *mut core::ffi::c_void,
        data_size: *mut u32,
        data: *mut *mut core::ffi::c_void,
        opcode_value_type: *mut u32,
    ) -> u32;
    fn WlanFreeMemory(memory: *mut core::ffi::c_void);
}

/// `wlan_intf_opcode_current_connection` from wlanapi.h.
const WLAN_OPCODE_CURRENT_CONNECTION: u32 = 7;
const WLAN_INTERFACE_STATE_CONNECTED: u32 = 1;
/// sizeof(WLAN_INTERFACE_INFO): GUID (16) + WCHAR[256] (512) + state (4).
const WLAN_INTERFACE_INFO_SIZE: usize = 532;

/// Reads the SSID of the connected Wi-Fi adapter matching `description`.
/// Returns `None` when the WLAN service is unavailable, the adapter is not
/// connected, or the SSID cannot be read.
fn wifi_ssid(description: &str) -> Option<String> {
    unsafe {
        let mut handle: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut negotiated = 0u32;
        if WlanOpenHandle(2, std::ptr::null_mut(), &mut negotiated, &mut handle) != 0
            || handle.is_null()
        {
            return None;
        }
        let mut list: *mut core::ffi::c_void = std::ptr::null_mut();
        let rc = WlanEnumInterfaces(handle, std::ptr::null_mut(), &mut list);
        let mut result = None;
        if rc == 0 && !list.is_null() {
            let base = list as *const u8;
            let count = *(base as *const u32) as usize;
            let mut fallback: Option<WlanGuid> = None;
            let mut chosen: Option<WlanGuid> = None;
            for i in 0..count.min(64) {
                let item = base.add(8 + i * WLAN_INTERFACE_INFO_SIZE);
                let mut guid = WlanGuid {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                };
                std::ptr::copy_nonoverlapping(item, &mut guid as *mut WlanGuid as *mut u8, 16);
                let desc_ptr = item.add(16) as *const u16;
                let desc = read_wide(desc_ptr);
                let state = *(item.add(528) as *const u32);
                if desc.eq_ignore_ascii_case(description) {
                    chosen = Some(guid);
                    break;
                }
                if fallback.is_none() && state == WLAN_INTERFACE_STATE_CONNECTED {
                    fallback = Some(guid);
                }
            }
            let guid = chosen.or(fallback);
            if let Some(guid) = guid {
                let mut size = 0u32;
                let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut op_type = 0u32;
                let q = WlanQueryInterface(
                    handle,
                    &guid,
                    WLAN_OPCODE_CURRENT_CONNECTION,
                    std::ptr::null_mut(),
                    &mut size,
                    &mut data,
                    &mut op_type,
                );
                if q == 0 && !data.is_null() && size as usize >= 556 {
                    let p = data as *const u8;
                    let state = *(p as *const u32);
                    let ssid_len = *(p.add(520) as *const u32) as usize;
                    if state == WLAN_INTERFACE_STATE_CONNECTED && ssid_len > 0 && ssid_len <= 32 {
                        let bytes = std::slice::from_raw_parts(p.add(524), ssid_len);
                        let ssid = String::from_utf8_lossy(bytes).to_string();
                        if !ssid.is_empty() {
                            result = Some(ssid);
                        }
                    }
                }
                if !data.is_null() {
                    WlanFreeMemory(data);
                }
            }
            WlanFreeMemory(list);
        }
        WlanCloseHandle(handle, std::ptr::null_mut());
        result
    }
}

/// Detects the current network. Returns `None` when no physical network
/// adapter is available (for example, the network cable is unplugged and
/// Wi-Fi is off).
pub fn current_network() -> Option<NetIdentity> {
    let raw = read_adapters();
    if raw.is_empty() {
        return None;
    }
    let infos: Vec<AdapterInfo> = raw.iter().map(|r| r.info.clone()).collect();
    let best = best_interface();
    let picked = pick_effective_adapter(&infos, best)?;
    let raw_picked = raw.iter().find(|r| r.info == *picked)?;
    let ssid = if picked.kind == NET_KIND_WIFI {
        wifi_ssid(&picked.description)
    } else {
        None
    };
    let mac = if picked.kind == NET_KIND_ETHERNET {
        gateway_mac(raw_picked.gateway_raw)
    } else {
        String::new()
    };
    Some(derive_identity(picked, ssid.as_deref(), &mac))
}

/// Result of the cheap gateway reachability check used by the watchdog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayProbe {
    pub ok: bool,
    pub ms: Option<u32>,
    /// Gateway IP of the checked adapter (empty when it could not be read).
    pub ip: String,
}

/// Checks whether the default gateway of the current physical network answers
/// ARP. No internet request is made; when this fails the watchdog treats the
/// problem as "outside the bypass" (router/provider), not as a broken bypass.
pub fn gateway_probe() -> GatewayProbe {
    let none = || GatewayProbe {
        ok: false,
        ms: None,
        ip: String::new(),
    };
    let raw = read_adapters();
    if raw.is_empty() {
        return none();
    }
    let infos: Vec<AdapterInfo> = raw.iter().map(|r| r.info.clone()).collect();
    let best = best_interface();
    let Some(picked) = pick_effective_adapter(&infos, best) else {
        return none();
    };
    let gw_ip = picked.gateway.clone();
    let fail = || GatewayProbe {
        ok: false,
        ms: None,
        ip: gw_ip.clone(),
    };
    let Some(entry) = raw.iter().find(|r| r.info == *picked) else {
        return fail();
    };
    if !picked.is_up || !picked.has_gateway {
        return fail();
    }
    let Some(ip) = entry.gateway_raw else {
        return fail();
    };
    let started = Instant::now();
    let mut mac = [0u8; 8];
    let mut len: u32 = 6;
    let rc = unsafe { SendARP(ip, 0, mac.as_mut_ptr(), &mut len) };
    if rc == 0 && len > 0 {
        GatewayProbe {
            ok: true,
            ms: Some((started.elapsed().as_millis() as u32).max(1)),
            ip: gw_ip,
        }
    } else {
        fail()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(
        friendly: &str,
        description: &str,
        kind: &str,
        if_index: u32,
        is_up: bool,
        gateway: &str,
        virtual_adapter: bool,
    ) -> AdapterInfo {
        AdapterInfo {
            friendly: friendly.to_string(),
            description: description.to_string(),
            kind: kind.to_string(),
            if_index,
            is_up,
            has_gateway: !gateway.is_empty(),
            gateway: gateway.to_string(),
            virtual_adapter,
        }
    }

    /// Manual diagnostics on a real machine (needs a network connection):
    /// `cargo test --release -- --ignored manual_probe_current_network --nocapture`
    #[test]
    #[ignore]
    fn manual_probe_current_network() {
        println!("current_network = {:?}", current_network());
    }

    #[test]
    fn network_id_is_stable_and_short() {
        let a = network_id("wifi", "Home");
        let b = network_id("wifi", "Home");
        let c = network_id("wifi", "Home 2");
        let d = network_id("ethernet", "Home");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_eq!(a.len(), 16);
        assert!(a.chars().all(|ch| ch.is_ascii_hexdigit()));
    }

    #[test]
    fn virtual_adapter_markers_are_recognized() {
        assert!(is_virtual_adapter(
            "WireGuard Tunnel",
            "wg0",
            6
        ));
        assert!(is_virtual_adapter(
            "Hyper-V Virtual Ethernet Adapter",
            "vEthernet (Default Switch)",
            6
        ));
        assert!(is_virtual_adapter(
            "TAP-Windows Adapter V9",
            "Ethernet 3",
            6
        ));
        assert!(is_virtual_adapter(
            "Intel(R) Wi-Fi 6 AX201",
            "Wi-Fi",
            131
        ));
        assert!(is_virtual_adapter(
            "Realtek PCIe GbE Family Controller",
            "Ethernet",
            24
        ));
        // Physical adapters are not virtual.
        assert!(!is_virtual_adapter(
            "Realtek PCIe GbE Family Controller",
            "Ethernet",
            6
        ));
        assert!(!is_virtual_adapter(
            "Intel(R) Wi-Fi 6 AX201 160MHz",
            "Wi-Fi",
            71
        ));
        assert_eq!(adapter_kind(6), Some("ethernet"));
        assert_eq!(adapter_kind(71), Some("wifi"));
        assert_eq!(adapter_kind(131), None);
    }

    #[test]
    fn effective_adapter_prefers_default_route_then_physical_gateway() {
        let wifi = adapter(
            "Wi-Fi",
            "Intel(R) Wi-Fi 6 AX201",
            "wifi",
            7,
            true,
            "192.168.1.1",
            false,
        );
        let eth = adapter(
            "Ethernet",
            "Realtek PCIe GbE",
            "ethernet",
            5,
            true,
            "10.0.0.1",
            false,
        );
        let vpn = adapter(
            "VPN",
            "WireGuard Tunnel",
            "ethernet",
            9,
            true,
            "0.0.0.0",
            true,
        );
        let adapters = vec![wifi.clone(), eth.clone(), vpn.clone()];
        // Default route goes through Ethernet -> Ethernet wins.
        assert_eq!(
            pick_effective_adapter(&adapters, Some(5)),
            Some(&eth)
        );
        // Default route goes through the VPN -> the first physical adapter
        // with a gateway is used.
        assert_eq!(
            pick_effective_adapter(&adapters, Some(9)),
            Some(&wifi)
        );
        // No default route information: first physical gateway.
        assert_eq!(pick_effective_adapter(&adapters, None), Some(&wifi));
    }

    #[test]
    fn effective_adapter_ignores_down_and_gatewayless_adapters() {
        let down = adapter(
            "Wi-Fi",
            "Intel(R) Wi-Fi 6 AX201",
            "wifi",
            7,
            false,
            "192.168.1.1",
            false,
        );
        let no_gw = adapter(
            "Ethernet 2",
            "Realtek PCIe GbE",
            "ethernet",
            5,
            true,
            "",
            false,
        );
        let vpn = adapter(
            "VPN",
            "OpenVPN TAP-Windows6",
            "ethernet",
            9,
            true,
            "10.8.0.1",
            true,
        );
        assert_eq!(
            pick_effective_adapter(&[down, no_gw.clone(), vpn.clone()], Some(9)),
            None
        );
        // A gatewayless adapter is skipped; the physical adapter with a
        // gateway is the current network.
        let good = adapter(
            "Ethernet",
            "Realtek PCIe GbE",
            "ethernet",
            3,
            true,
            "192.168.0.1",
            false,
        );
        let adapters = vec![no_gw, good.clone()];
        assert_eq!(pick_effective_adapter(&adapters, None), Some(&good));
    }

    #[test]
    fn identity_uses_ssid_for_wifi_and_gateway_for_ethernet() {
        let wifi = adapter(
            "Wi-Fi",
            "Intel(R) Wi-Fi 6 AX201",
            "wifi",
            7,
            true,
            "192.168.1.1",
            false,
        );
        let home = derive_identity(&wifi, Some("Home"), "");
        let cafe = derive_identity(&wifi, Some("Cafe"), "");
        assert_eq!(home.name, "Home");
        assert_eq!(home.kind, "wifi");
        assert_ne!(home.id, cafe.id);
        // Same SSID on another adapter keeps the same id.
        let mut usb = wifi.clone();
        usb.friendly = "Wi-Fi 2".into();
        assert_eq!(derive_identity(&usb, Some("Home"), "").id, home.id);
        // Wi-Fi without an SSID falls back to adapter + gateway.
        let no_ssid = derive_identity(&wifi, None, "");
        assert_eq!(no_ssid.name, "Wi-Fi");
        assert_eq!(no_ssid.kind, "wifi");
        assert!(no_ssid.id != home.id);

        let eth = adapter(
            "Ethernet 2",
            "Realtek PCIe GbE",
            "ethernet",
            5,
            true,
            "192.168.1.1",
            false,
        );
        let a = derive_identity(&eth, None, "aa-bb-cc-dd-ee-ff");
        let b = derive_identity(&eth, None, "aa-bb-cc-dd-ee-ff");
        let c = derive_identity(&eth, None, "11-22-33-44-55-66");
        assert_eq!(a, b);
        assert_ne!(a.id, c.id);
        assert_eq!(a.name, "Ethernet 2");
        assert_eq!(a.detail, "шлюз 192.168.1.1");
        assert_ne!(a.id, home.id);
    }
}
