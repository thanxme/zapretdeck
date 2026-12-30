//! System status queries: service, WinDivert driver, winws process, lists and filters.
//!
//! Uses native Win32 service/process/registry queries where possible to keep
//! periodic polling cheap and free of console helper processes.
use super::*;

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
pub(crate) struct ServiceStatusProcess {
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
pub(crate) struct ProcessEntry32W {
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

pub(crate) fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub(crate) struct TitleSearch {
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

pub(crate) fn strategy_from_window(pid: u32) -> Option<String> {
    let mut search = TitleSearch { pid, title: None };
    unsafe {
        EnumWindows(
            Some(enum_title_proc),
            &mut search as *mut TitleSearch as isize,
        );
    }
    search.title
}

pub(crate) fn service_state(name: &str, _cwd: &Path) -> String {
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
pub(crate) fn winws_state(_cwd: &Path) -> (Option<String>, Option<String>) {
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

pub(crate) fn kill_winws(env: &Env) {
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

pub(crate) fn driver_service_rank(state: &str) -> u8 {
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
pub(crate) fn read_youtube_ws(env: &Env) -> String {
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

pub(crate) fn read_ipset(env: &Env, profile: &ZapretProfile) -> String {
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

pub(crate) fn read_game_filter_state(base: &Path, kind: GameFilterKind) -> GameFilterState {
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

pub(crate) fn write_game_filter_state(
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
                write_atomic(&path, b"ENABLED\r\n").is_ok()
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
                write_atomic(&path, format!("{m}\r\n").as_bytes()).is_ok()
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
            write_atomic(&dir.join("game_filter.enabled"), text.as_bytes()).is_ok()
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

