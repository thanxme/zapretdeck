use super::*;

impl App {
    pub(super) fn handle_tgproxy_msg(&mut self, msg: Msg) {
        match msg {
            Msg::TgProxyInstallDone { result, auto } => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(o) => {
                        self.note_github_ok();
                        self.tg_remote_error = None;
                        self.tg_notified_version = None;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy {}: version={}, sha256={}, backup={}, was_running={}, restarted={}, rolled_back={}",
                            if auto { "auto-updated" } else { "installed" },
                            o.version,
                            o.sha256,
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
                        } else if o.was_running && !o.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "tg-ws-proxy обновлён до версии {}, но не запустился автоматически. Запустите его вручную или верните предыдущую версию в разделе «Официальный клиент».",
                                    o.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy was updated to {}, but did not start automatically. Start it manually or restore the previous version in “Official client”.",
                                    o.version
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let reinstalled = !o.rolled_back
                                && o.previous_version.as_deref() == Some(o.version.as_str());
                            let text = if auto {
                                if self.settings.lang == "ru" {
                                    format!("tg-ws-proxy обновлён до версии {}.", o.version)
                                } else {
                                    format!("tg-ws-proxy updated to {}.", o.version)
                                }
                            } else if reinstalled {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy переустановлен. Версия {}.",
                                        o.version
                                    )
                                } else {
                                    format!("tg-ws-proxy reinstalled. Version {}.", o.version)
                                }
                            } else if o.backup_path.is_some() {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy обновлён до версии {}. Предыдущая версия сохранена в резервных.",
                                        o.version
                                    )
                                } else {
                                    format!(
                                        "tg-ws-proxy updated to {}. The previous version was saved as a backup.",
                                        o.version
                                    )
                                }
                            } else if self.settings.lang == "ru" {
                                format!("tg-ws-proxy установлен. Версия {}.", o.version)
                            } else {
                                format!("tg-ws-proxy installed. Version {}.", o.version)
                            };
                            if auto {
                                self.notify_background(NoticeKind::Success, text);
                            } else {
                                self.notify(NoticeKind::Success, text);
                            }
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
            }
            Msg::TgProxyChecked { result, manual } => {
                if manual {
                    self.tgproxy_finish_busy();
                }
                match result {
                Ok(release) => {
                    self.note_github_ok();
                    self.tg_remote_error = None;
                    let has_update = self
                        .tg_installed
                        .as_ref()
                        .map(|i| tgproxy::is_newer(&i.version, &release.version))
                        .unwrap_or(false);
                    self.tg_remote = Some(release.clone());
                    self.push_tg_log(&format!(
                        "[INFO] tg-ws-proxy update check: latest={}, installed={}, update={}",
                        release.version,
                        self.tg_installed
                            .as_ref()
                            .map(|i| i.version.as_str())
                            .unwrap_or("-"),
                        has_update
                    ));
                    if manual {
                        if has_update {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Доступно обновление tg-ws-proxy: {}.",
                                    release.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy update available: {}.",
                                    release.version
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Обновлений tg-ws-proxy нет: установлена актуальная версия.",
                                    "No tg-ws-proxy updates: the latest version is installed.",
                                ),
                            );
                        }
                    } else if has_update
                        && self.settings.tgproxy_update_mode != "auto"
                        && self.tg_notified_version.as_deref() != Some(release.version.as_str())
                    {
                        self.tg_notified_version = Some(release.version.clone());
                        let text = if self.settings.lang == "ru" {
                            format!(
                                "Доступно обновление tg-ws-proxy: {}.",
                                release.version
                            )
                        } else {
                            format!(
                                "tg-ws-proxy update available: {}.",
                                release.version
                            )
                        };
                        self.notify(NoticeKind::Info, text);
                    }
                }
                Err(e) => {
                    if e == "github_unreachable" {
                        self.note_github_unavailable();
                    } else if manual {
                        self.note_github_ok();
                    }
                    self.tg_remote_error = Some(e.clone());
                    self.push_tg_log(&format!("[ERROR] tg-ws-proxy update check failed: {e}"));
                    if manual {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
                }
            }
            Msg::TgProxyActionDone { action, result } => {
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
            Msg::TgProxyRollbackDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(outcome) => {
                        let version = outcome.version;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy rolled back to version {version} (was_running={}, restarted={}).",
                            outcome.was_running, outcome.restarted
                        ));
                        self.tgproxy_reload_all();
                        self.tg_remote_error = None;
                        if outcome.was_running && !outcome.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Версия tg-ws-proxy возвращена: {version}, но клиент не запустился автоматически. Запустите его вручную."
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy version {version} was restored, but the client did not start automatically. Start it manually."
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Версия tg-ws-proxy возвращена: {version}.")
                            } else {
                                format!("tg-ws-proxy version restored: {version}.")
                            };
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy rollback failed: {e}"));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyRemoveDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(()) => {
                        self.push_tg_log("[INFO] tg-ws-proxy module removed.");
                        self.tg_remote = None;
                        self.tg_remote_error = None;
                        self.tg_integrity = None;
                        self.tg_notified_version = None;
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
            Msg::TgProxyIntegrityDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(r) => {
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy integrity check: status={}, version={}, expected={}, actual={}",
                            r.status, r.version, r.expected_sha256, r.actual_sha256
                        ));
                        self.tg_integrity = Some(r.clone());
                        if r.has_issues() {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Проверка целостности: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            } else {
                                format!(
                                    "Integrity check: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности tg-ws-proxy: без отличий.",
                                    "tg-ws-proxy integrity check: no differences.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!(
                            "[ERROR] tg-ws-proxy integrity check failed: {e}"
                        ));
                        self.notify(
                            NoticeKind::Error,
                            self.lv(
                                "Не удалось проверить целостность tg-ws-proxy.",
                                "Could not check tg-ws-proxy integrity.",
                            ),
                        );
                    }
                }
            }
            Msg::TgProxyAutoIntegrity(r) => {
                self.push_tg_log(&format!(
                    "[INFO] Background tg-ws-proxy integrity check: status={}, version={}",
                    r.status, r.version
                ));
                self.tg_integrity = Some(r.clone());
                if r.has_issues() {
                    let text = if self.settings.lang == "ru" {
                        format!(
                            "Проверка целостности: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    } else {
                        format!(
                            "Integrity check: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    };
                    self.notify(NoticeKind::Warning, text);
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
