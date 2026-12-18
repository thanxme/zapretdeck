//! Strategies page: searchable strategy list and run/install/stop controls.
use super::*;
use eframe::egui;
use egui::{RichText, Rounding, Stroke};

impl App {
    pub(super) fn strategies_tab(&mut self, ui: &mut egui::Ui) {
        self.strategy_list_panel(ui);
    }

    pub(super) fn strategy_list_panel(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let mut action: Option<Action> = None;
        self.nav_anchors.clear();

        let title = self.lv("Стратегии", "Strategies");
        let hint = self.lv(
            "Выберите файл стратегии, чтобы запустить вручную или установить службой Windows.",
            "Pick a strategy file to run it manually or install it as a Windows service.",
        );
        let note = self.lv(
            "Установка службой означает автозапуск стратегии вместе с Windows.",
            "Installing as a service means the strategy starts automatically with Windows.",
        );
        let third_party_note = self.lv(
            "Стратегии не из репозитория zapret могут работать некорректно: запуск, установка службой и тестирование для них не гарантируются.",
            "Strategies not from the zapret repository may not work correctly: launching, service installation and testing are not guaranteed.",
        );
        let search_ph = self.lv("Поиск по стратегиям…", "Search strategies…");
        let b_run = self.lv("Включить стратегию", "Enable strategy");
        let b_install = self.lv("Установить службой", "Install as service");
        let b_stop_bypass = self.lv("Остановить обход", "Stop bypass");

        ui.horizontal(|ui| {
            ui.label(RichText::new(title.as_str()).font(font_semi(TEXT_TITLE)).color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(10.0, 7.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("\u{E721}")
                                    .font(font_icon(15.0))
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.search)
                                    .frame(false)
                                    .hint_text(search_ph)
                                    .desired_width(220.0)
                                    .margin(egui::vec2(0.0, 0.0))
                                    .vertical_align(egui::Align::Center)
                                    .min_size(egui::vec2(220.0, 20.0)),
                            );
                        });
                    });
            });
        });
        ui.add_space(12.0);
        draw_muted(ui, &p, &hint);
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(note.as_str())
                    .size(TEXT_MUTED)
                    .color(p.accent),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(third_party_note.as_str())
                    .size(TEXT_MUTED)
                    .color(p.warning),
            )
            .wrap(),
        );
        ui.add_space(12.0);

        let filter = self.search.to_lowercase();
        let list: Vec<String> = self
            .strategies
            .iter()
            .filter(|s| filter.is_empty() || s.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        let current = self.selected.clone().unwrap_or_default();
        let mut new_selected: Option<String> = None;
        let running_strategy = if self.status.winws || self.status.service == "running" {
            match_running_strategy(&self.strategies, self.status.strategy.as_deref())
        } else {
            None
        };
        let running_label = self.lv("запущена", "running");
        let scroll_to_selected = self.scroll_strategy_to_selected;

        let list_h = (ui.available_height() - 62.0).max(120.0);
        egui::ScrollArea::vertical()
        .drag_to_scroll(self.settings.drag_scroll_by_mouse)
            .id_salt("strategies_list")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for name in &list {
                    let selected = name.eq_ignore_ascii_case(&current);
                    let is_running = running_strategy
                        .as_deref()
                        .map_or(false, |r| r.eq_ignore_ascii_case(name));
                    ui.add_space(2.0);
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 38.0),
                        Sense::click(),
                    );
                    if scroll_to_selected && selected {
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            name,
                        )
                    });
                    let bg = if selected {
                        p.accent_soft
                    } else if resp.hovered() {
                        p.surface_alt
                    } else {
                        p.surface
                    };
                    let border = if selected { p.accent } else { p.border };
                    ui.painter()
                        .rect_filled(rect, Rounding::same(8.0), bg);
                    ui.painter().rect_stroke(
                        rect,
                        Rounding::same(8.0),
                        Stroke::new(1.0_f32, border),
                    );
                    ui.painter().text(
                        egui::pos2(rect.left() + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        name,
                        font_reg(TEXT_BODY),
                        p.text,
                    );
                    if is_running {
                        ui.painter().text(
                            egui::pos2(rect.right() - 12.0, rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            running_label.as_str(),
                            font_semi(TEXT_MUTED),
                            p.success,
                        );
                    }
                    if resp.has_focus() {
                        paint_focus_ring(ui, &p, rect, 8.0);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        new_selected = Some(name.clone());
                    }
                }
            });
        self.scroll_strategy_to_selected = false;
        if let Some(s) = new_selected {
            self.selected = Some(s);
        }

        ui.add_space(14.0);
        let has = self.selected.is_some();
        let service_installed = self.status.service != "not_installed";
        let service_running = self.status.service == "running";
        // A service bypass and a manually started strategy are mutually
        // exclusive: never offer to start a manual one while the service is
        // running, and never offer a service install while a manual strategy
        // is running or a service already exists.
        let manual_running = self.status.winws && !service_running;
        let run_enabled = has && !self.busy && !service_running;
        let install_enabled = has && !self.busy && !service_installed && !manual_running;
        let stop_enabled = !self.busy && (manual_running || service_installed);
        ui.horizontal(|ui| {
            if draw_btn(ui, &p, &b_run, BtnKind::Primary, run_enabled) {
                action = Some(Action::RunManual(self.selected.clone().unwrap_or_default()));
            }
            ui.add_space(10.0);
            if draw_btn(ui, &p, &b_install, BtnKind::Normal, install_enabled) {
                action = Some(Action::Install(self.selected.clone().unwrap_or_default()));
            }
            ui.add_space(10.0);
            if draw_btn(ui, &p, &b_stop_bypass, BtnKind::Danger, stop_enabled) {
                action = Some(Action::StopBypass);
            }
        });

        if let Some(a) = action {
            self.apply_action(a);
        }
    }

}
