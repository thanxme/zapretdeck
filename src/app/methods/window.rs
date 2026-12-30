use super::*;

impl App {
    pub(in crate::app) fn hide_to_tray(&mut self) {
        self.help_open = false;
        self.save_settings();
        tray::hide_main_window();
    }

    /// Asks once what the window close button should do. The answer is stored
    /// in the settings, so the question never appears again.
    pub(in crate::app) fn show_close_choice(&mut self) {
        let title = self.lv("Закрытие окна", "Close window");
        let body = self.lv(
            "Свернуть приложение в системный трей или закрыть его?\n\nВыбор запомнится, и вопрос больше не появится. Изменить его можно в разделе «Настройки приложения → Запуск и окно».",
            "Minimize the app to the system tray or close it?\n\nThe choice will be remembered and this question will not appear again. You can change it in “App settings → Launch and window”.",
        );
        let to_tray = self.lv("Свернуть в трей", "Minimize to tray");
        let exit = self.lv("Закрыть приложение", "Close app");
        self.modal_check = None;
        let cancel = self.lv("Отмена", "Cancel");
        self.modal = Some(Modal {
            title,
            body,
            cmds: vec![
                (to_tray, ModalCmd::CloseToTray),
                (exit, ModalCmd::ExitApp),
                (cancel, ModalCmd::Close),
            ],
        });
    }

    /// Handles the close button (custom title bar or the OS close request).
    /// Returns `true` when the window should stay open.
    pub(in crate::app) fn request_close(&mut self, ctx: &egui::Context) -> bool {
        let force_exit = tray::take_exit_request();
        // A staged update is applied on exit; the helper restarts the app.
        if self.pending_plan.is_some() && !self.quitting {
            // A plain X with "minimize to tray" keeps the app running; the
            // update applies once the window loses focus. An explicit Exit
            // applies it immediately.
            if !force_exit && self.pending_auto && self.settings.close_to_tray {
                self.hide_to_tray();
                return true;
            }
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.try_apply_pending(ctx, true);
            return self.pending_plan.is_some();
        }
        // The background worker may hold a ready auto update. Ask it to apply
        // now and stay in the tray until the helper takes over, so the
        // update is not lost when the window closes.
        if self.shared.auto_staged.load(Ordering::SeqCst) && !self.quitting {
            tray::force_apply();
            self.hide_to_tray();
            return true;
        }
        if force_exit {
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.quitting = true;
            self.save_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        }
        if !self.settings.close_ask_done {
            self.show_close_choice();
            return true;
        }
        if self.settings.close_to_tray {
            self.hide_to_tray();
            true
        } else {
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.quitting = true;
            self.save_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            false
        }
    }

    pub(in crate::app) fn clear_progress(&mut self) {
        self.progress = None;
        self.progress_view = 0.0;
        self.progress_stage = None;
        self.progress_indeterminate = false;
        self.busy_started = None;
        self.progress_cancel = None;
    }

    pub(in crate::app) fn spawn<F>(&mut self, label: String, kind: OpKind, f: F)
    where
        F: FnOnce(core::Env, UiSender, Arc<AtomicBool>) + Send + 'static,
    {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *core::lock(&self.shared.cancel) = Some(cancel.clone());
        self.shared.op_busy.store(true, Ordering::SeqCst);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label.clone();
        let env = self.env.clone();
        let tx = self.tx.clone();
        let op_kind = kind;
        std::thread::spawn(move || {
            f(env, tx.clone(), cancel);
            let _ = op_kind;
        });
    }
}
