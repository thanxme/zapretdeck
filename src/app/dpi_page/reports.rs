use super::*;

impl App {
    pub(super) fn dpi_tab_reports(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
    ) {
        let p = Palette::for_theme(&self.settings.theme);
        let running = self.dpi_running;
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let present = self.dpi_present;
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

        self.nav_anchor(ui, "dpi_module");
        ui.add_space(16.0);
        draw_category(ui, &p, &self.lv("Официальный модуль", "Official module"));
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Официальный модуль DPI-детектор", "Official DPI detector module"),
            );
            if present {
                ui.horizontal(|ui| {
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, p.success);
                    ui.label(
                        RichText::new(self.lv(
                            "Официальный модуль установлен",
                            "Official module installed",
                        ))
                        .font(font_reg(TEXT_BODY))
                        .color(p.text),
                    );
                    if let Some(info) = self.dpi_installed.as_ref() {
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(p.accent_soft)
                            .stroke(Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(
                                    p.accent.r(),
                                    p.accent.g(),
                                    p.accent.b(),
                                    90,
                                ),
                            ))
                            .rounding(Rounding::same(5.0))
                            .inner_margin(Margin::symmetric(7.0, 1.5))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("v{}", info.version))
                                        .font(font_semi(TEXT_CAPTION))
                                        .color(p.accent),
                                );
                            });
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if draw_btn(
                        ui,
                        &p,
                        &self.lv("Открыть официальный модуль", "Open official module"),
                        BtnKind::Primary,
                        !running && !busy,
                    ) {
                        *action = Some(Action::DpiOpenModule);
                    }
                    ui.add_space(10.0);
                    if draw_btn(
                        ui,
                        &p,
                        &self.lv("Удалить официальный модуль", "Remove official module"),
                        BtnKind::Danger,
                        !busy && !running,
                    ) {
                        *action = Some(Action::DpiRemove);
                    }
                });
                ui.add_space(8.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Runnin4ik/dpi-detector (MIT) — отдельная программа с собственным меню проверок. ZapretDeck скачивает её в %APPDATA%\\ZapretDeck\\dpidetector, открывает в отдельном окне и удаляет. Удаляются только файлы модуля; файлы zapret и настройки ZapretDeck не затрагиваются.",
                        "Runnin4ik/dpi-detector (MIT) is a separate program with its own check menu. ZapretDeck downloads it into %APPDATA%\\ZapretDeck\\dpidetector, opens it in a separate window and removes it. Only module files are removed; zapret files and ZapretDeck settings are not touched.",
                    ),
                );
            } else {
                ui.label(
                    RichText::new(self.lv(
                        "Официальный модуль ещё не установлен.",
                        "The official module is not installed yet.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
                ui.add_space(8.0);
                let install_label = self.lv("Скачать и установить", "Download and install");
                if draw_btn(ui, &p, &install_label, BtnKind::Primary, !busy && !running) {
                    *action = Some(Action::DpiInstallLatest);
                }
                ui.add_space(8.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Загрузка с GitHub (Runnin4ik/dpi-detector) · проверка SHA-256 · папка %APPDATA%\\ZapretDeck\\dpidetector. Модуль нужен только для открытия отдельной программы: все проверки ZapretDeck выполняет встроенный движок.",
                        "Download from GitHub (Runnin4ik/dpi-detector) · SHA-256 check · folder %APPDATA%\\ZapretDeck\\dpidetector. The module is only needed to open the separate program: ZapretDeck runs all checks with its built-in engine.",
                    ),
                );
            }
        });
    }
}
