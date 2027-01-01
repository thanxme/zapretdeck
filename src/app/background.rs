//! Background jobs, update schedulers and test/update orchestration.
//!
//! Runs outside the egui loop: periodic update checks, auto-selection,
//! manager self-update, strategy test jobs, test restore helpers, fake file
//! discovery and log layout jobs. Keeps the UI thread responsive and lets
//! scheduled work continue while the window is hidden in the tray.
use super::*;
use crate::{core, tray, update};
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

/// Applies the strategy pinned for the current network using the launch
/// method that is already active: a Windows service is reinstalled/restarted
/// with the new strategy, a standalone bypass is relaunched with the .bat.
fn apply_network_strategy(env: &core::Env, tx: &UiSender, as_service: bool, name: &str) -> bool {
    let file = strategy_file_name(name);
    let cancel = AtomicBool::new(false);
    let mut log = |s: &str| {
        let _ = tx.send(Msg::Log(s.to_string()));
    };
    let _ = tx.send(Msg::Log(format!(
        "[NET] Switching the bypass to the strategy pinned for this network: {file}"
    )));
    if as_service {
        core::install_service(env, &file, &mut log, &cancel) == 0
    } else {
        core::run_strategy(env, &file, &mut log, &cancel) == 0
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
    *core::lock(&shared.cancel) = Some(cancel.clone());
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
        *core::lock(&shared.cancel) = None;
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
    let cwd = core::temp_root();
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

/// Monitoring trigger for auto-selection: the watchdog must be watching the
/// connection normally (bypass running, not paused/restarting/disabled), the
/// monitoring history must be on and contain enough fresh data, and the last
/// 24 hours must be degraded (availability < 99% or 3+ failed checks). The
/// cooldown (12 h since the last automatic full test) is checked last.
fn auto_trigger_due(shared: &Shared, now_wall: u64) -> bool {
    if !shared.watchdog_monitor.load(Ordering::Relaxed) {
        return false;
    }
    let last = shared.auto_last_ts.load(Ordering::Relaxed);
    if last > 0 && now_wall.saturating_sub(last) < core::AUTO_TRIGGER_COOLDOWN_SECS {
        return false;
    }
    // Monitoring = the watchdog is enabled, the bypass is running and no
    // incident/pause is in progress, i.e. the history is being updated.
    if core::lock(&shared.watchdog_snapshot).phase != core::WatchdogPhase::Monitoring {
        return false;
    }
    let hist = core::lock(&shared.watchdog_history);
    core::auto_trigger_status(&hist, now_wall, last).due
}

pub(super) fn start_scheduler(env: core::Env, tx: UiSender, shared: Shared) {
    // Connection watchdog (2.2) has its own light thread so probes/repairs
    // keep working independently of this scheduler and of the UI loop.
    super::watchdog_worker::start(env.clone(), tx.clone(), shared.clone());
    std::thread::spawn(move || {
        let mut last_strategies = env.strategies();
        let mut last_polled_status: Option<core::Status> = None;
        // Per-network strategy memory (2.3): poll the current network every
        // 5 s, push state changes to the UI and switch a running bypass when
        // the network changes to one with a pinned strategy.
        let mut last_net_poll: Option<Instant> = None;
        let mut last_net_id: Option<String> = None;
        let mut last_net_sig = String::new();
        let mut pending_net_switch: Option<String> = None;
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

            // Network poll + automatic switch to the pinned strategy.
            if last_net_poll.map_or(true, |t| t.elapsed() >= Duration::from_secs(5)) {
                last_net_poll = Some(now);
                let current = core::current_network();
                let store = core::load_net_strategies();
                let entries = store.entries_sorted();
                let mut sig = format!("{}|{}", store.enabled, entries.len());
                if let Some(c) = current.as_ref() {
                    sig.push_str(&format!("|cur:{}:{}:{}:{}", c.id, c.name, c.kind, c.detail));
                }
                for (id, e) in &entries {
                    sig.push_str(&format!(
                        "|{id}:{}:{}:{}:{}",
                        e.name, e.kind, e.strategy, e.updated_at
                    ));
                }
                if sig != last_net_sig {
                    last_net_sig = sig;
                    let _ = tx.send(Msg::NetStatus {
                        current: current.clone(),
                        enabled: store.enabled,
                        entries,
                    });
                }
                let current_id = current.as_ref().map(|c| c.id.clone());
                let changed = current_id != last_net_id;
                if changed {
                    last_net_id = current_id.clone();
                    pending_net_switch = None;
                }
                if env.valid() && (changed || pending_net_switch.is_some()) {
                    let st = core::read_status(&env);
                    let active = st.service == "running" || st.winws;
                    let running = if active { st.strategy.clone() } else { None };
                    let busy = shared.testing.load(Ordering::Relaxed)
                        || shared.op_busy.load(Ordering::Relaxed)
                        || shared.update_running.load(Ordering::Relaxed)
                        || shared.lists_running.load(Ordering::Relaxed)
                        || shared.tgproxy_busy.load(Ordering::Relaxed)
                        || shared.dpi_op_busy.load(Ordering::Relaxed)
                        || shared.unsaved_lists.load(Ordering::Relaxed)
                        || shared.apply_claimed.load(Ordering::Relaxed)
                        || shared.modal_open.load(Ordering::Relaxed);
                    let entry = current.as_ref().and_then(|c| store.entry(&c.id));
                    // A pending retry is evaluated like a fresh change for the
                    // same network (until it switches or the network changes).
                    match core::plan_network_switch(
                        store.enabled,
                        true,
                        entry,
                        &last_strategies,
                        running.as_deref(),
                        busy,
                    ) {
                        core::SwitchPlan::Switch(strategy) => {
                            pending_net_switch = None;
                            if shared
                                .op_busy
                                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                                .is_ok()
                            {
                                let net_name = current
                                    .as_ref()
                                    .map(|c| c.name.clone())
                                    .unwrap_or_default();
                                // Keep the launch method: a manual standalone bypass
                                // is relaunched, a service (running or installed)
                                // is reinstalled/restarted with the new strategy.
                                let as_service = !st.winws || st.service == "running";
                                let env2 = env.clone();
                                let tx2 = tx.clone();
                                let shared2 = shared.clone();
                                let strategy2 = strategy.clone();
                                std::thread::spawn(move || {
                                    let ok = apply_network_strategy(
                                        &env2, &tx2, as_service, &strategy2,
                                    );
                                    shared2.op_busy.store(false, Ordering::SeqCst);
                                    let _ = tx2.send(Msg::NetSwitchDone {
                                        network: net_name,
                                        strategy: strategy2,
                                        ok,
                                        as_service,
                                    });
                                });
                            }
                        }
                        core::SwitchPlan::Defer => {
                            if let Some(e) = entry {
                                pending_net_switch = Some(e.strategy.clone());
                            }
                        }
                        core::SwitchPlan::Missing(strategy) => {
                            pending_net_switch = None;
                            if changed {
                                let net_name = current
                                    .as_ref()
                                    .map(|c| c.name.clone())
                                    .unwrap_or_default();
                                let _ = tx.send(Msg::NetSwitchMissing {
                                    network: net_name,
                                    strategy,
                                });
                            }
                        }
                        core::SwitchPlan::None => {
                            pending_net_switch = None;
                        }
                    }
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
            // Two ways to start the automatic full test: by schedule (every
            // auto_select_hours) or by the watchdog monitoring trigger.
            let trigger_mode = shared.auto_trigger.load(Ordering::Relaxed);
            let due = if trigger_mode {
                auto_trigger_due(&shared, core::unix_now())
            } else {
                *core::lock(&shared.next_run) <= now
            };
            if due {
                let secs = shared.auto_secs.load(Ordering::Relaxed).max(60);
                *core::lock(&shared.next_run) = now + Duration::from_secs(secs);
                let spawned = spawn_test_job(
                    env.clone(),
                    tx.clone(),
                    Arc::new(AtomicBool::new(false)),
                    shared.clone(),
                    TestMode::All,
                    true,
                );
                if spawned && trigger_mode {
                    // Start the 12-hour cooldown right away; the exact start
                    // time is also persisted to settings on Msg::TestBegin.
                    shared
                        .auto_last_ts
                        .store(core::unix_now(), Ordering::SeqCst);
                }
            }
        }

        if shared.update_check.load(Ordering::Relaxed) && env.valid() {
            let due = { *core::lock(&shared.next_update) <= now };
            if due && !shared.update_running.swap(true, Ordering::SeqCst) {
                let secs = shared.update_secs.load(Ordering::Relaxed).max(3600);
                *core::lock(&shared.next_update) = now + Duration::from_secs(secs);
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
            let due = { *core::lock(&shared.next_manager_update) <= now };
            if due && !shared.manager_update_running.swap(true, Ordering::SeqCst) {
                let secs = shared.manager_update_secs.load(Ordering::Relaxed).max(3600);
                *core::lock(&shared.next_manager_update) =
                    now + Duration::from_secs(secs);
                let tx2 = tx.clone();
                let shared2 = shared.clone();
                std::thread::spawn(move || {
                    manager_update_cycle(tx2, shared2);
                });
            }
        }
        // Background file-integrity check: after actions that change zapret
        // files (timer reset to now) and once every 24 hours while the app is
        // running. It never interrupts the UI; success is silent. Official
        // modules (tg-ws-proxy / DPI detector) are checked internally during
        // their install and are not part of the background check.
        if shared.integrity_auto.load(Ordering::Relaxed)
            && env.base.is_dir()
            && !shared.op_busy.load(Ordering::SeqCst)
            && !shared.testing.load(Ordering::SeqCst)
            && !shared.update_running.load(Ordering::SeqCst)
            && !shared.lists_running.load(Ordering::SeqCst)
            && !shared.tgproxy_busy.load(Ordering::SeqCst)
            && !shared.dpi_op_busy.load(Ordering::SeqCst)
            && !shared.apply_claimed.load(Ordering::SeqCst)
        {
            let due = { *core::lock(&shared.next_integrity) <= now };
            if due && !shared.integrity_running.swap(true, Ordering::SeqCst) {
                let secs = shared.integrity_secs.load(Ordering::Relaxed).max(3600);
                *core::lock(&shared.next_integrity) =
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
            let due = { *core::lock(&shared.next_lists) <= now };
            if due && !shared.lists_running.swap(true, Ordering::SeqCst) {
                *core::lock(&shared.next_lists) = now + Duration::from_secs(3600);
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
    let noelevate = std::env::args().any(|a| a.eq_ignore_ascii_case("--noelevate"));
    // The same executable in `--relaunch <pid>` helper mode waits for this
    // process to exit and starts a fresh copy directly (no cmd/ping).
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--relaunch").arg(std::process::id().to_string());
    if noelevate {
        cmd.arg("--noelevate");
    }
    cmd.current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000 | 0x0000_0008 | 0x0000_0200);
    let _ = cmd.spawn();
}

pub(super) fn clear_temp_files() -> usize {
    core::clear_all_own_temp_files()
}

