//! Support report builder (2.5): a Markdown summary for a GitHub issue or the
//! forum with versions, bypass mode, components, DPI summary, portable
//! settings and the last log lines.
//!
//! Privacy: personal paths, the user name, the computer name and secrets are
//! replaced by placeholders before the report is returned. Domains and IP
//! addresses from logs are NOT removed; `has_network_data` tells the UI to
//! show a warning before the report is copied or saved. Nothing is sent
//! anywhere automatically.
use super::*;
use std::fmt::Write as _;

pub const REPORT_LOG_LINES: usize = 200;

#[derive(Clone, Debug)]
pub struct ReportOptions {
    /// Include the last log lines of each log.
    pub logs: bool,
    /// Include portable application settings (without secrets).
    pub settings: bool,
    /// Include the DPI detector summary.
    pub dpi: bool,
    /// Include installed component versions.
    pub components: bool,
}

impl Default for ReportOptions {
    fn default() -> Self {
        ReportOptions {
            logs: true,
            settings: true,
            dpi: true,
            components: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReportInput {
    pub generated: String,
    pub app_version: String,
    pub os: String,
    pub admin: bool,
    pub zapret_version: String,
    pub zapret_caps: String,
    pub strategy: Option<String>,
    pub bypass_running: bool,
    pub service: String,
    pub driver: String,
    pub tg_engine: String,
    /// Official tg-ws-proxy version, if the module is installed.
    pub tg_component: Option<String>,
    pub tg_native_running: bool,
    pub dpi_engine: String,
    /// Official dpi-detector version, if the module is installed.
    pub dpi_component: Option<String>,
    /// Human-readable lines of the latest DPI check (empty when never run).
    pub dpi_summary: Vec<String>,
    /// Portable settings as `key=value` lines.
    pub settings_lines: Vec<String>,
    /// `(log title, tail lines)` in display order.
    pub logs: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Debug)]
pub struct ReportOutput {
    pub text: String,
    /// True when the sanitized report still contains domains or IP addresses.
    pub has_network_data: bool,
    /// Number of secret redactions applied.
    pub redacted: usize,
}

// ===================== Sanitizer =====================

/// Case-insensitive replacement table for personal data and secrets.
#[derive(Clone, Debug, Default)]
pub struct Sanitizer {
    pairs: Vec<(String, String)>,
}

impl Sanitizer {
    pub fn new() -> Sanitizer {
        Sanitizer::default()
    }

    /// Adds one literal needle. Needles shorter than 3 characters are ignored
    /// so that a tiny user or computer name cannot mangle the whole report.
    pub fn add(&mut self, needle: &str, placeholder: &str) {
        let n = needle.trim();
        if n.chars().count() < 3 {
            return;
        }
        if self
            .pairs
            .iter()
            .any(|(existing, _)| existing.eq_ignore_ascii_case(n))
        {
            return;
        }
        self.pairs.push((n.to_string(), placeholder.to_string()));
    }

    /// Adds the standard environment paths, the user name and the computer
    /// name of this machine, plus the zapret and executable folders.
    pub fn add_environment(&mut self, zapret_dir: &Path) {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = Path::new(&profile);
            self.add(&profile, "<USERPROFILE>");
            self.add(&profile.replace('/', "\\"), "<USERPROFILE>");
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                self.add(name, "<USER>");
            }
            self.add(&p.join("Desktop").to_string_lossy(), "<DESKTOP>");
            self.add(
                &p.join("OneDrive").join("Desktop").to_string_lossy(),
                "<DESKTOP>",
            );
            self.add(
                &p.join("OneDrive").join("Documents").to_string_lossy(),
                "<USERPROFILE>",
            );
        }
        for (var, placeholder) in [
            ("APPDATA", "<APPDATA>"),
            ("LOCALAPPDATA", "<LOCALAPPDATA>"),
            ("TEMP", "<TEMP>"),
            ("TMP", "<TEMP>"),
        ] {
            if let Ok(v) = std::env::var(var) {
                self.add(&v, placeholder);
                self.add(&v.replace('\\', "/"), placeholder);
            }
        }
        for var in ["USERNAME", "USER"] {
            if let Ok(v) = std::env::var(var) {
                self.add(&v, "<USER>");
            }
        }
        let host = computer_name();
        if !host.is_empty() {
            self.add(&host, "<HOST>");
        }
        self.add(&zapret_dir.to_string_lossy(), "<ZAPRET_DIR>");
        self.add(&zapret_dir.to_string_lossy().replace('\\', "/"), "<ZAPRET_DIR>");
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                self.add(&dir.to_string_lossy(), "<ZAPRET_DIR>");
            }
        }
    }

    /// Adds a secret (Telegram proxy secret, token) for exact replacement.
    pub fn add_secret(&mut self, secret: &str) {
        let s = secret.trim();
        if s.len() >= 8 {
            self.add(s, "<redacted>");
        }
    }

    #[cfg(test)]
    pub fn sanitize(&self, text: &str) -> String {
        self.sanitize_counted(text).0
    }

    /// Sanitizes and returns `(text, replacements)` where replacements counts
    /// personal-data placeholders plus pattern-based secret redactions.
    pub fn sanitize_counted(&self, text: &str) -> (String, usize) {
        let mut pairs: Vec<&(String, String)> = self.pairs.iter().collect();
        // Longest needles first so that a full path is replaced before a
        // shorter fragment inside it.
        pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        let mut out = text.to_string();
        let mut count = 0usize;
        for (needle, placeholder) in pairs {
            let (next, replaced) = replace_ci(&out, needle, placeholder);
            out = next;
            count += replaced;
        }
        let (redacted, secret_hits) = redact_secrets(&out);
        (redacted, count + secret_hits)
    }
}

/// Finds `needle` in `haystack` starting at byte offset `from`, ignoring case.
/// Returns the byte range of the match in `haystack`.
fn find_ci(haystack: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let needle_low: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle_low.is_empty() || from >= haystack.len() {
        return None;
    }
    let mut map: Vec<(usize, char)> = Vec::new();
    for (bi, ch) in haystack[from..].char_indices() {
        for lc in ch.to_lowercase() {
            map.push((from + bi, lc));
        }
    }
    let n = needle_low.len();
    let mut i = 0usize;
    while i + n <= map.len() {
        if map[i..i + n]
            .iter()
            .zip(&needle_low)
            .all(|((_, a), b)| a == b)
        {
            let start = map[i].0;
            let end = if i + n < map.len() {
                map[i + n].0
            } else {
                haystack.len()
            };
            return Some((start, end));
        }
        i += 1;
    }
    None
}

fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> (String, usize) {
    if needle.is_empty() {
        return (haystack.to_string(), 0);
    }
    let mut out = String::with_capacity(haystack.len());
    let mut pos = 0usize;
    let mut count = 0usize;
    while let Some((s, e)) = find_ci(haystack, needle, pos) {
        if s < pos || e <= s {
            break;
        }
        out.push_str(&haystack[pos..s]);
        out.push_str(replacement);
        pos = e;
        count += 1;
    }
    out.push_str(&haystack[pos..]);
    (out, count)
}

fn starts_ci(bytes: &[u8], at: usize, pat: &[u8]) -> bool {
    at + pat.len() <= bytes.len() && bytes[at..at + pat.len()].eq_ignore_ascii_case(pat)
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_value_delim(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'&' | b'"' | b'\'' | b'<' | b'>' | b',' | b';' | b')' | b']' | b'}' | b'|'
        )
}

/// Ends a whole link (`tg://proxy?...`), so `&` inside the query is included.
fn is_link_delim(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(b, b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b'}' | b'|')
}

/// Pattern-based redaction of secrets that may appear in logs: Telegram proxy
/// links, `secret=`, `token=`, `password=`, Bearer tokens, GitHub tokens and
/// long hex strings (32+ characters).
fn redact_secrets(text: &str) -> (String, usize) {
    const KEY_PATTERNS: &[&[u8]] = &[
        b"secret=",
        b"token=",
        b"password=",
        b"passwd=",
        b"api_key=",
        b"apikey=",
        b"authorization=",
    ];
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut count = 0usize;
    let mut i = 0usize;
    let at_boundary = |i: usize| i == 0 || !is_token_byte(bytes[i - 1]);
    while i < text.len() {
        if let Some(ch) = text[i..].chars().next() {
            // tg://proxy?server=...&secret=... links: the whole query is dropped.
            if starts_ci(bytes, i, b"tg://proxy?") {
                out.push_str("tg://proxy?<redacted>");
                i += b"tg://proxy?".len();
                while i < text.len() && !is_link_delim(bytes[i]) {
                    i += 1;
                }
                count += 1;
                continue;
            }
            if starts_ci(bytes, i, b"bearer ") && at_boundary(i) {
                out.push_str("Bearer <redacted>");
                i += b"bearer ".len();
                while i < text.len() && !is_value_delim(bytes[i]) {
                    i += 1;
                }
                count += 1;
                continue;
            }
            let mut key_hit = false;
            if at_boundary(i) {
                for pat in KEY_PATTERNS {
                    if starts_ci(bytes, i, pat) {
                        let key = std::str::from_utf8(&bytes[i..i + pat.len()]).unwrap_or("");
                        out.push_str(key);
                        i += pat.len();
                        let start = i;
                        while i < text.len() && !is_value_delim(bytes[i]) {
                            i += 1;
                        }
                        if i == start {
                            // Value already a placeholder such as <redacted>:
                            // keep scanning from the delimiter.
                            count += 1;
                        } else {
                            out.push_str("<redacted>");
                            count += 1;
                        }
                        key_hit = true;
                        break;
                    }
                }
            }
            if key_hit {
                continue;
            }
            // GitHub / API token prefixes.
            let token_prefixes: &[&[u8]] = &[
                b"github_pat_",
                b"ghp_",
                b"gho_",
                b"ghu_",
                b"ghs_",
                b"ghr_",
                b"sk-",
            ];
            if at_boundary(i) {
                let mut matched_prefix = None;
                for pat in token_prefixes {
                    if starts_ci(bytes, i, pat) {
                        matched_prefix = Some(pat.len());
                        break;
                    }
                }
                if let Some(plen) = matched_prefix {
                    let mut end = i + plen;
                    while end < text.len() && is_token_byte(bytes[end]) {
                        end += 1;
                    }
                    if end - (i + plen) >= 8 {
                        out.push_str("<redacted>");
                        i = end;
                        count += 1;
                        continue;
                    }
                }
            }
            // Long standalone hex runs (Telegram proxy secrets, hashes).
            if at_boundary(i) && bytes[i].is_ascii_hexdigit() {
                let mut end = i;
                while end < text.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                let token_end = end == text.len() || !is_token_byte(bytes[end]);
                if token_end && end - i >= 32 {
                    out.push_str("<redacted>");
                    i = end;
                    count += 1;
                    continue;
                }
            }
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    (out, count)
}

// ===================== Network data detection =====================

const FILE_EXTS: &[&str] = &[
    "exe", "dll", "sys", "txt", "log", "json", "ini", "md", "bat", "cmd", "ps1", "psm1", "tmp",
    "zip", "png", "jpg", "jpeg", "gif", "ico", "bin", "dat", "cfg", "conf", "yml", "yaml", "toml",
    "html", "htm", "css", "js", "rs", "lock", "bak", "flag", "url", "lnk", "xml", "csv", "tsv",
    "reg", "msi", "cab", "py", "sh", "vbs", "manifest", "pdb", "res", "lua", "c", "h", "cpp",
    "sln", "vcxproj", "gitignore", "example",
];

fn token_has_domain(token: &str) -> bool {
    let mut host = token;
    if let Some(pos) = host.find("://") {
        host = &host[pos + 3..];
    }
    // Drop userinfo, path, query and port.
    if let Some(pos) = host.find('/') {
        host = &host[..pos];
    }
    if let Some(pos) = host.find('?') {
        host = &host[..pos];
    }
    if let Some(pos) = host.find('@') {
        host = &host[pos + 1..];
    }
    if let Some((h, port)) = host.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            host = h;
        }
    }
    host = host.trim_matches('.');
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let tld = parts[parts.len() - 1].to_ascii_lowercase();
    if tld.len() < 2 || tld.len() > 24 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    if FILE_EXTS.contains(&tld.as_str()) {
        return false;
    }
    for label in &parts[..parts.len() - 1] {
        if label.is_empty()
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return false;
        }
    }
    true
}

fn token_is_ipv4(token: &str) -> bool {
    let host = match token.rsplit_once(':') {
        Some((h, port))
            if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            h
        }
        _ => token,
    };
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u8>().is_ok()
        })
}

/// True when the text contains something that looks like a domain name or an
/// IPv4 address (after sanitization). Used for the "domains and IPs remain"
/// warning; file extensions and version numbers are ignored.
pub fn contains_network_data(text: &str) -> bool {
    let mut token = String::new();
    let mut hit = false;
    let check = |raw: &str| -> bool {
        let t = raw.trim_matches(|c: char| matches!(c, '.' | '-' | '_' | ':' | '/'));
        if t.is_empty() {
            return false;
        }
        token_is_ipv4(t) || token_has_domain(t)
    };
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':' | '/' | '@') {
            if token.len() < 512 {
                token.push(ch);
            }
        } else {
            if check(&token) {
                hit = true;
                break;
            }
            token.clear();
        }
    }
    if !hit && check(&token) {
        hit = true;
    }
    hit
}

// ===================== Report builder =====================

fn yes_no(v: bool) -> &'static str {
    if v {
        "yes"
    } else {
        "no"
    }
}

fn non_empty(s: &str, fallback: &str) -> String {
    if s.trim().is_empty() {
        fallback.to_string()
    } else {
        s.trim().to_string()
    }
}

/// Builds the sanitized Markdown report.
pub fn build_report(
    input: &ReportInput,
    opts: &ReportOptions,
    san: &Sanitizer,
) -> ReportOutput {
    let mut raw = String::new();
    let _ = writeln!(raw, "# ZapretDeck support report");
    let _ = writeln!(raw);
    let _ = writeln!(
        raw,
        "generated: {} · app: {}",
        non_empty(&input.generated, "unknown"),
        non_empty(&input.app_version, "unknown")
    );

    let _ = writeln!(raw, "\n## Environment");
    let _ = writeln!(raw, "- ZapretDeck: {}", non_empty(&input.app_version, "unknown"));
    let _ = writeln!(
        raw,
        "- Windows: {} · admin: {}",
        non_empty(&input.os, "Windows"),
        yes_no(input.admin)
    );
    let _ = writeln!(
        raw,
        "- zapret: {} · capabilities: {}",
        non_empty(&input.zapret_version, "not detected"),
        non_empty(&input.zapret_caps, "n/a")
    );
    let _ = writeln!(
        raw,
        "- strategy: {} · bypass: {} · service: {}",
        input.strategy.as_deref().map(|s| non_empty(s, "not selected")).unwrap_or_else(|| "not selected".to_string()),
        if input.bypass_running { "running" } else { "stopped" },
        non_empty(&input.service, "unknown")
    );
    let _ = writeln!(raw, "- WinDivert: {}", non_empty(&input.driver, "unknown"));
    let _ = writeln!(
        raw,
        "- ZAPRET_DIR=<ZAPRET_DIR> · APPDATA=<APPDATA> · USER=<USER> · HOST=<HOST>"
    );

    if opts.components {
        let _ = writeln!(raw, "\n## Components");
        let _ = writeln!(
            raw,
            "- Telegram proxy: engine {} · official module: {} · built-in engine: {}",
            non_empty(&input.tg_engine, "unknown"),
            input
                .tg_component
                .as_deref()
                .map(|s| non_empty(s, "installed"))
                .unwrap_or_else(|| "not installed".to_string()),
            if input.tg_native_running { "running" } else { "stopped" }
        );
        let _ = writeln!(
            raw,
            "- DPI detector: engine {} · official module: {}",
            non_empty(&input.dpi_engine, "unknown"),
            input
                .dpi_component
                .as_deref()
                .map(|s| non_empty(s, "installed"))
                .unwrap_or_else(|| "not installed".to_string())
        );
    }

    if opts.dpi {
        let _ = writeln!(raw, "\n## Diagnostics (DPI)");
        if input.dpi_summary.is_empty() {
            let _ = writeln!(raw, "- DPI detector has not been run yet.");
        } else {
            for line in &input.dpi_summary {
                let _ = writeln!(raw, "- {line}");
            }
        }
    }

    if opts.settings {
        let _ = writeln!(raw, "\n## Settings (no secrets)");
        if input.settings_lines.is_empty() {
            let _ = writeln!(raw, "(no portable settings)");
        } else {
            for line in &input.settings_lines {
                let _ = writeln!(raw, "{line}");
            }
        }
    }

    if opts.logs {
        let _ = writeln!(raw, "\n## Logs");
        if input.logs.is_empty() {
            let _ = writeln!(raw, "- (no log data)");
        }
        for (title, lines) in &input.logs {
            let _ = writeln!(raw, "\n### {title} (last {} lines)", lines.len());
            if lines.is_empty() {
                let _ = writeln!(raw, "(no log lines)");
                continue;
            }
            let _ = writeln!(raw, "```");
            for line in lines {
                // Keep the fenced block intact even if a log line contains a fence.
                let _ = writeln!(raw, "{}", line.replace("```", "'''"));
            }
            let _ = writeln!(raw, "```");
        }
    }

    let (text, redacted) = san.sanitize_counted(&raw);
    let has_network_data = contains_network_data(&text);
    ReportOutput {
        text,
        has_network_data,
        redacted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_san() -> Sanitizer {
        let mut s = Sanitizer::new();
        s.add(r"C:\Users\Alice", "<USERPROFILE>");
        s.add("Alice", "<USER>");
        s.add("DESKTOP-ABC", "<HOST>");
        s.add(r"C:\zapret", "<ZAPRET_DIR>");
        s.add("0123456789abcdef0123456789abcdef", "<redacted>");
        s
    }

    #[test]
    fn sanitizer_replaces_paths_names_and_secret_case_insensitively() {
        let san = fake_san();
        let text = "c:\\users\\alice\\AppData alice DESKTOP-abc c:\\ZAPRET\\utils secret 0123456789ABCDEF0123456789abcdef";
        let out = san.sanitize(text);
        assert!(!out.to_lowercase().contains("alice"), "{out}");
        assert!(!out.contains("DESKTOP-abc"), "{out}");
        assert!(!out.to_lowercase().contains("c:\\zapret"), "{out}");
        assert!(out.contains("<USERPROFILE>"), "{out}");
        assert!(out.contains("<USER>"), "{out}");
        assert!(out.contains("<HOST>"), "{out}");
        assert!(out.contains("<ZAPRET_DIR>"), "{out}");
        assert!(!out.contains("0123456789"));
        // Longest match goes first: the full path is not partially replaced.
        assert!(out.contains(r"<USERPROFILE>\AppData"), "{out}");
    }

    #[test]
    fn sanitizer_ignores_tiny_needles() {
        let mut san = Sanitizer::new();
        san.add("ab", "<USER>");
        assert_eq!(san.sanitize("ab ab"), "ab ab");
        san.add("abc", "<USER>");
        assert_eq!(san.sanitize("abc abcd"), "<USER> <USER>d");
    }

    #[test]
    fn redact_secrets_handles_links_keys_tokens_and_hex() {
        let cases = [
            (
                "link tg://proxy?server=1.2.3.4&port=443&secret=abcdef0123456789abcdef0123456789 ok",
                "link tg://proxy?<redacted> ok",
            ),
            ("config secret=deadbeef next", "config secret=<redacted> next"),
            ("Authorization: Bearer abcdef1234567890", "Authorization: Bearer <redacted>"),
            ("token ghp_abcdefghijklmnopqrstuvwxyz0123456789 end", "token <redacted> end"),
            ("hash 0123456789abcdef0123456789abcdef done", "hash <redacted> done"),
            ("short hash 0123456789abcdef", "short hash 0123456789abcdef"),
            ("notsecret=value", "notsecret=value"),
            ("already secret=<redacted> end", "already secret=<redacted> end"),
        ];
        for (input, want) in cases {
            let (out, _) = redact_secrets(input);
            assert_eq!(out, want, "input: {input}");
        }
        let (out, n) = redact_secrets("a secret=xyz b token=q c");
        assert_eq!(out, "a secret=<redacted> b token=<redacted> c");
        assert_eq!(n, 2);
    }

    #[test]
    fn network_data_detection_ignores_files_and_versions() {
        assert!(contains_network_data("request to youtube.com failed"));
        assert!(contains_network_data("see https://api.github.com/repos/x"));
        assert!(contains_network_data("remote 149.154.167.220:443 refused"));
        assert!(contains_network_data("sub.domain.co.uk"));
        assert!(!contains_network_data("binary winws2.exe and WinDivert.dll"));
        assert!(!contains_network_data("zapret 2.0.0 · app 1.1.1 · Windows 11 (10.0.26300)"));
        assert!(!contains_network_data(
            "test_results_2026-12-23_16-36-11.txt C:\\zapret\\utils\\test zapret.ps1"
        ));
        assert!(!contains_network_data(
            "ZAPRET_DIR=<ZAPRET_DIR> · APPDATA=<APPDATA> · USER=<USER> · HOST=<HOST>"
        ));
    }

    #[test]
    fn report_is_sanitized_and_marks_warnings() {
        let san = fake_san();
        let input = ReportInput {
            generated: "2027-01-01 18:30:00".into(),
            app_version: "1.1.1".into(),
            os: "Windows 11 (10.0.26300)".into(),
            admin: true,
            zapret_version: "2.0.0".into(),
            zapret_caps: "tests, hosts update".into(),
            strategy: Some("general (BEST)".into()),
            bypass_running: true,
            service: "running".into(),
            driver: "normal".into(),
            tg_engine: "native".into(),
            tg_component: Some("1.6.2".into()),
            tg_native_running: true,
            dpi_engine: "native".into(),
            dpi_component: None,
            dpi_summary: vec!["last check: 2027-01-01 17:40:00 · verdict: BLOCKED".into()],
            settings_lines: vec!["theme=Moon".into(), "lang=ru".into()],
            logs: vec![(
                "app".into(),
                vec![
                    "C:\\Users\\Alice\\AppData\\ZapretDeck dir=C:\\zapret".into(),
                    "host DESKTOP-ABC user Alice secret=0123456789abcdef0123456789abcdef".into(),
                    "tg://proxy?server=1.2.3.4&secret=abcdef".into(),
                    "request to youtube.com failed".into(),
                ],
            )],
        };
        let out = build_report(&input, &ReportOptions::default(), &san);
        assert!(out.text.starts_with("# ZapretDeck support report"));
        assert!(out.text.contains("- ZapretDeck: 1.1.1"));
        assert!(out.text.contains("strategy: general (BEST) · bypass: running · service: running"));
        assert!(out.text.contains("DPI detector: engine native · official module: not installed"));
        assert!(out.text.contains("theme=Moon"));
        assert!(out.text.contains("### app (last 4 lines)"));
        assert!(out.text.contains("request to youtube.com failed"));
        for secret in [
            "Alice",
            "DESKTOP-ABC",
            "C:\\Users\\Alice",
            "C:\\zapret",
            "0123456789abcdef0123456789abcdef",
            "tg://proxy?server",
        ] {
            assert!(!out.text.contains(secret), "leaked {secret}:\n{}", out.text);
        }
        assert!(out.text.contains("<USER>"));
        assert!(out.text.contains("<HOST>"));
        assert!(out.text.contains("<ZAPRET_DIR>"));
        assert!(out.text.contains("<USERPROFILE>\\AppData\\ZapretDeck"));
        assert!(out.text.contains("tg://proxy?<redacted>"));
        // The log contains domains/IPs, so the UI must warn.
        assert!(out.has_network_data);
        assert!(out.redacted > 0);

        // Without logs (and with logs off) there is no network data warning.
        let mut clean = input.clone();
        clean.logs.clear();
        let out = build_report(
            &clean,
            &ReportOptions {
                logs: false,
                ..ReportOptions::default()
            },
            &san,
        );
        assert!(!out.has_network_data);
        assert!(!out.text.contains("## Logs"));
        assert!(!out.text.contains("## Settings") == false);
        let out = build_report(
            &clean,
            &ReportOptions {
                logs: false,
                settings: false,
                dpi: false,
                components: false,
            },
            &san,
        );
        assert!(!out.text.contains("## Components"));
        assert!(!out.text.contains("## Diagnostics"));
        assert!(!out.text.contains("## Settings"));
        assert!(!out.text.contains("## Logs"));
        assert!(out.text.contains("## Environment"));
    }

    #[test]
    fn environment_sanitizer_includes_paths_and_user() {
        let mut san = Sanitizer::new();
        san.add_environment(Path::new(r"C:\ZapretDeckTest\zapret"));
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        if profile.chars().count() >= 3 {
            let out = san.sanitize(&format!("file {profile}\\Documents\\x.txt"));
            assert!(out.starts_with("file <USERPROFILE>"), "{out}");
        }
        let out = san.sanitize(r"dir C:\ZapretDeckTest\zapret\bin");
        assert_eq!(out, r"dir <ZAPRET_DIR>\bin");
    }
}
