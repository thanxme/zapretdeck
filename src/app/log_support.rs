//! Log entry parsing/classification and persisted notification helpers.
//!
//! Kept separate from `app.rs` so the root module only holds the app state
//! types, message/action enums and backend wiring.

use super::*;

#[derive(Clone)]
pub(super) struct DpiReportHeader {
    pub(super) started: String,
    pub(super) duration_s: f32,
    pub(super) engine: String,
    pub(super) tests: String,
    pub(super) report_path: Option<PathBuf>,
}

#[derive(Clone)]
pub(super) struct LogEntry {
    pub(super) ts: String,
    pub(super) tag: String,
    pub(super) kind: LogKind,
    pub(super) text: String,
}

impl LogEntry {
    pub(super) fn plain_line(&self) -> String {
        format!("{} [{}] {}", self.ts, self.tag, self.text)
    }

    pub(super) fn from_plain(line: &str) -> Option<Self> {
        let line = line.trim_start_matches('\u{feff}');
        if line.len() < 22 {
            return None;
        }
        let ts = line.get(..19)?.to_string();
        let rest = line.get(20..)?;
        let rest = rest.strip_prefix('[')?;
        let (tag, text) = rest.split_once("] ")?;
        let tag = tag.trim().to_string();
        if tag.is_empty() {
            return None;
        }
        let kind = match tag.as_str() {
            "BAT" => LogKind::Raw,
            "PS" => LogKind::Test,
            _ => LogKind::App,
        };
        Some(LogEntry {
            ts,
            tag,
            kind,
            text: text.to_string(),
        })
    }

    /// Parses a line of the official Flowseal client log
    /// (`YYYY-MM-DD HH:MM:SS  LEVEL  logger  message`). Unrecognized lines
    /// become raw entries shown only in the "All output" mode.
    pub(super) fn from_proxy_line(line: &str) -> LogEntry {
        let clean = sanitize_log_line(line);
        let trimmed = clean.trim_start_matches('\u{feff}');
        if trimmed.len() >= 21 {
            if let (Some(ts), Some(rest)) = (trimmed.get(..19), trimmed.get(20..)) {
                let rest = rest.trim_start();
                if let Some(pos) = rest.find(char::is_whitespace) {
                    let level = rest[..pos].to_ascii_uppercase();
                    let remainder = rest[pos..].trim_start();
                    let tag = match level.as_str() {
                        "INFO" => Some("INFO"),
                        "WARN" | "WARNING" => Some("WARN"),
                        "ERROR" | "CRITICAL" => Some("ERROR"),
                        "DEBUG" => Some("DEBUG"),
                        _ => None,
                    };
                    if let Some(tag) = tag {
                        return LogEntry {
                            ts: ts.to_string(),
                            tag: tag.to_string(),
                            kind: LogKind::App,
                            text: remainder.to_string(),
                        };
                    }
                }
            }
        }
        LogEntry {
            ts: String::new(),
            tag: "proxy".into(),
            kind: LogKind::Raw,
            text: clean,
        }
    }
}

pub(super) fn is_tgproxy_log_line(line: &str) -> bool {
    line.contains("tg-ws-proxy")
        || line.contains("TgWsProxy")
        || line.contains("Telegram proxy")
        || line.contains("Telegram-прокси")
        || line.contains("Native Telegram proxy")
}

/// Native engine line emitted when a client fails the obfuscated2 handshake.
/// This usually means Telegram still uses an old secret or port.
pub(super) fn is_native_bad_handshake_line(line: &str) -> bool {
    line.contains("[native]") && line.contains("bad client handshake")
}

pub(super) fn is_dpi_log_line(line: &str) -> bool {
    line.starts_with("[DPI]")
        || line.contains("DPI Detector")
        || line.contains("DPI detector")
        || line.contains("DPI-детектор")
}

pub(super) fn is_zapret_info_line(text: &str) -> bool {
    [
        "File check",
        "Background file check",
        "Background file integrity",
        "integrity exclusion",
        "Excluded from integrity",
        "Could not replace active fakes",
        "Active fakes unchanged",
        "Reinstall staged",
        "Update staged",
        "reinstall prepare failed",
        "update prepare failed",
        "Could not start the update helper",
        "Stopping the bypass before the folder switch",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Legacy app.log used to mix app, zapret, Telegram and DPI events. On startup
/// only entries that clearly belong to the application journal are restored,
/// so the split journals stay strict after upgrading.
pub(super) fn plain_app_entry_allowed(entry: &LogEntry) -> bool {
    if entry.kind != LogKind::App {
        return false;
    }
    if !matches!(entry.tag.as_str(), "INFO" | "ERROR" | "WARN" | "UI") {
        return false;
    }
    let line = format!("[{}] {}", entry.tag, entry.text);
    if line.starts_with("[TG]")
        || line.starts_with("[DPI]")
        || is_tgproxy_log_line(&line)
        || is_dpi_log_line(&line)
        || is_zapret_info_line(&entry.text)
    {
        return false;
    }
    true
}

pub(super) fn sanitize_log_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' {
            continue;
        }
        if c == '\t' {
            out.push_str("    ");
            continue;
        }
        if c.is_control() {
            continue;
        }
        out.push(c);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

pub(super) fn is_log_separator(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 6 && t.chars().all(|c| matches!(c, '=' | '-' | '_' | '*' | '#'))
}

pub(super) fn log_app_tag(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (tag, msg) = rest.split_once("] ")?;
    let normalized = match tag {
        "INFO" | "ERROR" | "WARN" | "WARNING" | "UI" | "TEST" | "AUTO" | "UPDATE"
        | "HIDE" | "DONE" => Some(match tag {
            "WARNING" => "WARN",
            other => other,
        }),
        _ => None,
    }?;
    Some((normalized, msg.trim_start()))
}

pub(super) fn test_progress_line(line: &str) -> Option<(u32, u32, String)> {
    let rest = line.trim().strip_prefix('[')?;
    let (inside, after) = rest.split_once("] ")?;
    let (n, m) = inside.split_once('/')?;
    let n: u32 = n.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    Some((n, m, after.trim().to_string()))
}

pub(super) fn classify_log_line(line: &str, testing: bool) -> (LogKind, String, String) {
    if let Some((tag, msg)) = log_app_tag(line) {
        return (LogKind::App, tag.to_string(), msg.to_string());
    }
    let test_raw = testing
        || line.starts_with("ZAPRET CONFIG TESTS")
        || line.starts_with("=== ")
        || line.starts_with("Available configs")
        || test_progress_line(line).is_some()
        || line.contains(" : HTTP OK:")
        || line.contains(" : OK:")
        || line.starts_with("Best strategy:");
    if test_raw {
        (LogKind::Test, "PS".to_string(), line.to_string())
    } else {
        (LogKind::Raw, "BAT".to_string(), line.to_string())
    }
}

pub(super) fn log_line_is_error(s: &str) -> bool {
    s.contains("[ERROR]")
        || s.contains("ERROR")
        || s.contains("FAIL")
        || s.contains("LIKELY_BLOCKED")
        || s.contains("Traceback")
}

pub(super) fn log_line_is_warning(s: &str) -> bool {
    s.contains("[WARN") || s.contains("WARNING") || s.contains("WARN")
}

pub(super) fn notices_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("notifications-rust.txt")
}

pub(super) fn notice_kind_code(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Info => "i",
        NoticeKind::Success => "s",
        NoticeKind::Warning => "w",
        NoticeKind::Error => "e",
    }
}

pub(super) fn notice_kind_from_code(code: &str) -> NoticeKind {
    match code {
        "s" => NoticeKind::Success,
        "w" => NoticeKind::Warning,
        "e" => NoticeKind::Error,
        _ => NoticeKind::Info,
    }
}

pub(super) fn escape_notice(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\r', "")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

pub(super) fn unescape_notice(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn load_notices() -> Vec<Notice> {
    let text = std::fs::read_to_string(notices_path()).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let time = parts.next().unwrap_or("").to_string();
        let kind = notice_kind_from_code(parts.next().unwrap_or("i"));
        let body = unescape_notice(parts.next().unwrap_or(""));
        if time.is_empty() && body.is_empty() {
            continue;
        }
        out.push(Notice {
            time,
            text: body,
            kind,
            unread: false,
        });
        if out.len() >= 300 {
            break;
        }
    }
    out
}
