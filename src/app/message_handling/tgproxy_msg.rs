use super::*;

impl App {
    pub(super) fn handle_tgproxy_msg(&mut self, msg: Msg) {
        match msg {
            Msg::TgProxyInstallDone { result } => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(o) => {
                        self.note_github_ok();
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy installed: version={}, sha256={}, previous={}, backup={}, was_running={}, restarted={}, rolled_back={}",
                            o.version,
                            o.sha256,
                            o.previous_version.as_deref().unwrap_or("-"),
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
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Официальный клиент tg-ws-proxy установлен. Версия {}.", o.version)
                            } else {
                                format!("The official tg-ws-proxy client is installed. Version {}.", o.version)
                            };
                            self.notify(NoticeKind::Success, text);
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
            }            Msg::TgProxyActionDone { action, result } => {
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
            Msg::TgProxyRemoveDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(()) => {
                        self.push_tg_log("[INFO] tg-ws-proxy module removed.");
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
            _ => {}
        }
    }
}
