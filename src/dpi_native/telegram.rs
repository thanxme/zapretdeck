//! Telegram checks (test 5): 5 DC TCP pings, 10 MB upload and 30.97 MB media
//! download. Mirrors `core/telegram_scanner.py` of dpi-detector 4.2.4 (MIT).
use super::config;
use super::model::{DcRow, NativeConfig, NativeEvent, NativeUpdate, StageCode, TelegramSummary, TgSpeed};
use super::net::{self, ProxyCfg};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn fmt_speed(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.2} MB/s", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.1} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub fn format_speed(bps: f64) -> String {
    fmt_speed(bps)
}

pub fn format_size(b: u64) -> String {
    if b >= 1024 * 1024 {
        format!("{:.2} MB", b as f64 / (1024.0 * 1024.0))
    } else if b >= 1024 {
        format!("{:.1} KB", b as f64 / 1024.0)
    } else {
        format!("{b} B")
    }
}

fn unix_micros() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(1)
}

fn tcp_ping(ip: &str, port: u16, timeout: Duration) -> (bool, Option<f64>) {
    let t0 = Instant::now();
    let addr = if ip.contains(':') && !ip.starts_with('[') { format!("[{ip}]:{port}") } else { format!("{ip}:{port}") };
    let Ok(sock) = addr.to_socket_addrs().ok().and_then(|mut it| it.next()).ok_or(()) else {
        return (false, None);
    };
    match TcpStream::connect_timeout(&sock, timeout) {
        Ok(s) => {
            let rtt = t0.elapsed().as_secs_f64();
            let _ = s.shutdown(std::net::Shutdown::Both);
            (true, Some(rtt))
        }
        Err(_) => (false, None),
    }
}

fn check_dcs(timeout: Duration) -> Vec<DcRow> {
    let dcs = config::telegram_dcs();
    let out: Mutex<Vec<Option<DcRow>>> = Mutex::new((0..dcs.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for (i, dc) in dcs.iter().enumerate() {
            let out = &out;
            s.spawn(move || {
                let (ok, rtt) = tcp_ping(&dc.ip, config::u("TELEGRAM_DC_PORT", 443) as u16, timeout);
                out.lock().unwrap()[i] = Some(DcRow {
                    name: dc.label.clone(),
                    ip: dc.ip.clone(),
                    reachable: ok,
                    ms: rtt.map(|r| (r * 1000.0).round() as u128),
                });
            });
        }
    });
    out.into_inner().unwrap_or_default().into_iter().flatten().collect()
}

fn parse_status_and_headers(head: &[u8]) -> (u16, Vec<(String, String)>) {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let status = first.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let mut headers = Vec::new();
    for l in lines {
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    (status, headers)
}

fn run_download(cfg: &NativeConfig, proxy: Option<&ProxyCfg>, cancel: &AtomicBool) -> TgSpeed {
    let media_url = config::scalar("TELEGRAM_MEDIA_URL", "https://telegram.org/img/Telegram200million.png");
    let media_size_mb = config::f("TELEGRAM_MEDIA_SIZE_MB", 30.97);
    let media_size_b = (media_size_mb * 1024.0 * 1024.0) as u64;
    let stall_timeout = Duration::from_secs_f64(config::f("TELEGRAM_STALL_TIMEOUT", 10.0).max(1.0));
    let total_timeout = Duration::from_secs_f64(config::f("TELEGRAM_TOTAL_TIMEOUT", 60.0).max(1.0));

    let orig = match net::parse_url(&media_url) {
        Some(u) => u,
        None => return TgSpeed { status: "blocked".into(), ..Default::default() },
    };
    let (req_url, ehost) = if proxy.is_some() { (media_url.clone(), None) } else { net::pin_host(&media_url, cfg.ipv6, false) };
    let Some(u) = net::parse_url(&req_url) else {
        return TgSpeed { status: "blocked".into(), ..Default::default() };
    };
    let connect_host = if proxy.is_some() { orig.host.clone() } else { u.host.clone() };
    let sni = ehost.clone().unwrap_or_else(|| orig.host.clone());
    let tls_opts = net::TlsOpts::insecure(&sni);
    let mut conn = match net::open_conn(&connect_host, u.port, Some(&tls_opts), proxy, cfg.ipv6, Duration::from_secs(10), Duration::from_secs(2)) {
        Ok(c) => c,
        Err(_) => return TgSpeed { status: "blocked".into(), ..Default::default() },
    };
    let host_header = ehost.clone().unwrap_or_else(|| orig.host.clone());
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        u.path,
        config::USER_AGENT
    );
    if conn.write_all(req.as_bytes()).is_err() {
        return TgSpeed { status: "blocked".into(), ..Default::default() };
    }
    // Read response headers.
    let (status, headers) = match conn.read_headers(64 * 1024) {
        Ok(h) => parse_status_and_headers(&h),
        Err(_) => return TgSpeed { status: "blocked".into(), ..Default::default() },
    };
    let content_length = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<u64>().ok());
    let _ = status;
    let t_start = Instant::now();
    let mut total_bytes: u64 = 0;
    let mut tick_bytes: u64 = 0;
    let mut last_data = Instant::now();
    let mut last_nonzero_sec: u64 = 0;
    let mut peak_bps = 0.0f64;
    let mut tick_t0 = Instant::now();
    let mut buf = vec![0u8; 65536];
    conn.set_read_timeout(Duration::from_millis(500));
    let mut stopped = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        match conn.read_payload(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total_bytes += n as u64;
                tick_bytes += n as u64;
                last_data = Instant::now();
            }
            Err(e) if matches!(e.kind, super::error::ErrKind::ReadTimeout | super::error::ErrKind::ConnectTimeout) => {}
            Err(_) => break,
        }
        let sec = t_start.elapsed().as_secs();
        if tick_t0.elapsed() >= Duration::from_secs(1) {
            let dt = tick_t0.elapsed().as_secs_f64().max(0.001);
            let bps = tick_bytes as f64 / dt;
            if bps > peak_bps {
                peak_bps = bps;
            }
            if tick_bytes > 0 {
                last_nonzero_sec = sec.max(1);
            }
            tick_bytes = 0;
            tick_t0 = Instant::now();
        }
        if last_data.elapsed() >= stall_timeout || t_start.elapsed() >= total_timeout {
            stopped = true;
            break;
        }
        if let Some(cl) = content_length {
            if total_bytes >= cl {
                break;
            }
        }
    }
    let _ = stopped;
    let duration = t_start.elapsed().as_secs_f64();
    let fully = total_bytes >= (media_size_b as f64 * 0.98) as u64;
    let status = if total_bytes == 0 {
        "blocked"
    } else if fully {
        "ok"
    } else if last_data.elapsed() >= stall_timeout {
        "stalled"
    } else {
        "slow"
    };
    let stall_dur = if last_nonzero_sec > 0 { last_nonzero_sec as f64 } else if duration > 0.0 { duration } else { 1.0 };
    let avg = if status == "stalled" {
        total_bytes as f64 / stall_dur
    } else {
        total_bytes as f64 / duration.max(0.001)
    };
    TgSpeed {
        status: status.to_string(),
        avg_bps: avg,
        peak_bps: peak_bps.max(avg),
        bytes: total_bytes,
        duration_s: duration,
        drop_at_sec: if status == "stalled" { Some(last_nonzero_sec) } else { None },
    }
}

fn pseudo_random_chunk(seed: &mut u64, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    let mut x = *seed;
    for b in out.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = (x >> 24) as u8;
    }
    *seed = x;
    out
}

fn run_upload(cfg: &NativeConfig, proxy: Option<&ProxyCfg>, cancel: &AtomicBool) -> TgSpeed {
    let upload_ip = config::scalar("TELEGRAM_UPLOAD_IP", "149.154.167.220");
    let upload_port = config::u("TELEGRAM_UPLOAD_PORT", 443) as u16;
    let upload_size_mb = config::f("TELEGRAM_UPLOAD_SIZE_MB", 10.0).max(0.1);
    let upload_size_b = (upload_size_mb * 1024.0 * 1024.0) as u64;
    let stall_timeout = Duration::from_secs_f64(config::f("TELEGRAM_STALL_TIMEOUT", 10.0).max(1.0));
    let total_timeout = Duration::from_secs_f64(config::f("TELEGRAM_TOTAL_TIMEOUT", 60.0).max(1.0));
    let t0 = Instant::now();
    let tls_opts = net::TlsOpts::insecure(&upload_ip);
    let mut conn = match net::open_conn(&upload_ip, upload_port, Some(&tls_opts), proxy, cfg.ipv6, Duration::from_secs(10), Duration::from_secs(10)) {
        Ok(c) => c,
        Err(_) => return TgSpeed { status: "blocked".into(), ..Default::default() },
    };
    let host_header = if upload_port == 443 { upload_ip.clone() } else { format!("{upload_ip}:{upload_port}") };
    let req = format!(
        "POST /upload HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {upload_size_b}\r\nConnection: close\r\n\r\n",
        config::USER_AGENT
    );
    if conn.write_all(req.as_bytes()).is_err() {
        return TgSpeed { status: "blocked".into(), ..Default::default() };
    }
    let mut seed = unix_micros() ^ 0x9E37_79B9_7F4A_7C15;
    let chunk = pseudo_random_chunk(&mut seed, 16384);
    let mut sent: u64 = 0;
    let mut peak_bps = 0.0f64;
    let mut last_data = Instant::now();
    let mut last_nonzero_sec: u64 = 0;
    let mut sample_t0 = Instant::now();
    let mut sample_bytes: u64 = 0;
    let mut stalled = false;
    let mut post_err = false;
    conn.set_write_timeout(Duration::from_secs(3));
    while sent < upload_size_b {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let remaining = (upload_size_b - sent) as usize;
        let data = if remaining >= chunk.len() { &chunk[..] } else { &chunk[..remaining] };
        match conn.write_all(data) {
            Ok(()) => {
                sent += data.len() as u64;
                sample_bytes += data.len() as u64;
                last_data = Instant::now();
                last_nonzero_sec = t0.elapsed().as_secs().max(1);
            }
            Err(_) => {
                // Write timeout / broken pipe: wait until stall/total timeout.
                if last_data.elapsed() >= stall_timeout || t0.elapsed() >= total_timeout {
                    stalled = true;
                    post_err = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let now = Instant::now();
        if now.duration_since(sample_t0) >= Duration::from_millis(500) {
            let dt = now.duration_since(sample_t0).as_secs_f64().max(0.001);
            let bps = sample_bytes as f64 / dt;
            if bps > peak_bps {
                peak_bps = bps;
            }
            sample_bytes = 0;
            sample_t0 = now;
        }
        if last_data.elapsed() >= stall_timeout || t0.elapsed() >= total_timeout {
            stalled = true;
            break;
        }
    }
    let duration = t0.elapsed().as_secs_f64().max(0.001);
    let sent_total = sent;
    let avg = sent_total as f64 / duration;
    let peak = peak_bps.max(avg);
    let fully = sent_total >= (upload_size_b as f64 * 0.98) as u64;
    let status = if sent_total == 0 {
        "blocked"
    } else if fully {
        "ok"
    } else if last_data.elapsed() >= stall_timeout || stalled || post_err {
        "stalled"
    } else {
        "slow"
    };
    TgSpeed {
        status: status.to_string(),
        avg_bps: avg,
        peak_bps: peak,
        bytes: sent_total,
        duration_s: duration,
        drop_at_sec: if status == "stalled" { Some(last_nonzero_sec) } else { None },
    }
}

pub fn run_telegram_test(
    cfg: &NativeConfig,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> TelegramSummary {
    upd(NativeUpdate::Stage(StageCode::Telegram));
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let proxy_ref = proxy.as_ref();
    let dc_timeout = Duration::from_secs_f64(config::f("TELEGRAM_DC_PING_TIMEOUT", 5.0).max(1.0));
    let dl_slot: Mutex<Option<TgSpeed>> = Mutex::new(None);
    let ul_slot: Mutex<Option<TgSpeed>> = Mutex::new(None);
    let dc_slot: Mutex<Vec<DcRow>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        s.spawn(|| {
            let dl = run_download(cfg, proxy_ref, cancel);
            *dl_slot.lock().unwrap() = Some(dl);
        });
        s.spawn(|| {
            let ul = run_upload(cfg, proxy_ref, cancel);
            *ul_slot.lock().unwrap() = Some(ul);
        });
        s.spawn(|| {
            let dcs = check_dcs(dc_timeout);
            *dc_slot.lock().unwrap() = dcs;
        });
    });
    let dl = dl_slot.into_inner().unwrap_or_default().unwrap_or_else(|| TgSpeed { status: "error".into(), ..Default::default() });
    let ul = ul_slot.into_inner().unwrap_or_default().unwrap_or_else(|| TgSpeed { status: "error".into(), ..Default::default() });
    let mut dcs = dc_slot.into_inner().unwrap_or_default();
    dcs.sort_by(|a, b| a.name.cmp(&b.name));
    let dc_total = dcs.len();
    let dc_ok = dcs.iter().filter(|d| d.reachable).count();
    let verdict = if (dl.status == "blocked" || ul.status == "blocked") && dc_ok == 0 {
        "blocked"
    } else if matches!(dl.status.as_str(), "stalled" | "slow") || matches!(ul.status.as_str(), "stalled" | "slow") {
        "slow"
    } else if dc_ok < dc_total && dc_ok > 0 {
        "partial"
    } else if dl.status == "ok" && ul.status == "ok" {
        "ok"
    } else {
        "error"
    };
    let summary = TelegramSummary {
        dc_ok,
        dc_total,
        dc_rows: dcs,
        download: dl,
        upload: ul,
        verdict: verdict.to_string(),
    };
    upd(NativeUpdate::Line(NativeEvent::TelegramDc { ok: dc_ok, total: dc_total }));
    upd(NativeUpdate::Line(NativeEvent::TelegramSummary {
        verdict: summary.verdict.clone(),
        dc_ok,
        dc_total,
        download_status: summary.download.status.clone(),
        download_mb: summary.download.bytes as f64 / 1048576.0,
        upload_status: summary.upload.status.clone(),
        upload_mb: summary.upload.bytes as f64 / 1048576.0,
    }));
    summary
}
