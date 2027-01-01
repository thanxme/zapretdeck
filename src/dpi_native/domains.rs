//! Domain availability checks (test 2): DNS resolution with stub/Fake-IP
//! detection, TLS 1.3, TLS 1.2 and HTTP injection probes.
//! Mirrors `cli/runners.py::run_domains_test`, `core/tls_scanner.py` and
//! `cli/ui.py::build_domain_row` of dpi-detector 4.2.4 (MIT).
use super::config;
use super::dns;
use super::error::{self, ErrKind, NetError, Stage};
use super::model::{DomainRow, DomainsSummary, NativeConfig, NativeEvent, NativeUpdate, StageCode};
use super::net::{self, ProxyCfg};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub fn clean_hostname(url_or_domain: &str) -> String {
    let s = url_or_domain.trim().to_lowercase();
    if !s.contains("://") && !s.contains('[') && s.matches(':').count() >= 2 {
        return s;
    }
    if let Some(u) = net::parse_url(&s) {
        return u.host;
    }
    let with_scheme = format!("http://{s}");
    if let Some(u) = net::parse_url(&with_scheme) {
        return u.host;
    }
    s.split('/').next().unwrap_or("").trim_matches(['[', ']', ':']).to_string()
}

pub fn parse_domain_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split(['\n', '\r', ',', ';', ' ', '\t']) {
        let d = clean_hostname(part);
        if !d.is_empty() && d.contains('.') && !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

#[derive(Clone)]
struct Entry {
    domain: String,
    resolved: Option<String>,
    dns_fake: Option<bool>,
    /// (status, kind, detail, elapsed_s, bytes_read)
    t13: (String, String, String, f64, usize),
    t12: (String, String, String, f64, usize),
    http: (String, String, String, f64, usize),
    no_ipv6: bool,
}

fn placeholder() -> (String, String, String, f64, usize) {
    ("—".into(), "muted".into(), String::new(), 0.0, 0)
}

fn strip_www(s: &str) -> &str {
    s.strip_prefix("www.").unwrap_or(s)
}

fn same_host_redirect(domain: &str, location: &str, base_url: &str) -> Option<(String, bool)> {
    // Returns (location host, same_host) — scheme is https if the location
    // starts with https://, otherwise resolved against the base scheme.
    let loc = location.trim();
    let (scheme, rest) = if let Some(r) = loc.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = loc.strip_prefix("http://") {
        ("http", r)
    } else {
        let base_scheme = if base_url.starts_with("https://") { "https" } else { "http" };
        (base_scheme, loc)
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.split('@').next_back().unwrap_or("").split(':').next().unwrap_or("");
    let loc_host = host.to_lowercase();
    let norm_loc = strip_www(&loc_host).to_string();
    let norm_dom = strip_www(&domain.to_lowercase()).to_string();
    let same = norm_loc == norm_dom || norm_loc.ends_with(&format!(".{norm_dom}"));
    Some((format!("{scheme}:{}", loc_host), same))
}

fn classify_open_error(e: &NetError) -> (String, String, String) {
    let st = if e.stage == Stage::Init { Stage::TcpConnect } else { e.stage };
    let c = error::classify_connect(e, 0, st);
    (c.status, c.kind, c.detail)
}

struct TlsOutcome {
    status: String,
    kind: String,
    detail: String,
    elapsed_s: f64,
}

fn timeout_tls(bytes: usize) -> TlsOutcome {
    let kb = bytes as f64 / 1024.0;
    let min = config::f("TCP_BLOCK_MIN_KB", 12.0);
    let max = config::f("TCP_BLOCK_MAX_KB", 36.0);
    if kb >= min && kb <= max {
        return TlsOutcome {
            status: "TCP16-20".into(),
            kind: "err".into(),
            detail: format!("Timeout {kb:.1}KB"),
            elapsed_s: 0.0,
        };
    }
    if bytes > 0 {
        TlsOutcome {
            status: "TIMEOUT".into(),
            kind: "err".into(),
            detail: format!("Read timeout {kb:.1}KB"),
            elapsed_s: 0.0,
        }
    } else {
        TlsOutcome {
            status: "TIMEOUT".into(),
            kind: "err".into(),
            detail: "Read timeout".into(),
            elapsed_s: 0.0,
        }
    }
}

fn probe_tls_domain(
    domain: &str,
    resolved_ip: &str,
    mode: net::TlsMode,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> TlsOutcome {
    let started = Instant::now();
    let connect_host = if proxy.is_some() {
        domain.to_string()
    } else if resolved_ip.contains(':') {
        format!("[{resolved_ip}]")
    } else {
        resolved_ip.to_string()
    };
    let opts = net::TlsOpts { sni: domain.to_string(), insecure: true, mode };
    let mut conn = match net::open_conn(
        &connect_host,
        443,
        Some(&opts),
        proxy,
        cfg.ipv6,
        cfg.connect_timeout,
        cfg.read_timeout,
    ) {
        Ok(c) => c,
        Err(e) => {
            let (status, kind, detail) = classify_open_error(&e);
            return TlsOutcome { status, kind, detail, elapsed_s: 0.0 };
        }
    };
    let host_header = if proxy.is_some() { domain.to_string() } else { domain.to_string() };
    let req = format!(
        "GET / HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        config::USER_AGENT
    );
    if let Err(e) = conn.write_all(req.as_bytes()) {
        let c = error::classify_read(&e, 0, Stage::SendingData);
        return TlsOutcome { status: c.status, kind: c.kind, detail: c.detail, elapsed_s: started.elapsed().as_secs_f64() };
    }
    let head = match conn.read_headers(64 * 1024) {
        Ok(h) => h,
        Err(e) => {
            if e.kind == ErrKind::ReadTimeout {
                return timeout_tls(0);
            }
            let c = error::classify_read(&e, 0, Stage::ReadingData);
            return TlsOutcome { status: c.status, kind: c.kind, detail: c.detail, elapsed_s: started.elapsed().as_secs_f64() };
        }
    };
    // Parse status and headers.
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let status: u16 = first.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut location = String::new();
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("location") {
                location = v.trim().to_string();
            } else if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().ok();
            }
        }
    }
    if status == 451 {
        return TlsOutcome { status: "BLOCKED".into(), kind: "err".into(), detail: "HTTP 451".into(), elapsed_s: started.elapsed().as_secs_f64() };
    }
    if !location.is_empty() && (300..400).contains(&status) {
        if let Some((loc, same)) = same_host_redirect(domain, &location, "https://") {
            let host_only = loc.split(':').next().unwrap_or("").to_string();
            let short: String = host_only.chars().take(30).collect();
            if same && loc.starts_with("https:") {
                return TlsOutcome { status: "OK".into(), kind: "ok".into(), detail: "→ https".into(), elapsed_s: started.elapsed().as_secs_f64() };
            }
            if same {
                return TlsOutcome { status: "REDIR".into(), kind: "ok".into(), detail: format!("→ {short}"), elapsed_s: started.elapsed().as_secs_f64() };
            }
            return TlsOutcome { status: "REDIR".into(), kind: "err".into(), detail: format!("→ {short}"), elapsed_s: started.elapsed().as_secs_f64() };
        }
        return TlsOutcome { status: "REDIR".into(), kind: "err".into(), detail: format!("→ {}", location.chars().take(30).collect::<String>()), elapsed_s: started.elapsed().as_secs_f64() };
    }
    if (300..400).contains(&status) {
        return TlsOutcome { status: "REDIR".into(), kind: "ok".into(), detail: String::new(), elapsed_s: started.elapsed().as_secs_f64() };
    }
    // Read body up to 64 KB (upstream aiter_bytes stops at 64 KB).
    let mut bytes = 0usize;
    let limit = 64 * 1024;
    let mut tmp = [0u8; 16384];
    let target = content_length.map(|cl| cl.min(limit)).unwrap_or(limit);
    loop {
        if bytes >= target {
            break;
        }
        let want = (target - bytes).min(tmp.len());
        match conn.read_payload(&mut tmp[..want]) {
            Ok(0) => break,
            Ok(n) => bytes += n,
            Err(e) => {
                if e.kind == ErrKind::ReadTimeout {
                    let mut o = timeout_tls(bytes);
                    o.elapsed_s = started.elapsed().as_secs_f64();
                    return o;
                }
                let c = error::classify_read(&e, bytes, Stage::ReadingData);
                return TlsOutcome { status: c.status, kind: c.kind, detail: c.detail, elapsed_s: started.elapsed().as_secs_f64() };
            }
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    if (200..500).contains(&status) {
        TlsOutcome { status: "OK".into(), kind: "ok".into(), detail: String::new(), elapsed_s: elapsed }
    } else {
        TlsOutcome { status: "OK".into(), kind: "ok".into(), detail: format!("HTTP {status}"), elapsed_s: elapsed }
    }
}

fn probe_http_injection(
    domain: &str,
    resolved_ip: &str,
    cfg: &NativeConfig,
    proxy: Option<&ProxyCfg>,
) -> (String, String, String) {
    let clean = domain.replace("https://", "").replace("http://", "");
    let connect_host = if proxy.is_some() {
        clean.clone()
    } else if resolved_ip.contains(':') {
        format!("[{resolved_ip}]")
    } else {
        resolved_ip.to_string()
    };
    let mut conn = match net::open_conn(&connect_host, 80, None, proxy, cfg.ipv6, cfg.connect_timeout, cfg.read_timeout) {
        Ok(c) => c,
        Err(e) => {
            let (s, k, d) = classify_open_error(&e);
            return (s, k, d);
        }
    };
    let req = format!(
        "HEAD / HTTP/1.1\r\nHost: {clean}\r\nUser-Agent: {}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        config::USER_AGENT
    );
    if let Err(e) = conn.write_all(req.as_bytes()) {
        let c = error::classify_read(&e, 0, Stage::SendingData);
        return (c.status, c.kind, c.detail);
    }
    let head = match conn.read_headers(64 * 1024) {
        Ok(h) => h,
        Err(e) => {
            let c = error::classify_read(&e, 0, Stage::ReadingData);
            return (c.status, c.kind, c.detail);
        }
    };
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let status: u16 = first.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut location = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("location") {
                location = v.trim().to_string();
            }
        }
    }
    if status == 451 {
        return ("BLOCKED".into(), "err".into(), "HTTP 451".into());
    }
    if !location.is_empty() && (300..400).contains(&status) {
        if let Some((loc, same)) = same_host_redirect(&clean, &location, "http://") {
            let host_only = loc.split(':').next().unwrap_or("").to_string();
            if same && loc.starts_with("https:") {
                return ("OK".into(), "ok".into(), format!("{status} → https"));
            }
            if same {
                return ("REDIR".into(), "ok".into(), status.to_string());
            }
            return ("REDIR".into(), "err".into(), format!("→ {}", host_only.chars().take(30).collect::<String>()));
        }
        return ("REDIR".into(), "err".into(), format!("→ {}", location.chars().take(30).collect::<String>()));
    }
    if (300..400).contains(&status) {
        return ("REDIR".into(), "ok".into(), status.to_string());
    }
    ("OK".into(), "ok".into(), status.to_string())
}

fn clean_detail(det: &str) -> String {
    let mut s = det.trim().to_string();
    if s.is_empty() || s == "OK" || s == "Error" {
        return String::new();
    }
    s = s.replace("The operation did not complete", "TLS Aborted");
    while s.ends_with('(') || s.ends_with('_') {
        s.pop();
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.replace("Err None: ", "").replace("Conn failed: ", "");
    if s.len() == 8 && s.starts_with("HTTP 2") || s.starts_with("HTTP 3") {
        // HTTP 2xx/3xx details are noisy; keep as is for non-trivial statuses.
    }
    s.trim().to_string()
}

/// Builds the "Детали" column like upstream `build_domain_row`.
fn build_detail(
    http: &(String, String, String, f64, usize),
    t12: &(String, String, String, f64, usize),
    t13: &(String, String, String, f64, usize),
) -> String {
    let http_ok = http.1 == "ok" || http.0 == "REDIR";
    let t12_ok = t12.1 == "ok" || t12.0 == "NO TLS1.3";
    let t13_ok = t13.1 == "ok" || t13.0 == "NO TLS1.3";
    let mut problems: Vec<(String, String)> = Vec::new();
    if !http_ok {
        let mut d = clean_detail(&http.2);
        if let Some(rest) = d.strip_prefix("HTTP ") {
            d = rest.to_string();
        }
        if !d.is_empty() {
            problems.push(("HTTP".into(), d));
        }
    }
    if !t12_ok {
        let d = clean_detail(&t12.2);
        if !d.is_empty() {
            problems.push(("T1.2".into(), d));
        }
    }
    if !t13_ok {
        let d = clean_detail(&t13.2);
        if !d.is_empty() {
            problems.push(("T1.3".into(), d));
        }
    }
    let single = problems.len() == 1;
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (proto, d) in &problems {
        if let Some(e) = grouped.iter_mut().find(|(dd, _)| dd == d) {
            e.1.push(proto.clone());
        } else {
            grouped.push((d.clone(), vec![proto.clone()]));
        }
    }
    let mut details: Vec<String> = Vec::new();
    for (d, protos) in grouped {
        if single {
            details.push(d);
        } else if protos.len() == 1 {
            details.push(format!("{}:{d}", protos[0]));
        } else {
            details.push(d);
        }
    }
    if http_ok && t12_ok && t13_ok {
        let times: Vec<f64> = [t12.3, t13.3].into_iter().filter(|t| *t > 0.0).collect();
        if let Some(min) = times.iter().cloned().fold(None, |a: Option<f64>, b| Some(a.map_or(b, |x| x.min(b)))) {
            details.push(format!("{min:.1}s"));
        }
    }
    details.join("\n")
}

pub fn run_domains_test(
    cfg: &NativeConfig,
    domains: &[String],
    stub_ips: &HashSet<String>,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> DomainsSummary {
    let list: Vec<String> = domains.iter().map(|d| clean_hostname(d)).filter(|d| !d.is_empty()).collect();
    let total = list.len();
    if total == 0 {
        return DomainsSummary::default();
    }
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let phase0: Mutex<Vec<Option<Entry>>> = Mutex::new((0..total).map(|_| None).collect());

    // Phase 0: system DNS resolution + Fake-IP / stub classification.
    upd(NativeUpdate::Stage(StageCode::DomainsResolve));
    let conc = cfg.concurrency.clamp(1, 100);
    {
        let done = AtomicU64::new(0);
        let n = total;
        let phase0_ref = &phase0;
        run_pool(n, conc, |i| {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let domain = &list[i];
            let mut e = Entry {
                domain: domain.clone(),
                resolved: None,
                dns_fake: None,
                t13: ("DNS FAIL".into(), "warn".into(), String::new(), 0.0, 0),
                t12: ("DNS FAIL".into(), "warn".into(), String::new(), 0.0, 0),
                http: ("DNS FAIL".into(), "warn".into(), String::new(), 0.0, 0),
                no_ipv6: false,
            };
            let res = net::resolve_family(domain, 443, cfg.ipv6);
            let (ip, no_v6) = match res {
                Ok(ip) => (Some(ip), false),
                Err(_) if cfg.ipv6 => {
                    // Distinguish NXDOMAIN from disabled IPv6 by trying IPv4.
                    match net::resolve_family(domain, 443, false) {
                        Ok(_) => (None, true),
                        Err(_) => (None, false),
                    }
                }
                Err(_) => (None, false),
            };
            if let Some(ip) = ip {
                let ip_s = ip.to_string();
                let mut fake = dns::fake_ip_type(&ip_s);
                if fake != Some("fakeip") && stub_ips.contains(&ip_s) {
                    fake = Some("isp");
                }
                e.resolved = Some(ip_s.clone());
                match fake {
                    Some("isp") => {
                        let detail = format!("ISP stub -> {ip_s}");
                        e.t13 = ("DNS FAKE".into(), "err".into(), detail.clone(), 0.0, 0);
                        e.t12 = ("DNS FAKE".into(), "err".into(), detail.clone(), 0.0, 0);
                        e.http = ("DNS FAKE".into(), "err".into(), detail, 0.0, 0);
                        e.dns_fake = Some(true);
                    }
                    Some("local") => {
                        let detail = format!("Local IP -> {ip_s}");
                        e.t13 = ("LOCAL IP".into(), "warn".into(), detail.clone(), 0.0, 0);
                        e.t12 = ("LOCAL IP".into(), "warn".into(), detail.clone(), 0.0, 0);
                        e.http = ("LOCAL IP".into(), "warn".into(), detail, 0.0, 0);
                        e.dns_fake = Some(true);
                    }
                    _ => {
                        e.dns_fake = Some(false);
                        // Keep resolved address; probes fill statuses later.
                        e.t13 = placeholder();
                        e.t12 = placeholder();
                        e.http = placeholder();
                    }
                }
            } else {
                let fail_detail = if no_v6 { "IPv6 not supported/disabled" } else { "Domain not found" };
                for col in [&mut e.t13, &mut e.t12, &mut e.http] {
                    *col = ("DNS FAIL".into(), "warn".into(), fail_detail.to_string(), 0.0, 0);
                }
                e.no_ipv6 = no_v6;
                e.dns_fake = None;
            }
            phase0_ref.lock().unwrap()[i] = Some(e);
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            upd(NativeUpdate::Progress { test: 2, done: d as usize, total: n, label: "DNS".into() });
        });
    }
    let mut entries: Vec<Entry> = phase0
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            e.unwrap_or_else(|| {
                let detail = "Domain not found".to_string();
                Entry {
                    domain: list[i].clone(),
                    resolved: None,
                    dns_fake: None,
                    t13: ("DNS FAIL".into(), "warn".into(), detail.clone(), 0.0, 0),
                    t12: ("DNS FAIL".into(), "warn".into(), detail.clone(), 0.0, 0),
                    http: ("DNS FAIL".into(), "warn".into(), detail, 0.0, 0),
                    no_ipv6: false,
                }
            })
        })
        .collect();
    let _ = &mut entries;

    // Phase 1: TLS 1.3
    upd(NativeUpdate::Stage(StageCode::DomainsTls13));
    let mut t13_res: Vec<Option<(String, String, String, f64)>> = vec![None; total];
    {
        let done = AtomicU64::new(0);
        let locked = Mutex::new(&mut t13_res);
        run_pool(total, conc, |i| {
            if !cancel.load(Ordering::Relaxed) {
                let e = &entries[i];
                if e.dns_fake == Some(false) {
                    if let Some(ip) = &e.resolved {
                        let o = probe_tls_domain(&e.domain, ip, net::TlsMode::Tls13, cfg, proxy.as_ref());
                        locked.lock().unwrap()[i] = Some((o.status, o.kind, o.detail, o.elapsed_s));
                    }
                }
            }
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            upd(NativeUpdate::Progress { test: 2, done: d as usize, total, label: "TLS 1.3".into() });
        });
    }
    // Phase 2: TLS 1.2
    upd(NativeUpdate::Stage(StageCode::DomainsTls12));
    let mut t12_res: Vec<Option<(String, String, String, f64)>> = vec![None; total];
    {
        let done = AtomicU64::new(0);
        let locked = Mutex::new(&mut t12_res);
        run_pool(total, conc, |i| {
            if !cancel.load(Ordering::Relaxed) {
                let e = &entries[i];
                if e.dns_fake == Some(false) {
                    if let Some(ip) = &e.resolved {
                        let o = probe_tls_domain(&e.domain, ip, net::TlsMode::Tls12, cfg, proxy.as_ref());
                        locked.lock().unwrap()[i] = Some((o.status, o.kind, o.detail, o.elapsed_s));
                    }
                }
            }
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            upd(NativeUpdate::Progress { test: 2, done: d as usize, total, label: "TLS 1.2".into() });
        });
    }
    // Phase 3: HTTP injection (HEAD)
    upd(NativeUpdate::Stage(StageCode::DomainsHttp));
    let mut http_res: Vec<Option<(String, String, String)>> = vec![None; total];
    {
        let done = AtomicU64::new(0);
        let locked = Mutex::new(&mut http_res);
        run_pool(total, conc, |i| {
            if !cancel.load(Ordering::Relaxed) {
                let e = &entries[i];
                if e.dns_fake == Some(false) {
                    if let Some(ip) = &e.resolved {
                        let (s, k, d) = probe_http_injection(&e.domain, ip, cfg, proxy.as_ref());
                        locked.lock().unwrap()[i] = Some((s, k, d));
                    }
                }
            }
            let d = done.fetch_add(1, Ordering::Relaxed) + 1;
            upd(NativeUpdate::Progress { test: 2, done: d as usize, total, label: "HTTP".into() });
        });
    }
    let _ = &t13_res;
    let _ = &t12_res;
    let _ = &http_res;

    // Merge results into entries.
    for i in 0..total {
        if let Some((s, k, d, el)) = t13_res[i].take() {
            entries[i].t13 = (s, k, d, el, 0);
        }
        if let Some((s, k, d, el)) = t12_res[i].take() {
            entries[i].t12 = (s, k, d, el, 0);
        }
        if let Some((s, k, d)) = http_res[i].take() {
            entries[i].http = (s, k, d, 0.0, 0);
        }
    }

    // Build rows sorted by domain.
    entries.sort_by(|a, b| a.domain.cmp(&b.domain));
    let mut rows: Vec<DomainRow> = Vec::with_capacity(total);
    let mut http_ok = 0usize;
    let mut t12_ok = 0usize;
    let mut t13_ok = 0usize;
    let mut blocked = 0usize;
    let mut ok = 0usize;
    let mut timeout = 0usize;
    let mut dns_fail = 0usize;
    let mut no_ipv6_count = 0usize;
    let mut isp_stubs: HashMap<String, usize> = HashMap::new();
    let mut local_stubs: HashMap<String, usize> = HashMap::new();
    let mut fakeip_stubs: HashMap<String, usize> = HashMap::new();

    for e in &entries {
        let detail = build_detail(&e.http, &e.t12, &e.t13);
        let is_ok_kind = |k: &str| k == "ok";
        if is_ok_kind(&e.http.1) {
            http_ok += 1;
        }
        if is_ok_kind(&e.t12.1) {
            t12_ok += 1;
        }
        if is_ok_kind(&e.t13.1) {
            t13_ok += 1;
        }
        if error::status_is_blocked(&e.http.0) || error::status_is_blocked(&e.t12.0) || error::status_is_blocked(&e.t13.0) {
            blocked += 1;
        }
        if is_ok_kind(&e.t13.1) || is_ok_kind(&e.t12.1) {
            ok += 1;
        }
        if e.t13.0.contains("TIMEOUT") || e.t12.0.contains("TIMEOUT") {
            timeout += 1;
        }
        let row_dns_fail = e.t13.0.contains("DNS FAIL") || e.http.0.contains("DNS FAIL");
        if row_dns_fail {
            dns_fail += 1;
            if e.no_ipv6 {
                no_ipv6_count += 1;
            }
        }
        if let Some(ip) = &e.resolved {
            let mut ft = dns::fake_ip_type(ip);
            if ft != Some("fakeip") && stub_ips.contains(ip) {
                ft = Some("isp");
            }
            match ft {
                Some("isp") => *isp_stubs.entry(ip.clone()).or_insert(0) += 1,
                Some("local") => *local_stubs.entry(ip.clone()).or_insert(0) += 1,
                Some("fakeip") => *fakeip_stubs.entry(ip.clone()).or_insert(0) += 1,
                _ => {}
            }
        }
        rows.push(DomainRow {
            domain: e.domain.clone(),
            ip: e.resolved.clone().unwrap_or_else(|| "-".into()),
            http: e.http.0.clone(),
            tls12: e.t12.0.clone(),
            tls13: e.t13.0.clone(),
            http_kind: e.http.1.clone(),
            tls12_kind: e.t12.1.clone(),
            tls13_kind: e.t13.1.clone(),
            detail: detail.clone(),
            http_detail: e.http.2.clone(),
            tls12_detail: e.t12.2.clone(),
            tls13_detail: e.t13.2.clone(),
            resolved_ip: e.resolved.clone(),
            dns_fake: e.dns_fake,
        });
    }

    let sort_counts = |m: HashMap<String, usize>| -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    };
    let summary = DomainsSummary {
        total,
        http_ok,
        tls12_ok: t12_ok,
        tls13_ok: t13_ok,
        blocked,
        ok,
        timeout,
        dns_fail,
        rows,
        fakeip_stub_count: fakeip_stubs.values().sum(),
        isp_stubs: sort_counts(isp_stubs),
        local_stubs: sort_counts(local_stubs),
        real_dns_fail: dns_fail.saturating_sub(no_ipv6_count),
        no_ipv6_count,
    };
    upd(NativeUpdate::Line(NativeEvent::DomainsSummary {
        total,
        http_ok,
        tls12_ok: t12_ok,
        tls13_ok: t13_ok,
        blocked,
    }));
    for r in &summary.rows {
        upd(NativeUpdate::Line(NativeEvent::DomainRow {
            domain: r.domain.clone(),
            ip: r.ip.clone(),
            http: r.http.clone(),
            tls12: r.tls12.clone(),
            tls13: r.tls13.clone(),
        }));
    }
    summary
}

/// Collects stub IPs in a background thread with a hard timeout (5 s upstream).
pub fn collect_stub_ips_with_timeout(timeout: Duration) -> HashSet<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let set = dns::collect_stub_ips();
        let _ = tx.send(set);
    });
    rx.recv_timeout(timeout).unwrap_or_default()
}

fn run_pool<F: Fn(usize) + Sync>(n: usize, concurrency: usize, f: F) {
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
