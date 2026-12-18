//! Log cards and log cache management shared by zapret, Telegram, DPI and application journals.
use super::*;
use crate::core;
use eframe::egui;
use egui::{Color32, Rounding, Stroke};

impl App {
    /// Separate Telegram-proxy log card (shown in the Telegram-proxy tab).
    /// It mirrors the visual style of the main application log card.
    pub(super) fn tgproxy_log_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        hint_popup: &mut Option<String>,
        action: &mut Option<Action>,
    ) {
        let ru = self.settings.lang == "ru";
        let mut expanded = self.tg_log_expanded;
        let t_title = self.lv("Журнал Telegram-прокси", "Telegram proxy log");
        let b_expand = self.lv("Развернуть", "Expand");
        let b_collapse = self.lv("Свернуть", "Collapse");
        draw_card_title(ui, p, &t_title);
        let mut log_to_file = self.settings.tgproxy_log_to_file;
        let t_save_disk = self.lv(
            "Сохранять журнал Telegram-прокси на диск",
            "Save Telegram proxy log to disk",
        );
        let log_hint = self.lv(
            "Журнал менеджера хранит события нативного движка и действия ZapretDeck с Telegram-прокси. На диск пишутся файлы logs\\tgproxy.log с ротацией: до 3 файлов по 2 MB. Подробный журнал официального клиента создаётся самим клиентом в его папке TgWsProxy_data\\proxy.log; переключатель записи на диск на него не влияет.",
            "The manager log stores native engine events and ZapretDeck actions for the Telegram proxy. On disk, logs\\tgproxy.log is rotated up to 3 files of 2 MB each. The official client's detailed proxy.log is written by the client itself into its TgWsProxy_data folder; the disk toggle does not affect it.",
        );
        let disk_note = if log_to_file {
            self.lv(
                "Файл: %APPDATA%\\ZapretDeck\\logs\\tgproxy.log — до 3 файлов по 2 MB. Новые записи журнала менеджера сохраняются автоматически.",
                "File: %APPDATA%\\ZapretDeck\\logs\\tgproxy.log — up to 3 files of 2 MB each. New manager log entries are saved automatically.",
            )
        } else {
            self.lv(
                "Новые записи журнала менеджера не сохраняются на диск. Ранее сохранённые файлы остаются до нажатия «Очистить».",
                "New manager log entries are not saved to disk. Previously saved files remain until you press “Clear”.",
            )
        };
        ui.horizontal(|ui| {
            let _ = draw_toggle(ui, p, &mut log_to_file, &t_save_disk);
            ui.add_space(4.0);
            if draw_hint(ui, p, &log_hint) {
                *hint_popup = Some(log_hint.clone());
            }
        });
        ui.add_space(6.0);
        draw_muted(ui, p, &disk_note);
        if log_to_file != self.settings.tgproxy_log_to_file {
            self.settings.tgproxy_log_to_file = log_to_file;
            self.save_settings();
            nativeproxy::set_file_logging(log_to_file);
            self.notify_toggle(&t_save_disk, log_to_file);
        }
        if !expanded {
            ui.add_space(10.0);
            if draw_log_toggle_button(ui, p, &b_expand) {
                self.tg_log_expanded = true;
            }
            return;
        }
        let mut show_raw = self.tg_log_show_raw;
        let mut legend_open = self.tg_log_legend_open;
        let source_official = self.settings.tgproxy_engine == "official";
        if source_official && self.tg_present {
            let now = ui.ctx().input(|i| i.time);
            if now >= self.tg_official_log_refresh_at {
                self.tg_official_log_refresh_at = now + 1.5;
                let new_log: Vec<LogEntry> = tgproxy::read_official_log_tail(1500)
                    .iter()
                    .map(|line| LogEntry::from_proxy_line(line))
                    .collect();
                let changed = new_log.len() != self.tg_official_log.len()
                    || new_log.first().map(|e| e.plain_line())
                        != self.tg_official_log.first().map(|e| e.plain_line())
                    || new_log.last().map(|e| e.plain_line())
                        != self.tg_official_log.last().map(|e| e.plain_line());
                self.tg_official_log = new_log;
                if changed {
                    self.tg_official_log_gen =
                        self.tg_official_log_gen.wrapping_add(1);
                }
            }
            if tray::main_window_visible() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(1500));
            }
        }
        let official_source_note = self.lv(
            "Подробный журнал создаётся официальным клиентом tg-ws-proxy в %APPDATA%\\ZapretDeck\\tgws\\TgWsProxy_data\\proxy.log. Переключатель записи на диск управляет только журналом менеджера и нативного движка.",
            "The detailed log is written by the official tg-ws-proxy client to %APPDATA%\\ZapretDeck\\tgws\\TgWsProxy_data\\proxy.log. The disk toggle controls only the manager and native engine log.",
        );
        let b_events = self.lv("События", "Events");
        let b_raw = self.lv("Весь вывод", "All output");
        let b_folder = self.lv("Открыть папку", "Open folder");
        let b_clear = self.lv("Очистить", "Clear");
        let empty_events = if source_official && !self.tg_present {
            self.lv(
                "Официальный клиент не установлен.",
                "The official client is not installed.",
            )
        } else {
            self.lv("Событий пока нет.", "No events yet.")
        };
        let empty_raw = self.lv("Журнал пуст.", "The log is empty.");

        ui.add_space(10.0);
        draw_separator(ui, p, 12.0, 12.0);
        if source_official {
            ui.add_space(4.0);
            draw_muted(ui, p, &official_source_note);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if draw_radio(ui, p, !show_raw, &b_events) {
                show_raw = false;
            }
            ui.add_space(16.0);
            if draw_radio(ui, p, show_raw, &b_raw) {
                show_raw = true;
            }
        });
        ui.add_space(10.0);
        let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if draw_btn_w(ui, p, &b_folder, BtnKind::Normal, w, true) {
                *action = Some(Action::OpenTgProxyLogFolder);
            }
            if draw_btn_w(ui, p, &b_clear, BtnKind::Normal, w, true) {
                *action = Some(Action::ClearTgProxyLog);
            }
        });
        ui.add_space(10.0);
        let t_legend = self.lv("Легенда журнала", "Log legend");
        let _ = draw_toggle(ui, p, &mut legend_open, &t_legend);
        if legend_open {
            ui.add_space(6.0);
            log_legend_ui(ui, p, ru, LogLegendKind::TgProxy);
        }
        ui.add_space(10.0);
        const LOG_VIEW_H: f32 = 360.0;
        let official_source = source_official;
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
                ui.painter().rect_filled(
                    zone_rect,
                    Rounding::same(6.0),
                    console_scroll_track(),
                );
                let zone_divider =
                    Color32::from_rgba_unmultiplied(0x93, 0xA0, 0xFF, 46);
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
                let held_scroll = if pointer_in_zone {
                    None
                } else {
                    Some(ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)))
                };
                let base_style = ui.style().clone();
                let content_w = (log_w - RESULTS_SCROLL_COL_W).max(1.0);
                let max_w = (content_w - 4.0).max(120.0);
                self.ensure_tg_log_cache(
                    ui,
                    official_source,
                    show_raw,
                    ru,
                    p,
                    content_w,
                );
                let offsets = self.tg_log_vcache.offsets.clone();
                let row_entries = self.tg_log_vcache.row_entries.clone();
                let day_marks = self.tg_log_vcache.day_marks.clone();
                let total_h = self.tg_log_vcache.total_h;
                let n = self.tg_log_vcache.row_count();
                let entries: &[LogEntry] = if official_source {
                    &self.tg_official_log
                } else {
                    &self.tg_log
                };
                let start = entries.len().saturating_sub(1500);
                let scroll_id = if official_source {
                    "tgproxy_official_log_scroll"
                } else {
                    "tgproxy_manager_log_scroll"
                };
                let log_scroll = ui
                    .scope(|ui| {
                        style_scroll_rail(ui, &p);
                        egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                            .id_salt(scroll_id)
                            .max_height(LOG_VIEW_H)
                            .min_scrolled_height(LOG_VIEW_H)
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show_viewport(ui, |ui, viewport| {
                                ui.set_style(base_style.clone());
                                ui.set_max_width(content_w);
                                if n == 0 {
                                    draw_muted(
                                        ui,
                                        p,
                                        if show_raw { &empty_raw } else { &empty_events },
                                    );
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
                                    for i in first..last {
                                        if let Some(&rel) = row_entries.get(i) {
                                            if let Some(entry) =
                                                entries.get(start + rel as usize)
                                            {
                                                if let Some(job) = build_log_job(
                                                    entry, show_raw, ru, p, max_w,
                                                ) {
                                                    paint_log_row(
                                                        ui,
                                                        job,
                                                        p.console_text,
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    if last < n {
                                        ui.add_space((total_h - offsets[last]).max(0.0));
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
                        egui::pos2(content_rect.right(), content_rect.top()),
                        egui::pos2(
                            content_rect.right() + RESULTS_SCROLL_COL_W,
                            content_rect.bottom(),
                        ),
                    )
                    .intersect(ui.clip_rect());
                    if visible_track.is_positive() {
                        let x0 = content_rect.right() + RESULTS_SCROLL_PAD;
                        let x1 = x0 + RESULTS_SCROLL_BAR_W;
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
                            hover_marks.push((hit, mark.1.as_str()));
                        }
                        show_marks_tooltip(ui, &hover_marks, "tgproxy_log_day_mark");
                    }
                }
            });
        ui.add_space(10.0);
        if draw_log_toggle_button(ui, p, &b_collapse) {
            expanded = false;
        }
        self.tg_log_expanded = expanded;
        if show_raw != self.tg_log_show_raw {
            self.tg_log_show_raw = show_raw;
        }
        if legend_open != self.tg_log_legend_open {
            self.tg_log_legend_open = legend_open;
        }
    }

    /// Compact log card rendered inside Settings (between Updates and Reset).
    pub(super) fn log_card(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        kind: LogCardKind,
        log_to_file: &mut bool,
        show_raw: &mut bool,
        expanded: &mut bool,
        legend_open: &mut bool,
        hint_popup: &mut Option<String>,
        action: &mut Option<Action>,
    ) {
        let ru = self.settings.lang == "ru";
        let is_zapret = kind == LogCardKind::Zapret;
        let t_title = if is_zapret {
            self.lv("Журнал zapret", "zapret log")
        } else {
            self.lv("Журнал приложения", "Application log")
        };
        let b_expand = self.lv("Развернуть", "Expand");
        let b_collapse = self.lv("Свернуть", "Collapse");
        draw_card_title(ui, p, &t_title);
        let t_save_disk = if is_zapret {
            self.lv(
                "Сохранять журнал zapret на диск",
                "Save zapret log to disk",
            )
        } else {
            self.lv(
                "Сохранять журнал приложения на диск",
                "Save application log to disk",
            )
        };
        let log_hint = if is_zapret {
            self.lv(
                "Журнал хранит только события zapret: запуск и остановку стратегий, службу Windows, сырой вывод service.bat и winws, тесты стратегий, обновление/переустановку/откат zapret, целостность файлов, скрытие WinDivert и обновление списков IPSet/hosts. На диск пишутся файлы logs\\zapret.log с ротацией: до 3 файлов по 2 MB. «Очистить» удаляет записи и файлы журнала на диске.",
                "This log stores zapret events only: strategy start/stop, the Windows service, raw service.bat and winws output, strategy tests, zapret update/reinstall/rollback, file integrity, WinDivert hiding and IPSet/hosts list updates. On disk, logs\\zapret.log is rotated up to 3 files of 2 MB each. “Clear” removes entries and the log files on disk.",
            )
        } else {
            self.lv(
                "Журнал хранит только события приложения: запуск и закрытие, работу с окном и треем, смену языка/темы/масштаба, настройки приложения, уведомления и работу редактора пользовательских списков. На диск пишутся файлы logs\\app.log с ротацией: до 3 файлов по 2 MB. «Очистить» удаляет записи и файлы журнала на диске.",
                "This log stores application events only: startup and exit, window and tray actions, language/theme/scale changes, app settings, notifications and user-list editor actions. On disk, logs\\app.log is rotated up to 3 files of 2 MB each. “Clear” removes entries and the log files on disk.",
            )
        };
        let file_name = if is_zapret { "zapret.log" } else { "app.log" };
        let disk_note = if *log_to_file {
            if ru {
                format!(
                    "Файлы: %APPDATA%\\ZapretDeck\\logs\\{file_name} — до 3 файлов по 2 MB. Новые записи сохраняются автоматически."
                )
            } else {
                format!(
                    "Files: %APPDATA%\\ZapretDeck\\logs\\{file_name} — up to 3 files of 2 MB each. New entries are saved automatically."
                )
            }
        } else {
            self.lv(
                "Новые записи не сохраняются на диск. Ранее сохранённые файлы журнала остаются до нажатия «Очистить».",
                "New entries are not saved to disk. Previously saved log files remain until you press “Clear”.",
            )
            .to_string()
        };
        let b_events = self.lv("События", "Events");
        let b_raw = self.lv("Весь вывод", "All output");
        let b_folder = self.lv("Открыть папку", "Open folder");
        let b_clear = self.lv("Очистить", "Clear");
        let empty_events = self.lv("Событий пока нет.", "No events yet.");
        let empty_raw = self.lv("Журнал пуст.", "The log is empty.");

        ui.horizontal(|ui| {
            let _ = draw_toggle(ui, &p, log_to_file, &t_save_disk);
            ui.add_space(4.0);
            if draw_hint(ui, &p, &log_hint) {
                *hint_popup = Some(log_hint.clone());
            }
        });
        ui.add_space(6.0);
        draw_muted(ui, &p, &disk_note);
        let was_expanded = *expanded;
        if !was_expanded {
            ui.add_space(10.0);
            if draw_log_toggle_button(ui, &p, &b_expand) {
                *expanded = true;
            }
            return;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if draw_radio(ui, &p, !*show_raw, &b_events) {
                *show_raw = false;
            }
            ui.add_space(16.0);
            if draw_radio(ui, &p, *show_raw, &b_raw) {
                *show_raw = true;
            }
        });
        ui.add_space(10.0);
        let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if draw_btn_w(ui, &p, &b_folder, BtnKind::Normal, w, true) {
                *action = Some(Action::OpenLogsFolder);
            }
            if draw_btn_w(ui, &p, &b_clear, BtnKind::Normal, w, true) {
                *action = Some(if is_zapret {
                    Action::ClearZapretLog
                } else {
                    Action::ClearLog
                });
            }
        });
        ui.add_space(10.0);
        let t_legend = self.lv("Легенда журнала", "Log legend");
        let _ = draw_toggle(ui, &p, legend_open, &t_legend);
        if *legend_open {
            ui.add_space(6.0);
            log_legend_ui(
                ui,
                &p,
                ru,
                if is_zapret {
                    LogLegendKind::Zapret
                } else {
                    LogLegendKind::App
                },
            );
        }
        ui.add_space(10.0);
        const LOG_VIEW_H: f32 = 360.0;
        egui::Frame::none()
            .fill(p.console_bg)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(LOG_VIEW_H);
                // Same dedicated scroll band as the test-results log in
                // "Strategy finder": a wide tinted rail, with the scrollbar
                // column on the right and text allowed into the left part.
                let log_origin = ui.cursor().min;
                let log_w = ui.available_width();
                let zone_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                        log_origin.y,
                    ),
                    egui::vec2(RESULTS_SCROLL_ZONE_W, LOG_VIEW_H),
                );
                ui.painter().rect_filled(
                    zone_rect,
                    Rounding::same(6.0),
                    console_scroll_track(),
                );
                let zone_divider =
                    Color32::from_rgba_unmultiplied(0x93, 0xA0, 0xFF, 46);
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
                // Like the test-results log: wheel over the band scrolls the
                // log, wheel elsewhere scrolls the settings page.
                let held_scroll = if pointer_in_zone {
                    None
                } else {
                    Some(ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)))
                };
                let base_style = ui.style().clone();
                let content_w = (log_w - RESULTS_SCROLL_COL_W).max(1.0);
                let max_w = (content_w - 4.0).max(120.0);
                if is_zapret {
                    self.ensure_zapret_log_cache(ui, *show_raw, ru, p, content_w);
                } else {
                    self.ensure_app_log_cache(ui, *show_raw, ru, p, content_w);
                }
                let (offsets, row_entries, day_marks, total_h, n, entries, scroll_id) =
                    if is_zapret {
                        (
                            self.zapret_log_vcache.offsets.clone(),
                            self.zapret_log_vcache.row_entries.clone(),
                            self.zapret_log_vcache.day_marks.clone(),
                            self.zapret_log_vcache.total_h,
                            self.zapret_log_vcache.row_count(),
                            &self.zapret_log,
                            "zapret_log_scroll",
                        )
                    } else {
                        (
                            self.log_vcache.offsets.clone(),
                            self.log_vcache.row_entries.clone(),
                            self.log_vcache.day_marks.clone(),
                            self.log_vcache.total_h,
                            self.log_vcache.row_count(),
                            &self.log,
                            "log_scroll",
                        )
                    };
                let start = entries.len().saturating_sub(1500);
                let log_scroll = ui
                    .scope(|ui| {
                        style_scroll_rail(ui, &p);
                        egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                            .id_salt(scroll_id)
                            .max_height(LOG_VIEW_H)
                            .min_scrolled_height(LOG_VIEW_H)
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show_viewport(ui, |ui, viewport| {
                                ui.set_style(base_style.clone());
                                ui.set_max_width(content_w);
                                if n == 0 {
                                    draw_muted(
                                        ui,
                                        p,
                                        if *show_raw { &empty_raw } else { &empty_events },
                                    );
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
                                    for i in first..last {
                                        if let Some(&rel) = row_entries.get(i) {
                                            if let Some(entry) =
                                                entries.get(start + rel as usize)
                                            {
                                                if let Some(job) = build_log_job(
                                                    entry,
                                                    *show_raw,
                                                    ru,
                                                    p,
                                                    max_w,
                                                ) {
                                                    paint_log_row(
                                                        ui,
                                                        job,
                                                        p.console_text,
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    if last < n {
                                        ui.add_space((total_h - offsets[last]).max(0.0));
                                    }
                                }
                            })
                    })
                    .inner;
                if let Some(delta) = held_scroll {
                    ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                }
                // Day marks on the inner scrollbar column, same mapping as in
                // the strategy finder: one tick per day, tooltip on hover.
                let scrollable =
                    log_scroll.content_size.y > log_scroll.inner_rect.height() + 1.0;
                if scrollable && !day_marks.is_empty() {
                    let content_rect = log_scroll.inner_rect;
                    let visible_track = egui::Rect::from_min_max(
                        egui::pos2(content_rect.right(), content_rect.top()),
                        egui::pos2(
                            content_rect.right() + RESULTS_SCROLL_COL_W,
                            content_rect.bottom(),
                        ),
                    )
                    .intersect(ui.clip_rect());
                    if visible_track.is_positive() {
                        let x0 = content_rect.right() + RESULTS_SCROLL_PAD;
                        let x1 = x0 + RESULTS_SCROLL_BAR_W;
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
                            hover_marks.push((hit, mark.1.as_str()));
                        }
                        show_marks_tooltip(
                            ui,
                            &hover_marks,
                            if is_zapret {
                                "zapret_log_day_mark"
                            } else {
                                "log_day_mark"
                            },
                        );
                    }
                }
            });
        ui.add_space(10.0);
        if draw_log_toggle_button(ui, &p, &b_collapse) {
            *expanded = false;
        }
    }

    pub(super) fn ensure_app_log_cache(
        &mut self,
        ui: &egui::Ui,
        show_raw: bool,
        ru: bool,
        p: &Palette,
        content_w: f32,
    ) {
        let gen = self.log_gen;
        let flags = (show_raw as u32) | ((ru as u32) << 1);
        if !self
            .log_vcache
            .key_changed(0, gen, content_w, flags, 1500)
        {
            return;
        }
        let max_w = (content_w - 4.0).max(120.0);
        let App { log, log_vcache, .. } = self;
        let start = log.len().saturating_sub(1500);
        let mut last_day = String::new();
        for (idx, entry) in log[start..].iter().enumerate() {
            if let Some(job) = build_log_job(entry, show_raw, ru, p, max_w) {
                let height = measured_log_height(ui, job);
                let day = entry.ts.get(..10).unwrap_or("");
                if !day.is_empty() && day != last_day {
                    log_vcache
                        .day_marks
                        .push((log_vcache.total_h, format_log_day(day)));
                    last_day = day.to_string();
                }
                log_vcache.push_row(idx as u32, height);
            }
        }
    }

    pub(super) fn ensure_zapret_log_cache(
        &mut self,
        ui: &egui::Ui,
        show_raw: bool,
        ru: bool,
        p: &Palette,
        content_w: f32,
    ) {
        let gen = self.zapret_log_gen;
        let flags = (show_raw as u32) | ((ru as u32) << 1);
        if !self
            .zapret_log_vcache
            .key_changed(2, gen, content_w, flags, 1500)
        {
            return;
        }
        let max_w = (content_w - 4.0).max(120.0);
        let App {
            zapret_log,
            zapret_log_vcache,
            ..
        } = self;
        let start = zapret_log.len().saturating_sub(1500);
        let mut last_day = String::new();
        for (idx, entry) in zapret_log[start..].iter().enumerate() {
            if let Some(job) = build_log_job(entry, show_raw, ru, p, max_w) {
                let height = measured_log_height(ui, job);
                let day = entry.ts.get(..10).unwrap_or("");
                if !day.is_empty() && day != last_day {
                    zapret_log_vcache
                        .day_marks
                        .push((zapret_log_vcache.total_h, format_log_day(day)));
                    last_day = day.to_string();
                }
                zapret_log_vcache.push_row(idx as u32, height);
            }
        }
    }

    pub(super) fn ensure_tg_log_cache(
        &mut self,
        ui: &egui::Ui,
        source_official: bool,
        show_raw: bool,
        ru: bool,
        p: &Palette,
        content_w: f32,
    ) {
        let gen = if source_official {
            self.tg_official_log_gen
        } else {
            self.tg_log_gen
        };
        let flags = (show_raw as u32)
            | ((ru as u32) << 1)
            | ((source_official as u32) << 2);
        if !self
            .tg_log_vcache
            .key_changed(1, gen, content_w, flags, 1500)
        {
            return;
        }
        let max_w = (content_w - 4.0).max(120.0);
        let App {
            tg_log,
            tg_official_log,
            tg_log_vcache,
            ..
        } = self;
        let entries: &Vec<LogEntry> = if source_official {
            tg_official_log
        } else {
            tg_log
        };
        let start = entries.len().saturating_sub(1500);
        let mut last_day = String::new();
        for (idx, entry) in entries[start..].iter().enumerate() {
            if let Some(job) = build_log_job(entry, show_raw, ru, p, max_w) {
                let height = measured_log_height(ui, job);
                let day = entry.ts.get(..10).unwrap_or("");
                if !day.is_empty() && day != last_day {
                    tg_log_vcache
                        .day_marks
                        .push((tg_log_vcache.total_h, format_log_day(day)));
                    last_day = day.to_string();
                }
                tg_log_vcache.push_row(idx as u32, height);
            }
        }
    }

    pub(super) fn ensure_dpi_log_cache(
        &mut self,
        ui: &egui::Ui,
        source_official: bool,
        fallback: Option<&str>,
        limit: usize,
        ru: bool,
        p: &Palette,
        content_w: f32,
    ) {
        let limit = limit.clamp(100, 4000);
        let gen = if let Some(text) = fallback {
            fast_text_hash(text).wrapping_add(1)
        } else if source_official {
            self.dpi_official_log_gen
        } else {
            self.dpi_log_gen
        };
        let flags = (source_official as u32)
            | (((fallback.is_some()) as u32) << 1)
            | ((ru as u32) << 2);
        if !self
            .dpi_log_vcache
            .key_changed(2, gen, content_w, flags, limit as u32)
        {
            return;
        }
        let max_w = (content_w - 4.0).max(120.0);
        let App {
            dpi_log,
            dpi_official_log,
            dpi_log_vcache,
            ..
        } = self;
        let mut last_day = String::new();
        if let Some(text) = fallback {
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(limit);
            for (idx, line) in lines[start..].iter().enumerate() {
                let color = dpi_error_line_color(p, line);
                let job = simple_log_job(line, color, max_w);
                let height = measured_log_height(ui, job);
                dpi_log_vcache.push_row(idx as u32, height);
            }
        } else {
            let entries: &Vec<String> = if source_official {
                dpi_official_log
            } else {
                dpi_log
            };
            let start = entries.len().saturating_sub(limit);
            for (idx, line) in entries[start..].iter().enumerate() {
                let color = dpi_error_line_color(p, line);
                let job = simple_log_job(line, color, max_w);
                let height = measured_log_height(ui, job);
                if let Some(day) = dpi_line_day(line) {
                    if day != last_day {
                        dpi_log_vcache
                            .day_marks
                            .push((dpi_log_vcache.total_h, format_log_day(&day)));
                        last_day = day;
                    }
                }
                dpi_log_vcache.push_row(idx as u32, height);
            }
        }
    }

    pub(super) fn dpi_log_push(&mut self, line: String) {
        if self.quitting || self.no_save_on_exit {
            return;
        }
        if self.settings.dpi_log_to_file {
            core::append_dpi_log(&line);
        }
        self.dpi_log.push(line);
        if self.dpi_log.len() > 4000 {
            let drain = self.dpi_log.len() - 4000;
            self.dpi_log.drain(0..drain);
        }
        self.dpi_log_gen = self.dpi_log_gen.wrapping_add(1);
    }

    pub(super) fn dpi_official_log_push(&mut self, line: String) {
        if self.quitting || self.no_save_on_exit {
            return;
        }
        if self.settings.dpi_log_to_file {
            core::append_dpi_official_log(&line);
        }
        self.dpi_official_log.push(line);
        if self.dpi_official_log.len() > 4000 {
            let drain = self.dpi_official_log.len() - 4000;
            self.dpi_official_log.drain(0..drain);
        }
        self.dpi_official_log_gen = self.dpi_official_log_gen.wrapping_add(1);
    }

}
