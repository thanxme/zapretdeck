//! "What's new" UI: the release-notes modal (version history) and the
//! one-time dialog shown after the application was updated.
//!
//! Both use the same modal presentation as the other dialogs in `dialogs.rs`:
//! a dimmed backdrop, a centered card, a scrollable body and a footer button.
use super::*;
use eframe::egui;
use egui::{Color32, Margin, RichText, Rounding, Sense, Stroke};

impl App {
    /// Modal shown once after the app starts in a newer version. The caller
    /// has already persisted `settings.last_seen_version`.
    pub(super) fn show_whats_new_modal(&mut self) {
        let ru = self.settings.lang == "ru";
        let Some(note) = core::find_release_note(core::APP_VERSION) else {
            return;
        };
        let body = core::release_note_plain(&note, ru);
        if body.trim().is_empty() {
            return;
        }
        let title = if ru {
            format!("Что нового в ZapretDeck {}", core::APP_VERSION)
        } else {
            format!("What's new in ZapretDeck {}", core::APP_VERSION)
        };
        self.modal = Some(Modal {
            title,
            body,
            cmds: vec![
                (
                    self.lv("Все изменения", "Full changelog").to_string(),
                    ModalCmd::OpenChangelog,
                ),
                (self.lv("Закрыть", "Close").to_string(), ModalCmd::Close),
            ],
        });
    }

    /// Modal "What's new" with the full version history. Mirrors
    /// `draw_modal` (dim layer, click blocker, centered card, Esc/outside
    /// click to close), but renders the structured release notes body.
    pub(super) fn draw_changelog_window(&mut self, ctx: &egui::Context) {
        if !self.changelog_open {
            self.changelog_prev_open = false;
            return;
        }
        // A generic dialog takes priority over the changelog.
        if self.modal.is_some() {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let outside_allowed = self.changelog_prev_open;
        self.changelog_prev_open = true;
        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("changelog_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        let content_w = (screen.width() * 0.60 - 40.0).clamp(280.0, 640.0);
        let body_h = (screen.height() * 0.55).clamp(160.0, 520.0);
        let mut close = false;
        let mut dialog_rect = egui::Rect::NOTHING;
        egui::Area::new(egui::Id::new("changelog_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("changelog_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(content_w + 40.0);
                let frame = egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(content_w);
                        ui.label(
                            RichText::new(if ru { "Что нового" } else { "What's new" })
                                .font(font_semi(TEXT_SECTION))
                                .color(p.text),
                        );
                        ui.add_space(12.0);
                        style_floating_scroll(ui, &p);
                        let scroll = egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                            .id_salt("changelog_body")
                            .max_height(body_h)
                            .auto_shrink([false, true]);
                        scroll.show(ui, |ui| {
                            // Reserve a right gutter so the floating scrollbar
                            // never covers text or the "current" badge.
                            let content_w =
                                (ui.available_width() - SCROLL_CONTENT_GUTTER).max(160.0);
                            ui.set_width(content_w);
                            draw_changelog_entries(ui, &p, ru);
                        });
                        ui.add_space(14.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if ru { "Закрыть" } else { "Close" };
                            if draw_btn(ui, &p, label, BtnKind::Normal, true) {
                                close = true;
                            }
                        });
                    });
                dialog_rect = frame.response.rect;
            });

        if !close && esc {
            close = true;
        }
        if !close && outside_allowed {
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer
                        .interact_pos()
                        .map_or(false, |pos| !dialog_rect.contains(pos))
            });
            if clicked_outside {
                close = true;
            }
        }
        if close {
            self.changelog_open = false;
            self.changelog_prev_open = false;
        }
    }
}

/// Version history: newest release first, the current version is marked.
fn draw_changelog_entries(ui: &mut egui::Ui, p: &Palette, ru: bool) {
    let notes = core::release_notes();
    if notes.is_empty() {
        draw_muted(
            ui,
            p,
            if ru {
                "Список изменений пока пуст."
            } else {
                "No release notes yet."
            },
        );
        return;
    }
    for (idx, note) in notes.iter().enumerate() {
        if idx > 0 {
            ui.add_space(10.0);
            draw_separator(ui, p, 6.0, 6.0);
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("ZapretDeck v{}", note.version))
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
            );
            ui.label(
                RichText::new(format!("· {}", note.date_display()))
                    .font(font_reg(TEXT_MUTED))
                    .color(p.text_secondary),
            );
            if note.version == core::APP_VERSION {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::Frame::none()
                        .fill(p.accent_soft)
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(9.0, 3.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(if ru { "текущая" } else { "current" })
                                    .font(font_reg(11.5))
                                    .color(p.accent),
                            );
                        });
                });
            }
        });
        ui.add_space(2.0);
        draw_release_body(ui, p, note.body(ru));
    }
}

/// Renders the markdown-lite release notes body: `## Heading`, `- item`
/// bullets and plain paragraphs. The first paragraph is muted as a subtitle.
fn draw_release_body(ui: &mut egui::Ui, p: &Palette, body: &str) {
    let mut leading = true;
    for raw in body.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            ui.add_space(4.0);
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            leading = false;
            ui.add_space(4.0);
            ui.label(
                RichText::new(h.trim())
                    .font(font_semi(TEXT_BODY))
                    .color(p.text),
            );
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            leading = false;
            ui.add(
                egui::Label::new(
                    RichText::new(format!("•  {}", item.trim()))
                        .font(font_reg(TEXT_BODY))
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add_space(1.0);
            continue;
        }
        let color = if leading { p.text_secondary } else { p.text };
        leading = false;
        ui.add(
            egui::Label::new(
                RichText::new(line.trim())
                    .font(font_reg(TEXT_BODY))
                    .color(color),
            )
            .wrap(),
        );
    }
}
