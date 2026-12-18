//! Rotating log files for the application, zapret engine, Telegram proxy and DPI detector.
//!
//! Each log has a size-bounded rotation chain; reads return tail lines for the UI.
//! AppData paths honor the current `APPDATA` environment (used by sandbox tests).
use super::*;

// ===================== application log files =====================

pub(crate) const APP_LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const APP_LOG_ROTATED: usize = 2; // app.1.log, app.2.log + current app.log

pub fn logs_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("logs")
}

pub fn app_log_path() -> PathBuf {
    logs_dir().join("app.log")
}

pub(crate) fn rotated_log_path(idx: usize) -> PathBuf {
    logs_dir().join(format!("app.{idx}.log"))
}

/// Appends one already formatted line to `logs\app.log`, rotating the file
/// when it grows past 2 MB. Keeps `app.log`, `app.1.log`, `app.2.log`
/// (at most ~6 MB total).
pub fn append_app_log(line: &str) {
    let dir = logs_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let current = app_log_path();
    let size = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);
    let addition = line.len() as u64 + 2;
    if size > 0 && size + addition > APP_LOG_MAX_BYTES {
        let _ = fs::remove_file(rotated_log_path(APP_LOG_ROTATED));
        for idx in (1..APP_LOG_ROTATED).rev() {
            let from = rotated_log_path(idx);
            let to = rotated_log_path(idx + 1);
            if from.is_file() {
                let _ = fs::rename(&from, &to);
            }
        }
        if current.is_file() {
            let _ = fs::rename(&current, rotated_log_path(1));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&current)
    {
        let _ = writeln!(f, "{line}");
    }
}

pub fn clear_app_logs() {
    let _ = fs::remove_file(app_log_path());
    for idx in 1..=APP_LOG_ROTATED {
        let _ = fs::remove_file(rotated_log_path(idx));
    }
    // Also drop the "Save to file" copy and the logs folder when empty.
    if let Some(app_dir) = logs_dir().parent() {
        let _ = fs::remove_file(app_dir.join("last-log-rust.txt"));
    }
    let _ = fs::remove_dir(logs_dir());
}

pub fn zapret_log_path() -> PathBuf {
    logs_dir().join("zapret.log")
}

pub(crate) fn rotated_zapret_log_path(idx: usize) -> PathBuf {
    logs_dir().join(format!("zapret.{idx}.log"))
}

pub(crate) static ZAPRET_LOG_LOCK: Mutex<()> = Mutex::new(());

/// Appends one formatted line to `logs\zapret.log` with the same rotation
/// policy as the application log (2 MB per file, 2 rotated copies).
pub fn append_zapret_log(line: &str) {
    let _guard = ZAPRET_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = logs_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let current = zapret_log_path();
    let size = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);
    let addition = line.len() as u64 + 2;
    if size > 0 && size + addition > APP_LOG_MAX_BYTES {
        let _ = fs::remove_file(rotated_zapret_log_path(APP_LOG_ROTATED));
        for idx in (1..APP_LOG_ROTATED).rev() {
            let from = rotated_zapret_log_path(idx);
            let to = rotated_zapret_log_path(idx + 1);
            if from.is_file() {
                let _ = fs::rename(&from, &to);
            }
        }
        if current.is_file() {
            let _ = fs::rename(&current, rotated_zapret_log_path(1));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&current)
    {
        let _ = writeln!(f, "{line}");
    }
}

pub fn clear_zapret_logs() {
    let _guard = ZAPRET_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_file(zapret_log_path());
    for idx in 1..=APP_LOG_ROTATED {
        let _ = fs::remove_file(rotated_zapret_log_path(idx));
    }
    let _ = fs::remove_dir(logs_dir());
}

pub fn read_zapret_log_tail(max_lines: usize) -> Vec<String> {
    let mut out: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for idx in (1..=APP_LOG_ROTATED).rev() {
        paths.push(rotated_zapret_log_path(idx));
    }
    paths.push(zapret_log_path());
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push_back(line.to_string());
            while out.len() > max_lines {
                out.pop_front();
            }
        }
    }
    out.into_iter().collect()
}

pub fn tgproxy_log_path() -> PathBuf {
    logs_dir().join("tgproxy.log")
}

pub(crate) fn rotated_tgproxy_log_path(idx: usize) -> PathBuf {
    logs_dir().join(format!("tgproxy.{idx}.log"))
}

// Serializes manager-side appends (UI actions) with native engine appends.
pub(crate) static TGPROXY_LOG_LOCK: Mutex<()> = Mutex::new(());

/// Appends one formatted line to `logs\tgproxy.log` with the same rotation
/// policy as the main application log (2 MB per file, 2 rotated copies).
pub fn append_tgproxy_log(line: &str) {
    let _guard = TGPROXY_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = logs_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let current = tgproxy_log_path();
    let size = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);
    let addition = line.len() as u64 + 2;
    if size > 0 && size + addition > APP_LOG_MAX_BYTES {
        let _ = fs::remove_file(rotated_tgproxy_log_path(APP_LOG_ROTATED));
        for idx in (1..APP_LOG_ROTATED).rev() {
            let from = rotated_tgproxy_log_path(idx);
            let to = rotated_tgproxy_log_path(idx + 1);
            if from.is_file() {
                let _ = fs::rename(&from, &to);
            }
        }
        if current.is_file() {
            let _ = fs::rename(&current, rotated_tgproxy_log_path(1));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&current)
    {
        let _ = writeln!(f, "{line}");
    }
}

pub fn clear_tgproxy_logs() {
    let _guard = TGPROXY_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_file(tgproxy_log_path());
    for idx in 1..=APP_LOG_ROTATED {
        let _ = fs::remove_file(rotated_tgproxy_log_path(idx));
    }
    let _ = fs::remove_dir(logs_dir());
}

pub(crate) const DPI_LOG_BASE: &str = "dpi";
pub(crate) const DPI_OFFICIAL_LOG_BASE: &str = "dpi-official";

pub fn dpi_log_path() -> PathBuf {
    logs_dir().join(format!("{DPI_LOG_BASE}.log"))
}

pub fn dpi_official_log_path() -> PathBuf {
    logs_dir().join(format!("{DPI_OFFICIAL_LOG_BASE}.log"))
}

pub(crate) fn rotated_dpi_log_path(base: &str, idx: usize) -> PathBuf {
    logs_dir().join(format!("{base}.{idx}.log"))
}

pub(crate) static DPI_LOG_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn append_dpi_named(base: &str, line: &str) {
    let dir = logs_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let current = dir.join(format!("{base}.log"));
    let size = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);
    let addition = line.len() as u64 + 2;
    if size > 0 && size + addition > APP_LOG_MAX_BYTES {
        let _ = fs::remove_file(rotated_dpi_log_path(base, APP_LOG_ROTATED));
        for idx in (1..APP_LOG_ROTATED).rev() {
            let from = rotated_dpi_log_path(base, idx);
            let to = rotated_dpi_log_path(base, idx + 1);
            if from.is_file() {
                let _ = fs::rename(&from, &to);
            }
        }
        if current.is_file() {
            let _ = fs::rename(&current, rotated_dpi_log_path(base, 1));
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&current)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Appends one formatted line to `logs\dpi.log` (native engine and manager)
/// with the application log rotation policy (2 MB per file, 2 rotated copies).
pub fn append_dpi_log(line: &str) {
    let _guard = DPI_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_dpi_named(DPI_LOG_BASE, line);
}

/// Appends one formatted line to `logs\dpi-official.log` (detailed output of
/// the official module) with the same rotation policy.
pub fn append_dpi_official_log(line: &str) {
    let _guard = DPI_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_dpi_named(DPI_OFFICIAL_LOG_BASE, line);
}

pub fn clear_dpi_logs() {
    let _guard = DPI_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_file(dpi_log_path());
    let _ = fs::remove_file(dpi_official_log_path());
    for base in [DPI_LOG_BASE, DPI_OFFICIAL_LOG_BASE] {
        for idx in 1..=APP_LOG_ROTATED {
            let _ = fs::remove_file(rotated_dpi_log_path(base, idx));
        }
    }
    let _ = fs::remove_dir(logs_dir());
}

/// True when any current or rotated DPI log file exists on disk.
pub fn dpi_log_files_exist() -> bool {
    if dpi_log_path().is_file() || dpi_official_log_path().is_file() {
        return true;
    }
    for base in [DPI_LOG_BASE, DPI_OFFICIAL_LOG_BASE] {
        for idx in 1..=APP_LOG_ROTATED {
            if rotated_dpi_log_path(base, idx).is_file() {
                return true;
            }
        }
    }
    false
}

pub(crate) fn read_dpi_named_tail(base: &str, max_lines: usize) -> Vec<String> {
    let mut out: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for idx in (1..=APP_LOG_ROTATED).rev() {
        paths.push(rotated_dpi_log_path(base, idx));
    }
    paths.push(logs_dir().join(format!("{base}.log")));
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push_back(line.to_string());
            while out.len() > max_lines {
                out.pop_front();
            }
        }
    }
    out.into_iter().collect()
}

/// Reads at most `max_lines` latest persisted DPI-detector log lines
/// (manager and native engine; oldest first).
pub fn read_dpi_log_tail(max_lines: usize) -> Vec<String> {
    read_dpi_named_tail(DPI_LOG_BASE, max_lines)
}

/// Reads at most `max_lines` latest persisted official-module detailed log
/// lines (oldest first).
pub fn read_dpi_official_log_tail(max_lines: usize) -> Vec<String> {
    read_dpi_named_tail(DPI_OFFICIAL_LOG_BASE, max_lines)
}

/// Reads at most `max_lines` latest persisted Telegram-proxy manager log
/// lines (from rotated files and the current file, oldest first).
pub fn read_tgproxy_log_tail(max_lines: usize) -> Vec<String> {
    let mut out: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for idx in (1..=APP_LOG_ROTATED).rev() {
        paths.push(rotated_tgproxy_log_path(idx));
    }
    paths.push(tgproxy_log_path());
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push_back(line.to_string());
            while out.len() > max_lines {
                out.pop_front();
            }
        }
    }
    out.into_iter().collect()
}

pub fn read_app_log_tail(max_lines: usize) -> Vec<String> {
    let mut out: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for idx in (1..=APP_LOG_ROTATED).rev() {
        paths.push(rotated_log_path(idx));
    }
    paths.push(app_log_path());
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push_back(line.to_string());
            while out.len() > max_lines {
                out.pop_front();
            }
        }
    }
    out.into_iter().collect()
}
