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

    /// Confirmation dialog shown after the windivert-hide files were
    /// downloaded (or taken from the verified cache) and matched the pinned
    /// SHA-256 snapshot.
    fn show_hide_confirm(&mut self, hashes: (String, String)) {
        let (dll_hash, sys_hash) = hashes;
        let body = if self.settings.lang == "ru" {
            format!(
                "Файлы скачаны из репозитория bol-van/zapret-win-bundle (ветка master, папка windivert-hide); SHA-256 совпадает с эталоном:\n\nWinDivert.dll\n{dll_hash}\n\nMonkey64.sys\n{sys_hash}\n\nБудет заменено: bin\\WinDivert.dll и bin\\WinDivert64.sys. Оригиналы сохраняются в резервную копию; откат — при выключении тумблера.\n\nMonkey64.sys — сторонний драйвер, заменяющий WinDivert. Антивирус или античит может отреагировать; защита от античитов не гарантируется. Запущенный обход будет перезапущен."
            )
        } else {
            format!(
                "The files were downloaded from the bol-van/zapret-win-bundle repository (master branch, windivert-hide folder); the SHA-256 matches the reference:\n\nWinDivert.dll\n{dll_hash}\n\nMonkey64.sys\n{sys_hash}\n\nWill be replaced: bin\\WinDivert.dll and bin\\WinDivert64.sys. The originals are saved to a backup; turning the toggle off restores them.\n\nMonkey64.sys is a third-party driver that replaces WinDivert. Antivirus or anti-cheat software may react; anti-cheat protection is not guaranteed. The running bypass will be restarted."
            )
        };
        self.modal = Some(Modal {
            title: self
                .lv("Включить скрытие WinDivert?", "Enable WinDivert hiding?")
                .to_string(),
            body,
            cmds: vec![
                (
                    self.lv("Включить", "Enable").to_string(),
                    ModalCmd::HideConfirmEnable,
                ),
                (
                    self.lv("Отмена", "Cancel").to_string(),
                    ModalCmd::CancelHideEnable,
                ),
            ],
        });
    }

    /// Shown when the repository files differ from the pinned hashes. Nothing
    /// is replaced until the user explicitly accepts the new files.
    fn show_hide_mismatch(&mut self, pinned: (String, String), actual: (String, String)) {
        let body = if self.settings.lang == "ru" {
            format!(
                "SHA-256 файлов в репозитории не совпадает с эталоном этой версии ZapretDeck. Возможно, windivert-hide обновили в репозитории.\n\nWinDivert.dll\nпроверено: {}\nв репозитории: {}\n\nMonkey64.sys\nпроверено: {}\nв репозитории: {}\n\nЕсли вы не ожидали обновления windivert-hide, нажмите «Отмена».",
                pinned.0, actual.0, pinned.1, actual.1
            )
        } else {
            format!(
                "The SHA-256 of the repository files does not match the reference of this ZapretDeck version. The windivert-hide files may have been updated upstream.\n\nWinDivert.dll\nexpected: {}\nin repository: {}\n\nMonkey64.sys\nexpected: {}\nin repository: {}\n\nIf you did not expect a windivert-hide update, press Cancel.",
                pinned.0, actual.0, pinned.1, actual.1
            )
        };
        self.modal = Some(Modal {
            title: self
                .lv(
                    "Файлы скрытия отличаются от проверенных",
                    "Hide files differ from the verified ones",
                )
                .to_string(),
            body,
            cmds: vec![
                (
                    self.lv("Использовать новые файлы", "Use new files")
                        .to_string(),
                    ModalCmd::HideConfirmNew,
                ),
                (
                    self.lv("Отмена", "Cancel").to_string(),
                    ModalCmd::CancelHideEnable,
                ),
            ],
        });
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
        // Verified files from the cache need no network access: go straight to
        // the confirmation dialog. Otherwise download from the repository.
        if let Some(files) = core::read_hide_cache() {
            let hashes = files.hashes();
            self.pending_hide_files = Some(files);
            self.show_hide_confirm(hashes);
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
        self.start_hide_toggle(
            false,
            "",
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
            self.pending_hide_files = None;
            return;
        }
        self.pending_hide_files = None;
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
                if enable {
                    // Keep the verified files so re-enabling later needs no
                    // network access.
                    core::save_hide_cache(&files);
                }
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
                let pinned = core::pinned_hide_hashes();
                if core::hide_files_match_pinned(&files) {
                    let hashes = files.hashes();
                    self.pending_hide_files = Some(files);
                    self.show_hide_confirm(hashes);
                } else {
                    let actual = files.hashes();
                    self.pending_hide_files = Some(files);
                    self.show_hide_mismatch(pinned, actual);
                }
            }
            Err(err) => {
                self.hide_pending = None;
                self.pending_hide_files = None;
                self.push_zapret_log(&format!("[HIDE] repository download failed: {err}"));
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Не удалось скачать файлы скрытия из репозитория. Скрытие WinDivert не включено.",
                        "Could not download the hide files from the repository. WinDivert hiding was not enabled.",
                    ),
                );
            }
        }
    }

    pub(in crate::app) fn handle_hide_toggle_done(
        &mut self,
        enable: bool,
        ok: bool,
        error: String,
        warning: Option<String>,
    ) {
        self.busy = false;
        self.busy_kind = BusyKind::Idle;
        self.shared.op_busy.store(false, Ordering::SeqCst);
        self.hide_pending = None;
        self.pending_hide_files = None;
        self.status = core::read_status(&self.env);
        self.strategies = self.env.strategies();
        self.refresh_tray_tip();
        if ok {
            self.settings.hide_windivert = enable;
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
