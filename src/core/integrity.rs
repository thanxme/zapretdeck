//! File integrity verification against a reference zapret version.
//!
//! Hashes installed files, classifies extras (user data, working flags, unrelated)
//! and supports user exclusions persisted in settings.
use super::*;

#[derive(Clone, Default)]
pub struct FileCheck {
    pub version: String,
    pub checked_at: String,
    pub missing: Vec<String>,
    pub modified: Vec<String>,
    // Extra files that look like part of zapret (strategies, bin/lua/utils).
    pub extra: Vec<String>,
    // Files outside the zapret structure and not excluded by the user.
    pub foreign: Vec<String>,
    pub hide_active: bool,
    pub hide_mismatch: bool,
}

impl FileCheck {
    /// Critical findings: missing or modified official files and a broken
    /// WinDivert-hide state. Extra files are informational only.
    pub fn critical_count(&self) -> usize {
        self.missing.len()
            + self.modified.len()
            + usize::from(self.hide_mismatch)
    }

    pub fn has_issues(&self) -> bool {
        self.critical_count() > 0
    }

    pub fn save(&self) {
        let path = integrity_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let mut out = String::new();
        out.push_str(&format!("version={}\n", self.version));
        out.push_str(&format!("checked_at={}\n", self.checked_at));
        out.push_str(&format!(
            "hide_active={}\n",
            if self.hide_active { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "hide_mismatch={}\n",
            if self.hide_mismatch { 1 } else { 0 }
        ));
        for p in &self.missing {
            out.push_str(&format!("missing={p}\n"));
        }
        for p in &self.modified {
            out.push_str(&format!("modified={p}\n"));
        }
        for p in &self.extra {
            out.push_str(&format!("extra={p}\n"));
        }
        for p in &self.foreign {
            out.push_str(&format!("foreign={p}\n"));
        }
        let _ = fs::write(path, out);
    }

    pub fn load() -> Option<Self> {
        let text = fs::read_to_string(integrity_path()).ok()?;
        let mut r = FileCheck::default();
        let mut any = false;
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "version" => {
                    r.version = value.to_string();
                    any = true;
                }
                "checked_at" => {
                    r.checked_at = value.to_string();
                    any = true;
                }
                "hide_active" => {
                    r.hide_active = value == "1";
                    any = true;
                }
                "hide_mismatch" => {
                    r.hide_mismatch = value == "1";
                    any = true;
                }
                "missing" => r.missing.push(value.to_string()),
                "modified" => r.modified.push(value.to_string()),
                "extra" => r.extra.push(value.to_string()),
                "foreign" => r.foreign.push(value.to_string()),
                _ => {}
            }
        }
        if any {
            Some(r)
        } else {
            None
        }
    }
}

pub fn integrity_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("integrity-rust.txt")
}

pub fn clear_saved_integrity() {
    let _ = fs::remove_file(integrity_path());
}

/// Age of the saved integrity report in seconds, if one exists.
pub fn integrity_report_age_secs() -> Option<u64> {
    let modified = fs::metadata(integrity_path()).ok()?.modified().ok()?;
    std::time::SystemTime::now()
        .duration_since(modified)
        .ok()
        .map(|d| d.as_secs())
}

/// Normalizes a manual integrity exclusion: relative path with `/`, lower-case;
/// folder patterns end with `/`.
pub fn normalize_exclusion_pattern(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/").to_lowercase();
    while s.starts_with('/') {
        s.remove(0);
    }
    let is_dir = s.ends_with('/');
    while s.ends_with('/') {
        s.pop();
    }
    if s.is_empty() {
        return String::new();
    }
    if is_dir {
        s.push('/');
    }
    s
}

pub fn extra_is_excluded(rel_lower: &str, patterns: &[String]) -> bool {
    let rel = rel_lower.replace('\\', "/").to_lowercase();
    patterns.iter().any(|p| {
        if p.ends_with('/') {
            rel.starts_with(p.as_str())
        } else {
            rel == *p
        }
    })
}

pub(crate) fn walk_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn rec(root: &Path, dir: &Path, out: &mut Vec<String>) {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    rec(root, &p, out);
                } else if let Ok(rel) = p.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    rec(root, root, &mut out);
    out
}

pub(crate) fn count_copy_files(root: &Path, skip_app: bool) -> usize {
    walk_files(root)
        .into_iter()
        .filter(|rel| !skip_app || !is_app_file(&root.join(rel)))
        .count()
}

pub(crate) fn file_sha256(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|bytes| sha256_hex(&bytes))
}

pub(crate) fn folder_version(env: &Env) -> String {
    const PREFIX: &str = "zapret-discord-youtube-";
    let name = env
        .base
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match (name.get(..PREFIX.len()), name.get(PREFIX.len()..)) {
        (Some(head), Some(tail)) if head.eq_ignore_ascii_case(PREFIX) => {
            tail.trim().to_string()
        }
        _ => String::new(),
    }
}

/// Installed version from service.bat, falling back to the canonical folder
/// name. Returns an empty string when neither is recognised.
pub fn installed_or_folder_version(env: &Env) -> String {
    let v = local_version(env);
    if v != "0.0.0" {
        return v;
    }
    folder_version(env)
}

/// Version whose reference archive should be used for checks / reinstall:
/// installed version, folder name, or the latest GitHub release.
pub fn resolve_reference_version(env: &Env) -> Result<String, NetError> {
    let v = installed_or_folder_version(env);
    if !v.is_empty() && v != "0.0.0" {
        Ok(v)
    } else {
        remote_version()
    }
}

pub(crate) fn is_manager_exe_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("zapret-ui-rust.exe")
        || name.eq_ignore_ascii_case("zapretdeck.exe")
        || name.eq_ignore_ascii_case("zapretmanager.exe")
}

/// Official files whose contents are updated independently of the release
/// archive (lists, test targets): presence is checked, hashes are not.
pub(crate) fn is_user_data_official(rel_lower: &str) -> bool {
    rel_lower.starts_with("lists/")
        || rel_lower == "utils/targets.txt"
        || rel_lower == "bin/active_discord_udp.bin"
        || rel_lower == "bin/active_game_udp.bin"
}

/// Flags and backups created/removed by the manager or the original scripts
/// while operating: they are optional and never count as missing, modified or
/// extra.
pub(crate) fn is_working_flag(rel_lower: &str) -> bool {
    let fname = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    matches!(
        fname,
        "game_filter.enabled"
            | "youtube_ws.enabled"
            | "check_updates.enabled"
            | "ipset_switched.flag"
            | "ipset-all.txt.backup"
    )
}

/// Working files and user data that should never be reported as unexpected
/// extra files.
pub(crate) fn is_ignored_extra(rel_lower: &str) -> bool {
    let fname = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    if is_manager_exe_name(fname) {
        return true;
    }
    is_working_flag(rel_lower)
}

pub(crate) fn is_hide_special(rel_lower: &str) -> bool {
    matches!(
        rel_lower,
        "bin/windivert.dll" | "bin/windivert64.sys" | "bin/monkey64.sys"
    )
}

/// Whether an extra file looks related to zapret: strategies/scripts in the
/// root and files inside the zapret service folders. Everything else (root
/// documents, images, arbitrary folders) is treated as unrelated.
pub(crate) fn is_zapret_related_extra(rel_lower: &str) -> bool {
    if rel_lower.starts_with("bin/")
        || rel_lower.starts_with("lua/")
        || rel_lower.starts_with("utils/")
        || rel_lower.starts_with("lists/")
        || rel_lower.starts_with("fakes/")
    {
        return true;
    }
    if !rel_lower.contains('/') {
        let ext = rel_lower
            .rsplit_once('.')
            .map(|(_, e)| e)
            .unwrap_or_default();
        return matches!(ext, "bat" | "lua" | "cmd");
    }
    false
}

/// Unrelated files currently present in the zapret folder (used by the
/// reinstall confirmation; manual integrity exclusions do not hide them from
/// that warning because a clean reinstall deletes the whole folder).
pub fn count_foreign_files(env: &Env) -> usize {
    if !env.base.is_dir() {
        return 0;
    }
    walk_files(&env.base)
        .into_iter()
        .filter(|rel| {
            let low = rel.to_lowercase();
            !is_ignored_extra(&low) && !is_zapret_related_extra(&low)
        })
        .count()
}

pub fn check_files(
    env: &Env,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> Result<FileCheck, NetError> {
    let mut noop = |_: &'static str, _: Option<f32>| {};
    check_files_with_progress(env, on_line, cancel, &mut noop)
}

/// Progress-aware file integrity check. Stage tokens: "download" (byte
/// fraction), "extract", "hash" (file fraction).
pub fn check_files_with_progress(
    env: &Env,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&'static str, Option<f32>),
) -> Result<FileCheck, NetError> {
    let version = resolve_reference_version(env)?;
    let url = release_url(&version);
    on_line(&format!("[INFO] Downloading reference archive {version}..."));
    let cwd = if env.base.is_dir() {
        env.base.clone()
    } else {
        PathBuf::from(".")
    };

    let zip = unique_temp("zapret-check").with_extension("zip");
    let extract = unique_temp("zapret-check-extract");
    let result = (|| -> Result<FileCheck, NetError> {
        let mut download_progress = |frac: Option<f32>| on_progress("download", frac);
        if let Err(err) = download_file_with_progress(
            &url,
            &zip,
            &cwd,
            None,
            0,
            0,
            &mut download_progress,
            cancel,
        ) {
            on_line(match err {
                NetError::GithubUnavailable => "[ERROR] GitHub is unreachable",
                NetError::Failed => {
                    "[ERROR] Could not download the reference archive."
                }
            });
            return Err(err);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Failed);
        }

        on_progress("extract", None);
        let _ = fs::create_dir_all(&extract);
        let zip_s = zip.to_string_lossy().to_string();
        let ext_s = extract.to_string_lossy().to_string();
        let (code, _) = capture("tar.exe", &["-xf", &zip_s, "-C", &ext_s], &cwd);
        if code != 0 {
            on_line("[ERROR] Could not extract the reference archive.");
            return Err(NetError::Failed);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Failed);
        }

        let mut source = extract.clone();
        if let Ok(rd) = fs::read_dir(&extract) {
            let dirs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            if dirs.len() == 1 {
                source = dirs[0].clone();
            }
        }

        // lower-case relative path -> original relative path
        let mut expected: HashMap<String, String> = HashMap::new();
        for rel in walk_files(&source) {
            expected.insert(rel.to_lowercase(), rel);
        }
        if expected.is_empty() {
            on_line("[ERROR] The reference archive is empty.");
            return Err(NetError::Failed);
        }
        let mut local: HashMap<String, String> = HashMap::new();
        if env.base.is_dir() {
            for rel in walk_files(&env.base) {
                local.insert(rel.to_lowercase(), rel);
            }
        }

        let settings = Settings::load();
        let hide_active =
            env.valid() && settings.hide_windivert && hide_state(env) == HideState::Hidden;
        let hide_mismatch = settings.hide_windivert && !hide_active;

        let mut missing = Vec::new();
        let mut modified = Vec::new();
        let mut extra = Vec::new();
        let mut foreign = Vec::new();

        let mut exp_keys: Vec<String> = expected.keys().cloned().collect();
        exp_keys.sort();
        let total_compare = exp_keys.len().max(1);
        let mut compared = 0usize;
        on_progress("hash", Some(0.0));
        for low in &exp_keys {
            if hide_active && is_hide_special(low) {
                continue;
            }
            if is_working_flag(low) {
                continue;
            }
            let rel = &expected[low];
            match local.get(low) {
                None => {
                    missing.push(rel.clone());
                    compared += 1;
                }
                Some(local_rel) => {
                    if is_user_data_official(low) {
                        continue;
                    }
                    let a = env.base.join(local_rel);
                    let b = source.join(rel);
                    let same = match (file_sha256(&a), file_sha256(&b)) {
                        (Some(ha), Some(hb)) => ha == hb,
                        _ => false,
                    };
                    compared += 1;
                    if !same {
                        modified.push(rel.clone());
                    }
                }
            }
            if compared % 4 == 0 || compared == exp_keys.len() {
                on_progress(
                    "hash",
                    Some((compared as f32 / total_compare as f32).clamp(0.0, 1.0)),
                );
            }
        }
        on_progress("hash", Some(1.0));
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Failed);
        }

        let mut loc_keys: Vec<String> = local.keys().cloned().collect();
        loc_keys.sort();
        for low in &loc_keys {
            if expected.contains_key(low) {
                continue;
            }
            if hide_active && is_hide_special(low) {
                continue;
            }
            if is_ignored_extra(low) {
                continue;
            }
            if extra_is_excluded(low, &settings.integrity_excluded) {
                continue;
            }
            if is_zapret_related_extra(low) {
                extra.push(local[low].clone());
            } else {
                foreign.push(local[low].clone());
            }
        }

        missing.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
        modified.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
        extra.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
        foreign.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));

        on_line(&format!(
            "[INFO] Reference archive: {} file(s); local: {} file(s).",
            expected.len(),
            local.len()
        ));
        on_line(&format!(
            "[INFO] Missing: {}, modified: {}, extra zapret: {}, foreign: {}, hide active: {}, hide mismatch: {}",
            missing.len(),
            modified.len(),
            extra.len(),
            foreign.len(),
            hide_active,
            hide_mismatch
        ));

        Ok(FileCheck {
            version: version.clone(),
            checked_at: now_string(),
            missing,
            modified,
            extra,
            foreign,
            hide_active,
            hide_mismatch,
        })
    })();

    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir_all(&extract);
    result
}

