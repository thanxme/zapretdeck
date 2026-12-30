//! Active fake-packet files (`ACTIVE_*.bin`) management and backup/restore.
//!
//! Allows replacing fake files from bundled sources and reverting to defaults.
use super::*;

/// Lists the fake packet files available in the bin folder (mirrors the WPF app).
pub fn list_fake_files(env: &Env) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(env.bin()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.to_lowercase().ends_with(".bin")
                && !name.to_uppercase().starts_with("ACTIVE_")
            {
                out.push(name);
            }
        }
    }
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    out
}

pub(crate) const FAKE_DISCORD_FILE: &str = "ACTIVE_DISCORD_UDP.bin";
pub(crate) const FAKE_GAME_FILE: &str = "ACTIVE_GAME_UDP.bin";

pub(crate) fn fakes_data_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("fakes")
}

/// Replaces the active fake packet for Discord or game UDP.
pub fn replace_fake(env: &Env, kind: &str, source: &str) -> bool {
    let target = match kind {
        "discord" => FAKE_DISCORD_FILE,
        "game" => FAKE_GAME_FILE,
        _ => return false,
    };
    let src = env.bin().join(source);
    if !src.is_file() {
        return false;
    }
    fs::copy(src, env.bin().join(target)).is_ok()
}

/// Finds which candidate `.bin` currently has the same bytes as the active
/// file for `kind` ("discord" | "game"). Returns None if the active file
/// matches none of the files in `bin` (or is missing).
pub fn fake_source_for(env: &Env, kind: &str) -> Option<String> {
    let target = match kind {
        "discord" => FAKE_DISCORD_FILE,
        "game" => FAKE_GAME_FILE,
        _ => return None,
    };
    let current = fs::read(env.bin().join(target)).ok()?;
    for name in list_fake_files(env) {
        if let Ok(bytes) = fs::read(env.bin().join(&name)) {
            if bytes == current {
                return Some(name);
            }
        }
    }
    None
}

/// Copies the current active fake pair into the pending backup folder before a
/// change. The pending backup only replaces the previous backup after at least
/// one file was actually changed (`commit_fake_backup`).
pub fn backup_active_fakes(env: &Env) -> bool {
    let dir = fakes_data_dir().join("pending");
    let _ = fs::remove_dir_all(&dir);
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut any = false;
    for name in [FAKE_DISCORD_FILE, FAKE_GAME_FILE] {
        let src = env.bin().join(name);
        if src.is_file() && fs::copy(&src, dir.join(name)).is_ok() {
            any = true;
        }
    }
    any
}

pub fn commit_fake_backup() {
    let root = fakes_data_dir();
    let pending = root.join("pending");
    let backup = root.join("backup");
    if !pending.is_dir() {
        return;
    }
    let _ = fs::remove_dir_all(&backup);
    if fs::rename(&pending, &backup).is_err() {
        let _ = fs::remove_dir_all(&backup);
        let _ = fs::create_dir_all(&backup);
        for name in [FAKE_DISCORD_FILE, FAKE_GAME_FILE] {
            let src = pending.join(name);
            if src.is_file() {
                let _ = fs::copy(&src, backup.join(name));
            }
        }
        let _ = fs::remove_dir_all(&pending);
    }
}

pub fn has_fake_backup() -> bool {
    let dir = fakes_data_dir().join("backup");
    dir.join(FAKE_DISCORD_FILE).is_file() || dir.join(FAKE_GAME_FILE).is_file()
}

pub fn discard_fake_backup_pending() {
    let _ = fs::remove_dir_all(fakes_data_dir().join("pending"));
}

/// Restores the pair saved by `backup_active_fakes` and drops the backup.
pub fn restore_active_fakes_backup(env: &Env) -> bool {
    let dir = fakes_data_dir().join("backup");
    let mut ok = false;
    for name in [FAKE_DISCORD_FILE, FAKE_GAME_FILE] {
        let src = dir.join(name);
        if src.is_file() && fs::copy(&src, env.bin().join(name)).is_ok() {
            ok = true;
        }
    }
    if ok {
        let _ = fs::remove_dir_all(&dir);
    }
    ok
}

/// Remembers the pair that came with the installed zapret version. Called at
/// startup; after a zapret update (version change) the reference is refreshed
/// from the freshly installed release files.
pub fn ensure_fake_defaults(env: &Env) {
    let dir = fakes_data_dir().join("default");
    let ver = local_version(env);
    let ver_path = dir.join("version.txt");
    let same_ver = fs::read_to_string(&ver_path)
        .map(|s| s.trim().to_string() == ver)
        .unwrap_or(false);
    if same_ver
        && dir.join(FAKE_DISCORD_FILE).is_file()
        && dir.join(FAKE_GAME_FILE).is_file()
    {
        return;
    }
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut ok = true;
    for name in [FAKE_DISCORD_FILE, FAKE_GAME_FILE] {
        let src = env.bin().join(name);
        if !src.is_file() || fs::copy(&src, dir.join(name)).is_err() {
            ok = false;
        }
    }
    if ok {
        let _ = write_atomic(&ver_path, ver.as_bytes());
    }
}

pub fn has_fake_defaults() -> bool {
    let dir = fakes_data_dir().join("default");
    dir.join(FAKE_DISCORD_FILE).is_file() && dir.join(FAKE_GAME_FILE).is_file()
}

/// Copies the remembered standard pair over the active fake files.
pub fn reset_active_fakes_to_default(env: &Env) -> bool {
    let dir = fakes_data_dir().join("default");
    let mut ok = true;
    for name in [FAKE_DISCORD_FILE, FAKE_GAME_FILE] {
        let src = dir.join(name);
        if !src.is_file() || fs::copy(&src, env.bin().join(name)).is_err() {
            ok = false;
        }
    }
    ok
}

