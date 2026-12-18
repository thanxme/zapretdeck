//! Built-in (native) Telegram MTProto proxy engine.
//!
//! Implements the same local MTProto obfuscated2 -> WebSocket bridge as
//! Flowseal/tg-ws-proxy (MIT) in Rust without a Python runtime:
//! - accepts Telegram Desktop MTProto connections on the configured port;
//! - validates/decrypts the 64-byte obfuscated2 handshake;
//! - keeps a pre-warmed WebSocket pool to Telegram DCs (`pool_size`), using
//!   the configured DC -> IP, SNI and `sprinthost.ru` fronting fallback;
//! - own TCP + Windows Schannel TLS + RFC 6455 WebSocket client for all
//!   WebSocket routes (pool, direct, CF Worker, CF Proxy), honoring
//!   `buf_kb` socket buffers;
//! - HTTP/2 media transport to Cloudflare `/api` lanes (`h2`), with domain
//!   selection/cooldowns and MTProto framing for all client transport tags;
//! - Cloudflare Worker domains, CF Proxy WebSocket fallback, and a direct
//!   encrypted TCP connection to the DC IP as the last fallback.
//!
//! Sessions are closed promptly when the client disconnects or the engine is
//! stopped/switched.

use crate::core;
use crate::tgproxy;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::windows::io::AsRawSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HANDSHAKE_LEN: usize = 64;
const SKIP_LEN: usize = 8;
const PREKEY_LEN: usize = 32;
const KEY_LEN: usize = 32;
const IV_LEN: usize = 16;
const PROTO_TAG_POS: usize = 56;
const DC_IDX_POS: usize = 60;

const PROTO_ABRIDGED: [u8; 4] = [0xEF, 0xEF, 0xEF, 0xEF];
const PROTO_INTERMEDIATE: [u8; 4] = [0xEE, 0xEE, 0xEE, 0xEE];
const PROTO_SECURE: [u8; 4] = [0xDD, 0xDD, 0xDD, 0xDD];
const PROTO_ABRIDGED_INT: u32 = 0xEFEF_EFEF;
const PROTO_INTERMEDIATE_INT: u32 = 0xEEEE_EEEE;
const PROTO_PADDED_INTERMEDIATE_INT: u32 = 0xDDDD_DDDD;

const CF_DOMAINS_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/tg-ws-proxy/main/.github/cfproxy-domains.txt";
// Decoded default CF proxy domains from Flowseal/tg-ws-proxy (MIT).
const CF_DEFAULT_DOMAINS: [&str; 20] = [
    "pclead.co.uk",
    "offshor.co.uk",
    "cakeisalie.co.uk",
    "noskomnadzor.co.uk",
    "lovetrue.co.uk",
    "sorokdva.co.uk",
    "pyatdesyatdva.co.uk",
    "kartoshka.co.uk",
    "sorokodin.co.uk",
    "pyatdesyatodin.co.uk",
    "notelega.co.uk",
    "ebally.co.uk",
    "nebally.co.uk",
    "havegreatday.co.uk",
    "pomogite.co.uk",
    "fixtelega.co.uk",
    "sadnews.co.uk",
    "onedaychamp.co.uk",
    "stopblocking.co.uk",
    "nothingthere.co.uk",
];

// ===================== AES-256 + CTR =====================

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const RCON: [u8; 11] = [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1B, 0x36];

fn sub_word(w: u32) -> u32 {
    let b = w.to_be_bytes();
    u32::from_be_bytes([
        SBOX[b[0] as usize],
        SBOX[b[1] as usize],
        SBOX[b[2] as usize],
        SBOX[b[3] as usize],
    ])
}

fn rot_word(w: u32) -> u32 {
    w.rotate_left(8)
}

struct Aes256 {
    round_keys: [[u8; 16]; 15],
}

impl Aes256 {
    fn new(key: &[u8; 32]) -> Aes256 {
        let mut w = [0u32; 60];
        for i in 0..8 {
            w[i] = u32::from_be_bytes([
                key[4 * i],
                key[4 * i + 1],
                key[4 * i + 2],
                key[4 * i + 3],
            ]);
        }
        for i in 8..60 {
            let mut temp = w[i - 1];
            if i % 8 == 0 {
                temp = sub_word(rot_word(temp)) ^ ((RCON[i / 8] as u32) << 24);
            } else if i % 8 == 4 {
                temp = sub_word(temp);
            }
            w[i] = w[i - 8] ^ temp;
        }
        let mut round_keys = [[0u8; 16]; 15];
        for r in 0..15 {
            for j in 0..4 {
                let bytes = w[4 * r + j].to_be_bytes();
                round_keys[r][4 * j..4 * j + 4].copy_from_slice(&bytes);
            }
        }
        Aes256 { round_keys }
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        for i in 0..16 {
            s[i] ^= self.round_keys[0][i];
        }
        for round in 1..15 {
            // SubBytes
            for b in s.iter_mut() {
                *b = SBOX[*b as usize];
            }
            // ShiftRows (state is column-major: index = row + 4*col)
            let tmp = s;
            for row in 0..4 {
                for col in 0..4 {
                    s[row + 4 * col] = tmp[row + 4 * ((col + row) % 4)];
                }
            }
            // MixColumns (all rounds except last)
            if round < 14 {
                for col in 0..4 {
                    let i = 4 * col;
                    let a0 = s[i];
                    let a1 = s[i + 1];
                    let a2 = s[i + 2];
                    let a3 = s[i + 3];
                    let x = |v: u8| -> u8 {
                        let hi = v & 0x80 != 0;
                        let r = v << 1;
                        if hi { r ^ 0x1B } else { r }
                    };
                    s[i] = x(a0) ^ (x(a1) ^ a1) ^ a2 ^ a3;
                    s[i + 1] = a0 ^ x(a1) ^ (x(a2) ^ a2) ^ a3;
                    s[i + 2] = a0 ^ a1 ^ x(a2) ^ (x(a3) ^ a3);
                    s[i + 3] = (x(a0) ^ a0) ^ a1 ^ a2 ^ x(a3);
                }
            }
            for i in 0..16 {
                s[i] ^= self.round_keys[round][i];
            }
        }
        s
    }
}

struct AesCtr256 {
    aes: Aes256,
    counter: [u8; 16],
    keystream: [u8; 16],
    ks_pos: usize,
}

impl AesCtr256 {
    fn new(key: &[u8; 32], iv: &[u8; 16]) -> AesCtr256 {
        AesCtr256 {
            aes: Aes256::new(key),
            counter: *iv,
            keystream: [0u8; 16],
            ks_pos: 16,
        }
    }

    fn next_block(&mut self) {
        self.keystream = self.aes.encrypt_block(&self.counter);
        self.ks_pos = 0;
        // Increment the 128-bit big-endian counter.
        for i in (0..16).rev() {
            self.counter[i] = self.counter[i].wrapping_add(1);
            if self.counter[i] != 0 {
                break;
            }
        }
    }

    fn apply(&mut self, data: &mut [u8]) {
        for b in data.iter_mut() {
            if self.ks_pos >= 16 {
                self.next_block();
            }
            *b ^= self.keystream[self.ks_pos];
            self.ks_pos += 1;
        }
    }

    fn skip(&mut self, mut bytes: usize) {
        while bytes > 0 {
            if self.ks_pos >= 16 {
                self.next_block();
            }
            let take = (16 - self.ks_pos).min(bytes);
            self.ks_pos += take;
            bytes -= take;
        }
    }
}

// ===================== helpers =====================

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let hex = core::sha256_hex(data);
    let bytes = hex_decode(&hex).unwrap_or_default();
    let mut out = [0u8; 32];
    if bytes.len() == 32 {
        out.copy_from_slice(&bytes);
    }
    out
}

// Sink for live Telegram-proxy manager log lines (native engine events).
// Set by the UI; entries are collected in memory and optionally persisted
// to logs\tgproxy.log (same rotation policy as the main application log).
static LOG_SINK: Mutex<Option<std::sync::mpsc::Sender<String>>> = Mutex::new(None);
static LOG_TO_FILE: AtomicBool = AtomicBool::new(false);
// Serializes file appends so lines from concurrent client threads do not
// interleave with each other.
static LOG_LOCK: Mutex<()> = Mutex::new(());
// Hard cap for concurrent client connections so a local flood cannot spawn
// an unbounded number of threads/sockets.
const MAX_CONCURRENT_CLIENTS: usize = 128;

pub fn set_log_sink(tx: std::sync::mpsc::Sender<String>) {
    *LOG_SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
}

pub fn set_file_logging(enabled: bool) {
    LOG_TO_FILE.store(enabled, Ordering::SeqCst);
}

fn native_log(verbose: bool, always: bool, msg: &str) {
    if cfg!(test) {
        return;
    }
    if !always && !verbose {
        return;
    }
    let line = format!("{} [native] {}", core::now_string(), msg);
    {
        let sink = LOG_SINK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = sink.as_ref() {
            let _ = tx.send(line.clone());
        }
    }
    if LOG_TO_FILE.load(Ordering::Relaxed) {
        let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        core::append_tgproxy_log(&line);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ws_domains(dc: i32, is_media: bool) -> Vec<String> {
    let dc = if dc == 203 { 2 } else { dc };
    if !is_media {
        vec![format!("kws{dc}.web.telegram.org")]
    } else {
        vec![
            format!("kws{dc}-1.web.telegram.org"),
            format!("kws{dc}.web.telegram.org"),
        ]
    }
}

fn dc_default_ip(dc: i32) -> Option<&'static str> {
    match dc {
        1 => Some("149.154.175.50"),
        2 => Some("149.154.167.51"),
        3 => Some("149.154.175.100"),
        4 => Some("149.154.167.91"),
        5 => Some("149.154.171.5"),
        203 => Some("91.105.192.100"),
        _ => None,
    }
}

fn dc_test_ip(dc: i32) -> Option<&'static str> {
    match dc {
        1 => Some("149.154.175.10"),
        2 => Some("149.154.167.40"),
        3 => Some("149.154.175.117"),
        _ => None,
    }
}

fn is_valid_domain(domain: &str) -> bool {
    if domain.is_empty() || domain.len() > 253 || domain.starts_with('.') || domain.ends_with('.') {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
    }
    let tld = labels[labels.len() - 1];
    tld.len() >= 2 && tld.chars().any(|c| c.is_ascii_alphabetic())
}

/// Mirrors Flowseal/tg-ws-proxy's `_dd` decoder for the encoded domain list.
fn decode_cf_domain(encoded: &str) -> String {
    if !encoded.ends_with(".com") {
        return encoded.to_string();
    }
    let prefix = &encoded[..encoded.len() - 4];
    let n = prefix.chars().filter(|c| c.is_ascii_alphabetic()).count() as i32;
    let mut out = String::with_capacity(encoded.len());
    for c in prefix.chars() {
        let mapped = if c.is_ascii_lowercase() || c.is_ascii_uppercase() {
            let base = if c.is_ascii_uppercase() { b'A' } else { b'a' };
            let v = ((c as u8 - base) as i32 - n).rem_euclid(26) as u8;
            (base + v) as char
        } else {
            c
        };
        out.push(mapped);
    }
    out.push_str(".co.uk");
    out
}

fn fetch_cf_domains() -> Vec<String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        ^ (std::process::id() as u128);
    let url = format!("{CF_DOMAINS_URL}?t={nonce}");
    let (code, out) = core::capture(
        "curl.exe",
        &["-s", "-L", "--fail", "--max-time", "10", "-A", "tg-ws-proxy", &url],
        PathBuf::from(".").as_path(),
    );
    if code != 0 {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut domains = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let decoded = decode_cf_domain(line).to_lowercase();
        if is_valid_domain(&decoded) && seen.insert(decoded.clone()) {
            domains.push(decoded);
        }
    }
    domains
}

fn start_cf_domain_refresh(
    domains: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    verbose: bool,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("tg-native-cf-domains".into())
        .spawn(move || {
            let mut next = std::time::Instant::now();
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let now = std::time::Instant::now();
                if now >= next {
                    let fetched = fetch_cf_domains();
                    if fetched.len() >= 3 {
                        if let Ok(mut guard) = domains.lock() {
                            *guard = fetched;
                        }
                        native_log(verbose, false, "CF proxy domain pool updated from GitHub");
                    } else {
                        native_log(verbose, false, "CF proxy domain refresh failed; keeping current pool");
                    }
                    next = std::time::Instant::now() + Duration::from_secs(3600);
                }
                let wait = next.saturating_duration_since(std::time::Instant::now());
                if !wait.is_zero() {
                    // Sleep until the next refresh (or an explicit unpark on
                    // stop) instead of polling stop twice a second.
                    thread::park_timeout(wait);
                }
            }
        })
        .ok()
}

// ===================== config / lifecycle =====================

#[derive(Clone)]
struct NativeConfig {
    host: Ipv4Addr,
    port: u16,
    secret: [u8; 16],
    dc_redirects: HashMap<i32, Ipv4Addr>,
    force_test_dc: bool,
    verbose: bool,
    cfproxy: bool,
    cfproxy_user_domains: Vec<String>,
    cfproxy_worker_enabled: bool,
    cfproxy_worker_domains: Vec<String>,
    no_secure: bool,
    cf_domains: Arc<Mutex<Vec<String>>>,
    cf_active: Arc<Mutex<HashMap<i32, String>>>,
    cf_cooldown: Arc<Mutex<HashMap<String, Instant>>>,
    buf_kb: u32,
    fronting_first: Arc<AtomicBool>,
    pool: Option<Arc<WsPool>>,
    h2: Option<Arc<H2Runtime>>,
}

impl NativeConfig {
    fn from_values(
        v: &tgproxy::ConfigValues,
        stop: Arc<AtomicBool>,
    ) -> Result<NativeConfig, String> {
        let host: Ipv4Addr = v.host.trim().parse().map_err(|_| "invalid_host".to_string())?;
        let port = v.port;
        if port == 0 {
            return Err("invalid_port".into());
        }
        let secret_bytes = hex_decode(&v.secret).filter(|b| b.len() == 16).ok_or_else(|| "invalid_secret".to_string())?;
        let mut secret = [0u8; 16];
        secret.copy_from_slice(&secret_bytes);
        let lines = tgproxy::parse_dc_ip_lines(&tgproxy::format_dc_ip(&v.dc_ip))
            .map_err(|_| "invalid_dc_ip".to_string())?;
        let mut dc_redirects = HashMap::new();
        for line in lines {
            if let Some((dc_s, ip_s)) = line.split_once(':') {
                if let (Ok(dc), Ok(ip)) = (dc_s.parse::<i32>(), ip_s.parse::<Ipv4Addr>()) {
                    dc_redirects.insert(dc, ip);
                }
            }
        }
        let cfproxy_user_domains: Vec<String> = if v.cfproxy_user_domain_enabled {
            v.cfproxy_user_domain
                .iter()
                .map(|d| d.trim().to_lowercase())
                .filter(|d| is_valid_domain(d))
                .collect()
        } else {
            Vec::new()
        };
        let cfproxy_worker_domains: Vec<String> = if v.cfproxy_worker_enabled {
            v.cfproxy_worker_domain
                .iter()
                .map(|d| d.trim().to_lowercase())
                .filter(|d| is_valid_domain(d))
                .collect()
        } else {
            Vec::new()
        };
        let pool_size = (v.pool_size as usize).min(32);
        let h2_enabled = v.h2 && v.cfproxy && !v.no_secure && !v.force_test_dc;
        let fronting_first = Arc::new(AtomicBool::new(false));
        let cfg = NativeConfig {
            host,
            port,
            secret,
            dc_redirects,
            force_test_dc: v.force_test_dc,
            verbose: v.verbose,
            cfproxy: v.cfproxy,
            cfproxy_user_domains,
            cfproxy_worker_enabled: v.cfproxy_worker_enabled,
            cfproxy_worker_domains,
            no_secure: v.no_secure,
            cf_domains: Arc::new(Mutex::new(
                CF_DEFAULT_DOMAINS.iter().map(|s| s.to_string()).collect(),
            )),
            cf_active: Arc::new(Mutex::new(HashMap::new())),
            cf_cooldown: Arc::new(Mutex::new(HashMap::new())),
            buf_kb: v.buf_kb,
            fronting_first,
            pool: None,
            h2: None,
        };
        let mut cfg = cfg;
        if pool_size > 0 && !cfg.dc_redirects.is_empty() {
            cfg.pool = Some(Arc::new(WsPool::new(
                pool_size,
                cfg.dc_redirects.clone(),
                cfg.force_test_dc,
                cfg.buf_kb,
                cfg.fronting_first.clone(),
                stop.clone(),
                cfg.verbose,
            )));
        }
        if h2_enabled {
            cfg.h2 = Some(H2Runtime::new(stop, cfg.verbose));
        }
        Ok(cfg)
    }
}

pub struct NativeProxy {
    stop: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    pool: Option<Arc<WsPool>>,
    pool_thread: Option<JoinHandle<()>>,
    cf_thread: Option<JoinHandle<()>>,
    wake_addr: SocketAddr,
    h2: Option<Arc<H2Runtime>>,
}

struct ActiveClientSlot(Arc<AtomicUsize>);

impl Drop for ActiveClientSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl NativeProxy {
    pub fn start(values: &tgproxy::ConfigValues) -> Result<NativeProxy, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = NativeConfig::from_values(values, stop.clone())?;
        let addr = SocketAddr::from((cfg.host, cfg.port));
        let listener = TcpListener::bind(addr).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                "port_busy".to_string()
            } else {
                "start_failed".to_string()
            }
        })?;
        let wake_ip = if cfg.host.is_unspecified() {
            Ipv4Addr::LOCALHOST
        } else {
            cfg.host
        };
        let wake_addr = SocketAddr::from((wake_ip, cfg.port));
        let running = Arc::new(AtomicBool::new(true));
        let active_clients = Arc::new(AtomicUsize::new(0));
        let cf_thread = if cfg.cfproxy && cfg.cfproxy_user_domains.is_empty() {
            start_cf_domain_refresh(
                cfg.cf_domains.clone(),
                stop.clone(),
                cfg.verbose,
            )
        } else {
            None
        };
        let pool_thread = cfg.pool.as_ref().and_then(|p| p.start_background());
        let stop2 = stop.clone();
        let running2 = running.clone();
        let cfg2 = cfg.clone();
        let active2 = active_clients.clone();
        let join = thread::Builder::new()
            .name("tg-native-listener".into())
            .spawn(move || {
                native_log(
                    cfg2.verbose,
                    true,
                    &format!("listening on {}:{}", cfg2.host, cfg2.port),
                );
                // Blocking accept: no periodic wakeups while idle. NativeProxy::stop
                // wakes it with a short self-connection to the listening address.
                while !stop2.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            if stop2.load(Ordering::Relaxed) {
                                drop(stream);
                                break;
                            }
                            if active2.fetch_add(1, Ordering::SeqCst) >= MAX_CONCURRENT_CLIENTS {
                                active2.fetch_sub(1, Ordering::SeqCst);
                                native_log(
                                    cfg2.verbose,
                                    true,
                                    "connection limit reached; rejecting client",
                                );
                                drop(stream);
                                continue;
                            }
                            let cfg3 = cfg2.clone();
                            let stop3 = stop2.clone();
                            let active3 = active2.clone();
                            let spawned = thread::Builder::new()
                                .name("tg-native-client".into())
                                .spawn(move || {
                                    let _slot = ActiveClientSlot(active3);
                                    let _ = handle_client(stream, cfg3, stop3);
                                });
                            if spawned.is_err() {
                                active2.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        Err(e) => {
                            if stop2.load(Ordering::Relaxed) {
                                break;
                            }
                            native_log(cfg2.verbose, true, &format!("accept error: {e}"));
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
                drop(listener);
                running2.store(false, Ordering::SeqCst);
                native_log(cfg2.verbose, true, "stopped");
            })
            .map_err(|_| "start_failed".to_string())?;
        Ok(NativeProxy {
            stop,
            running,
            join: Some(join),
            pool: cfg.pool.clone(),
            pool_thread,
            cf_thread,
            wake_addr,
            h2: cfg.h2.clone(),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(pool) = self.pool.take() {
            pool.close();
        }
        if let Some(h2) = self.h2.take() {
            h2.close();
        }
        if let Some(join) = self.cf_thread.take() {
            // Wake the hourly domain refresh so it can observe `stop`; the
            // thread is detached because it may be inside a network request.
            join.thread().unpark();
        }
        if self.join.is_some() {
            // Wake the blocking accept() in the listener thread.
            let _ = TcpStream::connect_timeout(&self.wake_addr, Duration::from_millis(300));
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Some(join) = self.pool_thread.take() {
            join.thread().unpark();
            let _ = join.join();
        }
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Drop for NativeProxy {
    fn drop(&mut self) {
        self.stop();
    }
}

// ===================== WinHTTP WebSocket =====================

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
    fn WinHttpSetOption(
        internet: Handle,
        option: u32,
        buffer: *const c_void,
        buffer_len: u32,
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
    fn WinHttpQueryOption(
        handle: Handle,
        option: u32,
        buffer: *mut c_void,
        buffer_len: *mut u32,
    ) -> i32;
}

// ===================== Own TCP/TLS/WebSocket transport =====================
//
// Direct Telegram WebSocket connections use a raw TCP socket + Windows
// Schannel TLS + a small RFC 6455 client. This gives the native engine the
// same capabilities as Flowseal's RawWebSocket:
// - connect to the configured DC IP while sending the `kws...` SNI/Host;
// - SNI fronting (`sprinthost.ru`) when plain SNI fails;
// - SO_RCVBUF / SO_SNDBUF from the shared `buf_kb` setting.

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

#[repr(C)]
struct PollFd {
    fd: usize,
    events: i16,
    revents: i16,
}

const POLL_RDNORM: i16 = 0x0100;

#[link(name = "ws2_32", kind = "raw-dylib")]
extern "system" {
    fn setsockopt(
        s: usize,
        level: i32,
        optname: i32,
        optval: *const i8,
        optlen: i32,
    ) -> i32;
    fn WSAPoll(fds: *mut PollFd, nfds: u32, timeout: i32) -> i32;
    #[cfg(test)]
    fn getsockopt(
        s: usize,
        level: i32,
        optname: i32,
        optval: *mut i8,
        optlen: *mut i32,
    ) -> i32;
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

fn io_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn apply_socket_buffer(tcp: &TcpStream, buf_kb: u32) {
    if buf_kb == 0 {
        return;
    }
    let bytes = (buf_kb as i64)
        .saturating_mul(1024)
        .clamp(4096, 16 * 1024 * 1024) as i32;
    let sock = tcp.as_raw_socket() as usize;
    unsafe {
        // SOL_SOCKET=0xffff, SO_SNDBUF=0x1001, SO_RCVBUF=0x1002.
        setsockopt(
            sock,
            0xffff,
            0x1001,
            &bytes as *const i32 as *const i8,
            4,
        );
        setsockopt(
            sock,
            0xffff,
            0x1002,
            &bytes as *const i32 as *const i8,
            4,
        );
    }
}

fn tcp_connect(
    host: &str,
    port: u16,
    ip: Option<Ipv4Addr>,
    timeout: Duration,
) -> Result<TcpStream, String> {
    let timeout = timeout.max(Duration::from_millis(500));
    let stream = if let Some(ip) = ip {
        let addr = SocketAddr::from((ip, port));
        TcpStream::connect_timeout(&addr, timeout).map_err(|_| "tcp_connect".to_string())?
    } else {
        let addrs: Vec<SocketAddr> = (host, port)
            .to_socket_addrs()
            .map_err(|_| "dns_resolve".to_string())?
            .collect();
        if addrs.is_empty() {
            return Err("dns_resolve".into());
        }
        let mut last_err = "tcp_connect".to_string();
        let mut stream = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, timeout) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(_) => last_err = "tcp_connect".into(),
            }
        }
        stream.ok_or(last_err)?
    };
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

struct TlsState {
    ctx: SecHandle,
    raw: Vec<u8>,
    plain: VecDeque<u8>,
    eof: bool,
    failed: bool,
}

struct TlsStream {
    tcp: TcpStream,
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
        tcp: TcpStream,
        sni: &str,
        skip_hostname_check: bool,
        timeout: Duration,
    ) -> Result<TlsStream, String> {
        let timeout = timeout.max(Duration::from_secs(1));
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        let mut cred = SecHandle::zero();
        let mut sc: SchannelCred = unsafe { std::mem::zeroed() };
        sc.dw_version = SCHANNEL_CRED_VERSION;
        sc.dw_flags = SCH_USE_STRONG_CRYPTO
            | SCH_CRED_NO_DEFAULT_CREDS
            | SCH_CRED_AUTO_CRED_VALIDATION
            | if skip_hostname_check {
                SCH_CRED_NO_SERVERNAME_CHECK
            } else {
                0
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
                return Err("tls_timeout".into());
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
            if !out_bufs[0].pv_buffer.is_null() {
                if out_bufs[0].cb_buffer > 0 {
                    token.extend_from_slice(unsafe {
                        std::slice::from_raw_parts(
                            out_bufs[0].pv_buffer as *const u8,
                            out_bufs[0].cb_buffer as usize,
                        )
                    });
                }
            }
            for b in &out_bufs[..2] {
                if !b.pv_buffer.is_null() {
                    unsafe {
                        FreeContextBuffer(b.pv_buffer);
                    }
                }
            }
            if !token.is_empty() {
                (&tcp)
                    .write_all(&token)
                    .map_err(|_| "tls_write".to_string())?;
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
                        let n = (&tcp)
                            .read(&mut tmp)
                            .map_err(|_| "tls_read".to_string())?;
                        if n == 0 {
                            return Err("tls_eof".into());
                        }
                        enc_in.extend_from_slice(&tmp[..n]);
                    }
                }
                SEC_E_INCOMPLETE_MESSAGE => {
                    let mut tmp = [0u8; 16384];
                    let n = (&tcp)
                        .read(&mut tmp)
                        .map_err(|_| "tls_read".to_string())?;
                    if n == 0 {
                        return Err("tls_eof".into());
                    }
                    enc_in.extend_from_slice(&tmp[..n]);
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
            Ok((sizes, leftover)) => {
                let mut plain = VecDeque::new();
                let _ = &mut plain;
                Ok(TlsStream {
                    tcp,
                    cred,
                    sizes,
                    state: Mutex::new(TlsState {
                        ctx,
                        raw: leftover,
                        plain,
                        eof: false,
                        failed: false,
                    }),
                })
            }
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

    fn write_all_encrypted(&self, mut data: &[u8]) -> std::io::Result<()> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.failed {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "tls_failed",
            ));
        }
        let header = self.sizes.cb_header as usize;
        let trailer = self.sizes.cb_trailer as usize;
        let max_msg = (self.sizes.cb_maximum_message as usize).max(1);
        while !data.is_empty() {
            let chunk_len = data.len().min(max_msg);
            let mut buf = vec![0u8; header + chunk_len + trailer];
            {
                let (header_part, rest) = buf.split_at_mut(header);
                let (data_part, trailer_part) = rest.split_at_mut(chunk_len);
                data_part.copy_from_slice(&data[..chunk_len]);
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
                let total =
                    bufs[0].cb_buffer as usize + bufs[1].cb_buffer as usize + bufs[2].cb_buffer as usize;
                if total > buf.len() {
                    st.failed = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "tls_encrypt_len",
                    ));
                }
                (&self.tcp).write_all(&buf[..total])?;
            }
            data = &data[chunk_len..];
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
                let mut extra = 0usize;
                for b in bufs.iter() {
                    if b.buffer_type == SECBUFFER_EXTRA {
                        extra = b.cb_buffer as usize;
                    } else if b.buffer_type == SECBUFFER_DATA && b.cb_buffer > 0 {
                        let ptr = b.pv_buffer as usize;
                        if ptr < raw_ptr {
                            st.failed = true;
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::Other,
                                "tls_decrypt_bounds",
                            ));
                        }
                        let start = ptr - raw_ptr;
                        let end = start.saturating_add(b.cb_buffer as usize);
                        if end > raw_len || start > end {
                            st.failed = true;
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::Other,
                                "tls_decrypt_bounds",
                            ));
                        }
                        plain.extend_from_slice(&st.raw[start..end]);
                    }
                }
                let extra = extra.min(raw_len);
                let consumed = raw_len - extra;
                if consumed == 0 && plain.is_empty() {
                    st.failed = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "tls_decrypt_stalled",
                    ));
                }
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
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "tls_failed",
                    ));
                }
                if !st.raw.is_empty() {
                    if self.decrypt_step(&mut st)? {
                        continue;
                    }
                    // Incomplete TLS record: release the state lock and read
                    // more ciphertext from the socket instead of spinning on
                    // the same buffered bytes.
                }
            }
            let mut tmp = [0u8; 16384];
            match (&self.tcp).read(&mut tmp) {
                Ok(0) => return Ok(0),
                Ok(n) => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.raw.extend_from_slice(&tmp[..n]);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

enum WsTransport {
    Tls(TlsStream),
    Plain(TcpStream),
}

impl WsTransport {
    fn write_all(&self, data: &[u8]) -> std::io::Result<()> {
        match self {
            WsTransport::Tls(t) => t.write_all_encrypted(data),
            WsTransport::Plain(tcp) => (&*tcp).write_all(data),
        }
    }

    fn read(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            WsTransport::Tls(t) => t.read_plain(buf),
            WsTransport::Plain(tcp) => (&*tcp).read(buf),
        }
    }

    fn shutdown(&self) {
        match self {
            WsTransport::Tls(t) => {
                let _ = t.tcp.shutdown(Shutdown::Both);
            }
            WsTransport::Plain(tcp) => {
                let _ = tcp.shutdown(Shutdown::Both);
            }
        }
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) {
        match self {
            WsTransport::Tls(t) => {
                let _ = t.tcp.set_read_timeout(timeout);
            }
            WsTransport::Plain(tcp) => {
                let _ = tcp.set_read_timeout(timeout);
            }
        }
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) {
        match self {
            WsTransport::Tls(t) => {
                let _ = t.tcp.set_write_timeout(timeout);
            }
            WsTransport::Plain(tcp) => {
                let _ = tcp.set_write_timeout(timeout);
            }
        }
    }
}

struct WsRx {
    raw: Vec<u8>,
    payload: VecDeque<u8>,
}

struct WsConn {
    transport: WsTransport,
    rx: Mutex<WsRx>,
    closed: AtomicBool,
    write_lock: Mutex<()>,
}

enum WsHead {
    Need(usize),
    Ready {
        opcode: u8,
        masked: bool,
        len: usize,
        header_len: usize,
    },
}

enum WsDrain {
    Alive,
    Gone,
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = if i + 1 < data.len() {
            data[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < data.len() {
            data[i + 2] as u32
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if i + 1 < data.len() {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if i + 2 < data.len() {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

impl WsConn {
    fn connect_http(
        host: &str,
        path: &str,
        secure: bool,
        timeout_ms: i32,
        buf_kb: u32,
    ) -> Result<WsConn, String> {
        let timeout = Duration::from_millis(timeout_ms.max(500) as u64);
        let port = if secure { 443 } else { 80 };
        let tcp = tcp_connect(host, port, None, timeout)?;
        apply_socket_buffer(&tcp, buf_kb);
        WsConn::finish_connect(tcp, host, host, false, secure, path, buf_kb, timeout)
    }

    fn connect_direct(
        target_ip: Option<Ipv4Addr>,
        domain: &str,
        path: &str,
        buf_kb: u32,
        timeout_ms: i32,
        fronting_first: &AtomicBool,
    ) -> Result<WsConn, String> {
        let order = if fronting_first.load(Ordering::SeqCst) {
            [true, false]
        } else {
            [false, true]
        };
        let mut last_err = "ws_direct".to_string();
        for fronted in order {
            let sni = if fronted { "sprinthost.ru" } else { domain };
            let timeout = Duration::from_millis(if fronted {
                timeout_ms.min(7000).max(500) as u64
            } else {
                timeout_ms.max(500) as u64
            });
            let tcp = match tcp_connect(domain, 443, target_ip, timeout) {
                Ok(t) => t,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            apply_socket_buffer(&tcp, buf_kb);
            match WsConn::finish_connect(tcp, domain, sni, fronted, true, path, buf_kb, timeout) {
                Ok(ws) => {
                    fronting_first.store(fronted, Ordering::SeqCst);
                    return Ok(ws);
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn finish_connect(
        tcp: TcpStream,
        host_header: &str,
        sni: &str,
        fronted: bool,
        secure: bool,
        path: &str,
        _buf_kb: u32,
        timeout: Duration,
    ) -> Result<WsConn, String> {
        let transport = if secure {
            let _ = tcp.set_read_timeout(Some(timeout));
            let _ = tcp.set_write_timeout(Some(timeout));
            WsTransport::Tls(TlsStream::connect(tcp, sni, fronted, timeout)?)
        } else {
            let _ = tcp.set_read_timeout(Some(timeout));
            let _ = tcp.set_write_timeout(Some(timeout));
            WsTransport::Plain(tcp)
        };
        transport.set_read_timeout(Some(Duration::from_millis(500)));
        transport.set_write_timeout(Some(Duration::from_secs(10)));
        let key_random = tgproxy::random_bytes(16);
        let key = base64_encode(&key_random);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: binary\r\n\r\n"
        );
        transport
            .write_all(req.as_bytes())
            .map_err(|_| "ws_send_request".to_string())?;
        let deadline = Instant::now() + timeout + Duration::from_secs(1);
        let mut header_buf = Vec::new();
        let mut leftover = Vec::new();
        loop {
            if let Some(pos) = find_subslice(&header_buf, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&header_buf[..pos]);
                let first = head.lines().next().unwrap_or("");
                let ok = first
                    .split_whitespace()
                    .nth(1)
                    .map_or(false, |code| code == "101");
                if !ok {
                    return Err(format!("ws_upgrade_rejected:{}", first.chars().take(64).collect::<String>()));
                }
                leftover.extend_from_slice(&header_buf[pos + 4..]);
                break;
            }
            if Instant::now() >= deadline {
                return Err("ws_handshake_timeout".into());
            }
            let mut tmp = [0u8; 4096];
            match transport.read(&mut tmp) {
                Ok(0) => return Err("ws_handshake_eof".into()),
                Ok(n) => {
                    header_buf.extend_from_slice(&tmp[..n]);
                    if header_buf.len() > 64 * 1024 {
                        return Err("ws_handshake_too_large".into());
                    }
                }
                Err(ref e) if io_timeout(e) => continue,
                Err(e) => return Err(format!("ws_handshake_read:{e}")),
            }
        }
        transport.set_read_timeout(Some(Duration::from_millis(200)));
        transport.set_write_timeout(Some(Duration::from_secs(10)));
        Ok(WsConn {
            transport,
            rx: Mutex::new(WsRx {
                raw: leftover,
                payload: VecDeque::new(),
            }),
            closed: AtomicBool::new(false),
            write_lock: Mutex::new(()),
        })
    }

    fn send(&self, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        if self.closed.load(Ordering::SeqCst) {
            return Err("ws_closed".into());
        }
        self.write_frame_raw(0x2, data)
    }

    fn build_masked_frame(opcode: u8, data: &[u8]) -> Vec<u8> {
        let mut mask = tgproxy::random_bytes(4);
        if mask.len() != 4 {
            mask = vec![0x5a, 0xa5, 0x3c, 0xc3];
        }
        let mut frame = Vec::with_capacity(14 + data.len());
        frame.push(0x80 | (opcode & 0x0f));
        let len = data.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 0xffff {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in data.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        frame
    }

    fn write_frame_raw(&self, opcode: u8, data: &[u8]) -> Result<(), String> {
        let frame = WsConn::build_masked_frame(opcode, data);
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.transport
            .write_all(&frame)
            .map_err(|e| format!("ws_send_error:{e}"))
    }

    fn fill_raw(&self, need: usize) -> Result<(), String> {
        loop {
            {
                let q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                if q.raw.len() >= need {
                    return Ok(());
                }
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err("ws_closed".into());
            }
            let mut tmp = [0u8; 16384];
            match self.transport.read(&mut tmp) {
                Ok(0) => return Err("ws_eof".into()),
                Ok(n) => {
                    let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                    q.raw.extend_from_slice(&tmp[..n]);
                }
                Err(ref e) if io_timeout(e) => continue,
                Err(e) => return Err(format!("ws_read_error:{e}")),
            }
        }
    }

    fn receive(&self, buf: &mut [u8]) -> Result<(usize, i32), String> {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err("ws_closed".into());
            }
            {
                let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                if !q.payload.is_empty() {
                    let n = q.payload.len().min(buf.len());
                    for b in buf.iter_mut().take(n) {
                        *b = q.payload.pop_front().unwrap_or(0);
                    }
                    return Ok((n, 0));
                }
            }
            let head = {
                let q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                if q.raw.len() < 2 {
                    WsHead::Need(2)
                } else {
                    let opcode = q.raw[0] & 0x0f;
                    let masked = (q.raw[1] & 0x80) != 0;
                    let l7 = (q.raw[1] & 0x7f) as usize;
                    if l7 == 126 {
                        if q.raw.len() < 4 {
                            WsHead::Need(4)
                        } else {
                            let len = u16::from_be_bytes([q.raw[2], q.raw[3]]) as usize;
                            WsHead::Ready {
                                opcode,
                                masked,
                                len,
                                header_len: 4,
                            }
                        }
                    } else if l7 == 127 {
                        if q.raw.len() < 10 {
                            WsHead::Need(10)
                        } else {
                            let mut arr = [0u8; 8];
                            arr.copy_from_slice(&q.raw[2..10]);
                            let len64 = u64::from_be_bytes(arr);
                            if len64 > 16 * 1024 * 1024 {
                                return Err("ws_frame_too_large".into());
                            }
                            WsHead::Ready {
                                opcode,
                                masked,
                                len: len64 as usize,
                                header_len: 10,
                            }
                        }
                    } else {
                        WsHead::Ready {
                            opcode,
                            masked,
                            len: l7,
                            header_len: 2,
                        }
                    }
                }
            };
            let (opcode, masked, len, header_len) = match head {
                WsHead::Need(n) => {
                    self.fill_raw(n)?;
                    continue;
                }
                WsHead::Ready {
                    opcode,
                    masked,
                    len,
                    header_len,
                } => (opcode, masked, len, header_len),
            };
            let mask_len = if masked { 4 } else { 0 };
            let total = header_len + mask_len + len;
            self.fill_raw(total)?;
            let payload = {
                let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                if q.raw.len() < total {
                    continue;
                }
                let mut mask = [0u8; 4];
                if masked {
                    mask.copy_from_slice(&q.raw[header_len..header_len + 4]);
                }
                let mut p = q.raw[header_len + mask_len..total].to_vec();
                if masked {
                    for (i, b) in p.iter_mut().enumerate() {
                        *b ^= mask[i & 3];
                    }
                }
                q.raw.drain(..total);
                p
            };
            match opcode {
                0x8 => return Ok((0, 4)),
                0x9 => {
                    let _ = self.write_frame_raw(0xA, &payload);
                    continue;
                }
                0xA => continue,
                _ => {
                    let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                    q.payload.extend(payload);
                    continue;
                }
            }
        }
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        // Best-effort WebSocket close frame; never block teardown on a busy
        // writer (engine stop/switch path).
        if let Ok(_guard) = self.write_lock.try_lock() {
            let frame = WsConn::build_masked_frame(0x8, &1000u16.to_be_bytes());
            let _ = self.transport.write_all(&frame);
        }
        self.transport.shutdown();
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Parse and consume complete WebSocket frames already buffered in
    /// `rx.raw` without blocking. Pings are answered, pongs/control frames are
    /// ignored; close frames, unexpected application data or malformed frames
    /// mark the idle socket as gone.
    fn drain_buffered_frames(&self) -> WsDrain {
        loop {
            let frame = {
                let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                if !q.payload.is_empty() {
                    return WsDrain::Gone;
                }
                if q.raw.len() < 2 {
                    return WsDrain::Alive;
                }
                let opcode = q.raw[0] & 0x0f;
                let masked = (q.raw[1] & 0x80) != 0;
                let l7 = (q.raw[1] & 0x7f) as usize;
                let (header_len, len) = if l7 == 126 {
                    if q.raw.len() < 4 {
                        return WsDrain::Alive;
                    }
                    (4usize, u16::from_be_bytes([q.raw[2], q.raw[3]]) as usize)
                } else if l7 == 127 {
                    if q.raw.len() < 10 {
                        return WsDrain::Alive;
                    }
                    let mut arr = [0u8; 8];
                    arr.copy_from_slice(&q.raw[2..10]);
                    let len64 = u64::from_be_bytes(arr);
                    if len64 > 16 * 1024 * 1024 {
                        return WsDrain::Gone;
                    }
                    (10usize, len64 as usize)
                } else {
                    (2usize, l7)
                };
                let mask_len = if masked { 4 } else { 0 };
                let total = header_len + mask_len + len;
                if q.raw.len() < total {
                    return WsDrain::Alive;
                }
                let mut payload = q.raw[header_len + mask_len..total].to_vec();
                if masked {
                    let mut mask = [0u8; 4];
                    mask.copy_from_slice(&q.raw[header_len..header_len + 4]);
                    for (i, b) in payload.iter_mut().enumerate() {
                        *b ^= mask[i & 3];
                    }
                }
                q.raw.drain(..total);
                (opcode, payload)
            };
            match frame {
                (0x8, _) => return WsDrain::Gone,
                (0x9, payload) => {
                    if self.write_frame_raw(0xA, &payload).is_err() {
                        return WsDrain::Gone;
                    }
                }
                (0xA, _) => {}
                // Binary/text/continuation data or reserved opcodes are not
                // expected on an idle pooled socket before relay init.
                _ => return WsDrain::Gone,
            }
        }
    }

    /// Drain data that is already readable on an idle pooled connection and
    /// decide whether it is still reusable. Post-handshake TLS records (for
    /// example NewSessionTicket) and WebSocket pings do not invalidate the
    /// socket; EOF, TLS close/alert, WS close or unexpected app data do.
    fn drain_pending_ws(&self) -> WsDrain {
        if let WsDrain::Gone = self.drain_buffered_frames() {
            return WsDrain::Gone;
        }
        let mut tmp = [0u8; 16384];
        match &self.transport {
            WsTransport::Tls(t) => {
                let _ = t.tcp.set_nonblocking(true);
                let mut result = WsDrain::Alive;
                loop {
                    match t.read_plain(&mut tmp) {
                        Ok(0) => {
                            result = WsDrain::Gone;
                            break;
                        }
                        Ok(n) => {
                            {
                                let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                                q.raw.extend_from_slice(&tmp[..n]);
                            }
                            if let WsDrain::Gone = self.drain_buffered_frames() {
                                result = WsDrain::Gone;
                                break;
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            result = WsDrain::Gone;
                            break;
                        }
                    }
                }
                let _ = t.tcp.set_nonblocking(false);
                result
            }
            WsTransport::Plain(tcp) => {
                let _ = tcp.set_nonblocking(true);
                let mut result = WsDrain::Alive;
                loop {
                    match (&*tcp).read(&mut tmp) {
                        Ok(0) => {
                            result = WsDrain::Gone;
                            break;
                        }
                        Ok(n) => {
                            {
                                let mut q = self.rx.lock().unwrap_or_else(|e| e.into_inner());
                                q.raw.extend_from_slice(&tmp[..n]);
                            }
                            if let WsDrain::Gone = self.drain_buffered_frames() {
                                result = WsDrain::Gone;
                                break;
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            result = WsDrain::Gone;
                            break;
                        }
                    }
                }
                let _ = tcp.set_nonblocking(false);
                result
            }
        }
    }

    /// Non-blocking check whether an idle pooled connection can still be
    /// reused. Telegram closes idle `/apiws` sockets after ~90s; a socket with
    /// real EOF/RST, a WS close frame or unsolicited data is not safe to hand
    /// to a client. Pending TLS tickets and WS pings are drained instead of
    /// discarding an otherwise healthy socket.
    fn peer_gone(&self) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return true;
        }
        let sock = match &self.transport {
            WsTransport::Tls(t) => t.tcp.as_raw_socket() as usize,
            WsTransport::Plain(tcp) => tcp.as_raw_socket() as usize,
        };
        let mut pfd = PollFd {
            fd: sock,
            events: POLL_RDNORM,
            revents: 0,
        };
        let rc = unsafe { WSAPoll(&mut pfd, 1, 0) };
        if rc == 0 {
            return false;
        }
        if rc < 0 {
            return true;
        }
        if pfd.revents & !POLL_RDNORM != 0 {
            return true;
        }
        if pfd.revents & POLL_RDNORM == 0 {
            return false;
        }
        match self.drain_pending_ws() {
            WsDrain::Gone => true,
            WsDrain::Alive => false,
        }
    }

    #[cfg(test)]
    fn local_buffers(&self) -> (i32, i32) {
        let sock = match &self.transport {
            WsTransport::Tls(t) => t.tcp.as_raw_socket() as usize,
            WsTransport::Plain(tcp) => tcp.as_raw_socket() as usize,
        };
        let mut rcv: i32 = 0;
        let mut snd: i32 = 0;
        let mut len = 4i32;
        unsafe {
            getsockopt(sock, 0xffff, 0x1002, &mut rcv as *mut i32 as *mut i8, &mut len);
            len = 4;
            getsockopt(sock, 0xffff, 0x1001, &mut snd as *mut i32 as *mut i8, &mut len);
        }
        (rcv, snd)
    }
}

// ===================== Warm WebSocket pool =====================

// Telegram closes idle `/apiws` connections after ~90s. Keep pooled sockets
// well below that limit as a safety margin; `peer_gone()` also detects remote
// close proactively every maintenance tick and before handing a socket out.
const WS_POOL_MAX_AGE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WsPoolKey {
    dc: i32,
    media: bool,
    test_dc: bool,
}

struct WsPool {
    pool_size: usize,
    keys: Vec<WsPoolKey>,
    dc_ips: HashMap<i32, Ipv4Addr>,
    buf_kb: u32,
    fronting_first: Arc<AtomicBool>,
    idle: Mutex<HashMap<WsPoolKey, VecDeque<(Arc<WsConn>, Instant)>>>,
    refilling: Mutex<HashSet<WsPoolKey>>,
    next_try: Mutex<HashMap<WsPoolKey, Instant>>,
    backoff_ms: Mutex<HashMap<WsPoolKey, u64>>,
    closed: AtomicBool,
    stop: Arc<AtomicBool>,
    verbose: bool,
}

impl WsPool {
    fn new(
        pool_size: usize,
        dc_ips: HashMap<i32, Ipv4Addr>,
        test_dc: bool,
        buf_kb: u32,
        fronting_first: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        verbose: bool,
    ) -> WsPool {
        let mut keys = Vec::new();
        for dc in dc_ips.keys().copied() {
            for media in [false, true] {
                keys.push(WsPoolKey { dc, media, test_dc });
            }
        }
        WsPool {
            pool_size,
            keys,
            dc_ips,
            buf_kb,
            fronting_first,
            idle: Mutex::new(HashMap::new()),
            refilling: Mutex::new(HashSet::new()),
            next_try: Mutex::new(HashMap::new()),
            backoff_ms: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            stop,
            verbose,
        }
    }

    fn is_enabled_for(&self, dc: i32) -> bool {
        self.pool_size > 0
            && !self.closed.load(Ordering::Relaxed)
            && self.keys.iter().any(|k| k.dc == dc)
    }

    fn start_background(self: &Arc<Self>) -> Option<JoinHandle<()>> {
        if self.pool_size == 0 || self.keys.is_empty() {
            return None;
        }
        let pool = self.clone();
        thread::Builder::new()
            .name("tg-native-ws-pool".into())
            .spawn(move || {
                while !pool.stop.load(Ordering::Relaxed)
                    && !pool.closed.load(Ordering::Relaxed)
                {
                    pool.maintain();
                    // Wake on stop via unpark(); otherwise check pool state
                    // only every two seconds to keep idle CPU at zero.
                    thread::park_timeout(Duration::from_secs(2));
                }
            })
            .ok()
    }

    fn maintain(self: &Arc<Self>) {
        let now = Instant::now();
        let mut need = Vec::new();
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            for key in &self.keys {
                let q = idle.entry(*key).or_default();
                let mut alive = VecDeque::with_capacity(q.len());
                while let Some((ws, created)) = q.pop_front() {
                    if now.duration_since(created) >= WS_POOL_MAX_AGE
                        || ws.is_closed()
                        || ws.peer_gone()
                    {
                        ws.close();
                    } else {
                        alive.push_back((ws, created));
                    }
                }
                *q = alive;
                if q.len() < self.pool_size {
                    let allowed = self
                        .next_try
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(key)
                        .map_or(true, |t| now >= *t);
                    if allowed {
                        let mut refilling =
                            self.refilling.lock().unwrap_or_else(|e| e.into_inner());
                        if refilling.insert(*key) {
                            need.push(*key);
                        }
                    }
                }
            }
        }
        for key in need {
            self.spawn_refill(key);
        }
    }

    fn spawn_refill(self: &Arc<Self>, key: WsPoolKey) {
        let pool = self.clone();
        let spawned = thread::Builder::new()
            .name("tg-native-ws-refill".into())
            .spawn(move || {
                let domain = ws_domains(key.dc, key.media)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let path = if key.test_dc { "/apiws_test" } else { "/apiws" };
                let target_ip = pool.dc_ips.get(&key.dc).copied();
                let mut ok = false;
                if let Ok(ws) = WsConn::connect_direct(
                    target_ip,
                    &domain,
                    path,
                    pool.buf_kb,
                    8000,
                    &pool.fronting_first,
                ) {
                    if pool.stop.load(Ordering::Relaxed)
                        || pool.closed.load(Ordering::Relaxed)
                    {
                        drop(ws);
                    } else {
                        let mut idle = pool.idle.lock().unwrap_or_else(|e| e.into_inner());
                        let q = idle.entry(key).or_default();
                        if q.len() < pool.pool_size {
                            q.push_back((Arc::new(ws), Instant::now()));
                            ok = true;
                        }
                    }
                }
                pool.refilling
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key);
                if ok {
                    pool.backoff_ms
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                    pool.next_try
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                    if pool.verbose {
                        native_log(
                            true,
                            false,
                            &format!(
                                "WS pool refilled DC{}{}{}",
                                key.dc,
                                if key.media { " media" } else { "" },
                                if key.test_dc { " test" } else { "" }
                            ),
                        );
                    }
                } else {
                    let mut bo = pool.backoff_ms.lock().unwrap_or_else(|e| e.into_inner());
                    let cur = bo.get(&key).copied().unwrap_or(1000);
                    let next = (cur * 2).min(60_000);
                    bo.insert(key, next);
                    drop(bo);
                    pool.next_try
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, Instant::now() + Duration::from_millis(cur));
                }
            });
        if spawned.is_err() {
            self.refilling
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
        }
    }

    fn take(&self, dc: i32, media: bool, test_dc: bool) -> Option<Arc<WsConn>> {
        if !self.is_enabled_for(dc) {
            return None;
        }
        let key = WsPoolKey { dc, media, test_dc };
        let now = Instant::now();
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        let q = idle.get_mut(&key)?;
        while let Some((ws, created)) = q.pop_front() {
            if now.duration_since(created) >= WS_POOL_MAX_AGE
                || ws.is_closed()
                || ws.peer_gone()
            {
                ws.close();
                continue;
            }
            return Some(ws);
        }
        None
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        for (_, q) in idle.drain() {
            for (ws, _) in q {
                ws.close();
            }
        }
    }
}

// ===================== HTTP/2 media transport (Cloudflare /api) =====================

const H2_REQUEST_TIMEOUT_MS: i32 = 32_000;
const H2_DOMAIN_COOLDOWN: Duration = Duration::from_secs(30);
const H2_WORKERS: usize = 24;
const H2_MAX_CHANNEL_REQUESTS: usize = 8;
const H2_MAX_CHANNEL_BYTES: usize = 8 * 1024 * 1024;
const H2_MAX_QUEUE_BYTES: usize = 64 * 1024 * 1024;
const H2_MAX_QUEUE_JOBS: usize = 512;
const MAX_PACKET: usize = 4 * 1024 * 1024;
const MAX_PLAIN_PADDING: usize = 256;

struct OwnedHandle(Handle);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct H2Lane {
    _host: String,
    connect: OwnedHandle,
    _session: OwnedHandle,
    failed: AtomicBool,
}

unsafe impl Send for H2Lane {}
unsafe impl Sync for H2Lane {}

impl H2Lane {
    fn connect(host: &str) -> Result<H2Lane, String> {
        let agent = wide("ZapretManager/1.0");
        let session = unsafe {
            WinHttpOpen(agent.as_ptr(), 1, std::ptr::null(), std::ptr::null(), 0)
        };
        if session.is_null() {
            return Err("h2_session".into());
        }
        unsafe {
            WinHttpSetTimeouts(session, 8000, 8000, 15000, H2_REQUEST_TIMEOUT_MS);
        }
        let whost = wide(host);
        let connect = unsafe { WinHttpConnect(session, whost.as_ptr(), 443, 0) };
        if connect.is_null() {
            unsafe { WinHttpCloseHandle(session) };
            return Err("h2_connect".into());
        }
        Ok(H2Lane {
            _host: host.to_string(),
            connect: OwnedHandle(connect),
            _session: OwnedHandle(session),
            failed: AtomicBool::new(false),
        })
    }

    fn request_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout_ms: i32,
    ) -> Result<(u32, Vec<u8>), String> {
        if self.failed.load(Ordering::Relaxed) {
            return Err("h2_lane_failed".into());
        }
        let verb = wide(method);
        let wpath = wide(path);
        let req = unsafe {
            WinHttpOpenRequest(
                self.connect.0,
                verb.as_ptr(),
                wpath.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0x0080_0000, // WINHTTP_FLAG_SECURE
            )
        };
        if req.is_null() {
            return Err("h2_request".into());
        }
        let req = OwnedHandle(req);
        // WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL = 133, HTTP/2 flag = 1.
        let proto_flags: u32 = 1;
        let ok = unsafe {
            WinHttpSetOption(
                req.0,
                133,
                &proto_flags as *const u32 as *const c_void,
                4,
            )
        };
        if ok == 0 {
            return Err("h2_opt_protocol".into());
        }
        if method == "POST" {
            let hdr = wide("Content-Type: application/octet-stream\r\nAccept-Encoding: identity");
            let hdr_len = (hdr.len() - 1) as u32;
            let ok = unsafe {
                WinHttpAddRequestHeaders(req.0, hdr.as_ptr(), hdr_len, 0xA000_0000)
            };
            if ok == 0 {
                return Err("h2_headers".into());
            }
        }
        unsafe {
            WinHttpSetTimeouts(req.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        }
        let (ptr, len, total) = match body {
            Some(b) => (
                b.as_ptr() as *const c_void,
                b.len() as u32,
                b.len() as u32,
            ),
            None => (std::ptr::null(), 0, 0),
        };
        let ok = unsafe {
            WinHttpSendRequest(
                req.0,
                std::ptr::null(),
                0,
                ptr,
                len,
                total,
                0,
            )
        };
        if ok == 0 {
            return Err("h2_send".into());
        }
        let ok = unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) };
        if ok == 0 {
            return Err("h2_receive".into());
        }
        // WINHTTP_OPTION_HTTP_PROTOCOL_USED = 134.
        let mut used: u32 = 0;
        let mut used_len = 4u32;
        let qok = unsafe {
            WinHttpQueryOption(
                req.0,
                134,
                &mut used as *mut u32 as *mut c_void,
                &mut used_len,
            )
        };
        if qok == 0 || (used & 1) == 0 {
            return Err(format!("h2_downgrade({used})"));
        }
        let mut status: u32 = 0;
        let mut status_len = 4u32;
        let hok = unsafe {
            WinHttpQueryHeaders(
                req.0,
                19 | 0x2000_0000, // WINHTTP_QUERY_STATUS_CODE | FLAG_NUMBER
                std::ptr::null(),
                &mut status as *mut u32 as *mut c_void,
                &mut status_len,
                std::ptr::null_mut(),
            )
        };
        if hok == 0 {
            return Err("h2_status".into());
        }
        let data = read_h2_body(req.0)?;
        Ok((status, data))
    }

    fn preflight(&self, timeout_ms: i32) -> Result<(), String> {
        let (status, _) = self.request_raw("HEAD", "/api", None, timeout_ms)?;
        if (200..300).contains(&status) || status == 405 || status == 501 {
            Ok(())
        } else {
            Err(format!("h2_preflight_http_{status}"))
        }
    }

    fn post(&self, body: &[u8]) -> Result<Vec<u8>, H2Error> {
        let (status, data) = self
            .request_raw("POST", "/api", Some(body), H2_REQUEST_TIMEOUT_MS)
            .map_err(H2Error::Net)?;
        if matches!(status, 403 | 404 | 429 | 444) {
            return Err(H2Error::Transport(-(status as i32)));
        }
        if status != 200 {
            return Err(H2Error::Net(format!("h2_http_{status}")));
        }
        if data.len() > MAX_PACKET {
            return Err(H2Error::Net("h2_response_too_large".into()));
        }
        if data.len() % 4 != 0 {
            return Err(H2Error::Net("h2_response_unaligned".into()));
        }
        if data.len() == 4 {
            let code = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            if code < 0 {
                return Err(H2Error::Transport(code));
            }
        }
        Ok(data)
    }
}

fn read_h2_body(req: Handle) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let mut avail: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req, &mut avail) };
        if ok == 0 {
            return Err("h2_avail".into());
        }
        if avail == 0 {
            break;
        }
        let mut remaining = avail as usize;
        while remaining > 0 {
            let want = remaining.min(65536);
            let mut buf = vec![0u8; want];
            let mut read: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(
                    req,
                    buf.as_mut_ptr() as *mut c_void,
                    want as u32,
                    &mut read,
                )
            };
            if ok == 0 {
                return Err("h2_read".into());
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > MAX_PACKET {
                return Err("h2_body_too_large".into());
            }
            remaining = remaining.saturating_sub(read as usize);
        }
    }
    Ok(out)
}

enum H2Error {
    Transport(i32),
    Net(String),
}

struct H2Job {
    lane: Arc<H2Lane>,
    host: String,
    body: Vec<u8>,
    channel: Arc<H2Channel>,
}

struct H2Queue {
    jobs: VecDeque<H2Job>,
    queued_bytes: usize,
}

struct H2Runtime {
    stop: Arc<AtomicBool>,
    verbose: bool,
    closed: AtomicBool,
    workers_started: AtomicBool,
    open_lock: Mutex<()>,
    queue: Mutex<H2Queue>,
    cv: Condvar,
    lanes: Mutex<HashMap<String, Arc<H2Lane>>>,
    failed_until: Mutex<HashMap<String, Instant>>,
}

impl H2Runtime {
    fn new(stop: Arc<AtomicBool>, verbose: bool) -> Arc<H2Runtime> {
        Arc::new(H2Runtime {
            stop,
            verbose,
            closed: AtomicBool::new(false),
            workers_started: AtomicBool::new(false),
            open_lock: Mutex::new(()),
            queue: Mutex::new(H2Queue {
                jobs: VecDeque::new(),
                queued_bytes: 0,
            }),
            cv: Condvar::new(),
            lanes: Mutex::new(HashMap::new()),
            failed_until: Mutex::new(HashMap::new()),
        })
    }

    fn ensure_workers(self: &Arc<Self>) {
        if self.workers_started.swap(true, Ordering::SeqCst) {
            return;
        }
        for i in 0..H2_WORKERS {
            let rt = self.clone();
            let _ = thread::Builder::new()
                .name(format!("tg-native-h2-{i}"))
                .spawn(move || h2_worker_loop(rt));
        }
    }

    fn set_failed(&self, host: &str) {
        self.failed_until
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(host.to_string(), Instant::now() + H2_DOMAIN_COOLDOWN);
    }

    fn mark_lane_failed(&self, host: &str, lane: &Arc<H2Lane>) {
        lane.failed.store(true, Ordering::SeqCst);
        self.set_failed(host);
        let mut lanes = self.lanes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = lanes.get(host) {
            if Arc::ptr_eq(existing, lane) {
                lanes.remove(host);
            }
        }
    }

    fn enqueue(
        self: &Arc<Self>,
        lane: Arc<H2Lane>,
        host: String,
        body: Vec<u8>,
        channel: Arc<H2Channel>,
    ) -> bool {
        if self.closed.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
            return false;
        }
        self.ensure_workers();
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
            return false;
        }
        let len = body.len();
        if q.jobs.len() >= H2_MAX_QUEUE_JOBS || q.queued_bytes + len > H2_MAX_QUEUE_BYTES {
            return false;
        }
        q.queued_bytes += len;
        q.jobs.push_back(H2Job {
            lane,
            host,
            body,
            channel,
        });
        self.cv.notify_one();
        true
    }

    fn open_channel(
        self: &Arc<Self>,
        cfg: &NativeConfig,
        dc: i32,
    ) -> Option<Arc<H2Channel>> {
        if self.closed.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
            return None;
        }
        let _guard = self.open_lock.lock().unwrap_or_else(|e| e.into_inner());
        let custom = !cfg.cfproxy_user_domains.is_empty();
        let mut bases: Vec<String> = if custom {
            cfg.cfproxy_user_domains.clone()
        } else {
            cfg.cf_domains
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default()
        };
        let active = cfg.cf_active.lock().ok().and_then(|g| g.get(&dc).cloned());
        if let Some(a) = active.as_ref() {
            if let Some(pos) = bases.iter().position(|b| b == a) {
                let d = bases.remove(pos);
                bases.insert(0, d);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        for base in bases {
            if Instant::now() >= deadline {
                break;
            }
            let host = format!("kws{dc}.{base}");
            let now = Instant::now();
            let cooling = self
                .failed_until
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&host)
                .map_or(false, |t| *t > now)
                || (!custom
                    && cfg
                        .cf_cooldown
                        .lock()
                        .map(|g| g.get(&base).map_or(false, |t| *t > now))
                        .unwrap_or(false));
            if cooling {
                continue;
            }
            let existing = self
                .lanes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&host)
                .cloned();
            let lane = if let Some(l) = existing {
                if l.failed.load(Ordering::SeqCst) {
                    self.lanes
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&host);
                    continue;
                }
                l
            } else {
                let lane = match H2Lane::connect(&host) {
                    Ok(l) => l,
                    Err(_) => {
                        self.set_failed(&host);
                        if !custom {
                            if let Ok(mut g) = cfg.cf_cooldown.lock() {
                                g.insert(base.clone(), Instant::now() + H2_DOMAIN_COOLDOWN);
                            }
                        }
                        continue;
                    }
                };
                let remaining = deadline.saturating_duration_since(Instant::now());
                let timeout_ms = (remaining.as_millis() as i32).clamp(1200, 5000);
                if lane.preflight(timeout_ms).is_err() {
                    self.set_failed(&host);
                    if !custom {
                        if let Ok(mut g) = cfg.cf_cooldown.lock() {
                            g.insert(base.clone(), Instant::now() + H2_DOMAIN_COOLDOWN);
                        }
                    }
                    continue;
                }
                let lane = Arc::new(lane);
                self.lanes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(host.clone(), lane.clone());
                if let Ok(mut g) = cfg.cf_cooldown.lock() {
                    g.remove(&base);
                }
                lane
            };
            if let Ok(mut g) = cfg.cf_active.lock() {
                g.insert(dc, base.clone());
            }
            let channel = Arc::new(H2Channel::new(
                self.clone(),
                lane,
                host,
                dc,
                cfg.verbose,
            ));
            if cfg.verbose {
                native_log(
                    true,
                    false,
                    &format!("H2 lane ready DC{dc} host=kws{dc}.{base}"),
                );
            }
            return Some(channel);
        }
        None
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let drained: Vec<H2Job> = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let jobs = q.jobs.drain(..).collect();
            q.queued_bytes = 0;
            jobs
        };
        for job in drained {
            let len = job.body.len();
            job.channel
                .finish_job(len, Err(H2Error::Net("h2_closed".into())));
        }
        self.cv.notify_all();
    }
}

fn h2_worker_loop(rt: Arc<H2Runtime>) {
    loop {
        let job = {
            let mut q = rt.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = q.jobs.pop_front() {
                    q.queued_bytes = q.queued_bytes.saturating_sub(job.body.len());
                    break Some(job);
                }
                if rt.closed.load(Ordering::Relaxed) || rt.stop.load(Ordering::Relaxed) {
                    break None;
                }
                let (g, _) = rt
                    .cv
                    .wait_timeout(q, Duration::from_millis(500))
                    .unwrap_or_else(|e| e.into_inner());
                q = g;
            }
        };
        let Some(job) = job else {
            break;
        };
        let len = job.body.len();
        if job.channel.is_closed() || rt.closed.load(Ordering::Relaxed) {
            job.channel
                .finish_job(len, Err(H2Error::Net("h2_channel_closed".into())));
            continue;
        }
        let res = job.lane.post(&job.body);
        if let Err(H2Error::Net(ref e)) = res {
            job.lane.failed.store(true, Ordering::SeqCst);
            rt.mark_lane_failed(&job.host, &job.lane);
            if rt.verbose {
                native_log(true, false, &format!("H2 request failed on {}: {e}", job.host));
            }
        }
        job.channel.finish_job(len, res);
    }
}

struct H2ChanState {
    closed: bool,
    fatal: bool,
    error_code: Option<i32>,
    replies: VecDeque<Vec<u8>>,
    reply_bytes: usize,
    inflight: usize,
    pending_bytes: usize,
}

struct H2Channel {
    runtime: Arc<H2Runtime>,
    lane: Arc<H2Lane>,
    host: String,
    _dc: i32,
    _verbose: bool,
    state: Mutex<H2ChanState>,
    cv: Condvar,
}

enum WriterItem {
    Reply(Vec<u8>),
    Code(i32),
    Close,
}

impl H2Channel {
    fn new(
        runtime: Arc<H2Runtime>,
        lane: Arc<H2Lane>,
        host: String,
        dc: i32,
        verbose: bool,
    ) -> H2Channel {
        H2Channel {
            runtime,
            lane,
            host,
            _dc: dc,
            _verbose: verbose,
            state: Mutex::new(H2ChanState {
                closed: false,
                fatal: false,
                error_code: None,
                replies: VecDeque::new(),
                reply_bytes: 0,
                inflight: 0,
                pending_bytes: 0,
            }),
            cv: Condvar::new(),
        }
    }

    fn is_closed(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .closed
    }

    fn reserve(&self, len: usize) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if st.closed || st.fatal {
                return false;
            }
            if st.inflight < H2_MAX_CHANNEL_REQUESTS
                && st.pending_bytes + len <= H2_MAX_CHANNEL_BYTES
            {
                st.inflight += 1;
                st.pending_bytes += len;
                return true;
            }
            if self.runtime.stop.load(Ordering::Relaxed)
                || self.runtime.closed.load(Ordering::Relaxed)
            {
                st.closed = true;
                st.fatal = true;
                self.cv.notify_all();
                return false;
            }
            let (g, _) = self
                .cv
                .wait_timeout(st, Duration::from_millis(200))
                .unwrap_or_else(|e| e.into_inner());
            st = g;
        }
    }

    fn finish_job(&self, len: usize, res: Result<Vec<u8>, H2Error>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.inflight = st.inflight.saturating_sub(1);
        st.pending_bytes = st.pending_bytes.saturating_sub(len);
        if !st.closed {
            match res {
                Ok(reply) => {
                    if !reply.is_empty() {
                        if st.reply_bytes + reply.len() > H2_MAX_CHANNEL_BYTES
                            || st.replies.len() >= 16
                        {
                            st.closed = true;
                            st.fatal = true;
                            st.replies.clear();
                            st.reply_bytes = 0;
                        } else {
                            st.reply_bytes += reply.len();
                            st.replies.push_back(reply);
                        }
                    }
                }
                Err(H2Error::Transport(code)) => {
                    st.closed = true;
                    st.error_code = Some(code);
                    st.replies.clear();
                    st.reply_bytes = 0;
                }
                Err(H2Error::Net(_)) => {
                    st.closed = true;
                    st.fatal = true;
                    st.replies.clear();
                    st.reply_bytes = 0;
                }
            }
        }
        self.cv.notify_all();
    }

    fn next_writer(&self) -> WriterItem {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(code) = st.error_code.take() {
                st.closed = true;
                st.fatal = true;
                st.replies.clear();
                st.reply_bytes = 0;
                self.cv.notify_all();
                return WriterItem::Code(code);
            }
            if !st.replies.is_empty() {
                let r = st.replies.pop_front().unwrap();
                st.reply_bytes = st.reply_bytes.saturating_sub(r.len());
                self.cv.notify_all();
                return WriterItem::Reply(r);
            }
            if st.closed {
                return WriterItem::Close;
            }
            if self.runtime.stop.load(Ordering::Relaxed)
                || self.runtime.closed.load(Ordering::Relaxed)
            {
                st.closed = true;
                return WriterItem::Close;
            }
            let (g, _) = self
                .cv
                .wait_timeout(st, Duration::from_millis(200))
                .unwrap_or_else(|e| e.into_inner());
            st = g;
        }
    }

    fn abort(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        st.fatal = true;
        if st.error_code.is_none() {
            st.replies.clear();
            st.reply_bytes = 0;
        }
        self.cv.notify_all();
    }
}

fn parse_h2_packet(proto: &[u8; 4], buf: &mut Vec<u8>) -> Result<Option<Vec<u8>>, ()> {
    if buf.is_empty() {
        return Ok(None);
    }
    if proto == &PROTO_ABRIDGED {
        let first = buf[0];
        let mut words = (first & 0x7f) as usize;
        let header;
        if words == 0x7f {
            if buf.len() < 4 {
                return Ok(None);
            }
            words = (buf[1] as usize)
                | ((buf[2] as usize) << 8)
                | ((buf[3] as usize) << 16);
            header = 4;
        } else {
            header = 1;
        }
        let length = match words.checked_mul(4) {
            Some(v) => v,
            None => return Err(()),
        };
        if length < 24 || length > MAX_PACKET {
            return Err(());
        }
        if buf.len() < header + length {
            return Ok(None);
        }
        let body = buf[header..header + length].to_vec();
        buf.drain(..header + length);
        Ok(Some(body))
    } else {
        if buf.len() < 4 {
            return Ok(None);
        }
        let val = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let length = (val & 0x7fff_ffff) as usize;
        let secure = proto == &PROTO_SECURE;
        let max = MAX_PACKET + if secure { MAX_PLAIN_PADDING } else { 0 };
        if length < 24 || length > max {
            return Err(());
        }
        if buf.len() < 4 + length {
            return Ok(None);
        }
        let mut body = buf[4..4 + length].to_vec();
        buf.drain(..4 + length);
        if secure {
            if body.len() < 20 {
                return Err(());
            }
            let (packet_length, max_padding) = if body[..8] == [0u8; 8] {
                let l = u32::from_le_bytes([body[16], body[17], body[18], body[19]]) as usize;
                (20usize.saturating_add(l), MAX_PLAIN_PADDING)
            } else {
                (24 + ((length.saturating_sub(24)) / 16) * 16, 15usize)
            };
            if packet_length < 24 || packet_length > length {
                return Err(());
            }
            let padding = length - packet_length;
            if padding > max_padding {
                return Err(());
            }
            body.truncate(packet_length);
        }
        if body.len() % 4 != 0 || body.len() > MAX_PACKET {
            return Err(());
        }
        Ok(Some(body))
    }
}

fn encode_reply(body: &[u8], proto: &[u8; 4]) -> Result<Vec<u8>, ()> {
    if body.is_empty() || body.len() % 4 != 0 || body.len() > MAX_PACKET {
        return Err(());
    }
    if proto == &PROTO_ABRIDGED {
        let words = body.len() / 4;
        let mut out = Vec::with_capacity(body.len() + 4);
        if words < 0x7f {
            out.push(words as u8);
        } else {
            out.push(0x7f);
            out.push((words & 0xff) as u8);
            out.push(((words >> 8) & 0xff) as u8);
            out.push(((words >> 16) & 0xff) as u8);
        }
        out.extend_from_slice(body);
        Ok(out)
    } else {
        let padding: Vec<u8> = if proto == &PROTO_SECURE {
            let r = tgproxy::random_bytes(1);
            let n = r.first().map(|b| (*b as usize) % 4).unwrap_or(0);
            tgproxy::random_bytes(n)
        } else {
            Vec::new()
        };
        let total = body.len() + padding.len();
        let mut out = Vec::with_capacity(4 + total);
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(&padding);
        Ok(out)
    }
}

fn bridge_h2(
    mut client: TcpStream,
    channel: Arc<H2Channel>,
    mut up: CryptoHalf,
    mut down: CryptoHalfDown,
    proto: [u8; 4],
    stop: &Arc<AtomicBool>,
    verbose: bool,
    dc: i32,
) {
    let Ok(mut client_write) = client.try_clone() else {
        channel.abort();
        return;
    };
    let ch_writer = channel.clone();
    let stop_writer = stop.clone();
    let verbose_writer = verbose;
    let dc_writer = dc;
    let _ = client_write.set_write_timeout(Some(Duration::from_secs(10)));
    let writer = thread::Builder::new()
        .name("tg-native-h2-writer".into())
        .spawn(move || {
            let mut total_down: u64 = 0;
            loop {
                if stop_writer.load(Ordering::Relaxed) {
                    break;
                }
                match ch_writer.next_writer() {
                    WriterItem::Reply(body) => {
                        let frame = match encode_reply(&body, &proto) {
                            Ok(f) => f,
                            Err(_) => {
                                ch_writer.abort();
                                break;
                            }
                        };
                        let mut enc = frame;
                        down.clt_enc.apply(&mut enc);
                        total_down += body.len() as u64;
                        if client_write.write_all(&enc).is_err() {
                            break;
                        }
                    }
                    WriterItem::Code(code) => {
                        let body = code.to_le_bytes().to_vec();
                        if let Ok(frame) = encode_reply(&body, &proto) {
                            let mut enc = frame;
                            down.clt_enc.apply(&mut enc);
                            let _ = client_write.write_all(&enc);
                        }
                        total_down += 4;
                        break;
                    }
                    WriterItem::Close => break,
                }
            }
            if verbose_writer {
                native_log(
                    true,
                    false,
                    &format!("H2 writer DC{dc_writer} -> client {total_down} bytes"),
                );
            }
            let _ = client_write.shutdown(Shutdown::Both);
            ch_writer.abort();
        })
        .ok();

    let _ = client.set_read_timeout(Some(Duration::from_millis(500)));
    let mut plain_buf: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 65536];
    let mut total_up: u64 = 0;
    'outer: loop {
        if stop.load(Ordering::Relaxed) || channel.is_closed() {
            break;
        }
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut chunk = buf[..n].to_vec();
                up.clt_dec.apply(&mut chunk);
                total_up += n as u64;
                plain_buf.extend_from_slice(&chunk);
                loop {
                    match parse_h2_packet(&proto, &mut plain_buf) {
                        Ok(Some(body)) => {
                            let len = body.len();
                            if !channel.reserve(len) {
                                break 'outer;
                            }
                            if !channel.runtime.enqueue(
                                channel.lane.clone(),
                                channel.host.clone(),
                                body,
                                channel.clone(),
                            ) {
                                channel.finish_job(
                                    len,
                                    Err(H2Error::Net("h2_queue_full".into())),
                                );
                                break 'outer;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            if verbose {
                                native_log(
                                    true,
                                    false,
                                    &format!("H2 DC{dc}: invalid native packet framing"),
                                );
                            }
                            break 'outer;
                        }
                    }
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    channel.abort();
    if let Some(h) = writer {
        let _ = h.join();
    }
    if verbose {
        native_log(
            true,
            false,
            &format!(
                "H2 session DC{dc} closed, client->TG {total_up} bytes via {}",
                channel.host
            ),
        );
    }
}

// ===================== MTProto handshake / crypto =====================

fn parse_client_handshake(
    handshake: &[u8; HANDSHAKE_LEN],
    secret: &[u8; 16],
) -> Option<(i16, [u8; 4], [u8; 48])> {
    let mut prekey_iv = [0u8; 48];
    prekey_iv.copy_from_slice(&handshake[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]);
    let mut key_input = Vec::with_capacity(32 + 16);
    key_input.extend_from_slice(&prekey_iv[..PREKEY_LEN]);
    key_input.extend_from_slice(secret);
    let key = sha256_raw(&key_input);
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&prekey_iv[PREKEY_LEN..PREKEY_LEN + IV_LEN]);
    let mut ctr = AesCtr256::new(&key, &iv);
    let mut decrypted = *handshake;
    ctr.apply(&mut decrypted);
    let proto = [
        decrypted[PROTO_TAG_POS],
        decrypted[PROTO_TAG_POS + 1],
        decrypted[PROTO_TAG_POS + 2],
        decrypted[PROTO_TAG_POS + 3],
    ];
    if proto != PROTO_ABRIDGED && proto != PROTO_INTERMEDIATE && proto != PROTO_SECURE {
        return None;
    }
    let dc_idx = i16::from_le_bytes([decrypted[DC_IDX_POS], decrypted[DC_IDX_POS + 1]]);
    if dc_idx == 0 {
        return None;
    }
    Some((dc_idx, proto, prekey_iv))
}

fn generate_relay_init(proto: [u8; 4], dc_idx: i16) -> [u8; HANDSHAKE_LEN] {
    const RESERVED_STARTS: [[u8; 4]; 7] = [
        *b"HEAD",
        *b"POST",
        *b"GET ",
        [0xEE, 0xEE, 0xEE, 0xEE],
        [0xDD, 0xDD, 0xDD, 0xDD],
        [0x16, 0x03, 0x01, 0x02],
        *b"OPTI",
    ];
    let mut rnd = loop {
        let bytes = tgproxy::random_bytes(HANDSHAKE_LEN);
        if bytes.len() != HANDSHAKE_LEN {
            continue;
        }
        if bytes[0] == 0xEF {
            continue;
        }
        if RESERVED_STARTS.iter().any(|s| bytes[..4] == s[..]) {
            continue;
        }
        if bytes[4..8] == [0u8; 4] {
            continue;
        }
        break bytes;
    };
    let mut enc_key = [0u8; 32];
    enc_key.copy_from_slice(&rnd[SKIP_LEN..SKIP_LEN + PREKEY_LEN]);
    let mut enc_iv = [0u8; 16];
    enc_iv.copy_from_slice(&rnd[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]);
    let mut ctr = AesCtr256::new(&enc_key, &enc_iv);
    let mut keystream = [0u8; HANDSHAKE_LEN];
    ctr.apply(&mut keystream);
    let mut tail = [0u8; 8];
    tail[..4].copy_from_slice(&proto);
    tail[4..6].copy_from_slice(&dc_idx.to_le_bytes());
    let extra = tgproxy::random_bytes(2);
    if extra.len() == 2 {
        tail[6] = extra[0];
        tail[7] = extra[1];
    }
    for i in 0..8 {
        rnd[PROTO_TAG_POS + i] = tail[i] ^ keystream[PROTO_TAG_POS + i];
    }
    let mut out = [0u8; HANDSHAKE_LEN];
    out.copy_from_slice(&rnd);
    out
}

struct CryptoHalf {
    clt_dec: AesCtr256,
    tg_enc: AesCtr256,
}

struct CryptoHalfDown {
    tg_dec: AesCtr256,
    clt_enc: AesCtr256,
}

fn build_crypto(secret: &[u8; 16], prekey_iv: &[u8; 48], relay_init: &[u8; 64]) -> (CryptoHalf, CryptoHalfDown) {
    let mut key_input = Vec::with_capacity(48);
    key_input.extend_from_slice(&prekey_iv[..PREKEY_LEN]);
    key_input.extend_from_slice(secret);
    let clt_dec_key = sha256_raw(&key_input);
    let mut clt_dec_iv = [0u8; 16];
    clt_dec_iv.copy_from_slice(&prekey_iv[PREKEY_LEN..PREKEY_LEN + IV_LEN]);
    let mut clt_dec = AesCtr256::new(&clt_dec_key, &clt_dec_iv);
    clt_dec.skip(HANDSHAKE_LEN);

    let mut rev_prekey = *prekey_iv;
    rev_prekey.reverse();
    let mut enc_input = Vec::with_capacity(48);
    enc_input.extend_from_slice(&rev_prekey[..PREKEY_LEN]);
    enc_input.extend_from_slice(secret);
    let clt_enc_key = sha256_raw(&enc_input);
    let mut clt_enc_iv = [0u8; 16];
    clt_enc_iv.copy_from_slice(&rev_prekey[PREKEY_LEN..PREKEY_LEN + IV_LEN]);
    let clt_enc = AesCtr256::new(&clt_enc_key, &clt_enc_iv);

    let mut relay_key = [0u8; 32];
    relay_key.copy_from_slice(&relay_init[SKIP_LEN..SKIP_LEN + PREKEY_LEN]);
    let mut relay_iv = [0u8; 16];
    relay_iv.copy_from_slice(&relay_init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]);
    let mut tg_enc = AesCtr256::new(&relay_key, &relay_iv);
    tg_enc.skip(HANDSHAKE_LEN);

    let mut relay_slice = [0u8; 48];
    relay_slice.copy_from_slice(&relay_init[SKIP_LEN..SKIP_LEN + 48]);
    relay_slice.reverse();
    let mut tg_dec_key = [0u8; 32];
    tg_dec_key.copy_from_slice(&relay_slice[..KEY_LEN]);
    let mut tg_dec_iv = [0u8; 16];
    tg_dec_iv.copy_from_slice(&relay_slice[KEY_LEN..KEY_LEN + IV_LEN]);
    let tg_dec = AesCtr256::new(&tg_dec_key, &tg_dec_iv);

    (CryptoHalf { clt_dec, tg_enc }, CryptoHalfDown { tg_dec, clt_enc })
}

struct MsgSplitter {
    proto: u32,
    cipher_buf: Vec<u8>,
    plain_buf: Vec<u8>,
    disabled: bool,
}

impl MsgSplitter {
    fn new(proto: u32) -> MsgSplitter {
        MsgSplitter {
            proto,
            cipher_buf: Vec::new(),
            plain_buf: Vec::new(),
            disabled: false,
        }
    }

    fn split(&mut self, chunk: &[u8], plain: &[u8]) -> Vec<Vec<u8>> {
        if chunk.is_empty() {
            return Vec::new();
        }
        if self.disabled {
            return vec![chunk.to_vec()];
        }
        self.cipher_buf.extend_from_slice(chunk);
        self.plain_buf.extend_from_slice(plain);
        let mut parts = Vec::new();
        let mut offset = 0usize;
        let buf_len = self.cipher_buf.len();
        while offset < buf_len {
            let avail = buf_len - offset;
            let packet_len = match self.next_packet_len(offset, avail) {
                Some(n) => n,
                None => break,
            };
            if packet_len == 0 {
                parts.push(self.cipher_buf[offset..].to_vec());
                offset = buf_len;
                self.disabled = true;
                break;
            }
            parts.push(self.cipher_buf[offset..offset + packet_len].to_vec());
            offset += packet_len;
        }
        if offset > 0 {
            self.cipher_buf.drain(..offset);
            self.plain_buf.drain(..offset.min(self.plain_buf.len()));
        }
        parts
    }

    fn flush(&mut self) -> Vec<Vec<u8>> {
        if self.cipher_buf.is_empty() {
            return Vec::new();
        }
        let tail = self.cipher_buf.clone();
        self.cipher_buf.clear();
        self.plain_buf.clear();
        vec![tail]
    }

    fn next_packet_len(&self, offset: usize, avail: usize) -> Option<usize> {
        if avail == 0 || offset >= self.plain_buf.len() {
            return None;
        }
        if self.proto == PROTO_ABRIDGED_INT {
            let first = self.plain_buf[offset];
            let (payload_len, header_len) = if first == 0x7F || first == 0xFF {
                if avail < 4 || offset + 4 > self.plain_buf.len() {
                    return None;
                }
                let raw = u32::from_le_bytes([
                    0,
                    self.plain_buf[offset + 1],
                    self.plain_buf[offset + 2],
                    self.plain_buf[offset + 3],
                ]);
                ((raw as usize) * 4, 4)
            } else {
                (((first & 0x7F) as usize) * 4, 1)
            };
            if payload_len == 0 {
                return Some(0);
            }
            let total = header_len + payload_len;
            if avail < total {
                None
            } else {
                Some(total)
            }
        } else if self.proto == PROTO_INTERMEDIATE_INT || self.proto == PROTO_PADDED_INTERMEDIATE_INT {
            if avail < 4 || offset + 4 > self.plain_buf.len() {
                return None;
            }
            let raw = u32::from_le_bytes([
                self.plain_buf[offset],
                self.plain_buf[offset + 1],
                self.plain_buf[offset + 2],
                self.plain_buf[offset + 3],
            ]);
            let payload_len = (raw & 0x7FFF_FFFF) as usize;
            if payload_len == 0 {
                return Some(0);
            }
            let total = 4 + payload_len;
            if avail < total {
                None
            } else {
                Some(total)
            }
        } else {
            Some(0)
        }
    }
}

// ===================== client handling / bridges =====================

fn handle_client(mut stream: TcpStream, cfg: NativeConfig, stop: Arc<AtomicBool>) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut handshake = [0u8; HANDSHAKE_LEN];
    if stream.read_exact(&mut handshake).is_err() {
        return Err("handshake_read".into());
    }
    let Some((dc_idx_raw, proto, prekey_iv)) = parse_client_handshake(&handshake, &cfg.secret) else {
        native_log(cfg.verbose, true, "bad client handshake (wrong secret or protocol)");
        return Err("bad_handshake".into());
    };
    let dc_signed = dc_idx_raw as i32;
    let is_media = dc_signed < 0;
    let mut dc = dc_signed.abs();
    let is_test_dc = cfg.force_test_dc || dc >= 10000;
    if dc >= 10000 {
        dc -= 10000;
    }
    let proto_int = if proto == PROTO_ABRIDGED {
        PROTO_ABRIDGED_INT
    } else if proto == PROTO_INTERMEDIATE {
        PROTO_INTERMEDIATE_INT
    } else {
        PROTO_PADDED_INTERMEDIATE_INT
    };
    let relay_init = generate_relay_init(proto, dc_idx_raw as i16);
    let (up_ctx, down_ctx) = build_crypto(&cfg.secret, &prekey_iv, &relay_init);
    if cfg.verbose {
        native_log(
            true,
            false,
            &format!(
                "client DC{}{}{} -> trying WebSocket",
                dc,
                if is_media { " media" } else { "" },
                if is_test_dc { " test" } else { "" }
            ),
        );
    }
    let fallback_ip = if is_test_dc {
        dc_test_ip(dc).and_then(|s| s.parse::<Ipv4Addr>().ok())
    } else {
        cfg.dc_redirects
            .get(&dc)
            .copied()
            .or_else(|| {
                if dc == 203 {
                    cfg.dc_redirects.get(&2).copied()
                } else {
                    None
                }
            })
            .or_else(|| dc_default_ip(dc).and_then(|s| s.parse::<Ipv4Addr>().ok()))
    };
    let mut last_err = String::new();
    // 1. Pre-warmed direct WebSocket pool (like Flowseal's ws_pool): only for
    // DCs configured in DC -> IP and when pool_size > 0.
    if let Some(pool) = cfg.pool.as_ref() {
        if let Some(ws) = pool.take(dc, is_media, is_test_dc) {
            match ws.send(&relay_init) {
                Ok(()) => {
                    if cfg.verbose {
                        native_log(
                            true,
                            false,
                            &format!(
                                "WS pool hit DC{}{}{}; relay init sent",
                                dc,
                                if is_media { " media" } else { "" },
                                if is_test_dc { " test" } else { "" }
                            ),
                        );
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    bridge_ws(
                        stream,
                        ws,
                        up_ctx,
                        down_ctx,
                        proto_int,
                        &stop,
                        cfg.verbose,
                        dc,
                        true,
                    );
                    return Ok(());
                }
                Err(e) => {
                    last_err = format!("ws_send_init:{e}");
                    ws.close();
                }
            }
        }
    }
    // 1b. Direct WebSocket one-shot fallback when the pool is disabled or
    // empty (cold start, DC not listed in DC -> IP, pool_size = 0).
    let path = if is_test_dc { "/apiws_test" } else { "/apiws" };
    for domain in ws_domains(dc, is_media) {
        match WsConn::connect_direct(
            fallback_ip,
            &domain,
            path,
            cfg.buf_kb,
            8000,
            &cfg.fronting_first,
        ) {
            Ok(ws) => {
                let ws = Arc::new(ws);
                if let Err(e) = ws.send(&relay_init) {
                    last_err = format!("ws_send_init:{e}");
                    continue;
                }
                if cfg.verbose {
                    native_log(
                        true,
                        false,
                        &format!("WS connected: {domain}{path}; relay init sent"),
                    );
                }
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                bridge_ws(
                    stream,
                    ws,
                    up_ctx,
                    down_ctx,
                    proto_int,
                    &stop,
                    cfg.verbose,
                    dc,
                    true,
                );
                return Ok(());
            }
            Err(e) => {
                last_err = e;
                if cfg.verbose {
                    native_log(
                        true,
                        false,
                        &format!("WS connect failed {domain}{path}: {last_err}"),
                    );
                }
            }
        }
    }
    // 2. Cloudflare Worker fallback (custom domains configured by the user).
    if cfg.cfproxy_worker_enabled && !cfg.cfproxy_worker_domains.is_empty() && !is_test_dc {
        if let Some(ip) = fallback_ip {
            let query_path = format!("/apiws?dst={ip}&dc={dc}");
            for worker in &cfg.cfproxy_worker_domains {
                match WsConn::connect_http(
                    worker,
                    &query_path,
                    !cfg.no_secure,
                    6000,
                    cfg.buf_kb,
                ) {
                    Ok(ws) => {
                        let ws = Arc::new(ws);
                        if ws.send(&relay_init).is_err() {
                            last_err = "ws_send_init".into();
                            continue;
                        }
                        if cfg.verbose {
                            native_log(true, false, &format!("CF Worker WS connected: {worker}{query_path}"));
                        }
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        bridge_ws(
                            stream,
                            ws,
                            up_ctx,
                            down_ctx,
                            proto_int,
                            &stop,
                            cfg.verbose,
                            dc,
                            false,
                        );
                        return Ok(());
                    }
                    Err(e) => {
                        last_err = e;
                        if cfg.verbose {
                            native_log(true, false, &format!("CF Worker connect failed {worker}: {last_err}"));
                        }
                    }
                }
            }
        }
    }
    // 3. Cloudflare proxy: HTTP/2 media lanes first (when enabled), then
    // Cloudflare WebSocket fallback.
    if cfg.cfproxy && !is_test_dc {
        if is_media {
            if let Some(h2) = cfg.h2.as_ref() {
                if let Some(channel) = h2.open_channel(&cfg, dc) {
                    if cfg.verbose {
                        native_log(
                            true,
                            false,
                            &format!("H2 media DC{dc} -> {}", channel.host),
                        );
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    bridge_h2(
                        stream,
                        channel,
                        up_ctx,
                        down_ctx,
                        proto,
                        &stop,
                        cfg.verbose,
                        dc,
                    );
                    return Ok(());
                } else if cfg.verbose {
                    native_log(
                        true,
                        false,
                        &format!("H2 DC{dc} unavailable; trying CF proxy WebSocket"),
                    );
                }
            }
        }
        let custom = !cfg.cfproxy_user_domains.is_empty();
        let mut bases: Vec<String> = if custom {
            cfg.cfproxy_user_domains.clone()
        } else {
            cfg.cf_domains
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default()
        };
        // Remember the last working domain per DC (like Flowseal's balancer)
        // and try it first so healthy sessions do not pay a failed-connect
        // timeout on every new Telegram connection.
        let active = cfg.cf_active.lock().ok().and_then(|g| g.get(&dc).cloned());
        if let Some(a) = active.as_ref() {
            if let Some(pos) = bases.iter().position(|b| b == a) {
                let d = bases.remove(pos);
                bases.insert(0, d);
            }
        }
        let now = std::time::Instant::now();
        let mut tried = 0usize;
        for base in bases {
            if tried >= 6 {
                break;
            }
            if !custom && active.as_deref() != Some(base.as_str()) {
                let cooling = cfg
                    .cf_cooldown
                    .lock()
                    .map(|g| g.get(&base).map_or(false, |t| *t > now))
                    .unwrap_or(false);
                if cooling {
                    continue;
                }
            }
            tried += 1;
            let domain = format!("kws{dc}.{base}");
            match WsConn::connect_http(
                &domain,
                "/apiws",
                !cfg.no_secure,
                3500,
                cfg.buf_kb,
            ) {
                Ok(ws) => {
                    let ws = Arc::new(ws);
                    if ws.send(&relay_init).is_err() {
                        last_err = "ws_send_init".into();
                        if let Ok(mut g) = cfg.cf_cooldown.lock() {
                            g.insert(base, now + Duration::from_secs(30));
                        }
                        continue;
                    }
                    if let Ok(mut g) = cfg.cf_active.lock() {
                        g.insert(dc, base.clone());
                    }
                    if let Ok(mut g) = cfg.cf_cooldown.lock() {
                        g.remove(&base);
                    }
                    if cfg.verbose {
                        native_log(true, false, &format!("CF proxy WS connected: {domain}/apiws"));
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    bridge_ws(
                        stream,
                        ws,
                        up_ctx,
                        down_ctx,
                        proto_int,
                        &stop,
                        cfg.verbose,
                        dc,
                        true,
                    );
                    return Ok(());
                }
                Err(e) => {
                    if let Ok(mut g) = cfg.cf_cooldown.lock() {
                        g.insert(base, now + Duration::from_secs(30));
                    }
                    last_err = e;
                    if cfg.verbose {
                        native_log(true, false, &format!("CF proxy connect failed {domain}: {last_err}"));
                    }
                }
            }
        }
        if let Ok(mut g) = cfg.cf_cooldown.lock() {
            g.retain(|_, t| *t > now);
        }
    }
    // 4. TCP fallback: direct obfuscated MTProto TCP connection to the DC IP.
    let Some(ip) = fallback_ip else {
        native_log(
            cfg.verbose,
            true,
            &format!("no transport for DC{dc}: {last_err}"),
        );
        return Err("no_transport".into());
    };
    native_log(
        cfg.verbose,
        false,
        &format!("WS unavailable for DC{dc} ({last_err}); TCP fallback to {ip}:443"),
    );
    let addr = SocketAddr::from((ip, 443));
    let mut remote = TcpStream::connect_timeout(&addr, Duration::from_secs(8))
        .map_err(|_| "tcp_fallback_connect".to_string())?;
    let _ = remote.set_nodelay(true);
    let _ = remote.set_write_timeout(Some(Duration::from_secs(10)));
    remote
        .write_all(&relay_init)
        .map_err(|_| "tcp_fallback_init".to_string())?;
    let _ = remote.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    bridge_tcp(stream, remote, up_ctx, down_ctx, &stop, cfg.verbose, dc);
    Ok(())
}

fn bridge_ws(
    mut client: TcpStream,
    ws: Arc<WsConn>,
    mut up: CryptoHalf,
    mut down: CryptoHalfDown,
    proto_int: u32,
    stop: &Arc<AtomicBool>,
    verbose: bool,
    dc: i32,
    use_splitter: bool,
) {
    let Ok(mut client_down) = client.try_clone() else {
        ws.close();
        return;
    };
    let ws_recv = ws.clone();
    let stop_recv = stop.clone();
    let down_bytes = Arc::new(AtomicU64::new(0));
    let down_bytes_recv = down_bytes.clone();
    let recv_handle = thread::Builder::new()
        .name("tg-native-ws-recv".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                if stop_recv.load(Ordering::Relaxed) {
                    break;
                }
                match ws_recv.receive(&mut buf) {
                    Ok((0, kind)) => {
                        if verbose {
                            native_log(true, false, &format!("WS receive zero bytes kind={kind}"));
                        }
                        break;
                    }
                    Ok((n, kind)) => {
                        if kind == 4 {
                            if verbose {
                                native_log(true, false, &format!("WS close frame from upstream: n={n} {:02x?}", &buf[..n.min(16)]));
                            }
                            break;
                        }
                        let mut data = buf[..n].to_vec();
                        down.tg_dec.apply(&mut data);
                        down.clt_enc.apply(&mut data);
                        down_bytes_recv.fetch_add(data.len() as u64, Ordering::Relaxed);
                        if client_down.write_all(&data).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        if verbose && !ws_recv.is_closed() {
                            native_log(true, false, &format!("WS receive ended: {e}"));
                        }
                        break;
                    }
                }
            }
            let _ = client_down.shutdown(Shutdown::Both);
            ws_recv.close();
        })
        .ok();

    let mut splitter = if use_splitter {
        Some(MsgSplitter::new(proto_int))
    } else {
        None
    };
    let mut buf = vec![0u8; 65536];
    let mut total_up: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut plain = buf[..n].to_vec();
                up.clt_dec.apply(&mut plain);
                let mut cipher = plain.clone();
                up.tg_enc.apply(&mut cipher);
                total_up += n as u64;
                let parts = match splitter.as_mut() {
                    Some(s) => s.split(&cipher, &plain),
                    None => vec![cipher],
                };
                for part in parts {
                    if ws.send(&part).is_err() {
                        ws.close();
                        let _ = client.shutdown(Shutdown::Both);
                        if let Some(h) = recv_handle {
                            let _ = h.join();
                        }
                        return;
                    }
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    if stop.load(Ordering::Relaxed) {
        // Stop was requested: drop the session instead of flushing a partial
        // MTProto packet.
        ws.close();
        let _ = client.shutdown(Shutdown::Both);
        if let Some(h) = recv_handle {
            let _ = h.join();
        }
        return;
    }
    if let Some(s) = splitter.as_mut() {
        for part in s.flush() {
            let _ = ws.send(&part);
        }
    }
    ws.close();
    if verbose {
        native_log(
            true,
            false,
            &format!(
                "WS session DC{dc} closed, client->TG {} bytes, TG->client {} bytes",
                total_up,
                down_bytes.load(Ordering::Relaxed)
            ),
        );
    }
    let _ = client.shutdown(Shutdown::Both);
    if let Some(h) = recv_handle {
        let _ = h.join();
    }
}

fn bridge_tcp(
    mut client: TcpStream,
    mut remote: TcpStream,
    mut up: CryptoHalf,
    mut down: CryptoHalfDown,
    stop: &Arc<AtomicBool>,
    verbose: bool,
    dc: i32,
) {
    let Ok(mut remote_read) = remote.try_clone() else {
        return;
    };
    let Ok(mut client_down) = client.try_clone() else {
        return;
    };
    let stop_recv = stop.clone();
    let recv_handle = thread::Builder::new()
        .name("tg-native-tcp-recv".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                if stop_recv.load(Ordering::Relaxed) {
                    break;
                }
                match remote_read.read(&mut buf) {
                    Ok(0) => break,
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        continue;
                    }
                    Err(_) => break,
                    Ok(n) => {
                        let mut data = buf[..n].to_vec();
                        down.tg_dec.apply(&mut data);
                        down.clt_enc.apply(&mut data);
                        if client_down.write_all(&data).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = client_down.shutdown(Shutdown::Both);
            let _ = remote_read.shutdown(Shutdown::Both);
        })
        .ok();

    let mut buf = vec![0u8; 65536];
    let mut total_up: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut data = buf[..n].to_vec();
                up.clt_dec.apply(&mut data);
                up.tg_enc.apply(&mut data);
                total_up += n as u64;
                if remote.write_all(&data).is_err() {
                    break;
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    if verbose {
        native_log(true, false, &format!("TCP fallback DC{dc} closed, client->TG {} bytes", total_up));
    }
    let _ = remote.shutdown(Shutdown::Both);
    let _ = client.shutdown(Shutdown::Both);
    if let Some(h) = recv_handle {
        let _ = h.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        hex_decode(s).unwrap()
    }

    #[test]
    fn aes256_ecb_known_vector() {
        let key: [u8; 32] = {
            let v = hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
            let mut k = [0u8; 32];
            k.copy_from_slice(&v);
            k
        };
        let input: [u8; 16] = {
            let v = hex("00112233445566778899aabbccddeeff");
            let mut b = [0u8; 16];
            b.copy_from_slice(&v);
            b
        };
        let aes = Aes256::new(&key);
        let out = aes.encrypt_block(&input);
        assert_eq!(
            hex_decode(&out.iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap(),
            hex("8ea2b7ca516745bfeafc49904b496089")
        );
    }

    #[test]
    fn aes256_ctr_known_vector() {
        let key_v = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
        let iv_v = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let mut key = [0u8; 32];
        key.copy_from_slice(&key_v);
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&iv_v);
        let mut data = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710");
        let mut ctr = AesCtr256::new(&key, &iv);
        ctr.apply(&mut data);
        assert_eq!(
            data,
            hex("601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c52b0930daa23de94ce87017ba2d84988ddfc9c58db67aada613c2dd08457941a6")
        );
    }

    #[test]
    fn handshake_and_relay_init_roundtrip() {
        let secret_bytes = hex("00112233445566778899aabbccddeeff");
        let mut secret = [0u8; 16];
        secret.copy_from_slice(&secret_bytes);
        // Simulate a client handshake for DC2 (intermediate).
        let mut hs = [0u8; 64];
        for (i, b) in hs.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(3);
        }
        hs[0] = 0x11; // not the TLS handshake first byte
        hs[4] = 0x22;
        // Obfuscated2 client header: bytes 8..56 are raw key+IV, only bytes
        // 56..64 are XORed with the AES-CTR keystream at offset 56.
        let prekey = &hs[8..40];
        let iv = &hs[40..56];
        let mut key_input = Vec::new();
        key_input.extend_from_slice(prekey);
        key_input.extend_from_slice(&secret);
        let key = sha256_raw(&key_input);
        let mut iv_arr = [0u8; 16];
        iv_arr.copy_from_slice(iv);
        let mut ctr = AesCtr256::new(&key, &iv_arr);
        let mut keystream = [0u8; 64];
        ctr.apply(&mut keystream);
        let mut tail = [0u8; 8];
        tail[..4].copy_from_slice(&PROTO_INTERMEDIATE);
        tail[4..6].copy_from_slice(&2i16.to_le_bytes());
        tail[6] = 0x5a;
        tail[7] = 0xa5;
        for i in 0..8 {
            hs[56 + i] = tail[i] ^ keystream[56 + i];
        }
        let parsed = parse_client_handshake(&hs, &secret).expect("handshake");
        assert_eq!(parsed.0, 2);
        assert_eq!(parsed.1, PROTO_INTERMEDIATE);

        let relay = generate_relay_init(PROTO_INTERMEDIATE, 2);
        let mut relay_key = [0u8; 32];
        relay_key.copy_from_slice(&relay[8..40]);
        let mut relay_iv = [0u8; 16];
        relay_iv.copy_from_slice(&relay[40..56]);
        let mut decrypt_relay = AesCtr256::new(&relay_key, &relay_iv);
        let mut relay_plain = relay;
        decrypt_relay.apply(&mut relay_plain);
        assert_eq!(&relay_plain[56..60], &PROTO_INTERMEDIATE);
        assert_eq!(i16::from_le_bytes([relay_plain[60], relay_plain[61]]), 2);
    }

    #[test]
    fn msg_splitter_intermediate_packets() {
        let mut s = MsgSplitter::new(PROTO_INTERMEDIATE_INT);
        // Two intermediate packets: 4-byte length + payload.
        let mut packet1 = vec![4u8, 0, 0, 0];
        packet1.extend_from_slice(b"abcd");
        let mut packet2 = vec![2u8, 0, 0, 0];
        packet2.extend_from_slice(b"xy");
        let mut all = packet1.clone();
        all.extend_from_slice(&packet2);
        let parts = s.split(&all, &all);
        assert_eq!(parts, vec![packet1, packet2]);
    }

    #[test]
    #[ignore = "network smoke test: verifies WinHTTP HTTP/2 negotiation"]
    fn h2_lane_http2_smoke() {
        let lane = H2Lane::connect("httpbin.org").expect("lane");
        let (status, _body) = lane
            .request_raw("HEAD", "/get", None, 8000)
            .expect("HEAD over h2");
        assert!(status >= 200 && status < 400, "status={status}");
        let (status2, body2) = lane
            .request_raw("POST", "/post", Some(b"hello-h2-body"), 12000)
            .expect("POST over h2");
        assert_eq!(status2, 200, "POST status");
        let text = String::from_utf8_lossy(&body2);
        assert!(
            text.contains("hello-h2-body"),
            "echoed body missing: {}",
            &text[..text.len().min(200)]
        );
        // Concurrent requests sharing one lane handle must not crash/corrupt.
        let lane = Arc::new(H2Lane::connect("www.cloudflare.com").expect("lane2"));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let lane = lane.clone();
            handles.push(thread::spawn(move || {
                let (status, _) = lane
                    .request_raw("HEAD", "/", None, 12000)
                    .expect("parallel HEAD over h2");
                assert!(status >= 200 && status < 400, "parallel status={status}");
            }));
        }
        for h in handles {
            h.join().expect("parallel worker");
        }
    }

    #[test]
    fn h2_parse_and_reply_framing() {
        // Intermediate is replaced with extended when long; check all 3 tags.
        let mut body = Vec::new();
        for i in 0..24u8 {
            body.push(i.wrapping_mul(7).wrapping_add(1));
        }
        // Intermediate (0xEE): 4-byte LE length prefix.
        let mut buf = Vec::new();
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(&body);
        let parsed = parse_h2_packet(&PROTO_INTERMEDIATE, &mut buf)
            .unwrap()
            .expect("packet");
        assert_eq!(parsed, body);
        assert!(buf.is_empty());
        let reply = encode_reply(&body, &PROTO_INTERMEDIATE).unwrap();
        assert_eq!(reply.len(), 4 + body.len());
        assert_eq!(&reply[4..], &body[..]);

        // Padded intermediate (0xDD): 4 bytes of padding are stripped on
        // receive; replies get 0..3 random padding bytes and a matching len.
        let mut padded = Vec::new();
        padded.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
        padded.extend_from_slice(&body);
        padded.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd]);
        let parsed = parse_h2_packet(&PROTO_SECURE, &mut padded)
            .unwrap()
            .expect("secure packet");
        assert_eq!(parsed, body);
        let reply = encode_reply(&body, &PROTO_SECURE).unwrap();
        let rlen = u32::from_le_bytes([reply[0], reply[1], reply[2], reply[3]]) as usize;
        assert!(rlen >= body.len() && rlen <= body.len() + 3);
        assert_eq!(reply.len(), 4 + rlen);
        assert_eq!(&reply[4..4 + body.len()], &body[..]);

        // Abridged (0xEF): short and extended packet headers.
        let mut abr = vec![(body.len() / 4) as u8];
        abr.extend_from_slice(&body);
        let parsed = parse_h2_packet(&PROTO_ABRIDGED, &mut abr)
            .unwrap()
            .expect("abridged packet");
        assert_eq!(parsed, body);
        let reply = encode_reply(&body, &PROTO_ABRIDGED).unwrap();
        assert_eq!(reply[0], (body.len() / 4) as u8);
        assert_eq!(&reply[1..], &body[..]);

        let big = vec![0x11u8; 128 * 4];
        let mut abr_big = vec![0x7f, 0x80, 0x00, 0x00];
        abr_big.extend_from_slice(&big);
        let parsed = parse_h2_packet(&PROTO_ABRIDGED, &mut abr_big)
            .unwrap()
            .expect("extended abridged packet");
        assert_eq!(parsed, big);
        let reply = encode_reply(&big, &PROTO_ABRIDGED).unwrap();
        assert_eq!(&reply[..4], &[0x7f, 0x80, 0x00, 0x00]);
    }

    #[test]
    fn h2_channel_transport_error_code() {
        let stop = Arc::new(AtomicBool::new(false));
        let rt = H2Runtime::new(stop, false);
        let lane = Arc::new(H2Lane::connect("127.0.0.1").expect("lane handles"));
        let ch = Arc::new(H2Channel::new(rt, lane, "kws2.example".into(), 2, false));
        assert!(ch.reserve(24));
        ch.finish_job(24, Ok(vec![1, 2, 3, 4]));
        match ch.next_writer() {
            WriterItem::Reply(r) => assert_eq!(r, vec![1, 2, 3, 4]),
            _ => panic!("expected reply"),
        }
        assert!(ch.reserve(24));
        ch.finish_job(24, Err(H2Error::Transport(-404)));
        assert!(ch.is_closed());
        ch.abort();
        match ch.next_writer() {
            WriterItem::Code(c) => assert_eq!(c, -404),
            _ => panic!("expected transport error code"),
        }
        assert!(matches!(ch.next_writer(), WriterItem::Close));
    }

    #[test]
    #[ignore = "network smoke test: SNI fronting + socket buffers"]
    fn ws_direct_fronting_and_buffer_size() {
        let ip: Ipv4Addr = "149.154.167.220".parse().unwrap();
        let fronting = AtomicBool::new(true);
        let ws = WsConn::connect_direct(
            Some(ip),
            "kws2.web.telegram.org",
            "/apiws",
            64,
            8000,
            &fronting,
        )
        .expect("fronted WebSocket connect");
        let (rcv, snd) = ws.local_buffers();
        println!("fronting={} rcv={rcv} snd={snd}", fronting.load(Ordering::SeqCst));
        assert!(rcv >= 32 * 1024, "SO_RCVBUF={rcv}");
        assert!(snd >= 32 * 1024, "SO_SNDBUF={snd}");
        assert!(fronting.load(Ordering::SeqCst));
        ws.close();
        // Plain SNI (without fronting) must also work with certificate and
        // hostname validation enabled.
        let non_fronting = AtomicBool::new(false);
        let ws2 = WsConn::connect_direct(
            Some(ip),
            "kws2.web.telegram.org",
            "/apiws",
            256,
            8000,
            &non_fronting,
        )
        .expect("non-fronted WebSocket connect");
        assert!(
            !non_fronting.load(Ordering::SeqCst),
            "non-fronted SNI unexpectedly failed"
        );
        ws2.close();
        // DNS-based TLS route (used for CF Worker / CF Proxy WebSockets).
        let ws3 = WsConn::connect_http(
            "kws2.web.telegram.org",
            "/apiws",
            true,
            8000,
            128,
        )
        .expect("DNS WebSocket connect");
        let (rcv3, snd3) = ws3.local_buffers();
        assert!(rcv3 >= 32 * 1024 && snd3 >= 32 * 1024);
        ws3.close();
    }

    #[test]
    #[ignore = "network smoke test: requires internet access to Telegram"]
    fn native_proxy_real_telegram_req_pq() {
        let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let cfg = tgproxy::ConfigValues {
            host: "127.0.0.1".into(),
            port,
            secret: "00112233445566778899aabbccddeeff".into(),
            dc_ip: vec!["2:149.154.167.220".into()],
            cfproxy: false,
            h2: false,
            cfproxy_user_domain_enabled: false,
            cfproxy_user_domain: vec![],
            cfproxy_worker_enabled: false,
            cfproxy_worker_domain: vec![],
            buf_kb: 256,
            pool_size: 4,
            log_max_mb: 5.0,
            force_test_dc: false,
            no_secure: false,
            verbose: false,
        };
        let mut proxy = NativeProxy::start(&cfg).expect("start");
        // Wait for the pre-warm WebSocket pool to produce an idle socket.
        let key = WsPoolKey { dc: 2, media: false, test_dc: false };
        let started = Instant::now();
        let mut pool_ready = false;
        while started.elapsed() < Duration::from_secs(12) {
            if let Some(pool) = proxy.pool.as_ref() {
                let idle = pool.idle.lock().unwrap_or_else(|e| e.into_inner());
                if idle.get(&key).map_or(false, |q| !q.is_empty()) {
                    pool_ready = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(pool_ready, "WebSocket pool did not pre-warm in time");
        let mut secret = [0u8; 16];
        secret.copy_from_slice(&hex("00112233445566778899aabbccddeeff"));
        let mut hs = [0u8; 64];
        for (i, b) in hs.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(13).wrapping_add(7);
        }
        hs[0] = 0x12;
        hs[4] = 0x34;
        // Keep reserved plaintext bytes sane.
        hs[56] = 0;
        // Obfuscated2: only the last 8 bytes are XORed with the keystream.
        let prekey: Vec<u8> = hs[8..40].to_vec();
        let iv: Vec<u8> = hs[40..56].to_vec();
        let mut key_input = prekey.clone();
        key_input.extend_from_slice(&secret);
        let key = sha256_raw(&key_input);
        let mut iv_arr = [0u8; 16];
        iv_arr.copy_from_slice(&iv);
        let mut out_ctr = AesCtr256::new(&key, &iv_arr);
        let mut ks = [0u8; 64];
        out_ctr.apply(&mut ks);
        let mut tail = [0u8; 8];
        tail[..4].copy_from_slice(&PROTO_INTERMEDIATE);
        tail[4..6].copy_from_slice(&2i16.to_le_bytes());
        tail[6] = 0x5a;
        tail[7] = 0xa5;
        for i in 0..8 {
            hs[56 + i] = tail[i] ^ ks[56 + i];
        }
        let mut rev = hs[8..56].to_vec();
        rev.reverse();
        let mut enc_input = rev[..32].to_vec();
        enc_input.extend_from_slice(&secret);
        let in_key = sha256_raw(&enc_input);
        let mut in_iv = [0u8; 16];
        in_iv.copy_from_slice(&rev[32..48]);
        let mut in_ctr = AesCtr256::new(&in_key, &in_iv);

        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect proxy");
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(&hs).unwrap();
        // Intermediate transport packet carrying an unencrypted MTProto
        // req_pq_multi: auth_key_id=0, message_id, length=20, constructor+nonce.
        let mut body = Vec::new();
        body.extend_from_slice(&[0u8; 8]);
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        body.extend_from_slice(&(secs << 32).to_le_bytes());
        body.extend_from_slice(&20u32.to_le_bytes());
        body.extend_from_slice(&0xbe7e_8ef1u32.to_le_bytes());
        body.extend_from_slice(&[0x42u8; 16]);
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&(body.len() as u32).to_le_bytes());
        pkt.extend_from_slice(&body);
        out_ctr.apply(&mut pkt);
        s.write_all(&pkt).unwrap();
        let mut resp = vec![0u8; 4096];
        let mut total = Vec::new();
        let needle = 0x0516_2463u32.to_le_bytes();
        let mut ok = false;
        for _ in 0..8 {
            match s.read(&mut resp) {
                Ok(0) => break,
                Ok(n) => {
                    let mut chunk = resp[..n].to_vec();
                    in_ctr.apply(&mut chunk);
                    total.extend_from_slice(&chunk);
                    if total.windows(4).any(|w| w == needle) {
                        ok = true;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = s.shutdown(Shutdown::Both);
        proxy.stop();
        assert!(
            ok,
            "expected resPQ (0x05162463) from Telegram via native proxy; got {} bytes: {:02x?}",
            total.len(),
            &total[..total.len().min(64)]
        );
    }

    fn dummy_ws_with_peer() -> (Arc<WsConn>, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).unwrap();
        let (server, _) = listener.accept().unwrap();
        let _ = client.set_nodelay(true);
        let ws = Arc::new(WsConn {
            transport: WsTransport::Plain(client),
            rx: Mutex::new(WsRx {
                raw: Vec::new(),
                payload: VecDeque::new(),
            }),
            closed: AtomicBool::new(false),
            write_lock: Mutex::new(()),
        });
        (ws, server)
    }

    fn wait_peer_gone(ws: &WsConn) {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut gone = ws.peer_gone();
        while !gone && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
            gone = ws.peer_gone();
        }
        assert!(gone, "remote close must be detected");
    }

    #[test]
    fn ws_peer_gone_detects_remote_close() {
        let (ws, server) = dummy_ws_with_peer();
        assert!(!ws.peer_gone(), "live idle peer must not be stale");
        drop(server);
        wait_peer_gone(&ws);
    }

    #[test]
    fn ws_pool_drops_remote_closed_sockets() {
        let mut dc_ips = HashMap::new();
        dc_ips.insert(2i32, "149.154.167.220".parse::<Ipv4Addr>().unwrap());
        let key = WsPoolKey { dc: 2, media: false, test_dc: false };
        let pool = Arc::new(WsPool::new(
            1,
            dc_ips,
            false,
            256,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            false,
        ));
        // Keep maintain() from starting real network refills in this unit test.
        {
            let mut next_try = pool.next_try.lock().unwrap();
            let until = Instant::now() + Duration::from_secs(3600);
            for k in &pool.keys {
                next_try.insert(*k, until);
            }
        }

        // take() must skip and close a socket whose remote side has closed.
        let (ws_take, server_take) = dummy_ws_with_peer();
        {
            let mut idle = pool.idle.lock().unwrap();
            idle.entry(key).or_default().push_back((ws_take.clone(), Instant::now()));
        }
        assert!(pool.take(2, false, false).is_some(), "live socket is handed out");
        {
            // Return the same socket to the pool, then close its remote peer.
            let mut idle = pool.idle.lock().unwrap();
            idle.entry(key).or_default().push_back((ws_take.clone(), Instant::now()));
        }
        drop(server_take);
        wait_peer_gone(&ws_take);
        assert!(pool.take(2, false, false).is_none(), "stale socket must be rejected");
        assert!(ws_take.is_closed(), "stale socket must be closed");
        {
            let idle = pool.idle.lock().unwrap();
            assert!(idle.get(&key).map_or(true, |q| q.is_empty()));
        }

        // maintain() must remove a remotely closed socket and refund its slot.
        let (ws_maintain, server_maintain) = dummy_ws_with_peer();
        drop(server_maintain);
        wait_peer_gone(&ws_maintain);
        {
            let mut idle = pool.idle.lock().unwrap();
            idle.entry(key).or_default().push_back((ws_maintain.clone(), Instant::now()));
        }
        pool.maintain();
        assert!(ws_maintain.is_closed(), "maintain must close stale socket");
        {
            let idle = pool.idle.lock().unwrap();
            assert!(idle.get(&key).map_or(true, |q| q.is_empty()));
        }
    }

    #[test]
    fn ws_peer_gone_drains_ping_and_pong() {
        let (ws, mut server) = dummy_ws_with_peer();
        server.write_all(&[0x8A, 0x00]).unwrap();
        thread::sleep(Duration::from_millis(20));
        assert!(!ws.peer_gone(), "pong frame must not mark socket stale");

        // Server PING must be consumed and answered with a masked PONG without
        // dropping the idle pooled socket.
        server
            .write_all(&[0x89, 0x02, b'h', b'i'])
            .unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut got_pong = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut buf = [0u8; 32];
        while Instant::now() < deadline && !got_pong {
            assert!(!ws.peer_gone(), "ping frame must not mark socket stale");
            match server.read(&mut buf) {
                Ok(n) if n > 0 => {
                    assert_eq!(buf[0] & 0x0f, 0xA, "expected PONG opcode");
                    assert_eq!(buf[1] & 0x80, 0x80, "client PONG must be masked");
                    got_pong = true;
                }
                Ok(_) => break,
                Err(_) => {}
            }
        }
        assert!(got_pong, "PING must be answered with PONG");

        server.write_all(&[0x88, 0x00]).unwrap();
        wait_peer_gone(&ws);
    }

    #[test]
    fn ws_peer_gone_rejects_unsolicited_data() {
        let (ws, mut server) = dummy_ws_with_peer();
        server.write_all(&[0x82, 0x02, 0x01, 0x02]).unwrap();
        wait_peer_gone(&ws);
    }

    #[test]
    fn native_proxy_starts_and_releases_port() {
        // Pick a free local port by binding and immediately dropping.
        let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let cfg = tgproxy::ConfigValues {
            host: "127.0.0.1".into(),
            port,
            secret: "00112233445566778899aabbccddeeff".into(),
            dc_ip: vec!["2:149.154.167.220".into()],
            cfproxy: false,
            h2: false,
            cfproxy_user_domain_enabled: false,
            cfproxy_user_domain: vec![],
            cfproxy_worker_enabled: false,
            cfproxy_worker_domain: vec![],
            buf_kb: 256,
            pool_size: 0,
            log_max_mb: 5.0,
            force_test_dc: false,
            no_secure: false,
            verbose: false,
        };
        let mut proxy = NativeProxy::start(&cfg).expect("start");
        assert!(proxy.is_running());
        // Send garbage handshake; server must reject without killing the listener.
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = s.write_all(&[0u8; 64]);
        }
        thread::sleep(Duration::from_millis(100));
        assert!(proxy.is_running());
        proxy.stop();
        assert!(!proxy.is_running());
        let rebind = TcpListener::bind(("127.0.0.1", port));
        assert!(rebind.is_ok(), "port must be released after stop");
    }
}
