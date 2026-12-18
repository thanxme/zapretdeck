//! Background jobs, update schedulers and test/update orchestration.
//!
//! Runs outside the egui loop: periodic update checks, auto-selection,
//! manager self-update, strategy test jobs, test restore helpers, fake file
//! discovery and log layout jobs. Keeps the UI thread responsive and lets
//! scheduled work continue while the window is hidden in the tray.
use super::*;
use crate::{core, dpi, tgproxy, tray, update};
use eframe::egui;
use egui::Color32;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ===================== test worker / scheduler =====================

/// Bypass state captured right before a test, so the same strategy can be put
/// back when the test ends. The official test script requires the service to be
/// absent, so even a running service has to be removed for the duration.
#[derive(Clone)]
pub(super) enum PriorBypass {
    Service { name: String, was_running: bool },
    Manual { name: String },
}

pub(super) fn strategy_file_name(name: &str) -> String {
    if name.to_lowercase().ends_with(".bat") {
        name.to_string()
    } else {
        format!("{name}.bat")
    }
}

/// Comparison key for strategy names: the winws window title contains the
/// strategy name without `.bat` (for example `general (ALT14)`), while the
/// strategy list contains file names (`general (ALT14).bat`).
pub(super) fn strategy_match_key(name: &str) -> String {
    let mut key = name.trim().to_ascii_lowercase();
    if let Some(stripped) = key.strip_suffix(".bat") {
        key = stripped.trim().to_string();
    }
    key
}

pub(super) fn match_running_strategy(strategies: &[String], running: Option<&str>) -> Option<String> {
    let key = strategy_match_key(running?);
    if key.is_empty() {
        return None;
    }
    strategies
        .iter()
        .find(|s| strategy_match_key(s) == key)
        .cloned()
}

/// Applies the best strategy using the same launch method that was active
/// before the test: a service stays a service, a standalone strategy stays
/// standalone. If nothing was running, the best strategy is installed as a
/// service (the historical auto-select behaviour).
pub(super) fn apply_best_like(
    env: &core::Env,
    tx: &UiSender,
    prior: Option<&PriorBypass>,
    name: &str,
) -> bool {
    let file = strategy_file_name(name);
    let cancel = AtomicBool::new(false);
    let mut log = |s: &str| {
        let _ = tx.send(Msg::Log(s.to_string()));
    };
    let as_service = !matches!(prior, Some(PriorBypass::Manual { .. }));
    if as_service {
        let _ = tx.send(Msg::Log(format!(
            "[AUTO] Applying the best strategy as a service: {file}"
        )));
        // The test may have left a standalone process behind; remove it so the
        // service can start cleanly.
        core::stop_strategy(env, &mut log);
        core::install_service(env, &file, &mut log, &cancel) == 0
    } else {
        let _ = tx.send(Msg::Log(format!(
            "[AUTO] Applying the best strategy manually: {file}"
        )));
        core::run_strategy(env, &file, &mut log, &cancel) == 0
    }
}

pub(super) fn restore_prior_bypass(env: &core::Env, tx: &UiSender, prior: &PriorBypass) -> bool {
    // The test cancel flag may still be set; restoration must always run.
    let cancel = AtomicBool::new(false);
    let mut log = |s: &str| {
        let _ = tx.send(Msg::Log(s.to_string()));
    };
    match prior {
        PriorBypass::Service { name, was_running } => {
            let file = strategy_file_name(name);
            let _ = tx.send(Msg::Log(format!(
                "[TEST] Restoring the previous service strategy: {file}"
            )));
            let code = core::install_service(env, &file, &mut log, &cancel);
            if code != 0 {
                let _ = tx.send(Msg::Log(
                    "[TEST] Could not restore the previous service strategy.".into(),
                ));
                false
            } else {
                if !was_running {
                    core::stop_service(env);
                    let _ = tx.send(Msg::Log(
                        "[TEST] The previous service is installed again and left stopped.".into(),
                    ));
                }
                true
            }
        }
        PriorBypass::Manual { name } => {
            let file = strategy_file_name(name);
            let _ = tx.send(Msg::Log(format!(
                "[TEST] Restoring the previous strategy: {file}"
            )));
            let code = core::run_strategy(env, &file, &mut log, &cancel);
            if code != 0 {
                let _ = tx.send(Msg::Log(
                    "[TEST] Could not restore the previous strategy.".into(),
                ));
                false
            } else {
                true
            }
        }
    }
}

/// Temporarily disables YouTube WS while strategies are tested, restoring the
/// original mode afterwards (and on drop if the worker exits unexpectedly).
pub(super) struct TestWsGuard {
    env: core::Env,
    active: bool,
}

impl TestWsGuard {
    fn disable(env: &core::Env) -> Self {
        Self {
            env: env.clone(),
            active: core::begin_test_youtube_ws_override(env),
        }
    }

    fn restore(&mut self) {
        if self.active {
            core::end_test_youtube_ws_override(&self.env);
            self.active = false;
        }
    }
}

impl Drop for TestWsGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

pub(super) fn spawn_test_job(
    env: core::Env,
    tx: UiSender,
    cancel: Arc<AtomicBool>,
    shared: Shared,
    mode: TestMode,
    auto: bool,
) -> bool {
    if !core::ZapretProfile::detect(&env).has_tests {
        return false;
    }
    if shared
        .testing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return false;
    }
    *shared.cancel.lock().unwrap() = Some(cancel.clone());
    let _ = tx.send(Msg::TestBegin { mode, auto });

    std::thread::spawn(move || {
        let st = core::read_status(&env);
        let prior = if st.service == "running" {
            st.strategy
                .clone()
                .map(|name| PriorBypass::Service {
                    name,
                    was_running: true,
                })
        } else if st.winws {
            st.strategy.clone().map(|name| PriorBypass::Manual { name })
        } else if st.service != "not_installed" {
            st.strategy
                .clone()
                .map(|name| PriorBypass::Service {
                    name,
                    was_running: false,
                })
        } else {
            None
        };
        if prior.is_none() && (st.service == "running" || st.winws) {
            let _ = tx.send(Msg::Log(
                "[TEST] Could not detect the strategy that was running before the test; it cannot be restored automatically."
                    .into(),
            ));
        }

        if st.service != "not_installed" {
            let _ = tx.send(Msg::Log(
                "[TEST] Stopping the zapret service before the test; it will be restored afterwards..."
                    .into(),
            ));
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            core::remove_services(&env, &mut log, &cancel);
        }
        if st.winws {
            let _ = tx.send(Msg::Log(
                "[TEST] Stopping the running strategy before the test; it will be restored afterwards..."
                    .into(),
            ));
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            core::stop_strategy(&env, &mut log);
        }

        // The test script launches strategy .bat files directly, so make sure
        // the active driver (WinDivert or hidden Monkey) is loaded first.
        {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            core::ensure_driver(&env, &mut log, &cancel);
        }

        // YouTube WS must be off for the test: with it enabled, zapret 2.0
        // results can misreport YouTubeVideoRedirect. Restore it before any
        // bypass is restarted below.
        let mut ws_guard = TestWsGuard::disable(&env);
        if ws_guard.active {
            let _ = tx.send(Msg::Log(
                "[TEST] YouTube WS temporarily disabled for the test; it will be restored afterwards…"
                    .into(),
            ));
        }

        // Snapshot the reports folder so the scores below come from the files
        // produced by this run (not from a stale report).
        let results_dir = env.utils().join("test results");
        let files_before: Vec<String> = core::list_result_files(&results_dir)
            .into_iter()
            .map(|f| f.name)
            .collect();

        // Run the official zapret test script for the requested suites. Each
        // suite is the stock `utils\test zapret.ps1` pass, so the results and
        // the report files in `utils\test results` are identical to running
        // the tests from service.bat. The script prints "[N/M] config.bat" at
        // the start of every config; that is the real progress source.
        let suite = std::cell::Cell::new(0.0_f32);
        let suites_total = if mode == TestMode::All { 2.0_f32 } else { 1.0 };
        let mut log = |s: &str| {
            let _ = tx.send(Msg::Log(s.to_string()));
            if let Some((n, m)) = parse_test_counter(s) {
                let base = suite.get();
                let value = ((base + n as f32 / m as f32) / suites_total).clamp(0.0, 1.0);
                let test_suite = if mode == TestMode::Dpi || base >= 1.0 {
                    TestSuite::Dpi
                } else {
                    TestSuite::Http
                };
                let _ = tx.send(Msg::Progress {
                    value,
                    stage: ProgressStage::Test {
                        suite: test_suite,
                        done: n,
                        total: m,
                    },
                });
            }
        };
        if mode != TestMode::Dpi {
            core::run_test_script(&env, "standard", &mut log, &cancel);
        }
        if mode == TestMode::All && !cancel.load(Ordering::SeqCst) {
            suite.set(1.0);
            let _ = tx.send(Msg::Progress {
                value: 0.5,
                stage: ProgressStage::Test {
                    suite: TestSuite::Dpi,
                    done: 0,
                    total: 0,
                },
            });
        }
        if mode != TestMode::Standard && !cancel.load(Ordering::SeqCst) {
            core::run_test_script(&env, "dpi", &mut log, &cancel);
        }

        // Restore the user's YouTube WS mode before restarting any bypass.
        ws_guard.restore();

        let cancelled = cancel.load(Ordering::SeqCst);
        let mut reports: Vec<core::TestReport> = core::list_result_files(&results_dir)
            .into_iter()
            .map(|f| f.name)
            .filter(|name| !files_before.contains(name))
            .filter_map(|name| core::parse_test_report(&results_dir.join(name)))
            .filter(|r| r.complete)
            .collect();
        reports.sort_by(|a, b| b.epoch.cmp(&a.epoch));
        let std_report = if mode != TestMode::Dpi {
            reports.iter().find(|r| r.kind == "standard")
        } else {
            None
        };
        let dpi_report = if mode != TestMode::Standard {
            reports.iter().find(|r| r.kind == "dpi")
        } else {
            None
        };
        let scores = core::scores_from_reports(std_report, dpi_report);
        let best = scores.first().map(|s| s.name.clone());
        let auto_as_service = !matches!(prior, Some(PriorBypass::Manual { .. }));

        // A manual test restores the pre-test bypass and lets the user decide.
        // The scheduled auto-select instead applies the best strategy using the
        // same launch method as before; only if that fails does it fall back to
        // the pre-test state.
        let restored = if auto && !cancelled {
            match best.as_ref() {
                Some(name) => {
                    if apply_best_like(&env, &tx, prior.as_ref(), name) {
                        false
                    } else {
                        prior
                            .as_ref()
                            .map(|prior| restore_prior_bypass(&env, &tx, prior))
                            .unwrap_or(false)
                    }
                }
                None => prior
                    .as_ref()
                    .map(|prior| restore_prior_bypass(&env, &tx, prior))
                    .unwrap_or(false),
            }
        } else {
            prior
                .as_ref()
                .map(|prior| restore_prior_bypass(&env, &tx, prior))
                .unwrap_or(false)
        };

        let _ = tx.send(Msg::TestDone {
            mode,
            auto,
            auto_as_service,
            cancelled,
            scores,
            restored,
        });
        shared.testing.store(false, Ordering::SeqCst);
        *shared.cancel.lock().unwrap() = None;
    });
    true
}

pub(super) fn reinstall_error_text(code: &str, ru: bool) -> String {
    let key = code.split(':').next().unwrap_or(code).trim();
    match key {
        "github" => {
            if ru {
                "GitHub недоступен. Проверьте подключение к интернету.".to_string()
            } else {
                "GitHub is unreachable. Check your internet connection.".to_string()
            }
        }
        "download" => {
            if ru {
                "Не удалось скачать официальный архив zapret. Попробуйте позже.".to_string()
            } else {
                "Could not download the official zapret archive. Try again later.".to_string()
            }
        }
        "extract" => {
            if ru {
                "Архив zapret повреждён.".to_string()
            } else {
                "The zapret archive is damaged.".to_string()
            }
        }
        "invalid_source" => {
            if ru {
                "В архиве нет файлов zapret.".to_string()
            } else {
                "The archive does not contain the zapret files.".to_string()
            }
        }
        "backup_exists" => {
            if ru {
                "Папка бэкапа уже существует. Повторите через минуту.".to_string()
            } else {
                "The backup folder already exists. Try again in a minute.".to_string()
            }
        }
        _ => {
            if ru {
                "Не удалось подготовить переустановку zapret. Подробности — в журнале."
                    .to_string()
            } else {
                "Could not prepare the zapret reinstall. See the log for details.".to_string()
            }
        }
    }
}

pub(super) fn update_error_text(code: &str, ru: bool) -> String {
    let key = code.split(':').next().unwrap_or(code).trim();
    match key {
        "github" => {
            if ru {
                "GitHub недоступен. Проверьте подключение к интернету.".to_string()
            } else {
                "GitHub is unreachable. Check your internet connection.".to_string()
            }
        }
        "download" => {
            if ru {
                "Не удалось скачать обновление. Попробуйте позже.".to_string()
            } else {
                "Could not download the update. Try again later.".to_string()
            }
        }
        "extract" => {
            if ru {
                "Архив обновления повреждён.".to_string()
            } else {
                "The update archive is damaged.".to_string()
            }
        }
        "invalid_source" => {
            if ru {
                "В архиве нет файлов zapret.".to_string()
            } else {
                "The archive does not contain the zapret files.".to_string()
            }
        }
        "target_exists" => {
            if ru {
                "Папка с новой версией уже существует. Переименуйте или удалите её и повторите."
                    .to_string()
            } else {
                "The folder for the new version already exists. Rename or remove it and try again."
                    .to_string()
            }
        }
        "backup_exists" => {
            if ru {
                "Папка бэкапа уже существует. Повторите через минуту.".to_string()
            } else {
                "The backup folder already exists. Try again in a minute.".to_string()
            }
        }
        "cancelled" => {
            if ru {
                "Обновление отменено.".to_string()
            } else {
                "The update was cancelled.".to_string()
            }
        }
        _ => {
            if ru {
                "Не удалось подготовить обновление. Подробности — в логе и update-log.txt."
                    .to_string()
            } else {
                "Could not prepare the update. See the log and update-log.txt for details."
                    .to_string()
            }
        }
    }
}

/// One update check. In auto mode the same thread stages the release and waits
/// for a safe idle moment to apply it, because the UI loop is paused while the
/// window is hidden in the tray. Holds `update_running` for the whole cycle so
/// no second check starts while an update is staged.
// ===================== Background update and scheduler cycles =====================

pub(super) fn update_cycle(env: core::Env, tx: UiSender, shared: Shared) {
    let local = core::local_version(&env);
    let remote = core::remote_version();
    let github_offline = matches!(&remote, Err(core::NetError::GithubUnavailable));
    let remote_ok = remote.ok();
    let _ = tx.send(Msg::UpdateCheck {
        local: local.clone(),
        remote: remote_ok.clone(),
        interactive: false,
        github_offline,
    });

    let finish = |shared: &Shared| shared.update_running.store(false, Ordering::SeqCst);
    let Some(remote) = remote_ok else {
        finish(&shared);
        return;
    };
    if !core::version_newer(&local, &remote) {
        finish(&shared);
        return;
    }
    let settings = core::Settings::load();
    if settings.update_mode != "auto" {
        finish(&shared);
        return;
    }
    if update::hold_version().as_deref() == Some(remote.as_str()) {
        finish(&shared);
        return;
    }

    // Do not download while the user is running a test or another operation.
    while shared.testing.load(Ordering::SeqCst) || shared.op_busy.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_secs(5));
        if core::Settings::load().update_mode != "auto" {
            finish(&shared);
            return;
        }
    }

    let _ = tx.send(Msg::Log(format!("[AUTO] Preparing update to {remote}")));
    let mut log = |s: &str| {
        let _ = tx.send(Msg::Log(s.to_string()));
    };
    let mut progress = |value: f32, stage: core::UpdatePhase| {
        let _ = tx.send(Msg::UpdateProgress {
            value,
            stage,
            auto: true,
        });
    };
    let cancel = AtomicBool::new(false);
    let plan = match update::prepare_download(
        &env,
        &remote,
        settings.keep_backups,
        settings.create_backup,
        &cancel,
        &mut log,
        &mut progress,
    ) {
        Ok(p) => p,
        Err(error) => {
            let _ = tx.send(Msg::UpdatePrepareFailed { error, auto: true });
            finish(&shared);
            return;
        }
    };

    // A release whose service.bat still reports the installed version would
    // restart the app in a loop; never install that automatically.
    if plan.new_version == plan.old_version {
        update::set_hold(&plan.new_version);
        update::discard(&plan);
        let _ = tx.send(Msg::AutoUpdateCancelled);
        finish(&shared);
        return;
    }

    let _ = tx.send(Msg::AutoUpdateStaged {
        version: plan.new_version.clone(),
    });
    shared.auto_staged.store(true, Ordering::SeqCst);
    tray::set_pending_update(true);

    loop {
        // Cancelled by a manual update/rollback or a mode change.
        if core::Settings::load().update_mode != "auto"
            || shared.auto_cancel.swap(false, Ordering::SeqCst)
        {
            update::discard(&plan);
            shared.auto_staged.store(false, Ordering::SeqCst);
            tray::set_pending_update(false);
            let _ = tx.send(Msg::AutoUpdateCancelled);
            finish(&shared);
            return;
        }

        let forced = tray::take_force_apply();
        let hidden = !tray::main_window_visible();
        let idle = shared
            .last_input
            .lock()
            .map(|t| t.elapsed().as_secs() >= 180)
            .unwrap_or(false);
        let busy = shared.testing.load(Ordering::SeqCst) || shared.op_busy.load(Ordering::SeqCst);
        let unsaved_lists = shared.unsaved_lists.load(Ordering::SeqCst);
        if !busy && !unsaved_lists && (hidden || idle || forced) {
            if shared.apply_claimed.swap(true, Ordering::SeqCst) {
                // The UI is already applying an update.
                finish(&shared);
                return;
            }
            let s = core::Settings::load();
            let job = update::ApplyJob {
                plan: plan.clone(),
                auto: true,
                auto_select: s.auto_select,
                start_with_windows: s.start_with_windows,
                noelevate: !core::is_admin(),
                last_manual: None,
            };
            match update::apply_from_background(&job) {
                Ok(()) => {
                    finish(&shared);
                    std::thread::sleep(Duration::from_millis(300));
                    tray::shutdown();
                    std::process::exit(0);
                }
                Err(error) => {
                    shared.apply_claimed.store(false, Ordering::SeqCst);
                    let _ = tx.send(Msg::Log(format!(
                        "[ERROR] Could not start the update helper: {error}"
                    )));
                    // Usually a temporary lock; retry after a pause.
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Background self-update cycle for ZapretDeck (auto mode). Runs on the
/// update scheduler thread so automatic updates also work while the window is
/// hidden in the tray. Downloads + verifies the GitHub release, waits for a
/// safe idle moment, starts the helper and exits so it can relaunch the app.
pub(super) fn manager_update_cycle(tx: UiSender, shared: Shared) {
    let finish = |shared: &Shared| shared.manager_update_running.store(false, Ordering::SeqCst);
    let cwd = std::env::temp_dir();
    let release = match update::fetch_manager_release(&cwd) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Msg::ManagerChecked {
                result: Err(e),
                manual: false,
            });
            finish(&shared);
            return;
        }
    };
    let _ = tx.send(Msg::ManagerChecked {
        result: Ok(release.clone()),
        manual: false,
    });
    if !update::manager_version_newer(core::APP_VERSION, &release.version) {
        finish(&shared);
        return;
    }
    if core::Settings::load().manager_update_mode != "auto" {
        finish(&shared);
        return;
    }
    if update::manager_hold_version().as_deref() == Some(release.version.as_str()) {
        finish(&shared);
        return;
    }

    // Do not download while another operation is running.
    while shared.testing.load(Ordering::SeqCst)
        || shared.op_busy.load(Ordering::SeqCst)
        || shared.update_running.load(Ordering::SeqCst)
        || shared.lists_running.load(Ordering::SeqCst)
        || shared.tgproxy_busy.load(Ordering::SeqCst)
        || shared.dpi_op_busy.load(Ordering::SeqCst)
        || shared.apply_claimed.load(Ordering::SeqCst)
    {
        std::thread::sleep(Duration::from_secs(3));
        if core::Settings::load().manager_update_mode != "auto" {
            finish(&shared);
            return;
        }
    }

    let dest = update::manager_download_path(&release.version);
    let cancel = AtomicBool::new(false);
    let mut progress = |_frac: Option<f32>| {};
    if let Err(e) = update::download_manager_update(&release, &dest, &cancel, &mut progress) {
        update::append_manager_history(&update::ManagerHistoryEntry {
            ts: core::now_string(),
            from: core::APP_VERSION.to_string(),
            to: release.version.clone(),
            result: "failed".into(),
            error: e,
        });
        finish(&shared);
        return;
    }

    loop {
        let s = core::Settings::load();
        if s.manager_update_mode != "auto" {
            finish(&shared);
            return;
        }
        let busy = shared.testing.load(Ordering::SeqCst)
            || shared.op_busy.load(Ordering::SeqCst)
            || shared.update_running.load(Ordering::SeqCst)
            || shared.lists_running.load(Ordering::SeqCst)
            || shared.tgproxy_busy.load(Ordering::SeqCst)
            || shared.dpi_op_busy.load(Ordering::SeqCst)
            || shared.dpi_update_running.load(Ordering::SeqCst)
            || shared.unsaved_lists.load(Ordering::SeqCst)
            || shared.apply_claimed.load(Ordering::SeqCst);
        let hidden = !tray::main_window_visible();
        let idle = shared
            .last_input
            .lock()
            .map(|t| t.elapsed().as_secs() >= 180)
            .unwrap_or(false);
        if !busy && (hidden || idle) {
            if shared.apply_claimed.swap(true, Ordering::SeqCst) {
                finish(&shared);
                return;
            }
            let s2 = core::Settings::load();
            if s2.manager_update_mode != "auto" {
                shared.apply_claimed.store(false, Ordering::SeqCst);
                finish(&shared);
                return;
            }
            let target = match std::env::current_exe() {
                Ok(p) => p,
                Err(_) => {
                    shared.apply_claimed.store(false, Ordering::SeqCst);
                    finish(&shared);
                    return;
                }
            };
            let job = update::ManagerUpdateJob {
                target,
                new_exe: dest.clone(),
                old_version: core::APP_VERSION.to_string(),
                new_version: release.version.clone(),
                background: hidden,
                noelevate: !core::is_admin(),
                create_backup: s2.manager_create_backup,
                keep_backups: s2.manager_keep_backups,
                restore: false,
            };
            match update::start_manager_helper(&job) {
                Ok(()) => {
                    finish(&shared);
                    tray::shutdown();
                    std::process::exit(0);
                }
                Err(_) => {
                    shared.apply_claimed.store(false, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
pub(super) fn tgproxy_update_cycle(tx: UiSender, shared: Shared) {
    let result = tgproxy::fetch_latest();
    match result {
        Ok(release) => {
            let _ = tx.send(Msg::TgProxyChecked {
                result: Ok(release.clone()),
                manual: false,
            });
            let settings = core::Settings::load();
            if settings.tgproxy_update_mode == "auto" && tgproxy::is_installed() {
                if let Some(installed) = tgproxy::installed_info() {
                    if tgproxy::is_newer(&installed.version, &release.version)
                        && tgproxy::failed_update_version().as_deref()
                            != Some(release.version.as_str())
                    {
                        if shared.tgproxy_busy.swap(true, Ordering::SeqCst) {
                            *shared.next_tgproxy_check.lock().unwrap() =
                                Instant::now() + Duration::from_secs(300);
                        } else {
                            let lang = settings.lang.clone();
                            let install_res = tgproxy::install_release(&release, &lang);
                            shared.tgproxy_busy.store(false, Ordering::SeqCst);
                            let _ = tx.send(Msg::TgProxyInstallDone {
                                result: install_res,
                                auto: true,
                            });
                        }
                    }
                }
            }
        }
        Err(e) => {
            let _ = tx.send(Msg::TgProxyChecked {
                result: Err(e),
                manual: false,
            });
        }
    }
    shared.tgproxy_check_running.store(false, Ordering::SeqCst);
}

pub(super) fn dpi_update_cycle(tx: UiSender, shared: Shared) {
    let result = dpi::fetch_latest();
    match result {
        Ok(release) => {
            let _ = tx.send(Msg::DpiCheckDone {
                result: Ok(release.clone()),
                manual: false,
            });
            let settings = core::Settings::load();
            if settings.dpi_update_mode == "auto" && dpi::is_installed() {
                if let Some(installed) = dpi::installed_info() {
                    if dpi::is_newer(&installed.version, &release.version) {
                        if shared.dpi_op_busy.swap(true, Ordering::SeqCst) {
                            *shared.next_dpi_check.lock().unwrap() =
                                Instant::now() + Duration::from_secs(300);
                        } else {
                            let keep = settings.dpi_keep_backups;
                            let _ = tx.send(Msg::DpiAutoUpdate(true));
                            let install_res = dpi::install_release(&release, keep)
                                .map(|(info, backup)| (info.version, backup));
                            shared.dpi_op_busy.store(false, Ordering::SeqCst);
                            let _ = tx.send(Msg::DpiAutoUpdate(false));
                            let _ = tx.send(Msg::DpiInstallDone {
                                result: install_res,
                                auto: true,
                            });
                        }
                    }
                }
            }
        }
        Err(e) => {
            let _ = tx.send(Msg::DpiCheckDone {
                result: Err(e),
                manual: false,
            });
        }
    }
    shared.dpi_update_running.store(false, Ordering::SeqCst);
}

pub(super) fn start_scheduler(env: core::Env, tx: UiSender, shared: Shared) {
    std::thread::spawn(move || {
        let mut last_strategies = env.strategies();
        let mut last_polled_status: Option<core::Status> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let now = Instant::now();

            // Detect strategy .bat files dropped into/removed from the zapret
            // folder while the app is running and push the new list to the UI.
            if env.valid() {
                let list = env.strategies();
                if list != last_strategies {
                    last_strategies = list.clone();
                    let _ = tx.send(Msg::Strategies(list));
                }
            }

            // Cheap periodic status poll, only while the Overview tab is
            // visible and the window is not hidden/minimized. Uses native
            // WinAPI queries (no sc/tasklist/reg processes) and notifies the
            // UI only when something actually changed.
            if shared.status_poll_active.load(Ordering::Relaxed)
                && tray::main_window_visible()
            {
                let st = core::read_status(&env);
                let changed = last_polled_status
                    .as_ref()
                    .map_or(true, |prev| !status_same(prev, &st));
                if changed {
                    last_polled_status = Some(st.clone());
                    let _ = tx.send(Msg::Status(st));
                }
            }

        if shared.auto_enabled.load(Ordering::Relaxed)
            && shared.tests_supported.load(Ordering::Relaxed)
            && !shared.testing.load(Ordering::Relaxed)
            && !shared.op_busy.load(Ordering::Relaxed)
        {
            let due = { *shared.next_run.lock().unwrap() <= now };
            if due {
                let secs = shared.auto_secs.load(Ordering::Relaxed).max(60);
                *shared.next_run.lock().unwrap() = now + Duration::from_secs(secs);
                let _ = spawn_test_job(
                    env.clone(),
                    tx.clone(),
                    Arc::new(AtomicBool::new(false)),
                    shared.clone(),
                    TestMode::All,
                    true,
                );
            }
        }

        if shared.update_check.load(Ordering::Relaxed) && env.valid() {
            let due = { *shared.next_update.lock().unwrap() <= now };
            if due && !shared.update_running.swap(true, Ordering::SeqCst) {
                let secs = shared.update_secs.load(Ordering::Relaxed).max(3600);
                *shared.next_update.lock().unwrap() = now + Duration::from_secs(secs);
                let env2 = env.clone();
                let tx2 = tx.clone();
                let shared2 = shared.clone();
                // Runs the check and, in auto mode, the whole staged install
                // (download, wait for idle, apply). Keeping it on this thread
                // means auto updates also work while the window is hidden.
                std::thread::spawn(move || {
                    update_cycle(env2, tx2, shared2);
                });
            }
        }

        if shared.manager_update_check.load(Ordering::Relaxed) {
            let due = { *shared.next_manager_update.lock().unwrap() <= now };
            if due && !shared.manager_update_running.swap(true, Ordering::SeqCst) {
                let secs = shared.manager_update_secs.load(Ordering::Relaxed).max(3600);
                *shared.next_manager_update.lock().unwrap() =
                    now + Duration::from_secs(secs);
                let tx2 = tx.clone();
                let shared2 = shared.clone();
                std::thread::spawn(move || {
                    manager_update_cycle(tx2, shared2);
                });
            }
        }
        // tg-ws-proxy update check has its own mode/schedule (separate from
        // zapret). In auto mode the new version is installed with backup,
        // SHA-256 verification and automatic restart if it was running.
        if shared.tgproxy_update_check.load(Ordering::Relaxed) && tgproxy::is_installed() {
            let due = { *shared.next_tgproxy_check.lock().unwrap() <= now };
            if due && !shared.tgproxy_check_running.swap(true, Ordering::SeqCst) {
                let secs = shared.tgproxy_update_secs.load(Ordering::Relaxed).max(3600);
                *shared.next_tgproxy_check.lock().unwrap() =
                    now + Duration::from_secs(secs);
                let tx2 = tx.clone();
                let shared2 = shared.clone();
                std::thread::spawn(move || {
                    tgproxy_update_cycle(tx2, shared2);
                });
            }
        }

        // DPI Detector official module update check has its own mode/schedule.
        // In auto mode new versions are installed with SHA-256 verification
        // and backup while the module is installed.
        if shared.dpi_update_check.load(Ordering::Relaxed)
            && dpi::is_installed()
            && !shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            let due = { *shared.next_dpi_check.lock().unwrap() <= now };
            if due && !shared.dpi_update_running.swap(true, Ordering::SeqCst) {
                let secs = shared.dpi_update_secs.load(Ordering::Relaxed).max(3600);
                *shared.next_dpi_check.lock().unwrap() = now + Duration::from_secs(secs);
                let tx2 = tx.clone();
                let shared2 = shared.clone();
                std::thread::spawn(move || {
                    dpi_update_cycle(tx2, shared2);
                });
            }
        }

        // Background file-integrity check: after actions that change zapret
        // files (timer reset to now) and once every 24 hours while the app is
        // running. It never interrupts the UI; success is silent.
        if shared.integrity_auto.load(Ordering::Relaxed)
            && (env.base.is_dir() || tgproxy::is_installed())
            && !shared.op_busy.load(Ordering::SeqCst)
            && !shared.testing.load(Ordering::SeqCst)
            && !shared.update_running.load(Ordering::SeqCst)
            && !shared.lists_running.load(Ordering::SeqCst)
            && !shared.tgproxy_busy.load(Ordering::SeqCst)
            && !shared.dpi_op_busy.load(Ordering::SeqCst)
            && !shared.apply_claimed.load(Ordering::SeqCst)
        {
            let due = { *shared.next_integrity.lock().unwrap() <= now };
            if due && !shared.integrity_running.swap(true, Ordering::SeqCst) {
                let secs = shared.integrity_secs.load(Ordering::Relaxed).max(3600);
                *shared.next_integrity.lock().unwrap() =
                    now + Duration::from_secs(secs);
                let env2 = env.clone();
                let tx2 = tx.clone();
                let running_flag = shared.integrity_running.clone();
                std::thread::spawn(move || {
                    if env2.valid() {
                        let mut log = |s: &str| {
                            let _ = tx2.send(Msg::Log(s.to_string()));
                        };
                        let cancel = AtomicBool::new(false);
                        let res = core::check_files(&env2, &mut log, &cancel);
                        let _ = tx2.send(Msg::AutoFileCheck(res));
                    }
                    if tgproxy::is_installed() {
                        if let Ok(r) = tgproxy::check_integrity() {
                            let _ = tx2.send(Msg::TgProxyAutoIntegrity(r));
                        }
                    }
                    running_flag.store(false, Ordering::SeqCst);
                });
            }
        }

        // List freshness (IPSet / hosts): checked right after startup and then
        // roughly every hour, independently of the tray/UI state.
        if env.valid()
            && !shared.op_busy.load(Ordering::Relaxed)
            && !shared.testing.load(Ordering::Relaxed)
        {
            let due = { *shared.next_lists.lock().unwrap() <= now };
            if due && !shared.lists_running.swap(true, Ordering::SeqCst) {
                *shared.next_lists.lock().unwrap() = now + Duration::from_secs(3600);
                let env2 = env.clone();
                let tx2 = tx.clone();
                let flag = shared.lists_running.clone();
                std::thread::spawn(move || {
                    let res = core::check_lists(&env2);
                    let _ = tx2.send(Msg::ListsStatus {
                        ipset: res.ipset,
                        hosts: res.hosts,
                        github_offline: res.github_unavailable,
                    });
                    flag.store(false, Ordering::SeqCst);
                });
            }
        }
        }
    });
}

// ===================== helpers =====================
/// A logical fake-packet choice: one or more byte-identical files in `bin`
/// (files are never removed or renamed — `key` is what gets copied when the
/// entry is chosen).
#[derive(Clone)]
// ===================== Active fake packet discovery =====================

pub(super) struct FakeEntry {
    pub(super) key: String,
    pub(super) title: String,
    pub(super) files: Vec<String>,
    pub(super) group: &'static str,
}

pub(super) fn fake_file_token(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let stem = lower.trim_end_matches(".bin");
    for prefix in ["quic_initial_", "tls_clienthello_", "stun"] {
        if let Some(rest) = stem.strip_prefix(prefix) {
            let rest = rest.trim_start_matches(['_', '-', '.']);
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    stem.to_string()
}

/// Human-readable fallback for files not covered by the known-name map.
pub(super) fn humanize_fake_stem(stem: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for tok in stem.split(|c: char| matches!(c, '_' | '.' | '-' | ' ')) {
        if tok.is_empty() || tok.eq_ignore_ascii_case("www") {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "ru" | "com" | "net" | "org" | "to" | "io" | "pro" | "tv" | "info" | "me"
        ) {
            continue;
        }
        let mut chars = lower.chars();
        let word = match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => continue,
        };
        words.push(word);
    }
    if words.is_empty() {
        stem.to_string()
    } else {
        words.join(" ")
    }
}

pub(super) fn join_fake_titles(titles: &[String]) -> String {
    let Some(first) = titles.first() else {
        return String::new();
    };
    let mut out = first.clone();
    for t in &titles[1..] {
        let short = t.split_once(" · ").map(|(_, rest)| rest).unwrap_or(t.as_str());
        out.push_str(" / ");
        out.push_str(short);
    }
    out
}

/// Builds the fake list for the UI: byte-identical files are merged into one
/// entry, known names stay friendly, new files get a readable automatic name,
/// and any remaining duplicate titles are made unique with a file suffix.
pub(super) fn fake_entries(env: &core::Env) -> Vec<FakeEntry> {
    let mut entries: Vec<FakeEntry> = Vec::new();
    let mut hash_to_idx: HashMap<String, usize> = HashMap::new();
    for f in core::list_fake_files(env) {
        let Ok(bytes) = std::fs::read(env.bin().join(&f)) else {
            continue;
        };
        let hash = sha256_hex(&bytes);
        if let Some(&idx) = hash_to_idx.get(&hash) {
            entries[idx].files.push(f);
        } else {
            let idx = entries.len();
            hash_to_idx.insert(hash, idx);
            entries.push(FakeEntry {
                key: f.clone(),
                title: fake_display_name(&f),
                files: vec![f.clone()],
                group: fake_group_name(&f),
            });
        }
    }
    let bases: Vec<(String, Vec<String>)> = entries
        .iter()
        .map(|e| {
            let mut titles: Vec<String> = Vec::new();
            for f in &e.files {
                let t = fake_display_name(f);
                if !titles.iter().any(|x| x == &t) {
                    titles.push(t);
                }
            }
            (
                join_fake_titles(&titles),
                e.files.iter().map(|f| fake_file_token(f)).collect(),
            )
        })
        .collect();
    let mut base_counts: HashMap<String, usize> = HashMap::new();
    for (base, _) in &bases {
        *base_counts.entry(base.clone()).or_insert(0) += 1;
    }
    let mut used: Vec<String> = Vec::new();
    for (i, entry) in entries.iter_mut().enumerate() {
        let (base, tokens) = &bases[i];
        let mut title = if base_counts.get(base).copied().unwrap_or(0) > 1 {
            format!("{base} ({})", tokens.join(", "))
        } else {
            base.clone()
        };
        let original = title.clone();
        let mut n = 2;
        while used.iter().any(|u| u == &title) {
            title = format!("{original} ({n})");
            n += 1;
        }
        used.push(title.clone());
        entry.title = title;
    }
    entries
}

pub(super) fn fake_title_for_source(env: &core::Env, name: &str) -> String {
    fake_entries(env)
        .into_iter()
        .find(|e| e.key == name || e.files.iter().any(|f| f == name))
        .map(|e| e.title)
        .unwrap_or_else(|| fake_display_name(name))
}

/// Friendly name of a fake-packet blob, grouped by protocol.
pub(super) fn fake_display_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let map: &[(&str, &str)] = &[
        ("quic_initial_4pda.to.bin", "QUIC · 4PDA"),
        ("quic_initial_4pda_to.bin", "QUIC · 4PDA"),
        ("quic_initial_5ka_ru.bin", "QUIC · 5ka.ru"),
        ("quic_initial_dbankcloud_ru.bin", "QUIC · Dbank Cloud"),
        ("quic_initial_lemana_pro.bin", "QUIC · Lemana Pro"),
        ("quic_initial_rutube_ru.bin", "QUIC · Rutube"),
        ("quic_initial_steam_chat_com.bin", "QUIC · Steam Chat"),
        ("quic_initial_steamcommunity_com.bin", "QUIC · Steam Community"),
        ("quic_initial_steamstatic_com.bin", "QUIC · Steam Static"),
        ("quic_initial_tencent_com.bin", "QUIC · Tencent"),
        ("quic_initial_www_google_com.bin", "QUIC · Google"),
        ("quic_initial_www_google_com_2.bin", "QUIC · Google (2)"),
        ("quic_initial_www_google_com_3.bin", "QUIC · Google (3)"),
        ("stun.bin", "STUN · 1"),
        ("stun2.bin", "STUN · 2"),
        ("tls_clienthello_4pda_to.bin", "TLS · 4PDA"),
        ("tls_clienthello_5ka_ru.bin", "TLS · 5ka.ru"),
        ("tls_clienthello_awswaf_com.bin", "TLS · AWS WAF"),
        ("tls_clienthello_max_ru.bin", "TLS · Max"),
        ("tls_clienthello_sochi_park.bin", "TLS · Sochi Park"),
        ("tls_clienthello_steam_chat_com.bin", "TLS · Steam Chat"),
        ("tls_clienthello_steamstatic_com.bin", "TLS · Steam Static"),
        ("tls_clienthello_teamspeak_com.bin", "TLS · TeamSpeak"),
        ("tls_clienthello_www_google_com.bin", "TLS · Google"),
        ("tls_clienthello_www_google_com_2.bin", "TLS · Google (2)"),
        ("tls_clienthello_www_google_com_3.bin", "TLS · Google (3)"),
        ("tls_clienthello_www_sferum_ru.bin", "TLS · Sferum"),
    ];
    if let Some((_, label)) = map.iter().find(|(file, _)| *file == lower) {
        return (*label).to_string();
    }
    if let Some(rest) = lower.strip_prefix("quic_initial_") {
        return format!(
            "QUIC · {}",
            humanize_fake_stem(rest.trim_end_matches(".bin"))
        );
    }
    if let Some(rest) = lower.strip_prefix("tls_clienthello_") {
        return format!(
            "TLS · {}",
            humanize_fake_stem(rest.trim_end_matches(".bin"))
        );
    }
    if let Some(rest) = lower.strip_prefix("stun") {
        let rest = rest.trim_start_matches(['_', '-']).trim_end_matches(".bin");
        if rest.is_empty() {
            return "STUN · 1".to_string();
        }
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return format!("STUN · {rest}");
        }
        return format!("STUN · {}", humanize_fake_stem(rest));
    }
    humanize_fake_stem(lower.trim_end_matches(".bin"))
}

pub(super) fn fake_group_name(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("quic_") {
        "QUIC"
    } else if lower.starts_with("stun") {
        "STUN"
    } else if lower.starts_with("tls_") {
        "TLS"
    } else {
        "Other"
    }
}

pub(super) fn format_file_size(bytes: u64, ru: bool) -> String {
    if bytes < 1024 {
        if ru {
            format!("{bytes} B")
        } else {
            format!("{bytes} B")
        }
    } else if bytes < 1024 * 1024 {
        if ru {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        }
    } else if ru {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// UTC timestamp `YYYY-MM-DD HH:MM:SS` from a file modification time.
pub(super) fn format_system_time(time: std::time::SystemTime) -> String {
    let secs = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// Human description of the blob type for the file "passport".
pub(super) fn fake_kind_description(name: &str, ru: bool) -> String {
    match fake_group_name(name) {
        "QUIC" => {
            if ru {
                "QUIC Initial — имитация первого QUIC-пакета".to_string()
            } else {
                "QUIC Initial — first QUIC packet imitation".to_string()
            }
        }
        "TLS" => {
            if ru {
                "TLS ClientHello — имитация приветствия TLS".to_string()
            } else {
                "TLS ClientHello — TLS handshake imitation".to_string()
            }
        }
        "STUN" => {
            if ru {
                "STUN — имитация STUN-пакета".to_string()
            } else {
                "STUN — STUN packet imitation".to_string()
            }
        }
        _ => {
            if ru {
                "пользовательский blob".to_string()
            } else {
                "custom blob".to_string()
            }
        }
    }
}

/// Compact pure-Rust SHA-256 (no external crates) used for the short file
/// fingerprint in the fake-packet passport.
// ===================== Log layout jobs and small utilities =====================

pub(super) fn log_job_append(
    job: &mut egui::text::LayoutJob,
    text: &str,
    font: FontId,
    color: Color32,
) {
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
}

pub(super) fn build_log_job(
    entry: &LogEntry,
    show_raw: bool,
    ru: bool,
    p: &Palette,
    max_width: f32,
) -> Option<egui::text::LayoutJob> {
    let ts_color = p.text_secondary.gamma_multiply(0.8);
    let err_color = c(0xFF, 0x6B, 0x6B);
    let warn_color = c(0xFF, 0xB7, 0x4D);
    let ok_color = c(0x7F, 0xD4, 0x8A);
    let accent = c(0x93, 0xA0, 0xFF);
    let raw_color = c(0xA8, 0xB0, 0xBE);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width.max(120.0);

    if entry.kind == LogKind::App {
        log_job_append(
            &mut job,
            &format!("{}  ", entry.ts),
            font_mono(TEXT_MONO_SMALL),
            ts_color,
        );
        let tag_color = if entry.tag == "ERROR" {
            err_color
        } else if entry.tag.starts_with("WARN") {
            warn_color
        } else if matches!(entry.tag.as_str(), "TEST" | "AUTO" | "DONE") {
            ok_color
        } else {
            accent
        };
        log_job_append(
            &mut job,
            &format!("[{}] ", entry.tag),
            font_mono(TEXT_MONO_SMALL),
            tag_color,
        );
        let text_color = if entry.tag == "ERROR" {
            err_color
        } else if entry.tag.starts_with("WARN") {
            warn_color
        } else {
            p.console_text
        };
        log_job_append(&mut job, &entry.text, font_mono(TEXT_MONO), text_color);
        return Some(job);
    }

    if show_raw {
        log_job_append(
            &mut job,
            &format!("{}  ", entry.ts),
            font_mono(TEXT_MONO_SMALL),
            ts_color,
        );
        log_job_append(
            &mut job,
            &format!("[{}]  │ ", entry.tag),
            font_mono(TEXT_MONO_SMALL),
            p.text_secondary.gamma_multiply(0.8),
        );
        let color = if log_line_is_error(&entry.text) {
            err_color
        } else if log_line_is_warning(&entry.text) {
            warn_color
        } else {
            raw_color
        };
        log_job_append(&mut job, &entry.text, font_mono(TEXT_MONO), color);
        return Some(job);
    }

    if entry.kind == LogKind::Test {
        let (tag_color, title, text_color) = if let Some((n, m, rest)) =
            test_progress_line(&entry.text)
        {
            (
                ok_color,
                if ru {
                    format!("▸ Конфиг {n}/{m}: {rest}")
                } else {
                    format!("▸ Config {n}/{m}: {rest}")
                },
                accent,
            )
        } else if let Some(rest) = entry.text.strip_prefix("Best strategy:") {
            (
                ok_color,
                if ru {
                    format!("▸ Лучшая стратегия:{}", rest)
                } else {
                    format!("▸ Best strategy:{}", rest)
                },
                ok_color,
            )
        } else if log_line_is_error(&entry.text) {
            (err_color, format!("▸ {}", entry.text), err_color)
        } else if log_line_is_warning(&entry.text) {
            (warn_color, format!("▸ {}", entry.text), warn_color)
        } else if entry.text.contains(" : HTTP OK:") || entry.text.contains(" : OK:") {
            (ok_color, format!("▸ {}", entry.text), p.console_text)
        } else {
            return None;
        };
        log_job_append(
            &mut job,
            &format!("{}  ", entry.ts),
            font_mono(TEXT_MONO_SMALL),
            ts_color,
        );
        log_job_append(
            &mut job,
            "[TEST]  ",
            font_mono(TEXT_MONO_SMALL),
            tag_color,
        );
        log_job_append(&mut job, &title, font_mono(TEXT_MONO), text_color);
        return Some(job);
    }

    // Unknown external output is only shown in "All output", except errors
    // and warnings which are important enough to surface in Events too.
    if log_line_is_error(&entry.text) || log_line_is_warning(&entry.text) {
        log_job_append(
            &mut job,
            &format!("{}  ", entry.ts),
            font_mono(TEXT_MONO_SMALL),
            ts_color,
        );
        log_job_append(
            &mut job,
            &format!("[{}] ", entry.tag),
            font_mono(TEXT_MONO_SMALL),
            p.text_secondary.gamma_multiply(0.8),
        );
        let color = if log_line_is_error(&entry.text) {
            err_color
        } else {
            warn_color
        };
        log_job_append(&mut job, &entry.text, font_mono(TEXT_MONO), color);
        return Some(job);
    }
    None
}

pub(super) fn sha256_hex(data: &[u8]) -> String {
    core::sha256_hex(data)
}

/// Launches a fresh copy of the application a bit after this process exits.
/// Used by "Reset settings"; the original arguments needed for isolated runs
/// (`--noelevate`) are preserved.
pub(super) fn schedule_app_restart() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_s = exe.to_string_lossy().to_string();
    let noelevate = std::env::args().any(|a| a.eq_ignore_ascii_case("--noelevate"));
    let mut inner = format!("ping -n 3 127.0.0.1 >nul & start \"\" \"{exe_s}\"");
    if noelevate {
        inner.push_str(" --noelevate");
    }
    let mut cmd = std::process::Command::new("cmd.exe");
    cmd.raw_arg(format!("/d /s /c \"{inner}\""))
        .current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000 | 0x0000_0008 | 0x0000_0200);
    let _ = cmd.spawn();
}

pub(super) fn clear_temp_files() -> usize {
    let dir = std::env::temp_dir();
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("zapret-") || name.starts_with("zapret_") {
                let p = e.path();
                let ok = if p.is_dir() {
                    std::fs::remove_dir_all(&p).is_ok()
                } else {
                    std::fs::remove_file(&p).is_ok()
                };
                if ok {
                    n += 1;
                }
            }
        }
    }
    n
}

