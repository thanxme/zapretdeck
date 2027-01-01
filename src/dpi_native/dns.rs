//! DNS checks (test 1) and stub-IP collection, ported from
//! `core/dns_scanner.py` and `core/dns/*` of Runnin4ik/dpi-detector 4.2.4 (MIT).
use super::config;
use super::error::{classify_connect, classify_read, ErrKind, NetError, Stage};
use super::model::{DnsCell, DnsProviderRow, DnsSummary, NativeUpdate, StageCode};
use super::net::{self, doh_get, doh_post, parse_url, socks5_udp_query, ProxyCfg};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ===================== wire format =====================

static TX_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_tx_id() -> [u8; 2] {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let seq = TX_SEQ.fetch_add(1, Ordering::Relaxed);
    let mixed = now ^ (seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ ((std::process::id() as u64) << 32);
    [(mixed >> 8) as u8, mixed as u8]
}

fn idna_label_bytes(part: &str) -> Vec<u8> {
    // ASCII domains only in the built-in lists; for non-ASCII keep a safe
    // lowercase ASCII representation (IDNA is not needed for the probes).
    let mut v = part.to_ascii_lowercase().into_bytes();
    if v.len() > 63 {
        v.truncate(63);
    }
    v
}

/// Builds a DNS query. Returns `(wire, tx_id)`.
pub fn build_query(domain: &str, qtype: u16) -> (Vec<u8>, [u8; 2]) {
    let tx = next_tx_id();
    let mut out = Vec::with_capacity(32 + domain.len());
    out.extend_from_slice(&tx);
    out.extend_from_slice(&[0x01, 0x00]); // RD=1
    out.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for part in domain.trim_matches('.').split('.') {
        if part.is_empty() {
            continue;
        }
        let b = idna_label_bytes(part);
        out.push(b.len() as u8);
        out.extend_from_slice(&b);
    }
    out.push(0);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&[0x00, 0x01]);
    (out, tx)
}

fn skip_dns_name(data: &[u8], mut offset: usize) -> usize {
    let mut seen = HashSet::new();
    while offset < data.len() {
        if !seen.insert(offset) {
            return data.len();
        }
        let b = data[offset];
        if b == 0 {
            return offset + 1;
        }
        if (b & 0xC0) == 0xC0 {
            return (offset + 2).min(data.len());
        }
        offset += b as usize + 1;
    }
    data.len()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsParse {
    Ips(Vec<String>),
    Nxdomain,
    ParseErr,
}

/// Parses a DNS response. Returns `None` on parse error / NXDOMAIN.
pub fn parse_response(data: &[u8], tx: [u8; 2]) -> DnsParse {
    if data.len() < 12 || data[..2] != tx {
        return DnsParse::ParseErr;
    }
    let flags = u16::from_be_bytes([data[2], data[3]]);
    let rcode = flags & 0x000F;
    let ancount = u16::from_be_bytes([data[6], data[7]]).min(100) as usize;
    if rcode == 3 {
        return DnsParse::Nxdomain;
    }
    if rcode != 0 || ancount == 0 {
        return DnsParse::ParseErr;
    }
    let mut off = skip_dns_name(data, 12);
    off += 4;
    if off > data.len() {
        return DnsParse::ParseErr;
    }
    let mut ips = Vec::new();
    for _ in 0..ancount {
        if off >= data.len() {
            break;
        }
        off = skip_dns_name(data, off);
        if off + 10 > data.len() {
            break;
        }
        let rtype = u16::from_be_bytes([data[off], data[off + 1]]);
        let rdlen = u16::from_be_bytes([data[off + 8], data[off + 9]]) as usize;
        off += 10;
        if rtype == 1 && rdlen == 4 && off + 4 <= data.len() {
            ips.push(Ipv4Addr::new(data[off], data[off + 1], data[off + 2], data[off + 3]).to_string());
        } else if rtype == 28 && rdlen == 16 && off + 16 <= data.len() {
            let mut b = [0u8; 16];
            b.copy_from_slice(&data[off..off + 16]);
            ips.push(Ipv6Addr::from(b).to_string());
        }
        off = off.saturating_add(rdlen);
    }
    if ips.is_empty() { DnsParse::ParseErr } else { DnsParse::Ips(ips) }
}

pub fn parse_txt_response(data: &[u8]) -> Option<String> {
    if data.len() < 12 {
        return None;
    }
    let ancount = u16::from_be_bytes([data[6], data[7]]) as usize;
    let mut off = skip_dns_name(data, 12);
    off += 4;
    if off > data.len() {
        return None;
    }
    for _ in 0..ancount {
        if off >= data.len() {
            return None;
        }
        off = skip_dns_name(data, off);
        if off + 10 > data.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([data[off], data[off + 1]]);
        let rdlen = u16::from_be_bytes([data[off + 8], data[off + 9]]) as usize;
        off += 10;
        if off + rdlen > data.len() {
            return None;
        }
        let rdata = &data[off..off + rdlen];
        off += rdlen;
        if rtype == 16 {
            let mut s = Vec::new();
            let mut i = 0usize;
            while i < rdata.len() {
                let n = rdata[i] as usize;
                if i + 1 + n > rdata.len() {
                    break;
                }
                s.extend_from_slice(&rdata[i + 1..i + 1 + n]);
                i += 1 + n;
            }
            return Some(String::from_utf8_lossy(&s).to_string());
        }
    }
    None
}

// ===================== IP classification =====================

/// `fakeip` — 198.18.0.0/15; `isp` — 100.64.0.0/10; `local` — private/loopback/
/// link-local/unspecified/reserved; `None` — public address.
pub fn fake_ip_type(ip_str: &str) -> Option<&'static str> {
    let Ok(ip) = ip_str.trim().parse::<IpAddr>() else {
        return None;
    };
    match ip {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            let is_uniq_local = (s[0] & 0xFE00) == 0xFC00;
            let is_link_local = (s[0] & 0xFFC0) == 0xFE80;
            if v6.is_loopback() || is_uniq_local || is_link_local || v6.is_unspecified() {
                Some("local")
            } else {
                None
            }
        }
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if o[0] == 198 && (o[1] & 0xFE) == 18 {
                return Some("fakeip"); // 198.18.0.0/15
            }
            if o[0] == 100 && (o[1] & 0xC0) == 64 {
                return Some("isp"); // 100.64.0.0/10
            }
            if v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() {
                Some("local")
            } else {
                None
            }
        }
    }
}

pub fn is_local_or_relay_ip(ip: &str) -> bool {
    if ip.is_empty() {
        return false;
    }
    if fake_ip_type(ip).is_some() {
        return true;
    }
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified(),
        Ok(IpAddr::V6(v)) => v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xFFC0) == 0xFE80,
        Err(_) => false,
    }
}

fn net24(ip: &str) -> String {
    if let Ok(v4) = ip.parse::<Ipv4Addr>() {
        let o = v4.octets();
        format!("{}.{}.{}", o[0], o[1], o[2])
    } else {
        ip.to_string()
    }
}

fn brand(name: &str) -> String {
    name.split(" (").next().unwrap_or(name).trim().to_string()
}

fn is_domestic(name: &str) -> bool {
    let b = brand(name).to_lowercase();
    b == "msk-ix" || b == "нсди"
}

fn known_resolver(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let low = name.to_lowercase();
    let names = config::dns_known_resolver_names();
    if !names.is_empty() {
        return names.iter().any(|t| low.contains(t));
    }
    [
        "google", "cloudflare", "quad9", "adguard", "opendns", "cisco", "cleanbrowsing", "nextdns",
        "controld", "mullvad", "dns0", "ahadns", "comss", "yandex", "geohide", "нсди", "t2",
    ]
    .iter()
    .any(|t| low.contains(t))
}

fn dns_name_sort_key(name: &str) -> (u8, usize, String) {
    let low = name.to_lowercase();
    for (i, p) in ["google", "cloudflare", "quad9", "adguard"].iter().enumerate() {
        if low.starts_with(p) {
            return (0, i, low);
        }
    }
    for (i, p) in ["xbox", "comss", "yandex", "geohide", "msk", "нсди"].iter().enumerate() {
        if low.starts_with(p) {
            return (2, i, low);
        }
    }
    (1, 0, low)
}

// ===================== UDP helpers =====================

fn udp_dns_raw(server: &str, port: u16, query: &[u8], timeout: Duration) -> Result<DnsParse, NetError> {
    let host = if server.contains(':') && !server.starts_with('[') { format!("[{server}]") } else { server.to_string() };
    let addr = format!("{host}:{port}");
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    sock.connect(addr).map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    sock.set_read_timeout(Some(timeout)).ok();
    sock.send(query).map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    let mut buf = [0u8; 2048];
    match sock.recv(&mut buf) {
        Ok(n) => {
            let tx = [query[0], query[1]];
            Ok(parse_response(&buf[..n], tx))
        }
        Err(e) => {
            let mut ne = NetError::from(e);
            if ne.kind == ErrKind::ReadTimeout {
                ne.kind = ErrKind::ConnectTimeout; // UDP timeout = connect-level timeout
            }
            Err(ne)
        }
    }
}

pub fn probe_resolver_ip(server_ip: &str, timeout: Duration, socks: Option<&ProxyCfg>) -> Option<String> {
    let (q, tx) = build_query("whoami.akamai.net", 1);
    for attempt in 0..2 {
        let parsed = if let Some(p) = socks {
            socks5_udp_query(p, server_ip, 53, &q, timeout).ok().map(|d| parse_response(&d, tx))
        } else {
            udp_dns_raw(server_ip, 53, &q, timeout).ok()
        };
        if let Some(DnsParse::Ips(ips)) = parsed {
            if let Some(ip) = ips.first() {
                return Some(ip.clone());
            }
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    None
}

struct UdpProbeResult {
    ok: usize,
    results: HashMap<String, Vec<String>>,
}

fn probe_udp_all(server: &str, domains: &[String], timeout: Duration) -> UdpProbeResult {
    let mut out = UdpProbeResult { ok: 0, results: HashMap::new() };
    for d in domains {
        let (q, _tx) = build_query(d, 1);
        match udp_dns_raw(server, 53, &q, timeout) {
            Ok(DnsParse::Ips(ips)) => {
                out.ok += 1;
                out.results.insert(d.clone(), ips);
            }
            _ => {}
        }
    }
    out
}

/// Silently collects provider stub IPs: queries all check domains via the
/// first working public UDP resolver and marks IPs returned for at least two
/// domains (`DNS_STUB_THRESHOLD`).
pub fn collect_stub_ips() -> HashSet<String> {
    let domains = config::dns_check_domains();
    let timeout = Duration::from_secs_f64(config::f("DNS_CHECK_TIMEOUT", 5.0).clamp(1.0, 30.0));
    let mut probe: Option<UdpProbeResult> = None;
    for (ip, _name) in config::dns_udp_servers() {
        let p = probe_udp_all(&ip, &domains, timeout);
        if p.ok > 0 {
            probe = Some(p);
            break;
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    if let Some(p) = probe {
        for ips in p.results.values() {
            for ip in ips {
                *counts.entry(ip.clone()).or_insert(0) += 1;
            }
        }
    }
    let threshold = config::u("DNS_STUB_THRESHOLD", 2).max(1);
    counts.into_iter().filter(|(_, n)| *n >= threshold).map(|(ip, _)| ip).collect()
}

// ===================== Team Cymru ASN names =====================

fn asn_cache_path() -> std::path::PathBuf {
    match config::opt_scalar("ASN_CACHE_FILE") {
        Some(p) if !p.is_empty() && p != "null" => std::path::PathBuf::from(p),
        _ => std::env::temp_dir().join("dpi_detector_asn_cache.json"),
    }
}

fn load_asn_cache() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(asn_cache_path()) else {
        return out;
    };
    if let Ok(crate::tgproxy::Json::Obj(items)) = crate::tgproxy::parse_json(&text) {
        for (k, v) in items {
            if let Some(s) = v.as_str() {
                out.insert(k, s.to_string());
            }
        }
    }
    out
}

fn save_asn_cache(fresh: &HashMap<String, String>) {
    if fresh.is_empty() {
        return;
    }
    let mut cache = load_asn_cache();
    for (k, v) in fresh {
        cache.insert(k.clone(), v.clone());
    }
    let mut obj = crate::tgproxy::Json::obj();
    for (k, v) in cache {
        obj.set(&k, crate::tgproxy::Json::Str(v));
    }
    let text = crate::tgproxy::json_to_string(&obj);
    let _ = crate::core::write_atomic(&asn_cache_path(), text.as_bytes());
}

fn cymru_name_query(qname: &str, qtype: u16, servers: &[String], proxy: Option<&ProxyCfg>, ipv6: bool, timeout: Duration) -> Option<String> {
    let (query, tx) = build_query(qname, qtype);
    for url in servers {
        // Upstream pins DoH hosts for Cymru; doh_post pins internally.
        if let Ok(resp) = doh_post(url, &query, timeout, proxy, ipv6, false) {
            if resp.status == 200 {
                if qtype == 16 {
                    if let Some(t) = parse_txt_response(&resp.body) {
                        return Some(t);
                    }
                } else {
                    let _ = tx;
                }
            }
        }
    }
    None
}

fn lookup_asn_name(ip: &str, servers: &[String], proxy: Option<&ProxyCfg>, ipv6: bool, timeout: Duration) -> Option<String> {
    let ip_obj: IpAddr = ip.parse().ok()?;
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
    let txt = cymru_name_query(&qname, 16, servers, proxy, ipv6, timeout)?;
    let first = txt.split('|').next().unwrap_or("").trim();
    let digits: String = first.chars().skip_while(|c| c.is_whitespace()).take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let txt2 = cymru_name_query(&format!("AS{digits}.asn.cymru.com"), 16, servers, proxy, ipv6, timeout)?;
    let fields: Vec<String> = txt2.trim_matches('"').split('|').map(|s| s.trim().to_string()).collect();
    let name = if fields.len() >= 3 { fields.last().cloned().unwrap_or_default() } else { fields.first().cloned().unwrap_or_default() };
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() { None } else { Some(collapsed) }
}

/// Resolves AS organisation names for egress IPs via Team Cymru (DoH).
pub fn resolve_asn_names(egress: &[String], proxy: Option<&ProxyCfg>, ipv6: bool) -> HashMap<String, String> {
    let uniq: HashSet<String> = egress
        .iter()
        .filter(|e| !e.is_empty() && e.as_str() != "0.0.0.0" && fake_ip_type(e) != Some("fakeip"))
        .cloned()
        .collect();
    if uniq.is_empty() {
        return HashMap::new();
    }
    let cache = load_asn_cache();
    let mut out: HashMap<String, String> = HashMap::new();
    let mut missing: Vec<String> = Vec::new();
    for ip in &uniq {
        if let Some(name) = cache.get(ip) {
            out.insert(ip.clone(), name.clone());
        } else {
            missing.push(ip.clone());
        }
    }
    if missing.is_empty() {
        return out;
    }
    let servers = config::cymru_doh_servers();
    let conc = config::u("DNS_ASN_CONCURRENCY", 8).clamp(1, 32);
    let timeout = Duration::from_secs(4);
    let found: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let next = AtomicU64::new(0);
    let workers = conc.min(missing.len());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                if i >= missing.len() {
                    break;
                }
                let ip = &missing[i];
                if let Some(name) = lookup_asn_name(ip, &servers, proxy, ipv6, timeout) {
                    found.lock().unwrap().insert(ip.clone(), name);
                }
            });
        }
    });
    let fresh = found.into_inner().unwrap_or_default();
    for (ip, name) in &fresh {
        out.insert(ip.clone(), name.clone());
    }
    save_asn_cache(&fresh);
    out
}

// ===================== main DNS availability check =====================

#[derive(Clone)]
struct Endpoint {
    addr: String,
    name: String,
    port: u16,
}

#[derive(Default)]
struct RawData {
    /// (kind 0=udp,1=doh,2=dot, endpoint idx, domain) -> elapsed ms
    raw: HashMap<(u8, usize, String), Option<f64>>,
    fail: HashMap<(u8, usize), (String, String)>, // status, kind
    udp_answers: HashMap<(usize, String), Option<Vec<String>>>,
    doh_answers: HashMap<(usize, String), Option<Vec<String>>>,
    dot_answers: HashMap<(usize, String), Option<Vec<String>>>,
    egress: HashMap<usize, Option<String>>,
}

fn err_status(e: &NetError, bytes: usize, reading: bool) -> (String, String) {
    let c = if reading || matches!(e.stage, Stage::ReadingData | Stage::TlsConnected) {
        classify_read(e, bytes, e.stage)
    } else {
        classify_connect(e, bytes, e.stage)
    };
    (c.status, c.kind)
}

fn doh_url_with_port(url: &str, port: u16) -> String {
    if port == 443 {
        return url.to_string();
    }
    let Some(u) = parse_url(url) else {
        return url.to_string();
    };
    let default_port = if u.scheme == "http" { 80 } else { 443 };
    let path = if u.path == "/" { "/" } else { u.path.as_str() };
    if u.port == default_port {
        format!("{}://{}:{}{}", u.scheme, u.host, port, path)
    } else {
        url.to_string()
    }
}

fn base64_url_nopad(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = if i + 1 < data.len() { data[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < data.len() { data[i + 2] as u32 } else { 0 };
        out.push(T[((b0 >> 2) & 63) as usize] as char);
        out.push(T[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < data.len() {
            out.push(T[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < data.len() {
            out.push(T[(b2 & 63) as usize] as char);
        }
        i += 3;
    }
    out
}

fn parse_answer(d: DnsParse) -> Option<Vec<String>> {
    match d {
        DnsParse::Ips(v) => Some(v),
        _ => None,
    }
}

pub fn run_dns_check(
    cfg: &super::model::NativeConfig,
    cancel: &std::sync::atomic::AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> DnsSummary {
    let entries = config::dns_availability_servers();
    if entries.is_empty() {
        return DnsSummary::default();
    }
    let allowed = config::dns_availability_domains();
    let forbidden = if cfg.domains.is_empty() {
        config::dns_check_domains()
    } else {
        cfg.domains.clone()
    };
    let timeout = Duration::from_secs_f64(config::f("DNS_AVAILABILITY_TIMEOUT", 5.0).clamp(1.0, 30.0));
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let socks: Option<ProxyCfg> = proxy.clone().filter(|p| p.kind == net::ProxyKind::Socks5);
    let ipv6 = cfg.ipv6;

    let mut udp: Vec<Endpoint> = Vec::new();
    let mut doh: Vec<Endpoint> = Vec::new();
    let mut dot: Vec<Endpoint> = Vec::new();
    for (kind, addr, name, port) in entries {
        let ep = Endpoint { addr, name, port };
        match kind.as_str() {
            "udp" => udp.push(ep),
            "dot" => dot.push(ep),
            _ => doh.push(ep),
        }
    }

    let mut all_names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for ep in doh.iter().chain(udp.iter()).chain(dot.iter()) {
        if seen.insert(ep.name.clone()) {
            all_names.push(ep.name.clone());
        }
    }
    all_names.sort_by_key(|n| dns_name_sort_key(n));

    let mut udp_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut doh_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut dot_by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, ep) in udp.iter().enumerate() {
        udp_by_name.entry(ep.name.clone()).or_default().push(i);
    }
    for (i, ep) in doh.iter().enumerate() {
        doh_by_name.entry(ep.name.clone()).or_default().push(i);
    }
    for (i, ep) in dot.iter().enumerate() {
        dot_by_name.entry(ep.name.clone()).or_default().push(i);
    }

    let data = Mutex::new(RawData::default());

    // ---- UDP probes (availability on allowed, then spoof on forbidden) ----
    upd(NativeUpdate::Stage(StageCode::DnsUdp));
    let udp_conc = config::u("DNS_UDP_CONCURRENCY", 15).clamp(1, 64);
    let udp_done = AtomicU64::new(0);
    let udp_total = udp.len();
    let probe_udp_ep = |i: usize, ep: &Endpoint| {
        let mut map: HashMap<String, Option<f64>> = HashMap::new();
        let mut answers: Vec<(String, Option<Vec<String>>)> = Vec::new();
        let mut available = false;
        let query_timed = |d: &str| -> (Option<f64>, Result<DnsParse, NetError>) {
            let (q, tx) = build_query(d, 1);
            let t0 = Instant::now();
            let res: Result<DnsParse, NetError> = if let Some(p) = &socks {
                socks5_udp_query(p, &ep.addr, ep.port, &q, timeout).map(|buf| parse_response(&buf, tx))
            } else {
                udp_dns_raw(&ep.addr, ep.port, &q, timeout)
            };
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            match &res {
                Ok(DnsParse::Ips(_)) => (Some(ms), res),
                _ => (None, res),
            }
        };
        for d in &allowed {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let (ms, res) = query_timed(d);
            let parsed = res.ok();
            if matches!(parsed, Some(DnsParse::Ips(_))) {
                available = true;
            }
            map.insert(d.clone(), ms);
            answers.push((d.clone(), parse_answer(parsed.unwrap_or(DnsParse::ParseErr))));
        }
        if available && !forbidden.is_empty() {
            for d in &forbidden {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let (ms, res) = query_timed(d);
                let parsed = res.ok();
                map.insert(d.clone(), ms);
                answers.push((d.clone(), parse_answer(parsed.unwrap_or(DnsParse::ParseErr))));
            }
        }
        let mut data = data.lock().unwrap();
        for (d, v) in &map {
            data.raw.insert((0, i, d.clone()), *v);
        }
        for (d, ans) in answers {
            data.udp_answers.insert((i, d), ans);
        }
        drop(data);
        let done = udp_done.fetch_add(1, Ordering::Relaxed) + 1;
        upd(NativeUpdate::Progress { test: 1, done: done as usize, total: udp_total.max(1), label: "DNS UDP".into() });
    };    run_parallel_indices(udp.len(), udp_conc, |i| probe_udp_ep(i, &udp[i]));

    // ---- Egress (whoami.akamai.net) ----
    let egress_conc = config::u("DNS_EGRESS_CONCURRENCY", 10).clamp(1, 64);
    run_parallel_indices(udp.len(), egress_conc, |i| {
        let ep = &udp[i];
        let eip = probe_resolver_ip(&ep.addr, timeout, socks.as_ref());
        data.lock().unwrap().egress.insert(i, eip);
    });
    upd(NativeUpdate::Stage(StageCode::DnsHijack));
    let egress_values: Vec<String> = data
        .lock()
        .unwrap()
        .egress
        .values()
        .filter_map(|v| v.clone())
        .collect();
    let org_names: HashMap<String, String> = if egress_values.is_empty() {
        HashMap::new()
    } else {
        resolve_asn_names(&egress_values, proxy.as_ref(), ipv6)
    };

    // ---- DoH wire probes ----
    upd(NativeUpdate::Stage(StageCode::DnsDoh));
    let doh_conc = config::u("DNS_DOH_CONCURRENCY", 20).clamp(1, 64);
    let doh_done = AtomicU64::new(0);
    let doh_total = doh.len();
    let probe_doh_ep = |i: usize, ep: &Endpoint| {
        let base_url = doh_url_with_port(&ep.addr, ep.port);
        let mut map: HashMap<String, Option<f64>> = HashMap::new();
        let mut answers: Vec<(String, Option<Vec<String>>)> = Vec::new();
        let deadline = Instant::now() + timeout * 2 + Duration::from_secs(3);
        // Warmup request + sequential probes (fix for flat 300ms DPI delays).
        let warm_dom = forbidden.first().cloned().unwrap_or_else(|| "google.com".to_string());
        let (wq, _) = build_query(&warm_dom, 1);
        let warm_ok = doh_post(&base_url, &wq, timeout, proxy.as_ref(), ipv6, false).is_ok();
        let mut fail: Option<(String, String)> = None;
        if !warm_ok {
            // Only fail fast when the warmup failed with connect/DNS-level error.
            let w = doh_post(&base_url, &wq, timeout, proxy.as_ref(), ipv6, false);
            if let Err(e) = w {
                if !matches!(e.kind, ErrKind::ReadTimeout) && e.stage != Stage::ReadingData {
                    fail = Some(err_status(&e, 0, false));
                }
            }
        }
        if fail.is_none() {
            for d in &forbidden {
                if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                    break;
                }
                let (q, tx) = build_query(d, 1);
                let mut parsed: Option<DnsParse> = None;
                let mut elapsed: Option<f64> = None;
                let mut last_err: Option<NetError> = None;
                for attempt in 0..2 {
                    if attempt > 0 {
                        let delay = 300 + (next_tx_id()[0] as u64) * 700 / 255;
                        std::thread::sleep(Duration::from_millis(delay));
                    }
                    let t0 = Instant::now();
                    match doh_post(&base_url, &q, timeout, proxy.as_ref(), ipv6, false) {
                        Ok(mut resp) => {
                            if resp.status != 200 {
                                // GET fallback (RFC 8484)
                                let b64 = base64_url_nopad(&q);
                                let Some(u) = parse_url(&base_url) else { break; };
                                if let Ok(r2) = doh_get(&base_url, &format!("{}?dns={}", u.path, b64), timeout, proxy.as_ref(), ipv6, false) {
                                    resp = r2;
                                }
                            }
                            let ms = t0.elapsed().as_secs_f64() * 1000.0;
                            if resp.status == 200 {
                                let p = parse_response(&resp.body, tx);
                                if matches!(p, DnsParse::Ips(_)) {
                                    elapsed = Some(ms);
                                }
                                parsed = Some(p);
                                last_err = None;
                                break;
                            } else {
                                last_err = None;
                                parsed = Some(DnsParse::ParseErr);
                                break;
                            }
                        }
                        Err(e) => {
                            last_err = Some(e);
                        }
                    }
                }
                if let Some(e) = last_err {
                    if fail.is_none() {
                        fail = Some(err_status(&e, 0, matches!(e.stage, Stage::ReadingData | Stage::TlsConnected)));
                    }
                }
                map.insert(d.clone(), elapsed);
                answers.push((d.clone(), parse_answer(parsed.unwrap_or(DnsParse::ParseErr))));
            }
        }
        for d in &forbidden {
            map.entry(d.clone()).or_insert(None);
            if !answers.iter().any(|(k, _)| k == d) {
                answers.push((d.clone(), None));
            }
        }
        let mut data = data.lock().unwrap();
        for (d, v) in &map {
            data.raw.insert((1, i, d.clone()), *v);
        }
        for (d, ans) in answers {
            data.doh_answers.insert((i, d), ans);
        }
        if let Some(f) = fail {
            data.fail.insert((1, i), f);
        }
        drop(data);
        let done = doh_done.fetch_add(1, Ordering::Relaxed) + 1;
        upd(NativeUpdate::Progress { test: 1, done: done as usize, total: doh_total.max(1), label: "DNS DoH".into() });
    };
    run_parallel_indices(doh.len(), doh_conc, |i| probe_doh_ep(i, &doh[i]));

    // ---- DoT probes ----
    upd(NativeUpdate::Stage(StageCode::DnsDot));
    let dot_conc = config::u("DNS_DOH_CONCURRENCY", 20).clamp(1, 64);
    let dot_done = AtomicU64::new(0);
    let dot_total = dot.len();
    let probe_dot_ep = |i: usize, ep: &Endpoint| {
        let mut map: HashMap<String, Option<f64>> = HashMap::new();
        let mut answers: Vec<(String, Option<Vec<String>>)> = Vec::new();
        let mut fail: Option<(String, String)> = None;
        let deadline = Instant::now() + timeout * 2 + Duration::from_secs(3);
        // Split optional host:port, config port overrides when default.
        let (mut host, mut port) = split_dot_endpoint(&ep.addr);
        if ep.port != 853 {
            port = ep.port;
        }
        let sni = host.clone();
        let connect_host = if host.parse::<IpAddr>().is_ok() {
            host.clone()
        } else {
            match net::resolve_family(&host, port, ipv6) {
                Ok(ip) => ip.to_string(),
                Err(_) => {
                    fail = Some(("DNS FAIL".into(), "warn".into()));
                    host.clear();
                    String::new()
                }
            }
        };
        if !host.is_empty() {
            let tls_opts = net::TlsOpts { sni, insecure: false, mode: net::TlsMode::Any };
            match net::open_conn(&connect_host, port, Some(&tls_opts), None, ipv6, timeout, timeout) {
                Ok(mut conn) => {
                    // warmup
                    let warm_dom = forbidden.first().cloned().unwrap_or_else(|| "google.com".to_string());
                    let (wq, _) = build_query(&warm_dom, 1);
                    let mut warm_msg = Vec::new();
                    warm_msg.extend_from_slice(&(wq.len() as u16).to_be_bytes());
                    warm_msg.extend_from_slice(&wq);
                    let warmup = conn.write_all(&warm_msg).and_then(|_| read_dot_length_prefixed(&mut conn, timeout));
                    if let Err(e) = warmup {
                        fail = Some(err_status(&e, 0, matches!(e.stage, Stage::ReadingData | Stage::TlsConnected)));
                    } else {
                        for d in &forbidden {
                            if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                                break;
                            }
                            let (q, tx) = build_query(d, 1);
                            let mut msg = Vec::new();
                            msg.extend_from_slice(&(q.len() as u16).to_be_bytes());
                            msg.extend_from_slice(&q);
                            let t0 = Instant::now();
                            let res = conn.write_all(&msg).and_then(|_| read_dot_length_prefixed(&mut conn, timeout));
                            match res {
                                Ok(data) => {
                                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                                    let p = parse_response(&data, tx);
                                    let ok = matches!(p, DnsParse::Ips(_));
                                    map.insert(d.clone(), if ok { Some(ms) } else { None });
                                    answers.push((d.clone(), parse_answer(p)));
                                }
                                Err(e) => {
                                    if fail.is_none() {
                                        fail = Some(err_status(&e, 0, true));
                                    }
                                    map.insert(d.clone(), None);
                                    answers.push((d.clone(), None));
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    fail = Some(err_status(&e, 0, false));
                }
            }
        }
        for d in &forbidden {
            map.entry(d.clone()).or_insert(None);
            if !answers.iter().any(|(k, _)| k == d) {
                answers.push((d.clone(), None));
            }
        }
        let mut data = data.lock().unwrap();
        for (d, v) in &map {
            data.raw.insert((2, i, d.clone()), *v);
        }
        for (d, ans) in answers {
            data.dot_answers.insert((i, d), ans);
        }
        if let Some(f) = fail {
            data.fail.insert((2, i), f);
        }
        drop(data);
        let done = dot_done.fetch_add(1, Ordering::Relaxed) + 1;
        upd(NativeUpdate::Progress { test: 1, done: done as usize, total: dot_total.max(1), label: "DNS DoT".into() });
    };
    run_parallel_indices(dot.len(), dot_conc, |i| probe_dot_ep(i, &dot[i]));

    let raw = data.into_inner().unwrap_or_default();

    // ===================== rendering / stats =====================
    let org_label = |eip: &str| -> String {
        match org_names.get(eip) {
            Some(n) => {
                let first = n.split(" - ").next().unwrap_or(n).trim();
                if first.is_empty() { n.clone() } else { first.to_string() }
            }
            None => eip.to_string(),
        }
    };

    let mut net_brands: HashMap<String, HashSet<String>> = HashMap::new();
    for (idx, ep) in udp.iter().enumerate() {
        if let Some(Some(eip)) = raw.egress.get(&idx) {
            if !eip.is_empty() && eip != "0.0.0.0" && fake_ip_type(eip) != Some("fakeip") {
                net_brands.entry(net24(eip)).or_default().insert(brand(&ep.name));
            }
        }
    }
    let is_hijacked = |eip: &str| -> bool {
        net_brands.get(&net24(eip)).map(|s| s.len() >= 2).unwrap_or(false)
    };

    let udp_available = |idx: usize| -> bool {
        allowed
            .iter()
            .any(|d| raw.raw.get(&(0, idx, d.clone())).map(|v| v.is_some()).unwrap_or(false))
    };
    let udp_ips = |idx: usize, d: &str| -> HashSet<String> {
        raw.udp_answers
            .get(&(idx, d.to_string()))
            .and_then(|v| v.clone())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default()
    };

    // Truth: real (non-fakeip) IPs from DoH wire and DoT answers.
    let mut truth: HashMap<String, HashSet<String>> = HashMap::new();
    for d in &forbidden {
        let mut set: HashSet<String> = HashSet::new();
        for idx in 0..doh.len() {
            if let Some(Some(ips)) = raw.doh_answers.get(&(idx, d.clone())) {
                for ip in ips {
                    if fake_ip_type(ip) != Some("fakeip") {
                        set.insert(ip.clone());
                    }
                }
            }
        }
        for idx in 0..dot.len() {
            if let Some(Some(ips)) = raw.dot_answers.get(&(idx, d.clone())) {
                for ip in ips {
                    if fake_ip_type(ip) != Some("fakeip") {
                        set.insert(ip.clone());
                    }
                }
            }
        }
        if !set.is_empty() {
            truth.insert(d.clone(), set);
        }
    }

    let subst_counts = |idx: usize| -> (usize, usize, usize) {
        if !udp_available(idx) {
            return (0, 0, 0);
        }
        let mut judged = 0usize;
        let mut sub = 0usize;
        let mut fakeip_hit = 0usize;
        for d in &forbidden {
            let Some(tr) = truth.get(d) else { continue; };
            judged += 1;
            let ips = udp_ips(idx, d);
            if ips.is_empty() || ips.intersection(tr).next().is_none() {
                sub += 1;
                if ips.iter().any(|ip| fake_ip_type(ip) == Some("fakeip")) {
                    fakeip_hit += 1;
                }
            }
        }
        (judged, sub, fakeip_hit)
    };

    // ---- build provider rows ----
    let mut providers: Vec<DnsProviderRow> = Vec::new();
    let ratio_cell = |kind: &str, name: &str, idxs: &[usize]| -> Vec<DnsCell> {
        let mut cells = Vec::new();
        for &idx in idxs {
            let mut vals: Vec<f64> = Vec::new();
            let mut total = 0usize;
            match kind {
                "udp" => {
                    for d in &allowed {
                        total += 1;
                        if let Some(Some(v)) = raw.raw.get(&(0, idx, d.clone())) {
                            vals.push(*v);
                        }
                    }
                }
                _ => {
                    for d in &forbidden {
                        total += 1;
                        if let Some(Some(v)) = raw.raw.get(&(1, idx, d.clone())) {
                            vals.push(*v);
                        }
                    }
                }
            }
            if vals.is_empty() {
                if kind == "udp" {
                    cells.push(DnsCell { text: "TIMEOUT".into(), kind: "err".into() });
                } else if let Some((st, kd)) = raw.fail.get(&(1, idx)) {
                    cells.push(DnsCell { text: st.clone(), kind: kd.clone() });
                } else {
                    cells.push(DnsCell { text: "TIMEOUT".into(), kind: "err".into() });
                }
            } else {
                let min = vals.iter().cloned().fold(f64::INFINITY, f64::min);
                let ratio = if vals.len() < total { format!(" {}/{}", vals.len(), total) } else { String::new() };
                cells.push(DnsCell { text: format!("{min:.1} ms{ratio}"), kind: "ok".into() });
                }
            let _ = name;
        }
        cells
    };

    for name in &all_names {
        let mut row = DnsProviderRow { name: name.clone(), ..Default::default() };
        // DoH wire
        let doh_idxs = doh_by_name.get(name).cloned().unwrap_or_default();
        for &idx in &doh_idxs {
            let mut vals: Vec<f64> = Vec::new();
            for d in &forbidden {
                if let Some(Some(v)) = raw.raw.get(&(1, idx, d.clone())) {
                    vals.push(*v);
                }
            }
            if vals.is_empty() {
                if let Some((st, kd)) = raw.fail.get(&(1, idx)) {
                    row.doh.push(DnsCell { text: st.clone(), kind: kd.clone() });
                } else {
                    row.doh.push(DnsCell { text: "TIMEOUT".into(), kind: "err".into() });
                }
            } else {
                let min = vals.iter().cloned().fold(f64::INFINITY, f64::min);
                let ratio = if vals.len() < forbidden.len() { format!(" {}/{}", vals.len(), forbidden.len()) } else { String::new() };
                row.doh.push(DnsCell { text: format!("{min:.1} ms{ratio}"), kind: "ok".into() });
            }
        }
        // DoT
        let dot_idxs = dot_by_name.get(name).cloned().unwrap_or_default();
        for &idx in &dot_idxs {
            let mut vals: Vec<f64> = Vec::new();
            for d in &forbidden {
                if let Some(Some(v)) = raw.raw.get(&(2, idx, d.clone())) {
                    vals.push(*v);
                }
            }
            if vals.is_empty() {
                if let Some((st, kd)) = raw.fail.get(&(2, idx)) {
                    row.dot.push(DnsCell { text: st.clone(), kind: kd.clone() });
                } else {
                    row.dot.push(DnsCell { text: "TIMEOUT".into(), kind: "err".into() });
                }
            } else {
                let min = vals.iter().cloned().fold(f64::INFINITY, f64::min);
                let ratio = if vals.len() < forbidden.len() { format!(" {}/{}", vals.len(), forbidden.len()) } else { String::new() };
                row.dot.push(DnsCell { text: format!("{min:.1} ms{ratio}"), kind: "ok".into() });
            }
        }
        // UDP + egress + substitution
        let udp_idxs = udp_by_name.get(name).cloned().unwrap_or_default();
        row.udp = ratio_cell("udp", name, &udp_idxs);
        for &idx in &udp_idxs {
            let eip = raw.egress.get(&idx).and_then(|v| v.clone());
            let cell = if !udp_available(idx) {
                DnsCell { text: format!("{}: timeout", udp[idx].addr), kind: "muted".into() }
            } else {
                match eip {
                    None => DnsCell { text: format!("{}: egress n/a", udp[idx].addr), kind: "muted".into() },
                    Some(ref ip) if ip == "0.0.0.0" || ip.is_empty() => DnsCell { text: format!("{}: egress n/a", udp[idx].addr), kind: "muted".into() },
                    Some(ref ip) if fake_ip_type(ip) == Some("fakeip") => DnsCell { text: format!("{}→FakeIP", udp[idx].addr), kind: "fakeip".into() },
                    Some(ref ip) if is_domestic(name) => DnsCell { text: format!("{}→{}", udp[idx].addr, org_label(ip)), kind: "muted".into() },
                    Some(ref ip) if known_resolver(&org_label(ip)) => DnsCell { text: format!("{}→{}", udp[idx].addr, org_label(ip)), kind: "ok".into() },
                    Some(ref ip) => DnsCell { text: format!("{}→{}", udp[idx].addr, org_label(ip)), kind: "err".into() },
                }
            };
            row.egress.push(cell);
            let (judged, sub, fakeip_hit) = subst_counts(idx);
            let cell = if judged == 0 {
                DnsCell { text: "—".into(), kind: "muted".into() }
            } else {
                let frac = format!("{}/{}", sub, forbidden.len());
                let kind = if fakeip_hit > 0 {
                    "fakeip"
                } else if sub == forbidden.len() {
                    "err"
                } else if sub == 0 {
                    "ok"
                } else {
                    "warn"
                };
                DnsCell { text: frac, kind: kind.into() }
            };
            row.subst.push(cell);
        }
        providers.push(row);
    }

    // ---- summary ----
    let doh_ok = doh
        .iter()
        .enumerate()
        .filter(|(idx, _)| forbidden.iter().any(|d| raw.raw.get(&(1, *idx, d.clone())).map(|v| v.is_some()).unwrap_or(false)))
        .count();
    let dot_ok = dot
        .iter()
        .enumerate()
        .filter(|(idx, _)| forbidden.iter().any(|d| raw.raw.get(&(2, *idx, d.clone())).map(|v| v.is_some()).unwrap_or(false)))
        .count();
    let udp_ok = udp.iter().enumerate().filter(|(idx, _)| udp_available(*idx)).count();

    let mut hi_brand_set: HashSet<String> = HashSet::new();
    for (name, idxs) in &udp_by_name {
        for &idx in idxs {
            if let Some(Some(eip)) = raw.egress.get(&idx) {
                if !eip.is_empty()
                    && eip != "0.0.0.0"
                    && is_hijacked(eip)
                    && !known_resolver(&org_label(eip))
                    && !is_domestic(name)
                {
                    hi_brand_set.insert(brand(name));
                }
            }
        }
    }
    let mut hijacked_brands: Vec<String> = hi_brand_set.into_iter().collect();
    hijacked_brands.sort();
    let resolvers_total = udp_by_name
        .keys()
        .filter(|n| !is_domestic(n))
        .map(|n| brand(n))
        .collect::<HashSet<_>>()
        .len();

    let mut subst_total = 0usize;
    let mut subst_sub = 0usize;
    let mut fakeip_sub = 0usize;
    let mut stub_ip_counts: HashMap<String, usize> = HashMap::new();
    for (name, idxs) in &udp_by_name {
        for &idx in idxs {
            let (judged, sub, _) = subst_counts(idx);
            let fakeip_hit = subst_counts(idx).2;
            let _ = name;
            if judged > 0 {
                subst_total += 1;
                if sub > 0 {
                    subst_sub += 1;
                }
                if fakeip_hit > 0 {
                    fakeip_sub += 1;
                }
            }
            if !udp_available(idx) {
                continue;
            }
            for d in &forbidden {
                let Some(tr) = truth.get(d) else { continue; };
                let ips = udp_ips(idx, d);
                if !ips.is_empty() && ips.intersection(tr).next().is_none() {
                    for ip in ips {
                        *stub_ip_counts.entry(ip).or_insert(0) += 1;
                    }
                }
            }
        }
    }
    let top_stub = stub_ip_counts
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(ip, _)| ip.clone());
    let top_stub_fakeip = top_stub
        .as_deref()
        .map(|ip| fake_ip_type(ip) == Some("fakeip"))
        .unwrap_or(false);

    let summary = DnsSummary {
        udp_ok,
        udp_total: udp.len(),
        doh_ok,
        doh_total: doh.len(),
        dot_ok,
        dot_total: dot.len(),
        hijack: hijacked_brands.clone(),
        hijacked_brands,
        resolvers_total,
        subst_sub,
        subst_total,
        fakeip_sub,
        fakeip_total: subst_total,
        providers,
        forbidden,
        allowed,
        top_stub,
        top_stub_fakeip,
    };
    summary
}

// Helper to run indexed closures on a bounded thread pool.
fn run_parallel_indices<F>(n: usize, concurrency: usize, f: F)
where
    F: Fn(usize) + Sync,
{
    if n == 0 {
        return;
    }
    let workers = concurrency.clamp(1, n);
    let next = AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

fn split_dot_endpoint(addr: &str) -> (String, u16) {
    let s = addr.trim();
    if s.starts_with('[') {
        if let Some((h, p)) = s.rsplit_once("]:") {
            if let Ok(port) = p.parse::<u16>() {
                return (h.trim_start_matches('[').to_string(), port);
            }
        }
        return (s.trim_matches(['[', ']']).to_string(), 853);
    }
    if s.matches(':').count() >= 2 {
        return (s.to_string(), 853);
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.to_string(), port);
        }
    }
    (s.to_string(), 853)
}

fn read_dot_length_prefixed(conn: &mut net::Conn, timeout: Duration) -> Result<Vec<u8>, NetError> {
    let mut len_buf = [0u8; 2];
    let mut got = 0usize;
    while got < 2 {
        let n = conn.read_payload(&mut len_buf[got..])?;
        if n == 0 {
            return Err(NetError::new(ErrKind::Eof, Stage::ReadingData, "EOF reading DoT length"));
        }
        got += n;
    }
    let len = u16::from_be_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len.min(4096)];
    let mut off = 0usize;
    let deadline = Instant::now() + timeout + Duration::from_secs(1);
    while off < buf.len() {
        if Instant::now() > deadline {
            return Err(NetError::new(ErrKind::ReadTimeout, Stage::ReadingData, "DoT response timeout"));
        }
        let n = conn.read_payload(&mut buf[off..])?;
        if n == 0 {
            return Err(NetError::new(ErrKind::Eof, Stage::ReadingData, "EOF reading DoT response"));
        }
        off += n;
    }
    Ok(buf)
}

