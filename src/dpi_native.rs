//! Native Rust implementation of the DPI Detector checks: network info,
//! DNS availability (UDP/DoH/DoT), domain HTTP/TLS probes, TCP 16-20KB
//! blocking, whitelist SNI selection and Telegram checks.
//!
//! No external crates: raw TCP/UDP + WinHTTP + Windows Schannel are used.

use crate::core;
use crate::tgproxy::Json;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_DOMAINS: &str = include_str!("dpi_data/domains.txt");
pub const TCP16_JSON: &str = include_str!("dpi_data/tcp16.json");
pub const WHITELIST_SNI: &str = include_str!("dpi_data/whitelist_sni.txt");

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

// ===================== public configuration / results =====================

#[derive(Clone, Debug)]
pub struct NativeConfig {
    pub tests: Vec<u8>,
    pub domains: Vec<String>,
    pub concurrency: usize,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub ipv6: bool,
    pub proxy: Option<String>,
    pub verbose: bool,
}

impl Default for NativeConfig {
    fn default() -> Self {
        NativeConfig {
            tests: vec![0, 1, 2, 3],
            domains: Vec::new(),
            concurrency: 20,
            connect_timeout: Duration::from_secs(8),
            read_timeout: Duration::from_secs(8),
            ipv6: false,
            proxy: None,
            verbose: false,
        }
    }
}

/// Structured check stage code. UI localizes it for display and derives the
/// weighted progress test number from it instead of parsing stage text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageCode {
    NetInfo,
    DnsUdp,
    DnsDoh,
    DnsDot,
    DnsHijack,
    DomainsResolve,
    DomainsTls13,
    DomainsTls12,
    DomainsHttp,
    Tcp16,
    Sni { asn: String, ip: String },
    Telegram,
}

impl StageCode {
    /// Check number (0..=5) used for weighted progress.
    pub fn test_id(&self) -> u8 {
        match self {
            StageCode::NetInfo => 0,
            StageCode::DnsUdp
            | StageCode::DnsDoh
            | StageCode::DnsDot
            | StageCode::DnsHijack => 1,
            StageCode::DomainsResolve
            | StageCode::DomainsTls13
            | StageCode::DomainsTls12
            | StageCode::DomainsHttp => 2,
            StageCode::Tcp16 => 3,
            StageCode::Sni { .. } => 4,
            StageCode::Telegram => 5,
        }
    }
}

/// Structured native engine journal event; the app formats it in the current
/// UI language when writing the DPI log.
#[derive(Clone, Debug)]
pub enum NativeEvent {
    Verbose {
        concurrency: usize,
        connect_timeout: Duration,
        read_timeout: Duration,
        ipv6: bool,
        proxy: Option<String>,
    },
    Ipv4(Option<String>),
    Ipv6(Option<String>),
    SystemDns(Vec<String>),
    Bypass(Vec<String>),
    DnsSummary {
        udp_ok: usize,
        udp_total: usize,
        doh_ok: usize,
        doh_total: usize,
        dot_ok: usize,
        dot_total: usize,
    },
    DnsHijack(String),
    DomainsSummary {
        total: usize,
        http_ok: usize,
        tls12_ok: usize,
        tls13_ok: usize,
        blocked: usize,
    },
    DomainRow {
        domain: String,
        ip: String,
        http: String,
        tls12: String,
        tls13: String,
    },
    TcpSummary {
        ok: usize,
        total: usize,
        blocked: usize,
        elapsed_ms: u64,
    },
    TcpRow {
        id: String,
        asn: String,
        provider: String,
        ip: String,
        status: String,
        detail: String,
    },
    SniRow {
        asn: String,
        ip: String,
        found: Vec<String>,
    },
    TelegramDc {
        ok: usize,
        total: usize,
    },
    TelegramSummary {
        verdict: String,
        dc_ok: usize,
        dc_total: usize,
        download_status: String,
        download_mb: f64,
        upload_status: String,
        upload_mb: f64,
    },
}

#[derive(Clone, Debug)]
pub enum NativeUpdate {
    Stage(StageCode),
    Progress {
        test: u8,
        done: usize,
        total: usize,
        label: String,
    },
    Line(NativeEvent),
}

#[derive(Clone, Debug, Default)]
pub struct NativeReport {
    pub net: Option<NetInfo>,
    pub dns: Option<DnsSummary>,
    pub domains: Option<DomainsSummary>,
    pub tcp16: Option<Tcp16Summary>,
    pub sni: Option<SniSummary>,
    pub telegram: Option<TelegramSummary>,
    pub cancelled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NetInfo {
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub dns: Vec<String>,
    pub bypass: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct DnsRow {
    pub kind: String,
    pub name: String,
    pub target: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct DnsSummary {
    pub udp_ok: usize,
    pub udp_total: usize,
    pub doh_ok: usize,
    pub doh_total: usize,
    pub dot_ok: usize,
    pub dot_total: usize,
    pub hijack: Vec<String>,
    pub rows: Vec<DnsRow>,
}

#[derive(Clone, Debug)]
pub struct DomainRow {
    pub domain: String,
    pub ip: String,
    pub http: String,
    pub tls12: String,
    pub tls13: String,
}

#[derive(Clone, Debug, Default)]
pub struct DomainsSummary {
    pub total: usize,
    pub http_ok: usize,
    pub tls12_ok: usize,
    pub tls13_ok: usize,
    pub blocked: usize,
    pub rows: Vec<DomainRow>,
}

#[derive(Clone, Debug)]
pub struct Tcp16Row {
    pub id: String,
    pub asn: String,
    pub provider: String,
    pub ip: String,
    pub port: u16,
    pub status: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct Tcp16Summary {
    pub total: usize,
    pub ok: usize,
    pub blocked: usize,
    pub mixed: usize,
    pub elapsed_ms: u64,
    pub rows: Vec<Tcp16Row>,
}

#[derive(Clone, Debug, Default)]
pub struct SniGroup {
    pub asn: String,
    pub ip: String,
    pub found: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SniSummary {
    pub groups: Vec<SniGroup>,
    pub checked: usize,
}

#[derive(Clone, Debug)]
pub struct DcRow {
    pub name: String,
    pub ip: String,
    pub reachable: bool,
    pub ms: Option<u128>,
}

#[derive(Clone, Debug, Default)]
pub struct TgSpeed {
    pub status: String, // ok | stalled | slow | blocked | error
    pub avg_bps: f64,
    pub bytes: u64,
    pub duration_s: f64,
    pub drop_at_sec: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct TelegramSummary {
    pub dc_ok: usize,
    pub dc_total: usize,
    pub dc_rows: Vec<DcRow>,
    pub download: TgSpeed,
    pub upload: TgSpeed,
    pub verdict: String,
}

// ===================== proxy / dialing =====================

#[derive(Clone, Debug)]
enum ProxyKind {
    Http,
    Https,
    Socks5,
}

#[derive(Clone, Debug)]
struct ProxyCfg {
    kind: ProxyKind,
    host: String,
    port: u16,
    user: Option<String>,
    pass: Option<String>,
}

fn parse_proxy(s: &str) -> Option<ProxyCfg> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (scheme, rest) = s.split_once("://").unwrap_or(("http", s));
    let kind = match scheme.to_ascii_lowercase().as_str() {
        "socks5" | "socks5h" | "socks" => ProxyKind::Socks5,
        "http" => ProxyKind::Http,
        "https" => ProxyKind::Https,
        _ => return None,
    };
    let (userinfo, hostport) = match rest.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, rest),
    };
    let default_port = match kind {
        ProxyKind::Http => 8080,
        ProxyKind::Https => 443,
        ProxyKind::Socks5 => 1080,
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().ok()?),
        None => (hostport.to_string(), default_port),
    };
    let (user, pass) = match userinfo {
        Some(u) => match u.split_once(':') {
            Some((a, b)) => (Some(a.to_string()), Some(b.to_string())),
            None => (Some(u.to_string()), None),
        },
        None => (None, None),
    };
    Some(ProxyCfg {
        kind,
        host,
        port,
        user,
        pass,
    })
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn resolve_addrs(host: &str, port: u16, ipv6: bool) -> Vec<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![SocketAddr::new(ip, port)];
    }
    let target = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let Ok(iter) = target.to_socket_addrs() else {
        return Vec::new();
    };
    let all: Vec<SocketAddr> = iter.collect();
    let filtered: Vec<SocketAddr> = all
        .iter()
        .copied()
        .filter(|a| if ipv6 { a.is_ipv6() } else { a.is_ipv4() })
        .collect();
    if filtered.is_empty() {
        all
    } else {
        filtered
    }
}

fn connect_direct(host: &str, port: u16, timeout: Duration, ipv6: bool) -> Result<TcpStream, String> {
    let addrs = resolve_addrs(host, port, ipv6);
    if addrs.is_empty() {
        return Err("dns_fail".into());
    }
    let mut last = "refused".to_string();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => {
                last = match e.kind() {
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                        "timeout".into()
                    }
                    std::io::ErrorKind::ConnectionRefused => "refused".into(),
                    _ => "connect_error".into(),
                };
            }
        }
    }
    Err(last)
}

fn read_http_headers(stream: &mut TcpStream, max: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 512];
    while buf.len() < max {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Ok(buf)
}

fn proxy_connect_request(proxy: &ProxyCfg, host: &str, port: u16) -> String {
    let mut req = format!(
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: keep-alive\r\n"
    );
    if let Some(user) = &proxy.user {
        let cred = format!("{}:{}", user, proxy.pass.as_deref().unwrap_or(""));
        req.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64_encode(cred.as_bytes())
        ));
    }
    req.push_str("\r\n");
    req
}

fn proxy_connect_code(resp: &[u8]) -> u16 {
    let text = String::from_utf8_lossy(resp);
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let _ = parts.next();
    parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0)
}

fn proxy_tunnel(
    proxy: &ProxyCfg,
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<RawStream, String> {
    let mut stream = connect_direct(&proxy.host, proxy.port, timeout, false)?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    match proxy.kind {
        ProxyKind::Http => {
            let req = proxy_connect_request(proxy, host, port);
            stream
                .write_all(req.as_bytes())
                .map_err(|_| "proxy_error".to_string())?;
            let resp = read_http_headers(&mut stream, 4096).map_err(|_| "proxy_error".to_string())?;
            if proxy_connect_code(&resp) != 200 {
                return Err("proxy_error".into());
            }
            Ok(RawStream::Tcp(stream))
        }
        ProxyKind::Https => {
            // HTTPS proxy: establish TLS to the proxy first, then send CONNECT
            // inside that encrypted channel.
            let tls = TlsStream::connect(RawStream::Tcp(stream), &proxy.host, false, timeout)?;
            let req = proxy_connect_request(proxy, host, port);
            tls.write_all_encrypted(req.as_bytes())
                .map_err(|_| "proxy_error".to_string())?;
            let mut resp = Vec::new();
            let mut tmp = [0u8; 512];
            loop {
                let n = tls
                    .read_plain(&mut tmp)
                    .map_err(|_| "proxy_error".to_string())?;
                if n == 0 {
                    break;
                }
                resp.extend_from_slice(&tmp[..n]);
                if resp.windows(4).any(|w| w == b"\r\n\r\n") || resp.len() >= 4096 {
                    break;
                }
            }
            if proxy_connect_code(&resp) != 200 {
                return Err("proxy_error".into());
            }
            Ok(RawStream::Outer(Box::new(tls)))
        }
        ProxyKind::Socks5 => {
            let has_auth = proxy.user.is_some();
            let methods: &[u8] = if has_auth { &[0, 2] } else { &[0] };
            let mut greet = vec![5u8, methods.len() as u8];
            greet.extend_from_slice(methods);
            stream.write_all(&greet).map_err(|_| "proxy_error".to_string())?;
            let mut r = [0u8; 2];
            stream.read_exact(&mut r).map_err(|_| "proxy_error".to_string())?;
            if r[0] != 5 {
                return Err("proxy_error".into());
            }
            if r[1] == 2 {
                let user = proxy.user.clone().unwrap_or_default();
                let pass = proxy.pass.clone().unwrap_or_default();
                let mut auth = vec![1u8, user.len() as u8];
                auth.extend_from_slice(user.as_bytes());
                auth.push(pass.len() as u8);
                auth.extend_from_slice(pass.as_bytes());
                stream.write_all(&auth).map_err(|_| "proxy_error".to_string())?;
                let mut ar = [0u8; 2];
                stream.read_exact(&mut ar).map_err(|_| "proxy_error".to_string())?;
                if ar[1] != 0 {
                    return Err("proxy_error".into());
                }
            } else if r[1] != 0 {
                return Err("proxy_error".into());
            }
            let mut req = vec![5u8, 1, 0];
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                req.push(1);
                req.extend_from_slice(&ip.octets());
            } else if let Ok(ip) = host.parse::<Ipv6Addr>() {
                req.push(4);
                req.extend_from_slice(&ip.octets());
            } else {
                req.push(3);
                req.push(host.len().min(255) as u8);
                req.extend_from_slice(host.as_bytes());
            }
            req.extend_from_slice(&port.to_be_bytes());
            stream.write_all(&req).map_err(|_| "proxy_error".to_string())?;
            let mut head = [0u8; 4];
            stream.read_exact(&mut head).map_err(|_| "proxy_error".to_string())?;
            if head[0] != 5 || head[1] != 0 {
                return Err("proxy_error".into());
            }
            match head[3] {
                1 => {
                    let mut b = [0u8; 4];
                    stream.read_exact(&mut b).map_err(|_| "proxy_error".to_string())?;
                }
                4 => {
                    let mut b = [0u8; 16];
                    stream.read_exact(&mut b).map_err(|_| "proxy_error".to_string())?;
                }
                3 => {
                    let mut l = [0u8; 1];
                    stream.read_exact(&mut l).map_err(|_| "proxy_error".to_string())?;
                    let mut b = vec![0u8; l[0] as usize];
                    stream.read_exact(&mut b).map_err(|_| "proxy_error".to_string())?;
                }
                _ => return Err("proxy_error".into()),
            }
            let mut p = [0u8; 2];
            stream.read_exact(&mut p).map_err(|_| "proxy_error".to_string())?;
            Ok(RawStream::Tcp(stream))
        }
    }
}

fn dial(
    host: &str,
    port: u16,
    timeout: Duration,
    ipv6: bool,
    proxy: Option<&ProxyCfg>,
) -> Result<RawStream, String> {
    if let Some(p) = proxy {
        let s = proxy_tunnel(p, host, port, timeout)?;
        let _ = s.set_read_timeout(Some(timeout));
        let _ = s.set_write_timeout(Some(timeout));
        return Ok(s);
    }
    let s = connect_direct(host, port, timeout, ipv6)?;
    Ok(RawStream::Tcp(s))
}


// ===================== WinHTTP helper =====================

type Handle = *mut c_void;

#[link(name = "winhttp", kind = "raw-dylib")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpAddRequestHeaders(
        request: Handle,
        headers: *const u16,
        headers_len: u32,
        modifiers: u32,
    ) -> i32;
    fn WinHttpSetTimeouts(
        internet: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
    fn WinHttpQueryHeaders(
        request: Handle,
        info_level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_len: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(request: Handle, available: *mut u32) -> i32;
    fn WinHttpReadData(
        request: Handle,
        buffer: *mut c_void,
        to_read: u32,
        read: *mut u32,
    ) -> i32;
}

struct WinHandle(Handle);

impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "url_invalid".to_string())?;
    let secure = scheme.eq_ignore_ascii_case("https");
    let (hostport, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = if let Some(stripped) = hostport.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((h, tail)) => {
                let p = tail
                    .strip_prefix(':')
                    .and_then(|x| x.parse::<u16>().ok())
                    .unwrap_or(if secure { 443 } else { 80 });
                (h.to_string(), p)
            }
            None => (hostport.to_string(), if secure { 443 } else { 80 }),
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>()
                    .unwrap_or(if secure { 443 } else { 80 }),
            ),
            None => (hostport.to_string(), if secure { 443 } else { 80 }),
        }
    };
    Ok((secure, host, port, path))
}

fn winhttp_request(
    method: &str,
    url: &str,
    headers: Option<&str>,
    body: Option<&[u8]>,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    let (secure, host, port, path) = parse_http_url(url)?;
    let agent = wide("ZapretDeck-DPI");
    let session = WinHandle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            1, // WINHTTP_ACCESS_TYPE_NO_PROXY
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("winhttp_open".into());
    }
    let ct = connect_timeout.as_millis().clamp(1000, 60000) as i32;
    let rt = read_timeout.as_millis().clamp(1000, 120000) as i32;
    unsafe {
        WinHttpSetTimeouts(session.0, ct, ct, rt, rt);
    }
    let whost = wide(&host);
    let connect = WinHandle(unsafe { WinHttpConnect(session.0, whost.as_ptr(), port, 0) });
    if connect.0.is_null() {
        return Err("winhttp_connect".into());
    }
    let verb = wide(method);
    let wpath = wide(&path);
    let flags = if secure { 0x0080_0000u32 } else { 0 };
    let req = WinHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            wpath.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    });
    if req.0.is_null() {
        return Err("winhttp_open_request".into());
    }
    if let Some(h) = headers {
        let mut hs = h.trim_end().to_string();
        hs.push_str("\r\n");
        let wh = wide(&hs);
        unsafe {
            WinHttpAddRequestHeaders(req.0, wh.as_ptr(), u32::MAX, 0xA000_0000);
        }
    }
    let (ptr, len) = match body {
        Some(b) if !b.is_empty() => (b.as_ptr() as *const c_void, b.len() as u32),
        _ => (std::ptr::null(), 0),
    };
    let ok = unsafe { WinHttpSendRequest(req.0, std::ptr::null(), 0, ptr, len, len, 0) };
    if ok == 0 {
        return Err("winhttp_send".into());
    }
    let ok = unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) };
    if ok == 0 {
        return Err("winhttp_receive".into());
    }
    let mut status: u32 = 0;
    let mut slen: u32 = 4;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            19 | 0x2000_0000, // status code | number
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut slen,
            std::ptr::null_mut(),
        );
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut avail: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) };
        if ok == 0 {
            break;
        }
        let to_read = avail.min(buf.len() as u32).max(1) as u32;
        let mut got: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut got,
            )
        };
        if ok == 0 || got == 0 {
            break;
        }
        out.extend_from_slice(&buf[..got as usize]);
        if out.len() > 8 * 1024 * 1024 {
            break;
        }
    }
    Ok((status as u16, out))
}

fn winhttp_get_text(url: &str, connect_timeout: Duration, read_timeout: Duration) -> Option<String> {
    let (status, body) = winhttp_request("GET", url, None, None, connect_timeout, read_timeout).ok()?;
    if status == 200 {
        Some(String::from_utf8_lossy(&body).trim().to_string())
    } else {
        None
    }
}

// ===================== Schannel TLS client =====================

#[repr(C)]
#[derive(Clone, Copy)]
struct SecHandle {
    dw_lower: usize,
    dw_upper: usize,
}

impl SecHandle {
    fn zero() -> SecHandle {
        SecHandle {
            dw_lower: 0,
            dw_upper: 0,
        }
    }
}

#[repr(C)]
struct SecBuffer {
    cb_buffer: u32,
    buffer_type: u32,
    pv_buffer: *mut c_void,
}

#[repr(C)]
struct SecBufferDesc {
    ul_version: u32,
    c_buffers: u32,
    p_buffers: *mut SecBuffer,
}

#[repr(C)]
struct SchannelCred {
    dw_version: u32,
    c_creds: u32,
    pa_cred: *mut c_void,
    h_root_store: *mut c_void,
    c_mappers: u32,
    aph_mappers: *mut c_void,
    c_supported_algs: u32,
    palg_supported_algs: *mut c_void,
    grbit_enabled_protocols: u32,
    dw_minimum_cipher_strength: u32,
    dw_maximum_cipher_strength: u32,
    dw_session_lifespan: u32,
    dw_flags: u32,
    dw_cred_format: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SecPkgContextStreamSizes {
    cb_header: u32,
    cb_trailer: u32,
    cb_maximum_message: u32,
    c_buffers: u32,
    cb_block_size: u32,
}

#[link(name = "secur32", kind = "raw-dylib")]
extern "system" {
    fn AcquireCredentialsHandleW(
        psz_principal: *const u16,
        psz_package: *const u16,
        f_credential_use: u32,
        pv_logon_id: *mut c_void,
        p_auth_data: *mut c_void,
        p_get_key_fn: *mut c_void,
        pv_get_key_argument: *mut c_void,
        ph_credential: *mut SecHandle,
        pts_expiry: *mut i64,
    ) -> i32;
    fn InitializeSecurityContextW(
        ph_credential: *mut SecHandle,
        ph_context: *mut SecHandle,
        psz_target_name: *const u16,
        f_context_req: u32,
        reserved1: u32,
        target_data_rep: u32,
        p_input: *mut SecBufferDesc,
        reserved2: u32,
        ph_new_context: *mut SecHandle,
        p_output: *mut SecBufferDesc,
        pf_context_attr: *mut u32,
        pts_expiry: *mut i64,
    ) -> i32;
    fn QueryContextAttributesW(
        ph_context: *mut SecHandle,
        ul_attribute: u32,
        p_buffer: *mut c_void,
    ) -> i32;
    fn EncryptMessage(
        ph_context: *mut SecHandle,
        f_qop: u32,
        p_message: *mut SecBufferDesc,
        message_seq_no: u32,
    ) -> i32;
    fn DecryptMessage(
        ph_context: *mut SecHandle,
        p_message: *mut SecBufferDesc,
        message_seq_no: u32,
        pf_qop: *mut u32,
    ) -> i32;
    fn FreeCredentialsHandle(ph_credential: *mut SecHandle) -> i32;
    fn DeleteSecurityContext(ph_context: *mut SecHandle) -> i32;
    fn FreeContextBuffer(pv_context_buffer: *mut c_void) -> i32;
}

const SEC_E_OK: i32 = 0;
const SEC_I_CONTINUE_NEEDED: i32 = 0x0009_0312;
const SEC_I_CONTEXT_EXPIRED: i32 = 0x0009_0317;
const SEC_E_INCOMPLETE_MESSAGE: i32 = 0x8009_0318u32 as i32;
const SEC_I_INCOMPLETE_CREDENTIALS: i32 = 0x0009_0320;
const SEC_I_RENEGOTIATE: i32 = 0x0009_0321;
const SECPKG_ATTR_STREAM_SIZES: u32 = 4;
const SECPKG_CRED_OUTBOUND: u32 = 2;
const SECURITY_NATIVE_DREP: u32 = 0x10;
const SECBUFFER_EMPTY: u32 = 0;
const SECBUFFER_DATA: u32 = 1;
const SECBUFFER_TOKEN: u32 = 2;
const SECBUFFER_EXTRA: u32 = 5;
const SECBUFFER_STREAM_TRAILER: u32 = 6;
const SECBUFFER_STREAM_HEADER: u32 = 7;
const SECBUFFER_ALERT: u32 = 17;
const SCHANNEL_CRED_VERSION: u32 = 4;
const SCH_CRED_NO_SERVERNAME_CHECK: u32 = 0x0000_0004;
const SCH_CRED_MANUAL_CRED_VALIDATION: u32 = 0x0000_0008;
const SCH_CRED_NO_DEFAULT_CREDS: u32 = 0x0000_0010;
const SCH_CRED_AUTO_CRED_VALIDATION: u32 = 0x0000_0020;
const SCH_USE_STRONG_CRYPTO: u32 = 0x0040_0000;
const ISC_REQ_REPLAY_DETECT: u32 = 0x0000_0004;
const ISC_REQ_SEQUENCE_DETECT: u32 = 0x0000_0008;
const ISC_REQ_CONFIDENTIALITY: u32 = 0x0000_0010;
const ISC_REQ_USE_SUPPLIED_CREDS: u32 = 0x0000_0080;
const ISC_REQ_ALLOCATE_MEMORY: u32 = 0x0000_0100;
const ISC_REQ_STREAM: u32 = 0x0000_8000;
const ISC_REQ_INTEGRITY: u32 = 0x0001_0000;
const INIT_REQUESTS: u32 = ISC_REQ_CONFIDENTIALITY
    | ISC_REQ_INTEGRITY
    | ISC_REQ_REPLAY_DETECT
    | ISC_REQ_SEQUENCE_DETECT
    | ISC_REQ_ALLOCATE_MEMORY
    | ISC_REQ_STREAM
    | ISC_REQ_USE_SUPPLIED_CREDS;

fn secbuf(buffer_type: u32, ptr: *mut u8, len: u32) -> SecBuffer {
    SecBuffer {
        cb_buffer: len,
        buffer_type,
        pv_buffer: ptr as *mut c_void,
    }
}

fn secbuf_null(buffer_type: u32) -> SecBuffer {
    SecBuffer {
        cb_buffer: 0,
        buffer_type,
        pv_buffer: std::ptr::null_mut(),
    }
}

fn secbuf_desc(bufs: &mut [SecBuffer]) -> SecBufferDesc {
    SecBufferDesc {
        ul_version: 0,
        c_buffers: bufs.len() as u32,
        p_buffers: bufs.as_mut_ptr(),
    }
}

struct TlsState {
    ctx: SecHandle,
    raw: Vec<u8>,
    plain: std::collections::VecDeque<u8>,
    eof: bool,
    failed: bool,
}

enum RawStream {
    Tcp(TcpStream),
    Outer(Box<TlsStream>),
}

impl RawStream {
    fn read_some(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            RawStream::Tcp(t) => {
                let mut r = t;
                r.read(buf)
            }
            RawStream::Outer(t) => t.read_plain(buf),
        }
    }

    fn write_all_raw(&self, data: &[u8]) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => {
                let mut w = t;
                w.write_all(data)
            }
            RawStream::Outer(t) => t.write_all_encrypted(data),
        }
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => t.set_read_timeout(timeout),
            RawStream::Outer(t) => t.tcp.set_read_timeout(timeout),
        }
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => t.set_write_timeout(timeout),
            RawStream::Outer(t) => t.tcp.set_write_timeout(timeout),
        }
    }
}

impl Read for RawStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.read_some(buf)
    }
}

impl Write for RawStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_all_raw(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct TlsStream {
    tcp: RawStream,
    cred: SecHandle,
    sizes: SecPkgContextStreamSizes,
    state: Mutex<TlsState>,
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            DeleteSecurityContext(&mut st.ctx);
            FreeCredentialsHandle(&mut self.cred);
        }
    }
}

impl TlsStream {
    fn connect(
        tcp: RawStream,
        sni: &str,
        insecure: bool,
        timeout: Duration,
    ) -> Result<TlsStream, String> {
        let timeout = timeout.max(Duration::from_secs(1));
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        let mut cred = SecHandle::zero();
        let mut sc: SchannelCred = unsafe { std::mem::zeroed() };
        sc.dw_version = SCHANNEL_CRED_VERSION;
        sc.dw_flags = if insecure {
            SCH_USE_STRONG_CRYPTO
                | SCH_CRED_NO_DEFAULT_CREDS
                | SCH_CRED_NO_SERVERNAME_CHECK
                | SCH_CRED_MANUAL_CRED_VALIDATION
        } else {
            SCH_USE_STRONG_CRYPTO
                | SCH_CRED_NO_DEFAULT_CREDS
                | SCH_CRED_AUTO_CRED_VALIDATION
                | if sni.parse::<IpAddr>().is_ok() {
                    SCH_CRED_NO_SERVERNAME_CHECK
                } else {
                    0
                }
        };
        let pkg = wide("Microsoft Unified Security Protocol Provider");
        let status = unsafe {
            AcquireCredentialsHandleW(
                std::ptr::null(),
                pkg.as_ptr(),
                SECPKG_CRED_OUTBOUND,
                std::ptr::null_mut(),
                &mut sc as *mut SchannelCred as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut cred,
                std::ptr::null_mut(),
            )
        };
        if status != SEC_E_OK {
            return Err(format!("tls_cred_{:08x}", status as u32));
        }
        let mut ctx = SecHandle::zero();
        let target = wide(sni);
        let mut enc_in: Vec<u8> = Vec::new();
        let mut first = true;
        let mut attrs: u32 = 0;
        let started = Instant::now();
        let mut ctx_created = false;
        let result: Result<(SecPkgContextStreamSizes, Vec<u8>), String> = (|| loop {
            if started.elapsed() > timeout + Duration::from_secs(1) {
                return Err("timeout".into());
            }
            let mut in_bufs = [
                secbuf(
                    SECBUFFER_TOKEN,
                    if enc_in.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        enc_in.as_mut_ptr()
                    },
                    enc_in.len() as u32,
                ),
                secbuf_null(SECBUFFER_EMPTY),
            ];
            let mut in_desc = secbuf_desc(&mut in_bufs);
            let mut out_bufs = [
                secbuf_null(SECBUFFER_TOKEN),
                secbuf_null(SECBUFFER_ALERT),
                secbuf_null(SECBUFFER_EMPTY),
            ];
            let mut out_desc = secbuf_desc(&mut out_bufs);
            let (ph_context, ph_new_context, p_input) = if first {
                (
                    std::ptr::null_mut(),
                    &mut ctx as *mut SecHandle,
                    std::ptr::null_mut(),
                )
            } else {
                (
                    &mut ctx as *mut SecHandle,
                    std::ptr::null_mut(),
                    &mut in_desc as *mut SecBufferDesc,
                )
            };
            let status = unsafe {
                InitializeSecurityContextW(
                    &mut cred,
                    ph_context,
                    target.as_ptr(),
                    INIT_REQUESTS,
                    0,
                    SECURITY_NATIVE_DREP,
                    p_input,
                    0,
                    ph_new_context,
                    &mut out_desc,
                    &mut attrs,
                    std::ptr::null_mut(),
                )
            };
            first = false;
            ctx_created = true;
            let mut token = Vec::new();
            if !out_bufs[0].pv_buffer.is_null() && out_bufs[0].cb_buffer > 0 {
                token.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(
                        out_bufs[0].pv_buffer as *const u8,
                        out_bufs[0].cb_buffer as usize,
                    )
                });
            }
            for b in &out_bufs[..2] {
                if !b.pv_buffer.is_null() {
                    unsafe {
                        FreeContextBuffer(b.pv_buffer);
                    }
                }
            }
            if !token.is_empty() {
                if tcp.write_all_raw(&token).is_err() {
                    return Err("reset".into());
                }
            }
            let consumed = if in_bufs[1].buffer_type == SECBUFFER_EXTRA {
                enc_in
                    .len()
                    .saturating_sub(in_bufs[1].cb_buffer as usize)
            } else {
                enc_in.len()
            };
            match status {
                SEC_E_OK => {
                    enc_in.drain(..consumed);
                    let mut sizes: SecPkgContextStreamSizes = unsafe { std::mem::zeroed() };
                    let q = unsafe {
                        QueryContextAttributesW(
                            &mut ctx,
                            SECPKG_ATTR_STREAM_SIZES,
                            &mut sizes as *mut SecPkgContextStreamSizes as *mut c_void,
                        )
                    };
                    if q != SEC_E_OK {
                        return Err(format!("tls_sizes_{:08x}", q as u32));
                    }
                    return Ok((sizes, enc_in));
                }
                SEC_I_CONTINUE_NEEDED => {
                    enc_in.drain(..consumed);
                    if enc_in.is_empty() {
                        let mut tmp = [0u8; 16384];
                        match tcp.read_some(&mut tmp) {
                            Ok(0) => return Err("eof".into()),
                            Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                            Err(e) => return Err(io_kind_code(&e)),
                        }
                    }
                }
                SEC_E_INCOMPLETE_MESSAGE => {
                    let mut tmp = [0u8; 16384];
                    match tcp.read_some(&mut tmp) {
                        Ok(0) => return Err("eof".into()),
                        Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                        Err(e) => return Err(io_kind_code(&e)),
                    }
                }
                SEC_I_INCOMPLETE_CREDENTIALS => {
                    return Err("tls_incomplete_credentials".into());
                }
                other => {
                    return Err(format!("tls_handshake_{:08x}", other as u32));
                }
            }
        })();
        match result {
            Ok((sizes, leftover)) => Ok(TlsStream {
                tcp,
                cred,
                sizes,
                state: Mutex::new(TlsState {
                    ctx,
                    raw: leftover,
                    plain: std::collections::VecDeque::new(),
                    eof: false,
                    failed: false,
                }),
            }),
            Err(e) => {
                unsafe {
                    if ctx_created {
                        DeleteSecurityContext(&mut ctx);
                    }
                    FreeCredentialsHandle(&mut cred);
                }
                Err(e)
            }
        }
    }

    fn set_timeouts(&self, read: Duration, write: Duration) {
        let _ = self.tcp.set_read_timeout(Some(read));
        let _ = self.tcp.set_write_timeout(Some(write));
    }

    fn write_all_encrypted(&self, data: &[u8]) -> std::io::Result<()> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.failed {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "tls_failed"));
        }
        let header = self.sizes.cb_header as usize;
        let trailer = self.sizes.cb_trailer as usize;
        let max_msg = (self.sizes.cb_maximum_message as usize).max(1);
        let mut off = 0;
        while off < data.len() {
            let chunk_len = (data.len() - off).min(max_msg);
            let mut buf = vec![0u8; header + chunk_len + trailer];
            {
                let (header_part, rest) = buf.split_at_mut(header);
                let (data_part, trailer_part) = rest.split_at_mut(chunk_len);
                data_part.copy_from_slice(&data[off..off + chunk_len]);
                let mut bufs = [
                    secbuf(
                        SECBUFFER_STREAM_HEADER,
                        header_part.as_mut_ptr(),
                        header_part.len() as u32,
                    ),
                    secbuf(
                        SECBUFFER_DATA,
                        data_part.as_mut_ptr(),
                        data_part.len() as u32,
                    ),
                    secbuf(
                        SECBUFFER_STREAM_TRAILER,
                        trailer_part.as_mut_ptr(),
                        trailer_part.len() as u32,
                    ),
                    secbuf_null(SECBUFFER_EMPTY),
                ];
                let mut desc = secbuf_desc(&mut bufs);
                let status = unsafe { EncryptMessage(&mut st.ctx, 0, &mut desc, 0) };
                if status != SEC_E_OK {
                    st.failed = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("tls_encrypt_{:08x}", status as u32),
                    ));
                }
                let total = bufs[0].cb_buffer as usize
                    + bufs[1].cb_buffer as usize
                    + bufs[2].cb_buffer as usize;
                if total > buf.len() {
                    st.failed = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "tls_encrypt_len",
                    ));
                }
                self.tcp.write_all_raw(&buf[..total])?;
            }
            off += chunk_len;
        }
        Ok(())
    }

    fn decrypt_step(&self, st: &mut TlsState) -> std::io::Result<bool> {
        if st.raw.is_empty() {
            return Ok(false);
        }
        let raw_ptr = st.raw.as_ptr() as usize;
        let raw_len = st.raw.len();
        let mut bufs = [
            secbuf(SECBUFFER_DATA, st.raw.as_mut_ptr(), raw_len as u32),
            secbuf_null(SECBUFFER_EMPTY),
            secbuf_null(SECBUFFER_EMPTY),
            secbuf_null(SECBUFFER_EMPTY),
        ];
        let mut desc = secbuf_desc(&mut bufs);
        let status = unsafe { DecryptMessage(&mut st.ctx, &mut desc, 0, std::ptr::null_mut()) };
        match status {
            SEC_E_OK => {
                let mut plain = Vec::new();
                if bufs[1].buffer_type == SECBUFFER_DATA && bufs[1].cb_buffer > 0 {
                    let start = (bufs[1].pv_buffer as usize).saturating_sub(raw_ptr);
                    let end = start.saturating_add(bufs[1].cb_buffer as usize);
                    if end > raw_len || start > end {
                        st.failed = true;
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Other,
                            "tls_decrypt_bounds",
                        ));
                    }
                    plain.extend_from_slice(&st.raw[start..end]);
                }
                let extra = if bufs[3].buffer_type == SECBUFFER_EXTRA {
                    bufs[3].cb_buffer as usize
                } else {
                    0
                };
                let consumed = raw_len.saturating_sub(extra);
                st.raw.drain(..consumed);
                st.plain.extend(plain);
                Ok(true)
            }
            SEC_E_INCOMPLETE_MESSAGE => Ok(false),
            SEC_I_CONTEXT_EXPIRED => {
                st.eof = true;
                st.raw.clear();
                Ok(true)
            }
            SEC_I_RENEGOTIATE => {
                st.failed = true;
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "tls_renegotiate",
                ))
            }
            other => {
                st.failed = true;
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("tls_decrypt_{:08x}", other as u32),
                ))
            }
        }
    }

    fn read_plain(&self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !st.plain.is_empty() {
                    let n = st.plain.len().min(out.len());
                    for b in out.iter_mut().take(n) {
                        *b = st.plain.pop_front().unwrap_or(0);
                    }
                    return Ok(n);
                }
                if st.eof {
                    return Ok(0);
                }
                if st.failed {
                    return Err(std::io::Error::new(std::io::ErrorKind::Other, "tls_failed"));
                }
                if !st.raw.is_empty() {
                    self.decrypt_step(&mut st)?;
                    continue;
                }
            }
            let mut tmp = [0u8; 16384];
            match self.tcp.read_some(&mut tmp) {
                Ok(0) => return Ok(0),
                Ok(n) => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.raw.extend_from_slice(&tmp[..n]);
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn read_exact_plain(&self, mut out: &mut [u8]) -> std::io::Result<()> {
        while !out.is_empty() {
            let n = self.read_plain(out)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "eof",
                ));
            }
            out = &mut out[n..];
        }
        Ok(())
    }
}

fn io_kind_code(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => "timeout".into(),
        std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::ConnectionAborted
        | std::io::ErrorKind::BrokenPipe => "reset".into(),
        std::io::ErrorKind::UnexpectedEof => "eof".into(),
        std::io::ErrorKind::ConnectionRefused => "refused".into(),
        _ => "io_error".into(),
    }
}

// ===================== DNS wire helpers =====================

fn build_dns_query(name: &str, qtype: u16) -> Vec<u8> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u16)
        .unwrap_or(0);
    let id = (std::process::id() as u16).wrapping_mul(31).wrapping_add(nanos);
    let mut q = Vec::with_capacity(64 + name.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&0x0100u16.to_be_bytes()); // RD
    q.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT
    q.extend_from_slice(&0u16.to_be_bytes());
    q.extend_from_slice(&0u16.to_be_bytes());
    q.extend_from_slice(&0u16.to_be_bytes());
    for label in name.trim_matches('.').split('.') {
        let l = label.as_bytes();
        q.push(l.len().min(63) as u8);
        q.extend_from_slice(&l[..l.len().min(63)]);
    }
    q.push(0);
    q.extend_from_slice(&qtype.to_be_bytes());
    q.extend_from_slice(&1u16.to_be_bytes());
    q
}

struct DnsParsed {
    rcode: u8,
    answers: Vec<IpAddr>,
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    let mut jumps = 0;
    loop {
        if pos >= buf.len() || jumps > 20 {
            return None;
        }
        let len = buf[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xC0 == 0xC0 {
            return Some(pos + 2);
        }
        let len = len as usize;
        pos += 1 + len;
        jumps += 1;
    }
}

fn parse_dns_response(buf: &[u8]) -> Option<DnsParsed> {
    if buf.len() < 12 {
        return None;
    }
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    let rcode = (flags & 0x000F) as u8;
    let qd = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let an = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_dns_name(buf, pos)?;
        pos += 4;
        if pos > buf.len() {
            return None;
        }
    }
    let mut answers = Vec::new();
    for _ in 0..an {
        pos = skip_dns_name(buf, pos)?;
        if pos + 10 > buf.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let rdlen = u16::from_be_bytes([buf[pos + 8], buf[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > buf.len() {
            return None;
        }
        if rtype == 1 && rdlen == 4 {
            answers.push(IpAddr::V4(Ipv4Addr::new(
                buf[pos],
                buf[pos + 1],
                buf[pos + 2],
                buf[pos + 3],
            )));
        } else if rtype == 28 && rdlen == 16 {
            let mut b = [0u8; 16];
            b.copy_from_slice(&buf[pos..pos + 16]);
            answers.push(IpAddr::V6(Ipv6Addr::from(b)));
        }
        pos += rdlen;
    }
    Some(DnsParsed { rcode, answers })
}

fn udp_dns_query(server: &str, port: u16, query: &[u8], timeout: Duration) -> Result<DnsParsed, String> {
    let ip: IpAddr = server
        .parse()
        .map_err(|_| "bad_server".to_string())?;
    let bind = if ip.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let sock = UdpSocket::bind(bind).map_err(|_| "socket".to_string())?;
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));
    sock.connect(SocketAddr::new(ip, port))
        .map_err(|_| "connect".to_string())?;
    sock.send(query).map_err(|_| "send".to_string())?;
    let mut buf = [0u8; 2048];
    let n = sock.recv(&mut buf).map_err(|e| io_kind_code(&e))?;
    parse_dns_response(&buf[..n]).ok_or_else(|| "bad_response".to_string())
}

// ===================== TLS / HTTP probes =====================

fn is_fake_ip(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() || o[0] == 0 {
                Some("local")
            } else if v4.is_private() || v4.is_link_local() {
                Some("local")
            } else if o[0] == 100 && (o[1] & 0xC0) == 64 {
                Some("local")
            } else if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
                Some("fakeip")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() {
                Some("local")
            } else {
                None
            }
        }
    }
}

fn build_client_hello(host: &str, tls13: bool) -> Vec<u8> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut rnd = [0u8; 32];
    let mut seed = (now as u64) ^ ((std::process::id() as u64) << 32) ^ 0x9e37_79b9_7f4a_7c15;
    for b in rnd.iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        *b = seed as u8;
    }
    let mut session = [0u8; 32];
    let mut seed2 = seed ^ 0xA5A5_5A5A_1234_5678;
    for b in session.iter_mut() {
        seed2 = seed2.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (seed2 >> 33) as u8;
    }
    let mut key = [0u8; 32];
    let mut seed3 = seed2 ^ 0xDEAD_BEEF_CAFE_F00D;
    for b in key.iter_mut() {
        seed3 = seed3.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *b = (seed3 >> 33) as u8;
    }
    let mut body = Vec::new();
    body.extend_from_slice(&[0x03, 0x03]); // legacy version TLS1.2
    body.extend_from_slice(&rnd);
    body.push(32);
    body.extend_from_slice(&session);
    // Cipher suites.
    let mut suites: Vec<u16> = Vec::new();
    if tls13 {
        suites.extend_from_slice(&[0x1301, 0x1302, 0x1303]);
    } else {
        suites.extend_from_slice(&[0xc02f, 0xc02b, 0xc030, 0xc02c, 0xcca8, 0xcca9, 0x009c, 0x009d]);
    }
    let mut cs = Vec::new();
    for s in suites {
        cs.extend_from_slice(&s.to_be_bytes());
    }
    body.extend_from_slice(&(cs.len() as u16).to_be_bytes());
    body.extend_from_slice(&cs);
    body.extend_from_slice(&[1, 0]); // compression null
    let mut exts: Vec<u8> = Vec::new();
    let add_ext = |typ: u16, data: &[u8], exts: &mut Vec<u8>| {
        exts.extend_from_slice(&typ.to_be_bytes());
        exts.extend_from_slice(&(data.len() as u16).to_be_bytes());
        exts.extend_from_slice(data);
    };
    // SNI
    {
        let hb = host.as_bytes();
        let mut d = Vec::new();
        d.extend_from_slice(&((hb.len() + 3) as u16).to_be_bytes());
        d.push(0);
        d.extend_from_slice(&(hb.len() as u16).to_be_bytes());
        d.extend_from_slice(hb);
        add_ext(0x0000, &d, &mut exts);
    }
    // supported_versions
    {
        let mut d = Vec::new();
        if tls13 {
            d.push(2);
            d.extend_from_slice(&[0x03, 0x04]);
        } else {
            d.push(2);
            d.extend_from_slice(&[0x03, 0x03]);
        }
        add_ext(0x002b, &d, &mut exts);
    }
    // supported_groups
    {
        let mut d = Vec::new();
        d.extend_from_slice(&6u16.to_be_bytes());
        d.extend_from_slice(&[0x00, 0x1d, 0x00, 0x17, 0x00, 0x18]);
        add_ext(0x000a, &d, &mut exts);
    }
    // signature_algorithms
    {
        let mut d = Vec::new();
        let sigs: [u16; 10] = [0x0403, 0x0503, 0x0603, 0x0804, 0x0805, 0x0806, 0x0401, 0x0501, 0x0601, 0x0201];
        d.extend_from_slice(&((sigs.len() * 2) as u16).to_be_bytes());
        for s in sigs {
            d.extend_from_slice(&s.to_be_bytes());
        }
        add_ext(0x000d, &d, &mut exts);
    }
    if tls13 {
        // key_share with x25519
        let mut d = Vec::new();
        d.extend_from_slice(&36u16.to_be_bytes());
        d.extend_from_slice(&[0x00, 0x1d]);
        d.extend_from_slice(&32u16.to_be_bytes());
        d.extend_from_slice(&key);
        add_ext(0x0033, &d, &mut exts);
    }
    // ec_point_formats
    add_ext(0x000b, &[1, 0], &mut exts);
    body.extend_from_slice(&(exts.len() as u16).to_be_bytes());
    body.extend_from_slice(&exts);

    let mut hs = Vec::new();
    hs.push(0x01);
    let blen = body.len();
    hs.push((blen >> 16) as u8);
    hs.push((blen >> 8) as u8);
    hs.push(blen as u8);
    hs.extend_from_slice(&body);

    let mut rec = Vec::new();
    rec.extend_from_slice(&[0x16, 0x03, 0x01]);
    rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
    rec.extend_from_slice(&hs);
    rec
}

fn tls_error_label(code: &str) -> String {
    match code {
        "timeout" => "TIMEOUT".into(),
        "reset" => "TCP RST".into(),
        "eof" => "EOF".into(),
        "refused" => "REFUSED".into(),
        "dns_fail" => "DNS FAIL".into(),
        "proxy_error" => "PROXY ERR".into(),
        other => other.to_uppercase(),
    }
}

fn alert_label(desc: u8) -> String {
    match desc {
        0 => "TLS ALERT close_notify".into(),
        40 => "TLS ALERT handshake_failure".into(),
        42 => "TLS ALERT bad_certificate".into(),
        47 => "TLS ALERT illegal_parameter".into(),
        50 => "TLS ALERT decode_error".into(),
        51 => "TLS ALERT decrypt_error".into(),
        70 => "TLS ALERT protocol_version".into(),
        80 => "TLS ALERT internal_error".into(),
        86 => "TLS ALERT inappropriate_fallback".into(),
        109 => "TLS ALERT missing_extension".into(),
        112 => "TLS ALERT unrecognized_name".into(),
        116 => "TLS ALERT certificate_required".into(),
        120 => "TLS ALERT no_application_protocol".into(),
        other => format!("TLS ALERT {other}"),
    }
}

enum TlsProbe {
    Ok,
    Alert(String),
    InjectedHttp,
    Unexpected(String),
}

fn probe_tls(
    host: &str,
    port: u16,
    connect_host: &str,
    tls13: bool,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> Result<TlsProbe, String> {
    let mut stream = dial(connect_host, port, cfg.connect_timeout, cfg.ipv6, proxy)?;
    let _ = stream.set_read_timeout(Some(cfg.read_timeout));
    let _ = stream.set_write_timeout(Some(cfg.connect_timeout));
    let hello = build_client_hello(host, tls13);
    stream.write_all(&hello).map_err(|e| io_kind_code(&e))?;
    let mut hdr = [0u8; 5];
    match stream.read_exact(&mut hdr) {
        Ok(()) => {}
        Err(e) => return Err(io_kind_code(&e)),
    }
    let rtype = hdr[0];
    let rlen = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
    let mut payload = vec![0u8; rlen.min(32 * 1024)];
    if !payload.is_empty() {
        stream
            .read_exact(&mut payload)
            .map_err(|e| io_kind_code(&e))?;
    }
    if rtype == 21 {
        let desc = payload.get(1).copied().unwrap_or(0);
        return Ok(TlsProbe::Alert(alert_label(desc)));
    }
    if rtype == 22 && !payload.is_empty() && (payload[0] == 2 || payload[0] == 6) {
        // Parse ServerHello / HelloRetryRequest for supported_versions.
        let mut selected: Option<u16> = None;
        let mut p = 4; // handshake header
        if payload.len() >= p + 2 + 32 {
            let legacy = u16::from_be_bytes([payload[p], payload[p + 1]]);
            selected = Some(legacy);
            p += 2 + 32;
            if p >= payload.len() {
                return Ok(TlsProbe::Ok);
            }
            let sid_len = payload[p] as usize;
            p += 1 + sid_len;
            if p + 3 > payload.len() {
                return Ok(TlsProbe::Ok);
            }
            p += 2; // cipher suite
            p += 1; // compression
            if p + 2 <= payload.len() {
                let ext_len = u16::from_be_bytes([payload[p], payload[p + 1]]) as usize;
                p += 2;
                let end = (p + ext_len).min(payload.len());
                while p + 4 <= end {
                    let et = u16::from_be_bytes([payload[p], payload[p + 1]]);
                    let el = u16::from_be_bytes([payload[p + 2], payload[p + 3]]) as usize;
                    p += 4;
                    if p + el > end {
                        break;
                    }
                    if et == 0x002b && el >= 2 {
                        selected = Some(u16::from_be_bytes([payload[p], payload[p + 1]]));
                    }
                    p += el;
                }
            }
        }
        if tls13 {
            if selected == Some(0x0304) {
                return Ok(TlsProbe::Ok);
            }
            return Ok(TlsProbe::Unexpected(format!(
                "TLS1.2 response (0x{:04x})",
                selected.unwrap_or(0)
            )));
        } else if selected == Some(0x0303) || selected == Some(0x0302) || selected == Some(0x0301) {
            return Ok(TlsProbe::Ok);
        }
        return Ok(TlsProbe::Unexpected(format!(
            "unexpected version 0x{:04x}",
            selected.unwrap_or(0)
        )));
    }
    if rtype == 23 || payload.starts_with(b"HTTP/") {
        return Ok(TlsProbe::InjectedHttp);
    }
    Ok(TlsProbe::Unexpected(format!("TLS record {rtype}")))
}

fn probe_http(
    host: &str,
    connect_host: &str,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> Result<String, String> {
    let mut stream = dial(connect_host, 80, cfg.connect_timeout, cfg.ipv6, proxy)?;
    let _ = stream.set_read_timeout(Some(cfg.read_timeout));
    let _ = stream.set_write_timeout(Some(cfg.connect_timeout));
    let req = format!(
        "GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {USER_AGENT}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).map_err(|e| io_kind_code(&e))?;
    let mut buf = [0u8; 1024];
    let n = stream.read(&mut buf).map_err(|e| io_kind_code(&e))?;
    if n == 0 {
        return Err("EOF".into());
    }
    let text = String::from_utf8_lossy(&buf[..n]);
    if let Some(line) = text.lines().next() {
        if line.starts_with("HTTP/") {
            let code = line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            if (200..400).contains(&code) {
                return Ok("OK".into());
            }
            if code == 403 || code == 451 || code == 407 || code == 503 {
                return Ok(format!("BLOCKED {code}"));
            }
            return Ok(format!("HTTP {code}"));
        }
    }
    Ok("INJECTED".into())
}

// ===================== parallel helper =====================

fn parallel_map<T, R, F>(
    items: &[T],
    concurrency: usize,
    cancel: &AtomicBool,
    f: F,
    on_done: &(dyn Fn(usize, usize) + Sync),
) -> Vec<Option<R>>
where
    T: Sync,
    R: Send,
    F: Fn(&T, usize) -> R + Sync,
{
    let total = items.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..total).map(|_| None).collect());
    let workers = concurrency.clamp(1, 200).min(total.max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= total {
                    break;
                }
                let r = f(&items[i], i);
                {
                    let mut guard = results.lock().unwrap_or_else(|e| e.into_inner());
                    guard[i] = Some(r);
                }
                let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                on_done(d, total);
            });
        }
    });
    results.into_inner().unwrap_or_else(|e| e.into_inner())
}

// ===================== test 0: network info =====================

fn run_net_info(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> NetInfo {
    upd(NativeUpdate::Progress {
        test: 0,
        done: 0,
        total: 3,
        label: "Network".into(),
    });
    let mut info = NetInfo::default();
    let (tx4, rx4) = std::sync::mpsc::channel();
    let (tx6, rx6) = std::sync::mpsc::channel();
    let ct = cfg.connect_timeout;
    let rt = cfg.read_timeout;
    std::thread::scope(|s| {
        let tx4 = tx4.clone();
        s.spawn(move || {
            let mut ip = None;
            for url in ["https://api.ipify.org", "https://api4.ipify.org", "https://v4.ident.me"] {
                if let Some(t) = winhttp_get_text(url, ct, rt) {
                    if t.contains('.') && !t.contains(':') && t.len() < 64 {
                        ip = Some(t);
                        break;
                    }
                }
            }
            let _ = tx4.send(ip);
        });
        let tx6 = tx6.clone();
        s.spawn(move || {
            let mut ip = None;
            for url in ["https://api64.ipify.org", "https://v6.ident.me", "https://icanhazip.com"] {
                if let Some(t) = winhttp_get_text(url, ct, rt) {
                    if t.contains(':') && t.len() < 64 {
                        ip = Some(t);
                        break;
                    }
                }
            }
            let _ = tx6.send(ip);
        });
        upd(NativeUpdate::Progress {
            test: 0,
            done: 1,
            total: 3,
            label: "Network".into(),
        });
        let dns = detect_system_dns();
        upd(NativeUpdate::Progress {
            test: 0,
            done: 2,
            total: 3,
            label: "Network".into(),
        });
        let bypass = detect_bypass_tools();
        info.dns = dns;
        info.bypass = bypass;
    });
    info.ipv4 = rx4.try_recv().ok().flatten();
    info.ipv6 = rx6.try_recv().ok().flatten();
    if cancel.load(Ordering::Relaxed) {
        return info;
    }
    upd(NativeUpdate::Progress {
        test: 0,
        done: 3,
        total: 3,
        label: "Network".into(),
    });
    info
}

fn detect_system_dns() -> Vec<String> {
    // iphlpapi FIXED_INFO layout (GetNetworkParams) instead of spawning
    // PowerShell `Get-DnsClientServerAddress`.
    #[repr(C)]
    struct IpAddrString {
        next: *mut IpAddrString,
        ip: [u8; 16],
        mask: [u8; 16],
        context: u32,
    }
    #[repr(C)]
    struct FixedInfo {
        host_name: [u8; 132],
        domain_name: [u8; 132],
        current_dns: *mut IpAddrString,
        dns_list: IpAddrString,
        node_type: u32,
        scope_id: [u8; 260],
        enable_routing: u32,
        enable_proxy: u32,
        enable_dns: u32,
    }
    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetNetworkParams(info: *mut u8, size: *mut u32) -> u32;
    }
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    let mut size: u32 = 0;
    let mut rc = unsafe { GetNetworkParams(std::ptr::null_mut(), &mut size) };
    if rc != ERROR_BUFFER_OVERFLOW || size == 0 {
        return Vec::new();
    }
    let mut buf: Vec<u8> = Vec::new();
    for _ in 0..4 {
        buf.resize(size as usize, 0);
        rc = unsafe { GetNetworkParams(buf.as_mut_ptr(), &mut size) };
        if rc == 0 {
            break;
        }
        if rc != ERROR_BUFFER_OVERFLOW {
            return Vec::new();
        }
    }
    if rc != 0 || buf.len() < std::mem::size_of::<FixedInfo>() {
        return Vec::new();
    }
    let info = unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const FixedInfo) };
    let mut out_v: Vec<String> = Vec::new();
    let mut push = |addr: &IpAddrString| {
        let ip = Ipv4Addr::new(addr.ip[0], addr.ip[1], addr.ip[2], addr.ip[3]);
        let s = ip.to_string();
        if !out_v.contains(&s) {
            out_v.push(s);
        }
    };
    push(&info.dns_list);
    let mut cur = info.current_dns;
    let mut guard = 0;
    while !cur.is_null() && guard < 64 {
        unsafe {
            push(&*cur);
            cur = (*cur).next;
        }
        guard += 1;
    }
    out_v
}

/// Processes of VPN / proxy / other bypass tools recognised by the DPI
/// detector. Shared with the diagnostics page to list matching processes.
pub(crate) const BYPASS_TOOLS: &[(&str, &[&str])] = &[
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

fn detect_bypass_tools() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for p in core::list_processes() {
        let first = p.name.trim().to_lowercase();
        if first.is_empty() {
            continue;
        }
        let base = first.strip_suffix(".exe").unwrap_or(&first).to_string();
        names.push(base);
    }
    let mut found = Vec::new();
    for (tool, patterns) in BYPASS_TOOLS {
        if patterns.iter().any(|p| names.iter().any(|n| n == p)) {
            found.push((*tool).to_string());
        }
    }
    found
}

// ===================== test 1: DNS availability =====================

const DNS_UDP_SERVERS: &[(&str, &str)] = &[
    ("8.8.8.8", "Google"),
    ("1.1.1.1", "Cloudflare"),
    ("9.9.9.9", "Quad9"),
    ("94.140.14.14", "AdGuard"),
    ("77.88.8.8", "Yandex"),
    ("208.67.222.222", "OpenDNS"),
    ("223.5.5.5", "Alibaba"),
    ("185.222.222.222", "DNS.SB"),
];
const DNS_DOH_SERVERS: &[(&str, &str)] = &[
    ("https://cloudflare-dns.com/dns-query", "Cloudflare"),
    ("https://dns.google/dns-query", "Google"),
    ("https://dns.adguard-dns.com/dns-query", "AdGuard"),
    ("https://dns.quad9.net/dns-query", "Quad9"),
    ("https://common.dot.dns.yandex.net/dns-query", "Yandex"),
    ("https://dns.sb/dns-query", "DNS.SB"),
    ("https://dns.nextdns.io/dns-query", "NextDNS"),
    ("https://doh.opendns.com/dns-query", "OpenDNS"),
];
const DNS_DOT_SERVERS: &[(&str, &str)] = &[
    ("1.1.1.1", "Cloudflare"),
    ("8.8.8.8", "Google"),
    ("9.9.9.9", "Quad9"),
    ("dns.google", "Google DNS"),
    ("dns.adguard-dns.com", "AdGuard"),
    ("dns.quad9.net", "Quad9 TLS"),
    ("common.dot.dns.yandex.net", "Yandex"),
];

fn run_dns_availability(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> DnsSummary {
    let mut sum = DnsSummary::default();
    let timeout = cfg.read_timeout.min(Duration::from_secs(6)).max(Duration::from_secs(2));
    let query = build_dns_query("vk.ru", 1);
    let doh_body = build_dns_query("vk.ru", 1);

    // UDP
    upd(NativeUpdate::Stage(StageCode::DnsUdp));
    let udp_results = parallel_map(
        DNS_UDP_SERVERS,
        cfg.concurrency.min(12),
        cancel,
        |(ip, _name), _| {
            match udp_dns_query(ip, 53, &query, timeout) {
                Ok(r) if r.rcode == 0 && !r.answers.is_empty() => Ok(r.answers),
                Ok(r) => Err(if r.rcode == 0 { "NO ANSWER".into() } else { format!("RCODE {}", r.rcode) }),
                Err(e) => Err(tls_error_label(&e)),
            }
        },
        &|d, t| {
            upd(NativeUpdate::Progress {
                test: 1,
                done: d,
                total: t,
                label: "DNS UDP".into(),
            })
        },
    );
    sum.udp_total = DNS_UDP_SERVERS.len();
    for ((ip, name), res) in DNS_UDP_SERVERS.iter().zip(udp_results) {
        let (ok, detail) = match res.unwrap_or_else(|| Err("CANCELLED".into())) {
            Ok(ips) => {
                sum.udp_ok += 1;
                (true, ips.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", "))
            }
            Err(e) => (false, e),
        };
        sum.rows.push(DnsRow {
            kind: "UDP".into(),
            name: (*name).into(),
            target: format!("{ip}:53"),
            ok,
            detail,
        });
    }

    // DoH
    upd(NativeUpdate::Stage(StageCode::DnsDoh));
    let doh_results = parallel_map(
        DNS_DOH_SERVERS,
        cfg.concurrency.min(10),
        cancel,
        |(url, _name), _| {
            let res = winhttp_request(
                "POST",
                url,
                Some("Content-Type: application/dns-message\r\nAccept: application/dns-message"),
                Some(&doh_body),
                cfg.connect_timeout.min(Duration::from_secs(6)),
                timeout,
            );
            match res {
                Ok((200, body)) => match parse_dns_response(&body) {
                    Some(parsed) if parsed.rcode == 0 && !parsed.answers.is_empty() => Ok(()),
                    Some(parsed) => Err(format!("RCODE {}", parsed.rcode)),
                    None => Err("BAD RESPONSE".into()),
                },
                Ok((code, _)) => Err(format!("HTTP {code}")),
                Err(e) => {
                    if e.starts_with("winhttp") {
                        Err("TIMEOUT/ERR".into())
                    } else {
                        Err(e.to_uppercase())
                    }
                }
            }
        },
        &|d, t| {
            upd(NativeUpdate::Progress {
                test: 1,
                done: d,
                total: t,
                label: "DNS DoH".into(),
            })
        },
    );
    sum.doh_total = DNS_DOH_SERVERS.len();
    for ((url, name), res) in DNS_DOH_SERVERS.iter().zip(doh_results) {
        let (ok, detail) = match res.unwrap_or_else(|| Err("TIMEOUT".into())) {
            Ok(()) => {
                sum.doh_ok += 1;
                (true, String::new())
            }
            Err(e) => (false, e),
        };
        sum.rows.push(DnsRow {
            kind: "DoH".into(),
            name: (*name).into(),
            target: (*url).into(),
            ok,
            detail,
        });
    }

    // DoT
    upd(NativeUpdate::Stage(StageCode::DnsDot));
    let dot_query = build_dns_query("vk.ru", 1);
    let dot_results = parallel_map(
        DNS_DOT_SERVERS,
        cfg.concurrency.min(8),
        cancel,
        |(host, _name), _| {
            let stream = dial(host, 853, cfg.connect_timeout, cfg.ipv6, None)?;
            let tls = TlsStream::connect(stream, host, false, cfg.connect_timeout)?;
            let mut msg = Vec::with_capacity(2 + dot_query.len());
            msg.extend_from_slice(&(dot_query.len() as u16).to_be_bytes());
            msg.extend_from_slice(&dot_query);
            tls.write_all_encrypted(&msg).map_err(|e| io_kind_code(&e))?;
            let mut len_buf = [0u8; 2];
            tls.read_exact_plain(&mut len_buf).map_err(|e| io_kind_code(&e))?;
            let len = u16::from_be_bytes(len_buf) as usize;
            let mut resp = vec![0u8; len.min(4096)];
            tls.read_exact_plain(&mut resp).map_err(|e| io_kind_code(&e))?;
            match parse_dns_response(&resp) {
                Some(parsed) if parsed.rcode == 0 && !parsed.answers.is_empty() => Ok(()),
                Some(parsed) => Err(format!("RCODE {}", parsed.rcode)),
                None => Err("BAD RESPONSE".into()),
            }
        },
        &|d, t| {
            upd(NativeUpdate::Progress {
                test: 1,
                done: d,
                total: t,
                label: "DNS DoT".into(),
            })
        },
    );
    sum.dot_total = DNS_DOT_SERVERS.len();
    for ((host, name), res) in DNS_DOT_SERVERS.iter().zip(dot_results) {
        let (ok, detail) = match res.unwrap_or_else(|| Err("TIMEOUT".into())) {
            Ok(()) => {
                sum.dot_ok += 1;
                (true, String::new())
            }
            Err(e) => (false, e),
        };
        sum.rows.push(DnsRow {
            kind: "DoT".into(),
            name: (*name).into(),
            target: format!("{host}:853"),
            ok,
            detail,
        });
    }

    // Fake/stub answer detection over UDP for a censored domain.
    if !cancel.load(Ordering::Relaxed) {
        upd(NativeUpdate::Stage(StageCode::DnsHijack));
        let probe = build_dns_query("rutor.info", 1);
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (ip, name) in DNS_UDP_SERVERS.iter().take(5) {
            if let Ok(r) = udp_dns_query(ip, 53, &probe, timeout) {
                for a in r.answers {
                    if let Some(kind) = is_fake_ip(a) {
                        let note = format!(
                            "{} → {} ({})",
                            name,
                            a,
                            if kind == "fakeip" { "fake-ip" } else { "локальный/заглушка" }
                        );
                        if !sum.hijack.contains(&note) {
                            sum.hijack.push(note);
                        }
                    } else {
                        *seen.entry(a.to_string()).or_insert(0) += 1;
                    }
                }
            }
        }
        // Ignore normal CDN spread; only report another resolver if it returns
        // a CGNAT/private/zero address (handled above).
        let _ = seen;
    }
    sum
}

// ===================== test 2: domains =====================

fn clean_domain(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(pos) = s.find("://") {
        s = s[pos + 3..].to_string();
    }
    let s = s.split('/').next().unwrap_or("").to_string();
    let s = s.split('?').next().unwrap_or("").to_string();
    let s = match s.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => h.to_string(),
        _ => s,
    };
    s.trim().trim_matches('.').to_ascii_lowercase()
}

fn run_domains_test(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> DomainsSummary {
    let mut list: Vec<String> = cfg
        .domains
        .iter()
        .map(|d| clean_domain(d))
        .filter(|d| !d.is_empty() && d.contains('.'))
        .collect();
    if list.is_empty() {
        list = DEFAULT_DOMAINS
            .lines()
            .map(clean_domain)
            .filter(|d| !d.is_empty())
            .collect();
    }
    list.dedup();
    let proxy = cfg.proxy.as_deref().and_then(parse_proxy);
    let proxy_ref = proxy.as_ref();
    let total = list.len();
    let mut rows: Vec<DomainRow> = (0..total)
        .map(|i| DomainRow {
            domain: list[i].clone(),
            ip: "-".into(),
            http: "-".into(),
            tls12: "-".into(),
            tls13: "-".into(),
        })
        .collect();

    // Phase 0: DNS resolution + fake-IP check.
    upd(NativeUpdate::Stage(StageCode::DomainsResolve));
    let mut resolved: Vec<Result<Vec<IpAddr>, String>> = Vec::with_capacity(total);
    for (i, d) in list.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            resolved.push(Err("CANCELLED".into()));
            continue;
        }
        let addrs = resolve_addrs(d, 443, cfg.ipv6);
        if addrs.is_empty() {
            rows[i].http = "DNS FAIL".into();
            rows[i].tls12 = "DNS FAIL".into();
            rows[i].tls13 = "DNS FAIL".into();
            resolved.push(Err("DNS FAIL".into()));
        } else {
            let ips: Vec<IpAddr> = addrs.into_iter().map(|a| a.ip()).collect();
            let first = ips[0];
            rows[i].ip = match is_fake_ip(first) {
                Some("fakeip") => format!("{first} (DNS FAKE)"),
                Some(_) => format!("{first} (LOCAL IP)"),
                None => first.to_string(),
            };
            resolved.push(Ok(ips));
        }
        upd(NativeUpdate::Progress {
            test: 2,
            done: i + 1,
            total,
            label: "DNS".into(),
        });
    }

    for phase in [DomainPhase::Tls13, DomainPhase::Tls12, DomainPhase::Http] {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        run_domain_phase(cfg, cancel, upd, &list, &resolved, &mut rows, phase, proxy_ref);
    }

    let mut summary = DomainsSummary {
        total,
        rows,
        ..Default::default()
    };
    for r in &summary.rows {
        if r.http == "OK" {
            summary.http_ok += 1;
        }
        if r.tls12 == "OK" {
            summary.tls12_ok += 1;
        }
        if r.tls13 == "OK" {
            summary.tls13_ok += 1;
        }
        let bad = |s: &str| -> bool {
            s.contains("ALERT")
                || s.contains("TIMEOUT")
                || s.contains("TCP RST")
                || s.contains("BLOCKED")
                || s.contains("EOF")
                || s.contains("INJECTED")
                || s == "DNS FAIL"
        };
        if bad(&r.http) || bad(&r.tls12) || bad(&r.tls13) {
            summary.blocked += 1;
        }
    }
    summary
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DomainPhase {
    Tls13,
    Tls12,
    Http,
}

fn run_domain_phase(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
    list: &[String],
    resolved: &[Result<Vec<IpAddr>, String>],
    rows: &mut [DomainRow],
    phase: DomainPhase,
    proxy: Option<&ProxyCfg>,
) {
    let total = list.len();
    if total == 0 || cancel.load(Ordering::Relaxed) {
        return;
    }
    let (stage, label) = match phase {
        DomainPhase::Tls13 => (StageCode::DomainsTls13, "TLS 1.3"),
        DomainPhase::Tls12 => (StageCode::DomainsTls12, "TLS 1.2"),
        DomainPhase::Http => (StageCode::DomainsHttp, "HTTP"),
    };
    upd(NativeUpdate::Stage(stage));
    let indices: Vec<usize> = (0..total).collect();
    let results = parallel_map(
        &indices,
        cfg.concurrency,
        cancel,
        |&i, _| {
            let ips = match &resolved[i] {
                Ok(v) if !v.is_empty() => v,
                _ => return "DNS FAIL".to_string(),
            };
            let host = &list[i];
            let ip = ips[0];
            let connect_host = if proxy.is_some() {
                host.clone()
            } else {
                ip.to_string()
            };
            match phase {
                DomainPhase::Tls13 => match probe_tls(host, 443, &connect_host, true, cfg, proxy) {
                    Ok(TlsProbe::Ok) => "OK".into(),
                    Ok(TlsProbe::Alert(a)) => a,
                    Ok(TlsProbe::InjectedHttp) => "INJECTED HTTP".into(),
                    Ok(TlsProbe::Unexpected(u)) => u,
                    Err(e) => tls_error_label(&e),
                },
                DomainPhase::Tls12 => match probe_tls(host, 443, &connect_host, false, cfg, proxy) {
                    Ok(TlsProbe::Ok) => "OK".into(),
                    Ok(TlsProbe::Alert(a)) => a,
                    Ok(TlsProbe::InjectedHttp) => "INJECTED HTTP".into(),
                    Ok(TlsProbe::Unexpected(u)) => u,
                    Err(e) => tls_error_label(&e),
                },
                DomainPhase::Http => match probe_http(host, &connect_host, cfg, proxy) {
                    Ok(s) => s,
                    Err(e) => tls_error_label(&e),
                },
            }
        },
        &|d, t| {
            upd(NativeUpdate::Progress {
                test: 2,
                done: d,
                total: t,
                label: label.into(),
            })
        },
    );
    for (i, r) in results.into_iter().enumerate() {
        let v = r.unwrap_or_else(|| "-".into());
        match phase {
            DomainPhase::Tls13 => rows[i].tls13 = v,
            DomainPhase::Tls12 => rows[i].tls12 = v,
            DomainPhase::Http => rows[i].http = v,
        }
    }
}
// ===================== test 3: TCP 16-20KB =====================

#[derive(Clone, Debug)]
struct TcpItem {
    id: String,
    asn: String,
    provider: String,
    ip: String,
    port: u16,
    sni: String,
}

fn parse_tcp_items() -> Vec<TcpItem> {
    let mut out = Vec::new();
    let Ok(root) = crate::tgproxy::parse_json(TCP16_JSON) else {
        return out;
    };
    let arr = match root {
        Json::Arr(a) => a,
        _ => return out,
    };
    let get = |v: &Json, k: &str| -> String {
        match v {
            Json::Obj(items) => items
                .iter()
                .find(|(key, _)| key == k)
                .and_then(|(_, val)| match val {
                    Json::Str(s) => Some(s.clone()),
                    Json::Num(n) => Some(n.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            _ => String::new(),
        }
    };
    for item in arr {
        let ip = get(&item, "ip");
        if ip.is_empty() {
            continue;
        }
        let port = get(&item, "port").parse::<u16>().unwrap_or(443);
        let sni_raw = get(&item, "sni");
        let sni = if port == 80 {
            String::new()
        } else if sni_raw.is_empty() && item_has_sni_empty(&item) {
            String::new()
        } else if sni_raw.is_empty() {
            "example.com".into()
        } else {
            sni_raw
        };
        out.push(TcpItem {
            id: get(&item, "id"),
            asn: get(&item, "asn"),
            provider: get(&item, "provider"),
            ip,
            port,
            sni,
        });
    }
    out
}

fn item_has_sni_empty(item: &Json) -> bool {
    match item {
        Json::Obj(items) => items
            .iter()
            .find(|(k, _)| k == "sni")
            .map(|(_, v)| matches!(v, Json::Str(s) if s.is_empty()))
            .unwrap_or(false),
        _ => false,
    }
}

fn read_http_response_head_plain(stream: &mut RawStream, buf: &mut Vec<u8>) -> Result<usize, String> {
    buf.clear();
    let mut tmp = [0u8; 1024];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        let n = stream.read(&mut tmp).map_err(|e| io_kind_code(&e))?;
        if n == 0 {
            return Err("EOF".into());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(pos + 4);
        }
        if buf.len() > 64 * 1024 {
            return Err("BAD RESPONSE".into());
        }
    }
    Err("TIMEOUT".into())
}

fn read_http_response_head_tls(tls: &TlsStream, buf: &mut Vec<u8>) -> Result<usize, String> {
    buf.clear();
    let mut tmp = [0u8; 1024];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        let n = tls.read_plain(&mut tmp).map_err(|e| io_kind_code(&e))?;
        if n == 0 {
            return Err("EOF".into());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(pos + 4);
        }
        if buf.len() > 64 * 1024 {
            return Err("BAD RESPONSE".into());
        }
    }
    Err("TIMEOUT".into())
}

fn rand_pad(len: usize) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        ^ ((std::process::id() as u64) << 16);
    let mut s = String::with_capacity(len);
    for _ in 0..len {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        s.push(CHARS[((seed >> 33) as usize) % CHARS.len()] as char);
    }
    s
}

fn probe_tcp16(
    ip: &str,
    port: u16,
    sni: &str,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> (String, String) {
    let timed = Instant::now();
    let mut stream = match dial(ip, port, cfg.connect_timeout, false, proxy) {
        Ok(s) => s,
        Err(e) => return ("NO".into(), tls_error_label(&e)),
    };
    let _ = stream.set_read_timeout(Some(cfg.read_timeout));
    let _ = stream.set_write_timeout(Some(cfg.connect_timeout));
    let use_tls = port == 443;
    if use_tls {
        let sni_use = if sni.is_empty() { "example.com" } else { sni };
        let tls = match TlsStream::connect(stream, sni_use, true, cfg.connect_timeout) {
            Ok(t) => t,
            Err(e) => return ("NO".into(), tls_error_label(&e)),
        };
        tls.set_timeouts(cfg.read_timeout, cfg.connect_timeout);
        let mut resp = Vec::new();
        let chunks = 10usize;
        let chunk_size = 4000usize;
        let min_detect_chunk = 3usize;
        for i in 0..chunks {
            let mut req = format!(
                "HEAD / HTTP/1.1\r\nHost: {sni_use}\r\nUser-Agent: {USER_AGENT}\r\nConnection: keep-alive\r\n"
            );
            if i > 0 {
                req.push_str("X-Pad: ");
                req.push_str(&rand_pad(chunk_size));
                req.push_str("\r\n");
            }
            req.push_str("\r\n");
            if let Err(e) = tls.write_all_encrypted(req.as_bytes()) {
                let code = io_kind_code(&e);
                if i == 0 {
                    return ("NO".into(), tls_error_label(&code));
                }
                if i < min_detect_chunk {
                    return ("YES".into(), format!("{} (short)", tls_error_label(&code)));
                }
                return (
                    "YES".into(),
                    format!("DETECTED: {} at {}KB", tls_error_label(&code), i * chunk_size / 1024),
                );
            }
            match read_http_response_head_tls(&tls, &mut resp) {
                Ok(_) => {}
                Err(e) => {
                    if i == 0 {
                        return ("NO".into(), tls_error_label(&e));
                    }
                    if i < min_detect_chunk {
                        return ("YES".into(), format!("{} (short)", tls_error_label(&e)));
                    }
                    return (
                        "YES".into(),
                        format!("DETECTED: {} at {}KB", tls_error_label(&e), i * chunk_size / 1024),
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = resp;
        return ("YES".into(), format!("OK ({:.1}s)", timed.elapsed().as_secs_f64()));
    } else {
        let host_hdr = if sni.is_empty() { "example.com" } else { sni };
        let mut resp = Vec::new();
        let chunks = 10usize;
        let chunk_size = 4000usize;
        let min_detect_chunk = 3usize;
        for i in 0..chunks {
            let mut req = format!(
                "HEAD / HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: {USER_AGENT}\r\nConnection: keep-alive\r\n"
            );
            if i > 0 {
                req.push_str("X-Pad: ");
                req.push_str(&rand_pad(chunk_size));
                req.push_str("\r\n");
            }
            req.push_str("\r\n");
            if let Err(e) = stream.write_all(req.as_bytes()) {
                let code = io_kind_code(&e);
                if i == 0 {
                    return ("NO".into(), tls_error_label(&code));
                }
                if i < min_detect_chunk {
                    return ("YES".into(), tls_error_label(&code));
                }
                return (
                    "YES".into(),
                    format!("DETECTED: {} at {}KB", tls_error_label(&code), i * chunk_size / 1024),
                );
            }
            if let Err(e) = read_http_response_head_plain(&mut stream, &mut resp) {
                if i == 0 {
                    return ("NO".into(), tls_error_label(&e));
                }
                if i < min_detect_chunk {
                    return ("YES".into(), tls_error_label(&e));
                }
                return (
                    "YES".into(),
                    format!("DETECTED: {} at {}KB", tls_error_label(&e), i * chunk_size / 1024),
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        return ("YES".into(), format!("OK ({:.1}s)", timed.elapsed().as_secs_f64()));
    }
}

fn run_tcp16_test(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> Tcp16Summary {
    let started = Instant::now();
    let items = parse_tcp_items();
    let proxy = cfg.proxy.as_deref().and_then(parse_proxy);
    let proxy_ref = proxy.as_ref();
    upd(NativeUpdate::Stage(StageCode::Tcp16));
    let results = parallel_map(
        &items,
        cfg.concurrency,
        cancel,
        |item, _| probe_tcp16(&item.ip, item.port, &item.sni, cfg, proxy_ref),
        &|d, t| {
            upd(NativeUpdate::Progress {
                test: 3,
                done: d,
                total: t,
                label: "TCP 16-20KB".into(),
            })
        },
    );
    let mut rows = Vec::new();
    for (item, res) in items.iter().zip(results) {
        let (alive, status_detail) = match res {
            Some((a, d)) => (a, d),
            None => ("NO".into(), "CANCELLED".into()),
        };
        let status = if status_detail.starts_with("DETECTED") {
            "DETECTED".to_string()
        } else if alive == "NO" {
            "NO".to_string()
        } else {
            status_detail.clone()
        };
        rows.push(Tcp16Row {
            id: item.id.clone(),
            asn: {
                let a = item.asn.trim().trim_end_matches('☆');
                if a.is_empty() {
                    "-".into()
                } else if a.to_uppercase().starts_with("AS") {
                    a.to_uppercase()
                } else {
                    format!("AS{a}")
                }
            },
            provider: item.provider.clone(),
            ip: item.ip.clone(),
            port: item.port,
            status,
            detail: format!("{} | {:.1}s", status_detail, started.elapsed().as_secs_f64()),
        });
    }
    // Group/sort like upstream: most frequent providers first.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for r in &rows {
        let group = r
            .provider
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        *counts.entry(group).or_insert(0) += 1;
    }
    rows.sort_by(|a, b| {
        let ga = a.provider.split_whitespace().next().unwrap_or("").to_string();
        let gb = b.provider.split_whitespace().next().unwrap_or("").to_string();
        let ca = counts.get(&ga).copied().unwrap_or(0);
        let cb = counts.get(&gb).copied().unwrap_or(0);
        cb.cmp(&ca)
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.id.cmp(&b.id))
    });
    let ok = rows.iter().filter(|r| r.status.starts_with("OK")).count();
    let blocked = rows
        .iter()
        .filter(|r| r.status == "DETECTED" || r.detail.contains("DETECTED"))
        .count();
    let mixed = 0usize;
    Tcp16Summary {
        total: rows.len(),
        ok,
        blocked,
        mixed,
        elapsed_ms: started.elapsed().as_millis() as u64,
        rows,
    }
}

// ===================== test 4: whitelist SNI =====================

/// One SNI candidate: a full 10-chunk TCP 16–20 KB probe with an overall
/// per-candidate time budget. Any error or timeout rejects the candidate;
/// only a complete run without DPI detection counts as working.
fn probe_sni_candidate(
    ip: &str,
    sni: &str,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> bool {
    const BUDGET: Duration = Duration::from_millis(2000);
    let budget = cfg
        .connect_timeout
        .min(BUDGET)
        .max(Duration::from_millis(900));
    let started = Instant::now();
    let remaining = || {
        budget
            .saturating_sub(started.elapsed())
            .max(Duration::from_millis(120))
    };
    if started.elapsed() >= budget {
        return false;
    }
    let stream = match dial(ip, 443, remaining(), false, proxy) {
        Ok(s) => s,
        Err(_) => return false,
    };
    if started.elapsed() >= budget {
        return false;
    }
    let _ = stream.set_read_timeout(Some(remaining()));
    let _ = stream.set_write_timeout(Some(remaining()));
    let sni_use = if sni.is_empty() { "example.com" } else { sni };
    let tls = match TlsStream::connect(stream, sni_use, true, remaining()) {
        Ok(t) => t,
        Err(_) => return false,
    };
    let chunks = 10usize;
    let chunk_size = 4000usize;
    for i in 0..chunks {
        if started.elapsed() >= budget {
            return false;
        }
        let left = remaining();
        tls.set_timeouts(left, left);
        let mut req = format!(
            "HEAD / HTTP/1.1\r\nHost: {sni_use}\r\nUser-Agent: {USER_AGENT}\r\nConnection: keep-alive\r\n"
        );
        if i > 0 {
            req.push_str("X-Pad: ");
            req.push_str(&rand_pad(chunk_size));
            req.push_str("\r\n");
        }
        req.push_str("\r\n");
        if tls.write_all_encrypted(req.as_bytes()).is_err() {
            return false;
        }
        let mut resp = Vec::new();
        if read_http_response_head_tls(&tls, &mut resp).is_err() {
            return false;
        }
        if i + 1 < chunks {
            let left = budget.saturating_sub(started.elapsed());
            if left < Duration::from_millis(40) {
                return false;
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }
    started.elapsed() <= budget + Duration::from_millis(250)
}

fn run_sni_test(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
    tcp: Option<&Tcp16Summary>,
) -> SniSummary {
    let mut summary = SniSummary::default();
    let own_scan;
    let tcp_ref = match tcp {
        Some(t) if !t.rows.is_empty() => t,
        _ => {
            own_scan = run_tcp16_test(cfg, cancel, upd);
            &own_scan
        }
    };
    let mut asn_targets: HashMap<String, (String, String)> = HashMap::new();
    for r in &tcp_ref.rows {
        if r.port != 443 {
            continue;
        }
        let detected = r.status == "DETECTED" || r.detail.contains("DETECTED");
        if !detected {
            continue;
        }
        let asn = r.asn.clone();
        if asn == "-" || asn.is_empty() {
            continue;
        }
        asn_targets.entry(asn).or_insert((r.ip.clone(), r.id.clone()));
    }
    if asn_targets.is_empty() {
        return summary;
    }
    let whitelist: Vec<String> = WHITELIST_SNI
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if whitelist.is_empty() {
        return summary;
    }
    let proxy = cfg.proxy.as_deref().and_then(parse_proxy);
    let proxy_ref = proxy.as_ref();
    let mut groups: Vec<(String, (String, String))> = asn_targets.into_iter().collect();
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let group_count = groups.len();
    let whitelist_len = whitelist.len();
    let total_work = group_count.saturating_mul(whitelist_len).max(1);
    // Use the user's concurrency setting, but keep SNI screening at least at
    // 32 parallel probes (default 20 would make 188 candidates × blocked ASNs
    // needlessly slow); cap it to avoid excessive load.
    let batch_size = cfg.concurrency.clamp(1, 64).max(32);
    // SNI values that already worked for one blocked ASN are tried first for
    // the next ones; often this finds three working values in the first batch.
    let mut known_good: Vec<String> = Vec::new();
    for (gi, (asn, (ip, _id))) in groups.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        upd(NativeUpdate::Stage(StageCode::Sni {
            asn: asn.clone(),
            ip: ip.clone(),
        }));
        let mut found: Vec<String> = Vec::new();
        let mut ordered: Vec<String> = Vec::with_capacity(whitelist_len);
        for k in &known_good {
            if !ordered.contains(k) {
                ordered.push(k.clone());
            }
        }
        for w in &whitelist {
            if !ordered.contains(w) {
                ordered.push(w.clone());
            }
        }
        let base = gi.saturating_mul(whitelist_len);
        let mut checked_in_group = 0usize;
        for chunk in ordered.chunks(batch_size) {
            if cancel.load(Ordering::Relaxed) || found.len() >= 3 {
                break;
            }
            upd(NativeUpdate::Progress {
                test: 4,
                done: (base + checked_in_group).min(total_work),
                total: total_work,
                label: format!("SNI {asn}"),
            });
            let candidates: Vec<String> = chunk.to_vec();
            let results = parallel_map(
                &candidates,
                batch_size,
                cancel,
                |sni, _| {
                    if probe_sni_candidate(&ip, sni, cfg, proxy_ref) {
                        Some(sni.clone())
                    } else {
                        None
                    }
                },
                &|_d, _t| {},
            );
            for sni in results.into_iter().flatten().flatten() {
                if !found.contains(&sni) {
                    found.push(sni);
                    if found.len() >= 3 {
                        break;
                    }
                }
            }
            checked_in_group += candidates.len();
            summary.checked += candidates.len();
            upd(NativeUpdate::Progress {
                test: 4,
                done: (base + checked_in_group).min(total_work),
                total: total_work,
                label: format!("SNI {asn}"),
            });
        }
        for good in &found {
            if !known_good.contains(good) {
                known_good.push(good.clone());
            }
        }
        if !found.is_empty() {
            summary.groups.push(SniGroup {
                asn,
                ip,
                found,
            });
        }
    }
    summary
}
// ===================== test 5: Telegram =====================

const TELEGRAM_DCS: &[(&str, &str)] = &[
    ("149.154.175.53", "DC1"),
    ("149.154.167.51", "DC2"),
    ("149.154.175.100", "DC3"),
    ("149.154.167.91", "DC4"),
    ("91.108.56.130", "DC5"),
];

fn telegram_dc_ping(cfg: &NativeConfig, cancel: &AtomicBool) -> Vec<DcRow> {
    let proxy = cfg.proxy.as_deref().and_then(parse_proxy);
    let proxy_ref = proxy.as_ref();
    let rows = parallel_map(
        TELEGRAM_DCS,
        5,
        cancel,
        |(ip, name), _| {
            let t0 = Instant::now();
            let ok = dial(ip, 443, cfg.connect_timeout.min(Duration::from_secs(5)), false, proxy_ref).is_ok();
            DcRow {
                name: (*name).to_string(),
                ip: (*ip).to_string(),
                reachable: ok,
                ms: if ok { Some(t0.elapsed().as_millis()) } else { None },
            }
        },
        &|_d, _t| {},
    );
    rows.into_iter().flatten().collect()
}

fn telegram_download(
    _cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> TgSpeed {
    let url = "https://telegram.org/img/Telegram200million.png";
    let max_mb = 30.97f64;
    let max_bytes = (max_mb * 1024.0 * 1024.0) as u64;
    let stall_timeout = Duration::from_secs(10);
    let total_timeout = Duration::from_secs(60);
    let crash = || TgSpeed {
        status: "error".into(),
        ..Default::default()
    };
    let Ok((secure, host, port, path)) = parse_http_url(url) else {
        return crash();
    };
    let _ = secure;
    let agent = wide("ZapretDeck-DPI");
    let session = WinHandle(unsafe {
        WinHttpOpen(agent.as_ptr(), 1, std::ptr::null(), std::ptr::null(), 0)
    });
    if session.0.is_null() {
        return crash();
    }
    unsafe {
        WinHttpSetTimeouts(session.0, 8000, 8000, 8000, 10000);
    }
    let whost = wide(&host);
    let connect = WinHandle(unsafe { WinHttpConnect(session.0, whost.as_ptr(), port, 0) });
    if connect.0.is_null() {
        return crash();
    }
    let verb = wide("GET");
    let wpath = wide(&path);
    let req = WinHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            wpath.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x0080_0000,
        )
    });
    if req.0.is_null() {
        return crash();
    }
    let hdr = wide("Accept: */*\r\n");
    unsafe {
        WinHttpAddRequestHeaders(req.0, hdr.as_ptr(), u32::MAX, 0xA000_0000);
    }
    if unsafe { WinHttpSendRequest(req.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) } == 0 {
        return crash();
    }
    if unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) } == 0 {
        return crash();
    }
    let start = Instant::now();
    let mut last_data = Instant::now();
    let mut last_nonzero_sec = 0u64;
    let mut bytes = 0u64;
    let mut window_bytes = 0u64;
    let mut window_start = Instant::now();
    let mut peak_bps = 0.0f64;
    let mut buf = [0u8; 16384];
    let mut stalled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let elapsed = start.elapsed();
        if elapsed >= total_timeout || bytes >= max_bytes {
            break;
        }
        if last_data.elapsed() >= stall_timeout {
            stalled = true;
            break;
        }
        let mut avail: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) };
        if ok == 0 {
            if bytes > 0 {
                stalled = true;
            }
            break;
        }
        let read_len = avail.min(buf.len() as u32);
        if read_len == 0 {
            let ok = unsafe {
                WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut avail)
            };
            if ok == 0 || avail == 0 {
                break;
            }
        }
        let mut got: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut c_void,
                read_len.max(1),
                &mut got,
            )
        };
        if ok == 0 || got == 0 {
            break;
        }
        bytes += got as u64;
        window_bytes += got as u64;
        last_data = Instant::now();
        last_nonzero_sec = start.elapsed().as_secs();
        let w_elapsed = window_start.elapsed().as_secs_f64();
        if w_elapsed >= 1.0 {
            let bps = window_bytes as f64 / w_elapsed;
            if bps > peak_bps {
                peak_bps = bps;
            }
            let _ = upd(NativeUpdate::Progress {
                test: 5,
                done: bytes.min(max_bytes) as usize,
                total: max_bytes as usize,
                label: "Telegram download".into(),
            });
            window_bytes = 0;
            window_start = Instant::now();
        }
    }
    let duration = start.elapsed().as_secs_f64().max(0.001);
    let avg = bytes as f64 / duration;
    if window_bytes > 0 {
        let w_elapsed = window_start.elapsed().as_secs_f64().max(0.001);
        peak_bps = peak_bps.max(window_bytes as f64 / w_elapsed);
    }
    peak_bps = peak_bps.max(avg);
    let fully = bytes as f64 >= max_bytes as f64 * 0.98;
    let status = if bytes == 0 {
        "blocked"
    } else if fully {
        "ok"
    } else if stalled || last_data.elapsed() >= stall_timeout {
        "stalled"
    } else {
        "slow"
    };
    let _ = peak_bps;
    TgSpeed {
        status: status.into(),
        avg_bps: avg,
        bytes,
        duration_s: duration,
        drop_at_sec: if status == "stalled" {
            Some(last_nonzero_sec)
        } else {
            None
        },
    }
}

fn pseudo_random_chunk(seed: &mut u64, out: &mut [u8]) {
    for b in out.iter_mut() {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *b = (*seed >> 33) as u8;
    }
}

fn telegram_upload(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> TgSpeed {
    let upload_ip = "149.154.167.220";
    let upload_size = 10 * 1024 * 1024usize;
    let stall_timeout = Duration::from_secs(10);
    let total_timeout = Duration::from_secs(60);
    let proxy = cfg.proxy.as_deref().and_then(parse_proxy);
    let proxy_ref = proxy.as_ref();
    let stream = match dial(upload_ip, 443, cfg.connect_timeout, false, proxy_ref) {
        Ok(s) => s,
        Err(_) => {
            return TgSpeed {
                status: "blocked".into(),
                ..Default::default()
            }
        }
    };
    let tls = match TlsStream::connect(stream, upload_ip, true, cfg.connect_timeout) {
        Ok(t) => t,
        Err(_) => {
            return TgSpeed {
                status: "blocked".into(),
                ..Default::default()
            }
        }
    };
    tls.set_timeouts(stall_timeout, stall_timeout);
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: {upload_ip}\r\nContent-Type: application/octet-stream\r\nContent-Length: {upload_size}\r\nUser-Agent: {USER_AGENT}\r\nConnection: close\r\n\r\n"
    );
    let start = Instant::now();
    let mut sent = 0usize;
    let mut last_data = Instant::now();
    let mut last_nonzero_sec = 0u64;
    let mut window_start = Instant::now();
    let mut window_bytes = 0usize;
    let mut seed = 0x1234_5678_9ABC_DEF0u64 ^ (std::process::id() as u64);
    let mut failed = false;
    if tls.write_all_encrypted(head.as_bytes()).is_err() {
        failed = true;
    }
    let mut chunk = [0u8; 16384];
    while !failed && sent < upload_size {
        if cancel.load(Ordering::Relaxed) || start.elapsed() >= total_timeout {
            break;
        }
        if last_data.elapsed() >= stall_timeout {
            break;
        }
        pseudo_random_chunk(&mut seed, &mut chunk);
        let n = (upload_size - sent).min(chunk.len());
        match tls.write_all_encrypted(&chunk[..n]) {
            Ok(()) => {
                sent += n;
                window_bytes += n;
                last_data = Instant::now();
                last_nonzero_sec = start.elapsed().as_secs();
                if window_start.elapsed() >= Duration::from_secs(1) {
                    upd(NativeUpdate::Progress {
                        test: 5,
                        done: sent.min(upload_size),
                        total: upload_size,
                        label: "Telegram upload".into(),
                    });
                    window_bytes = 0;
                    window_start = Instant::now();
                }
            }
            Err(_) => {
                failed = true;
                break;
            }
        }
    }
    let _ = window_bytes;
    upd(NativeUpdate::Progress {
        test: 5,
        done: sent.min(upload_size),
        total: upload_size,
        label: "Telegram upload".into(),
    });
    let duration = start.elapsed().as_secs_f64().max(0.001);
    let avg = sent as f64 / duration;
    let fully = sent as f64 >= upload_size as f64 * 0.98;
    let status = if sent == 0 {
        "blocked"
    } else if fully {
        "ok"
    } else if failed || last_data.elapsed() >= stall_timeout {
        "stalled"
    } else {
        "slow"
    };
    TgSpeed {
        status: status.into(),
        avg_bps: avg,
        bytes: sent as u64,
        duration_s: duration,
        drop_at_sec: if status == "stalled" {
            Some(last_nonzero_sec)
        } else {
            None
        },
    }
}

fn run_telegram_test(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> TelegramSummary {
    upd(NativeUpdate::Stage(StageCode::Telegram));
    let mut summary = TelegramSummary::default();
    let dc_rows = telegram_dc_ping(cfg, cancel);
    summary.dc_total = dc_rows.len();
    summary.dc_ok = dc_rows.iter().filter(|d| d.reachable).count();
    summary.dc_rows = dc_rows;
    upd(NativeUpdate::Line(NativeEvent::TelegramDc {
        ok: summary.dc_ok,
        total: summary.dc_total,
    }));
    if cancel.load(Ordering::Relaxed) {
        summary.verdict = "error".into();
        return summary;
    }
    let (dl, ul) = std::thread::scope(|s| {
        let h1 = s.spawn(|| telegram_download(cfg, cancel, upd));
        let h2 = s.spawn(|| telegram_upload(cfg, cancel, upd));
        (
            h1.join().unwrap_or_else(|_| TgSpeed {
                status: "error".into(),
                ..Default::default()
            }),
            h2.join().unwrap_or_else(|_| TgSpeed {
                status: "error".into(),
                ..Default::default()
            }),
        )
    });
    summary.download = dl;
    summary.upload = ul;
    let verdict = if summary.download.status == "blocked" || summary.upload.status == "blocked" {
        if summary.dc_ok == 0 {
            "blocked"
        } else {
            "slow"
        }
    } else if summary.download.status == "stalled"
        || summary.download.status == "slow"
        || summary.upload.status == "stalled"
        || summary.upload.status == "slow"
    {
        "slow"
    } else if summary.dc_ok > 0 && summary.dc_ok < summary.dc_total {
        "partial"
    } else if summary.download.status == "ok" && summary.upload.status == "ok" {
        "ok"
    } else {
        "error"
    };
    summary.verdict = verdict.into();
    summary
}

// ===================== orchestrator =====================

pub fn run_native(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> NativeReport {
    let mut report = NativeReport::default();
    if cfg.verbose {
        upd(NativeUpdate::Line(NativeEvent::Verbose {
            concurrency: cfg.concurrency,
            connect_timeout: cfg.connect_timeout,
            read_timeout: cfg.read_timeout,
            ipv6: cfg.ipv6,
            proxy: cfg.proxy.clone(),
        }));
    }
    let tests = &cfg.tests;
    let emit_net = |info: &NetInfo| {
        upd(NativeUpdate::Line(NativeEvent::Ipv4(info.ipv4.clone())));
        upd(NativeUpdate::Line(NativeEvent::Ipv6(info.ipv6.clone())));
        upd(NativeUpdate::Line(NativeEvent::SystemDns(info.dns.clone())));
        upd(NativeUpdate::Line(NativeEvent::Bypass(info.bypass.clone())));
    };
    if tests.contains(&0) && !cancel.load(Ordering::Relaxed) {
        upd(NativeUpdate::Stage(StageCode::NetInfo));
        let info = run_net_info(cfg, cancel, upd);
        emit_net(&info);
        report.net = Some(info);
    }
    if tests.contains(&1) && !cancel.load(Ordering::Relaxed) {
        let dns = run_dns_availability(cfg, cancel, upd);
        upd(NativeUpdate::Line(NativeEvent::DnsSummary {
            udp_ok: dns.udp_ok,
            udp_total: dns.udp_total,
            doh_ok: dns.doh_ok,
            doh_total: dns.doh_total,
            dot_ok: dns.dot_ok,
            dot_total: dns.dot_total,
        }));
        for h in &dns.hijack {
            upd(NativeUpdate::Line(NativeEvent::DnsHijack(h.clone())));
        }
        report.dns = Some(dns);
    }
    if tests.contains(&2) && !cancel.load(Ordering::Relaxed) {
        let dom = run_domains_test(cfg, cancel, upd);
        upd(NativeUpdate::Line(NativeEvent::DomainsSummary {
            total: dom.total,
            http_ok: dom.http_ok,
            tls12_ok: dom.tls12_ok,
            tls13_ok: dom.tls13_ok,
            blocked: dom.blocked,
        }));
        for r in &dom.rows {
            upd(NativeUpdate::Line(NativeEvent::DomainRow {
                domain: r.domain.clone(),
                ip: r.ip.clone(),
                http: r.http.clone(),
                tls12: r.tls12.clone(),
                tls13: r.tls13.clone(),
            }));
        }
        report.domains = Some(dom);
    }
    if tests.contains(&3) && !cancel.load(Ordering::Relaxed) {
        let tcp = run_tcp16_test(cfg, cancel, upd);
        upd(NativeUpdate::Line(NativeEvent::TcpSummary {
            ok: tcp.ok,
            total: tcp.total,
            blocked: tcp.blocked,
            elapsed_ms: tcp.elapsed_ms,
        }));
        for r in &tcp.rows {
            if r.status != "OK" {
                upd(NativeUpdate::Line(NativeEvent::TcpRow {
                    id: r.id.clone(),
                    asn: r.asn.clone(),
                    provider: r.provider.clone(),
                    ip: r.ip.clone(),
                    status: r.status.clone(),
                    detail: r.detail.clone(),
                }));
            }
        }
        report.tcp16 = Some(tcp);
    }
    if tests.contains(&4) && !cancel.load(Ordering::Relaxed) {
        let tcp_ref = report.tcp16.clone();
        let sni = run_sni_test(cfg, cancel, upd, tcp_ref.as_ref());
        for g in &sni.groups {
            upd(NativeUpdate::Line(NativeEvent::SniRow {
                asn: g.asn.clone(),
                ip: g.ip.clone(),
                found: g.found.clone(),
            }));
        }
        report.sni = Some(sni);
    }
    if tests.contains(&5) && !cancel.load(Ordering::Relaxed) {
        let tg = run_telegram_test(cfg, cancel, upd);
        upd(NativeUpdate::Line(NativeEvent::TelegramSummary {
            verdict: tg.verdict.clone(),
            dc_ok: tg.dc_ok,
            dc_total: tg.dc_total,
            download_status: tg.download.status.clone(),
            download_mb: tg.download.bytes as f64 / 1048576.0,
            upload_status: tg.upload.status.clone(),
            upload_mb: tg.upload.bytes as f64 / 1048576.0,
        }));
        report.telegram = Some(tg);
    }
    report.cancelled = cancel.load(Ordering::Relaxed);
    report
}

pub fn parse_domain_list(text: &str) -> Vec<String> {
    text.lines()
        .flat_map(|l| l.split([',', ';', ' ', '\t']))
        .map(clean_domain)
        .filter(|d| !d.is_empty() && d.contains('.'))
        .collect()
}

pub fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= 1024.0 * 1024.0 {
        format!("{:.2} MB/s", bytes_per_sec / 1048576.0)
    } else if bytes_per_sec >= 1024.0 {
        format!("{:.1} KB/s", bytes_per_sec / 1024.0)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1048576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_query_and_response_roundtrip() {
        let q = build_dns_query("example.com", 1);
        assert_eq!(&q[..2], &q[..2]);
        assert!(q.len() > 12);
        // Minimal synthetic response: copy question, add one A answer for 1.2.3.4.
        let mut r = q.clone();
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 1; // ANCOUNT
        // Answer: pointer to name at offset 12, type A, class IN, ttl, rdlen 4, 1.2.3.4.
        r.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        let parsed = parse_dns_response(&r).expect("parse");
        assert_eq!(parsed.rcode, 0);
        assert_eq!(parsed.answers, vec![IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4))]);
    }

    #[test]
    fn tls_client_hello_is_well_formed() {
        let h = build_client_hello("example.com", true);
        assert_eq!(h[0], 0x16);
        assert!(h.len() > 60);
        let h12 = build_client_hello("example.com", false);
        assert_eq!(h12[0], 0x16);
        assert_ne!(h, h12);
    }

    #[test]
    fn proxy_and_domain_parsing() {
        let p = parse_proxy("socks5://user:pass@127.0.0.1:1080").expect("proxy");
        assert!(matches!(p.kind, ProxyKind::Socks5));
        assert_eq!(p.host, "127.0.0.1");
        assert_eq!(p.port, 1080);
        assert_eq!(p.user.as_deref(), Some("user"));
        let ph = parse_proxy("https://proxy.example:8443").expect("https proxy");
        assert!(matches!(ph.kind, ProxyKind::Https));
        assert_eq!(ph.port, 8443);
        let ph_default = parse_proxy("https://proxy.example").expect("https proxy default port");
        assert_eq!(ph_default.port, 443);
        assert_eq!(clean_domain("https://x.com/i/api/test"), "x.com");
        assert_eq!(
            parse_domain_list("discord.com, youtube.com\nfoo.bar"),
            vec!["discord.com", "youtube.com", "foo.bar"]
        );
    }

    #[test]
    fn fake_ip_detection() {
        assert_eq!(
            is_fake_ip(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1))),
            Some("fakeip")
        );
        assert_eq!(
            is_fake_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
            Some("local")
        );
        assert_eq!(is_fake_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))), None);
    }

    #[test]
    #[ignore = "network smoke test: live HTTP/TLS probes for two domains"]
    fn native_domains_smoke() {
        let cfg = NativeConfig {
            tests: vec![2],
            domains: vec!["example.com".into(), "discord.com".into()],
            concurrency: 4,
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(5),
            ipv6: false,
            proxy: None,
            verbose: true,
        };
        let cancel = AtomicBool::new(false);
        let rep = run_native(&cfg, &cancel, &|_| {});
        let dom = rep.domains.expect("domains report");
        for r in &dom.rows {
            println!("{} [{}] HTTP={} TLS1.2={} TLS1.3={}", r.domain, r.ip, r.http, r.tls12, r.tls13);
        }
        assert_eq!(dom.total, 2);
        assert!(
            dom.rows
                .iter()
                .any(|r| r.http == "OK" || r.tls12 == "OK" || r.tls13 == "OK"),
            "expected at least one successful probe"
        );
    }

    #[test]
    #[ignore = "network smoke test: live DNS availability checks"]
    fn native_dns_smoke() {
        let cfg = NativeConfig {
            tests: vec![1],
            domains: Vec::new(),
            concurrency: 8,
            connect_timeout: Duration::from_secs(4),
            read_timeout: Duration::from_secs(4),
            ipv6: false,
            proxy: None,
            verbose: true,
        };
        let cancel = AtomicBool::new(false);
        let rep = run_native(&cfg, &cancel, &|_| {});
        let dns = rep.dns.expect("dns report");
        println!(
            "UDP {}/{} DoH {}/{} DoT {}/{}",
            dns.udp_ok, dns.udp_total, dns.doh_ok, dns.doh_total, dns.dot_ok, dns.dot_total
        );
        for r in &dns.rows {
            println!("{} {} {} ok={} {}", r.kind, r.name, r.target, r.ok, r.detail);
        }
        assert!(dns.udp_total > 0 && dns.doh_total > 0 && dns.dot_total > 0);
        assert!(
            dns.udp_ok > 0 || dns.doh_ok > 0 || dns.dot_ok > 0,
            "expected at least one DNS transport to work"
        );
    }

    #[test]
    #[ignore = "network smoke test: network/system info"]
    fn native_net_smoke() {
        let cfg = NativeConfig {
            tests: vec![0],
            domains: Vec::new(),
            concurrency: 4,
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(5),
            ipv6: false,
            proxy: None,
            verbose: true,
        };
        let cancel = AtomicBool::new(false);
        let rep = run_native(&cfg, &cancel, &|_| {});
        let info = rep.net.expect("net report");
        println!(
            "ipv4={:?} ipv6={:?} dns={:?} bypass={:?}",
            info.ipv4, info.ipv6, info.dns, info.bypass
        );
        assert!(info.ipv4.is_some() || info.ipv6.is_some());
    }

    #[test]
    #[ignore = "network smoke test: Telegram DC ping, download and upload"]
    fn native_telegram_smoke() {
        let cfg = NativeConfig {
            tests: vec![5],
            domains: Vec::new(),
            concurrency: 5,
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(8),
            ipv6: false,
            proxy: None,
            verbose: true,
        };
        let cancel = AtomicBool::new(false);
        let rep = run_native(&cfg, &cancel, &|_| {});
        let tg = rep.telegram.expect("telegram report");
        println!(
            "verdict={} dc={}/{} download={} {:.1}MB {:.0}B/s upload={} {:.1}MB {:.0}B/s",
            tg.verdict,
            tg.dc_ok,
            tg.dc_total,
            tg.download.status,
            tg.download.bytes as f64 / 1048576.0,
            tg.download.avg_bps,
            tg.upload.status,
            tg.upload.bytes as f64 / 1048576.0,
            tg.upload.avg_bps
        );
        assert_eq!(tg.dc_total, 5);
    }

    #[test]
    #[ignore = "network smoke test: single TCP 16-20KB probe"]
    fn native_tcp16_smoke() {
        let cfg = NativeConfig {
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(5),
            ..NativeConfig::default()
        };
        let (alive, detail) = probe_tcp16("172.67.70.222", 443, "example.com", &cfg, None);
        println!("tcp16: alive={alive} detail={detail}");
        assert!(!detail.is_empty());
    }
}
