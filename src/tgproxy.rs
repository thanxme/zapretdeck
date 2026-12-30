//! Managed download/update/config/integrity layer for the optional
//! `Flowseal/tg-ws-proxy` Windows client.
//!
//! The client itself is a separate PyInstaller tray application. The manager
//! stores it outside the zapret folder (under
//! `%APPDATA%\ZapretDeck\tgws`), keeps it in portable mode (`TgWsProxy_data`
//! next to the exe) so the module can be removed cleanly, and manages its
//! config, process, updates, backups and integrity.

use crate::core;
use std::ffi::c_void;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const RELEASES_URL: &str = "https://github.com/Flowseal/tg-ws-proxy/releases";
pub const RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/Flowseal/tg-ws-proxy/releases/latest";
pub const ASSET_NAME: &str = "TgWsProxy_windows.exe";
const COMPONENT_DIR: &str = "tgws";
const PORTABLE_DIR: &str = "TgWsProxy_data";

pub const LICENSE_TEXT: &str = r#"MIT License

Copyright (c) 2026 Flowseal

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"#;

// ===================== paths =====================

fn appdata_root() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
}

pub fn component_dir() -> PathBuf {
    appdata_root().join(COMPONENT_DIR)
}

pub fn exe_path() -> PathBuf {
    component_dir().join(ASSET_NAME)
}

pub fn meta_path() -> PathBuf {
    component_dir().join("meta.ini")
}

pub fn license_path() -> PathBuf {
    component_dir().join("LICENSE.txt")
}

pub fn integrity_path() -> PathBuf {
    component_dir().join("integrity.txt")
}

pub fn data_dir() -> PathBuf {
    component_dir().join(PORTABLE_DIR)
}

/// Detailed log file written by the official Flowseal client itself.
pub fn official_log_path() -> PathBuf {
    data_dir().join("proxy.log")
}

pub fn official_log_dir() -> PathBuf {
    data_dir()
}

/// Reads the last `max_lines` lines of the official client log without
/// loading a potentially large file into memory at once.
pub fn read_official_log_tail(max_lines: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = official_log_path();
    let Ok(meta) = fs::metadata(&path) else {
        return Vec::new();
    };
    let len = meta.len();
    let start = len.saturating_sub(384 * 1024);
    let Ok(mut f) = fs::File::open(&path) else {
        return Vec::new();
    };
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    if lines.len() > max_lines {
        let skip = lines.len() - max_lines;
        lines.drain(..skip);
    }
    lines
}

/// Attempts to truncate the official client log (may fail while the client
/// keeps the file open). A missing log file is treated as already clear.
pub fn clear_official_log() -> Result<(), String> {
    let path = official_log_path();
    if !path.exists() {
        return Ok(());
    }
    fs::write(path, "").map_err(|_| "clear_failed".to_string())
}

pub fn manager_config_dir() -> PathBuf {
    appdata_root().join("tgproxy")
}

/// Shared Telegram-proxy settings. Stored outside the downloadable module so
/// the built-in native engine keeps working even when the official client is
/// not installed or has been removed.
pub fn config_path() -> PathBuf {
    manager_config_dir().join("config.json")
}

/// Config file read by the official portable tg-ws-proxy client.
pub fn official_config_path() -> PathBuf {
    data_dir().join("config.json")
}

fn native_active_marker_path() -> PathBuf {
    manager_config_dir().join("native-active.flag")
}

/// Remembers that the built-in native proxy was running when the application
/// exited, so it can be started automatically on the next launch.
pub fn mark_native_running(running: bool) {
    let path = native_active_marker_path();
    if running {
        let _ = fs::create_dir_all(manager_config_dir());
        let _ = core::write_atomic(&path, b"1");
    } else {
        let _ = fs::remove_file(path);
    }
}

/// Whether the native proxy was left running when the app last exited.
pub fn native_was_running() -> bool {
    native_active_marker_path().is_file()
}

pub fn backups_dir() -> PathBuf {
    component_dir().join("backups")
}

pub fn is_installed() -> bool {
    exe_path().is_file()
}

pub fn installed_info() -> Option<InstalledInfo> {
    let text = fs::read_to_string(meta_path()).ok()?;
    let meta = parse_kv(&text);
    let version = meta.get("version")?.trim().to_string();
    let sha256 = meta.get("sha256")?.trim().to_lowercase();
    if version.is_empty() || sha256.is_empty() {
        return None;
    }
    Some(InstalledInfo {
        version,
        sha256,
        asset: meta.get("asset").cloned().unwrap_or_else(|| ASSET_NAME.into()),
        installed_at: meta.get("installed_at").cloned().unwrap_or_default(),
        source_url: meta.get("source_url").cloned().unwrap_or_default(),
        release_url: meta.get("release_url").cloned().unwrap_or_default(),
    })
}

fn parse_kv(text: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn write_meta(info: &InstalledInfo) -> std::io::Result<()> {
    fs::create_dir_all(component_dir())?;
    let text = format!(
        "version={}\nsha256={}\nasset={}\ninstalled_at={}\nsource_url={}\nrelease_url={}\n",
        info.version,
        info.sha256,
        info.asset,
        info.installed_at,
        info.source_url,
        info.release_url
    );
    core::write_atomic(&meta_path(), text.as_bytes())
}

fn write_license() {
    let _ = fs::create_dir_all(component_dir());
    let _ = core::write_atomic(&license_path(), LICENSE_TEXT.as_bytes());
}

// ===================== data types =====================

#[derive(Clone, Debug)]
pub struct InstalledInfo {
    pub version: String,
    pub sha256: String,
    pub asset: String,
    pub installed_at: String,
    pub source_url: String,
    pub release_url: String,
}

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub version: String,
    pub release_url: String,
    pub asset_url: String,
    pub sha256: String,
}

#[derive(Clone, Debug)]
pub struct InstallOutcome {
    pub version: String,
    pub sha256: String,
    pub backup_path: Option<PathBuf>,
    pub was_running: bool,
    pub restarted: bool,
    // The new version failed to stay running and the previous backup was
    // restored automatically.
    pub rolled_back: bool,
    // Version that was installed before this operation (for reinstall text).
    pub previous_version: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RollbackOutcome {
    pub version: String,
    pub was_running: bool,
    pub restarted: bool,
}

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub version: String,
    pub sha256: String,
    pub saved_at: String,
    pub size: u64,
    pub release_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessStatus {
    Stopped,
    Running { pid: u32 },
    ExternalRunning { pid: u32, path: String },
}

#[derive(Clone, Debug)]
pub struct IntegrityReport {
    pub checked_at: String,
    pub version: String,
    pub expected_sha256: String,
    pub actual_sha256: String,
    pub status: String,
    pub note: String,
}

impl IntegrityReport {
    pub fn is_ok(&self) -> bool {
        self.status == "ok"
    }

    pub fn has_issues(&self) -> bool {
        !self.is_ok()
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(component_dir());
        let text = format!(
            "checked_at={}\nversion={}\nexpected_sha256={}\nactual_sha256={}\nstatus={}\nnote={}\n",
            self.checked_at,
            self.version,
            self.expected_sha256,
            self.actual_sha256,
            self.status,
            self.note.replace('\n', " ")
        );
        let _ = core::write_atomic(&integrity_path(), text.as_bytes());
    }

    pub fn load() -> Option<IntegrityReport> {
        let text = fs::read_to_string(integrity_path()).ok()?;
        let kv = parse_kv(&text);
        let status = kv.get("status")?.trim().to_string();
        if status.is_empty() {
            return None;
        }
        Some(IntegrityReport {
            checked_at: kv.get("checked_at").cloned().unwrap_or_default(),
            version: kv.get("version").cloned().unwrap_or_default(),
            expected_sha256: kv.get("expected_sha256").cloned().unwrap_or_default(),
            actual_sha256: kv.get("actual_sha256").cloned().unwrap_or_default(),
            status,
            note: kv.get("note").cloned().unwrap_or_default(),
        })
    }
}

pub fn clear_saved_integrity() {
    let _ = fs::remove_file(integrity_path());
}

// ===================== JSON (minimal, no dependencies) =====================

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn obj() -> Json {
        Json::Obj(Vec::new())
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn set(&mut self, key: &str, value: Json) {
        if let Json::Obj(items) = self {
            if let Some((_, v)) = items.iter_mut().find(|(k, _)| k == key) {
                *v = value;
            } else {
                items.push((key.to_string(), value));
            }
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => n.parse::<f64>().ok().filter(|v| v.is_finite()),
            _ => None,
        }
    }

    fn as_str_vec(&self) -> Option<Vec<String>> {
        match self {
            Json::Arr(items) => {
                let mut out = Vec::new();
                for item in items {
                    out.push(item.as_str()?.to_string());
                }
                Some(out)
            }
            _ => None,
        }
    }
}

struct JsonParser {
    chars: Vec<char>,
    pos: usize,
}

impl JsonParser {
    fn new(s: &str) -> Self {
        JsonParser {
            chars: s.chars().collect(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        match self.peek() {
            None => Err("eof".into()),
            Some('{') => self.parse_obj(),
            Some('[') => self.parse_arr(),
            Some('"') => self.parse_string().map(Json::Str),
            Some('t') => {
                self.expect_word("true")?;
                Ok(Json::Bool(true))
            }
            Some('f') => {
                self.expect_word("false")?;
                Ok(Json::Bool(false))
            }
            Some('n') => {
                self.expect_word("null")?;
                Ok(Json::Null)
            }
            Some(c) if c == '-' || c.is_ascii_digit() => self.parse_number(),
            Some(c) => Err(format!("unexpected char {c}")),
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<(), String> {
        for expected in word.chars() {
            if self.chars.get(self.pos).copied() != Some(expected) {
                return Err("invalid literal".into());
            }
            self.pos += 1;
        }
        Ok(())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.chars.get(self.pos).copied() != Some('"') {
            return Err("string expected".into());
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(c) = self.chars.get(self.pos).copied() {
            self.pos += 1;
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let esc = self.chars.get(self.pos).copied().ok_or("escape eof")?;
                    self.pos += 1;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let hex: String = self
                                .chars
                                .get(self.pos..self.pos + 4)
                                .ok_or("bad unicode escape")?
                                .iter()
                                .collect();
                            self.pos += 4;
                            let mut code = u32::from_str_radix(&hex, 16)
                                .map_err(|_| "bad unicode escape")?;
                            // Surrogate pair.
                            if (0xD800..=0xDBFF).contains(&code)
                                && self.chars.get(self.pos).copied() == Some('\\')
                                && self.chars.get(self.pos + 1).copied() == Some('u')
                            {
                                let hex2: String = self
                                    .chars
                                    .get(self.pos + 2..self.pos + 6)
                                    .ok_or("bad unicode escape")?
                                    .iter()
                                    .collect();
                                let low = u32::from_str_radix(&hex2, 16)
                                    .map_err(|_| "bad unicode escape")?;
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    self.pos += 6;
                                    code = 0x10000
                                        + ((code - 0xD800) << 10)
                                        + (low - 0xDC00);
                                }
                            }
                            out.push(char::from_u32(code).ok_or("bad unicode")?);
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                c => out.push(c),
            }
        }
        Err("unterminated string".into())
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.chars.get(self.pos).copied() == Some('-') {
            self.pos += 1;
        }
        let mut has_digit = false;
        while let Some(c) = self.chars.get(self.pos).copied() {
            if c.is_ascii_digit() {
                has_digit = true;
                self.pos += 1;
            } else if matches!(c, '.' | 'e' | 'E' | '+' | '-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if !has_digit {
            return Err("bad number".into());
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        if s.parse::<f64>().is_err() {
            return Err("bad number".into());
        }
        Ok(Json::Num(s))
    }

    fn parse_arr(&mut self) -> Result<Json, String> {
        self.pos += 1; // [
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Some(']') => {
                    self.pos += 1;
                    return Ok(Json::Arr(out));
                }
                None => return Err("unterminated array".into()),
                _ => {
                    let v = self.parse_value()?;
                    out.push(v);
                    match self.peek() {
                        Some(',') => {
                            self.pos += 1;
                        }
                        Some(']') => {}
                        _ => return Err("array separator expected".into()),
                    }
                }
            }
        }
    }

    fn parse_obj(&mut self) -> Result<Json, String> {
        self.pos += 1; // {
        let mut out: Vec<(String, Json)> = Vec::new();
        loop {
            match self.peek() {
                Some('}') => {
                    self.pos += 1;
                    return Ok(Json::Obj(out));
                }
                None => return Err("unterminated object".into()),
                _ => {
                    let key = self.parse_string()?;
                    if self.peek() != Some(':') {
                        return Err("colon expected".into());
                    }
                    self.pos += 1;
                    let v = self.parse_value()?;
                    if let Some((_, old)) = out.iter_mut().find(|(k, _)| k == &key) {
                        *old = v;
                    } else {
                        out.push((key, v));
                    }
                    match self.peek() {
                        Some(',') => {
                            self.pos += 1;
                        }
                        Some('}') => {}
                        _ => return Err("object separator expected".into()),
                    }
                }
            }
        }
    }
}

pub fn parse_json(s: &str) -> Result<Json, String> {
    let s = s.trim_start_matches('\u{feff}');
    let mut p = JsonParser::new(s);
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.chars.len() {
        return Err("trailing data".into());
    }
    Ok(v)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_write(v: &Json, out: &mut String, indent: usize) {
    let pad = "  ".repeat(indent);
    let pad_in = "  ".repeat(indent + 1);
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(n),
        Json::Str(s) => out.push_str(&json_escape(s)),
        Json::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
            } else {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&pad_in);
                    json_write(item, out, indent + 1);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str(&pad);
                out.push(']');
            }
        }
        Json::Obj(items) => {
            if items.is_empty() {
                out.push_str("{}");
            } else {
                out.push_str("{\n");
                for (i, (k, item)) in items.iter().enumerate() {
                    out.push_str(&pad_in);
                    out.push_str(&json_escape(k));
                    out.push_str(": ");
                    json_write(item, out, indent + 1);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str(&pad);
                out.push('}');
            }
        }
    }
}

pub fn json_to_string(v: &Json) -> String {
    let mut out = String::new();
    json_write(v, &mut out, 0);
    out.push('\n');
    out
}

// ===================== config =====================

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigValues {
    pub host: String,
    pub port: u16,
    pub secret: String,
    pub dc_ip: Vec<String>,
    pub cfproxy: bool,
    pub h2: bool,
    pub cfproxy_user_domain_enabled: bool,
    pub cfproxy_user_domain: Vec<String>,
    pub cfproxy_worker_enabled: bool,
    pub cfproxy_worker_domain: Vec<String>,
    pub buf_kb: u32,
    pub pool_size: u32,
    pub log_max_mb: f64,
    pub force_test_dc: bool,
    pub no_secure: bool,
    pub verbose: bool,
}

impl ConfigValues {
    pub fn defaults(lang: &str) -> ConfigValues {
        let _ = lang;
        ConfigValues {
            host: "127.0.0.1".into(),
            port: 1443,
            secret: gen_secret(),
            dc_ip: vec![
                "2:149.154.167.220".into(),
                "4:149.154.167.220".into(),
            ],
            cfproxy: true,
            h2: true,
            cfproxy_user_domain_enabled: false,
            cfproxy_user_domain: Vec::new(),
            cfproxy_worker_enabled: false,
            cfproxy_worker_domain: Vec::new(),
            buf_kb: 256,
            pool_size: 4,
            log_max_mb: 5.0,
            force_test_dc: false,
            no_secure: false,
            verbose: false,
        }
    }
}

fn read_str(root: &Json, key: &str, default: &str) -> String {
    root.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default.to_string())
}

fn read_bool(root: &Json, key: &str, default: bool) -> bool {
    root.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn read_u32(root: &Json, key: &str, default: u32) -> u32 {
    root.get(key)
        .and_then(|v| v.as_f64())
        .filter(|n| *n >= 0.0 && *n <= u32::MAX as f64)
        .map(|n| n as u32)
        .unwrap_or(default)
}

pub fn coerce_domains(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let key = item.to_lowercase();
        if seen.insert(key) {
            out.push(item.to_string());
        }
    }
    out
}

pub fn format_domains(items: &[String]) -> String {
    items.join("\n")
}

pub fn parse_dc_ip_lines(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Some((dc_s, ip_s)) = line.split_once(':') else {
            return Err(line.to_string());
        };
        let dc = dc_s
            .trim()
            .parse::<i32>()
            .map_err(|_| line.to_string())?;
        if dc <= 0 {
            return Err(line.to_string());
        }
        let ip = ip_s
            .trim()
            .parse::<Ipv4Addr>()
            .map_err(|_| line.to_string())?;
        out.push(format!("{dc}:{ip}"));
    }
    if out.is_empty() {
        return Err(String::new());
    }
    Ok(out)
}

pub fn format_dc_ip(lines: &[String]) -> String {
    lines.join("\n")
}

pub fn is_valid_secret(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn config_values_from_json(root: &Json, defaults: &ConfigValues) -> ConfigValues {
    let mut out = defaults.clone();
    out.host = read_str(root, "host", &defaults.host);
    if out.host.trim().is_empty() {
        out.host = defaults.host.clone();
    }
    let port_n = root
        .get("port")
        .and_then(|v| v.as_f64())
        .unwrap_or(defaults.port as f64) as i64;
    out.port = if (1..=65535).contains(&port_n) {
        port_n as u16
    } else {
        defaults.port
    };
    let secret = read_str(root, "secret", "");
    if is_valid_secret(secret.trim()) {
        out.secret = secret.trim().to_string();
    }
    if let Some(list) = root.get("dc_ip").and_then(|v| v.as_str_vec()) {
        let filtered: Vec<String> = list
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !filtered.is_empty() {
            out.dc_ip = filtered;
        }
    }
    out.cfproxy = read_bool(root, "cfproxy", defaults.cfproxy);
    out.h2 = read_bool(root, "h2", defaults.h2);
    out.cfproxy_user_domain_enabled = read_bool(
        root,
        "cfproxy_user_domain_enabled",
        defaults.cfproxy_user_domain_enabled,
    );
    out.cfproxy_user_domain = root
        .get("cfproxy_user_domain")
        .and_then(|v| v.as_str_vec())
        .map(coerce_domains_from_vec)
        .unwrap_or_default();
    out.cfproxy_worker_enabled = read_bool(
        root,
        "cfproxy_worker_enabled",
        defaults.cfproxy_worker_enabled,
    );
    out.cfproxy_worker_domain = root
        .get("cfproxy_worker_domain")
        .and_then(|v| v.as_str_vec())
        .map(coerce_domains_from_vec)
        .unwrap_or_default();
    out.buf_kb = read_u32(root, "buf_kb", defaults.buf_kb);
    out.pool_size = read_u32(root, "pool_size", defaults.pool_size);
    out.log_max_mb = root
        .get("log_max_mb")
        .and_then(|v| v.as_f64())
        .filter(|n| *n >= 0.0)
        .unwrap_or(defaults.log_max_mb);
    out.force_test_dc = read_bool(root, "force_test_dc", defaults.force_test_dc);
    out.no_secure = read_bool(root, "no_secure", defaults.no_secure);
    out.verbose = read_bool(root, "verbose", defaults.verbose);
    out
}

fn coerce_domains_from_vec(list: Vec<String>) -> Vec<String> {
    coerce_domains(&list.join(" "))
}

/// Loads config values. Returns `(values, valid)`: `valid` is false only when
/// an existing `config.json` could not be parsed.
pub fn load_config_values(lang: &str) -> (ConfigValues, bool) {
    let defaults = ConfigValues::defaults(lang);
    let path = if config_path().is_file() {
        config_path()
    } else if official_config_path().is_file() {
        // Migrate settings saved by the stage-1 module layout.
        official_config_path()
    } else {
        // First access without a saved config: persist the generated defaults
        // once. Otherwise every call would create a new random secret, so the
        // Settings form, Connection tab and tg://proxy link would disagree.
        let _ = save_config_values(&defaults, lang);
        return (defaults, true);
    };
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return (defaults, true),
    };
    match parse_json(&text) {
        Ok(root) if matches!(root, Json::Obj(_)) => {
            let values = config_values_from_json(&root, &defaults);
            (values, true)
        }
        _ => (defaults, false),
    }
}

pub fn save_config_values(v: &ConfigValues, lang: &str) -> Result<(), String> {
    fs::create_dir_all(manager_config_dir()).map_err(|e| format!("config_dir: {e}"))?;
    let path = config_path();
    let mut root = fs::read_to_string(&path)
        .ok()
        .or_else(|| fs::read_to_string(official_config_path()).ok())
        .and_then(|t| parse_json(&t).ok())
        .filter(|j| matches!(j, Json::Obj(_)))
        .unwrap_or_else(Json::obj);
    if !matches!(root, Json::Obj(_)) {
        root = Json::obj();
    }
    root.set("host", Json::Str(v.host.clone()));
    root.set("port", Json::Num(v.port.to_string()));
    root.set("secret", Json::Str(v.secret.clone()));
    root.set(
        "dc_ip",
        Json::Arr(v.dc_ip.iter().cloned().map(Json::Str).collect()),
    );
    root.set("verbose", Json::Bool(v.verbose));
    root.set("buf_kb", Json::Num(v.buf_kb.to_string()));
    root.set("pool_size", Json::Num(v.pool_size.to_string()));
    let log_mb = if v.log_max_mb.is_finite() && v.log_max_mb >= 0.0 {
        v.log_max_mb
    } else {
        5.0
    };
    let log_s = if (log_mb - log_mb.round()).abs() < 1e-9 {
        format!("{}", log_mb.round() as i64)
    } else {
        format!("{log_mb}")
    };
    root.set("log_max_mb", Json::Num(log_s));
    // The manager owns updates (with checksum, backup and rollback), so the
    // tray client's own update check is kept off.
    root.set("check_updates", Json::Bool(false));
    root.set("cfproxy", Json::Bool(v.cfproxy));
    root.set("h2", Json::Bool(v.h2));
    root.set(
        "cfproxy_user_domain_enabled",
        Json::Bool(v.cfproxy_user_domain_enabled),
    );
    root.set(
        "cfproxy_user_domain",
        Json::Arr(
            v.cfproxy_user_domain
                .iter()
                .cloned()
                .map(Json::Str)
                .collect(),
        ),
    );
    root.set(
        "cfproxy_worker_enabled",
        Json::Bool(v.cfproxy_worker_enabled),
    );
    root.set(
        "cfproxy_worker_domain",
        Json::Arr(
            v.cfproxy_worker_domain
                .iter()
                .cloned()
                .map(Json::Str)
                .collect(),
        ),
    );
    root.set("force_test_dc", Json::Bool(v.force_test_dc));
    root.set("no_secure", Json::Bool(v.no_secure));
    if root.get("appearance").is_none() {
        root.set("appearance", Json::Str("auto".into()));
    }
    root.set("language", Json::Str(lang.to_string()));
    if root.get("autostart").is_none() {
        root.set("autostart", Json::Bool(false));
    }
    let text = json_to_string(&root);
    core::write_atomic(&path, text.as_bytes()).map_err(|e| format!("config_write: {e}"))?;
    // Keep the official client's portable config in sync when it is installed.
    if is_installed() && data_dir().is_dir() {
        let _ = core::write_atomic(&official_config_path(), text.as_bytes());
    }
    Ok(())
}

/// Creates/updates only the manager-owned shared config (no module files).
pub fn ensure_manager_config(lang: &str) -> Result<ConfigValues, String> {
    fs::create_dir_all(manager_config_dir()).map_err(|e| format!("config_dir: {e}"))?;
    let path = config_path();
    let (v, valid) = load_config_values(lang);
    if !valid && path.is_file() {
        let _ = fs::rename(
            &path,
            manager_config_dir().join(format!(
                "config.bad-{}.json",
                core::now_string().replace([':', ' '], "-")
            )),
        );
    }
    save_config_values(&v, lang)?;
    Ok(v)
}

/// Creates/updates the shared config and copies it into the official client's
/// portable folder, plus first-run markers so it starts without setup dialogs.
pub fn ensure_official_config(lang: &str) -> Result<ConfigValues, String> {
    let v = ensure_manager_config(lang)?;
    fs::create_dir_all(data_dir()).map_err(|e| format!("config_dir: {e}"))?;
    if let Ok(text) = fs::read_to_string(config_path()) {
        let _ = core::write_atomic(&official_config_path(), text.as_bytes());
    }
    ensure_markers();
    Ok(v)
}

pub fn ensure_markers() {
    let _ = fs::create_dir_all(data_dir());
    let _ = core::write_atomic(&data_dir().join(".first_run_done_mtproto"), b"");
    let _ = core::write_atomic(&data_dir().join(".ipv6_warned"), b"");
}

fn config_values_at_path(path: &Path, lang: &str) -> Option<ConfigValues> {
    let text = fs::read_to_string(path).ok()?;
    let root = parse_json(&text).ok()?;
    if !matches!(root, Json::Obj(_)) {
        return None;
    }
    let defaults = ConfigValues::defaults(lang);
    Some(config_values_from_json(&root, &defaults))
}

fn validate_config_values(v: &ConfigValues) -> bool {
    if v.host.trim().parse::<Ipv4Addr>().is_err() || v.port == 0 {
        return false;
    }
    if !is_valid_secret(v.secret.trim()) {
        return false;
    }
    parse_dc_ip_lines(&format_dc_ip(&v.dc_ip)).is_ok()
}

/// Finds a config of another (separaty installed) tg-ws-proxy — portable next
/// to a detected process or the standard `%APPDATA%\TgWsProxy\config.json` —
/// whose settings differ from the manager's shared settings.
pub fn discover_external_config(lang: &str) -> Option<(PathBuf, ConfigValues)> {
    let current = load_config_values(lang).0;
    let own_manager = normalize_path(&config_path().to_string_lossy());
    let own_official = normalize_path(&official_config_path().to_string_lossy());
    let mut candidates: Vec<PathBuf> = Vec::new();
    let (_, external) = process_pids();
    for (_, path) in external {
        if path.is_empty() {
            continue;
        }
        if let Some(dir) = Path::new(&path).parent() {
            candidates.push(dir.join(PORTABLE_DIR).join("config.json"));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(
            PathBuf::from(appdata)
                .join("TgWsProxy")
                .join("config.json"),
        );
    }
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let norm = normalize_path(&path.to_string_lossy());
        if norm == own_manager || norm == own_official {
            continue;
        }
        if let Some(values) = config_values_at_path(&path, lang) {
            if validate_config_values(&values) && values != current {
                return Some((path, values));
            }
        }
    }
    None
}

/// Loads and validates a config file for import. The source file is not
/// modified.
pub fn load_config_file(path: &Path, lang: &str) -> Result<ConfigValues, String> {
    let values = config_values_at_path(path, lang).ok_or_else(|| "config_invalid".to_string())?;
    if !validate_config_values(&values) {
        return Err("config_invalid".into());
    }
    Ok(values)
}

fn failed_update_path() -> PathBuf {
    manager_config_dir().join("failed-update.txt")
}

pub fn failed_update_version() -> Option<String> {
    let text = fs::read_to_string(failed_update_path()).ok()?;
    let v = text.trim().to_string();
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

pub fn set_failed_update_version(version: &str) {
    let _ = fs::create_dir_all(manager_config_dir());
    let _ = core::write_atomic(&failed_update_path(), version.trim().as_bytes());
}

pub fn clear_failed_update_version() {
    let _ = fs::remove_file(failed_update_path());
}

/// Removes the upstream self-update preference without touching other keys.
pub fn disable_upstream_updates() {
    let path = official_config_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut root) = parse_json(&text) else {
        return;
    };
    if !matches!(root, Json::Obj(_)) {
        return;
    }
    if root.get("check_updates").and_then(|v| v.as_bool()) == Some(false) {
        return;
    }
    root.set("check_updates", Json::Bool(false));
    let _ = core::write_atomic(&path, json_to_string(&root).as_bytes());
}

// ===================== random / link =====================

#[link(name = "advapi32")]
extern "system" {
    fn SystemFunction036(buffer: *mut u8, len: u32) -> u8;
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    let ok = unsafe { SystemFunction036(buf.as_mut_ptr(), len as u32) };
    if ok != 0 {
        return buf;
    }
    // Extremely unlikely fallback: hash time/pid/stack entropy.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = format!("{now}-{}-{:p}", std::process::id(), &buf);
    let hex = core::sha256_hex(seed.as_bytes());
    hex.into_bytes()[..len.min(64)].to_vec()
}

pub fn gen_secret() -> String {
    let bytes = random_bytes(16);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn local_link_host(host: &str) -> String {
    if host == "0.0.0.0" {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("8.8.8.8:80").is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    return addr.ip().to_string();
                }
            }
        }
        return "127.0.0.1".into();
    }
    host.to_string()
}

pub fn proxy_link(v: &ConfigValues) -> String {
    format!(
        "tg://proxy?server={}&port={}&secret=dd{}",
        local_link_host(&v.host),
        v.port,
        v.secret.to_lowercase()
    )
}

// ===================== GitHub release / download =====================

fn parse_release_json(text: &str) -> Result<ReleaseInfo, String> {
    let root = parse_json(text).map_err(|_| "release_invalid".to_string())?;
    let tag = root
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "release_invalid".to_string())?
        .trim()
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() {
        return Err("release_invalid".into());
    }
    let release_url = root
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(RELEASES_URL)
        .to_string();
    let assets = match root.get("assets") {
        Some(Json::Arr(items)) => items,
        _ => return Err("release_invalid".into()),
    };
    let mut asset = None;
    for item in assets {
        if item.get("name").and_then(|v| v.as_str()) == Some(ASSET_NAME) {
            asset = Some(item);
            break;
        }
    }
    let asset = asset.ok_or_else(|| "asset_missing".to_string())?;
    let asset_url = asset
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "asset_missing".to_string())?
        .to_string();
    let digest = asset.get("digest").and_then(|v| v.as_str()).unwrap_or("");
    let sha256 = digest
        .strip_prefix("sha256:")
        .or_else(|| digest.strip_prefix("SHA256:"))
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| "checksum_missing".to_string())?;
    Ok(ReleaseInfo {
        version,
        release_url,
        asset_url,
        sha256,
    })
}

pub fn fetch_latest() -> Result<ReleaseInfo, String> {
    let (code, out) = core::capture(
        "curl.exe",
        &[
            "-s",
            "-L",
            "--fail",
            "--max-time",
            "20",
            "-H",
            "User-Agent: ZapretDeck",
            "-H",
            "Accept: application/vnd.github+json",
            RELEASES_LATEST_API,
        ],
        Path::new("."),
    );
    if code != 0 {
        return Err("github_unreachable".into());
    }
    parse_release_json(&out)
}

/// Downloads the release executable with real byte progress, then verifies
/// its SHA-256. Stage tokens: "download", "verify".
fn download_release_with_progress(
    release: &ReleaseInfo,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    if release.sha256.len() != 64
        || !release.sha256.chars().all(|c| c.is_ascii_hexdigit())
    {
        return Err("checksum_missing".into());
    }
    fs::create_dir_all(component_dir()).map_err(|e| format!("dir: {e}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = component_dir().join(format!(
        "download-{}-{stamp}.tmp",
        std::process::id()
    ));
    on_stage("download", None);
    let mut on_download = |frac: Option<f32>| on_stage("download", frac);
    if let Err(err) = core::download_file_with_progress(
        &release.asset_url,
        &temp,
        &component_dir(),
        Some("ZapretDeck"),
        240,
        2,
        &mut on_download,
        cancel,
    ) {
        let _ = fs::remove_file(&temp);
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        return Err(match err {
            core::NetError::GithubUnavailable => "github_unreachable".into(),
            core::NetError::Failed => "download_failed".into(),
        });
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&temp);
        return Err("cancelled".into());
    }
    on_stage("verify", None);
    let bytes = fs::read(&temp).map_err(|_| {
        let _ = fs::remove_file(&temp);
        "download_failed".to_string()
    })?;
    let actual = core::sha256_hex(&bytes);
    if actual != release.sha256.to_lowercase() {
        let _ = fs::remove_file(&temp);
        return Err("checksum_mismatch".into());
    }
    Ok(temp)
}

// ===================== process management =====================

type Handle = *mut c_void;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        buf: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn TerminateProcess(process: Handle, exit_code: u32) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(handle: Handle) -> *mut c_void;
    fn GlobalUnlock(handle: Handle) -> i32;
    fn GlobalFree(handle: Handle) -> Handle;
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: Handle) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: Handle) -> Handle;
    fn CloseClipboard() -> i32;
}

pub fn copy_to_clipboard(text: &str) -> bool {
    let w = wide(text);
    let bytes = w.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let _ = EmptyClipboard();
        let mem = GlobalAlloc(0x0002, bytes);
        if mem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(mem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(mem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(w.as_ptr(), ptr, w.len());
        let _ = GlobalUnlock(mem);
        let ok = !SetClipboardData(13, mem).is_null();
        if !ok {
            let _ = GlobalFree(mem);
        }
        let _ = CloseClipboard();
        ok
    }
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: Handle,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> Handle;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn process_image(pid: u32) -> Option<String> {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

fn normalize_path(p: &str) -> String {
    p.trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .to_lowercase()
}

fn process_pids() -> (Vec<(u32, String)>, Vec<(u32, String)>) {
    let managed_path = normalize_path(&exe_path().to_string_lossy());
    let mut managed: Vec<(u32, String)> = Vec::new();
    let mut external: Vec<(u32, String)> = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0);
        if snap.is_null() || snap == (-1isize) as Handle {
            return (managed, external);
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let name = wide_to_string(&entry.sz_exe_file).to_lowercase();
                if name.contains("tgwsproxy") && name.ends_with(".exe") {
                    let pid = entry.th32_process_id;
                    if let Some(path) = process_image(pid) {
                        if normalize_path(&path) == managed_path {
                            if !managed.iter().any(|(p, _)| *p == pid) {
                                managed.push((pid, path));
                            }
                        } else if !external.iter().any(|(p, _)| *p == pid) {
                            external.push((pid, path));
                        }
                    } else if !managed.iter().any(|(p, _)| *p == pid)
                        && !external.iter().any(|(p, _)| *p == pid)
                    {
                        // Could not read the image path; still report an
                        // unknown tgws process.
                        external.push((pid, String::new()));
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    (managed, external)
}

pub fn status() -> ProcessStatus {
    let (managed, external) = process_pids();
    if let Some((pid, _)) = managed.first() {
        ProcessStatus::Running { pid: *pid }
    } else if let Some((pid, path)) = external.first() {
        ProcessStatus::ExternalRunning {
            pid: *pid,
            path: path.clone(),
        }
    } else {
        ProcessStatus::Stopped
    }
}

fn terminate_pid(pid: u32) -> bool {
    const PROCESS_TERMINATE: u32 = 0x0001;
    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        return false;
    }
    let ok = unsafe { TerminateProcess(h, 1) };
    unsafe {
        WaitForSingleObject(h, 3000);
        CloseHandle(h);
    }
    ok != 0
}

pub fn stop_proxy() -> Result<(), String> {
    for _ in 0..4 {
        let (managed, _) = process_pids();
        if managed.is_empty() {
            return Ok(());
        }
        for (pid, _) in &managed {
            terminate_pid(*pid);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let (managed, _) = process_pids();
    if managed.is_empty() {
        Ok(())
    } else {
        Err("stop_failed".into())
    }
}

/// Stops every discovered TgWsProxy process, including a separately installed
/// copy outside the manager's component folder. Only called after an explicit
/// user confirmation.
pub fn stop_external() -> Result<(), String> {
    for _ in 0..4 {
        let (_, external) = process_pids();
        if external.is_empty() {
            return Ok(());
        }
        for (pid, _) in &external {
            terminate_pid(*pid);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let (_, external) = process_pids();
    if external.is_empty() {
        Ok(())
    } else {
        Err("stop_failed".into())
    }
}

pub fn external_processes() -> Vec<(u32, String)> {
    process_pids().1
}

/// Finds the process listening on a local TCP port (used to explain port
/// conflicts when starting either engine).
pub fn port_owner(port: u16) -> Option<(u32, String)> {
    let (code, out) = core::capture("netstat.exe", &["-ano", "-p", "tcp"], Path::new("."));
    if code != 0 {
        return None;
    }
    let suffix = format!(":{port}");
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[1].ends_with(&suffix) {
            continue;
        }
        let state = cols[3].to_uppercase();
        let foreign_zero = cols[2].ends_with(":0");
        if !(state.contains("LISTEN") || foreign_zero) {
            continue;
        }
        if let Ok(pid) = cols[cols.len() - 1].parse::<u32>() {
            let path = process_image(pid).unwrap_or_default();
            return Some((pid, path));
        }
    }
    None
}

fn port_busy(host: &str, port: u16) -> bool {
    let Ok(ip) = host.parse::<Ipv4Addr>() else {
        return false;
    };
    let addr = SocketAddr::from((ip, port));
    TcpListener::bind(addr).is_err()
}

pub fn is_port_in_use(host: &str, port: u16) -> bool {
    port_busy(host, port)
}

pub fn start_proxy(lang: &str) -> Result<(), String> {
    if !is_installed() {
        return Err("not_installed".into());
    }
    match status() {
        ProcessStatus::Running { .. } => return Ok(()),
        ProcessStatus::ExternalRunning { .. } => return Err("external_running".into()),
        ProcessStatus::Stopped => {}
    }
    let (v, _) = load_config_values(lang);
    if port_busy(&v.host, v.port) {
        return Err("port_busy".into());
    }
    ensure_official_config(lang)?;
    disable_upstream_updates();
    ensure_markers();
    let exe = exe_path();
    let dir = component_dir();
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn().map_err(|_| "start_failed".to_string())?;
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(200));
        if matches!(status(), ProcessStatus::Running { .. }) {
            return Ok(());
        }
    }
    Err("start_failed".into())
}

pub fn restart_proxy(lang: &str) -> Result<(), String> {
    stop_proxy()?;
    start_proxy(lang)
}

/// Stops the manager-owned copy. Safe to call during app data cleanup.
pub fn stop_managed_process() {
    let _ = stop_proxy();
}

// ===================== backups =====================

fn sanitize_version(v: &str) -> String {
    let cleaned: String = v
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if cleaned.is_empty() {
        "unknown".into()
    } else {
        cleaned
    }
}

fn backup_sidecar(path: &Path) -> PathBuf {
    path.with_extension("ini")
}

fn read_backup_info(path: &Path) -> Option<BackupInfo> {
    let side = backup_sidecar(path);
    let text = fs::read_to_string(side).ok()?;
    let kv = parse_kv(&text);
    let version = kv.get("version")?.trim().to_string();
    let sha256 = kv.get("sha256")?.trim().to_lowercase();
    if version.is_empty()
        || sha256.len() != 64
        || !sha256.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some(BackupInfo {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        path: path.to_path_buf(),
        version,
        sha256,
        saved_at: kv.get("saved_at").cloned().unwrap_or_default(),
        size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        release_url: kv.get("release_url").cloned().unwrap_or_default(),
    })
}

fn backup_current() -> Result<Option<BackupInfo>, String> {
    let exe = exe_path();
    if !exe.is_file() {
        return Ok(None);
    }
    let current_meta = installed_info();
    let Some(current_meta) = current_meta else {
        // No trusted manifest: do not present an unknown/modified file as a
        // "working version" in the rollback list.
        return Ok(None);
    };
    let bytes = fs::read(&exe).map_err(|_| "backup_failed".to_string())?;
    let sha = core::sha256_hex(&bytes);
    if sha != current_meta.sha256.to_lowercase() {
        return Ok(None);
    }
    fs::create_dir_all(backups_dir()).map_err(|_| "backup_failed".to_string())?;
    let version = current_meta.version.clone();
    let now = core::now_string();
    let stamp = now.replace([':', ' '], "-");
    let mut base = format!(
        "TgWsProxy_windows-v{}-{stamp}",
        sanitize_version(&version)
    );
    let mut path = backups_dir().join(format!("{base}.exe"));
    let mut n = 2;
    while path.exists() {
        base = format!(
            "TgWsProxy_windows-v{}-{stamp}-{n}",
            sanitize_version(&version)
        );
        path = backups_dir().join(format!("{base}.exe"));
        n += 1;
    }
    core::write_atomic(&path, &bytes).map_err(|_| "backup_failed".to_string())?;
    let side = backup_sidecar(&path);
    let release_url = current_meta.release_url.clone();
    let _ = core::write_atomic(
        &side,
        format!(
            "version={}\nsha256={}\nsaved_at={}\nrelease_url={}\n",
            version, sha, now, release_url
        )
        .as_bytes(),
    );
    prune_backups();
    Ok(Some(BackupInfo {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        path,
        version,
        sha256: sha,
        saved_at: now,
        size: bytes.len() as u64,
        release_url,
    }))
}

fn prune_backups() {
    let dir = backups_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let mut entries: Vec<(String, String, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .map(|x| x.eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
        })
        .map(|p| {
            let info = read_backup_info(&p);
            let saved = info
                .as_ref()
                .map(|i| i.saved_at.clone())
                .unwrap_or_default();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            (saved, name, p)
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let keep = core::Settings::load().tgproxy_keep_backups.clamp(1, 10) as usize;
    for (_, _, old) in entries.into_iter().skip(keep) {
        let _ = fs::remove_file(&old);
        let _ = fs::remove_file(backup_sidecar(&old));
    }
}

/// Removes backups beyond the current `tgproxy_keep_backups` setting.
pub fn enforce_backup_limit() {
    prune_backups();
}

pub fn delete_backup(path: &Path) -> Result<(), String> {
    let dir = backups_dir();
    let is_backup_exe = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
        && path.starts_with(&dir);
    if !is_backup_exe {
        return Err("backup_invalid".into());
    }
    if path.exists() {
        fs::remove_file(path).map_err(|_| "backup_delete_failed".to_string())?;
    }
    let side = backup_sidecar(path);
    if side.exists() {
        fs::remove_file(side).map_err(|_| "backup_delete_failed".to_string())?;
    }
    Ok(())
}

pub fn list_backups() -> Vec<BackupInfo> {
    let dir = backups_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<BackupInfo> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .map(|x| x.eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
        })
        .filter_map(|p| read_backup_info(&p))
        .collect();
    out.sort_by(|a, b| {
        b.saved_at
            .cmp(&a.saved_at)
            .then_with(|| b.file_name.cmp(&a.file_name))
    });
    out
}

// ===================== integrity =====================

pub fn check_integrity() -> Result<IntegrityReport, String> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    check_integrity_with_progress(&mut noop)
}

pub fn check_integrity_with_progress(
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<IntegrityReport, String> {
    on_stage("integrity", None);
    let now = core::now_string();
    let exe = exe_path();
    let meta = installed_info();
    let exe_exists = exe.is_file();
    let actual = if exe_exists {
        fs::read(&exe)
            .map(|b| core::sha256_hex(&b))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let expected = meta.as_ref().map(|m| m.sha256.clone()).unwrap_or_default();
    let version = meta.as_ref().map(|m| m.version.clone()).unwrap_or_default();
    let status = match (exe_exists, &meta) {
        (false, None) => "missing",
        (false, Some(_)) => "missing_exe",
        (true, None) => "missing_meta",
        (true, Some(_)) => {
            if actual.is_empty() {
                "unreadable"
            } else if actual != expected {
                "modified"
            } else {
                "ok"
            }
        }
    };
    let report = IntegrityReport {
        checked_at: now,
        version,
        expected_sha256: expected,
        actual_sha256: actual,
        status: status.to_string(),
        note: String::new(),
    };
    report.save();
    Ok(report)
}

// ===================== install / update / rollback / remove =====================

pub fn install_release(release: &ReleaseInfo, lang: &str) -> Result<InstallOutcome, String> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    let cancel = AtomicBool::new(false);
    install_release_with_progress(release, lang, &mut noop, &cancel)
}

pub fn install_release_with_progress(
    release: &ReleaseInfo,
    lang: &str,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
    cancel: &AtomicBool,
) -> Result<InstallOutcome, String> {
    let temp = download_release_with_progress(release, on_stage, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&temp);
        return Err("cancelled".into());
    }
    let result = install_from_temp(release, &temp, lang, on_stage);
    let _ = fs::remove_file(&temp);
    result
}

fn install_from_temp(
    release: &ReleaseInfo,
    temp: &Path,
    lang: &str,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<InstallOutcome, String> {
    on_stage("install", None);
    let exe = exe_path();
    let was_running = matches!(status(), ProcessStatus::Running { .. });
    let previous_version = installed_info().map(|m| m.version);
    if was_running {
        stop_proxy()?;
    }
    let backup_path = if exe.is_file() {
        backup_current()?.map(|b| b.path)
    } else {
        None
    };
    let old = component_dir().join("TgWsProxy_windows.exe.old");
    let _ = fs::remove_file(&old);
    if exe.is_file() {
        fs::rename(&exe, &old).map_err(|_| "replace_failed".to_string())?;
    }
    if let Err(e) = fs::rename(temp, &exe) {
        if old.is_file() {
            let _ = fs::rename(&old, &exe);
        }
        let _ = e;
        return Err("replace_failed".into());
    }
    let _ = fs::remove_file(&old);

    let info = InstalledInfo {
        version: release.version.clone(),
        sha256: release.sha256.to_lowercase(),
        asset: ASSET_NAME.to_string(),
        installed_at: core::now_string(),
        source_url: release.asset_url.clone(),
        release_url: release.release_url.clone(),
    };
    if write_meta(&info).is_err() {
        let mut restored = false;
        if let Some(bp) = backup_path.as_deref() {
            if let Some(binfo) = read_backup_info(bp) {
                if let Ok(bytes) = fs::read(bp) {
                    if restore_backup_bytes(&binfo, &bytes, lang).is_ok() {
                        restored = true;
                    }
                }
            }
        }
        if restored && was_running {
            let _ = start_proxy(lang);
        }
        return Err("meta_write_failed".into());
    }
    write_license();
    let _ = ensure_official_config(lang);
    disable_upstream_updates();
    clear_saved_integrity();
    let _ = check_integrity();

    let mut restarted = false;
    let mut rolled_back = false;
    let mut final_version = release.version.clone();
    let mut final_sha = release.sha256.to_lowercase();
    if was_running {
        on_stage("restart", None);
        if start_proxy(lang).is_ok() {
            std::thread::sleep(Duration::from_millis(900));
            restarted = matches!(status(), ProcessStatus::Running { .. });
        }
        if !restarted {
            // The new version did not stay running: restore the previous
            // working version automatically.
            on_stage("rollback", None);
            if let Some(bp) = backup_path.as_deref() {
                if let Some(binfo) = read_backup_info(bp) {
                    if let Ok(bytes) = fs::read(bp) {
                        if restore_backup_bytes(&binfo, &bytes, lang).is_ok() {
                            rolled_back = true;
                            final_version = binfo.version.clone();
                            final_sha = binfo.sha256.clone();
                            restarted = start_proxy(lang).is_ok();
                        }
                    }
                }
            }
        }
    }
    if was_running && (rolled_back || !restarted) {
        // Remember the release that failed to stay running (even when the
        // previous version was restored successfully) so the automatic
        // updater does not reinstall it in a loop. A manual install still
        // tries it again and clears the mark on success.
        set_failed_update_version(&release.version);
    } else {
        clear_failed_update_version();
    }
    Ok(InstallOutcome {
        version: final_version,
        sha256: final_sha,
        backup_path,
        was_running,
        restarted,
        rolled_back,
        previous_version,
    })
}

/// Progress-aware install/update. Stage tokens: "check", "download",
/// "verify", "install", "restart", "rollback".
pub fn install_latest_with_progress(
    lang: &str,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
    cancel: &AtomicBool,
) -> Result<InstallOutcome, String> {
    on_stage("check", None);
    let release = fetch_latest()?;
    install_release_with_progress(&release, lang, on_stage, cancel)
}

fn restore_backup_bytes(info: &BackupInfo, bytes: &[u8], lang: &str) -> Result<(), String> {
    let _ = stop_proxy();
    fs::create_dir_all(component_dir()).map_err(|_| "replace_failed".to_string())?;
    let temp = component_dir().join(format!(
        "rollback-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::write(&temp, bytes).map_err(|_| "replace_failed".to_string())?;
    let exe = exe_path();
    let old = component_dir().join("TgWsProxy_windows.exe.old");
    let _ = fs::remove_file(&old);
    if exe.is_file() {
        fs::rename(&exe, &old).map_err(|_| {
            let _ = fs::remove_file(&temp);
            "replace_failed".to_string()
        })?;
    }
    if fs::rename(&temp, &exe).is_err() {
        let _ = fs::remove_file(&temp);
        if old.is_file() {
            let _ = fs::rename(&old, &exe);
        }
        return Err("replace_failed".into());
    }
    let _ = fs::remove_file(&old);
    let actual = core::sha256_hex(bytes);
    let installed = InstalledInfo {
        version: info.version.clone(),
        sha256: actual,
        asset: ASSET_NAME.to_string(),
        installed_at: core::now_string(),
        source_url: String::new(),
        release_url: info.release_url.clone(),
    };
    write_meta(&installed).map_err(|_| "meta_write_failed".to_string())?;
    write_license();
    let _ = ensure_official_config(lang);
    disable_upstream_updates();
    clear_saved_integrity();
    let _ = check_integrity();
    Ok(())
}

/// Restores a saved executable backup. The currently installed exe is saved
/// as a backup first, so the user can switch forward again.
/// Progress-aware rollback. Stage tokens: "rollback", "restart".
pub fn rollback_to_backup_with_progress(
    path: &Path,
    lang: &str,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<RollbackOutcome, String> {
    let info = read_backup_info(path).ok_or_else(|| "backup_invalid".to_string())?;
    if !path.is_file() {
        return Err("backup_missing".into());
    }
    let bytes = fs::read(path).map_err(|_| "backup_missing".to_string())?;
    let actual = core::sha256_hex(&bytes);
    if actual != info.sha256.to_lowercase() {
        return Err("backup_modified".into());
    }
    on_stage("rollback", None);
    let was_running = matches!(status(), ProcessStatus::Running { .. });
    if was_running {
        stop_proxy()?;
    }
    if exe_path().is_file() {
        backup_current()?;
    }
    restore_backup_bytes(&info, &bytes, lang)?;
    let mut restarted = false;
    if was_running {
        on_stage("restart", None);
        if start_proxy(lang).is_ok() {
            std::thread::sleep(Duration::from_millis(900));
            restarted = matches!(status(), ProcessStatus::Running { .. });
        }
    }
    Ok(RollbackOutcome {
        version: info.version,
        was_running,
        restarted,
    })
}

pub fn remove_module_with_progress(
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<(), String> {
    on_stage("remove", None);
    stop_proxy()?;
    let dir = component_dir();
    if !dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&dir).map_err(|_| "remove_failed".to_string())
}

pub fn open_url(url: &str) -> bool {
    let op = wide("open");
    let file = wide(url);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    rc as isize > 32
}

pub fn is_newer(installed: &str, latest: &str) -> bool {
    core::version_newer(installed, latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip_preserves_unknown_and_unicode() {
        let src = r#"{
  "host": "127.0.0.1",
  "port": 1443,
  "secret": "0123456789abcdef0123456789abcdef",
  "dc_ip": ["2:149.154.167.220"],
  "unknown": {"nested": [true, null, 1.5, "привет"]},
  "cfproxy": true
}"#;
        let mut v = parse_json(src).unwrap();
        v.set("check_updates", Json::Bool(false));
        let out = json_to_string(&v);
        let back = parse_json(&out).unwrap();
        assert_eq!(back.get("host").and_then(|x| x.as_str()), Some("127.0.0.1"));
        assert_eq!(back.get("port").and_then(|x| x.as_f64()), Some(1443.0));
        assert_eq!(back.get("check_updates").and_then(|x| x.as_bool()), Some(false));
        assert_eq!(
            back.get("unknown")
                .and_then(|x| x.get("nested"))
                .and_then(|x| match x {
                    Json::Arr(items) => Some(items.len()),
                    _ => None,
                }),
            Some(4)
        );
    }

    #[test]
    fn release_json_requires_sha256_digest() {
        let json = r#"{
          "tag_name": "v1.12.0",
          "html_url": "https://github.com/Flowseal/tg-ws-proxy/releases/tag/v1.12.0",
          "published_at": "2026-11-23T09:29:33Z",
          "assets": [
            {"name": "TgWsProxy_linux_amd64", "browser_download_url": "https://example/linux", "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name": "TgWsProxy_windows.exe", "browser_download_url": "https://example/win", "digest": "sha256:859575ced24c65fadfa189bef8c75611f3f0a149633e553320434625fa84d67a"}
          ]
        }"#;
        let r = parse_release_json(json).unwrap();
        assert_eq!(r.version, "1.12.0");
        assert_eq!(r.asset_url, "https://example/win");
        assert_eq!(r.sha256.len(), 64);
        let bad = json.replace("859575ced24c65fadfa189bef8c75611f3f0a149633e553320434625fa84d67a", "");
        assert!(parse_release_json(&bad).is_err());
    }

    #[test]
    fn dc_ip_and_secret_validation() {
        assert_eq!(
            parse_dc_ip_lines("2:149.154.167.220\r\n\r\n4:149.154.167.91").unwrap(),
            vec!["2:149.154.167.220", "4:149.154.167.91"]
        );
        assert!(parse_dc_ip_lines("2:not-an-ip").is_err());
        assert!(parse_dc_ip_lines("").is_err());
        let secret = gen_secret();
        assert_eq!(secret.len(), 32);
        assert!(is_valid_secret(&secret));
        assert!(!is_valid_secret("xyz"));
    }

    #[test]
    fn domains_are_coerced_and_deduped() {
        assert_eq!(
            coerce_domains("a.example.com, b.example.com; A.EXAMPLE.COM\nc.example.com"),
            vec!["a.example.com", "b.example.com", "c.example.com"]
        );
    }
}
