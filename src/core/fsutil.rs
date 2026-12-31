//! Small filesystem helpers shared by the core subsystems.
//!
//! `write_atomic` is the single entry point for rewriting state/config files
//! that are read as a whole: the new contents are written to a temporary file
//! in the same directory, flushed to disk and then renamed over the target.
//! A crash or an error in the middle leaves the previous file intact.
use super::*;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Folder name under `%TEMP%` that holds all temporary files created by
/// ZapretDeck. Cleanup only touches this folder and only entries with the
/// prefixes below, so unrelated `zapret-*` files in `%TEMP%` are never removed.
const TEMP_DIR_NAME: &str = "ZapretDeck";

/// Name prefixes of temporary files/directories owned by ZapretDeck.
const OWN_TEMP_PREFIXES: &[&str] = &[
    "zapret-update-",
    "zapret-extract-",
    "zapret-check-",
    "zapret-list-download-",
    "zapret-hosts-",
    "windivert-hide-",
    "zapret-task-",
];

/// Creates (if needed) and returns `%TEMP%\ZapretDeck`, the only place where
/// our temporary files live.
pub(crate) fn temp_root() -> PathBuf {
    let dir = std::env::temp_dir().join(TEMP_DIR_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Returns a unique temporary path inside [`temp_root`].
pub(crate) fn unique_temp(prefix: &str) -> PathBuf {
    let id = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    temp_root().join(format!("{prefix}-{id}"))
}

/// Only entries older than this are removed by the startup/exit cleanup, so
/// files of a parallel helper process or of the current run are never touched.
const STALE_TEMP_AGE: Duration = Duration::from_secs(24 * 3600);

/// Removes stale (older than 24 hours) temporary files/directories owned by
/// ZapretDeck from `%TEMP%\ZapretDeck`. Returns the number of removed entries.
pub(crate) fn clear_own_temp_files() -> usize {
    clear_own_temp_older_than(&temp_root(), STALE_TEMP_AGE)
}

/// Removes all temporary entries owned by ZapretDeck regardless of age. Used
/// only by the explicit "reset / delete app data" cleanup.
pub(crate) fn clear_all_own_temp_files() -> usize {
    clear_own_temp_in(&temp_root())
}

/// Immediate cleanup used by tests and when the user explicitly resets data.
#[cfg_attr(not(test), allow(dead_code))]
fn clear_own_temp_in(dir: &Path) -> usize {
    clear_own_temp_older_than(dir, Duration::ZERO)
}

fn clear_own_temp_older_than(dir: &Path, min_age: Duration) -> usize {
    let mut n = 0;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !OWN_TEMP_PREFIXES.iter().any(|p| name.starts_with(p)) {
            continue;
        }
        if !min_age.is_zero() {
            let fresh = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .map(|age| age < min_age)
                .unwrap_or(true);
            if fresh {
                continue;
            }
        }
        let p = e.path();
        let ok = if p.is_dir() {
            fs::remove_dir_all(&p).is_ok()
        } else {
            fs::remove_file(&p).is_ok()
        };
        if ok {
            n += 1;
        }
    }
    n
}

/// Atomically replaces `path` with `bytes`.
///
/// The parent directory is created when missing. The temporary file lives in
/// the same directory (same volume), is synced with `sync_all` and renamed
/// over `path`; on any error it is removed and `path` is left untouched.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, &mut |file| file.write_all(bytes))
}

fn write_atomic_with(
    path: &Path,
    write: &mut dyn FnMut(&mut fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let Some(name) = path.file_name() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path has no file name",
        ));
    };
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{}.{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        seq
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn test_dir(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "zapret-fsutil-test-{tag}-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn atomic_write_creates_replaces_and_cleans_temp() {
        let root = test_dir("ok");
        let path = root.join("nested").join("settings.ini");
        write_atomic(&path, b"first=1\n").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first=1\n");
        assert!(leftovers(path.parent().unwrap()).is_empty());

        write_atomic(&path, b"second=2\n").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second=2\n");
        assert!(leftovers(path.parent().unwrap()).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_write_keeps_previous_content_and_removes_temp() {
        let root = test_dir("fail-write");
        let path = root.join("settings.ini");
        fs::write(&path, b"old=1\n").unwrap();

        let err = write_atomic_with(&path, &mut |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "simulated failure",
            ))
        })
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);

        assert_eq!(fs::read(&path).unwrap(), b"old=1\n");
        let names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["settings.ini".to_string()]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_removes_only_own_temp_entries() {
        let root = test_dir("cleanup");
        fs::write(root.join("zapret-update-1-2"), b"x").unwrap();
        fs::write(root.join("zapret-check-1-2.zip"), b"x").unwrap();
        fs::create_dir_all(root.join("zapret-extract-1-2").join("sub")).unwrap();
        fs::write(root.join("windivert-hide-dll-1-2"), b"x").unwrap();
        // Not ours: foreign objects and unrelated files must survive.
        fs::write(root.join("zapret-foo"), b"x").unwrap();
        fs::write(root.join("zapret_old"), b"x").unwrap();
        fs::write(root.join("notifications-rust.txt"), b"x").unwrap();

        assert_eq!(clear_own_temp_in(&root), 4);
        assert!(!root.join("zapret-update-1-2").exists());
        assert!(!root.join("zapret-check-1-2.zip").exists());
        assert!(!root.join("zapret-extract-1-2").exists());
        assert!(!root.join("windivert-hide-dll-1-2").exists());
        assert!(root.join("zapret-foo").is_file());
        assert!(root.join("zapret_old").is_file());
        assert!(root.join("notifications-rust.txt").is_file());
        // A missing folder is not an error.
        assert_eq!(clear_own_temp_in(&root.join("missing")), 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_skips_fresh_owned_entries() {
        let root = test_dir("cleanup-fresh");
        fs::write(root.join("zapret-update-1-2"), b"x").unwrap();
        fs::write(root.join("zapret-task-1-2.xml"), b"x").unwrap();
        // Fresh entries survive the 24-hour cleanup but are removed when the
        // age threshold is zero (explicit reset / test helper).
        assert_eq!(clear_own_temp_older_than(&root, Duration::from_secs(3600)), 0);
        assert!(root.join("zapret-update-1-2").is_file());
        assert_eq!(clear_own_temp_in(&root), 2);
        assert!(!root.join("zapret-update-1-2").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unique_temp_lives_under_zapretdeck_folder() {
        let p = unique_temp("zapret-update");
        let dir = std::env::temp_dir().join("ZapretDeck");
        assert_eq!(p.parent(), Some(dir.as_path()));
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("zapret-update-"), "{name}");
        assert!(dir.is_dir());
    }

    #[test]
    fn failed_rename_keeps_target_and_removes_temp() {
        let root = test_dir("fail-rename");
        // A directory at the destination path makes the final rename fail.
        let path = root.join("settings.ini");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("keep.txt"), b"keep").unwrap();

        assert!(write_atomic(&path, b"new=2\n").is_err());
        assert!(path.is_dir());
        assert!(path.join("keep.txt").is_file());
        assert!(leftovers(&root).is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
