//! Win32 platform helpers, paths, single-instance, autostart and shortcuts.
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

#[repr(C)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToLocalFileTime(ft: *const FileTime, local: *mut FileTime) -> i32;
    fn FileTimeToSystemTime(ft: *const FileTime, st: *mut SystemTime) -> i32;
}

/// Local time of a Unix timestamp (seconds). Used by the watchdog history UI.
pub(crate) fn local_time_from_unix(ts: u64) -> (u16, u16, u16, u16, u16, u16) {
    let ft_100ns = ts.saturating_add(11_644_473_600).saturating_mul(10_000_000);
    let filetime = FileTime {
        low: ft_100ns as u32,
        high: (ft_100ns >> 32) as u32,
    };
    let mut local = FileTime { low: 0, high: 0 };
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
    unsafe {
        FileTimeToLocalFileTime(&filetime, &mut local);
        FileTimeToSystemTime(&local, &mut st);
    }
    (st.year, st.month, st.day, st.hour, st.minute, st.second)
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attr: *const core::ffi::c_void, initial_owner: i32, name: *const u16) -> Handle;
    pub(crate) fn GetLastError() -> u32;
    pub(crate) fn CloseHandle(h: Handle) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetLocalTime(st: *mut SystemTime);
    pub(crate) fn GetUserDefaultUILanguage() -> u16;
}

/// Current local time as (year, month, day, hour, minute, second).
pub(crate) fn local_time_parts() -> (u16, u16, u16, u16, u16, u16) {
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
    (st.year, st.month, st.day, st.hour, st.minute, st.second)
}

pub fn now_string() -> String {
    let (year, month, day, hour, minute, second) = local_time_parts();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year, month, day, hour, minute, second
    )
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

// Registry (HKCU\...\Run) via advapi32 instead of reg.exe.
#[link(name = "advapi32")]
extern "system" {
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
    fn RegSetValueExW(
        key: Handle,
        value_name: *const u16,
        reserved: u32,
        typ: u32,
        data: *const u8,
        cb_data: u32,
    ) -> i32;
    fn RegDeleteValueW(key: Handle, value_name: *const u16) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

// COM IShellLinkW + IPersistFile for desktop shortcuts instead of PowerShell.
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_SHELL_LINK: Guid = Guid {
    data1: 0x0002_1401,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELL_LINK_W: Guid = Guid {
    data1: 0x0002_14F9,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IPERSIST_FILE: Guid = Guid {
    data1: 0x0000_010B,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut core::ffi::c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut core::ffi::c_void,
        clsctx: u32,
        iid: *const Guid,
        out: *mut *mut core::ffi::c_void,
    ) -> i32;
}

// IShellLinkW vtable slots (after IUnknown: 0 QueryInterface, 1 AddRef,
// 2 Release): 20 = SetPath, 9 = SetWorkingDirectory, 17 = SetIconLocation;
// IShellLinkW GetPath = 3.
type ComRelease = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
type ComQueryInterface =
    unsafe extern "system" fn(*mut core::ffi::c_void, *const Guid, *mut *mut core::ffi::c_void) -> i32;
type ComSetPath = unsafe extern "system" fn(*mut core::ffi::c_void, *const u16) -> i32;
type ComSetIcon = unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, i32) -> i32;
#[cfg(test)]
type ComGetPath = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    *mut u16,
    i32,
    *mut core::ffi::c_void,
    u32,
) -> i32;
type ComSave = unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, i32) -> i32;
#[cfg(test)]
type ComLoad = unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, u32) -> i32;

unsafe fn com_vtable(obj: *mut core::ffi::c_void) -> *const usize {
    *(obj as *const *const usize)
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

/// Elevated relaunch: with silent elevation enabled the on-demand Task
/// Scheduler task is started (no UAC prompt), otherwise the usual UAC prompt
/// (`runas`) is used. The login/background launch always goes through `runas`
/// because the autostart task itself already runs elevated.
pub fn launch_elevated_or_task(background: bool, silent_elevation: bool) -> bool {
    if silent_elevation && !background && run_elevated_task() {
        return true;
    }
    elevate(background)
}

/// Blocks until the process with `pid` exits. Returns `false` when the process
/// cannot be opened (for example it has already exited). Used by the
/// `--elevate-wait` helper so the elevated relaunch starts only after the
/// current instance has released the single-instance mutex.
pub fn wait_pid_exit(pid: u32) -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const INFINITE: u32 = 0xFFFF_FFFF;
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        WaitForSingleObject(h, INFINITE);
        CloseHandle(h);
        true
    }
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
        let _ = write_atomic(&path, b"ENABLED");
    } else {
        let _ = fs::remove_file(path);
    }
}

const HKEY_CURRENT_USER: Handle = 0x8000_0001usize as Handle;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn open_run_key(sam: u32) -> Option<Handle> {
    let sub = wide(RUN_KEY);
    let mut hkey: Handle = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, sam, &mut hkey) };
    if rc == 0 && !hkey.is_null() {
        Some(hkey)
    } else {
        None
    }
}

pub(crate) fn run_value_exists(value: &str) -> bool {
    let Some(key) = open_run_key(KEY_QUERY_VALUE) else {
        return false;
    };
    let name = wide(value);
    let mut typ: u32 = 0;
    let mut cb: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut typ,
            std::ptr::null_mut(),
            &mut cb,
        )
    };
    unsafe { RegCloseKey(key) };
    rc == 0
}

pub(crate) fn delete_run_value(value: &str) {
    let Some(key) = open_run_key(KEY_SET_VALUE) else {
        return;
    };
    let name = wide(value);
    unsafe {
        RegDeleteValueW(key, name.as_ptr());
        RegCloseKey(key);
    }
}

fn write_run_value() {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let Some(key) = open_run_key(KEY_SET_VALUE) else {
        return;
    };
    let value = format!("\"{exe}\" --background");
    let name = wide(APP_NAME);
    let data = wide(value.as_str());
    let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;
    unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            bytes,
        );
        RegCloseKey(key);
    }
}

/// Names of the Windows Task Scheduler tasks used for the prompt-free elevated
/// launch (on demand) and for the elevated "Start with Windows" logon task.
pub const ELEVATED_RUN_TASK: &str = "ZapretDeck";
pub const ELEVATED_AUTOSTART_TASK: &str = "ZapretDeck Autostart";

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn current_user_account() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    if user.is_empty() || domain.is_empty() {
        user
    } else {
        format!("{domain}\\{user}")
    }
}

/// Task Scheduler XML (schema 1.2) for a task of the current user that runs
/// with the highest available privileges and an interactive token. The task
/// has no execution time limit (otherwise the default 72-hour limit would kill
/// the GUI) and is allowed on battery power. `logon_trigger` adds the
/// "At log on" trigger used by the elevated autostart task.
pub fn elevated_task_xml(exe: &str, args: &str, logon_trigger: bool) -> String {
    let user = xml_escape(&current_user_account());
    let exe_xml = xml_escape(exe);
    let dir = Path::new(exe)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let dir_xml = xml_escape(&dir);
    let triggers = if logon_trigger {
        format!(
            "  <Triggers>\n    <LogonTrigger>\n      <Enabled>true</Enabled>\n      <UserId>{user}</UserId>\n    </LogonTrigger>\n  </Triggers>\n"
        )
    } else {
        String::new()
    };
    let arguments = if args.is_empty() {
        String::new()
    } else {
        format!("      <Arguments>{}</Arguments>\n", xml_escape(args))
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>ZapretDeck</Author>
    <Description>ZapretDeck: start with administrator rights without a UAC prompt.</Description>
  </RegistrationInfo>
{triggers}  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe_xml}</Command>
{arguments}      <WorkingDirectory>{dir_xml}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn schtasks(args: &[&str]) -> i32 {
    capture("schtasks.exe", args, Path::new(".")).0
}

pub fn elevated_task_exists(name: &str) -> bool {
    schtasks(&["/Query", "/TN", name]) == 0
}

fn create_elevated_task(name: &str, exe: &str, args: &str, logon_trigger: bool) -> bool {
    let xml = elevated_task_xml(exe, args, logon_trigger);
    let mut path = unique_temp("zapret-task");
    path.set_extension("xml");
    let mut bytes = Vec::with_capacity(xml.len() * 2 + 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]); // UTF-16 LE BOM
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    if fs::write(&path, &bytes).is_err() {
        return false;
    }
    let path_s = path.to_string_lossy().to_string();
    let code = schtasks(&["/Create", "/TN", name, "/XML", &path_s, "/F"]);
    let _ = fs::remove_file(&path);
    code == 0
}

fn delete_elevated_task(name: &str) {
    if elevated_task_exists(name) {
        schtasks(&["/Delete", "/TN", name, "/F"]);
    }
}

/// Starts the elevated on-demand task. Task Scheduler launches it with the
/// highest available privileges without a UAC prompt.
pub fn run_elevated_task() -> bool {
    schtasks(&["/Run", "/TN", ELEVATED_RUN_TASK]) == 0
}

fn current_exe_string() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Reconciles the autostart state for the selected elevation mode.
///
/// Normal mode uses the HKCU Run value (`--background`) and removes both
/// Task Scheduler tasks. Silent-elevation mode creates the on-demand elevated
/// task `ZapretDeck`, optionally the logon task `ZapretDeck Autostart`, and
/// removes the HKCU Run value. Returns false when the tasks could not be
/// created (for example without administrator rights).
pub fn set_start_with_windows(enabled: bool, silent_elevation: bool) -> bool {
    if !silent_elevation {
        delete_elevated_task(ELEVATED_RUN_TASK);
        delete_elevated_task(ELEVATED_AUTOSTART_TASK);
        if enabled {
            write_run_value();
        } else {
            delete_run_value(APP_NAME);
        }
        return true;
    }
    if !is_admin() {
        return false;
    }
    let exe = current_exe_string();
    if exe.is_empty() {
        return false;
    }
    if !create_elevated_task(ELEVATED_RUN_TASK, &exe, "", false) {
        return false;
    }
    if enabled {
        if !create_elevated_task(ELEVATED_AUTOSTART_TASK, &exe, "--background", true) {
            delete_elevated_task(ELEVATED_RUN_TASK);
            return false;
        }
    } else {
        delete_elevated_task(ELEVATED_AUTOSTART_TASK);
    }
    delete_run_value(APP_NAME);
    true
}

pub fn is_start_with_windows() -> bool {
    run_value_exists(APP_NAME) || elevated_task_exists(ELEVATED_AUTOSTART_TASK)
}

/// Creates a desktop shortcut to this executable (mirrors the WPF action).
///
/// WScript.Shell is ANSI-bound: on a system with a non-Cyrillic ANSI code
/// page it refuses paths that contain Cyrillic characters (e.g. a OneDrive
/// "Рабочий стол" desktop or an installation folder under a Cyrillic path).
/// Creating the .lnk at the 8.3 short path and filling in short paths as
/// well avoids those characters, while Explorer still sees the shortcut on
/// the normal desktop.
/// Creates a `.lnk` file pointing at `exe` using COM (IShellLinkW +
/// IPersistFile), without PowerShell's WScript.Shell.
pub(crate) fn create_shortcut_at(exe: &Path, lnk: &Path) -> bool {
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
    let exe_w = wide(exe);
    let dir_w = wide(exe.parent().unwrap_or(Path::new(".")));
    let icon_w = wide(exe);
    let lnk_w = wide(lnk);
    unsafe {
        let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let uninit = hr_init >= 0;
        let mut done = false;
        if hr_init >= 0 || hr_init == RPC_E_CHANGED_MODE {
            let mut shell: *mut core::ffi::c_void = std::ptr::null_mut();
            let hr = CoCreateInstance(
                &CLSID_SHELL_LINK,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut shell,
            );
            if hr >= 0 && !shell.is_null() {
                let vt = com_vtable(shell);
                let set_path: ComSetPath = std::mem::transmute(*vt.add(20));
                let set_dir: ComSetPath = std::mem::transmute(*vt.add(9));
                let set_icon: ComSetIcon = std::mem::transmute(*vt.add(17));
                let query: ComQueryInterface = std::mem::transmute(*vt.add(0));
                let release: ComRelease = std::mem::transmute(*vt.add(2));
                let fields_ok = set_path(shell, exe_w.as_ptr()) >= 0
                    && set_dir(shell, dir_w.as_ptr()) >= 0
                    && set_icon(shell, icon_w.as_ptr(), 0) >= 0;
                if fields_ok {
                    let mut persist: *mut core::ffi::c_void = std::ptr::null_mut();
                    let hr2 = query(shell, &IID_IPERSIST_FILE, &mut persist);
                    if hr2 >= 0 && !persist.is_null() {
                        let pvt = com_vtable(persist);
                        let save: ComSave = std::mem::transmute(*pvt.add(6));
                        let prelease: ComRelease = std::mem::transmute(*pvt.add(2));
                        done = save(persist, lnk_w.as_ptr(), 1) >= 0;
                        prelease(persist);
                    }
                }
                release(shell);
            }
        }
        if uninit {
            CoUninitialize();
        }
        done
    }
}

/// Test helper: reads the target path stored in a `.lnk` file.
#[cfg(test)]
pub(super) fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const SLGP_RAWPATH: u32 = 0x4;
    let lnk_w = wide(lnk);
    unsafe {
        let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let uninit = hr_init >= 0;
        let mut shell: *mut core::ffi::c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut shell,
        );
        let mut out: Option<PathBuf> = None;
        if hr >= 0 && !shell.is_null() {
            let vt = com_vtable(shell);
            let query: ComQueryInterface = std::mem::transmute(*vt.add(0));
            let release: ComRelease = std::mem::transmute(*vt.add(2));
            let mut persist: *mut core::ffi::c_void = std::ptr::null_mut();
            let hr2 = query(shell, &IID_IPERSIST_FILE, &mut persist);
            if hr2 >= 0 && !persist.is_null() {
                let pvt = com_vtable(persist);
                let load: ComLoad = std::mem::transmute(*pvt.add(5));
                let prelease: ComRelease = std::mem::transmute(*pvt.add(2));
                if load(persist, lnk_w.as_ptr(), 0) >= 0 {
                    let get_path: ComGetPath = std::mem::transmute(*vt.add(3));
                    let mut buf = [0u16; 1024];
                    if get_path(
                        shell,
                        buf.as_mut_ptr(),
                        buf.len() as i32,
                        std::ptr::null_mut(),
                        SLGP_RAWPATH,
                    ) >= 0
                    {
                        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
                        out = Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])));
                    }
                }
                prelease(persist);
            }
            release(shell);
        }
        if uninit {
            CoUninitialize();
        }
        out
    }
}

pub fn create_desktop_shortcut() -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let Some(desk) = desktop_dir() else {
        return false;
    };
    create_shortcut_at(&exe, &desk.join("ZapretDeck.lnk"))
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

/// Whether a "ZapretDeck" shortcut already exists.
pub fn desktop_shortcut_exists() -> bool {
    desktop_dir()
        .map(|desk| desk.join("ZapretDeck.lnk").is_file())
        .unwrap_or(false)
}

/// Removes the "ZapretDeck" shortcut if it exists.
pub fn remove_desktop_shortcut() -> bool {
    let Some(desk) = desktop_dir() else {
        return false;
    };
    let path = desk.join("ZapretDeck.lnk");
    path.is_file() && fs::remove_file(path).is_ok()
}

/// Human-readable Windows version from `RtlGetVersion` (the manifest-safe
/// source): `Windows 11 (10.0.26300)`.
pub fn windows_version_label() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd: [0; 128],
    };
    unsafe { RtlGetVersion(&mut info) };
    let name = match (info.major, info.minor) {
        (10, 0) if info.build >= 22000 => "Windows 11",
        (10, 0) => "Windows 10",
        (6, 3) => "Windows 8.1",
        (6, 2) => "Windows 8",
        (6, 1) => "Windows 7",
        _ => "Windows",
    };
    format!("{name} ({}.{}.{})", info.major, info.minor, info.build)
}

/// Computer name of this machine (for the support-report sanitizer).
pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let mut buf = [0u16; 256];
            #[link(name = "kernel32")]
            extern "system" {
                fn GetComputerNameW(buf: *mut u16, size: *mut u32) -> i32;
            }
            let mut size = buf.len() as u32;
            if unsafe { GetComputerNameW(buf.as_mut_ptr(), &mut size) } != 0 {
                String::from_utf16_lossy(&buf[..size as usize])
            } else {
                String::new()
            }
        })
}

// ===================== Native file dialogs =====================

#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: Handle,
    h_instance: Handle,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *mut core::ffi::c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut core::ffi::c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
    fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

fn dialog_filter_wide(filter: &[(&str, &str)]) -> Vec<u16> {
    let mut out = Vec::new();
    for (label, pattern) in filter {
        out.extend(label.encode_utf16());
        out.push(0);
        out.extend(pattern.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

/// Native Windows open/save dialog (`comdlg32`, no shell or PowerShell).
/// `filter` is a list of `(label, pattern)` pairs such as
/// `[("ZapretDeck profile", "*.json"), ("All files", "*.*")]`.
/// Returns `None` when the user cancels.
pub fn file_dialog(
    save: bool,
    title: &str,
    filter: &[(&str, &str)],
    def_ext: &str,
    default_name: &str,
    initial_dir: Option<&Path>,
) -> Option<PathBuf> {
    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_HIDEREADONLY: u32 = 0x0000_0004;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    let mut file_buf = vec![0u16; 32768];
    for (i, ch) in default_name
        .encode_utf16()
        .take(file_buf.len().saturating_sub(1))
        .enumerate()
    {
        file_buf[i] = ch;
    }
    let filter_w = dialog_filter_wide(filter);
    let title_w = wide(title);
    let dir_w = initial_dir.filter(|p| p.is_dir()).map(wide);
    let ext_w = if def_ext.is_empty() {
        None
    } else {
        Some(wide(def_ext))
    };
    let mut flags =
        OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
    if save {
        flags |= OFN_OVERWRITEPROMPT;
    } else {
        flags |= OFN_FILEMUSTEXIST;
    }
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
        lpstr_title: title_w.as_ptr(),
        flags,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: ext_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return None;
    }
    let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..len])))
}

/// Deletes a staging folder after the helper process that ran from it has
/// exited (helper mode `--cleanup-dir`). Only `.zapret-update-*` folders are
/// touched; it retries briefly while the old helper releases its executable.
pub fn cleanup_dir_after_exit(dir: &Path) {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // Only our own staging folders or the app's own %APPDATA%\ZapretDeck.
    let appdata = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("ZapretDeck");
    let is_appdata = !appdata.as_os_str().is_empty() && dir == appdata;
    if !name.starts_with(".zapret-update-") && !is_appdata {
        return;
    }
    for _ in 0..100 {
        if !dir.exists() {
            return;
        }
        if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = fs::remove_dir_all(dir);
}