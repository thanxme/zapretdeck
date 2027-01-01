//! Integration with `Runnin4ik/dpi-detector` (MIT): managed download, install
//! and clean removal of the official PyInstaller build. The official module is
//! an external program: ZapretDeck only downloads, opens and removes it.
//!
//! The native Rust reimplementation of its checks lives in `dpi_native.rs`.

use crate::core;
use crate::tgproxy::Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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
}

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub version: String,
    pub sha256: String,
    pub saved_at: String,
}

fn valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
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
    let _ = size;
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
    })
}

pub fn fetch_latest() -> Result<ReleaseInfo, String> {
    let out = core::http_get_text(
        RELEASES_LATEST_API,
        &[("Accept", "application/vnd.github+json")],
        Some("ZapretDeck"),
        20,
    )
    .map_err(|_| "github_unreachable".to_string())?;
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
    prune_backups(keep_backups);
    Ok((info, backup_path))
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


#[cfg(test)]
mod tests {
    use super::*;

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
}