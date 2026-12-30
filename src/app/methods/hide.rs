use super::*;

impl App {
    pub(in crate::app) fn hide_error_text(&self, err: &str) -> String {
        match err {
            "unknown_strategy" => self.lv(
                "не удалось определить запущенную стратегию",
                "could not detect the running strategy",
            ),
            "missing_backup" => self.lv(
                "не найден бэкап оригинальных файлов WinDivert",
                "the backup of the original WinDivert files was not found",
            ),
            "unknown_state" => self.lv(
                "файлы WinDivert находятся в неизвестном состоянии",
                "the WinDivert files are in an unknown state",
            ),
            "already_hidden" => self.lv(
                "скрытие уже применено вне приложения",
                "hiding was already applied outside the app",
            ),
            "restore_failed" => self.lv(
                "не удалось вернуть обход в исходное состояние",
                "could not restore the bypass to its previous state",
            ),
            "incompatible" => self.lv(
                "файлы скрытия несовместимы с установленной версией WinDivert",
                "the hide files are incompatible with the installed WinDivert version",
            ),
            other => other.to_string(),
        }
    }

    pub(in crate::app) fn begin_hide_enable(&mut self) {
        if self.hide_pending.is_some()
            || self.busy
            || self.shared.testing.load(Ordering::SeqCst)
            || self.update_prepping
        {
            return;
        }
        if !self.env.valid() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Файлы zapret не найдены.",
                    "The zapret files were not found.",
                ),
            );
            return;
        }
        if !self.is_admin {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Для изменения драйвера нужны права администратора. Перезапустите программу без --noelevate.",
                    "Administrator rights are required to change the driver. Restart the program without --noelevate.",
                ),
            );
            return;
        }
        if !self.settings.hide_windivert_check_repo {
            self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
            return;
        }
        self.hide_pending = Some(true);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self.lv("Проверка файлов скрытия", "Checking hide files");
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = core::fetch_hide_repo_files();
            let _ = tx.send(Msg::HideFilesChecked { result });
        });
    }

    pub(in crate::app) fn begin_hide_disable(&mut self) {
        if self.hide_pending.is_some()
            || self.busy
            || self.shared.testing.load(Ordering::SeqCst)
            || self.update_prepping
        {
            return;
        }
        if !self.env.valid() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Файлы zapret не найдены.",
                    "The zapret files were not found.",
                ),
            );
            return;
        }
        if !self.is_admin {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Для изменения драйвера нужны права администратора. Перезапустите программу без --noelevate.",
                    "Administrator rights are required to change the driver. Restart the program without --noelevate.",
                ),
            );
            return;
        }
        let source = self.settings.hide_windivert_source.clone();
        self.start_hide_toggle(
            false,
            &source,
            core::HideFiles {
                dll: Vec::new(),
                sys: Vec::new(),
            },
            None,
        );
    }

    pub(in crate::app) fn start_hide_toggle(
        &mut self,
        enable: bool,
        source: &str,
        files: core::HideFiles,
        warning: Option<String>,
    ) {
        if !self.env.valid() || !self.is_admin {
            self.hide_pending = None;
            self.pending_hide_repo = None;
            return;
        }
        self.pending_hide_repo = None;
        self.hide_pending = Some(enable);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = if enable {
            self.lv("Включение скрытия WinDivert", "Enabling WinDivert hiding")
        } else {
            self.lv("Отключение скрытия WinDivert", "Disabling WinDivert hiding")
        };
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let env = self.env.clone();
        let tx = self.tx.clone();
        let last_manual = self.last_manual.clone();
        let source_owned = source.to_string();
        std::thread::spawn(move || {
            let state = update::BypassState::capture(&env, last_manual.as_deref());
            if state.kind != "none" && state.strategy.is_empty() {
                let _ = tx.send(Msg::HideToggleDone {
                    enable,
                    source: source_owned,
                    ok: false,
                    error: "unknown_strategy".into(),
                    warning,
                });
                return;
            }
            let disable_rollback_files = if !enable {
                let bin = env.bin();
                match (
                    std::fs::read(bin.join("WinDivert.dll")).ok(),
                    std::fs::read(bin.join("Monkey64.sys")).ok(),
                ) {
                    (Some(dll), Some(sys)) => Some(core::HideFiles { dll, sys }),
                    _ => None,
                }
            } else {
                None
            };
            let _ = tx.send(Msg::Log(if enable {
                "[HIDE] Stopping bypass and switching to hidden WinDivert files...".to_string()
            } else {
                "[HIDE] Stopping bypass and restoring original WinDivert files...".to_string()
            }));
            update::stop_bypass(&env);
            let mut result = if enable {
                core::enable_hidden_driver(&env, &files, &source_owned)
            } else {
                core::disable_hidden_driver(&env)
            };
            if result.is_ok() {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                let restored = update::restore_bypass(&env, &state, &mut log);
                if !restored {
                    update::stop_bypass(&env);
                    let rb = if enable {
                        core::disable_hidden_driver(&env)
                    } else if let Some(rf) = &disable_rollback_files {
                        core::enable_hidden_driver(&env, rf, &source_owned)
                    } else {
                        Err("unknown_state".into())
                    };
                    let _ = tx.send(Msg::Log(format!(
                        "[HIDE] Bypass restore failed; rollback files: {}",
                        if rb.is_ok() { "ok" } else { "failed" }
                    )));
                    let _ = update::restore_bypass(&env, &state, &mut log);
                    result = Err("restore_failed".into());
                } else if !enable {
                    core::clear_hide_backup(&env);
                }
            } else {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                let _ = update::restore_bypass(&env, &state, &mut log);
            }
            let _ = tx.send(Msg::HideToggleDone {
                enable,
                source: source_owned,
                ok: result.is_ok(),
                error: result.err().unwrap_or_default(),
                warning,
            });
        });
    }

    pub(in crate::app) fn handle_hide_files_checked(&mut self, result: Result<core::HideFiles, String>) {
        self.busy = false;
        self.busy_kind = BusyKind::Idle;
        self.shared.op_busy.store(false, Ordering::SeqCst);
        match result {
            Ok(files) => {
                let (ed, es) = core::hide_embedded_hashes();
                let (rd, rs) = files.hashes();
                if rd == ed && rs == es {
                    self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
                } else {
                    self.pending_hide_repo = Some(files);
                    let body = if self.settings.lang == "ru" {
                        format!(
                            "Встроенные файлы скрытия и файлы в репозитории отличаются.\n\nВ exe:\nWinDivert.dll: {ed}\nMonkey64.sys: {es}\n\nВ репозитории:\nWinDivert.dll: {rd}\nMonkey64.sys: {rs}\n\nОткуда установить файлы?"
                        )
                    } else {
                        format!(
                            "The embedded hide files and the repository files differ.\n\nIn exe:\nWinDivert.dll: {ed}\nMonkey64.sys: {es}\n\nIn repository:\nWinDivert.dll: {rd}\nMonkey64.sys: {rs}\n\nWhich source should be installed?"
                        )
                    };
                    self.modal = Some(Modal {
                        title: self.lv("Файлы скрытия отличаются", "Hide files differ"),
                        body,
                        cmds: vec![
                            (
                                self.lv("Взять из приложения", "Use embedded"),
                                ModalCmd::HideEnableEmbedded,
                            ),
                            (
                                self.lv("Скачать из репозитория", "Use repository"),
                                ModalCmd::HideEnableRepo,
                            ),
                            (
                                self.lv("Отмена", "Cancel"),
                                ModalCmd::CancelHideEnable,
                            ),
                        ],
                    });
                }
            }
            Err(err) => {
                self.push_zapret_log(&format!("[HIDE] repository check failed: {err}"));
                let warning = self.lv(
                    "Не удалось сверить файлы скрытия с репозиторием — использованы вшитые файлы.",
                    "Could not verify the hide files against the repository — embedded files were used.",
                );
                self.start_hide_toggle(true, "exe", core::hide_embedded_files(), Some(warning));
            }
        }
    }

    pub(in crate::app) fn handle_hide_toggle_done(
        &mut self,
        enable: bool,
        source: String,
        ok: bool,
        error: String,
        warning: Option<String>,
    ) {
        self.busy = false;
        self.busy_kind = BusyKind::Idle;
        self.shared.op_busy.store(false, Ordering::SeqCst);
        self.hide_pending = None;
        self.pending_hide_repo = None;
        self.status = core::read_status(&self.env);
        self.strategies = self.env.strategies();
        self.refresh_tray_tip();
        if ok {
            if enable {
                self.settings.hide_windivert = true;
                self.settings.hide_windivert_source = if source == "repo" {
                    "repo".into()
                } else {
                    "exe".into()
                };
            } else {
                self.settings.hide_windivert = false;
            }
            self.save_settings();
            // Hidden WinDivert files are an intentional modification of the
            // official set, so the previous integrity report is now stale.
            core::clear_saved_integrity();
            self.integrity = None;
            self.integrity_error = false;
            self.integrity_dialog_open = false;
            self.trigger_auto_integrity();
            let base = if enable {
                self.lv("Скрытие WinDivert включено.", "WinDivert hiding enabled.")
            } else {
                self.lv("Скрытие WinDivert отключено.", "WinDivert hiding disabled.")
            };
            if let Some(w) = warning {
                let text = format!("{base} {w}");
                self.push_zapret_log(&format!("[HIDE] {text}"));
                self.notify(NoticeKind::Warning, text);
            } else {
                self.push_zapret_log(&format!("[HIDE] {base}"));
                self.notify(NoticeKind::Success, base);
            }
        } else {
            let prefix = if enable {
                self.lv("Не удалось включить скрытие WinDivert", "Could not enable WinDivert hiding")
            } else {
                self.lv("Не удалось отключить скрытие WinDivert", "Could not disable WinDivert hiding")
            };
            let text = format!("{prefix}: {}.", self.hide_error_text(&error));
            self.push_zapret_log(&format!("[HIDE] failed: {error}"));
            self.notify(NoticeKind::Warning, text);
        }
        self.refresh_status_soon();
    }
}
