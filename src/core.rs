// Core (non-UI) logic for the Rust port of ZapretDeck.
// Everything here shells out to the original zapret .bat/.ps1 files or reads
// their state files / the registry. The bypass logic itself is never re-implemented.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_ACCESS_DENIED: u32 = 5;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WINDOW_TITLE: &str = concat!("ZapretDeck ", env!("CARGO_PKG_VERSION"));
pub const APP_NAME: &str = "ZapretDeck";
pub const LEGACY_APP_NAME: &str = "ZapretManager";
pub const APP_EXE_NAME: &str = "ZapretDeck.exe";
pub const LEGACY_APP_EXE_NAME: &str = "ZapretManager.exe";
const LEGACY_MIGRATION_MARKER: &str = ".migrated-from-zapretmanager";

// ===================== Win32 FFI =====================
type Handle = *mut core::ffi::c_void;

#[repr(C)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attr: *const core::ffi::c_void, initial_owner: i32, name: *const u16) -> Handle;
    fn GetLastError() -> u32;
    fn CloseHandle(h: Handle) -> i32;
    fn GetLocalTime(st: *mut SystemTime);
    fn GetUserDefaultUILanguage() -> u16;
}

pub fn now_string() -> String {
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

// ===================== app data migration =====================

pub fn appdata_base_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
}

pub fn legacy_appdata_dir() -> PathBuf {
    appdata_base_dir().join(LEGACY_APP_NAME)
}

fn copy_tree_keep_existing(src: &Path, dst: &Path) -> bool {
    let mut ok = true;
    let entries = match fs::read_dir(src) {
        Ok(rd) => rd,
        Err(_) => return false,
    };
    for entry in entries.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => {
                ok = false;
                continue;
            }
        };
        if ft.is_dir() {
            if fs::create_dir_all(&to).is_err() {
                ok = false;
                continue;
            }
            if !copy_tree_keep_existing(&from, &to) {
                ok = false;
            }
        } else if ft.is_file() {
            // Existing data in the new folder is newer/authoritative; only
            // missing files are filled in.
            if to.exists() {
                continue;
            }
            if let Err(_) = fs::copy(&from, &to) {
                ok = false;
            }
        }
    }
    ok
}

/// Copies `%APPDATA%\ZapretManager` to `%APPDATA%\ZapretDeck` while keeping
/// the old folder untouched as a backup. Existing files in the new folder are
/// never overwritten; the operation is recorded by a marker so it runs once.
fn migrate_legacy_appdata_dirs(old: &Path, new: &Path) -> bool {
    if !old.is_dir() || old == new {
        return false;
    }
    let marker = new.join(LEGACY_MIGRATION_MARKER);
    if marker.is_file() {
        return false;
    }
    if fs::create_dir_all(new).is_err() {
        return false;
    }
    let ok = copy_tree_keep_existing(old, new);
    if ok {
        let _ = fs::write(
            &marker,
            format!(
                "Migrated from {} at {}\nThe old folder is preserved as a backup.\n",
                old.display(),
                now_string()
            ),
        );
    }
    ok
}

/// One-time migration of user data from the old ZapretManager name. Returns
/// true when files were copied from the legacy folder.
pub fn migrate_legacy_appdata() -> bool {
    let old = legacy_appdata_dir();
    let new = appdata_base_dir().join(APP_NAME);
    migrate_legacy_appdata_dirs(&old, &new)
}

// ===================== application log files =====================

const APP_LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;
const APP_LOG_ROTATED: usize = 2; // app.1.log, app.2.log + current app.log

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

fn rotated_log_path(idx: usize) -> PathBuf {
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

fn rotated_zapret_log_path(idx: usize) -> PathBuf {
    logs_dir().join(format!("zapret.{idx}.log"))
}

static ZAPRET_LOG_LOCK: Mutex<()> = Mutex::new(());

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

fn rotated_tgproxy_log_path(idx: usize) -> PathBuf {
    logs_dir().join(format!("tgproxy.{idx}.log"))
}

// Serializes manager-side appends (UI actions) with native engine appends.
static TGPROXY_LOG_LOCK: Mutex<()> = Mutex::new(());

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

const DPI_LOG_BASE: &str = "dpi";
const DPI_OFFICIAL_LOG_BASE: &str = "dpi-official";

pub fn dpi_log_path() -> PathBuf {
    logs_dir().join(format!("{DPI_LOG_BASE}.log"))
}

pub fn dpi_official_log_path() -> PathBuf {
    logs_dir().join(format!("{DPI_OFFICIAL_LOG_BASE}.log"))
}

fn rotated_dpi_log_path(base: &str, idx: usize) -> PathBuf {
    logs_dir().join(format!("{base}.{idx}.log"))
}

static DPI_LOG_LOCK: Mutex<()> = Mutex::new(());

fn append_dpi_named(base: &str, line: &str) {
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

fn read_dpi_named_tail(base: &str, max_lines: usize) -> Vec<String> {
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

#[repr(C)]
struct SHFILEOPSTRUCTW {
    hwnd: Handle,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: *mut core::ffi::c_void,
    lpsz_progress_title: *const u16,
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
    fn IsUserAnAdmin() -> i32;
    fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
    fn SHGetFolderPathW(
        hwnd: Handle,
        csidl: i32,
        token: Handle,
        flags: u32,
        path: *mut u16,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
    fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: Handle) -> i32;
}

fn wide<S: AsRef<OsStr>>(s: S) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

pub fn elevate(background: bool) -> bool {
    elevate_with(if background { "--background" } else { "" })
}

pub fn elevate_with(params: &str) -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let file = wide(exe.as_os_str());
    let op = wide("runas");
    let params = wide(params);
    let dir = wide(exe.parent().map(|p| p.as_os_str()).unwrap_or(OsStr::new("")));
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            dir.as_ptr(),
            1,
        )
    };
    (r as isize) > 32
}

pub fn bring_to_front() {
    let title = wide(WINDOW_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if !h.is_null() {
            ShowWindow(h, 9); // SW_RESTORE
            ShowWindow(h, 5); // SW_SHOW
            SetForegroundWindow(h);
        }
    }
}

/// Returns true when another instance already exists.
pub fn probe_existing_instance() -> bool {
    let name = wide("ZapretDeck_Rust_SingleInstance");
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() {
            // Access denied also means the mutex exists (owned by an elevated
            // instance), so treat it as "already running".
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        CloseHandle(h);
        already
    }
}

/// Acquires the single-instance mutex. Returns the raw handle (kept alive for the
/// process lifetime) or None if another instance owns it.
pub fn acquire_instance() -> Option<usize> {
    let name = wide("ZapretDeck_Rust_SingleInstance");
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() {
            return Some(0);
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            None
        } else {
            Some(h as usize)
        }
    }
}

// ===================== Settings =====================
#[derive(Clone, Default)]
pub struct HistoryEntry {
    pub ts: String,
    pub strategy: String,
    pub t1: String,
    pub t2: String,
    pub total: String,
}

#[derive(Clone)]
pub struct Settings {
    pub theme: String, // "Light" | "Dark"
    pub lang: String,  // "ru" | "en"
    pub game_mode: u8, // 0 disabled, 1 tcp, 2 udp, 3 all
    pub gf_tcp: String,
    pub gf_udp: String,
    pub start_with_windows: bool,
    // Update mode: "off" | "notify" | "auto". The older auto_update /
    // update_check fields are kept in sync for the zapret utils flag and for
    // settings files written by previous builds.
    pub update_mode: String,
    pub auto_update: bool,
    pub auto_select: bool,
    pub auto_select_hours: u32,
    pub update_check: bool,
    pub update_check_hours: u32,
    // Run an update check shortly after app startup.
    pub update_check_on_startup: bool,
    pub create_backup: bool,
    pub keep_backups: u32,
    // ZapretDeck self-update policy (separate from zapret updates).
    // "off" | "notify" | "auto".
    pub manager_update_mode: String,
    pub manager_update_hours: u32,
    pub manager_update_on_startup: bool,
    pub manager_create_backup: bool,
    pub manager_keep_backups: u32,
    // What the window close button does: hide to the tray or exit the app.
    pub close_to_tray: bool,
    // Whether the one-time "close or tray" question has been answered.
    pub close_ask_done: bool,
    // Whether pages and lists can be scrolled by dragging with a mouse button.
    pub drag_scroll_by_mouse: bool,
    // Whether the left navigation menu is hidden to give more room to content.
    pub sidebar_collapsed: bool,
    // Hide WinDivert from anti-cheats using windivert-hide files.
    pub hide_windivert: bool,
    // Verify the embedded windivert-hide files against the repository on enable.
    pub hide_windivert_check_repo: bool,
    // Source used to apply hiding: "exe" (embedded) or "repo".
    pub hide_windivert_source: String,
    // Show Windows tray balloons when the window is hidden/unfocused.
    pub tray_notifications: bool,
    // Persist the application log to rotating files under AppData.
    pub log_to_file: bool,
    // Persist the zapret log to logs\zapret.log with the same rotation.
    pub zapret_log_to_file: bool,
    // Persist the Telegram-proxy manager log (native engine + proxy service
    // events) to logs\tgproxy.log with the same rotation as app.log.
    pub tgproxy_log_to_file: bool,
    // Background integrity check after actions and on a schedule:
    // "daily" | "weekly" | "startup_weekly".
    pub integrity_auto: bool,
    pub integrity_schedule: String,
    // Paths manually marked as unrelated to zapret (relative, '/', folders
    // end with '/', lower-case).
    pub integrity_excluded: Vec<String>,
    // Telegram proxy engine: "official" (downloaded tg-ws-proxy) or "native"
    // (built-in Rust engine).
    pub tgproxy_engine: String,
    // Official Telegram proxy client (tg-ws-proxy) update policy, separate
    // from the zapret update settings.
    pub tgproxy_update_mode: String,
    pub tgproxy_update_hours: u32,
    pub tgproxy_update_on_startup: bool,
    pub tgproxy_keep_backups: u32,
    // DPI Detector: engine "native" (built-in Rust checks) or "official"
    // (downloaded Runnin4ik/dpi-detector module).
    pub dpi_engine: String,
    pub dpi_tests: String,
    pub dpi_domains: String,
    pub dpi_concurrency: u32,
    pub dpi_connect_timeout: f32,
    pub dpi_read_timeout: f32,
    pub dpi_ipv6: bool,
    pub dpi_proxy: String,
    pub dpi_verbose: bool,
    pub dpi_log_to_file: bool,
    pub dpi_log_display_lines: u32,
    pub ui_scale: u32,
    pub dpi_update_mode: String,
    pub dpi_update_hours: u32,
    pub dpi_update_on_startup: bool,
    pub dpi_keep_backups: u32,
    // Automatic cleanup of saved DPI reports and run history.
    pub dpi_reports_autoclean: bool,
    pub dpi_reports_keep_count: u32,
    pub dpi_reports_keep_days: u32,
    pub window_w: f32,
    pub window_h: f32,
    pub history: Vec<HistoryEntry>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "Light".into(),
            lang: if sys_lang_ru() { "ru".into() } else { "en".into() },
            game_mode: 0,
            gf_tcp: "1024-65535".into(),
            gf_udp: "1024-65535".into(),
            start_with_windows: false,
            update_mode: "off".into(),
            auto_update: false,
            auto_select: false,
            auto_select_hours: 6,
            update_check: false,
            update_check_hours: 6,
            update_check_on_startup: true,
            create_backup: true,
            keep_backups: 3,
            manager_update_mode: "notify".into(),
            manager_update_hours: 6,
            manager_update_on_startup: true,
            manager_create_backup: true,
            manager_keep_backups: 3,
            close_to_tray: false,
            close_ask_done: false,
            drag_scroll_by_mouse: false,
            sidebar_collapsed: false,
            hide_windivert: false,
            hide_windivert_check_repo: true,
            hide_windivert_source: "exe".into(),
            tray_notifications: true,
            log_to_file: false,
            zapret_log_to_file: false,
            tgproxy_log_to_file: false,
            integrity_auto: false,
            integrity_schedule: "daily".into(),
            integrity_excluded: Vec::new(),
            tgproxy_engine: "official".into(),
            tgproxy_update_mode: "off".into(),
            tgproxy_update_hours: 6,
            tgproxy_update_on_startup: true,
            tgproxy_keep_backups: 5,
            dpi_engine: "native".into(),
            dpi_tests: "0123".into(),
            dpi_domains: String::new(),
            dpi_concurrency: 20,
            dpi_connect_timeout: 8.0,
            dpi_read_timeout: 8.0,
            dpi_ipv6: false,
            dpi_proxy: String::new(),
            dpi_verbose: false,
            dpi_log_to_file: false,
            dpi_log_display_lines: 1500,
            ui_scale: 100,
            dpi_update_mode: "off".into(),
            dpi_update_hours: 6,
            dpi_update_on_startup: true,
            dpi_keep_backups: 3,
            dpi_reports_autoclean: true,
            dpi_reports_keep_count: 10,
            dpi_reports_keep_days: 30,
            window_w: 1120.0,
            window_h: 820.0,
            history: Vec::new(),
        }
    }
}

fn sys_lang_ru() -> bool {
    // Primary language id 0x19 == Russian (LANG_RUSSIAN).
    let lang = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
    if lang == 0x19 {
        return true;
    }
    for k in ["LANG", "LC_ALL", "LC_MESSAGES"] {
        if let Ok(v) = std::env::var(k) {
            if v.to_lowercase().starts_with("ru") {
                return true;
            }
        }
    }
    false
}

fn settings_path() -> PathBuf {
    let dir = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    dir.join("ZapretDeck").join("settings-rust.ini")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let path = settings_path();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => return s,
        };
        let mut mode_seen = false;
        let mut tg_mode_seen = false;
        let mut tg_hours_seen = false;
        let mut tg_startup_seen = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = match line.split_once('=') {
                Some(x) => x,
                None => continue,
            };
            match k.trim() {
                "theme" => s.theme = v.trim().to_string(),
                "lang" => s.lang = v.trim().to_string(),
                "game_mode" => s.game_mode = v.trim().parse().unwrap_or(0),
                "gf_tcp" => s.gf_tcp = v.trim().to_string(),
                "gf_udp" => s.gf_udp = v.trim().to_string(),
                "start_with_windows" => s.start_with_windows = v.trim() == "1",
                "update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                    mode_seen = true;
                }
                "auto_update" => s.auto_update = v.trim() == "1",
                "auto_select" => s.auto_select = v.trim() == "1",
                "auto_select_hours" => s.auto_select_hours = v.trim().parse().unwrap_or(6),
                "update_check" => s.update_check = v.trim() == "1",
                "update_check_hours" => {
                    s.update_check_hours = v.trim().parse().unwrap_or(6).max(1)
                }
                "update_check_on_startup" => {
                    s.update_check_on_startup = v.trim() == "1";
                }
                "create_backup" => s.create_backup = v.trim() == "1",
                "keep_backups" => {
                    s.keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "manager_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.manager_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "notify".into()
                    };
                }
                "manager_update_hours" => {
                    s.manager_update_hours = v.trim().parse().unwrap_or(6).clamp(1, 168)
                }
                "manager_update_on_startup" => {
                    s.manager_update_on_startup = v.trim() != "0"
                }
                "manager_create_backup" => {
                    s.manager_create_backup = v.trim() != "0"
                }
                "manager_keep_backups" => {
                    s.manager_keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "close_to_tray" => s.close_to_tray = v.trim() == "1",
                "close_ask_done" => s.close_ask_done = v.trim() == "1",
                "drag_scroll_by_mouse" => s.drag_scroll_by_mouse = v.trim() == "1",
                "sidebar_collapsed" => s.sidebar_collapsed = v.trim() == "1",
                "hide_windivert" => s.hide_windivert = v.trim() == "1",
                "hide_windivert_check_repo" => {
                    s.hide_windivert_check_repo = v.trim() == "1";
                }
                "hide_windivert_source" => {
                    let src = v.trim().to_lowercase();
                    s.hide_windivert_source = if src == "repo" {
                        "repo".into()
                    } else {
                        "exe".into()
                    };
                }
                "tray_notifications" => {
                    s.tray_notifications = v.trim() != "0";
                }
                "log_to_file" => s.log_to_file = v.trim() == "1",
                "zapret_log_to_file" => s.zapret_log_to_file = v.trim() == "1",
                "tgproxy_log_to_file" => s.tgproxy_log_to_file = v.trim() == "1",
                "integrity_auto" => s.integrity_auto = v.trim() == "1",
                "integrity_schedule" => {
                    let m = v.trim().to_lowercase();
                    s.integrity_schedule = if matches!(
                        m.as_str(),
                        "daily" | "weekly" | "startup_weekly"
                    ) {
                        m
                    } else {
                        "daily".into()
                    };
                }
                "integrity_excluded" => {
                    let pattern = normalize_exclusion_pattern(v);
                    if !pattern.is_empty()
                        && !s.integrity_excluded.iter().any(|p| p == &pattern)
                    {
                        s.integrity_excluded.push(pattern);
                    }
                }
                "tgproxy_engine" => {
                    let m = v.trim().to_lowercase();
                    s.tgproxy_engine = if m == "native" {
                        "native".into()
                    } else {
                        "official".into()
                    };
                }
                "tgproxy_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.tgproxy_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                    tg_mode_seen = true;
                }
                "tgproxy_update_hours" => {
                    s.tgproxy_update_hours = v.trim().parse().unwrap_or(6).max(1);
                    tg_hours_seen = true;
                }
                "tgproxy_update_on_startup" => {
                    s.tgproxy_update_on_startup = v.trim() == "1";
                    tg_startup_seen = true;
                }
                "tgproxy_keep_backups" => {
                    s.tgproxy_keep_backups = v.trim().parse().unwrap_or(5).clamp(1, 10);
                }
                "dpi_engine" => {
                    let m = v.trim().to_lowercase();
                    s.dpi_engine = if m == "official" {
                        "official".into()
                    } else {
                        "native".into()
                    };
                }
                "dpi_tests" => s.dpi_tests = v.trim().to_string(),
                "dpi_domains" => s.dpi_domains = v.trim().replace("\\n", "\n"),
                "dpi_concurrency" => {
                    s.dpi_concurrency = v.trim().parse().unwrap_or(20).clamp(1, 100)
                }
                "dpi_connect_timeout" => {
                    s.dpi_connect_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_read_timeout" => {
                    s.dpi_read_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_ipv6" => s.dpi_ipv6 = v.trim() == "1",
                "dpi_proxy" => s.dpi_proxy = v.trim().to_string(),
                "dpi_verbose" => s.dpi_verbose = v.trim() == "1",
                "dpi_log_to_file" => s.dpi_log_to_file = v.trim() == "1",
                "dpi_log_display_lines" => {
                    s.dpi_log_display_lines = v.trim().parse().unwrap_or(1500).clamp(100, 4000)
                }
                "ui_scale" => {
                    s.ui_scale = v.trim().parse().unwrap_or(100).clamp(100, 150)
                }
                "dpi_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.dpi_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                }
                "dpi_update_hours" => {
                    s.dpi_update_hours = v.trim().parse().unwrap_or(6).clamp(1, 168)
                }
                "dpi_update_on_startup" => s.dpi_update_on_startup = v.trim() == "1",
                "dpi_keep_backups" => {
                    s.dpi_keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "dpi_reports_autoclean" => {
                    s.dpi_reports_autoclean = v.trim() != "0"
                }
                "dpi_reports_keep_count" => {
                    s.dpi_reports_keep_count = v.trim().parse().unwrap_or(10).clamp(0, 1000)
                }
                "dpi_reports_keep_days" => {
                    s.dpi_reports_keep_days = v.trim().parse().unwrap_or(30).clamp(0, 3650)
                }
                "window_w" => s.window_w = v.trim().parse().unwrap_or(1120.0),
                "window_h" => s.window_h = v.trim().parse().unwrap_or(820.0),
                "history" => {
                    // ts|strategy|t1|t2|total
                    let parts: Vec<&str> = v.split('|').collect();
                    if parts.len() == 5 {
                        s.history.push(HistoryEntry {
                            ts: parts[0].to_string(),
                            strategy: parts[1].to_string(),
                            t1: parts[2].to_string(),
                            t2: parts[3].to_string(),
                            total: parts[4].to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        if !mode_seen {
            s.update_mode = if s.auto_update {
                "auto".into()
            } else if s.update_check {
                "notify".into()
            } else {
                "off".into()
            };
        }
        s.auto_update = s.update_mode == "auto";
        s.update_check = s.update_mode != "off";
        // First run after the separate Telegram-proxy update settings were
        // introduced: inherit the current zapret update policy so behaviour
        // does not change unexpectedly.
        if !tg_mode_seen {
            s.tgproxy_update_mode = s.update_mode.clone();
        }
        if !tg_hours_seen {
            s.tgproxy_update_hours = s.update_check_hours.max(1);
        }
        if !tg_startup_seen {
            s.tgproxy_update_on_startup = s.update_check_on_startup;
        }
        s.tgproxy_update_hours = s.tgproxy_update_hours.max(1);
        s.tgproxy_keep_backups = s.tgproxy_keep_backups.clamp(1, 10);
        s.dpi_tests = {
            let mut clean = String::new();
            for ch in s.dpi_tests.chars() {
                if ('0'..='6').contains(&ch) && !clean.contains(ch) {
                    clean.push(ch);
                }
            }
            if clean.is_empty() {
                "0123".into()
            } else {
                clean
            }
        };
        s.dpi_concurrency = s.dpi_concurrency.clamp(1, 100);
        if !s.dpi_connect_timeout.is_finite() {
            s.dpi_connect_timeout = 8.0;
        }
        s.dpi_connect_timeout = s.dpi_connect_timeout.clamp(1.0, 60.0);
        if !s.dpi_read_timeout.is_finite() {
            s.dpi_read_timeout = 8.0;
        }
        s.dpi_read_timeout = s.dpi_read_timeout.clamp(1.0, 60.0);
        if !matches!(s.dpi_update_mode.as_str(), "auto" | "notify" | "off") {
            s.dpi_update_mode = "off".into();
        }
        s.dpi_update_hours = s.dpi_update_hours.clamp(1, 168);
        s.dpi_keep_backups = s.dpi_keep_backups.clamp(1, 10);
        s.dpi_log_display_lines = s.dpi_log_display_lines.clamp(100, 4000);
        s.ui_scale = s.ui_scale.clamp(100, 150);
        s.dpi_reports_keep_count = s.dpi_reports_keep_count.min(1000);
        s.dpi_reports_keep_days = s.dpi_reports_keep_days.min(3650);
        s
    }

    pub fn save(&self) {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let mut out = String::new();
        out.push_str(&format!("theme={}\n", self.theme));
        out.push_str(&format!("lang={}\n", self.lang));
        out.push_str(&format!("game_mode={}\n", self.game_mode));
        out.push_str(&format!("gf_tcp={}\n", self.gf_tcp));
        out.push_str(&format!("gf_udp={}\n", self.gf_udp));
        out.push_str(&format!("start_with_windows={}\n", if self.start_with_windows { 1 } else { 0 }));
        out.push_str(&format!("update_mode={}\n", self.update_mode));
        out.push_str(&format!(
            "auto_update={}\n",
            if self.update_mode == "auto" { 1 } else { 0 }
        ));
        out.push_str(&format!("auto_select={}\n", if self.auto_select { 1 } else { 0 }));
        out.push_str(&format!("auto_select_hours={}\n", self.auto_select_hours));
        out.push_str(&format!(
            "update_check={}\n",
            if self.update_mode != "off" { 1 } else { 0 }
        ));
        out.push_str(&format!("update_check_hours={}\n", self.update_check_hours));
        out.push_str(&format!(
            "update_check_on_startup={}\n",
            if self.update_check_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!("create_backup={}\n", if self.create_backup { 1 } else { 0 }));
        out.push_str(&format!("keep_backups={}\n", self.keep_backups.clamp(1, 10)));
        out.push_str(&format!("manager_update_mode={}\n", self.manager_update_mode));
        out.push_str(&format!(
            "manager_update_hours={}\n",
            self.manager_update_hours.clamp(1, 168)
        ));
        out.push_str(&format!(
            "manager_update_on_startup={}\n",
            if self.manager_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "manager_create_backup={}\n",
            if self.manager_create_backup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "manager_keep_backups={}\n",
            self.manager_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!("close_to_tray={}\n", if self.close_to_tray { 1 } else { 0 }));
        out.push_str(&format!("close_ask_done={}\n", if self.close_ask_done { 1 } else { 0 }));
        out.push_str(&format!(
            "drag_scroll_by_mouse={}\n",
            if self.drag_scroll_by_mouse { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "sidebar_collapsed={}\n",
            if self.sidebar_collapsed { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "hide_windivert={}\n",
            if self.hide_windivert { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "hide_windivert_check_repo={}\n",
            if self.hide_windivert_check_repo { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "hide_windivert_source={}\n",
            if self.hide_windivert_source == "repo" {
                "repo"
            } else {
                "exe"
            }
        ));
        out.push_str(&format!(
            "tray_notifications={}\n",
            if self.tray_notifications { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "log_to_file={}\n",
            if self.log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "zapret_log_to_file={}\n",
            if self.zapret_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "tgproxy_log_to_file={}\n",
            if self.tgproxy_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "integrity_auto={}\n",
            if self.integrity_auto { 1 } else { 0 }
        ));
        out.push_str(&format!("integrity_schedule={}\n", self.integrity_schedule));
        out.push_str(&format!("tgproxy_engine={}\n", self.tgproxy_engine));
        out.push_str(&format!(
            "tgproxy_update_mode={}\n",
            self.tgproxy_update_mode
        ));
        out.push_str(&format!(
            "tgproxy_update_hours={}\n",
            self.tgproxy_update_hours.max(1)
        ));
        out.push_str(&format!(
            "tgproxy_update_on_startup={}\n",
            if self.tgproxy_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "tgproxy_keep_backups={}\n",
            self.tgproxy_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!("dpi_engine={}\n", self.dpi_engine));
        out.push_str(&format!("dpi_tests={}\n", self.dpi_tests));
        out.push_str(&format!(
            "dpi_domains={}\n",
            self.dpi_domains
                .replace("\r\n", "\n")
                .replace('\r', "")
                .replace('\n', "\\n")
        ));
        out.push_str(&format!(
            "dpi_concurrency={}\n",
            self.dpi_concurrency.clamp(1, 100)
        ));
        out.push_str(&format!("dpi_connect_timeout={}\n", self.dpi_connect_timeout));
        out.push_str(&format!("dpi_read_timeout={}\n", self.dpi_read_timeout));
        out.push_str(&format!(
            "dpi_ipv6={}\n",
            if self.dpi_ipv6 { 1 } else { 0 }
        ));
        out.push_str(&format!("dpi_proxy={}\n", self.dpi_proxy.replace('\n', " ")));
        out.push_str(&format!(
            "dpi_verbose={}\n",
            if self.dpi_verbose { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_log_to_file={}\n",
            if self.dpi_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_log_display_lines={}\n",
            self.dpi_log_display_lines.clamp(100, 4000)
        ));
        out.push_str(&format!("ui_scale={}\n", self.ui_scale.clamp(100, 150)));
        out.push_str(&format!("dpi_update_mode={}\n", self.dpi_update_mode));
        out.push_str(&format!(
            "dpi_update_hours={}\n",
            self.dpi_update_hours.clamp(1, 168)
        ));
        out.push_str(&format!(
            "dpi_update_on_startup={}\n",
            if self.dpi_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_keep_backups={}\n",
            self.dpi_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!(
            "dpi_reports_autoclean={}\n",
            if self.dpi_reports_autoclean { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_reports_keep_count={}\n",
            self.dpi_reports_keep_count.min(1000)
        ));
        out.push_str(&format!(
            "dpi_reports_keep_days={}\n",
            self.dpi_reports_keep_days.min(3650)
        ));
        for path in &self.integrity_excluded {
            out.push_str(&format!("integrity_excluded={path}\n"));
        }
        out.push_str(&format!("window_w={}\n", self.window_w));
        out.push_str(&format!("window_h={}\n", self.window_h));
        for h in &self.history {
            out.push_str(&format!(
                "history={}|{}|{}|{}|{}\n",
                h.ts, h.strategy, h.t1, h.t2, h.total
            ));
        }
        let _ = fs::write(path, out);
    }
}

// ===================== Environment =====================
#[derive(Clone)]
pub struct Env {
    pub base: PathBuf,
}

impl Env {
    pub fn from_exe() -> Env {
        let base = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        Env { base }
    }

    pub fn service_bat(&self) -> PathBuf {
        self.base.join("service.bat")
    }
    pub fn bin(&self) -> PathBuf {
        self.base.join("bin")
    }
    pub fn lists(&self) -> PathBuf {
        self.base.join("lists")
    }
    pub fn utils(&self) -> PathBuf {
        self.base.join("utils")
    }
    pub fn valid(&self) -> bool {
        self.service_bat().is_file() && self.bin().is_dir()
    }

    pub fn strategies(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.base) {
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().map(|x| x.eq_ignore_ascii_case("bat")) != Some(true) {
                    continue;
                }
                let name = match e.file_name().to_str() {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                if name.to_lowercase().starts_with("service") {
                    continue;
                }
                out.push(name);
            }
        }
        out.sort_by(|a, b| natural_key(a).cmp(&natural_key(b)));
        out
    }

}

/// Capability profile of the installed zapret family. Zapret 1.8/1.9, 1.10
/// and 2.0+ differ in file layout, flag formats and service.bat prompts; all
/// version-specific behavior is selected through this profile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameFilterKind {
    // 1.8/1.9: bin\game_filter.enabled, file existence only, on/off.
    BinFlag,
    // 1.10: utils\game_filter.enabled, a single line all/tcp/udp.
    SingleLine,
    // 2.0+: utils\game_filter.enabled, mode=/tcp=/udp= lines.
    KeyValue,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IpSetKind {
    // 1.8: disabled list is the 0.0.0.0/32 stub, only none/loaded.
    LegacyTwoState,
    // 1.9+: any/none/loaded with the 203.0.113.113/32 stub.
    Modern,
}

#[derive(Clone, Debug)]
pub struct ZapretProfile {
    pub game_filter: GameFilterKind,
    pub ipset: IpSetKind,
    pub has_tests: bool,
    pub has_hosts_update: bool,
    pub has_active_fakes: bool,
    pub has_youtube_ws: bool,
    pub has_check_updates_flag: bool,
    // Prompt prefixes used to drive the original service.bat.
    pub main_prompt: &'static str,
    pub strategy_prompt: &'static str,
}

fn version_parts(version: &str) -> (i64, i64) {
    let mut it = version.trim().trim_start_matches('v').split('.');
    let major = it
        .next()
        .and_then(|p| p.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let minor = it
        .next()
        .and_then(|p| p.trim().parse::<i64>().ok())
        .unwrap_or(0);
    (major, minor)
}

fn version_at_least(version: &str, major: i64, minor: i64) -> bool {
    version_parts(version) >= (major, minor)
}

impl ZapretProfile {
    pub fn detect(env: &Env) -> ZapretProfile {
        ZapretProfile::detect_dir(&env.base)
    }

    /// Detects capabilities without requiring the app to be located there.
    /// Used for staged update folders before a swap as well.
    pub fn detect_dir(base: &Path) -> ZapretProfile {
        let version = local_version_in(base);
        let known_version = !version.is_empty() && version != "0.0.0";
        let bat_bytes = fs::read(base.join("service.bat")).unwrap_or_default();
        let bat = String::from_utf8_lossy(&bat_bytes).to_lowercase();
        let has_bat = !bat.is_empty();

        let has_utils_flag = bat.contains("utils\\game_filter.enabled")
            || bat.contains("utils/game_filter.enabled");
        let has_bin_flag = bat.contains("bin\\game_filter.enabled")
            || bat.contains("bin/game_filter.enabled");
        let game_filter = if has_utils_flag {
            if bat.contains("gamefiltertcprange")
                || bat.contains("save_game_filter_settings")
            {
                GameFilterKind::KeyValue
            } else {
                GameFilterKind::SingleLine
            }
        } else if has_bin_flag {
            GameFilterKind::BinFlag
        } else if known_version && version_at_least(&version, 2, 0) {
            GameFilterKind::KeyValue
        } else if known_version && version_at_least(&version, 1, 10) {
            GameFilterKind::SingleLine
        } else if known_version {
            GameFilterKind::BinFlag
        } else if base.join("utils").join("game_filter.enabled").is_file() {
            GameFilterKind::SingleLine
        } else if base.join("bin").join("game_filter.enabled").is_file() {
            GameFilterKind::BinFlag
        } else {
            GameFilterKind::KeyValue
        };

        // The markers may be escaped for findstr (`0\.0\.0\.0/32`).
        let legacy_ipset_marker =
            bat.contains("0\\.0\\.0\\.0/32") || bat.contains("0.0.0.0/32");
        let modern_ipset_marker = bat.contains("203\\.0\\.113\\.113/32")
            || bat.contains("203.0.113.113/32");
        let ipset = if legacy_ipset_marker {
            IpSetKind::LegacyTwoState
        } else if modern_ipset_marker {
            IpSetKind::Modern
        } else if known_version && !version_at_least(&version, 1, 9) {
            IpSetKind::LegacyTwoState
        } else {
            IpSetKind::Modern
        };

        let has_tests = base.join("utils").join("test zapret.ps1").is_file();
        let has_hosts_update = if has_bat {
            bat.contains("hosts_update")
        } else {
            known_version && version_at_least(&version, 1, 10)
        };
        let has_active_fakes = bat.contains("replace_active_fakes")
            || (base.join("bin").join("ACTIVE_DISCORD_UDP.bin").is_file()
                && base.join("bin").join("ACTIVE_GAME_UDP.bin").is_file());
        let has_youtube_ws =
            bat.contains("youtube_ws_switch") || bat.contains("youtube_ws.enabled");
        let has_check_updates_flag = if has_bat {
            bat.contains("check_updates.enabled") || bat.contains("check_updates_switch")
        } else {
            known_version && version_at_least(&version, 1, 10)
        };

        // 1.8/1.9 main menu asks "Enter choice (0-8):". 1.10/2.0 also contain
        // "Enter choice: " in the "replace active fakes" prompt, so require
        // the open parenthesis to distinguish the main menu.
        let main_prompt = if bat.contains("enter choice (") {
            "Enter choice ("
        } else {
            "Select option (0-"
        };
        let strategy_prompt = if bat.contains("input file index") {
            "Input file index"
        } else if bat.contains("input option (0-") {
            "Input option (0-"
        } else if has_bat {
            // 2.0: "Select option (0-N, default: 0):" in the install menu;
            // the ", default: 0)" suffix distinguishes it from the main menu.
            ", default: 0)"
        } else if known_version && version_at_least(&version, 2, 0) {
            ", default: 0)"
        } else if known_version && version_at_least(&version, 1, 10) {
            "Input option (0-"
        } else if known_version {
            "Input file index"
        } else {
            ", default: 0)"
        };

        ZapretProfile {
            game_filter,
            ipset,
            has_tests,
            has_hosts_update,
            has_active_fakes,
            has_youtube_ws,
            has_check_updates_flag,
            main_prompt,
            strategy_prompt,
        }
    }
}

fn natural_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut num = String::new();
    let flush = |out: &mut String, num: &mut String| {
        if !num.is_empty() {
            out.push_str(&format!("{:0>8}", num));
            num.clear();
        }
    };
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            flush(&mut out, &mut num);
            out.push(ch.to_ascii_lowercase());
        }
    }
    flush(&mut out, &mut num);
    out
}

// ===================== Process helpers =====================
pub fn capture(program: &str, args: &[&str], cwd: &Path) -> (i32, String) {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    match cmd.output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(-1), s)
        }
        Err(e) => (-1, format!("[ERROR] {e}")),
    }
}

fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

pub struct MenuResponder {
    steps: Vec<(String, String)>,
    optionals: Vec<(String, String, bool)>,
    manual: Vec<(String, bool, Box<dyn FnMut() -> String + Send>)>,
    buf: String,
    idx: usize,
}

impl MenuResponder {
    pub fn new(steps: Vec<(String, String)>, optionals: Vec<(String, String)>) -> MenuResponder {
        MenuResponder {
            steps,
            optionals: optionals.into_iter().map(|(a, b)| (a, b, false)).collect(),
            manual: Vec::new(),
            buf: String::new(),
            idx: 0,
        }
    }

    /// Registers a prompt that is answered by a callback instead of a fixed
    /// value. The callback may block (for example to ask the user) and returns
    /// the text to write to the process. Multiple prompts are matched in the
    /// order they are registered.
    pub fn on_prompt(
        mut self,
        trigger: &str,
        cb: Box<dyn FnMut() -> String + Send>,
    ) -> MenuResponder {
        self.manual.push((trigger.to_string(), false, cb));
        self
    }

    fn feed(&mut self, text: &str) -> Option<String> {
        self.buf.push_str(text);
        if self.buf.len() > 8192 {
            let mut cut = self.buf.len() - 4096;
            while cut < self.buf.len() && !self.buf.is_char_boundary(cut) {
                cut += 1;
            }
            self.buf.drain(..cut);
        }
        // ASCII lowercasing keeps byte offsets stable, so the consumed part can
        // be drained safely even when the output contains non-ASCII text.
        let lower = self.buf.to_ascii_lowercase();

        for i in 0..self.manual.len() {
            if !self.manual[i].1 {
                let trigger = self.manual[i].0.to_ascii_lowercase();
                if lower.contains(&trigger) {
                    self.manual[i].1 = true;
                    self.buf.clear();
                    return Some((self.manual[i].2)());
                }
            }
        }

        for i in 0..self.optionals.len() {
            if !self.optionals[i].2 {
                let trigger = self.optionals[i].0.to_ascii_lowercase();
                if lower.contains(&trigger) {
                    self.optionals[i].2 = true;
                    self.buf.clear();
                    return Some(self.optionals[i].1.clone());
                }
            }
        }
        if self.idx < self.steps.len() {
            let trigger = self.steps[self.idx].0.to_ascii_lowercase();
            if lower.contains(&trigger) {
                let answer = self.steps[self.idx].1.clone();
                self.buf.clear();
                self.idx += 1;
                return Some(answer);
            }
        }
        None
    }
}

enum StreamMsg {
    Out(String),
    Err(String),
}

fn pump_stream(mut r: impl Read, tx: mpsc::Sender<StreamMsg>, is_err: bool) {
    let mut buf = [0u8; 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let msg = if is_err {
                    StreamMsg::Err(text)
                } else {
                    StreamMsg::Out(text)
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

fn emit_lines(text: &str, pending: &mut String, on_line: &mut dyn FnMut(&str)) {
    pending.push_str(text);
    while let Some(i) = pending.find('\n') {
        let line: String = pending.drain(..=i).collect();
        let line = line.trim_end_matches(['\r', '\n']);
        if !line.trim().is_empty() {
            on_line(line);
        }
    }
}

fn respond(
    responder: &mut Option<&mut MenuResponder>,
    stdin: &mut Option<std::process::ChildStdin>,
    chunk: &str,
) {
    if let Some(resp) = responder.as_deref_mut() {
        // Exactly like the .NET BatRunner: one prompt answer per output chunk.
        // The answer and its line break must go to the pipe in a single write
        // (as .NET's StreamWriter.WriteLine does): cmd's `set /p` can drop the
        // value when the digits and the newline arrive as separate writes.
        let answer = resp.feed(chunk);
        if let Some(answer) = answer {
            if let Some(si) = stdin.as_mut() {
                if answer.is_empty() {
                    // `pause` reads a single key; sending CRLF here would leave
                    // the LF in the pipe and desync the next `set /p` prompt
                    // (for example, returning to the service.bat menu).
                    let _ = si.write_all(b"\r");
                } else {
                    let mut line = answer;
                    line.push_str("\r\n");
                    let _ = si.write_all(line.as_bytes());
                }
                let _ = si.flush();
            }
        }
    }
}

/// Runs an already-configured process, streaming output to `on_line` and
/// answering interactive prompts. Returns the exit code. The output pumps run
/// on detached threads, so a child (winws.exe) inheriting the pipes can never
/// block the UI.
fn run_stream_cmd(
    mut cmd: Command,
    cwd: &Path,
    mut responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    cmd.current_dir(cwd)
        .env("NO_UPDATE_CHECK", "1")
        .stdin(if responder.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let program = cmd.get_program().to_string_lossy().to_string();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            on_line(&format!("[ERROR] cannot start {program}: {e}"));
            return -1;
        }
    };
    let pid = child.id();

    let (tx, rx) = mpsc::channel::<StreamMsg>();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || pump_stream(out, tx, false));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        std::thread::spawn(move || pump_stream(err, tx, true));
    }
    drop(tx);

    let mut stdin = child.stdin.take();
    let mut pending = String::new();
    let mut kill_sent = false;
    let mut exit_code: Option<i32> = None;

    loop {
        loop {
            match rx.try_recv() {
                Ok(StreamMsg::Out(chunk)) => {
                    emit_lines(&chunk, &mut pending, on_line);
                    respond(&mut responder, &mut stdin, &chunk);
                }
                Ok(StreamMsg::Err(chunk)) => {
                    emit_lines(&chunk, &mut pending, on_line);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }

        if exit_code.is_none() {
            match child.try_wait() {
                Ok(Some(st)) => exit_code = Some(st.code().unwrap_or(-1)),
                Ok(None) => {}
                Err(_) => exit_code = Some(-1),
            }
        }

        if exit_code.is_none() && cancel.load(Ordering::Relaxed) && !kill_sent {
            kill_sent = true;
            kill_tree(pid);
        }

        if exit_code.is_some() {
            break;
        }

        std::thread::sleep(Duration::from_millis(15));
    }

    // Drain whatever is already buffered; a strategy .bat starts winws.exe which
    // may keep the inherited pipe handles open, so never wait for EOF forever.
    let deadline = Instant::now() + Duration::from_millis(700);
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(StreamMsg::Out(chunk)) => emit_lines(&chunk, &mut pending, on_line),
            Ok(StreamMsg::Err(chunk)) => emit_lines(&chunk, &mut pending, on_line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !pending.trim().is_empty() {
        on_line(pending.trim_end());
    }
    if let Some(si) = stdin.as_mut() {
        let _ = si.flush();
    }
    exit_code.unwrap_or(-1)
}

/// Runs a process, streaming stdout/stderr to `on_line`, optionally driving
/// interactive prompts. Returns the exit code.
pub fn run_stream(
    program: &str,
    args: &[String],
    cwd: &Path,
    responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let mut cmd = Command::new(program);
    cmd.args(args);
    run_stream_cmd(cmd, cwd, responder, on_line, cancel)
}

/// Runs a .bat through cmd.exe exactly like the WPF app: cmd /d /s /c ""bat" args".
pub fn run_batch(
    bat: &Path,
    extra: &str,
    cwd: &Path,
    responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let command = if extra.is_empty() {
        format!("\"{}\"", bat.to_string_lossy())
    } else {
        format!("\"{}\" {}", bat.to_string_lossy(), extra)
    };
    let mut cmd = Command::new("cmd.exe");
    cmd.raw_arg(format!("/d /s /c \"{command}\""));
    run_stream_cmd(cmd, cwd, responder, on_line, cancel)
}

// ===================== Status =====================
#[derive(Clone, Default)]
pub struct Status {
    pub strategy: Option<String>,
    pub winws: bool,
    // Actual process image found (winws.exe or winws2.exe), if any.
    pub winws_exe: Option<String>,
    pub service: String,  // running/stopped/not_installed/unknown
    pub driver: String,
    pub ipset: String,    // none/loaded/any
    pub game_mode: u8,
    pub gf_tcp: String,
    pub gf_udp: String,
    pub youtube_ws: String, // disabled/ws-fake/ws-disorder/ws-disorder2
}

/// Native status queries used instead of spawning `sc.exe`, `tasklist.exe` and
/// `reg.exe`: periodic polling stays cheap and creates no console processes.
#[repr(C)]
struct ServiceStatusProcess {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
    process_id: u32,
    service_flags: u32,
}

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

#[link(name = "advapi32")]
extern "system" {
    fn OpenSCManagerW(
        machine: *const u16,
        database: *const u16,
        access: u32,
    ) -> Handle;
    fn OpenServiceW(scm: Handle, name: *const u16, access: u32) -> Handle;
    fn QueryServiceStatusEx(
        service: Handle,
        info_level: i32,
        buffer: *mut u8,
        buf_size: u32,
        bytes_needed: *mut u32,
    ) -> i32;
    fn CloseServiceHandle(handle: Handle) -> i32;
    fn RegOpenKeyExW(
        key: Handle,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut Handle,
    ) -> i32;
    fn RegQueryValueExW(
        key: Handle,
        value_name: *const u16,
        reserved: *mut u32,
        typ: *mut u32,
        data: *mut u8,
        cb_data: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(callback: Option<unsafe extern "system" fn(Handle, isize) -> i32>, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
    fn GetWindowTextW(hwnd: Handle, buf: *mut u16, max_count: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

struct TitleSearch {
    pid: u32,
    title: Option<String>,
}

unsafe extern "system" fn enum_title_proc(hwnd: Handle, lparam: isize) -> i32 {
    let search = &mut *(lparam as *mut TitleSearch);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == search.pid {
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let text = String::from_utf16_lossy(&buf[..len as usize]);
            if let Some(rest) = text.trim().strip_prefix("zapret:") {
                let name = rest.trim();
                if !name.is_empty() && !name.eq_ignore_ascii_case("N/A") {
                    search.title = Some(name.to_string());
                    return 0;
                }
            }
        }
    }
    1
}

fn strategy_from_window(pid: u32) -> Option<String> {
    let mut search = TitleSearch { pid, title: None };
    unsafe {
        EnumWindows(
            Some(enum_title_proc),
            &mut search as *mut TitleSearch as isize,
        );
    }
    search.title
}

fn service_state(name: &str, _cwd: &Path) -> String {
    const SC_MANAGER_CONNECT: u32 = 0x0001;
    const SERVICE_QUERY_STATUS: u32 = 0x0004;
    let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
    if scm.is_null() {
        return "unknown".into();
    }
    let wname = wide(name);
    let service = unsafe { OpenServiceW(scm, wname.as_ptr(), SERVICE_QUERY_STATUS) };
    if service.is_null() {
        let err = unsafe { GetLastError() };
        unsafe { CloseServiceHandle(scm) };
        return if err == 1060 {
            "not_installed".into()
        } else {
            "unknown".into()
        };
    }
    let mut status: ServiceStatusProcess = unsafe { std::mem::zeroed() };
    let mut needed: u32 = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            service,
            0, // SC_STATUS_PROCESS_INFO
            &mut status as *mut ServiceStatusProcess as *mut u8,
            std::mem::size_of::<ServiceStatusProcess>() as u32,
            &mut needed,
        )
    };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(scm);
    }
    if ok == 0 {
        return "unknown".into();
    }
    match status.current_state {
        1 => "stopped",
        2 => "start_pending",
        3 => "stop_pending",
        4 => "running",
        5 => "continue_pending",
        6 => "pause_pending",
        7 => "paused",
        _ => "unknown",
    }
    .into()
}

/// Detects a running winws process (v1 `winws.exe` or v2 `winws2.exe`) via a
/// native process snapshot and reads the live strategy from its window title
/// (`start "zapret: <strategy>" /min ...`).
fn winws_state(_cwd: &Path) -> (Option<String>, Option<String>) {
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let invalid = (-1isize) as Handle;
    if snapshot.is_null() || snapshot == invalid {
        return (None, None);
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut found: Option<(String, u32)> = None;
    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
        loop {
            let name = wide_to_string(&entry.sz_exe_file).to_lowercase();
            if name == "winws.exe" || name == "winws2.exe" {
                found = Some((name, entry.th32_process_id));
                break;
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snapshot) };
    match found {
        Some((exe, pid)) => {
            let strategy = strategy_from_window(pid);
            (Some(exe), strategy)
        }
        None => (None, None),
    }
}

fn kill_winws(env: &Env) {
    for image in ["winws.exe", "winws2.exe"] {
        capture("taskkill.exe", &["/IM", image, "/F"], &env.base);
    }
}

pub fn read_strategy_name(_cwd: &Path) -> Option<String> {
    const KEY_READ: u32 = 0x0002_0019;
    // Predefined HKEY_LOCAL_MACHINE handle (0x80000002). Using the wrong
    // predefined key here made the service strategy always read as None.
    const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
    let hklm = HKEY_LOCAL_MACHINE as Handle;
    let subkey = wide(r"SYSTEM\CurrentControlSet\Services\zapret");
    let mut hkey: Handle = std::ptr::null_mut();
    let rc = unsafe {
        RegOpenKeyExW(
            hklm,
            subkey.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if rc != 0 || hkey.is_null() {
        return None;
    }
    let value_name = wide("zapret-discord-youtube");
    let mut typ: u32 = 0;
    let mut buf = [0u16; 1024];
    let mut cb = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut typ,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        return None;
    }
    let units = (cb as usize / 2).min(buf.len());
    let value = String::from_utf16_lossy(&buf[..units])
        .trim_end_matches('\0')
        .trim()
        .to_string();
    if value.is_empty() || value.eq_ignore_ascii_case("zapret-discord-youtube") {
        None
    } else {
        Some(value)
    }
}

fn driver_service_rank(state: &str) -> u8 {
    match state {
        // A running driver wins over the other service being merely installed
        // or stopped (for example, hidden Monkey is running while the old
        // WinDivert service still exists).
        "running" => 5,
        "start_pending" | "stop_pending" | "pause_pending" | "continue_pending" => 4,
        "paused" => 3,
        "stopped" => 2,
        "unknown" => 1,
        _ => 0,
    }
}

pub fn read_status(env: &Env) -> Status {
    let cwd = &env.base;
    let win = service_state("WinDivert", cwd);
    let monkey = service_state("monkey", cwd);
    let driver = if driver_service_rank(&monkey) > driver_service_rank(&win) {
        monkey
    } else {
        win
    };

    let service = service_state("zapret", cwd);
    let (winws_exe, live_strategy) = winws_state(cwd);
    let winws = winws_exe.is_some();
    let registry_strategy = read_strategy_name(cwd);
    // Prefer the live strategy from the running process; the registry value is
    // the fallback for a running service without a window title and the only
    // source when nothing is running.
    let strategy = if service == "running" || winws {
        live_strategy.or(registry_strategy)
    } else {
        registry_strategy
    };

    let profile = ZapretProfile::detect(env);
    let game = read_game_filter_state(&env.base, profile.game_filter);
    let st = Status {
        strategy,
        winws,
        winws_exe,
        service,
        driver,
        ipset: read_ipset(env, &profile),
        game_mode: game.mode,
        gf_tcp: game.tcp,
        gf_udp: game.udp,
        youtube_ws: if profile.has_youtube_ws {
            read_youtube_ws(env)
        } else {
            "disabled".into()
        },
    };
    st
}

/// Reads the YouTube WS mode from `utils\youtube_ws.enabled`. When the file is
/// absent `service.bat` falls back to `ws-disorder` (and creates the file on
/// its next status run), so mirror that default here.
fn read_youtube_ws(env: &Env) -> String {
    let path = env.utils().join("youtube_ws.enabled");
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return "ws-disorder".into(),
    };
    for line in text.lines() {
        let (k, v) = match line.split_once('=') {
            Some(x) => x,
            None => continue,
        };
        if k.trim().eq_ignore_ascii_case("mode") {
            let mode = v.trim().to_lowercase();
            if !mode.is_empty() {
                return mode;
            }
        }
    }
    "ws-disorder".into()
}

/// Whether the installed `service.bat` knows the YouTube WS filter (zapret
/// 2.0+). Older builds (1.10) do not have it, so the UI must hide that block.
pub fn youtube_ws_supported(env: &Env) -> bool {
    match fs::read(env.service_bat()) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).to_lowercase();
            text.contains("youtube_ws_switch") || text.contains("youtube_ws.enabled")
        }
        Err(_) => false,
    }
}

fn read_ipset(env: &Env, profile: &ZapretProfile) -> String {
    let path = env.lists().join("ipset-all.txt");
    match fs::read_to_string(path) {
        Ok(t) => {
            if profile.ipset == IpSetKind::LegacyTwoState {
                if t.lines().any(|l| l.trim() == "0.0.0.0/32") {
                    "none".into()
                } else {
                    "loaded".into()
                }
            } else if t.trim().is_empty() {
                "any".into()
            } else if t.contains("203.0.113.113/32") {
                "none".into()
            } else {
                "loaded".into()
            }
        }
        Err(_) => {
            if profile.ipset == IpSetKind::LegacyTwoState {
                "loaded".into()
            } else {
                "any".into()
            }
        }
    }
}

/// Reads the IPSet mode (none/loaded/any) from an arbitrary zapret folder,
/// using the stub/dummy conventions of the version installed there.
pub fn read_ipset_at(base: &Path) -> String {
    let env = Env {
        base: base.to_path_buf(),
    };
    let profile = ZapretProfile::detect_dir(base);
    read_ipset(&env, &profile)
}

#[derive(Clone, Debug)]
pub struct GameFilterState {
    pub mode: u8,
    pub tcp: String,
    pub udp: String,
}

fn read_game_filter_state(base: &Path, kind: GameFilterKind) -> GameFilterState {
    let mut st = GameFilterState {
        mode: 0,
        tcp: "1024-65535".into(),
        udp: "1024-65535".into(),
    };
    match kind {
        GameFilterKind::BinFlag => {
            if base.join("bin").join("game_filter.enabled").is_file() {
                st.mode = 3;
            }
        }
        GameFilterKind::SingleLine => {
            let text = match fs::read_to_string(base.join("utils").join("game_filter.enabled")) {
                Ok(t) => t,
                Err(_) => return st,
            };
            let line = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let norm = line
                .strip_prefix("mode=")
                .or_else(|| line.strip_prefix("MODE="))
                .unwrap_or(line)
                .trim()
                .to_lowercase();
            st.mode = match norm.as_str() {
                "all" => 3,
                "tcp" => 1,
                "udp" => 2,
                _ => 0,
            };
        }
        GameFilterKind::KeyValue => {
            let text = match fs::read_to_string(base.join("utils").join("game_filter.enabled")) {
                Ok(t) => t,
                Err(_) => return st,
            };
            for line in text.lines() {
                let (k, v) = match line.split_once('=') {
                    Some(x) => x,
                    None => continue,
                };
                match k.trim().to_lowercase().as_str() {
                    "mode" => {
                        st.mode = match v.trim().to_lowercase().as_str() {
                            "all" => 3,
                            "tcp" => 1,
                            "udp" => 2,
                            _ => 0,
                        }
                    }
                    "tcp" => {
                        if !v.trim().is_empty() {
                            st.tcp = v.trim().into();
                        }
                    }
                    "udp" => {
                        if !v.trim().is_empty() {
                            st.udp = v.trim().into();
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    st
}

fn write_game_filter_state(
    base: &Path,
    kind: GameFilterKind,
    mode: u8,
    tcp: &str,
    udp: &str,
) -> bool {
    let remove_if_present = |path: &Path| -> bool {
        match fs::remove_file(path) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        }
    };
    match kind {
        GameFilterKind::BinFlag => {
            let dir = base.join("bin");
            let path = dir.join("game_filter.enabled");
            if mode == 0 {
                remove_if_present(&path)
            } else {
                let _ = fs::create_dir_all(&dir);
                // 1.8/1.9 only check that the file exists.
                fs::write(&path, "ENABLED\r\n").is_ok()
            }
        }
        GameFilterKind::SingleLine => {
            let dir = base.join("utils");
            let path = dir.join("game_filter.enabled");
            if mode == 0 {
                remove_if_present(&path)
            } else {
                let _ = fs::create_dir_all(&dir);
                // 1.10 reads the first line and expects exactly all/tcp/udp.
                let m = match mode {
                    1 => "tcp",
                    2 => "udp",
                    _ => "all",
                };
                fs::write(&path, format!("{m}\r\n")).is_ok()
            }
        }
        GameFilterKind::KeyValue => {
            let dir = base.join("utils");
            let _ = fs::create_dir_all(&dir);
            let m = match mode {
                1 => "tcp",
                2 => "udp",
                3 => "all",
                _ => "disabled",
            };
            let text = format!("mode={m}\ntcp={tcp}\nudp={udp}\n");
            fs::write(dir.join("game_filter.enabled"), text).is_ok()
        }
    }
}

/// Reads the game filter state from an arbitrary zapret folder (used when
/// migrating an update/rollback to the target version's flag format).
pub fn read_game_filter_at(base: &Path) -> GameFilterState {
    let profile = ZapretProfile::detect_dir(base);
    read_game_filter_state(base, profile.game_filter)
}

/// Writes the game filter state into an arbitrary zapret folder using the
/// format of the version detected there.
pub fn write_game_filter_at(base: &Path, mode: u8, tcp: &str, udp: &str) -> bool {
    let profile = ZapretProfile::detect_dir(base);
    write_game_filter_state(base, profile.game_filter, mode, tcp, udp)
}

// ===================== zapret operations =====================
pub fn ensure_driver(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let monkey = env.bin().join("Monkey64.sys").is_file();
    let (name, sys) = if monkey {
        ("monkey", "Monkey64.sys")
    } else {
        ("WinDivert", "WinDivert64.sys")
    };
    on_line(if monkey {
        "[INFO] Hidden Monkey WinDivert driver detected."
    } else {
        "[INFO] Loading the WinDivert driver..."
    });
    let (code, _) = capture("sc.exe", &["query", name], &env.base);
    if code != 0 {
        let sys_path = env.bin().join(sys).to_string_lossy().to_string();
        capture(
            "sc.exe",
            &["create", name, "type=", "kernel", "binPath=", &sys_path],
            &env.base,
        );
    }
    let (code, _) = capture("sc.exe", &["start", name], &env.base);
    let _ = cancel;
    code
}

pub fn unload_driver(env: &Env) {
    for name in ["monkey", "WinDivert", "WinDivert14"] {
        capture("sc.exe", &["stop", name], &env.base);
        capture("sc.exe", &["delete", name], &env.base);
    }
}

pub fn run_strategy(
    env: &Env,
    name: &str,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    kill_winws(env);
    ensure_driver(env, on_line, cancel);
    let bat = env.base.join(name);
    run_batch(&bat, "", &env.base, None, on_line, cancel)
}

pub fn stop_strategy(env: &Env, on_line: &mut dyn FnMut(&str)) -> i32 {
    on_line("[INFO] Stopping winws.exe / winws2.exe ...");
    kill_winws(env);
    unload_driver(env);
    0
}

/// Stops the installed `zapret` service without removing it. Used when the
/// previous state was "service installed but stopped" and it has to be
/// recreated after a test.
pub fn stop_service(env: &Env) -> i32 {
    let (code, _) = capture("net.exe", &["stop", "zapret"], &env.base);
    code
}

/// Silent restart used after a filter change. Keeps the launch type: an active
/// Windows service is stopped/started, a standalone strategy is relaunched with
/// the same .bat file. No dialog is shown (replaces the old WPF restart prompt).
pub fn restart_bypass(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let st = read_status(env);
    if st.service == "running" {
        on_line("[INFO] Restarting the zapret service ...");
        capture("net.exe", &["stop", "zapret"], &env.base);
        let mut waited = 0;
        while waited < 50 && service_state("zapret", &env.base) != "stopped" {
            std::thread::sleep(Duration::from_millis(200));
            waited += 1;
        }
        ensure_driver(env, on_line, cancel);
        let (code, _) = capture("net.exe", &["start", "zapret"], &env.base);
        return code;
    }
    if st.winws {
        let mut name = st.strategy.clone().unwrap_or_default();
        if name.is_empty() {
            on_line("[ERROR] Could not detect the running strategy.");
            return -1;
        }
        if !name.to_lowercase().ends_with(".bat") {
            name.push_str(".bat");
        }
        if !env.base.join(&name).is_file() {
            on_line(&format!("[ERROR] Strategy file not found: {name}"));
            return -1;
        }
        on_line(&format!("[INFO] Restarting the standalone strategy: {name}"));
        return run_strategy(env, &name, on_line, cancel);
    }
    0
}

fn service_menu(
    env: &Env,
    option: &str,
    responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    // The option is injected through the responder.
    let profile = ZapretProfile::detect(env);
    let mut default_responder;
    let r: &mut MenuResponder = match responder {
        Some(r) => r,
        None => {
            default_responder = MenuResponder::new(
                vec![
                    (profile.main_prompt.into(), option.to_string()),
                    (profile.main_prompt.into(), "0".into()),
                ],
                vec![("Press any key to continue".into(), "".into())],
            );
            &mut default_responder
        }
    };
    run_batch(&env.service_bat(), "admin", &env.base, Some(r), on_line, cancel)
}

/// Finds the menu number printed next to `target` in the strategy selection
/// list. Matching the real output works for every zapret version, including
/// 1.8/1.9 where service.bat enumerates files in directory order instead of
/// sorting them like the manager does.
fn menu_strategy_index(raw: &str, target: &str) -> Option<String> {
    let target = target.trim();
    for line in raw.lines() {
        let line = line.trim();
        if let Some((num, rest)) = line.split_once(". ") {
            let num = num.trim();
            if !num.is_empty()
                && num.chars().all(|c| c.is_ascii_digit())
                && rest.trim().eq_ignore_ascii_case(target)
            {
                return Some(num.to_string());
            }
        }
    }
    None
}

pub fn install_service(
    env: &Env,
    name: &str,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let profile = ZapretProfile::detect(env);
    // Registry values and window titles store the strategy without ".bat",
    // while the UI and update helper pass the file name with it.
    let wanted = if name.to_lowercase().ends_with(".bat") {
        name.to_string()
    } else {
        format!("{name}.bat")
    };
    let target = env
        .strategies()
        .into_iter()
        .find(|s| s.eq_ignore_ascii_case(&wanted));
    let Some(target) = target else {
        on_line(&format!("[ERROR] strategy not found: {name}"));
        return -1;
    };
    // Persist the full install dialogue so a failure can be diagnosed even
    // after the app is closed.
    let log_path = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("install-log.txt");
    let mut log_file = {
        let _ = fs::create_dir_all(log_path.parent().unwrap_or(env.base.as_path()));
        fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .ok()
    };
    let raw = Arc::new(Mutex::new(String::new()));
    let raw_log = raw.clone();
    let mut log = |s: &str| {
        {
            let mut r = raw_log.lock().unwrap();
            r.push_str(s);
            r.push('\n');
        }
        on_line(s);
        if let Some(f) = log_file.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    };

    ensure_driver(env, &mut log, cancel);
    // Drive the original service.bat exactly like the .NET app does: answer
    // the main menu ("1"), then the strategy number, then "0" to leave. The
    // strategy number is resolved from the list actually printed by
    // service.bat, because 1.8/1.9 do not sort it and older versions name the
    // prompts differently.
    let raw_for_strategy = raw.clone();
    let target_for_strategy = target.clone();
    let mut responder = MenuResponder::new(
        vec![
            (profile.main_prompt.into(), "1".into()),
            (profile.main_prompt.into(), "0".into()),
        ],
        vec![("Press any key to continue".into(), "".into())],
    )
    .on_prompt(
        profile.strategy_prompt,
        Box::new(move || {
            let snapshot = raw_for_strategy.lock().unwrap();
            menu_strategy_index(&snapshot, &target_for_strategy).unwrap_or_else(|| "0".into())
        }),
    );
    let code = service_menu(env, "1", Some(&mut responder), &mut log, cancel);
    // Give the service a moment to reach RUNNING before the UI reads status.
    for _ in 0..50 {
        let state = service_state("zapret", &env.base);
        if state == "running" || state == "not_installed" {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Some(f) = log_file.as_mut() {
        let _ = writeln!(
            f,
            "[APP] install finished: exit={code}, service={}",
            service_state("zapret", &env.base)
        );
    }
    code
}

pub fn remove_services(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let code = service_menu(env, "2", None, on_line, cancel);
    unload_driver(env);
    code
}

/// Stops the bypass no matter how it was started. A running Windows service is
/// removed (that is the only way to stop it), a standalone winws.exe is killed.
pub fn stop_bypass(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let st = read_status(env);
    let mut code = 0;
    if st.service != "not_installed" {
        // Remove the service even if it is currently stopped: the single
        // Â«Stop bypassÂ» button must also clean up an installed service.
        on_line("[INFO] The bypass is installed as a service: stopping and removing it ...");
        code = remove_services(env, on_line, cancel);
    } else if st.winws {
        on_line("[INFO] Stopping winws.exe / winws2.exe ...");
        kill_winws(env);
    }
    unload_driver(env);
    code
}

/// Finds the service.bat menu entry that jumps to `label` (for example
/// `service_diagnostics`). zapret 1.10 and 2.0 number the menu differently, so
/// hardcoding an option is not safe.
fn menu_option_for(env: &Env, label: &str) -> Option<String> {
    let bytes = fs::read(env.service_bat()).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        if !line.contains(label) {
            continue;
        }
        let mut rest = line;
        while let Some(a) = rest.find('"') {
            let after = &rest[a + 1..];
            match after.find('"') {
                Some(b) => {
                    let value = &after[..b];
                    if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) {
                        return Some(value.to_string());
                    }
                    rest = &after[b + 1..];
                }
                None => break,
            }
        }
    }
    None
}

pub fn diagnostics(
    env: &Env,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
    ask_conflicts: Box<dyn FnMut(&str) -> String + Send>,
    ask_cache: Box<dyn FnMut(&str) -> String + Send>,
) -> i32 {
    let profile = ZapretProfile::detect(env);
    let option = menu_option_for(env, "goto service_diagnostics").unwrap_or_else(|| {
        if profile.has_youtube_ws {
            "12".into()
        } else if profile.has_hosts_update {
            "11".into()
        } else {
            "4".into()
        }
    });

    // Keep a snapshot of everything printed so far so the callbacks can show
    // the list of conflicting services when service.bat asks about them.
    let raw = Arc::new(Mutex::new(String::new()));
    let raw_for_line = raw.clone();
    let mut wrapped = move |s: &str| {
        {
            let mut r = raw_for_line.lock().unwrap();
            r.push_str(s);
            r.push('\n');
        }
        on_line(s);
    };

    let raw_for_conflicts = raw.clone();
    let mut ask_conf = ask_conflicts;
    let conflicts_noarg: Box<dyn FnMut() -> String + Send> = Box::new(move || {
        let snapshot = raw_for_conflicts.lock().unwrap().clone();
        ask_conf(&snapshot)
    });
    let raw_for_cache = raw.clone();
    let mut ask_c = ask_cache;
    let cache_noarg: Box<dyn FnMut() -> String + Send> = Box::new(move || {
        let snapshot = raw_for_cache.lock().unwrap().clone();
        ask_c(&snapshot)
    });

    // Mirror the prompts of service.bat: conflicting bypass services (default
    // N there) and clearing the Discord cache (default Y there). Both are
    // shown as real yes/no dialogs in the app.
    let mut responder = MenuResponder::new(
        vec![
            (profile.main_prompt.into(), option.clone()),
            (profile.main_prompt.into(), "0".into()),
        ],
        vec![("Press any key to continue".into(), "".into())],
    )
    .on_prompt(
        "Do you want to remove these conflicting services",
        conflicts_noarg,
    )
    .on_prompt("Do you want to clear the Discord", cache_noarg);

    service_menu(env, &option, Some(&mut responder), &mut wrapped, cancel)
}

pub fn set_game_filter(env: &Env, mode: u8, tcp: &str, udp: &str) {
    let profile = ZapretProfile::detect(env);
    let _ = write_game_filter_state(&env.base, profile.game_filter, mode, tcp, udp);
}

pub fn set_youtube_ws(env: &Env, mode: &str) {
    let _ = fs::create_dir_all(env.utils());
    let _ = fs::write(env.utils().join("youtube_ws.enabled"), format!("mode={mode}\r\n"));
}

const YT_WS_TEST_OVERRIDE: &[u8] = b"mode=disabled\r\n";

fn youtube_ws_test_backup_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("youtube_ws_test.bak")
}

/// Temporarily switches YouTube WS to `disabled` for a strategy test (the
/// zapret 2.0 test results may misreport `YouTubeVideoRedirect` otherwise).
/// The original file (or its absence) is saved so it can be restored after the
/// test or on the next startup if the app was interrupted.
pub fn begin_test_youtube_ws_override(env: &Env) -> bool {
    if !youtube_ws_supported(env) {
        return false;
    }
    let path = env.utils().join("youtube_ws.enabled");
    let original = fs::read(&path).ok();
    if let Some(bytes) = &original {
        if String::from_utf8_lossy(bytes)
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case("mode=disabled"))
        {
            return false;
        }
    }
    let backup = youtube_ws_test_backup_path();
    if let Some(dir) = backup.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let mut data = Vec::new();
    match &original {
        Some(bytes) => {
            data.extend_from_slice(b"PRESENT\n");
            data.extend_from_slice(bytes);
        }
        None => data.extend_from_slice(b"ABSENT\n"),
    }
    if fs::write(&backup, &data).is_err() {
        return false;
    }
    if fs::create_dir_all(env.utils()).is_err()
        || fs::write(&path, YT_WS_TEST_OVERRIDE).is_err()
    {
        let _ = fs::remove_file(&backup);
        return false;
    }
    true
}

/// Restores the YouTube WS mode saved by `begin_test_youtube_ws_override`.
/// If the mode file was changed by someone else in the meantime, that newer
/// value is kept.
pub fn end_test_youtube_ws_override(env: &Env) {
    let backup = youtube_ws_test_backup_path();
    let Ok(data) = fs::read(&backup) else {
        return;
    };
    let path = env.utils().join("youtube_ws.enabled");
    let current = fs::read(&path).ok();
    if current.as_deref() == Some(YT_WS_TEST_OVERRIDE) {
        if data.starts_with(b"PRESENT\n") {
            let _ = fs::write(&path, &data[8..]);
        } else if data.starts_with(b"ABSENT\n") {
            let _ = fs::remove_file(&path);
        }
    }
    let _ = fs::remove_file(&backup);
}

pub fn recover_test_youtube_ws(env: &Env) {
    if youtube_ws_test_backup_path().is_file() {
        end_test_youtube_ws_override(env);
    }
}

// ===================== Windivert hiding (windivert-hide) =====================

const HIDE_EMBEDDED_DLL: &[u8] =
    include_bytes!("../assets/windivert-hide/WinDivert.dll");
const HIDE_EMBEDDED_SYS: &[u8] =
    include_bytes!("../assets/windivert-hide/Monkey64.sys");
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

fn hide_data_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("windivert-hide")
}

fn sanitize_version(v: &str) -> String {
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

fn hide_backup_dir(env: &Env) -> PathBuf {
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

fn hide_backup_exists(env: &Env) -> bool {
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

fn pending_notice_path() -> PathBuf {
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

pub fn set_ipsets(env: &Env, mode: &str) -> bool {
    let profile = ZapretProfile::detect(env);
    let _ = fs::create_dir_all(env.lists());
    let list = env.lists().join("ipset-all.txt");
    let backup = env.lists().join("ipset-all.txt.backup");

    if profile.ipset == IpSetKind::LegacyTwoState {
        // zapret 1.8 uses a 0.0.0.0/32 stub for the disabled mode and only
        // knows loaded/empty (shown as loaded/none in the UI).
        let dummy = "0.0.0.0/32";
        return match mode {
            "none" => {
                let already_disabled = fs::read_to_string(&list)
                    .map(|t| t.lines().any(|l| l.trim() == dummy))
                    .unwrap_or(false);
                if !already_disabled && list.exists() {
                    if backup.exists() {
                        let _ = fs::remove_file(&backup);
                    }
                    let _ = fs::rename(&list, &backup);
                }
                fs::write(&list, format!("{dummy}\r\n")).is_ok()
            }
            "loaded" => {
                if backup.exists() {
                    let _ = fs::remove_file(&list);
                    fs::rename(&backup, &list).is_ok()
                } else {
                    match fs::read_to_string(&list) {
                        Ok(t) => {
                            let disabled = t.lines().any(|l| l.trim() == dummy);
                            !t.trim().is_empty() && !disabled
                        }
                        Err(_) => false,
                    }
                }
            }
            _ => true,
        };
    }

    match mode {
        "none" => {
            if !backup.exists() && list.exists() {
                let _ = fs::rename(&list, &backup);
            }
            fs::write(&list, "203.0.113.113/32\r\n").is_ok()
        }
        "any" => fs::write(&list, "").is_ok(),
        "loaded" => {
            if backup.exists() {
                let _ = fs::remove_file(&list);
                fs::rename(&backup, &list).is_ok()
            } else {
                // No saved list to restore. The official service.bat tells the
                // user to update the list first; report the failure so the UI
                // can offer that instead of pretending the mode changed.
                match fs::read_to_string(&list) {
                    Ok(t) => !t.trim().is_empty() && !t.contains("203.0.113.113/32"),
                    Err(_) => false,
                }
            }
        }
        _ => true,
    }
}

// ===================== List freshness (IPSet / hosts) =====================
// Mirrors ZapretService.IpsetNeedsUpdate / HostsNeedsUpdate and the WPF
// StatusChecking / StatusUpToDate / StatusUpdateAvailable / StatusError labels.
const IPSET_LIST_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
const HOSTS_LIST_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/hosts";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListStatus {
    Unknown,
    Checking,
    UpToDate,
    UpdateAvailable,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListOutcome {
    Updated,
    AlreadyUpToDate,
    DownloadFailed,
    GithubUnavailable,
    SaveFailed,
}

pub fn hosts_file_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

/// Why a GitHub request failed. `GithubUnavailable` means the connection
/// itself failed (DNS, TCP, TLS, timeout), as opposed to an HTTP error such as
/// 404/403 returned by a reachable GitHub.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    GithubUnavailable,
    Failed,
}

/// Curl exit codes that mean the host could not be reached at all.
fn is_connection_error(code: i32) -> bool {
    matches!(code, 5 | 6 | 7 | 16 | 18 | 28 | 35 | 52 | 55 | 56 | 60)
}

fn classify_curl(code: i32) -> NetError {
    if is_connection_error(code) {
        NetError::GithubUnavailable
    } else {
        NetError::Failed
    }
}

fn download_text(url: &str) -> Result<String, NetError> {
    let out = Command::new("curl.exe")
        .args(["-s", "-f", "-L", "--max-time", "30", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| NetError::Failed)?;
    if !out.status.success() {
        return Err(classify_curl(out.status.code().unwrap_or(-1)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").trim().to_string()
}

pub fn ipset_needs_update(env: &Env, content: &str) -> bool {
    match fs::read_to_string(env.lists().join("ipset-all.txt")) {
        Ok(current) => normalize_newlines(&current) != normalize_newlines(content),
        Err(_) => true,
    }
}

pub fn hosts_needs_update(content: &str) -> bool {
    let current = match fs::read_to_string(hosts_file_path()) {
        Ok(s) => s,
        Err(_) => return true,
    };
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return false;
    }
    let first = lines[0];
    let last = lines[lines.len() - 1];
    !current.contains(first) || !current.contains(last)
}

pub fn list_needs_update(env: &Env, hosts: bool, content: &str) -> bool {
    if hosts {
        hosts_needs_update(content)
    } else {
        ipset_needs_update(env, content)
    }
}

fn download_list(hosts: bool) -> Result<String, NetError> {
    download_text(if hosts { HOSTS_LIST_URL } else { IPSET_LIST_URL })
}

/// Result of checking both lists. `github_unavailable` lets the UI raise one
/// "GitHub is unreachable" notice even though the per-list status is just Error.
pub struct ListsCheck {
    pub ipset: ListStatus,
    pub hosts: ListStatus,
    pub github_unavailable: bool,
}

/// Downloads both lists and reports whether each one is current. Runs on a
/// background thread (network access), never on the UI thread.
pub fn check_lists(env: &Env) -> ListsCheck {
    let profile = ZapretProfile::detect(env);
    let mut github_unavailable = false;
    let mut check_one = |hosts: bool| match download_list(hosts) {
        Ok(c) => {
            if list_needs_update(env, hosts, &c) {
                ListStatus::UpdateAvailable
            } else {
                ListStatus::UpToDate
            }
        }
        Err(e) => {
            if e == NetError::GithubUnavailable {
                github_unavailable = true;
            }
            ListStatus::Error
        }
    };
    let ipset = check_one(false);
    let hosts = if profile.has_hosts_update {
        check_one(true)
    } else {
        ListStatus::Unknown
    };
    ListsCheck {
        ipset,
        hosts,
        github_unavailable,
    }
}

/// Downloads and installs one list, exactly like the WPF auto-install path:
/// IPSet is overwritten, hosts entries are appended to the system hosts file.
fn apply_downloaded_list(env: &Env, hosts: bool, content: String) -> ListOutcome {
    if !list_needs_update(env, hosts, &content) {
        return ListOutcome::AlreadyUpToDate;
    }
    let ok = if hosts {
        append_hosts(&content)
    } else {
        fs::create_dir_all(env.lists()).is_ok()
            && fs::write(env.lists().join("ipset-all.txt"), content.as_bytes()).is_ok()
    };
    if ok {
        ListOutcome::Updated
    } else {
        ListOutcome::SaveFailed
    }
}

/// Downloads a list to a temporary file so byte progress can be reported
/// (Some(fraction) with Content-Length, None when the size is unknown).
fn download_text_with_progress(
    url: &str,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<String, NetError> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = std::env::temp_dir().join(format!(
        "zapret-list-download-{}-{stamp}.tmp",
        std::process::id()
    ));
    let result = download_file_with_progress(
        url,
        &temp,
        Path::new("."),
        None,
        30,
        0,
        on_progress,
        cancel,
    );
    match result {
        Ok(()) => {
            let text = fs::read_to_string(&temp)
                .map_err(|_| NetError::Failed);
            let _ = fs::remove_file(&temp);
            text
        }
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Progress-aware variant of `update_list` for explicit user actions.
pub fn update_list_with_progress(
    env: &Env,
    hosts: bool,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> ListOutcome {
    let url = if hosts { HOSTS_LIST_URL } else { IPSET_LIST_URL };
    let content = match download_text_with_progress(url, on_progress, cancel) {
        Ok(c) => c,
        Err(NetError::GithubUnavailable) => return ListOutcome::GithubUnavailable,
        Err(NetError::Failed) => return ListOutcome::DownloadFailed,
    };
    on_progress(Some(1.0));
    apply_downloaded_list(env, hosts, content)
}

/// Progress-aware hosts download for the explicit "Update hosts" action.
pub fn download_hosts_content_with_progress(
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<String, NetError> {
    download_text_with_progress(HOSTS_LIST_URL, on_progress, cancel)
}

/// Appends only the downloaded entries to the hosts file, keeping everything
/// that is already there (the "add entries" offer in the hosts update dialog).
pub fn append_hosts(content: &str) -> bool {
    let text = format!("\r\n{}", content.trim_end());
    fs::OpenOptions::new()
        .append(true)
        .open(hosts_file_path())
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .is_ok()
}

/// Fully replaces the system hosts file with the downloaded content (unlike
/// [`update_list`], which appends only the missing entries).
pub fn rewrite_hosts(content: &str) -> bool {
    let normalized = content.replace("\r\n", "\n").replace('\n', "\r\n");
    fs::write(hosts_file_path(), normalized.as_bytes()).is_ok()
}

pub fn set_auto_update(env: &Env, enabled: bool) {
    // zapret 1.8/1.9 have no utils\check_updates.enabled flag; the manager's
    // own update scheduler works independently of it.
    if !ZapretProfile::detect(env).has_check_updates_flag {
        return;
    }
    let _ = fs::create_dir_all(env.utils());
    let path = env.utils().join("check_updates.enabled");
    if enabled {
        let _ = fs::write(path, "ENABLED");
    } else {
        let _ = fs::remove_file(path);
    }
}

fn run_value_exists(value: &str) -> bool {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let (code, _) = capture("reg.exe", &["query", key, "/v", value], Path::new("."));
    code == 0
}

fn delete_run_value(value: &str) {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    capture("reg.exe", &["delete", key, "/v", value, "/f"], Path::new("."));
}

pub fn is_start_with_windows() -> bool {
    run_value_exists(APP_NAME) || run_value_exists(LEGACY_APP_NAME)
}

pub fn set_start_with_windows(enabled: bool) {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if enabled {
        let value = format!("\"{exe}\" --background");
        capture(
            "reg.exe",
            &["add", key, "/v", APP_NAME, "/t", "REG_SZ", "/d", &value, "/f"],
            Path::new("."),
        );
        // The old name is removed once the new autostart entry is written.
        delete_run_value(LEGACY_APP_NAME);
    } else {
        delete_run_value(APP_NAME);
        delete_run_value(LEGACY_APP_NAME);
    }
}

// ===================== Tests =====================
pub fn run_test_script(
    env: &Env,
    kind: &str,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let ps1 = env.utils().join("test zapret.ps1");
    if !ps1.is_file() {
        on_line("[ERROR] 'utils\\test zapret.ps1' not found");
        return -1;
    }
    let type_arg = if kind == "dpi" { "2" } else { "1" };
    let mut responder = MenuResponder::new(
        vec![
            ("Select test type:".into(), type_arg.into()),
            ("Select test run mode:".into(), "1".into()),
        ],
        vec![("Press any key".into(), "".into())],
    );
    run_stream(
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            ps1.to_string_lossy().to_string(),
        ],
        &env.base,
        Some(&mut responder),
        on_line,
        cancel,
    )
}

#[derive(Clone, Default)]
pub struct Score {
    pub name: String,
    pub t1: f64,
    pub t2: f64,
    pub total: f64,
    pub has_t1: bool,
    pub has_t2: bool,
}

fn parse_std_line(line: &str) -> Option<(String, [f64; 5])> {
    if !line.contains("HTTP OK") {
        return None;
    }
    let (name, rest) = line.rsplit_once(" : ")?;
    let mut vals = [0.0f64; 5];
    for part in rest.split(',') {
        let (k, v) = match part.split_once(':') {
            Some(x) => x,
            None => continue,
        };
        let num: f64 = v.trim().parse().ok()?;
        match k.trim() {
            "HTTP OK" => vals[0] = num,
            "ERR" => vals[1] = num,
            "UNSUP" => vals[2] = num,
            "Ping OK" => vals[3] = num,
            "Fail" => vals[4] = num,
            _ => {}
        }
    }
    Some((name.trim().to_string(), vals))
}

fn parse_dpi_line(line: &str) -> Option<(String, [f64; 4])> {
    if !line.contains("BLOCKED") || !line.contains("FAIL") {
        return None;
    }
    let (name, rest) = line.rsplit_once(" : ")?;
    let mut vals = [0.0f64; 4];
    for part in rest.split(',') {
        let (k, v) = match part.split_once(':') {
            Some(x) => x,
            None => continue,
        };
        let num: f64 = v.trim().parse().ok()?;
        match k.trim() {
            "OK" => vals[0] = num,
            "FAIL" => vals[1] = num,
            "UNSUP" => vals[2] = num,
            "BLOCKED" => vals[3] = num,
            _ => {}
        }
    }
    Some((name.trim().to_string(), vals))
}

/// Builds the ranked score list from already parsed report files. Used after a
/// test finishes so the notification and auto-select use the same numbers as
/// the history block (the report files are the source of truth).
pub fn scores_from_reports(std: Option<&TestReport>, dpi: Option<&TestReport>) -> Vec<Score> {
    let mut map: HashMap<String, (f64, f64, bool, bool)> = HashMap::new();
    if let Some(r) = std {
        for s in &r.strategies {
            let e = map.entry(s.name.clone()).or_insert((0.0, 0.0, false, false));
            e.0 = s.frac;
            e.2 = true;
        }
    }
    if let Some(r) = dpi {
        for s in &r.strategies {
            let e = map.entry(s.name.clone()).or_insert((0.0, 0.0, false, false));
            e.1 = s.frac;
            e.3 = true;
        }
    }
    // In a full test both suites are present. A strategy that failed to run in
    // one of them still takes part in the ranking, but the missing suite counts
    // as 0% so an incomplete strategy cannot outrank a fully tested one.
    let combined = std.is_some() && dpi.is_some();
    let mut out: Vec<Score> = map
        .into_iter()
        .map(|(name, (std, dpi_v, has_std, has_dpi))| Score {
            name,
            t1: std * 100.0,
            t2: dpi_v * 100.0,
            total: if combined {
                (std + dpi_v) / 2.0 * 100.0
            } else {
                (std + dpi_v) * 100.0
            },
            has_t1: has_std,
            has_t2: has_dpi,
        })
        .collect();
    out.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    // A single-suite run keeps the best strategy named in its own report, the
    // same way the history block orders the run. Without this the notification
    // could name a different strategy than the results list when several
    // configs share the top score (the official script breaks such ties itself).
    if std.is_none() || dpi.is_none() {
        if let Some(report) = std.or(dpi) {
            if let Some(best) = &report.best {
                if let Some(pos) = out.iter().position(|s| &s.name == best) {
                    if pos > 0 {
                        let s = out.remove(pos);
                        out.insert(0, s);
                    }
                }
            }
        }
    }
    out
}

// ===================== Test results history =====================
//
// The strategy finder stores every finished run as an official
// `utils\test results\test_results_*.txt` report (one file per suite). These
// helpers read those files back so the history block survives restarts.
// A small journal written by the app records which files belong to one run;
// reports produced outside the app fall back to a time-based pairing.

#[derive(Clone)]
pub struct ReportStrategy {
    pub name: String,
    pub frac: f64,
    pub detail: String,
}

#[derive(Clone)]
pub struct TestReport {
    pub file: String,
    pub started: String,
    pub epoch: i64,
    pub kind: String,
    pub tested: u32,
    pub total: u32,
    pub strategies: Vec<ReportStrategy>,
    pub complete: bool,
    pub best: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    All,
    Standard,
    Dpi,
}

#[derive(Clone, Default)]
pub struct RunStrategy {
    pub name: String,
    pub t1: f64,
    pub t2: f64,
    pub total: f64,
    pub has_t1: bool,
    pub has_t2: bool,
    pub std_detail: Option<String>,
    pub dpi_detail: Option<String>,
}

#[derive(Clone)]
pub struct TestRun {
    pub started: String,
    pub epoch: i64,
    pub kind: RunKind,
    pub merged_by_time: bool,
    pub strategies: Vec<RunStrategy>,
    pub tested: u32,
    pub total: u32,
    pub http_counts: Option<(u32, u32)>,
    pub dpi_counts: Option<(u32, u32)>,
}

#[derive(Clone)]
pub struct ResultFile {
    pub name: String,
    pub len: u64,
    pub mtime: u64,
}

#[derive(Clone)]
pub struct RunJournal {
    pub mode: String,
    pub files: Vec<String>,
}

fn started_epoch(started: &str) -> i64 {
    let mut it = started.split_whitespace();
    let (date, time) = match (it.next(), it.next()) {
        (Some(d), Some(t)) => (d, t),
        _ => return 0,
    };
    let mut dp = date.split('-');
    let y: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let m: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let d: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut tp = time.split(':');
    let hh: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mm: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let ss: i64 = tp
        .next()
        .and_then(|v| v.split('.').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // Howard Hinnant's days_from_civil; only differences matter here.
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + hh * 3600 + mm * 60 + ss
}

fn report_detail(line: &str) -> String {
    line.rsplit_once(" : ")
        .map(|(_, rest)| rest.trim().to_string())
        .unwrap_or_else(|| line.trim().to_string())
}

/// Parses one official `test_results_*.txt` report. Incomplete (still being
/// written) files are returned with `complete == false` and are not rendered.
pub fn parse_test_report(path: &Path) -> Option<TestReport> {
    let file = path.file_name()?.to_string_lossy().to_string();
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');

    let mut started_raw = String::new();
    let mut kind = String::new();
    let mut tested = 0u32;
    let mut total = 0u32;
    let mut in_analytics = false;
    let mut have_best = false;
    let mut best_name: Option<String> = None;
    let mut strategies: Vec<ReportStrategy> = Vec::new();

    for line in text.lines() {
        let t = line.trim();
        if let Some((key, value)) = t.split_once(':') {
            match key.trim() {
                "Started" => started_raw = value.trim().to_string(),
                "Test type" => kind = value.trim().to_lowercase(),
                "Configs" => {
                    let nums: Vec<u32> = value
                        .split_whitespace()
                        .filter_map(|p| p.parse().ok())
                        .collect();
                    tested = nums.first().copied().unwrap_or(0);
                    total = nums.get(1).copied().unwrap_or(tested);
                }
                _ => {}
            }
        }
        if t.starts_with("=== ANALYTICS") {
            in_analytics = true;
            continue;
        }
        if !in_analytics {
            continue;
        }
        if t.starts_with("Best strategy:") {
            have_best = true;
            best_name = t
                .split_once(':')
                .map(|(_, v)| v.trim().to_string())
                .filter(|v| !v.is_empty());
            continue;
        }
        let std_score = |v: [f64; 5]| {
            let good = v[0] + v[3];
            let bad = v[1] + v[4];
            if good + bad > 0.0 {
                good / (good + bad)
            } else {
                0.0
            }
        };
        let dpi_score = |v: [f64; 4]| {
            let good = v[0];
            let bad = v[1] + v[3];
            if good + bad > 0.0 {
                good / (good + bad)
            } else {
                0.0
            }
        };
        let parsed = if kind == "dpi" {
            parse_dpi_line(t).map(|(name, v)| (name, dpi_score(v)))
        } else if kind == "standard" {
            parse_std_line(t).map(|(name, v)| (name, std_score(v)))
        } else if let Some((name, v)) = parse_std_line(t) {
            // zapret 1.10 reports have no Test type header; infer it from the
            // analytics lines so both generations produce the same scores.
            kind = "standard".into();
            Some((name, std_score(v)))
        } else if let Some((name, v)) = parse_dpi_line(t) {
            kind = "dpi".into();
            Some((name, dpi_score(v)))
        } else {
            None
        };
        if let Some((name, frac)) = parsed {
            strategies.push(ReportStrategy {
                name,
                frac,
                detail: report_detail(t),
            });
        }
    }
    if tested == 0 && total == 0 && !strategies.is_empty() {
        tested = strategies.len() as u32;
        total = tested;
    }

    if started_raw.is_empty() {
        let stem = file
            .trim_start_matches("test_results_")
            .trim_end_matches(".txt");
        if let Some((d, t)) = stem.split_once('_') {
            started_raw = format!("{} {}", d, t.replacen('-', ":", 2));
        }
    }
    let started = if started_raw.split_whitespace().count() >= 2 {
        started_raw
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        started_raw.clone()
    };
    let epoch = started_epoch(&started_raw);
    let complete = have_best && !strategies.is_empty();
    Some(TestReport {
        file,
        started,
        epoch,
        kind,
        tested,
        total,
        strategies,
        complete,
        best: best_name,
    })
}

/// Lists report files with the metadata used by the UI cache.
pub fn list_result_files(dir: &Path) -> Vec<ResultFile> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("test_results_") || !name.ends_with(".txt") {
                continue;
            }
            let meta = entry.metadata().ok();
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            out.push(ResultFile { name, len, mtime });
        }
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

pub fn runs_journal_path() -> PathBuf {
    let dir = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    dir.join("ZapretDeck").join("test-runs-rust.txt")
}

/// Reads the run journal written by the app after each finished test.
pub fn load_test_runs() -> Vec<RunJournal> {
    let text = match fs::read_to_string(runs_journal_path()) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('|');
        let _ts = parts.next();
        let mode = match parts.next() {
            Some(m) => m.trim().to_string(),
            None => continue,
        };
        let files: Vec<String> = parts
            .next()
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if files.is_empty() || !matches!(mode.as_str(), "all" | "standard" | "dpi") {
            continue;
        }
        out.push(RunJournal { mode, files });
    }
    out
}

/// Records which report files were produced by one test started in the app.
pub fn append_test_run(mode: &str, files: &[String]) {
    if files.is_empty() {
        return;
    }
    let path = runs_journal_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}|{}|{}", now_string(), mode, files.join(";"));
    }
}

fn reports_overlap(a: &TestReport, b: &TestReport) -> f64 {
    if a.strategies.is_empty() || b.strategies.is_empty() {
        return 0.0;
    }
    let names: HashSet<&str> = b.strategies.iter().map(|s| s.name.as_str()).collect();
    let inter = a
        .strategies
        .iter()
        .filter(|s| names.contains(s.name.as_str()))
        .count();
    inter as f64 / a.strategies.len().max(b.strategies.len()) as f64
}

fn make_run(
    kind: RunKind,
    std_i: Option<usize>,
    dpi_i: Option<usize>,
    merged_by_time: bool,
    reports: &[TestReport],
) -> TestRun {
    let std = std_i.map(|i| reports[i].clone());
    let dpi = dpi_i.map(|i| reports[i].clone());
    let (started, epoch) = match (&std, &dpi) {
        (Some(a), Some(b)) if b.epoch < a.epoch => (b.started.clone(), b.epoch),
        (Some(a), _) => (a.started.clone(), a.epoch),
        (None, Some(b)) => (b.started.clone(), b.epoch),
        (None, None) => (String::new(), 0),
    };

    let mut map: HashMap<String, RunStrategy> = HashMap::new();
    if let Some(r) = &std {
        for st in &r.strategies {
            let e = map
                .entry(st.name.clone())
                .or_insert_with(|| RunStrategy {
                    name: st.name.clone(),
                    ..Default::default()
                });
            e.t1 = st.frac * 100.0;
            e.has_t1 = true;
            e.std_detail = Some(st.detail.clone());
        }
    }
    if let Some(r) = &dpi {
        for st in &r.strategies {
            let e = map
                .entry(st.name.clone())
                .or_insert_with(|| RunStrategy {
                    name: st.name.clone(),
                    ..Default::default()
                });
            e.t2 = st.frac * 100.0;
            e.has_t2 = true;
            e.dpi_detail = Some(st.detail.clone());
        }
    }
    let mut strategies: Vec<RunStrategy> = map.into_values().collect();
    // A combined run averages both suites; a strategy missing from one report
    // counts the missing suite as 0%, matching scores_from_reports().
    let combined = std.is_some() && dpi.is_some();
    for s in &mut strategies {
        s.total = if combined {
            (s.t1 + s.t2) / 2.0
        } else if s.has_t1 {
            s.t1
        } else {
            s.t2
        };
    }
    strategies.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    // A single-suite run keeps the best strategy named in its own report: the
    // official script can break ties differently from the combined ranking.
    if std.is_none() || dpi.is_none() {
        if let Some(report) = std.as_ref().or(dpi.as_ref()) {
            if let Some(best) = &report.best {
                if let Some(pos) = strategies.iter().position(|s| &s.name == best) {
                    if pos > 0 {
                        let s = strategies.remove(pos);
                        strategies.insert(0, s);
                    }
                }
            }
        }
    }
    // For a full run report how many strategies completed both suites instead
    // of hiding a failed suite behind the larger count from the other one.
    let tested = if let (Some(a), Some(b)) = (&std, &dpi) {
        let dpi_names: HashSet<&str> = b.strategies.iter().map(|s| s.name.as_str()).collect();
        a.strategies
            .iter()
            .filter(|s| dpi_names.contains(s.name.as_str()))
            .count() as u32
    } else {
        std.as_ref()
            .map(|r| r.tested)
            .unwrap_or(0)
            .max(dpi.as_ref().map(|r| r.tested).unwrap_or(0))
    };
    let total = std
        .as_ref()
        .map(|r| r.total)
        .unwrap_or(0)
        .max(dpi.as_ref().map(|r| r.total).unwrap_or(0));
    let http_counts = std.as_ref().map(|r| (r.tested, r.total));
    let dpi_counts = dpi.as_ref().map(|r| (r.tested, r.total));

    TestRun {
        started,
        epoch,
        kind,
        merged_by_time,
        strategies,
        tested,
        total,
        http_counts,
        dpi_counts,
    }
}

/// Groups parsed reports into runs. Journal entries are authoritative; the
/// remaining reports are paired by close start time and a matching strategy
/// set (marked `merged_by_time` so the UI can explain the assumption).
pub fn group_test_runs(reports: &[TestReport], journals: &[RunJournal]) -> Vec<TestRun> {
    let mut used = vec![false; reports.len()];
    let mut runs = Vec::new();

    for journal in journals.iter().rev() {
        let mut std_i = None;
        let mut dpi_i = None;
        for name in &journal.files {
            for (i, r) in reports.iter().enumerate() {
                if used[i] || !r.complete || &r.file != name {
                    continue;
                }
                match r.kind.as_str() {
                    "dpi" if dpi_i.is_none() => dpi_i = Some(i),
                    "standard" if std_i.is_none() => std_i = Some(i),
                    _ => {}
                }
            }
        }
        let kind = match journal.mode.as_str() {
            "all" => RunKind::All,
            "dpi" => RunKind::Dpi,
            _ => RunKind::Standard,
        };
        if kind == RunKind::Standard {
            dpi_i = None;
        }
        if kind == RunKind::Dpi {
            std_i = None;
        }
        if std_i.is_none() && dpi_i.is_none() {
            continue;
        }
        if let Some(i) = std_i {
            used[i] = true;
        }
        if let Some(i) = dpi_i {
            used[i] = true;
        }
        runs.push(make_run(kind, std_i, dpi_i, false, reports));
    }

    let mut stds: Vec<usize> = (0..reports.len())
        .filter(|i| !used[*i] && reports[*i].complete && reports[*i].kind == "standard")
        .collect();
    let mut dpis: Vec<usize> = (0..reports.len())
        .filter(|i| !used[*i] && reports[*i].complete && reports[*i].kind == "dpi")
        .collect();
    stds.sort_by_key(|i| reports[*i].epoch);
    dpis.sort_by_key(|i| reports[*i].epoch);

    for si in stds {
        if used[si] {
            continue;
        }
        let mut pair: Option<(usize, i64)> = None;
        for di in &dpis {
            if used[*di] {
                continue;
            }
            let diff = (reports[*di].epoch - reports[si].epoch).abs();
            if diff > 900 {
                continue;
            }
            if reports_overlap(&reports[si], &reports[*di]) < 0.75 {
                continue;
            }
            if pair.map(|(_, best)| diff < best).unwrap_or(true) {
                pair = Some((*di, diff));
            }
        }
        used[si] = true;
        if let Some((di, _)) = pair {
            used[di] = true;
            runs.push(make_run(RunKind::All, Some(si), Some(di), true, reports));
        } else {
            runs.push(make_run(RunKind::Standard, Some(si), None, false, reports));
        }
    }
    for di in dpis {
        if !used[di] {
            used[di] = true;
            runs.push(make_run(RunKind::Dpi, None, Some(di), false, reports));
        }
    }

    runs.sort_by(|a, b| b.epoch.cmp(&a.epoch));
    runs
}

fn recycle_files(files: &[PathBuf]) -> Result<(), String> {
    const FO_DELETE: u32 = 3;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOERRORUI: u16 = 0x0400;

    let mut from: Vec<u16> = Vec::new();
    for f in files {
        for unit in f.as_os_str().encode_wide() {
            from.push(unit);
        }
        from.push(0);
    }
    from.push(0);

    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(format!("recycle failed (code {rc})"));
    }
    if op.f_any_operations_aborted != 0 {
        return Err("recycle was cancelled".into());
    }
    Ok(())
}

/// Deletes only `test_results_*.txt` and the run journal; other files in the
/// folder are left untouched. Returns the number of removed reports.
pub fn clear_test_results(dir: &Path, recycle: bool) -> Result<usize, String> {
    let files = list_result_files(dir);
    if files.is_empty() {
        let _ = fs::remove_file(runs_journal_path());
        return Ok(0);
    }
    let paths: Vec<PathBuf> = files.iter().map(|f| dir.join(&f.name)).collect();
    if recycle {
        recycle_files(&paths)?;
    } else {
        let mut failed = 0usize;
        for p in &paths {
            if fs::remove_file(p).is_err() {
                failed += 1;
            }
        }
        if failed > 0 {
            return Err(format!("{failed} file(s) could not be deleted"));
        }
    }
    let _ = fs::remove_file(runs_journal_path());
    Ok(files.len())
}

// ===================== Updates / integrity =====================
const VERSION_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/main/.service/version.txt";

fn local_version_in(base: &Path) -> String {
    if let Ok(text) = fs::read_to_string(base.join("service.bat")) {
        if let Some(line) = text.lines().find(|l| l.contains("LOCAL_VERSION=")) {
            if let Some(v) = line.split("LOCAL_VERSION=").nth(1) {
                let v = v.trim().trim_matches('"').trim();
                return v.to_string();
            }
        }
    }
    "0.0.0".into()
}

pub fn local_version(env: &Env) -> String {
    local_version_in(&env.base)
}

pub fn remote_version() -> Result<String, NetError> {
    let (code, out) = capture(
        "curl.exe",
        &["-s", "-L", "--max-time", "20", VERSION_URL],
        Path::new("."),
    );
    if code != 0 {
        return Err(classify_curl(code));
    }
    let v = out.trim().to_string();
    if v.is_empty() {
        Err(NetError::Failed)
    } else {
        Ok(v)
    }
}

pub fn version_newer(local: &str, remote: &str) -> bool {
    let parse = |v: &str| -> Vec<i64> {
        v.split('.')
            .map(|p| p.trim().parse::<i64>().unwrap_or(0))
            .collect()
    };
    let a = parse(local);
    let b = parse(remote);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return y > x;
        }
    }
    false
}

pub fn release_url(version: &str) -> String {
    format!(
        "https://github.com/Flowseal/zapret-discord-youtube/releases/download/{v}/zapret-discord-youtube-{v}.zip",
        v = version
    )
}

fn unique_temp(prefix: &str) -> PathBuf {
    let id = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    std::env::temp_dir().join(format!("{prefix}-{id}"))
}

fn copy_dir_with(
    src: &Path,
    dst: &Path,
    skip_app: bool,
    on_file: &mut dyn FnMut(),
) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_with(&from, &to, skip_app, &mut *on_file)?;
        } else {
            if skip_app && is_app_file(&from) {
                continue;
            }
            let _ = fs::copy(&from, &to);
            on_file();
        }
    }
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path, skip_app: bool) -> std::io::Result<()> {
    let mut noop = || {};
    copy_dir_with(src, dst, skip_app, &mut noop)
}

fn is_app_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if name == "zapretdeck.exe" || name == "zapretmanager.exe" || name == "zapret-ui-rust.exe" {
        return true;
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(n) = cur.file_name().and_then(|n| n.to_str()) {
            if name == n.to_lowercase() {
                return true;
            }
        }
    }
    false
}

/// Phases of the update flow, used by the UI to label the progress bar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdatePhase {
    Starting,
    Stopping,
    Backup,
    Download,
    Extracting,
    Replacing,
    Restoring,
}

/// Why an update failed. Only the download step can be caused by GitHub being
/// unreachable; extraction/backup problems are local.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdateError {
    Download(NetError),
    Extract,
}

/// Public wrapper around the curl progress downloader, used by the staged
/// update flow (the download itself is never re-implemented in update.rs).
pub fn download_update_zip(
    url: &str,
    dest: &Path,
    cwd: &Path,
    on_progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    download_with_progress(url, dest, cwd, on_progress, cancel)
}

pub fn apply_update(
    env: &Env,
    url: &str,
    create_backup: bool,
    manual_strategy: Option<&str>,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, UpdatePhase),
    cancel: &AtomicBool,
) -> Result<(), UpdateError> {
    let st = read_status(env);
    let was_service = st.service == "running" || st.service == "stopped";
    let was_manual_running = st.winws && !was_service;
    let strategy = st.strategy.clone();

    on_progress(0.0, UpdatePhase::Starting);
    on_line("[INFO] Stopping zapret service and processes...");
    on_progress(0.02, UpdatePhase::Stopping);
    kill_winws(env);
    capture("net.exe", &["stop", "zapret"], &env.base);
    capture("sc.exe", &["delete", "zapret"], &env.base);
    capture("net.exe", &["stop", "WinDivert"], &env.base);
    capture("sc.exe", &["delete", "WinDivert"], &env.base);

    if create_backup {
        let folder = env
            .base
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "zapret".into());
        let parent = env
            .base
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| env.base.clone());
        let backup = parent.join(format!("{folder} backup {}", now_string().replace(':', "-")));
        on_line(&format!("[INFO] Backing up current files to: {}", backup.display()));
        on_progress(0.04, UpdatePhase::Backup);
        {
            let total = count_copy_files(&env.base, true).max(1);
            let mut done = 0usize;
            let mut step = |frac: f32| {
                on_progress(0.04 + 0.08 * frac, UpdatePhase::Backup);
            };
            let mut on_file = || {
                done += 1;
                if done % 8 == 0 || done == total {
                    step(done as f32 / total as f32);
                }
            };
            let _ = copy_dir_with(&env.base, &backup, true, &mut on_file);
        }
        on_progress(0.12, UpdatePhase::Backup);
    } else {
        on_line("[INFO] Backup skipped.");
        on_progress(0.12, UpdatePhase::Backup);
    }

    let zip = unique_temp("zapret-update").with_extension("zip");
    let zip_s = zip.to_string_lossy().to_string();
    on_line("[INFO] Downloading update...");
    on_progress(0.12, UpdatePhase::Download);
    let download = {
        let mut download_progress = |frac: f32| {
            on_progress(0.12 + 0.68 * frac, UpdatePhase::Download);
        };
        download_with_progress(url, &zip, &env.base, &mut download_progress, cancel)
    };
    if let Err(e) = download {
        on_line(match e {
            NetError::GithubUnavailable => "[ERROR] GitHub is unreachable",
            NetError::Failed => "[ERROR] download failed",
        });
        return Err(UpdateError::Download(e));
    }

    let extract = unique_temp("zapret-extract");
    let _ = fs::create_dir_all(&extract);
    let ext_s = extract.to_string_lossy().to_string();
    on_progress(0.82, UpdatePhase::Extracting);
    let (code, _) = capture("tar.exe", &["-xf", &zip_s, "-C", &ext_s], &env.base);
    if code != 0 {
        on_line("[ERROR] extraction failed");
        let _ = fs::remove_file(&zip);
        return Err(UpdateError::Extract);
    }

    // The archive usually contains a single top-level folder.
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

    on_line("[INFO] Replacing files...");
    on_progress(0.86, UpdatePhase::Replacing);
    {
        let total = count_copy_files(&source, true).max(1);
        let mut done = 0usize;
        let mut step = |frac: f32| {
            on_progress(0.86 + 0.08 * frac, UpdatePhase::Replacing);
        };
        let mut on_file = || {
            done += 1;
            if done % 8 == 0 || done == total {
                step(done as f32 / total as f32);
            }
        };
        let _ = copy_dir_with(&source, &env.base, true, &mut on_file);
    }
    on_progress(0.94, UpdatePhase::Replacing);
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir_all(&extract);

    on_progress(0.96, UpdatePhase::Restoring);
    if was_service {
        if let Some(name) = strategy {
            if !name.is_empty() {
                on_line(&format!("[INFO] Reinstalling service: {name}"));
                install_service(env, &name, on_line, cancel);
            }
        }
    } else if was_manual_running {
        if let Some(name) = manual_strategy {
            if !name.is_empty() {
                on_line(&format!("[INFO] Restarting strategy: {name}"));
                let _ = run_strategy(env, name, on_line, cancel);
            }
        }
    }
    on_progress(1.0, UpdatePhase::Restoring);
    Ok(())
}

/// Reads the total size of a remote file from a HEAD request. Used only to
/// turn the growing temp-file size into a real download percentage; a missing
/// or malformed header simply disables the percentage for that download.
fn remote_size(url: &str, cwd: &Path, user_agent: Option<&str>) -> Option<u64> {
    let mut args: Vec<String> = vec![
        "-L".into(),
        "--fail".into(),
        "-s".into(),
        "-I".into(),
    ];
    if let Some(ua) = user_agent {
        args.push("-A".into());
        args.push(ua.to_string());
    }
    args.push(url.to_string());
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (code, out) = capture("curl.exe", &arg_refs, cwd);
    if code != 0 {
        return None;
    }
    out.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse::<u64>().ok()
            } else {
                None
            }
        })
        .last()
}

/// Downloads a file with curl and reports progress. `Some(fraction)` is sent
/// when the total size is known from `Content-Length`; `None` is sent when it
/// is unknown (the caller should show an indeterminate progress state).
/// Returns `NetError::Failed` if cancelled (callers check `cancel`).
pub fn download_file_with_progress(
    url: &str,
    dest: &Path,
    cwd: &Path,
    user_agent: Option<&str>,
    max_time_secs: u32,
    retries: u32,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    let total = remote_size(url, cwd, user_agent).filter(|v| *v > 0);
    if total.is_none() {
        on_progress(None);
    }
    let dest_s = dest.to_string_lossy().to_string();
    let mut cmd = Command::new("curl.exe");
    cmd.args(["-L", "--fail", "-s", "-o", dest_s.as_str()]);
    if let Some(ua) = user_agent {
        cmd.arg("-A").arg(ua);
    }
    if retries > 0 {
        cmd.arg("--retry").arg(retries.to_string());
    }
    if max_time_secs > 0 {
        cmd.arg("--max-time").arg(max_time_secs.to_string());
    }
    cmd.arg(url)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return Err(NetError::Failed),
    };
    let pid = child.id();
    loop {
        if cancel.load(Ordering::Relaxed) {
            kill_tree(pid);
            let _ = child.wait();
            let _ = fs::remove_file(dest);
            return Err(NetError::Failed);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let code = status.code().unwrap_or(-1);
                if code != 0 {
                    let _ = fs::remove_file(dest);
                    return Err(classify_curl(code));
                }
                on_progress(Some(1.0));
                return Ok(());
            }
            Ok(None) => {}
            Err(_) => {
                kill_tree(pid);
                let _ = child.wait();
                let _ = fs::remove_file(dest);
                return Err(NetError::Failed);
            }
        }
        if let Some(total) = total {
            let size = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            on_progress(Some((size as f32 / total as f32).clamp(0.0, 0.999)));
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn download_with_progress(
    url: &str,
    dest: &Path,
    cwd: &Path,
    on_progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    let total = remote_size(url, cwd, None).filter(|v| *v > 0);
    let dest_s = dest.to_string_lossy().to_string();
    let mut cmd = Command::new("curl.exe");
    cmd.args(["-L", "--fail", "-s", "-o", dest_s.as_str(), url])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return Err(NetError::Failed),
    };
    let pid = child.id();

    loop {
        if cancel.load(Ordering::Relaxed) {
            kill_tree(pid);
            let _ = child.wait();
            let _ = fs::remove_file(dest);
            return Err(NetError::Failed);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let code = status.code().unwrap_or(-1);
                if code != 0 {
                    let _ = fs::remove_file(dest);
                    return Err(classify_curl(code));
                }
                on_progress(1.0);
                return Ok(());
            }
            Ok(None) => {}
            Err(_) => {
                kill_tree(pid);
                let _ = child.wait();
                let _ = fs::remove_file(dest);
                return Err(NetError::Failed);
            }
        }
        if let Some(total) = total {
            let size = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            on_progress((size as f32 / total as f32).clamp(0.0, 0.999));
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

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

fn walk_files(root: &Path) -> Vec<String> {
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

fn count_copy_files(root: &Path, skip_app: bool) -> usize {
    walk_files(root)
        .into_iter()
        .filter(|rel| !skip_app || !is_app_file(&root.join(rel)))
        .count()
}

fn file_sha256(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|bytes| sha256_hex(&bytes))
}

fn folder_version(env: &Env) -> String {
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

fn is_manager_exe_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("zapret-ui-rust.exe")
        || name.eq_ignore_ascii_case("zapretdeck.exe")
        || name.eq_ignore_ascii_case("zapretmanager.exe")
}

/// Official files whose contents are updated independently of the release
/// archive (lists, test targets): presence is checked, hashes are not.
fn is_user_data_official(rel_lower: &str) -> bool {
    rel_lower.starts_with("lists/")
        || rel_lower == "utils/targets.txt"
        || rel_lower == "bin/active_discord_udp.bin"
        || rel_lower == "bin/active_game_udp.bin"
}

/// Flags and backups created/removed by the manager or the original scripts
/// while operating: they are optional and never count as missing, modified or
/// extra.
fn is_working_flag(rel_lower: &str) -> bool {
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
fn is_ignored_extra(rel_lower: &str) -> bool {
    let fname = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    if is_manager_exe_name(fname) {
        return true;
    }
    is_working_flag(rel_lower)
}

fn is_hide_special(rel_lower: &str) -> bool {
    matches!(
        rel_lower,
        "bin/windivert.dll" | "bin/windivert64.sys" | "bin/monkey64.sys"
    )
}

/// Whether an extra file looks related to zapret: strategies/scripts in the
/// root and files inside the zapret service folders. Everything else (root
/// documents, images, arbitrary folders) is treated as unrelated.
fn is_zapret_related_extra(rel_lower: &str) -> bool {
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

/// Creates a desktop shortcut to this executable (mirrors the WPF action).
///
/// WScript.Shell is ANSI-bound: on a system with a non-Cyrillic ANSI code
/// page it refuses paths that contain Cyrillic characters (e.g. a OneDrive
/// "Рабочий стол" desktop or an installation folder under a Cyrillic path).
/// Creating the .lnk at the 8.3 short path and filling in short paths as
/// well avoids those characters, while Explorer still sees the shortcut on
/// the normal desktop.
pub fn create_desktop_shortcut() -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let exe_s = exe.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "$ErrorActionPreference='Stop'; \
         $fso=New-Object -ComObject Scripting.FileSystemObject; \
         $desk=[Environment]::GetFolderPath('Desktop'); \
         $deskS=$fso.GetFolder($desk).ShortPath; \
         $exeS=$fso.GetFile('{exe}').ShortPath; \
         $w=New-Object -ComObject WScript.Shell; \
         $old=$deskS+'\\Zapret Manager.lnk'; \
         if(Test-Path -LiteralPath $old){{ Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }}; \
         $old2=$deskS+'\\ZapretManager.lnk'; \
         if(Test-Path -LiteralPath $old2){{ Remove-Item -LiteralPath $old2 -Force -ErrorAction SilentlyContinue }}; \
         $s=$w.CreateShortcut($deskS+'\\ZapretDeck.lnk'); \
         $s.TargetPath=$exeS; \
         $s.WorkingDirectory=$fso.GetFile('{exe}').ParentFolder.ShortPath; \
         $s.IconLocation=$exeS; \
         $s.Save()",
        exe = exe_s
    );
    let (code, _) = capture(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps],
        Path::new("."),
    );
    code == 0
}

/// Desktop folder of the current user (`CSIDL_DESKTOPDIRECTORY`).
fn desktop_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let hr = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            0x0010, // CSIDL_DESKTOPDIRECTORY
            std::ptr::null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    };
    if hr != 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

/// Whether a "ZapretDeck" (or legacy "ZapretManager") shortcut already exists.
pub fn desktop_shortcut_exists() -> bool {
    desktop_dir()
        .map(|desk| {
            desk.join("ZapretDeck.lnk").is_file() || desk.join("ZapretManager.lnk").is_file()
        })
        .unwrap_or(false)
}

/// Recreates the desktop shortcut under the new name when only the legacy
/// "ZapretManager.lnk" exists; the old shortcut is removed by the creator.
pub fn migrate_legacy_shortcut() {
    let Some(desk) = desktop_dir() else {
        return;
    };
    if desk.join("ZapretManager.lnk").is_file() {
        let _ = create_desktop_shortcut();
    }
}

/// Removes the "ZapretDeck" (and legacy "ZapretManager") shortcut if it exists.
pub fn remove_desktop_shortcut() -> bool {
    let Some(desk) = desktop_dir() else {
        return false;
    };
    let mut removed = false;
    for name in ["ZapretDeck.lnk", "ZapretManager.lnk"] {
        let path = desk.join(name);
        if path.is_file() && fs::remove_file(path).is_ok() {
            removed = true;
        }
    }
    removed
}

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

const FAKE_DISCORD_FILE: &str = "ACTIVE_DISCORD_UDP.bin";
const FAKE_GAME_FILE: &str = "ACTIVE_GAME_UDP.bin";

fn fakes_data_dir() -> PathBuf {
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
        let _ = fs::write(&ver_path, ver);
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

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7)
                ^ w[i - 15].rotate_right(18)
                ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17)
                ^ w[i - 2].rotate_right(19)
                ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};

    static TMP_ID: AtomicUsize = AtomicUsize::new(0);

    fn temp_base(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "zapret-rust-test-{tag}-{}-{}",
            std::process::id(),
            TMP_ID.fetch_add(1, AOrdering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write_bat(base: &Path, text: &str) {
        fs::write(base.join("service.bat"), text).unwrap();
    }

    #[test]
    fn profile_detection_for_all_families() {
        let b18 = temp_base("p18");
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nset /p menu_choice=Enter choice (0-8):\r\nset /p \"choice=Input file index (number): \"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        let p18 = ZapretProfile::detect_dir(&b18);
        assert_eq!(p18.game_filter, GameFilterKind::BinFlag);
        assert_eq!(p18.ipset, IpSetKind::LegacyTwoState);
        assert!(!p18.has_tests && !p18.has_hosts_update && !p18.has_active_fakes);
        assert!(!p18.has_youtube_ws && !p18.has_check_updates_flag);
        assert_eq!(p18.main_prompt, "Enter choice (");
        assert_eq!(p18.strategy_prompt, "Input file index");

        let b19 = temp_base("p19");
        fs::create_dir_all(b19.join("bin")).unwrap();
        write_bat(
            &b19,
            "set \"LOCAL_VERSION=1.9.0\"\r\nset /p menu_choice=Enter choice (0-8):\r\nset /p \"choice=Input file index (number): \"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^203\\.0\\.113\\.113/32$\"\r\n",
        );
        let p19 = ZapretProfile::detect_dir(&b19);
        assert_eq!(p19.game_filter, GameFilterKind::BinFlag);
        assert_eq!(p19.ipset, IpSetKind::Modern);
        assert!(!p19.has_tests && !p19.has_hosts_update && !p19.has_active_fakes);
        assert!(!p19.has_youtube_ws);
        assert_eq!(p19.main_prompt, "Enter choice (");
        assert_eq!(p19.strategy_prompt, "Input file index");

        let b110 = temp_base("p110");
        fs::create_dir_all(b110.join("utils")).unwrap();
        fs::write(b110.join("utils").join("test zapret.ps1"), "").unwrap();
        write_bat(
            &b110,
            "set \"LOCAL_VERSION=1.10.0\"\r\nset /p menu_choice=   Select option (0-12): \r\nset /p \"choice=Input option (0-!count!, default: 0): \"\r\nset /p \"replace_choice=Enter choice: \"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nfindstr /C:\"203.0.113.113/32\"\r\nif exist \"%~dp0utils\\check_updates.enabled\"\r\n:hosts_update\r\n:replace_active_fakes\r\n",
        );
        let p110 = ZapretProfile::detect_dir(&b110);
        assert_eq!(p110.game_filter, GameFilterKind::SingleLine);
        assert_eq!(p110.ipset, IpSetKind::Modern);
        assert!(p110.has_tests && p110.has_hosts_update && p110.has_active_fakes);
        assert!(!p110.has_youtube_ws);
        assert!(p110.has_check_updates_flag);
        assert_eq!(p110.main_prompt, "Select option (0-");
        assert_eq!(p110.strategy_prompt, "Input option (0-");

        let b20 = temp_base("p20");
        fs::create_dir_all(b20.join("utils")).unwrap();
        fs::write(b20.join("utils").join("test zapret.ps1"), "").unwrap();
        write_bat(
            &b20,
            "set \"LOCAL_VERSION=2.0.0\"\r\nset /p \"menu_choice=   Select option (0-13): \"\r\nset /p \"choice=Select option (0-!count!, default: 0): \"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n:save_game_filter_settings\r\nfindstr /C:\"203.0.113.113/32\"\r\n:hosts_update\r\n:replace_active_fakes\r\n:youtube_ws_switch\r\nif exist utils\\check_updates.enabled\r\n",
        );
        let p20 = ZapretProfile::detect_dir(&b20);
        assert_eq!(p20.game_filter, GameFilterKind::KeyValue);
        assert_eq!(p20.ipset, IpSetKind::Modern);
        assert!(p20.has_tests && p20.has_hosts_update && p20.has_active_fakes);
        assert!(p20.has_youtube_ws && p20.has_check_updates_flag);
        assert_eq!(p20.main_prompt, "Select option (0-");
        assert_eq!(p20.strategy_prompt, ", default: 0)");

        for b in [b18, b19, b110, b20] {
            let _ = fs::remove_dir_all(b);
        }
    }

    #[test]
    fn game_filter_adapters_use_version_format() {
        let b18 = temp_base("gf18");
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\n",
        );
        assert!(write_game_filter_at(&b18, 3, "1024-65535", "1024-65535"));
        assert_eq!(read_game_filter_at(&b18).mode, 3);
        assert!(b18.join("bin").join("game_filter.enabled").is_file());
        assert!(write_game_filter_at(&b18, 0, "1024-65535", "1024-65535"));
        assert!(!b18.join("bin").join("game_filter.enabled").exists());
        assert_eq!(read_game_filter_at(&b18).mode, 0);

        let b110 = temp_base("gf110");
        fs::create_dir_all(b110.join("utils")).unwrap();
        write_bat(
            &b110,
            "set \"LOCAL_VERSION=1.10.0\"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        assert!(write_game_filter_at(&b110, 2, "1-2", "3-4"));
        assert_eq!(
            fs::read_to_string(b110.join("utils").join("game_filter.enabled")).unwrap(),
            "udp\r\n"
        );
        assert_eq!(read_game_filter_at(&b110).mode, 2);
        assert!(write_game_filter_at(&b110, 0, "1024-65535", "1024-65535"));
        assert!(!b110.join("utils").join("game_filter.enabled").exists());
        assert_eq!(read_game_filter_at(&b110).mode, 0);

        let b20 = temp_base("gf20");
        fs::create_dir_all(b20.join("utils")).unwrap();
        write_bat(
            &b20,
            "set \"LOCAL_VERSION=2.0.0\"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n",
        );
        assert!(write_game_filter_at(&b20, 1, "2000-3000", "4000-5000"));
        let st = read_game_filter_at(&b20);
        assert_eq!(st.mode, 1);
        assert_eq!(st.tcp, "2000-3000");
        assert_eq!(st.udp, "4000-5000");

        for b in [b18, b110, b20] {
            let _ = fs::remove_dir_all(b);
        }
    }

    #[test]
    fn legacy_ipset_two_state_roundtrip() {
        let b18 = temp_base("ip18");
        fs::create_dir_all(b18.join("lists")).unwrap();
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        let env = Env { base: b18.clone() };
        let list = env.lists().join("ipset-all.txt");
        let backup = env.lists().join("ipset-all.txt.backup");
        fs::write(&list, "1.2.3.0/24\r\n").unwrap();
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "loaded");

        assert!(set_ipsets(&env, "none"));
        assert!(fs::read_to_string(&list).unwrap().contains("0.0.0.0/32"));
        assert_eq!(fs::read_to_string(&backup).unwrap().trim(), "1.2.3.0/24");
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "none");

        assert!(set_ipsets(&env, "loaded"));
        assert_eq!(fs::read_to_string(&list).unwrap().trim(), "1.2.3.0/24");
        assert!(!backup.exists());
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "loaded");
        let _ = fs::remove_dir_all(b18);
    }

    #[test]
    fn menu_strategy_index_matches_printed_list() {
        let old = "Pick one of the options:\r\n1. general (ALT).bat\r\n10. general (ALT2).bat\r\n2. general (ALT10).bat\r\n";
        assert_eq!(
            menu_strategy_index(old, "general (ALT10).bat").as_deref(),
            Some("2")
        );
        let new = "  1. general (ALT).bat\r\n  2. general (ALT2).bat\r\n  3. general (ALT10).bat\r\n";
        assert_eq!(
            menu_strategy_index(new, "general (ALT10).bat").as_deref(),
            Some("3")
        );
        assert_eq!(menu_strategy_index(new, "missing.bat"), None);
    }

    #[test]
    fn parse_legacy_110_report_without_header() {
        let base = temp_base("rep110");
        let std_file = base.join("test_results_2026-01-02_03-04-05.txt");
        fs::write(
            &std_file,
            "Config: general.bat (Type: standard)\r\n=== ANALYTICS ===\r\ngeneral.bat : HTTP OK: 3, ERR: 0, UNSUP: 0, Ping OK: 2, Fail: 0\r\nBest strategy: general.bat\r\n",
        )
        .unwrap();
        let r = parse_test_report(&std_file).unwrap();
        assert!(r.complete);
        assert_eq!(r.kind, "standard");
        assert_eq!(r.best.as_deref(), Some("general.bat"));
        assert_eq!(r.strategies.len(), 1);
        assert_eq!(r.tested, 1);
        assert_eq!(r.total, 1);

        let dpi_file = base.join("test_results_2026-01-02_03-10-00.txt");
        fs::write(
            &dpi_file,
            "Config: general.bat (Type: dpi)\r\n=== ANALYTICS ===\r\ngeneral.bat : OK: 2, FAIL: 1, UNSUP: 0, BLOCKED: 1\r\nBest strategy: general.bat\r\n",
        )
        .unwrap();
        let r = parse_test_report(&dpi_file).unwrap();
        assert!(r.complete);
        assert_eq!(r.kind, "dpi");
        assert_eq!(r.strategies.len(), 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn menu_responder_install_flow_old_and_new() {
        // 1.8/1.9 prompts: Enter choice + Input file index.
        let mut old = MenuResponder::new(
            vec![
                ("Enter choice (".into(), "1".into()),
                ("Enter choice (".into(), "0".into()),
            ],
            vec![("Press any key to continue".into(), "".into())],
        )
        .on_prompt(
            "Input file index",
            Box::new(|| "2".into()),
        );
        assert_eq!(old.feed("Enter choice (0-8): "), Some("1".into()));
        assert_eq!(
            old.feed("1. a.bat\r\n2. b.bat\r\nInput file index (number): "),
            Some("2".into())
        );
        assert_eq!(old.feed("Press any key to continue . . ."), Some("".into()));
        assert_eq!(old.feed("Enter choice (0-8): "), Some("0".into()));

        // 2.0 prompts: both menus share "Select option (0-"; the install
        // prompt is distinguished by ", default: 0)".
        let mut new = MenuResponder::new(
            vec![
                ("Select option (0-".into(), "1".into()),
                ("Select option (0-".into(), "0".into()),
            ],
            vec![("Press any key to continue".into(), "".into())],
        )
        .on_prompt(", default: 0)", Box::new(|| "3".into()));
        assert_eq!(new.feed("Select option (0-13): "), Some("1".into()));
        assert_eq!(
            new.feed("  1. a.bat\r\n  3. c.bat\r\nSelect option (0-2, default: 0): "),
            Some("3".into())
        );
        assert_eq!(new.feed("Select option (0-13): "), Some("0".into()));
    }

    fn run_fake_diagnostics(bat: &str, conflict: Option<&str>, cache: &str) -> String {
        let base = temp_base("diag");
        write_bat(&base, bat);
        let env = Env { base: base.clone() };
        let raw = Arc::new(Mutex::new(String::new()));
        let raw_log = raw.clone();
        let mut log = |s: &str| {
            let mut r = raw_log.lock().unwrap();
            r.push_str(s);
            r.push('\n');
        };
        let conflicts_called = Arc::new(AtomicBool::new(false));
        let conflicts_flag = conflicts_called.clone();
        let conflict_answer = conflict.map(|s| s.to_string());
        let ask_conflicts = Box::new(move |_raw: &str| {
            conflicts_flag.store(true, AOrdering::SeqCst);
            conflict_answer.clone().unwrap_or_else(|| "N".to_string())
        });
        let cache_answer = cache.to_string();
        let ask_cache = Box::new(move |_raw: &str| cache_answer.clone());
        let cancel = AtomicBool::new(false);
        let code = diagnostics(&env, &mut log, &cancel, ask_conflicts, ask_cache);
        let out = raw.lock().unwrap().clone();
        assert_eq!(code, 0, "output: {out}");
        if conflict.is_none() {
            assert!(!conflicts_called.load(AOrdering::SeqCst));
        } else {
            assert!(conflicts_called.load(AOrdering::SeqCst));
        }
        let _ = fs::remove_dir_all(base);
        out
    }

    #[test]
    fn diagnostics_prompts_old_18() {
        let bat = "@echo off\r\nif \"%~1\"==\"admin\" goto menu\r\nexit /b 0\r\n:menu\r\nset /p menu_choice=Enter choice (0-8):\r\nif \"%menu_choice%\"==\"4\" goto service_diagnostics\r\nif \"%menu_choice%\"==\"0\" exit /b 0\r\ngoto menu\r\n:service_diagnostics\r\necho Diagnostics output\r\nset /p \"CHOICE=Do you want to clear the Discord cache? (Y/N) (default: Y)  \"\r\necho cache_reply=%CHOICE%\r\npause\r\ngoto menu\r\n";
        let out = run_fake_diagnostics(bat, None, "N");
        assert!(out.contains("Diagnostics output"), "output: {out}");
        assert!(out.contains("cache_reply=N"), "output: {out}");
    }

    #[test]
    fn diagnostics_prompts_new_20() {
        let bat = "@echo off\r\nset \"LOCAL_VERSION=2.0.0\"\r\nif \"%~1\"==\"admin\" goto menu\r\nexit /b 0\r\n:menu\r\nset /p \"menu_choice=   Select option (0-13): \"\r\nif \"%menu_choice%\"==\"12\" goto service_diagnostics\r\nif \"%menu_choice%\"==\"0\" exit /b 0\r\ngoto menu\r\n:service_diagnostics\r\necho Diagnostics output\r\nset /p \"CHOICE=Do you want to remove these conflicting services? (Y/N) (default: N) \"\r\necho conflict_reply=%CHOICE%\r\nset /p \"CHOICE=Do you want to clear the Discord cache (Stable, PTB, Canary, Development)? (Y/N) (default: Y) \"\r\necho cache_reply=%CHOICE%\r\npause\r\ngoto menu\r\n";
        let out = run_fake_diagnostics(bat, Some("Y"), "N");
        assert!(out.contains("Diagnostics output"), "output: {out}");
        assert!(out.contains("conflict_reply=Y"), "output: {out}");
        assert!(out.contains("cache_reply=N"), "output: {out}");
    }

    fn fake_report(
        file: &str,
        kind: &str,
        epoch: i64,
        tested: u32,
        total: u32,
        best: &str,
        rows: &[(&str, f64)],
    ) -> TestReport {
        TestReport {
            file: file.into(),
            started: "2026-12-18 20:48:52".into(),
            epoch,
            kind: kind.into(),
            tested,
            total,
            strategies: rows
                .iter()
                .map(|(name, frac)| ReportStrategy {
                    name: (*name).into(),
                    frac: *frac,
                    detail: String::new(),
                })
                .collect(),
            complete: true,
            best: Some(best.into()),
        }
    }

    #[test]
    fn combined_scores_count_missing_suite_as_zero() {
        let std = fake_report(
            "s.txt",
            "standard",
            100,
            23,
            24,
            "general (ALT11).bat",
            &[
                ("general (ALT14).bat", 1.0),
                ("general (SIMPLE FAKE).bat", 1.0),
            ],
        );
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "general (ALT14).bat",
            &[
                ("general (ALT14).bat", 0.95),
                ("general (SIMPLE FAKE).bat", 0.79),
                ("general (ALT10).bat", 0.98),
            ],
        );
        let scores = scores_from_reports(Some(&std), Some(&dpi));
        assert_eq!(
            scores.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec![
                "general (ALT14).bat",
                "general (SIMPLE FAKE).bat",
                "general (ALT10).bat"
            ]
        );
        let a14 = &scores[0];
        assert!(a14.has_t1 && a14.has_t2);
        assert!((a14.total - 97.5).abs() < 1e-9);
        let a10 = &scores[2];
        assert!(!a10.has_t1 && a10.has_t2);
        assert!((a10.t2 - 98.0).abs() < 1e-9);
        // Missing HTTP suite contributes 0%, so 98% DPI becomes 49% total.
        assert!((a10.total - 49.0).abs() < 1e-9);
        assert!((scores[1].total - 89.5).abs() < 1e-9);

        // A single-suite run keeps using the only available share.
        let dpi_only = scores_from_reports(None, Some(&dpi));
        let only_a10 = dpi_only
            .iter()
            .find(|s| s.name == "general (ALT10).bat")
            .unwrap();
        assert!(!only_a10.has_t1 && only_a10.has_t2);
        assert!((only_a10.total - 98.0).abs() < 1e-9);
    }

    #[test]
    fn combined_run_counts_only_strategies_in_both_suites() {
        let std = fake_report(
            "s.txt",
            "standard",
            100,
            23,
            24,
            "A",
            &[("A", 1.0), ("B", 0.8)],
        );
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "A",
            &[("A", 0.9), ("B", 0.94), ("C", 0.98)],
        );
        let reports = vec![std, dpi];
        let run = make_run(RunKind::All, Some(0), Some(1), false, &reports);
        assert_eq!(run.tested, 2);
        assert_eq!(run.total, 24);
        assert_eq!(run.http_counts, Some((23, 24)));
        assert_eq!(run.dpi_counts, Some((24, 24)));
        assert_eq!(
            run.strategies
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "B", "C"]
        );
        let c = run.strategies.iter().find(|s| s.name == "C").unwrap();
        assert!(!c.has_t1 && c.has_t2);
        assert!((c.total - 49.0).abs() < 1e-9);
        // The history block and the result dialog/notification agree.
        let scores = scores_from_reports(Some(&reports[0]), Some(&reports[1]));
        assert_eq!(scores[0].name, run.strategies[0].name);
        let c_score = scores.iter().find(|s| s.name == "C").unwrap();
        assert!((c_score.total - c.total).abs() < 1e-9);
    }

    #[test]
    fn legacy_appdata_migration_keeps_old_folder_and_is_one_time() {
        let base = temp_base("migrate");
        let old = base.join("ZapretManager");
        let new = base.join("ZapretDeck");
        fs::create_dir_all(old.join("tgproxy")).unwrap();
        fs::write(old.join("settings-rust.ini"), "lang=ru\n").unwrap();
        fs::write(old.join("tgproxy").join("config.json"), "{\"port\":1443}\n").unwrap();

        assert!(migrate_legacy_appdata_dirs(&old, &new));
        assert_eq!(fs::read_to_string(new.join("settings-rust.ini")).unwrap(), "lang=ru\n");
        assert_eq!(
            fs::read_to_string(new.join("tgproxy").join("config.json")).unwrap(),
            "{\"port\":1443}\n"
        );
        // The old folder stays untouched as a backup.
        assert!(old.join("settings-rust.ini").is_file());
        assert!(old.join("tgproxy").join("config.json").is_file());
        assert!(new.join(LEGACY_MIGRATION_MARKER).is_file());

        // New data must never be overwritten by a later call or by stale old files.
        fs::write(new.join("settings-rust.ini"), "lang=en\n").unwrap();
        fs::write(old.join("settings-rust.ini"), "lang=ru\n").unwrap();
        fs::write(old.join("new-only-old.txt"), "stale\n").unwrap();
        assert!(!migrate_legacy_appdata_dirs(&old, &new));
        assert_eq!(fs::read_to_string(new.join("settings-rust.ini")).unwrap(), "lang=en\n");
        assert!(!new.join("new-only-old.txt").exists());

        // Without a marker, an existing new folder is merged and its files win.
        let old2 = base.join("ZapretManager2");
        let new2 = base.join("ZapretDeck2");
        fs::create_dir_all(&old2).unwrap();
        fs::create_dir_all(&new2).unwrap();
        fs::write(old2.join("settings-rust.ini"), "old\n").unwrap();
        fs::write(old2.join("notifications-rust.txt"), "copied\n").unwrap();
        fs::write(new2.join("settings-rust.ini"), "new\n").unwrap();
        assert!(migrate_legacy_appdata_dirs(&old2, &new2));
        assert_eq!(fs::read_to_string(new2.join("settings-rust.ini")).unwrap(), "new\n");
        assert_eq!(
            fs::read_to_string(new2.join("notifications-rust.txt")).unwrap(),
            "copied\n"
        );
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn single_suite_run_keeps_counts_and_share() {
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "A",
            &[("A", 0.9), ("B", 0.8)],
        );
        let reports = vec![dpi];
        let run = make_run(RunKind::Dpi, None, Some(0), false, &reports);
        assert_eq!(run.tested, 24);
        assert_eq!(run.total, 24);
        assert_eq!(run.http_counts, None);
        assert_eq!(run.dpi_counts, Some((24, 24)));
        assert!((run.strategies[0].total - 90.0).abs() < 1e-9);
        assert!((run.strategies[1].total - 80.0).abs() < 1e-9);
    }
}
