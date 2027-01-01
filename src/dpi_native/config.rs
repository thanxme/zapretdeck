//! Upstream configuration and data for the native DPI engine.
//!
//! Source: `Runnin4ik/dpi-detector` (MIT), version 4.2.4, commit `ab40069`.
//! `config.yml`, `domains.txt`, `tcp16.json` and `whitelist_sni.txt` are
//! embedded unchanged; the tiny YAML reader below extracts only the top-level
//! lists and scalars used by the checks, so upstream data updates are copied
//! without editing Rust code.
use std::sync::OnceLock;

pub const CONFIG_YML: &str = include_str!("../dpi_data/config.yml");
pub const DEFAULT_DOMAINS: &str = include_str!("../dpi_data/domains.txt");
pub const TCP16_JSON: &str = include_str!("../dpi_data/tcp16.json");
pub const WHITELIST_SNI: &str = include_str!("../dpi_data/whitelist_sni.txt");

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36";

#[derive(Clone, Debug)]
enum Value {
    Scalar(String),
    List(Vec<String>),
    ListOfLists(Vec<Vec<String>>),
}

fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (i, ch) in line.char_indices() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '#' {
                    return &line[..i];
                }
            }
        }
    }
    line
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn split_inline_list(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in inner.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                ',' => {
                    let t = cur.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                    cur.clear();
                }
                '[' | ']' => {}
                _ => cur.push(ch),
            },
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

fn parse_config() -> Vec<(String, Value)> {
    let lines: Vec<&str> = CONFIG_YML.lines().collect();
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let raw = lines[i];
        i += 1;
        if raw.starts_with(char::is_whitespace) || raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, rest)) = raw.split_once(':') else {
            continue;
        };
        let key = key.trim().to_string();
        let rest = strip_comment(rest).trim().to_string();
        if !rest.is_empty() {
            let v = if rest.starts_with('[') && rest.ends_with(']') {
                Value::List(split_inline_list(&rest[1..rest.len() - 1]))
            } else {
                Value::Scalar(unquote(&rest))
            };
            out.push((key, v));
            continue;
        }
        // Block list (or nested block list): collect indented "- ..." lines.
        let mut items: Vec<String> = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() || l.trim_start().starts_with('#') {
                i += 1;
                continue;
            }
            if !l.starts_with(char::is_whitespace) {
                break;
            }
            let t = strip_comment(l).trim();
            i += 1;
            if let Some(item) = t.strip_prefix('-') {
                let item = item.trim();
                if !item.is_empty() {
                    items.push(item.to_string());
                }
            }
        }
        let all_brackets = !items.is_empty() && items.iter().all(|s| s.starts_with('[') && s.ends_with(']'));
        if all_brackets {
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|s| split_inline_list(&s[1..s.len() - 1]))
                .collect();
            out.push((key, Value::ListOfLists(rows)));
        } else {
            let vals: Vec<String> = items
                .iter()
                .map(|s| {
                    if s.starts_with('[') && s.ends_with(']') {
                        s[1..s.len() - 1].trim().to_string()
                    } else {
                        unquote(s)
                    }
                })
                .collect();
            out.push((key, Value::List(vals)));
        }
    }
    out
}

fn config() -> &'static Vec<(String, Value)> {
    static CFG: OnceLock<Vec<(String, Value)>> = OnceLock::new();
    CFG.get_or_init(parse_config)
}

fn value(key: &str) -> Option<&'static Value> {
    config().iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

pub fn scalar(key: &str, def: &str) -> String {
    match value(key) {
        Some(Value::Scalar(s)) if !s.is_empty() && !s.eq_ignore_ascii_case("null") => s.clone(),
        _ => def.to_string(),
    }
}

pub fn opt_scalar(key: &str) -> Option<String> {
    match value(key) {
        Some(Value::Scalar(s)) if !s.is_empty() && !s.eq_ignore_ascii_case("null") => Some(s.clone()),
        _ => None,
    }
}

pub fn list_strings(key: &str) -> Vec<String> {
    match value(key) {
        Some(Value::List(v)) => v.clone(),
        Some(Value::ListOfLists(rows)) => rows
            .iter()
            .filter_map(|r| r.first().cloned())
            .collect(),
        _ => Vec::new(),
    }
}

pub fn list_lists(key: &str) -> Vec<Vec<String>> {
    match value(key) {
        Some(Value::ListOfLists(v)) => v.clone(),
        _ => Vec::new(),
    }
}

pub fn f(key: &str, def: f64) -> f64 {
    scalar(key, "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(def)
}

pub fn u(key: &str, def: usize) -> usize {
    scalar(key, "")
        .trim()
        .parse::<usize>()
        .ok()
        .unwrap_or(def)
}

fn server_port(row: &[String], def: u16) -> u16 {
    row.get(3).and_then(|s| s.trim().parse::<u16>().ok()).unwrap_or(def)
}

/// `(kind, addr, name, port)` entries from `DNS_AVAILABILITY_SERVERS`.
pub fn dns_availability_servers() -> Vec<(String, String, String, u16)> {
    list_lists("DNS_AVAILABILITY_SERVERS")
        .into_iter()
        .filter_map(|row| {
            if row.len() < 3 {
                return None;
            }
            let kind = row[2].trim().to_ascii_lowercase();
            let def = match kind.as_str() {
                "udp" => 53u16,
                "dot" => 853,
                _ => 443,
            };
            Some((kind, row[0].clone(), row[1].clone(), server_port(&row, def)))
        })
        .collect()
}

pub fn dns_udp_servers() -> Vec<(String, String)> {
    list_lists("DNS_UDP_SERVERS")
        .into_iter()
        .filter_map(|row| {
            if row.len() >= 2 {
                Some((row[0].clone(), row[1].clone()))
            } else {
                None
            }
        })
        .collect()
}

pub fn dns_check_domains() -> Vec<String> {
    list_strings("DNS_CHECK_DOMAINS")
}

pub fn dns_availability_domains() -> Vec<String> {
    list_strings("DNS_AVAILABILITY_DOMAINS")
}

pub fn cymru_doh_servers() -> Vec<String> {
    let v = list_strings("CYMRU_DOH_SERVERS");
    if v.is_empty() {
        vec![
            "https://dns.google/dns-query".into(),
            "https://cloudflare-dns.com/dns-query".into(),
            "https://common.dot.dns.yandex.net/dns-query".into(),
        ]
    } else {
        v
    }
}

pub fn ip4_lookup_urls() -> Vec<String> {
    let v = list_strings("IP4_LOOKUP_URLS");
    if v.is_empty() {
        vec![
            "https://api4.ipify.org".into(),
            "https://api.ipify.org".into(),
            "https://v4.ident.me".into(),
            "https://ipv4.icanhazip.com".into(),
        ]
    } else {
        v
    }
}

pub fn ip6_lookup_urls() -> Vec<String> {
    let v = list_strings("IP6_LOOKUP_URLS");
    if v.is_empty() {
        vec![
            "https://api64.ipify.org".into(),
            "https://icanhazip.com".into(),
            "https://ifconfig.me/ip".into(),
            "https://v6.ident.me".into(),
        ]
    } else {
        v
    }
}

pub fn dns_known_resolver_names() -> Vec<String> {
    let v: Vec<String> = list_strings("DNS_KNOWN_RESOLVER_NAMES")
        .into_iter()
        .map(|s| s.to_lowercase())
        .collect();
    if v.is_empty() {
        [
            "google", "cloudflarenet", "i3dnet", "cdn77", "alibaba-cn-net", "as-vultr", "cdnext",
            "xtom", "tencent-net-ap-cn", "misaka-cis-as", "as-anexia", "ru-jsciot", "yandex",
            "cisco", "woodynet",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    } else {
        v
    }
}

#[derive(Clone, Debug)]
pub struct TelegramDc {
    pub ip: String,
    pub label: String,
}

pub fn telegram_dcs() -> Vec<TelegramDc> {
    let v = list_lists("TELEGRAM_DCS");
    if v.is_empty() {
        return vec![
            TelegramDc { ip: "149.154.175.53".into(), label: "DC1".into() },
            TelegramDc { ip: "149.154.167.51".into(), label: "DC2".into() },
            TelegramDc { ip: "149.154.175.100".into(), label: "DC3".into() },
            TelegramDc { ip: "149.154.167.91".into(), label: "DC4".into() },
            TelegramDc { ip: "91.108.56.130".into(), label: "DC5".into() },
        ];
    }
    v.into_iter()
        .filter(|r| r.len() >= 2)
        .map(|r| TelegramDc { ip: r[0].clone(), label: r[1].clone() })
        .collect()
}

/// Default SNI for TCP 16–20 KB probes.
pub fn fat_default_sni() -> String {
    scalar("FAT_DEFAULT_SNI", "example.com")
}
