//! Strategy finder page: tests, auto-selection and test result history.
//! Also owns test start/stop/clear helpers and result parsing refreshes.
use super::*;
use crate::{core, tray};
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};

impl App {
    pub(super) fn user_start_test(&mut self, mode: TestMode) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            self.modal = Some(Modal {
                title: self.lv("Тест стратегий", "Strategy test"),
                body: self.lv(
                    "Идёт тест стратегий. Дождитесь завершения или остановите тест.",
                    "A strategy test is running. Wait for it to finish or stop it first.",
                ),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        if !self.env.valid() {
            self.modal = Some(Modal {
                title: self.lv("Тест стратегий", "Strategy test"),
                body: self.lv(
                    "Файлы zapret не найдены рядом с программой (service.bat / bin).",
                    "zapret files were not found next to the program (service.bat / bin).",
                ),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        if !self.profile.has_tests {
            self.modal = Some(Modal {
                title: self.lv("Тест стратегий", "Strategy test"),
                body: self.lv(
                    "В этой версии zapret нет скрипта тестов (utils\\test zapret.ps1). Обновите zapret, чтобы запускать тесты и автоподбор стратегий.",
                    "This zapret version has no test script (utils\\test zapret.ps1). Update zapret to run tests and strategy auto-selection.",
                ),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        if !self.is_admin {
            self.modal = Some(Modal {
                title: self.lv("Тест стратегий", "Strategy test"),
                body: self.lv(
                    "Для теста нужны права администратора. Перезапустите программу без --noelevate.",
                    "Administrator rights are required for the test. Restart the program without --noelevate.",
                ),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        // A test started from the UI always stops the running bypass first and
        // restores it afterwards. Only the scheduled auto-select run installs
        // the best strategy automatically; the user decides after a manual run.
        spawn_test_job(
            self.env.clone(),
            self.tx.clone(),
            Arc::new(AtomicBool::new(false)),
            self.shared.clone(),
            mode,
            false,
        );
    }

    pub(super) fn results_dir(&self) -> PathBuf {
        self.env.utils().join("test results")
    }

    /// Rebuilds the history block from the report files. Parsed reports are
    /// cached by size + modification time, so reopening the tab only reads new
    /// or changed files.
    pub(super) fn refresh_results(&mut self) {
        let dir = self.results_dir();
        let files = core::list_result_files(&dir);
        let mut cache: HashMap<String, (u64, u64, core::TestReport)> = HashMap::new();
        let mut reports = Vec::new();
        for f in &files {
            let cached = self
                .results_cache
                .get(&f.name)
                .filter(|(len, mtime, _)| *len == f.len && *mtime == f.mtime)
                .map(|(_, _, r)| r.clone());
            let report = match cached {
                Some(r) => Some(r),
                None => core::parse_test_report(&dir.join(&f.name)),
            };
            if let Some(r) = report {
                if r.complete {
                    reports.push(r.clone());
                }
                cache.insert(f.name.clone(), (f.len, f.mtime, r));
            }
        }
        self.results_cache = cache;
        let journals = core::load_test_runs();
        self.test_runs = core::group_test_runs(&reports, &journals);
        self.results_scan = if !dir.is_dir() {
            ResultsScan::Missing
        } else if files.is_empty() {
            ResultsScan::Empty
        } else if reports.is_empty() {
            ResultsScan::NoReports
        } else {
            ResultsScan::Ok
        };
        self.results_gen = self.results_gen.wrapping_add(1);
    }

    /// Adds the files produced by the test that just finished to the journal,
    /// so a full test is later shown as one run even if the app is restarted.
    pub(super) fn record_test_run(&mut self, mode: TestMode) {
        let dir = self.results_dir();
        let new: Vec<String> = core::list_result_files(&dir)
            .into_iter()
            .map(|f| f.name)
            .filter(|name| !self.test_files_before.contains(name))
            .collect();
        let valid: Vec<String> = new
            .into_iter()
            .filter(|name| {
                core::parse_test_report(&dir.join(name))
                    .map(|r| r.complete)
                    .unwrap_or(false)
            })
            .collect();
        if valid.is_empty() {
            return;
        }
        let mode = match mode {
            TestMode::All => "all",
            TestMode::Standard => "standard",
            TestMode::Dpi => "dpi",
        };
        core::append_test_run(mode, &valid);
    }

    pub(super) fn open_clear_results(&mut self) {
        let dir = self.results_dir();
        let count = core::list_result_files(&dir).len();
        if count == 0 {
            self.modal = Some(Modal {
                title: self.lv("Результаты тестов", "Test results"),
                body: self.lv(
                    "В папке результатов нет файлов для удаления.",
                    "There are no result files to delete.",
                ),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
            return;
        }
        let body = format!(
            "{}\n\n{}\n\n{}",
            match self.settings.lang.as_str() {
                "ru" => format!("Будет удалено файлов: {count}."),
                _ => format!("Files to delete: {count}."),
            },
            dir.display(),
            self.lv(
                "Удаляются только отчёты test_results_*.txt и журнал прогонов. Уведомления не затрагиваются.",
                "Only test_results_*.txt reports and the run journal are removed. Notifications are kept.",
            ),
        );
        self.modal_check_warn = true;
        self.modal_check = Some((
            self.lv(
                "Переместить в корзину (можно восстановить)",
                "Move to Recycle Bin (can be restored)",
            ),
            true,
        ));
        self.modal = Some(Modal {
            title: self.lv("Очистить результаты тестов?", "Clear test results?"),
            body,
            cmds: vec![
                (self.lv("Очистить", "Clear"), ModalCmd::ClearResults),
                (self.lv("Отмена", "Cancel"), ModalCmd::Close),
            ],
        });
    }

    pub(super) fn clear_results(&mut self) {
        let recycle = self.modal_check.take().map(|(_, v)| v).unwrap_or(true);
        let dir = self.results_dir();
        match core::clear_test_results(&dir, recycle) {
            Ok(n) => {
                self.refresh_results();
                let text = match self.settings.lang.as_str() {
                    "ru" => format!("Удалено файлов результатов: {n}."),
                    _ => format!("Result files deleted: {n}."),
                };
                self.notify(NoticeKind::Success, text);
            }
            Err(e) => {
                self.refresh_results();
                let text = match self.settings.lang.as_str() {
                    "ru" => format!(
                        "Не удалось удалить результаты тестов: {e}. Некоторые файлы могли остаться."
                    ),
                    _ => format!("Could not delete the test results: {e}. Some files may remain."),
                };
                self.notify(NoticeKind::Error, text);
            }
        }
    }

    pub(super) fn stop_test(&mut self) {
        let handle = self.shared.cancel.lock().unwrap().clone();
        let already_stopping = handle
            .as_ref()
            .map(|c| c.load(Ordering::SeqCst))
            .unwrap_or(false);
        if let Some(c) = handle {
            c.store(true, Ordering::SeqCst);
        }
        // After the cancellation the worker restores the pre-test bypass; a
        // second click must not kill the strategy it is starting.
        if !already_stopping {
            for image in ["winws.exe", "winws2.exe"] {
                let _ = std::process::Command::new("taskkill")
                    .args(["/IM", image, "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .creation_flags(0x0800_0000)
                    .status();
            }
        }
        let msg = self.lv("[TEST] Остановка теста…", "[TEST] Stopping the test…");
        self.push_zapret_log(&msg);
    }

    pub(super) fn finder_panel(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let title = self.lv("Подбор стратегии", "Strategy finder");
        egui::Frame::none()
            .inner_margin(Margin {
                left: 24.0,
                right: 24.0,
                top: 12.0,
                bottom: 8.0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui, Tab::Finder, &title);
            });
        // Page scroll bar: the app's standard scrollbar style.
        let mut finder_area = egui::ScrollArea::vertical()
            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
            .id_salt("finder_scroll")
            .auto_shrink([false, false]);
        if let Some(offset) = self.nav_pending_offset.take() {
            finder_area = finder_area.vertical_scroll_offset(offset);
        }
        let scroll = finder_area.show(ui, |ui| {
                let outer_top = ui.cursor().top();
                egui::Frame::none()
                    .inner_margin(Margin::same(24.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.finder_body(ui, outer_top);
                    });
            });
        let scrollable = scroll.content_size.y > scroll.inner_rect.height() + 1.0;
        let max_offset = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
        let at_bottom = scrollable && scroll.state.offset.y >= max_offset - 2.0;
        let mut nav_jump_pending = false;
        if let Some(key) = self.nav_scroll_pending_key.take() {
            if let Some((_, y)) = self.nav_anchors.iter().find(|(k, _)| *k == key) {
                let target = (scroll.state.offset.y
                    + (*y - (scroll.inner_rect.top() + 14.0)))
                    .clamp(0.0, max_offset);
                self.nav_pending_offset = Some(target);
                self.nav_active = key;
                self.nav_pinned_key = Some(key);
                nav_jump_pending = true;
                if tray::main_window_visible() {
                    ui.ctx().request_repaint();
                }
            }
        }
        self.finish_nav_spy(
            scroll.state.offset.y,
            scroll.inner_rect.top(),
            at_bottom,
            scrollable,
        );
        if nav_jump_pending {
            self.nav_skip_spy = true;
        }
        // Marks on the page scrollbar appear only in the expanded log view
        // (there is no inner scrollbar then); they get hover tooltips too.
        if !self.finder_marks.is_empty()
            && scroll.content_size.y > scroll.inner_rect.height() + 1.0
        {
            let track = scroll.inner_rect;
            let x0 = track.right() + ui.spacing().scroll.bar_inner_margin;
            let x1 = x0 + ui.spacing().scroll.bar_width;
            let painter = ui.painter();
            let mut hover_marks: Vec<(egui::Rect, &str)> = Vec::new();
            for mark in &self.finder_marks {
                let yy = track.top() + (mark.y / scroll.content_size.y) * track.height();
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x0, yy - 1.0),
                        egui::pos2(x1, yy + 1.0),
                    ),
                    1.0,
                    p.accent.gamma_multiply(0.8),
                );
                let hit = egui::Rect::from_min_max(
                    egui::pos2(x0 - 10.0, yy - 5.0),
                    egui::pos2(x1, yy + 5.0),
                )
                .intersect(ui.clip_rect());
                hover_marks.push((hit, mark.tip.as_str()));
            }
            show_marks_tooltip(ui, &hover_marks, "finder_outer_mark");
        }
    }

    pub(super) fn finder_body(&mut self, ui: &mut egui::Ui, outer_top: f32) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;
        let mut outer_marks: Vec<FinderMark> = Vec::new();

        let testing = self.busy_kind == BusyKind::Test;
        let busy = self.busy;

        let mut auto = self.settings.auto_select;
        let mut hours = self.settings.auto_select_hours;

        let t_tests = self.lv("Тесты стратегий", "Strategy tests");
        let t_auto = self.lv("Автоподбор стратегий", "Strategy auto-selection");
        let t_auto_cat = self.lv("Автоподбор стратегий", "Strategy auto-selection");
        let auto_hint = self.lv(
            "Запускает тест стратегий по расписанию и автоматически переключает на рекомендованную стратегию.",
            "Runs the strategy test on schedule and automatically switches to the recommended strategy.",
        );
        let auto_tray_note = self.lv(
            "Включение автоподбора стратегий также включает «Сворачивать в трей при закрытии», чтобы подбор работал в фоне.",
            "Turning on strategy auto-selection also turns on “Minimize to tray on close” so it keeps running in the background.",
        );
        let auto_offline_warn = self.lv(
            "Работает, только пока приложение запущено (открыто или в трее). При полном выходе автоподбор стратегий остановится; после перезагрузки Windows — только при включённом «Запускать вместе с Windows».",
            "Works only while the app is running (open or in the tray). A full exit stops strategy auto-selection; after a Windows restart it works only with “Start with Windows” enabled.",
        );
        let auto_hint_full = format!("{}\n\n{}", auto_tray_note, auto_offline_warn);
        let t_schedule = self.lv("Расписание подбора", "Auto-selection schedule");
        let l_next = self.lv("Следующий автоподбор стратегий:", "Next strategy auto-selection:");
        let t_run = self.lv("Запуск теста", "Run test");
        let run_hint = self.lv(
            "Запускает оба теста (HTTP и DPI) и показывает наиболее подходящие стратегии. Можно запустить тесты по отдельности: HTTP-тест (HTTP/ping) или DPI-тест (проверка TCP 16–20 KB).",
            "Runs both tests (HTTP and DPI) and shows the most suitable strategies. The tests can also be run separately: HTTP test (HTTP/ping) or DPI test (TCP 16–20 KB check).",
        );
        let third_party_test_note = self.lv(
            "Запуск и тестирование стратегий не из репозитория zapret не гарантируются.",
            "Launching and testing strategies not from the zapret repository are not guaranteed.",
        );
        let b_run = self.lv("Общий тест", "Full test");
        let b_std = self.lv("HTTP-тест", "HTTP test");
        let b_dpi = self.lv("DPI-тест", "DPI test");
        let b_stop = self.lv("Остановить тест", "Stop test");
        let t_results = self.lv("Результаты тестов", "Test results");
        let results_hint = self.lv(
            "«Объединено по времени» — файлы HTTP- и DPI-тестов не связаны журналом приложения (например, тест запускали вне программы). Они объединены по близкому времени старта и совпадению набора стратегий. HTTP/DPI — доля успешных проверок; «Итог» — среднее по двум тестам (для одиночного теста — его доля); если стратегия не запустилась в одном из тестов общего прогона, доля этого теста считается нулевой.",
            "«Merged by time» means the HTTP and DPI files are not linked by the app journal (for example, the test was started outside the app). They are combined by close start time and a matching strategy set. HTTP/DPI is the share of successful checks; Total is the average of both tests (or the only test's share for a single-suite test); if a strategy failed to run in one of the full-test suites, that suite's share counts as 0%.",
        );
        let b_open_results = self.lv("Открыть папку", "Open folder");
        let b_clear_results = self.lv("Очистить", "Clear");
        let b_expand_results = self.lv("Развернуть", "Expand");
        let b_collapse_results = self.lv("Свернуть", "Collapse");
        let best_label = self.lv("Лучшая стратегия", "Best strategy");
        let running_label = self.lv("Идёт тест стратегий", "Running strategy tests");
        let full_test_label = self.lv("Общий тест (HTTP + DPI)", "Full test (HTTP + DPI)");
        let of_label = self.lv("из", "of");
        let total_label = self.lv("Итог", "Total");
        let merged_note = self.lv("объединено по времени", "merged by time");
        let empty_dir = self.lv(
            "В папке `utils\\test results` пока нет файлов результатов.",
            "There are no result files in `utils\\test results` yet.",
        );
        let missing_dir = self.lv(
            "Папка результатов не найдена: `utils\\test results`.",
            "Results folder not found: `utils\\test results`.",
        );
        let no_reports = self.lv(
            "Файлы результатов не найдены или ещё не завершены.",
            "Result files were not found or are not finished yet.",
        );
        let hours_short = self.lv("ч", "h");

        let next_run = if self.settings.auto_select {
            let t = *self.shared.next_run.lock().unwrap();
            let left = t.saturating_duration_since(Instant::now());
            format!(
                "{:02}:{:02}:{:02}",
                left.as_secs() / 3600,
                (left.as_secs() % 3600) / 60,
                left.as_secs() % 60
            )
        } else {
            if ru {
                "не запланировано".to_string()
            } else {
                "not scheduled".to_string()
            }
        };

        // A line that is not text but a full-width divider. NUL never appears
        // in report text, so it cannot collide with a real analytics line.
        const RESULT_SEP: &str = "\u{0}";
        let mut lines: Vec<(String, Color32)> = Vec::new();
        // Indices into `lines` where each test run starts. Used to paint marks
        // on the scroll bar so the beginning of every run is visible at a
        // glance.
        let mut run_starts: Vec<usize> = Vec::new();
        // One hover tooltip per run, in the same order as `run_starts`.
        let mut run_tips: Vec<String> = Vec::new();
        let console_dim = c(0x9C, 0xA5, 0xB2);
        let console_sep = c(0x4A, 0x4F, 0x5A);
        let console_accent = c(0x93, 0xA0, 0xFF);
        let console_best = c(0x7F, 0xD4, 0x8A);
        if testing {
            lines.push((running_label.clone(), console_accent));
        }
        if self.test_runs.is_empty() && !testing {
            let msg = match self.results_scan {
                ResultsScan::Missing => missing_dir.clone(),
                ResultsScan::Empty => empty_dir.clone(),
                ResultsScan::NoReports => no_reports.clone(),
                ResultsScan::Ok => empty_dir.clone(),
            };
            lines.push((msg, console_dim));
        } else {
            for (idx, run) in self.test_runs.iter().enumerate() {
                if idx > 0 {
                    lines.push((RESULT_SEP.to_string(), console_sep));
                }
                run_starts.push(lines.len());
                let kind = match run.kind {
                    core::RunKind::All => full_test_label.as_str(),
                    core::RunKind::Standard => b_std.as_str(),
                    core::RunKind::Dpi => b_dpi.as_str(),
                };
                let counts = if run.total > 0 {
                    format!(" · {} {} {}", run.tested, of_label, run.total)
                } else {
                    String::new()
                };
                let merged = if run.merged_by_time {
                    format!(" · {}", merged_note)
                } else {
                    String::new()
                };
                let best = run
                    .strategies
                    .first()
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "—".to_string());
                let suites = match (run.http_counts, run.dpi_counts) {
                    (Some((ht, htotal)), Some((dt, dtotal))) => format!(
                        "\nHTTP: {} {} {} · DPI: {} {} {}",
                        ht, of_label, htotal, dt, of_label, dtotal
                    ),
                    _ => String::new(),
                };
                run_tips.push(format!(
                    "{}\n{}{}{}\n{}: {}",
                    run.started, kind, counts, suites, best_label, best
                ));
                lines.push((
                    format!("{} · {}{}{}", run.started, kind, counts, merged),
                    console_accent,
                ));
                lines.push((format!("{}: {}", best_label, best), console_best));
                lines.push((String::new(), p.console_text));
                for s in &run.strategies {
                    let t1 = if s.has_t1 {
                        format!("{:.0}%", s.t1)
                    } else {
                        "—".to_string()
                    };
                    let t2 = if s.has_t2 {
                        format!("{:.0}%", s.t2)
                    } else {
                        "—".to_string()
                    };
                    lines.push((s.name.clone(), p.console_text));
                    lines.push((
                        format!("HTTP {} | DPI {} | {} {:.0}%", t1, t2, total_label, s.total),
                        p.console_text,
                    ));
                    if let Some(detail) = &s.std_detail {
                        lines.push((format!("  HTTP: {detail}"), console_dim));
                    }
                    if let Some(detail) = &s.dpi_detail {
                        lines.push((format!("  DPI:  {detail}"), console_dim));
                    }
                    lines.push((String::new(), p.console_text));
                }
            }
        }
        let has_files = matches!(
            self.results_scan,
            ResultsScan::Ok | ResultsScan::NoReports
        );
        let mut results_hint_clicked = false;
        let mut results_expanded = self.results_expanded;

        self.nav_anchors.clear();
        self.nav_anchor(ui, "finder_auto");

        // Auto-selection is at the very top of the tab.
        draw_category(ui, &p, &t_auto_cat);
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                let _ = draw_toggle(ui, &p, &mut auto, &t_auto);
                ui.add_space(4.0);
                if draw_hint(ui, &p, &auto_hint_full) {
                    hint_popup = Some(auto_hint_full.clone());
                }
            });
            ui.add_space(6.0);
            draw_muted(ui, &p, &auto_hint);
            ui.add_space(14.0);
            draw_card_title(ui, &p, &t_schedule);
            egui::ComboBox::from_id_salt("auto_select_hours")
                .width(220.0)
                .selected_text(format!("{hours} {hours_short}"))
                .show_ui(ui, |ui| {
                    for h in [1u32, 3, 6, 12, 24] {
                        ui.selectable_value(
                            &mut hours,
                            h,
                            format!("{h} {hours_short}"),
                        );
                    }
                });
            ui.add_space(8.0);
            draw_kv(ui, &p, &l_next, &next_run, None, None, None);
        });

        self.nav_anchor(ui, "finder_tests");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_tests);
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &t_run);
            draw_muted(ui, &p, &run_hint);
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(third_party_test_note.as_str())
                        .size(TEXT_MUTED)
                        .color(p.warning),
                )
                .wrap(),
            );
            ui.add_space(12.0);
            // One adaptive row: all four buttons share the available width
            // equally and stay horizontal at any window size.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let gap = ui.spacing().item_spacing.x;
                let w = ((ui.available_width() - gap * 3.0) / 4.0).max(80.0);
                if draw_btn_w(ui, &p, &b_run, BtnKind::Primary, w, !busy && !testing) {
                    action = Some(Action::TestAll);
                }
                if draw_btn_w(ui, &p, &b_std, BtnKind::Normal, w, !busy && !testing) {
                    action = Some(Action::TestStandard);
                }
                if draw_btn_w(ui, &p, &b_dpi, BtnKind::Normal, w, !busy && !testing) {
                    action = Some(Action::TestDpi);
                }
                // Always visible; only clickable while a test is running.
                if draw_btn_w(ui, &p, &b_stop, BtnKind::Danger, w, testing) {
                    action = Some(Action::StopTest);
                }
            });
            if testing {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(running_label.as_str())
                            .font(font_semi(TEXT_BODY))
                            .color(p.accent),
                    );
                });
            }
            draw_separator(ui, &p, 16.0, 16.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_results.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &results_hint) {
                    results_hint_clicked = true;
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if draw_btn(ui, &p, &b_open_results, BtnKind::Normal, true) {
                    action = Some(Action::OpenResultsFolder);
                }
                ui.add_space(10.0);
                if draw_btn(ui, &p, &b_clear_results, BtnKind::Danger, has_files && !busy) {
                    action = Some(Action::ClearResults);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if results_expanded {
                        &b_collapse_results
                    } else {
                        &b_expand_results
                    };
                    if draw_btn(ui, &p, label, BtnKind::Normal, true) {
                        results_expanded = !results_expanded;
                    }
                });
            });
            ui.add_space(10.0);
            egui::Frame::none()
                .fill(p.console_bg)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::same(6.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if results_expanded {
                        // Expanded: no inner ScrollArea, the page scrolls.
                        for (line_idx, (text, color)) in lines.iter().enumerate() {
                            if let Some(ri) = run_starts.iter().position(|&s| s == line_idx) {
                                outer_marks.push(FinderMark {
                                    y: ui.cursor().top() - outer_top,
                                    tip: run_tips[ri].clone(),
                                });
                            }
                            if text == RESULT_SEP {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 10.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().hline(
                                    rect.x_range(),
                                    rect.center().y,
                                    egui::Stroke::new(1.0_f32, *color),
                                );
                                continue;
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .font(font_mono(TEXT_MONO))
                                        .color(*color),
                                )
                                .wrap(),
                            );
                        }
                    } else {
                        // Predict the dedicated right-hand scroll band before
                        // the ScrollArea runs, so wheel input can be withheld
                        // from the log when the pointer is outside the band.
                        let log_origin = ui.cursor().min;
                        let log_w = ui.available_width();
                        let zone_rect = egui::Rect::from_min_size(
                            egui::pos2(
                                log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                                log_origin.y,
                            ),
                            egui::vec2(RESULTS_SCROLL_ZONE_W, RESULTS_LOG_HEIGHT),
                        );
                        // Wide tinted band, behind the log text: long lines may
                        // wrap into its left part, while the narrow right
                        // column holds the scrollbar and marks.
                        ui.painter().rect_filled(
                            zone_rect,
                            Rounding::same(6.0),
                            console_scroll_track(),
                        );
                        let zone_divider = Color32::from_rgba_unmultiplied(0x93, 0xA0, 0xFF, 46);
                        ui.painter().line_segment(
                            [
                                egui::pos2(zone_rect.left() + 0.5, zone_rect.top() + 5.0),
                                egui::pos2(zone_rect.left() + 0.5, zone_rect.bottom() - 5.0),
                            ],
                            Stroke::new(1.0_f32, zone_divider),
                        );
                        let pointer_in_zone = ui.ctx().pointer_latest_pos().map_or(false, |pos| {
                            zone_rect.contains(pos) && ui.clip_rect().contains(pos)
                        });
                        // ScrollArea consumes the global wheel delta whenever
                        // the pointer is over its rect. Take the delta away
                        // while the pointer is outside the band so the wheel
                        // scrolls the page instead; restore it right after for
                        // the outer page ScrollArea.
                        let held_scroll = if pointer_in_zone {
                            None
                        } else {
                            Some(ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)))
                        };
                        let base_style = ui.style().clone();
                        // Text may use the left part of the band, but never
                        // the right column with the scrollbar and marks.
                        let content_w = (log_w - RESULTS_SCROLL_COL_W).max(1.0);
                        let mut mark_ys: Vec<f32> = Vec::new();
                        let results_scroll = ui.scope(|ui| {
                            style_scroll_rail(ui, &p);
                            egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                                .id_salt(("test_results_scroll", self.results_gen))
                                .max_height(RESULTS_LOG_HEIGHT)
                                // Keep the previous fixed log height even when
                                // the block sits low in the page viewport.
                                .min_scrolled_height(RESULTS_LOG_HEIGHT)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_style(base_style.clone());
                                    // Keep the scrollbar/marks column clear
                                    // even when the scrollbar is hidden.
                                    ui.set_max_width(content_w);
                                    let content_top = ui.cursor().top();
                                    for (line_idx, (text, color)) in lines.iter().enumerate() {
                                        if run_starts.contains(&line_idx) {
                                            mark_ys.push(ui.cursor().top() - content_top);
                                        }
                                        if text == RESULT_SEP {
                                            let (rect, _) = ui.allocate_exact_size(
                                                egui::vec2(ui.available_width(), 10.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().hline(
                                                rect.x_range(),
                                                rect.center().y,
                                                egui::Stroke::new(1.0_f32, *color),
                                            );
                                            continue;
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(text)
                                                    .font(font_mono(TEXT_MONO))
                                                    .color(*color),
                                            )
                                            .wrap(),
                                        );
                                    }
                                })
                        })
                        .inner;
                        if let Some(delta) = held_scroll {
                            ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                        }
                        let scrollable = results_scroll.content_size.y
                            > results_scroll.inner_rect.height() + 1.0;
                        if scrollable {
                            let content_rect = results_scroll.inner_rect;
                            let visible_track = egui::Rect::from_min_max(
                                egui::pos2(content_rect.right(), content_rect.top()),
                                egui::pos2(
                                    content_rect.right() + RESULTS_SCROLL_COL_W,
                                    content_rect.bottom(),
                                ),
                            )
                            .intersect(ui.clip_rect());
                            if visible_track.is_positive() {
                                // Tick marks in the scrollbar column, one per
                                // run. The position follows the same
                                // content-to-track mapping egui uses for the
                                // scroll handle.
                                let x0 = content_rect.right() + RESULTS_SCROLL_PAD;
                                let x1 = x0 + RESULTS_SCROLL_BAR_W;
                                let painter = ui.painter();
                                let mut hover_marks: Vec<(egui::Rect, &str)> = Vec::new();
                                for (ri, y) in mark_ys.iter().enumerate() {
                                    let yy = content_rect.top()
                                        + (y / results_scroll.content_size.y)
                                            * content_rect.height();
                                    painter.rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(x0, yy - 1.0),
                                            egui::pos2(x1, yy + 1.0),
                                        ),
                                        1.0,
                                        p.accent.gamma_multiply(0.8),
                                    );
                                    let hit = egui::Rect::from_min_max(
                                        egui::pos2(content_rect.right() - 2.0, yy - 5.0),
                                        egui::pos2(
                                            content_rect.right() + RESULTS_SCROLL_COL_W,
                                            yy + 5.0,
                                        ),
                                    )
                                    .intersect(ui.clip_rect());
                                    hover_marks.push((hit, run_tips[ri].as_str()));
                                }
                                show_marks_tooltip(ui, &hover_marks, "finder_inner_mark");
                            }
                        }
                    }
                });
        });

        self.results_expanded = results_expanded;

        if results_hint_clicked {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body: results_hint.clone(),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }

        if auto != self.settings.auto_select {
            self.settings.auto_select = auto;
            let tray_was = self.settings.close_to_tray;
            if auto {
                // Auto-selection runs in the background, so the app must stay
                // in the tray when the window is closed.
                self.settings.close_to_tray = true;
                self.settings.close_ask_done = true;
            }
            self.shared.auto_enabled.store(auto, Ordering::SeqCst);
            let secs = self.settings.auto_select_hours.max(1) as u64 * 3600;
            *self.shared.next_run.lock().unwrap() =
                Instant::now() + Duration::from_secs(secs);
            self.save_settings();
            if auto && !tray_was {
                let tray_label = self.lv(
                    "Сворачивать в трей при закрытии",
                    "Minimize to tray on close",
                );
                self.notify_toggle(&tray_label, true);
            }
            self.notify_toggle(&t_auto, auto);
        }
        if hours != self.settings.auto_select_hours {
            self.settings.auto_select_hours = hours;
            let secs = hours.max(1) as u64 * 3600;
            self.shared.auto_secs.store(secs, Ordering::SeqCst);
            if self.settings.auto_select {
                *self.shared.next_run.lock().unwrap() =
                    Instant::now() + Duration::from_secs(secs);
            }
            self.save_settings();
        }
        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }
        self.finder_marks = outer_marks;
        if let Some(a) = action {
            self.apply_action(a);
        }
    }

}
