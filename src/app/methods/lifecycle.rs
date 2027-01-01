use super::*;

impl App {
    /// True while a test, update or another operation is running and the app
    /// data cleanup must not start.
    pub(in crate::app) fn cleanup_blocked(&self) -> bool {
        self.busy
            || self.update_prepping
            || self.shared.testing.load(Ordering::SeqCst)
            || self.shared.apply_claimed.load(Ordering::SeqCst)
            || (self.shared.update_running.load(Ordering::SeqCst)
                && !self.shared.auto_staged.load(Ordering::SeqCst))
    }

    /// Stops background activity and deletes everything created by the
    /// application (never the zapret files, backups or the shortcut).
    pub(in crate::app) fn cleanup_app_data(&mut self) -> bool {
        if self.cleanup_blocked() {
            return false;
        }
        if !core::active_dns_actions().is_empty() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сначала верните DNS для активного изменения (DPI‑детектор → «Журнал действий» → «Вернуть»), затем повторите сброс или удаление данных.",
                    "First restore DNS for the active change (DPI detector → “Action log” → “Restore”), then repeat the reset or data removal.",
                ),
            );
            return false;
        }
        if self.settings.hide_windivert
            || (self.env.valid() && core::hide_state(&self.env) != core::HideState::Normal)
        {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сначала выключите «Скрывать WinDivert от античитов», затем повторите сброс или удаление данных.",
                    "Turn off “Hide WinDivert from anti-cheats” first, then repeat the reset or data removal.",
                ),
            );
            return false;
        }
        if self.shared.apply_claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.shared.op_busy.store(true, Ordering::SeqCst);
        // Cancel a staged automatic update and stop the scheduler.
        self.shared.auto_cancel.store(true, Ordering::SeqCst);
        self.shared.auto_staged.store(false, Ordering::SeqCst);
        self.shared.update_check.store(false, Ordering::SeqCst);
        self.shared.auto_enabled.store(false, Ordering::SeqCst);
        self.shared.integrity_auto.store(false, Ordering::SeqCst);
        self.tgproxy_stop_native();
        tgproxy::stop_managed_process();
        tray::set_pending_update(false);
        if let Some(plan) = self.pending_plan.take() {
            update::discard(&plan);
        }
        self.pending_auto = false;
        self.pending_plan = None;
        // Remove our Windows integration and files, including persisted logs.
        // Stop any running DPI check and refuse new log lines so nothing is
        // written after cleanup.
        if self.dpi_running {
            self.dpi_cancel.store(true, Ordering::SeqCst);
            let pid = self.dpi_child_pid.load(Ordering::SeqCst);
            if pid != 0 {
                core::kill_tree(pid);
            }
        }
        self.no_save_on_exit = true;
        core::set_start_with_windows(false, false);
        clear_temp_files();
        update::clear_all_stages(&self.env);
        self.log.clear();
        self.log_gen = self.log_gen.wrapping_add(1);
        core::clear_app_logs();
        self.zapret_log.clear();
        self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
        core::clear_zapret_logs();
        self.integrity = None;
        self.integrity_error = false;
        self.integrity_dialog_open = false;
        core::clear_saved_integrity();
        update::clear_app_data();
        true
    }

    /// "Сбросить настройки": delete app data, skip saving on exit and start a
    /// fresh instance with default settings after this process closes.
    pub(in crate::app) fn reset_settings_and_restart(&mut self) {
        if !self.cleanup_app_data() {
            return;
        }
        self.no_save_on_exit = true;
        self.quitting = true;
        schedule_app_restart();
        tray::shutdown();
    }

    /// "Удалить данные приложения": delete app data, optionally backups and
    /// the desktop shortcut, then close without saving settings.
    pub(in crate::app) fn delete_app_data(&mut self, delete_extras: bool) {
        if !self.cleanup_app_data() {
            return;
        }
        if delete_extras {
            let _ = update::clear_backups(&self.env);
            let _ = update::clear_appdata_backups();
            let _ = core::remove_desktop_shortcut();
        }
        self.no_save_on_exit = true;
        self.quitting = true;
        tray::shutdown();
        if delete_extras {
            // Remove leftover empty folders after this process exits. When
            // backups are kept, the folder must stay for them. The installed
            // exe (outside AppData) runs the `--cleanup-dir` helper mode.
            if let Ok(exe) = std::env::current_exe() {
                update::schedule_dir_removal(&update::appdata_dir(), &exe);
            }
        }
    }
}
