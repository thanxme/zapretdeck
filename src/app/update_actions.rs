//! Update, rollback, reinstall and backup-related UI methods of `App`.
//!
//! Covers zapret updates, reinstall/rollback dialogs, update history,
//! automatic update scheduling/application and ZapretDeck self-update flows.
use super::*;
use crate::{core, tray, update};

impl App {
    /// Switches the update mode from the settings UI or as a cascade of
    /// turning off "Minimize to tray": saves settings, updates the scheduler,
    /// cancels a staged automatic install when leaving auto mode and reports
    /// the change.
    pub(super) fn apply_update_mode(&mut self, mode: &str) {
        if mode == self.settings.update_mode {
            return;
        }
        let old = self.settings.update_mode.clone();
        self.settings.update_mode = mode.to_string();
        self.settings.auto_update = mode == "auto";
        self.settings.update_check = mode != "off";
        let tray_was = self.settings.close_to_tray;
        if mode == "auto" {
            // Auto-update installs from the tray, so closing the window
            // must keep the app running there.
            self.settings.close_to_tray = true;
            self.settings.close_ask_done = true;
        }
        self.shared
            .update_check
            .store(self.settings.update_check, Ordering::SeqCst);
        self.shared
            .auto_update
            .store(self.settings.auto_update, Ordering::SeqCst);
        core::set_auto_update(&self.env, self.settings.auto_update);
        if mode == "off" {
            *core::lock(&self.shared.next_update) =
                Instant::now() + Duration::from_secs(365 * 24 * 3600);
            self.update_state = UpdateState::Disabled;
        } else if old == "off" {
            // Enabling updates starts with an immediate check. Switching
            // between notify and auto keeps the current countdown.
            *core::lock(&self.shared.next_update) = Instant::now();
            self.update_state = UpdateState::Checking;
        }
        // Leaving auto mode cancels a staged automatic install; the user
        // can still install it manually from the header.
        if mode != "auto" {
            self.shared.auto_cancel.store(true, Ordering::SeqCst);
            self.shared.auto_staged.store(false, Ordering::SeqCst);
            if self.pending_auto {
                if let Some(plan) = self.pending_plan.take() {
                    update::discard(&plan);
                }
                self.pending_auto = false;
                tray::set_pending_update(false);
                if self.remote_new.is_some() && self.update_state != UpdateState::Disabled {
                    self.update_state = UpdateState::Available;
                }
            }
        }
        self.save_settings();
        if mode == "auto" && !tray_was {
            let tray_label = self.lv(
                "Сворачивать в трей при закрытии",
                "Minimize to tray on close",
            );
            self.notify_toggle(&tray_label, true);
        }
        let (ru_l, en_l) = match mode {
            "auto" => ("автообновление", "auto-update"),
            "notify" => ("только уведомлять", "notify only"),
            _ => ("выключено", "off"),
        };
        let mode_label = self.lv(ru_l, en_l);
        let text = if self.settings.lang == "ru" {
            format!("Режим обновлений переключён: {}.", mode_label)
        } else {
            format!("Update mode switched: {}.", mode_label)
        };
        self.push_app_log(&format!("[UI] {text}"));
        self.notify_quiet(NoticeKind::Info, text);
    }

    /// Downloads and installs the IPSet list, then re-checks both list
    /// statuses. (Hosts updates go through [`Self::hosts_update_action`], which
    /// offers automatic rewrite, appending and manual install.)
    pub(super) fn update_list_action(&mut self, hosts: bool) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        if !self.env.valid() {
            self.show_missing_offer();
            return;
        }
        if self.shared.op_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        if hosts {
            self.hosts_list = core::ListStatus::Checking;
        } else {
            self.ipset_list = core::ListStatus::Checking;
        }
        let label = if hosts {
            self.lv("Обновление hosts", "Hosts update")
        } else {
            self.lv("Обновление IPSet", "IPSet update")
        };
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label.clone();
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::ListUpdate {
            hosts,
            phase: ModulePhase::Download,
        });
        self.progress_indeterminate = true;
        self.busy_started = Some(Instant::now());
        let env = self.env.clone();
        let tx = self.tx.clone();
        let ru = self.settings.lang == "ru";
        std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            let outcome = core::update_list_with_progress(
                &env,
                hosts,
                &mut |frac| send_list_progress(&tx, hosts, frac),
                &cancel,
            );
            let log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            match outcome {
                core::ListOutcome::Updated => log(if hosts {
                    "[INFO] hosts file updated."
                } else {
                    "[INFO] IPSet list updated."
                }),
                core::ListOutcome::AlreadyUpToDate => log("[INFO] List is already up to date."),
                core::ListOutcome::DownloadFailed => log("[ERROR] Could not download the list."),
                core::ListOutcome::GithubUnavailable => log("[ERROR] GitHub is unreachable."),
                core::ListOutcome::SaveFailed => log("[ERROR] Could not save the list."),
            }
            let check = core::check_lists(&env);
            let _ = tx.send(Msg::ListsStatus {
                ipset: check.ipset,
                hosts: check.hosts,
                github_offline: check.github_unavailable,
            });
            let _ = tx.send(Msg::ListDone { hosts, outcome });
            // The UI may be hidden to tray (its update loop is paused), so
            // show the system notification from this background thread too.
            let (_, text) = list_result(ru, hosts, outcome);
            tray::balloon_if_hidden("ZapretDeck", &text);
        });
    }

    /// Hosts update flow like the .NET app: download first, then offer the
    /// automatic (full rewrite) or manual installation. Results are
    /// notifications; the offer itself is a small choice dialog.
    pub(super) fn hosts_update_action(&mut self) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        if !self.env.valid() {
            self.show_missing_offer();
            return;
        }
        if self.shared.op_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        self.hosts_list = core::ListStatus::Checking;
        let label = self.lv("Обновление hosts", "Hosts update");
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label;
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::ListUpdate {
            hosts: true,
            phase: ModulePhase::Download,
        });
        self.progress_indeterminate = true;
        self.busy_started = Some(Instant::now());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            let content = core::download_hosts_content_with_progress(
                &mut |frac| send_list_progress(&tx, true, frac),
                &cancel,
            );
            let _ = tx.send(Msg::HostsFetched { content });
        });
    }

    /// Opens the custom hosts dialog after the list was downloaded: the
    /// preview/update screen when there are new entries, or the "up to date"
    /// screen (which still offers rolling back to a backup).
    pub(super) fn open_hosts_dialog(&mut self, content: String) {
        self.hosts_dialog_gen = self.hosts_dialog_gen.wrapping_add(1);
        let new_lines = core::hosts_new_lines(&content);
        let screen = if new_lines.is_empty() {
            self.hosts_list = core::ListStatus::UpToDate;
            HostsDialogScreen::UpToDate
        } else {
            self.hosts_list = core::ListStatus::UpdateAvailable;
            HostsDialogScreen::Update
        };
        self.hosts_dialog = Some(HostsDialog {
            content,
            new_lines,
            stats: core::hosts_stats(),
            backups: core::list_hosts_backups(),
            screen,
            restore_sel: 0,
            restore_back: screen,
        });
    }

    fn hosts_write_error(&mut self, what: &str, err: &str) {
        self.push_zapret_log(&format!("[HOSTS] {what} failed: {err}"));
        self.notify(
            NoticeKind::Error,
            self.lv(
                "Не удалось записать файл hosts. Запустите приложение от администратора.",
                "Could not write the hosts file. Run the app as administrator.",
            ),
        );
    }

    /// "Добавить записи": adds only the missing entries, with a backup.
    pub(super) fn hosts_apply_append(&mut self, content: &str) -> Result<(), String> {
        let ru = self.settings.lang == "ru";
        match core::update_hosts_append(content) {
            Ok(n) => {
                self.hosts_list = core::ListStatus::UpToDate;
                self.dpi_fix.ctx_dirty = true;
                self.push_zapret_log(&format!("[HOSTS] added {n} entries"));
                let text = if ru {
                    let m10 = n % 10;
                    let m100 = n % 100;
                    let verb = if m10 == 1 && m100 != 11 {
                        "Добавлена"
                    } else if (2..=5).contains(&m10) && !(12..=15).contains(&m100) {
                        "Добавлены"
                    } else {
                        "Добавлено"
                    };
                    format!(
                        "{verb} {} в файл hosts. Резервная копия сохранена.",
                        ru_plural(n, "запись", "записи", "записей")
                    )
                } else {
                    format!(
                        "Added {} to the hosts file. Backup saved.",
                        en_plural(n, "entry", "entries")
                    )
                };
                self.notify(NoticeKind::Success, text.clone());
                tray::balloon_if_hidden("ZapretDeck", &text);
                Ok(())
            }
            Err(e) => {
                self.hosts_write_error("append", &e);
                Err(e)
            }
        }
    }

    /// "Заменить полностью": full rewrite of hosts, with a backup.
    pub(super) fn hosts_apply_replace(&mut self, content: &str) -> Result<(), String> {
        let ru = self.settings.lang == "ru";
        match core::update_hosts_replace(content) {
            Ok(n) => {
                self.hosts_list = core::ListStatus::UpToDate;
                self.dpi_fix.ctx_dirty = true;
                self.push_zapret_log(&format!("[HOSTS] replaced ({n} entries)"));
                let text = if ru {
                    format!(
                        "Файл hosts заменён полностью ({}). Резервная копия сохранена.",
                        ru_plural(n, "запись", "записи", "записей")
                    )
                } else {
                    format!(
                        "The hosts file was fully replaced ({}). Backup saved.",
                        en_plural(n, "entry", "entries")
                    )
                };
                self.notify(NoticeKind::Success, text.clone());
                tray::balloon_if_hidden("ZapretDeck", &text);
                Ok(())
            }
            Err(e) => {
                self.hosts_write_error("replace", &e);
                Err(e)
            }
        }
    }

    /// Restores hosts from the selected backup; the current file is saved as a
    /// `restore` backup first.
    pub(super) fn hosts_apply_restore(
        &mut self,
        content: &str,
        backup: &core::HostsBackup,
    ) -> Result<(), String> {
        let ru = self.settings.lang == "ru";
        match core::restore_hosts_from_backup(&backup.path) {
            Ok(()) => {
                self.hosts_list = if core::hosts_needs_update(content) {
                    core::ListStatus::UpdateAvailable
                } else {
                    core::ListStatus::UpToDate
                };
                self.dpi_fix.ctx_dirty = true;
                self.push_zapret_log(&format!("[HOSTS] restored from {}", backup.label));
                let text = if ru {
                    format!(
                        "Файл hosts восстановлен из копии от {}.",
                        backup.label
                    )
                } else {
                    format!("The hosts file was restored from the backup of {}.", backup.label)
                };
                self.notify(NoticeKind::Success, text.clone());
                tray::balloon_if_hidden("ZapretDeck", &text);
                Ok(())
            }
            Err(e) => {
                self.hosts_write_error("restore", &e);
                Err(e)
            }
        }
    }

    /// Manual hosts install: the downloaded entries go to Notepad and the real
    /// hosts file is revealed in Explorer.
    pub(super) fn open_hosts_restore_dialog(&mut self) {
        let backups = core::list_hosts_backups();
        if backups.is_empty() {
            self.notify(
                NoticeKind::Info,
                self.lv(
                    "Резервных копий файла hosts пока нет.",
                    "There are no hosts file backups yet.",
                ),
            );
            return;
        }
        self.hosts_dialog_gen = self.hosts_dialog_gen.wrapping_add(1);
        self.hosts_dialog = Some(HostsDialog {
            content: String::new(),
            new_lines: Vec::new(),
            stats: core::hosts_stats(),
            backups,
            screen: HostsDialogScreen::Restore,
            restore_sel: 0,
            restore_back: HostsDialogScreen::Update,
        });
    }

    pub(super) fn open_hosts_manual(&mut self, content: String) {
        let temp = core::temp_root().join(format!("zapret-hosts-{}.txt", std::process::id()));
        if std::fs::write(&temp, content.as_bytes()).is_ok() {
            let _ = std::process::Command::new("notepad.exe").arg(&temp).spawn();
        }
        let hosts = core::hosts_file_path();
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", hosts.display()))
            .spawn();
        self.notify(
            NoticeKind::Info,
            self.lv(
                "Скачанные записи открыты в Блокноте, файл hosts — в Проводнике.",
                "The downloaded entries are open in Notepad and the hosts file is selected in Explorer.",
            ),
        );
    }

    pub(super) fn open_reinstall_confirm(&mut self) {
        if self.busy || self.update_prepping {
            return;
        }
        let ru = self.settings.lang == "ru";
        let version = core::installed_or_folder_version(&self.env);
        let ver_txt = if version.is_empty() || version == "0.0.0" {
            self.lv("последняя доступная", "latest available").to_string()
        } else {
            version
        };
        let old_name = self
            .env
            .base
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "zapret".into());
        let parent = self
            .env
            .base
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| self.env.base.clone());
        let backup_preview = parent
            .join(format!("{old_name} backup <дата>"))
            .display()
            .to_string();
        let backup_note = if self.settings.create_backup {
            if ru {
                format!(
                    "Бэкап: будет создан рядом с папкой zapret ({backup_preview})."
                )
            } else {
                format!(
                    "Backup: will be created next to the zapret folder ({backup_preview})."
                )
            }
        } else if ru {
            "Бэкап отключён в настройках — восстановить прежние файлы после переустановки будет нельзя.".to_string()
        } else {
            "Backup is disabled in settings — the previous files cannot be restored after the reinstall.".to_string()
        };
        let foreign_count = core::count_foreign_files(&self.env);
        let foreign_note = if foreign_count > 0 {
            if ru {
                format!(
                    "\n\nПосторонние файлы в папке: {foreign_count} — также будут удалены."
                )
            } else {
                format!(
                    "\n\nUnrelated files in the folder: {foreign_count} — they will also be deleted."
                )
            }
        } else {
            String::new()
        };
        let hide_note = if self.settings.hide_windivert {
            if ru {
                "\n\nСкрытие WinDivert включено: после переустановки скрытые файлы будут применены заново.".to_string()
            } else {
                "\n\nWinDivert hiding is enabled: the hidden files will be re-applied after the reinstall.".to_string()
            }
        } else {
            String::new()
        };
        let bypass_needed = self.status.winws
            || self.status.service == "running"
            || self.status.service == "stopped";
        let bypass_note = if bypass_needed {
            if ru {
                "\n\nТекущий обход будет остановлен и после переустановки восстановлен, если его стратегия есть в новой версии."
            } else {
                "\n\nThe current bypass will be stopped and restored after the reinstall if its strategy exists in the new version."
            }
        } else {
            ""
        };
        let body = if ru {
            format!(
                "Текущая папка zapret будет полностью заменена официальными файлами версии {ver_txt}. Будут удалены изменённые и дополнительные файлы, включая пользовательские стратегии и результаты тестов; официальные списки будут заменены файлами из архива. Настройки приложения сохранятся.{foreign_note}\n\nПользовательские списки (list-general-user.txt, list-exclude-user.txt, ipset-exclude-user.txt) сохранятся, если включён флажок «Сохранить пользовательские списки» ниже.\n\n{backup_note}{hide_note}{bypass_note}"
            )
        } else {
            format!(
                "The current zapret folder will be completely replaced with the official files of version {ver_txt}. Modified and extra files will be deleted, including custom strategies and test results; the official lists will be replaced with the files from the archive. The app settings are kept.{foreign_note}\n\nUser lists (list-general-user.txt, list-exclude-user.txt, ipset-exclude-user.txt) are kept when the “Keep user lists” checkbox below is enabled.\n\n{backup_note}{hide_note}{bypass_note}"
            )
        };
        // Default on: most users expect their own lists to survive a reinstall.
        // The generic modal warns when the checkbox is cleared.
        self.modal_check = Some((
            self.lv("Сохранить пользовательские списки", "Keep user lists")
                .to_string(),
            true,
        ));
        self.modal_check_warn = true;
        self.modal = Some(Modal {
            title: self
                .lv("Переустановить zapret?", "Reinstall zapret?")
                .to_string(),
            body,
            cmds: vec![
                (
                    self.lv("Переустановить", "Reinstall").to_string(),
                    ModalCmd::ReinstallZapret,
                ),
                (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
            ],
        });
    }

    pub(super) fn start_reinstall(&mut self, preserve_user_lists: bool) {
        if self.busy || self.update_prepping || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        if !self.env.base.is_dir() {
            self.notify(
                NoticeKind::Error,
                self.lv(
                    "Папка zapret не найдена.",
                    "The zapret folder was not found.",
                )
                .to_string(),
            );
            return;
        }
        self.integrity_dialog_open = false;
        // A manual reinstall supersedes a staged automatic update.
        self.shared.auto_cancel.store(true, Ordering::SeqCst);
        self.update_prepping = true;
        self.reinstall_prepping = true;
        self.pending_plan = None;
        self.pending_auto = false;
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self
            .lv("Переустановка zapret", "Reinstalling zapret")
            .to_string();
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::Update(core::UpdatePhase::Starting));
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let env = self.env.clone();
        let tx = self.tx.clone();
        let keep = self.settings.keep_backups;
        let backup = self.settings.create_backup;
        std::thread::spawn(move || {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            let mut progress = |value: f32, stage: core::UpdatePhase| {
                let _ = tx.send(Msg::UpdateProgress {
                    value,
                    stage,
                    auto: false,
                });
            };
            let cancel = AtomicBool::new(false);
            match update::prepare_reinstall(
                &env,
                keep,
                backup,
                preserve_user_lists,
                &cancel,
                &mut log,
                &mut progress,
            ) {
                Ok(plan) => {
                    let _ = tx.send(Msg::UpdatePrepared { plan, auto: false });
                }
                Err(error) => {
                    if error == "github" {
                        let _ = tx.send(Msg::GithubOffline);
                    }
                    let _ = tx.send(Msg::UpdatePrepareFailed { error, auto: false });
                }
            }
        });
    }

    pub(super) fn start_update(&mut self, remote: String) {
        if self.update_prepping {
            return;
        }
        if self.shared.testing.load(Ordering::SeqCst) || self.busy {
            self.remote_new = Some(remote);
            return;
        }
        // A manual install supersedes a staged automatic one.
        self.shared.auto_cancel.store(true, Ordering::SeqCst);
        self.update_prepping = true;
        self.pending_plan = None;
        self.pending_auto = false;
        self.remote_new = Some(remote.clone());
        let keep = self.settings.keep_backups;
        let backup = self.settings.create_backup;
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = format!(
            "{} {}",
            self.l("Установка обновления", "Installing update"),
            remote
        );
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::Update(core::UpdatePhase::Starting));
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let env = self.env.clone();
        let tx = self.tx.clone();
        let version = remote.clone();
        std::thread::spawn(move || {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            let mut progress = |value: f32, stage: core::UpdatePhase| {
                let _ = tx.send(Msg::UpdateProgress {
                    value,
                    stage,
                    auto: false,
                });
            };
            let cancel = AtomicBool::new(false);
            match update::prepare_download(
                &env,
                &version,
                keep,
                backup,
                &cancel,
                &mut log,
                &mut progress,
            ) {
                Ok(plan) => {
                    let _ = tx.send(Msg::UpdatePrepared { plan, auto: false });
                }
                Err(error) => {
                    if error == "github" {
                        let _ = tx.send(Msg::GithubOffline);
                    }
                    let _ = tx.send(Msg::UpdatePrepareFailed { error, auto: false });
                }
            }
        });
    }

    /// Starts a staged in-place/swap install of a backup folder (rollback).
    pub(super) fn start_rollback(&mut self, backup: PathBuf) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) || self.update_prepping {
            return;
        }
        if !backup.is_dir() {
            self.notify(
                NoticeKind::Error,
                self.lv("Папка бэкапа не найдена.", "The backup folder was not found.")
                    .to_string(),
            );
            return;
        }
        self.update_prepping = true;
        self.pending_plan = None;
        self.pending_auto = false;
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self.lv("Возврат версии", "Restoring version").to_string();
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::Update(core::UpdatePhase::Starting));
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let env = self.env.clone();
        let tx = self.tx.clone();
        let keep = self.settings.keep_backups;
        let backup_enabled = self.settings.create_backup;
        std::thread::spawn(move || {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            let mut progress = |value: f32, stage: core::UpdatePhase| {
                let _ = tx.send(Msg::UpdateProgress {
                    value,
                    stage,
                    auto: false,
                });
            };
            let cancel = AtomicBool::new(false);
            match update::prepare_from_dir(
                &env,
                &backup,
                keep,
                backup_enabled,
                &cancel,
                &mut log,
                &mut progress,
            ) {
                Ok(plan) => {
                    let _ = tx.send(Msg::UpdatePrepared { plan, auto: false });
                }
                Err(error) => {
                    let _ = tx.send(Msg::UpdatePrepareFailed { error, auto: false });
                }
            }
        });
    }

    /// Applies a prepared plan when it is safe. `force` is used for a manual
    /// click or when the user closes the app with an update waiting.
    pub(super) fn try_apply_pending(&mut self, ctx: &egui::Context, force: bool) {
        if self.update_prepping {
            return;
        }
        let Some(plan) = self.pending_plan.clone() else {
            return;
        };
        let auto = self.pending_auto;
        if auto && self.settings.update_mode != "auto" {
            // The user switched update checking off while the update was
            // being staged; discard it instead of restarting the app.
            if let Some(p) = self.pending_plan.take() {
                update::discard(&p);
            }
            self.pending_auto = false;
            tray::set_pending_update(false);
            return;
        }
        if !force {
            // Never apply an automatic or queued update over unsaved list
            // edits; the user must save or explicitly discard them first.
            if self.has_unsaved_lists() {
                return;
            }
            if self.busy
                || self.shared.testing.load(Ordering::SeqCst)
                || self.modal.is_some()
                || self.notif_open
            {
                return;
            }
            if auto {
                // Never close the window while the user is working in it; the
                // staged update waits for the tray, an unfocused window or an
                // idle minute, or it is applied on exit.
                let active = self.window_focused
                    && tray::main_window_visible()
                    && self.last_user_input.elapsed() < Duration::from_secs(180);
                if active {
                    self.update_state = UpdateState::Waiting;
                    return;
                }
            }
        }
        self.pending_plan = None;
        self.pending_auto = false;
        if !self.begin_apply(plan.clone(), auto, ctx) {
            // The helper could not start. Keep the staged plan so the user can
            // retry from the header or on the next exit.
            self.pending_plan = Some(plan);
            self.pending_auto = auto;
            self.update_state = UpdateState::Ready;
        }
        tray::set_pending_update(self.pending_plan.is_some());
    }

    /// Stops the bypass, records its state, starts the detached helper and
    /// closes the window. The helper swaps/installs and starts us again.
    pub(super) fn begin_apply(&mut self, plan: update::Plan, auto: bool, ctx: &egui::Context) -> bool {
        // A clean reinstall may repair a folder whose zapret files are
        // missing, so it only needs the folder itself to exist.
        if (!self.env.valid() && !plan.reinstall) || !self.env.base.is_dir() {
            self.notify(
                NoticeKind::Error,
                self.lv("Файлы zapret не найдены.", "zapret files were not found.")
                    .to_string(),
            );
            return false;
        }
        // The background worker may be applying an automatic update right now.
        if self.shared.apply_claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        let state = update::BypassState::capture(&self.env, self.last_manual.as_deref());
        self.push_zapret_log("[UPDATE] Stopping the bypass before the folder switch...");
        update::stop_bypass(&self.env);
        self.push_zapret_log(&format!(
            "[UPDATE] Bypass stopped ({}: {}), starting helper...",
            state.kind,
            if state.strategy.is_empty() {
                "-"
            } else {
                &state.strategy
            }
        ));
        let noelevate = !self.is_admin;
        match update::start_helper(
            &plan,
            &state,
            auto,
            !auto,
            self.settings.auto_select,
            self.settings.start_with_windows,
            noelevate,
        ) {
            Ok(()) => {
                self.quitting = true;
                self.save_settings();
                self.push_zapret_log("[UPDATE] Helper started; closing the app.");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                true
            }
            Err(e) => {
                self.shared.apply_claimed.store(false, Ordering::SeqCst);
                self.push_zapret_log(&format!("[ERROR] Could not start the update helper: {e}"));
                let env = self.env.clone();
                let mut log = |s: &str| self.push_zapret_log(s);
                let restored = update::restore_bypass(&env, &state, &mut log);
                let text = if plan.reinstall {
                    if restored {
                        self.lv(
                            "Не удалось запустить переустановку zapret. Обход восстановлен.",
                            "Could not start the zapret reinstall. The bypass was restored.",
                        )
                        .to_string()
                    } else {
                        self.lv(
                            "Не удалось запустить переустановку zapret и восстановить обход. Запустите стратегию вручную.",
                            "Could not start the zapret reinstall or restore the bypass. Start a strategy manually.",
                        )
                        .to_string()
                    }
                } else if restored {
                    self.lv(
                        "Не удалось запустить установку обновления. Обход восстановлен.",
                        "Could not start the update installer. The bypass was restored.",
                    )
                    .to_string()
                } else {
                    self.lv(
                        "Не удалось запустить установку обновления и восстановить обход. Запустите стратегию вручную.",
                        "Could not start the update installer or restore the bypass. Start a strategy manually.",
                    )
                    .to_string()
                };
                self.notify(NoticeKind::Error, text);
                false
            }
        }
    }

    pub(super) fn handle_update_result(&mut self, res: update::UpdateResult) {
        let ru = self.settings.lang == "ru";
        if res.recorded != "1" {
            update::append_history(&update::HistoryEntry {
                ts: core::now_string(),
                from: res.from.clone(),
                to: res.to.clone(),
                mode: res.mode.clone(),
                result: res.status.clone(),
                backup: res.backup.clone(),
                strategy: res.strategy.clone(),
                launch: res.launch.clone(),
                preserved: res.preserved.clone(),
                error: res.error.clone(),
            });
        }
        let restored = res.bypass_restored == "1" || res.launch == "none";
        let text = if res.status == "ok" {
            let prefix = match res.mode.as_str() {
                "auto" => {
                    if ru {
                        "zapret обновлён"
                    } else {
                        "zapret updated"
                    }
                }
                "rollback" => {
                    if ru {
                        "Версия возвращена"
                    } else {
                        "Version restored"
                    }
                }
                "reinstall" => {
                    if ru {
                        "zapret переустановлен"
                    } else {
                        "zapret reinstalled"
                    }
                }
                _ => {
                    if ru {
                        "Обновление установлено"
                    } else {
                        "Update installed"
                    }
                }
            };
            let mut t = if res.mode == "reinstall" {
                format!("{prefix}: {}.", res.to)
            } else {
                format!("{prefix}: {} → {}.", res.from, res.to)
            };
            if !restored {
                t.push(' ');
                t.push_str(if ru {
                    "Обход не удалось запустить автоматически — выберите стратегию или включите автоподбор стратегий."
                } else {
                    "The bypass could not be restarted automatically — choose a strategy or enable strategy auto-selection."
                });
            } else if !ru {
                t.push_str(" The bypass was restored.");
            } else {
                t.push_str(" Обход восстановлен.");
            }
            (if restored {
                NoticeKind::Success
            } else {
                NoticeKind::Warning
            }, t)
        } else if res.status == "rolled_back" {
            (
                NoticeKind::Error,
                if res.mode == "reinstall" {
                    if ru {
                        "Переустановка не удалась. Предыдущие файлы восстановлены.".to_string()
                    } else {
                        "The reinstall failed. The previous files were restored.".to_string()
                    }
                } else if ru {
                    format!(
                        "Обновление не удалось. Предыдущая версия {} восстановлена.",
                        res.from
                    )
                } else {
                    format!(
                        "The update failed. The previous version {} was restored.",
                        res.from
                    )
                },
            )
        } else {
            (
                NoticeKind::Error,
                if res.mode == "reinstall" {
                    if ru {
                        "Не удалось переустановить zapret. Файлы не изменены.".to_string()
                    } else {
                        "Could not reinstall zapret. The files were not changed.".to_string()
                    }
                } else if ru {
                    "Не удалось обновить zapret. Файлы не изменены.".to_string()
                } else {
                    "Could not update zapret. The files were not changed.".to_string()
                },
            )
        };
        self.push_zapret_log(&format!(
            "[UPDATE] Result: status={} {} -> {} mode={}",
            res.status, res.from, res.to, res.mode
        ));
        self.notify(text.0, text.1);
        if res.mode == "rollback" && res.status == "ok" {
            update::set_hold(&res.from);
            self.push_zapret_log(&format!(
                "[AUTO] {}{}",
                self.l(
                    "Автообновление приостановлено для версии ",
                    "Auto-update paused for version "
                ),
                res.from
            ));
        }
        if res.status == "ok" {
            core::clear_saved_integrity();
            self.integrity = None;
            self.integrity_error = false;
            self.integrity_dialog_open = false;
            self.trigger_auto_integrity();
        }
        self.update_state = if res.status == "ok" {
            UpdateState::UpToDate
        } else {
            UpdateState::Error
        };
        self.remote_new = None;
        self.status = core::read_status(&self.env);
        self.strategies = self.env.strategies();
        self.zapret_ver = core::local_version(&self.env);
        self.game_mode = self.status.game_mode;
        self.gf_tcp = self.status.gf_tcp.clone();
        self.gf_udp = self.status.gf_udp.clone();
        self.ipset_mode = self.status.ipset.clone();
        self.youtube_ws = self.status.youtube_ws.clone();
        self.refresh_profile();
        if self.env.valid() && self.profile.has_active_fakes {
            core::ensure_fake_defaults(&self.env);
            self.sync_fakes_selection();
        }
        if core::desktop_shortcut_exists() {
            let _ = core::create_desktop_shortcut();
        }
        if self.settings.auto_select && res.mode == "auto" && self.profile.has_tests {
            self.shared.auto_enabled.store(true, Ordering::SeqCst);
            self.shared
                .auto_trigger
                .store(self.settings.auto_select_mode == "trigger", Ordering::SeqCst);
            if self.settings.auto_select_mode == "trigger" {
                self.push_zapret_log(
                    "[AUTO] Strategy auto-selection stays in trigger mode after the update.",
                );
            } else {
                *core::lock(&self.shared.next_run) = Instant::now() + Duration::from_secs(5);
                self.push_zapret_log("[AUTO] Strategy auto-selection scheduled after the update.");
            }
        }
    }

    pub(super) fn manager_update_error_text(&self, code: &str) -> String {
        let key = code.split(':').next().unwrap_or(code).trim();
        let ru = self.settings.lang == "ru";
        match key {
            "http" => {
                if ru {
                    "Сервер обновлений вернул ошибку: релиз ещё не опубликован или недоступен на GitHub.".to_string()
                } else {
                    "The update server returned an error: the release is not published or unavailable on GitHub.".to_string()
                }
            }
            "launch_failed" => {
                if ru {
                    "Новая версия не запустилась; восстановлена и запущена предыдущая версия.".to_string()
                } else {
                    "The new version failed to start; the previous version was restored and launched.".to_string()
                }
            }
            "old_process_running" => {
                if ru {
                    "Предыдущий экземпляр приложения не завершился; обновление отменено.".to_string()
                } else {
                    "The previous app instance did not exit; the update was cancelled.".to_string()
                }
            }
            "swap" => {
                if ru {
                    "Не удалось заменить файл приложения. Текущая версия сохранена.".to_string()
                } else {
                    "Could not replace the application file. The current version was preserved.".to_string()
                }
            }
            "verify" => {
                if ru {
                    "Скачанный файл не прошёл проверку после замены; выполнена попытка отката.".to_string()
                } else {
                    "The downloaded file failed verification after replacement; rollback was attempted.".to_string()
                }
            }
            "restore_failed" => {
                if ru {
                    "Не удалось восстановить предыдущий файл приложения. Воспользуйтесь резервной копией вручную.".to_string()
                } else {
                    "Could not restore the previous application file. Use a backup manually.".to_string()
                }
            }
            "rollback_launch_failed" => {
                if ru {
                    "Предыдущая версия восстановлена, но не запустилась автоматически. Запустите ZapretDeck вручную.".to_string()
                } else {
                    "The previous version was restored but did not start automatically. Start ZapretDeck manually.".to_string()
                }
            }
            "copy" => {
                if ru {
                    "Не удалось скопировать файл обновления в папку с программой.".to_string()
                } else {
                    "Could not copy the update file into the application folder.".to_string()
                }
            }
            "backup" => {
                if ru {
                    "Не удалось создать резервную копию перед обновлением. Обновление отменено.".to_string()
                } else {
                    "Could not create a backup before updating. The update was cancelled.".to_string()
                }
            }
            "missing_file" => {
                if ru {
                    "Файл приложения или обновления не найден. Обновление отменено.".to_string()
                } else {
                    "The application or update file was not found. The update was cancelled.".to_string()
                }
            }            "github" => {
                if ru {
                    "Не удалось получить сведения об обновлении с GitHub. Проверьте подключение к интернету.".to_string()
                } else {
                    "Could not fetch update information from GitHub. Check your internet connection.".to_string()
                }
            }
            "manifest" => {
                if ru {
                    "Файл описания обновления повреждён или имеет неверный формат.".to_string()
                } else {
                    "The update manifest is damaged or has an invalid format.".to_string()
                }
            }
            "download" => {
                if ru {
                    "Не удалось скачать обновление. Попробуйте позже.".to_string()
                } else {
                    "Could not download the update. Try again later.".to_string()
                }
            }
            "cancelled" => {
                if ru {
                    "Загрузка обновления отменена.".to_string()
                } else {
                    "The update download was cancelled.".to_string()
                }
            }
            "size" => {
                if ru {
                    "Размер скачанного файла не совпадает с указанным в описании обновления.".to_string()
                } else {
                    "The downloaded file size does not match the update manifest.".to_string()
                }
            }
            "sha256" => {
                if ru {
                    "Контрольная сумма скачанного обновления не совпадает. Файл удалён.".to_string()
                } else {
                    "The downloaded update checksum does not match. The file was removed.".to_string()
                }
            }
            "pe" => {
                if ru {
                    "Скачанный файл не является исполняемым файлом Windows.".to_string()
                } else {
                    "The downloaded file is not a Windows executable.".to_string()
                }
            }
            "helper" => {
                if ru {
                    "Не удалось запустить помощник обновления. Текущая версия не изменена.".to_string()
                } else {
                    "Could not start the update helper. The current version was not changed.".to_string()
                }
            }
            "busy" => {
                if ru {
                    "Дождитесь завершения текущей операции или сохраните изменения списков.".to_string()
                } else {
                    "Wait for the current operation to finish or save your list changes.".to_string()
                }
            }
            "missing" => {
                if ru {
                    "Скачанный файл обновления не найден. Повторите загрузку.".to_string()
                } else {
                    "The downloaded update file was not found. Download it again.".to_string()
                }
            }
            _ => {
                if ru {
                    "Не удалось выполнить обновление ZapretDeck. Подробности — в журнале обновлений.".to_string()
                } else {
                    "Could not update ZapretDeck. See the update history for details.".to_string()
                }
            }
        }
    }

    pub(super) fn manager_update_can_apply(&self) -> bool {
        !self.busy
            && !self.dpi_running
            && !self.update_prepping
            && self.pending_plan.is_none()
            && !self.has_unsaved_lists()
            && !self.shared.testing.load(Ordering::SeqCst)
            && !self.shared.op_busy.load(Ordering::SeqCst)
            && !self.shared.update_running.load(Ordering::SeqCst)
            && !self.shared.lists_running.load(Ordering::SeqCst)
            && !self.shared.tgproxy_busy.load(Ordering::SeqCst)
            && !self.shared.dpi_op_busy.load(Ordering::SeqCst)
            && !self.shared.apply_claimed.load(Ordering::SeqCst)
    }

    pub(super) fn start_manager_check(&mut self, manual: bool) {
        if matches!(
            self.manager_update_state,
            ManagerUpdateState::Checking
                | ManagerUpdateState::Downloading
                | ManagerUpdateState::Installing
        ) {
            return;
        }
        self.manager_update_state = ManagerUpdateState::Checking;
        self.manager_error = None;
        let tx = self.tx.clone();
        let cwd = self.env.base.clone();
        std::thread::spawn(move || {
            let result = update::fetch_manager_release(&cwd);
            let _ = tx.send(Msg::ManagerChecked { result, manual });
        });
    }

    pub(super) fn start_manager_download(
        &mut self,
        release: update::ManagerRelease,
        auto: bool,
        install_after: bool,
    ) {
        if self.busy
            || self.shared.testing.load(Ordering::SeqCst)
            || self.shared.op_busy.load(Ordering::SeqCst)
        {
            if install_after {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Дождитесь завершения текущей операции, затем повторите установку обновления.",
                        "Wait for the current operation to finish, then retry the update installation.",
                    ),
                );
            }
            return;
        }
        let dest = update::manager_download_path(&release.version);
        let cancel = Arc::new(AtomicBool::new(false));
        let tx = self.tx.clone();
        let rel = release.clone();
        self.manager_update_state = ManagerUpdateState::Downloading;
        self.manager_remote = Some(release);
        self.manager_auto = auto;
        self.manager_install_after_download = install_after;
        self.manager_error = None;
        self.shared.op_busy.store(true, Ordering::SeqCst);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self
            .lv(
                "Загрузка обновления ZapretDeck",
                "Downloading ZapretDeck update",
            )
            .to_string();
        self.busy_started = Some(Instant::now());
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::ManagerUpdate(ModulePhase::Download));
        self.progress_indeterminate = true;
        self.progress_cancel = Some(cancel.clone());
        self.push_app_log(&format!(
            "[UPDATE] Downloading ZapretDeck v{}...",
            rel.version
        ));
        std::thread::spawn(move || {
            let mut progress = |frac: Option<f32>| {
                let _ = tx.send(Msg::ManagerProgress(frac));
            };
            let result = update::download_manager_update(&rel, &dest, &cancel, &mut progress);
            let result = match result {
                Ok(()) => Ok(rel),
                Err(e) => Err(e),
            };
            let _ = tx.send(Msg::ManagerDownloaded { result });
        });
    }

    pub(super) fn begin_manager_apply(&mut self, auto: bool) -> bool {
        let Some(release) = self.manager_remote.clone() else {
            return false;
        };
        if !self.manager_update_can_apply() {
            if !auto {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Сейчас нельзя установить обновление: завершите текущую операцию или сохраните изменения списков.",
                        "The update cannot be installed right now: finish the current operation or save your list changes.",
                    ),
                );
            }
            return false;
        }
        if self.shared.apply_claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        let new_exe = update::manager_download_path(&release.version);
        if !new_exe.is_file() {
            self.shared.apply_claimed.store(false, Ordering::SeqCst);
            self.manager_update_state = ManagerUpdateState::Error;
            self.manager_error = Some("missing".into());
            self.notify(
                NoticeKind::Error,
                self.manager_update_error_text("missing"),
            );
            return false;
        }
        let target = match std::env::current_exe() {
            Ok(p) => p,
            Err(_) => {
                self.shared.apply_claimed.store(false, Ordering::SeqCst);
                self.manager_update_state = ManagerUpdateState::Error;
                self.manager_error = Some("helper".into());
                return false;
            }
        };
        update::clear_manager_hold();
        let job = update::ManagerUpdateJob {
            target,
            new_exe,
            old_version: core::APP_VERSION.to_string(),
            new_version: release.version.clone(),
            background: !tray::main_window_visible(),
            noelevate: !self.is_admin,
            create_backup: self.settings.manager_create_backup,
            keep_backups: self.settings.manager_keep_backups,
            restore: false,
        };
        self.push_app_log(&format!(
            "[UPDATE] Starting ZapretDeck update: v{} -> v{}",
            core::APP_VERSION, release.version
        ));
        match update::start_manager_helper(&job) {
            Ok(()) => {
                self.manager_update_state = ManagerUpdateState::Installing;
                self.save_settings();
                self.quitting = true;
                self.push_app_log("[UPDATE] Helper started; restarting...");
                tray::shutdown();
                std::process::exit(0);
            }
            Err(e) => {
                self.shared.apply_claimed.store(false, Ordering::SeqCst);
                self.manager_update_state = ManagerUpdateState::Error;
                self.manager_error = Some("helper".into());
                self.push_app_log(&format!(
                    "[ERROR] Could not start manager update helper: {e}"
                ));
                self.notify(NoticeKind::Error, self.manager_update_error_text("helper"));
                false
            }
        }
    }

    pub(super) fn begin_manager_restore(&mut self, path: PathBuf) -> bool {
        if !path.is_file() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Файл резервной копии не найден.",
                    "The backup file was not found.",
                ),
            );
            return false;
        }
        if !self.manager_update_can_apply() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сейчас нельзя восстановить версию: завершите текущую операцию или сохраните изменения списков.",
                    "The version cannot be restored right now: finish the current operation or save your list changes.",
                ),
            );
            return false;
        }
        if self.shared.apply_claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        let target = match std::env::current_exe() {
            Ok(p) => p,
            Err(_) => {
                self.shared.apply_claimed.store(false, Ordering::SeqCst);
                return false;
            }
        };
        let version = update::list_manager_backups()
            .into_iter()
            .find(|b| b.path == path)
            .map(|b| {
                if b.version.is_empty() {
                    "unknown".to_string()
                } else {
                    b.version
                }
            })
            .unwrap_or_else(|| "unknown".to_string());
        update::clear_manager_hold();
        let job = update::ManagerUpdateJob {
            target,
            new_exe: path,
            old_version: core::APP_VERSION.to_string(),
            new_version: version.clone(),
            background: !tray::main_window_visible(),
            noelevate: !self.is_admin,
            create_backup: false,
            keep_backups: self.settings.manager_keep_backups,
            restore: true,
        };
        self.manager_update_state = ManagerUpdateState::Installing;
        self.push_app_log(&format!(
            "[UPDATE] Restoring ZapretDeck v{version} from backup..."
        ));
        match update::start_manager_helper(&job) {
            Ok(()) => {
                self.save_settings();
                self.quitting = true;
                self.push_app_log("[UPDATE] Restore helper started; restarting...");
                tray::shutdown();
                std::process::exit(0);
            }
            Err(e) => {
                self.shared.apply_claimed.store(false, Ordering::SeqCst);
                self.manager_update_state = ManagerUpdateState::Error;
                self.manager_error = Some("helper".into());
                self.push_app_log(&format!(
                    "[ERROR] Could not start manager restore helper: {e}"
                ));
                self.notify(NoticeKind::Error, self.manager_update_error_text("helper"));
                false
            }
        }
    }

    pub(super) fn open_manager_restore_dialog(&mut self) {
        let backups = update::list_manager_backups();
        if backups.is_empty() {
            self.modal = Some(Modal {
                title: self
                    .lv("Восстановление ZapretDeck", "Restore ZapretDeck")
                    .to_string(),
                body: self
                    .lv(
                        "Резервных копий ZapretDeck пока нет. Они создаются перед обновлением, если включено резервное копирование.",
                        "There are no ZapretDeck backups yet. They are created before an update when backup creation is enabled.",
                    )
                    .to_string(),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        let mut cmds: Vec<(String, ModalCmd)> = Vec::new();
        for b in backups.into_iter().take(6) {
            let label = if b.version.is_empty() {
                b.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "backup".into())
            } else {
                format!("v{}", b.version)
            };
            cmds.push((label, ModalCmd::ManagerRestore(b.path)));
        }
        cmds.push((self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close));
        self.modal = Some(Modal {
            title: self
                .lv(
                    "Восстановить ZapretDeck из бэкапа?",
                    "Restore ZapretDeck from backup?",
                )
                .to_string(),
            body: self
                .lv(
                    "Выберите версию. Текущий ZapretDeck.exe будет заменён выбранной резервной копией, приложение автоматически перезапустится.",
                    "Choose a version. The current ZapretDeck.exe will be replaced with the selected backup and the app will restart automatically.",
                )
                .to_string(),
            cmds,
        });
    }

    pub(super) fn open_manager_history(&mut self) {
        let entries = update::load_manager_history();
        let ru = self.settings.lang == "ru";
        let body = if entries.is_empty() {
            self.lv(
                "История обновлений ZapretDeck пока пуста.",
                "ZapretDeck update history is empty.",
            )
        } else {
            let mut out = String::new();
            for e in entries.iter().rev().take(20) {
                let result = match e.result.as_str() {
                    "ok" => {
                        if ru {
                            "установлено"
                        } else {
                            "installed"
                        }
                    }
                    "restored" => {
                        if ru {
                            "восстановлено"
                        } else {
                            "restored"
                        }
                    }
                    "rolled_back" => {
                        if ru {
                            "откат"
                        } else {
                            "rolled back"
                        }
                    }
                    _ => {
                        if ru {
                            "ошибка"
                        } else {
                            "failed"
                        }
                    }
                };
                let mut line = format!("{} · v{} → v{} · {}", e.ts, e.from, e.to, result);
                if !e.error.is_empty() {
                    line.push_str(" · ");
                    line.push_str(&self.manager_update_error_text(&e.error));
                }
                out.push_str(&line);
                out.push('\n');
            }
            out
        };
        self.modal = Some(Modal {
            title: self
                .lv(
                    "История обновлений ZapretDeck",
                    "ZapretDeck update history",
                )
                .to_string(),
            body,
            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
        });
    }

    pub(super) fn open_update_history(&mut self) {
        let history = update::load_history();
        if history.is_empty() {
            self.modal = Some(Modal {
                title: self
                    .lv("История обновлений", "Update history")
                    .to_string(),
                body: self
                    .lv(
                        "Обновлений пока не было.",
                        "There have been no updates yet.",
                    )
                    .to_string(),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        let ru = self.settings.lang == "ru";
        let mut body = String::new();
        let mut rollback: Option<PathBuf> = None;
        for e in history.iter().take(15) {
            let mode = match e.mode.as_str() {
                "auto" => {
                    if ru {
                        "авто"
                    } else {
                        "auto"
                    }
                }
                "rollback" => {
                    if ru {
                        "возврат"
                    } else {
                        "rollback"
                    }
                }
                "reinstall" => {
                    if ru {
                        "переустановка"
                    } else {
                        "reinstall"
                    }
                }
                _ => {
                    if ru {
                        "вручную"
                    } else {
                        "manual"
                    }
                }
            };
            let result = match e.result.as_str() {
                "ok" => {
                    if ru {
                        "успешно"
                    } else {
                        "ok"
                    }
                }
                "rolled_back" => {
                    if ru {
                        "откат"
                    } else {
                        "rolled back"
                    }
                }
                _ => {
                    if ru {
                        "ошибка"
                    } else {
                        "failed"
                    }
                }
            };
            body.push_str(&format!(
                "{}  {} → {}  ({}, {})\n",
                e.ts, e.from, e.to, mode, result
            ));
            if !e.backup.is_empty() {
                body.push_str(&format!("  {}: {}\n", if ru { "бэкап" } else { "backup" }, e.backup));
            }
            if e.result == "ok"
                && rollback.is_none()
                && !e.backup.is_empty()
                && std::path::Path::new(&e.backup).is_dir()
            {
                rollback = Some(PathBuf::from(&e.backup));
            }
        }
        let mut cmds = Vec::new();
        if let Some(path) = rollback {
            cmds.push((
                self.lv("Восстановить", "Restore").to_string(),
                ModalCmd::RollbackUpdate(path),
            ));
        }
        cmds.push((self.lv("Закрыть", "Close"), ModalCmd::Close));
        self.modal = Some(Modal {
            title: self
                .lv("История обновлений", "Update history")
                .to_string(),
            body,
            cmds,
        });
    }

    pub(super) fn download_zapret(&mut self) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        if self.env.valid() {
            // Nothing to download: behave like the WPF header button.
            self.apply_action(Action::CheckUpdates);
            return;
        }
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(ProgressStage::Update(core::UpdatePhase::Starting));
        self.spawn(
            self.lv("Скачивание zapret", "Downloading zapret"),
            OpKind::Update,
            |env, tx, cancel| {
                let remote = core::remote_version();
                let code = match remote {
                    Ok(remote) => {
                        let url = core::release_url(&remote);
                        let mut log = |s: &str| {
                            let _ = tx.send(Msg::Log(s.to_string()));
                        };
                        let mut progress = |value: f32, phase: core::UpdatePhase| {
                            let _ = tx.send(Msg::Progress {
                                value,
                                stage: ProgressStage::Update(phase),
                            });
                        };
                        let res = core::apply_update(
                            &env,
                            &url,
                            false,
                            None,
                            &mut log,
                            &mut progress,
                            &cancel,
                        );
                        if matches!(
                            res,
                            Err(core::UpdateError::Download(core::NetError::GithubUnavailable))
                        ) {
                            let _ = tx.send(Msg::GithubOffline);
                        }
                        if res.is_ok() {
                            0
                        } else {
                            1
                        }
                    }
                    Err(core::NetError::GithubUnavailable) => {
                        let _ = tx.send(Msg::GithubOffline);
                        1
                    }
                    Err(core::NetError::Failed) => 1,
                };
                let _ = tx.send(Msg::OpDone {
                    label: "Download zapret".into(),
                    code,
                    kind: OpKind::Update,
                });
            },
        );
    }

    pub(super) fn open_history(&mut self) {
        let mut sb = String::new();
        if self.settings.history.is_empty() {
            sb.push_str(self.l("История пуста.", "History is empty."));
        } else {
            sb.push_str(self.l(
                "Дата — стратегия — тест1 — тест2 — итог %",
                "Date — strategy — test1 — test2 — total %",
            ));
            sb.push('\n');
            for h in &self.settings.history {
                sb.push_str(&format!(
                    "{}  {} — {} — {} — {}\n",
                    h.ts, h.strategy, h.t1, h.t2, h.total
                ));
            }
        }
        self.modal = Some(Modal {
            title: self.lv("История тестов", "Test history"),
            body: sb,
            cmds: vec![
                (
                    self.lv("Очистить историю", "Clear history"),
                    ModalCmd::ClearHistory,
                ),
                (self.lv("Закрыть", "Close"), ModalCmd::Close),
            ],
        });
    }

}
