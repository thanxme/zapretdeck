//! Telegram proxy page and its handlers.
//!
//! Covers the native Rust MTProto proxy and the official tg-ws-proxy client:
//! engine choice, connection/link, settings, logs, official client management,
//! engine switching, handshake diagnostics and error texts.
use super::*;
use crate::{nativeproxy, tgproxy};
use eframe::egui;
use egui::{RichText, Rounding, Stroke};

impl App {
    pub(super) fn tg_handshake_warning_text(&self) -> String {
        self.lv(
            "Telegram подключается к нативному прокси с другим секретом или портом. Заново откройте ссылку кнопкой «Открыть в Telegram» в разделе «Подключение» и подтвердите настройки в Telegram.",
            "Telegram is connecting to the native proxy with a different secret or port. Reopen the link with the “Open in Telegram” button in “Connection” and confirm the settings in Telegram.",
        )
    }

    /// Reacts once to `bad client handshake` lines from the native engine:
    /// records a journal line, shows a warning notification and keeps a banner
    /// in the Connection card until the link is reopened/copied or the proxy
    /// restarts. Repeated handshake failures in the same episode stay quiet.
    pub(super) fn note_tg_bad_handshake(&mut self) {
        if self.quitting
            || self.settings.tgproxy_engine != "native"
            || !self.tgproxy_native_is_running()
            || self.tg_handshake_warned
        {
            return;
        }
        self.tg_handshake_warned = true;
        self.push_tg_log(
            "[WARN] Native Telegram proxy: bad client handshake (wrong secret or port). Reopen the “Open in Telegram” link to update Telegram.",
        );
        let text = self.tg_handshake_warning_text();
        self.notify(NoticeKind::Warning, text);
    }

    pub(super) fn tgproxy_reload_all(&mut self) {
        self.tg_present = tgproxy::is_installed();
        self.tg_installed = tgproxy::installed_info();
        self.tg_status = tgproxy::status();
        self.tg_integrity = tgproxy::IntegrityReport::load();
        self.tg_backups = tgproxy::list_backups();
        self.tg_config_error = false;
        self.tg_import_candidate =
            tgproxy::discover_external_config(&self.settings.lang).map(|(p, _)| p);
        self.tg_failed_version = tgproxy::failed_update_version();
        self.tgproxy_load_config_form();
        self.tg_last_poll = Some(Instant::now());
    }

    pub(super) fn tgproxy_load_config_form(&mut self) {
        let lang = self.settings.lang.clone();
        let (v, valid) = tgproxy::load_config_values(&lang);
        self.tg_config_error = !valid;
        self.tg_host = v.host;
        self.tg_port = v.port.to_string();
        self.tg_secret = v.secret;
        self.tg_dc_ip = tgproxy::format_dc_ip(&v.dc_ip);
        self.tg_cfproxy = v.cfproxy;
        self.tg_h2 = v.h2;
        self.tg_user_enabled = v.cfproxy_user_domain_enabled;
        self.tg_user_domains = tgproxy::format_domains(&v.cfproxy_user_domain);
        self.tg_worker_enabled = v.cfproxy_worker_enabled;
        self.tg_worker_domains = tgproxy::format_domains(&v.cfproxy_worker_domain);
        self.tg_buf_kb = v.buf_kb.to_string();
        self.tg_pool_size = v.pool_size.to_string();
        self.tg_log_max_mb = if (v.log_max_mb - v.log_max_mb.round()).abs() < 1e-9 {
            format!("{}", v.log_max_mb.round() as i64)
        } else {
            format!("{}", v.log_max_mb)
        };
        self.tg_force_test_dc = v.force_test_dc;
        self.tg_no_secure = v.no_secure;
        self.tg_verbose = v.verbose;
    }

    /// Applies the basic connection fields (host, port, secret, DC -> IP) on
    /// top of saved values; advanced fields are left untouched.
    pub(super) fn tgproxy_validate_basic(
        &self,
        base: &tgproxy::ConfigValues,
    ) -> Result<tgproxy::ConfigValues, String> {
        let ru = self.settings.lang == "ru";
        let host = self.tg_host.trim().to_string();
        if host.parse::<std::net::Ipv4Addr>().is_err() {
            return Err(if ru {
                "Некорректный адрес хоста. Укажите IPv4-адрес, например 127.0.0.1."
                    .to_string()
            } else {
                "Invalid host address. Enter an IPv4 address such as 127.0.0.1."
                    .to_string()
            });
        }
        let port: u16 = self
            .tg_port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or_else(|| {
                if ru {
                    "Некорректный порт. Укажите число от 1 до 65535.".to_string()
                } else {
                    "Invalid port. Enter a number from 1 to 65535.".to_string()
                }
            })?;
        let secret = self.tg_secret.trim().to_lowercase();
        if !tgproxy::is_valid_secret(&secret) {
            return Err(if ru {
                "Секрет должен состоять из 32 шестнадцатеричных символов (0-9, a-f)."
                    .to_string()
            } else {
                "The secret must contain 32 hexadecimal characters (0-9, a-f)."
                    .to_string()
            });
        }
        let mut values = base.clone();
        values.host = host;
        values.port = port;
        values.secret = secret;
        Ok(values)
    }

    /// Applies the advanced form fields (routing, domains, buffer, pool, log,
    /// debug switches) on top of saved values; basic fields are untouched.
    pub(super) fn tgproxy_validate_advanced(
        &self,
        base: &tgproxy::ConfigValues,
    ) -> Result<tgproxy::ConfigValues, String> {
        let ru = self.settings.lang == "ru";
        let dc_ip = tgproxy::parse_dc_ip_lines(&self.tg_dc_ip).map_err(|line| {
            if line.is_empty() {
                if ru {
                    "Укажите хотя бы одну запись DC→IP, например 2:149.154.167.220."
                        .to_string()
                } else {
                    "Enter at least one DC→IP entry, for example 2:149.154.167.220."
                        .to_string()
                }
            } else if ru {
                format!(
                    "Некорректная запись DC→IP: {line}. Ожидается формат 2:149.154.167.220."
                )
            } else {
                format!(
                    "Invalid DC→IP entry: {line}. Expected format 2:149.154.167.220."
                )
            }
        })?;
        let buf_kb: u32 = self.tg_buf_kb.trim().parse().map_err(|_| {
            if ru {
                "Некорректный размер буфера (buf_kb). Укажите целое число."
                    .to_string()
            } else {
                "Invalid buffer size (buf_kb). Enter a whole number.".to_string()
            }
        })?;
        let pool_size: u32 = self.tg_pool_size.trim().parse().map_err(|_| {
            if ru {
                "Некорректный размер пула (pool_size). Укажите целое число."
                    .to_string()
            } else {
                "Invalid pool size (pool_size). Enter a whole number.".to_string()
            }
        })?;
        let log_max_mb: f64 = self
            .tg_log_max_mb
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| {
                if ru {
                    "Некорректный размер журнала (log_max_mb). Укажите неотрицательное число."
                        .to_string()
                } else {
                    "Invalid log size (log_max_mb). Enter a non-negative number."
                        .to_string()
                }
            })?;
        let mut values = base.clone();
        values.dc_ip = dc_ip;
        values.cfproxy = self.tg_cfproxy;
        values.h2 = self.tg_h2;
        values.cfproxy_user_domain_enabled = self.tg_user_enabled;
        values.cfproxy_user_domain = tgproxy::coerce_domains(&self.tg_user_domains);
        values.cfproxy_worker_enabled = self.tg_worker_enabled;
        values.cfproxy_worker_domain = tgproxy::coerce_domains(&self.tg_worker_domains);
        values.buf_kb = buf_kb;
        values.pool_size = pool_size;
        values.log_max_mb = log_max_mb;
        values.force_test_dc = self.tg_force_test_dc;
        values.no_secure = self.tg_no_secure;
        values.verbose = self.tg_verbose;
        Ok(values)
    }

    pub(super) fn tgproxy_collect_form(&self) -> Result<tgproxy::ConfigValues, String> {
        let ru = self.settings.lang == "ru";
        let host = self.tg_host.trim().to_string();
        if host.parse::<std::net::Ipv4Addr>().is_err() {
            return Err(if ru {
                "Некорректный адрес хоста. Укажите IPv4-адрес, например 127.0.0.1."
                    .to_string()
            } else {
                "Invalid host address. Enter an IPv4 address such as 127.0.0.1."
                    .to_string()
            });
        }
        let port: u16 = self
            .tg_port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or_else(|| {
                if ru {
                    "Некорректный порт. Укажите число от 1 до 65535.".to_string()
                } else {
                    "Invalid port. Enter a number from 1 to 65535.".to_string()
                }
            })?;
        let secret = self.tg_secret.trim().to_lowercase();
        if !tgproxy::is_valid_secret(&secret) {
            return Err(if ru {
                "Секрет должен состоять из 32 шестнадцатеричных символов (0-9, a-f)."
                    .to_string()
            } else {
                "The secret must contain 32 hexadecimal characters (0-9, a-f)."
                    .to_string()
            });
        }
        let dc_ip = tgproxy::parse_dc_ip_lines(&self.tg_dc_ip).map_err(|line| {
            if line.is_empty() {
                if ru {
                    "Укажите хотя бы одну запись DC→IP, например 2:149.154.167.220."
                        .to_string()
                } else {
                    "Enter at least one DC→IP entry, for example 2:149.154.167.220."
                        .to_string()
                }
            } else if ru {
                format!(
                    "Некорректная запись DC→IP: {line}. Ожидается формат 2:149.154.167.220."
                )
            } else {
                format!(
                    "Invalid DC→IP entry: {line}. Expected format 2:149.154.167.220."
                )
            }
        })?;
        let buf_kb: u32 = self.tg_buf_kb.trim().parse().map_err(|_| {
            if ru {
                "Некорректный размер буфера (buf_kb). Укажите целое число."
                    .to_string()
            } else {
                "Invalid buffer size (buf_kb). Enter a whole number.".to_string()
            }
        })?;
        let pool_size: u32 = self.tg_pool_size.trim().parse().map_err(|_| {
            if ru {
                "Некорректный размер пула (pool_size). Укажите целое число."
                    .to_string()
            } else {
                "Invalid pool size (pool_size). Enter a whole number.".to_string()
            }
        })?;
        let log_max_mb: f64 = self
            .tg_log_max_mb
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| {
                if ru {
                    "Некорректный размер журнала (log_max_mb). Укажите неотрицательное число."
                        .to_string()
                } else {
                    "Invalid log size (log_max_mb). Enter a non-negative number."
                        .to_string()
                }
            })?;
        Ok(tgproxy::ConfigValues {
            host,
            port,
            secret,
            dc_ip,
            cfproxy: self.tg_cfproxy,
            h2: self.tg_h2,
            cfproxy_user_domain_enabled: self.tg_user_enabled,
            cfproxy_user_domain: tgproxy::coerce_domains(&self.tg_user_domains),
            cfproxy_worker_enabled: self.tg_worker_enabled,
            cfproxy_worker_domain: tgproxy::coerce_domains(&self.tg_worker_domains),
            buf_kb,
            pool_size,
            log_max_mb,
            force_test_dc: self.tg_force_test_dc,
            no_secure: self.tg_no_secure,
            verbose: self.tg_verbose,
        })
    }

    pub(super) fn tgproxy_save_form(&mut self, notify: bool) -> bool {
        self.tgproxy_save_form_ex(notify).is_some()
    }

    /// Saves the settings form and returns whether the saved values actually
    /// changed (None means validation or write error).
    pub(super) fn tgproxy_save_form_ex(&mut self, notify: bool) -> Option<bool> {
        let lang = self.settings.lang.clone();
        let old = tgproxy::load_config_values(&lang).0;
        let values = match self.tgproxy_collect_form() {
            Ok(v) => {
                self.tg_basic_error = None;
                self.tg_advanced_error = None;
                v
            }
            Err(msg) => {
                if self.tgproxy_validate_basic(&old).is_err() {
                    self.tg_basic_error = Some(msg);
                    self.tg_advanced_error = None;
                } else {
                    self.tg_advanced_error = Some(msg);
                    self.tg_basic_error = None;
                }
                return None;
            }
        };
        let changed = values != old;
        match tgproxy::save_config_values(&values, &lang) {
            Ok(()) => {
                self.tg_config_error = false;
                self.tgproxy_load_config_form();
                self.push_tg_log(&format!(
                    "[INFO] tg-ws-proxy config saved (changed={changed})."
                ));
                if notify {
                    self.notify_quiet(
                        NoticeKind::Success,
                        self.lv(
                            "Настройки tg-ws-proxy сохранены.",
                            "tg-ws-proxy settings saved.",
                        ),
                    );
                }
                Some(changed)
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Error,
                    format!(
                        "{}: {e}",
                        self.lv(
                            "Не удалось сохранить настройки tg-ws-proxy",
                            "Could not save tg-ws-proxy settings"
                        )
                    ),
                );
                None
            }
        }
    }

    /// Saves already validated settings, restarts a running proxy when the
    /// values changed and shows the result. Does not reload the form fields
    /// (so unsaved edits in the other settings block are preserved).
    pub(super) fn tgproxy_save_values(
        &mut self,
        values: tgproxy::ConfigValues,
        success_ru: &str,
        success_en: &str,
    ) -> bool {
        let lang = self.settings.lang.clone();
        let old = tgproxy::load_config_values(&lang).0;
        let changed = values != old;
        match tgproxy::save_config_values(&values, &lang) {
            Ok(()) => {
                self.tg_config_error = false;
                self.push_tg_log(&format!(
                    "[INFO] tg-ws-proxy config saved (changed={changed})."
                ));
                if changed && self.tgproxy_after_config_saved(true) {
                    // The restart notification has already been shown.
                } else {
                    self.notify_quiet(NoticeKind::Success, self.lv(success_ru, success_en));
                }
                true
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Error,
                    format!(
                        "{}: {e}",
                        self.lv(
                            "Не удалось сохранить настройки tg-ws-proxy",
                            "Could not save tg-ws-proxy settings"
                        )
                    ),
                );
                false
            }
        }
    }

    pub(super) fn tgproxy_apply_basic_form(&mut self) -> bool {
        let lang = self.settings.lang.clone();
        let base = tgproxy::load_config_values(&lang).0;
        match self.tgproxy_validate_basic(&base) {
            Ok(values) => {
                self.tg_basic_error = None;
                self.tgproxy_save_values(
                    values,
                    "Основные настройки сохранены.",
                    "Basic settings saved.",
                )
            }
            Err(msg) => {
                self.tg_basic_error = Some(msg);
                false
            }
        }
    }

    pub(super) fn tgproxy_apply_advanced_form(&mut self) -> bool {
        let lang = self.settings.lang.clone();
        let base = tgproxy::load_config_values(&lang).0;
        match self.tgproxy_validate_advanced(&base) {
            Ok(values) => {
                self.tg_advanced_error = None;
                self.tgproxy_save_values(
                    values,
                    "Дополнительные настройки применены.",
                    "Advanced settings applied.",
                )
            }
            Err(msg) => {
                self.tg_advanced_error = Some(msg);
                false
            }
        }
    }

    /// Restarts the running Telegram proxy after its settings were saved.
    /// Returns true when a restart was started/attempted (and a notification
    /// was shown), false when the proxy was not running or nothing changed.
    pub(super) fn tgproxy_after_config_saved(&mut self, changed: bool) -> bool {
        if !changed {
            return false;
        }
        if self.settings.tgproxy_engine == "native" {
            if !self.tgproxy_native_is_running() {
                return false;
            }
            self.tgproxy_stop_native();
            match self.tgproxy_native_start() {
                Ok(()) => {
                    self.tgproxy_refresh_state();
                    self.push_tg_log(
                        "[INFO] Native Telegram proxy restarted automatically after a settings change.",
                    );
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Настройки сохранены, запущенный прокси перезапущен.",
                            "Settings saved and the running proxy was restarted.",
                        ),
                    );
                }
                Err(e) => {
                    let msg = self.tgproxy_native_error_text(&e);
                    self.push_tg_log(&format!(
                        "[ERROR] Native Telegram proxy did not restart after a settings change: {e}"
                    ));
                    self.notify(NoticeKind::Error, msg);
                }
            }
            true
        } else if self.tg_present
            && matches!(self.tg_status, tgproxy::ProcessStatus::Running { .. })
        {
            self.tgproxy_spawn_action(TgProxyAction::Restart);
            true
        } else {
            false
        }
    }

    pub(super) fn tgproxy_begin_busy(&mut self, label: &str) -> bool {
        if self.shared.tgproxy_busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.tg_busy_label = Some(label.to_string());
        true
    }

    /// Shows a warning and returns true when another tg-ws-proxy operation is
    /// already running (used by modal confirmations that may be confirmed
    /// after a background operation has started).
    pub(super) fn tgproxy_wait_if_busy(&mut self) -> bool {
        if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Дождитесь завершения текущей операции с tg-ws-proxy.",
                    "Wait for the current tg-ws-proxy operation to finish.",
                ),
            );
            return true;
        }
        false
    }

    pub(super) fn tgproxy_begin_module_op(&mut self, label: &str, stage: ProgressStage) -> bool {
        if self.busy {
            return false;
        }
        if !self.tgproxy_begin_busy(label) {
            return false;
        }
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label.to_string();
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(stage);
        self.progress_indeterminate = true;
        self.busy_started = Some(Instant::now());
        self.progress_cancel = None;
        true
    }

    pub(super) fn tgproxy_finish_busy(&mut self) {
        let module_op = matches!(self.progress_stage, Some(ProgressStage::TgClient(_)));
        self.shared.tgproxy_busy.store(false, Ordering::SeqCst);
        self.tg_busy_label = None;
        if module_op {
            self.busy = false;
            self.busy_kind = BusyKind::Idle;
            self.busy_label.clear();
            self.clear_progress();
        }
    }

    pub(super) fn tgproxy_refresh_state(&mut self) {
        self.tg_present = tgproxy::is_installed();
        self.tg_installed = tgproxy::installed_info();
        self.tg_status = tgproxy::status();
        self.tg_integrity = tgproxy::IntegrityReport::load();
        self.tg_backups = tgproxy::list_backups();
        self.tg_import_candidate =
            tgproxy::discover_external_config(&self.settings.lang).map(|(p, _)| p);
        self.tg_failed_version = tgproxy::failed_update_version();
        self.tg_last_poll = Some(Instant::now());
    }

    pub(super) fn tgproxy_native_is_running(&self) -> bool {
        self.native_proxy
            .as_ref()
            .map_or(false, |p| p.is_running())
    }

    pub(super) fn tgproxy_stop_native(&mut self) -> bool {
        // An explicit stop (Stop button, switching the engine, data cleanup)
        // clears the auto-start marker. A normal application exit does not
        // call this function, so the marker survives and the proxy is started
        // again on the next launch.
        self.tg_handshake_warned = false;
        tgproxy::mark_native_running(false);
        if let Some(mut proxy) = self.native_proxy.take() {
            let was = proxy.is_running();
            proxy.stop();
            was
        } else {
            false
        }
    }

    pub(super) fn tgproxy_wait_port_free(&self, timeout_ms: u64) {
        let (values, _) = tgproxy::load_config_values(&self.settings.lang);
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(timeout_ms) {
            if !tgproxy::is_port_in_use(&values.host, values.port) {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }

    /// Starts the built-in Rust proxy. If the manager-owned official client is
    /// running, it is stopped first so the shared port is released.
    pub(super) fn tgproxy_native_start(&mut self) -> Result<(), String> {
        if self.tgproxy_native_is_running() {
            return Ok(());
        }
        if self.native_proxy.is_some() {
            self.tgproxy_stop_native();
        }
        if matches!(self.tg_status, tgproxy::ProcessStatus::Running { .. }) {
            tgproxy::stop_proxy()?;
            self.tgproxy_wait_port_free(1500);
            self.tg_status = tgproxy::status();
        }
        let lang = self.settings.lang.clone();
        let values = tgproxy::ensure_manager_config(&lang)?;
        self.tg_handshake_warned = false;
        let proxy = nativeproxy::NativeProxy::start(&values)?;
        self.push_tg_log(&format!(
            "[INFO] Native Telegram proxy listening on {}:{}",
            values.host, values.port
        ));
        self.native_proxy = Some(proxy);
        tgproxy::mark_native_running(true);
        self.tg_status = tgproxy::status();
        Ok(())
    }

    /// Switches the active Telegram proxy engine. If the previous engine is
    /// running, it is stopped first, the port is released and the new engine
    /// is started automatically (when available).
    pub(super) fn tgproxy_apply_engine(&mut self, target: String) {
        let target = if target == "native" {
            "native".to_string()
        } else {
            "official".to_string()
        };
        if target == self.settings.tgproxy_engine {
            return;
        }
        if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Дождитесь завершения текущей операции с tg-ws-proxy.",
                    "Wait for the current tg-ws-proxy operation to finish.",
                ),
            );
            return;
        }
        if !self.tgproxy_save_form(false) {
            // Invalid hidden form fields must not fail silently: jump to the
            // settings tab where the inline error is shown.
            self.request_nav_scroll("tgproxy_settings");
            return;
        }
        let old = self.settings.tgproxy_engine.clone();
        let was_native_running = self.tgproxy_native_is_running();
        let was_official_running =
            matches!(self.tg_status, tgproxy::ProcessStatus::Running { .. });
        self.settings.tgproxy_engine = target.clone();
        self.save_settings();
        self.push_tg_log(&format!(
            "[UI] Telegram proxy engine switched: {old} -> {target}"
        ));

        if old == "native" {
            self.tgproxy_stop_native();
            self.native_proxy = None;
            self.tgproxy_refresh_state();
            if was_native_running && target == "official" {
                if self.tg_present {
                    self.tgproxy_wait_port_free(1500);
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
                let text = self.lv(
                    "Движок Telegram-прокси переключён на официальный клиент.",
                    "Telegram proxy engine switched to the official client.",
                );
                self.notify(NoticeKind::Info, text);
            }
        } else if old == "official" {
            if was_official_running {
                let label = self.lv(
                    "Освобождение порта и переключение движка…",
                    "Releasing port and switching engine…",
                );
                if !self.tgproxy_begin_busy(&label) {
                    return;
                }
                let tx = self.tx.clone();
                let target2 = target.clone();
                let (vals, _) = tgproxy::load_config_values(&self.settings.lang);
                let host = vals.host.clone();
                let port = vals.port;
                std::thread::spawn(move || {
                    let stop_res = tgproxy::stop_proxy();
                    let mut port_free = false;
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_millis(2500) {
                        if !tgproxy::is_port_in_use(&host, port) {
                            port_free = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    let result = match stop_res {
                        Ok(()) => {
                            if port_free {
                                Ok(())
                            } else {
                                Err("port_busy".to_string())
                            }
                        }
                        Err(e) => Err(e),
                    };
                    let _ = tx.send(Msg::TgProxySwitchDone {
                        target: target2,
                        was_running: true,
                        result,
                    });
                });
            } else {
                self.tgproxy_stop_native();
                self.native_proxy = None;
                let text = self.lv(
                    "Движок Telegram-прокси переключён на нативный.",
                    "Telegram proxy engine switched to native.",
                );
                self.notify(NoticeKind::Info, text);
            }
        }
    }

    pub(super) fn tgproxy_spawn_action(&mut self, action: TgProxyAction) {
        if self.tgproxy_wait_if_busy() {
            return;
        }
        let label = match action {
            TgProxyAction::Start => self.lv("Запуск tg-ws-proxy…", "Starting tg-ws-proxy…"),
            TgProxyAction::Stop => {
                self.lv("Остановка tg-ws-proxy…", "Stopping tg-ws-proxy…")
            }
            TgProxyAction::Restart => {
                self.lv("Перезапуск tg-ws-proxy…", "Restarting tg-ws-proxy…")
            }
            TgProxyAction::StopExternal => self.lv(
                "Остановка другого TgWsProxy…",
                "Stopping another TgWsProxy…",
            ),
        };
        if !self.tgproxy_begin_busy(&label) {
            return;
        }
        let tx = self.tx.clone();
        let lang = self.settings.lang.clone();
        std::thread::spawn(move || {
            let result = match action {
                TgProxyAction::Start => tgproxy::start_proxy(&lang),
                TgProxyAction::Stop => tgproxy::stop_proxy(),
                TgProxyAction::Restart => tgproxy::restart_proxy(&lang),
                TgProxyAction::StopExternal => tgproxy::stop_external(),
            };
            let _ = tx.send(Msg::TgProxyActionDone { action, result });
        });
    }

    pub(super) fn tgproxy_spawn_install_latest(&mut self, auto: bool, reinstall: bool) {
        if self.tgproxy_wait_if_busy() {
            return;
        }
        let label = if auto {
            self.lv("Обновление tg-ws-proxy…", "Updating tg-ws-proxy…")
        } else if reinstall {
            self.lv("Переустановка tg-ws-proxy…", "Reinstalling tg-ws-proxy…")
        } else {
            self.lv("Скачивание tg-ws-proxy…", "Downloading tg-ws-proxy…")
        };
        if !self.tgproxy_begin_module_op(
            &label,
            ProgressStage::TgClient(ModulePhase::CheckUpdate),
        ) {
            return;
        }
        let lang = self.settings.lang.clone();
        let tx = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress_cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_tg_progress(&tx, token, frac);
            };
            let result =
                tgproxy::install_latest_with_progress(&lang, &mut progress, &cancel);
            let _ = tx.send(Msg::TgProxyInstallDone { result, auto });
        });
    }

    pub(super) fn tgproxy_spawn_install_release(&mut self, release: tgproxy::ReleaseInfo, auto: bool) {
        if self.tgproxy_wait_if_busy() {
            return;
        }
        let _ = auto;
        let label = self.lv("Обновление tg-ws-proxy…", "Updating tg-ws-proxy…");
        if !self.tgproxy_begin_module_op(
            &label,
            ProgressStage::TgClient(ModulePhase::Download),
        ) {
            return;
        }
        let lang = self.settings.lang.clone();
        let tx = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress_cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_tg_progress(&tx, token, frac);
            };
            let result = tgproxy::install_release_with_progress(
                &release,
                &lang,
                &mut progress,
                &cancel,
            );
            let _ = tx.send(Msg::TgProxyInstallDone { result, auto });
        });
    }

    pub(super) fn tgproxy_current_link(&self) -> String {
        // Must match the "Link" row: use saved settings, not unsaved form edits.
        let values = tgproxy::load_config_values(&self.settings.lang).0;
        tgproxy::proxy_link(&values)
    }

    pub(super) fn tgproxy_integrity_issue_text(&self, r: &tgproxy::IntegrityReport) -> String {
        let ru = self.settings.lang == "ru";
        let what = match r.status.as_str() {
            "modified" => {
                if ru {
                    "файл изменён (SHA-256 не совпадает)"
                } else {
                    "file modified (SHA-256 mismatch)"
                }
            }
            "missing_exe" | "missing" => {
                if ru {
                    "исполняемый файл отсутствует"
                } else {
                    "executable file is missing"
                }
            }
            "missing_meta" => {
                if ru {
                    "файл метаданных отсутствует"
                } else {
                    "metadata file is missing"
                }
            }
            "unreadable" => {
                if ru {
                    "не удалось прочитать файл"
                } else {
                    "could not read the file"
                }
            }
            _ => {
                if ru {
                    "есть отличия"
                } else {
                    "differences found"
                }
            }
        };
        if r.version.is_empty() {
            what.to_string()
        } else if ru {
            format!("tg-ws-proxy {}: {what}", r.version)
        } else {
            format!("tg-ws-proxy {}: {what}", r.version)
        }
    }

    pub(super) fn tgproxy_native_error_text(&self, e: &str) -> String {
        if e == "port_busy" {
            self.tgproxy_port_busy_text()
        } else {
            self.tgproxy_error_text(e)
        }
    }

    pub(super) fn tgproxy_port_busy_text(&self) -> String {
        let (vals, _) = tgproxy::load_config_values(&self.settings.lang);
        if let Some((pid, path)) = tgproxy::port_owner(vals.port) {
            if self.settings.lang == "ru" {
                if path.is_empty() {
                    format!("Порт {} занят процессом PID {}.", vals.port, pid)
                } else {
                    format!("Порт {} занят процессом {} (PID {}).", vals.port, path, pid)
                }
            } else if path.is_empty() {
                format!("Port {} is in use by PID {}.", vals.port, pid)
            } else {
                format!("Port {} is in use by {} (PID {}).", vals.port, path, pid)
            }
        } else {
            self.tgproxy_error_text("port_busy")
        }
    }

    pub(super) fn tgproxy_error_text(&self, err: &str) -> String {
        let ru = self.settings.lang == "ru";
        match err {
            "cancelled" => {
                if ru {
                    "Операция отменена.".to_string()
                } else {
                    "Operation cancelled.".to_string()
                }
            }
            "github_unreachable" => {
                if ru {
                    "GitHub недоступен. Проверьте подключение к интернету.".to_string()
                } else {
                    "GitHub is unreachable. Check your internet connection.".to_string()
                }
            }
            "download_failed" => {
                if ru {
                    "Не удалось скачать tg-ws-proxy с GitHub. Попробуйте позже.".to_string()
                } else {
                    "Could not download tg-ws-proxy from GitHub. Try again later.".to_string()
                }
            }
            "checksum_missing" => {
                if ru {
                    "В релизе GitHub нет SHA-256 для файла TgWsProxy_windows.exe — установка отменена."
                        .to_string()
                } else {
                    "The GitHub release has no SHA-256 for TgWsProxy_windows.exe; installation cancelled."
                        .to_string()
                }
            }
            "checksum_mismatch" => {
                if ru {
                    "SHA-256 скачанного файла не совпадает с указанным в релизе GitHub. Установка отменена."
                        .to_string()
                } else {
                    "The downloaded file SHA-256 does not match the GitHub release. Installation cancelled."
                        .to_string()
                }
            }
            "asset_missing" => {
                if ru {
                    "В последнем релизе tg-ws-proxy не найден TgWsProxy_windows.exe."
                        .to_string()
                } else {
                    "TgWsProxy_windows.exe was not found in the latest tg-ws-proxy release."
                        .to_string()
                }
            }
            "release_invalid" => {
                if ru {
                    "Не удалось разобрать ответ GitHub Releases.".to_string()
                } else {
                    "Could not parse the GitHub Releases response.".to_string()
                }
            }
            "not_installed" => {
                if ru {
                    "Официальный клиент tg-ws-proxy не установлен.".to_string()
                } else {
                    "The official tg-ws-proxy client is not installed.".to_string()
                }
            }
            "external_running" => {
                if ru {
                    "Уже запущен другой экземпляр TgWsProxy (не из папки ZapretDeck). Закройте его и повторите."
                        .to_string()
                } else {
                    "Another TgWsProxy instance (not from the ZapretDeck folder) is running. Close it and retry."
                        .to_string()
                }
            }
            "port_busy" => {
                if ru {
                    "Порт уже занят другим процессом. Освободите порт или измените его в настройках."
                        .to_string()
                } else {
                    "The port is already in use by another process. Free the port or change it in settings."
                        .to_string()
                }
            }
            "start_failed" => {
                if ru {
                    "Не удалось запустить tg-ws-proxy. Подробности в журнале Telegram-прокси."
                        .to_string()
                } else {
                    "Could not start tg-ws-proxy. See the Telegram proxy log for details.".to_string()
                }
            }
            "stop_failed" => {
                if ru {
                    "Не удалось остановить tg-ws-proxy.".to_string()
                } else {
                    "Could not stop tg-ws-proxy.".to_string()
                }
            }
            "backup_missing" | "backup_invalid" => {
                if ru {
                    "Файл резервной версии не найден или повреждён.".to_string()
                } else {
                    "The backup version file is missing or damaged.".to_string()
                }
            }
            "backup_modified" => {
                if ru {
                    "Целостность резервной версии нарушена: SHA-256 не совпадает. Восстановление отменено."
                        .to_string()
                } else {
                    "The backup version integrity check failed: SHA-256 mismatch. Restore cancelled."
                        .to_string()
                }
            }
            "backup_failed" => {
                if ru {
                    "Не удалось сохранить резервную копию текущей версии. Операция отменена. Проверьте свободное место и права доступа к %APPDATA%\\ZapretDeck\\tgws."
                        .to_string()
                } else {
                    "Could not save a backup of the current version. The operation was cancelled. Check free disk space and access rights to %APPDATA%\\ZapretDeck\\tgws."
                        .to_string()
                }
            }
            "backup_delete_failed" => {
                if ru {
                    "Не удалось удалить резервную копию. Возможно, файл занят другим процессом."
                        .to_string()
                } else {
                    "Could not delete the backup copy. The file may be in use by another process."
                        .to_string()
                }
            }
            "replace_failed" => {
                if ru {
                    "Не удалось заменить файл tg-ws-proxy. Возможно, он занят другим процессом."
                        .to_string()
                } else {
                    "Could not replace the tg-ws-proxy file. It may be locked by another process."
                        .to_string()
                }
            }
            "remove_failed" => {
                if ru {
                    "Не удалось удалить официальный клиент tg-ws-proxy. Возможно, файлы заняты процессом."
                        .to_string()
                } else {
                    "Could not remove the official tg-ws-proxy client. Files may be in use."
                        .to_string()
                }
            }
            "invalid_host" | "invalid_port" | "invalid_secret" | "invalid_dc_ip" => {
                if ru {
                    "Проверьте настройки Telegram-прокси: хост, порт, секрет и список DC→IP.".to_string()
                } else {
                    "Check the Telegram proxy settings: host, port, secret and DC→IP list.".to_string()
                }
            }
            "config_invalid" => {
                if ru {
                    "Файл настроек tg-ws-proxy повреждён или не содержит обязательных полей.".to_string()
                } else {
                    "The tg-ws-proxy config file is damaged or lacks required fields.".to_string()
                }
            }
            other => other.to_string(),
        }
    }

    pub(super) fn tgproxy_tab(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;
        let busy = self.shared.tgproxy_busy.load(Ordering::SeqCst);
        let present = self.tg_present;
        let installed = self.tg_installed.clone();
        let status = self.tg_status.clone();
        let engine_now = self.settings.tgproxy_engine.clone();
        let mut engine = engine_now.clone();
        let engine_native = engine_now == "native";
        let native_running = self.tgproxy_native_is_running();
        let handshake_warned = engine_native && native_running && self.tg_handshake_warned;
        let handshake_warning = if handshake_warned {
            self.tg_handshake_warning_text()
        } else {
            String::new()
        };
        let running = if engine_native {
            native_running
        } else {
            matches!(status, tgproxy::ProcessStatus::Running { .. })
        };
        let external_info = match &status {
            tgproxy::ProcessStatus::ExternalRunning { pid, path } => {
                Some((*pid, path.clone()))
            }
            _ => None,
        };
        let external_running = external_info.is_some();
        let import_candidate = self.tg_import_candidate.clone();
        let failed_version = self.tg_failed_version.clone();
        let controls_available = engine_native || present;
        let integrity = self.tg_integrity.clone();
        let remote = self.tg_remote.clone();
        let remote_error = self.remote_error_text();
        let backups = self.tg_backups.clone();
        let config_error = self.tg_config_error;
        let mut tg_update_mode = self.settings.tgproxy_update_mode.clone();
        let mut tg_update_hours = self.settings.tgproxy_update_hours.max(1);
        let mut tg_update_startup = self.settings.tgproxy_update_on_startup;
        let mut tg_keep_backups = self.settings.tgproxy_keep_backups.clamp(1, 10);
        let mut official_open = self.tg_official_open;
        let busy_label = self.tg_busy_label.clone().unwrap_or_else(|| {
            self.lv(
                "Выполняется операция с tg-ws-proxy…",
                "tg-ws-proxy operation in progress…",
            )
        });

        let mut host = self.tg_host.clone();
        let mut port_s = self.tg_port.clone();
        let mut secret = self.tg_secret.clone();
        let mut dc_ip = self.tg_dc_ip.clone();
        let mut cfproxy = self.tg_cfproxy;
        let mut h2 = self.tg_h2;
        let mut user_enabled = self.tg_user_enabled;
        let mut user_domains = self.tg_user_domains.clone();
        let mut worker_enabled = self.tg_worker_enabled;
        let mut worker_domains = self.tg_worker_domains.clone();
        let mut buf_kb = self.tg_buf_kb.clone();
        let mut pool_size = self.tg_pool_size.clone();
        let mut log_max_mb = self.tg_log_max_mb.clone();
        let mut force_test_dc = self.tg_force_test_dc;
        let mut no_secure = self.tg_no_secure;
        let mut verbose = self.tg_verbose;
        let mut advanced_open = self.tg_advanced_open;

        let (saved_cfg, _) = tgproxy::load_config_values(&self.settings.lang);
        let link = tgproxy::proxy_link(&saved_cfg);
        let basic_dirty = self.tg_host.trim() != saved_cfg.host
            || self.tg_port.trim() != saved_cfg.port.to_string()
            || self.tg_secret.trim().to_lowercase() != saved_cfg.secret.to_lowercase();
        let advanced_dirty = self.tg_dc_ip.replace("\r\n", "\n").trim()
            != tgproxy::format_dc_ip(&saved_cfg.dc_ip).trim()
            || tgproxy::coerce_domains(&self.tg_user_domains)
                != saved_cfg.cfproxy_user_domain
            || tgproxy::coerce_domains(&self.tg_worker_domains)
                != saved_cfg.cfproxy_worker_domain
            || self.tg_buf_kb.trim() != saved_cfg.buf_kb.to_string()
            || self.tg_pool_size.trim() != saved_cfg.pool_size.to_string()
            || self
                .tg_log_max_mb
                .trim()
                .parse::<f64>()
                .map_or(true, |v| (v - saved_cfg.log_max_mb).abs() > 1e-9)
            || self.tg_cfproxy != saved_cfg.cfproxy
            || self.tg_h2 != saved_cfg.h2
            || self.tg_user_enabled != saved_cfg.cfproxy_user_domain_enabled
            || self.tg_worker_enabled != saved_cfg.cfproxy_worker_enabled
            || self.tg_force_test_dc != saved_cfg.force_test_dc
            || self.tg_no_secure != saved_cfg.no_secure
            || self.tg_verbose != saved_cfg.verbose;

        let t_conn = self.lv("Подключение", "Connection");
        let t_settings = self.lv("Настройки прокси", "Proxy settings");
        let t_integrity_upd = self.lv("Официальный клиент", "Official client");
        let t_desc = self.lv(
            "Локальный MTProto-прокси для Telegram Desktop, передающий трафик через WebSocket. В ZapretDeck встроен нативный движок на Rust; дополнительно можно скачать официальный клиент tg-ws-proxy от Flowseal (GitHub, MIT). Это отдельное решение, не входящее в zapret.",
            "Local MTProto proxy for Telegram Desktop that forwards traffic over WebSocket. ZapretDeck includes a built-in native Rust engine; optionally you can download the official tg-ws-proxy client by Flowseal (GitHub, MIT). It is a separate solution, not part of zapret.",
        );
        let t_attr = self.lv(
            "Официальный клиент tg-ws-proxy распространяется под лицензией MIT; исходный код: github.com/Flowseal/tg-ws-proxy. Он скачивается по решению пользователя в %APPDATA%\\ZapretDeck\\tgws и может быть удалён в любой момент.",
            "The official tg-ws-proxy client is distributed under the MIT license; source code: github.com/Flowseal/tg-ws-proxy. It is downloaded by user choice into %APPDATA%\\ZapretDeck\\tgws and can be removed at any time.",
        );
        let t_warn = self.lv(
            "Предупреждение: обновление стороннего компонента может привести к несовместимости или поломке. Перед обновлением сохраняется предыдущая версия — её можно вернуть в разделе «Официальный клиент».",
            "Warning: updating the third-party component may cause incompatibility or breakage. The previous version is saved before updating and can be restored in “Official client”.",
        );
        let b_download = self.lv("Скачать и установить", "Download and install");
        let b_open_official_module = self.lv("Открыть официальный модуль", "Open official module");
        let b_open_releases = self.lv("Открыть релизы", "Open releases");
        let b_start = self.lv("Запустить", "Start");
        let b_stop = self.lv("Остановить", "Stop");
        let b_restart = self.lv("Перезапустить", "Restart");
        let b_open_tg = self.lv("Открыть в Telegram", "Open in Telegram");
        let b_copy_link = self.lv("Скопировать ссылку", "Copy link");
        let b_save = self.lv("Сохранить основные настройки", "Save basic settings");
        let b_apply_advanced = self.lv("Применить дополнительные", "Apply advanced");
        let b_regen = self.lv("Сгенерировать", "Generate");
        let b_integrity = self.lv("Проверить целостность", "Check integrity");
        let b_check_updates = self.lv("Проверить обновления", "Check for updates");
        let b_update = self.lv("Обновить", "Update");
        let b_remove = self.lv("Удалить официальный клиент", "Remove official client");
        let b_stop_external = self.lv("Остановить другой TgWsProxy…", "Stop the other TgWsProxy…");
        let b_import = self.lv("Импортировать настройки…", "Import settings…");
        let b_repair = self.lv("Переустановить официальный клиент…", "Reinstall the official client…");

        let present_txt = if present {
            self.lv("Официальный клиент установлен.", "The official client is installed.")
        } else {
            self.lv(
                "Официальный клиент tg-ws-proxy не установлен. Скачайте его, чтобы использовать этот вариант; нативный движок работает без него.",
                "The official tg-ws-proxy client is not installed. Download it to use this option; the native engine works without it.",
            )
        };
        let (status_txt, status_color) = if engine_native {
            if native_running {
                (self.l("работает", "running").to_string(), p.success)
            } else {
                (
                    self.l("остановлен", "stopped").to_string(),
                    p.text_secondary,
                )
            }
        } else {
            match &status {
                tgproxy::ProcessStatus::Running { .. } => {
                    (self.l("работает", "running").to_string(), p.success)
                }
                tgproxy::ProcessStatus::ExternalRunning { .. } => (
                    self.l("запущен другой экземпляр", "another instance is running")
                        .to_string(),
                    p.warning,
                ),
                tgproxy::ProcessStatus::Stopped => (
                    self.l("остановлен", "stopped").to_string(),
                    p.text_secondary,
                ),
            }
        };
        let version_txt = if engine_native {
            self.lv("встроенный (Rust)", "built-in (Rust)")
        } else {
            installed
                .as_ref()
                .map(|i| i.version.clone())
                .unwrap_or_else(|| self.lv("неизвестна", "unknown"))
        };
        let addr_txt = format!("{}:{}", saved_cfg.host, saved_cfg.port);
        let secret_txt = saved_cfg.secret.clone();
        let link_row = format!("{}: {}", self.lv("Ссылка", "Link"), link);
        let note_tray = self.lv(
            "При запуске tg-ws-proxy создаёт собственный значок в системном трее — это отдельное приложение.",
            "When started, tg-ws-proxy creates its own system tray icon — it is a separate application.",
        );
        let note_external = self.lv(
            "Обнаружен запущенный TgWsProxy не из папки ZapretDeck. Остановите его, чтобы освободить порт и избежать конфликта с выбранным движком.",
            "A TgWsProxy instance not from the ZapretDeck folder is running. Stop it to free the port and avoid a conflict with the selected engine.",
        );
        let note_import = self.lv(
            "Найдены настройки другого tg-ws-proxy, отличающиеся от настроек ZapretDeck. Их можно импортировать: хост, порт, секрет, DC → IP и остальные общие параметры.",
            "Settings of another tg-ws-proxy that differ from ZapretDeck settings were found. You can import host, port, secret, DC → IP and other shared options.",
        );
        let repair_note = self.lv(
            "Переустановка скачивает последний релиз с GitHub, проверяет SHA-256 и заменяет файлы официального клиента. Используйте её, если файл изменён, повреждён или отсутствует. Повреждённый файл не сохраняется в резервные версии.",
            "Reinstall downloads the latest GitHub release, verifies SHA-256 and replaces the official client files. Use it if the file is modified, damaged or missing. A damaged file is not saved as a backup version.",
        );
        let note_config_bad = self.lv(
            "Файл config.json повреждён и будет заменён настройками по умолчанию при сохранении.",
            "config.json is damaged and will be replaced with defaults when saving.",
        );

        let t_status = self.lv("Статус", "Status");
        let t_version = self.lv("Версия", "Version");
        let t_address = self.lv("Адрес", "Address");
        let t_secret = self.lv("Секрет", "Secret");
        let t_host = self.lv("Хост", "Host");
        let t_port = self.lv("Порт", "Port");
        let t_secret_hint = self.lv(
            "Секрет — 32 шестнадцатеричных символа. Он используется в ссылке tg://proxy; после изменения сохраните настройки — запущенный прокси перезапустится автоматически.",
            "The secret is 32 hexadecimal characters. It is used in the tg://proxy link; after changing it, save settings — the running proxy will restart automatically.",
        );
        let t_route = self.lv("Маршрутизация Telegram", "Telegram routing");
        let t_dc = self.lv("DC → IP", "DC → IP");
        let t_dc_hint = self.lv(
            "По одной записи в строке в формате DC:IP, например 2:149.154.167.220. Используется для подключения к серверам Telegram.",
            "One entry per line in DC:IP format, for example 2:149.154.167.220. Used to connect to Telegram servers.",
        );
        let t_cfproxy = self.lv("CF Proxy fallback", "CF Proxy fallback");
        let cfproxy_hint = self.lv(
            "При недоступности WebSocket направлять трафик через Cloudflare-прокси. Обычно следует оставить включённым.",
            "Forward traffic through Cloudflare proxy when WebSocket is unavailable. Usually should stay enabled.",
        );
        let t_h2 = self.lv("HTTP/2 для медиа", "HTTP/2 for media");
        let h2_hint = self.lv(
            "Использовать HTTP/2 для медиа-соединений через CF Proxy. Требует включённого CF Proxy fallback.",
            "Use HTTP/2 for media connections through CF Proxy. Requires CF Proxy fallback.",
        );
        let t_user_domains = self.lv(
            "Свои домены CF Proxy",
            "Custom CF Proxy domains",
        );
        let user_domains_hint = self.lv(
            "Список доменов Cloudflare-прокси через пробел, запятую или с новой строки. Если выключено, используется автоматический список Flowseal.",
            "Cloudflare proxy domains separated by spaces, commas or new lines. When disabled, Flowseal's automatic list is used.",
        );
        let t_worker_domains = self.lv(
            "Домены Cloudflare Worker",
            "Cloudflare Worker domains",
        );
        let worker_domains_hint = self.lv(
            "Домены ваших Cloudflare Worker для fallback-подключений. Оставьте пустым, если они не используются.",
            "Your Cloudflare Worker domains for fallback connections. Leave empty if unused.",
        );
        let t_extra = self.lv("Сеть и отладка", "Network and debugging");
        let t_buf = self.lv("Буфер, KB", "Buffer, KB");
        let t_pool = self.lv("Размер пула", "Pool size");
        let t_log_mb = self.lv("Журнал, MB", "Log, MB");
        let t_force_test_dc = self.lv("Тестовые DC", "Test DCs");
        let force_test_dc_hint = self.lv(
            "Принудительно направлять весь трафик в тестовые дата-центры Telegram. Обычно не требуется.",
            "Force all traffic to Telegram test data centers. Usually not needed.",
        );
        let t_no_secure = self.lv("Без TLS (порт 80)", "No secure (port 80)");
        let no_secure_hint = self.lv(
            "Использовать незашифрованные HTTP/WebSocket-соединения для CF Proxy/Worker (порт 80). Не рекомендуется.",
            "Use unencrypted HTTP/WebSocket connections for CF Proxy/Worker (port 80). Not recommended.",
        );
        let t_verbose = self.lv("Подробный журнал", "Verbose log");
        let verbose_hint = self.lv(
            "Писать подробные отладочные события: для нативного движка — в журнал Telegram-прокси (раздел «Журнал Telegram-прокси»), для официального клиента — в его собственный proxy.log (уровень DEBUG вместо INFO).",
            "Write detailed debug events: for the native engine into the Telegram proxy log (the “Telegram proxy log” section), for the official client into its own proxy.log (DEBUG level instead of INFO).",
        );
        let t_save_note = self.lv(
            "Кнопка «Сохранить основные настройки» применяет адрес, порт и секрет; запущенный прокси перезапускается автоматически. Остальные параметры находятся в «Дополнительных настройках». Общие настройки хранятся в %APPDATA%\\ZapretDeck\\tgproxy\\config.json; для официального клиента они копируются в его папку.",
            "The “Save basic settings” button applies the address, port and secret; the running proxy restarts automatically. Other options are under “Advanced settings”. Shared settings are stored in %APPDATA%\\ZapretDeck\\tgproxy\\config.json; for the official client they are copied into its folder.",
        );
        let t_engine = self.lv("Движок", "Engine");
        let e_native = self.lv(
            "Нативный движок (встроенный)",
            "Native engine (built-in)",
        );
        let e_official = self.lv(
            "Официальный клиент tg-ws-proxy",
            "Official tg-ws-proxy client",
        );
        let engine_details_hint = self.lv(
            "Нативный движок поддерживает пул WebSocket-соединений (DC → IP, SNI и fronting), HTTP/2 для медиа через CF Proxy, CF Proxy WebSocket fallback (список Flowseal или свои домены), Cloudflare Worker и прямое TCP-подключение к DC как резерв. Официальный клиент — отдельное приложение Flowseal с собственным значком в трее. При переключении запущенного движка активные соединения Telegram прерываются.",
            "The native engine supports a WebSocket pool (DC → IP, SNI and fronting), HTTP/2 for media through CF Proxy, CF Proxy WebSocket fallback (Flowseal list or custom domains), Cloudflare Worker and a direct TCP connection to the DC as fallback. The official client is a separate Flowseal application with its own tray icon. Switching a running engine interrupts active Telegram connections.",
        );
        let native_engine_note = self.lv(
            "Нативный движок на Rust встроен в ZapretDeck, не требует скачивания и поддерживает те же маршруты, что и официальный клиент. При переключении движка запущенный прокси перезапускается.",
            "The built-in native Rust engine needs no download and supports the same routes as the official client. Switching engines restarts a running proxy.",
        );
        let official_engine_note = self.lv(
            "Официальный клиент Flowseal — отдельное приложение tg-ws-proxy со своим значком в трее. Скачивается по решению пользователя; обновлениями управляет ZapretDeck с бэкапом и откатом. При переключении движка запущенный прокси перезапускается.",
            "The Flowseal official client is a separate tg-ws-proxy application with its own tray icon. It is downloaded by user choice; updates are managed by ZapretDeck with backup and rollback. Switching engines restarts a running proxy.",
        );
        let module_missing_official = self.lv(
            "Официальный клиент tg-ws-proxy не установлен. Его можно скачать с GitHub по своему решению — нативный движок работает без него.",
            "The official tg-ws-proxy client is not installed. You can download it from GitHub by your own decision — the native engine works without it.",
        );
        let settings_unavailable_txt = self.lv(
            "Настройки прокси недоступны, пока официальный клиент не установлен. Установите его во вкладке «Подключение» или выберите нативный движок.",
            "Proxy settings are unavailable until the official client is installed. Install it on the “Connection” tab or choose the native engine.",
        );
        let native_note = self.lv(
            "Нативный движок работает внутри ZapretDeck, обновляется вместе с приложением и не требует отдельного значка в трее или проверки целостности. Если Telegram уже настроен на другой прокси, откройте ссылку заново или импортируйте его настройки — секрет должен совпадать.",
            "The native engine runs inside ZapretDeck, updates together with the app and needs no separate tray icon or integrity check. If Telegram is already configured for another proxy, open the link again or import that proxy's settings — the secret must match.",
        );
        let t_advanced = self.lv("Дополнительные настройки", "Advanced settings");
        let advanced_hint = self.lv(
            "Маршрутизация Telegram (DC → IP, CF Proxy, HTTP/2, свои домены и Cloudflare Worker), буфер сокетов, размер пула WebSocket, журнал, тестовые DC и параметры TLS. Обычно менять их не требуется. Тумблеры применяются сразу, текстовые и числовые поля — кнопкой «Применить дополнительные».",
            "Telegram routing (DC → IP, CF Proxy, HTTP/2, custom domains and Cloudflare Worker), socket buffer, WebSocket pool size, log, test DCs and TLS options. Usually no changes are needed. Toggles apply immediately; text and numeric fields apply with “Apply advanced”.",
        );
        let advanced_apply_note = self.lv(
            "Применяет DC → IP, списки доменов, буфер, пул и журнал; запущенный прокси перезапускается автоматически.",
            "Applies DC → IP, domain lists, buffer, pool and log; the running proxy restarts automatically.",
        );
        let advanced_summary = self.lv(
            "Тумблеры применяются сразу при переключении; текстовые и числовые поля — кнопкой «Применить дополнительные».",
            "Toggles apply immediately; text and numeric fields apply with “Apply advanced”.",
        );
        let buffer_hint = self.lv(
            "Буфер — размер буферов сокетов WebSocket, KB. Пул — число прогретых WebSocket-соединений (0 — выключить; нативный движок использует не более 32). Журнал — максимальный размер подробного журнала официального клиента, MB; журнал Telegram-прокси в разделе «Журнал Telegram-прокси» ротируется отдельно (до 3 файлов по 2 MB).",
            "Buffer — WebSocket socket buffer size in KB. Pool — number of pre-warmed WebSocket connections (0 disables it; the native engine uses at most 32). Log — maximum size of the official client's detailed log in MB; the Telegram proxy log in the “Telegram proxy log” section rotates separately (up to 3 files of 2 MB each).",
        );
        let http2_dep_note = self.lv(
            "HTTP/2 не используется, пока выключен CF Proxy fallback.",
            "HTTP/2 is not used while CF Proxy fallback is off.",
        );
        let dirty_basic_note = self.lv(
            "Есть несохранённые изменения.",
            "There are unsaved changes.",
        );
        let dirty_advanced_note = self.lv(
            "Есть неприменённые изменения.",
            "There are unapplied changes.",
        );
        let basic_error_text = self.tg_basic_error.clone();
        let advanced_error_text = self.tg_advanced_error.clone();
        let official_module_heading = self.lv(
            "Официальный клиент tg-ws-proxy",
            "Official tg-ws-proxy client",
        );
        let official_under_native_note = self.lv(
            "Не используется нативным движком. Автообновления официального клиента продолжают работать по расписанию. Управление клиентом (целостность, обновление, откат, удаление) скрыто.",
            "Not used by the native engine. Official client auto-updates continue on schedule. Client management (integrity, update, rollback, removal) is hidden.",
        );
        let t_show_official_mgmt = self.lv(
            "Показать управление официальным клиентом",
            "Show official client management",
        );
        let t_check = self.lv("Целостность", "Integrity");
        let t_update = self.lv("Обновления", "Updates");
        let t_tg_upd_settings = self.lv(
            "Расписание проверок и бэкапы",
            "Check schedule and backups",
        );
        let t_upd_mode = self.lv("Режим обновлений", "Update mode");
        let t_upd_mode_hint = self.lv(
            "Настройки относятся только к официальному клиенту tg-ws-proxy и не зависят от обновлений zapret. Проверка выполняется при установленном официальном клиенте, независимо от выбранного движка. Автообновление скачивает и устанавливает новые версии с проверкой SHA-256, резервной копией и перезапуском.",
            "These settings apply only to the official tg-ws-proxy client and are independent from zapret updates. Checks run while the official client is installed, regardless of the selected engine. Auto-update downloads and installs new versions with SHA-256 verification, a backup and a restart.",
        );
        let tg_mode_off = self.lv("Выключено", "Off");
        let tg_mode_notify = self.lv("Только уведомлять", "Notify only");
        let tg_mode_auto = self.lv("Автообновление", "Auto-update");
        let t_upd_sched = self.lv("Расписание проверки обновлений", "Update check schedule");
        let tg_every_hour = self.lv("Раз в час", "Every hour");
        let tg_every_3 = self.lv("Раз в 3 часа", "Every 3 hours");
        let tg_every_6 = self.lv("Раз в 6 часов", "Every 6 hours");
        let tg_every_12 = self.lv("Раз в 12 часов", "Every 12 hours");
        let tg_every_day = self.lv("Раз в сутки", "Every day");
        let t_upd_startup = self.lv("Проверять обновления при запуске", "Check for updates at startup");
        let l_next_tg = self.lv("Следующая проверка", "Next check");
        let t_tg_keep = self.lv("Хранить бэкапов", "Backups to keep");
        let tg_backup_note = self.lv(
            "Перед обновлением, переустановкой и откатом официального клиента предыдущая версия сохраняется автоматически; старые копии сверх лимита удаляются.",
            "Before updating, reinstalling or rolling back the official client, the previous version is saved automatically; old copies beyond the limit are removed.",
        );
        let tg_upd_note = if tg_update_mode == "auto" {
            self.lv(
                "Автообновление включено: новые версии официального клиента устанавливаются автоматически по расписанию, даже если выбран нативный движок (при установленном официальном клиенте).",
                "Auto-update is on: new official client versions are installed automatically on schedule, even when the native engine is selected (if the official client is installed).",
            )
        } else if tg_update_mode == "notify" {
            self.lv(
                "Только уведомления: ZapretDeck проверяет обновления официального клиента и сообщает о новой версии; установка выполняется вручную.",
                "Notifications only: ZapretDeck checks for official client updates and reports a new version; installation is manual.",
            )
        } else {
            self.lv(
                "Автоматические проверки обновлений официального клиента выключены. Ручная проверка доступна в карточке «Обновления».",
                "Automatic official client update checks are off. Manual checking is available in the “Updates” card.",
            )
        };
        let tg_next_text = if tg_update_mode != "off" {
            let t = *self.shared.next_tgproxy_check.lock().unwrap();
            let left = t.saturating_duration_since(Instant::now());
            format!(
                "{:02}:{:02}:{:02}",
                left.as_secs() / 3600,
                (left.as_secs() % 3600) / 60,
                left.as_secs() % 60
            )
        } else {
            self.lv("не запланирована", "not scheduled").to_string()
        };
        let tg_update_status_text = match tg_update_mode.as_str() {
            "auto" => {
                if ru {
                    format!(
                        "Автообновление официального клиента включено. Следующая проверка: {tg_next_text}"
                    )
                } else {
                    format!(
                        "Official client auto-update is on. Next check: {tg_next_text}"
                    )
                }
            }
            "notify" => {
                if ru {
                    format!(
                        "Проверка обновлений официального клиента включена (только уведомления). Следующая проверка: {tg_next_text}"
                    )
                } else {
                    format!(
                        "Official client update checks are on (notify only). Next check: {tg_next_text}"
                    )
                }
            }
            _ => {
                if ru {
                    "Автообновление официального клиента выключено.".to_string()
                } else {
                    "Official client auto-update is off.".to_string()
                }
            }
        };
        let t_repair = self.lv(
            "Переустановка официального клиента",
            "Reinstall official client",
        );
        let t_rollback = self.lv(
            "Возврат предыдущей версии",
            "Restore previous version",
        );
        let t_remove = self.lv("Удаление официального клиента", "Remove official client");
        let t_addr_card = self.lv("Адрес и секрет", "Address and secret");
        let l_last_check = self.lv("Последняя проверка:", "Last check:");
        let l_expected = "SHA-256:";
        let l_actual = self.lv("Фактический SHA-256:", "Actual SHA-256:");

        let connection_integrity_warn = integrity
            .as_ref()
            .filter(|r| r.has_issues())
            .map(|r| self.tgproxy_integrity_issue_text(r))
            .unwrap_or_default();
        let (int_txt, int_color) = match &integrity {
            None => (
                self.l("не проверялась", "not checked").to_string(),
                p.text_secondary,
            ),
            Some(r) if r.is_ok() => (
                self.l("без отличий", "no differences").to_string(),
                p.success,
            ),
            Some(r) => match r.status.as_str() {
                "modified" => (
                    self.l("файл изменён", "file modified").to_string(),
                    p.error,
                ),
                "missing_exe" | "missing" => (
                    self.l("файл отсутствует", "file is missing").to_string(),
                    p.error,
                ),
                "missing_meta" => (
                    self.l("нет метаданных", "metadata is missing").to_string(),
                    p.error,
                ),
                "unreadable" => (
                    self.l("ошибка чтения", "read error").to_string(),
                    p.error,
                ),
                _ => (
                    self.l("ошибка проверки", "check failed").to_string(),
                    p.warning,
                ),
            },
        };
        let update_managed_note = self.lv(
            "Встроенное самообновление tg-ws-proxy отключено: обновлениями управляет ZapretDeck с проверкой SHA-256, резервной копией и возможностью отката.",
            "The built-in tg-ws-proxy self-update is disabled: updates are managed by ZapretDeck with SHA-256 verification, a backup and rollback.",
        );
        let (upd_txt, upd_color) = match &remote {
            Some(r) => {
                let has_update = installed
                    .as_ref()
                    .map(|i| tgproxy::is_newer(&i.version, &r.version))
                    .unwrap_or(false);
                if has_update {
                    (
                        if ru {
                            format!("доступна версия {}", r.version)
                        } else {
                            format!("version {} is available", r.version)
                        },
                        p.warning,
                    )
                } else {
                    (
                        self.lv("актуальная версия", "up to date").to_string(),
                        p.success,
                    )
                }
            }
            None => {
                if let Some(err) = &remote_error {
                    (err.clone(), p.error)
                } else {
                    (
                        self.l("не проверялась", "not checked").to_string(),
                        p.text_secondary,
                    )
                }
            }
        };
        let has_remote_update = remote
            .as_ref()
            .map(|r| {
                installed
                    .as_ref()
                    .map(|i| tgproxy::is_newer(&i.version, &r.version))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        let remote_version = remote.as_ref().map(|r| r.version.clone()).unwrap_or_default();
        let rollback_note = if backups.is_empty() {
            self.lv(
                "Резервных версий пока нет. Перед обновлением предыдущая версия сохраняется автоматически.",
                "No backup versions yet. The previous version is saved automatically before an update.",
            )
        } else {
            let newest = &backups[0];
            if ru {
                format!(
                    "Доступно резервных версий: {}. Последняя: v{} ({}).",
                    backups.len(),
                    newest.version,
                    newest.saved_at
                )
            } else {
                format!(
                    "Backup versions available: {}. Latest: v{} ({}).",
                    backups.len(),
                    newest.version,
                    newest.saved_at
                )
            }
        };
        let remove_note = self.lv(
            "Удаляет официальный клиент tg-ws-proxy, все его резервные версии, журнал и отчёт целостности из %APPDATA%\\ZapretDeck\\tgws. Общие настройки Telegram-прокси сохраняются для нативного движка. Если официальный клиент запущен, он будет остановлен. Файлы zapret не затрагиваются.",
            "Removes the official tg-ws-proxy client, all its backup versions, log and integrity report from %APPDATA%\\ZapretDeck\\tgws. Shared Telegram proxy settings are kept for the native engine. If the official client is running, it will be stopped. zapret files are not touched.",
        );

        self.nav_anchors.clear();
        self.nav_anchor(ui, "tgproxy_connection");
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &t_conn);
            draw_muted(ui, &p, &t_desc);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_engine.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &engine_details_hint) {
                    hint_popup = Some(engine_details_hint.clone());
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if draw_radio(ui, &p, engine == "native", &e_native) {
                    engine = "native".into();
                }
                ui.add_space(18.0);
                if draw_radio(ui, &p, engine == "official", &e_official) {
                    engine = "official".into();
                }
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                if engine == "native" {
                    &native_engine_note
                } else {
                    &official_engine_note
                },
            );
            if engine == "official" {
                ui.add_space(6.0);
                draw_muted(ui, &p, &t_attr);
                if present {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(t_warn.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add_space(8.0);
                    draw_muted(ui, &p, &module_missing_official);
                    ui.add_space(8.0);
                    if draw_btn(ui, &p, &b_download, BtnKind::Normal, !busy) {
                        action = Some(Action::TgProxyDownload);
                    }
                }
            }
            if present {
                ui.add_space(8.0);
                if draw_btn(ui, &p, &b_open_official_module, BtnKind::Normal, true) {
                    action = Some(Action::TgProxyOpenModule);
                }
            }
            draw_separator(ui, &p, 12.0, 12.0);
            if let Some(path) = &import_candidate {
                ui.add(
                    egui::Label::new(
                        RichText::new(note_import.as_str())
                            .size(TEXT_MUTED)
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(path.display().to_string())
                            .font(font_mono(TEXT_MONO_SMALL))
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                if draw_btn(ui, &p, &b_import, BtnKind::Normal, !busy) {
                    action = Some(Action::TgProxyImportConfig);
                }
            }
            ui.add_space(10.0);
            if controls_available {
                let kv_col = kv_column_width(
                    ui,
                    &p,
                    &[
                        (t_status.as_str(), None),
                        (t_version.as_str(), None),
                        (t_address.as_str(), None),
                        (t_secret.as_str(), None),
                    ],
                );
                draw_kv_col(
                    ui,
                    &p,
                    &t_status,
                    &status_txt,
                    kv_col,
                    true,
                    Some(status_color),
                    Some(status_color),
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_version,
                    &version_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_address,
                    &addr_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_secret,
                    &secret_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                if let Some((pid, path)) = &external_info {
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.warning))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(note_external.as_str())
                                        .size(TEXT_MUTED)
                                        .color(p.warning),
                                )
                                .wrap(),
                            );
                            ui.add_space(4.0);
                            if path.is_empty() {
                                draw_muted(ui, &p, &format!("PID {pid}"));
                            } else {
                                let short = shorten_middle(path, 54);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new(format!("PID {pid}:"))
                                            .font(font_mono(TEXT_MONO_SMALL))
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(short)
                                                .font(font_mono(TEXT_MONO_SMALL))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    )
                                    .on_hover_text(path);
                                });
                            }
                            ui.add_space(8.0);
                            if draw_btn(
                                ui,
                                &p,
                                &b_stop_external,
                                BtnKind::DangerOutline,
                                !busy,
                            ) {
                                action = Some(Action::TgProxyStopExternal);
                            }
                        });
                }
                if config_error {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(note_config_bad.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if handshake_warned {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(handshake_warning.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if engine == "official" && !connection_integrity_warn.is_empty() {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{t_check}: {connection_integrity_warn}"
                            ))
                            .size(TEXT_MUTED)
                            .color(p.error),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(12.0);
                let w3 = ((ui.available_width() - 16.0) / 3.0).max(90.0);
                ui.horizontal(|ui| {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_start,
                        BtnKind::Primary,
                        w3,
                        !busy && !running && !external_running,
                    ) {
                        action = Some(Action::TgProxyStart);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_stop,
                        BtnKind::Danger,
                        w3,
                        !busy && running,
                    ) {
                        action = Some(Action::TgProxyStop);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(ui, &p, &b_restart, BtnKind::Normal, w3, !busy && running) {
                        action = Some(Action::TgProxyRestart);
                    }
                });
                ui.add_space(8.0);
                let w2 = ((ui.available_width() - 8.0) / 2.0).max(120.0);
                ui.horizontal(|ui| {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_open_tg,
                        BtnKind::Normal,
                        w2,
                        !busy,
                    ) {
                        action = Some(Action::TgProxyOpenLink);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_copy_link,
                        BtnKind::Normal,
                        w2,
                        !busy,
                    ) {
                        action = Some(Action::TgProxyCopyLink);
                    }
                });
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(10.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(link_row.as_str())
                                    .font(font_mono(TEXT_MONO_SMALL))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(10.0);
                draw_muted(
                    ui,
                    &p,
                    if engine == "native" {
                        &native_note
                    } else {
                        &note_tray
                    },
                );
            }
            if busy {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(busy_label.as_str())
                            .size(TEXT_MUTED)
                            .color(p.accent),
                    );
                });
            }
        });

        self.nav_anchor(ui, "tgproxy_settings");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_settings);
        if !controls_available {
            draw_card(ui, &p, |ui| {
                draw_muted(ui, &p, &settings_unavailable_txt);
            });
        } else {
            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_addr_card);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_host.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut host, 190.0, "127.0.0.1");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_port.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut port_s, 80.0, "1443");
                });
                ui.add_space(10.0);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_secret.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut secret, 344.0, "32 hex");
                    ui.add_space(8.0);
                    if draw_btn(ui, &p, &b_regen, BtnKind::Normal, !busy) {
                        action = Some(Action::TgProxyRegenerateSecret);
                    }
                });
                ui.add_space(6.0);
                draw_muted(ui, &p, &t_secret_hint);
                ui.add_space(10.0);
                draw_separator(ui, &p, 14.0, 14.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(ui, &p, &b_save, BtnKind::Primary, w_full, !busy) {
                    action = Some(Action::TgProxySave);
                }
                if basic_dirty {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(dirty_basic_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if let Some(err) = &basic_error_text {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .size(TEXT_MUTED)
                                .color(p.error),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.0);
                draw_muted(ui, &p, &t_save_note);
            });

            draw_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut advanced_open, &t_advanced);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &advanced_hint) {
                        hint_popup = Some(advanced_hint.clone());
                    }
                });
            if advanced_open {
                ui.add_space(10.0);
                draw_separator(ui, &p, 14.0, 14.0);
                draw_muted(ui, &p, &advanced_summary);
                ui.add_space(10.0);
                draw_card_title(ui, &p, &t_route);
                ui.label(
                    RichText::new(t_dc.as_str())
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);
                let w = (ui.available_width() - 4.0).max(200.0);
                draw_text_area(
                    ui,
                    &p,
                    &mut dc_ip,
                    w,
                    3,
                    "2:149.154.167.220",
                );
                ui.add_space(4.0);
                draw_muted(ui, &p, &t_dc_hint);
                draw_separator(ui, &p, 14.0, 14.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut cfproxy, &t_cfproxy);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &cfproxy_hint) {
                        hint_popup = Some(cfproxy_hint.clone());
                    }
                    ui.add_space(18.0);
                    let _ = draw_toggle(ui, &p, &mut h2, &t_h2);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &h2_hint) {
                        hint_popup = Some(h2_hint.clone());
                    }
                });
                if !cfproxy && h2 {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(http2_dep_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                draw_separator(ui, &p, 14.0, 14.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut user_enabled, &t_user_domains);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &user_domains_hint) {
                        hint_popup = Some(user_domains_hint.clone());
                    }
                });
                if user_enabled {
                    ui.add_space(6.0);
                    let w = (ui.available_width() - 4.0).max(200.0);
                    draw_text_area(
                        ui,
                        &p,
                        &mut user_domains,
                        w,
                        2,
                        "example.com",
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut worker_enabled, &t_worker_domains);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &worker_domains_hint) {
                        hint_popup = Some(worker_domains_hint.clone());
                    }
                });
                if worker_enabled {
                    ui.add_space(6.0);
                    let w = (ui.available_width() - 4.0).max(200.0);
                    draw_text_area(
                        ui,
                        &p,
                        &mut worker_domains,
                        w,
                        2,
                        "worker.example.com",
                    );
                }
                draw_separator(ui, &p, 14.0, 14.0);
                draw_card_title(ui, &p, &t_extra);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_buf.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut buf_kb, 80.0, "256");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_pool.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut pool_size, 70.0, "4");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_log_mb.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut log_max_mb, 70.0, "5");
                });
                ui.add_space(4.0);
                draw_muted(ui, &p, &buffer_hint);
                ui.add_space(10.0);
                draw_separator(ui, &p, 12.0, 12.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut force_test_dc, &t_force_test_dc);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &force_test_dc_hint) {
                        hint_popup = Some(force_test_dc_hint.clone());
                    }
                    ui.add_space(16.0);
                    let _ = draw_toggle(ui, &p, &mut verbose, &t_verbose);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &verbose_hint) {
                        hint_popup = Some(verbose_hint.clone());
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut no_secure, &t_no_secure);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &no_secure_hint) {
                        hint_popup = Some(no_secure_hint.clone());
                    }
                });
                draw_separator(ui, &p, 14.0, 14.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(ui, &p, &b_apply_advanced, BtnKind::Primary, w_full, !busy) {
                    action = Some(Action::TgProxyApplyAdvanced);
                }
                if advanced_dirty {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(dirty_advanced_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if let Some(err) = &advanced_error_text {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .size(TEXT_MUTED)
                                .color(p.error),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.0);
                draw_muted(ui, &p, &advanced_apply_note);
            }
            });
        }

        let t_log_cat = self.lv("Журнал Telegram-прокси", "Telegram proxy log");
        self.nav_anchor(ui, "tgproxy_log");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_log_cat);
        draw_card(ui, &p, |ui| {
            self.tgproxy_log_section(ui, &p, &mut hint_popup, &mut action);
        });

        if !engine_native || present {
        self.nav_anchor(ui, "tgproxy_integrity");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_integrity_upd);
        if engine_native && present {
            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &official_module_heading);
                draw_muted(ui, &p, &official_under_native_note);
                ui.add_space(6.0);
                draw_muted(ui, &p, &tg_update_status_text);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut official_open, &t_show_official_mgmt);
                });
            });
        }
        let official_visible = !engine_native || official_open;

        if present && official_visible {
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &t_tg_upd_settings);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_upd_mode.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &t_upd_mode_hint) {
                    hint_popup = Some(t_upd_mode_hint.clone());
                }
            });
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("tgproxy_update_mode").app_style(&p)
                .width(260.0)
                .selected_text(match tg_update_mode.as_str() {
                    "auto" => tg_mode_auto.clone(),
                    "notify" => tg_mode_notify.clone(),
                    _ => tg_mode_off.clone(),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut tg_update_mode, "off".into(), tg_mode_off.clone());
                    ui.selectable_value(&mut tg_update_mode, "notify".into(), tg_mode_notify.clone());
                    ui.selectable_value(&mut tg_update_mode, "auto".into(), tg_mode_auto.clone());
                });
            ui.add_space(6.0);
            draw_muted(ui, &p, &tg_upd_note);
            if tg_update_mode != "off" {
                draw_separator(ui, &p, 14.0, 14.0);
                ui.label(
                    RichText::new(t_upd_sched.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(8.0);
                egui::ComboBox::from_id_salt("tgproxy_update_schedule").app_style(&p)
                    .width(220.0)
                    .selected_text(match tg_update_hours {
                        1 => tg_every_hour.clone(),
                        3 => tg_every_3.clone(),
                        6 => tg_every_6.clone(),
                        12 => tg_every_12.clone(),
                        24 => tg_every_day.clone(),
                        other => format!(
                            "{other} {}",
                            if ru { "ч" } else { "h" }
                        ),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut tg_update_hours, 1, tg_every_hour.clone());
                        ui.selectable_value(&mut tg_update_hours, 3, tg_every_3.clone());
                        ui.selectable_value(&mut tg_update_hours, 6, tg_every_6.clone());
                        ui.selectable_value(&mut tg_update_hours, 12, tg_every_12.clone());
                        ui.selectable_value(&mut tg_update_hours, 24, tg_every_day.clone());
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut tg_update_startup, &t_upd_startup);
                });
                ui.add_space(6.0);
                draw_kv(ui, &p, &l_next_tg, &tg_next_text, None, None, None);
            }
            draw_separator(ui, &p, 14.0, 14.0);
            ui.horizontal(|ui| {
                combo_row(
                    ui,
                    &t_tg_keep,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("tgproxy_keep_backups").app_style(&p)
                            .width(70.0)
                            .selected_text(tg_keep_backups.to_string())
                            .show_ui(ui, |ui| {
                                for n in [3u32, 5, 10] {
                                    ui.selectable_value(
                                        &mut tg_keep_backups,
                                        n,
                                        n.to_string(),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            ui.add_space(6.0);
            draw_muted(ui, &p, &tg_backup_note);
        });
        }

        if !present {
            if !engine_native {
                draw_card(ui, &p, |ui| {
                    draw_muted(ui, &p, &present_txt);
                });
            }
        } else if official_visible {
            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_check);
                draw_kv(
                    ui,
                    &p,
                    &t_status,
                    &int_txt,
                    Some(int_color),
                    Some(int_color),
                    None,
                );
                if let Some(r) = &integrity {
                    if !r.checked_at.is_empty() {
                        ui.add_space(6.0);
                        draw_muted(ui, &p, &format!("{l_last_check} {}", r.checked_at));
                    }
                    if !r.expected_sha256.is_empty() {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{l_expected} {}", r.expected_sha256))
                                    .font(font_mono(TEXT_MONO_SMALL))
                                    .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                    }
                    if r.status == "modified" && !r.actual_sha256.is_empty() {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{l_actual} {}", r.actual_sha256))
                                    .font(font_mono(TEXT_MONO_SMALL))
                                    .color(p.error),
                            )
                            .wrap(),
                        );
                    }
                    if !r.note.is_empty() {
                        ui.add_space(4.0);
                        draw_muted(ui, &p, &r.note);
                    }
                }
                ui.add_space(10.0);
                if draw_btn(ui, &p, &b_integrity, BtnKind::Normal, !busy) {
                    action = Some(Action::TgProxyCheckIntegrity);
                }
            });

            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_update);
                draw_muted(ui, &p, &update_managed_note);
                ui.add_space(10.0);
                draw_kv(
                    ui,
                    &p,
                    &t_status,
                    &upd_txt,
                    Some(upd_color),
                    Some(upd_color),
                    None,
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if draw_btn(ui, &p, &b_check_updates, BtnKind::Normal, !busy) {
                        action = Some(Action::TgProxyCheckUpdate);
                    }
                    if has_remote_update {
                        ui.add_space(10.0);
                        if draw_btn(ui, &p, &b_update, BtnKind::Primary, !busy) {
                            action = Some(Action::TgProxyUpdate);
                        }
                    }
                    ui.add_space(10.0);
                    if draw_btn(ui, &p, &b_open_releases, BtnKind::Normal, true) {
                        action = Some(Action::TgProxyOpenReleases);
                    }
                });
                if has_remote_update && !remote_version.is_empty() {
                    ui.add_space(6.0);
                    draw_muted(
                        ui,
                        &p,
                        &if ru {
                            format!("Будет установлена версия {remote_version}; текущая версия сохранится в резервных.")
                        } else {
                            format!("Version {remote_version} will be installed; the current version will be kept as a backup.")
                        },
                    );
                }
                if let Some(fv) = &failed_version {
                    ui.add_space(6.0);
                    let warn = if ru {
                        format!(
                            "Версия {fv} ранее не запустилась, была автоматически восстановлена предыдущая. Автообновление не устанавливает её повторно; можно попробовать установить вручную."
                        )
                    } else {
                        format!(
                            "Version {fv} previously failed to start and the previous version was restored automatically. Auto-update will not install it again; you can try installing it manually."
                        )
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(warn).size(TEXT_MUTED).color(p.warning),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(10.0);
                draw_separator(ui, &p, 10.0, 10.0);
                draw_card_title(ui, &p, &t_repair);
                draw_muted(ui, &p, &repair_note);
                ui.add_space(8.0);
                if draw_btn(ui, &p, &b_repair, BtnKind::Normal, !busy) {
                    action = Some(Action::TgProxyRepair);
                }
            });

            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_rollback);
                draw_muted(ui, &p, &rollback_note);
                if !backups.is_empty() {
                    let mut sel = self.tg_restore_selected.clone();
                    if !backups.iter().any(|b| sel.as_ref() == Some(&b.path)) {
                        sel = Some(backups[0].path.clone());
                    }
                    ui.add_space(10.0);
                    for backup in backups.clone() {
                        ui.horizontal(|ui| {
                            let label = format!(
                                "v{} — {} · {}",
                                backup.version,
                                backup.saved_at,
                                dpi_native::format_size(backup.size)
                            );
                            if draw_radio(
                                ui,
                                &p,
                                sel.as_ref() == Some(&backup.path),
                                &label,
                            ) {
                                sel = Some(backup.path.clone());
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if draw_btn(
                                        ui,
                                        &p,
                                        &self.lv("Удалить", "Delete"),
                                        BtnKind::Normal,
                                        !busy,
                                    ) {
                                        action = Some(Action::TgProxyDeleteBackup(
                                            backup.path.clone(),
                                        ));
                                    }
                                },
                            );
                        });
                    }
                    self.tg_restore_selected = sel.clone();
                    ui.add_space(8.0);
                    let w_full = (ui.available_width() - 2.0).max(120.0);
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Восстановить", "Restore"),
                        BtnKind::Primary,
                        w_full,
                        !busy && sel.is_some(),
                    ) {
                        if let Some(path) = sel {
                            action = Some(Action::TgProxyRestore(path));
                        }
                    }
                }
            });

            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_remove);
                ui.add(
                    egui::Label::new(
                        RichText::new(remove_note.as_str())
                            .size(TEXT_MUTED)
                            .color(p.warning),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                if draw_btn(ui, &p, &b_remove, BtnKind::Danger, !busy) {
                    action = Some(Action::TgProxyRemove);
                }
            });
        }
        }

        self.tg_host = host;
        self.tg_port = port_s;
        self.tg_secret = secret;
        self.tg_dc_ip = dc_ip;
        self.tg_cfproxy = cfproxy;
        self.tg_h2 = h2;
        self.tg_user_enabled = user_enabled;
        self.tg_user_domains = user_domains;
        self.tg_worker_enabled = worker_enabled;
        self.tg_worker_domains = worker_domains;
        self.tg_buf_kb = buf_kb;
        self.tg_pool_size = pool_size;
        self.tg_log_max_mb = log_max_mb;
        self.tg_force_test_dc = force_test_dc;
        self.tg_no_secure = no_secure;
        self.tg_verbose = verbose;
        self.tg_advanced_open = advanced_open;
        self.tg_official_open = official_open;

        // Advanced switches apply immediately (like toggles in the main
        // zapret settings) and restart a running proxy. Text/numeric advanced
        // fields are applied only by the "Apply" button inside the block.
        let toggles_changed = self.tg_cfproxy != saved_cfg.cfproxy
            || self.tg_h2 != saved_cfg.h2
            || self.tg_user_enabled != saved_cfg.cfproxy_user_domain_enabled
            || self.tg_worker_enabled != saved_cfg.cfproxy_worker_enabled
            || self.tg_force_test_dc != saved_cfg.force_test_dc
            || self.tg_no_secure != saved_cfg.no_secure
            || self.tg_verbose != saved_cfg.verbose;
        if toggles_changed {
            if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                // Revert visual state while another operation is running.
                self.tg_cfproxy = saved_cfg.cfproxy;
                self.tg_h2 = saved_cfg.h2;
                self.tg_user_enabled = saved_cfg.cfproxy_user_domain_enabled;
                self.tg_worker_enabled = saved_cfg.cfproxy_worker_enabled;
                self.tg_force_test_dc = saved_cfg.force_test_dc;
                self.tg_no_secure = saved_cfg.no_secure;
                self.tg_verbose = saved_cfg.verbose;
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Дождитесь завершения текущей операции с tg-ws-proxy.",
                        "Wait for the current tg-ws-proxy operation to finish.",
                    ),
                );
            } else {
                let lang = self.settings.lang.clone();
                let mut values = tgproxy::load_config_values(&lang).0;
                values.cfproxy = self.tg_cfproxy;
                values.h2 = self.tg_h2;
                values.cfproxy_user_domain_enabled = self.tg_user_enabled;
                values.cfproxy_worker_enabled = self.tg_worker_enabled;
                values.force_test_dc = self.tg_force_test_dc;
                values.no_secure = self.tg_no_secure;
                values.verbose = self.tg_verbose;
                if !self.tgproxy_save_values(
                    values,
                    "Дополнительные настройки применены.",
                    "Advanced settings applied.",
                ) {
                    // Keep the form consistent with the saved config if the
                    // write failed.
                    self.tg_cfproxy = saved_cfg.cfproxy;
                    self.tg_h2 = saved_cfg.h2;
                    self.tg_user_enabled = saved_cfg.cfproxy_user_domain_enabled;
                    self.tg_worker_enabled = saved_cfg.cfproxy_worker_enabled;
                    self.tg_force_test_dc = saved_cfg.force_test_dc;
                    self.tg_no_secure = saved_cfg.no_secure;
                    self.tg_verbose = saved_cfg.verbose;
                }
            }
        }

        if tg_update_mode != self.settings.tgproxy_update_mode {
            let old_mode = self.settings.tgproxy_update_mode.clone();
            self.settings.tgproxy_update_mode = tg_update_mode.clone();
            let enabled = tg_update_mode != "off";
            self.shared
                .tgproxy_update_check
                .store(enabled, Ordering::SeqCst);
            if !enabled {
                *self.shared.next_tgproxy_check.lock().unwrap() =
                    Instant::now() + Duration::from_secs(365 * 24 * 3600);
            } else if old_mode == "off" {
                let secs = self.settings.tgproxy_update_hours.max(1) as u64 * 3600;
                let delay = if self.settings.tgproxy_update_on_startup {
                    25
                } else {
                    secs
                };
                *self.shared.next_tgproxy_check.lock().unwrap() =
                    Instant::now() + Duration::from_secs(delay);
            }
            self.save_settings();
        }
        if tg_update_hours != self.settings.tgproxy_update_hours {
            self.settings.tgproxy_update_hours = tg_update_hours.max(1);
            let secs = self.settings.tgproxy_update_hours as u64 * 3600;
            self.shared
                .tgproxy_update_secs
                .store(secs, Ordering::SeqCst);
            if self.settings.tgproxy_update_mode != "off" {
                *self.shared.next_tgproxy_check.lock().unwrap() =
                    Instant::now() + Duration::from_secs(secs);
            }
            self.save_settings();
        }
        if tg_update_startup != self.settings.tgproxy_update_on_startup {
            self.settings.tgproxy_update_on_startup = tg_update_startup;
            if self.settings.tgproxy_update_mode != "off" {
                let secs = self.settings.tgproxy_update_hours.max(1) as u64 * 3600;
                let delay = if tg_update_startup { 25 } else { secs };
                *self.shared.next_tgproxy_check.lock().unwrap() =
                    Instant::now() + Duration::from_secs(delay);
            }
            self.save_settings();
        }
        if tg_keep_backups != self.settings.tgproxy_keep_backups {
            self.settings.tgproxy_keep_backups = tg_keep_backups.clamp(1, 10);
            self.save_settings();
            tgproxy::enforce_backup_limit();
            self.tg_backups = tgproxy::list_backups();
        }

        if engine != self.settings.tgproxy_engine {
            self.tgproxy_apply_engine(engine);
        }

        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }
        if let Some(a) = action {
            self.apply_action(a);
        }
    }

    pub(super) fn tgproxy_module_launch_blocked_reason(&self) -> Option<String> {
        if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
            return Some(self.lv(
                "Дождитесь завершения операции с tg-ws-proxy.",
                "Wait for the current tg-ws-proxy operation to finish.",
            ));
        }
        if self.tgproxy_native_is_running() {
            return Some(self.lv(
                "Нативный движок сейчас запущен и использует порт. Остановите прокси перед запуском официального клиента.",
                "The native engine is running and using the port. Stop the proxy before launching the official client.",
            ));
        }
        match tgproxy::status() {
            tgproxy::ProcessStatus::Running { pid } => Some(self.lv(
                &format!("Официальный клиент уже запущен (PID {pid})."),
                &format!("The official client is already running (PID {pid})."),
            )),
            tgproxy::ProcessStatus::ExternalRunning { pid, .. } => Some(self.lv(
                &format!(
                    "Запущен другой экземпляр TgWsProxy (PID {pid}). Остановите его перед запуском официального клиента."
                ),
                &format!(
                    "Another TgWsProxy instance is running (PID {pid}). Stop it before launching the official client."
                ),
            )),
            tgproxy::ProcessStatus::Stopped => None,
        }
    }

    pub(super) fn open_tgproxy_module_modal(&mut self) {
        if !tgproxy::is_installed() {
            self.notify(
                NoticeKind::Info,
                self.lv(
                    "Официальный клиент tg-ws-proxy не установлен.",
                    "The official tg-ws-proxy client is not installed.",
                ),
            );
            return;
        }
        let ru = self.settings.lang == "ru";
        let exe = tgproxy::exe_path();
        let version = tgproxy::installed_info()
            .map(|i| format!("v{}", i.version))
            .unwrap_or_else(|| if ru { "неизвестна".to_string() } else { "unknown".to_string() });
        let blocked = self.tgproxy_module_launch_blocked_reason();
        let mut body = if ru {
            format!(
                "Официальный клиент tg-ws-proxy\nВерсия: {version}\nПуть: {}\n\n«Запустить» откроет официальный клиент в отдельном окне консоли из его папки %APPDATA%\\ZapretDeck\\tgws. «Показать файл» откроет папку клиента в проводнике и выделит exe.",
                exe.display()
            )
        } else {
            format!(
                "Official tg-ws-proxy client\nVersion: {version}\nPath: {}\n\n“Launch” opens the official client in a separate console window from its folder %APPDATA%\\ZapretDeck\\tgws. “Show file” opens the client folder in Explorer and selects the exe.",
                exe.display()
            )
        };
        if let Some(reason) = &blocked {
            body.push_str("\n\n");
            body.push_str(if ru {
                "Запуск сейчас недоступен: "
            } else {
                "Launch is currently unavailable: "
            });
            body.push_str(reason);
        }
        let mut cmds: Vec<(String, ModalCmd)> = Vec::new();
        if blocked.is_none() {
            cmds.push((
                self.lv("Запустить", "Launch").to_string(),
                ModalCmd::TgProxyLaunchModule,
            ));
        }
        cmds.push((
            self.lv("Показать файл", "Show file").to_string(),
            ModalCmd::TgProxyShowModuleFile,
        ));
        cmds.push((
            self.lv("Отмена", "Cancel").to_string(),
            ModalCmd::Close,
        ));
        self.modal = Some(Modal {
            title: self
                .lv("Официальный клиент tg-ws-proxy", "Official tg-ws-proxy client")
                .to_string(),
            body,
            cmds,
        });
    }

    pub(super) fn launch_tgproxy_official_module(&mut self) {
        if let Some(reason) = self.tgproxy_module_launch_blocked_reason() {
            self.notify(NoticeKind::Warning, reason);
            return;
        }
        let exe = tgproxy::exe_path();
        if !exe.is_file() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Официальный клиент tg-ws-proxy не установлен.",
                    "The official tg-ws-proxy client is not installed.",
                ),
            );
            return;
        }
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        match std::process::Command::new(&exe)
            .current_dir(tgproxy::component_dir())
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
        {
            Ok(_) => {
                self.push_tg_log("[TG] Official tg-ws-proxy client opened in a separate window.");
                self.notify(
                    NoticeKind::Success,
                    self.lv(
                        "Официальный клиент tg-ws-proxy открыт в отдельном окне.",
                        "The official tg-ws-proxy client has been opened in a separate window.",
                    ),
                );
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Error,
                    self.lv(
                        &format!("Не удалось открыть официальный клиент: {e}"),
                        &format!("Could not open the official client: {e}"),
                    ),
                );
            }
        }
    }

}
