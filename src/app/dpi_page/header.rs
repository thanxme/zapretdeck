use super::*;

impl App {
    pub(super) fn dpi_tab_header(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
        hint_popup: &mut Option<String>,
    ) {
        let p = Palette::for_theme(&self.settings.theme);
        let running = self.dpi_running;
        self.nav_anchors.clear();
        self.nav_anchor(ui, "dpi_run");
        let t_desc = self.lv(
            "Проверяет блокировки DNS, доступность доменов по HTTP и TLS 1.2/1.3, обрывы TCP 16–20 KB, белые SNI и Telegram. Встроенный движок полностью повторяет проверки официального модуля Runnin4ik/dpi-detector 4.2.4 (MIT) и работает без загрузок.",
            "Checks DNS blocking, domain availability over HTTP and TLS 1.2/1.3, TCP 16–20 KB drops, whitelist SNI and Telegram. The built-in engine fully matches the checks of the official Runnin4ik/dpi-detector 4.2.4 module (MIT) and needs no downloads.",
        );
        let mut domains_open = self.dpi_domains_open;
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Проверка DPI", "DPI check"),
            );
            draw_muted(ui, &p, &t_desc);
            ui.add_space(10.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Проверки выполняются внутри ZapretDeck на Rust: без загрузки и внешних файлов. Таймауты, IPv6, прокси и подробный вывод настраиваются ниже.",
                    "Checks run inside ZapretDeck in Rust: no downloads or external files. Timeouts, IPv6, proxy and verbose output are configured below.",
                ),
            );
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);
            let checks_hint = self.lv(
                "0 — сеть и система: внешние IPv4/IPv6, провайдер и страна (Team Cymru), системный DNS и его DoH, резолвер роутера, запущенные обходы DPI/VPN.\n1 — доступность DNS: UDP/53, DoH, DoT по провайдерам, реальный резолвер (egress), подмена резолвера и ответов, FakeIP.\n2 — домены: HTTP, TLS 1.2 и TLS 1.3, DNS-статус (DNS FAIL, заглушка провайдера, локальный IP); для своих доменов используется введённый список.\n3 — TCP 16–20 KB: поиск обрывов соединения после передачи 16–20 KB данных.\n4 — белые SNI: подбор рабочих SNI для AS с обнаруженными обрывами; может занять несколько минут.\n5 — Telegram: дата-центры, скачивание (~31 MB) и загрузка (~10 MB); расходует трафик и может занять до минуты.",
                "0 — network and system: external IPv4/IPv6, provider and country (Team Cymru), system DNS and its DoH, router resolver, running DPI bypass/VPN tools.\n1 — DNS availability: UDP/53, DoH, DoT per provider, real resolver (egress), resolver and answer substitution, FakeIP.\n2 — domains: HTTP, TLS 1.2 and TLS 1.3, DNS status (DNS FAIL, ISP stub, local IP); custom domains replace the built-in list.\n3 — TCP 16–20 KB: detects connection drops after 16–20 KB of data.\n4 — whitelist SNI: finds working SNI values for AS with detected drops; may take a few minutes.\n5 — Telegram: data centers, download (~31 MB) and upload (~10 MB); uses traffic and may take up to a minute.",
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Что проверять", "What to check"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &checks_hint) {
                    *hint_popup = Some(checks_hint.clone());
                }
            });
            ui.add_space(8.0);
            if self.status.winws {
                ui.add(
                    egui::Label::new(
                        RichText::new(self.lv(
                            "Сейчас запущен обход zapret (winws). Результаты проверки могут быть искажены — для точной диагностики остановите обход.",
                            "The zapret bypass (winws) is running. Check results may be distorted — stop the bypass for accurate diagnostics.",
                        ))
                        .size(TEXT_BODY)
                        .color(p.warning),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
            }
            let labels = [
                self.lv("0 — Сеть и система", "0 — Network and system"),
                self.lv(
                    "1 — Доступность DNS (UDP / DoH / DoT)",
                    "1 — DNS availability (UDP / DoH / DoT)",
                ),
                self.lv(
                    "2 — Доступность доменов (HTTP / TLS 1.2 / TLS 1.3)",
                    "2 — Domain availability (HTTP / TLS 1.2 / TLS 1.3)",
                ),
                self.lv("3 — Обрывы TCP 16–20 KB", "3 — TCP 16–20 KB drops"),
                self.lv("4 — Подбор белых SNI", "4 — Whitelist SNI selection"),
                self.lv(
                    "5 — Telegram (DC и скорость)",
                    "5 — Telegram (DCs and speed)",
                ),
            ];
            let cur_tests = self.settings.dpi_tests.clone();
            let mut tests = [false; 6];
            for (i, t) in tests.iter_mut().enumerate() {
                *t = cur_tests.contains(char::from_digit(i as u32, 10).unwrap_or('x'));
            }
            let mut tests_changed = false;
            for (i, label) in labels.iter().enumerate() {
                ui.horizontal(|ui| {
                    if draw_check(ui, &p, &mut tests[i], label) {
                        tests_changed = true;
                    }
                });
            }
            if tests_changed {
                let mut s = String::new();
                for (i, on) in tests.iter().enumerate() {
                    if *on {
                        s.push(char::from_digit(i as u32, 10).unwrap_or('0'));
                    }
                }
                self.settings.dpi_tests = s;
                self.save_settings();
            }
            if !tests.iter().any(|t| *t) {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(self.lv(
                        "Выберите хотя бы одну проверку.",
                        "Select at least one check.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            ui.add_space(8.0);
            draw_separator(ui, &p, 0.0, 8.0);
            let domain_count = dpi_native::parse_domain_list(&self.settings.dpi_domains).len();
            let domains_label = if domain_count > 0 {
                self.lv(
                    &format!("Свои домены (задан список: {domain_count})"),
                    &format!("Custom domains (list set: {domain_count})"),
                )
            } else {
                self.lv("Свои домены", "Custom domains")
            };
            if draw_toggle(ui, &p, &mut domains_open, &domains_label) {
                self.dpi_domains_open = domains_open;
            }
            if domains_open {
                ui.add_space(4.0);
                let resp = draw_text_area(
                    ui,
                    &p,
                    &mut self.settings.dpi_domains,
                    (ui.available_width() - 4.0).max(220.0),
                    3,
                    "discord.com\nyoutube.com",
                );
                if resp.lost_focus() {
                    self.save_settings();
                }
                ui.add_space(4.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "По одному домену в строке. Свой список заменяет встроенный в проверке 2 и список доменов для оценки подмены в проверке 1.",
                        "One domain per line. A custom list replaces the built-in one in check 2 and the domain list used for substitution checks in check 1.",
                    ),
                );
            }
            ui.add_space(10.0);
            let has_tests = self
                .settings
                .dpi_tests
                .chars()
                .any(|c| ('0'..='5').contains(&c));
            let operation_busy = self.dpi_busy
                || (self.busy && !self.dpi_running)
                || (self.shared.dpi_op_busy.load(Ordering::SeqCst) && !self.dpi_running);
            let stopping = running && self.dpi_cancel.load(Ordering::SeqCst);
            let start_enabled = !operation_busy && !running && has_tests;
            let stop_enabled =
                running && !operation_busy && !self.dpi_busy && !stopping;
            let stop_label = if stopping {
                self.lv("Останавливается…", "Stopping…")
            } else {
                self.lv("Остановить проверку", "Stop check")
            };
            let w2 = ((ui.available_width() - 8.0) / 2.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Запустить проверку", "Run check"),
                    BtnKind::Primary,
                    w2,
                    start_enabled,
                ) {
                    *action = Some(Action::DpiRun);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &stop_label,
                    BtnKind::Danger,
                    w2,
                    stop_enabled,
                ) {
                    *action = Some(Action::DpiStop);
                }
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Ход проверки и процент выполнения показываются в нижней строке состояния. Кнопка «Остановить» прерывает проверку; результаты сохраняются до следующего запуска или очистки.",
                    "Check progress and percentage are shown in the bottom status bar. “Stop” interrupts the check; results remain until the next run or until cleared.",
                ),
            );
        });
        if !domains_open && self.dpi_domains_open {
            self.dpi_domains_open = false;
        }
    }

    pub(super) fn dpi_tab_results(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let running = self.dpi_running;
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let has_current = self.dpi_report.is_some();
        let has_history = !self.dpi_history.is_empty();
        if !has_current && !has_history {
            return;
        }
        let engine_label = self.lv("нативный движок", "native engine").to_string();
        let engine_short = self.lv("нативный", "native").to_string();
        let rows: Vec<DpiHistRow> = self
            .dpi_history
            .iter()
            .map(|e| DpiHistRow {
                id: e.id.clone(),
                started: e.started.clone(),
                date: dpi_long_started(&e.started),
                short_date: dpi_short_started(&e.started),
                verdict_key: e.verdict.clone(),
                verdict_text: self.dpi_verdict_text(&e.verdict),
                duration: dpi_duration_text(e.duration_s),
                tests: dpi_format_tests(&e.tests),
            })
            .collect();
        let history_total = rows.len();
        let selected_id = self.dpi_selected_history.clone();
        let verdict = self.dpi_current_verdict();

        let mut expanded = self.dpi_results_expanded;
        // Compact "Fix wizard" card above the results (the full list of
        // recommendations is shown only inside the wizard).
        if has_current {
            self.dpi_wizard_card_ui(ui, action);
        }
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            let clear_label = self.lv("Очистить результаты", "Clear results");
            let open_folder_label = self.lv("Открыть папку отчётов", "Open reports folder");

            // ---- Title row: title + verdict badge on the right ----------------
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Результаты проверки", "Check results"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                if !verdict.is_empty() {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            dpi_verdict_badge(ui, &p, &self.dpi_verdict_text(&verdict), &verdict);
                        },
                    );
                }
            });

            // ---- Recent check tiles + full history list -----------------------
            if !rows.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(self.lv("История проверок", "Check history"))
                        .font(font_reg(12.5))
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);
                let mut picked: Option<String> = None;
                let mut toggle_list = false;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    for row in rows.iter().take(4) {
                        let selected = selected_id.as_deref() == Some(row.id.as_str());
                        let resp = dpi_history_tile(
                            ui,
                            &p,
                            &row.short_date,
                            &row.verdict_text,
                            &row.verdict_key,
                            selected,
                        );
                        if resp.clicked() {
                            picked = Some(row.id.clone());
                        }
                        let tip = if ru {
                            format!(
                                "{} · {} · {} · проверки {} · {}",
                                row.date, engine_short, row.verdict_text, row.tests, row.duration
                            )
                        } else {
                            format!(
                                "{} · {} · {} · checks {} · {}",
                                row.date, engine_short, row.verdict_text, row.tests, row.duration
                            )
                        };
                        let _ = resp.on_hover_text(tip);
                    }
                    let all_label =
                        format!("{} ({history_total})", self.lv("Все проверки", "All checks"));
                    let resp = draw_button(
                        ui,
                        &p,
                        &all_label,
                        BtnKind::Normal,
                        None,
                        true,
                        BtnAlign::Center,
                    );
                    if resp
                        .on_hover_text(self.lv("Полный список проверок", "Full list of checks"))
                        .clicked()
                    {
                        toggle_list = true;
                    }
                });
                if let Some(id) = picked {
                    *action = Some(Action::DpiSelectHistory(id));
                }
                if toggle_list {
                    self.dpi_history_open = !self.dpi_history_open;
                }

                // Expandable full history list: search, columns, hover/selected rows.
                if self.dpi_history_open {
                    ui.add_space(8.0);
                    let mut close_list = false;
                    let mut picked2: Option<String> = None;
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(self.lv("История проверок", "Check history"))
                                        .font(font_semi(TEXT_CARD))
                                        .color(p.text),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let total_txt = if ru {
                                            format!("{engine_label} · всего {history_total}")
                                        } else {
                                            format!("{engine_label} · {history_total} total")
                                        };
                                        ui.label(
                                            RichText::new(total_txt)
                                                .font(font_reg(12.5))
                                                .color(p.text_secondary),
                                        );
                                    },
                                );
                            });
                            ui.add_space(8.0);
                            let inner_w = ui.available_width();
                            let search_hint = self.lv(
                                "Поиск по дате или итогу…",
                                "Search by date or verdict…",
                            );
                            draw_input(
                                ui,
                                &p,
                                &mut self.dpi_history_filter,
                                (inner_w - 2.0).max(160.0),
                                &search_hint,
                            );
                            ui.add_space(8.0);
                            dpi_hist_header_row(ui, &p, ru);
                            ui.add_space(2.0);
                            let list_w = ui.available_width();
                            let content_w = (list_w - SCROLL_CONTENT_GUTTER).max(220.0);
                            let query = self.dpi_history_filter.trim().to_lowercase();
                            let mut shown = 0usize;
                            egui::ScrollArea::vertical()
                                .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                                .id_salt("dpi_history_list")
                                .max_height(246.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.set_width(content_w);
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    for row in &rows {
                                        if !query.is_empty() {
                                            let hay = format!(
                                                "{} {} {}",
                                                row.date,
                                                row.started,
                                                row.verdict_text,
                                            )
                                            .to_lowercase();
                                            if !hay.contains(&query) {
                                                continue;
                                            }
                                        }
                                        shown += 1;
                                        let selected =
                                            selected_id.as_deref() == Some(row.id.as_str());
                                        let resp = dpi_hist_list_row(ui, &p, row, selected);
                                        if resp.clicked() {
                                            picked2 = Some(row.id.clone());
                                        }
                                    }
                                    if shown == 0 {
                                        draw_muted(
                                            ui,
                                            &p,
                                            self.lv("Ничего не найдено.", "Nothing found."),
                                        );
                                    }
                                });
                            ui.add_space(8.0);
                            let hint = self.lv(
                                "Выберите проверку — результаты под списком обновятся сразу.",
                                "Pick a check — the results below update immediately.",
                            );
                            let close_label = self.lv("Закрыть", "Close");
                            ui.horizontal(|ui| {
                                let left_w = (ui.available_width() - 110.0).max(120.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(left_w, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(hint)
                                                    .font(font_reg(TEXT_MUTED))
                                                    .color(p.text_secondary),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if draw_btn(ui, &p, &close_label, BtnKind::Normal, true) {
                                            close_list = true;
                                        }
                                    },
                                );
                            });
                        });
                    if let Some(id) = picked2 {
                        *action = Some(Action::DpiSelectHistory(id));
                    }
                    if close_list {
                        self.dpi_history_open = false;
                    }
                }
            }

            // ---- Meta line + report path (single source of truth) ------------
            ui.add_space(8.0);
            if let Some(meta) = self.dpi_report_header.clone() {
                let duration_text = dpi_duration_text(meta.duration_s);
                let tests_text = dpi_format_tests(&meta.tests);
                let started_text = dpi_long_started(&meta.started);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        &format!(
                            "Запуск: {} · {} · проверки {} · {}",
                            started_text, engine_label, tests_text, duration_text
                        ),
                        &format!(
                            "Started: {} · {} · checks {} · {}",
                            started_text, engine_label, tests_text, duration_text
                        ),
                    ),
                );
                if let Some(path) = &meta.report_path {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{}: {}",
                                self.lv("Отчёт", "Report"),
                                path.display()
                            ))
                            .font(font_mono(TEXT_MONO_SMALL))
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                }
            }
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);

            // ---- Toolbar ------------------------------------------------------
            let mut legend_open = self.dpi_legend_open;
            let toggle_label = if expanded {
                self.lv("Свернуть", "Collapse")
            } else {
                self.lv("Показать все", "Show all")
            };
            let legend_label = self.lv("Легенда обозначений", "Legend of values");
            let wide_toolbar = ui.available_width() >= 640.0;
            let mut view_controls = |ui: &mut egui::Ui| {
                if draw_button(
                    ui,
                    &p,
                    &toggle_label,
                    BtnKind::Normal,
                    None,
                    has_current,
                    BtnAlign::Center,
                )
                .clicked()
                {
                    expanded = !expanded;
                }
                ui.add_space(10.0);
                let _ = draw_toggle(ui, &p, &mut legend_open, &legend_label);
            };
            let mut service_controls = |ui: &mut egui::Ui| {
                if draw_button(
                    ui,
                    &p,
                    &clear_label,
                    BtnKind::Normal,
                    None,
                    !running && !busy && has_current,
                    BtnAlign::Center,
                )
                .clicked()
                {
                    *action = Some(Action::DpiClearResults);
                }
                ui.add_space(8.0);
                if draw_button(
                    ui,
                    &p,
                    &open_folder_label,
                    BtnKind::Normal,
                    None,
                    true,
                    BtnAlign::Center,
                )
                .clicked()
                {
                    *action = Some(Action::DpiOpenFolder);
                }
            };
            if wide_toolbar {
                ui.horizontal(|ui| {
                    view_controls(ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        service_controls(ui);
                    });
                });
            } else {
                ui.horizontal(|ui| {
                    view_controls(ui);
                });
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    service_controls(ui);
                });
            }
            if legend_open != self.dpi_legend_open {
                self.dpi_legend_open = legend_open;
            }
            if legend_open {
                ui.add_space(6.0);
                dpi_legend_ui(ui, &p, ru);
            }
            // Header, history, toolbar and result blocks live in one card
            // (same pattern as the log cards).
            if has_current {
                ui.add_space(10.0);
                draw_separator(ui, &p, 0.0, 10.0);
                let drag = self.settings.drag_scroll_by_mouse;
                dpi_results_panel(ui, &p, expanded, drag, |ui| {
                    self.dpi_result_blocks_ui(ui, &p);
                });
                self.dpi_results_expanded = expanded;
            } else {
                ui.add_space(8.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Выберите проверку из истории или запустите новую.",
                        "Select a check from the history or run a new one.",
                    ),
                );
            }
        });
    }
}

struct DpiHistRow {
    id: String,
    started: String,
    /// 30.12.2026 10:02:07
    date: String,
    /// 30.12 10:02
    short_date: String,
    verdict_key: String,
    verdict_text: String,
    duration: String,
    tests: String,
}

const DPI_HIST_VERDICT_X: f32 = 184.0;
const DPI_HIST_DUR_RIGHT: f32 = 82.0;
const DPI_HIST_TESTS_RIGHT: f32 = 12.0;

fn dpi_hist_header_row(ui: &mut egui::Ui, p: &Palette, ru: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
    let cy = rect.center().y;
    let font = font_semi(11.5);
    let col = p.text_secondary;
    let painter = ui.painter();
    painter.text(
        egui::pos2(rect.left() + 12.0, cy),
        egui::Align2::LEFT_CENTER,
        if ru { "Дата и время" } else { "Date and time" },
        font.clone(),
        col,
    );
    painter.text(
        egui::pos2(rect.left() + DPI_HIST_VERDICT_X, cy),
        egui::Align2::LEFT_CENTER,
        if ru { "Итог" } else { "Verdict" },
        font.clone(),
        col,
    );
    painter.text(
        egui::pos2(rect.right() - DPI_HIST_DUR_RIGHT, cy),
        egui::Align2::RIGHT_CENTER,
        if ru { "Длительность" } else { "Duration" },
        font.clone(),
        col,
    );
    painter.text(
        egui::pos2(rect.right() - DPI_HIST_TESTS_RIGHT, cy),
        egui::Align2::RIGHT_CENTER,
        if ru { "Проверки" } else { "Checks" },
        font,
        col,
    );
}

fn dpi_hist_list_row(
    ui: &mut egui::Ui,
    p: &Palette,
    row: &DpiHistRow,
    selected: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            selected,
            row.date.clone(),
        )
    });
    let color = dpi_verdict_color(p, &row.verdict_key);
    let painter = ui.painter();
    if selected {
        painter.rect(
            rect,
            Rounding::same(8.0),
            p.accent_soft,
            Stroke::new(1.0_f32, p.accent),
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, Rounding::same(8.0), p.surface);
    }
    let cy = rect.center().y;
    painter.text(
        egui::pos2(rect.left() + 12.0, cy),
        egui::Align2::LEFT_CENTER,
        row.date.as_str(),
        font_reg(TEXT_MUTED),
        p.text,
    );
    painter.circle_filled(
        egui::pos2(rect.left() + DPI_HIST_VERDICT_X + 4.0, cy),
        3.5,
        color,
    );
    painter.text(
        egui::pos2(rect.left() + DPI_HIST_VERDICT_X + 14.0, cy),
        egui::Align2::LEFT_CENTER,
        row.verdict_text.as_str(),
        font_semi(12.5),
        color,
    );
    painter.text(
        egui::pos2(rect.right() - DPI_HIST_DUR_RIGHT, cy),
        egui::Align2::RIGHT_CENTER,
        row.duration.as_str(),
        font_reg(TEXT_MUTED),
        p.text_secondary,
    );
    painter.text(
        egui::pos2(rect.right() - DPI_HIST_TESTS_RIGHT, cy),
        egui::Align2::RIGHT_CENTER,
        row.tests.as_str(),
        font_reg(TEXT_MUTED),
        p.text_secondary,
    );
    if selected && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    resp
}
