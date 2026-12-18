//! Win32 platform helpers, paths, appdata migration, single-instance, autostart and shortcuts.
//!
//! Keeps all direct Win32 FFI (kernel32/user32/shell32) and registry/ shell
//! interactions in one place so the rest of the core stays plain Rust.
use super::*;

// ===================== Win32 FFI =====================
pub(crate) type Handle = *mut core::ffi::c_void;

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
    pub(crate) fn GetLastError() -> u32;
    pub(crate) fn CloseHandle(h: Handle) -> i32;
    fn GetLocalTime(st: *mut SystemTime);
    pub(crate) fn GetUserDefaultUILanguage() -> u16;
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

pub(crate) fn copy_tree_keep_existing(src: &Path, dst: &Path) -> bool {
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
pub(crate) fn migrate_legacy_appdata_dirs(old: &Path, new: &Path) -> bool {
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

#[repr(C)]
pub(crate) struct SHFILEOPSTRUCTW {
    pub(crate) hwnd: Handle,
    pub(crate) w_func: u32,
    pub(crate) p_from: *const u16,
    pub(crate) p_to: *const u16,
    pub(crate) f_flags: u16,
    pub(crate) f_any_operations_aborted: i32,
    pub(crate) h_name_mappings: *mut core::ffi::c_void,
    pub(crate) lpsz_progress_title: *const u16,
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
    pub(crate) fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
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

pub(crate) fn wide<S: AsRef<OsStr>>(s: S) -> Vec<u16> {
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

pub(crate) fn run_value_exists(value: &str) -> bool {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let (code, _) = capture("reg.exe", &["query", key, "/v", value], Path::new("."));
    code == 0
}

pub(crate) fn delete_run_value(value: &str) {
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
pub(crate) fn desktop_dir() -> Option<PathBuf> {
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
