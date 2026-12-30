use super::*;

impl App {
    pub(super) fn dpi_tab_settings(&mut self, ui: &mut egui::Ui, hint_popup: &mut Option<String>) {
        let p = Palette::for_theme(&self.settings.theme);
        let running = self.dpi_running;
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let present = self.dpi_present;
        // Parameters section.
        self.nav_anchor(ui, "dpi_settings");
        ui.add_space(16.0);
        draw_category(ui, &p, &self.lv("Настройки DPI-детектора", "DPI detector settings"));
        let engine_is_native = self.settings.dpi_engine == "native";
        // Same rule as the Telegram proxy page: while the official module is
        // selected but not installed, its settings stay hidden behind an
        // explanatory card. The native engine works without any downloads.
        let settings_available = dpi_controls_available(&self.settings.dpi_engine, present);
        if !settings_available {
            draw_card(ui, &p, |ui| {
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Настройки DPI-детектора недоступны, пока официальный модуль не установлен. Установите его в разделе «Официальный модуль» или выберите нативный движок.",
                        "DPI detector settings are unavailable until the official module is installed. Install it in the “Official module” section or choose the native engine.",
                    ),
                );
            });
        } else {
        let ct_parsed = self
            .dpi_connect_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let rt_parsed = self
            .dpi_read_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let fields_dirty = self.dpi_concurrency_edit != self.settings.dpi_concurrency
            || self.dpi_proxy_edit.trim() != self.settings.dpi_proxy
            || (engine_is_native
                && (ct_parsed
                    .map(|v| (v - self.settings.dpi_connect_timeout).abs() > 0.001)
                    .unwrap_or(true)
                    || rt_parsed
                        .map(|v| (v - self.settings.dpi_read_timeout).abs() > 0.001)
                        .unwrap_or(true)));
        let mut ipv6 = self.settings.dpi_ipv6;
        let mut verbose = self.settings.dpi_verbose;
        let mut advanced_open = self.dpi_advanced_open;
        let mut save_clicked = false;
        let settings_error_text = self.dpi_settings_error.clone();
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &self.lv("Основные настройки", "Basic settings"));
            ui.add_enabled_ui(!running && !busy, |ui| {
            ui.add_space(8.0);
            let concurrency_label = self.lv("Параллельных запросов", "Concurrent requests");
            ui.horizontal(|ui| {
                combo_row(
                    ui,
                    &concurrency_label,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_concurrency").app_style(&p)
                            .width(90.0)
                            .selected_text(self.dpi_concurrency_edit.to_string())
                            .show_ui(ui, |ui| {
                                for preset in [1u32, 5, 20, 50, 100] {
                                    ui.selectable_value(
                                        &mut self.dpi_concurrency_edit,
                                        preset,
                                        preset.to_string(),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            if engine_is_native {
                ui.add_space(8.0);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(self.lv("Таймаут подключения, s", "Connect timeout, s"))
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut self.dpi_connect_timeout_edit, 70.0, "8");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(self.lv("Таймаут чтения, s", "Read timeout, s"))
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut self.dpi_read_timeout_edit, 70.0, "8");
                });
            }
            ui.add_space(10.0);
            let proxy_hint = self.lv(
                "Прокси используется для TCP/TLS-проверок (домены, TCP 16–20 KB, SNI, Telegram). DNS-проверки (UDP/DoH/DoT) всегда идут напрямую. Официальный модуль получает прокси для всех своих проверок. Поддерживаются http://, https:// и socks5://.",
                "The proxy is used for TCP/TLS checks (domains, TCP 16–20 KB, SNI, Telegram). DNS checks (UDP/DoH/DoT) always go directly. The official module receives the proxy for all of its checks. Supported schemes: http://, https:// and socks5://.",
            );
            centered_row(ui, 34.0, |ui| {
                ui.label(
                    RichText::new(self.lv("Прокси (SOCKS5 / HTTP)", "Proxy (SOCKS5 / HTTP)"))
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(4.0);
                if draw_hint(ui, &p, &proxy_hint) {
                    *hint_popup = Some(proxy_hint.clone());
                }
                ui.add_space(8.0);
                draw_input(
                    ui,
                    &p,
                    &mut self.dpi_proxy_edit,
                    270.0,
                    "socks5://127.0.0.1:1080",
                );
            });
            ui.add_space(4.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Пусто — подключаться напрямую. Поля этого блока сохраняются кнопкой или автоматически при запуске проверки.",
                    "Empty — connect directly. This block is saved by the button or automatically when a check starts.",
                ),
            );
            ui.add_space(12.0);
            let w_full = (ui.available_width() - 2.0).max(120.0);
            if draw_btn_w(
                ui,
                &p,
                &self.lv("Сохранить настройки", "Save settings"),
                BtnKind::Primary,
                w_full,
                !running && !busy,
            ) {
                save_clicked = true;
            }
            });
            if fields_dirty {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.lv(
                        "Есть несохранённые изменения.",
                        "There are unsaved changes.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            if let Some(err) = &settings_error_text {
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
        });
        if save_clicked {
            let _ = self.dpi_apply_settings_form(true);
        }
        ui.add_space(10.0);
        draw_card(ui, &p, |ui| {
            ui.add_enabled_ui(!running && !busy, |ui| {
            let adv_label = self.lv("Дополнительные настройки", "Advanced settings");
            if draw_toggle(ui, &p, &mut advanced_open, &adv_label) {
                self.dpi_advanced_open = advanced_open;
            }
            if advanced_open {
                ui.add_space(8.0);
                draw_separator(ui, &p, 0.0, 8.0);
                ui.horizontal(|ui| {
                    if engine_is_native {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut ipv6,
                            &self.lv("Использовать IPv6", "Use IPv6"),
                        );
                        ui.add_space(16.0);
                    }
                    let _ = draw_toggle(
                        ui,
                        &p,
                        &mut verbose,
                        &self.lv("Подробный вывод", "Verbose output"),
                    );
                });
                ui.add_space(6.0);
                draw_muted(
                    ui,
                    &p,
                    if engine_is_native {
                        self.lv(
                            "Тумблеры применяются сразу. При включённом подробном выводе в журнал пишутся дополнительные события проверок.",
                            "Toggles apply immediately. With verbose output enabled, additional check events are written to the log.",
                        )
                    } else {
                        self.lv(
                            "Тумблеры применяются сразу. В режиме официального модуля таймауты и IPv6 задаются его встроенной конфигурацией; из этого раздела модулю передаются ограничение параллельных запросов, прокси и подробный вывод.",
                            "Toggles apply immediately. In official module mode, timeouts and IPv6 come from its built-in configuration; concurrency, proxy and verbose output are passed from this section.",
                        )
                    },
                );
            }
            });
        });
        if advanced_open != self.dpi_advanced_open {
            self.dpi_advanced_open = advanced_open;
        }
        if !running && !busy {
            if engine_is_native && ipv6 != self.settings.dpi_ipv6 {
                self.settings.dpi_ipv6 = ipv6;
                self.save_settings();
            }
            if verbose != self.settings.dpi_verbose {
                self.settings.dpi_verbose = verbose;
                self.save_settings();
            }
        }
        }
    }

    pub(super) fn dpi_tab_log(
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
        // Log section.
        self.nav_anchor(ui, "dpi_log");
        ui.add_space(16.0);
        draw_category(ui, &p, &self.lv("Журнал DPI-детектора", "DPI detector log"));
        let mut dpi_log_expanded = self.dpi_log_expanded;
        let mut dpi_log_limit = self.settings.dpi_log_display_lines.clamp(100, 4000);
        let mut dpi_log_legend_open = self.dpi_log_legend_open;
        draw_card(ui, &p, |ui| {
            let b_expand = self.lv("Развернуть", "Expand");
            let b_collapse = self.lv("Свернуть", "Collapse");
            let mut log_to_file = self.settings.dpi_log_to_file;
            let t_log_to_file = self.lv(
                "Сохранять журнал DPI-детектора на диск",
                "Save DPI detector log to disk",
            );
            let log_hint = self.lv(
                "Журнал хранит ход проверки и подробный вывод официального модуля. При включённой записи на диск ведутся два файла: logs\\dpi.log (нативный движок и менеджер) и logs\\dpi-official.log (подробный вывод официального модуля); каждый ротируется до 3 файлов по 2 MB. Отчёты и история управляются в карточке «Отчёты DPI-детектора» ниже; очистка журнала не удаляет отчёты и историю.",
                "The log stores check progress and detailed output of the official module. When disk logging is enabled, two files are kept: logs\\dpi.log (native engine and manager) and logs\\dpi-official.log (official module detailed output); each rotates up to 3 files of 2 MB. Reports and history are managed in the “DPI detector reports” card below; clearing the log does not delete reports or history.",
            );
            ui.horizontal(|ui| {
                let _ = draw_toggle(ui, &p, &mut log_to_file, &t_log_to_file);
                ui.add_space(4.0);
                if draw_hint(ui, &p, &log_hint) {
                    *hint_popup = Some(log_hint.clone());
                }
            });
            if log_to_file != self.settings.dpi_log_to_file {
                self.settings.dpi_log_to_file = log_to_file;
                self.save_settings();
                self.notify_toggle(&t_log_to_file, log_to_file);
            }
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                if self.settings.dpi_log_to_file {
                    self.lv(
                        "Файлы: %APPDATA%\\ZapretDeck\\logs\\dpi.log и dpi-official.log — до 3 файлов по 2 MB каждый. Новые записи сохраняются автоматически.",
                        "Files: %APPDATA%\\ZapretDeck\\logs\\dpi.log and dpi-official.log — up to 3 files of 2 MB each. New entries are saved automatically.",
                    )
                } else {
                    self.lv(
                        "Новые записи не сохраняются на диск; журналы хранятся в памяти до закрытия приложения. Ранее сохранённые файлы остаются до нажатия «Очистить».",
                        "New entries are not saved to disk; the logs are kept in memory until the app closes. Previously saved files remain until you press “Clear”.",
                    )
                },
            );
            if !dpi_log_expanded {
                ui.add_space(10.0);
                if draw_log_toggle_button(ui, &p, &b_expand) {
                    dpi_log_expanded = true;
                }
                return;
            }
            let source_official = self.settings.dpi_engine == "official";
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);
            if source_official {
                ui.add_space(2.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Подробный вывод официального модуля за последний запуск (logs\\dpi-official.log). Если файл журнала отсутствует, ниже показывается текст последнего сохранённого отчёта.",
                        "Detailed output of the official module from the last run (logs\\dpi-official.log). If the log file is missing, the text of the latest saved report is shown below.",
                    ),
                );
                ui.add_space(8.0);
            }
            let lines_label = self.lv("Показывать строк", "Lines shown");
            ui.horizontal(|ui| {
                combo_row(
                    ui,
                    &lines_label,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_log_display_lines").app_style(&p)
                            .width(120.0)
                            .selected_text(dpi_log_limit.to_string())
                            .show_ui(ui, |ui| {
                                for preset in [500u32, 1500, 4000] {
                                    ui.selectable_value(
                                        &mut dpi_log_limit,
                                        preset,
                                        preset.to_string(),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            ui.add_space(8.0);
            let has_logs = !self.dpi_log.is_empty()
                || !self.dpi_official_log.is_empty()
                || core::dpi_log_files_exist();
            let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть папку", "Open folder"),
                    BtnKind::Normal,
                    w,
                    true,
                ) {
                    *action = Some(Action::OpenLogsFolder);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Очистить", "Clear"),
                    BtnKind::Normal,
                    w,
                    !running && !busy && has_logs,
                ) {
                    *action = Some(Action::DpiClearLog);
                }
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Кнопка «Очистить» очищает оба журнала и файлы logs\\dpi.log и logs\\dpi-official.log; отчёты и история не затрагиваются.",
                    "“Clear” removes both logs and the files logs\\dpi.log and logs\\dpi-official.log; reports and history are not affected.",
                ),
            );
            ui.add_space(10.0);
            let t_legend = self.lv("Легенда журнала", "Log legend");
            let _ = draw_toggle(ui, &p, &mut dpi_log_legend_open, &t_legend);
            if dpi_log_legend_open {
                ui.add_space(6.0);
                log_legend_ui(
                    ui,
                    &p,
                    self.settings.lang == "ru",
                    LogLegendKind::Dpi,
                );
            }
            ui.add_space(10.0);
            let fallback_data: Option<(PathBuf, String)> =
                if source_official && self.dpi_official_log.is_empty() {
                    self.dpi_latest_official_report_path().and_then(|path| {
                        std::fs::read_to_string(&path)
                            .ok()
                            .map(|text| (path, text))
                    })
                } else {
                    None
                };
            if let Some((path, _)) = &fallback_data {
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        &format!(
                            "Журнал за текущую сессию пуст. Показан последний сохранённый отчёт: {}",
                            path.display()
                        ),
                        &format!(
                            "The current-session log is empty. Showing the latest saved report: {}",
                            path.display()
                        ),
                    ),
                );
                ui.add_space(4.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть последний отчёт", "Open last report"),
                    BtnKind::Normal,
                    w_full,
                    true,
                ) {
                    *action = Some(Action::DpiOpenLastReport);
                }
                ui.add_space(8.0);
            }
            let empty_text = if source_official {
                if fallback_data.is_some() {
                    String::new()
                } else {
                    self.lv(
                        "Официальный модуль ещё не запускался.",
                        "The official module has not been run yet.",
                    )
                }
            } else {
                self.lv("Журнал пуст.", "The log is empty.")
            };
            let drag = self.settings.drag_scroll_by_mouse;
            let display_limit = dpi_log_limit.clamp(100, 4000) as usize;
            let ru_log = self.settings.lang == "ru";
            if let Some((_, text)) = &fallback_data {
                let total_lines = text.lines().count();
                if total_lines > display_limit {
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            &format!(
                                "Показаны последние {} из {} строк отчёта.",
                                display_limit, total_lines
                            ),
                            &format!(
                                "Showing the last {} of {} report lines.",
                                display_limit, total_lines
                            ),
                        ),
                    );
                    ui.add_space(4.0);
                }
            }
            const LOG_VIEW_H: f32 = 360.0;
            egui::Frame::none()
                .fill(p.console_bg)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::same(8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(LOG_VIEW_H);
                    let log_origin = ui.cursor().min;
                    let log_w = ui.available_width();
                    let zone_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                            log_origin.y,
                        ),
                        egui::vec2(RESULTS_SCROLL_ZONE_W, LOG_VIEW_H),
                    );
                    let pointer_in_zone =
                        ui.ctx().pointer_latest_pos().map_or(false, |pos| {
                            zone_rect.contains(pos) && ui.clip_rect().contains(pos)
                        });
                    let held_scroll = if pointer_in_zone {
                        None
                    } else {
                        Some(
                            ui.ctx()
                                .input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)),
                        )
                    };
                    let base_style = ui.style().clone();
                    let content_w = (log_w - RESULTS_SCROLL_COL_W).max(1.0);
                    let max_w = (content_w - 4.0).max(120.0);
                    let fallback_text = fallback_data
                        .as_ref()
                        .map(|(_, text)| text.as_str());
                    self.ensure_dpi_log_cache(
                        ui,
                        source_official,
                        fallback_text,
                        display_limit,
                        ru_log,
                        &p,
                        content_w,
                    );
                    let offsets = self.dpi_log_vcache.offsets.clone();
                    let row_entries = self.dpi_log_vcache.row_entries.clone();
                    let day_marks = self.dpi_log_vcache.day_marks.clone();
                    let total_h = self.dpi_log_vcache.total_h;
                    let n = self.dpi_log_vcache.row_count();
                    let entries: &[String] = if source_official {
                        &self.dpi_official_log
                    } else {
                        &self.dpi_log
                    };
                    let scroll_id = if source_official {
                        "dpi_official_log_scroll"
                    } else {
                        "dpi_manager_log_scroll"
                    };
                    let log_scroll = ui
                        .scope(|ui| {
                            style_floating_scroll(ui, &p);
                            egui::ScrollArea::vertical()
                                .drag_to_scroll(drag)
                                .id_salt(scroll_id)
                                .max_height(LOG_VIEW_H)
                                .min_scrolled_height(LOG_VIEW_H)
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .show_viewport(ui, |ui, viewport| {
                                    ui.set_style(base_style.clone());
                                    ui.set_max_width(content_w);
                                    if n == 0 {
                                        draw_muted(ui, &p, &empty_text);
                                        return;
                                    }
                                    let (first, last) = virtual_log_range(
                                        &offsets,
                                        viewport.min.y,
                                        viewport.max.y,
                                    );
                                    if first >= last {
                                        ui.add_space(total_h);
                                    } else {
                                        if first > 0 {
                                            ui.add_space(offsets[first]);
                                        }
                                        let fallback_lines: Vec<&str> = fallback_text
                                            .map(|text| text.lines().collect())
                                            .unwrap_or_default();
                                        let entry_start = entries
                                            .len()
                                            .saturating_sub(display_limit);
                                        let line_start = fallback_lines
                                            .len()
                                            .saturating_sub(display_limit);
                                        for i in first..last {
                                            let Some(&rel) = row_entries.get(i) else {
                                                continue;
                                            };
                                            let line: Option<&str> = if fallback_text.is_some() {
                                                fallback_lines
                                                    .get(line_start + rel as usize)
                                                    .copied()
                                            } else {
                                                entries
                                                    .get(entry_start + rel as usize)
                                                    .map(|s| s.as_str())
                                            };
                                            if let Some(line) = line {
                                                let color = dpi_error_line_color(&p, line);
                                                let job = simple_log_job(line, color, max_w);
                                                paint_log_row(
                                                    ui,
                                                    job,
                                                    p.console_text,
                                                );
                                            }
                                        }
                                        if last < n {
                                            ui.add_space(
                                                (total_h - offsets[last]).max(0.0),
                                            );
                                        }
                                    }
                                })
                        })
                        .inner;
                    if let Some(delta) = held_scroll {
                        ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                    }
                    let scrollable =
                        log_scroll.content_size.y > log_scroll.inner_rect.height() + 1.0;
                    if scrollable && !day_marks.is_empty() {
                        let content_rect = log_scroll.inner_rect;
                        let visible_track = egui::Rect::from_min_max(
                            egui::pos2(content_rect.right() - RESULTS_SCROLL_ZONE_W, content_rect.top()),
                            egui::pos2(content_rect.right(), content_rect.bottom()),
                        )
                        .intersect(ui.clip_rect());
                        if visible_track.is_positive() {
                            let (x0, x1) = floating_bar_x(content_rect.right());
                            let painter = ui.painter();
                            let mut hover_marks: Vec<(egui::Rect, &str)> = Vec::new();
                            for mark in &day_marks {
                                let yy = content_rect.top()
                                    + (mark.0 / log_scroll.content_size.y)
                                        * content_rect.height();
                                painter.rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(x0, yy - 1.0),
                                        egui::pos2(x1, yy + 1.0),
                                    ),
                                    1.0,
                                    p.accent.gamma_multiply(0.85),
                                );
                                let hit = egui::Rect::from_min_max(
                                    egui::pos2(content_rect.right() - 14.0, yy - 5.0),
                                    egui::pos2(content_rect.right(), yy + 5.0),
                                )
                                .intersect(ui.clip_rect());
                                hover_marks.push((hit, mark.1.as_str()));
                            }
                            show_marks_tooltip(ui, &hover_marks, "dpi_log_day_mark");
                        }
                    }
                });
            ui.add_space(10.0);
            if draw_log_toggle_button(ui, &p, &b_collapse) {
                dpi_log_expanded = false;
            }
        });
        if dpi_log_expanded != self.dpi_log_expanded {
            self.dpi_log_expanded = dpi_log_expanded;
        }
        if dpi_log_legend_open != self.dpi_log_legend_open {
            self.dpi_log_legend_open = dpi_log_legend_open;
        }
        if dpi_log_limit != self.settings.dpi_log_display_lines {
            self.settings.dpi_log_display_lines = dpi_log_limit;
            self.save_settings();
        }
    }
}
