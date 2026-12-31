//! WinDivert hiding (`windivert-hide`) support.
//!
//! Stores embedded or downloaded hide files, backs up and replaces driver files,
//! tracks hide state and re-applies hiding after zapret updates.
use super::*;

// ===================== Windivert hiding (windivert-hide) =====================

pub const HIDE_REPO_BASE: &str =
    "https://raw.githubusercontent.com/bol-van/zapret-win-bundle/master/windivert-hide";

/// SHA-256 of the windivert-hide files this version of ZapretDeck was checked
/// against. The files are not embedded in the exe: they are downloaded from
/// the upstream repository on demand and compared with these values. If the
/// repository files changed, the user has to confirm the new hashes explicitly.
pub const HIDE_PINNED_DLL_SHA256: &str =
    "944368b7a6eb0a97701e152a9171267db66377cc31bde415ab5da22c7a09cc43";
pub const HIDE_PINNED_SYS_SHA256: &str =
    "8da085332782708d8767bcace5327a6ec7283c17cfb85e40b03cd2323a90ddc2";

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

/// Expected SHA-256 pair of the checked windivert-hide snapshot.
pub fn pinned_hide_hashes() -> (String, String) {
    (
        HIDE_PINNED_DLL_SHA256.to_string(),
        HIDE_PINNED_SYS_SHA256.to_string(),
    )
}

/// True when both files match the snapshot this build was checked against.
pub fn hide_files_match_pinned(files: &HideFiles) -> bool {
    let (dll, sys) = files.hashes();
    dll.eq_ignore_ascii_case(HIDE_PINNED_DLL_SHA256)
        && sys.eq_ignore_ascii_case(HIDE_PINNED_SYS_SHA256)
}

/// Cache of the last successfully downloaded and verified hide files. Kept
/// under `%APPDATA%\ZapretDeck\windivert-hide\files\` so re-enabling hiding
/// after disabling or after a zapret update needs no network access.
fn hide_cache_dir() -> PathBuf {
    hide_data_dir().join("files")
}

/// Returns the cached hide files only when they still match the pinned
/// hashes; anything else is ignored and downloaded again.
pub fn read_hide_cache() -> Option<HideFiles> {
    let dir = hide_cache_dir();
    let dll = fs::read(dir.join("WinDivert.dll")).ok()?;
    let sys = fs::read(dir.join("Monkey64.sys")).ok()?;
    let files = HideFiles { dll, sys };
    if files.dll.len() < 2 || &files.dll[..2] != b"MZ" {
        return None;
    }
    if files.sys.len() < 2 || &files.sys[..2] != b"MZ" {
        return None;
    }
    if hide_files_match_pinned(&files) {
        Some(files)
    } else {
        None
    }
}

/// Saves downloaded hide files to the cache. Best effort: a cache failure
/// never affects the hiding operation itself.
pub fn save_hide_cache(files: &HideFiles) {
    let dir = hide_cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = fs::write(dir.join("WinDivert.dll"), &files.dll);
    let _ = fs::write(dir.join("Monkey64.sys"), &files.sys);
}

/// Notification shown after an update/reinstall/rollback of zapret when
/// hiding was enabled: hiding is no longer re-applied automatically.
pub fn hide_reset_notice(lang: &str) -> String {
    if lang == "ru" {
        "Скрытие WinDivert сброшено обновлением zapret. Файлы сохранены в кэше — включите скрытие снова в настройках.".to_string()
    } else {
        "WinDivert hiding was reset by the zapret update. The files are cached — enable hiding again in the settings.".to_string()
    }
}

/// Downloads the two windivert-hide files from the upstream repository into
/// memory. The caller verifies the hashes and asks the user for confirmation.
pub fn fetch_hide_repo_files() -> Result<HideFiles, String> {
    const MAX_HIDE_FILE_BYTES: usize = 8 * 1024 * 1024;
    let fetch = |name: &str| -> Result<Vec<u8>, String> {
        let url = format!("{}/{}", HIDE_REPO_BASE, name);
        let bytes = http_get_bytes(&url, &[], None, 20, MAX_HIDE_FILE_BYTES)
            .map_err(|e| format!("{name}: {e:?}"))?;
        if bytes.len() < 2 || &bytes[..2] != b"MZ" {
            return Err(format!("invalid executable {name}"));
        }
        Ok(bytes)
    };
    let dll = fetch("WinDivert.dll")?;
    let sys = fetch("Monkey64.sys")?;
    Ok(HideFiles { dll, sys })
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

