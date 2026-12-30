use super::*;

impl App {
    /// Shows a transient notification (in-app toast, no buttons), records it in
    /// the persisted history and, when the window is not focused, raises a
    /// Windows tray notification as well.
    pub(in crate::app) fn notify(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text, false);
    }

    /// Records the notification in the history without showing a toast or a
    /// tray balloon. Used by the scheduled auto-select so it stays unobtrusive.
    pub(in crate::app) fn notify_quiet(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text, true);
    }

    /// Friendly label of the fake packet that is active right now for `kind`.
    pub(in crate::app) fn fake_state_label(&self, kind: &str) -> String {
        let ru = self.settings.lang == "ru";
        match core::fake_source_for(&self.env, kind) {
            Some(n) => fake_title_for_source(&self.env, &n),
            None => {
                if ru {
                    "текущий файл (не из списка)".to_string()
                } else {
                    "current file (not in list)".to_string()
                }
            }
        }
    }

    /// Human-readable summary of the currently active fake packets, shown on
    /// the overview card and in the fakes dialog.
    pub(in crate::app) fn active_fakes_summary(&self) -> String {
        let ru = self.settings.lang == "ru";
        let (d, g) = (self.fake_state_label("discord"), self.fake_state_label("game"));
        if ru {
            format!("Сейчас: Discord — {d}; Игровой UDP — {g}.")
        } else {
            format!("Now: Discord — {d}; Game UDP — {g}.")
        }
    }

    /// Shows the result of a fake-packet change (replace/undo/reset), logs it
    /// and restarts a running bypass the same way it was started. If the
    /// bypass is not running, changes simply apply on the next start.
    pub(in crate::app) fn notify_fakes_changed(&mut self, kind: NoticeKind, base: String) {
        let st = core::read_status(&self.env);
        let running = st.service == "running" || st.winws;
        let note = if running {
            self.l(
                "Запущенный обход перезапускается.",
                "The running bypass is restarting.",
            )
        } else {
            self.l(
                "Обход не запущен — изменения применятся при следующем запуске.",
                "The bypass is not running — changes will apply on the next start.",
            )
        };
        let text = format!("{base} {note}");
        self.push_zapret_log(&format!("[INFO] {text}"));
        self.notify(kind, text);
        if running {
            self.restart_after_filter_change();
        }
    }

    /// Announces that a settings toggle was switched and to which state.
    pub(in crate::app) fn notify_toggle(&mut self, label: &str, on: bool) {
        let text = if self.settings.lang == "ru" {
            format!(
                "Тумблер «{}» переключён: {}.",
                label,
                if on { "включён" } else { "выключен" }
            )
        } else {
            format!(
                "Toggle “{}” switched {}.",
                label,
                if on { "on" } else { "off" }
            )
        };
        self.push_app_log(&format!("[UI] {text}"));
        self.notify_quiet(NoticeKind::Info, text);
    }
}
