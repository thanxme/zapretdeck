//! Integration with `Runnin4ik/dpi-detector` (MIT): managed download /
//! update / backups / rollback of the official PyInstaller build, plus a
//! streaming batch-mode runner used by the DPI Detector tab.
//!
//! The native Rust reimplementation lives in `dpi_native.rs`.

use crate::core;
use crate::tgproxy::Json;
use std::ffi::c_void;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const REPO_URL: &str = "https://github.com/Runnin4ik/dpi-detector";
pub const RELEASES_URL: &str = "https://github.com/Runnin4ik/dpi-detector/releases";
pub const RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/Runnin4ik/dpi-detector/releases/latest";
const COMPONENT_DIR: &str = "dpidetector";
const EXE_NAME: &str = "dpi_detector.exe";

pub const LICENSE_TEXT: &str = r#"MIT License

Copyright (c) 2026 Runnin4ik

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
    component_dir().join(EXE_NAME)
}

pub fn meta_path() -> PathBuf {
    component_dir().join("meta.ini")
}

pub fn license_path() -> PathBuf {
    component_dir().join("LICENSE.txt")
}

pub fn backups_dir() -> PathBuf {
    component_dir().join("backups")
}

pub fn reports_dir() -> PathBuf {
    component_dir().join("reports")
}

pub fn history_dir() -> PathBuf {
    component_dir().join("history")
}

/// Parses `YYYY-MM-DD HH:MM:SS` into seconds since the Unix epoch (UTC).
pub fn timestamp_epoch(s: &str) -> Option<u64> {
    let b = s.trim().as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> { std::str::from_utf8(&b[a..z]).ok()?.parse().ok() };
    let y = num(0, 4)?;
    let m = num(5, 7)?;
    let d = num(8, 10)?;
    let hh = num(11, 13)?;
    let mm = num(14, 16)?;
    let ss = num(17, 19)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m - 3) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86_400 + hh * 3600 + mm * 60 + ss;
    if secs < 0 {
        None
    } else {
        Some(secs as u64)
    }
}

pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn report_name_epoch(name: &str, fallback: SystemTime) -> u64 {
    let stem = name.trim_end_matches(".txt");
    if let Some(rest) = stem
        .strip_prefix("native-report-")
        .or_else(|| stem.strip_prefix("report-"))
    {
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
            if let Some(epoch) = timestamp_epoch(&formatted) {
                return epoch;
            }
        }
    }
    fallback
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn report_files() -> Vec<(PathBuf, u64, String)> {
    let dir = reports_dir();
    let mut files = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return files;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let is_report = (name.starts_with("report-") || name.starts_with("native-report-"))
            && name.ends_with(".txt");
        if !is_report {
            continue;
        }
        let meta = fs::metadata(&path).ok();
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let epoch = report_name_epoch(name, modified);
        let name = name.to_string();
        files.push((path, epoch, name));
    }
    files
}

/// Files and total bytes currently stored in the DPI reports folder.
pub fn reports_stats() -> (usize, u64) {
    let files = report_files();
    let bytes = files
        .iter()
        .filter_map(|(p, _, _)| fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    (files.len(), bytes)
}

/// Deletes all DPI report files (only report-*.txt / native-report-*.txt).
pub fn clear_reports() -> usize {
    let files = report_files();
    let mut removed = 0usize;
    for (path, _, _) in files {
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Combined report retention: deletes reports beyond `keep_count` (newest are
/// kept; 0 = unlimited) and reports older than `keep_days` (0 = unlimited).
pub fn cleanup_reports(keep_count: u32, keep_days: u32) -> usize {
    if keep_count == 0 && keep_days == 0 {
        return 0;
    }
    let now = now_epoch();
    let mut files = report_files();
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

// ===================== installed info / release =====================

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
    pub asset_name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub version: String,
    pub sha256: String,
    pub saved_at: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct IntegrityInfo {
    pub ok: bool,
    pub expected: String,
    pub actual: String,
    pub checked_at: String,
}

pub fn integrity_path() -> PathBuf {
    component_dir().join("integrity.txt")
}

fn valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn load_integrity() -> Option<IntegrityInfo> {
    let text = fs::read_to_string(integrity_path()).ok()?;
    let map = parse_kv(&text);
    let expected = map.get("expected").cloned().unwrap_or_default();
    let actual = map.get("actual").cloned().unwrap_or_default();
    let checked_at = map.get("checked_at").cloned().unwrap_or_default();
    if checked_at.is_empty() {
        return None;
    }
    Some(IntegrityInfo {
        ok: map.get("ok").map(|v| v.trim() == "1").unwrap_or(false),
        expected,
        actual,
        checked_at,
    })
}

fn save_integrity(ok: bool, expected: &str, actual: &str) -> Option<IntegrityInfo> {
    let checked_at = core::now_string();
    let text = format!(
        "ok={}\nexpected={}\nactual={}\nchecked_at={}\n",
        if ok { 1 } else { 0 },
        expected,
        actual,
        checked_at
    );
    let _ = fs::create_dir_all(component_dir());
    let _ = core::write_atomic(&integrity_path(), text.as_bytes());
    Some(IntegrityInfo {
        ok,
        expected: expected.to_string(),
        actual: actual.to_string(),
        checked_at,
    })
}

pub fn clear_integrity() {
    let _ = fs::remove_file(integrity_path());
}

fn parse_kv(text: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

pub fn is_installed() -> bool {
    exe_path().is_file() && meta_path().is_file()
}

pub fn installed_info() -> Option<InstalledInfo> {
    if !exe_path().is_file() {
        return None;
    }
    let text = fs::read_to_string(meta_path()).ok()?;
    let map = parse_kv(&text);
    let version = map.get("version").cloned().filter(|s| !s.is_empty())?;
    Some(InstalledInfo {
        version,
        sha256: map.get("sha256").cloned().unwrap_or_default(),
        asset: map.get("asset").cloned().unwrap_or_else(|| EXE_NAME.into()),
        installed_at: map.get("installed_at").cloned().unwrap_or_default(),
        source_url: map.get("source_url").cloned().unwrap_or_default(),
        release_url: map
            .get("release_url")
            .cloned()
            .unwrap_or_else(|| RELEASES_URL.to_string()),
    })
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

fn jget<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
    match v {
        Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

fn jstr<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    match jget(v, key) {
        Some(Json::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn parse_release_json(text: &str) -> Result<ReleaseInfo, String> {
    let root = crate::tgproxy::parse_json(text).map_err(|_| "release_invalid".to_string())?;
    let tag = jstr(&root, "tag_name")
        .ok_or_else(|| "release_invalid".to_string())?
        .trim()
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() {
        return Err("release_invalid".into());
    }
    let release_url = jstr(&root, "html_url")
        .unwrap_or(RELEASES_URL)
        .to_string();
    let assets = match jget(&root, "assets") {
        Some(Json::Arr(items)) => items,
        _ => return Err("release_invalid".into()),
    };
    let mut chosen: Option<&Json> = None;
    let expected = format!("dpi_detector_{tag}_win10.exe");
    for item in assets {
        let name = jstr(item, "name").unwrap_or("");
        if name == expected || name.ends_with("_win10.exe") {
            chosen = Some(item);
            if name == expected {
                break;
            }
        }
    }
    let asset = chosen.ok_or_else(|| "asset_missing".to_string())?;
    let asset_name = jstr(asset, "name").unwrap_or("").to_string();
    let asset_url = jstr(asset, "browser_download_url")
        .ok_or_else(|| "asset_missing".to_string())?
        .to_string();
    let size = match jget(asset, "size") {
        Some(Json::Num(s)) => s.parse::<u64>().unwrap_or(0),
        _ => 0,
    };
    let digest = jstr(asset, "digest").unwrap_or("");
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
        asset_name,
        sha256,
        size,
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
    let temp = component_dir().join(format!("download-{}-{stamp}.tmp", std::process::id()));
    on_stage("download", None);
    let mut on_download = |frac: Option<f32>| on_stage("download", frac);
    if let Err(err) = core::download_file_with_progress(
        &release.asset_url,
        &temp,
        &component_dir(),
        Some("ZapretDeck"),
        300,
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

// ===================== backups / install / rollback =====================

fn sanitize_version(v: &str) -> String {
    let s: String = v
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "unknown".into()
    } else {
        s
    }
}

fn backup_sidecar(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".ini");
    PathBuf::from(s)
}

fn read_backup_info(path: &Path) -> Option<BackupInfo> {
    let side = backup_sidecar(path);
    let text = fs::read_to_string(side).ok()?;
    let map = parse_kv(&text);
    let sha256 = map.get("sha256").cloned().unwrap_or_default().trim().to_lowercase();
    if !valid_sha256_hex(&sha256) {
        return None;
    }
    Some(BackupInfo {
        path: path.to_path_buf(),
        version: map.get("version").cloned().unwrap_or_else(|| "unknown".into()),
        sha256,
        saved_at: map.get("saved_at").cloned().unwrap_or_default(),
        size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
    })
}

fn backup_current() -> Result<Option<BackupInfo>, String> {
    let exe = exe_path();
    if !exe.is_file() {
        return Ok(None);
    }
    let info = installed_info();
    let version = info
        .as_ref()
        .map(|i| i.version.clone())
        .unwrap_or_else(|| "unknown".into());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = backups_dir();
    fs::create_dir_all(&dir).map_err(|_| "backup_failed".to_string())?;
    let base = format!("dpi_detector-{}-{stamp}", sanitize_version(&version));
    let mut file = dir.join(format!("{base}.exe"));
    let mut n = 2usize;
    while file.exists() {
        file = dir.join(format!("{base}-{n}.exe"));
        n += 1;
    }
    fs::copy(&exe, &file).map_err(|_| "backup_failed".to_string())?;
    let sha = fs::read(&file)
        .map(|b| core::sha256_hex(&b))
        .unwrap_or_default();
    if !valid_sha256_hex(&sha) {
        let _ = fs::remove_file(&file);
        return Err("backup_failed".into());
    }
    let now = core::now_string();
    let side_text = format!(
        "version={}\nsha256={}\nsaved_at={}\n",
        version, sha, now
    );
    if core::write_atomic(&backup_sidecar(&file), side_text.as_bytes()).is_err() {
        let _ = fs::remove_file(&file);
        return Err("backup_failed".into());
    }
    Ok(read_backup_info(&file))
}

pub fn prune_backups(keep: u32) {
    let keep = keep.clamp(1, 20) as usize;
    let dir = backups_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let mut exes: Vec<(u64, String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if lower.ends_with(".exe") {
            let info = read_backup_info(&path);
            let epoch = info
                .as_ref()
                .and_then(|i| timestamp_epoch(&i.saved_at))
                .or_else(|| {
                    fs::metadata(&path)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                })
                .unwrap_or(0);
            exes.push((epoch, name.to_string(), path));
        } else if lower.ends_with(".ini") {
            let exe = dir.join(&name[..name.len() - 4]);
            if !exe.is_file() {
                let _ = fs::remove_file(&path);
            }
        }
    }
    exes.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old) in exes.into_iter().skip(keep) {
        let _ = fs::remove_file(&old);
        let _ = fs::remove_file(backup_sidecar(&old));
    }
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
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(backups_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        if !path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.ends_with(".exe"))
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(info) = read_backup_info(&path) {
            out.push(info);
        }
    }
    out.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    out
}

#[cfg(test)]
pub fn check_integrity() -> Result<(bool, String, String), String> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    check_integrity_with_progress(&mut noop)
}

pub fn check_integrity_with_progress(
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<(bool, String, String), String> {
    on_stage("integrity", None);
    let info = installed_info().ok_or_else(|| "not_installed".to_string())?;
    let bytes = fs::read(exe_path()).map_err(|_| "read_failed".to_string())?;
    let actual = core::sha256_hex(&bytes);
    let ok = !info.sha256.is_empty() && actual.eq_ignore_ascii_case(&info.sha256);
    let _ = save_integrity(ok, &info.sha256, &actual);
    Ok((ok, info.sha256, actual))
}

pub fn install_release(release: &ReleaseInfo, keep_backups: u32) -> Result<(InstalledInfo, Option<PathBuf>), String> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    let cancel = AtomicBool::new(false);
    install_release_with_progress(release, keep_backups, &mut noop, &cancel)
}

/// Progress-aware install. Stage tokens: "download", "verify", "install".
pub fn install_release_with_progress(
    release: &ReleaseInfo,
    keep_backups: u32,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
    cancel: &AtomicBool,
) -> Result<(InstalledInfo, Option<PathBuf>), String> {
    let temp = download_release_with_progress(release, on_stage, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&temp);
        return Err("cancelled".into());
    }
    let result = install_from_temp(release, &temp, keep_backups, on_stage);
    let _ = fs::remove_file(&temp);
    result
}

/// Progress-aware "check + download + install". Stage tokens: "check",
/// "download", "verify", "install".
pub fn install_latest_with_progress(
    keep_backups: u32,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
    cancel: &AtomicBool,
) -> Result<(InstalledInfo, Option<PathBuf>), String> {
    on_stage("check", None);
    let release = fetch_latest()?;
    install_release_with_progress(&release, keep_backups, on_stage, cancel)
}

fn install_from_temp(
    release: &ReleaseInfo,
    temp: &Path,
    keep_backups: u32,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<(InstalledInfo, Option<PathBuf>), String> {
    on_stage("install", None);
    fs::create_dir_all(component_dir()).map_err(|_| "replace_failed".to_string())?;
    let exe = exe_path();
    let backup = backup_current()?;
    let backup_path = backup.as_ref().map(|b| b.path.clone());
    let old = component_dir().join("dpi_detector.exe.old");
    let _ = fs::remove_file(&old);
    if exe.is_file() {
        fs::rename(&exe, &old).map_err(|_| "replace_failed".to_string())?;
    }
    if fs::rename(temp, &exe).is_err() {
        if old.is_file() {
            let _ = fs::rename(&old, &exe);
        }
        return Err("replace_failed".into());
    }
    let _ = fs::remove_file(&old);
    let info = InstalledInfo {
        version: release.version.clone(),
        sha256: release.sha256.to_lowercase(),
        asset: release.asset_name.clone(),
        installed_at: core::now_string(),
        source_url: release.asset_url.clone(),
        release_url: release.release_url.clone(),
    };
    if write_meta(&info).is_err() {
        if let Some(bp) = backup_path.as_deref() {
            if let Some(binfo) = read_backup_info(bp) {
                if fs::read(bp)
                    .map(|b| core::sha256_hex(&b).eq_ignore_ascii_case(&binfo.sha256))
                    .unwrap_or(false)
                {
                    let _ = fs::copy(bp, &exe);
                    let meta = InstalledInfo {
                        version: binfo.version.clone(),
                        sha256: binfo.sha256.clone(),
                        asset: EXE_NAME.into(),
                        installed_at: core::now_string(),
                        source_url: String::new(),
                        release_url: RELEASES_URL.into(),
                    };
                    let _ = write_meta(&meta);
                }
            }
        }
        return Err("meta_write_failed".into());
    }
    write_license();
    clear_integrity();
    prune_backups(keep_backups);
    Ok((info, backup_path))
}

pub fn rollback_to_backup_with_progress(
    path: &Path,
    keep_backups: u32,
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<InstalledInfo, String> {
    on_stage("rollback", None);
    let info = read_backup_info(path).ok_or_else(|| "backup_invalid".to_string())?;
    if !valid_sha256_hex(&info.sha256) {
        return Err("backup_invalid".into());
    }
    let bytes = fs::read(path).map_err(|_| "backup_invalid".to_string())?;
    let actual = core::sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(&info.sha256) {
        return Err("backup_modified".into());
    }
    fs::create_dir_all(component_dir()).map_err(|_| "replace_failed".to_string())?;
    backup_current()?;
    let exe = exe_path();
    let tmp = component_dir().join("dpi_rollback.tmp");
    fs::copy(path, &tmp).map_err(|_| "replace_failed".to_string())?;
    let old = component_dir().join("dpi_detector.exe.old");
    let _ = fs::remove_file(&old);
    if exe.is_file() {
        let _ = fs::rename(&exe, &old);
    }
    if fs::rename(&tmp, &exe).is_err() {
        if old.is_file() {
            let _ = fs::rename(&old, &exe);
        }
        let _ = fs::remove_file(&tmp);
        return Err("replace_failed".into());
    }
    let _ = fs::remove_file(&old);
    let new_info = InstalledInfo {
        version: info.version.clone(),
        sha256: actual.clone(),
        asset: EXE_NAME.into(),
        installed_at: core::now_string(),
        source_url: String::new(),
        release_url: RELEASES_URL.into(),
    };
    if write_meta(&new_info).is_err() {
        return Err("meta_write_failed".into());
    }
    write_license();
    clear_integrity();
    prune_backups(keep_backups);
    Ok(new_info)
}

fn cleanup_component_temp_files() {
    let dir = component_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        let temp = (lower.starts_with("download-") && lower.ends_with(".tmp"))
            || lower == "dpi_rollback.tmp"
            || lower == "dpi_detector.exe.old";
        if temp && path.is_file() {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
pub fn remove_module() -> Result<(), String> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    remove_module_with_progress(&mut noop)
}

pub fn remove_module_with_progress(
    on_stage: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<(), String> {
    on_stage("remove", None);
    for name in [
        "dpi_detector.exe",
        "dpi_detector.exe.old",
        "meta.ini",
        "LICENSE.txt",
        "integrity.txt",
    ] {
        let p = component_dir().join(name);
        if p.exists() {
            fs::remove_file(&p).map_err(|_| "remove_failed".to_string())?;
        }
    }
    cleanup_component_temp_files();
    let bdir = backups_dir();
    if let Ok(rd) = fs::read_dir(&bdir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_file() {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let _ = fs::remove_dir(&bdir);
    let _ = fs::remove_dir(component_dir());
    Ok(())
}

pub fn is_newer(installed: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim_start_matches(['v', 'V'])
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<u32>().ok())
            .collect()
    };
    let a = parse(installed);
    let b = parse(latest);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return y > x;
        }
    }
    false
}

pub fn open_url(url: &str) -> bool {
    crate::tgproxy::open_url(url)
}

// ===================== official batch runner =====================

#[derive(Clone, Debug)]
pub struct OfficialRunConfig {
    pub tests: String,
    pub domains: Vec<String>,
    pub concurrency: u32,
    pub proxy: Option<String>,
    pub verbose: bool,
}

pub fn clean_console_line(raw: &str) -> String {
    // Strip ANSI/VT sequences and keep the last CR-separated segment (Rich
    // progress lines rewrite themselves with '\r').
    let mut cleaned = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch.is_ascii_alphabetic() || ch == '@' || ch == '`' {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\u{07}' {
                            break;
                        }
                        if ch == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(') | Some(')') | Some('*') | Some('+') => {
                    chars.next();
                    let _ = chars.next();
                }
                Some(other) => {
                    chars.next();
                    let _ = other;
                }
                None => {}
            }
            continue;
        }
        if c == '\r' {
            cleaned.push('\n');
        } else if c == '\t' {
            cleaned.push(' ');
        } else if !c.is_control() || c == '\n' {
            cleaned.push(c);
        }
    }
    let mut last_nonempty = "";
    let segments: Vec<&str> = cleaned.split('\n').collect();
    for seg in segments.iter().rev() {
        if !seg.trim().is_empty() {
            last_nonempty = seg;
            break;
        }
    }
    if segments.len() > 1 && !last_nonempty.is_empty() {
        last_nonempty.trim_end().to_string()
    } else {
        cleaned.trim_end().to_string()
    }
}

// ===================== ConPTY runner for the official module =====================
//
// The official PyInstaller build (Rich 15) treats a redirected stdout on
// Windows as a legacy console and encodes output with the system ANSI code
// page (cp1252 on this machine), crashing on Russian text before any test
// starts. Running it inside a hidden Windows pseudo console gives it a real
// console handle (UTF-8/Unicode + VT output) while the manager reads the VT
// stream from a pipe and strips escape sequences.

type WinHandleRaw = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    lp_reserved: *mut u16,
    lp_desktop: *mut u16,
    lp_title: *mut u16,
    dw_x: u32,
    dw_y: u32,
    dw_x_size: u32,
    dw_y_size: u32,
    dw_x_count_chars: u32,
    dw_y_count_chars: u32,
    dw_fill_attribute: u32,
    dw_flags: u32,
    w_show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    h_std_input: WinHandleRaw,
    h_std_output: WinHandleRaw,
    h_std_error: WinHandleRaw,
}

#[repr(C)]
struct StartupInfoExW {
    startup: StartupInfoW,
    attr_list: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    h_process: WinHandleRaw,
    h_thread: WinHandleRaw,
    dw_process_id: u32,
    dw_thread_id: u32,
}

type CreatePseudoConsoleFn =
    unsafe extern "system" fn(Coord, WinHandleRaw, WinHandleRaw, u32, *mut WinHandleRaw) -> i32;
type ClosePseudoConsoleFn = unsafe extern "system" fn(WinHandleRaw);

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> WinHandleRaw;
    fn GetProcAddress(module: WinHandleRaw, name: *const u8) -> *mut c_void;
    fn CreatePipe(
        read: *mut WinHandleRaw,
        write: *mut WinHandleRaw,
        attrs: *mut c_void,
        size: u32,
    ) -> i32;
    fn SetHandleInformation(handle: WinHandleRaw, mask: u32, flags: u32) -> i32;
    fn CloseHandle(handle: WinHandleRaw) -> i32;
    fn InitializeProcThreadAttributeList(
        list: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attr: usize,
        value: *mut c_void,
        size: usize,
        prev: *mut c_void,
        ret_size: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(
        app: *const u16,
        cmdline: *mut u16,
        proc_attrs: *mut c_void,
        thread_attrs: *mut c_void,
        inherit: i32,
        flags: u32,
        env: *mut c_void,
        cwd: *const u16,
        startup: *mut StartupInfoExW,
        info: *mut ProcessInformation,
    ) -> i32;
    fn WaitForSingleObject(handle: WinHandleRaw, ms: u32) -> u32;
    fn GetExitCodeProcess(handle: WinHandleRaw, code: *mut u32) -> i32;
    fn TerminateProcess(handle: WinHandleRaw, code: u32) -> i32;
    fn GetStdHandle(id: u32) -> WinHandleRaw;
    fn SetStdHandle(id: u32, handle: WinHandleRaw) -> i32;
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn official_args(cfg: &OfficialRunConfig, report_path: &Path) -> Vec<String> {
    let mut args = vec![
        "--batch".to_string(),
        "-t".to_string(),
        if cfg.tests.is_empty() {
            "0123".to_string()
        } else {
            cfg.tests.clone()
        },
        "-c".to_string(),
        cfg.concurrency.max(1).to_string(),
        "-o".to_string(),
        report_path.to_string_lossy().to_string(),
    ];
    for d in &cfg.domains {
        let d = d.trim();
        if !d.is_empty() {
            args.push("-d".to_string());
            args.push(d.to_string());
        }
    }
    if let Some(proxy) = cfg.proxy.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        args.push("-p".to_string());
        args.push(proxy.to_string());
    }
    if cfg.verbose {
        args.push("--verbose".to_string());
    }
    args
}

/// Runs the official `dpi_detector.exe` in batch mode inside a hidden
/// pseudo console, streaming cleaned lines to `on_line`. The child process is
/// terminated if `cancel` becomes true. Returns the exit code.
pub fn run_official_streaming(
    cfg: &OfficialRunConfig,
    report_path: &Path,
    on_line: &(dyn Fn(String) + Sync),
    cancel: Arc<AtomicBool>,
    child_pid: Arc<AtomicU32>,
) -> Result<i32, String> {
    let exe = exe_path();
    if !exe.is_file() {
        return Err("not_installed".into());
    }
    if let Some(dir) = report_path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::remove_file(report_path);
    let args = official_args(cfg, report_path);
    run_in_conpty(
        &exe,
        &args,
        &component_dir(),
        report_path,
        on_line,
        cancel,
        child_pid,
    )
}

fn run_in_conpty(
    exe: &Path,
    args: &[String],
    cwd: &Path,
    report_path: &Path,
    on_line: &(dyn Fn(String) + Sync),
    cancel: Arc<AtomicBool>,
    child_pid: Arc<AtomicU32>,
) -> Result<i32, String> {
    let k32 = unsafe { LoadLibraryW(wide_null("kernel32.dll").as_ptr()) };
    if k32.is_null() {
        return Err("conpty_unavailable".into());
    }
    let create_pc: CreatePseudoConsoleFn = unsafe {
        let sym = GetProcAddress(k32, b"CreatePseudoConsole\0".as_ptr());
        if sym.is_null() {
            return Err("conpty_unavailable".into());
        }
        std::mem::transmute(sym)
    };
    let close_pc: ClosePseudoConsoleFn = unsafe {
        let sym = GetProcAddress(k32, b"ClosePseudoConsole\0".as_ptr());
        if sym.is_null() {
            return Err("conpty_unavailable".into());
        }
        std::mem::transmute(sym)
    };

    let (mut in_read, mut in_write, mut out_read, mut out_write) =
        (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    unsafe {
        if CreatePipe(&mut in_read, &mut in_write, std::ptr::null_mut(), 0) == 0 {
            return Err("conpty_pipe".into());
        }
        if CreatePipe(&mut out_read, &mut out_write, std::ptr::null_mut(), 0) == 0 {
            CloseHandle(in_read);
            CloseHandle(in_write);
            return Err("conpty_pipe".into());
        }
        SetHandleInformation(in_write, 1, 0);
        SetHandleInformation(out_read, 1, 0);
    }
    let mut hpc: WinHandleRaw = std::ptr::null_mut();
    let hr = unsafe { create_pc(Coord { x: 140, y: 40 }, in_read, out_write, 0, &mut hpc) };
    if hr < 0 || hpc.is_null() {
        unsafe {
            CloseHandle(in_read);
            CloseHandle(in_write);
            CloseHandle(out_read);
            CloseHandle(out_write);
        }
        return Err("conpty_create".into());
    }

    // Build command line: "exe" args...
    let mut cmdline = format!("\"{}\"", exe.to_string_lossy());
    for a in args {
        cmdline.push(' ');
        if a.contains(' ') || a.contains('"') {
            cmdline.push('"');
            cmdline.push_str(&a.replace('"', "\\\""));
            cmdline.push('"');
        } else {
            cmdline.push_str(a);
        }
    }
    let mut cmd_w = wide_null(&cmdline);
    let app_w = wide_null(&exe.to_string_lossy());
    let cwd_w = wide_null(&cwd.to_string_lossy());

    let mut size: usize = 0;
    unsafe {
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
    }
    let mut attr_buf = vec![0u8; size.max(64)];
    let attr_list = attr_buf.as_mut_ptr() as *mut c_void;
    let mut attr_ok = false;
    unsafe {
        if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut size) != 0 {
            // PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE = 0x00020016.
            if UpdateProcThreadAttribute(
                attr_list,
                0,
                0x0002_0016,
                hpc as *mut c_void,
                std::mem::size_of::<WinHandleRaw>(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                attr_ok = true;
            }
        }
    }
    let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
    si.startup.cb = std::mem::size_of::<StartupInfoExW>() as u32;
    si.attr_list = if attr_ok { attr_list } else { std::ptr::null_mut() };
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    let flags = 0x0008_0000u32 | 0x0000_0400u32; // EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT
    let created = if attr_ok {
        // Do not let the child inherit our redirected/console std handles:
        // with the pseudoconsole attribute, null std handles make Windows
        // attach the child's stdin/stdout/stderr to the pseudo console.
        const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6;
        const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
        const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;
        unsafe {
            let old_in = GetStdHandle(STD_INPUT_HANDLE);
            let old_out = GetStdHandle(STD_OUTPUT_HANDLE);
            let old_err = GetStdHandle(STD_ERROR_HANDLE);
            SetStdHandle(STD_INPUT_HANDLE, std::ptr::null_mut());
            SetStdHandle(STD_OUTPUT_HANDLE, std::ptr::null_mut());
            SetStdHandle(STD_ERROR_HANDLE, std::ptr::null_mut());
            let created = CreateProcessW(
                app_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                flags,
                std::ptr::null_mut(),
                cwd_w.as_ptr(),
                &mut si,
                &mut pi,
            );
            SetStdHandle(STD_INPUT_HANDLE, old_in);
            SetStdHandle(STD_OUTPUT_HANDLE, old_out);
            SetStdHandle(STD_ERROR_HANDLE, old_err);
            created
        }
    } else {
        0
    };
    unsafe {
        if attr_ok {
            DeleteProcThreadAttributeList(attr_list);
        }
    }
    if created == 0 {
        unsafe {
            close_pc(hpc);
            CloseHandle(in_read);
            CloseHandle(in_write);
            CloseHandle(out_read);
            CloseHandle(out_write);
        }
        return Err("spawn_failed".into());
    }
    child_pid.store(pi.dw_process_id, Ordering::SeqCst);
    // Close parent copies that the pseudo console owns.
    unsafe {
        CloseHandle(in_read);
        CloseHandle(out_write);
        CloseHandle(pi.h_thread);
    }

    let emitted = AtomicU32::new(0);
    let (exit_code, cancelled) = std::thread::scope(|scope| {
        use std::os::windows::io::FromRawHandle;
        let handle = unsafe { <std::fs::File as FromRawHandle>::from_raw_handle(out_read as _) };
        let emitted_ref = &emitted;
        let reader = scope.spawn(move || {
            let mut f = handle;
            let mut buf = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::new();
            let emit_line = |raw: &[u8]| {
                let text = String::from_utf8_lossy(raw);
                let line = clean_console_line(&text);
                if !line.trim().is_empty() {
                    emitted_ref.fetch_add(1, Ordering::Relaxed);
                    on_line(line);
                }
            };
            loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        pending.extend_from_slice(&buf[..n]);
                        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                            let line: Vec<u8> = pending.drain(..=pos).collect();
                            emit_line(&line);
                        }
                    }
                    Err(_) => break,
                }
            }
            if !pending.is_empty() {
                emit_line(&pending);
            }
        });
        let mut cancelled = false;
        loop {
            let w = unsafe { WaitForSingleObject(pi.h_process, 80) };
            if w == 0 {
                break;
            }
            if cancel.load(Ordering::Relaxed) && !cancelled {
                cancelled = true;
                let mut kill = Command::new("taskkill.exe");
                kill.args(["/PID", &pi.dw_process_id.to_string(), "/T", "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                {
                    use std::os::windows::process::CommandExt;
                    kill.creation_flags(0x0800_0000);
                }
                let _ = kill.status();
                unsafe {
                    TerminateProcess(pi.h_process, 1);
                }
            }
        }
        let mut code: u32 = 0;
        unsafe {
            GetExitCodeProcess(pi.h_process, &mut code);
        }
        // Closing the pseudo console flushes its remaining output and closes
        // the pipe writer, letting the reader thread finish.
        unsafe {
            close_pc(hpc);
            CloseHandle(in_write);
            CloseHandle(pi.h_process);
        }
        let _ = reader.join();
        (code as i32, cancelled)
    });
    // If the module printed nothing on the pseudo console, show the report.
    if !cancelled && emitted.load(Ordering::Relaxed) == 0 {
        if let Ok(report) = fs::read(report_path) {
            let text = String::from_utf8_lossy(&report);
            for raw in text.lines() {
                let line = clean_console_line(raw);
                if !line.trim().is_empty() {
                    on_line(line);
                }
            }
        }
    }
    child_pid.store(0, Ordering::SeqCst);
    if cancelled {
        return Ok(-1);
    }
    Ok(exit_code)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn parses_dpi_detector_release_with_digest() {
        let sample = r#"{
            "tag_name": "v4.2.4",
            "html_url": "https://github.com/Runnin4ik/dpi-detector/releases/tag/v4.2.4",
            "assets": [
                {"name": "dpi_detector_v4.2.4_linux_x86_64", "size": 1, "browser_download_url": "https://example.invalid/linux", "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
                {"name": "dpi_detector_v4.2.4_win10.exe", "size": 16320855, "browser_download_url": "https://example.invalid/win10.exe", "digest": "sha256:1237ecec08ea926c98011b3c3bbf2939dceabb57365fa89ee7680b74c5078b10"}
            ]
        }"#;
        let rel = parse_release_json(sample).expect("release");
        assert_eq!(rel.version, "4.2.4");
        assert_eq!(rel.asset_name, "dpi_detector_v4.2.4_win10.exe");
        assert_eq!(rel.size, 16320855);
        assert_eq!(
            rel.sha256,
            "1237ecec08ea926c98011b3c3bbf2939dceabb57365fa89ee7680b74c5078b10"
        );
    }

    #[test]
    fn release_without_digest_is_rejected() {
        let sample = r#"{
            "tag_name": "v4.2.4",
            "assets": [{"name": "dpi_detector_v4.2.4_win10.exe", "browser_download_url": "https://example.invalid/x.exe"}]
        }"#;
        assert_eq!(parse_release_json(sample).err().as_deref(), Some("checksum_missing"));
    }

    #[test]
    fn module_version_comparison() {
        assert!(is_newer("4.2.3", "4.2.4"));
        assert!(is_newer("4.2.4", "4.10.0"));
        assert!(!is_newer("4.2.4", "4.2.4"));
        assert!(!is_newer("4.3.0", "4.2.9"));
    }

    #[test]
    fn conpty_cmd_smoke() {
        let exe = PathBuf::from("C:\\Windows\\System32\\cmd.exe");
        let args = vec![
            "/d".to_string(),
            "/c".to_string(),
            "echo conpty-ok".to_string(),
        ];
        let lines: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let on_line = |line: String| {
            println!("CMD: {line}");
            lines.lock().unwrap_or_else(|e| e.into_inner()).push(line);
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicU32::new(0));
        let tmp = std::env::temp_dir().join("conpty-smoke-none.txt");
        let code = run_in_conpty(
            &exe,
            &args,
            &std::env::temp_dir(),
            &tmp,
            &on_line,
            cancel,
            pid,
        )
        .expect("conpty run");
        assert_eq!(code, 0);
        let joined = lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n");
        assert!(
            joined.contains("conpty-ok"),
            "expected cmd echo output, got: {joined:?}"
        );
    }

    #[test]
    fn conpty_cancel_stops_child() {
        let exe = PathBuf::from("C:\\Windows\\System32\\cmd.exe");
        let args = vec![
            "/d".to_string(),
            "/c".to_string(),
            "ping -n 30 127.0.0.1 >nul".to_string(),
        ];
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_kill = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            cancel_kill.store(true, Ordering::SeqCst);
        });
        let started_cancel = std::time::Instant::now();
        let tmp = std::env::temp_dir().join("conpty-smoke-cancel.txt");
        let code = run_in_conpty(
            &exe,
            &args,
            &std::env::temp_dir(),
            &tmp,
            &|_| {},
            cancel,
            Arc::new(AtomicU32::new(0)),
        )
        .expect("conpty run");
        assert_eq!(code, -1);
        assert!(
            started_cancel.elapsed() < std::time::Duration::from_secs(10),
            "cancellation took too long"
        );
    }

    #[test]
    fn console_output_cleaning() {
        let line = clean_console_line("\u{1b}[32mOK\u{1b}[0m\r\u{1b}[1mDone\u{1b}[0m");
        assert_eq!(line, "Done");
        assert_eq!(clean_console_line("\u{1b}[33mwarning\u{1b}[0m"), "warning");
    }

    #[test]
    #[ignore = "network smoke test: downloads the official module into a sandbox APPDATA and runs test 0"]
    fn official_module_sandbox_smoke() {
        let old = std::env::var("APPDATA").ok();
        let sandbox = std::env::temp_dir().join(format!(
            "zapret-dpi-smoke-{}",
            std::process::id()
        ));
        std::env::set_var("APPDATA", &sandbox);
        let result: Result<(), String> = (|| {
            let rel = fetch_latest()?;
            println!("latest version: {}", rel.version);
            let (info, _backup) = install_release(&rel, 3)?;
            assert_eq!(info.version, rel.version);
            let (ok, _, _) = check_integrity()?;
            assert!(ok, "installed module must match its digest");
            let cfg = OfficialRunConfig {
                tests: "0".into(),
                domains: Vec::new(),
                concurrency: 5,
                proxy: None,
                verbose: false,
            };
            let report = reports_dir().join("smoke-report.txt");
            let lines: Mutex<Vec<String>> = Mutex::new(Vec::new());
            let on_line = |line: String| {
                println!("OUT: {line}");
                lines.lock().unwrap_or_else(|e| e.into_inner()).push(line);
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let pid = Arc::new(AtomicU32::new(0));
            let code = run_official_streaming(&cfg, &report, &on_line, cancel, pid)?;
            println!("official exit code: {code}");
            assert_eq!(code, 0, "official module batch run must succeed");
            let count = lines.lock().unwrap_or_else(|e| e.into_inner()).len();
            assert!(
                count > 0 || report.is_file(),
                "official module must produce output or a report"
            );
            remove_module()?;
            assert!(!is_installed());
            Ok(())
        })();
        if let Some(old) = old {
            std::env::set_var("APPDATA", old);
        } else {
            std::env::remove_var("APPDATA");
        }
        let _ = fs::remove_dir_all(&sandbox);
        if let Err(e) = result {
            panic!("official module sandbox smoke failed: {e}");
        }
    }
}
