//! Fix wizard (variant C): step-by-step application of the DPI diagnostic
//! recommendations with confirmation, reversibility notes and undo.

use super::*;
use crate::core::{FixKind, RecId, RecSeverity, Recommendation};
use std::collections::HashSet;

pub(in crate::app) struct DpiFixWizard {
    pub steps: Vec<Recommendation>,
    pub current: usize,
    pub done: HashSet<usize>,
    pub skipped: HashSet<usize>,
    pub applied_records: Vec<String>,
    pub confirm_doh: bool,
}

fn t(ru: bool, ru_s: &'static str, en_s: &'static str) -> &'static str {
    if ru {
        ru_s
    } else {
        en_s
    }
}

fn alpha_color(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

fn opaque_over(bg: Color32, fg: Color32) -> Color32 {
    let a = fg.a() as u32;
    let inv = 255 - a;
    let mix = |f: u8, b: u8| -> u8 {
        ((f as u32) + (b as u32) * inv / 255).min(255) as u8
    };
    Color32::from_rgba_premultiplied(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
        255,
    )
}

fn rec_glyph(id: RecId) -> &'static str {
    match id {
        RecId::NoInternet | RecId::DohNoAdapter => "\u{E774}",
        RecId::Doh => "\u{E72E}",
        RecId::DohProtected | RecId::DohStatic | RecId::DohUnsupported => "\u{EA8F}",
        RecId::BypassStart | RecId::BypassTune | RecId::Sni => "\u{E768}",
        RecId::Telegram => "\u{E724}",
        RecId::Conflicts | RecId::Admin | RecId::FakeIp => "\u{E7BA}",
        RecId::Hosts => "\u{E70F}",
    }
}

fn reversibility_text(ru: bool, rec: &Recommendation) -> String {
    let kind = rec.primary().map(|a| a.kind);
    match kind {
        Some(FixKind::EnableDoh) => t(
            ru,
            "Обратимо: да — прежние настройки DNS сохраняются в бэкап. После применения доступна кнопка «Вернуть DNS»; если связь не заработает, настройки вернутся автоматически.",
            "Reversible: yes — previous DNS settings are saved to a backup. After applying, “Restore DNS” is available; if connectivity fails, settings are restored automatically.",
        )
        .to_string(),
        Some(FixKind::UpdateHosts) => t(
            ru,
            "Обратимо: да — перед изменением создаётся резервная копия файла hosts; вернуть её можно из диалога обновления hosts.",
            "Reversible: yes — the hosts file is backed up before the change and can be restored from the hosts update dialog.",
        )
        .to_string(),
        Some(FixKind::StartBypass) | Some(FixKind::PickStrategy) => t(
            ru,
            "Обратимо: да — обход можно остановить в разделе «Стратегии»; на время подбора стратегий обход останавливается.",
            "Reversible: yes — the bypass can be stopped in “Strategies”; it is stopped while the strategy finder runs.",
        )
        .to_string(),
        Some(FixKind::OpenProcesses) => t(
            ru,
            "Обратимо: не требуется — ZapretDeck не закрывает чужие процессы, а только показывает список.",
            "Reversible: not needed — ZapretDeck does not close other processes, it only shows the list.",
        )
        .to_string(),
        Some(FixKind::OpenTelegram) => t(
            ru,
            "Обратимо: да — Telegram‑прокси можно остановить в разделе «Telegram‑прокси».",
            "Reversible: yes — the Telegram proxy can be stopped in “Telegram proxy”.",
        )
        .to_string(),
        Some(FixKind::OpenDnsSettings) | Some(FixKind::OpenNetworkSettings) => t(
            ru,
            "Безопасно: открываются только параметры Windows, приложение ничего не меняет само.",
            "Safe: only Windows settings are opened; the app changes nothing by itself.",
        )
        .to_string(),
        _ => t(
            ru,
            "Действие выполняется только по кнопке; приложение ничего не меняет без подтверждения.",
            "The action runs only by button; the app changes nothing without confirmation.",
        )
        .to_string(),
    }
}

impl App {
    pub(in crate::app) fn draw_dpi_fix_wizard(&mut self, ctx: &egui::Context) {
        if self.dpi_fix.wizard.is_none() || self.modal.is_some() {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let started = self
            .dpi_report_header
            .as_ref()
            .map(|h| h.started.clone())
            .unwrap_or_default();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("dpi_fix_wizard_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 135),
        );
        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        // Keep the dialog inside the window even at the minimum window size;
        // the right column width is derived from the dialog width so the two
        // columns always fit (36 outer + 230 steps + 14 gap + 28 right frame).
        let dialog_w = (screen.width() - 48.0).clamp(560.0, 900.0);
        let body_h = (screen.height() - 255.0).clamp(320.0, 560.0);
        let mut clicked_step: Option<usize> = None;
        let mut nav: i32 = 0; // -1 back, 1 next, 2 finish/close
        let mut skip_current = false;
        let mut close_wizard = false;
        let mut open_log = false;
        let mut action: Option<Action> = None;
        let mut step_action_open = false;

        egui::Area::new(egui::Id::new("dpi_fix_wizard_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("dpi_fix_wizard_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(dialog_w + 40.0);
                let frame = egui::Frame::none()
                    .fill(opaque_over(p.bg, p.surface))
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::same(0.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        let (count, current) = match &self.dpi_fix.wizard {
                            Some(w) => (w.steps.len(), w.current.min(w.steps.len().saturating_sub(1))),
                            None => {
                                close_wizard = true;
                                return;
                            }
                        };
                        if count == 0 {
                            close_wizard = true;
                            return;
                        }
                        let rec = match &self.dpi_fix.wizard {
                            Some(w) => w.steps[current].clone(),
                            None => {
                                close_wizard = true;
                                return;
                            }
                        };
                        let busy_ui = self.dpi_fix.busy.is_some() || self.busy;

                        // ---- Header -------------------------------------
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(20.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(t(
                                                ru,
                                                "Мастер исправлений",
                                                "Fix wizard",
                                            ))
                                            .font(font_semi(TEXT_SECTION))
                                            .color(p.text),
                                        );
                                        let sub = if ru {
                                            format!(
                                                "Проверка {started} · шаг {} из {count} · любой шаг можно пропустить",
                                                current + 1
                                            )
                                        } else {
                                            format!(
                                                "Check {started} · step {} of {count} · any step can be skipped",
                                                current + 1
                                            )
                                        };
                                        ui.label(
                                            RichText::new(sub)
                                                .font(font_reg(TEXT_CAPTION))
                                                .color(p.text_secondary),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Min),
                                        |ui| {
                                            if draw_btn(
                                                ui,
                                                &p,
                                                "✕",
                                                BtnKind::Normal,
                                                true,
                                            ) {
                                                close_wizard = true;
                                            }
                                        },
                                    );
                                });
                            });
                        draw_separator(ui, &p, 0.0, 0.0);

                        // ---- Body: steps (left) + current step (right) ----
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(18.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 14.0;
                                    // Left column.
                                    let steps_w = 214.0;
                                    egui::Frame::none()
                                        .fill(alpha_color(p.surface_alt, 190))
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .rounding(Rounding::same(10.0))
                                        .inner_margin(Margin::symmetric(8.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                            ui.set_width(steps_w);
                                            ui.set_min_height((body_h - 20.0).max(120.0));
                                            for (i, step) in self
                                                .dpi_fix
                                                .wizard
                                                .as_ref()
                                                .map(|w| w.steps.clone())
                                                .unwrap_or_default()
                                                .iter()
                                                .enumerate()
                                            {
                                                let (done, skipped) = self
                                                    .dpi_fix
                                                    .wizard
                                                    .as_ref()
                                                    .map(|w| (w.is_done(i), w.is_skipped(i)))
                                                    .unwrap_or((false, false));
                                                let is_cur = i == current;
                                                let fill = if is_cur {
                                                    p.accent_soft
                                                } else {
                                                    Color32::TRANSPARENT
                                                };
                                                let stroke = if is_cur {
                                                    Stroke::new(1.0_f32, alpha_color(p.accent, 110))
                                                } else {
                                                    Stroke::NONE
                                                };
                                                let row = egui::Frame::none()
                                                    .fill(fill)
                                                    .stroke(stroke)
                                                    .rounding(Rounding::same(8.0))
                                                    .inner_margin(Margin::symmetric(7.0, 6.0))
                                                    .show(ui, |ui| {
                                                        ui.set_width(steps_w - 14.0);
                                                        ui.horizontal_top(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 8.0;
                                                            let (rect, _) = ui.allocate_exact_size(
                                                                egui::vec2(20.0, 20.0),
                                                                Sense::hover(),
                                                            );
                                                            let (circle_col, text_col) = if done {
                                                                (alpha_color(p.success, 45), p.success)
                                                            } else if is_cur {
                                                                (p.accent_solid, p.primary_text)
                                                            } else {
                                                                (p.surface, p.text_secondary)
                                                            };
                                                            ui.painter().circle_filled(
                                                                rect.center(),
                                                                9.5,
                                                                circle_col,
                                                            );
                                                            if done {
                                                                ui.painter().text(
                                                                    rect.center(),
                                                                    egui::Align2::CENTER_CENTER,
                                                                    "\u{E73E}",
                                                                    font_icon(10.0),
                                                                    text_col,
                                                                );
                                                            } else {
                                                                ui.painter().text(
                                                                    rect.center(),
                                                                    egui::Align2::CENTER_CENTER,
                                                                    format!("{}", i + 1),
                                                                    font_semi(10.5),
                                                                    text_col,
                                                                );
                                                            }
                                                            ui.vertical(|ui| {
                                                                ui.spacing_mut().item_spacing.y = 1.0;
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(step.title(ru))
                                                                            .font(font_semi(TEXT_CAPTION))
                                                                            .color(if is_cur {
                                                                                p.text
                                                                            } else {
                                                                                p.text_secondary
                                                                            }),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                                let state_txt = if skipped {
                                                                    t(ru, "пропущен", "skipped")
                                                                } else if done {
                                                                    t(ru, "выполнено", "done")
                                                                } else if is_cur {
                                                                    t(ru, "текущий шаг", "current step")
                                                                } else {
                                                                    ""
                                                                };
                                                                if !state_txt.is_empty() {
                                                                    ui.label(
                                                                        RichText::new(state_txt)
                                                                            .font(font_reg(10.5))
                                                                            .color(if is_cur && !done && !skipped {
                                                                                p.accent
                                                                            } else {
                                                                                p.text_secondary
                                                                            }),
                                                                    );
                                                                }
                                                            });
                                                        });
                                                    })
                                                    .response;
                                                let resp = ui.interact(
                                                    row.rect,
                                                    ui.id().with(("dpi_wiz_step", i)),
                                                    Sense::click(),
                                                );
                                                if resp.clicked() {
                                                    clicked_step = Some(i);
                                                }
                                                if resp.hovered() {
                                                    ui.ctx().set_cursor_icon(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                }
                                                ui.add_space(3.0);
                                            }
                                            });
                                        });

                                    // Right column: current step.
                                    egui::Frame::none()
                                        .fill(p.surface_alt)
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .rounding(Rounding::same(10.0))
                                        .inner_margin(Margin::symmetric(14.0, 11.0))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                            let right_w = (dialog_w - 308.0).max(240.0);
                                            ui.set_width(right_w);
                                            style_floating_scroll(ui, &p);
                                            egui::ScrollArea::vertical()
                                                .id_salt(("dpi_wiz_step_scroll", current))
                                                .max_height(body_h)
                                                .auto_shrink([false, true])
                                                .show(ui, |ui| {
                                                    ui.set_width(
                                                        (ui.available_width()
                                                            - SCROLL_CONTENT_GUTTER)
                                                            .max(180.0),
                                                    );
                                                    let warn = rec.severity == RecSeverity::Warning;
                                                    let accent = if warn { p.warning } else { p.accent };
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 7.0;
                                                        let (g, _) = ui.allocate_exact_size(
                                                            egui::vec2(16.0, 20.0),
                                                            Sense::hover(),
                                                        );
                                                        ui.painter().text(
                                                            g.center(),
                                                            egui::Align2::CENTER_CENTER,
                                                            rec_glyph(rec.id),
                                                            font_icon(13.0),
                                                            accent,
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(format!(
                                                                    "Шаг {} · {}",
                                                                    current + 1,
                                                                    rec.title(ru)
                                                                ))
                                                                .font(font_semi(TEXT_BODY))
                                                                .color(p.text),
                                                            )
                                                            .wrap(),
                                                        );
                                                        egui::Frame::none()
                                                            .fill(alpha_color(accent, 26))
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                alpha_color(accent, 90),
                                                            ))
                                                            .rounding(Rounding::same(4.0))
                                                            .inner_margin(Margin::symmetric(5.0, 1.0))
                                                            .show(ui, |ui| {
                                                                ui.label(
                                                                    RichText::new(rec.tag(ru))
                                                                        .font(font_semi(10.0))
                                                                        .color(accent),
                                                                );
                                                            });
                                                    });
                                                    ui.add_space(7.0);
                                                    ui.label(
                                                        RichText::new(t(ru, "ПОЧЕМУ", "WHY"))
                                                            .font(font_semi(10.0))
                                                            .color(p.text_secondary),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(rec.why(ru))
                                                                .font(font_reg(TEXT_CAPTION))
                                                                .color(p.text_secondary),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.add_space(7.0);
                                                    ui.label(
                                                        RichText::new(t(
                                                            ru,
                                                            "ЧТО ИЗМЕНИТСЯ",
                                                            "WHAT CHANGES",
                                                        ))
                                                        .font(font_semi(10.0))
                                                        .color(p.text_secondary),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(rec.effect(ru))
                                                                .font(font_reg(TEXT_CAPTION))
                                                                .color(p.text_secondary),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.add_space(7.0);
                                                    egui::Frame::none()
                                                        .fill(p.surface)
                                                        .stroke(Stroke::new(1.0_f32, p.border))
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(9.0, 7.0))
                                                        .show(ui, |ui| {
                                                            ui.set_width(ui.available_width());
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(
                                                                        reversibility_text(ru, &rec),
                                                                    )
                                                                    .font(font_reg(TEXT_CAPTION))
                                                                    .color(p.text_secondary),
                                                                )
                                                                .wrap(),
                                                            );
                                                        });
                                                    ui.add_space(8.0);
                                                    let before_action = action.is_some();
                                                    if rec.id == RecId::Doh {
                                                        self.dpi_doh_controls_ui(
                                                            ui,
                                                            &p,
                                                            ru,
                                                            true,
                                                            &mut action,
                                                        );
                                                    } else {
                                                        self.dpi_fix_rec_actions_ui(
                                                            ui,
                                                            &p,
                                                            ru,
                                                            &rec,
                                                            &mut action,
                                                            busy_ui,
                                                            true,
                                                        );
                                                    }
                                                    step_action_open =
                                                        !before_action && action.is_some();
                                                    ui.add_space(4.0);
                                                    let done = self
                                                        .dpi_fix
                                                        .wizard
                                                        .as_ref()
                                                        .map(|w| w.is_done(current))
                                                        .unwrap_or(false);
                                                    if !done {
                                                        if draw_link_label(
                                                            ui,
                                                            &p,
                                                            t(ru, "Пропустить шаг", "Skip this step"),
                                                        ) {
                                                            skip_current = true;
                                                        }
                                                    }
                                                    ui.add_space(8.0);
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 8.0;
                                                        if draw_btn(
                                                            ui,
                                                            &p,
                                                            t(ru, "Назад", "Back"),
                                                            BtnKind::Normal,
                                                            current > 0,
                                                        ) {
                                                            nav = -1;
                                                        }
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                let is_last = current + 1 >= count;
                                                                let next_label = if is_last {
                                                                    t(ru, "Готово", "Done")
                                                                } else {
                                                                    t(ru, "Далее", "Next")
                                                                };
                                                                if draw_btn(
                                                                    ui,
                                                                    &p,
                                                                    next_label,
                                                                    if is_last {
                                                                        BtnKind::Primary
                                                                    } else {
                                                                        BtnKind::Normal
                                                                    },
                                                                    true,
                                                                ) {
                                                                    nav = if is_last {
                                                                        2
                                                                    } else {
                                                                        1
                                                                    };
                                                                }
                                                            },
                                                        );
                                                    });
                                                });
                                            });
                                        });
                                });
                            });
                        draw_separator(ui, &p, 0.0, 0.0);

                        // ---- Footer: applied steps + journal link --------
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(20.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let applied: Vec<String> = self
                                        .dpi_fix
                                        .wizard
                                        .as_ref()
                                        .map(|w| w.applied_records.clone())
                                        .unwrap_or_default();
                                    let latest = applied.last().and_then(|id| {
                                        self.dpi_fix.record_by_id(id).cloned()
                                    });
                                    if let Some(rec) = latest {
                                        let active = rec.is_active();
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(12.0, 16.0),
                                            Sense::hover(),
                                        );
                                        if active {
                                            ui.painter().circle_filled(
                                                rect.center(),
                                                3.5,
                                                p.success,
                                            );
                                        }
                                        let line = if active {
                                            format!(
                                                "Применено: DoH для «{}» ({}) · {}",
                                                rec.adapter_name,
                                                rec.display_servers(),
                                                rec.created_at
                                            )
                                        } else {
                                            format!(
                                                "Изменение DNS для «{}» отменено · {}",
                                                rec.adapter_name, rec.reverted_at
                                            )
                                        };
                                        ui.label(
                                            RichText::new(line)
                                                .font(font_reg(TEXT_CAPTION))
                                                .color(if active {
                                                    p.success
                                                } else {
                                                    p.text_secondary
                                                }),
                                        );
                                        if active {
                                            if draw_link_label(
                                                ui,
                                                &p,
                                                t(ru, "Отменить", "Undo"),
                                            ) {
                                                action =
                                                    Some(Action::DpiRevertDns(rec.id.clone()));
                                            }
                                        } else {
                                            ui.label(
                                                RichText::new(format!(
                                                    "· {}",
                                                    t(ru, "отменено", "undone")
                                                ))
                                                .font(font_reg(TEXT_CAPTION))
                                                .color(p.text_secondary),
                                            );
                                        }
                                    } else {
                                        ui.label(
                                            RichText::new(t(
                                                ru,
                                                "Исправления применяются только по кнопке; журнал хранится локально.",
                                                "Fixes are applied only by button; the journal is stored locally.",
                                            ))
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let n = self.dpi_fix.records.len();
                                            let label = if ru {
                                                format!("Журнал действий · {n} →")
                                            } else {
                                                format!("Action log · {n} →")
                                            };
                                            if draw_link_label(ui, &p, &label) {
                                                open_log = true;
                                            }
                                        },
                                    );
                                });
                            });
                    });
                let _ = frame;
            });

        // ---- Apply collected UI intents ---------------------------------
        if let Some(i) = clicked_step {
            if let Some(w) = self.dpi_fix.wizard.as_mut() {
                w.current = i.min(w.steps.len().saturating_sub(1));
                w.confirm_doh = false;
            }
        }
        if nav == -1 {
            if let Some(w) = self.dpi_fix.wizard.as_mut() {
                w.current = w.current.saturating_sub(1);
                w.confirm_doh = false;
            }
        } else if nav == 1 {
            if let Some(w) = self.dpi_fix.wizard.as_mut() {
                w.current = (w.current + 1).min(w.steps.len().saturating_sub(1));
                w.confirm_doh = false;
            }
        } else if nav == 2 {
            close_wizard = true;
        }
        if skip_current {
            if let Some(w) = self.dpi_fix.wizard.as_mut() {
                let idx = w.current;
                w.mark_skipped(idx);
                if idx + 1 < w.steps.len() {
                    w.current = idx + 1;
                } else {
                    close_wizard = true;
                }
                w.confirm_doh = false;
            }
        }
        if step_action_open {
            let keep_open = matches!(
                action,
                Some(Action::DpiApplyDoh(..)) | Some(Action::DpiRevertDns(_))
            );
            if !keep_open {
                let idx = self.dpi_fix.wizard.as_ref().map(|w| w.current);
                if let (Some(w), Some(idx)) = (self.dpi_fix.wizard.as_mut(), idx) {
                    w.mark_done(idx);
                }
                let _ = idx;
                close_wizard = true;
            }
        }
        if open_log {
            self.dpi_fix.log_open = true;
            close_wizard = true;
        }
        if close_wizard || esc {
            self.dpi_fix.wizard = None;
            if self.dpi_fix.busy != Some(DpiFixBusy::Apply) {
                self.dpi_fix.pending_wizard_step = None;
            }
            // Action from the last frame still needs to run if requested before close.
        }
        if let Some(a) = action {
            self.apply_action(a);
        }
    }
}
