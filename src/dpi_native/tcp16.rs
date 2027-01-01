//! TCP 16–20 KB DPI checks (test 3): 10 keep-alive HEAD requests with growing
//! X-Pad headers inside one connection. Mirrors `core/tcp16_scanner.py` and
//! `run_tcp_test` of dpi-detector 4.2.4 (MIT).
use super::config;
use super::error::{self, ErrKind, NetError, Stage};
use super::model::{NativeConfig, NativeEvent, NativeUpdate, StageCode, Tcp16Row, Tcp16Summary};
use super::net::{self, ProxyCfg};
use crate::tgproxy::{parse_json, Json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct TcpItem {
    pub id: String,
    pub asn: String,
    pub provider: String,
    pub ip: String,
    pub port: u16,
    /// SNI/Host; empty for HTTP (port 80) or "without SNI" probes.
    pub sni: String,
}

fn json_str(v: &Json, key: &str) -> String {
    match v {
        Json::Obj(items) => items
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, val)| match val {
                Json::Str(s) => s.clone(),
                Json::Num(n) => n.clone(),
                _ => String::new(),
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

pub fn load_tcp_items() -> Vec<TcpItem> {
    let mut out = Vec::new();
    let Ok(root) = parse_json(config::TCP16_JSON) else {
        return out;
    };
    let Json::Arr(arr) = root else {
        return out;
    };
    let def_sni = config::fat_default_sni();
    for item in arr {
        let ip = json_str(&item, "ip");
        if ip.is_empty() {
            continue;
        }
        let port = json_str(&item, "port").parse::<u16>().unwrap_or(443);
        let sni_raw = json_str(&item, "sni");
        let sni = if port == 80 {
            String::new()
        } else if sni_raw.is_empty() {
            def_sni.clone()
        } else {
            sni_raw
        };
        out.push(TcpItem {
            id: json_str(&item, "id"),
            asn: json_str(&item, "asn"),
            provider: json_str(&item, "provider"),
            ip,
            port,
            sni,
        });
    }
    out
}

pub fn asn_display(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        "-".to_string()
    } else if s.to_uppercase().starts_with("AS") {
        s.to_uppercase()
    } else {
        format!("AS{s}")
    }
}

#[derive(Clone, Debug)]
pub struct TcpProbe {
    pub status: String,
    /// ok | err | warn | muted
    pub kind: String,
    pub detail: String,
    pub rtt: Option<f64>,
}

fn random_pad(len: usize, seed: &mut u64) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = String::with_capacity(len);
    let mut x = *seed;
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push(CHARS[(x % CHARS.len() as u64) as usize] as char);
    }
    *seed = x;
    out
}

fn seed_from_time() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x1234_5678);
    nanos ^ ((std::process::id() as u64) << 16) ^ 0xA5A5_5A5A_1234_5678
}

/// One `check_tcp_16_20` / `probe_tcp_16_20` probe.
pub fn probe_tcp_16_20(
    ip: &str,
    port: u16,
    sni: &str,
    hint_rtt: Option<f64>,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> TcpProbe {
    let scheme_https = port != 80;
    let connect_host = if cfg.ipv6 && ip.contains(':') { format!("[{ip}]") } else { ip.to_string() };
    let tls_opts = if scheme_https {
        let sni_target = if sni.is_empty() { ip } else { sni };
        Some(net::TlsOpts { sni: sni_target.to_string(), insecure: true, mode: net::TlsMode::Any })
    } else {
        None
    };
    let fat_connect = Duration::from_secs_f64(config::f("FAT_CONNECT_TIMEOUT", 8.0).clamp(1.0, 30.0));
    let fat_read = Duration::from_secs_f64(config::f("FAT_READ_TIMEOUT", 12.0).clamp(1.0, 60.0));
    let mut conn = match net::open_conn(&connect_host, port, tls_opts.as_ref(), proxy, cfg.ipv6, fat_connect, fat_read) {
        Ok(c) => c,
        Err(e) => {
            let st = if e.stage == Stage::Init { Stage::TcpConnect } else { e.stage };
            let c = error::classify_connect(&e, 0, st);
            return TcpProbe { status: c.status, kind: c.kind, detail: c.detail, rtt: hint_rtt };
        }
    };
    let chunks_count = config::u("FAT_CHUNKS_COUNT", 10).max(1);
    let chunk_size = config::u("FAT_CHUNK_SIZE", 4000).max(1);
    let chunk_delay = Duration::from_secs_f64(config::f("FAT_CHUNK_DELAY", 0.05).clamp(0.0, 5.0));
    let min_kb = config::f("TCP_BLOCK_MIN_KB", 12.0).max(0.0);
    let min_detect_chunk = ((min_kb * 1024.0) as usize / chunk_size).max(1);
    let mut measured_rtt = hint_rtt;
    let mut dynamic_timeout: Option<Duration> = hint_rtt.map(|r| Duration::from_secs_f64((r * 3.0).max(1.5).min(fat_read.as_secs_f64())));
    let mut rtt_measurements: Vec<f64> = Vec::new();
    let mut seed = seed_from_time();
    let host_header = if !sni.is_empty() {
        sni.to_string()
    } else if (scheme_https && port == 443) || (!scheme_https && port == 80) {
        ip.to_string()
    } else {
        format!("{ip}:{port}")
    };
    let url_scheme = if scheme_https { "https" } else { "http" };

    for i in 0..chunks_count {
        if i > 0 {
            // dynamic timeout may have been updated; apply below
        }
        let mut req = format!("HEAD / HTTP/1.1\r\nUser-Agent: {}\r\nConnection: keep-alive\r\nHost: {host_header}\r\n", config::USER_AGENT);
        if i > 0 {
            let pad = random_pad(chunk_size, &mut seed);
            req.push_str(&format!("X-Pad: {pad}\r\n"));
        }
        req.push_str("\r\n");
        let timeout_read = dynamic_timeout.unwrap_or(fat_read);
        conn.set_read_timeout(timeout_read);
        conn.set_write_timeout(fat_connect);
        let start = Instant::now();
        let outcome: Result<(), NetError> = (|| {
            conn.write_all(req.as_bytes())?;
            // Read response headers; same connection is kept alive.
            let _head = conn.read_headers(64 * 1024)?;
            Ok(())
        })();
        let _ = url_scheme;
        match outcome {
            Ok(()) => {
                let elapsed = start.elapsed().as_secs_f64();
                if i == 0 {
                    if measured_rtt.is_none() {
                        measured_rtt = Some(elapsed);
                    }
                }
                if hint_rtt.is_none() && i < 2 {
                    rtt_measurements.push(elapsed);
                    if rtt_measurements.len() == 2 {
                        let base = rtt_measurements.iter().cloned().fold(0.0, f64::max);
                        let dyn_s = (base * 3.0).max(1.5).min(fat_read.as_secs_f64());
                        dynamic_timeout = Some(Duration::from_secs_f64(dyn_s));
                    }
                }
                std::thread::sleep(chunk_delay);
            }
            Err(e) => {
                let is_timeout = matches!(e.kind, ErrKind::ReadTimeout | ErrKind::WriteTimeout);
                let err_type = if e.kind == ErrKind::WriteTimeout { "Write Timeout" } else { "Read Timeout" };
                if is_timeout {
                    if i == 0 {
                        return TcpProbe {
                            status: if e.kind == ErrKind::WriteTimeout { "WRITE TIMEOUT".into() } else { "READ TIMEOUT".into() },
                            kind: "err".into(),
                            detail: err_type.to_string(),
                            rtt: measured_rtt,
                        };
                    }
                    if i < min_detect_chunk {
                        return TcpProbe { status: "TIMEOUT".into(), kind: "err".into(), detail: err_type.to_string(), rtt: measured_rtt };
                    }
                    return TcpProbe {
                        status: "DETECTED".into(),
                        kind: "err".into(),
                        detail: format!("{err_type} at {}KB", i * chunk_size / 1024),
                        rtt: measured_rtt,
                    };
                }
                // Connect-level errors are already handled at open; here we
                // classify read/protocol errors.
                let st = Stage::ReadingData;
                let c = if e.stage == Stage::SendingData {
                    error::classify_read(&e, 0, Stage::SendingData)
                } else {
                    error::classify_read(&e, 0, st)
                };
                if i == 0 {
                    return TcpProbe { status: c.status, kind: c.kind, detail: c.detail, rtt: measured_rtt };
                }
                if i < min_detect_chunk {
                    return TcpProbe { status: "TIMEOUT".into(), kind: "err".into(), detail: c.detail, rtt: measured_rtt };
                }
                return TcpProbe {
                    status: "DETECTED".into(),
                    kind: "err".into(),
                    detail: format!("{} at {}KB", c.detail, i * chunk_size / 1024),
                    rtt: measured_rtt,
                };
            }
        }
    }
    TcpProbe { status: "OK".into(), kind: "ok".into(), detail: String::new(), rtt: measured_rtt }
}

fn provider_group(provider: &str) -> String {
    let clean: String = provider
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '.' || *c == '-' || *c == '_')
        .collect();
    clean.split_whitespace().next().unwrap_or("").to_string()
}

fn id_number(id: &str) -> i64 {
    id.rsplit('-').next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(99999)
}

pub fn run_tcp_test(
    cfg: &NativeConfig,
    items: &[TcpItem],
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> Tcp16Summary {
    upd(NativeUpdate::Stage(StageCode::Tcp16));
    let started = Instant::now();
    let total = items.len();
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let results: Mutex<Vec<Option<Tcp16Row>>> = Mutex::new((0..total).map(|_| None).collect());
    let done = AtomicU64::new(0);
    let conc = cfg.concurrency.clamp(1, 100);
    let next = AtomicU64::new(0);
    let workers = conc.min(total.max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                if i >= total || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let item = &items[i];
                let t0 = Instant::now();
                let probe = probe_tcp_16_20(&item.ip, item.port, &item.sni, None, cfg, proxy.as_ref());
                let elapsed_ms = t0.elapsed().as_millis() as u64;
                let detail = if probe.detail.is_empty() {
                    format!("{:.1}s", elapsed_ms as f64 / 1000.0)
                } else {
                    format!("{} | {:.1}s", probe.detail, elapsed_ms as f64 / 1000.0)
                };
                results.lock().unwrap()[i] = Some(Tcp16Row {
                    id: item.id.clone(),
                    asn: asn_display(&item.asn),
                    provider: item.provider.clone(),
                    ip: item.ip.clone(),
                    port: item.port,
                    status: probe.status,
                    kind: probe.kind,
                    detail,
                });
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                upd(NativeUpdate::Progress { test: 3, done: d as usize, total: total.max(1), label: "TCP 16-20KB".into() });
            });
        }
    });
    let mut rows: Vec<Tcp16Row> = results.into_inner().unwrap_or_default().into_iter().flatten().collect();
    // Sort like upstream: provider group frequency desc, group name, id number.
    let mut group_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for r in &rows {
        *group_counts.entry(provider_group(&r.provider)).or_insert(0) += 1;
    }
    rows.sort_by(|a, b| {
        let ga = provider_group(&a.provider);
        let gb = provider_group(&b.provider);
        let ca = group_counts.get(&ga).copied().unwrap_or(0);
        let cb = group_counts.get(&gb).copied().unwrap_or(0);
        cb.cmp(&ca)
            .then_with(|| ga.to_lowercase().cmp(&gb.to_lowercase()))
            .then_with(|| id_number(&a.id).cmp(&id_number(&b.id)))
    });
    let passed = rows.iter().filter(|r| r.status.contains("OK")).count();
    let blocked = rows.iter().filter(|r| r.status.contains("DETECTED")).count();
    let mixed = rows.iter().filter(|r| r.status.contains("MIXED")).count();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let summary = Tcp16Summary { total, ok: passed, blocked, mixed, elapsed_ms, rows };
    upd(NativeUpdate::Line(NativeEvent::TcpSummary {
        ok: summary.ok,
        total: summary.total,
        blocked: summary.blocked,
        mixed: summary.mixed,
        elapsed_ms,
    }));
    for r in &summary.rows {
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
    summary
}
