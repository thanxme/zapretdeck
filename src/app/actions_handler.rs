//! User action dispatcher and command execution helpers.
//!
//! Translates `Action` values from buttons/pages into background jobs or modal
//! commands, updates status asynchronously, and runs strategy/service commands.
use super::*;
use crate::{core, dpi, tgproxy, tray};

impl App {
    // ===================== actions =====================
    pub(super) fn apply_action(&mut self, action: Action) {
        match action {
            Action::Diagnostics => {
                self.spawn(
                    self.lv("Диагностика", "Diagnostics"),
                    OpKind::Diagnostics,
                    |env, tx, cancel| {
                        let mut raw = String::new();
                        let ask_conflicts =
                            make_diag_ask(tx.clone(), cancel.clone(), DiagAskKind::Conflicts);
                        let ask_cache =
                            make_diag_ask(tx.clone(), cancel.clone(), DiagAskKind::Cache);
                        let code = {
                            let mut log = |s: &str| {
                                raw.push_str(s);
                                raw.push('\n');
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            core::diagnostics(
                                &env,
                                &mut log,
                                &cancel,
                                ask_conflicts,
                                ask_cache,
                            )
                        };
                        let _ = tx.send(Msg::DiagRaw(raw));
                        let _ = tx.send(Msg::OpDone {
                            label: "Diagnostics".into(),
                            code,
                            kind: OpKind::Diagnostics,
                        });
                    },
                );
            }
            Action::StopBypass => {
                let st = core::read_status(&self.env);
                if !(st.winws || st.service != "not_installed") {
                    self.notify(
                        NoticeKind::Info,
                        self.lv(
                            "Обход не запущен: ни вручную, ни службой. Останавливать нечего.",
                            "The bypass is not running, either manually or as a service. There is nothing to stop.",
                        ),
                    );
                    return;
                }
                let ru = self.settings.lang == "ru";
                let had_service = st.service != "not_installed";
                self.stop_bypass_had_service = had_service;
                self.spawn(
                    self.lv("Остановка обхода", "Stopping bypass"),
                    OpKind::StopBypass,
                    move |env, tx, cancel| {
                        let code = {
                            let mut log = |s: &str| {
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            core::stop_bypass(&env, &mut log, &cancel)
                        };
                        let st = core::read_status(&env);
                        let stopped = !st.winws && st.service == "not_installed";
                        let _ = tx.send(Msg::OpDone {
                            label: "Stop bypass".into(),
                            code,
                            kind: OpKind::StopBypass,
                        });
                        // While the window is hidden the UI update loop is
                        // paused, so raise the Windows notification here.
                        let (_, text) = stop_bypass_result(ru, code, stopped, had_service);
                        tray::balloon_if_hidden("ZapretDeck", &text);
                    },
                );
            }
            Action::CheckUpdates => {
                if self.busy || self.shared.testing.load(Ordering::SeqCst) {
                    return;
                }
                if !self.env.valid() {
                    self.show_missing_offer();
                    return;
                }
                self.update_state = UpdateState::Checking;
                self.spawn(
                    self.lv("Проверка обновлений", "Checking updates"),
                    OpKind::Menu,
                    |env, tx, _cancel| {
                        let local = core::local_version(&env);
                        let remote = core::remote_version();
                        let github_offline =
                            matches!(&remote, Err(core::NetError::GithubUnavailable));
                        let _ = tx.send(Msg::UpdateCheck {
                            local,
                            remote: remote.ok(),
                            interactive: true,
                            github_offline,
                        });
                    },
                );
            }
            Action::UpdateIpset => self.update_list_action(false),
            Action::UpdateHosts => self.hosts_update_action(),
            Action::FileCheck => {
                self.integrity_dialog_open = false;
                if self.busy || self.shared.testing.load(Ordering::SeqCst) {
                    return;
                }
                self.progress = Some(0.0);
                self.progress_view = 0.0;
                self.progress_stage = Some(ProgressStage::Integrity(ModulePhase::CheckUpdate));
                self.progress_indeterminate = true;
                self.busy_started = Some(Instant::now());
                self.spawn(
                    self.lv("Проверка файлов", "Checking files"),
                    OpKind::Menu,
                    |env, tx, cancel| {
                        let res = {
                            let mut log = |s: &str| {
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            let mut progress = |token: &'static str, frac: Option<f32>| {
                                send_integrity_progress(&tx, token, frac);
                            };
                            core::check_files_with_progress(
                                &env,
                                &mut log,
                                &cancel,
                                &mut progress,
                            )
                        };
                        let _ = tx.send(Msg::FileCheck(res));
                    },
                );
            }
            Action::RunManual(name) => self.run_manual(name),
            Action::Install(name) => self.install_service(name),
            Action::TestAll => self.user_start_test(TestMode::All),
            Action::TestStandard => self.user_start_test(TestMode::Standard),
            Action::TestDpi => self.user_start_test(TestMode::Dpi),
            Action::StopTest => self.stop_test(),
            Action::OpenResultsFolder => {
                let dir = self.results_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
                self.refresh_results();
            }
            Action::ClearResults => self.open_clear_results(),
            Action::UpdateHistory => self.open_update_history(),
            Action::OpenChangelog => {
                self.changelog_open = true;
            }
            Action::ManagerCheck => self.start_manager_check(true),
            Action::ManagerInstall => {
                let state = self.manager_update_state;
                if let Some(rel) = self.manager_remote.clone() {
                    let notes = rel.notes.trim();
                    let notes_block = if notes.is_empty() {
                        String::new()
                    } else {
                        format!("\n\n{}", notes)
                    };
                    let (title, body, cmd_label, cmd) =
                        if state == ManagerUpdateState::Ready {
                            (
                                self.lv(
                                    &format!(
                                        "Установить ZapretDeck v{}?",
                                        rel.version
                                    ),
                                    &format!("Install ZapretDeck v{}?", rel.version),
                                ),
                                self.lv(
                                    &format!(
                                        "Приложение закроется, заменит ZapretDeck.exe на версию v{} и автоматически запустится снова. Текущая версия будет сохранена в резервных копиях, если включено резервное копирование.{notes_block}",
                                        rel.version
                                    ),
                                    &format!(
                                        "The app will close, replace ZapretDeck.exe with v{} and start again automatically. The current version will be saved as a backup when backup creation is enabled.{notes_block}",
                                        rel.version
                                    ),
                                ),
                                self.lv("Установить и перезапустить", "Install and restart"),
                                ModalCmd::ManagerApplyNow,
                            )
                        } else if state == ManagerUpdateState::Available {
                            (
                                self.lv(
                                    &format!(
                                        "Скачать и установить ZapretDeck v{}?",
                                        rel.version
                                    ),
                                    &format!(
                                        "Download and install ZapretDeck v{}?",
                                        rel.version
                                    ),
                                ),
                                self.lv(
                                    &format!(
                                        "Обновление будет скачано с GitHub, проверено по SHA-256, установлено с резервной копией; приложение автоматически закроется и запустится снова в версии v{}.{notes_block}",
                                        rel.version
                                    ),
                                    &format!(
                                        "The update will be downloaded from GitHub, verified by SHA-256 and installed with a backup; the app will close and start again automatically as v{}.{notes_block}",
                                        rel.version
                                    ),
                                ),
                                self.lv("Скачать и установить", "Download and install"),
                                ModalCmd::ManagerDownloadApply,
                            )
                        } else {
                            (String::new(), String::new(), String::new(), ModalCmd::Close)
                        };
                    if !title.is_empty() {
                        self.modal = Some(Modal {
                            title,
                            body,
                            cmds: vec![
                                (cmd_label, cmd),
                                (
                                    self.lv("Все изменения", "Full changelog").to_string(),
                                    ModalCmd::OpenChangelog,
                                ),
                                (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                            ],
                        });
                    }
                } else if !matches!(
                    state,
                    ManagerUpdateState::Checking | ManagerUpdateState::Downloading
                ) {
                    self.start_manager_check(true);
                }
            }
            Action::ManagerRestoreBackup => self.open_manager_restore_dialog(),
            Action::ManagerHistory => self.open_manager_history(),
            Action::OpenLogsFolder => {
                let dir = core::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
            }
            Action::OpenZapretFolder => {
                if self.env.base.is_dir() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&self.env.base)
                        .spawn();
                }
            }
            Action::ClearLog => {
                self.log.clear();
                self.log_gen = self.log_gen.wrapping_add(1);
                core::clear_app_logs();
            }
            Action::ClearZapretLog => {
                self.zapret_log.clear();
                self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
                core::clear_zapret_logs();
            }
            Action::OpenTgProxyLogFolder => {
                if self.settings.tgproxy_engine == "official" {
                    let dir = tgproxy::official_log_dir();
                    if dir.is_dir() {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(&dir)
                            .spawn();
                    } else {
                        self.notify(
                            NoticeKind::Info,
                            self.lv(
                                "Журнал официального клиента ещё не создан.",
                                "The official client log has not been created yet.",
                            ),
                        );
                    }
                } else {
                    let dir = core::logs_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&dir)
                        .spawn();
                }
            }
            Action::ClearTgProxyLog => {
                if self.settings.tgproxy_engine == "official" {
                    match tgproxy::clear_official_log() {
                        Ok(()) => {
                            self.tg_official_log.clear();
                            self.notify_quiet(
                                NoticeKind::Success,
                                self.lv(
                                    "Журнал официального клиента очищен.",
                                    "The official client log was cleared.",
                                ),
                            );
                        }
                        Err(_) => {
                            self.notify(
                                NoticeKind::Warning,
                                self.lv(
                                    "Не удалось очистить журнал официального клиента. Возможно, он запущен — остановите его и повторите.",
                                    "Could not clear the official client log. It may be running — stop it and try again.",
                                ),
                            );
                        }
                    }
                } else {
                    self.tg_log.clear();
                    self.tg_log_gen = self.tg_log_gen.wrapping_add(1);
                    core::clear_tgproxy_logs();
                    self.notify_quiet(
                        NoticeKind::Success,
                        self.lv(
                            "Журнал Telegram-прокси очищен.",
                            "Telegram proxy log cleared.",
                        ),
                    );
                }
            }
            Action::ReinstallZapret => self.open_reinstall_confirm(),
            Action::ResetIntegrityExclusions => {
                let count = self.settings.integrity_excluded.len();
                if count > 0 {
                    self.settings.integrity_excluded.clear();
                    self.save_settings();
                    self.push_zapret_log(&format!(
                        "[INFO] Cleared {count} integrity exclusion(s)."
                    ));
                    self.notify_quiet(
                        NoticeKind::Success,
                        self.lv(
                            "Исключения проверки целостности сброшены.",
                            "Integrity check exclusions cleared.",
                        )
                        .to_string(),
                    );
                    self.trigger_auto_integrity();
                }
            }
            Action::ResetSettings => {
                self.modal_check = None;
                self.modal_check_warn = false;
                self.modal = Some(Modal {
                    title: self.lv("Сбросить настройки?", "Reset settings?"),
                    body: self
                        .lv(
                            "Будут удалены настройки, уведомления, история обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов на диске, временные файлы и папки подготовки обновлений, созданные приложением. Сохранение журнала на диск снова будет выключено. Автозапуск будет отключён. Бэкапы и ярлык на рабочем столе не удаляются. Файлы zapret не затрагиваются.\n\nПосле сброса приложение перезапустится со значениями по умолчанию.",
                            "The app settings, notifications, update history, test journal, the zapret and application logs together with their log files on disk, temporary files and update staging folders created by the application will be deleted. Saving the log to disk will be turned off again. Autostart will be disabled. Backups and the desktop shortcut are not removed. The zapret files are not touched.\n\nAfter the reset the application restarts with the default settings.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Сбросить и перезапустить", "Reset and restart")
                                .to_string(),
                            ModalCmd::ResetSettings,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DeleteAppData => {
                self.modal_check = Some((
                    self.lv(
                        "Удалить также бэкапы и ярлык с рабочего стола",
                        "Also delete backups and the desktop shortcut",
                    )
                    .to_string(),
                    false,
                ));
                self.modal_check_warn = false;
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить данные приложения?", "Delete application data?")
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены настройки, уведомления, история обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов на диске, временные файлы и папки подготовки обновлений, созданные приложением. Автозапуск будет отключён. Файлы zapret не затрагиваются.\n\nПриложение закроется и больше не будет сохранять настройки. Чтобы полностью удалить приложение, удалите папку zapret вручную.",
                            "The app settings, notifications, update history, test journal, the zapret and application logs together with their log files on disk, temporary files and update staging folders created by the application will be deleted. Autostart will be disabled. The zapret files are not touched.\n\nThe application will close and will not save settings again. To remove the application completely, delete the zapret folder manually.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить и закрыть", "Delete and close").to_string(),
                            ModalCmd::DeleteAppData,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::Navigate(t) => self.navigate_to_tab(t),
            Action::CreateShortcut => {
                if core::create_desktop_shortcut() {
                    self.modal = Some(Modal {
                        title: self.lv("Ярлык на рабочем столе", "Desktop shortcut"),
                        body: self.lv(
                            "Ярлык создан.\n\nКак проверить: сверните окно — на рабочем столе появится «ZapretDeck».",
                            "Shortcut created.\n\nTo verify: minimize the window — «ZapretDeck» now appears on the desktop.",
                        ),
                        cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                    });
                } else {
                    self.modal = Some(Modal {
                        title: self.lv("Ярлык на рабочем столе", "Desktop shortcut"),
                        body: self.lv(
                            "Не удалось создать ярлык.",
                            "Could not create the shortcut.",
                        ),
                        cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                    });
                }
            }
            Action::RestoreBackup => {
                self.modal_check = None;
                self.modal_check_warn = false;
                self.backup_dialog = Some(core::list_backups(&self.env));
            }
            Action::DpiRun => self.dpi_start_run(),
            Action::DpiStop => self.dpi_stop_run(),
            Action::DpiOpenRepo => {
                if !dpi::open_url(dpi::REPO_URL) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку GitHub.",
                            "Could not open the GitHub link.",
                        ),
                    );
                }
            }
            Action::DpiOpenFolder => {
                let dir = dpi::reports_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
            }
            Action::DpiCheckUpdate => self.dpi_spawn_check_update(),
            Action::DpiInstallLatest => self.dpi_spawn_install(),
            Action::DpiRemove => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить официальный модуль?", "Remove the official module?")
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены официальный модуль Runnin4ik/dpi-detector, его резервные версии и сведения об установке из %APPDATA%\\ZapretDeck\\dpidetector. Отчёты в папке reports сохранятся. Нативный движок продолжит работать; файлы zapret и настройки Telegram-прокси не затрагиваются.",
                            "The official Runnin4ik/dpi-detector module, its backups and installation metadata in %APPDATA%\\ZapretDeck\\dpidetector will be removed. Reports in the reports folder are kept. The native engine will keep working; zapret files and Telegram proxy settings are not touched.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить модуль", "Remove module").to_string(),
                            ModalCmd::DpiRemoveConfirm,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiClearLog => {
                self.dpi_log.clear();
                self.dpi_log_gen = self.dpi_log_gen.wrapping_add(1);
                self.dpi_official_log.clear();
                self.dpi_official_log_gen = self.dpi_official_log_gen.wrapping_add(1);
                core::clear_dpi_logs();
                self.dpi_stage.clear();
                self.dpi_progress = None;
            }
            Action::DpiClearResults => {
                self.dpi_clear_current_result();
            }
            Action::DpiClearReports => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Очистить отчёты и историю?",
                            "Clear reports and history?",
                        )
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены все сохранённые отчёты DPI-детектора в %APPDATA%\\ZapretDeck\\dpidetector\\reports и история проверок в папке history. Текущие результаты на экране тоже будут очищены. Файлы zapret, официальный модуль и его резервные копии не затрагиваются.",
                            "All saved DPI detector reports in %APPDATA%\\ZapretDeck\\dpidetector\\reports and the check history in the history folder will be deleted. The current results on screen will also be cleared. zapret files, the official module and its backups are not affected.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Очистить отчёты", "Clear reports").to_string(),
                            ModalCmd::DpiClearReportsConfirm,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiSelectHistory(id) => {
                self.dpi_history_filter.clear();
                self.dpi_select_history(&id);
            }
            Action::DpiOpenLastReport => {
                self.dpi_open_last_report();
            }
            Action::DpiOpenModule => {
                self.open_dpi_module_modal();
            }
            Action::DpiCheckIntegrity => self.dpi_spawn_integrity(),
            Action::DpiDeleteBackup(path) => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить резервную копию?", "Delete backup copy?")
                        .to_string(),
                    body: self
                        .lv(
                            &format!(
                                "Резервная копия {name} будет удалена. Текущая версия официального модуля не изменится."
                            ),
                            &format!(
                                "Backup copy {name} will be deleted. The current official module version will not change."
                            ),
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить", "Delete").to_string(),
                            ModalCmd::DpiDeleteBackupConfirm(path),
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiRollback(path) => {
                self.dpi_spawn_rollback(path);
            }
            Action::TgProxyDownload => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Установка tg-ws-proxy", "Install tg-ws-proxy")
                        .to_string(),
                    body: self
                        .lv(
                            "Будет скачан компонент tg-ws-proxy (github.com/Flowseal/tg-ws-proxy, лицензия MIT) — последний релиз TgWsProxy_windows.exe для Windows 10+ x64.\n\nФайл сохраняется в %APPDATA%\\ZapretDeck\\tgws, проверяется SHA-256 из релиза GitHub и может быть удалён в любой момент.\n\nПредупреждение: это сторонний компонент, и его обновление может привести к несовместимости или поломке. Перед каждым обновлением сохраняется предыдущая версия, которую можно вернуть в разделе «Официальный клиент».",
                            "The tg-ws-proxy component (github.com/Flowseal/tg-ws-proxy, MIT license) will be downloaded — the latest TgWsProxy_windows.exe release for Windows 10+ x64.\n\nThe file is stored in %APPDATA%\\ZapretDeck\\tgws, verified against the GitHub release SHA-256 and can be removed at any time.\n\nWarning: this is a third-party component and its update may cause incompatibility or breakage. The previous version is saved before every update and can be restored in “Official client”.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Скачать и установить", "Download and install"),
                            ModalCmd::TgProxyDownloadConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyStart => {
                if !self.tgproxy_save_form(false) {
                    self.request_nav_scroll("tgproxy_settings");
                    return;
                }
                if self.settings.tgproxy_engine == "native" {
                    match self.tgproxy_native_start() {
                        Ok(()) => {
                            self.push_tg_log("[INFO] Native Telegram proxy started.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Нативный движок Telegram-прокси запущен.",
                                    "The native Telegram proxy engine is running.",
                                ),
                            );
                        }
                        Err(e) => {
                            let msg = self.tgproxy_native_error_text(&e);
                            self.push_tg_log(&format!("[ERROR] Native Telegram proxy start failed: {e}"));
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                } else {
                    if !self.tg_present {
                        return;
                    }
                    self.tgproxy_spawn_action(TgProxyAction::Start);
                }
            }
            Action::TgProxyStop => {
                if self.settings.tgproxy_engine == "native" {
                    let was = self.tgproxy_stop_native();
                    self.tgproxy_refresh_state();
                    if was {
                        self.push_tg_log("[INFO] Native Telegram proxy stopped.");
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Нативный движок Telegram-прокси остановлен.",
                                "The native Telegram proxy engine is stopped.",
                            ),
                        );
                    }
                } else {
                    self.tgproxy_spawn_action(TgProxyAction::Stop);
                }
            }
            Action::TgProxyRestart => {
                if !self.tgproxy_save_form(false) {
                    self.request_nav_scroll("tgproxy_settings");
                    return;
                }
                if self.settings.tgproxy_engine == "native" {
                    self.tgproxy_stop_native();
                    match self.tgproxy_native_start() {
                        Ok(()) => {
                            self.push_tg_log("[INFO] Native Telegram proxy restarted.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Нативный движок Telegram-прокси перезапущен.",
                                    "The native Telegram proxy engine was restarted.",
                                ),
                            );
                        }
                        Err(e) => {
                            let msg = self.tgproxy_native_error_text(&e);
                            self.push_tg_log(&format!(
                                "[ERROR] Native Telegram proxy restart failed: {e}"
                            ));
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                } else {
                    if !self.tg_present {
                        return;
                    }
                    self.tgproxy_spawn_action(TgProxyAction::Restart);
                }
            }
            Action::TgProxySave => {
                self.tgproxy_apply_basic_form();
            }
            Action::TgProxyApplyAdvanced => {
                self.tgproxy_apply_advanced_form();
            }
            Action::TgProxyOpenModule => {
                self.open_tgproxy_module_modal();
            }
            Action::TgProxyOpenLink => {
                let link = self.tgproxy_current_link();
                if !tgproxy::open_url(&link) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку Telegram. Скопируйте её вручную.",
                            "Could not open the Telegram link. Copy it manually.",
                        ),
                    );
                } else {
                    // The user has been sent the current link; allow a fresh
                    // warning if handshake failures continue afterwards.
                    self.tg_handshake_warned = false;
                }
            }
            Action::TgProxyCopyLink => {
                let link = self.tgproxy_current_link();
                if tgproxy::copy_to_clipboard(&link) {
                    self.tg_handshake_warned = false;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Ссылка tg://proxy скопирована в буфер обмена.",
                            "The tg://proxy link was copied to the clipboard.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось скопировать ссылку в буфер обмена.",
                            "Could not copy the link to the clipboard.",
                        ),
                    );
                }
            }
            Action::TgProxyOpenReleases => {
                if !tgproxy::open_url(tgproxy::RELEASES_URL) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку в браузере.",
                            "Could not open the link in the browser.",
                        ),
                    );
                }
            }
            Action::TgProxyCheckUpdate => {
                if !self.tg_present {
                    return;
                }
                let label = self.lv(
                    "Проверка обновлений tg-ws-proxy…",
                    "Checking tg-ws-proxy updates…",
                );
                if !self.tgproxy_begin_busy(&label) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let result = tgproxy::fetch_latest();
                    let _ = tx.send(Msg::TgProxyChecked {
                        result,
                        manual: true,
                    });
                });
            }
            Action::TgProxyUpdate => {
                let Some(release) = self.tg_remote.clone() else {
                    return;
                };
                let installed = self
                    .tg_installed
                    .as_ref()
                    .map(|i| i.version.clone())
                    .unwrap_or_default();
                if !tgproxy::is_newer(&installed, &release.version) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Обновление tg-ws-proxy", "Update tg-ws-proxy")
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Установить версию tg-ws-proxy {}?\n\nПеред обновлением текущая версия {} сохраняется в резервные. Скачанный файл будет проверен по SHA-256 из релиза GitHub. Если новая версия не запустится или не устроит, можно вернуть предыдущую версию в разделе «Официальный клиент».\n\nПредупреждение: обновление стороннего компонента может привести к несовместимости или поломке.",
                            release.version,
                            if installed.is_empty() { "?" } else { &installed }
                        )
                    } else {
                        format!(
                            "Install tg-ws-proxy {}?\n\nThe current version {} is saved as a backup first. The downloaded file is verified against the GitHub release SHA-256. If the new version fails to start or does not suit you, restore the previous version in “Official client”.\n\nWarning: updating the third-party component may cause incompatibility or breakage.",
                            release.version,
                            if installed.is_empty() { "?" } else { &installed }
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Обновить", "Update"),
                            ModalCmd::TgProxyUpdateConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyCheckIntegrity => {
                if !self.tg_present {
                    return;
                }
                let label = self.lv(
                    "Проверка целостности tg-ws-proxy…",
                    "Checking tg-ws-proxy integrity…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Integrity),
                ) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result = tgproxy::check_integrity_with_progress(&mut progress);
                    let _ = tx.send(Msg::TgProxyIntegrityDone(result));
                });
            }
            Action::TgProxyRestore(path) => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let label = self.lv(
                    "Восстановление версии tg-ws-proxy…",
                    "Restoring tg-ws-proxy version…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Rollback),
                ) {
                    return;
                }
                let lang = self.settings.lang.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result =
                        tgproxy::rollback_to_backup_with_progress(&path, &lang, &mut progress);
                    let _ = tx.send(Msg::TgProxyRollbackDone(result));
                });
            }
            Action::TgProxyDeleteBackup(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить резервную копию?", "Delete backup copy?")
                        .to_string(),
                    body: self
                        .lv(
                            &format!(
                                "Резервная копия {name} будет удалена. Текущая версия официального клиента не изменится."
                            ),
                            &format!(
                                "Backup copy {name} will be deleted. The current official client version will not change."
                            ),
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить", "Delete").to_string(),
                            ModalCmd::TgProxyDeleteBackupConfirm(path),
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRemove => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Удаление официального клиента", "Remove official client")
                        .to_string(),
                    body: self
                        .lv(
                            "Удалить официальный клиент tg-ws-proxy вместе с резервными версиями, журналом и отчётом целостности из %APPDATA%\\ZapretDeck\\tgws?\n\nЕсли запущен управляемый официальный клиент, он будет остановлен. Общие настройки Telegram-прокси сохраняются, нативный движок продолжает работать. Файлы zapret и настройки ZapretDeck не затрагиваются. Официальный клиент можно будет скачать заново.",
                            "Remove the official tg-ws-proxy client together with backup versions, log and integrity report from %APPDATA%\\ZapretDeck\\tgws?\n\nIf the managed official client is running, it will be stopped. Shared Telegram proxy settings are kept and the native engine keeps running. zapret files and ZapretDeck settings are not affected. The official client can be downloaded again later.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить официальный клиент", "Remove official client"),
                            ModalCmd::TgProxyRemoveConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRegenerateSecret => {
                self.tg_secret = tgproxy::gen_secret();
                self.notify_quiet(
                    NoticeKind::Info,
                    self.lv(
                        "Сгенерирован новый секрет. Нажмите «Сохранить», чтобы применить его — запущенный прокси перезапустится автоматически.",
                        "A new secret was generated. Press “Save” to apply it — the running proxy will restart automatically.",
                    ),
                );
            }
            Action::TgProxyImportConfig => {
                let Some(path) = self.tg_import_candidate.clone() else {
                    return;
                };
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Импорт настроек tg-ws-proxy",
                            "Import tg-ws-proxy settings",
                        )
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Найдены настройки другого tg-ws-proxy:\n{}\n\nИмпортировать из него хост, порт, секрет, DC → IP и остальные общие настройки? Текущие настройки Telegram-прокси в ZapretDeck будут заменены. Исходный файл не изменяется.\n\nЕсли прокси запущен, он будет перезапущен автоматически.",
                            path.display()
                        )
                    } else {
                        format!(
                            "Settings of another tg-ws-proxy were found:\n{}\n\nImport host, port, secret, DC → IP and other shared settings from it? The current Telegram proxy settings in ZapretDeck will be replaced. The source file is not modified.\n\nIf the proxy is running, it will be restarted automatically.",
                            path.display()
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Импортировать", "Import"),
                            ModalCmd::TgProxyImportConfig(path),
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyStopExternal => {
                let info = tgproxy::external_processes();
                if info.is_empty() {
                    return;
                }
                let mut list = String::new();
                for (pid, path) in &info {
                    if path.is_empty() {
                        list.push_str(&format!("PID {pid}\n"));
                    } else {
                        list.push_str(&format!("PID {pid}: {path}\n"));
                    }
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Остановка другого TgWsProxy",
                            "Stop another TgWsProxy",
                        )
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Обнаружены запущенные процессы tg-ws-proxy вне папки ZapretDeck ({}):\n{}\nОстановить все эти процессы, чтобы освободить порт для выбранного движка? Незавершённые соединения Telegram будут разорваны.",
                            info.len(),
                            list
                        )
                    } else {
                        format!(
                            "Running tg-ws-proxy processes outside the ZapretDeck folder were found ({}):\n{}\nStop all of them to free the port for the selected engine? Open Telegram connections will be interrupted.",
                            info.len(),
                            list
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Остановить", "Stop"),
                            ModalCmd::TgProxyStopExternalConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRepair => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Переустановка официального клиента",
                            "Reinstall official client",
                        )
                        .to_string(),
                    body: self
                        .lv(
                            "Скачать последний релиз TgWsProxy_windows.exe с GitHub и заменить файлы официального клиента? Файл будет проверен по SHA-256 из релиза GitHub, а целостность — пересчитана. Повреждённый или неизвестный файл не сохраняется в резервные версии.\n\nЕсли клиент запущен, он будет остановлен и перезапущен после установки.",
                            "Download the latest TgWsProxy_windows.exe release from GitHub and replace the official client files? The file is verified against the GitHub release SHA-256 and integrity is recalculated. A damaged or unknown file is not saved as a backup version.\n\nIf the client is running, it will be stopped and restarted after installation.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Переустановить", "Reinstall"),
                            ModalCmd::TgProxyReinstallConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
        }
    }

    /// Delayed status refresh after an action that starts/stops/reconfigures
    /// the bypass or driver: service and process states can change with a
    /// delay, so read the status three times with backoff (~0.7s, 1.5s, 3s).
    /// This is not a background poller — it only runs per action.
    pub(super) fn refresh_status_soon(&mut self) {
        self.last_status_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let env = self.env.clone();
        std::thread::spawn(move || {
            for delay_ms in [700u64, 800, 1500] {
                std::thread::sleep(Duration::from_millis(delay_ms));
                let _ = tx.send(Msg::Status(core::read_status(&env)));
            }
        });
    }

    /// Re-detects the installed zapret profile after files may have changed
    /// (update, rollback, restore, external replacement). Keeps the UI out of
    /// a hidden tab when the installed version has no test script.
    pub(super) fn refresh_profile(&mut self) {
        self.profile = core::ZapretProfile::detect(&self.env);
        self.shared
            .tests_supported
            .store(self.profile.has_tests, Ordering::SeqCst);
        if !self.profile.has_tests && self.tab == Tab::Finder {
            self.tab = Tab::Overview;
            self.nav_active = nav_default_key(Tab::Overview);
            self.nav_skip_spy = false;
            self.nav_anchors.clear();
            self.nav_pending_offset = None;
            self.nav_scroll_pending_key = None;
            self.nav_pinned_key = None;
            self.nav_scrollable = false;
            self.nav_page_offset = 0.0;
            self.nav_view_top = 0.0;
        }
    }

    // ===================== status refresh and command helpers =====================

    /// One immediate background status refresh, throttled so focus changes and
    /// tab switches do not spawn redundant process queries.
    pub(super) fn refresh_status_async(&mut self) {
        if self
            .last_status_refresh
            .map_or(false, |t| t.elapsed() < Duration::from_millis(1200))
        {
            return;
        }
        self.last_status_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let env = self.env.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Status(core::read_status(&env)));
        });
    }

    /// Silent restart after a filter/port change, keeping the same launch type
    /// (Windows service vs standalone strategy). No popup, like requested.
    pub(super) fn restart_after_filter_change(&mut self) {
        if self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "running" && !st.winws {
            return;
        }
        let env = self.env.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            let cancel = AtomicBool::new(false);
            core::restart_bypass(&env, &mut log, &cancel);
            let _ = tx.send(Msg::Status(core::read_status(&env)));
        });
    }

    pub(super) fn run_manual(&mut self, name: String) {
        if self.shared.testing.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Идёт тест стратегий. Дождитесь завершения или остановите тест.",
                    "A strategy test is running. Wait for it to finish or stop the test first.",
                ),
            );
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "not_installed" {
            // No question popup: like the WPF primary action, pressing "Run
            // manually" with an installed (stopped) service removes it and
            // starts the selected strategy; the result is a notification.
            self.last_manual = Some(name.clone());
            let label = format!("{}: {name}", self.l("Запуск", "Run"));
            let ru = self.settings.lang == "ru";
            self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
                let code = {
                    let mut log = |s: &str| {
                        let _ = tx.send(Msg::Log(s.to_string()));
                    };
                    core::remove_services(&env, &mut log, &cancel);
                    core::run_strategy(&env, &name, &mut log, &cancel)
                };
                let _ = tx.send(Msg::OpDone {
                    label: format!("Run {name}"),
                    code,
                    kind: OpKind::Manual,
                });
                let (_, text) = manual_result(ru, &name, code);
                tray::balloon_if_hidden("ZapretDeck", &text);
            });
            return;
        }
        self.last_manual = Some(name.clone());
        let label = format!("{}: {name}", self.l("Запуск", "Run"));
        let ru = self.settings.lang == "ru";
        self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
            let code = {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                core::run_strategy(&env, &name, &mut log, &cancel)
            };
            let _ = tx.send(Msg::OpDone {
                label: format!("Run {name}"),
                code,
                kind: OpKind::Manual,
            });
            let (_, text) = manual_result(ru, &name, code);
            tray::balloon_if_hidden("ZapretDeck", &text);
        });
    }

    pub(super) fn install_service(&mut self, name: String) {
        if self.shared.testing.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Идёт тест стратегий. Дождитесь завершения или остановите тест.",
                    "A strategy test is running. Wait for it to finish or stop the test first.",
                ),
            );
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "not_installed" {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Служба zapret уже установлена. Сначала остановите обход («Остановить обход»).",
                    "The zapret service is already installed. Stop the bypass first («Stop bypass»).",
                ),
            );
            return;
        }
        if st.winws {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сейчас запущена стратегия вручную. Сначала остановите обход («Остановить обход»).",
                    "A strategy is currently running manually. Stop the bypass first («Stop bypass»).",
                ),
            );
            return;
        }
        self.spawn_install(name, false);
    }

    /// Installs a strategy as a service. `stop_first` is used when switching
    /// from a test result: the bypass restored after the test is still running
    /// and has to be stopped before the new service can be created.
    pub(super) fn spawn_install(&mut self, name: String, stop_first: bool) {
        let label = format!("{}: {name}", self.l("Установка службы", "Install service"));
        self.last_install = Some(name.clone());
        let ru = self.settings.lang == "ru";
        self.spawn(label, OpKind::Install, move |env, tx, cancel| {
            let code = {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                if stop_first {
                    core::stop_bypass(&env, &mut log, &cancel);
                }
                core::install_service(&env, &name, &mut log, &cancel)
            };
            let _ = tx.send(Msg::OpDone {
                label: format!("Install service {name}"),
                code,
                kind: OpKind::Install,
            });
            let st = core::read_status(&env);
            let (_, text) = install_result(ru, &name, code, &st.service);
            tray::balloon_if_hidden("ZapretDeck", &text);
        });
    }

    pub(super) fn switch_to_service(&mut self, name: String) {
        // Called from the test result: the previous bypass was already
        // restored, so stop it silently and install the chosen strategy.
        self.notify_best_selection(&name, true, false);
        self.spawn_install(name, true);
    }

    pub(super) fn run_modal_cmd(&mut self, cmd: ModalCmd) {
        match cmd {
            ModalCmd::Close => {}
            ModalCmd::OpenChangelog => {
                self.changelog_open = true;
            }
            ModalCmd::SaveListsAndLeave(tab) => {
                self.save_all_dirty_lists();
                if !self.has_unsaved_lists() {
                    self.tab = tab;
                }
            }
            ModalCmd::SaveListsAndExit => {
                self.save_all_dirty_lists();
                if !self.has_unsaved_lists() {
                    if self.pending_plan.is_some() {
                        self.force_apply_requested = true;
                    } else {
                        self.quitting = true;
                        self.save_settings();
                    }
                }
            }
            ModalCmd::LeaveLists(tab) => {
                // The user confirmed leaving without saving: drop local edits
                // so returning to the tab shows the saved files again.
                self.discard_list_edits();
                self.tab = tab;
            }
            ModalCmd::DiscardListEdits(idx) => self.reload_list_from_disk(idx),
            ModalCmd::ExitDiscardLists => {
                if self.pending_plan.is_some() {
                    // The staged update closes the app and restarts it.
                    self.force_apply_requested = true;
                } else {
                    self.quitting = true;
                    self.save_settings();
                }
            }
            ModalCmd::CloseToTray => {
                self.settings.close_to_tray = true;
                self.settings.close_ask_done = true;
                self.save_settings();
                self.hide_to_tray();
            }
            ModalCmd::ExitApp => {
                self.settings.close_to_tray = false;
                self.settings.close_ask_done = true;
                self.save_settings();
                if self.has_unsaved_lists() {
                    self.open_exit_discard_confirm();
                } else if self.pending_plan.is_some() {
                    // The update is applied on exit and the app comes back.
                    self.force_apply_requested = true;
                } else {
                    self.quitting = true;
                }
            }
            ModalCmd::ReinstallZapret => {
                let preserve_user_lists =
                    self.modal_check.take().map(|(_, v)| v).unwrap_or(true);
                self.modal_check_warn = false;
                self.start_reinstall(preserve_user_lists);
            }
            ModalCmd::ExcludeIntegrityFile(path) => self.exclude_integrity_pattern(path),
            ModalCmd::ExcludeIntegrityFolder(folder) => {
                self.exclude_integrity_pattern(folder)
            }
            ModalCmd::DpiRemoveConfirm => self.dpi_spawn_remove(),
            ModalCmd::DpiClearReportsConfirm => self.dpi_clear_reports_and_history(),
            ModalCmd::DpiDeleteBackupConfirm(path) => {
                match dpi::delete_backup(&path) {
                    Ok(()) => {
                        self.dpi_backups = dpi::list_backups();
                        if self.dpi_restore_selected.as_ref() == Some(&path) {
                            self.dpi_restore_selected = None;
                        }
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector backup deleted: {}",
                            path.display()
                        ));
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Резервная копия официального модуля удалена.",
                                "Official module backup copy deleted.",
                            ),
                        );
                    }
                    Err(e) => {
                        self.notify(NoticeKind::Error, self.dpi_error_text(&e));
                    }
                }
            }
            ModalCmd::DpiShowModuleFile => {
                let exe = dpi::exe_path();
                if exe.is_file() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg("/select,")
                        .arg(&exe)
                        .spawn();
                } else {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Файл официального модуля не найден.",
                            "The official module file was not found.",
                        ),
                    );
                }
            }
            ModalCmd::DpiLaunchModule => self.launch_dpi_official_module(),
            ModalCmd::ResetSettings => self.reset_settings_and_restart(),
            ModalCmd::DeleteAppData => {
                let delete_extras = self.modal_check.take().map(|(_, v)| v).unwrap_or(false);
                self.modal_check_warn = false;
                self.delete_app_data(delete_extras);
            }
            ModalCmd::HideEnableEmbedded => {
                self.pending_hide_repo = None;
                self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
            }
            ModalCmd::HideEnableRepo => {
                if let Some(files) = self.pending_hide_repo.take() {
                    self.start_hide_toggle(true, "repo", files, None);
                } else {
                    self.hide_pending = None;
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Не удалось получить файлы скрытия из репозитория.",
                            "Could not get the hide files from the repository.",
                        ),
                    );
                }
            }
            ModalCmd::CancelHideEnable => {
                self.pending_hide_repo = None;
                self.hide_pending = None;
            }
            ModalCmd::ClearResults => self.clear_results(),
            ModalCmd::DiagAnswer(choice) => {
                if let Some(tx) = self.diag_reply.take() {
                    let _ = tx.send(choice);
                }
            }
            ModalCmd::ClearHistory => {
                self.settings.history.clear();
                self.save_settings();
                self.open_history();
            }
            ModalCmd::ApplyHosts(content) => {
                if core::rewrite_hosts(&content) {
                    self.hosts_list = core::ListStatus::UpToDate;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Файл hosts полностью обновлён.",
                            "The hosts file was fully updated.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось записать файл hosts. Запустите приложение от администратора.",
                            "Could not write the hosts file. Run the app as administrator.",
                        ),
                    );
                }
            }
            ModalCmd::ManualHosts(content) => self.open_hosts_manual(content),
            ModalCmd::DownloadIpset => {
                // Switching to "loaded" found no saved list: download and
                // install it, then restart the bypass so the new mode applies.
                self.pending_ipset_restart = true;
                self.update_list_action(false);
            }
            ModalCmd::AppendHosts(content) => {
                if core::append_hosts(&content) {
                    self.hosts_list = core::ListStatus::UpToDate;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Новые записи добавлены в конец файла hosts.",
                            "The new entries were appended to the hosts file.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось записать файл hosts. Запустите приложение от администратора.",
                            "Could not write the hosts file. Run the app as administrator.",
                        ),
                    );
                }
            }
            ModalCmd::RunAfterStopService(name) => {
                self.notify_best_selection(&name, false, false);
                self.last_manual = Some(name.clone());
                let label = format!("{}: {name}", self.l("Запуск", "Run"));
                let ru = self.settings.lang == "ru";
                self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
                    let code = {
                        let mut log = |s: &str| {
                            let _ = tx.send(Msg::Log(s.to_string()));
                        };
                        core::remove_services(&env, &mut log, &cancel);
                        core::run_strategy(&env, &name, &mut log, &cancel)
                    };
                    let _ = tx.send(Msg::OpDone {
                        label: format!("Run {name}"),
                        code,
                        kind: OpKind::Manual,
                    });
                    let (_, text) = manual_result(ru, &name, code);
                    tray::balloon_if_hidden("ZapretDeck", &text);
                });
            }
            ModalCmd::SwitchService(name) => self.switch_to_service(name),
            ModalCmd::ApplyUpdate(remote) => self.start_update(remote),
            ModalCmd::ManagerDownloadApply => {
                if let Some(rel) = self.manager_remote.clone() {
                    self.start_manager_download(rel, false, true);
                }
            }
            ModalCmd::ManagerApplyNow => {
                self.begin_manager_apply(false);
            }
            ModalCmd::ManagerRestore(path) => {
                self.begin_manager_restore(path);
            }
            ModalCmd::RollbackUpdate(path) => self.start_rollback(path),
            ModalCmd::DownloadZapret => self.download_zapret(),
            ModalCmd::TgProxyDownloadConfirm => self.tgproxy_spawn_install_latest(false, false),
            ModalCmd::TgProxyReinstallConfirm => self.tgproxy_spawn_install_latest(false, true),
            ModalCmd::TgProxyUpdateConfirm => {
                if let Some(release) = self.tg_remote.clone() {
                    self.tgproxy_spawn_install_release(release, false);
                }
            }
            ModalCmd::TgProxyRemoveConfirm => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let label = self.lv(
                    "Удаление официального клиента tg-ws-proxy…",
                    "Removing the official tg-ws-proxy client…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Remove),
                ) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result = tgproxy::remove_module_with_progress(&mut progress);
                    let _ = tx.send(Msg::TgProxyRemoveDone(result));
                });
            }
            ModalCmd::TgProxyImportConfig(path) => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let lang = self.settings.lang.clone();
                match tgproxy::load_config_file(&path, &lang) {
                    Ok(values) => match tgproxy::save_config_values(&values, &lang) {
                        Ok(()) => {
                            self.tg_import_candidate = None;
                            self.tg_config_error = false;
                            self.tgproxy_load_config_form();
                            self.push_tg_log(&format!(
                                "[INFO] Imported Telegram proxy config from {}",
                                path.display()
                            ));
                            if !self.tgproxy_after_config_saved(true) {
                                self.notify(
                                    NoticeKind::Success,
                                    self.lv(
                                        "Настройки tg-ws-proxy импортированы.",
                                        "tg-ws-proxy settings imported.",
                                    ),
                                );
                            }
                        }
                        Err(e) => {
                            self.notify(
                                NoticeKind::Error,
                                format!(
                                    "{}: {e}",
                                    self.lv(
                                        "Не удалось сохранить импортированные настройки",
                                        "Could not save the imported settings"
                                    )
                                ),
                            );
                        }
                    },
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            ModalCmd::TgProxyStopExternalConfirm => {
                self.tgproxy_spawn_action(TgProxyAction::StopExternal);
            }
            ModalCmd::TgProxyDeleteBackupConfirm(path) => {
                match tgproxy::delete_backup(&path) {
                    Ok(()) => {
                        self.tg_backups = tgproxy::list_backups();
                        if self.tg_restore_selected.as_ref() == Some(&path) {
                            self.tg_restore_selected = None;
                        }
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy backup deleted: {}",
                            path.display()
                        ));
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Резервная копия официального клиента удалена.",
                                "Official client backup copy deleted.",
                            ),
                        );
                    }
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            ModalCmd::TgProxyShowModuleFile => {
                let exe = tgproxy::exe_path();
                if exe.is_file() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg("/select,")
                        .arg(&exe)
                        .spawn();
                } else {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Файл официального клиента не найден.",
                            "The official client file was not found.",
                        ),
                    );
                }
            }
            ModalCmd::TgProxyLaunchModule => self.launch_tgproxy_official_module(),
        }
    }
}
