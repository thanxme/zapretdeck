use super::*;

impl App {
    pub(super) fn dpi_tab_reports(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
        hint_popup: &mut Option<String>,
    ) {
        let p = Palette::for_theme(&self.settings.theme);
        let running = self.dpi_running;
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let present = self.dpi_present;
        let b_download = self.lv("Скачать и установить", "Download and install");
        let ru = self.settings.lang == "ru";
        let mut reports_autoclean = self.settings.dpi_reports_autoclean;
        let mut reports_keep_count = self.settings.dpi_reports_keep_count;
        let mut reports_keep_days = self.settings.dpi_reports_keep_days;
        let reports_count = self.dpi_reports_count;
        let reports_bytes = self.dpi_reports_bytes;
        let history_count = self.dpi_history.len();
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Отчёты DPI-детектора", "DPI detector reports"),
            );
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Текстовые отчёты сохраняются в reports, структурированная история проверок — в history. Автоочистка удаляет самые старые файлы сверх лимита и файлы старше выбранного срока. Ручная очистка удаляет отчёты и историю проверок; журнал DPI-детектора не затрагивается.",
                    "Text reports are saved in reports, structured check history in history. Auto-cleanup removes the oldest files beyond the limit and files older than the chosen age. Manual cleanup removes reports and check history; the DPI detector log is not affected.",
                ),
            );
            ui.add_space(6.0);
            let size_txt = dpi_native::format_size(reports_bytes);
            draw_muted(
                ui,
                &p,
                self.lv(
                    &format!(
                        "Папка: %APPDATA%\\ZapretDeck\\dpidetector\\reports · Файлов отчётов: {reports_count} · История проверок: {history_count} · Размер: {size_txt}"
                    ),
                    &format!(
                        "Folder: %APPDATA%\\ZapretDeck\\dpidetector\\reports · Report files: {reports_count} · Check history: {history_count} · Size: {size_txt}"
                    ),
                ),
            );
            ui.add_space(8.0);
            draw_separator(ui, &p, 0.0, 8.0);
            let t_auto = self.lv(
                "Автоматически очищать старые отчёты и историю",
                "Automatically clean up old reports and history",
            );
            ui.horizontal(|ui| {
                let _ = draw_toggle(ui, &p, &mut reports_autoclean, &t_auto);
            });
            ui.add_space(6.0);
            let keep_count_label = |v: u32| -> String {
                if v == 0 {
                    if ru {
                        "Не ограничивать".to_string()
                    } else {
                        "Unlimited".to_string()
                    }
                } else {
                    v.to_string()
                }
            };
            let keep_days_label = |v: u32| -> String {
                if v == 0 {
                    if ru {
                        "Никогда".to_string()
                    } else {
                        "Never".to_string()
                    }
                } else if ru {
                    format!("{v} дн.")
                } else {
                    format!("{v} days")
                }
            };
            ui.add_enabled_ui(reports_autoclean, |ui| {
                let keep_count_lbl = self.lv("Хранить отчётов", "Reports to keep");
                let keep_days_lbl = self.lv("Удалять старше", "Delete older than");
                // Two dropdowns in one row: each label+combo pair sits in its
                // own top-anchored cell so both boxes share the same baseline.
                let row = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 36.0),
                    egui::Sense::hover(),
                ).0;
                let count_resp = combo_row_at(
                    ui,
                    row.min,
                    &keep_count_lbl,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_reports_keep_count")
                            .app_style(&p)
                            .width(150.0)
                            .selected_text(keep_count_label(reports_keep_count))
                            .show_ui(ui, |ui| {
                                for preset in [5u32, 10, 20, 50, 0] {
                                    ui.selectable_value(
                                        &mut reports_keep_count,
                                        preset,
                                        keep_count_label(preset),
                                    );
                                }
                            })
                            .response
                    },
                );
                combo_row_at(
                    ui,
                    egui::pos2(count_resp.rect.right() + 16.0, row.top()),
                    &keep_days_lbl,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_reports_keep_days")
                            .app_style(&p)
                            .width(130.0)
                            .selected_text(keep_days_label(reports_keep_days))
                            .show_ui(ui, |ui| {
                                for preset in [7u32, 14, 30, 90, 0] {
                                    ui.selectable_value(
                                        &mut reports_keep_days,
                                        preset,
                                        keep_days_label(preset),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                if reports_autoclean {
                    self.lv(
                        "Автоочистка применяется при запуске, после каждой проверки и сразу при изменении лимитов.",
                        "Auto-cleanup runs at startup, after every check and immediately when limits change.",
                    )
                } else {
                    self.lv(
                        "Автоочистка выключена: сохранённые отчёты и история остаются до ручной очистки.",
                        "Auto-cleanup is off: saved reports and history remain until manual cleanup.",
                    )
                },
            );
            ui.add_space(10.0);
            let w = ((ui.available_width() - 8.0) / 2.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть папку отчётов", "Open reports folder"),
                    BtnKind::Normal,
                    w,
                    true,
                ) {
                    *action = Some(Action::DpiOpenFolder);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Очистить отчёты и историю", "Clear reports and history"),
                    BtnKind::Danger,
                    w,
                    !running && !busy,
                ) {
                    *action = Some(Action::DpiClearReports);
                }
            });
        });
        if reports_autoclean != self.settings.dpi_reports_autoclean
            || reports_keep_count != self.settings.dpi_reports_keep_count
            || reports_keep_days != self.settings.dpi_reports_keep_days
        {
            self.settings.dpi_reports_autoclean = reports_autoclean;
            self.settings.dpi_reports_keep_count = reports_keep_count;
            self.settings.dpi_reports_keep_days = reports_keep_days;
            self.save_settings();
            if self.settings.dpi_reports_autoclean {
                self.dpi_autoclean_storage();
            }
            self.notify_quiet(
                NoticeKind::Info,
                self.lv(
                    "Настройки очистки отчётов DPI-детектора сохранены.",
                    "DPI detector report cleanup settings saved.",
                ),
            );
        }

        if self.settings.dpi_engine != "native" || present {
            let mut dpi_update_mode = self.settings.dpi_update_mode.clone();
            let mut dpi_update_hours = self.settings.dpi_update_hours.max(1);
            let mut dpi_update_startup = self.settings.dpi_update_on_startup;
            let mut dpi_keep_backups = self.settings.dpi_keep_backups.clamp(1, 10);
            let dpi_next_preview = if dpi_update_mode != "off" {
                let t = *core::lock(&self.shared.next_dpi_check);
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
            let dpi_update_status_text = match dpi_update_mode.as_str() {
                "auto" => self.lv(
                    &format!(
                        "Автообновление официального модуля включено. Следующая проверка: {dpi_next_preview}"
                    ),
                    &format!(
                        "Official module auto-update is on. Next check: {dpi_next_preview}"
                    ),
                ),
                "notify" => self.lv(
                    &format!(
                        "Проверка обновлений официального модуля включена (только уведомления). Следующая проверка: {dpi_next_preview}"
                    ),
                    &format!(
                        "Official module update checks are on (notify only). Next check: {dpi_next_preview}"
                    ),
                ),
                _ => self.lv(
                    "Автообновление официального модуля выключено.",
                    "Official module auto-update is off.",
                ),
            };
            self.nav_anchor(ui, "dpi_module");
            ui.add_space(16.0);
            draw_category(ui, &p, &self.lv("Официальный модуль", "Official module"));
            if self.settings.dpi_engine == "native" && present {
                let mut official_open = self.dpi_official_open;
                draw_card(ui, &p, |ui| {
                    draw_card_title(
                        ui,
                        &p,
                        &self.lv(
                            "Официальный модуль DPI-детектор",
                            "Official DPI detector module",
                        ),
                    );
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Модуль установлен, но сейчас используется нативный движок. Управление модулем (обновления, целостность, откат, удаление) скрыто.",
                            "The module is installed, but the native engine is currently used. Module management (updates, integrity, rollback, removal) is hidden.",
                        ),
                    );
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &dpi_update_status_text);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut official_open,
                            &self.lv(
                                "Показать управление официальным модулем",
                                "Show official module management",
                            ),
                        );
                    });
                });
                if official_open != self.dpi_official_open {
                    self.dpi_official_open = official_open;
                }
            }
            let official_visible = self.settings.dpi_engine != "native" || self.dpi_official_open;
            if official_visible {
        let module_hint = self.lv(
            "Официальный консольный модуль Runnin4ik/dpi-detector распространяется по лицензии MIT. ZapretDeck скачивает его с GitHub, проверяет SHA-256 и хранит отдельно в %APPDATA%\\ZapretDeck\\dpidetector. Права администратора и установка драйверов не требуются. Для запуска нужна Windows 10 1809 или новее.",
            "The official Runnin4ik/dpi-detector console module is distributed under the MIT license. ZapretDeck downloads it from GitHub, verifies SHA-256 and stores it separately in %APPDATA%\\ZapretDeck\\dpidetector. No administrator rights or drivers are needed. Windows 10 1809 or newer is required to run it.",
        );
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv(
                        "Runnin4ik/dpi-detector (MIT)",
                        "Runnin4ik/dpi-detector (MIT)",
                    ))
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &module_hint) {
                    *hint_popup = Some(module_hint.clone());
                }
            });
            ui.add_space(8.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Официальный консольный модуль DPI Detector. ZapretDeck скачивает его с GitHub, проверяет SHA-256 и хранит отдельно от файлов zapret. Для запуска требуется Windows 10 1809 или новее; права администратора и драйверы не нужны.",
                    "The official DPI Detector console module. ZapretDeck downloads it from GitHub, verifies SHA-256 and stores it separately from zapret files. Windows 10 1809 or newer is required to run it; no administrator rights or drivers are needed.",
                ),
            );
            ui.add_space(10.0);
            if let Some(info) = &self.dpi_installed {
                ui.label(
                    RichText::new(format!(
                        "{}: v{} ({})",
                        self.lv("Установлена версия", "Installed version"),
                        info.version,
                        info.installed_at
                    ))
                    .size(TEXT_BODY)
                    .color(p.text),
                );
                if self.settings.dpi_engine == "native" {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(self.lv(
                            "Модуль установлен, но сейчас используется нативный движок.",
                            "The module is installed, but the native engine is currently used.",
                        ))
                        .size(TEXT_BODY)
                        .color(p.accent),
                    );
                }
                if !info.sha256.is_empty() {
                    let short: String = info.sha256.chars().take(16).collect();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("SHA-256: {short}…"))
                            .font(font_mono(TEXT_MONO_SMALL))
                            .color(p.text_secondary),
                    )
                    .on_hover_text(&info.sha256);
                }
                if let Some(integ) = &self.dpi_integrity {
                    ui.add_space(4.0);
                    if integ.ok {
                        ui.label(
                            RichText::new(self.lv(
                                "Целостность файла: OK.",
                                "File integrity: OK.",
                            ))
                            .size(TEXT_MUTED)
                            .color(p.success),
                        );
                    } else {
                        ui.label(
                            RichText::new(self.lv(
                                "Целостность файла нарушена — рекомендуется переустановка.",
                                "File integrity mismatch — reinstallation recommended.",
                            ))
                            .size(TEXT_MUTED)
                            .color(p.error),
                        );
                        draw_muted(
                            ui,
                            &p,
                            &format!("expected: {}\nactual: {}", integ.expected, integ.actual),
                        );
                    }
                    if !integ.checked_at.is_empty() {
                        draw_muted(
                            ui,
                            &p,
                            self.lv(
                                &format!("Проверено: {}", integ.checked_at),
                                &format!("Checked: {}", integ.checked_at),
                            ),
                        );
                    }
                }
            } else {
                ui.label(
                    RichText::new(self.lv(
                        "Официальный модуль не установлен.",
                        "The official module is not installed.",
                    ))
                    .size(TEXT_BODY)
                    .color(p.text_secondary),
                );
            }
            if let Some(rel) = &self.dpi_remote {
                ui.add_space(6.0);
                let has_update = self
                    .dpi_installed
                    .as_ref()
                    .map(|i| dpi::is_newer(&i.version, &rel.version))
                    .unwrap_or(true);
                let line = if has_update {
                    self.lv(
                        &format!("Доступна версия {} (Windows 10/11 x64).", rel.version),
                        &format!("Version {} is available (Windows 10/11 x64).", rel.version),
                    )
                } else {
                    self.lv(
                        &format!(
                            "Последняя версия: {} — обновление не требуется.",
                            rel.version
                        ),
                        &format!("Latest version: {} — no update needed.", rel.version),
                    )
                };
                ui.label(RichText::new(line).size(TEXT_MUTED).color(p.accent));
                if rel.size > 0 {
                    draw_muted(
                        ui,
                        &p,
                        &self.lv(
                            &format!(
                                "Размер загрузки: {:.1} MB.",
                                rel.size as f64 / 1048576.0
                            ),
                            &format!(
                                "Download size: {:.1} MB.",
                                rel.size as f64 / 1048576.0
                            ),
                        ),
                    );
                }
            }
            if let Some(err) = &self.dpi_remote_error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.dpi_error_text(err))
                        .size(TEXT_MUTED)
                        .color(p.warning),
                );
            }
            ui.add_space(10.0);
            let w = ((ui.available_width() - 8.0) / 2.0).max(110.0);
            let disabled = busy || running;
            if !present {
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if self.settings.dpi_engine == "native" {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_download,
                        BtnKind::Primary,
                        w_full,
                        !disabled,
                    ) {
                        *action = Some(Action::DpiInstallLatest);
                    }
                    ui.add_space(8.0);
                } else {
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Кнопка «Скачать и установить» находится в карточке «Движок» выше.",
                            "The “Download and install” button is in the “Engine” card above.",
                        ),
                    );
                    ui.add_space(8.0);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть GitHub", "Open GitHub"),
                    BtnKind::Normal,
                    w_full,
                    true,
                ) {
                    *action = Some(Action::DpiOpenRepo);
                }
            } else {
                let remote_newer = self
                    .dpi_remote
                    .as_ref()
                    .map(|rel| {
                        self.dpi_installed
                            .as_ref()
                            .map(|i| dpi::is_newer(&i.version, &rel.version))
                            .unwrap_or(true)
                    })
                    .unwrap_or(false);
                if remote_newer {
                    if let Some(rel) = &self.dpi_remote {
                        let label = self.lv(
                            &format!("Обновить до v{}", rel.version),
                            &format!("Update to v{}", rel.version),
                        );
                        let w_full = (ui.available_width() - 2.0).max(120.0);
                        if draw_btn_w(ui, &p, &label, BtnKind::Primary, w_full, !disabled) {
                            *action = Some(Action::DpiInstallLatest);
                        }
                        ui.add_space(8.0);
                    }
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Проверить обновления", "Check for updates"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        *action = Some(Action::DpiCheckUpdate);
                    }
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Проверить целостность", "Check integrity"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        *action = Some(Action::DpiCheckIntegrity);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Переустановить", "Reinstall"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        *action = Some(Action::DpiInstallLatest);
                    }
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Открыть GitHub", "Open GitHub"),
                        BtnKind::Normal,
                        w,
                        true,
                    ) {
                        *action = Some(Action::DpiOpenRepo);
                    }
                });
            }
            if present && !self.dpi_backups.is_empty() {
                ui.add_space(10.0);
                draw_separator(ui, &p, 0.0, 10.0);
                ui.label(
                    RichText::new(self.lv("Резервные копии", "Backup copies"))
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);
                let mut sel = self.dpi_restore_selected.clone();
                if !self
                    .dpi_backups
                    .iter()
                    .any(|b| sel.as_ref() == Some(&b.path))
                {
                    sel = self.dpi_backups.first().map(|b| b.path.clone());
                }
                for backup in self.dpi_backups.clone() {
                    ui.horizontal(|ui| {
                        let label = format!(
                            "v{} — {} · {}",
                            backup.version,
                            backup.saved_at,
                            dpi_native::format_size(backup.size)
                        );
                        if draw_radio(ui, &p, sel.as_ref() == Some(&backup.path), &label) {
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
                                    !disabled,
                                ) {
                                    *action = Some(Action::DpiDeleteBackup(
                                        backup.path.clone(),
                                    ));
                                }
                            },
                        );
                    });
                }
                self.dpi_restore_selected = sel.clone();
                ui.add_space(8.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Восстановить", "Restore"),
                    BtnKind::Primary,
                    w_full,
                    !disabled && sel.is_some(),
                ) {
                    if let Some(path) = sel {
                        *action = Some(Action::DpiRollback(path));
                    }
                }
            }
            if present {
                ui.add_space(12.0);
                draw_separator(ui, &p, 0.0, 10.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Удалить официальный модуль", "Remove official module"),
                    BtnKind::Danger,
                    (ui.available_width() - 2.0).max(120.0),
                    !disabled,
                ) {
                    *action = Some(Action::DpiRemove);
                }
                ui.add_space(6.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Удаляются только файлы модуля в %APPDATA%\\ZapretDeck\\dpidetector. Файлы zapret и настройки Telegram-прокси не затрагиваются.",
                        "Only module files in %APPDATA%\\ZapretDeck\\dpidetector are removed. zapret files and Telegram proxy settings are not touched.",
                    ),
                );
            }
            ui.add_space(8.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Сторонний компонент Runnin4ik/dpi-detector распространяется по лицензии MIT. Перед запуском проверки учитывайте, что запущенный обход DPI искажает результаты.",
                    "The third-party Runnin4ik/dpi-detector component is distributed under the MIT license. Note that a running DPI bypass distorts check results.",
                ),
            );
        });

        if present {
            ui.add_space(10.0);
            let mode_off = self.lv("Выключено", "Off");
            let mode_notify = self.lv("Только уведомлять", "Notify only");
            let mode_auto = self.lv("Автообновление", "Auto-update");
            let mode_note = if dpi_update_mode == "auto" {
                self.lv(
                    "Автообновление включено: новые версии официального модуля DPI Detector устанавливаются автоматически по расписанию, пока модуль установлен. Перед обновлением сохраняется резервная копия, файл проверяется по SHA-256.",
                    "Auto-update is on: new official DPI Detector module versions are installed automatically on schedule while the module is installed. A backup is saved before updating and the file is verified by SHA-256.",
                )
            } else if dpi_update_mode == "notify" {
                self.lv(
                    "Только уведомления: ZapretDeck проверяет обновления официального модуля и сообщает о новой версии; установка выполняется вручную.",
                    "Notifications only: ZapretDeck checks for official module updates and reports a new version; installation is manual.",
                )
            } else {
                self.lv(
                    "Автоматические проверки обновлений официального модуля выключены. Ручная проверка доступна по кнопке «Проверить обновления».",
                    "Automatic official module update checks are off. Manual checking is available with “Check for updates”.",
                )
            };
            let every_hour = self.lv("Раз в час", "Every hour");
            let every_3 = self.lv("Каждые 3 часа", "Every 3 hours");
            let every_6 = self.lv("Каждые 6 часов", "Every 6 hours");
            let every_12 = self.lv("Каждые 12 часов", "Every 12 hours");
            let every_day = self.lv("Раз в день", "Every day");
            let next_text = if dpi_update_mode != "off" {
                let t = *core::lock(&self.shared.next_dpi_check);
                let left = t.saturating_duration_since(Instant::now());
                format!(
                    "{:02}:{:02}:{:02}",
                    left.as_secs() / 3600,
                    (left.as_secs() % 3600) / 60,
                    left.as_secs() % 60
                )
            } else {
                self.lv("не запланирована", "not scheduled")
            };
            draw_card(ui, &p, |ui| {
                draw_card_title(
                    ui,
                    &p,
                    &self.lv("Расписание проверок и бэкапы", "Check schedule and backups"),
                );
                ui.label(
                    RichText::new(self.lv("Режим обновлений", "Update mode"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(8.0);
                egui::ComboBox::from_id_salt("dpi_update_mode").app_style(&p)
                    .width(260.0)
                    .selected_text(match dpi_update_mode.as_str() {
                        "auto" => mode_auto.clone(),
                        "notify" => mode_notify.clone(),
                        _ => mode_off.clone(),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut dpi_update_mode, "off".into(), mode_off.clone());
                        ui.selectable_value(&mut dpi_update_mode, "notify".into(), mode_notify.clone());
                        ui.selectable_value(&mut dpi_update_mode, "auto".into(), mode_auto.clone());
                    });
                ui.add_space(6.0);
                draw_muted(ui, &p, &mode_note);
                if dpi_update_mode != "off" {
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.label(
                        RichText::new(self.lv(
                            "Расписание проверки обновлений",
                            "Update check schedule",
                        ))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                    );
                    ui.add_space(8.0);
                    egui::ComboBox::from_id_salt("dpi_update_schedule").app_style(&p)
                        .width(220.0)
                        .selected_text(match dpi_update_hours {
                            1 => every_hour.clone(),
                            3 => every_3.clone(),
                            6 => every_6.clone(),
                            12 => every_12.clone(),
                            24 => every_day.clone(),
                            other => format!(
                                "{other} {}",
                                if self.settings.lang == "ru" { "ч" } else { "h" }
                            ),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dpi_update_hours, 1, every_hour.clone());
                            ui.selectable_value(&mut dpi_update_hours, 3, every_3.clone());
                            ui.selectable_value(&mut dpi_update_hours, 6, every_6.clone());
                            ui.selectable_value(&mut dpi_update_hours, 12, every_12.clone());
                            ui.selectable_value(&mut dpi_update_hours, 24, every_day.clone());
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut dpi_update_startup,
                            &self.lv(
                                "Проверять обновления при запуске",
                                "Check for updates at startup",
                            ),
                        );
                    });
                    ui.add_space(6.0);
                    let next_label = self.lv("Следующая проверка", "Next check");
                    draw_kv(ui, &p, &next_label, &next_text, None, None, None);
                }
                draw_separator(ui, &p, 14.0, 14.0);
                let keep_backups_lbl = self.lv("Хранить бэкапов", "Backups to keep");
                ui.horizontal(|ui| {
                    combo_row(
                        ui,
                        &keep_backups_lbl,
                        font_reg(TEXT_BODY),
                        p.text_secondary,
                        10.0,
                        |ui| {
                            egui::ComboBox::from_id_salt("dpi_keep_backups").app_style(&p)
                                .width(70.0)
                                .selected_text(dpi_keep_backups.to_string())
                                .show_ui(ui, |ui| {
                                    for n in [3u32, 5, 10] {
                                        ui.selectable_value(
                                            &mut dpi_keep_backups,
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
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Перед обновлением, переустановкой и откатом официального модуля предыдущая версия сохраняется автоматически; старые копии сверх лимита удаляются.",
                        "Before updating, reinstalling or rolling back the official module the previous version is saved automatically; old copies beyond the limit are removed.",
                    ),
                );
            });
            if dpi_update_mode != self.settings.dpi_update_mode {
                let old_mode = self.settings.dpi_update_mode.clone();
                self.settings.dpi_update_mode = dpi_update_mode.clone();
                let enabled = dpi_update_mode != "off";
                self.shared
                    .dpi_update_check
                    .store(enabled, Ordering::SeqCst);
                if !enabled {
                    *core::lock(&self.shared.next_dpi_check) =
                        Instant::now() + Duration::from_secs(365 * 24 * 3600);
                } else if old_mode == "off" {
                    let secs = self.settings.dpi_update_hours.max(1) as u64 * 3600;
                    let delay = if self.settings.dpi_update_on_startup {
                        45
                    } else {
                        secs
                    };
                    *core::lock(&self.shared.next_dpi_check) =
                        Instant::now() + Duration::from_secs(delay);
                }
                self.save_settings();
            }
            if dpi_update_hours != self.settings.dpi_update_hours {
                self.settings.dpi_update_hours = dpi_update_hours.clamp(1, 168);
                let secs = self.settings.dpi_update_hours as u64 * 3600;
                self.shared.dpi_update_secs.store(secs, Ordering::SeqCst);
                if self.settings.dpi_update_mode != "off" {
                    *core::lock(&self.shared.next_dpi_check) =
                        Instant::now() + Duration::from_secs(secs);
                }
                self.save_settings();
            }
            if dpi_update_startup != self.settings.dpi_update_on_startup {
                self.settings.dpi_update_on_startup = dpi_update_startup;
                if self.settings.dpi_update_mode != "off" {
                    let secs = self.settings.dpi_update_hours.max(1) as u64 * 3600;
                    let delay = if dpi_update_startup { 45 } else { secs };
                    *core::lock(&self.shared.next_dpi_check) =
                        Instant::now() + Duration::from_secs(delay);
                }
                self.save_settings();
            }
            if dpi_keep_backups != self.settings.dpi_keep_backups {
                self.settings.dpi_keep_backups = dpi_keep_backups.clamp(1, 10);
                self.save_settings();
                dpi::prune_backups(self.settings.dpi_keep_backups);
                self.dpi_backups = dpi::list_backups();
            }
        }
            }
        }
    }
}
