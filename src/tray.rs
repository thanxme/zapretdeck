// System-tray icon implemented with plain Win32 on a dedicated thread.
// The tray thread owns its hidden window + message pump, so it keeps working
// even while the main eframe window is hidden (eframe stops its update loop
// when the window is hidden on Windows).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

type HWND = *mut c_void;
type HICON = *mut c_void;
type HMENU = *mut c_void;
type HINSTANCE = *mut c_void;
type WNDPROC = extern "system" fn(HWND, u32, usize, isize) -> isize;

const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_APP: u32 = 0x8000;
const WM_TRAY: u32 = WM_APP + 1;
const WM_TRAY_SHOW: u32 = WM_APP + 2;
const WM_TRAY_TIP: u32 = WM_APP + 3;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
const NIF_INFO: u32 = 0x10;
const NIIF_INFO: u32 = 0x1;

const MF_STRING: u32 = 0;
const MF_GRAYED: u32 = 0x1;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RETURNCMD: u32 = 0x100;
const TPM_NONOTIFY: u32 = 0x80;
const MSGFLT_ALLOW: u32 = 1;

const ID_SHOW: usize = 1;
const ID_EXIT: usize = 2;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_MINIMIZE: i32 = 6;
const SW_RESTORE: i32 = 9;

const IDI_APPLICATION: usize = 32512;

/// Retry cadence for `Shell_NotifyIconW(NIM_ADD)`: at Windows logon the logon
/// task may start before the taskbar exists, so the first add can fail.
const TRAY_RETRY_TIMER: usize = 1;
const TRAY_RETRY_MS: u32 = 700;
const TRAY_LOG_MAX_BYTES: u64 = 64 * 1024;

static TRAY_RU: AtomicBool = AtomicBool::new(false);
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// True only while the icon is registered with the shell (NIM_ADD succeeded).
static TRAY_READY: AtomicBool = AtomicBool::new(false);
/// Registered "TaskbarCreated" message; Explorer broadcasts it after a restart.
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static TRAY_ADD_FAILURES: AtomicU32 = AtomicU32::new(0);
static TRAY_TIP: Mutex<String> = Mutex::new(String::new());
static PENDING_UPDATE: AtomicBool = AtomicBool::new(false);
static FORCE_APPLY: AtomicBool = AtomicBool::new(false);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static TRAY_NOTIFICATIONS: AtomicBool = AtomicBool::new(true);
#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<WNDPROC>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    h_wnd: HWND,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: HICON,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: HICON,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: HWND,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
    l_private: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
    fn ExtractIconW(inst: HINSTANCE, file: *const u16, index: i32) -> HICON;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(menu: HMENU, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: HMENU,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rect: *const c_void,
    ) -> i32;
    fn DestroyMenu(menu: HMENU) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn LoadIconW(instance: HINSTANCE, name: *const u16) -> HICON;
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn IsWindowVisible(hwnd: HWND) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn SetTimer(hwnd: HWND, id: usize, elapse: u32, func: *mut c_void) -> usize;
    fn KillTimer(hwnd: HWND, id: usize) -> i32;
    fn ChangeWindowMessageFilterEx(
        hwnd: HWND,
        message: u32,
        action: u32,
        change_filter_struct: *mut c_void,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(dst: &mut [u16], src: &str) {
    let w = wide(src);
    let n = w.len().min(dst.len());
    dst[..n].copy_from_slice(&w[..n]);
    if n > 0 {
        dst[n - 1] = 0;
    }
}

pub fn hide_main_window() {
    let title = wide(crate::core::WINDOW_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if !h.is_null() {
            // Minimize first and hide shortly afterwards. Hiding a normal
            // visible window directly leaves eframe/winit in
            // ControlFlow::Poll: the pending repaint calls RedrawWindow on a
            // hidden window (no WM_PAINT) and the event loop spins at 100% of
            // one CPU core. Winit needs to process the minimize event first,
            // so SW_HIDE is issued from a short-lived timer thread and only if
            // the window is still minimized (not restored by the user).
            ShowWindow(h, SW_MINIMIZE);
            let hwnd = h as isize;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let h = hwnd as HWND;
                if !h.is_null() && IsWindowVisible(h) != 0 && IsIconic(h) != 0 {
                    ShowWindow(h, SW_HIDE);
                }
            });
        }
    }
}

pub fn show_main_window() {
    let title = wide(crate::core::WINDOW_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if !h.is_null() {
            ShowWindow(h, SW_RESTORE);
            ShowWindow(h, SW_SHOW);
            SetForegroundWindow(h);
        }
    }
}

/// Asks the tray thread (inside the running instance) to restore the window.
/// Works from a second process, including an elevated helper. Returns false
/// when no tray window was found or the message could not be posted (for
/// example blocked by UIPI), so the caller can fall back to showing the main
/// window directly.
pub fn request_show() -> bool {
    let h = TRAY_HWND.load(Ordering::SeqCst);
    if h != 0 {
        return unsafe { PostMessageW(h as HWND, WM_TRAY_SHOW, 0, 0) != 0 };
    }
    let class = wide("ZapretDeckRustTray");
    unsafe {
        let h = FindWindowW(class.as_ptr(), std::ptr::null());
        if !h.is_null() {
            return PostMessageW(h, WM_TRAY_SHOW, 0, 0) != 0;
        }
    }
    false
}

/// True when the tray icon is registered with the shell. The background
/// (`--background`) startup hides the main window only after this becomes
/// true, so a failed/early icon creation can never leave the app without any
/// UI (the tray thread keeps retrying in parallel).
pub fn is_ready() -> bool {
    TRAY_READY.load(Ordering::SeqCst)
}

/// Asks the app to exit gracefully. Unlike a direct process exit this lets the
/// UI apply a staged update first (the helper then restarts the new version).
pub fn request_exit() {
    EXIT_REQUESTED.store(true, Ordering::SeqCst);
    let title = wide(crate::core::WINDOW_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if !h.is_null() {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
}

/// Consumes a pending explicit "Exit" request coming from the tray menu.
pub fn take_exit_request() -> bool {
    EXIT_REQUESTED.swap(false, Ordering::SeqCst)
}

/// Tells the tray menu whether a staged update is waiting, so "Exit" applies
/// the update instead of terminating the process and losing it.
pub fn set_pending_update(pending: bool) {
    PENDING_UPDATE.store(pending, Ordering::SeqCst);
}

/// Asks the background update worker to install the staged update now.
pub fn force_apply() {
    FORCE_APPLY.store(true, Ordering::SeqCst);
}

pub fn take_force_apply() -> bool {
    FORCE_APPLY.swap(false, Ordering::SeqCst)
}

/// Removes the tray icon before the process exits from a worker thread.
pub fn shutdown() {
    TRAY_READY.store(false, Ordering::SeqCst);
    let h = TRAY_HWND.load(Ordering::SeqCst);
    if h != 0 {
        remove_icon(h as HWND, tray_uid());
    }
}

/// Updates the tray context-menu language at runtime.
pub fn set_lang(ru: bool) {
    TRAY_RU.store(ru, Ordering::Relaxed);
}

/// Updates the tray tooltip (shown on hover) from the UI thread.
pub fn set_tooltip(text: &str) {
    if let Ok(mut t) = TRAY_TIP.lock() {
        if *t == text {
            return;
        }
        *t = text.to_string();
    }
    let h = TRAY_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            PostMessageW(h as HWND, WM_TRAY_TIP, 0, 0);
        }
    }
}

/// Whether the main eframe window is currently in front of the user: it must
/// exist, be visible (not hidden to tray) and not be minimized.
pub fn main_window_visible() -> bool {
    let title = wide(crate::core::WINDOW_TITLE);
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        !h.is_null() && IsWindowVisible(h) != 0 && IsIconic(h) == 0
    }
}

/// Raises a Windows notification only when the app is hidden in the tray.
/// Background workers use this so completions are visible even though the
/// eframe update loop is paused while the window is hidden.
pub fn balloon_if_hidden(title: &str, text: &str) {
    if !main_window_visible() {
        balloon(title, text);
    }
}

/// Enables or disables Windows tray balloon notifications.
pub fn set_notifications(enabled: bool) {
    TRAY_NOTIFICATIONS.store(enabled, Ordering::SeqCst);
}

/// Shows a Windows notification (tray balloon) that dismisses itself, so the
/// user never has to press "Close"/"OK". Used for stop/list/filter results.
pub fn balloon(title: &str, text: &str) {
    if !TRAY_NOTIFICATIONS.load(Ordering::SeqCst) {
        return;
    }
    let h = TRAY_HWND.load(Ordering::SeqCst);
    if h == 0 {
        return;
    }
    // Keep the balloon payload short and avoid splitting a surrogate pair.
    let body: String = text.chars().take(240).collect();
    let mut data: NotifyIconDataW = unsafe { std::mem::zeroed() };
    data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    data.h_wnd = h as HWND;
    data.u_id = tray_uid();
    data.u_flags = NIF_INFO;
    copy_wide(&mut data.sz_info_title, title);
    copy_wide(&mut data.sz_info, &body);
    data.dw_info_flags = NIIF_INFO;
    data.u_timeout_or_version = 5000;
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut data);
    }
}

fn update_tooltip(hwnd: HWND) {
    let tip = TRAY_TIP
        .lock()
        .map(|t| t.clone())
        .unwrap_or_else(|_| "ZapretDeck".to_string());
    let mut data: NotifyIconDataW = unsafe { std::mem::zeroed() };
    data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    data.h_wnd = hwnd;
    data.u_id = tray_uid();
    data.u_flags = NIF_TIP;
    copy_wide(&mut data.sz_tip, &tip);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut data);
    }
}

fn tray_icon_handle(instance: HINSTANCE) -> HICON {
    // Prefer the icon embedded in this executable, fall back to the stock one.
    if let Ok(exe) = std::env::current_exe() {
        let path = wide(&exe.to_string_lossy());
        let h = unsafe { ExtractIconW(instance, path.as_ptr(), 0) };
        if !h.is_null() && h as isize != 1 {
            return h;
        }
    }
    unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION as *const u16) }
}

fn remove_icon(hwnd: HWND, uid: u32) {
    let mut data: NotifyIconDataW = unsafe { std::mem::zeroed() };
    data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    data.h_wnd = hwnd;
    data.u_id = uid;
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &mut data);
    }
}

fn tray_uid() -> u32 {
    1
}

/// Appends a line to `%APPDATA%\ZapretDeck\logs\tray.log` (only tray
/// add/restore transitions are logged, so the file stays small).
fn log_tray(msg: &str) {
    use std::io::Write;
    let dir = std::env::var("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("tray.log");
    if std::fs::metadata(&path)
        .map(|m| m.len() > TRAY_LOG_MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "[{}] {}", crate::core::now_string(), msg);
    }
}

/// Registers the tray icon with the current shell taskbar.
fn add_icon(hwnd: HWND) -> bool {
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let mut data: NotifyIconDataW = unsafe { std::mem::zeroed() };
    data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
    data.h_wnd = hwnd;
    data.u_id = tray_uid();
    data.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.u_callback_message = WM_TRAY;
    data.h_icon = tray_icon_handle(instance);
    let tip = TRAY_TIP
        .lock()
        .map(|t| t.clone())
        .unwrap_or_default();
    let tip = if tip.is_empty() {
        "ZapretDeck".to_string()
    } else {
        tip
    };
    copy_wide(&mut data.sz_tip, &tip);
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &mut data) != 0 };
    if ok {
        TRAY_READY.store(true, Ordering::SeqCst);
    }
    ok
}

/// One attempt to add the tray icon; on failure (taskbar not ready yet, for
/// example right at logon) keeps the tray window alive and retries on a timer.
fn try_add_icon(hwnd: HWND) {
    if add_icon(hwnd) {
        let fails = TRAY_ADD_FAILURES.swap(0, Ordering::SeqCst);
        if fails > 0 {
            log_tray(&format!(
                "tray icon added after {fails} failed attempt(s)"
            ));
        }
        unsafe {
            KillTimer(hwnd, TRAY_RETRY_TIMER);
        }
    } else {
        let fails = TRAY_ADD_FAILURES.fetch_add(1, Ordering::SeqCst) + 1;
        if fails == 1 {
            log_tray("tray icon not added yet (taskbar not ready?); retrying");
        }
        unsafe {
            SetTimer(hwnd, TRAY_RETRY_TIMER, TRAY_RETRY_MS, std::ptr::null_mut());
        }
    }
}

fn show_menu(hwnd: HWND) {
    let ru = TRAY_RU.load(Ordering::Relaxed);
    unsafe {
        SetForegroundWindow(hwnd);
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let show_text = wide(if ru { "Открыть" } else { "Show" });
        let exit_text = wide(if ru { "Выход" } else { "Exit" });
        // Status lines (strategy / bypass mode) as disabled items on top.
        let tip = TRAY_TIP
            .lock()
            .map(|t| t.clone())
            .unwrap_or_default();
        let mut added = false;
        for line in tip.lines().skip(1).filter(|l| !l.trim().is_empty()) {
            let w = wide(line);
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
            added = true;
        }
        if added {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        }
        AppendMenuW(menu, MF_STRING, ID_SHOW, show_text.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, ID_EXIT, exit_text.as_ptr());

        let mut pt = Point { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);

        if cmd as usize == ID_SHOW {
            show_main_window();
        } else if cmd as usize == ID_EXIT {
            // Always route Exit through the UI: it applies a staged update,
            // warns about unsaved list edits, and removes the tray icon on exit.
            let _ = PENDING_UPDATE.swap(false, Ordering::SeqCst);
            show_main_window();
            request_exit();
        }
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // Explorer (re)started and re-created the taskbar: the old icon is gone,
    // so register it again. Without this the app became unreachable after an
    // Explorer restart (hidden window, no tray icon).
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::SeqCst);
    if taskbar_created != 0 && msg == taskbar_created {
        TRAY_READY.store(false, Ordering::SeqCst);
        remove_icon(hwnd, tray_uid());
        log_tray("taskbar recreated; re-adding tray icon");
        try_add_icon(hwnd);
        return 0;
    }
    match msg {
        WM_TIMER if wparam == TRAY_RETRY_TIMER => {
            if TRAY_READY.load(Ordering::SeqCst) {
                unsafe {
                    KillTimer(hwnd, TRAY_RETRY_TIMER);
                }
            } else {
                try_add_icon(hwnd);
            }
            0
        }
        WM_TRAY => {
            let event = (lparam as usize) & 0xFFFF;
            if event == WM_LBUTTONUP as usize || event == WM_LBUTTONDBLCLK as usize {
                show_main_window();
            } else if event == WM_RBUTTONUP as usize {
                show_menu(hwnd);
            }
            0
        }
        WM_TRAY_SHOW => {
            show_main_window();
            0
        }
        WM_TRAY_TIP => {
            update_tooltip(hwnd);
            0
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            TRAY_READY.store(false, Ordering::SeqCst);
            TASKBAR_CREATED_MSG.store(0, Ordering::SeqCst);
            unsafe {
                KillTimer(hwnd, TRAY_RETRY_TIMER);
            }
            remove_icon(hwnd, tray_uid());
            TRAY_HWND.store(0, Ordering::SeqCst);
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Adds the tray icon and starts its message pump on a dedicated thread.
pub fn start(lang_ru: bool) {
    TRAY_RU.store(lang_ru, Ordering::Relaxed);
    std::thread::spawn(|| {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("ZapretDeckRustTray");
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: std::ptr::null_mut(),
                h_cursor: std::ptr::null_mut(),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let title = wide("ZapretDeck tray");
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                log_tray("tray window not created");
                return;
            }
            TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
            // Let a non-elevated second launch deliver the restore request
            // through the integrity-level (UIPI) filter without asking for UAC.
            ChangeWindowMessageFilterEx(
                hwnd,
                WM_TRAY_SHOW,
                MSGFLT_ALLOW,
                std::ptr::null_mut(),
            );
            // Explorer broadcasts TaskbarCreated after a (re)start of the
            // taskbar; the tray window must survive until then and re-add the
            // icon, so it is never destroyed because of one failed NIM_ADD.
            let taskbar_name = wide("TaskbarCreated");
            let taskbar_msg = RegisterWindowMessageW(taskbar_name.as_ptr());
            TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::SeqCst);

            TRAY_ADD_FAILURES.store(0, Ordering::SeqCst);
            try_add_icon(hwnd);

            let mut msg: Msg = std::mem::zeroed();
            loop {
                let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if r <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            remove_icon(hwnd, tray_uid());
        }
    });
    // Give the tray thread a moment to create the icon before first paint.
    std::thread::sleep(std::time::Duration::from_millis(30));
}
