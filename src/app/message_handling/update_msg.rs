use super::*;

impl App {
    pub(super) fn handle_update_msg(&mut self, msg: Msg) {
        match msg {
            Msg::TestBegin { mode, auto } => {
                self.busy = true;
                self.busy_kind = BusyKind::Test;
                self.busy_label = self.lv("Идёт тест стратегий", "Running strategy tests");
                self.progress = Some(0.0);
                self.progress_view = 0.0;
                self.progress_stage = Some(ProgressStage::PreparingTest);
                self.results.clear();
                self.best = None;
                let dir = self.results_dir();
                self.test_files_before = core::list_result_files(&dir)
                    .into_iter()
                    .map(|f| f.name)
                    .collect();
                self.log.clear();
        self.log_gen = self.log_gen.wrapping_add(1);
                self.push_zapret_log(&format!(
                    "[TEST] {} ({})",
                    self.l("ТЕСТ СТРАТЕГИЙ", "STRATEGY TEST"),
                    test_mode_label(mode)
                ));
                if auto {
                    // Any automatic full test (scheduled, triggered or started
                    // by the watchdog) starts the 12-hour trigger cooldown.
                    let ts = core::unix_now();
                    self.shared.auto_last_ts.store(ts, Ordering::SeqCst);
                    if self.settings.auto_select_last_ts != ts {
                        self.settings.auto_select_last_ts = ts;
                        self.save_settings();
                    }
                    let msg = self.lv(
                        "[AUTO] Автоподбор стратегий: служба и запущенная стратегия будут остановлены.",
                        "[AUTO] Strategy auto-selection: the service and any running strategy will be stopped.",
                    );
                    self.push_zapret_log(&msg);
                }
            }
            Msg::TestDone {
                mode,
                auto,
                auto_as_service,
                cancelled,
                scores,
                restored,
            } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.results = scores;
                self.best = self.results.first().map(|s| s.name.clone());
                self.status = core::read_status(&self.env);
                self.record_test_run(mode);
                self.refresh_results();
                // A test started by the watchdog (scenario B): the worker
                // waits for this outcome to decide recovered vs paused.
                let wd_reselect = auto
                    && self
                        .shared
                        .watchdog_reselecting
                        .swap(false, Ordering::SeqCst);
                // A test started by the setup wizard fills the wizard result
                // instead of opening the regular result dialog.
                if self.wizard_pending_test {
                    self.wizard_pending_test = false;
                    if let Some(w) = self.wizard.as_mut() {
                        w.test_pending = false;
                        w.test_done = true;
                        w.test_cancelled = cancelled;
                        if !cancelled {
                            if let Some(best) = self.best.clone() {
                                w.strategy = Some(best);
                            }
                        }
                    }
                    return;
                }
                self.push_zapret_log(&format!(
                    "[TEST] {}: {} ({} {})",
                    self.l("завершён", "finished"),
                    if cancelled {
                        self.l("остановлен", "stopped")
                    } else {
                        self.l("успешно", "ok")
                    },
                    self.results.len(),
                    self.l("стратегий", "strategies")
                ));
                if cancelled {
                    if wd_reselect {
                        self.publish_watchdog_reselect(false, true, "");
                    }
                    let text = self.lv("Тест остановлен", "Test stopped");
                    if auto {
                        self.notify_quiet(NoticeKind::Info, text);
                    } else {
                        self.toast(text);
                    }
                    return;
                }
                let title = match mode {
                    TestMode::All => self.lv("Общий тест", "Full test"),
                    TestMode::Standard => self.lv("HTTP-тест", "HTTP test"),
                    TestMode::Dpi => self.lv("DPI-тест", "DPI test"),
                };
                if self.results.is_empty() {
                    if wd_reselect {
                        self.publish_watchdog_reselect(false, false, "");
                    }
                    let text = format!(
                        "{}: {}",
                        title,
                        self.l(
                            "не удалось получить результаты теста",
                            "could not get test results"
                        )
                    );
                    if auto {
                        self.notify_quiet(NoticeKind::Warning, text);
                    } else {
                        // The dialog explains the failure; avoid a duplicate toast.
                        self.notify_quiet(NoticeKind::Warning, text);
                        self.modal = Some(Modal {
                            title: self.lv("Тест стратегий", "Strategy test"),
                            body: self.lv(
                                "Не удалось получить результаты теста. Проверьте лог, подключение к интернету и файлы zapret.",
                                "Could not get test results. Check the log, your network connection and the zapret files.",
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                    return;
                }
                let best = self.results.first().cloned().unwrap();
                if wd_reselect {
                    self.publish_watchdog_reselect(!restored, false, &best.name);
                }
                let score_txt = |has: bool, v: f64| score_text(has, v);
                if auto {
                    self.notify_best_selection(&best.name, auto_as_service, true);
                }
                let result_text = format!(
                    "{}: {} — {} (HTTP: {}, DPI: {}, {}: {})",
                    title,
                    self.l("лучшая стратегия", "best strategy"),
                    best.name,
                    score_txt(best.has_t1, best.t1),
                    score_txt(best.has_t2, best.t2),
                    self.l("итог", "total"),
                    score_txt(true, best.total)
                );
                if auto {
                    self.notify_quiet(NoticeKind::Success, result_text);
                } else {
                    self.notify(NoticeKind::Success, result_text);
                }
                let entry = core::HistoryEntry {
                    ts: core::now_string(),
                    strategy: best.name.clone(),
                    t1: score_txt(best.has_t1, best.t1),
                    t2: score_txt(best.has_t2, best.t2),
                    total: format!("{:.0}%", best.total),
                };
                self.settings.history.insert(0, entry);
                if self.settings.history.len() > 100 {
                    self.settings.history.truncate(100);
                }
                self.save_settings();

                // The scheduled auto-select is silent: the result is stored in
                // the notification history and no modal is shown. The winner
                // is also remembered for the current network so the bypass can
                // switch back to it when the network returns.
                if auto {
                    if let Some(net) = self.net_current.clone() {
                        if self.remember_network_strategy(&net, &best.name, false) {
                            let text = self
                                .lv(
                                    &format!(
                                        "Лучшая стратегия {} сохранена для сети «{}».",
                                        best.name, net.name
                                    ),
                                    &format!(
                                        "Best strategy {} saved for network “{}”.",
                                        best.name, net.name
                                    ),
                                )
                                .to_string();
                            self.notify_quiet(NoticeKind::Info, text);
                        }
                    }
                    return;
                }

                let mut sb = format!(
                    "{}: {}\n\n",
                    self.l("Лучшая стратегия", "Best strategy"),
                    best.name
                );
                for s in &self.results {
                    sb.push_str(&format!(
                        "{}  |  {}  |  {}  |  {:.0}%\n",
                        s.name,
                        score_txt(s.has_t1, s.t1),
                        score_txt(s.has_t2, s.t2),
                        s.total
                    ));
                }
                sb.push('\n');
                sb.push_str(self.l(
                    "Тест завершён. Лучшая стратегия — с наибольшим суммарным результатом; она показана первой. В общем тесте, если стратегия не запустилась в одном из наборов, доля этого набора учитывается как 0%.",
                    "The test is complete. The best strategy is the one with the highest combined score; it is shown first. In a full test, if a strategy failed to run in one of the suites, that suite's share counts as 0%.",
                ));
                if restored {
                    sb.push_str("\n\n");
                    sb.push_str(self.l(
                        "Состояние обхода, которое было до теста, восстановлено. Чтобы переключиться на лучшую стратегию, нажмите «Службой» или «Включить стратегию»; «Закрыть» оставит как было.",
                        "The bypass state from before the test has been restored. To switch to the best strategy, use “As service” or “Enable strategy”; “Close” leaves it as it was.",
                    ));
                }
                // Offer to apply the best strategy straight from the result.
                let mut cmds = vec![
                    (
                        self.lv("Службой", "As service"),
                        ModalCmd::SwitchService(best.name.clone()),
                    ),
                    (
                        self.lv("Включить стратегию", "Enable strategy"),
                        ModalCmd::RunAfterStopService(best.name.clone()),
                    ),
                ];
                if let Some(net) = self.net_current.as_ref() {
                    cmds.push((
                        self.lv(
                            &format!("Запомнить для сети «{}»", net.name),
                            &format!("Remember for “{}”", net.name),
                        ),
                        ModalCmd::RememberNetwork(best.name.clone()),
                    ));
                }
                cmds.push((self.lv("Закрыть", "Close"), ModalCmd::Close));
                self.modal = Some(Modal {
                    title,
                    body: sb,
                    cmds,
                });
            }
            Msg::UpdateCheck {
                local,
                remote,
                interactive,
                github_offline,
            } => {
                if interactive {
                    self.clear_progress();
                    self.busy = false;
                    self.busy_kind = BusyKind::Idle;
                    self.shared.op_busy.store(false, Ordering::SeqCst);
                }
                if !self.env.valid() {
                    self.update_state = UpdateState::Disabled;
                    self.remote_new = None;
                    return;
                }
                if github_offline {
                    self.update_state = UpdateState::Error;
                    self.remote_new = None;
                    self.note_github_unavailable();
                    return;
                }
                let remote = match remote {
                    Some(r) => r,
                    None => {
                        // GitHub answered but the version could not be read
                        // (HTTP error, empty body): not a connectivity outage.
                        self.note_github_ok();
                        self.update_state = UpdateState::Error;
                        if interactive {
                            self.modal = Some(Modal {
                                title: self.lv("Проверка обновлений", "Check for updates"),
                                body: self.lv(
                                    "Не удалось проверить обновления: GitHub вернул некорректный ответ.",
                                    "Could not check for updates: GitHub returned an invalid response.",
                                ),
                                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                            });
                        }
                        return;
                    }
                };
                self.note_github_ok();
                if core::version_newer(&local, &remote) {
                    self.remote_new = Some(remote.clone());
                    self.update_state = UpdateState::Available;
                    if !interactive {
                        match self.settings.update_mode.as_str() {
                            "auto" => {
                                // The background update worker stages and
                                // installs this release on its own; the UI only
                                // reflects the state it reports.
                                if update::hold_version().as_deref() == Some(remote.as_str()) {
                                    self.push_zapret_log(&format!(
                                        "[AUTO] {} ({remote})",
                                        self.l(
                                            "Автообновление приостановлено после возврата версии.",
                                            "Auto-update is paused after a version rollback."
                                        )
                                    ));
                                }
                                return;
                            }
                            "notify" => {
                                if self.notified_remote.as_deref() != Some(remote.as_str()) {
                                    self.notified_remote = Some(remote.clone());
                                    let text = format!(
                                        "{}{}. {}",
                                        self.l("Доступно обновление ", "Update available "),
                                        remote,
                                        self.l(
                                            "Откройте «Настройки zapret → Обновления и бэкапы», чтобы установить.",
                                            "Open “zapret settings → Updates and backups” to install it."
                                        )
                                    );
                                    self.notify(NoticeKind::Info, text);
                                }
                                return;
                            }
                            _ => {}
                        }
                    }
                    if interactive {
                        self.modal = Some(Modal {
                            title: self.lv("Обновление", "Update"),
                            body: format!(
                                "{}{}\n{}{}\n\n{}",
                                self.l("Доступна версия: ", "New version available: "),
                                remote,
                                self.l("Установлена: ", "Installed: "),
                                local,
                                self.l(
                                    "Нажмите «Обновить», чтобы скачать и установить.",
                                    "Click «Update» to download and install it."
                                )
                            ),
                            cmds: vec![
                                (self.lv("Закрыть", "Close"), ModalCmd::Close),
                                (
                                    self.lv("Обновить", "Update"),
                                    ModalCmd::ApplyUpdate(remote.clone()),
                                ),
                            ],
                        });
                    }
                } else {
                    self.remote_new = None;
                    self.update_state = UpdateState::UpToDate;
                    if interactive {
                        self.modal = Some(Modal {
                            title: self.lv("Проверка обновлений", "Check for updates"),
                            body: format!(
                                "{}{}\n{}{}\n\n{}",
                                self.l("Установленная версия: ", "Installed version: "),
                                local,
                                self.l("Последняя версия: ", "Latest version: "),
                                remote,
                                self.l("Обновлений нет.", "You are up to date.")
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                }
            }
            Msg::UpdateProgress { value, stage, auto } => {
                if auto {
                    self.auto_progress = Some(value);
                    self.update_state = UpdateState::Downloading;
                    self.progress_stage = Some(ProgressStage::Update(stage));
                } else {
                    self.progress = Some(value);
                    self.progress_stage = Some(ProgressStage::Update(stage));
                }
            }
            Msg::UpdatePrepared { plan, auto } => {
                let reinstall = plan.reinstall;
                self.update_prepping = false;
                self.reinstall_prepping = false;
                self.auto_progress = None;
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                if reinstall {
                    // A reinstall is not an update: do not mark an update as
                    // ready, do not touch the update badge or the version hold.
                    let keep_lists = plan.preserve_user_lists;
                    self.pending_plan = Some(plan);
                    self.pending_auto = false;
                    self.push_zapret_log(if keep_lists {
                        "[INFO] Reinstall staged (user lists kept); closing to apply it."
                    } else {
                        "[INFO] Reinstall staged (user lists removed); closing to apply it."
                    });
                } else {
                    self.remote_new = Some(plan.new_version.clone());
                    self.update_state = if auto {
                        UpdateState::Waiting
                    } else {
                        UpdateState::Ready
                    };
                    self.pending_plan = Some(plan);
                    self.pending_auto = auto;
                    tray::set_pending_update(true);
                    // The user (or the auto flow) accepted this release.
                    update::clear_hold();
                    self.push_zapret_log(if auto {
                        "[AUTO] Update staged; waiting for a safe moment."
                    } else {
                        "[INFO] Update staged; closing to apply it."
                    });
                }
            }
            Msg::UpdatePrepareFailed { error, auto } => {
                let was_reinstall = self.reinstall_prepping;
                self.update_prepping = false;
                self.reinstall_prepping = false;
                self.auto_progress = None;
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                let ru = self.settings.lang == "ru";
                if was_reinstall {
                    let text = reinstall_error_text(&error, ru);
                    self.push_zapret_log(&format!("[ERROR] reinstall prepare failed: {error}"));
                    if error != "github" {
                        self.notify(NoticeKind::Error, text);
                    }
                } else {
                    self.update_state = UpdateState::Error;
                    let text = update_error_text(&error, ru);
                    self.push_zapret_log(&format!("[ERROR] update prepare failed: {error}"));
                    // A GitHub outage is already reported once by note_github_unavailable.
                    if error != "github" && (!auto || self.settings.update_mode == "auto") {
                        self.notify(NoticeKind::Error, text);
                    }
                }
            }
            Msg::AutoUpdateStaged { version } => {
                self.auto_progress = None;
                self.push_zapret_log(&format!(
                    "[AUTO] {} {version}. {}",
                    self.l("Обновление подготовлено:", "Update staged:"),
                    self.l(
                        "Установится, когда приложение не используется.",
                        "It will install when the app is not in use."
                    )
                ));
                if !self.update_prepping && self.pending_plan.is_none() {
                    self.update_state = UpdateState::Waiting;
                    self.remote_new = Some(version);
                }
            }
            Msg::AutoUpdateCancelled => {
                self.auto_progress = None;
                self.shared.auto_staged.store(false, Ordering::SeqCst);
                self.push_zapret_log("[AUTO] Staged update cancelled.");
                // A manual update may have superseded the automatic one; do
                // not overwrite the state of that in-flight manual install.
                if !self.update_prepping && self.pending_plan.is_none() {
                    tray::set_pending_update(false);
                    if self.remote_new.is_some() {
                        self.update_state = UpdateState::Available;
                    } else if self.settings.update_check {
                        self.update_state = UpdateState::UpToDate;
                    }
                }
            }
            Msg::ManagerChecked { result, manual } => {
                self.manager_last_check = Some(core::now_string());
                match result {
                    Ok(rel) => {
                        if update::manager_version_newer(core::APP_VERSION, &rel.version) {
                            let changed = self
                                .manager_remote
                                .as_ref()
                                .map(|r| r.version != rel.version)
                                .unwrap_or(true);
                            self.manager_remote = Some(rel.clone());
                            self.manager_error = None;
                            self.manager_update_state = ManagerUpdateState::Available;
                            if changed {
                                self.push_app_log(&format!(
                                    "[UPDATE] ZapretDeck update available: v{} -> v{}",
                                    core::APP_VERSION, rel.version
                                ));
                            }
                            if manual && self.settings.manager_update_mode == "auto" {
                                self.start_manager_download(rel, true, false);
                            } else if (manual
                                || self.settings.manager_update_mode == "notify")
                                && self.manager_notified_version.as_deref()
                                    != Some(rel.version.as_str())
                            {
                                self.manager_notified_version = Some(rel.version.clone());
                                let text = self.lv(
                                    &format!(
                                        "Доступно обновление ZapretDeck v{}.",
                                        rel.version
                                    ),
                                    &format!(
                                        "ZapretDeck update v{} is available.",
                                        rel.version
                                    ),
                                );
                                self.notify(NoticeKind::Info, text);
                            }
                        } else {
                            // A successful manual check is useful feedback even
                            // when automatic checks are switched off. Switching
                            // the mode off later resets the state to Disabled.
                            self.manager_update_state = ManagerUpdateState::UpToDate;
                            self.manager_error = None;
                            if manual {
                                self.notify_quiet(
                                    NoticeKind::Success,
                                    self.lv(
                                        &format!(
                                            "Установлена последняя версия ZapretDeck (v{}).",
                                            core::APP_VERSION
                                        ),
                                        &format!(
                                            "The latest ZapretDeck version is installed (v{}).",
                                            core::APP_VERSION
                                        ),
                                    ),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        self.manager_update_state = ManagerUpdateState::Error;
                        self.manager_error = Some(e.clone());
                        self.push_app_log(&format!(
                            "[ERROR] Could not check ZapretDeck updates: {e}"
                        ));
                        if manual {
                            let text = self.manager_update_error_text(&e);
                            self.notify(NoticeKind::Warning, text);
                        }
                    }
                }
            }
            Msg::ManagerProgress(frac) => {
                if self.manager_update_state == ManagerUpdateState::Downloading {
                    self.progress_stage = Some(ProgressStage::ManagerUpdate(ModulePhase::Download));
                    match frac {
                        Some(f) => {
                            let v = f.clamp(0.0, 0.999);
                            self.progress = Some(v);
                            self.progress_indeterminate = false;
                        }
                        None => {
                            self.progress = Some(0.0);
                            self.progress_view = 0.0;
                            self.progress_indeterminate = true;
                        }
                    }
                }
            }
            Msg::ManagerDownloaded { result } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.busy_label.clear();
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match result {
                    Ok(rel) => {
                        self.manager_remote = Some(rel.clone());
                        self.manager_update_state = ManagerUpdateState::Ready;
                        self.manager_error = None;
                        self.push_app_log(&format!(
                            "[UPDATE] ZapretDeck v{} downloaded and verified.",
                            rel.version
                        ));
                        if self.manager_install_after_download {
                            self.manager_install_after_download = false;
                            let auto = self.manager_auto;
                            self.begin_manager_apply(auto);
                        }
                    }
                    Err(e) => {
                        if e == "cancelled" {
                            self.manager_update_state = ManagerUpdateState::Available;
                            self.push_app_log("[UPDATE] ZapretDeck update download cancelled.");
                            self.notify_quiet(
                                NoticeKind::Info,
                                self.lv(
                                    "Загрузка обновления ZapretDeck отменена.",
                                    "ZapretDeck update download cancelled.",
                                ),
                            );
                        } else {
                            self.manager_update_state = ManagerUpdateState::Error;
                            self.manager_error = Some(e.clone());
                            self.push_app_log(&format!(
                                "[ERROR] Could not download ZapretDeck update: {e}"
                            ));
                            let text = self.manager_update_error_text(&e);
                            if self.manager_auto {
                                self.notify_quiet(NoticeKind::Warning, text);
                            } else {
                                self.notify(NoticeKind::Error, text);
                            }
                        }
                    }
                }
            }            Msg::FileCheck(res) => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match res {
                    Ok(r) => {
                        self.note_github_ok();
                        self.push_zapret_log(&format!(
                            "[INFO] File check {}: missing={} modified={} extra={} foreign={} hide_active={} hide_mismatch={}",
                            r.version,
                            r.missing.len(),
                            r.modified.len(),
                            r.extra.len(),
                            r.foreign.len(),
                            r.hide_active,
                            r.hide_mismatch
                        ));
                        r.save();
                        self.integrity_error = false;
                        self.integrity = Some(r);
                        self.integrity_dialog_open = true;
                    }
                    Err(core::NetError::GithubUnavailable) => {
                        // Toast only: GitHub being unreachable is reported by
                        // note_github_unavailable (once per outage).
                        self.integrity = None;
                        self.integrity_error = true;
                        self.integrity_dialog_open = false;
                        core::clear_saved_integrity();
                        self.note_github_unavailable();
                    }
                    Err(core::NetError::Failed) => {
                        self.note_github_ok();
                        self.integrity = None;
                        self.integrity_error = true;
                        self.integrity_dialog_open = false;
                        core::clear_saved_integrity();
                        self.modal = Some(Modal {
                            title: self.lv("Проверка файлов", "File check"),
                            body: self.lv(
                                "Не удалось проверить файлы (архив версии недоступен или повреждён).",
                                "Could not check files (the version archive is unavailable or damaged).",
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                }
            }
            Msg::AutoFileCheck(res) => match res {
                Ok(r) => {
                    self.note_github_ok();
                    self.push_zapret_log(&format!(
                        "[INFO] Background file check {}: missing={} modified={} extra={} foreign={} hide_active={} hide_mismatch={}",
                        r.version,
                        r.missing.len(),
                        r.modified.len(),
                        r.extra.len(),
                        r.foreign.len(),
                        r.hide_active,
                        r.hide_mismatch
                    ));
                    r.save();
                    self.integrity_error = false;
                    let has_issues = r.has_issues();
                    self.integrity = Some(r);
                    if has_issues {
                        if let Some(report) = &self.integrity {
                            let ru = self.settings.lang == "ru";
                            let parts = integrity_issue_parts(report, ru);
                            if !parts.is_empty() {
                                let text = if ru {
                                    format!(
                                        "Проверка целостности: {}.",
                                        parts.join("; ")
                                    )
                                } else {
                                    format!(
                                        "File integrity check: {}.",
                                        parts.join("; ")
                                    )
                                };
                                self.notify(NoticeKind::Warning, text);
                            }
                        }
                    }
                }
                Err(core::NetError::GithubUnavailable) => {
                    self.push_zapret_log(
                        "[WARN] Background file integrity check skipped: GitHub is unreachable.",
                    );
                }
                Err(core::NetError::Failed) => {
                    self.push_zapret_log("[WARN] Background file integrity check failed.");
                }
            },
            _ => {}
        }
    }
}
