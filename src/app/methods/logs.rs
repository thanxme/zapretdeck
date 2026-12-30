use super::*;

impl App {
    pub(in crate::app) fn show_missing_offer(&mut self) {
        self.update_state = UpdateState::Disabled;
        self.remote_new = None;
        self.modal = Some(Modal {
            title: self.lv("Файлы zapret не найдены", "zapret files not found"),
            body: self.lv(
                "zapret не найден в этом каталоге. Скачать и установить последнюю версию?",
                "zapret was not found in this folder. Download and install the latest version?",
            ),
            cmds: vec![
                (self.lv("Скачать", "Download"), ModalCmd::DownloadZapret),
                (self.lv("Позже", "Later"), ModalCmd::Close),
            ],
        });
    }

    pub(in crate::app) fn l<'a>(&'a self, ru: &'a str, en: &'a str) -> &'a str {
        if self.settings.lang == "ru" {
            ru
        } else {
            en
        }
    }

    pub(in crate::app) fn lv(&self, ru: &str, en: &str) -> String {
        self.l(ru, en).to_string()
    }

    pub(in crate::app) fn push_app_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::App);
    }

    pub(in crate::app) fn push_zapret_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Zapret);
    }

    pub(in crate::app) fn push_tg_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Tg);
    }

    pub(in crate::app) fn push_dpi_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Dpi);
    }

    pub(in crate::app) fn push_log_inner(&mut self, line: &str, target: LogTarget) {
        // After a reset/delete cleanup the app is exiting and must not
        // recreate the log files it has just removed.
        if self.quitting || self.no_save_on_exit {
            return;
        }
        let ts = core::now_string();
        let testing = self.shared.testing.load(Ordering::Relaxed);
        for raw in line.lines() {
            let clean = sanitize_log_line(raw);
            if clean.is_empty() || is_log_separator(&clean) {
                continue;
            }
            let (kind, tag, text) = classify_log_line(&clean, testing);
            let entry = LogEntry {
                ts: ts.clone(),
                tag,
                kind,
                text,
            };
            let dest = match target {
                LogTarget::App => LogDest::App,
                LogTarget::Zapret => LogDest::Zapret,
                LogTarget::Tg => LogDest::Tg,
                LogTarget::Dpi => LogDest::Dpi,
            };
            match dest {
                LogDest::Tg => self.tg_log_push(entry, true),
                LogDest::Dpi => {
                    self.dpi_log_push(format!("{} {}", entry.ts, clean));
                }
                LogDest::Zapret => {
                    if self.settings.zapret_log_to_file {
                        core::append_zapret_log(&entry.plain_line());
                    }
                    self.zapret_log.push(entry);
                    if self.zapret_log.len() > 3000 {
                        let drain = self.zapret_log.len() - 3000;
                        self.zapret_log.drain(0..drain);
                    }
                    self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
                }
                LogDest::App => {
                    if self.settings.log_to_file {
                        core::append_app_log(&entry.plain_line());
                    }
                    self.log.push(entry);
                    if self.log.len() > 3000 {
                        let drain = self.log.len() - 3000;
                        self.log.drain(0..drain);
                    }
                    self.log_gen = self.log_gen.wrapping_add(1);
                }
            }
        }
    }

    pub(in crate::app) fn tg_log_push(&mut self, entry: LogEntry, write_disk: bool) {
        if self.quitting || self.no_save_on_exit {
            return;
        }
        if write_disk && self.settings.tgproxy_log_to_file {
            core::append_tgproxy_log(&entry.plain_line());
        }
        self.tg_log.push(entry);
        if self.tg_log.len() > 3000 {
            let drain = self.tg_log.len() - 3000;
            self.tg_log.drain(0..drain);
        }
        self.tg_log_gen = self.tg_log_gen.wrapping_add(1);
    }
}
