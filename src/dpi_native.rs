//! Native DPI detector engine.
//!
//! The checks are a Rust port of `Runnin4ik/dpi-detector` 4.2.4 (MIT,
//! commit `ab40069`): tests 0–5 match the official module test for test —
//! network/system info, DNS availability + resolver/answer substitution,
//! domains (HTTP/TLS 1.2/TLS 1.3), TCP 16–20 KB, whitelist SNI and Telegram.
//! Data lists (`config.yml`, `domains.txt`, `tcp16.json`, `whitelist_sni.txt`)
//! are embedded unchanged from the upstream release.
mod config;
mod dns;
mod domains;
mod error;
mod model;
mod net;
mod netinfo;
mod sni;
mod tcp16;
mod telegram;

pub use config::{DEFAULT_DOMAINS, WHITELIST_SNI};
pub use domains::parse_domain_list;
pub use model::*;
pub use netinfo::BYPASS_TOOLS;
pub use telegram::{format_size, format_speed};

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
    let has = |id: u8| tests.contains(&id);

    // Stub IPs for the domains test are collected silently before the main
    // checks (upstream STUB_IPS_TIMEOUT = 5 s).
    let mut stub_ips = std::collections::HashSet::new();
    if has(2) {
        let timeout = Duration::from_secs_f64(config::f("STUB_IPS_TIMEOUT", 5.0).clamp(1.0, 30.0));
        stub_ips = domains::collect_stub_ips_with_timeout(timeout);
    }

    // Test 0: network and system information.
    if has(0) && !cancel.load(Ordering::Relaxed) {
        upd(NativeUpdate::Stage(StageCode::NetInfo));
        let info = netinfo::run_net_info(cfg, cancel);
        upd(NativeUpdate::Progress { test: 0, done: 0, total: 3, label: "Network".into() });
        upd(NativeUpdate::Line(NativeEvent::Ipv4(info.ipv4.clone())));
        upd(NativeUpdate::Line(NativeEvent::Ipv6(info.ipv6.clone())));
        upd(NativeUpdate::Line(NativeEvent::SystemDns(info.dns.clone())));
        upd(NativeUpdate::Line(NativeEvent::Bypass(info.bypass.clone())));
        upd(NativeUpdate::Progress { test: 0, done: 3, total: 3, label: "Network".into() });
        report.net = Some(info);
    }

    // Test 1: DNS server availability and substitution.
    if has(1) && !cancel.load(Ordering::Relaxed) {
        let dns = dns::run_dns_check(cfg, cancel, upd);
        upd(NativeUpdate::Line(NativeEvent::DnsSummary {
            udp_ok: dns.udp_ok,
            udp_total: dns.udp_total,
            doh_ok: dns.doh_ok,
            doh_total: dns.doh_total,
            dot_ok: dns.dot_ok,
            dot_total: dns.dot_total,
        }));
        for brand in &dns.hijacked_brands {
            upd(NativeUpdate::Line(NativeEvent::DnsHijack(format!("resolver: {brand}"))));
        }
        report.dns = Some(dns);
    }

    // Test 2: domains (HTTP / TLS 1.2 / TLS 1.3).
    if has(2) && !cancel.load(Ordering::Relaxed) {
        let list = if cfg.domains.is_empty() {
            parse_domain_list(DEFAULT_DOMAINS)
        } else {
            cfg.domains.clone()
        };
        let dom = domains::run_domains_test(cfg, &list, &stub_ips, cancel, upd);
        report.domains = Some(dom);
    }

    // Test 3: TCP 16–20 KB.
    let mut tcp_items: Option<Vec<tcp16::TcpItem>> = None;
    if has(3) && !cancel.load(Ordering::Relaxed) {
        let items = tcp16::load_tcp_items();
        let summary = tcp16::run_tcp_test(cfg, &items, cancel, upd);
        report.tcp16 = Some(summary);
        tcp_items = Some(items);
    }

    // Test 4: whitelist SNI search.
    if has(4) && !cancel.load(Ordering::Relaxed) {
        let items = tcp_items.unwrap_or_else(tcp16::load_tcp_items);
        let summary = sni::run_sni_test(cfg, &items, WHITELIST_SNI, cancel, upd);
        report.sni = Some(summary);
    }

    // Test 5: Telegram.
    if has(5) && !cancel.load(Ordering::Relaxed) {
        let summary = telegram::run_telegram_test(cfg, cancel, upd);
        report.telegram = Some(summary);
    }

    report.cancelled = cancel.load(Ordering::Relaxed);
    report
}

#[cfg(test)]
mod smoke_tests {
    use super::*;
    use std::sync::Mutex;

    /// Network smoke test: runs the native engine against the live network.
    /// ZAPRET_DPI_TESTS=012345 selects checks, ZAPRET_DPI_DOMAINS overrides
    /// the domain list (one per line).
    #[test]
    #[ignore = "network smoke test: runs native DPI checks against the live network"]
    fn native_engine_live_smoke() {
        let tests: Vec<u8> = std::env::var("ZAPRET_DPI_TESTS")
            .unwrap_or_else(|_| "0123".into())
            .chars()
            .filter_map(|c| c.to_digit(10).map(|d| d as u8))
            .filter(|d| *d <= 5)
            .collect();
        let domains: Vec<String> = std::env::var("ZAPRET_DPI_DOMAINS")
            .unwrap_or_default()
            .lines()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let cfg = NativeConfig {
            tests,
            domains,
            concurrency: 50,
            ..Default::default()
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let lines: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let upd = |u: NativeUpdate| match u {
            NativeUpdate::Stage(s) => println!("STAGE: {s:?}"),
            NativeUpdate::Progress {
                test,
                done,
                total,
                label,
            } => {
                if done == total || done % 25 == 0 {
                    println!("PROGRESS {test} {label} {done}/{total}");
                }
            }
            NativeUpdate::Line(ev) => {
                println!("LINE: {ev:?}");
                lines.lock().unwrap().push(format!("{ev:?}"));
            }
        };
        let rep = run_native(&cfg, &cancel, &upd);
        println!("VERDICT: {}", crate::dpi_report::native_verdict(&rep));
        if let Some(net) = &rep.net {
            println!("NET: {net:?}");
        }
        if let Some(dns) = &rep.dns {
            println!(
                "DNS: udp {}/{} doh {}/{} dot {}/{} hijack {:?} subst {}/{} fakeip {}/{} top_stub {:?} providers {}",
                dns.udp_ok, dns.udp_total, dns.doh_ok, dns.doh_total, dns.dot_ok, dns.dot_total,
                dns.hijacked_brands, dns.subst_sub, dns.subst_total, dns.fakeip_sub, dns.fakeip_total,
                dns.top_stub, dns.providers.len()
            );
            for p in &dns.providers {
                println!(
                    "PROV {} | doh {:?} | dot {:?} | udp {:?} | egress {:?} | subst {:?}",
                    p.name, p.doh, p.dot, p.udp, p.egress, p.subst
                );
            }
        }
        if let Some(dom) = &rep.domains {
            println!(
                "DOMAINS: total {} http {} t12 {} t13 {} blocked {} ok {} timeout {} dns_fail {} fakeip {} isp {:?} local {:?} real_dns_fail {} no_ipv6 {}",
                dom.total, dom.http_ok, dom.tls12_ok, dom.tls13_ok, dom.blocked, dom.ok, dom.timeout,
                dom.dns_fail, dom.fakeip_stub_count, dom.isp_stubs, dom.local_stubs, dom.real_dns_fail,
                dom.no_ipv6_count
            );
            for r in &dom.rows {
                println!(
                    "DOM {} [{}] HTTP={}({}) TLS12={}({}) TLS13={}({}) detail={:?}",
                    r.domain, r.ip, r.http, r.http_kind, r.tls12, r.tls12_kind, r.tls13, r.tls13_kind, r.detail
                );
            }
        }
        if let Some(tcp) = &rep.tcp16 {
            println!(
                "TCP16: ok {}/{} blocked {} mixed {} elapsed {} ms",
                tcp.ok, tcp.total, tcp.blocked, tcp.mixed, tcp.elapsed_ms
            );
            for r in &tcp.rows {
                println!(
                    "TCP {} {} {} {}:{} -> {} ({}) [{}]",
                    r.id, r.asn, r.provider, r.ip, r.port, r.status, r.detail, r.kind
                );
            }
        }
        if let Some(sni) = &rep.sni {
            println!(
                "SNI: detected {} found {} no_blocked {} checked {} groups {}",
                sni.detected_as, sni.found_as, sni.no_blocked_as, sni.checked, sni.groups.len()
            );
            for g in &sni.groups {
                println!(
                    "SNI {} {} ({}) [{}] found {:?} notes {:?} ban {} ({})",
                    g.provider, g.asn, g.ip, g.status, g.found, g.found_notes, g.ban_after, g.ban_detail
                );
            }
        }
        if let Some(tg) = &rep.telegram {
            println!("TG: verdict {} dc {}/{}", tg.verdict, tg.dc_ok, tg.dc_total);
            for d in &tg.dc_rows {
                println!("TGDC {} {} reachable {} ms {:?}", d.name, d.ip, d.reachable, d.ms);
            }
            println!("TGDL: {:?}", tg.download);
            println!("TGUL: {:?}", tg.upload);
        }
    }
}
