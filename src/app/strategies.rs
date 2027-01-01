//! Strategies page: searchable strategy list and run/install/stop controls.
use super::*;
use crate::core;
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
                    .color(p.text_secondary),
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
        ui.add_space(10.0);
        // Per-network strategy memory: current network, pinned strategy and
        // the auto-switch toggle (app/net_ui.rs).
        self.net_card(ui, &p);
        ui.add_space(10.0);
        let pinned_for_net: Option<(String, String)> =
            self.net_current.as_ref().and_then(|n| {
                self.net_entries
                    .iter()
                    .find(|(id, _)| id == &n.id)
                    .map(|(_, e)| (n.name.clone(), core::strategy_key(&e.strategy)))
            });

        let filter = self.search.to_lowercase();
        let list: Vec<String> = self
            .strategies
            .iter()
            .filter(|s| filter.is_empty() || s.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        let current = self.selected.clone().unwrap_or_default();
        let selection_hidden = self.selected.as_ref().map_or(false, |sel| {
            !list.iter().any(|n| n.eq_ignore_ascii_case(sel))
        });
        if selection_hidden {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(self.lv(
                        "Выбранная стратегия скрыта фильтром — выберите стратегию из списка.",
                        "The selected strategy is hidden by the filter — pick one from the list.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                )
                .wrap(),
            );
        }
        let mut clear_search = false;
        let mut new_selected: Option<String> = None;
        let running_strategy = if self.status.winws || self.status.service == "running" {
            match_running_strategy(&self.strategies, self.status.strategy.as_deref())
        } else {
            None
        };
        let running_label = self.lv("запущена", "running");
        let scroll_to_selected = self.scroll_strategy_to_selected;

        let list_h = (ui.available_height() - 62.0).max(120.0);
        style_floating_scroll(ui, &p);
        egui::ScrollArea::vertical()
        .drag_to_scroll(self.settings.drag_scroll_by_mouse)
            .id_salt("strategies_list")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Reserve a right gutter so the floating scrollbar in its own
                // column never covers "running" or the selected row frame.
                let content_w = (ui.available_width() - SCROLL_CONTENT_GUTTER).max(120.0);
                ui.set_width(content_w);
                if list.is_empty() {
                    ui.add_space(28.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(self.lv(
                                "По запросу ничего не найдено",
                                "No matching strategies",
                            ))
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(self.lv(
                                "Измените запрос или очистите поиск.",
                                "Change the query or clear the search.",
                            ))
                            .size(TEXT_MUTED)
                            .color(p.text_secondary),
                        );
                        if !self.search.trim().is_empty() {
                            ui.add_space(10.0);
                            if draw_btn(
                                ui,
                                &p,
                                &self.lv("Очистить поиск", "Clear search"),
                                BtnKind::Normal,
                                true,
                            ) {
                                clear_search = true;
                            }
                        }
                    });
                }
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
                    let mut right = rect.right() - 12.0;
                    if is_running {
                        let gal = ui.fonts(|f| {
                            f.layout_no_wrap(
                                running_label.clone(),
                                font_semi(TEXT_MUTED),
                                p.success,
                            )
                        });
                        let w = gal.size().x;
                        ui.painter().galley(
                            egui::pos2(right - w, rect.center().y - gal.size().y * 0.5),
                            gal,
                            p.success,
                        );
                        right -= w + 10.0;
                    }
                    if let Some((net_name, key)) = pinned_for_net.as_ref() {
                        if *key == core::strategy_key(name) {
                            paint_net_pin_badge(ui, &p, right, rect.center().y, net_name);
                        }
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
        if clear_search {
            self.search.clear();
        }
        if let Some(s) = new_selected {
            self.selected = Some(s);
        }
        let selection_visible = self.selected.as_ref().map_or(false, |sel| {
            list.iter().any(|n| n.eq_ignore_ascii_case(sel))
        });

        ui.add_space(14.0);
        let has = self.selected.is_some() && selection_visible;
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
        let tip_select = if self.selected.is_some() && selection_hidden {
            self.lv(
                "Выбранная стратегия скрыта фильтром — выберите видимую.",
                "The selected strategy is hidden by the filter — pick a visible one.",
            )
        } else {
            self.lv(
                "Сначала выберите стратегию из списка.",
                "Select a strategy from the list first.",
            )
        };
        let tip_busy = self.lv(
            "Дождитесь завершения текущей операции.",
            "Wait for the current operation to finish.",
        );
        let tip_service = self.lv(
            "Служба уже установлена или запущена.",
            "The service is already installed or running.",
        );
        let tip_manual = self.lv(
            "Сначала остановите ручной обход.",
            "Stop the manual bypass first.",
        );
        let run_tip = if self.busy {
            tip_busy.clone()
        } else if !has {
            tip_select.clone()
        } else if service_running {
            self.lv(
                "Служба уже запущена — сначала остановите обход.",
                "The service is already running — stop the bypass first.",
            )
        } else {
            String::new()
        };
        let install_tip = if self.busy {
            tip_busy.clone()
        } else if !has {
            tip_select
        } else if service_installed {
            tip_service
        } else if manual_running {
            tip_manual
        } else {
            String::new()
        };
        let stop_tip = if self.busy {
            tip_busy
        } else if !stop_enabled {
            self.lv("Обход сейчас не запущен.", "The bypass is not running.")
        } else {
            String::new()
        };
        ui.horizontal(|ui| {
            let mut run_resp = draw_button(
                ui,
                &p,
                &b_run,
                BtnKind::Primary,
                None,
                run_enabled,
                BtnAlign::Center,
            );
            if !run_tip.is_empty() {
                run_resp = run_resp.on_disabled_hover_text(run_tip);
            }
            if run_resp.clicked() {
                action = Some(Action::RunManual(self.selected.clone().unwrap_or_default()));
            }
            ui.add_space(10.0);
            let mut install_resp = draw_button(
                ui,
                &p,
                &b_install,
                BtnKind::Normal,
                None,
                install_enabled,
                BtnAlign::Center,
            );
            if !install_tip.is_empty() {
                install_resp = install_resp.on_disabled_hover_text(install_tip);
            }
            if install_resp.clicked() {
                action = Some(Action::Install(self.selected.clone().unwrap_or_default()));
            }
            ui.add_space(10.0);
            let mut stop_resp = draw_button(
                ui,
                &p,
                &b_stop_bypass,
                BtnKind::Danger,
                None,
                stop_enabled,
                BtnAlign::Center,
            );
            if !stop_tip.is_empty() {
                stop_resp = stop_resp.on_disabled_hover_text(stop_tip);
            }
            if stop_resp.clicked() {
                action = Some(Action::StopBypass);
            }
        });

        if let Some(a) = action {
            self.apply_action(a);
        }
    }

}
