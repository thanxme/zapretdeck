//! "What's new" UI: the release-notes window (version history) and the
//! one-time dialog shown after the application was updated.
use super::*;
use eframe::egui;
use egui::{RichText, Rounding, Stroke};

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

    /// Embedded "What's new" window with the full version history.
    pub(super) fn draw_changelog_window(&mut self, ctx: &egui::Context) {
        if !self.changelog_open {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        if self.modal.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.changelog_open = false;
            return;
        }
        let title = if ru { "Что нового" } else { "What's new" };
        let screen = ctx.screen_rect();
        let default_w = 680.0_f32.min((screen.width() - 32.0).max(420.0));
        let body_h = (screen.height() * 0.62).clamp(240.0, 600.0);
        let default_h = (body_h + 96.0).min((screen.height() - 48.0).max(320.0));
        let default_pos = egui::pos2(
            (screen.center().x - default_w / 2.0).max(screen.left() + 12.0),
            screen.top() + 48.0,
        );
        let mut open = true;
        egui::Window::new(title)
            .id(egui::Id::new("changelog_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(default_pos)
            .default_size([default_w, default_h])
            .min_size([420.0, 320.0])
            .frame(
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(16.0)),
            )
            .show(ctx, |ui| {
                ui.set_width(ui.available_width());
                self.draw_changelog_content(ui, &p, ru, body_h);
            });
        if !open {
            self.changelog_open = false;
        }
    }

    fn draw_changelog_content(&mut self, ui: &mut egui::Ui, p: &Palette, ru: bool, body_h: f32) {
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
        egui::ScrollArea::vertical()
            .id_salt("changelog_scroll")
            .max_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (idx, note) in notes.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(10.0);
                        draw_separator(ui, p, 6.0, 6.0);
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("ZapretDeck v{}", note.version))
                                .font(font_semi(16.0))
                                .color(p.text),
                        );
                        ui.label(
                            RichText::new(format!("· {}", note.date_display()))
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        );
                        if note.version == core::APP_VERSION {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    egui::Frame::none()
                                        .fill(p.accent_soft)
                                        .rounding(Rounding::same(10.0))
                                        .inner_margin(Margin::symmetric(9.0, 3.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(if ru {
                                                    "текущая"
                                                } else {
                                                    "current"
                                                })
                                                .font(font_reg(11.5))
                                                .color(p.accent),
                                            );
                                        });
                                },
                            );
                        }
                    });
                    ui.add_space(2.0);
                    draw_release_body(ui, p, note.body(ru));
                }
            });
        ui.add_space(10.0);
        let mut close_clicked = false;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if ru { "Закрыть" } else { "Close" };
            if draw_btn(ui, p, label, BtnKind::Normal, true) {
                close_clicked = true;
            }
        });
        if close_clicked {
            self.changelog_open = false;
        }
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
