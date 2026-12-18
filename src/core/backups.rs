//! ZapretDeck backup discovery and restore.
//!
//! Scans the backups folder for ZIP archives and restores a selected archive over
//! the zapret folder.
use super::*;

/// Lists the backup folders created next to the zapret directory, newest first.
pub fn list_backups(env: &Env) -> Vec<PathBuf> {
    fn stamp(name: &str) -> &str {
        name.rsplit_once(" backup ").map(|(_, s)| s).unwrap_or(name)
    }
    let folder = env
        .base
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let parent = env
        .base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| env.base.clone());
    let prefix = format!("{folder} backup ");
    // Old backups of a canonical installation keep the previous version in
    // their name, so every canonical backup next to a canonical folder belongs
    // to it. A custom-named folder only owns backups named after itself.
    let canonical = folder
        .to_ascii_lowercase()
        .starts_with("zapret-discord-youtube-");
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(&parent) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(name) = p.file_name() {
                    let name = name.to_string_lossy().to_string();
                    if name.starts_with(&prefix)
                        || (canonical
                            && name.starts_with("zapret-discord-youtube-")
                            && name.contains(" backup "))
                    {
                        out.push((name, p));
                    }
                }
            }
        }
    }
    // Newest first by the timestamp suffix, not by the full name: the version
    // in a canonical backup name would otherwise sort before the date.
    out.sort_by(|a, b| stamp(&b.0).cmp(stamp(&a.0)).then_with(|| b.0.cmp(&a.0)));
    out.into_iter().map(|(_, p)| p).collect()
}

/// Restores files from a backup folder into the zapret directory.
/// Legacy in-place restore kept for reference and for callers that cannot
/// restart the app; the UI now goes through `update::prepare_from_dir`, which
/// also restores the bypass and records the result.
#[allow(dead_code)]
pub fn restore_backup(
    env: &Env,
    backup: &Path,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    if !backup.is_dir() {
        on_line("[ERROR] backup folder not found");
        return -1;
    }
    on_line("[INFO] Stopping zapret service and processes...");
    kill_winws(env);
    capture("net.exe", &["stop", "zapret"], &env.base);
    capture("sc.exe", &["delete", "zapret"], &env.base);
    capture("net.exe", &["stop", "WinDivert"], &env.base);
    capture("sc.exe", &["delete", "WinDivert"], &env.base);
    on_line(&format!("[INFO] Restoring from: {}", backup.display()));
    if copy_dir(backup, &env.base, true).is_err() {
        on_line("[ERROR] restore failed");
        return -1;
    }
    on_line("[INFO] Restore complete.");
    if cancel.load(Ordering::Relaxed) {
        return -1;
    }
    0
}

