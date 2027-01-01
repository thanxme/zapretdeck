//! Native DPI report history and verdict.
//!
//! Stores completed native checks as JSON files under
//! `%APPDATA%\ZapretDeck\dpidetector\history` and computes the overall verdict.
//! (The official module is an external program; its console report is not
//! parsed by ZapretDeck anymore.)
use crate::dpi_native::*;
use crate::tgproxy::{json_to_string, parse_json, Json};
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub id: String,
    pub started: String,
    pub duration_s: f32,
    pub engine: String,
    pub tests: String,
    pub verdict: String,
    pub report_path: Option<String>,
    pub exit_code: Option<i32>,
    pub native: Option<NativeReport>,
}

// ===================== verdict =====================

pub fn native_verdict(rep: &NativeReport) -> String {
    if rep.cancelled {
        return "cancelled".into();
    }
    let mut level = 0i32;
    let mut any = false;
    if let Some(net) = &rep.net {
        any = true;
        if net.no_public_ip {
            level = level.max(1);
        }
    }
    if let Some(dns) = &rep.dns {
        any = true;
        if dns.udp_ok < dns.udp_total || dns.doh_ok < dns.doh_total || dns.dot_ok < dns.dot_total {
            level = level.max(1);
        }
        let all_down = (dns.udp_total > 0 && dns.udp_ok == 0)
            || (dns.doh_total > 0 && dns.doh_ok == 0)
            || (dns.dot_total > 0 && dns.dot_ok == 0);
        if !dns.hijacked_brands.is_empty() || dns.subst_sub > 0 && dns.fakeip_sub == 0 || all_down {
            level = 2;
        } else if dns.subst_sub > 0 || dns.fakeip_sub > 0 {
            level = level.max(1);
        }
    }
    if let Some(dom) = &rep.domains {
        any = true;
        if dom.blocked > 0 {
            level = 2;
        } else if dom.http_ok < dom.total || dom.tls12_ok < dom.total || dom.tls13_ok < dom.total || dom.ok < dom.total {
            level = level.max(1);
        }
    }
    if let Some(tcp) = &rep.tcp16 {
        any = true;
        if tcp.blocked > 0 {
            level = 2;
        } else if tcp.mixed > 0 || tcp.ok < tcp.total {
            level = level.max(1);
        }
    }
    if let Some(tg) = &rep.telegram {
        any = true;
        match tg.verdict.as_str() {
            "blocked" | "error" => level = 2,
            "slow" | "partial" => level = level.max(1),
            _ => {}
        }
    }
    if let Some(sni) = &rep.sni {
        if !sni.groups.is_empty() || sni.detected_as > 0 {
            any = true;
        }
    }
    if !any {
        return "unknown".into();
    }
    match level {
        0 => "ok".into(),
        1 => "partial".into(),
        _ => "blocked".into(),
    }
}

// ===================== JSON helpers =====================

fn obj(items: Vec<(&str, Json)>) -> Json {
    Json::Obj(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}
fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}
fn os(v: &Option<String>) -> Json {
    match v {
        Some(x) => Json::Str(x.clone()),
        None => Json::Null,
    }
}
fn b(v: bool) -> Json {
    Json::Bool(v)
}
fn n<T: ToString>(v: T) -> Json {
    Json::Num(v.to_string())
}
fn f(v: f64) -> Json {
    if v.is_finite() {
        Json::Num(format!("{v}"))
    } else {
        Json::Num("0".into())
    }
}
fn opt_num<T: ToString>(v: &Option<T>) -> Json {
    match v {
        Some(x) => Json::Num(x.to_string()),
        None => Json::Null,
    }
}
fn arr_str(v: &[String]) -> Json {
    Json::Arr(v.iter().cloned().map(Json::Str).collect())
}
fn arr_obj(v: Vec<Json>) -> Json {
    Json::Arr(v)
}
fn get<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    match v {
        Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}
fn str_or(v: &Json, key: &str, def: &str) -> String {
    get(v, key).and_then(|x| x.as_str()).unwrap_or(def).to_string()
}
fn opt_str(v: &Json, key: &str) -> Option<String> {
    get(v, key).and_then(|x| x.as_str()).map(|s| s.to_string())
}
fn bool_or(v: &Json, key: &str, def: bool) -> bool {
    get(v, key).and_then(|x| x.as_bool()).unwrap_or(def)
}
fn num_f64(v: &Json, key: &str, def: f64) -> f64 {
    get(v, key).and_then(|x| x.as_f64()).unwrap_or(def)
}
fn num_usize(v: &Json, key: &str, def: usize) -> usize {
    get(v, key).and_then(|x| x.as_f64()).map(|x| x.max(0.0) as usize).unwrap_or(def)
}
fn num_u64(v: &Json, key: &str, def: u64) -> u64 {
    get(v, key).and_then(|x| x.as_f64()).map(|x| x.max(0.0) as u64).unwrap_or(def)
}
fn arr<'a>(v: &'a Json, key: &str) -> &'a [Json] {
    match get(v, key) {
        Some(Json::Arr(a)) => a,
        _ => &[],
    }
}
fn arr_strs(v: &Json, key: &str) -> Vec<String> {
    arr(v, key).iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()
}

// ===================== model <-> JSON =====================

fn cell_to_json(c: &DnsCell) -> Json {
    obj(vec![("t", s(&c.text)), ("k", s(&c.kind))])
}
fn cell_from_json(v: &Json) -> DnsCell {
    DnsCell { text: str_or(v, "t", ""), kind: str_or(v, "k", "") }
}

fn provider_to_json(p: &DnsProviderRow) -> Json {
    obj(vec![
        ("name", s(&p.name)),
        ("doh", arr_obj(p.doh.iter().map(cell_to_json).collect())),
        ("dot", arr_obj(p.dot.iter().map(cell_to_json).collect())),
        ("udp", arr_obj(p.udp.iter().map(cell_to_json).collect())),
        ("egress", arr_obj(p.egress.iter().map(cell_to_json).collect())),
        ("subst", arr_obj(p.subst.iter().map(cell_to_json).collect())),
    ])
}
fn provider_from_json(v: &Json) -> DnsProviderRow {
    let cells = |key: &str| arr(v, key).iter().map(cell_from_json).collect();
    DnsProviderRow {
        name: str_or(v, "name", ""),
        doh: cells("doh"),
        dot: cells("dot"),
        udp: cells("udp"),
        egress: cells("egress"),
        subst: cells("subst"),
    }
}

fn ipinfo_to_json(i: &IpInfo) -> Json {
    obj(vec![
        ("ip", os(&i.ip)),
        ("ttlb", opt_num(&i.ttlb_ms)),
        ("timed_out", b(i.timed_out)),
        ("asn", os(&i.asn)),
        ("subnet", os(&i.subnet)),
        ("cc", os(&i.cc)),
        ("org", os(&i.org)),
    ])
}
fn ipinfo_from_json(v: &Json) -> IpInfo {
    IpInfo {
        ip: opt_str(v, "ip"),
        ttlb_ms: get(v, "ttlb").and_then(|x| x.as_f64()).map(|x| x as u32),
        timed_out: bool_or(v, "timed_out", false),
        asn: opt_str(v, "asn"),
        subnet: opt_str(v, "subnet"),
        cc: opt_str(v, "cc"),
        org: opt_str(v, "org"),
    }
}

fn system_to_json(sd: &SystemDns) -> Json {
    let pairs = |items: &[(String, String)]| -> Json {
        arr_obj(items.iter().map(|(a, b)| obj(vec![("a", s(a)), ("b", s(b))])).collect())
    };
    obj(vec![
        ("os", os(&sd.os)),
        ("active", pairs(&sd.active)),
        ("active_name", os(&sd.active_name)),
        ("active_ip", os(&sd.active_ip)),
        ("other_static", pairs(&sd.other_static)),
        ("doh", arr_str(&sd.doh)),
        ("upstream", os(&sd.upstream)),
        ("upstream_label", os(&sd.upstream_label)),
        ("fallback", b(sd.fallback)),
    ])
}
fn system_from_json(v: &Json) -> SystemDns {
    let pairs = |key: &str| -> Vec<(String, String)> {
        arr(v, key)
            .iter()
            .map(|x| (str_or(x, "a", ""), str_or(x, "b", "")))
            .collect()
    };
    SystemDns {
        os: opt_str(v, "os"),
        active: pairs("active"),
        active_name: opt_str(v, "active_name"),
        active_ip: opt_str(v, "active_ip"),
        other_static: pairs("other_static"),
        doh: arr_strs(v, "doh"),
        upstream: opt_str(v, "upstream"),
        upstream_label: opt_str(v, "upstream_label"),
        fallback: bool_or(v, "fallback", false),
    }
}

fn dns_to_json(d: &DnsSummary) -> Json {
    obj(vec![
        ("udp_ok", n(d.udp_ok)),
        ("udp_total", n(d.udp_total)),
        ("doh_ok", n(d.doh_ok)),
        ("doh_total", n(d.doh_total)),
        ("dot_ok", n(d.dot_ok)),
        ("dot_total", n(d.dot_total)),
        ("hijack", arr_str(&d.hijack)),
        ("hijacked_brands", arr_str(&d.hijacked_brands)),
        ("resolvers_total", n(d.resolvers_total)),
        ("subst_sub", n(d.subst_sub)),
        ("subst_total", n(d.subst_total)),
        ("fakeip_sub", n(d.fakeip_sub)),
        ("fakeip_total", n(d.fakeip_total)),
        ("providers", arr_obj(d.providers.iter().map(provider_to_json).collect())),
        ("forbidden", arr_str(&d.forbidden)),
        ("allowed", arr_str(&d.allowed)),
        ("top_stub", os(&d.top_stub)),
        ("top_stub_fakeip", b(d.top_stub_fakeip)),
    ])
}
fn dns_from_json(v: &Json) -> DnsSummary {
    DnsSummary {
        udp_ok: num_usize(v, "udp_ok", 0),
        udp_total: num_usize(v, "udp_total", 0),
        doh_ok: num_usize(v, "doh_ok", 0),
        doh_total: num_usize(v, "doh_total", 0),
        dot_ok: num_usize(v, "dot_ok", 0),
        dot_total: num_usize(v, "dot_total", 0),
        hijack: arr_strs(v, "hijack"),
        hijacked_brands: arr_strs(v, "hijacked_brands"),
        resolvers_total: num_usize(v, "resolvers_total", 0),
        subst_sub: num_usize(v, "subst_sub", 0),
        subst_total: num_usize(v, "subst_total", 0),
        fakeip_sub: num_usize(v, "fakeip_sub", 0),
        fakeip_total: num_usize(v, "fakeip_total", 0),
        providers: arr(v, "providers").iter().map(provider_from_json).collect(),
        forbidden: arr_strs(v, "forbidden"),
        allowed: arr_strs(v, "allowed"),
        top_stub: opt_str(v, "top_stub"),
        top_stub_fakeip: bool_or(v, "top_stub_fakeip", false),
    }
}

fn domain_row_to_json(r: &DomainRow) -> Json {
    obj(vec![
        ("domain", s(&r.domain)),
        ("ip", s(&r.ip)),
        ("http", s(&r.http)),
        ("tls12", s(&r.tls12)),
        ("tls13", s(&r.tls13)),
        ("hk", s(&r.http_kind)),
        ("k12", s(&r.tls12_kind)),
        ("k13", s(&r.tls13_kind)),
        ("detail", s(&r.detail)),
        ("hd", s(&r.http_detail)),
        ("d12", s(&r.tls12_detail)),
        ("d13", s(&r.tls13_detail)),
        ("resolved", os(&r.resolved_ip)),
        ("dns_fake", match r.dns_fake { Some(x) => b(x), None => Json::Null }),
    ])
}
fn domain_row_from_json(v: &Json) -> DomainRow {
    DomainRow {
        domain: str_or(v, "domain", ""),
        ip: str_or(v, "ip", "-"),
        http: str_or(v, "http", "—"),
        tls12: str_or(v, "tls12", "—"),
        tls13: str_or(v, "tls13", "—"),
        http_kind: str_or(v, "hk", "muted"),
        tls12_kind: str_or(v, "k12", "muted"),
        tls13_kind: str_or(v, "k13", "muted"),
        detail: str_or(v, "detail", ""),
        http_detail: str_or(v, "hd", ""),
        tls12_detail: str_or(v, "d12", ""),
        tls13_detail: str_or(v, "d13", ""),
        resolved_ip: opt_str(v, "resolved"),
        dns_fake: get(v, "dns_fake").and_then(|x| x.as_bool()),
    }
}
fn stub_pairs_to_json(v: &[(String, usize)]) -> Json {
    arr_obj(v.iter().map(|(ip, c)| obj(vec![("ip", s(ip)), ("n", n(*c))])).collect())
}
fn stub_pairs_from_json(v: &Json, key: &str) -> Vec<(String, usize)> {
    arr(v, key).iter().map(|x| (str_or(x, "ip", ""), num_usize(x, "n", 0))).collect()
}

fn domains_to_json(d: &DomainsSummary) -> Json {
    obj(vec![
        ("total", n(d.total)),
        ("http_ok", n(d.http_ok)),
        ("tls12_ok", n(d.tls12_ok)),
        ("tls13_ok", n(d.tls13_ok)),
        ("blocked", n(d.blocked)),
        ("ok", n(d.ok)),
        ("timeout", n(d.timeout)),
        ("dns_fail", n(d.dns_fail)),
        ("rows", arr_obj(d.rows.iter().map(domain_row_to_json).collect())),
        ("fakeip_stub_count", n(d.fakeip_stub_count)),
        ("isp_stubs", stub_pairs_to_json(&d.isp_stubs)),
        ("local_stubs", stub_pairs_to_json(&d.local_stubs)),
        ("real_dns_fail", n(d.real_dns_fail)),
        ("no_ipv6_count", n(d.no_ipv6_count)),
    ])
}
fn domains_from_json(v: &Json) -> DomainsSummary {
    DomainsSummary {
        total: num_usize(v, "total", 0),
        http_ok: num_usize(v, "http_ok", 0),
        tls12_ok: num_usize(v, "tls12_ok", 0),
        tls13_ok: num_usize(v, "tls13_ok", 0),
        blocked: num_usize(v, "blocked", 0),
        ok: num_usize(v, "ok", 0),
        timeout: num_usize(v, "timeout", 0),
        dns_fail: num_usize(v, "dns_fail", 0),
        rows: arr(v, "rows").iter().map(domain_row_from_json).collect(),
        fakeip_stub_count: num_usize(v, "fakeip_stub_count", 0),
        isp_stubs: stub_pairs_from_json(v, "isp_stubs"),
        local_stubs: stub_pairs_from_json(v, "local_stubs"),
        real_dns_fail: num_usize(v, "real_dns_fail", 0),
        no_ipv6_count: num_usize(v, "no_ipv6_count", 0),
    }
}

fn tcp_row_to_json(r: &Tcp16Row) -> Json {
    obj(vec![
        ("id", s(&r.id)),
        ("asn", s(&r.asn)),
        ("provider", s(&r.provider)),
        ("ip", s(&r.ip)),
        ("port", n(r.port)),
        ("status", s(&r.status)),
        ("kind", s(&r.kind)),
        ("detail", s(&r.detail)),
    ])
}
fn tcp_row_from_json(v: &Json) -> Tcp16Row {
    Tcp16Row {
        id: str_or(v, "id", ""),
        asn: str_or(v, "asn", ""),
        provider: str_or(v, "provider", ""),
        ip: str_or(v, "ip", ""),
        port: num_usize(v, "port", 443) as u16,
        status: str_or(v, "status", ""),
        kind: str_or(v, "kind", "muted"),
        detail: str_or(v, "detail", ""),
    }
}
fn tcp_to_json(t: &Tcp16Summary) -> Json {
    obj(vec![
        ("total", n(t.total)),
        ("ok", n(t.ok)),
        ("blocked", n(t.blocked)),
        ("mixed", n(t.mixed)),
        ("elapsed_ms", n(t.elapsed_ms)),
        ("rows", arr_obj(t.rows.iter().map(tcp_row_to_json).collect())),
    ])
}
fn tcp_from_json(v: &Json) -> Tcp16Summary {
    Tcp16Summary {
        total: num_usize(v, "total", 0),
        ok: num_usize(v, "ok", 0),
        blocked: num_usize(v, "blocked", 0),
        mixed: num_usize(v, "mixed", 0),
        elapsed_ms: num_u64(v, "elapsed_ms", 0),
        rows: arr(v, "rows").iter().map(tcp_row_from_json).collect(),
    }
}

fn sni_group_to_json(g: &SniGroup) -> Json {
    obj(vec![
        ("asn", s(&g.asn)),
        ("ip", s(&g.ip)),
        ("provider", s(&g.provider)),
        ("found", arr_str(&g.found)),
        ("notes", arr_str(&g.found_notes)),
        ("ban", b(g.ban_after)),
        ("ban_detail", s(&g.ban_detail)),
        ("status", s(&g.status)),
    ])
}
fn sni_group_from_json(v: &Json) -> SniGroup {
    let found = arr_strs(v, "found");
    let status = opt_str(v, "status").unwrap_or_else(|| {
        if found.is_empty() {
            "not_found".into()
        } else {
            "found".into()
        }
    });
    SniGroup {
        asn: str_or(v, "asn", ""),
        ip: str_or(v, "ip", ""),
        provider: str_or(v, "provider", ""),
        found,
        found_notes: arr_strs(v, "notes"),
        ban_after: bool_or(v, "ban", false),
        ban_detail: str_or(v, "ban_detail", ""),
        status,
    }
}
fn sni_to_json(x: &SniSummary) -> Json {
    obj(vec![
        ("groups", arr_obj(x.groups.iter().map(sni_group_to_json).collect())),
        ("checked", n(x.checked)),
        ("detected_as", n(x.detected_as)),
        ("found_as", n(x.found_as)),
        ("no_blocked_as", b(x.no_blocked_as)),
        ("sni_total", n(x.sni_total)),
    ])
}
fn sni_from_json(v: &Json) -> SniSummary {
    SniSummary {
        groups: arr(v, "groups").iter().map(sni_group_from_json).collect(),
        checked: num_usize(v, "checked", 0),
        detected_as: num_usize(v, "detected_as", 0),
        found_as: num_usize(v, "found_as", 0),
        no_blocked_as: bool_or(v, "no_blocked_as", false),
        sni_total: num_usize(v, "sni_total", 0),
    }
}

fn tg_speed_to_json(x: &TgSpeed) -> Json {
    obj(vec![
        ("status", s(&x.status)),
        ("avg_bps", f(x.avg_bps)),
        ("peak_bps", f(x.peak_bps)),
        ("bytes", n(x.bytes)),
        ("duration_s", f(x.duration_s)),
        ("drop_at_sec", opt_num(&x.drop_at_sec)),
    ])
}
fn tg_speed_from_json(v: &Json) -> TgSpeed {
    TgSpeed {
        status: str_or(v, "status", "error"),
        avg_bps: num_f64(v, "avg_bps", 0.0),
        peak_bps: num_f64(v, "peak_bps", 0.0),
        bytes: num_u64(v, "bytes", 0),
        duration_s: num_f64(v, "duration_s", 0.0),
        drop_at_sec: get(v, "drop_at_sec").and_then(|x| x.as_f64()).map(|x| x as u64),
    }
}
fn dc_to_json(r: &DcRow) -> Json {
    obj(vec![
        ("name", s(&r.name)),
        ("ip", s(&r.ip)),
        ("reachable", b(r.reachable)),
        ("ms", opt_num(&r.ms)),
    ])
}
fn dc_from_json(v: &Json) -> DcRow {
    DcRow {
        name: str_or(v, "name", ""),
        ip: str_or(v, "ip", ""),
        reachable: bool_or(v, "reachable", false),
        ms: get(v, "ms").and_then(|x| x.as_f64()).map(|x| x as u128),
    }
}
fn tg_to_json(t: &TelegramSummary) -> Json {
    obj(vec![
        ("dc_ok", n(t.dc_ok)),
        ("dc_total", n(t.dc_total)),
        ("dc_rows", arr_obj(t.dc_rows.iter().map(dc_to_json).collect())),
        ("download", tg_speed_to_json(&t.download)),
        ("upload", tg_speed_to_json(&t.upload)),
        ("verdict", s(&t.verdict)),
    ])
}
fn tg_from_json(v: &Json) -> TelegramSummary {
    TelegramSummary {
        dc_ok: num_usize(v, "dc_ok", 0),
        dc_total: num_usize(v, "dc_total", 0),
        dc_rows: arr(v, "dc_rows").iter().map(dc_from_json).collect(),
        download: get(v, "download").map(tg_speed_from_json).unwrap_or_default(),
        upload: get(v, "upload").map(tg_speed_from_json).unwrap_or_default(),
        verdict: str_or(v, "verdict", "error"),
    }
}

fn net_to_json(x: &NetInfo) -> Json {
    obj(vec![
        ("ipv4", os(&x.ipv4)),
        ("ipv6", os(&x.ipv6)),
        ("dns", arr_str(&x.dns)),
        ("bypass", arr_str(&x.bypass)),
        ("v4", x.v4.as_ref().map(ipinfo_to_json).unwrap_or(Json::Null)),
        ("v6", x.v6.as_ref().map(ipinfo_to_json).unwrap_or(Json::Null)),
        ("system", system_to_json(&x.system)),
        ("no_public_ip", b(x.no_public_ip)),
    ])
}
fn net_from_json(v: &Json) -> NetInfo {
    NetInfo {
        ipv4: opt_str(v, "ipv4"),
        ipv6: opt_str(v, "ipv6"),
        dns: arr_strs(v, "dns"),
        bypass: arr_strs(v, "bypass"),
        v4: get(v, "v4").filter(|x| matches!(x, Json::Obj(_))).map(ipinfo_from_json),
        v6: get(v, "v6").filter(|x| matches!(x, Json::Obj(_))).map(ipinfo_from_json),
        system: get(v, "system").map(system_from_json).unwrap_or_default(),
        no_public_ip: bool_or(v, "no_public_ip", false),
    }
}

fn native_to_json(r: &NativeReport) -> Json {
    obj(vec![
        ("cancelled", b(r.cancelled)),
        ("net", r.net.as_ref().map(net_to_json).unwrap_or(Json::Null)),
        ("dns", r.dns.as_ref().map(dns_to_json).unwrap_or(Json::Null)),
        ("domains", r.domains.as_ref().map(domains_to_json).unwrap_or(Json::Null)),
        ("tcp16", r.tcp16.as_ref().map(tcp_to_json).unwrap_or(Json::Null)),
        ("sni", r.sni.as_ref().map(sni_to_json).unwrap_or(Json::Null)),
        ("telegram", r.telegram.as_ref().map(tg_to_json).unwrap_or(Json::Null)),
    ])
}
fn native_from_json(v: &Json) -> NativeReport {
    NativeReport {
        net: get(v, "net").filter(|x| matches!(x, Json::Obj(_))).map(net_from_json),
        dns: get(v, "dns").filter(|x| matches!(x, Json::Obj(_))).map(dns_from_json),
        domains: get(v, "domains").filter(|x| matches!(x, Json::Obj(_))).map(domains_from_json),
        tcp16: get(v, "tcp16").filter(|x| matches!(x, Json::Obj(_))).map(tcp_from_json),
        sni: get(v, "sni").filter(|x| matches!(x, Json::Obj(_))).map(sni_from_json),
        telegram: get(v, "telegram").filter(|x| matches!(x, Json::Obj(_))).map(tg_from_json),
        cancelled: bool_or(v, "cancelled", false),
    }
}

impl HistoryEntry {
    fn to_json(&self) -> Json {
        let mut items = vec![
            ("schema".to_string(), s("2")),
            ("started".to_string(), s(&self.started)),
            ("duration_s".to_string(), f(self.duration_s as f64)),
            ("engine".to_string(), s("native")),
            ("tests".to_string(), s(&self.tests)),
            ("verdict".to_string(), s(&self.verdict)),
            ("report_path".to_string(), os(&self.report_path)),
            (
                "exit_code".to_string(),
                match self.exit_code {
                    Some(c) => Json::Num(c.to_string()),
                    None => Json::Null,
                },
            ),
            (
                "native".to_string(),
                self.native.as_ref().map(native_to_json).unwrap_or(Json::Null),
            ),
        ];
        let _ = &mut items;
        Json::Obj(items)
    }

    fn from_json(id: &str, v: &Json) -> Option<HistoryEntry> {
        // Old official-module entries (engine = "official") are ignored.
        let engine = str_or(v, "engine", "native");
        let native = match get(v, "native") {
            Some(x @ Json::Obj(_)) => Some(native_from_json(x)),
            _ => None,
        };
        if engine != "native" && native.is_none() {
            return None;
        }
        if native.is_none() && opt_str(v, "verdict").is_none() {
            return None;
        }
        Some(HistoryEntry {
            id: id.to_string(),
            started: str_or(v, "started", ""),
            duration_s: num_f64(v, "duration_s", 0.0) as f32,
            engine: "native".into(),
            tests: str_or(v, "tests", ""),
            verdict: str_or(v, "verdict", "unknown"),
            report_path: opt_str(v, "report_path"),
            exit_code: get(v, "exit_code").and_then(|x| x.as_str()).and_then(|x| x.parse::<i32>().ok()),
            native,
        })
    }
}

pub fn save_entry(entry: &HistoryEntry) -> bool {
    let dir = crate::dpi::history_dir();
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let text = json_to_string(&entry.to_json());
    crate::core::write_atomic(&dir.join(format!("{}.json", entry.id)), text.as_bytes()).is_ok()
}

pub fn load_history() -> Vec<HistoryEntry> {
    let dir = crate::dpi::history_dir();
    let mut entries = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return entries;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("run-") || !name.ends_with(".json") {
            continue;
        }
        let id = name.trim_end_matches(".json").to_string();
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = parse_json(&text) else {
            continue;
        };
        if let Some(mut entry) = HistoryEntry::from_json(&id, &v) {
            entry.id = id;
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.id.cmp(&a.id)));
    entries
}

fn history_file_epoch(id: &str, started: &str, path: &PathBuf) -> u64 {
    if let Some(e) = crate::dpi::timestamp_epoch(started) {
        return e;
    }
    if let Some(rest) = id.strip_prefix("run-") {
        if rest.len() >= 19 {
            let formatted = format!(
                "{}-{}-{} {}:{}:{}",
                &rest[0..4], &rest[5..7], &rest[8..10], &rest[11..13], &rest[14..16], &rest[17..19]
            );
            if let Some(e) = crate::dpi::timestamp_epoch(&formatted) {
                return e;
            }
        }
    }
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn history_files() -> Vec<(PathBuf, u64, String)> {
    let dir = crate::dpi::history_dir();
    let mut files = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return files;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("run-") || !name.ends_with(".json") {
            continue;
        }
        let id = name.trim_end_matches(".json");
        let mut started = String::new();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(v) = parse_json(&text) {
                started = str_or(&v, "started", "");
            }
        }
        let name_owned = name.to_string();
        let epoch = history_file_epoch(id, &started, &path);
        files.push((path, epoch, name_owned));
    }
    files
}

pub fn prune_history(keep_count: u32, keep_days: u32) -> usize {
    if keep_count == 0 && keep_days == 0 {
        return 0;
    }
    let now = crate::dpi::now_epoch();
    let mut files = history_files();
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
    let mut removed = 0usize;
    for (idx, (path, epoch, _)) in files.into_iter().enumerate() {
        let too_many = keep_count > 0 && idx >= keep_count as usize;
        let too_old = keep_days > 0 && now.saturating_sub(epoch) > keep_days as u64 * 86_400;
        if (too_many || too_old) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn clear_history() -> usize {
    let files = history_files();
    let mut removed = 0usize;
    for (path, _, _) in files {
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
