use super::*;

impl App {
    /// Shows a toast through the priority queue. Errors preempt warnings and
    /// info/success; equal priorities keep FIFO order. Duplicate texts are
    /// coalesced both in the queue and on screen.
    pub(in crate::app) fn push_toast(&mut self, kind: NoticeKind, text: String) {
        if self.toast.as_ref().map_or(false, |(t, _)| t == &text) {
            return;
        }
        if self.toast_queue.iter().any(|item| item.text == text) {
            return;
        }
        let new_prio = notice_priority(kind);
        let current_prio = self.toast_kind.map(notice_priority).unwrap_or(0);
        if self.toast.is_some() && new_prio > current_prio {
            if let Some((old_text, _)) = self.toast.take() {
                if !self.toast_queue.iter().any(|item| item.text == old_text) {
                    self.toast_queue.push(ToastItem {
                        kind: self.toast_kind.unwrap_or(NoticeKind::Info),
                        text: old_text,
                    });
                }
            }
            self.toast = Some((text, Instant::now()));
            self.toast_kind = Some(kind);
        } else if self.toast.is_none() {
            self.toast = Some((text, Instant::now()));
            self.toast_kind = Some(kind);
        } else {
            self.toast_queue.push(ToastItem { kind, text });
        }
        self.toast_queue
            .sort_by_key(|item| std::cmp::Reverse(notice_priority(item.kind)));
        // Keep the queue short; lower-priority items are dropped first.
        while self.toast_queue.len() > 8 {
            self.toast_queue.pop();
        }
    }

    pub(in crate::app) fn pop_toast_queue(&mut self) {
        if self.toast_queue.is_empty() {
            self.toast = None;
            self.toast_kind = None;
            return;
        }
        let next = self.toast_queue.remove(0);
        self.toast = Some((next.text, Instant::now()));
        self.toast_kind = Some(next.kind);
    }

    pub(in crate::app) fn push_notice(&mut self, kind: NoticeKind, text: String, quiet: bool) {
        self.notices.insert(
            0,
            Notice {
                time: core::now_string(),
                text: text.clone(),
                kind,
                unread: !self.notif_open,
            },
        );
        if self.notices.len() > 300 {
            self.notices.truncate(300);
        }
        self.save_notices();
        if quiet {
            return;
        }
        self.push_toast(kind, text.clone());
        if !self.window_focused {
            tray::balloon("ZapretDeck", &text);
        }
    }

    /// Background success: keep the history entry and raise a tray balloon
    /// only when the window is not focused, never an in-app toast.
    pub(in crate::app) fn notify_background(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text.clone(), true);
        if !self.window_focused {
            tray::balloon("ZapretDeck", &text);
        }
    }

    /// Shows the single "GitHub is unreachable" notice for the current outage.
    /// Repeated failures (hourly scheduler, several buttons) stay silent until
    /// a GitHub request succeeds again and resets the episode.
    pub(in crate::app) fn note_github_unavailable(&mut self) {
        if self.github_notified {
            return;
        }
        self.github_notified = true;
        self.notify(
            NoticeKind::Error,
            self.lv(
                "GitHub недоступен. Проверьте подключение к интернету.",
                "GitHub is unreachable. Check your internet connection.",
            ),
        );
    }

    pub(in crate::app) fn note_github_ok(&mut self) {
        self.github_notified = false;
    }

    /// Separate notification for switching to the best strategy found by a
    /// finished test (both from the result dialog and from auto-select).
    pub(in crate::app) fn notify_best_selection(&mut self, name: &str, as_service: bool, quiet: bool) {
        let details = self
            .results
            .iter()
            .find(|s| s.name == name)
            .map(|s| {
                format!(
                    " (HTTP: {}, DPI: {}, {}: {})",
                    score_text(s.has_t1, s.t1),
                    score_text(s.has_t2, s.t2),
                    self.l("итог", "total"),
                    score_text(true, s.total)
                )
            })
            .unwrap_or_default();
        let action = if as_service {
            self.l("установка службой", "install as service")
        } else {
            self.l("запуск", "launch")
        };
        let text = format!(
            "{}: {}{} — {}.",
            self.l(
                "По результатам теста выбрана лучшая стратегия",
                "Best strategy selected from the test results"
            ),
            name,
            details,
            action
        );
        if quiet {
            self.notify_quiet(NoticeKind::Info, text);
        } else {
            self.notify(NoticeKind::Info, text);
        }
    }

    pub(in crate::app) fn save_notices(&self) {
        let path = notices_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut out = String::new();
        for n in &self.notices {
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                n.time,
                notice_kind_code(n.kind),
                escape_notice(&n.text)
            ));
        }
        let _ = core::write_atomic(&path, out.as_bytes());
    }

    pub(in crate::app) fn toast(&mut self, text: String) {
        self.notify(NoticeKind::Info, text);
    }

    pub(in crate::app) fn save_settings(&mut self) {
        self.settings.save();
    }

    /// Tray hover tooltip: current strategy and how the bypass is running.
    pub(in crate::app) fn refresh_tray_tip(&self) {
        let ru = self.settings.lang == "ru";
        let fallback = self.last_manual.clone().or_else(|| self.selected.clone());
        let tip = tray_tip(
            self.env.valid(),
            &self.status,
            ru,
            fallback.as_deref(),
        );
        tray::set_tooltip(&tip);
    }
}
