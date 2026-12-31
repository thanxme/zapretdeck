#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod core;
mod dpi;
mod dpi_native;
mod dpi_report;
mod help;
mod lists;
mod nativeproxy;
mod tgproxy;
mod tray;
mod update;

use std::io::Write;

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let dir = std::env::var("APPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("ZapretDeck");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("error.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "[{}]\n{}\n", core::now_string(), info);
        }
    }));
}

fn main() {
    install_panic_hook();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let noelevate = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--noelevate"));
    let background = args.iter().any(|a| a.eq_ignore_ascii_case("--background"));
    let restore = args.iter().any(|a| a.eq_ignore_ascii_case("--restore"));

    // Update helper mode: a detached copy of this executable waits for the
    // old instance to exit, swaps/installs the staged folder, restores the
    // bypass and starts the new instance. It must run before any single
    // instance or elevation handling.
    if let Some(pos) = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--apply-update"))
    {
        if let Some(journal) = args.get(pos + 1) {
            std::process::exit(update::run_helper(journal));
        }
        std::process::exit(1);
    }

    // ZapretDeck self-update helper: replace this executable, create a
    // backup and relaunch the new (or rolled-back) version automatically.
    if let Some(pos) = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--apply-manager-update"))
    {
        if let Some(journal) = args.get(pos + 1) {
            std::process::exit(update::run_manager_helper(journal));
        }
        std::process::exit(1);
    }

    // Relaunch-as-admin helper (setup wizard): wait for the current instance
    // to exit, then ask UAC to start ZapretDeck elevated. Must run before any
    // single-instance or elevation handling.
    if let Some(pos) = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--elevate-wait"))
    {
        if let Some(pid) = args.get(pos + 1).and_then(|s| s.parse::<u32>().ok()) {
            if !core::wait_pid_exit(pid) {
                // The previous instance could not be opened: give it a moment
                // to release the single-instance mutex before relaunching.
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            let silent = core::Settings::load().silent_elevation;
            core::launch_elevated_or_task(false, silent);
        }
        return;
    }

    // Restart helper (reset settings): wait for the old process to exit, then
    // start a fresh copy of the app directly (no cmd/ping).
    if let Some(pos) = args.iter().position(|a| a.eq_ignore_ascii_case("--relaunch")) {
        if let Some(pid) = args.get(pos + 1).and_then(|s| s.parse::<u32>().ok()) {
            let extra: Vec<String> = args.iter().skip(pos + 2).cloned().collect();
            if !core::wait_pid_exit(pid) {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(&exe);
                cmd.args(&extra)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let _ = cmd.spawn();
            }
        }
        return;
    }

    // Staging cleanup helper: wait for the updater helper to release the
    // staging folder, remove it and exit (no cmd/ping/rmdir).
    if let Some(pos) = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--cleanup-dir"))
    {
        if let Some(dir) = args.get(pos + 1) {
            core::cleanup_dir_after_exit(std::path::Path::new(dir));
        }
        return;
    }

    // Helper mode: another launch asked us (elevated) to bring the existing
    // window back from the tray. Signal its tray thread and exit; if there is
    // no tray window to receive the message, show the main window directly.
    if restore {
        if !tray::request_show() {
            core::bring_to_front();
        }
        return;
    }

    // If another copy is already running, just ask its tray thread to restore
    // the window and exit. This runs before any elevation, so a second launch
    // never triggers UAC: WM_TRAY_SHOW is explicitly allowed through UIPI by
    // the running instance. If the message cannot be delivered (no tray window
    // yet, or UIPI blocked it), fall back to showing the main window directly
    // so the app can never stay hidden with no way to open it.
    if core::probe_existing_instance() {
        if !tray::request_show() {
            core::bring_to_front();
        }
        return;
    }

    // Load the settings before the elevation decision: with silent elevation
    // enabled the app is started elevated through a Task Scheduler task (no
    // UAC prompt) instead of the runas relaunch.
    let early_settings = core::Settings::load();
    if !noelevate && !core::is_admin() {
        core::launch_elevated_or_task(background, early_settings.silent_elevation);
        return;
    }

    // Single instance, checked again after the runas relaunch.
    let instance = match core::acquire_instance() {
        Some(h) => h,
        None => {
            if !tray::request_show() {
                core::bring_to_front();
            }
            return;
        }
    };
    let _instance = instance;
    // Clean up only stale (older than 24 hours) temporary files at startup in
    // the background; fresh entries may belong to a running helper.
    let _ = std::thread::spawn(core::clear_own_temp_files);

    let env = core::Env::from_exe();
    let mut settings = early_settings;
    if settings.lang != "ru" && settings.lang != "en" {
        settings.lang = core::Settings::default().lang;
    }
    if settings.window_w < 1024.0 {
        settings.window_w = 1024.0;
    }
    if settings.window_h < 680.0 {
        settings.window_h = 680.0;
    }

    tray::start(settings.lang == "ru");

    if let Err(e) = app::run(env, settings, background) {
        let dir = std::env::var("APPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("ZapretDeck");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("error.log"))
        {
            let _ = writeln!(f, "[{}] eframe error: {e}\n", core::now_string());
        }
    }
}
