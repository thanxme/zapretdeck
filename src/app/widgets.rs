//! Reusable UI widgets and drawing primitives.
//!
//! All controls are painted manually to keep the compact WPF-like look of
//! ZapretDeck: buttons and chips, toggles, cards, key/value rows, inputs, list
//! editors, tooltips and integrity blocks. Functions here only draw and report
//! clicks; they never change application state.
use super::*;
use crate::{core, lists};
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};

// ===================== Buttons, chips and focus rings =====================

#[derive(Clone, Copy, PartialEq)]
pub(super) enum BtnKind {
    Normal,
    Primary,
    Danger,
    DangerOutline,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum BtnAlign {
    Center,
}

pub(super) fn paint_focus_ring(ui: &egui::Ui, p: &Palette, rect: egui::Rect, radius: f32) {
    ui.painter().rect_stroke(
        rect.expand(2.0),
        Rounding::same(radius + 2.0),
        Stroke::new(2.0_f32, p.accent),
    );
}

/// Button styled like the WPF `Button` / `PrimaryButton` templates.
pub(super) fn draw_button_impl(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    kind: BtnKind,
    width: Option<f32>,
    enabled: bool,
    align: BtnAlign,
    icon: Option<&str>,
) -> egui::Response {
    let font = if kind == BtnKind::Primary {
        font_semi(TEXT_BODY)
    } else {
        font_reg(TEXT_BODY)
    };
    let base_text = match kind {
        BtnKind::Primary | BtnKind::Danger => p.text_on_accent,
        BtnKind::DangerOutline => p.error,
        BtnKind::Normal => p.text,
    };
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), base_text));
    let pad = egui::vec2(14.0, 8.0);
    let icon_gap = if icon.is_some() { 19.0 } else { 0.0 };
    let natural = gal.size().x + pad.x * 2.0 + icon_gap;
    let w = width
        .map(|w| w.max(gal.size().x + 20.0 + icon_gap))
        .unwrap_or(natural);
    let h = (gal.size().y + pad.y * 2.0).max(33.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label)
    });
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let fill = match kind {
        BtnKind::Primary => {
            if hovered {
                p.accent_solid_hover
            } else {
                p.accent_solid
            }
        }
        BtnKind::Danger => {
            if hovered {
                c(0xC4, 0x2B, 0x2B)
            } else {
                c(0xB9, 0x1C, 0x1C)
            }
        }
        BtnKind::DangerOutline | BtnKind::Normal => {
            if hovered {
                p.surface_alt
            } else {
                p.surface
            }
        }
    };
    let fill = if !enabled {
        p.surface_alt
    } else if pressed {
        fill.gamma_multiply(0.85)
    } else {
        fill
    };
    let stroke = if !enabled || kind == BtnKind::Normal {
        Stroke::new(1.0_f32, p.border)
    } else if kind == BtnKind::DangerOutline {
        Stroke::new(1.0_f32, p.error)
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect_filled(rect, Rounding::same(8.0), fill);
    if stroke != Stroke::NONE {
        ui.painter()
            .rect_stroke(rect, Rounding::same(8.0), stroke);
    }
    let color = if enabled {
        base_text
    } else {
        p.text_secondary.gamma_multiply(0.85)
    };
    if let Some(glyph) = icon {
        let total = 13.0 + 6.0 + gal.size().x;
        let x0 = rect.center().x - total * 0.5;
        let cy = rect.center().y;
        ui.painter().text(
            egui::pos2(x0, cy),
            egui::Align2::LEFT_CENTER,
            glyph,
            font_icon(12.5),
            color,
        );
        ui.painter().text(
            egui::pos2(x0 + 19.0, cy),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            color,
        );
    } else {
        let (pos, anchor) = match align {
            BtnAlign::Center => (rect.center(), egui::Align2::CENTER_CENTER),
        };
        ui.painter().text(pos, anchor, label, font, color);
    }
    if enabled && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub(super) fn draw_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    kind: BtnKind,
    width: Option<f32>,
    enabled: bool,
    align: BtnAlign,
) -> egui::Response {
    draw_button_impl(ui, p, label, kind, width, enabled, align, None)
}

/// Compact section chip with an optional leading icon, used in page headers
/// for quick jumps between sections.
pub(super) fn draw_chip(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    kind: BtnKind,
    icon: Option<&str>,
) -> bool {
    draw_button_impl(
        ui,
        p,
        label,
        kind,
        None,
        true,
        BtnAlign::Center,
        icon,
    )
    .clicked()
}
pub(super) fn draw_btn(ui: &mut egui::Ui, p: &Palette, label: &str, kind: BtnKind, enabled: bool) -> bool {
    draw_button(ui, p, label, kind, None, enabled, BtnAlign::Center).clicked()
}

pub(super) fn draw_btn_w(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    kind: BtnKind,
    width: f32,
    enabled: bool,
) -> bool {
    draw_button(ui, p, label, kind, Some(width), enabled, BtnAlign::Center).clicked()
}

// ===================== Toggles, checkboxes and radio buttons =====================

/// Toggle switch from Themes/Styles.xaml (`ToggleSwitch`).
pub(super) fn draw_toggle(ui: &mut egui::Ui, p: &Palette, value: &mut bool, label: &str) -> bool {
    let enabled = ui.is_enabled();
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(46.0 + 12.0 + gal.size().x, 26.0),
        sense,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, label)
    });
    let hovered = enabled && resp.hovered();
    let track = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 12.0),
        egui::vec2(46.0, 24.0),
    );
    let fill = if *value {
        if hovered {
            p.accent_hover
        } else {
            p.accent
        }
    } else {
        p.border
    };
    let fill = if enabled { fill } else { fill.gamma_multiply(0.65) };
    ui.painter()
        .rect_filled(track, Rounding::same(12.0), fill);
    let thumb_x = if *value {
        track.right() - 4.0 - 9.0
    } else {
        track.left() + 4.0 + 9.0
    };
    ui.painter().circle_filled(
        egui::pos2(thumb_x, track.center().y),
        9.0,
        if enabled {
            Color32::WHITE
        } else {
            p.text_secondary.gamma_multiply(0.75)
        },
    );
    ui.painter().text(
        egui::pos2(track.right() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font_reg(TEXT_BODY),
        if enabled {
            p.text
        } else {
            p.text_secondary.gamma_multiply(0.75)
        },
    );
    if enabled && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    if enabled && resp.clicked() {
        *value = !*value;
        return true;
    }
    false
}

/// Compact checkbox used for selecting several independent checks.
pub(super) fn draw_check(ui: &mut egui::Ui, p: &Palette, value: &mut bool, label: &str) -> bool {
    let enabled = ui.is_enabled();
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(18.0 + 8.0 + gal.size().x, 24.0),
        sense,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, label)
    });
    let hovered = enabled && resp.hovered();
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 9.0),
        egui::vec2(18.0, 18.0),
    );
    let fill = if *value {
        if hovered { p.accent_hover } else { p.accent }
    } else if hovered {
        p.surface_alt
    } else {
        p.surface
    };
    let fill = if enabled { fill } else { fill.gamma_multiply(0.65) };
    let stroke = Stroke::new(
        1.2_f32,
        if hovered { p.accent } else { p.border },
    );
    let stroke = if enabled {
        stroke
    } else {
        Stroke::new(1.2_f32, p.border.gamma_multiply(0.65))
    };
    let painter = ui.painter();
    painter.rect_filled(box_rect, Rounding::same(4.0), fill);
    painter.rect_stroke(box_rect, Rounding::same(4.0), stroke);
    if *value {
        let c = box_rect.center();
        let pts = vec![
            egui::pos2(c.x - 4.0, c.y + 0.2),
            egui::pos2(c.x - 1.0, c.y + 3.2),
            egui::pos2(c.x + 4.4, c.y - 3.0),
        ];
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(
                1.8_f32,
                if enabled {
                    p.text_on_accent
                } else {
                    p.text_secondary
                },
            ),
        ));
    }
    painter.galley(
        egui::pos2(box_rect.right() + 8.0, rect.center().y - gal.size().y * 0.5),
        gal,
        if enabled {
            p.text
        } else {
            p.text_secondary.gamma_multiply(0.75)
        },
    );
    if enabled && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 5.0);
    }
    if enabled && resp.clicked() {
        *value = !*value;
        true
    } else {
        false
    }
}

/// Radio button matching the WPF default radio style.
pub(super) fn draw_radio(ui: &mut egui::Ui, p: &Palette, selected: bool, label: &str) -> bool {
    let enabled = ui.is_enabled();
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0 + 7.0 + gal.size().x, 22.0), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, selected, label)
    });
    let center = egui::pos2(rect.left() + 8.0, rect.center().y);
    let hovered = enabled && resp.hovered();
    let ring = if hovered { p.accent } else { p.border };
    let ring = if enabled { ring } else { ring.gamma_multiply(0.65) };
    ui.painter().circle_filled(center, 8.0, p.surface.gamma_multiply(if enabled { 1.0 } else { 0.7 }));
    ui.painter()
        .circle_stroke(center, 7.5, Stroke::new(1.5_f32, ring));
    if selected {
        ui.painter().circle_filled(
            center,
            4.0,
            if enabled { p.accent } else { p.accent.gamma_multiply(0.65) },
        );
    }
    ui.painter().text(
        egui::pos2(rect.left() + 23.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font_reg(TEXT_BODY),
        if enabled {
            p.text
        } else {
            p.text_secondary.gamma_multiply(0.75)
        },
    );
    if enabled && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    enabled && resp.clicked()
}

// ===================== Scrollbars, tooltips and log formatting =====================

/// The single scrollbar style shared by every scroll area in the app: pages,
/// sidebar, dialogs, help, strategies, the finder, logs and the list editor.
/// A slim 7 px floating rounded handle visible on any surface.
pub(super) fn style_floating_scroll(ui: &mut egui::Ui, p: &Palette) {
    let handle = |alpha: u8| {
        Color32::from_rgba_unmultiplied(
            p.text_secondary.r(),
            p.text_secondary.g(),
            p.text_secondary.b(),
            alpha,
        )
    };
    let vis = ui.visuals_mut();
    vis.widgets.inactive.bg_fill = handle(96);
    vis.widgets.hovered.bg_fill = handle(176);
    vis.widgets.active.bg_fill = p.accent;
    vis.widgets.inactive.rounding = Rounding::same(4.0);
    vis.widgets.hovered.rounding = Rounding::same(4.0);
    vis.widgets.active.rounding = Rounding::same(4.0);
    let scroll = &mut ui.style_mut().spacing.scroll;
    scroll.floating = true;
    scroll.foreground_color = false;
    scroll.bar_width = 7.0;
    scroll.floating_width = 7.0;
    scroll.bar_inner_margin = 2.0;
    scroll.bar_outer_margin = 2.0;
    scroll.handle_min_length = 28.0;
    scroll.floating_allocated_width = 0.0;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.interact_background_opacity = 0.0;
    scroll.dormant_handle_opacity = 1.0;
    scroll.active_handle_opacity = 1.0;
    scroll.interact_handle_opacity = 1.0;
}

/// Rectangle of the floating scrollbar handle column at `right`.
pub(super) fn floating_bar_x(right: f32) -> (f32, f32) {
    (
        right - RESULTS_SCROLL_PAD - RESULTS_SCROLL_BAR_W,
        right - RESULTS_SCROLL_PAD,
    )
}

/// `YYYY-MM-DD` -> `DD.MM.YYYY` for log day-mark tooltips.
pub(super) fn format_log_day(day: &str) -> String {
    if let (Some(y), Some(m), Some(d)) = (
        day.get(0..4),
        day.get(5..7),
        day.get(8..10),
    ) {
        if [y, m, d].iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
            return format!("{d}.{m}.{y}");
        }
    }
    day.to_string()
}

/// Shows a tooltip for the first mark under the pointer.
pub(super) fn show_marks_tooltip(ui: &egui::Ui, marks: &[(egui::Rect, &str)], id_key: &'static str) {
    let Some(pos) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    for (idx, (rect, tip)) in marks.iter().enumerate() {
        if rect.contains(pos) {
            let _ = egui::show_tooltip_at_pointer(
                ui.ctx(),
                ui.layer_id(),
                egui::Id::new((id_key, idx)),
                |ui| {
                    ui.label(*tip);
                },
            );
            break;
        }
    }
}

// ===================== Cards, headings, key/value rows and hints =====================

pub(super) fn draw_category(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font_semi(TEXT_SECTION))
            .color(p.text),
    );
    ui.add_space(10.0);
}

pub(super) fn draw_card_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font_semi(TEXT_CARD))
            .color(p.text),
    );
    ui.add_space(10.0);
}

/// Full-width Expand/Collapse button used by every log card. It always sits
/// below the disk-logging toggle when collapsed and below the log field when
/// expanded, so the disk-logging settings are never hidden.
pub(super) fn draw_log_toggle_button(ui: &mut egui::Ui, p: &Palette, label: &str) -> bool {
    let w_full = (ui.available_width() - 2.0).max(120.0);
    draw_btn_w(ui, p, label, BtnKind::Normal, w_full, true)
}

pub(super) fn draw_muted(ui: &mut egui::Ui, p: &Palette, text: impl AsRef<str>) {
    let text = text.as_ref();
    ui.add(
        egui::Label::new(RichText::new(text).size(TEXT_MUTED).color(p.text_secondary)).wrap(),
    );
}

/// Two-line dropdown row for a fake: friendly title + muted file name(s).
pub(super) fn fake_option_job(entry: &FakeEntry, p: &Palette, wrap_width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.append(
        &entry.title,
        0.0,
        egui::TextFormat {
            font_id: font_reg(TEXT_BODY),
            color: p.text,
            ..Default::default()
        },
    );
    job.append(
        &format!("\n{}", entry.files.join(", ")),
        0.0,
        egui::TextFormat {
            font_id: font_mono(TEXT_MONO_SMALL),
            color: p.text_secondary,
            ..Default::default()
        },
    );
    job
}

/// A labelled field row in the fake "passport" card.
pub(super) fn draw_fake_field(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    mono: bool,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(78.0, 17.0), Sense::hover());
        ui.painter().text(
            egui::pos2(rect.left(), rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font_reg(TEXT_CAPTION),
            p.text_secondary,
        );
        let font = if mono {
            font_mono(TEXT_MONO_SMALL)
        } else {
            font_reg(TEXT_MUTED)
        };
        let color = if mono { p.text_secondary } else { p.text };
        ui.add(
            egui::Label::new(RichText::new(value).font(font).color(color)).wrap(),
        );
    });
}

pub(super) fn draw_separator(ui: &mut egui::Ui, p: &Palette, top: f32, bottom: f32) {
    ui.add_space(top);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, p.border);
    ui.add_space(bottom);
}

pub(super) fn draw_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::same(18.0))
        .show(ui, |ui| {
            // Horizontal gaps inside cards are set explicitly with
            // `ui.add_space`; keeping the automatic item spacing at zero stops
            // the implicit gaps from adding up and making the card wider than
            // the page content (which pushed it past the right edge).
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Like `draw_card`, but can enforce a minimum outer height (used to make the
/// two cards in the first overview row the same height) and returns the
/// resulting outer height.
pub(super) fn draw_card_tall<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    min_outer_h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, f32) {
    let resp = egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::same(18.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.set_width(ui.available_width());
            if min_outer_h > 0.0 {
                // Frame inner margin is 18 px top + 18 px bottom = 36 px.
                ui.set_min_height((min_outer_h - 36.0).max(0.0));
            }
            add(ui)
        });
    (resp.inner, resp.response.rect.height())
}

/// Measures the width a key/value label needs in the label column. Hints ("?")
/// add a fixed slot so the value column stays aligned on every row.
pub(super) fn kv_label_extent(
    ui: &egui::Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
) -> f32 {
    let w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text_secondary)
            .size()
            .x
    });
    w + if hint.is_some() { 34.0 } else { 0.0 }
}

/// Computes a shared label column width for a group of key/value rows.
pub(super) fn kv_column_width(
    ui: &egui::Ui,
    p: &Palette,
    labels: &[(&str, Option<&str>)],
) -> f32 {
    labels
        .iter()
        .map(|(label, hint)| kv_label_extent(ui, p, label, *hint))
        .fold(0.0_f32, f32::max)
        + 12.0
}

pub(super) fn draw_kv(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    dot: Option<Color32>,
    value_color: Option<Color32>,
    hint: Option<&str>,
) -> bool {
    let label_w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text_secondary)
            .size()
            .x
    });
    let label_col = label_w + 10.0 + if hint.is_some() { 32.0 } else { 0.0 };
    draw_kv_col(
        ui,
        p,
        label,
        value,
        label_col,
        dot.is_some(),
        dot,
        value_color,
        hint,
    )
}

/// Key/value row with an explicit label column width and an optional reserved
/// status-dot column, so values line up vertically across sibling rows.
pub(super) fn draw_kv_col(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    label_col: f32,
    reserve_dot: bool,
    dot: Option<Color32>,
    value_color: Option<Color32>,
    hint: Option<&str>,
) -> bool {
    let label_gal = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text_secondary)
    });
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter().text(
        egui::pos2(rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font_reg(TEXT_BODY),
        p.text_secondary,
    );
    let mut clicked = false;
    if let Some(tip) = hint {
        let hx = rect.left() + label_gal.size().x + 10.0;
        let hr = egui::Rect::from_center_size(
            egui::pos2(hx + 12.0, rect.center().y),
            egui::vec2(24.0, 24.0),
        );
        let resp = ui.interact(hr, ui.id().with(("kv_hint", label)), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip)
        });
        let active = resp.hovered() || resp.has_focus();
        let bg = if active { p.accent_soft } else { p.surface_alt };
        let fg = if active { p.accent } else { p.text_secondary };
        ui.painter().circle_filled(hr.center(), 10.0, bg);
        ui.painter().text(
            hr.center(),
            egui::Align2::CENTER_CENTER,
            "?",
            font_semi(TEXT_CAPTION),
            fg,
        );
        if resp.has_focus() {
            ui.painter()
                .circle_stroke(hr.center(), 12.0, Stroke::new(2.0_f32, p.accent));
        }
        clicked = resp.on_hover_text(tip).clicked();
    }
    let col_x = rect.left() + label_col;
    if reserve_dot {
        if let Some(color) = dot {
            ui.painter()
                .circle_filled(egui::pos2(col_x + 4.5, rect.center().y), 4.5, color);
        }
    }
    let value_x = col_x + if reserve_dot { 16.0 } else { 0.0 };
    ui.painter().text(
        egui::pos2(value_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        value,
        font_semi(TEXT_BODY),
        value_color.unwrap_or(p.text),
    );
    clicked
}

/// Status-card key/value row with a small accent action link on the right.
/// Used to tie the "Целостность" status value to the file check.
#[allow(dead_code)]
pub(super) fn draw_kv_action(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    dot: Option<Color32>,
    value_color: Option<Color32>,
    action_label: &str,
) -> bool {
    let label_w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), font_reg(TEXT_BODY), p.text_secondary)
            .size()
            .x
    });
    draw_kv_action_col(
        ui,
        p,
        label,
        value,
        label_w + 10.0,
        dot.is_some(),
        dot,
        value_color,
        action_label,
    )
}

/// Aligned variant of `draw_kv_action` sharing the card label/dot columns.
pub(super) fn draw_kv_action_col(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    label_col: f32,
    reserve_dot: bool,
    dot: Option<Color32>,
    value_color: Option<Color32>,
    action_label: &str,
) -> bool {
    let _ = label;
    let action_font = font_semi(TEXT_MUTED);
    let action_gal = ui.fonts(|f| {
        f.layout_no_wrap(action_label.to_owned(), action_font.clone(), p.accent)
    });
    let value_font = font_semi(TEXT_BODY);
    let val_color = value_color.unwrap_or(p.text);
    let value_gal = ui.fonts(|f| {
        f.layout_no_wrap(value.to_owned(), value_font.clone(), val_color)
    });
    let dot_w = if reserve_dot { 9.0 + 7.0 } else { 0.0 };
    let value_x = label_col + dot_w;
    let action_w = action_gal.size().x + 8.0;
    let wrap = value_x + value_gal.size().x + 8.0 + action_w > ui.available_width();
    let row_h = if wrap { 48.0 } else { 24.0 };
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
    let text_y = if wrap { rect.top() + 14.0 } else { rect.center().y };
    ui.painter().text(
        egui::pos2(rect.left(), text_y),
        egui::Align2::LEFT_CENTER,
        label,
        font_reg(TEXT_BODY),
        p.text_secondary,
    );
    let col_x = rect.left() + label_col;
    if reserve_dot {
        if let Some(color) = dot {
            ui.painter()
                .circle_filled(egui::pos2(col_x + 4.5, text_y), 4.5, color);
        }
    }
    let value_pos_x = rect.left() + value_x;
    ui.painter().text(
        egui::pos2(value_pos_x, text_y),
        egui::Align2::LEFT_CENTER,
        value,
        value_font,
        val_color,
    );
    let hit = if wrap {
        egui::Rect::from_min_max(
            egui::pos2(rect.right() - action_w, rect.top() + 24.0),
            egui::pos2(rect.right(), rect.bottom()),
        )
    } else {
        egui::Rect::from_min_max(
            egui::pos2(rect.right() - action_gal.size().x - 8.0, rect.top() + 1.0),
            egui::pos2(rect.right(), rect.bottom() - 1.0),
        )
    };
    let resp = ui.interact(hit, ui.id().with(("kv_action", label)), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, action_label)
    });
    let color = if resp.hovered() {
        p.accent_hover
    } else {
        p.accent
    };
    let action_y = hit.center().y;
    ui.painter().text(
        egui::pos2(hit.right() - 2.0, action_y),
        egui::Align2::RIGHT_CENTER,
        action_label,
        action_font,
        color,
    );
    if resp.hovered() || resp.has_focus() {
        ui.painter().line_segment(
            [
                egui::pos2(hit.left() + 2.0, action_y + 8.0),
                egui::pos2(hit.right() - 2.0, action_y + 8.0),
            ],
            Stroke::new(1.0_f32, color),
        );
    }
    if resp.has_focus() {
        paint_focus_ring(ui, p, hit, 4.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub(super) fn draw_link_label(ui: &mut egui::Ui, p: &Palette, label: &str) -> bool {
    let font = font_reg(TEXT_MUTED);
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), p.accent));
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(gal.size().x + 12.0, 24.0),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Link, true, label)
    });
    let color = if resp.hovered() {
        p.accent_hover
    } else {
        p.accent
    };
    ui.painter().text(
        egui::pos2(rect.left() + 4.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    if resp.hovered() || resp.has_focus() {
        ui.painter().line_segment(
            [
                egui::pos2(rect.left() + 4.0, rect.center().y + 7.5),
                egui::pos2(rect.right() - 8.0, rect.center().y + 7.5),
            ],
            Stroke::new(1.0_f32, color),
        );
    }
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 4.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

// ===================== File integrity blocks =====================

pub(super) fn draw_integrity_list(
    ui: &mut egui::Ui,
    p: &Palette,
    items: &[String],
    marker: &str,
    marker_color: Color32,
    exclude_label: Option<&str>,
    exclude_clicked: &mut Option<String>,
) {
    for item in items.iter() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(label) = exclude_label {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if draw_link_label(ui, p, label) {
                        *exclude_clicked = Some(item.clone());
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(marker)
                                .font(font_mono(TEXT_MONO))
                                .color(marker_color),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(item)
                                    .font(font_mono(TEXT_MONO))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                });
            } else {
                ui.label(
                    RichText::new(marker)
                        .font(font_mono(TEXT_MONO))
                        .color(marker_color),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(item)
                            .font(font_mono(TEXT_MONO))
                            .color(p.text),
                    )
                    .wrap(),
                );
            }
        });
    }
}

pub(super) fn draw_integrity_section(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    items: &[String],
    marker: &str,
    marker_color: Color32,
    note: Option<&str>,
    exclude_label: Option<&str>,
    exclude_clicked: &mut Option<String>,
) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title)
            .font(font_semi(TEXT_BODY))
            .color(p.text),
    );
    if let Some(note) = note {
        draw_muted(ui, p, note);
    }
    ui.add_space(4.0);
    draw_integrity_list(
        ui,
        p,
        items,
        marker,
        marker_color,
        exclude_label,
        exclude_clicked,
    );
}

pub(super) fn integrity_issue_parts(report: &core::FileCheck, ru: bool) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if !report.missing.is_empty() {
        parts.push(if ru {
            format!("Отсутствуют файлы: {}", report.missing.len())
        } else {
            format!("Missing files: {}", report.missing.len())
        });
    }
    if !report.modified.is_empty() {
        parts.push(if ru {
            format!("Изменены файлы: {}", report.modified.len())
        } else {
            format!("Modified files: {}", report.modified.len())
        });
    }
    if report.hide_mismatch {
        parts.push(if ru {
            "Скрытие WinDivert включено, но файлы не соответствуют скрытым".to_string()
        } else {
            "WinDivert hiding is enabled, but the files do not match the hidden set"
                .to_string()
        });
    }
    parts
}

pub(super) fn draw_hint(ui: &mut egui::Ui, p: &Palette, tip: &str) -> bool {
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(24.0, 24.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tip)
    });
    let bg = if resp.hovered() || resp.has_focus() {
        p.accent_soft
    } else {
        p.surface_alt
    };
    let fg = if resp.hovered() || resp.has_focus() {
        p.accent
    } else {
        p.text_secondary
    };
    ui.painter().circle_filled(rect.center(), 10.0, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        font_semi(TEXT_CAPTION),
        fg,
    );
    if enabled && resp.has_focus() {
        ui.painter().circle_stroke(
            rect.center(),
            12.0,
            Stroke::new(2.0_f32, p.accent),
        );
    }
    let resp = resp.on_hover_text(tip);
    enabled && resp.clicked()
}

/// Search / port input inside a themed rounded border. Fixed 30 px height so
/// adjacent labels and dashes line up with the field exactly.
// ===================== Inputs, list editor and help article =====================

pub(super) fn draw_input(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut String,
    width: f32,
    hint: &str,
) -> egui::Response {
    let enabled = ui.is_enabled();
    egui::Frame::none()
        .fill(if enabled {
            p.surface
        } else {
            p.surface.gamma_multiply(0.7)
        })
        .stroke(Stroke::new(
            1.0_f32,
            if enabled {
                p.border
            } else {
                p.border.gamma_multiply(0.65)
            },
        ))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(8.0, 0.0))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.add_enabled(
                enabled,
                egui::TextEdit::singleline(value)
                    .frame(false)
                    .hint_text(hint)
                    .text_color(if enabled {
                        p.text
                    } else {
                        p.text_secondary.gamma_multiply(0.75)
                    })
                    .desired_width(width)
                    .margin(egui::vec2(0.0, 0.0))
                    .vertical_align(egui::Align::Center)
                    .min_size(egui::vec2(width, 30.0)),
            )
        })
        .inner
}

/// Search field with an in-field clear button. `outer_w` is the outer width
/// including the frame padding, so callers can align it with buttons or
/// combo boxes on the same column.
pub(super) fn draw_search_input(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut String,
    outer_w: f32,
    hint: &str,
    clear_tip: &str,
) -> egui::Response {
    let inner_w = (outer_w - 16.0).max(60.0);
    let button_w = 24.0;
    let edit_w = (inner_w - button_w).max(40.0);
    egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(8.0, 0.0))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let edit = ui.add(
                    egui::TextEdit::singleline(value)
                        .frame(false)
                        .hint_text(hint)
                        .text_color(p.text)
                        .desired_width(edit_w)
                        .margin(egui::vec2(0.0, 0.0))
                        .vertical_align(egui::Align::Center)
                        .min_size(egui::vec2(edit_w, 30.0)),
                );
                let can_clear = !value.is_empty();
                let (brect, bresp) = ui.allocate_exact_size(
                    egui::vec2(button_w, 30.0),
                    if can_clear {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                if can_clear {
                    bresp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, clear_tip)
                    });
                    let hot = bresp.hovered() || bresp.has_focus();
                    if hot {
                        ui.painter().rect_filled(
                            brect.shrink(3.0),
                            Rounding::same(5.0),
                            p.surface_alt,
                        );
                    }
                    ui.painter().text(
                        brect.center(),
                        egui::Align2::CENTER_CENTER,
                        "\u{E711}", // Segoe MDL2 Assets: Cancel (X)
                        font_icon(9.0),
                        if hot { p.accent } else { p.text_secondary },
                    );
                    if bresp.has_focus() {
                        paint_focus_ring(ui, p, brect, 6.0);
                    }
                    let tip_resp =
                        bresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if tip_resp.on_hover_text(clear_tip).clicked() {
                        value.clear();
                    }
                }
                edit
            })
            .inner
        })
        .inner
}

/// Single-line row with vertically centered children (label + input/combo).
/// `ui.horizontal` top-aligns children, which made text labels sit 6-7 px
/// above the value inside taller inputs and combo boxes.
pub(super) fn centered_row<R>(
    ui: &mut egui::Ui,
    height: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

/// Label + control pair for a horizontal row. The label is painted after the
/// control, centered against the control's real rect. This matters for
/// `ComboBox`: egui wraps it in its own horizontal layout, so a plain label
/// beside it sits noticeably above the box centre.
pub(super) fn combo_row(
    ui: &mut egui::Ui,
    label: &str,
    font: egui::FontId,
    color: Color32,
    gap: f32,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let gal = ui
        .fonts(|f| f.layout_no_wrap(label.to_owned(), font, color));
    let left = ui.cursor().min.x;
    ui.add_space(gal.size().x + gap);
    let resp = add(ui);
    let cy = resp.rect.center().y;
    ui.painter()
        .galley(egui::pos2(left, cy - gal.size().y * 0.5), gal, color);
    resp
}

/// Places a `combo_row` cell at an absolute position. Used when several
/// dropdowns share one row: egui shifts every ComboBox after the first one
/// down inside a horizontal layout, so each pair gets its own top-anchored
/// cell at the same row top instead.
pub(super) fn combo_row_at(
    ui: &mut egui::Ui,
    pos: egui::Pos2,
    label: &str,
    font: egui::FontId,
    color: Color32,
    gap: f32,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let cell = egui::Rect::from_min_size(
        pos,
        egui::vec2((ui.max_rect().right() - pos.x).max(1.0), 40.0),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(cell)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
        |ui| combo_row(ui, label, font, color, gap, add),
    )
    .inner
}

/// Gives every `ComboBox` the app's chevron icon instead of egui's solid
/// triangle, so dropdowns match the rest of the Segoe MDL2 iconography.
pub(super) trait ComboStyleExt {
    fn app_style(self, p: &Palette) -> Self;
}

impl ComboStyleExt for egui::ComboBox {
    fn app_style(self, p: &Palette) -> Self {
        let p = *p;
        self.icon(move |ui, rect, visuals, is_open, above| {
            let glyph = match above {
                egui::AboveOrBelow::Above => "\u{E70E}", // ChevronUp
                egui::AboveOrBelow::Below => "\u{E70D}", // ChevronDown
            };
            let hovered = visuals.bg_stroke.color == p.accent;
            let color = if is_open || hovered {
                p.accent
            } else {
                p.text_secondary
            };
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph,
                font_icon(10.5),
                color,
            );
        })
    }
}

/// Multiline themed text box used by the tg-ws-proxy settings form.
pub(super) fn draw_text_area(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut String,
    width: f32,
    rows: usize,
    hint: &str,
) -> egui::Response {
    // The frame adds 8 px padding on each side, so the inner content must be
    // 16 px narrower than the requested outer width; otherwise the block grows
    // past the page/card column.
    let inner_w = (width - 16.0).max(40.0);
    egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.add(
                egui::TextEdit::multiline(value)
                    .frame(false)
                    .hint_text(hint)
                    .desired_width(inner_w)
                    .desired_rows(rows)
                    .font(font_reg(TEXT_BODY)),
            )
        })
        .inner
}

/// Monospace multiline editor for a user list, with a bounded height and its
/// own scroll area so a large list does not stretch the page indefinitely.
pub(super) fn draw_list_editor(
    ui: &mut egui::Ui,
    p: &Palette,
    id_key: &'static str,
    value: &mut String,
    hint: &str,
    expanded: bool,
    drag_scroll: bool,
) -> egui::Response {
    let frame_resp = egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| {
            // `ui.available_width()` here already excludes the frame's 16 px
            // horizontal padding, so the editor stays inside the card column.
            if expanded {
                // Expanded: no inner scroll. TextEdit grows with the actual
                // wrapped text height (minimum about the collapsed height),
                // and the page scrolls.
                ui.add(
                    egui::TextEdit::multiline(value)
                        .id_salt(("list_editor_text", id_key))
                        .frame(false)
                        .hint_text(hint)
                        .text_color(p.text)
                        .desired_width(ui.available_width())
                        .desired_rows(17)
                        .cursor_at_end(false)
                        .font(font_mono(TEXT_MONO)),
                )
            } else {
                // Collapsed: fixed-height viewport with the app-wide floating
                // scrollbar. The wheel scrolls the field only while the pointer
                // is over the right-hand strip; elsewhere it scrolls the page.
                let inner_w = ui.available_width();
                let origin = ui.cursor().min;
                let zone_rect = egui::Rect::from_min_size(
                    egui::pos2(origin.x + inner_w - RESULTS_SCROLL_ZONE_W, origin.y),
                    egui::vec2(RESULTS_SCROLL_ZONE_W, LIST_VIEW_H),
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
                let text_w = (inner_w - RESULTS_SCROLL_COL_W).max(80.0);
                let resp = ui
                    .scope(|ui| {
                        style_floating_scroll(ui, p);
                        egui::ScrollArea::vertical()
                            .drag_to_scroll(drag_scroll)
                            .id_salt(("list_editor_scroll", id_key))
                            .max_height(LIST_VIEW_H)
                            .min_scrolled_height(LIST_VIEW_H)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_style(base_style.clone());
                                ui.set_width(text_w);
                                ui.add(
                                    egui::TextEdit::multiline(value)
                                        .id_salt(("list_editor_text", id_key))
                                        .frame(false)
                                        .hint_text(hint)
                                        .text_color(p.text)
                                        .desired_width(text_w)
                                        .desired_rows(17)
                                        .cursor_at_end(false)
                                        .font(font_mono(TEXT_MONO)),
                                )
                            })
                            .inner
                    })
                    .inner;
                if let Some(delta) = held_scroll {
                    ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                }
                resp
            }
        });
    let resp = frame_resp.inner;
    if resp.has_focus() {
        paint_focus_ring(ui, p, frame_resp.response.rect, 6.0);
    }
    resp
}

fn help_is_edge_punct(c: char) -> bool {
    matches!(
        c,
        '«' | '»' | '“' | '”' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
            | ':' | '!' | '?' | '…'
    )
}

fn help_is_code_token(core: &str) -> bool {
    if core.is_empty() {
        return false;
    }
    let lower = core.to_ascii_lowercase();
    if lower.contains('\\')
        || (core.starts_with('%') && core.ends_with('%'))
        || lower.contains("://")
    {
        return true;
    }
    if matches!(core, "F1" | "Esc") {
        return true;
    }
    if lower.starts_with("ctrl+") || lower.starts_with("alt+") {
        return true;
    }
    if let Some((_, ext)) = lower.rsplit_once('.') {
        return matches!(
            ext,
            "log" | "exe" | "bat" | "json" | "txt" | "ini" | "sys" | "dll" | "md" | "png" | "zip"
        );
    }
    false
}

/// Builds a wrapped help paragraph where technical tokens (paths, file names,
/// `%APPDATA%`, shortcuts) are picked out in a monospace pill.
fn help_inline_job(text: &str, p: &Palette, wrap_width: f32) -> egui::text::LayoutJob {
    let normal = egui::TextFormat {
        font_id: font_reg(TEXT_BODY),
        color: p.text,
        ..Default::default()
    };
    let code = egui::TextFormat {
        font_id: font_mono(TEXT_MONO_SMALL),
        color: p.text,
        background: p.surface_alt,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width.max(60.0);
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = rest.len();
        let mut seen_ws = false;
        for (i, c) in rest.char_indices() {
            if c.is_whitespace() {
                seen_ws = true;
            } else if seen_ws {
                end = i;
                break;
            }
        }
        let chunk = &rest[..end];
        rest = &rest[end..];
        let trimmed = chunk.trim_end_matches(char::is_whitespace);
        let ws = &chunk[trimmed.len()..];
        if trimmed.is_empty() {
            job.append(chunk, 0.0, normal.clone());
            continue;
        }
        let mut core = trimmed;
        let mut lead = String::new();
        let mut trail = String::new();
        while let Some(c) = core.chars().next() {
            if help_is_edge_punct(c) {
                lead.push(c);
                core = &core[c.len_utf8()..];
            } else {
                break;
            }
        }
        while let Some(c) = core.chars().last() {
            if help_is_edge_punct(c) || c == '.' {
                trail.insert(0, c);
                core = &core[..core.len() - c.len_utf8()];
            } else {
                break;
            }
        }
        if help_is_code_token(core) {
            if !lead.is_empty() {
                job.append(&lead, 0.0, normal.clone());
            }
            job.append(core, 0.0, code.clone());
            if !trail.is_empty() {
                job.append(&trail, 0.0, normal.clone());
            }
        } else {
            job.append(trimmed, 0.0, normal.clone());
        }
        if !ws.is_empty() {
            job.append(ws, 0.0, normal.clone());
        }
    }
    job
}

fn help_inline_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let width = ui.available_width();
    let job = help_inline_job(text, p, width);
    ui.add(egui::Label::new(job).wrap());
}

/// Scrollable help article. Lines use a tiny markup: `# ` heading, `## `
/// subheading, `- ` bullet; blank lines separate paragraphs.
pub(super) fn draw_help_article(
    ui: &mut egui::Ui,
    p: &Palette,
    topic: &help::Topic,
    ru: bool,
    height: f32,
    drag_scroll: bool,
) {
    style_floating_scroll(ui, p);
    egui::ScrollArea::vertical()
        .drag_to_scroll(drag_scroll)
        .id_salt(("help_article_scroll", topic.id))
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Keep the floating scrollbar column clear and leave breathing
            // room below the last paragraph.
            let content_w = (ui.available_width() - 10.0).max(120.0);
            ui.set_width(content_w);
            ui.add(
                egui::Label::new(
                    RichText::new(help::category(topic, ru))
                        .font(font_semi(TEXT_CAPTION))
                        .color(p.accent),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(help::title(topic, ru))
                        .font(font_semi(TEXT_TITLE))
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            draw_separator(ui, p, 0.0, 10.0);
            let mut first_block = true;
            for line in help::body(topic, ru).lines() {
                let line = line.trim_end();
                if line.is_empty() {
                    ui.add_space(7.0);
                    continue;
                }
                if let Some(rest) = line.strip_prefix("# ") {
                    if !first_block {
                        ui.add_space(10.0);
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(rest)
                                .font(font_semi(TEXT_SECTION))
                                .color(p.text),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    first_block = false;
                } else if let Some(rest) = line.strip_prefix("## ") {
                    if !first_block {
                        ui.add_space(8.0);
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(rest)
                                .font(font_semi(TEXT_CARD))
                                .color(p.text),
                        )
                        .wrap(),
                    );
                    ui.add_space(3.0);
                    first_block = false;
                } else if let Some(rest) = line.strip_prefix("- ") {
                    let row_w = ui.available_width();
                    let bullet_w = 16.0;
                    let text_w = (row_w - bullet_w).max(60.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.allocate_ui_with_layout(
                            egui::vec2(bullet_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.add(egui::Label::new(
                                    RichText::new("•")
                                        .font(font_reg(TEXT_BODY))
                                        .color(p.text_secondary),
                                ));
                            },
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(text_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(text_w);
                                help_inline_label(ui, p, rest);
                            },
                        );
                    });
                    ui.add_space(5.0);
                    first_block = false;
                } else {
                    help_inline_label(ui, p, line);
                    ui.add_space(4.0);
                    first_block = false;
                }
            }
            ui.add_space(14.0);
        });
}

pub(super) fn list_issue_short(value: &str) -> String {
    let mut out: String = value.chars().take(60).collect();
    if value.chars().count() > 60 {
        out.push('…');
    }
    out
}

pub(super) fn list_issue_text(ru: bool, kind: lists::ListKind, issue: &lists::Issue) -> String {
    let value = list_issue_short(&issue.value);
    match issue.kind {
        lists::IssueKind::Empty => {
            if ru {
                format!(
                    "Файл нельзя сохранить пустым. Оставьте запись или комментарий «{}».",
                    lists::EMPTY_PLACEHOLDER
                )
            } else {
                format!(
                    "The file cannot be saved empty. Keep an entry or the comment “{}”.",
                    lists::EMPTY_PLACEHOLDER
                )
            }
        }
        lists::IssueKind::InvalidDomain => {
            if ru {
                format!(
                    "Строка {}: «{value}» — неверный домен (уберите http://, /, @ и пробелы; ^ в начале допустим).",
                    issue.line
                )
            } else {
                format!(
                    "Line {}: “{value}” is not a valid domain (remove http://, /, @ and spaces; a leading ^ is allowed).",
                    issue.line
                )
            }
        }
        lists::IssueKind::InvalidIp => {
            if ru {
                format!(
                    "Строка {}: «{value}» — неверный IP-адрес или маска (пример: 203.0.113.10 или 203.0.113.0/24).",
                    issue.line
                )
            } else {
                format!(
                    "Line {}: “{value}” is not a valid IP address or prefix (example: 203.0.113.10 or 203.0.113.0/24).",
                    issue.line
                )
            }
        }
        lists::IssueKind::Duplicate => {
            if ru {
                format!(
                    "Строка {}: «{value}» повторяет строку {}.",
                    issue.line, issue.first_line
                )
            } else {
                format!(
                    "Line {}: “{value}” duplicates line {}.",
                    issue.line, issue.first_line
                )
            }
        }
        lists::IssueKind::Placeholder => {
            if kind.is_ip() {
                if ru {
                    format!(
                        "Строка {}: «{value}» — пример из официального архива. Замените на свой IP-адрес или подсеть.",
                        issue.line
                    )
                } else {
                    format!(
                        "Line {}: “{value}” is an example from the official archive. Replace it with your own IP address or subnet.",
                        issue.line
                    )
                }
            } else if ru {
                format!(
                    "Строка {}: «{value}» — пример из официального архива. Замените на свой домен.",
                    issue.line
                )
            } else {
                format!(
                    "Line {}: “{value}” is an example from the official archive. Replace it with your own domain.",
                    issue.line
                )
            }
        }
    }
}



