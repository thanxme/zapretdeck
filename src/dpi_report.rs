//! Structured results for the DPI detector: the official module report
//! adapter, overall verdicts and persistent run history (JSON, no external
//! dependencies).

use crate::dpi_native::{
    DcRow, DnsRow, DnsSummary, DomainRow, DomainsSummary, NativeReport, NetInfo, SniGroup,
    SniSummary, Tcp16Row, Tcp16Summary, TelegramSummary, TgSpeed,
};
use crate::tgproxy::{parse_json, Json};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

// ===================== result model =====================

#[derive(Clone, Debug)]
pub struct DpiStatus {
    pub text: String,
    /// "ok" | "warn" | "err" | "muted"
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct DpiRow {
    pub title: String,
    pub statuses: Vec<DpiStatus>,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct DpiSection {
    /// "summary" | "network" | "dns" | "domains" | "tcp" | "sni" | "telegram" | "other"
    pub key: String,
    pub title: String,
    pub rows: Vec<DpiRow>,
}

#[derive(Clone, Debug, Default)]
pub struct OfficialReport {
    /// "ok" | "partial" | "blocked" (empty when the format was not recognized)
    pub verdict: String,
    pub sections: Vec<DpiSection>,
}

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
    pub official: Option<OfficialReport>,
}

// ===================== official report adapter =====================

fn status(text: impl Into<String>, kind: &str) -> DpiStatus {
    DpiStatus {
        text: text.into(),
        kind: kind.to_string(),
    }
}

fn normalize_units(s: &str) -> String {
    s.replace("МБ/с", "MB/s")
        .replace("КБ/с", "KB/s")
        .replace("Б/с", "B/s")
        .replace("МБ", "MB")
        .replace("КБ", "KB")
        .replace("ГБ", "GB")
        .replace("мс", "ms")
        .replace("Мбит/с", "Mbit/s")
        .replace("Кбит/с", "Kbit/s")
}

fn split_cells(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !(t.contains('│') || t.contains('┃')) {
        return None;
    }
    let inner = t.trim_matches(|c: char| c == '│' || c == '┃' || c.is_whitespace());
    Some(
        inner
            .split(|c| c == '│' || c == '┃')
            .map(|s| s.trim().to_string())
            .collect(),
    )
}

fn split_label_value(s: &str) -> Option<(String, String)> {
    let s = s.trim();
    let gap = s.find("  ");
    let colon = s.find(':');
    // A network panel line like "IPv4: 1.2.3.4  Subnet: ..." starts with a
    // label followed by a colon; summary rows use column padding instead.
    if let Some(c) = colon {
        if gap.map_or(true, |g| c < g) {
            let label = s[..c].trim();
            let value = s[c + 1..].trim();
            if !label.is_empty() && !value.is_empty() {
                return Some((label.to_string(), value.to_string()));
            }
        }
    }
    if let Some(pos) = gap {
        let label = s[..pos].trim();
        let value = s[pos..].trim();
        if !label.is_empty() && !value.is_empty() {
            return Some((label.to_string(), value.to_string()));
        }
    }
    if let Some((label, value)) = s.split_once(':') {
        let label = label.trim();
        let value = value.trim();
        if !label.is_empty() && !value.is_empty() {
            return Some((label.to_string(), value.to_string()));
        }
    }
    None
}

fn parse_ratio(token: &str) -> Option<(u32, u32)> {
    let token = token.trim_matches(|c: char| {
        !(c.is_ascii_digit() || c == '/')
    });
    let (a, b) = token.split_once('/')?;
    let a = a.trim().parse::<u32>().ok()?;
    let b = b.trim().parse::<u32>().ok()?;
    Some((a, b))
}

fn first_ratio(s: &str) -> Option<(u32, u32)> {
    for tok in s.split_whitespace() {
        if let Some(r) = parse_ratio(tok) {
            return Some(r);
        }
    }
    None
}

fn ratio_kind(a: u32, b: u32) -> &'static str {
    if b == 0 || a == b {
        "ok"
    } else if a == 0 {
        "err"
    } else {
        "warn"
    }
}

fn status_kind_from_cell(cell: &str) -> &'static str {
    let t = cell.trim();
    if t.is_empty() || t == "—" || t == "-" {
        return "muted";
    }
    let up = t.to_ascii_uppercase();
    if up.starts_with("OK") || up == "REDIR" || up.contains("NO TLS1.3") {
        return "ok";
    }
    if up.contains("DROP")
        || up.contains("FAIL")
        || up.contains("BLOCK")
        || up.contains("DETECTED")
        || up.contains("REFUSED")
        || up.contains("RST")
        || up.contains("ERR")
        || up.contains("TIMEOUT")
        || up.contains("FAKE")
        || up.contains("ISP PAGE")
    {
        return "err";
    }
    if up.contains("MIXED") || up.contains("LOCAL IP") || up.contains("SLOW") {
        return "warn";
    }
    if let Some((a, b)) = first_ratio(&up) {
        return ratio_kind(a, b);
    }
    if up.contains("MS") {
        return "ok";
    }
    "muted"
}

fn parse_tg_status(value: &str) -> (String, &'static str) {
    let v = value.trim_start();
    const STATUSES: &[(&str, &str)] = &[
        ("НЕДОСТУПНО", "err"),
        ("ЗАМЕДЛЕНИЕ+ОБРЫВ", "warn"),
        ("ЗАМЕДЛЕНИЕ", "warn"),
        ("ОБРЫВ", "warn"),
        ("ОШИБКА", "err"),
        ("ОК", "ok"),
    ];
    for (prefix, kind) in STATUSES {
        if v.starts_with(prefix) {
            return ((*prefix).to_string(), kind);
        }
    }
    let first = v.split_whitespace().next().unwrap_or("");
    if first.is_empty() {
        (String::new(), "muted")
    } else {
        (first.to_string(), "warn")
    }
}

fn strip_tg_status(value: &str) -> String {
    let v = value.trim_start();
    for prefix in [
        "НЕДОСТУПНО",
        "ЗАМЕДЛЕНИЕ+ОБРЫВ",
        "ЗАМЕДЛЕНИЕ",
        "ОБРЫВ",
        "ОШИБКА",
        "ОК",
    ] {
        if let Some(rest) = v.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    v.to_string()
}

fn strip_status_tokens(value: &str) -> String {
    // For the "Итог" table values look like "ОК 5/5  DC1 10ms ..." or
    // "НЕДОСТУПНЫ 0/5  DC1× ...". Drop the leading status word and ratio.
    let mut words: Vec<&str> = value.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    if matches!(
        words[0],
        "ОК" | "НЕДОСТУПНЫ" | "НЕДОСТУПНО" | "ОШИБКА" | "ЗАМЕДЛЕНИЕ" | "ОБРЫВ"
    ) {
        words.remove(0);
    }
    if words.first().and_then(|w| parse_ratio(w)).is_some() {
        words.remove(0);
    }
    words.join(" ")
}

fn normalize_detail(value: &str) -> String {
    let v = normalize_units(value.trim());
    if v == "—" || v == "-" {
        String::new()
    } else {
        v
    }
}

fn parse_summary_row(cell: &str) -> Option<(DpiRow, i32, bool)> {
    let (label_raw, value_raw) = split_label_value(cell)?;
    let label = label_raw.trim().trim_end_matches(':').to_string();
    let value = normalize_units(value_raw.trim());
    let mut statuses: Vec<DpiStatus> = Vec::new();
    let mut detail = String::new();
    let mut level = 0i32;
    let mut known = true;

    match label.as_str() {
        "DNS доступность" => {
            let toks: Vec<&str> = value.split_whitespace().collect();
            let mut i = 0usize;
            while i + 1 < toks.len() {
                if let Some((a, b)) = parse_ratio(toks[i]) {
                    let kind = ratio_kind(a, b);
                    if kind == "err" {
                        level = level.max(2);
                    } else if kind == "warn" {
                        level = level.max(1);
                    }
                    statuses.push(status(format!("{} {a}/{b}", toks[i + 1]), kind));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if statuses.is_empty() {
                statuses.push(status(value.clone(), "warn"));
                level = level.max(1);
            }
        }
        "Подмена резолвера" => {
            if value.is_empty() || value == "—" || value == "-" {
                statuses.push(status("OK", "ok"));
            } else {
                statuses.push(status("ОБНАРУЖЕНА", "err"));
                detail = value.clone();
                level = 2;
            }
        }
        l if l.starts_with("FakeIP") || l == "Подмена ответов" => {
            if let Some((a, b)) = first_ratio(&value) {
                if a == 0 {
                    statuses.push(status(format!("0/{b} UDP"), "ok"));
                } else {
                    statuses.push(status(format!("{a}/{b} UDP"), "err"));
                    level = 2;
                }
            } else {
                statuses.push(status(value.clone(), "warn"));
                level = level.max(1);
            }
        }
        "Домены" => {
            let toks: Vec<&str> = value.split_whitespace().collect();
            let mut i = 0usize;
            while i + 1 < toks.len() {
                if let Some((a, b)) = parse_ratio(toks[i]) {
                    let kind = ratio_kind(a, b);
                    if kind == "err" {
                        level = level.max(2);
                    } else if kind == "warn" {
                        level = level.max(1);
                    }
                    statuses.push(status(format!("{} {a}/{b}", toks[i + 1]), kind));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if statuses.is_empty() {
                statuses.push(status(value.clone(), "warn"));
                level = level.max(1);
            }
        }
        "TCP 16-20KB" | "TCP 16–20KB" => {
            let toks: Vec<&str> = value.split_whitespace().collect();
            let mut i = 0usize;
            let mut ratio_opt = None;
            let mut blocked = None;
            let mut mixed = None;
            while i < toks.len() {
                match toks[i] {
                    "√" => {
                        if i + 1 < toks.len() {
                            ratio_opt = parse_ratio(toks[i + 1]);
                            i += 2;
                            continue;
                        }
                    }
                    "×" => {
                        if i + 1 < toks.len() {
                            blocked = toks[i + 1]
                                .trim_matches(|c: char| !c.is_ascii_digit())
                                .parse::<u32>()
                                .ok();
                            i += 2;
                            continue;
                        }
                    }
                    "≈" => {
                        if i + 1 < toks.len() {
                            mixed = toks[i + 1]
                                .trim_matches(|c: char| !c.is_ascii_digit())
                                .parse::<u32>()
                                .ok();
                            i += 2;
                            continue;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            if let Some((a, b)) = ratio_opt {
                let kind = ratio_kind(a, b);
                if kind == "err" {
                    level = level.max(2);
                } else if kind == "warn" {
                    level = level.max(1);
                }
                statuses.push(status(format!("OK {a}/{b}"), kind));
            }
            if let Some(n) = blocked {
                if n > 0 {
                    statuses.push(status(format!("блок. {n}"), "err"));
                    level = 2;
                }
            }
            if let Some(n) = mixed {
                if n > 0 {
                    statuses.push(status(format!("смеш. {n}"), "warn"));
                    level = level.max(1);
                }
            }
            if statuses.is_empty() {
                statuses.push(status(value.clone(), "warn"));
                level = level.max(1);
            }
        }
        l if l.starts_with("TG ") => {
            if l.contains("Датацентры") {
                let (a, b) = first_ratio(&value).unwrap_or((0, 0));
                let kind = if b > 0 && a == b {
                    "ok"
                } else if a == 0 {
                    "err"
                } else {
                    "warn"
                };
                let text = if kind == "ok" {
                    format!("ОК {a}/{b}")
                } else if a == 0 {
                    format!("НЕДОСТУПНЫ {a}/{b}")
                } else {
                    format!("{a}/{b}")
                };
                statuses.push(status(text, kind));
                detail = strip_status_tokens(&value);
                if kind == "warn" {
                    level = level.max(1);
                }
                // Like the native verdict, 0/5 DC ping alone does not make
                // the whole check blocked when download/upload are fine.
            } else {
                let (st_text, kind) = parse_tg_status(&value);
                if !st_text.is_empty() {
                    statuses.push(status(st_text, kind));
                }
                if kind == "err" {
                    level = 2;
                } else if kind == "warn" {
                    level = level.max(1);
                }
                detail = strip_tg_status(&value);
            }
        }
        _ => {
            known = false;
            statuses.push(status(value.clone(), "muted"));
        }
    }

    Some((
        DpiRow {
            title: label,
            statuses,
            detail,
        },
        level,
        known,
    ))
}

/// Parses the official module's exported report into the structured model
/// used by our own results UI. Borders, colors and exact column widths are
/// ignored. If the module changes its wording/format completely, the parser
/// returns an empty report and the caller falls back to the raw DPI log.
pub fn parse_official_report(text: &str) -> OfficialReport {
    #[derive(Clone, PartialEq)]
    enum Sec {
        None,
        Network,
        Dns,
        Domains,
        Tcp,
        Sni,
        Telegram,
        Summary,
    }

    let mut sec = Sec::None;
    let mut table_mode = "";
    let mut summary_panel = false;
    let mut level = 0i32;
    let mut recognized = false;

    let mut summary_rows: Vec<DpiRow> = Vec::new();
    let mut network_rows: Vec<DpiRow> = Vec::new();
    let mut dns_rows: Vec<DpiRow> = Vec::new();
    let mut domain_rows: Vec<DpiRow> = Vec::new();
    let mut tcp_rows: Vec<DpiRow> = Vec::new();
    let mut sni_rows: Vec<DpiRow> = Vec::new();
    let mut telegram_rows: Vec<DpiRow> = Vec::new();

    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim_end();
        let plain = line.trim();
        if plain.is_empty() {
            continue;
        }

        if plain.starts_with("╭") && plain.contains("Информация о сети и системе") {
            sec = Sec::Network;
            table_mode = "";
            continue;
        }
        if plain.starts_with("╭") && plain.contains("Итог") {
            sec = Sec::Summary;
            summary_panel = true;
            table_mode = "";
            continue;
        }
        if summary_panel {
            if plain.starts_with('╰') {
                summary_panel = false;
                sec = Sec::None;
                continue;
            }
            if let Some(cells) = split_cells(line) {
                for cell in cells {
                    if let Some((row, row_level, known)) = parse_summary_row(&cell) {
                        level = level.max(row_level);
                        if known {
                            recognized = true;
                        }
                        summary_rows.push(row);
                    }
                }
            }
            continue;
        }

        if plain.starts_with("Проверка доступности DNS-серверов") {
            sec = Sec::Dns;
            table_mode = "";
            continue;
        }
        if plain.starts_with("Проверка доступности доменов") {
            sec = Sec::Domains;
            table_mode = "";
            continue;
        }
        if plain.starts_with("Проверка TCP 16-20KB") || plain.starts_with("Проверка TCP 16–20KB") {
            sec = Sec::Tcp;
            table_mode = "";
            continue;
        }
        if plain.starts_with("Поиск белых SNI") {
            sec = Sec::Sni;
            table_mode = "";
            continue;
        }
        if plain.starts_with("Проверка доступности Telegram") {
            sec = Sec::Telegram;
            table_mode = "";
            continue;
        }
        if plain.starts_with("Легенда статусов") || plain.starts_with("Результаты сохранены") {
            if sec == Sec::Sni || sec == Sec::Telegram {
                break;
            }
            continue;
        }

        match sec {
            Sec::Network => {
                if plain.starts_with('╰') {
                    sec = Sec::None;
                    continue;
                }
                if let Some(cells) = split_cells(line) {
                    if let Some(cell) = cells.into_iter().find(|c| !c.is_empty()) {
                        if let Some((label, value)) = split_label_value(&cell) {
                            recognized = true;
                            network_rows.push(DpiRow {
                                title: label.trim().trim_end_matches(':').to_string(),
                                statuses: Vec::new(),
                                detail: normalize_detail(&value),
                            });
                        }
                    }
                } else if plain.contains("недоступна") {
                    recognized = true;
                    network_rows.push(DpiRow {
                        title: normalize_units(plain),
                        statuses: Vec::new(),
                        detail: String::new(),
                    });
                }
            }
            Sec::Dns | Sec::Domains | Sec::Tcp => {
                if let Some(cells) = split_cells(line) {
                    let joined = cells.join(" ");
                    if line.contains('┏') || line.contains('┡') || line.contains('┗') {
                        continue;
                    }
                    let is_header = cells.iter().any(|c| {
                        c == "Провайдер" || c == "Домен" || c == "ID" || c == "ASN"
                    }) && (joined.contains("HTTP") || joined.contains("ASN") || joined.contains("DoH"));
                    if is_header {
                        table_mode = match sec {
                            Sec::Dns => {
                                if joined.contains("DoH мин") || joined.contains("Подмена") {
                                    "dns"
                                } else {
                                    "skip"
                                }
                            }
                            Sec::Domains => {
                                if joined.contains("Домен") && joined.contains("HTTP") {
                                    "domains"
                                } else {
                                    "skip"
                                }
                            }
                            Sec::Tcp => {
                                if joined.contains("ASN") && joined.contains("ID") {
                                    "tcp"
                                } else {
                                    "skip"
                                }
                            }
                            _ => "skip",
                        };
                        continue;
                    }
                    if table_mode == "dns" && cells.len() >= 6 {
                        let provider = cells[0].clone();
                        if provider.is_empty() || provider == "Провайдер" {
                            continue;
                        }
                        let mut statuses = Vec::new();
                        for (idx, name) in [(1usize, "DoH"), (2, "DoT"), (3, "UDP")] {
                            let c = normalize_units(cells[idx].trim());
                            if c.is_empty() || c == "—" || c == "-" {
                                continue;
                            }
                            let kind = status_kind_from_cell(&c);
                            statuses.push(status(format!("{name} {c}"), kind));
                        }
                        let resolver = normalize_detail(&cells[4]);
                        let mut detail = if resolver.is_empty() {
                            String::new()
                        } else {
                            format!("DNS: {resolver}")
                        };
                        let spoof = cells[5].trim();
                        if let Some((a, b)) = parse_ratio(spoof) {
                            if a > 0 {
                                let kind = if a == b { "err" } else { "warn" };
                                statuses.push(status(format!("Подмена {a}/{b}"), kind));
                                if kind == "warn" {
                                    level = level.max(1);
                                }
                            }
                        }
                        if detail.is_empty() {
                            detail = String::new();
                        }
                        recognized = true;
                        dns_rows.push(DpiRow {
                            title: provider,
                            statuses,
                            detail,
                        });
                    } else if table_mode == "domains" && cells.len() >= 5 {
                        let domain = cells[0].clone();
                        if domain.is_empty() || domain == "Домен" {
                            continue;
                        }
                        let mut statuses = Vec::new();
                        let mut row_err = false;
                        let mut row_warn = false;
                        for (idx, name) in
                            [(1usize, "HTTP"), (2, "TLS1.2"), (3, "TLS1.3")]
                        {
                            let c = normalize_units(cells[idx].trim());
                            if c.is_empty() || c == "—" || c == "-" {
                                continue;
                            }
                            let kind = status_kind_from_cell(&c);
                            if kind == "err" {
                                row_err = true;
                            } else if kind == "warn" {
                                row_warn = true;
                            }
                            statuses.push(status(format!("{name} {c}"), kind));
                        }
                        if row_err {
                            level = level.max(2);
                        } else if row_warn {
                            level = level.max(1);
                        }
                        recognized = true;
                        domain_rows.push(DpiRow {
                            title: domain,
                            statuses,
                            detail: normalize_detail(&cells[4]),
                        });
                    } else if table_mode == "tcp" && cells.len() >= 5 {
                        let id = cells[0].clone();
                        if id.is_empty() || id == "ID" {
                            continue;
                        }
                        let title = format!("{id} · {} · {}", cells[1].trim(), cells[2].trim());
                        let st = normalize_units(cells[3].trim());
                        let kind = status_kind_from_cell(&st);
                        if kind == "err" {
                            level = level.max(2);
                        } else if kind == "warn" {
                            level = level.max(1);
                        }
                        recognized = true;
                        tcp_rows.push(DpiRow {
                            title,
                            statuses: if st.is_empty() {
                                Vec::new()
                            } else {
                                vec![status(st, kind)]
                            },
                            detail: normalize_detail(&cells[4]),
                        });
                    }
                    continue;
                }

                // Plain-text lines inside result sections.
                match sec {
                    Sec::Dns => {
                        if plain.starts_with("[!]")
                            || plain.contains("перехватывает DNS")
                            || plain.contains("подменяет ответы")
                            || plain.contains("Рекомендация:")
                        {
                            recognized = true;
                            dns_rows.push(DpiRow {
                                title: normalize_units(plain.trim_start_matches("[!]").trim()),
                                statuses: vec![status("", "warn")],
                                detail: String::new(),
                            });
                        }
                    }
                    Sec::Domains => {
                        if plain.starts_with("[!]")
                            || plain.contains("обнаружен DNS FAIL")
                            || plain.contains("Трафик перехватывается Fake-IP")
                            || plain.contains("DNS вернул")
                            || plain.contains("Рекомендация:")
                        {
                            recognized = true;
                            let kind = if plain.contains("DNS FAIL") || plain.contains("Fake-IP") {
                                "warn"
                            } else {
                                "muted"
                            };
                            domain_rows.push(DpiRow {
                                title: normalize_units(plain.trim_start_matches("[!]").trim()),
                                statuses: Vec::new(),
                                detail: if kind == "warn" { "!" } else { "" }.to_string(),
                            });
                            if kind == "warn" {
                                level = level.max(1);
                            }
                        }
                    }
                    Sec::Tcp => {
                        if plain.contains("Смешанные результаты") {
                            recognized = true;
                            tcp_rows.push(DpiRow {
                                title: normalize_units(plain),
                                statuses: Vec::new(),
                                detail: String::new(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Sec::Sni => {
                if plain.contains('✓') || plain.contains('×') || plain.contains('⚠') {
                    let marker = ['✓', '×', '⚠']
                        .into_iter()
                        .find(|c| plain.contains(*c))
                        .unwrap_or('✓');
                    let pos = plain.find(marker).unwrap_or(0);
                    let title = plain[..pos].trim().to_string();
                    let rest = plain[pos + marker.len_utf8()..].trim().to_string();
                    let (st, kind) = match marker {
                        '✓' => ("Найден", "ok"),
                        '×' => ("Не найден", "err"),
                        _ => ("Ограничение", "warn"),
                    };
                    if kind == "err" {
                        level = level.max(2);
                    } else if kind == "warn" {
                        level = level.max(1);
                    }
                    recognized = true;
                    sni_rows.push(DpiRow {
                        title: if title.is_empty() {
                            normalize_units(plain)
                        } else {
                            title
                        },
                        statuses: vec![status(st, kind)],
                        detail: normalize_units(&rest),
                    });
                } else if plain.contains("Найдено белых SNI")
                    || plain.contains("Белые SNI не найдены")
                    || plain.contains("Ни одна AS не заблокирована")
                {
                    recognized = true;
                    let kind = if plain.contains("Найдено") || plain.contains("Ни одна AS") {
                        "ok"
                    } else {
                        "warn"
                    };
                    if kind == "warn" {
                        level = level.max(1);
                    }
                    sni_rows.push(DpiRow {
                        title: normalize_units(plain),
                        statuses: Vec::new(),
                        detail: String::new(),
                    });
                }
            }
            Sec::Telegram => {
                let t = plain.trim_start();
                if t.starts_with("Скачивание") && t.contains(':') {
                    if let Some((_, value)) = t.split_once(':') {
                        let value = normalize_units(value.trim());
                        let (st_text, kind) = parse_tg_status(&value);
                        if kind == "err" {
                            level = level.max(2);
                        } else if kind == "warn" {
                            level = level.max(1);
                        }
                        recognized = true;
                        telegram_rows.push(DpiRow {
                            title: "TG Скачивание".to_string(),
                            statuses: if st_text.is_empty() {
                                Vec::new()
                            } else {
                                vec![status(st_text, kind)]
                            },
                            detail: strip_tg_status(&value),
                        });
                    }
                } else if t.starts_with("Загрузка") && t.contains(':') {
                    if let Some((_, value)) = t.split_once(':') {
                        let value = normalize_units(value.trim());
                        let (st_text, kind) = parse_tg_status(&value);
                        if kind == "err" {
                            level = level.max(2);
                        } else if kind == "warn" {
                            level = level.max(1);
                        }
                        recognized = true;
                        telegram_rows.push(DpiRow {
                            title: "TG Загрузка".to_string(),
                            statuses: if st_text.is_empty() {
                                Vec::new()
                            } else {
                                vec![status(st_text, kind)]
                            },
                            detail: strip_tg_status(&value),
                        });
                    }
                } else if t.starts_with("Датацентры") && t.contains(':') {
                    if let Some((_, value)) = t.split_once(':') {
                        let value = normalize_units(value.trim());
                        let (a, b) = first_ratio(&value).unwrap_or((0, 0));
                        let kind = if b > 0 && a == b {
                            "ok"
                        } else if a == 0 {
                            "err"
                        } else {
                            "warn"
                        };
                        let text = if kind == "ok" {
                            format!("ОК {a}/{b}")
                        } else if a == 0 {
                            format!("НЕДОСТУПНЫ {a}/{b}")
                        } else {
                            format!("{a}/{b}")
                        };
                        if kind == "warn" {
                            level = level.max(1);
                        }
                        recognized = true;
                        telegram_rows.push(DpiRow {
                            title: "TG Датацентры".to_string(),
                            statuses: vec![status(text, kind)],
                            detail: strip_status_tokens(&value),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    if !recognized {
        return OfficialReport::default();
    }
    if summary_rows.is_empty() {
        // No recognized summary table (for example an older/newer report):
        // derive the overall verdict from the parsed table rows.
        for rows in [
            &dns_rows,
            &domain_rows,
            &tcp_rows,
            &sni_rows,
            &telegram_rows,
        ] {
            for row in rows {
                for st in &row.statuses {
                    if st.kind == "err" {
                        level = level.max(2);
                    } else if st.kind == "warn" {
                        level = level.max(1);
                    }
                }
            }
        }
    }

    let mut sections: Vec<DpiSection> = Vec::new();
    if !summary_rows.is_empty() {
        sections.push(DpiSection {
            key: "summary".into(),
            title: "Итог".into(),
            rows: summary_rows,
        });
    }
    if !network_rows.is_empty() {
        sections.push(DpiSection {
            key: "network".into(),
            title: "Информация о сети и системе".into(),
            rows: network_rows,
        });
    }
    if !dns_rows.is_empty() {
        sections.push(DpiSection {
            key: "dns".into(),
            title: "DNS".into(),
            rows: dns_rows,
        });
    }
    if !domain_rows.is_empty() {
        sections.push(DpiSection {
            key: "domains".into(),
            title: "Домены".into(),
            rows: domain_rows,
        });
    }
    if !tcp_rows.is_empty() {
        sections.push(DpiSection {
            key: "tcp".into(),
            title: "TCP 16-20KB".into(),
            rows: tcp_rows,
        });
    }
    if !sni_rows.is_empty() {
        sections.push(DpiSection {
            key: "sni".into(),
            title: "Whitelist SNI".into(),
            rows: sni_rows,
        });
    }
    if !telegram_rows.is_empty() {
        sections.push(DpiSection {
            key: "telegram".into(),
            title: "Telegram".into(),
            rows: telegram_rows,
        });
    }

    let verdict = if sections.is_empty() {
        String::new()
    } else {
        match level {
            0 => "ok",
            1 => "partial",
            _ => "blocked",
        }
        .to_string()
    };

    OfficialReport { verdict, sections }
}

// ===================== native verdict =====================

pub fn native_verdict(rep: &NativeReport) -> String {
    if rep.cancelled {
        return "cancelled".into();
    }
    let mut level = 0i32;
    let mut any = false;
    if let Some(dns) = &rep.dns {
        any = true;
        if dns.udp_ok < dns.udp_total || dns.doh_ok < dns.doh_total || dns.dot_ok < dns.dot_total {
            level = level.max(1);
        }
        if !dns.hijack.is_empty()
            || (dns.udp_total > 0 && dns.udp_ok == 0)
            || (dns.doh_total > 0 && dns.doh_ok == 0)
            || (dns.dot_total > 0 && dns.dot_ok == 0)
        {
            level = 2;
        }
    }
    if let Some(dom) = &rep.domains {
        any = true;
        if dom.blocked > 0 {
            level = 2;
        } else if dom.http_ok < dom.total
            || dom.tls12_ok < dom.total
            || dom.tls13_ok < dom.total
        {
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
        if !sni.groups.is_empty() {
            any = true;
        }
    }
    if let Some(net) = &rep.net {
        if net.ipv4.is_some() || net.ipv6.is_some() {
            any = true;
        }
    }
    if !any {
        return "unknown".into();
    }
    match level {
        0 => "ok",
        1 => "partial",
        _ => "blocked",
    }
    .to_string()
}

/// Same clarification as the native Telegram block: 0/5 DC ping is not proof
/// that media traffic is blocked when the summary reports OK.
pub fn official_telegram_dc_zero(rep: &OfficialReport) -> bool {
    let Some(tg) = rep.sections.iter().find(|s| s.key == "telegram") else {
        return false;
    };
    tg.rows.iter().any(|r| {
        r.title == "TG Датацентры"
            && r.statuses
                .iter()
                .any(|s| s.text.contains("0/") && s.text.contains("НЕДОСТУП"))
    })
}

// ===================== JSON helpers =====================

fn jstr(s: &str) -> Json {
    Json::Str(s.to_string())
}

fn jopt(s: &Option<String>) -> Json {
    match s {
        Some(v) => Json::Str(v.clone()),
        None => Json::Null,
    }
}

fn jnum<T: ToString>(v: T) -> Json {
    Json::Num(v.to_string())
}

fn jfnum(v: f64) -> Json {
    if v.is_finite() {
        Json::Num(v.to_string())
    } else {
        Json::Num("0".to_string())
    }
}

fn jobj(items: Vec<(&str, Json)>) -> Json {
    Json::Obj(
        items
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn jarr_str(v: &[String]) -> Json {
    Json::Arr(v.iter().map(|s| Json::Str(s.clone())).collect())
}

fn jget<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    match v {
        Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

fn jstr_or(v: &Json, key: &str, def: &str) -> String {
    match jget(v, key) {
        Some(Json::Str(s)) => s.clone(),
        _ => def.to_string(),
    }
}

fn jopt_str(v: &Json, key: &str) -> Option<String> {
    match jget(v, key) {
        Some(Json::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn jbool_or(v: &Json, key: &str, def: bool) -> bool {
    match jget(v, key) {
        Some(Json::Bool(b)) => *b,
        _ => def,
    }
}

fn jf64(v: &Json, key: &str, def: f64) -> f64 {
    match jget(v, key) {
        Some(Json::Num(n)) => n.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or(def),
        _ => def,
    }
}

fn jnum_str(v: &Json, key: &str, def: &str) -> String {
    match jget(v, key) {
        Some(Json::Num(n)) => n.clone(),
        _ => def.to_string(),
    }
}

fn ju64(v: &Json, key: &str, def: u64) -> u64 {
    jnum_str(v, key, &def.to_string())
        .parse::<u64>()
        .unwrap_or(def)
}

fn jusize(v: &Json, key: &str, def: usize) -> usize {
    ju64(v, key, def as u64) as usize
}

fn jarr<'a>(v: &'a Json, key: &str) -> &'a [Json] {
    match jget(v, key) {
        Some(Json::Arr(items)) => items.as_slice(),
        _ => &[],
    }
}

fn jarr_strs(v: &Json, key: &str) -> Vec<String> {
    jarr(v, key)
        .iter()
        .filter_map(|x| match x {
            Json::Str(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

// ===================== JSON: native report =====================

fn net_to_json(n: &NetInfo) -> Json {
    jobj(vec![
        ("ipv4", jopt(&n.ipv4)),
        ("ipv6", jopt(&n.ipv6)),
        ("dns", jarr_str(&n.dns)),
        ("bypass", jarr_str(&n.bypass)),
    ])
}

fn net_from_json(v: &Json) -> NetInfo {
    NetInfo {
        ipv4: jopt_str(v, "ipv4"),
        ipv6: jopt_str(v, "ipv6"),
        dns: jarr_strs(v, "dns"),
        bypass: jarr_strs(v, "bypass"),
    }
}

fn dns_row_to_json(r: &DnsRow) -> Json {
    jobj(vec![
        ("kind", jstr(&r.kind)),
        ("name", jstr(&r.name)),
        ("target", jstr(&r.target)),
        ("ok", Json::Bool(r.ok)),
        ("detail", jstr(&r.detail)),
    ])
}

fn dns_row_from_json(v: &Json) -> DnsRow {
    DnsRow {
        kind: jstr_or(v, "kind", ""),
        name: jstr_or(v, "name", ""),
        target: jstr_or(v, "target", ""),
        ok: jbool_or(v, "ok", false),
        detail: jstr_or(v, "detail", ""),
    }
}

fn dns_to_json(d: &DnsSummary) -> Json {
    jobj(vec![
        ("udp_ok", jnum(d.udp_ok)),
        ("udp_total", jnum(d.udp_total)),
        ("doh_ok", jnum(d.doh_ok)),
        ("doh_total", jnum(d.doh_total)),
        ("dot_ok", jnum(d.dot_ok)),
        ("dot_total", jnum(d.dot_total)),
        ("hijack", jarr_str(&d.hijack)),
        (
            "rows",
            Json::Arr(d.rows.iter().map(dns_row_to_json).collect()),
        ),
    ])
}

fn dns_from_json(v: &Json) -> DnsSummary {
    DnsSummary {
        udp_ok: jusize(v, "udp_ok", 0),
        udp_total: jusize(v, "udp_total", 0),
        doh_ok: jusize(v, "doh_ok", 0),
        doh_total: jusize(v, "doh_total", 0),
        dot_ok: jusize(v, "dot_ok", 0),
        dot_total: jusize(v, "dot_total", 0),
        hijack: jarr_strs(v, "hijack"),
        rows: jarr(v, "rows").iter().map(dns_row_from_json).collect(),
    }
}

fn domain_row_to_json(r: &DomainRow) -> Json {
    jobj(vec![
        ("domain", jstr(&r.domain)),
        ("ip", jstr(&r.ip)),
        ("http", jstr(&r.http)),
        ("tls12", jstr(&r.tls12)),
        ("tls13", jstr(&r.tls13)),
    ])
}

fn domain_row_from_json(v: &Json) -> DomainRow {
    DomainRow {
        domain: jstr_or(v, "domain", ""),
        ip: jstr_or(v, "ip", ""),
        http: jstr_or(v, "http", ""),
        tls12: jstr_or(v, "tls12", ""),
        tls13: jstr_or(v, "tls13", ""),
    }
}

fn domains_to_json(d: &DomainsSummary) -> Json {
    jobj(vec![
        ("total", jnum(d.total)),
        ("http_ok", jnum(d.http_ok)),
        ("tls12_ok", jnum(d.tls12_ok)),
        ("tls13_ok", jnum(d.tls13_ok)),
        ("blocked", jnum(d.blocked)),
        (
            "rows",
            Json::Arr(d.rows.iter().map(domain_row_to_json).collect()),
        ),
    ])
}

fn domains_from_json(v: &Json) -> DomainsSummary {
    DomainsSummary {
        total: jusize(v, "total", 0),
        http_ok: jusize(v, "http_ok", 0),
        tls12_ok: jusize(v, "tls12_ok", 0),
        tls13_ok: jusize(v, "tls13_ok", 0),
        blocked: jusize(v, "blocked", 0),
        rows: jarr(v, "rows").iter().map(domain_row_from_json).collect(),
    }
}

fn tcp_row_to_json(r: &Tcp16Row) -> Json {
    jobj(vec![
        ("id", jstr(&r.id)),
        ("asn", jstr(&r.asn)),
        ("provider", jstr(&r.provider)),
        ("ip", jstr(&r.ip)),
        ("port", jnum(r.port)),
        ("status", jstr(&r.status)),
        ("detail", jstr(&r.detail)),
    ])
}

fn tcp_row_from_json(v: &Json) -> Tcp16Row {
    Tcp16Row {
        id: jstr_or(v, "id", ""),
        asn: jstr_or(v, "asn", ""),
        provider: jstr_or(v, "provider", ""),
        ip: jstr_or(v, "ip", ""),
        port: ju64(v, "port", 443) as u16,
        status: jstr_or(v, "status", ""),
        detail: jstr_or(v, "detail", ""),
    }
}

fn tcp_to_json(t: &Tcp16Summary) -> Json {
    jobj(vec![
        ("total", jnum(t.total)),
        ("ok", jnum(t.ok)),
        ("blocked", jnum(t.blocked)),
        ("mixed", jnum(t.mixed)),
        ("elapsed_ms", jnum(t.elapsed_ms)),
        (
            "rows",
            Json::Arr(t.rows.iter().map(tcp_row_to_json).collect()),
        ),
    ])
}

fn tcp_from_json(v: &Json) -> Tcp16Summary {
    Tcp16Summary {
        total: jusize(v, "total", 0),
        ok: jusize(v, "ok", 0),
        blocked: jusize(v, "blocked", 0),
        mixed: jusize(v, "mixed", 0),
        elapsed_ms: ju64(v, "elapsed_ms", 0),
        rows: jarr(v, "rows").iter().map(tcp_row_from_json).collect(),
    }
}

fn sni_group_to_json(g: &SniGroup) -> Json {
    jobj(vec![
        ("asn", jstr(&g.asn)),
        ("ip", jstr(&g.ip)),
        ("found", jarr_str(&g.found)),
    ])
}

fn sni_group_from_json(v: &Json) -> SniGroup {
    SniGroup {
        asn: jstr_or(v, "asn", ""),
        ip: jstr_or(v, "ip", ""),
        found: jarr_strs(v, "found"),
    }
}

fn sni_to_json(s: &SniSummary) -> Json {
    jobj(vec![
        (
            "groups",
            Json::Arr(s.groups.iter().map(sni_group_to_json).collect()),
        ),
        ("checked", jnum(s.checked)),
    ])
}

fn sni_from_json(v: &Json) -> SniSummary {
    SniSummary {
        groups: jarr(v, "groups").iter().map(sni_group_from_json).collect(),
        checked: jusize(v, "checked", 0),
    }
}

fn tg_speed_to_json(s: &TgSpeed) -> Json {
    jobj(vec![
        ("status", jstr(&s.status)),
        ("avg_bps", jfnum(s.avg_bps)),
        ("bytes", jnum(s.bytes)),
        ("duration_s", jfnum(s.duration_s)),
        (
            "drop_at_sec",
            match s.drop_at_sec {
                Some(v) => jnum(v),
                None => Json::Null,
            },
        ),
    ])
}

fn tg_speed_from_json(v: &Json) -> TgSpeed {
    TgSpeed {
        status: jstr_or(v, "status", ""),
        avg_bps: jf64(v, "avg_bps", 0.0),
        bytes: ju64(v, "bytes", 0),
        duration_s: jf64(v, "duration_s", 0.0),
        drop_at_sec: match jget(v, "drop_at_sec") {
            Some(Json::Num(n)) => n.parse::<u64>().ok(),
            _ => None,
        },
    }
}

fn dc_row_to_json(r: &DcRow) -> Json {
    jobj(vec![
        ("name", jstr(&r.name)),
        ("ip", jstr(&r.ip)),
        ("reachable", Json::Bool(r.reachable)),
        (
            "ms",
            match r.ms {
                Some(v) => jnum(v),
                None => Json::Null,
            },
        ),
    ])
}

fn dc_row_from_json(v: &Json) -> DcRow {
    DcRow {
        name: jstr_or(v, "name", ""),
        ip: jstr_or(v, "ip", ""),
        reachable: jbool_or(v, "reachable", false),
        ms: match jget(v, "ms") {
            Some(Json::Num(n)) => n.parse::<u128>().ok(),
            _ => None,
        },
    }
}

fn tg_to_json(t: &TelegramSummary) -> Json {
    jobj(vec![
        ("dc_ok", jnum(t.dc_ok)),
        ("dc_total", jnum(t.dc_total)),
        (
            "dc_rows",
            Json::Arr(t.dc_rows.iter().map(dc_row_to_json).collect()),
        ),
        ("download", tg_speed_to_json(&t.download)),
        ("upload", tg_speed_to_json(&t.upload)),
        ("verdict", jstr(&t.verdict)),
    ])
}

fn tg_from_json(v: &Json) -> TelegramSummary {
    TelegramSummary {
        dc_ok: jusize(v, "dc_ok", 0),
        dc_total: jusize(v, "dc_total", 0),
        dc_rows: jarr(v, "dc_rows").iter().map(dc_row_from_json).collect(),
        download: match jget(v, "download") {
            Some(x) => tg_speed_from_json(x),
            None => TgSpeed::default(),
        },
        upload: match jget(v, "upload") {
            Some(x) => tg_speed_from_json(x),
            None => TgSpeed::default(),
        },
        verdict: jstr_or(v, "verdict", ""),
    }
}

fn native_to_json(r: &NativeReport) -> Json {
    jobj(vec![
        (
            "net",
            match &r.net {
                Some(v) => net_to_json(v),
                None => Json::Null,
            },
        ),
        (
            "dns",
            match &r.dns {
                Some(v) => dns_to_json(v),
                None => Json::Null,
            },
        ),
        (
            "domains",
            match &r.domains {
                Some(v) => domains_to_json(v),
                None => Json::Null,
            },
        ),
        (
            "tcp16",
            match &r.tcp16 {
                Some(v) => tcp_to_json(v),
                None => Json::Null,
            },
        ),
        (
            "sni",
            match &r.sni {
                Some(v) => sni_to_json(v),
                None => Json::Null,
            },
        ),
        (
            "telegram",
            match &r.telegram {
                Some(v) => tg_to_json(v),
                None => Json::Null,
            },
        ),
        ("cancelled", Json::Bool(r.cancelled)),
    ])
}

fn native_from_json(v: &Json) -> NativeReport {
    NativeReport {
        net: match jget(v, "net") {
            Some(x @ Json::Obj(_)) => Some(net_from_json(x)),
            _ => None,
        },
        dns: match jget(v, "dns") {
            Some(x @ Json::Obj(_)) => Some(dns_from_json(x)),
            _ => None,
        },
        domains: match jget(v, "domains") {
            Some(x @ Json::Obj(_)) => Some(domains_from_json(x)),
            _ => None,
        },
        tcp16: match jget(v, "tcp16") {
            Some(x @ Json::Obj(_)) => Some(tcp_from_json(x)),
            _ => None,
        },
        sni: match jget(v, "sni") {
            Some(x @ Json::Obj(_)) => Some(sni_from_json(x)),
            _ => None,
        },
        telegram: match jget(v, "telegram") {
            Some(x @ Json::Obj(_)) => Some(tg_from_json(x)),
            _ => None,
        },
        cancelled: jbool_or(v, "cancelled", false),
    }
}

// ===================== JSON: official report =====================

fn status_to_json(s: &DpiStatus) -> Json {
    jobj(vec![("text", jstr(&s.text)), ("kind", jstr(&s.kind))])
}

fn status_from_json(v: &Json) -> DpiStatus {
    DpiStatus {
        text: jstr_or(v, "text", ""),
        kind: jstr_or(v, "kind", "muted"),
    }
}

fn row_to_json(r: &DpiRow) -> Json {
    jobj(vec![
        ("title", jstr(&r.title)),
        (
            "statuses",
            Json::Arr(r.statuses.iter().map(status_to_json).collect()),
        ),
        ("detail", jstr(&r.detail)),
    ])
}

fn row_from_json(v: &Json) -> DpiRow {
    DpiRow {
        title: jstr_or(v, "title", ""),
        statuses: jarr(v, "statuses").iter().map(status_from_json).collect(),
        detail: jstr_or(v, "detail", ""),
    }
}

fn section_to_json(s: &DpiSection) -> Json {
    jobj(vec![
        ("key", jstr(&s.key)),
        ("title", jstr(&s.title)),
        ("rows", Json::Arr(s.rows.iter().map(row_to_json).collect())),
    ])
}

fn section_from_json(v: &Json) -> DpiSection {
    DpiSection {
        key: jstr_or(v, "key", "other"),
        title: jstr_or(v, "title", ""),
        rows: jarr(v, "rows").iter().map(row_from_json).collect(),
    }
}

fn official_to_json(r: &OfficialReport) -> Json {
    jobj(vec![
        ("verdict", jstr(&r.verdict)),
        (
            "sections",
            Json::Arr(r.sections.iter().map(section_to_json).collect()),
        ),
    ])
}

fn official_from_json(v: &Json) -> OfficialReport {
    OfficialReport {
        verdict: jstr_or(v, "verdict", ""),
        sections: jarr(v, "sections").iter().map(section_from_json).collect(),
    }
}

// ===================== history storage =====================

impl HistoryEntry {
    fn to_json(&self) -> Json {
        jobj(vec![
            ("schema", jstr("1")),
            ("started", jstr(&self.started)),
            ("duration_s", jfnum(self.duration_s as f64)),
            ("engine", jstr(&self.engine)),
            ("tests", jstr(&self.tests)),
            ("verdict", jstr(&self.verdict)),
            ("report_path", jopt(&self.report_path)),
            (
                "exit_code",
                match self.exit_code {
                    Some(c) => Json::Num(c.to_string()),
                    None => Json::Null,
                },
            ),
            (
                "native",
                match &self.native {
                    Some(n) => native_to_json(n),
                    None => Json::Null,
                },
            ),
            (
                "official",
                match &self.official {
                    Some(o) => official_to_json(o),
                    None => Json::Null,
                },
            ),
        ])
    }

    fn from_json(id: &str, v: &Json) -> Option<HistoryEntry> {
        let engine = jstr_or(v, "engine", "");
        if engine != "native" && engine != "official" {
            return None;
        }
        let native = match jget(v, "native") {
            Some(x @ Json::Obj(_)) => Some(native_from_json(x)),
            _ => None,
        };
        let official = match jget(v, "official") {
            Some(x @ Json::Obj(_)) => Some(official_from_json(x)),
            _ => None,
        };
        if native.is_none() && official.is_none() && jopt_str(v, "verdict").is_none() {
            return None;
        }
        Some(HistoryEntry {
            id: id.to_string(),
            started: jstr_or(v, "started", ""),
            duration_s: jf64(v, "duration_s", 0.0) as f32,
            engine,
            tests: jstr_or(v, "tests", ""),
            verdict: jstr_or(v, "verdict", "unknown"),
            report_path: jopt_str(v, "report_path"),
            exit_code: match jget(v, "exit_code") {
                Some(Json::Num(n)) => n.parse::<i32>().ok(),
                _ => None,
            },
            native,
            official,
        })
    }
}

pub fn save_entry(entry: &HistoryEntry) -> bool {
    let dir = crate::dpi::history_dir();
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let text = crate::tgproxy::json_to_string(&entry.to_json());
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
    entries.sort_by(|a, b| {
        b.started
            .cmp(&a.started)
            .then_with(|| b.id.cmp(&a.id))
    });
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
                &rest[0..4],
                &rest[5..7],
                &rest[8..10],
                &rest[11..13],
                &rest[14..16],
                &rest[17..19]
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
                started = jstr_or(&v, "started", "");
            }
        }
        let epoch = history_file_epoch(id, &started, &path);
        let name = name.to_string();
        files.push((path, epoch, name));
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

// ===================== import existing text reports =====================

fn report_stamp_from_name(name: &str) -> Option<String> {
    let stem = name.trim_end_matches(".txt");
    let rest = stem
        .strip_prefix("native-report-")
        .or_else(|| stem.strip_prefix("report-"))?;
    if rest.len() < 19 {
        return None;
    }
    Some(format!(
        "{}-{}-{} {}:{}:{}",
        &rest[0..4],
        &rest[5..7],
        &rest[8..10],
        &rest[11..13],
        &rest[14..16],
        &rest[17..19]
    ))
}

fn parse_native_speed(line: &str, prefix: &str) -> TgSpeed {
    let rest = line.strip_prefix(prefix).unwrap_or("").trim();
    let parts: Vec<&str> = rest.split('·').map(|s| s.trim()).collect();
    let status = parts.first().copied().unwrap_or("").to_string();
    let avg_bps = parts
        .get(1)
        .and_then(|s| s.trim_end_matches("B/s").trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    let bytes = parts
        .get(2)
        .and_then(|s| s.trim_end_matches("bytes").trim().parse::<u64>().ok())
        .unwrap_or(0);
    let duration_s = parts
        .get(3)
        .and_then(|s| s.trim_end_matches('s').trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    TgSpeed {
        status,
        avg_bps,
        bytes,
        duration_s,
        drop_at_sec: None,
    }
}

/// Parses our own saved native text report back into the structured report so
/// reports created before the history feature appear in the history list too.
fn parse_native_report_text(text: &str) -> (NativeReport, String, String, f32) {
    let mut rep = NativeReport::default();
    let mut started = String::new();
    let mut tests = String::new();
    let mut duration = 0.0f32;
    let mut section = String::new();

    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(v) = line
            .strip_prefix("Запуск:")
            .or_else(|| line.strip_prefix("Started:"))
        {
            started = v.trim().to_string();
            continue;
        }
        if let Some(v) = line
            .strip_prefix("Проверки:")
            .or_else(|| line.strip_prefix("Checks:"))
        {
            tests = v.trim().to_string();
            continue;
        }
        if let Some(v) = line
            .strip_prefix("Длительность:")
            .or_else(|| line.strip_prefix("Duration:"))
        {
            duration = v
                .split_whitespace()
                .next()
                .and_then(|x| x.replace(',', ".").parse::<f32>().ok())
                .unwrap_or(0.0);
            continue;
        }
        if line.starts_with("== ") && line.ends_with(" ==") {
            section = line.trim_matches('=').trim().to_string();
            continue;
        }
        match section.as_str() {
            "Сеть и система" | "Network and system" => {
                if let Some((k, v)) = line.split_once(':') {
                    let value = v.trim();
                    let net = rep.net.get_or_insert_with(NetInfo::default);
                    match k.trim() {
                        "IPv4" => {
                            net.ipv4 = if value.is_empty() || value == "-" {
                                None
                            } else {
                                Some(value.to_string())
                            }
                        }
                        "IPv6" => {
                            net.ipv6 = if value.is_empty() || value == "-" {
                                None
                            } else {
                                Some(value.to_string())
                            }
                        }
                        "DNS" => {
                            net.dns = value
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect()
                        }
                        "Bypass/VPN" => {
                            net.bypass = value
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect()
                        }
                        _ => {}
                    }
                }
            }
            "DNS" => {
                if line.starts_with("UDP ") && line.contains("DoH ") {
                    let toks: Vec<&str> = line.split_whitespace().collect();
                    let mut i = 0usize;
                    while i + 1 < toks.len() {
                        if let Some((a, b)) = parse_ratio(toks[i + 1]) {
                            let dns = rep.dns.get_or_insert_with(DnsSummary::default);
                            match toks[i] {
                                "UDP" => {
                                    dns.udp_ok = a as usize;
                                    dns.udp_total = b as usize;
                                }
                                "DoH" => {
                                    dns.doh_ok = a as usize;
                                    dns.doh_total = b as usize;
                                }
                                "DoT" => {
                                    dns.dot_ok = a as usize;
                                    dns.dot_total = b as usize;
                                }
                                _ => {}
                            }
                        }
                        i += 1;
                    }
                } else if let Some(h) = line.strip_prefix("HIJACK:") {
                    let dns = rep.dns.get_or_insert_with(DnsSummary::default);
                    dns.hijack.push(h.trim().to_string());
                } else if let Some(pos) = line.find(" [OK]").or_else(|| line.find(" [FAIL]")) {
                    let ok = line[pos..].starts_with(" [OK]");
                    let marker_len = if ok { 5 } else { 7 };
                    let before = &line[..pos];
                    let parts: Vec<&str> = before.split_whitespace().collect();
                    if parts.len() >= 3 {
                        let kind = parts[0].to_string();
                        let target = parts[parts.len() - 1].to_string();
                        let name = parts[1..parts.len() - 1].join(" ");
                        let detail = line[pos + marker_len..].trim().to_string();
                        let dns = rep.dns.get_or_insert_with(DnsSummary::default);
                        dns.rows.push(DnsRow {
                            kind,
                            name,
                            target,
                            ok,
                            detail,
                        });
                    }
                }
            }
            "Domains" => {
                if line.starts_with("Total:") {
                    let toks: Vec<&str> = line.split_whitespace().collect();
                    let mut i = 0usize;
                    while i < toks.len() {
                        let dom = rep.domains.get_or_insert_with(DomainsSummary::default);
                        match toks[i] {
                            "Total:" => {
                                if let Some(v) = toks.get(i + 1).and_then(|x| x.parse::<usize>().ok())
                                {
                                    dom.total = v;
                                }
                            }
                            "HTTP" => {
                                if let Some((a, _)) = toks.get(i + 1).and_then(|x| parse_ratio(x)) {
                                    dom.http_ok = a as usize;
                                }
                            }
                            "TLS1.2" => {
                                if let Some((a, _)) = toks.get(i + 1).and_then(|x| parse_ratio(x)) {
                                    dom.tls12_ok = a as usize;
                                }
                            }
                            "TLS1.3" => {
                                if let Some((a, _)) = toks.get(i + 1).and_then(|x| parse_ratio(x)) {
                                    dom.tls13_ok = a as usize;
                                }
                            }
                            "blocked" => {
                                if let Some(v) = toks.get(i + 1).and_then(|x| x.parse::<usize>().ok())
                                {
                                    dom.blocked = v;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                } else {
                    let toks: Vec<&str> = line.split_whitespace().collect();
                    if toks.len() >= 5 {
                        let domain = toks[0].to_string();
                        let ip = toks[1].trim_matches(|c| c == '[' || c == ']').to_string();
                        let mut http = String::new();
                        let mut tls12 = String::new();
                        let mut tls13 = String::new();
                        for tok in &toks[2..] {
                            if let Some(v) = tok.strip_prefix("HTTP=") {
                                http = v.to_string();
                            } else if let Some(v) = tok.strip_prefix("TLS1.2=") {
                                tls12 = v.to_string();
                            } else if let Some(v) = tok.strip_prefix("TLS1.3=") {
                                tls13 = v.to_string();
                            }
                        }
                        let dom = rep.domains.get_or_insert_with(DomainsSummary::default);
                        dom.rows.push(DomainRow {
                            domain,
                            ip,
                            http,
                            tls12,
                            tls13,
                        });
                    }
                }
            }
            "TCP 16-20KB" => {
                if line.starts_with("OK ") && line.contains("drops") {
                    let toks: Vec<&str> = line.split_whitespace().collect();
                    let mut i = 0usize;
                    while i < toks.len() {
                        let tcp = rep.tcp16.get_or_insert_with(Tcp16Summary::default);
                        match toks[i] {
                            "OK" => {
                                if let Some((a, b)) = toks.get(i + 1).and_then(|x| parse_ratio(x)) {
                                    tcp.ok = a as usize;
                                    tcp.total = b as usize;
                                }
                            }
                            "drops" => {
                                if let Some(v) = toks.get(i + 1).and_then(|x| x.parse::<usize>().ok())
                                {
                                    tcp.blocked = v;
                                }
                            }
                            _ => {
                                if toks.get(i + 1) == Some(&"s") {
                                    if let Ok(secs) = toks[i].replace(',', ".").parse::<f64>() {
                                        rep.tcp16
                                            .get_or_insert_with(Tcp16Summary::default)
                                            .elapsed_ms = (secs * 1000.0).round() as u64;
                                    }
                                }
                            }
                        }
                        i += 1;
                    }
                } else if let Some(pos) = line.find('[') {
                    if let Some(rel_end) = line[pos + 1..].find(']') {
                        let end = pos + 1 + rel_end;
                        let status = line[pos + 1..end].to_string();
                        let detail = line[end + 1..].trim().to_string();
                        let before = line[..pos].trim();
                        let toks: Vec<&str> = before.split_whitespace().collect();
                        if toks.len() >= 4 {
                            let id = toks[0].to_string();
                            let asn = toks[1].to_string();
                            let ip_port = toks[toks.len() - 1];
                            let (ip, port) = ip_port
                                .rsplit_once(':')
                                .map(|(a, b)| (a.to_string(), b.parse::<u16>().unwrap_or(443)))
                                .unwrap_or_else(|| (ip_port.to_string(), 443));
                            let provider = toks[2..toks.len() - 1].join(" ");
                            let tcp = rep.tcp16.get_or_insert_with(Tcp16Summary::default);
                            tcp.rows.push(Tcp16Row {
                                id,
                                asn,
                                provider,
                                ip,
                                port,
                                status,
                                detail,
                            });
                        }
                    }
                }
            }
            "Whitelist SNI" => {
                if let Some(p1) = line.find(" (") {
                    if let Some(rel) = line[p1 + 2..].find("): ") {
                        let p2 = p1 + 2 + rel;
                        let asn = line[..p1].trim().to_string();
                        let ip = line[p1 + 2..p2].trim().to_string();
                        let found = line[p2 + 3..]
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        let sni = rep.sni.get_or_insert_with(SniSummary::default);
                        sni.groups.push(SniGroup { asn, ip, found });
                    }
                }
            }
            "Telegram" => {
                if let Some(v) = line.strip_prefix("Verdict:") {
                    let tg = rep.telegram.get_or_insert_with(TelegramSummary::default);
                    tg.verdict = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("DC:") {
                    if let Some((a, b)) = parse_ratio(v.trim()) {
                        let tg = rep.telegram.get_or_insert_with(TelegramSummary::default);
                        tg.dc_ok = a as usize;
                        tg.dc_total = b as usize;
                    }
                } else if line.starts_with("Download:") {
                    let speed = parse_native_speed(line, "Download:");
                    let tg = rep.telegram.get_or_insert_with(TelegramSummary::default);
                    tg.download = speed;
                } else if line.starts_with("Upload:") {
                    let speed = parse_native_speed(line, "Upload:");
                    let tg = rep.telegram.get_or_insert_with(TelegramSummary::default);
                    tg.upload = speed;
                }
            }
            _ => {}
        }
    }
    (rep, started, tests, duration)
}

/// Imports text reports that are not yet in the structured history. Used once
/// after upgrading from builds that only saved `reports\*.txt`, so the last
/// results remain viewable without running a new check.
pub fn import_existing_reports(max_total: Option<usize>) -> usize {
    let history = load_history();
    if let Some(max) = max_total {
        if history.len() >= max {
            return 0;
        }
    }
    let mut seen: HashSet<String> = history
        .iter()
        .filter_map(|e| e.report_path.as_ref())
        .map(|p| p.to_lowercase())
        .collect();
    let mut remaining = max_total
        .map(|m| m.saturating_sub(history.len()))
        .unwrap_or(usize::MAX);
    if remaining == 0 {
        return 0;
    }
    let mut files = crate::dpi::report_files();
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
    let mut imported = 0usize;
    for (path, _epoch, name) in files {
        if remaining == 0 {
            break;
        }
        let path_str = path.to_string_lossy().to_string();
        let norm = path_str.to_lowercase();
        if seen.contains(&norm) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let stamp = report_stamp_from_name(&name);
        let started_fallback = stamp.clone().unwrap_or_default();
        let id_stamp = stamp
            .as_deref()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect::<String>()
            })
            .unwrap_or_else(|| name.trim_end_matches(".txt").to_string());
        let engine = if name.starts_with("native-report-") {
            "native"
        } else {
            "official"
        };
        let mut final_id = format!("run-{id_stamp}--import-{engine}");
        let mut suffix = 1usize;
        while crate::dpi::history_dir()
            .join(format!("{final_id}.json"))
            .exists()
        {
            suffix += 1;
            final_id = format!("run-{id_stamp}--import-{engine}-{suffix}");
        }
        let entry = if engine == "native" {
            let (rep, started_hdr, tests_hdr, dur) = parse_native_report_text(&text);
            if rep.net.is_none()
                && rep.dns.is_none()
                && rep.domains.is_none()
                && rep.tcp16.is_none()
                && rep.sni.is_none()
                && rep.telegram.is_none()
            {
                continue;
            }
            let started = if started_hdr.is_empty() {
                started_fallback
            } else {
                started_hdr
            };
            let tests = if tests_hdr.is_empty() {
                "—".to_string()
            } else {
                tests_hdr
            };
            let verdict = native_verdict(&rep);
            HistoryEntry {
                id: final_id,
                started,
                duration_s: dur,
                engine: "native".into(),
                tests,
                verdict,
                report_path: Some(path_str.clone()),
                exit_code: None,
                native: Some(rep),
                official: None,
            }
        } else {
            let parsed = parse_official_report(&text);
            if parsed.sections.is_empty() {
                continue;
            }
            let verdict = if parsed.verdict.is_empty() {
                "unknown".to_string()
            } else {
                parsed.verdict.clone()
            };
            HistoryEntry {
                id: final_id,
                started: started_fallback,
                duration_s: 0.0,
                engine: "official".into(),
                tests: "—".into(),
                verdict,
                report_path: Some(path_str.clone()),
                exit_code: Some(0),
                native: None,
                official: Some(parsed),
            }
        };
        if save_entry(&entry) {
            seen.insert(norm);
            imported += 1;
            remaining = remaining.saturating_sub(1);
        }
    }
    imported
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_parser_extracts_sections_and_verdict() {
        let sample = r#"
 - Получение сетевых данных...
╭────────────────────── Информация о сети и системе ───────────────────────╮
│   IPv4: 5.139.247.233  Subnet: 5.139.240.0/21  TTLB: 162 ms              │
│   IPv6: недоступен                                                       │
│   Системный DNS: 192.168.0.1 (DHCP)                                      │
│   Локальный обход DPI на устройстве: WARP                                │
╰──────────────────────────────────────────────────────────────────────────╯

Проверка доступности DNS-серверов  DoH: 36 | DoT: 33 | UDP: 37 | timeout: 5.0s
                        DoH эндпоинты
Провайдер         DoH URL
Google            https://dns.google/dns-query
┏━━━━━━━━━━━━━━━━━━┳━━━━━━━━━━┳━━━━━━━━━━━━━━┳━━━━━━━━━━━━━━┳━━━━━━━━━━━━━━━━━━━━━━━━━━━┳━━━━━━━━━┓
┃ Провайдер        ┃  DoH мин ┃    DoT мин ┃    UDP мин ┃ Реальный UDP резолвер     ┃ Подмена ┃
┡━━━━━━━━━━━━━━━━━━╇━━━━━━━━━━╇━━━━━━━━━━━━━━╇━━━━━━━━━━━━━━╇━━━━━━━━━━━━━━━━━━━━━━━━━━━╇━━━━━━━━━┩
│ Google           │   54.7мс │     62.0мс │     34.7мс │ 8.8.4.4→RIPN-RU-RND       │     5/5 │
│ Cloudflare       │   33.1мс │          — │          — │ —                         │       — │
└──────────────────┴──────────┴──────────────┴──────────────┴───────────────────────────┴─────────┘
[!] Ваш интернет-провайдер перехватывает DNS-запросы

Проверка доступности доменов  Целей: 2 | IP: IPv4 | timeout: 8.0s
┏━━━━━━━━━━━━┳━━━━━━━━━┳━━━━━━━━━━━┳━━━━━━━━━━━┳━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Домен      ┃   HTTP  ┃  TLS1.2   ┃  TLS1.3   ┃ Детали                 ┃
┡━━━━━━━━━━━━╇━━━━━━━━━╇━━━━━━━━━━━╇━━━━━━━━━━━╇━━━━━━━━━━━━━━━━━━━━━━━━┩
│ discord.com│    OK   │    OK     │    OK     │ 0.2s                   │
│ meduza.io  │    OK   │ TLS DROP  │ TLS DROP  │ TLS Handshake timeout  │
└────────────┴─────────┴───────────┴───────────┴────────────────────────┘

Проверка TCP 16-20KB блокировки  Целей: 2 | timeout: 8.0s
┏━━━━━━━━┳━━━━━━━━━━┳━━━━━━━━━━━━━━━━━━━┳━━━━━━━━━━━┳━━━━━━━━━━━━━━━━━┓
┃ ID     ┃ ASN      ┃ Провайдер         ┃  Статус   ┃ Детали          ┃
┡━━━━━━━━╇━━━━━━━━━━╇━━━━━━━━━━━━━━━━━━━╇━━━━━━━━━━━╇━━━━━━━━━━━━━━━━━┩
│ AK-03  │ AS20940  │ Akamai 1 HTTP     │ DETECTED  │ Read Timeout at 23KB │
│ FRX-01 │ AS48040  │ Fornex            │    OK     │ 1.7s            │
└────────┴──────────┴───────────────────┴───────────┴─────────────────┘

Проверка доступности Telegram
  Скачивание: ОК  пик  12.34 МБ/с  ср.  10.00 МБ/с  (30.97 МБ за 3с)
  Загрузка  : ОК  пик   1.00 МБ/с  ср.   1.00 МБ/с  (10.00 МБ за 10с)
  Датацентры: НЕДОСТУПНЫ 0/5  DC1×  DC2×  DC3×  DC4×  DC5×

╭─────────────────────────────── Итог ───────────────────────────────╮
│ DNS доступность    28/36 DoH  28/33 DoT  33/37 UDP                 │
│ Подмена резолвера  Cloudflare IP, Google                           │
│ Подмена ответов    у 12/33 UDP                                     │
│ Домены             2/2 HTTP  1/2 TLS1.2  1/2 TLS1.3                │
│ TCP 16-20KB        √ 1/2 OK  × 1 блок.  (50% ОК)                   │
│ TG Скачивание      ОК  ср. 10.00 MB/s, 30.97 MB                    │
│ TG Загрузка        ОК  ср. 1.00 MB/s, 10.00 MB                     │
│ TG Датацентры      НЕДОСТУПНЫ 0/5                                  │
╰────────────────────────────────────────────────────────────────────╯
"#;
        let rep = parse_official_report(sample);
        assert_eq!(rep.verdict, "blocked");
        let keys: Vec<&str> = rep.sections.iter().map(|s| s.key.as_str()).collect();
        assert!(keys.contains(&"summary"));
        assert!(keys.contains(&"network"));
        assert!(keys.contains(&"dns"));
        assert!(keys.contains(&"domains"));
        assert!(keys.contains(&"tcp"));
        assert!(keys.contains(&"telegram"));
        let summary = rep.sections.iter().find(|s| s.key == "summary").unwrap();
        assert!(summary.rows.iter().any(|r| r.title == "DNS доступность"));
        assert!(summary.rows.iter().any(|r| r.title == "Подмена резолвера"));
        let domains = rep.sections.iter().find(|s| s.key == "domains").unwrap();
        assert!(domains
            .rows
            .iter()
            .any(|r| r.title == "meduza.io"
                && r.statuses.iter().any(|s| s.kind == "err")));
        assert!(official_telegram_dc_zero(&rep));
    }

    #[test]
    fn english_native_text_report_is_imported() {
        let sample = "ZapretDeck — DPI detector report (native engine)\n\
Started: 2026-12-17 04:56:13\n\
Checks: 01\n\
Duration: 2.8 s\n\n\
== Network and system ==\n\
IPv4: 1.2.3.4\n\
IPv6: -\n\
DNS: 192.168.0.1\n\
Bypass/VPN: WARP\n\n\
== DNS ==\n\
UDP 8/8 · DoH 6/8 · DoT 7/7\n\
HIJACK: Example\n\
UDP Google 8.8.8.8:53 [OK] 1.1.1.1, 2.2.2.2 \n\
DoH Quad9 https://dns.quad9.net/dns-query [FAIL] HTTP 505 \n\n\
== Domains ==\n\
Total: 2 · HTTP 2/2 · TLS1.2 1/2 · TLS1.3 1/2 · blocked 1\n\
discord.com [1.2.3.4] HTTP=OK TLS1.2=OK TLS1.3=OK\n\
meduza.io [5.6.7.8] HTTP=OK TLS1.2=TIMEOUT TLS1.3=TIMEOUT\n\n\
== TCP 16-20KB ==\n\
OK 1/2 · drops 1 · 1.7 s\n\
AK-03 AS20940 Akamai 1 HTTP 9.9.9.9:443 [DETECTED] Read Timeout at 23KB\n\n\
== Whitelist SNI ==\n\
AS12345 (1.2.3.4): example.com, www.example.com\n\n\
== Telegram ==\n\
Verdict: blocked\n\
DC: 0/5\n\
Download: blocked · 0 B/s · 0 bytes · 0.0 s\n\
Upload: blocked · 0 B/s · 0 bytes · 0.0 s\n";
        let (rep, started, tests, dur) = parse_native_report_text(sample);
        assert_eq!(started, "2026-12-17 04:56:13");
        assert_eq!(tests, "01");
        assert!((dur - 2.8).abs() < 0.001);
        let net = rep.net.as_ref().unwrap();
        assert_eq!(net.ipv4.as_deref(), Some("1.2.3.4"));
        assert!(net.ipv6.is_none());
        assert_eq!(net.bypass, vec!["WARP".to_string()]);
        let dns = rep.dns.as_ref().unwrap();
        assert_eq!((dns.udp_ok, dns.udp_total), (8, 8));
        assert_eq!(dns.hijack, vec!["Example".to_string()]);
        let dom = rep.domains.as_ref().unwrap();
        assert_eq!(
            (dom.total, dom.http_ok, dom.tls12_ok, dom.tls13_ok, dom.blocked),
            (2, 2, 1, 1, 1)
        );
        assert_eq!(dom.rows.len(), 2);
        let tcp = rep.tcp16.as_ref().unwrap();
        assert_eq!((tcp.ok, tcp.total, tcp.blocked), (1, 2, 1));
        let sni = rep.sni.as_ref().unwrap();
        assert_eq!(sni.groups.len(), 1);
        assert_eq!(sni.groups[0].asn, "AS12345");
        assert_eq!(sni.groups[0].found, vec!["example.com", "www.example.com"]);
        let tg = rep.telegram.as_ref().unwrap();
        assert_eq!(tg.verdict, "blocked");
        assert_eq!((tg.dc_ok, tg.dc_total), (0, 5));
    }

    #[test]
    fn native_text_report_parser_roundtrip_basics() {
        let sample = "ZapretDeck — отчёт DPI-детектора (нативный движок)\n\
Запуск: 2026-12-17 04:56:13\n\
Проверки: 01\n\
Длительность: 2.8 s\n\n\
== Сеть и система ==\n\
IPv4: 1.2.3.4\n\
IPv6: -\n\
DNS: 192.168.0.1\n\
Bypass/VPN: WARP\n\n\
== DNS ==\n\
UDP 8/8 · DoH 6/8 · DoT 7/7\n\
HIJACK: Example\n\
UDP Google 8.8.8.8:53 [OK] 1.1.1.1, 2.2.2.2 \n\
DoH Quad9 https://dns.quad9.net/dns-query [FAIL] HTTP 505 \n\n\
== Domains ==\n\
Total: 2 · HTTP 2/2 · TLS1.2 1/2 · TLS1.3 1/2 · blocked 1\n\
discord.com [1.2.3.4] HTTP=OK TLS1.2=OK TLS1.3=OK\n\
meduza.io [5.6.7.8] HTTP=OK TLS1.2=TIMEOUT TLS1.3=TIMEOUT\n\n\
== TCP 16-20KB ==\n\
OK 1/2 · drops 1 · 1.7 s\n\
AK-03 AS20940 Akamai 1 HTTP 9.9.9.9:443 [DETECTED] Read Timeout at 23KB | 3.3s\n\n\
== Telegram ==\n\
Verdict: blocked\n\
DC: 0/5\n\
Download: blocked · 0 B/s · 0 bytes · 0.0 s\n\
Upload: blocked · 0 B/s · 0 bytes · 0.0 s\n";
        let (rep, started, tests, dur) = parse_native_report_text(sample);
        assert_eq!(started, "2026-12-17 04:56:13");
        assert_eq!(tests, "01");
        assert!((dur - 2.8).abs() < 0.001);
        let net = rep.net.as_ref().unwrap();
        assert_eq!(net.ipv4.as_deref(), Some("1.2.3.4"));
        assert!(net.ipv6.is_none());
        assert_eq!(net.bypass, vec!["WARP".to_string()]);
        let dns = rep.dns.as_ref().unwrap();
        assert_eq!((dns.udp_ok, dns.udp_total), (8, 8));
        assert_eq!((dns.doh_ok, dns.doh_total), (6, 8));
        assert_eq!(dns.hijack, vec!["Example".to_string()]);
        assert!(dns.rows.iter().any(|r| r.kind == "UDP"
            && r.name == "Google"
            && r.target == "8.8.8.8:53"
            && r.ok));
        assert!(dns.rows.iter().any(|r| r.kind == "DoH"
            && r.name == "Quad9"
            && !r.ok
            && r.detail == "HTTP 505"));
        let dom = rep.domains.as_ref().unwrap();
        assert_eq!((dom.total, dom.http_ok, dom.tls12_ok, dom.tls13_ok, dom.blocked), (2, 2, 1, 1, 1));
        assert_eq!(dom.rows.len(), 2);
        let tcp = rep.tcp16.as_ref().unwrap();
        assert_eq!((tcp.ok, tcp.total, tcp.blocked), (1, 2, 1));
        assert_eq!(tcp.elapsed_ms, 1700);
        assert_eq!(tcp.rows[0].provider, "Akamai 1 HTTP");
        assert_eq!(tcp.rows[0].ip, "9.9.9.9");
        assert_eq!(tcp.rows[0].port, 443);
        let tg = rep.telegram.as_ref().unwrap();
        assert_eq!(tg.verdict, "blocked");
        assert_eq!((tg.dc_ok, tg.dc_total), (0, 5));
        assert_eq!(tg.download.status, "blocked");
        assert_eq!(native_verdict(&rep), "blocked");
    }

    #[test]
    fn official_parser_falls_back_on_unknown_output() {
        let rep = parse_official_report("Совершенно новый формат\nбез таблиц и итогов");
        assert!(rep.sections.is_empty());
        assert!(rep.verdict.is_empty());
    }

    #[test]
    fn official_parser_all_ok_verdict() {
        let sample = r#"
╭─────────────────────────────── Итог ───────────────────────────────╮
│ DNS доступность    36/36 DoH  33/33 DoT  37/37 UDP                 │
│ Подмена резолвера  —                                               │
│ Домены             2/2 HTTP  2/2 TLS1.2  2/2 TLS1.3                │
│ TCP 16-20KB        √ 2/2 OK  (100% ОК)                             │
╰────────────────────────────────────────────────────────────────────╯
"#;
        let rep = parse_official_report(sample);
        assert_eq!(rep.verdict, "ok");
        assert!(!official_telegram_dc_zero(&rep));
    }

    #[test]
    fn history_json_roundtrip() {
        let mut entry = HistoryEntry {
            id: "run-test-native".into(),
            started: "2026-12-17 04:56:13".into(),
            duration_s: 2.8,
            engine: "native".into(),
            tests: "0123".into(),
            verdict: "partial".into(),
            report_path: Some("C:\\tmp\\report.txt".into()),
            exit_code: None,
            native: Some(NativeReport {
                net: Some(NetInfo {
                    ipv4: Some("1.2.3.4".into()),
                    ipv6: None,
                    dns: vec!["1.1.1.1".into()],
                    bypass: vec!["WARP".into()],
                }),
                dns: Some(DnsSummary {
                    udp_ok: 1,
                    udp_total: 2,
                    doh_ok: 2,
                    doh_total: 2,
                    dot_ok: 1,
                    dot_total: 1,
                    hijack: vec![],
                    rows: vec![DnsRow {
                        kind: "UDP".into(),
                        name: "Google".into(),
                        target: "8.8.8.8:53".into(),
                        ok: true,
                        detail: "ok".into(),
                    }],
                }),
                domains: None,
                tcp16: None,
                sni: None,
                telegram: None,
                cancelled: false,
            }),
            official: None,
        };
        entry.id = "run-test-native".into();
        let text = crate::tgproxy::json_to_string(&entry.to_json());
        let parsed = parse_json(&text).unwrap();
        let back = HistoryEntry::from_json(&entry.id, &parsed).unwrap();
        assert_eq!(back.started, entry.started);
        assert_eq!(back.engine, "native");
        assert_eq!(back.verdict, "partial");
        let n = back.native.unwrap();
        assert_eq!(n.dns.unwrap().udp_total, 2);
        assert_eq!(n.net.unwrap().bypass, vec!["WARP".to_string()]);

        let official = HistoryEntry {
            id: "run-test-official".into(),
            started: "2026-12-17 05:00:00".into(),
            duration_s: 12.0,
            engine: "official".into(),
            tests: "01".into(),
            verdict: "blocked".into(),
            report_path: None,
            exit_code: Some(0),
            native: None,
            official: Some(parse_official_report(
                "╭──── Итог ────╮\n│ DNS доступность    1/2 DoH │\n╰────╯",
            )),
        };
        let text = crate::tgproxy::json_to_string(&official.to_json());
        let parsed = parse_json(&text).unwrap();
        let back = HistoryEntry::from_json(&official.id, &parsed).unwrap();
        assert_eq!(back.exit_code, Some(0));
        assert!(!back.official.unwrap().sections.is_empty());
    }
}
