//! zapret operations: driver load, strategy start/stop, service install/remove, diagnostics and filters.
//!
//! These functions drive the original `service.bat` and helper scripts via the
//! interactive menu responder and return their exit codes / log lines.
use super::*;

// ===================== zapret operations =====================
/// Normalizes a driver `ImagePath` from the registry (it may be quoted, use the
/// `\??\` prefix, forward slashes or `%SystemRoot%`-style variables) for
/// comparison with a real file path.
fn normalize_driver_path(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').trim().to_string();
    if let Some(rest) = s.strip_prefix(r"\??\") {
        s = rest.to_string();
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    // Expand simple %VAR% placeholders (for example %SystemRoot%).
    let mut expanded = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(a) = rest.find('%') {
        expanded.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let var = &after[..b];
                if let Ok(v) = std::env::var(var) {
                    expanded.push_str(&v);
                } else {
                    expanded.push('%');
                    expanded.push_str(var);
                    expanded.push('%');
                }
                rest = &after[b + 1..];
            }
            None => {
                expanded.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    expanded.push_str(rest);
    expanded.replace('/', "\\").trim().to_lowercase()
}

/// True when the registered service `ImagePath` points at the expected driver
/// file. A missing value never matches: the service must be re-created.
pub(crate) fn service_image_matches(image: Option<&str>, expected: &Path) -> bool {
    let Some(image) = image else {
        return false;
    };
    let image = normalize_driver_path(image);
    let expected = normalize_driver_path(&expected.to_string_lossy());
    !image.is_empty() && !expected.is_empty() && image == expected
}

/// Makes sure the kernel driver used by winws (WinDivert or the hidden Monkey
/// build) is loaded from *this* zapret folder.
///
/// A service registered by another copy of zapret (or by an old folder after
/// the app was moved) keeps its old `ImagePath`, so `sc start` fails with
/// "Cannot create a file when that file already exists" and the bypass silently
/// stops working. Such a service is re-created with the correct path. Returns 0
/// only when the driver is actually running.
pub fn ensure_driver(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let monkey = env.bin().join("Monkey64.sys").is_file();
    let (name, sys) = if monkey {
        ("monkey", "Monkey64.sys")
    } else {
        ("WinDivert", "WinDivert64.sys")
    };
    let sys_path = env.bin().join(sys);
    on_line(if monkey {
        "[INFO] Hidden Monkey WinDivert driver detected."
    } else {
        "[INFO] Loading the WinDivert driver..."
    });
    if cancel.load(Ordering::SeqCst) {
        return -1;
    }
    if service_state(name) != "not_installed"
        && !service_image_matches(service_image_path(name).as_deref(), &sys_path)
    {
        on_line(&format!(
            "[WARN] The {name} service points to another driver ({}); re-creating it for {} ...",
            service_image_path(name).unwrap_or_else(|| "<unknown>".into()),
            sys_path.display()
        ));
        let _ = scm_stop_and_delete(name, 5000);
        // The SCM may keep a running driver marked for deletion for a moment;
        // wait until the service object is gone before creating it again.
        for _ in 0..30 {
            if service_state(name) == "not_installed" {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    if service_state(name) == "not_installed" {
        let sys_str = sys_path.to_string_lossy().to_string();
        let code = scm_create_kernel(name, &sys_str);
        if code != 0 {
            on_line(&format!(
                "[ERROR] Could not create the {name} driver service (error {code})."
            ));
            return code as i32;
        }
    }
    if service_state(name) == "running" {
        return 0;
    }
    let code = scm_start(name);
    if code == 0 {
        0
    } else {
        on_line(&format!(
            "[ERROR] Could not start the {name} driver service (error {code})."
        ));
        code as i32
    }
}

pub fn unload_driver(_env: &Env) {
    for name in ["monkey", "WinDivert", "WinDivert14"] {
        let _ = scm_stop_and_delete(name, 5000);
    }
}

pub fn run_strategy(
    env: &Env,
    name: &str,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    kill_winws(env);
    // The batch file reports its own errors as well, but the driver state is
    // logged explicitly so a stale driver service is visible in the Log tab.
    let drv = ensure_driver(env, on_line, cancel);
    if drv != 0 {
        on_line("[WARN] The WinDivert driver is not running; the strategy may fail to start.");
    }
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
pub fn stop_service(_env: &Env) -> i32 {
    scm_stop("zapret", 10_000) as i32
}

/// Silent restart used after a filter change. Keeps the launch type: an active
/// Windows service is stopped/started, a standalone strategy is relaunched with
/// the same .bat file. No dialog is shown (replaces the old WPF restart prompt).
pub fn restart_bypass(env: &Env, on_line: &mut dyn FnMut(&str), cancel: &AtomicBool) -> i32 {
    let st = read_status(env);
    // A service that is installed but not running (or stuck in "start pending")
    // still needs a driver and a start; previously this function returned 0
    // without doing anything, leaving the bypass dead after a filter change.
    if st.service == "running" || st.service == "stopped" || st.service == "start_pending" {
        if st.service == "running" {
            on_line("[INFO] Restarting the zapret service ...");
            let _ = scm_stop("zapret", 10_000);
            if service_state("zapret") != "stopped" {
                on_line("[ERROR] The zapret service did not stop in time; restart aborted.");
                return -1;
            }
        } else {
            on_line("[INFO] The zapret service is installed but not running; starting it ...");
        }
        let drv = ensure_driver(env, on_line, cancel);
        if drv != 0 {
            on_line("[ERROR] The WinDivert driver is not running; cannot start the zapret service.");
            return drv;
        }
        let code = scm_start("zapret");
        if code == 0 {
            return 0;
        }
        on_line(&format!(
            "[ERROR] The zapret service did not start (error {code})."
        ));
        return code as i32;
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

pub(crate) fn service_menu(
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
pub(crate) fn menu_strategy_index(raw: &str, target: &str) -> Option<String> {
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
            let mut r = lock(&raw_log);
            r.push_str(s);
            r.push('\n');
        }
        on_line(s);
        if let Some(f) = log_file.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    };

    let drv = ensure_driver(env, &mut log, cancel);
    if drv != 0 {
        log(&format!(
            "[APP] warning: the WinDivert driver is not running (ensure_driver={drv})"
        ));
    }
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
            let snapshot = lock(&raw_for_strategy);
            menu_strategy_index(&snapshot, &target_for_strategy).unwrap_or_else(|| "0".into())
        }),
    );
    let code = service_menu(env, "1", Some(&mut responder), &mut log, cancel);
    // Give the service a moment to reach RUNNING before the UI reads status.
    for _ in 0..50 {
        let state = service_state("zapret");
        if state == "running" || state == "not_installed" {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Some(f) = log_file.as_mut() {
        let _ = writeln!(
            f,
            "[APP] install finished: exit={code}, service={}",
            service_state("zapret")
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
pub(crate) fn menu_option_for(env: &Env, label: &str) -> Option<String> {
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
            let mut r = lock(&raw_for_line);
            r.push_str(s);
            r.push('\n');
        }
        on_line(s);
    };

    let raw_for_conflicts = raw.clone();
    let mut ask_conf = ask_conflicts;
    let conflicts_noarg: Box<dyn FnMut() -> String + Send> = Box::new(move || {
        let snapshot = lock(&raw_for_conflicts).clone();
        ask_conf(&snapshot)
    });
    let raw_for_cache = raw.clone();
    let mut ask_c = ask_cache;
    let cache_noarg: Box<dyn FnMut() -> String + Send> = Box::new(move || {
        let snapshot = lock(&raw_for_cache).clone();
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
    let _ = write_atomic(&env.utils().join("youtube_ws.enabled"), format!("mode={mode}\r\n").as_bytes());
}

pub(crate) const YT_WS_TEST_OVERRIDE: &[u8] = b"mode=disabled\r\n";

pub(crate) fn youtube_ws_test_backup_path() -> PathBuf {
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
    if write_atomic(&backup, &data).is_err() {
        return false;
    }
    if fs::create_dir_all(env.utils()).is_err()
        || write_atomic(&path, YT_WS_TEST_OVERRIDE).is_err()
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
            let _ = write_atomic(&path, &data[8..]);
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

