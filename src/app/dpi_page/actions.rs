use super::*;

impl App {
    pub(in crate::app) fn dpi_native_config(&self) -> dpi_native::NativeConfig {
        let tests: Vec<u8> = self
            .settings
            .dpi_tests
            .chars()
            .filter_map(|c| c.to_digit(10).map(|d| d as u8))
            .filter(|d| *d <= 5)
            .collect();
        let proxy = self.settings.dpi_proxy.trim();
        dpi_native::NativeConfig {
            tests,
            domains: dpi_native::parse_domain_list(&self.settings.dpi_domains),
            concurrency: self.settings.dpi_concurrency.clamp(1, 100) as usize,
            connect_timeout: Duration::from_secs_f32(
                self.settings.dpi_connect_timeout.clamp(1.0, 60.0),
            ),
            read_timeout: Duration::from_secs_f32(
                self.settings.dpi_read_timeout.clamp(1.0, 60.0),
            ),
            ipv6: self.settings.dpi_ipv6,
            proxy: if proxy.is_empty() {
                None
            } else {
                Some(proxy.to_string())
            },
            verbose: self.settings.dpi_verbose,
        }
    }

    pub(in crate::app) fn dpi_apply_settings_form(&mut self, notify_success: bool) -> bool {
        let ct = self
            .dpi_connect_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let rt = self
            .dpi_read_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let mut errors: Vec<String> = Vec::new();
        let native_engine = self.settings.dpi_engine == "native";
        let mut new_ct = self.settings.dpi_connect_timeout;
        let mut new_rt = self.settings.dpi_read_timeout;
        if native_engine {
            match ct {
                Ok(v) if (1.0..=60.0).contains(&v) => new_ct = v,
                _ => errors.push(
                    self.lv(
                        "Таймаут подключения должен быть числом от 1 до 60 секунд.",
                        "Connect timeout must be a number from 1 to 60 seconds.",
                    )
                    .to_string(),
                ),
            }
            match rt {
                Ok(v) if (1.0..=60.0).contains(&v) => new_rt = v,
                _ => errors.push(
                    self.lv(
                        "Таймаут чтения должен быть числом от 1 до 60 секунд.",
                        "Read timeout must be a number from 1 to 60 seconds.",
                    )
                    .to_string(),
                ),
            }
        }
        let proxy_s = self.dpi_proxy_edit.trim().to_string();
        if !proxy_s.is_empty()
            && !["http://", "https://", "socks5://", "socks5h://"]
                .iter()
                .any(|p| proxy_s.to_ascii_lowercase().starts_with(p))
        {
            errors.push(
                self.lv(
                    "Прокси должен начинаться с http://, https:// или socks5://.",
                    "Proxy must start with http://, https:// or socks5://.",
                )
                .to_string(),
            );
        }
        if !errors.is_empty() {
            self.dpi_settings_error = Some(errors.join("\n"));
            return false;
        }
        self.dpi_settings_error = None;
        if native_engine {
            self.settings.dpi_connect_timeout = new_ct;
            self.settings.dpi_read_timeout = new_rt;
            let ru = self.settings.lang == "ru";
            self.dpi_connect_timeout_edit = if ru {
                format!("{:.1}", new_ct).replace('.', ",")
            } else {
                format!("{:.1}", new_ct)
            };
            self.dpi_read_timeout_edit = if ru {
                format!("{:.1}", new_rt).replace('.', ",")
            } else {
                format!("{:.1}", new_rt)
            };
        }
        self.settings.dpi_proxy = proxy_s;
        self.settings.dpi_concurrency = self.dpi_concurrency_edit.clamp(1, 100);
        self.dpi_concurrency_edit = self.settings.dpi_concurrency;
        self.dpi_proxy_edit = self.settings.dpi_proxy.clone();
        self.save_settings();
        if notify_success {
            self.notify_quiet(
                NoticeKind::Success,
                self.lv("Настройки DPI-детектора сохранены.", "DPI detector settings saved."),
            );
        }
        true
    }

    pub(in crate::app) fn dpi_start_run(&mut self) {
        if self.dpi_running
            || self.dpi_busy
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let tests: String = self
            .settings
            .dpi_tests
            .chars()
            .filter(|c| ('0'..='5').contains(c))
            .collect();
        if tests.is_empty() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Выберите хотя бы одну проверку.",
                    "Select at least one check.",
                ),
            );
            return;
        }
        let engine = self.settings.dpi_engine.clone();
        if engine == "official" && !self.dpi_present {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Официальный модуль DPI Detector не установлен. Скачайте его в разделе «Официальный модуль» или выберите нативный движок.",
                    "The official DPI Detector module is not installed. Download it in “Official module” or choose the native engine.",
                ),
            );
            return;
        }
        if !self.dpi_apply_settings_form(false) {
            self.request_nav_scroll("dpi_settings");
            return;
        }
        self.save_settings();
        let selected: Vec<u8> = tests
            .chars()
            .filter_map(|c| c.to_digit(10).map(|d| d as u8))
            .collect();
        let engine_label = if engine == "native" {
            self.lv("нативный движок", "native engine")
        } else {
            self.lv("официальный модуль", "official module")
        };
        if engine == "official" {
            self.dpi_official_log.clear();
            self.dpi_official_log_gen = self.dpi_official_log_gen.wrapping_add(1);
        }
        let start_line = format!(
            "── {} · {} · {} · {} ──",
            core::now_string(),
            self.lv("запуск проверки", "check started"),
            engine_label,
            tests
        );
        self.dpi_log_push(start_line.clone());
        if engine == "official" {
            self.dpi_official_log_push(start_line);
        }
        self.dpi_report = None;
        self.dpi_official_code = None;
        self.dpi_official_report = None;
        self.dpi_report_header = None;
        self.dpi_selected_history = None;
        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
        self.dpi_results_expanded = false;
        self.dpi_run_started_text = core::now_string();
        self.dpi_run_tests_text = tests.clone();
        self.dpi_run_report_path = None;
        self.dpi_progress = None;
        self.dpi_cancel.store(false, Ordering::SeqCst);
        self.dpi_running = true;
        self.shared.dpi_op_busy.store(true, Ordering::SeqCst);
        self.dpi_started_at = Some(Instant::now());
        self.dpi_stage = self.lv("Подготовка проверки…", "Preparing check…");
        self.dpi_run_tests = selected.clone();
        self.dpi_total_weight = selected
            .iter()
            .map(|t| Self::dpi_weight(*t))
            .sum::<f32>()
            .max(0.001);
        self.dpi_completed_weight = 0.0;
        self.dpi_current_test = None;
        self.dpi_local_frac = 0.0;
        self.dpi_tg_dl_frac = 0.0;
        self.dpi_tg_ul_frac = 0.0;
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self.dpi_stage.clone();
        if engine == "native" {
            self.progress = Some(0.0);
            self.progress_view = 0.0;
            self.progress_stage = Some(ProgressStage::Dpi);
        } else {
            self.progress = None;
            self.progress_view = 0.0;
            self.progress_stage = None;
        }
        let tx = self.tx.clone();
        if engine == "native" {
            let cfg = self.dpi_native_config();
            let cancel = self.dpi_cancel.clone();
            self.push_dpi_log("[DPI] Native DPI check started.");
            std::thread::spawn(move || {
                let tx_line = tx.clone();
                let upd = move |u: dpi_native::NativeUpdate| {
                    let msg = match u {
                        dpi_native::NativeUpdate::Stage(s) => Msg::DpiStage(s),
                        dpi_native::NativeUpdate::Progress {
                            test,
                            done,
                            total,
                            label,
                        } => Msg::DpiProgress {
                            test,
                            done,
                            total,
                            label,
                        },
                        dpi_native::NativeUpdate::Line(event) => Msg::DpiNativeLine(event),
                    };
                    let _ = tx_line.send(msg);
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    dpi_native::run_native(&cfg, &cancel, &upd)
                }))
                .map_err(|_| "native_panic".to_string());
                let _ = tx.send(Msg::DpiDone(result));
            });
        } else {
            let cfg = dpi::OfficialRunConfig {
                tests: tests.clone(),
                domains: dpi_native::parse_domain_list(&self.settings.dpi_domains),
                concurrency: self.settings.dpi_concurrency.clamp(1, 100),
                proxy: {
                    let p = self.settings.dpi_proxy.trim();
                    if p.is_empty() {
                        None
                    } else {
                        Some(p.to_string())
                    }
                },
                verbose: self.settings.dpi_verbose,
            };
            let stamp = core::now_string()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>();
            let report_path = dpi::reports_dir().join(format!("report-{stamp}.txt"));
            self.dpi_run_report_path = Some(report_path.clone());
            let cancel = self.dpi_cancel.clone();
            let pid = self.dpi_child_pid.clone();
            self.dpi_stage = self.lv(
                "Официальный модуль выполняет проверку…",
                "The official module is running checks…",
            );
            self.busy_label = format!("{} · {}", self.dpi_stage, tests);
            self.push_dpi_log("[DPI] Official DPI Detector module started.");
            std::thread::spawn(move || {
                let tx_line = tx.clone();
                let on_line = move |line: String| {
                    let _ = tx_line.send(Msg::DpiLine {
                        line,
                        official: true,
                    });
                };
                match dpi::run_official_streaming(&cfg, &report_path, &on_line, cancel, pid) {
                    Ok(code) => {
                        let _ = tx.send(Msg::DpiOfficialDone { code, error: None });
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::DpiOfficialDone {
                            code: -1,
                            error: Some(e),
                        });
                    }
                }
            });
        }
    }

    pub(in crate::app) fn dpi_stop_run(&mut self) {
        if !self.dpi_running {
            return;
        }
        self.dpi_cancel.store(true, Ordering::SeqCst);
        self.dpi_stage = self.lv("Останавливается…", "Stopping…");
        self.push_dpi_log("[DPI] Stop requested.");
    }

    pub(in crate::app) fn dpi_begin_module_op(&mut self, label: String, stage: ProgressStage) {
        self.dpi_busy = true;
        self.dpi_busy_label = Some(label.clone());
        self.shared.dpi_op_busy.store(true, Ordering::SeqCst);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label;
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(stage);
        self.progress_indeterminate = true;
        self.busy_started = Some(Instant::now());
        self.progress_cancel = None;
    }

    pub(in crate::app) fn dpi_spawn_check_update(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Проверка обновлений DPI-детектора…",
            "Checking DPI detector updates…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::CheckUpdate),
        );
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = dpi::fetch_latest();
            let _ = tx.send(Msg::DpiCheckDone {
                result,
                manual: true,
            });
        });
    }

    pub(in crate::app) fn dpi_spawn_install(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Загрузка и установка официального модуля DPI-детектора…",
            "Downloading and installing the official DPI detector module…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::CheckUpdate),
        );
        let keep = self.settings.dpi_keep_backups;
        let tx = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress_cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::install_latest_with_progress(keep, &mut progress, &cancel)
                .map(|(info, backup)| (info.version, backup));
            let _ = tx.send(Msg::DpiInstallDone {
                result,
                auto: false,
            });
        });
    }

    pub(in crate::app) fn dpi_spawn_rollback(&mut self, path: PathBuf) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Откат версии официального модуля…",
            "Rolling back the official module…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::Rollback),
        );
        let keep = self.settings.dpi_keep_backups;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::rollback_to_backup_with_progress(&path, keep, &mut progress)
                .map(|i| i.version);
            let _ = tx.send(Msg::DpiRollbackDone(result));
        });
    }

    pub(in crate::app) fn dpi_spawn_remove(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Удаление официального модуля…",
            "Removing the official module…",
        );
        self.dpi_begin_module_op(label, ProgressStage::DpiModule(ModulePhase::Remove));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::remove_module_with_progress(&mut progress);
            let _ = tx.send(Msg::DpiRemoveDone(result));
        });
    }

    pub(in crate::app) fn dpi_spawn_integrity(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Проверка целостности официального модуля…",
            "Checking official module integrity…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::Integrity),
        );
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::check_integrity_with_progress(&mut progress);
            let _ = tx.send(Msg::DpiIntegrityDone(result));
        });
    }

    pub(in crate::app) fn dpi_tg_status_text(&self, status: &str) -> String {
        match status {
            "ok" => self.lv("ОК", "OK"),
            "stalled" => self.lv("ЗАМЕДЛЕНИЕ + ОБРЫВ", "SLOW + DROP"),
            "slow" => self.lv("ЗАМЕДЛЕНИЕ", "SLOW"),
            "blocked" => self.lv("НЕДОСТУПНО", "BLOCKED"),
            _ => self.lv("ОШИБКА", "ERROR"),
        }
    }
}
