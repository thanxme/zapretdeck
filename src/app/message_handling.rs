//! Message pump, background result processing and periodic UI timers.
//!
//! Handles every `Msg` sent by worker threads (logs, progress, status updates,
//! test/update/DPI/Telegram results), builds diagnostic popup bodies and advances
//! toast/timer state each frame. All state changes go through `App`.
use super::*;
use crate::{core, dpi, dpi_report, tgproxy, tray, update};
use eframe::egui;

impl App {
    // ===================== message handling =====================
    pub(super) fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Log(l) => self.push_zapret_log(&l),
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
                    *self.shared.next_lists.lock().unwrap() = Instant::now();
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
                        if core::hosts_needs_update(&content) {
                            self.hosts_list = core::ListStatus::UpdateAvailable;
                            let body = self.lv(
                                "Доступно обновление файла hosts.\n\nАвтоматически — файл hosts будет полностью перезаписан скачанными записями.\nДобавить записи в hosts — дописать новые записи в конец файла, не изменяя существующие.\nВручную — открыть скачанные записи в Блокноте, а файл hosts — в Проводнике.",
                                "A hosts file update is available.\n\nAutomatically — the hosts file will be fully replaced with the downloaded entries.\nAppend hosts entries — add the new entries to the end of the file without changing existing ones.\nManually — open the downloaded entries in Notepad and the hosts file in Explorer.",
                            );
                            let manual = self.lv("Вручную", "Manually");
                            let append = self.lv("Добавить записи в hosts", "Append hosts entries");
                            let auto = self.lv("Автоматически", "Automatically");
                            let cancel = self.lv("Отмена", "Cancel");
                            self.modal = Some(Modal {
                                title: self.lv("Обновление hosts", "Hosts update"),
                                body,
                                cmds: vec![
                                    (manual, ModalCmd::ManualHosts(content.clone())),
                                    (append, ModalCmd::AppendHosts(content.clone())),
                                    (auto, ModalCmd::ApplyHosts(content)),
                                    (cancel, ModalCmd::Close),
                                ],
                            });
                        } else {
                            self.hosts_list = core::ListStatus::UpToDate;
                            self.notify(
                                NoticeKind::Info,
                                self.lv(
                                    "Файл hosts уже актуальный.",
                                    "The hosts file is already up to date.",
                                ),
                            );
                        }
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
                        core::set_auto_update(&self.env, self.auto_update);
                        if self.profile.has_active_fakes {
                            core::ensure_fake_defaults(&self.env);
                            self.sync_fakes_selection();
                        }
                        // zapret files now exist: the list statuses were unknown
                        // before, so schedule an immediate fresh check.
                        self.ipset_list = core::ListStatus::Checking;
                        self.hosts_list = core::ListStatus::Checking;
                        *self.shared.next_lists.lock().unwrap() = Instant::now();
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
                source,
                ok,
                error,
                warning,
            } => {
                self.handle_hide_toggle_done(enable, source, ok, error, warning);
            }
            Msg::TgProxyInstallDone { result, auto } => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(o) => {
                        self.note_github_ok();
                        self.tg_remote_error = None;
                        self.tg_notified_version = None;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy {}: version={}, sha256={}, backup={}, was_running={}, restarted={}, rolled_back={}",
                            if auto { "auto-updated" } else { "installed" },
                            o.version,
                            o.sha256,
                            o.backup_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into()),
                            o.was_running,
                            o.restarted,
                            o.rolled_back
                        ));
                        self.tgproxy_reload_all();
                        if o.rolled_back {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Новая версия tg-ws-proxy не запустилась; автоматически восстановлена предыдущая версия {}.",
                                    o.version
                                )
                            } else {
                                format!(
                                    "The new tg-ws-proxy version failed to start; the previous version {} was restored automatically.",
                                    o.version
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else if o.was_running && !o.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "tg-ws-proxy обновлён до версии {}, но не запустился автоматически. Запустите его вручную или верните предыдущую версию в разделе «Официальный клиент».",
                                    o.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy was updated to {}, but did not start automatically. Start it manually or restore the previous version in “Official client”.",
                                    o.version
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let reinstalled = !o.rolled_back
                                && o.previous_version.as_deref() == Some(o.version.as_str());
                            let text = if auto {
                                if self.settings.lang == "ru" {
                                    format!("tg-ws-proxy обновлён до версии {}.", o.version)
                                } else {
                                    format!("tg-ws-proxy updated to {}.", o.version)
                                }
                            } else if reinstalled {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy переустановлен. Версия {}.",
                                        o.version
                                    )
                                } else {
                                    format!("tg-ws-proxy reinstalled. Version {}.", o.version)
                                }
                            } else if o.backup_path.is_some() {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy обновлён до версии {}. Предыдущая версия сохранена в резервных.",
                                        o.version
                                    )
                                } else {
                                    format!(
                                        "tg-ws-proxy updated to {}. The previous version was saved as a backup.",
                                        o.version
                                    )
                                }
                            } else if self.settings.lang == "ru" {
                                format!("tg-ws-proxy установлен. Версия {}.", o.version)
                            } else {
                                format!("tg-ws-proxy installed. Version {}.", o.version)
                            };
                            if auto {
                                self.notify_background(NoticeKind::Success, text);
                            } else {
                                self.notify(NoticeKind::Success, text);
                            }
                        }
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_tg_log(&format!(
                            "[{}] tg-ws-proxy install {}: {e}",
                            if cancelled { "INFO" } else { "ERROR" },
                            if cancelled { "cancelled" } else { "failed" }
                        ));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(
                            if cancelled {
                                NoticeKind::Info
                            } else {
                                NoticeKind::Error
                            },
                            msg,
                        );
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyChecked { result, manual } => {
                if manual {
                    self.tgproxy_finish_busy();
                }
                match result {
                Ok(release) => {
                    self.note_github_ok();
                    self.tg_remote_error = None;
                    let has_update = self
                        .tg_installed
                        .as_ref()
                        .map(|i| tgproxy::is_newer(&i.version, &release.version))
                        .unwrap_or(false);
                    self.tg_remote = Some(release.clone());
                    self.push_tg_log(&format!(
                        "[INFO] tg-ws-proxy update check: latest={}, installed={}, update={}",
                        release.version,
                        self.tg_installed
                            .as_ref()
                            .map(|i| i.version.as_str())
                            .unwrap_or("-"),
                        has_update
                    ));
                    if manual {
                        if has_update {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Доступно обновление tg-ws-proxy: {}.",
                                    release.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy update available: {}.",
                                    release.version
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Обновлений tg-ws-proxy нет: установлена актуальная версия.",
                                    "No tg-ws-proxy updates: the latest version is installed.",
                                ),
                            );
                        }
                    } else if has_update
                        && self.settings.tgproxy_update_mode != "auto"
                        && self.tg_notified_version.as_deref() != Some(release.version.as_str())
                    {
                        self.tg_notified_version = Some(release.version.clone());
                        let text = if self.settings.lang == "ru" {
                            format!(
                                "Доступно обновление tg-ws-proxy: {}.",
                                release.version
                            )
                        } else {
                            format!(
                                "tg-ws-proxy update available: {}.",
                                release.version
                            )
                        };
                        self.notify(NoticeKind::Info, text);
                    }
                }
                Err(e) => {
                    if e == "github_unreachable" {
                        self.note_github_unavailable();
                    } else if manual {
                        self.note_github_ok();
                    }
                    self.tg_remote_error = Some(e.clone());
                    self.push_tg_log(&format!("[ERROR] tg-ws-proxy update check failed: {e}"));
                    if manual {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
                }
            }
            Msg::TgProxyActionDone { action, result } => {
                self.tgproxy_finish_busy();
                self.tgproxy_refresh_state();
                match result {
                    Ok(()) => {
                        let (ru_txt, en_txt) = match action {
                            TgProxyAction::Start => {
                                ("tg-ws-proxy запущен.", "tg-ws-proxy started.")
                            }
                            TgProxyAction::Stop => {
                                ("tg-ws-proxy остановлен.", "tg-ws-proxy stopped.")
                            }
                            TgProxyAction::Restart => (
                                "tg-ws-proxy перезапущен.",
                                "tg-ws-proxy restarted.",
                            ),
                            TgProxyAction::StopExternal => (
                                "Другой экземпляр TgWsProxy остановлен.",
                                "The other TgWsProxy instance was stopped.",
                            ),
                        };
                        self.push_tg_log(&format!("[INFO] {ru_txt}"));
                        self.notify(
                            NoticeKind::Success,
                            if self.settings.lang == "ru" {
                                ru_txt.to_string()
                            } else {
                                en_txt.to_string()
                            },
                        );
                    }
                    Err(e) => {
                        let msg = if e == "port_busy" {
                            self.tgproxy_port_busy_text()
                        } else {
                            self.tgproxy_error_text(&e)
                        };
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy action failed: {e}"));
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::TgProxyRollbackDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(outcome) => {
                        let version = outcome.version;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy rolled back to version {version} (was_running={}, restarted={}).",
                            outcome.was_running, outcome.restarted
                        ));
                        self.tgproxy_reload_all();
                        self.tg_remote_error = None;
                        if outcome.was_running && !outcome.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Версия tg-ws-proxy возвращена: {version}, но клиент не запустился автоматически. Запустите его вручную."
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy version {version} was restored, but the client did not start automatically. Start it manually."
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Версия tg-ws-proxy возвращена: {version}.")
                            } else {
                                format!("tg-ws-proxy version restored: {version}.")
                            };
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy rollback failed: {e}"));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyRemoveDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(()) => {
                        self.push_tg_log("[INFO] tg-ws-proxy module removed.");
                        self.tg_remote = None;
                        self.tg_remote_error = None;
                        self.tg_integrity = None;
                        self.tg_notified_version = None;
                        self.tgproxy_reload_all();
                        let text = self.lv(
                            "Официальный клиент tg-ws-proxy удалён вместе с резервными версиями, журналом и отчётом целостности. Общие настройки Telegram-прокси сохранены.",
                            "The official tg-ws-proxy client was removed together with backups, log and integrity report. Shared Telegram proxy settings are kept.",
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy removal failed: {e}"));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyIntegrityDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(r) => {
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy integrity check: status={}, version={}, expected={}, actual={}",
                            r.status, r.version, r.expected_sha256, r.actual_sha256
                        ));
                        self.tg_integrity = Some(r.clone());
                        if r.has_issues() {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Проверка целостности: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            } else {
                                format!(
                                    "Integrity check: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности tg-ws-proxy: без отличий.",
                                    "tg-ws-proxy integrity check: no differences.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!(
                            "[ERROR] tg-ws-proxy integrity check failed: {e}"
                        ));
                        self.notify(
                            NoticeKind::Error,
                            self.lv(
                                "Не удалось проверить целостность tg-ws-proxy.",
                                "Could not check tg-ws-proxy integrity.",
                            ),
                        );
                    }
                }
            }
            Msg::TgProxyAutoIntegrity(r) => {
                self.push_tg_log(&format!(
                    "[INFO] Background tg-ws-proxy integrity check: status={}, version={}",
                    r.status, r.version
                ));
                self.tg_integrity = Some(r.clone());
                if r.has_issues() {
                    let text = if self.settings.lang == "ru" {
                        format!(
                            "Проверка целостности: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    } else {
                        format!(
                            "Integrity check: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    };
                    self.notify(NoticeKind::Warning, text);
                }
            }
            Msg::TgProxyLogLine(line) => {
                let bad_handshake = is_native_bad_handshake_line(&line);
                if let Some(entry) = LogEntry::from_plain(&line) {
                    self.tg_log_push(entry, false);
                } else {
                    self.tg_log_push(LogEntry::from_proxy_line(&line), false);
                }
                if bad_handshake {
                    self.note_tg_bad_handshake();
                }
            }
            Msg::TgProxySwitchDone {
                target,
                was_running,
                result,
            } => {
                self.tgproxy_finish_busy();
                self.tgproxy_refresh_state();
                match result {
                    Ok(()) => {
                        if target == "native" && was_running {
                            match self.tgproxy_native_start() {
                                Ok(()) => {
                                    self.push_tg_log(
                                        "[INFO] Switched to the native Telegram proxy engine and started it.",
                                    );
                                    self.notify(
                                        NoticeKind::Success,
                                        self.lv(
                                            "Движок переключён на нативный, прокси запущен.",
                                            "Switched to the native engine and started the proxy.",
                                        ),
                                    );
                                }
                                Err(e) => {
                                    let msg = self.tgproxy_error_text(&e);
                                    self.notify(NoticeKind::Error, msg);
                                }
                            }
                        } else if target == "official" && was_running {
                            if self.tg_present {
                                let lang = self.settings.lang.clone();
                                let _ = tgproxy::ensure_official_config(&lang);
                                self.tgproxy_spawn_action(TgProxyAction::Start);
                            } else {
                                self.notify(
                                    NoticeKind::Warning,
                                    self.lv(
                                        "Официальный клиент tg-ws-proxy не установлен. Скачайте его, чтобы запустить.",
                                        "The official tg-ws-proxy client is not installed. Download it to start it.",
                                    ),
                                );
                            }
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Движок Telegram-прокси переключён: {target}.")
                            } else {
                                format!("Telegram proxy engine switched: {target}.")
                            };
                            self.notify(NoticeKind::Info, text);
                        }
                    }
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.push_tg_log(&format!(
                            "[ERROR] Telegram proxy engine switch failed: {e}"
                        ));
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiStage(code) => {
                let stage = native_stage_text(&code, self.settings.lang == "ru");
                self.dpi_stage = stage.clone();
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    let t = code.test_id();
                    if self.dpi_run_tests.contains(&t) && self.dpi_current_test != Some(t) {
                        if let Some(prev) = self.dpi_current_test {
                            if prev != t {
                                self.dpi_completed_weight += Self::dpi_weight(prev);
                            }
                        }
                        self.dpi_current_test = Some(t);
                        self.dpi_local_frac = 0.0;
                    }
                    self.dpi_refresh_progress();
                } else if self.dpi_running {
                    self.busy_label = stage;
                }
            }
            Msg::DpiProgress {
                test,
                done,
                total,
                label,
            } => {
                self.dpi_progress = Some((done, total, label.clone()));
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    if self.dpi_run_tests.contains(&test) {
                        if self.dpi_current_test != Some(test) {
                            if let Some(prev) = self.dpi_current_test {
                                if prev != test {
                                    self.dpi_completed_weight += Self::dpi_weight(prev);
                                }
                            }
                            self.dpi_current_test = Some(test);
                            self.dpi_local_frac = 0.0;
                        }
                        if test == 5 {
                            let frac = if total > 0 {
                                (done as f32 / total as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let lower = label.to_lowercase();
                            if lower.contains("upload") || lower.contains("загруз") {
                                if frac > self.dpi_tg_ul_frac {
                                    self.dpi_tg_ul_frac = frac;
                                }
                            } else if frac > self.dpi_tg_dl_frac {
                                self.dpi_tg_dl_frac = frac;
                            }
                            self.dpi_local_frac =
                                ((self.dpi_tg_dl_frac + self.dpi_tg_ul_frac) * 0.5)
                                    .clamp(0.0, 1.0);
                        } else {
                            let frac = Self::dpi_phase_frac(test, &label, done, total);
                            if frac > self.dpi_local_frac {
                                self.dpi_local_frac = frac;
                            }
                        }
                        self.dpi_refresh_progress();
                    }
                }
            }
            Msg::DpiLine { line, official } => {
                if official {
                    self.dpi_official_log_push(line);
                } else {
                    self.dpi_log_push(line);
                }
            }
            Msg::DpiNativeLine(event) => {
                let line = native_event_text(&event, self.settings.lang == "ru");
                self.dpi_log_push(line);
            }
            Msg::DpiDone(result) => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                match result {
                    Ok(report) => {
                        let cancelled = report.cancelled;
                        let report_path = self.dpi_save_native_report(&report, elapsed);
                        let started = self.dpi_run_started_text.clone();
                        let tests = self.dpi_run_tests_text.clone();
                        let verdict = dpi_report::native_verdict(&report);
                        let entry = dpi_report::HistoryEntry {
                            id: Self::dpi_new_history_id("native"),
                            started: started.clone(),
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests: tests.clone(),
                            verdict,
                            report_path: report_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string()),
                            exit_code: None,
                            native: Some(report.clone()),
                            official: None,
                        };
                        self.dpi_report_header = Some(DpiReportHeader {
                            started,
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests,
                            report_path: report_path.clone(),
                        });
                        self.dpi_report = Some(report);
                        self.dpi_official_report = None;
                        self.dpi_official_code = None;
                        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                        self.dpi_store_history(entry);
                        if cancelled {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка остановлена", "check stopped"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check cancelled.");
                            self.notify(
                                NoticeKind::Info,
                                self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                            );
                        } else {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка завершена", "check finished"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check finished.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка DPI завершена.",
                                    "DPI check finished.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.dpi_log_push(format!(
                            "── {} · {} ──",
                            core::now_string(),
                            self.lv("ошибка проверки", "check error")
                        ));
                        self.push_dpi_log(&format!("[ERROR] DPI native check failed: {e}"));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiOfficialDone { code, error } => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_child_pid.store(0, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                self.dpi_official_code = Some(code);
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                let had_error = error.is_some();
                if let Some(e) = error {
                    self.dpi_log_push(format!(
                        "── {} · {} ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!("[ERROR] DPI official module failed: {e}"));
                    let msg = self.dpi_error_text(&e);
                    self.notify(NoticeKind::Error, msg);
                } else if code == -1 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка остановлена", "check stopped"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module run cancelled.");
                    self.notify(
                        NoticeKind::Info,
                        self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                    );
                } else if code == 0 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка завершена", "check finished"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module finished (exit 0).");
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Проверка DPI официальным модулем завершена.",
                            "DPI check by the official module finished.",
                        ),
                    );
                    if self.tab == Tab::Dpi {
                        self.dpi_log_expanded = true;
                        self.request_nav_scroll("dpi_log");
                    }
                } else {
                    self.dpi_log_push(format!(
                        "── {} · {} (код {code}) ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!(
                        "[WARN] Official DPI module exited with code {code}."
                    ));
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            &format!("Официальный модуль DPI завершился с кодом {code}."),
                            &format!("The official DPI module exited with code {code}."),
                        ),
                    );
                }
                let footer_state = if had_error {
                    self.lv("ошибка официального модуля", "official module error")
                } else if code == -1 {
                    self.lv("проверка остановлена", "check stopped")
                } else if code == 0 {
                    self.lv("проверка завершена", "check finished")
                } else {
                    self.lv(
                        &format!("ошибка официального модуля (код {code})"),
                        &format!("official module error (code {code})"),
                    )
                };
                self.dpi_official_log_push(format!(
                    "── {} · {} ({:.1} {}) ──",
                    core::now_string(),
                    footer_state,
                    elapsed,
                    unit
                ));
                let report_file_text = self
                    .dpi_run_report_path
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok());
                let report_exists = self
                    .dpi_run_report_path
                    .as_ref()
                    .map(|p| p.is_file())
                    .unwrap_or(false);
                let source_text = match &report_file_text {
                    Some(text) => text.clone(),
                    None => self.dpi_official_log.join("\n"),
                };
                let parsed = dpi_report::parse_official_report(&source_text);
                let mut parsed_ui = parsed.clone();
                if code == -1 {
                    parsed_ui.verdict = "cancelled".into();
                }
                self.dpi_official_report = if parsed_ui.sections.is_empty() {
                    None
                } else {
                    Some(parsed_ui)
                };
                self.dpi_report = None;
                self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                self.dpi_report_header = Some(DpiReportHeader {
                    started: self.dpi_run_started_text.clone(),
                    duration_s: elapsed,
                    engine: "official".into(),
                    tests: self.dpi_run_tests_text.clone(),
                    report_path: self.dpi_run_report_path.clone(),
                });
                if !had_error && (code == 0 || code == -1 || report_exists || !parsed.sections.is_empty())
                {
                    let verdict = if code == -1 {
                        "cancelled".to_string()
                    } else if parsed.verdict.is_empty() {
                        if code == 0 {
                            "unknown".to_string()
                        } else {
                            "error".to_string()
                        }
                    } else {
                        parsed.verdict.clone()
                    };
                    let entry = dpi_report::HistoryEntry {
                        id: Self::dpi_new_history_id("official"),
                        started: self.dpi_run_started_text.clone(),
                        duration_s: elapsed,
                        engine: "official".into(),
                        tests: self.dpi_run_tests_text.clone(),
                        verdict,
                        report_path: self
                            .dpi_run_report_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().to_string()),
                        exit_code: Some(code),
                        native: None,
                        official: Some(parsed),
                    };
                    self.dpi_store_history(entry);
                } else {
                    self.dpi_autoclean_storage();
                }
            }
            Msg::DpiAutoUpdate(active) => {
                if active {
                    if !self.busy && !self.dpi_running && !self.dpi_busy {
                        self.busy = true;
                        self.busy_kind = BusyKind::Op;
                        self.busy_label = self.lv(
                            "Автообновление официального модуля DPI-детектора…",
                            "Auto-updating the official DPI detector module…",
                        );
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                        self.dpi_auto_ui_busy = true;
                    }
                } else if self.dpi_auto_ui_busy {
                    self.dpi_auto_ui_busy = false;
                    if !self.dpi_running
                        && !self.dpi_busy
                        && self.busy_kind == BusyKind::Op
                        && self.progress_stage.is_none()
                    {
                        self.busy = false;
                        self.busy_kind = BusyKind::Idle;
                        self.busy_label.clear();
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                    }
                }
            }
            Msg::DpiCheckDone { result, manual } => {
                if manual {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok(rel) => {
                        self.note_github_ok();
                        let has_update = self
                            .dpi_installed
                            .as_ref()
                            .map(|i| dpi::is_newer(&i.version, &rel.version))
                            .unwrap_or(false);
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector update check: latest={}, installed={}, update={}, manual={manual}",
                            rel.version,
                            self.dpi_installed
                                .as_ref()
                                .map(|i| i.version.as_str())
                                .unwrap_or("-"),
                            has_update
                        ));
                        self.dpi_remote = Some(rel.clone());
                        self.dpi_remote_error = None;
                        if manual {
                            let text = if has_update {
                                self.lv(
                                    &format!("Доступна новая версия DPI Detector: {}.", rel.version),
                                    &format!("New DPI Detector version available: {}.", rel.version),
                                )
                            } else {
                                self.lv(
                                    &format!("Установлена актуальная версия DPI Detector: {}.", rel.version),
                                    &format!("DPI Detector is up to date: {}.", rel.version),
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else if has_update
                            && self.settings.dpi_update_mode != "auto"
                            && self.dpi_notified_version.as_deref()
                                != Some(rel.version.as_str())
                        {
                            self.dpi_notified_version = Some(rel.version.clone());
                            let text = self.lv(
                                &format!("Доступно обновление DPI Detector: {}.", rel.version),
                                &format!("DPI Detector update available: {}.", rel.version),
                            );
                            self.notify(NoticeKind::Info, text);
                        }
                    }
                    Err(e) => {
                        if e == "github_unreachable" {
                            self.note_github_unavailable();
                        } else if manual {
                            self.note_github_ok();
                        }
                        self.dpi_remote_error = Some(e.clone());
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector update check failed: {e} (manual={manual})"
                        ));
                        if manual {
                            let msg = self.dpi_error_text(&e);
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                }
            }
            Msg::DpiInstallDone { result, auto } => {
                if !auto {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok((version, backup)) => {
                        self.dpi_present = true;
                        self.dpi_remote_error = None;
                        self.dpi_integrity = None;
                        self.dpi_notified_version = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector official module installed: version={version}, backup={}, auto={auto}",
                            backup
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into())
                        ));
                        let text = if auto {
                            self.lv(
                                &format!(
                                    "Официальный модуль DPI Detector обновлён автоматически: {version}."
                                ),
                                &format!(
                                    "Official DPI Detector module updated automatically: {version}."
                                ),
                            )
                        } else {
                            self.lv(
                                &format!("Официальный модуль DPI Detector установлен: {version}."),
                                &format!("Official DPI Detector module installed: {version}."),
                            )
                        };
                        if auto {
                            self.notify_background(NoticeKind::Success, text);
                        } else {
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_dpi_log(&format!(
                            "[{}] DPI Detector install {}: {e} (auto={auto})",
                            if cancelled { "INFO" } else { "ERROR" },
                            if cancelled { "cancelled" } else { "failed" }
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(
                            if cancelled {
                                NoticeKind::Info
                            } else {
                                NoticeKind::Error
                            },
                            msg,
                        );
                    }
                }
            }
            Msg::DpiRollbackDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(version) => {
                        self.dpi_integrity = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector module rolled back to {version}."
                        ));
                        let text = self.lv(
                            &format!("Версия официального модуля DPI Detector восстановлена: {version}."),
                            &format!("Official DPI Detector module restored: {version}."),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector rollback failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiRemoveDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(()) => {
                        self.dpi_present = false;
                        self.dpi_installed = None;
                        self.dpi_backups.clear();
                        self.dpi_integrity = None;
                        self.dpi_remote = None;
                        self.dpi_remote_error = None;
                        self.dpi_present = dpi::is_installed();
                        self.push_dpi_log("[INFO] Official DPI Detector module removed.");
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Официальный модуль DPI Detector удалён.",
                                "Official DPI Detector module removed.",
                            ),
                        );
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector removal failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiIntegrityDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok((ok, expected, actual)) => {
                        self.dpi_integrity = dpi::load_integrity().or(Some(
                            dpi::IntegrityInfo {
                                ok,
                                expected: expected.clone(),
                                actual: actual.clone(),
                                checked_at: core::now_string(),
                            },
                        ));
                        if ok {
                            self.push_dpi_log("[INFO] DPI Detector module integrity check: OK.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности официального модуля DPI Detector: без отличий.",
                                    "Official DPI Detector module integrity check: no differences.",
                                ),
                            );
                        } else {
                            self.push_dpi_log(&format!(
                                "[ERROR] DPI Detector module integrity mismatch: expected={expected}, actual={actual}"
                            ));
                            self.notify(
                                NoticeKind::Warning,
                                self.lv(
                                    "Целостность официального модуля DPI Detector нарушена. Установите его заново.",
                                    "Official DPI Detector module integrity mismatch. Reinstall it.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector integrity check failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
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
                // the notification history and no modal is shown.
                if auto {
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
        }
    }

    /// Requests a background integrity check if the automatic check is on.
    /// The scheduler picks the due timer up within a couple of seconds.
    pub(super) fn trigger_auto_integrity(&mut self) {
        if self.settings.integrity_auto {
            *self.shared.next_integrity.lock().unwrap() = Instant::now();
        }
    }

    pub(super) fn result_text(&self, kind: OpKind) -> (String, String) {
        let (title, body) = match kind {
            OpKind::Manual => (
                self.lv("Запуск стратегии", "Run strategy"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия запущена вручную. Процесс обхода (winws.exe или winws2.exe) должен работать.",
                        "The strategy was started manually. The bypass process (winws.exe or winws2.exe) should now be running."
                    ),
                    self.l(
                        "Как проверить: диспетчер задач → вкладка «Подробности» → процесс winws.exe или winws2.exe.",
                        "To verify: Task Manager → Details tab → look for winws.exe or winws2.exe."
                    )
                ),
            ),
            OpKind::Install => (
                self.lv("Установка службы", "Install service"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия установлена как служба Windows и запущена. Обход будет стартовать автоматически.",
                        "The strategy was installed as a Windows service and started. It will now run automatically."
                    ),
                    self.l(
                        "Как проверить: Win+R → services.msc → служба «zapret» в состоянии «Выполняется».",
                        "To verify: Win+R → services.msc → the «zapret» service is Running."
                    )
                ),
            ),
            OpKind::StopBypass => (
                self.lv("Остановка обхода", "Stop bypass"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Обход остановлен. Если он работал как служба Windows, служба «zapret» остановлена и удалена; драйвер WinDivert выгружен.",
                        "The bypass was stopped. If it ran as a Windows service, the «zapret» service was stopped and removed; the WinDivert driver was unloaded."
                    ),
                    self.l(
                        "Как проверить: в диспетчере задач нет процесса winws.exe или winws2.exe, а в services.msc нет запущенной службы «zapret».",
                        "To verify: Task Manager shows no winws.exe or winws2.exe process and services.msc shows no running «zapret» service."
                    )
                ),
            ),
            OpKind::Diagnostics => (
                self.lv("Диагностика", "Diagnostics"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Диагностика завершена. Полный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "Diagnostics finished. The full output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: убедитесь, что нет конфликтующих служб и процесс winws.exe или winws2.exe запускается.",
                        "To verify: ensure there are no conflicting services and winws.exe or winws2.exe can start."
                    )
                ),
            ),
            OpKind::Update => (
                self.lv("Установка zapret", "zapret install"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Файлы zapret установлены или обновлены. Активная стратегия/служба перезапущена автоматически.",
                        "The zapret files were installed or updated. The active strategy/service was restarted automatically."
                    ),
                    self.l(
                        "Как проверить: закройте это окно — версия в заголовке и статус обновятся, а файлы появятся в папке zapret.",
                        "To verify: close this window — the version in the title bar and the status refresh, and the files appear in the zapret folder."
                    )
                ),
            ),
            OpKind::Menu => (
                self.lv("Операция", "Operation"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Операция выполнена. Подробный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "The operation finished. The detailed output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: откройте вкладку «Главное» — статус обновится автоматически.",
                        "To verify: open the Overview tab — the status refreshes automatically."
                    )
                ),
            ),
        };
        (title, body)
    }

    /// Human-readable diagnostics result: the detected problems with concrete
    /// remediation steps plus only the check results reported by `service.bat`
    /// (no raw log dump).
    pub(super) fn diagnostics_body(&self, raw: &str, code: i32) -> String {
        const CHECKS: [(&str, &str, &str); 19] = [
            (
                "Base Filtering Engine is not running",
                "Запустите службу «Base Filtering Engine»: Win+R → services.msc → найдите «Base Filtering Engine» → Запустить.",
                "Start the \"Base Filtering Engine\" service: Win+R → services.msc → find \"Base Filtering Engine\" → Start.",
            ),
            (
                "System proxy is enabled",
                "Отключите системный прокси: Параметры → Сеть и Интернет → Прокси → Выкл.",
                "Disable the system proxy: Settings → Network & Internet → Proxy → Off.",
            ),
            (
                "Failed to enable TCP timestamps",
                "Включите TCP timestamps вручную: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
                "Enable TCP timestamps manually: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
            ),
            (
                "Adguard process found",
                "Закройте или удалите Adguard — он может мешать Discord.",
                "Close or uninstall Adguard — it can interfere with Discord.",
            ),
            (
                "Killer services found",
                "Отключите или удалите службы Killer.",
                "Disable or uninstall the Killer services.",
            ),
            (
                "Intel Connectivity Network Service found",
                "Отключите службу «Intel Connectivity Network Service».",
                "Disable the \"Intel Connectivity Network Service\".",
            ),
            (
                "Check Point services found",
                "Удалите Check Point.",
                "Uninstall Check Point.",
            ),
            (
                "SmartByte services found",
                "Отключите SmartByte: Win+R → services.msc → SmartByte → Отключить.",
                "Disable SmartByte: Win+R → services.msc → SmartByte → Disable.",
            ),
            (
                "Cyrillic characters",
                "Переместите zapret в папку без кириллицы, например C:\\zapret.",
                "Move zapret to a folder without Cyrillic characters, e.g. C:\\zapret.",
            ),
            (
                "OneDrive folder",
                "Переместите zapret из папки OneDrive.",
                "Move zapret out of the OneDrive folder.",
            ),
            (
                "WinDivert64.sys file NOT found",
                "Файл WinDivert64.sys отсутствует в папке bin — переустановите zapret.",
                "The WinDivert64.sys file is missing from the bin folder — reinstall zapret.",
            ),
            (
                "VPN services found",
                "Отключите все VPN.",
                "Disable all VPNs.",
            ),
            (
                "configured secure DNS",
                "Настройте безопасный DNS в браузере или в настройках Windows.",
                "Configure secure DNS in your browser or in Windows settings.",
            ),
            (
                "hosts file contains entries",
                "Удалите записи youtube.com / youtu.be из файла hosts.",
                "Remove youtube.com / youtu.be entries from the hosts file.",
            ),
            (
                "Failed to delete WinDivert",
                "Удалите службу WinDivert вручную: Win+R → cmd → sc delete WinDivert.",
                "Remove the WinDivert service manually: Win+R → cmd → sc delete WinDivert.",
            ),
            (
                "Conflicting bypass services",
                "Удалите конфликтующие службы обхода.",
                "Remove the conflicting bypass services.",
            ),
            (
                "Unable to close ",
                "Закройте Discord вручную и повторите очистку кэша.",
                "Close Discord manually and repeat the cache cleanup.",
            ),
            (
                "Failed to remove service",
                "Не удалось удалить конфликтующую службу вручную: Win+R → cmd → sc delete <имя службы>.",
                "Could not remove the conflicting service manually: Win+R → cmd → sc delete <service name>.",
            ),
            (
                "Discord installations were not found",
                "Discord не обнаружен — очистка кэша не требуется.",
                "Discord was not found — no cache cleanup is needed.",
            ),
        ];

        let ru = self.settings.lang == "ru";
        let lower = raw.to_lowercase();
        let mut fixes: Vec<String> = Vec::new();
        let push_fix = |fixes: &mut Vec<String>, text: &str| {
            if !fixes.iter().any(|x| x == text) {
                fixes.push(text.to_string());
            }
        };
        for (kw, r, e) in CHECKS.iter() {
            let key = kw.to_lowercase();
            if !lower.contains(&key) {
                continue;
            }
            // The script may report an issue and then resolve it later (for
            // example, WinDivert is removed after conflicting services or the
            // conflicting services are removed by the user's "Yes" answer).
            if key == "failed to delete windivert" && lower.contains("windivert successfully") {
                continue;
            }
            if key == "conflicting bypass services"
                && lower.contains("successfully removed service")
                && !lower.contains("failed to remove service")
            {
                continue;
            }
            push_fix(&mut fixes, if ru { r } else { e });
        }
        // Cache deletion uses variable paths, so match it separately from the
        // WinDivert-specific "Failed to delete WinDivert" check above.
        if lower
            .lines()
            .any(|l| l.contains("failed to delete") && !l.contains("windivert"))
        {
            push_fix(
                &mut fixes,
                if ru {
                    "Не удалось удалить файлы кэша Discord. Закройте Discord вручную и повторите."
                } else {
                    "Could not delete the Discord cache files. Close Discord manually and repeat."
                },
            );
        }

        let mut body = String::new();
        if code != 0 {
            body.push_str(self.l(
                "Проверку не удалось завершить. Подробности — в разделе «Настройки zapret → Журнал zapret».",
                "The check could not be completed. See “zapret settings → zapret log” for details.",
            ));
        }
        if !fixes.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(self.l(
                "Замечания и рекомендации:",
                "Notes and recommendations:",
            ));
            for fix in fixes {
                body.push_str("\n\n• ");
                body.push_str(&fix);
            }
        } else if code == 0 {
            body.push_str(self.l(
                "Проблем не обнаружено. Все проверки пройдены.",
                "No problems found. All checks passed.",
            ));
        }
        body
    }

    /// Extra diagnostics built into ZapretDeck (beyond service.bat):
    /// bypass/service/driver state, WinDivert hiding, driver files, saved
    /// integrity result and administrator rights.
    pub(super) fn diagnostics_extra_body(&self) -> String {
        let ru = self.settings.lang == "ru";
        let st = &self.status;
        let hidden_active = self.settings.hide_windivert
            && self.env.valid()
            && core::hide_state(&self.env) == core::HideState::Hidden;
        let bypass = if st.service == "running" {
            self.l("работает (служба «zapret»)", "running (service «zapret»)")
                .to_string()
        } else if st.winws {
            self.l("работает (вручную)", "running (manually)").to_string()
        } else {
            self.l("остановлен", "stopped").to_string()
        };
        let strategy = match st.strategy.as_ref().filter(|s| !s.trim().is_empty()) {
            Some(name) if st.service == "running" || st.winws => {
                if ru {
                    format!("запущена: {name}")
                } else {
                    format!("running: {name}")
                }
            }
            Some(name) => {
                if ru {
                    format!("последняя: {name}")
                } else {
                    format!("last: {name}")
                }
            }
            None => self.l("не выбрана", "not selected").to_string(),
        };
        let service = state_label(ru, &st.service);
        let driver = driver_label(ru, &st.driver, hidden_active);
        let hide_state = if !self.env.valid() {
            self.l("файлы zapret не найдены", "zapret files not found")
                .to_string()
        } else {
            match (self.settings.hide_windivert, core::hide_state(&self.env)) {
                (false, core::HideState::Normal) => {
                    self.l("выключено", "disabled").to_string()
                }
                (true, core::HideState::Hidden) => self
                    .l(
                        "включено, скрытые файлы на месте",
                        "enabled, hidden files are in place",
                    )
                    .to_string(),
                (false, core::HideState::Hidden) => self
                    .l(
                        "выключено, но обнаружены скрытые файлы",
                        "disabled, but hidden files were found",
                    )
                    .to_string(),
                (true, core::HideState::Normal) => self
                    .l(
                        "включено, но используются официальные файлы",
                        "enabled, but official files are in use",
                    )
                    .to_string(),
                (false, core::HideState::Unknown) => self
                    .l(
                        "выключено (файлы WinDivert не найдены или неполные)",
                        "disabled (WinDivert files are missing or incomplete)",
                    )
                    .to_string(),
                (true, core::HideState::Unknown) => self
                    .l(
                        "включено (состояние файлов WinDivert не определено)",
                        "enabled (WinDivert file state is unknown)",
                    )
                    .to_string(),
            }
        };
        let has_win_sys = self.env.bin().join("WinDivert64.sys").is_file();
        let has_monkey = self.env.bin().join("Monkey64.sys").is_file();
        let driver_files = if ru {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "есть" } else { "нет" },
                if has_monkey { "есть" } else { "нет" }
            )
        } else {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "present" } else { "missing" },
                if has_monkey { "present" } else { "missing" }
            )
        };
        let integrity = if let Some(report) = &self.integrity {
            if report.has_issues() {
                if ru {
                    format!(
                        "отличия: {} (проверено {})",
                        report.critical_count(),
                        report.checked_at
                    )
                } else {
                    format!(
                        "differences: {} (checked {})",
                        report.critical_count(),
                        report.checked_at
                    )
                }
            } else {
                self.l("без отличий", "no differences").to_string()
                    + &format!(" ({})", report.checked_at)
            }
        } else if self.integrity_error {
            self.l("ошибка проверки", "check failed").to_string()
        } else {
            self.l("не проверялась", "not checked").to_string()
        };
        let admin = if self.is_admin {
            self.l("да", "yes")
        } else {
            self.l("нет", "no")
        };
        let lines = [
            format!("{}: {}", self.lv("Обход", "Bypass"), bypass),
            format!("{}: {}", self.lv("Стратегия", "Strategy"), strategy),
            format!(
                "{}: {}",
                self.lv("Служба «zapret»", "Service «zapret»"),
                service
            ),
            format!(
                "{}: {}",
                self.lv("Драйвер «WinDivert»", "Driver «WinDivert»"),
                driver
            ),
            format!(
                "{}: {}",
                self.lv("Скрытие WinDivert", "WinDivert hiding"),
                hide_state
            ),
            format!("{}: {}", self.lv("Файлы драйвера", "Driver files"), driver_files),
            format!("{}: {}", self.lv("Целостность файлов", "File integrity"), integrity),
            format!("{}: {}", self.lv("Права администратора", "Administrator rights"), admin),
        ];
        let mut out = self
            .lv(
                "Дополнительная диагностика ZapretDeck:",
                "Additional ZapretDeck diagnostics:",
            )
            .to_string();
        for line in lines {
            out.push_str("\n\n• ");
            out.push_str(&line);
        }
        out
    }

    pub(super) fn tick_timers(&mut self, ctx: &egui::Context) {
        if self
            .toast
            .as_ref()
            .map_or(false, |(_, t)| t.elapsed() > Duration::from_secs(6))
        {
            self.pop_toast_queue();
        }
        if (self.toast.is_some() || !self.toast_queue.is_empty())
            && tray::main_window_visible()
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        if let Some(at) = self.hide_at {
            let now = Instant::now();
            if now >= at {
                self.hide_at = None;
                tray::hide_main_window();
            } else if tray::main_window_visible() {
                ctx.request_repaint_after(at - now);
            }
        }

        // Remember when the current busy operation started so the progress
        // bar can wait a moment before appearing (no flicker on quick actions).
        if self.busy {
            if self.busy_started.is_none() {
                self.busy_started = Some(Instant::now());
            }
        } else {
            self.busy_started = None;
            self.progress_indeterminate = false;
        }
        // Smoothly chase the real progress value so the bar does not jump on
        // every config/file boundary, and keep repainting for the pulse.
        if let Some(target) = self.progress {
            if self.progress_indeterminate {
                self.progress_view = 0.0;
            } else {
                let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
                let k = 1.0 - (-14.0 * dt).exp();
                self.progress_view += (target - self.progress_view) * k;
                if (target - self.progress_view).abs() < 0.001 {
                    self.progress_view = target;
                }
            }
            if tray::main_window_visible() {
                ctx.request_repaint();
            }
        } else {
            self.progress_view = 0.0;
        }
        if self.busy && tray::main_window_visible() {
            ctx.request_repaint();
        }

        // Manual/UI check in auto mode downloaded a verified update: install
        // it when the user is idle or the window is hidden in the tray.
        if self.manager_update_state == ManagerUpdateState::Ready
            && self.manager_auto
            && self.settings.manager_update_mode == "auto"
            && !self.quitting
        {
            let hidden = !tray::main_window_visible();
            let idle = self.last_user_input.elapsed().as_secs() >= 180;
            if (hidden || idle) && self.manager_update_can_apply() {
                self.begin_manager_apply(true);
            }
        }

        // Persist window size changes (never the maximized size).
        if !self.maximized {
            let size = ctx.screen_rect().size();
            if (size.x - self.settings.window_w).abs() > 1.0
                || (size.y - self.settings.window_h).abs() > 1.0
            {
                self.settings.window_w = size.x;
                self.settings.window_h = size.y;
                self.save_settings();
            }
        }
    }
}
