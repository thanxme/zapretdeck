use super::*;

impl App {
    pub(super) fn handle_dpi_msg(&mut self, msg: Msg) {
        match msg {
            Msg::DpiStage(code) => {
                let stage = native_stage_text(&code, self.settings.lang == "ru");
                self.dpi_stage = stage;
                if self.dpi_running {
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
                }
            }
            Msg::DpiProgress {
                test,
                done,
                total,
                label,
            } => {
                self.dpi_progress = Some((done, total, label.clone()));
                if self.dpi_running {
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
                            id: Self::dpi_new_history_id(),
                            started: started.clone(),
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests: tests.clone(),
                            verdict: verdict.clone(),
                            report_path: report_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string()),
                            exit_code: None,
                            native: Some(report.clone()),
                        };
                        self.dpi_report_header = Some(DpiReportHeader {
                            started,
                            duration_s: elapsed,
                            tests,
                            report_path: report_path.clone(),
                        });
                        self.dpi_report = Some(report);
                        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                        self.dpi_store_history(entry);
                        if !cancelled {
                            self.dpi_fix_on_new_report(&verdict);
                        }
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
            Msg::DpiInstallDone { result } => {
                self.dpi_finish_busy();
                match result {
                    Ok((version, backup)) => {
                        self.dpi_present = true;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector official module installed: version={version}, backup={}",
                            backup
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into())
                        ));
                        let text = self.lv(
                            &format!("Официальный модуль DPI Detector установлен: {version}."),
                            &format!("Official DPI Detector module installed: {version}."),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_dpi_log(&format!(
                            "[{}] DPI Detector install {}: {e}",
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
            Msg::DpiRemoveDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(()) => {
                        self.dpi_present = false;
                        self.dpi_installed = None;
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
            }            Msg::DpiResolverProbed {
                id,
                probe,
                custom_sig,
            } => {
                if id == core::RESOLVER_CUSTOM {
                    if let Some(sig) = custom_sig {
                        self.dpi_fix.custom_probing = false;
                        self.dpi_fix.custom_probe_sig = Some(sig);
                        self.dpi_fix.probes.insert(id, probe);
                    }
                } else {
                    self.dpi_fix.probes.insert(id, probe);
                    if self.dpi_fix.presets_probes_done() {
                        self.dpi_fix.probing_presets = false;
                    }
                }
            }
            Msg::DpiDnsApplied { outcome } => {
                let line = self.dpi_fix.finish_dns_apply(&outcome);
                self.push_dpi_log(&line);
                match &outcome {
                    core::DnsApplyOutcome::Applied { record_id } => {
                        let rec = self
                            .dpi_fix
                            .record_by_id(record_id)
                            .cloned();
                        let detail = rec
                            .map(|r| {
                                format!(
                                    "{} → {} ({})",
                                    r.adapter_name,
                                    r.display_servers(),
                                    r.resolver_name
                                )
                            })
                            .unwrap_or_default();
                        let text = self.lv(
                            &format!(
                                "DNS изменён и проверен: {detail}. Если что-то пойдёт не так, верните DNS одной кнопкой в «Журнале действий»."
                            ),
                            &format!(
                                "DNS changed and verified: {detail}. If something goes wrong, restore DNS with one button in the Action log."
                            ),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    core::DnsApplyOutcome::AutoReverted { .. } => {
                        let text = self.lv(
                            "Новый DNS не прошёл проверку связи — прежние настройки возвращены автоматически.",
                            "The new DNS failed the connectivity check — previous settings were restored automatically.",
                        );
                        self.notify(NoticeKind::Warning, text);
                    }
                    core::DnsApplyOutcome::Failed { error } => {
                        let msg = self.dpi_fix_error_text(error);
                        let text = self.lv(
                            &format!("DNS не изменён: {msg}"),
                            &format!("DNS was not changed: {msg}"),
                        );
                        self.notify(NoticeKind::Error, text);
                    }
                }
            }
            Msg::DpiDnsReverted { record_id, result } => {
                self.dpi_fix.reload_records();
                self.dpi_fix.busy = None;
                self.dpi_fix.ctx_dirty = true;
                match result {
                    Ok(()) => {
                        self.push_dpi_log(&format!("[FIX] DNS restored: {record_id}"));
                        let text = self.lv(
                            "Прежние настройки DNS восстановлены.",
                            "Previous DNS settings restored.",
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[FIX] DNS restore failed ({record_id}): {e}"
                        ));
                        let msg = self.dpi_fix_error_text(&e);
                        let text = self.lv(
                            &format!("Не удалось восстановить DNS: {msg}"),
                            &format!("Could not restore DNS: {msg}"),
                        );
                        self.notify(NoticeKind::Error, text);
                    }
                }
            }
            Msg::DpiDnsReset { result } => {
                self.dpi_fix.reload_records();
                self.dpi_fix.busy = None;
                self.dpi_fix.log_reset_confirm = false;
                self.dpi_fix.ctx_dirty = true;
                match result {
                    Ok(adapter) => {
                        self.push_dpi_log(&format!("[FIX] DNS reset to DHCP: {adapter}"));
                        let text = self.lv(
                            &format!(
                                "DNS адаптера «{adapter}» сброшен к автоматическим (DHCP)."
                            ),
                            &format!(
                                "DNS for adapter “{adapter}” was reset to automatic (DHCP)."
                            ),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!("[FIX] DNS reset to DHCP failed: {e}"));
                        let msg = self.dpi_fix_error_text(&e);
                        let text = self.lv(
                            &format!("Не удалось сбросить DNS: {msg}"),
                            &format!("Could not reset DNS: {msg}"),
                        );
                        self.notify(NoticeKind::Error, text);
                    }
                }
            }
            _ => {}
        }
    }
}
