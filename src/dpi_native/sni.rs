//! Whitelist SNI search (test 4), ported from
//! `cli/runners.py::run_whitelist_sni_test` of dpi-detector 4.2.4 (MIT).
use super::config;
use super::model::{NativeConfig, NativeEvent, NativeUpdate, SniGroup, SniSummary, StageCode};
use super::net::{self, ProxyCfg};
use super::tcp16::{asn_display, probe_tcp_16_20, TcpItem, TcpProbe};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

struct Semaphore {
    permits: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    fn new(n: usize) -> Semaphore {
        Semaphore { permits: Mutex::new(n.max(1)), cv: Condvar::new() }
    }
    fn acquire(&self) {
        let mut g = self.permits.lock().unwrap_or_else(|e| e.into_inner());
        while *g == 0 {
            g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        *g -= 1;
    }
    fn release(&self) {
        let mut g = self.permits.lock().unwrap_or_else(|e| e.into_inner());
        *g += 1;
        self.cv.notify_one();
    }
}

fn strip_as_prefix(s: &str) -> String {
    let u = s.trim().to_uppercase();
    let stripped = u.strip_prefix("AS").unwrap_or(&u);
    stripped.to_string()
}

fn clean_sni_list(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut num = 0usize;
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        num += 1;
        out.push((s.to_string(), num));
    }
    out
}

fn probe_status_ok(p: &TcpProbe) -> bool {
    p.status.contains("OK")
}
fn probe_status_detected(p: &TcpProbe) -> bool {
    p.status.contains("DETECTED")
}
fn probe_has_at(p: &TcpProbe) -> bool {
    p.detail.contains("at ")
}

/// Returns true when the probe failed at connection level (no OK, no DETECTED
/// and no "at XKB" marker): used for the per-batch ban heuristic.
fn probe_connect_fail(p: &TcpProbe) -> bool {
    !probe_status_ok(p) && !probe_status_detected(p) && !probe_has_at(p)
}

#[derive(Clone)]
struct BaseRow {
    item: TcpItem,
    asn_str: String,
    asn_key: String,
    provider: String,
    probe: TcpProbe,
}

pub fn run_sni_test(
    cfg: &NativeConfig,
    items: &[TcpItem],
    whitelist_text: &str,
    cancel: &AtomicBool,
    upd: &(dyn Fn(NativeUpdate) + Sync),
) -> SniSummary {
    let sni_list = clean_sni_list(whitelist_text);
    let port443: Vec<TcpItem> = items.iter().filter(|it| it.port == 443).cloned().collect();
    let mut summary = SniSummary {
        groups: Vec::new(),
        checked: port443.len(),
        detected_as: 0,
        found_as: 0,
        no_blocked_as: false,
        sni_total: sni_list.len(),
    };
    if port443.is_empty() {
        return summary;
    }
    let proxy: Option<ProxyCfg> = cfg.proxy.as_deref().and_then(net::parse_proxy);
    let conc = cfg.concurrency.clamp(1, 100);
    let batch_size = config::u("SNI_BATCH_SIZE", 5).max(1);
    let top_n = config::u("SNI_TOP_N", 3).max(1);
    let def_sni = config::fat_default_sni();

    // Group items by ASN (or IP when ASN is empty).
    let mut asn_order: Vec<String> = Vec::new();
    let mut by_asn: HashMap<String, Vec<TcpItem>> = HashMap::new();
    for item in &port443 {
        let raw = item.asn.trim();
        let key = if !raw.is_empty() { strip_as_prefix(raw) } else { item.ip.clone() };
        if !by_asn.contains_key(&key) {
            asn_order.push(key.clone());
        }
        by_asn.entry(key).or_default().push(item.clone());
    }

    // Phase 1: base probe for all port-443 targets.
    upd(NativeUpdate::Stage(StageCode::Sni { asn: String::new(), ip: String::new() }));
    let base_results: Mutex<Vec<Option<BaseRow>>> = Mutex::new((0..port443.len()).map(|_| None).collect());
    let done = AtomicU64::new(0);
    let next = AtomicU64::new(0);
    let total = port443.len();
    let workers = conc.min(total.max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                if i >= total || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let item = port443[i].clone();
                let sni = if item.sni.is_empty() { def_sni.clone() } else { item.sni.clone() };
                let probe = probe_tcp_16_20(&item.ip, 443, &sni, None, cfg, proxy.as_ref());
                let raw = item.asn.trim();
                let key = if !raw.is_empty() { strip_as_prefix(raw) } else { item.ip.clone() };
                let row = BaseRow {
                    asn_str: asn_display(raw),
                    asn_key: key,
                    provider: item.provider.clone(),
                    item,
                    probe,
                };
                base_results.lock().unwrap()[i] = Some(row);
                let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                upd(NativeUpdate::Progress { test: 4, done: d as usize, total: total.max(1), label: "SNI base".into() });
            });
        }
    });
    let base_rows: Vec<BaseRow> = base_results.into_inner().unwrap_or_default().into_iter().flatten().collect();

    // Pick the DETECTED IP with the smallest RTT for each AS.
    let mut asn_candidate: HashMap<String, BaseRow> = HashMap::new();
    for row in base_rows {
        if !probe_status_detected(&row.probe) {
            continue;
        }
        let rtt = row.probe.rtt.unwrap_or(9999.0);
        match asn_candidate.get(&row.asn_key) {
            Some(prev) if prev.probe.rtt.unwrap_or(9999.0) <= rtt => {}
            _ => {
                asn_candidate.insert(row.asn_key.clone(), row);
            }
        }
    }
    let mut detected_rows: Vec<BaseRow> = asn_candidate.into_values().collect();
    if detected_rows.is_empty() {
        summary.no_blocked_as = true;
        return summary;
    }
    detected_rows.sort_by(|a, b| a.provider.to_lowercase().cmp(&b.provider.to_lowercase()));
    summary.detected_as = detected_rows.len();
    let _ = asn_order;

    // Global probe semaphore shared by all AS tasks (like the upstream
    // asyncio.Semaphore(config.MAX_CONCURRENT)).
    let sem = Semaphore::new(conc);
    let groups: Mutex<Vec<SniGroup>> = Mutex::new(Vec::new());
    let done_as = AtomicU64::new(0);
    let total_as = detected_rows.len();
    let locked_probe = |ip: &str, sni: &str, hint: Option<f64>| -> TcpProbe {
        sem.acquire();
        let res = probe_tcp_16_20(ip, 443, sni, hint, cfg, proxy.as_ref());
        sem.release();
        res
    };

    std::thread::scope(|s| {
        for row in &detected_rows {
            let locked_probe = &locked_probe;
            let groups = &groups;
            let sni_list = &sni_list;
            let done_as = &done_as;
            s.spawn(move || {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let ip = &row.item.ip;
                let mut found: Vec<(String, Option<usize>)> = Vec::new();
                let mut ban_detected = false;
                let mut ban_detail = String::new();
                // Step 0: no SNI.
                let p0 = locked_probe(ip, "", row.probe.rtt);
                if probe_status_ok(&p0) {
                    found.push(("(без SNI)".to_string(), None));
                } else if !probe_status_detected(&p0) && !probe_has_at(&p0) {
                    ban_detected = true;
                    ban_detail = p0.status.clone();
                }
                if found.len() < top_n && !ban_detected {
                    let mut idx = 0usize;
                    while idx < sni_list.len() && found.len() < top_n {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let batch_end = (idx + batch_size).min(sni_list.len());
                        let batch = &sni_list[idx..batch_end];
                        // Probe the whole batch in parallel.
                        let batch_results: Mutex<Vec<Option<(String, TcpProbe)>>> =
                            Mutex::new((0..batch.len()).map(|_| None).collect());
                        std::thread::scope(|bs| {
                            for (bi, (sni, _num)) in batch.iter().enumerate() {
                                let batch_results = &batch_results;
                                bs.spawn(move || {
                                    let p = locked_probe(ip, sni, row.probe.rtt);
                                    batch_results.lock().unwrap()[bi] = Some((sni.clone(), p));
                                });
                            }
                        });
                        let results: Vec<(String, TcpProbe)> = batch_results
                            .into_inner()
                            .unwrap_or_default()
                            .into_iter()
                            .flatten()
                            .collect();
                        let connect_fails = results.iter().filter(|(_, p)| probe_connect_fail(p)).count();
                        if connect_fails == batch.len() && !batch.is_empty() {
                            ban_detected = true;
                            if let Some((_, p)) = results.first() {
                                ban_detail = p.status.clone();
                            }
                            break;
                        }
                        for (sni, num) in batch {
                            if found.len() >= top_n {
                                break;
                            }
                            if results.iter().any(|(s, p)| s == sni && probe_status_ok(p)) {
                                found.push((sni.clone(), Some(*num)));
                            }
                        }
                        idx = batch_end;
                    }
                }
                let status = if !found.is_empty() {
                    "found"
                } else if ban_detected {
                    "ban"
                } else {
                    "not_found"
                };
                let labels: Vec<String> = found.iter().map(|(l, _)| l.clone()).collect();
                let notes: Vec<String> = found
                    .iter()
                    .map(|(_, n)| n.map(|v| format!("#{v}")).unwrap_or_default())
                    .collect();
                let group = SniGroup {
                    asn: row.asn_str.clone(),
                    ip: row.item.ip.clone(),
                    provider: row.provider.clone(),
                    found: labels.clone(),
                    found_notes: notes,
                    ban_after: ban_detected,
                    ban_detail: ban_detail.clone(),
                    status: status.to_string(),
                };
                upd(NativeUpdate::Line(NativeEvent::SniRow {
                    asn: group.asn.clone(),
                    ip: group.ip.clone(),
                    found: labels,
                    ban: ban_detected,
                    detail: if ban_detected { ban_detail } else { String::new() },
                }));
                groups.lock().unwrap().push(group);
                let d = done_as.fetch_add(1, Ordering::Relaxed) + 1;
                upd(NativeUpdate::Progress { test: 4, done: d as usize, total: total_as.max(1), label: "SNI".into() });
                let _ = Duration::from_secs(0);
            });
        }
    });
    let mut groups = groups.into_inner().unwrap_or_default();
    groups.sort_by(|a, b| a.provider.to_lowercase().cmp(&b.provider.to_lowercase()).then_with(|| a.asn.cmp(&b.asn)));
    summary.found_as = groups.iter().filter(|g| !g.found.is_empty()).count();
    summary.groups = groups;
    summary
}
