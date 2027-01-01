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
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let present = self.dpi_present;
        let engine = self.settings.dpi_engine.clone();
        let engine_native = engine == "native";
        let b_download = self.lv("Скачать и установить", "Download and install");

        self.nav_anchors.clear();
        self.nav_anchor(ui, "dpi_run");
        let t_desc = self.lv(
            "Проверяет блокировки DNS, доступность доменов по HTTP и TLS, обрывы TCP 16–20 KB, белые SNI и Telegram. Встроенный нативный движок работает сразу; официальный модуль Runnin4ik/dpi-detector можно скачать и использовать вместо него.",
            "Checks DNS blocking, domain availability over HTTP and TLS, TCP 16–20 KB drops, whitelist SNI and Telegram. The built-in native engine works out of the box; the official Runnin4ik/dpi-detector module can be downloaded and used instead.",
        );

        // Engine selection and checks share one top card, like Telegram proxy.
        let mut engine_new = engine.clone();
        let mut domains_open = self.dpi_domains_open;
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Проверка DPI", "DPI check"),
            );
            draw_muted(ui, &p, &t_desc);
            ui.add_space(10.0);
            let hint = self.lv(
                "Нативный движок работает внутри ZapretDeck, не требует загрузок и показывает результаты структурированными таблицами. Официальный модуль — отдельная программа Runnin4ik/dpi-detector (MIT), скачивается по вашему решению в %APPDATA%\\ZapretDeck\\dpidetector и показывает подробный вывод в журнале. Для официального модуля нужна Windows 10 1809 или новее. При переключении результаты прошлой проверки очищаются; во время выполнения операции переключение недоступно.",
                "The native engine runs inside ZapretDeck, needs no downloads and shows structured result tables. The official module is a separate Runnin4ik/dpi-detector program (MIT), downloaded on demand into %APPDATA%\\ZapretDeck\\dpidetector and shows detailed output in the log. The official module requires Windows 10 1809 or newer. Switching clears previous results; it is not available while an operation is running.",
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Движок", "Engine"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &hint) {
                    *hint_popup = Some(hint.clone());
                }
            });
            ui.add_space(8.0);
            ui.add_enabled_ui(!running && !busy, |ui| {
                ui.horizontal(|ui| {
                    if draw_radio(
                        ui,
                        &p,
                        engine_new == "native",
                        &self.lv("Нативный движок (встроенный)", "Native engine (built-in)"),
                    ) {
                        engine_new = "native".into();
                    }
                    ui.add_space(18.0);
                    if draw_radio(
                        ui,
                        &p,
                        engine_new == "official",
                        &self.lv(
                            "Официальный модуль DPI-детектор",
                            "Official DPI detector module",
                        ),
                    ) {
                        engine_new = "official".into();
                    }
                });
            });
            ui.add_space(6.0);
            if engine_new == "official" {
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Официальный модуль Runnin4ik/dpi-detector (MIT) — отдельная программа: ZapretDeck скачивает её в %APPDATA%\\ZapretDeck\\dpidetector, открывает и удаляет; запуск проверок и настройки — в самом модуле.",
                        "The official Runnin4ik/dpi-detector module (MIT) is a separate program: ZapretDeck downloads it into %APPDATA%\\ZapretDeck\\dpidetector, opens and removes it; running checks and settings are handled by the module itself.",
                    ),
                );
                draw_separator(ui, &p, 10.0, 10.0);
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
                            true,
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
                            "Удаляются только файлы модуля в %APPDATA%\\ZapretDeck\\dpidetector. Файлы zapret и настройки ZapretDeck не затрагиваются.",
                            "Only module files in %APPDATA%\\ZapretDeck\\dpidetector are removed. zapret files and ZapretDeck settings are not touched.",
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
                    if draw_btn(ui, &p, &b_download, BtnKind::Primary, !busy && !running) {
                        *action = Some(Action::DpiInstallLatest);
                    }
                    ui.add_space(8.0);
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Загрузка с GitHub (Runnin4ik/dpi-detector) · проверка SHA-256 · папка %APPDATA%\\ZapretDeck\\dpidetector.",
                            "Download from GitHub (Runnin4ik/dpi-detector) · SHA-256 check · folder %APPDATA%\\ZapretDeck\\dpidetector.",
                        ),
                    );
                }
                if running || busy {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(self.lv(
                            "Смена движка недоступна, пока выполняется проверка или операция.",
                            "Engine switching is unavailable while a check or operation is running.",
                        ))
                        .size(TEXT_MUTED)
                        .color(p.warning),
                    );
                }
            } else {
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Встроенные проверки на Rust: без загрузки и внешних файлов. Таймауты, IPv6, прокси и подробный вывод настраиваются ниже.",
                    "Built-in Rust checks: no downloads or external files. Timeouts, IPv6, proxy and verbose output are configured below.",
                ),
            );
            if running || busy {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.lv(
                        "Смена движка недоступна, пока выполняется проверка или операция.",
                        "Engine switching is unavailable while a check or operation is running.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);
            let checks_hint = self.lv(
                "0 — сеть и система: внешние IP, системный DNS, запущенные обходы DPI/VPN.\n1 — доступность DNS: UDP/53, DoH, DoT и признаки подмены ответов.\n2 — домены: HTTP, TLS 1.2 и TLS 1.3; для своих доменов используется введённый список вместо встроенного.\n3 — TCP 16–20 KB: поиск обрывов соединения после передачи 16–20 KB данных.\n4 — белые SNI: подбор рабочих SNI для провайдеров с обнаруженными обрывами; может занять несколько минут.\n5 — Telegram: доступность дата-центров, скачивание (~31 MB) и загрузка (~10 MB); расходует трафик и может занять до минуты.",
                "0 — network and system: external IPs, system DNS, running DPI bypass/VPN tools.\n1 — DNS availability: UDP/53, DoH, DoT and signs of answer substitution.\n2 — domains: HTTP, TLS 1.2 and TLS 1.3; custom domains replace the built-in list.\n3 — TCP 16–20 KB: detects connection drops after 16–20 KB of data.\n4 — whitelist SNI: finds working SNI values for providers with detected drops; may take a few minutes.\n5 — Telegram: data-center reachability, download (~31 MB) and upload (~10 MB); uses traffic and may take up to a minute.",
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
                    if engine_native || self.settings.dpi_engine == "native" {
                        self.lv(
                            "По одному домену в строке. Свой список заменяет встроенный в проверке 2.",
                            "One domain per line. A custom list replaces the built-in one in check 2.",
                        )
                    } else {
                        self.lv(
                            "По одному домену в строке. Список передаётся официальному модулю; таймауты и IPv6 в этом режиме задаются его встроенной конфигурацией.",
                            "One domain per line. The list is passed to the official module; timeouts and IPv6 in this mode come from its built-in configuration.",
                        )
                    },
                );
            }
            ui.add_space(10.0);
            let has_tests = self
                .settings
                .dpi_tests
                .chars()
                .any(|c| ('0'..='5').contains(&c));
            let engine_sel = self.settings.dpi_engine.as_str();
            let operation_busy = self.dpi_busy
                || (self.busy && !self.dpi_running)
                || (self.shared.dpi_op_busy.load(Ordering::SeqCst) && !self.dpi_running);
            let stopping = running && self.dpi_cancel.load(Ordering::SeqCst);
            let start_enabled = !operation_busy
                && !running
                && !(engine_sel == "official" && !present)
                && has_tests;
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
                &self.lv(
                    "Ход проверки и процент выполнения показываются в нижней строке состояния. Кнопка «Остановить» прерывает проверку; результаты сохраняются до следующего запуска или очистки.",
                    "Check progress and percentage are shown in the bottom status bar. “Stop” interrupts the check; results remain until the next run or until cleared.",
                ),
            );
            }
        });
        if engine_new != engine && !running && !busy {
            self.settings.dpi_engine = engine_new.clone();
            self.dpi_clear_displayed_result();
            self.save_settings();
            self.dpi_select_saved_or_latest_history();
            self.push_dpi_log(&format!(
                "[DPI] DPI detector engine switched: {engine} -> {engine_new}"
            ));
            self.notify(
                NoticeKind::Info,
                self.lv(
                    &format!(
                        "Движок DPI-детектора переключён: {}.",
                        if engine_new == "native" {
                            "нативный"
                        } else {
                            "официальный модуль"
                        }
                    ),
                    &format!(
                        "DPI detector engine switched: {}.",
                        if engine_new == "native" {
                            "native"
                        } else {
                            "official module"
                        }
                    ),
                ),
            );
        }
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
        let engine_code = self.dpi_engine_code();
        let engine_is_official = engine_code == "official";
        let has_current = if engine_is_official {
            self.dpi_official_code.is_some() || self.dpi_official_report.is_some()
        } else {
            self.dpi_report.is_some()
        };
        let has_history_for_engine = self
            .dpi_history
            .iter()
            .any(|e| e.engine == engine_code);
        let has_results = has_current || has_history_for_engine;
        if !has_results {
            return;
        }
        let engine_label = if engine_code == "native" {
            self.lv("нативный движок", "native engine").to_string()
        } else {
            self.lv("официальный модуль", "official module").to_string()
        };
        let engine_short = if engine_code == "native" {
            self.lv("нативный", "native").to_string()
        } else {
            self.lv("официальный модуль", "official module").to_string()
        };
        let rows: Vec<DpiHistRow> = self
            .dpi_history
            .iter()
            .filter(|e| e.engine == engine_code)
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
                                "Поиск по дате, итогу или движку…",
                                "Search by date, verdict or engine…",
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
                                                "{} {} {} {}",
                                                row.date,
                                                row.started,
                                                row.verdict_text,
                                                engine_short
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
                let meta_engine = if meta.engine == "native" {
                    self.lv("нативный движок", "native engine")
                } else {
                    self.lv("официальный модуль", "official module")
                };
                let duration_text = dpi_duration_text(meta.duration_s);
                let tests_text = dpi_format_tests(&meta.tests);
                let started_text = dpi_long_started(&meta.started);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        &format!(
                            "Запуск: {} · {} · проверки {} · {}",
                            started_text, meta_engine, tests_text, duration_text
                        ),
                        &format!(
                            "Started: {} · {} · checks {} · {}",
                            started_text, meta_engine, tests_text, duration_text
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
        });

        // 2.4: recommendations with safe actions (native engine only).
        if !engine_is_official && has_current {
            self.dpi_fixes_ui(ui, action);
        }

        // Results blocks are a separate card below the recommendations so the
        // answer to "what to do" sits right under the verdict.
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            if has_current {
                let drag = self.settings.drag_scroll_by_mouse;
                dpi_results_panel(ui, &p, expanded, drag, |ui| {
                    self.dpi_result_blocks_ui(ui, &p, engine_is_official);
                });
                self.dpi_results_expanded = expanded;
            } else {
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
