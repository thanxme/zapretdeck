use super::*;

impl App {
    pub(in crate::app) fn tg_handshake_warning_text(&self) -> String {
        self.lv(
            "Telegram подключается к нативному прокси с другим секретом или портом. Заново откройте ссылку кнопкой «Открыть в Telegram» в разделе «Подключение» и подтвердите настройки в Telegram.",
            "Telegram is connecting to the native proxy with a different secret or port. Reopen the link with the “Open in Telegram” button in “Connection” and confirm the settings in Telegram.",
        )
    }

    /// Reacts once to `bad client handshake` lines from the native engine:
    /// records a journal line, shows a warning notification and keeps a banner
    /// in the Connection card until the link is reopened/copied or the proxy
    /// restarts. Repeated handshake failures in the same episode stay quiet.
    pub(in crate::app) fn note_tg_bad_handshake(&mut self) {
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

    pub(in crate::app) fn tgproxy_reload_all(&mut self) {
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

    pub(in crate::app) fn tgproxy_load_config_form(&mut self) {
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
    pub(in crate::app) fn tgproxy_validate_basic(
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
    pub(in crate::app) fn tgproxy_validate_advanced(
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

    pub(in crate::app) fn tgproxy_collect_form(&self) -> Result<tgproxy::ConfigValues, String> {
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

    pub(in crate::app) fn tgproxy_save_form(&mut self, notify: bool) -> bool {
        self.tgproxy_save_form_ex(notify).is_some()
    }

    /// Saves the settings form and returns whether the saved values actually
    /// changed (None means validation or write error).
    pub(in crate::app) fn tgproxy_save_form_ex(&mut self, notify: bool) -> Option<bool> {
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
    pub(in crate::app) fn tgproxy_save_values(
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

    pub(in crate::app) fn tgproxy_apply_basic_form(&mut self) -> bool {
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

    pub(in crate::app) fn tgproxy_apply_advanced_form(&mut self) -> bool {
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
    pub(in crate::app) fn tgproxy_after_config_saved(&mut self, changed: bool) -> bool {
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

    pub(in crate::app) fn tgproxy_begin_busy(&mut self, label: &str) -> bool {
        if self.shared.tgproxy_busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.tg_busy_label = Some(label.to_string());
        true
    }

    /// Shows a warning and returns true when another tg-ws-proxy operation is
    /// already running (used by modal confirmations that may be confirmed
    /// after a background operation has started).
    pub(in crate::app) fn tgproxy_wait_if_busy(&mut self) -> bool {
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

    pub(in crate::app) fn tgproxy_begin_module_op(&mut self, label: &str, stage: ProgressStage) -> bool {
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

    pub(in crate::app) fn tgproxy_finish_busy(&mut self) {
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

    pub(in crate::app) fn tgproxy_refresh_state(&mut self) {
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

    pub(in crate::app) fn tgproxy_native_is_running(&self) -> bool {
        self.native_proxy
            .as_ref()
            .map_or(false, |p| p.is_running())
    }

    pub(in crate::app) fn tgproxy_stop_native(&mut self) -> bool {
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

    pub(in crate::app) fn tgproxy_wait_port_free(&self, timeout_ms: u64) {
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
    pub(in crate::app) fn tgproxy_native_start(&mut self) -> Result<(), String> {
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
    pub(in crate::app) fn tgproxy_apply_engine(&mut self, target: String) {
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

    pub(in crate::app) fn tgproxy_spawn_action(&mut self, action: TgProxyAction) {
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

    pub(in crate::app) fn tgproxy_spawn_install_latest(&mut self, auto: bool, reinstall: bool) {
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

    pub(in crate::app) fn tgproxy_spawn_install_release(&mut self, release: tgproxy::ReleaseInfo, auto: bool) {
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

    pub(in crate::app) fn tgproxy_current_link(&self) -> String {
        // Must match the "Link" row: use saved settings, not unsaved form edits.
        let values = tgproxy::load_config_values(&self.settings.lang).0;
        tgproxy::proxy_link(&values)
    }

    pub(in crate::app) fn tgproxy_integrity_issue_text(&self, r: &tgproxy::IntegrityReport) -> String {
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

    pub(in crate::app) fn tgproxy_native_error_text(&self, e: &str) -> String {
        if e == "port_busy" {
            self.tgproxy_port_busy_text()
        } else {
            self.tgproxy_error_text(e)
        }
    }

    pub(in crate::app) fn tgproxy_port_busy_text(&self) -> String {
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

    pub(in crate::app) fn tgproxy_error_text(&self, err: &str) -> String {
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

}
