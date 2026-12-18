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

/// A new build launched under the legacy name (for example installed by an
/// old 0.9.0 self-update helper) copies itself to ZapretDeck.exe and restarts
/// under the new name. Returns true after the new process was spawned.
fn relaunch_as_new_name() -> bool {
    let cur = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let legacy_name = cur
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !legacy_name.eq_ignore_ascii_case(core::LEGACY_APP_EXE_NAME) {
        return false;
    }
    let legacy_updates = core::legacy_appdata_dir().join("updates");
    let waiting_old_helper = legacy_updates.join("manager-journal.txt").is_file();
    let legacy_marker = legacy_updates.join("manager-start-ok.txt");
    let Some(dir) = cur.parent() else {
        return false;
    };
    let target = dir.join(core::APP_EXE_NAME);
    let same = match (std::fs::read(&cur), std::fs::read(&target)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        let copied = std::fs::copy(&cur, &target).is_ok();
        if !copied {
            let tmp = dir.join("ZapretDeck.exe.new");
            let _ = std::fs::remove_file(&tmp);
            let ok = std::fs::copy(&cur, &tmp).is_ok()
                && {
                    let _ = std::fs::remove_file(&target);
                    std::fs::rename(&tmp, &target).is_ok()
                };
            if !ok {
                let _ = std::fs::remove_file(&tmp);
                return false;
            }
        }
    }
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if std::process::Command::new(&target)
        .args(&args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_err()
    {
        return false;
    }
    if waiting_old_helper {
        // Keep this legacy-named process alive until the new instance writes
        // its startup marker into the old folder; otherwise the 0.9.0 helper
        // would treat the early exit as a failed launch and roll back.
        for _ in 0..80 {
            if legacy_marker.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
    true
}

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

    // Legacy executable name: restart as ZapretDeck.exe (keeps the legacy
    // file as a compatibility launcher for old shortcuts/updaters).
    if relaunch_as_new_name() {
        return;
    }

    // One-time data migration: copy %APPDATA%\ZapretManager into the new
    // %APPDATA%\ZapretDeck while leaving the old folder as a backup.
    core::migrate_legacy_appdata();

    // Helper mode: another launch asked us (elevated) to bring the existing
    // window back from the tray. Signal its tray thread and exit.
    if restore {
        tray::request_show();
        core::bring_to_front();
        return;
    }

    // If another copy is already running, just ask its tray thread to restore
    // the window and exit. This runs before any elevation, so a second launch
    // never triggers UAC: WM_TRAY_SHOW is explicitly allowed through UIPI by
    // the running instance.
    if core::probe_existing_instance() {
        tray::request_show();
        return;
    }

    if !noelevate && !core::is_admin() {
        core::elevate(background);
        return;
    }

    // Single instance, checked again after the runas relaunch.
    let instance = match core::acquire_instance() {
        Some(h) => h,
        None => {
            tray::request_show();
            core::bring_to_front();
            return;
        }
    };
    let _instance = instance;

    // Rename the old desktop shortcut (ZapretManager.lnk) to ZapretDeck.lnk
    // when it exists; uses the current executable path.
    core::migrate_legacy_shortcut();

    let env = core::Env::from_exe();
    let mut settings = core::Settings::load();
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
