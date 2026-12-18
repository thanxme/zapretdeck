//! WinDivert hiding (`windivert-hide`) support.
//!
//! Stores embedded or downloaded hide files, backs up and replaces driver files,
//! tracks hide state and re-applies hiding after zapret updates.
use super::*;

// ===================== Windivert hiding (windivert-hide) =====================

pub(crate) const HIDE_EMBEDDED_DLL: &[u8] =
    include_bytes!("../../assets/windivert-hide/WinDivert.dll");
pub(crate) const HIDE_EMBEDDED_SYS: &[u8] =
    include_bytes!("../../assets/windivert-hide/Monkey64.sys");
pub const HIDE_REPO_BASE: &str =
    "https://raw.githubusercontent.com/bol-van/zapret-win-bundle/master/windivert-hide";

#[derive(Clone)]
pub struct HideFiles {
    pub dll: Vec<u8>,
    pub sys: Vec<u8>,
}

impl HideFiles {
    pub fn hashes(&self) -> (String, String) {
        (sha256_hex(&self.dll), sha256_hex(&self.sys))
    }
}

pub fn hide_embedded_files() -> HideFiles {
    HideFiles {
        dll: HIDE_EMBEDDED_DLL.to_vec(),
        sys: HIDE_EMBEDDED_SYS.to_vec(),
    }
}

pub fn hide_embedded_hashes() -> (String, String) {
    hide_embedded_files().hashes()
}

/// Downloads the two windivert-hide files from the `main` branch of the
/// upstream repository into memory. Used only for the SHA-256 check and as an
/// optional source when the embedded snapshot differs from the repository.
pub fn fetch_hide_repo_files() -> Result<HideFiles, String> {
    let dll_path = unique_temp("windivert-hide-dll");
    let sys_path = unique_temp("windivert-hide-sys");
    let fetch = |name: &str, path: &Path| -> Result<Vec<u8>, String> {
        let url = format!("{}/{}", HIDE_REPO_BASE, name);
        let path_s = path.to_string_lossy().to_string();
        let (code, out) = capture(
            "curl.exe",
            &["-fsSL", "--max-time", "20", "-o", &path_s, &url],
            Path::new("."),
        );
        if code != 0 {
            return Err(format!("curl {name}: exit {code} {}", out.trim()));
        }
        let bytes = fs::read(path).map_err(|e| format!("read {name}: {e}"))?;
        if bytes.len() < 2 || &bytes[..2] != b"MZ" {
            return Err(format!("invalid executable {name}"));
        }
        Ok(bytes)
    };
    let result = (|| {
        let dll = fetch("WinDivert.dll", &dll_path)?;
        let sys = fetch("Monkey64.sys", &sys_path)?;
        Ok(HideFiles { dll, sys })
    })();
    let _ = fs::remove_file(&dll_path);
    let _ = fs::remove_file(&sys_path);
    result
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HideState {
    Normal,
    Hidden,
    Unknown,
}

pub(crate) fn hide_data_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("windivert-hide")
}

pub(crate) fn sanitize_version(v: &str) -> String {
    let s: String = v
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    if s.is_empty() {
        "unknown".into()
    } else {
        s
    }
}

pub(crate) fn hide_backup_dir(env: &Env) -> PathBuf {
    hide_data_dir()
        .join("original")
        .join(sanitize_version(&local_version(env)))
}

pub fn hide_state(env: &Env) -> HideState {
    let bin = env.bin();
    let dll_ok = bin.join("WinDivert.dll").is_file();
    let sys_ok = bin.join("WinDivert64.sys").is_file();
    let monkey_ok = bin.join("Monkey64.sys").is_file();
    if !dll_ok {
        HideState::Unknown
    } else if sys_ok && !monkey_ok {
        HideState::Normal
    } else if !sys_ok && monkey_ok {
        HideState::Hidden
    } else {
        HideState::Unknown
    }
}

pub(crate) fn hide_backup_exists(env: &Env) -> bool {
    let dir = hide_backup_dir(env);
    dir.join("WinDivert.dll").is_file() && dir.join("WinDivert64.sys").is_file()
}

/// Replaces WinDivert with the hidden Monkey driver pair. The caller must
/// stop the running bypass and unload the driver services first.
pub fn enable_hidden_driver(env: &Env, files: &HideFiles, source: &str) -> Result<(), String> {
    if !env.valid() {
        return Err("env".into());
    }
    match hide_state(env) {
        HideState::Normal => {}
        HideState::Hidden => return Err("already_hidden".into()),
        HideState::Unknown => return Err("unknown_state".into()),
    }
    let bin = env.bin();
    let dll_path = bin.join("WinDivert.dll");
    let sys_path = bin.join("WinDivert64.sys");
    let orig_dll = fs::read(&dll_path).map_err(|e| format!("read WinDivert.dll: {e}"))?;
    let orig_sys = fs::read(&sys_path).map_err(|e| format!("read WinDivert64.sys: {e}"))?;
    let backup = hide_backup_dir(env);
    let _ = fs::remove_dir_all(&backup);
    if let Some(parent) = backup.parent() {
        let _ = fs::create_dir_all(parent);
    }
    (|| -> Result<(), String> {
        fs::create_dir_all(&backup).map_err(|e| format!("backup dir: {e}"))?;
        fs::write(backup.join("WinDivert.dll"), &orig_dll)
            .map_err(|e| format!("backup WinDivert.dll: {e}"))?;
        fs::write(backup.join("WinDivert64.sys"), &orig_sys)
            .map_err(|e| format!("backup WinDivert64.sys: {e}"))?;
        let _ = fs::write(backup.join("source.txt"), source.as_bytes());
        Ok(())
    })()
    .map_err(|e| {
        let _ = fs::remove_dir_all(&backup);
        e
    })?;

    let apply = (|| -> Result<(), String> {
        fs::write(&dll_path, &files.dll).map_err(|e| format!("write WinDivert.dll: {e}"))?;
        if sys_path.exists() {
            fs::remove_file(&sys_path).map_err(|e| format!("remove WinDivert64.sys: {e}"))?;
        }
        fs::write(bin.join("Monkey64.sys"), &files.sys)
            .map_err(|e| format!("write Monkey64.sys: {e}"))?;
        Ok(())
    })();
    if let Err(e) = apply {
        let _ = fs::write(&dll_path, &orig_dll);
        let _ = fs::write(&sys_path, &orig_sys);
        let _ = fs::remove_file(bin.join("Monkey64.sys"));
        let _ = fs::remove_file(backup.join("source.txt"));
        let _ = fs::remove_dir_all(&backup);
        return Err(e);
    }
    Ok(())
}

/// Restores the original WinDivert files saved by `enable_hidden_driver`.
/// The caller must stop the running bypass and unload the driver services
/// first (and recreate the WinDivert driver before restarting the bypass).
pub fn disable_hidden_driver(env: &Env) -> Result<(), String> {
    if !env.valid() {
        return Err("env".into());
    }
    match hide_state(env) {
        HideState::Normal => return Ok(()),
        HideState::Hidden => {}
        HideState::Unknown => return Err("unknown_state".into()),
    }
    let backup = hide_backup_dir(env);
    let orig_dll = fs::read(backup.join("WinDivert.dll"))
        .map_err(|_| "missing_backup".to_string())?;
    let orig_sys = fs::read(backup.join("WinDivert64.sys"))
        .map_err(|_| "missing_backup".to_string())?;
    let bin = env.bin();
    let dll_path = bin.join("WinDivert.dll");
    let sys_path = bin.join("WinDivert64.sys");
    let monkey_path = bin.join("Monkey64.sys");
    let cur_dll = fs::read(&dll_path).ok();
    let cur_monkey = fs::read(&monkey_path).ok();
    let apply = (|| -> Result<(), String> {
        fs::write(&dll_path, &orig_dll).map_err(|e| format!("restore WinDivert.dll: {e}"))?;
        fs::write(&sys_path, &orig_sys).map_err(|e| format!("restore WinDivert64.sys: {e}"))?;
        if monkey_path.exists() {
            fs::remove_file(&monkey_path).map_err(|e| format!("remove Monkey64.sys: {e}"))?;
        }
        Ok(())
    })();
    if let Err(e) = apply {
        if let Some(b) = cur_dll {
            let _ = fs::write(&dll_path, b);
        }
        if let Some(b) = cur_monkey {
            let _ = fs::write(&monkey_path, b);
        }
        let _ = fs::remove_file(&sys_path);
        return Err(e);
    }
    Ok(())
}

/// Drops the saved original files after hiding was successfully disabled and
/// the bypass was restored.
pub fn clear_hide_backup(env: &Env) {
    let _ = fs::remove_dir_all(hide_backup_dir(env));
}

/// Re-applies hiding after zapret files were updated/rolled back, without any
/// UI. `source` is the source remembered by the user ("exe" or "repo").
/// Returns Err if the new driver is incompatible or the files are unavailable;
/// the caller then turns the setting off and raises a warning notification.
pub fn reapply_hide_after_update(env: &Env, source: &str) -> Result<(), String> {
    if hide_state(env) == HideState::Hidden {
        return if hide_backup_exists(env) {
            Ok(())
        } else {
            Err("missing_backup".into())
        };
    }
    let files = if source == "repo" {
        fetch_hide_repo_files()?
    } else {
        hide_embedded_files()
    };
    if hide_state(env) != HideState::Normal {
        return Err("unknown_state".into());
    }
    let official_sys = fs::read(env.bin().join("WinDivert64.sys"))
        .map_err(|e| format!("read updated WinDivert64.sys: {e}"))?;
    if official_sys != files.sys {
        return Err("incompatible".into());
    }
    enable_hidden_driver(env, &files, source)
}

pub(crate) fn pending_notice_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("pending-notice.txt")
}

pub fn set_pending_notice(text: &str) {
    let path = pending_notice_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, text);
}

pub fn take_pending_notice() -> Option<String> {
    let path = pending_notice_path();
    let text = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    let text = text.trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

