use super::*;

impl App {
    pub(super) fn handle_dpi_msg(&mut self, msg: Msg) {
        match msg {
            Msg::DpiStage(code) => {
                let stage = native_stage_text(&code, self.settings.lang == "ru");
                self.dpi_stage = stage.clone();
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    let t = code.test_id();
                    if self.dpi_run_tests.contains(&t) && self.dpi_current_test != Some(t) {
                        if let Some(prev) = self.dpi_current_test {
                            if prev != t {
                                self.dpi_completed_weight += Self::dpi_weight(prev);
                            }
                        }
                        self.dpi_current_test = Some(t);
                        self.dpi_local_frac = 0.0;
                    }
                    self.dpi_refresh_progress();
                } else if self.dpi_running {
                    self.busy_label = stage;
                }
            }
            Msg::DpiProgress {
                test,
                done,
                total,
                label,
            } => {
                self.dpi_progress = Some((done, total, label.clone()));
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    if self.dpi_run_tests.contains(&test) {
                        if self.dpi_current_test != Some(test) {
                            if let Some(prev) = self.dpi_current_test {
                                if prev != test {
                                    self.dpi_completed_weight += Self::dpi_weight(prev);
                                }
                            }
                            self.dpi_current_test = Some(test);
                            self.dpi_local_frac = 0.0;
                        }
                        if test == 5 {
                            let frac = if total > 0 {
                                (done as f32 / total as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let lower = label.to_lowercase();
                            if lower.contains("upload") || lower.contains("загруз") {
                                if frac > self.dpi_tg_ul_frac {
                                    self.dpi_tg_ul_frac = frac;
                                }
                            } else if frac > self.dpi_tg_dl_frac {
                                self.dpi_tg_dl_frac = frac;
                            }
                            self.dpi_local_frac =
                                ((self.dpi_tg_dl_frac + self.dpi_tg_ul_frac) * 0.5)
                                    .clamp(0.0, 1.0);
                        } else {
                            let frac = Self::dpi_phase_frac(test, &label, done, total);
                            if frac > self.dpi_local_frac {
                                self.dpi_local_frac = frac;
                            }
                        }
                        self.dpi_refresh_progress();
                    }
                }
            }
            Msg::DpiLine { line, official } => {
                if official {
                    self.dpi_official_log_push(line);
                } else {
                    self.dpi_log_push(line);
                }
            }
            Msg::DpiNativeLine(event) => {
                let line = native_event_text(&event, self.settings.lang == "ru");
                self.dpi_log_push(line);
            }
            Msg::DpiDone(result) => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                match result {
                    Ok(report) => {
                        let cancelled = report.cancelled;
                        let report_path = self.dpi_save_native_report(&report, elapsed);
                        let started = self.dpi_run_started_text.clone();
                        let tests = self.dpi_run_tests_text.clone();
                        let verdict = dpi_report::native_verdict(&report);
                        let entry = dpi_report::HistoryEntry {
                            id: Self::dpi_new_history_id("native"),
                            started: started.clone(),
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests: tests.clone(),
                            verdict,
                            report_path: report_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string()),
                            exit_code: None,
                            native: Some(report.clone()),
                            official: None,
                        };
                        self.dpi_report_header = Some(DpiReportHeader {
                            started,
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests,
                            report_path: report_path.clone(),
                        });
                        self.dpi_report = Some(report);
                        self.dpi_official_report = None;
                        self.dpi_official_code = None;
                        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                        self.dpi_store_history(entry);
                        if cancelled {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка остановлена", "check stopped"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check cancelled.");
                            self.notify(
                                NoticeKind::Info,
                                self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                            );
                        } else {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка завершена", "check finished"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check finished.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка DPI завершена.",
                                    "DPI check finished.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.dpi_log_push(format!(
                            "── {} · {} ──",
                            core::now_string(),
                            self.lv("ошибка проверки", "check error")
                        ));
                        self.push_dpi_log(&format!("[ERROR] DPI native check failed: {e}"));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiOfficialDone { code, error } => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_child_pid.store(0, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                self.dpi_official_code = Some(code);
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                let had_error = error.is_some();
                if let Some(e) = error {
                    self.dpi_log_push(format!(
                        "── {} · {} ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!("[ERROR] DPI official module failed: {e}"));
                    let msg = self.dpi_error_text(&e);
                    self.notify(NoticeKind::Error, msg);
                } else if code == -1 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка остановлена", "check stopped"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module run cancelled.");
                    self.notify(
                        NoticeKind::Info,
                        self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                    );
                } else if code == 0 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка завершена", "check finished"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module finished (exit 0).");
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Проверка DPI официальным модулем завершена.",
                            "DPI check by the official module finished.",
                        ),
                    );
                    if self.tab == Tab::Dpi {
                        self.dpi_log_expanded = true;
                        self.request_nav_scroll("dpi_log");
                    }
                } else {
                    self.dpi_log_push(format!(
                        "── {} · {} (код {code}) ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!(
                        "[WARN] Official DPI module exited with code {code}."
                    ));
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            &format!("Официальный модуль DPI завершился с кодом {code}."),
                            &format!("The official DPI module exited with code {code}."),
                        ),
                    );
                }
                let footer_state = if had_error {
                    self.lv("ошибка официального модуля", "official module error")
                } else if code == -1 {
                    self.lv("проверка остановлена", "check stopped")
                } else if code == 0 {
                    self.lv("проверка завершена", "check finished")
                } else {
                    self.lv(
                        &format!("ошибка официального модуля (код {code})"),
                        &format!("official module error (code {code})"),
                    )
                };
                self.dpi_official_log_push(format!(
                    "── {} · {} ({:.1} {}) ──",
                    core::now_string(),
                    footer_state,
                    elapsed,
                    unit
                ));
                let report_file_text = self
                    .dpi_run_report_path
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok());
                let report_exists = self
                    .dpi_run_report_path
                    .as_ref()
                    .map(|p| p.is_file())
                    .unwrap_or(false);
                let source_text = match &report_file_text {
                    Some(text) => text.clone(),
                    None => self.dpi_official_log.join("\n"),
                };
                let parsed = dpi_report::parse_official_report(&source_text);
                let mut parsed_ui = parsed.clone();
                if code == -1 {
                    parsed_ui.verdict = "cancelled".into();
                }
                self.dpi_official_report = if parsed_ui.sections.is_empty() {
                    None
                } else {
                    Some(parsed_ui)
                };
                self.dpi_report = None;
                self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                self.dpi_report_header = Some(DpiReportHeader {
                    started: self.dpi_run_started_text.clone(),
                    duration_s: elapsed,
                    engine: "official".into(),
                    tests: self.dpi_run_tests_text.clone(),
                    report_path: self.dpi_run_report_path.clone(),
                });
                if !had_error && (code == 0 || code == -1 || report_exists || !parsed.sections.is_empty())
                {
                    let verdict = if code == -1 {
                        "cancelled".to_string()
                    } else if parsed.verdict.is_empty() {
                        if code == 0 {
                            "unknown".to_string()
                        } else {
                            "error".to_string()
                        }
                    } else {
                        parsed.verdict.clone()
                    };
                    let entry = dpi_report::HistoryEntry {
                        id: Self::dpi_new_history_id("official"),
                        started: self.dpi_run_started_text.clone(),
                        duration_s: elapsed,
                        engine: "official".into(),
                        tests: self.dpi_run_tests_text.clone(),
                        verdict,
                        report_path: self
                            .dpi_run_report_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().to_string()),
                        exit_code: Some(code),
                        native: None,
                        official: Some(parsed),
                    };
                    self.dpi_store_history(entry);
                } else {
                    self.dpi_autoclean_storage();
                }
            }
            Msg::DpiAutoUpdate(active) => {
                if active {
                    if !self.busy && !self.dpi_running && !self.dpi_busy {
                        self.busy = true;
                        self.busy_kind = BusyKind::Op;
                        self.busy_label = self.lv(
                            "Автообновление официального модуля DPI-детектора…",
                            "Auto-updating the official DPI detector module…",
                        );
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                        self.dpi_auto_ui_busy = true;
                    }
                } else if self.dpi_auto_ui_busy {
                    self.dpi_auto_ui_busy = false;
                    if !self.dpi_running
                        && !self.dpi_busy
                        && self.busy_kind == BusyKind::Op
                        && self.progress_stage.is_none()
                    {
                        self.busy = false;
                        self.busy_kind = BusyKind::Idle;
                        self.busy_label.clear();
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                    }
                }
            }
            Msg::DpiCheckDone { result, manual } => {
                if manual {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok(rel) => {
                        self.note_github_ok();
                        let has_update = self
                            .dpi_installed
                            .as_ref()
                            .map(|i| dpi::is_newer(&i.version, &rel.version))
                            .unwrap_or(false);
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector update check: latest={}, installed={}, update={}, manual={manual}",
                            rel.version,
                            self.dpi_installed
                                .as_ref()
                                .map(|i| i.version.as_str())
                                .unwrap_or("-"),
                            has_update
                        ));
                        self.dpi_remote = Some(rel.clone());
                        self.dpi_remote_error = None;
                        if manual {
                            let text = if has_update {
                                self.lv(
                                    &format!("Доступна новая версия DPI Detector: {}.", rel.version),
                                    &format!("New DPI Detector version available: {}.", rel.version),
                                )
                            } else {
                                self.lv(
                                    &format!("Установлена актуальная версия DPI Detector: {}.", rel.version),
                                    &format!("DPI Detector is up to date: {}.", rel.version),
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else if has_update
                            && self.settings.dpi_update_mode != "auto"
                            && self.dpi_notified_version.as_deref()
                                != Some(rel.version.as_str())
                        {
                            self.dpi_notified_version = Some(rel.version.clone());
                            let text = self.lv(
                                &format!("Доступно обновление DPI Detector: {}.", rel.version),
                                &format!("DPI Detector update available: {}.", rel.version),
                            );
                            self.notify(NoticeKind::Info, text);
                        }
                    }
                    Err(e) => {
                        if e == "github_unreachable" {
                            self.note_github_unavailable();
                        } else if manual {
                            self.note_github_ok();
                        }
                        self.dpi_remote_error = Some(e.clone());
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector update check failed: {e} (manual={manual})"
                        ));
                        if manual {
                            let msg = self.dpi_error_text(&e);
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                }
            }
            Msg::DpiInstallDone { result, auto } => {
                if !auto {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok((version, backup)) => {
                        self.dpi_present = true;
                        self.dpi_remote_error = None;
                        self.dpi_integrity = None;
                        self.dpi_notified_version = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector official module installed: version={version}, backup={}, auto={auto}",
                            backup
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into())
                        ));
                        let text = if auto {
                            self.lv(
                                &format!(
                                    "Официальный модуль DPI Detector обновлён автоматически: {version}."
                                ),
                                &format!(
                                    "Official DPI Detector module updated automatically: {version}."
                                ),
                            )
                        } else {
                            self.lv(
                                &format!("Официальный модуль DPI Detector установлен: {version}."),
                                &format!("Official DPI Detector module installed: {version}."),
                            )
                        };
                        if auto {
                            self.notify_background(NoticeKind::Success, text);
                        } else {
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_dpi_log(&format!(
                            "[{}] DPI Detector install {}: {e} (auto={auto})",
                            if cancelled { "INFO" } else { "ERROR" },
                            if cancelled { "cancelled" } else { "failed" }
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(
                            if cancelled {
                                NoticeKind::Info
                            } else {
                                NoticeKind::Error
                            },
                            msg,
                        );
                    }
                }
            }
            Msg::DpiRollbackDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(version) => {
                        self.dpi_integrity = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector module rolled back to {version}."
                        ));
                        let text = self.lv(
                            &format!("Версия официального модуля DPI Detector восстановлена: {version}."),
                            &format!("Official DPI Detector module restored: {version}."),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector rollback failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiRemoveDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(()) => {
                        self.dpi_present = false;
                        self.dpi_installed = None;
                        self.dpi_backups.clear();
                        self.dpi_integrity = None;
                        self.dpi_remote = None;
                        self.dpi_remote_error = None;
                        self.dpi_present = dpi::is_installed();
                        self.push_dpi_log("[INFO] Official DPI Detector module removed.");
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Официальный модуль DPI Detector удалён.",
                                "Official DPI Detector module removed.",
                            ),
                        );
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector removal failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiIntegrityDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok((ok, expected, actual)) => {
                        self.dpi_integrity = dpi::load_integrity().or(Some(
                            dpi::IntegrityInfo {
                                ok,
                                expected: expected.clone(),
                                actual: actual.clone(),
                                checked_at: core::now_string(),
                            },
                        ));
                        if ok {
                            self.push_dpi_log("[INFO] DPI Detector module integrity check: OK.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности официального модуля DPI Detector: без отличий.",
                                    "Official DPI Detector module integrity check: no differences.",
                                ),
                            );
                        } else {
                            self.push_dpi_log(&format!(
                                "[ERROR] DPI Detector module integrity mismatch: expected={expected}, actual={actual}"
                            ));
                            self.notify(
                                NoticeKind::Warning,
                                self.lv(
                                    "Целостность официального модуля DPI Detector нарушена. Установите его заново.",
                                    "Official DPI Detector module integrity mismatch. Reinstall it.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector integrity check failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            _ => {}
        }
    }
}
