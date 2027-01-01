//! UI for per-network strategy memory (2.3):
//! - the "Network" card on the Strategies page (current network, pinned
//!   strategy, auto-switch toggle, remember/unpin/all-networks buttons);
//! - the "Saved networks" dialog (rename, change strategy, delete, clear);
//! - small helpers used by Overview, the strategy finder result dialog and
//!   the automatic strategy selection.
use super::*;
use crate::core;
use eframe::egui;
use egui::{Color32, Margin, RichText, Rounding, Stroke};

/// Small "for network …" badge painted at the right side of a strategy row.
/// Returns the width consumed, so the caller can place the "running" label
/// to its right.
pub(super) fn paint_net_pin_badge(
    ui: &egui::Ui,
    p: &Palette,
    right: f32,
    center_y: f32,
    net_name: &str,
) -> f32 {
    let label = format!("для сети «{net_name}»");
    let gal = ui.fonts(|f| f.layout_no_wrap(label, font_semi(TEXT_CAPTION), p.accent));
    let w = gal.size().x + 16.0;
    let chip = egui::Rect::from_min_max(
        egui::pos2(right - w, center_y - 10.0),
        egui::pos2(right, center_y + 10.0),
    );
    ui.painter().rect_filled(chip, Rounding::same(5.0), p.accent_soft);
    ui.painter().rect_stroke(
        chip,
        Rounding::same(5.0),
        Stroke::new(1.0_f32, p.accent),
    );
    ui.painter().galley(
        egui::pos2(chip.left() + 8.0, center_y - gal.size().y * 0.5),
        gal,
        p.accent,
    );
    w
}

#[derive(Default)]
pub(super) struct NetDialogState {
    /// Network id being renamed inline in the dialog.
    pub(super) rename_id: Option<String>,
    pub(super) rename_buf: String,
}

fn net_kind_label(kind: &str) -> &'static str {
    if kind == core::NET_KIND_WIFI {
        "Wi-Fi"
    } else {
        "Ethernet"
    }
}

fn net_chip(ui: &mut egui::Ui, p: &Palette, text: &str, pin: bool) {
    let (fill, border, color) = if pin {
        (p.accent_soft, p.accent, p.text)
    } else {
        (p.surface_alt, p.border, p.text_secondary)
    };
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(5.0))
        .inner_margin(Margin::symmetric(7.0, 1.5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if pin {
                    ui.label(
                        RichText::new("\u{E718}")
                            .font(font_icon(11.0))
                            .color(color),
                    );
                }
                ui.label(
                    RichText::new(text)
                        .font(if pin {
                            font_semi(TEXT_CAPTION)
                        } else {
                            font_reg(TEXT_CAPTION)
                        })
                        .color(color),
                );
            });
        });
}

impl App {
    /// Saved entry pinned to the current network (if any).
    pub(super) fn net_current_entry(&self) -> Option<&core::NetStrategyEntry> {
        let cur = self.net_current.as_ref()?;
        self.net_entries
            .iter()
            .find(|(id, _)| id == &cur.id)
            .map(|(_, e)| e)
    }

    /// One-line network summary for the Overview "Current settings" card.
    pub(super) fn net_overview_text(&self) -> String {
        let Some(cur) = self.net_current.as_ref() else {
            return self.lv("сеть не определена", "no network detected").to_string();
        };
        let kind = net_kind_label(&cur.kind);
        // Avoid "Ethernet · Ethernet" for the default adapter name.
        let head = if cur.name.eq_ignore_ascii_case(kind) {
            cur.name.clone()
        } else {
            format!("{} · {}", cur.name, kind)
        };
        match self.net_current_entry() {
            Some(entry) => format!("{head} → {}", entry.strategy),
            None => format!(
                "{} · {}",
                head,
                self.lv("не закреплена", "not pinned")
            ),
        }
    }

    pub(super) fn reload_net_state(&mut self) {
        let store = core::load_net_strategies();
        self.net_enabled = store.enabled;
        self.net_entries = store.entries_sorted();
    }

    fn save_net_store(&mut self, store: &core::NetStrategies) {
        match core::save_net_strategies(store) {
            Ok(()) => self.reload_net_state(),
            Err(e) => {
                let text = self
                    .lv(
                        &format!("Не удалось сохранить список сетей: {e}"),
                        &format!("Could not save the network list: {e}"),
                    )
                    .to_string();
                self.notify(NoticeKind::Warning, text);
            }
        }
    }

    /// Pins `strategy` to `net`. Used by the Strategies card, the finder
    /// result dialog and the scheduled auto-selection.
    pub(super) fn remember_network_strategy(
        &mut self,
        net: &core::NetIdentity,
        strategy: &str,
        notify: bool,
    ) -> bool {
        let mut store = core::load_net_strategies();
        let now = core::now_string();
        if !store.remember(&net.id, net, strategy, &now) {
            return false;
        }
        match core::save_net_strategies(&store) {
            Ok(()) => {
                self.reload_net_state();
                if notify {
                    let text = self
                        .lv(
                            &format!(
                                "Стратегия {strategy} сохранена для сети «{}».",
                                net.name
                            ),
                            &format!(
                                "Strategy {strategy} saved for network “{}”.",
                                net.name
                            ),
                        )
                        .to_string();
                    self.notify_quiet(NoticeKind::Success, text);
                }
                self.push_app_log(&format!(
                    "[NET] pinned strategy {strategy} for network {}",
                    net.id
                ));
                true
            }
            Err(e) => {
                let text = self
                    .lv(
                        &format!("Не удалось сохранить список сетей: {e}"),
                        &format!("Could not save the network list: {e}"),
                    )
                    .to_string();
                self.notify(NoticeKind::Warning, text);
                false
            }
        }
    }

    /// Compact "Network" card shown above the strategy list.
    pub(super) fn net_card(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let current = self.net_current.clone();
        let entries = self.net_entries.clone();
        let selected = self.selected.clone();
        let mut enabled = self.net_enabled;
        let busy = self.busy
            || self.shared.op_busy.load(Ordering::Relaxed)
            || self.shared.testing.load(Ordering::Relaxed);
        let mut toggle = false;
        let mut remember = false;
        let mut unpin = false;
        let mut open_dialog = false;

        let current_entry = current.as_ref().and_then(|n| {
            entries
                .iter()
                .find(|(id, _)| id == &n.id)
                .map(|(_, e)| e.clone())
        });

        egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(11.0))
            .inner_margin(Margin::symmetric(16.0, 11.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("\u{E701}")
                            .font(font_icon(14.0))
                            .color(p.accent),
                    );
                    ui.label(
                        RichText::new(self.lv("Сеть", "Network"))
                            .font(font_semi(14.0))
                            .color(p.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = self
                            .lv(
                                "Переключать стратегию при смене сети",
                                "Switch strategy when the network changes",
                            )
                            .to_string();
                        if draw_toggle(ui, p, &mut enabled, &label) {
                            toggle = true;
                        }
                    });
                });
                ui.add_space(4.0);
                egui::Grid::new("net_card_rows")
                    .num_columns(2)
                    .spacing([12.0, 5.0])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(self.lv("Сейчас", "Now"))
                                .font(font_reg(TEXT_BODY))
                                .color(p.text_secondary),
                        );
                        ui.horizontal(|ui| match &current {
                            Some(net) => {
                                ui.label(
                                    RichText::new(&net.name)
                                        .font(font_semi(TEXT_BODY))
                                        .color(p.text),
                                );
                                // An adapter literally named "Ethernet" already says the kind.
                                if !net
                                    .name
                                    .eq_ignore_ascii_case(net_kind_label(&net.kind))
                                {
                                    net_chip(ui, p, net_kind_label(&net.kind), false);
                                }
                                ui.label(
                                    RichText::new(format!("#{}", net.id))
                                        .font(font_mono(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                );
                                if net.kind != core::NET_KIND_WIFI && !net.detail.is_empty() {
                                    ui.label(
                                        RichText::new(&net.detail)
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                    );
                                }
                            }
                            None => {
                                ui.label(
                                    RichText::new(self.lv(
                                        "сеть не определена",
                                        "no network detected",
                                    ))
                                    .font(font_reg(TEXT_BODY))
                                    .color(p.text_secondary),
                                );
                            }
                        });
                        ui.end_row();
                        ui.label(
                            RichText::new(self.lv("Для этой сети", "For this network"))
                                .font(font_reg(TEXT_BODY))
                                .color(p.text_secondary),
                        );
                        ui.horizontal(|ui| match &current_entry {
                            Some(entry) => {
                                net_chip(ui, p, &entry.strategy, true);
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        self.lv("сохранено", "saved"),
                                        entry.updated_at
                                    ))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                                );
                            }
                            None => {
                                ui.label(
                                    RichText::new(self.lv("не закреплена", "not pinned"))
                                        .font(font_reg(TEXT_BODY))
                                        .color(p.text_secondary),
                                );
                            }
                        });
                        ui.end_row();
                    });
                let hint = if current_entry.is_some() {
                    self.lv(
                        "Если снова подключиться к этой сети при запущенном обходе, он сам переключится на закреплённую стратегию. Пока обход остановлен, ничего не запускается.",
                        "When this network is connected again while the bypass is running, it switches to the pinned strategy automatically. A stopped bypass is never started.",
                    )
                } else if current.is_some() {
                    self.lv(
                        "Выберите стратегию в списке и нажмите «Запомнить выбранную», чтобы обход сам переключался на неё в этой сети.",
                        "Pick a strategy in the list and press “Remember selected” to switch to it automatically on this network.",
                    )
                } else {
                    self.lv(
                        "Сеть появится, когда подключение к Wi-Fi или Ethernet станет активным.",
                        "The network appears once a Wi-Fi or Ethernet connection is active.",
                    )
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(hint)
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                let has_selected = selected
                    .as_ref()
                    .map_or(false, |s| self.strategies.iter().any(|x| x == s));
                let can_remember = current.is_some() && has_selected && !busy;
                let can_unpin = current_entry.is_some() && !busy;
                ui.horizontal(|ui| {
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Запомнить выбранную", "Remember selected"),
                        BtnKind::Primary,
                        can_remember,
                    ) {
                        remember = true;
                    }
                    ui.add_space(8.0);
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Открепить", "Unpin"),
                        BtnKind::Normal,
                        can_unpin,
                    ) {
                        unpin = true;
                    }
                    ui.add_space(8.0);
                    if draw_btn(
                        ui,
                        p,
                        &self.lv(
                            &format!("Все сети ({})…", entries.len()),
                            &format!("All networks ({})…", entries.len()),
                        ),
                        BtnKind::Normal,
                        true,
                    ) {
                        open_dialog = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(sel) = selected.as_ref() {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {sel}",
                                    self.lv("В списке выбрано", "Selected in list")
                                ))
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                            );
                        }
                    });
                });
            });

        if toggle {
            let mut store = core::load_net_strategies();
            store.enabled = enabled;
            self.save_net_store(&store);
            self.push_app_log(&format!(
                "[NET] Network auto-switch {}",
                if enabled { "enabled" } else { "disabled" }
            ));
        }
        if remember {
            if let (Some(net), Some(sel)) = (current.as_ref(), selected.as_ref()) {
                self.remember_network_strategy(net, sel, true);
            }
        }
        if unpin {
            if let Some(net) = current.as_ref() {
                let mut store = core::load_net_strategies();
                if store.remove(&net.id) {
                    self.save_net_store(&store);
                    let text = self
                        .lv(
                            &format!("Сеть «{}»: закрепление снято.", net.name),
                            &format!("Network “{}”: pin removed.", net.name),
                        )
                        .to_string();
                    self.notify_quiet(NoticeKind::Info, text);
                    self.push_app_log(&format!("[NET] pin removed for network {}", net.id));
                }
            }
        }
        if open_dialog {
            self.net_dialog = Some(NetDialogState::default());
        }
    }

    /// Modal "Saved networks" dialog (rename / change strategy / delete / clear).
    pub(super) fn draw_net_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.net_dialog.take() else {
            return;
        };
        if self.modal.is_some() || self.wizard.is_some() {
            self.net_dialog = Some(d);
            return;
        }
        enum NetAction {
            Close,
            Toggle(bool),
            StartRename(String, String),
            CancelRename,
            CommitRename(String, String),
            Delete(String),
            SetStrategy(String, String),
            ClearAll,
        }
        let p = Palette::for_theme(&self.settings.theme);
        let screen = ctx.screen_rect();
        let entries = self.net_entries.clone();
        let strategies = self.strategies.clone();
        let current_id = self.net_current.as_ref().map(|n| n.id.clone());
        let mut enabled = self.net_enabled;
        let mut action: Option<NetAction> = None;

        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        }) {
            if d.rename_id.is_some() {
                d.rename_id = None;
                d.rename_buf.clear();
            } else {
                self.net_dialog = None;
                return;
            }
        }

        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("net_dialog_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 150),
        );

        let dialog_w = (screen.width() - 64.0).clamp(560.0, 900.0);
        egui::Area::new(egui::Id::new("net_dialog_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w - 40.0);
                        ui.label(
                            RichText::new(self.lv("Сохранённые сети", "Saved networks"))
                                .font(font_semi(16.0))
                                .color(p.text),
                        );
                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.lv(
                                    "Стратегия запоминается для каждой сети отдельно. Имена сетей и соответствия хранятся только на этом компьютере.",
                                    "A strategy is remembered for each network separately. Network names and pins are stored on this computer only.",
                                ))
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                        ui.add_space(9.0);
                        egui::Frame::none()
                            .fill(p.surface)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .rounding(Rounding::same(9.0))
                            .inner_margin(Margin::symmetric(12.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(self.lv(
                                                "Переключать стратегию при смене сети",
                                                "Switch strategy when the network changes",
                                            ))
                                            .font(font_semi(TEXT_BODY))
                                            .color(p.text),
                                        );
                                        ui.label(
                                            RichText::new(self.lv(
                                                "Работает, только если для сети закреплена стратегия и обход сейчас запущен.",
                                                "Only acts when a strategy is pinned for the network and the bypass is running.",
                                            ))
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let mut on = enabled;
                                            if draw_toggle(ui, &p, &mut on, "") {
                                                enabled = on;
                                                action = Some(NetAction::Toggle(on));
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(10.0);

                        if entries.is_empty() {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(self.lv(
                                        "Пока нет сохранённых сетей. Выберите сеть на странице «Стратегии», выделите стратегию и нажмите «Запомнить выбранную».",
                                        "No saved networks yet. On the Strategies page pick a network, select a strategy and press “Remember selected”.",
                                    ))
                                    .font(font_reg(TEXT_BODY))
                                    .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                            ui.add_space(6.0);
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("net_dialog_scroll")
                                .max_height((screen.height() * 0.42).max(140.0))
                                .show(ui, |ui| {
                                    egui::Grid::new("net_dialog_table")
                                        .num_columns(5)
                                        .spacing([10.0, 6.0])
                                        .show(ui, |ui| {
                                            for h in [
                                                self.lv("Сеть", "Network"),
                                                self.lv("Тип", "Type"),
                                                self.lv("Стратегия", "Strategy"),
                                                self.lv("Обновлено", "Updated"),
                                                String::new(),
                                            ] {
                                                ui.label(
                                                    RichText::new(h)
                                                        .font(font_semi(TEXT_CAPTION))
                                                        .color(p.text_secondary),
                                                );
                                            }
                                            ui.end_row();
                                            for (id, e) in &entries {
                                                // Name cell: inline rename editor or display name + hint.
                                                // A fixed cell width keeps the Grid columns stable
                                                // (otherwise egui squeezes long names into a narrow wrap).
                                                let renaming =
                                                    d.rename_id.as_deref() == Some(id.as_str());
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(
                                                        180.0,
                                                        if renaming { 84.0 } else { 44.0 },
                                                    ),
                                                    egui::Layout::top_down(egui::Align::Min),
                                                    |ui| {
                                                        ui.set_width(180.0);
                                                    if d.rename_id.as_deref() == Some(id.as_str()) {
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut d.rename_buf,
                                                            )
                                                            .desired_width(150.0)
                                                            .margin(egui::vec2(6.0, 4.0)),
                                                        );
                                                        ui.horizontal(|ui| {
                                                            if draw_btn(
                                                                ui,
                                                                &p,
                                                                &self.lv("ОК", "OK"),
                                                                BtnKind::Primary,
                                                                !d.rename_buf.trim().is_empty(),
                                                            ) {
                                                                action = Some(NetAction::CommitRename(
                                                                    id.clone(),
                                                                    d.rename_buf.clone(),
                                                                ));
                                                            }
                                                            if draw_btn(
                                                                ui,
                                                                &p,
                                                                &self.lv("Отмена", "Cancel"),
                                                                BtnKind::Normal,
                                                                true,
                                                            ) {
                                                                action =
                                                                    Some(NetAction::CancelRename);
                                                            }
                                                        });
                                                    } else {
                                                        ui.label(
                                                            RichText::new(&e.name)
                                                                .font(font_semi(TEXT_BODY))
                                                                .color(p.text),
                                                        );
                                                        let sub = if current_id.as_deref()
                                                            == Some(id.as_str())
                                                        {
                                                            format!(
                                                                "{} · {}",
                                                                net_kind_label(&e.kind),
                                                                self.lv(
                                                                    "подключение активное",
                                                                    "connected now"
                                                                )
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} · {}",
                                                                net_kind_label(&e.kind),
                                                                self.lv(
                                                                    "сохранённая сеть",
                                                                    "saved network"
                                                                )
                                                            )
                                                        };
                                                        ui.label(
                                                            RichText::new(sub)
                                                                .font(font_reg(TEXT_CAPTION))
                                                                .color(p.text_secondary),
                                                        );
                                                    }
                                                    },
                                                );
                                                ui.label(
                                                    RichText::new(net_kind_label(&e.kind))
                                                        .font(font_reg(TEXT_BODY))
                                                        .color(p.text),
                                                );
                                                // Strategy picker: installed strategy files.
                                                let mut chosen: Option<String> = None;
                                                egui::ComboBox::from_id_salt((
                                                    "net_dialog_strategy",
                                                    id.as_str(),
                                                ))
                                                .app_style(&p)
                                                .width(190.0)
                                                .selected_text(
                                                    RichText::new(&e.strategy)
                                                        .font(font_reg(TEXT_BODY))
                                                        .color(p.text),
                                                )
                                                .show_ui(ui, |ui| {
                                                    for name in &strategies {
                                                        if ui
                                                            .selectable_label(
                                                                core::strategy_key(name)
                                                                    == core::strategy_key(
                                                                        &e.strategy,
                                                                    ),
                                                                name,
                                                            )
                                                            .clicked()
                                                        {
                                                            chosen = Some(name.clone());
                                                        }
                                                    }
                                                    if !strategies.iter().any(|n| {
                                                        core::strategy_key(n)
                                                            == core::strategy_key(&e.strategy)
                                                    }) {
                                                        ui.label(
                                                            RichText::new(self.lv(
                                                                "файл стратегии не найден",
                                                                "strategy file not found",
                                                            ))
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.warning),
                                                        );
                                                    }
                                                });
                                                if let Some(name) = chosen {
                                                    if core::strategy_key(&name)
                                                        != core::strategy_key(&e.strategy)
                                                    {
                                                        action =
                                                            Some(NetAction::SetStrategy(
                                                                id.clone(),
                                                                name,
                                                            ));
                                                    }
                                                }
                                                ui.label(
                                                    RichText::new(&e.updated_at)
                                                        .font(font_reg(TEXT_CAPTION))
                                                        .color(p.text_secondary),
                                                );
                                                ui.horizontal(|ui| {
                                                    if draw_btn(
                                                        ui,
                                                        &p,
                                                        &self.lv("Переименовать", "Rename"),
                                                        BtnKind::Normal,
                                                        true,
                                                    ) {
                                                        action =
                                                            Some(NetAction::StartRename(
                                                                id.clone(),
                                                                e.name.clone(),
                                                            ));
                                                    }
                                                    if draw_btn(
                                                        ui,
                                                        &p,
                                                        &self.lv("Удалить", "Delete"),
                                                        BtnKind::DangerOutline,
                                                        true,
                                                    ) {
                                                        action =
                                                            Some(NetAction::Delete(id.clone()));
                                                    }
                                                });
                                                ui.end_row();
                                            }
                                        });
                                });
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if draw_btn(
                                ui,
                                &p,
                                &self.lv("Очистить всё", "Clear all"),
                                BtnKind::Normal,
                                !entries.is_empty(),
                            ) {
                                action = Some(NetAction::ClearAll);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if draw_btn(
                                        ui,
                                        &p,
                                        &self.lv("Закрыть", "Close"),
                                        BtnKind::Primary,
                                        true,
                                    ) {
                                        action = Some(NetAction::Close);
                                    }
                                },
                            );
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "{}: %APPDATA%\\ZapretDeck\\network-strategies.json",
                                self.lv("Файл", "File")
                            ))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                        );
                    });
            });

        match action {
            Some(NetAction::Close) => {
                self.net_dialog = None;
                return;
            }
            Some(NetAction::Toggle(v)) => {
                let mut store = core::load_net_strategies();
                store.enabled = v;
                self.save_net_store(&store);
                self.push_app_log(&format!(
                    "[NET] Network auto-switch {}",
                    if v { "enabled" } else { "disabled" }
                ));
            }
            Some(NetAction::StartRename(id, name)) => {
                d.rename_id = Some(id);
                d.rename_buf = name;
            }
            Some(NetAction::CancelRename) => {
                d.rename_id = None;
                d.rename_buf.clear();
            }
            Some(NetAction::CommitRename(id, name)) => {
                let mut store = core::load_net_strategies();
                if store.rename(&id, &name) {
                    self.save_net_store(&store);
                }
                d.rename_id = None;
                d.rename_buf.clear();
            }
            Some(NetAction::Delete(id)) => {
                let mut store = core::load_net_strategies();
                if store.remove(&id) {
                    self.save_net_store(&store);
                }
                if d.rename_id.as_deref() == Some(id.as_str()) {
                    d.rename_id = None;
                }
            }
            Some(NetAction::SetStrategy(id, name)) => {
                let mut store = core::load_net_strategies();
                if store.set_strategy(&id, &name, &core::now_string()) {
                    self.save_net_store(&store);
                }
            }
            Some(NetAction::ClearAll) => {
                let mut store = core::load_net_strategies();
                if store.clear() {
                    self.save_net_store(&store);
                }
                d.rename_id = None;
                d.rename_buf.clear();
            }
            None => {}
        }
        self.net_dialog = Some(d);
    }
}
