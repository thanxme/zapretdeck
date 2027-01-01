use super::*;

impl App {
    pub(super) fn handle_core_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Log(l) => self.push_zapret_log(&l),
            Msg::WizardGithubCheck(ok) => {
                if let Some(w) = self.wizard.as_mut() {
                    w.github = Some(ok);
                }
            }
            Msg::WizardUpdateCheck { local, remote } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.update_check = wizard_update_state(&local, remote);
                }
            }
            Msg::Progress { value, stage } => {
                // Progress messages are only meaningful while the operation is
                // still running; a late message must not resurrect the bar.
                if self.busy {
                    self.progress = Some(value.clamp(0.0, 1.0));
                    self.progress_stage = Some(stage);
                    self.progress_indeterminate = false;
                }
            }
            Msg::ProgressIndeterminate(stage) => {
                if self.busy {
                    self.progress = Some(0.0);
                    self.progress_view = 0.0;
                    self.progress_stage = Some(stage);
                    self.progress_indeterminate = true;
                    // Cancellation is safe only while downloading bytes; once
                    // the local verify/install stage starts, hide the button.
                    if matches!(
                        stage,
                        ProgressStage::TgClient(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Restart
                                | ModulePhase::Rollback
                                | ModulePhase::Remove
                                | ModulePhase::Integrity
                        ) | ProgressStage::DpiModule(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Rollback
                                | ModulePhase::Remove
                                | ModulePhase::Integrity
                        ) | ProgressStage::ManagerUpdate(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Rollback
                                | ModulePhase::Integrity
                        )
                    ) {
                        self.progress_cancel = None;
                    }
                }
            }
            Msg::GithubOffline => {
                self.github_offline_pending = true;
                self.note_github_unavailable();
            }
            Msg::DiagRaw(raw) => self.diag_raw = Some(raw),
            Msg::DiagAsk { kind, raw, reply } => {
                self.diag_reply = Some(reply);
                let title = self.lv("Диагностика", "Diagnostics");
                let body = match kind {
                    DiagAskKind::Cache => self.lv(
                        "Очистить кэш Discord (Stable, PTB, Canary, Development)?\n\nЗапущенные клиенты Discord будут закрыты, папки Cache, Code Cache и GPUCache удалены.",
                        "Clear the Discord cache (Stable, PTB, Canary, Development)?\n\nRunning Discord clients will be closed; the Cache, Code Cache and GPUCache folders will be deleted.",
                    ),
                    DiagAskKind::Conflicts => {
                        let found = raw
                            .lines()
                            .find(|l| {
                                l.to_lowercase()
                                    .contains("conflicting bypass services found")
                            })
                            .map(|l| l.trim().trim_start_matches("[X]").trim())
                            .unwrap_or("Найдены конфликтующие службы обхода.");
                        if self.settings.lang == "ru" {
                            format!(
                                "{found}\n\nУдалить конфликтующие службы? Они будут остановлены и удалены, после чего скрипт также попытается удалить службы WinDivert и WinDivert14."
                            )
                        } else {
                            format!(
                                "{found}\n\nRemove these conflicting services? They will be stopped and deleted; the script will also try to remove the WinDivert and WinDivert14 services."
                            )
                        }
                    }
                };
                let no = self.lv("Нет", "No");
                let yes = self.lv("Да", "Yes");
                self.modal = Some(Modal {
                    title,
                    body,
                    cmds: vec![
                        (yes, ModalCmd::DiagAnswer(true)),
                        (no, ModalCmd::DiagAnswer(false)),
                    ],
                });
            }
            Msg::Status(st) => {
                self.status = st;
                self.refresh_profile();
                // If a list file changed on disk (in-app update, service.bat or
                // any external tool), re-check the list statuses right away.
                let sig = self.list_signature();
                if self.list_sig.map_or(false, |prev| prev != sig) {
                    *core::lock(&self.shared.next_lists) = Instant::now();
                }
                self.list_sig = Some(sig);
                self.refresh_tray_tip();
            }
            Msg::ListsStatus {
                ipset,
                hosts,
                github_offline,
            } => {
                self.ipset_list = ipset;
                self.hosts_list = hosts;
                self.dpi_fix.ctx_dirty = true;
                if github_offline {
                    self.note_github_unavailable();
                } else {
                    self.note_github_ok();
                }
            }
            Msg::Strategies(list) => {
                // Strategy files may be added/removed externally (drag & drop
                // into the zapret folder). Pick the change up without a restart,
                // like the .NET app does.
                if list != self.strategies {
                    self.strategies = list;
                    self.trigger_auto_integrity();
                    let selected_ok = self.selected.as_ref().map_or(false, |s| {
                        self.strategies.iter().any(|x| x.eq_ignore_ascii_case(s))
                    });
                    if !selected_ok {
                        // Like the .NET app: keep the selection if the file is
                        // still there, otherwise clear it.
                        self.selected = None;
                    }
                }
            }
            Msg::ListDone { hosts, outcome } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                self.status = core::read_status(&self.env);
                // Updating the IPSet list writes it into ipset-all.txt, which
                // flips a "none"/"any" filter to "loaded" (same as item 9 in
                // service.bat). Detect that so the UI and the running bypass
                // pick the new mode up instead of keeping the old one.
                let old_ipset = self.ipset_mode.clone();
                let mode_changed = self.status.ipset != old_ipset;
                self.ipset_mode = self.status.ipset.clone();
                // Switching to "loaded" asked for a download because there was
                // no saved list: restart the bypass once the list lands.
                let pending = self.pending_ipset_restart;
                self.pending_ipset_restart = false;
                if !hosts
                    && outcome == core::ListOutcome::Updated
                    && (pending || mode_changed || self.ipset_mode == "loaded")
                {
                    self.restart_after_filter_change();
                }
                // Non-blocking notification instead of a modal: no Close/OK
                // button to press, the result is also kept in the history.
                if outcome == core::ListOutcome::GithubUnavailable {
                    // A single "GitHub is unreachable" toast is already shown
                    // by note_github_unavailable; skip the generic failure.
                    self.note_github_unavailable();
                } else {
                    self.note_github_ok();
                    let (kind, text) =
                        list_result(self.settings.lang == "ru", hosts, outcome);
                    self.notify(kind, text);
                }
                if !hosts && mode_changed {
                    self.notify(
                        NoticeKind::Success,
                        format!(
                            "{}: {} → {}",
                            self.l("Фильтр IPSet", "IPSet filter"),
                            old_ipset,
                            self.ipset_mode
                        ),
                    );
                }
                if outcome == core::ListOutcome::Updated {
                    self.trigger_auto_integrity();
                }
            }
            Msg::HostsFetched { content } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match content {
                    Err(core::NetError::GithubUnavailable) => {
                        self.hosts_list = core::ListStatus::Error;
                        self.note_github_unavailable();
                    }
                    Err(core::NetError::Failed) => {
                        // GitHub answered (e.g. HTTP 404), so the outage, if
                        // there was one, is over; keep the usual modal.
                        self.note_github_ok();
                        self.hosts_list = core::ListStatus::Error;
                        self.notify(
                            NoticeKind::Error,
                            self.lv(
                                "Не удалось скачать hosts. Проверьте подключение к интернету.",
                                "Could not download the hosts file. Check the internet connection.",
                            ),
                        );
                    }
                    Ok(content) => {
                        self.note_github_ok();
                        self.open_hosts_dialog(content);
                    }
                }
            }
            Msg::OpDone { label, code, kind } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                let github_offline = std::mem::take(&mut self.github_offline_pending);
                self.push_zapret_log(&format!("[DONE] {label} (exit {code})"));
                self.status = core::read_status(&self.env);
                self.dpi_fix.ctx_dirty = true;
                self.strategies = self.env.strategies();
                self.zapret_ver = core::local_version(&self.env);
                self.game_mode = self.status.game_mode;
                self.gf_tcp = self.status.gf_tcp.clone();
                self.gf_udp = self.status.gf_udp.clone();
                self.ipset_mode = self.status.ipset.clone();
                self.youtube_ws = self.status.youtube_ws.clone();
                self.refresh_profile();
                if let Some(run) =
                    match_running_strategy(&self.strategies, self.status.strategy.as_deref())
                {
                    self.selected = Some(run);
                } else if self.selected.is_none() {
                    self.selected = self.strategies.first().cloned();
                }
                // An update/download replaced the zapret files; the WPF app
                // marks the badge as up to date and hides the header button.
                if kind == OpKind::Update {
                    if code == 0 && self.env.valid() {
                        self.remote_new = None;
                        self.update_state = UpdateState::UpToDate;
                        self.note_github_ok();
                    } else if self.env.valid() {
                        self.update_state = UpdateState::Error;
                    }
                    // The archive may have wiped the utils flag: restore it
                    // from the user setting so the toggle does not revert.
                    if self.env.valid() {
                        core::set_auto_update(&self.env, self.settings.auto_update);
                        if self.profile.has_active_fakes {
                            core::ensure_fake_defaults(&self.env);
                            self.sync_fakes_selection();
                        }
                        // zapret files now exist: the list statuses were unknown
                        // before, so schedule an immediate fresh check.
                        self.ipset_list = core::ListStatus::Checking;
                        self.hosts_list = core::ListStatus::Checking;
                        *core::lock(&self.shared.next_lists) = Instant::now();
                    }
                }
                if kind == OpKind::Update && code != 0 && github_offline {
                    // The "GitHub is unreachable" toast was already shown; do
                    // not pile a generic install dialog on top of it.
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Install {
                    // Result as a non-blocking notification (bad cases point to
                    // the Log tab instead of dumping log lines into a modal).
                    let name = self.last_install.clone().unwrap_or_default();
                    let (nkind, text) = install_result(
                        self.settings.lang == "ru",
                        &name,
                        code,
                        &self.status.service,
                    );
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Manual {
                    let name = self.last_manual.clone().unwrap_or_default();
                    let (nkind, text) =
                        manual_result(self.settings.lang == "ru", &name, code);
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::StopBypass {
                    // Result as a non-blocking notification; no popup to close.
                    let stopped = !self.status.winws && self.status.service == "not_installed";
                    let (nkind, text) = stop_bypass_result(
                        self.settings.lang == "ru",
                        code,
                        stopped,
                        self.stop_bypass_had_service,
                    );
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Diagnostics {
                    let raw = self.diag_raw.take().unwrap_or_default();
                    self.diag_reply = None;
                    let mut body = self.diagnostics_body(&raw, code);
                    body.push_str("\n\n");
                    body.push_str(&self.diagnostics_extra_body());
                    let title = self.lv("Диагностика", "Diagnostics");
                    let close = self.lv("Закрыть", "Close");
                    self.modal = Some(Modal {
                        title,
                        body,
                        cmds: vec![(close, ModalCmd::Close)],
                    });
                    self.refresh_tray_tip();
                    return;
                }
                let (title, mut body) = self.result_text(kind);
                if code != 0 {
                    body.push_str(&format!(
                        "\n\n{}{}.",
                        self.l("Код завершения: ", "Exit code: "),
                        code
                    ));
                }
                let mut cmds = vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)];
                if kind == OpKind::Update {
                    if let Some(remote) = self.remote_new.clone() {
                        cmds.insert(
                            0,
                            (
                                self.lv("Скачать и установить", "Download and install"),
                                ModalCmd::ApplyUpdate(remote),
                            ),
                        );
                    }
                }
                self.modal = Some(Modal {
                    title,
                    body,
                    cmds,
                });
                self.refresh_tray_tip();
            }
            Msg::HideFilesChecked { result } => {
                self.handle_hide_files_checked(result);
            }
            Msg::HideToggleDone {
                enable,
                ok,
                error,
                warning,
            } => {
                self.handle_hide_toggle_done(enable, ok, error, warning);
            }
            Msg::NetStatus {
                current,
                enabled,
                entries,
            } => {
                // Per-network strategy memory state pushed by the background
                // poller (network identity, auto-switch toggle, saved pins).
                self.net_current = current;
                self.net_enabled = enabled;
                self.net_entries = entries;
            }
            Msg::NetSwitchDone {
                network,
                strategy,
                ok,
                as_service,
            } => {
                self.status = core::read_status(&self.env);
                if let Some(sel) =
                    match_running_strategy(&self.strategies, self.status.strategy.as_deref())
                {
                    self.selected = Some(sel);
                }
                let text = if ok {
                    let how = if as_service {
                        self.l("через службу", "via service")
                    } else {
                        self.l("вручную", "manually")
                    };
                    format!(
                        "{} «{}»: {} {} ({how}).",
                        self.l("Сеть", "Network"),
                        network,
                        self.l("обход переключён на", "bypass switched to"),
                        strategy
                    )
                } else {
                    format!(
                        "{} «{}»: {} {}.",
                        self.l("Сеть", "Network"),
                        network,
                        self.l(
                            "не удалось переключить обход на",
                            "could not switch the bypass to"
                        ),
                        strategy
                    )
                };
                // The network name stays in the local notification/toast only;
                // the application log gets the strategy and result without it.
                self.push_app_log(&format!(
                    "[NET] Network-triggered switch to {strategy} {}",
                    if ok { "succeeded" } else { "failed" }
                ));
                self.notify_quiet(
                    if ok {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    text,
                );
                self.refresh_tray_tip();
            }
            Msg::NetSwitchMissing { network, strategy } => {
                let text = self
                    .lv(
                        &format!(
                            "Сеть «{network}»: закреплённая стратегия {strategy} не найдена — переключение пропущено."
                        ),
                        &format!(
                            "Network “{network}”: the pinned strategy {strategy} was not found — switch skipped."
                        ),
                    )
                    .to_string();
                self.push_app_log(&format!(
                    "[NET] Pinned strategy {strategy} is not installed; network switch skipped"
                ));
                self.notify_quiet(NoticeKind::Warning, text);
            }
            Msg::WatchdogUpdate(snap) => {
                self.handle_watchdog_update(snap);
            }
            Msg::WatchdogEvent(ev) => {
                self.handle_watchdog_event(ev);
            }
            Msg::WatchdogTargetCheck(res) => {
                self.handle_watchdog_target_check(res);
            }
            _ => {}
        }
    }
}
