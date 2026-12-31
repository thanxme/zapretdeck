//! Theme picker: four preview cards (2×2) for "App settings → Interface" and
//! the final step of the first-run wizard.
//!
//! Cards are painted manually: each one is a miniature of the real window
//! (top bar, sidebar, a card with two text lines and the three semantic
//! buttons: primary, danger, normal). The themed skins draw their embedded
//! artwork inside the preview using the same cached textures as the window
//! background. The standard neutral themes have no artwork.
use super::theme_bg::ThemeBg;
use super::*;
use eframe::egui;
use egui::{Color32, Rounding, Sense, Stroke};

pub(super) fn theme_cards(
    ui: &mut egui::Ui,
    p: &Palette,
    current: &mut String,
    bg: &mut ThemeBg,
    ru: bool,
    compact: bool,
) -> bool {
    let ctx = ui.ctx().clone();
    let moon_tex = bg.preview_tex(&ctx, "Moon");
    let ink_tex = bg.preview_tex(&ctx, "Ink");
    let gap = if compact { 7.0 } else { 10.0 };
    let tile_w = ((ui.available_width() - gap) / 2.0).floor().max(160.0);
    let mut changed = false;
    for (row, pair) in [["Light", "Dark"], ["Moon", "Ink"]].into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for id in pair {
                let tex = match id {
                    "Moon" => moon_tex,
                    "Ink" => ink_tex,
                    _ => None,
                };
                if theme_tile(ui, p, id, current, tex, ru, compact, tile_w) {
                    *current = id.to_string();
                    changed = true;
                }
            }
        });
        if row == 0 {
            ui.add_space(gap);
        }
    }
    changed
}

fn theme_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &'static str,
    current: &str,
    tex: Option<(egui::TextureId, [usize; 2])>,
    ru: bool,
    compact: bool,
    width: f32,
) -> bool {
    let selected = current == id;
    let preview_w = if compact { 76.0 } else { 128.0 };
    let preview_h = if compact { 38.0 } else { 52.0 };
    let pad = if compact { 5.0 } else { 7.0 };
    let h = preview_h + pad * 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), Sense::click());
    let (name, sub) = theme_meta(id, ru);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name)
    });
    let hovered = resp.hovered();
    let radius = 9.0;
    let painter = ui.painter();
    // Card plate: muted surface; selected gets an accent tint and a 2 px
    // accent frame, hovered a 1 px accent frame.
    let plate = if selected {
        mix_color(p.surface_alt, p.accent, 0.16)
    } else if hovered {
        mix_color(p.surface_alt, p.accent, 0.06)
    } else {
        p.surface_alt
    };
    painter.rect_filled(rect, Rounding::same(radius), plate);
    let frame = if selected {
        Stroke::new(2.0_f32, p.accent)
    } else if hovered {
        Stroke::new(1.0_f32, p.accent)
    } else {
        Stroke::new(1.0_f32, mix_color(p.border, plate, 0.35))
    };
    painter.rect_stroke(rect.shrink(0.5), Rounding::same(radius), frame);

    // Miniature of the application window.
    let pv_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + pad, rect.center().y - preview_h * 0.5),
        egui::vec2(preview_w, preview_h),
    );
    paint_preview(painter, pv_rect, id, tex);

    // Name + short description.
    let tx = pv_rect.right() + if compact { 7.0 } else { 10.0 };
    let name_size = if compact { 11.5 } else { 12.5 };
    let sub_size = if compact { 10.0 } else { 10.5 };
    let name_y = rect.center().y - if compact { 9.5 } else { 11.0 };
    let sub_y = rect.center().y + if compact { 8.0 } else { 8.5 };
    painter.text(
        egui::pos2(tx, name_y),
        egui::Align2::LEFT_CENTER,
        name,
        font_semi(name_size),
        p.text,
    );
    painter.text(
        egui::pos2(tx, sub_y),
        egui::Align2::LEFT_CENTER,
        sub,
        font_reg(sub_size),
        p.text_secondary,
    );

    if selected {
        let r = if compact { 6.5 } else { 8.0 };
        let cpos = egui::pos2(
            rect.right() - if compact { 11.0 } else { 13.0 },
            rect.top() + if compact { 11.0 } else { 13.0 },
        );
        painter.circle_filled(cpos, r, p.accent);
        let tick = Stroke::new(r * 0.24, readable_text_on(p.accent));
        let p1 = egui::pos2(cpos.x - r * 0.42, cpos.y + r * 0.02);
        let p2 = egui::pos2(cpos.x - r * 0.08, cpos.y + r * 0.36);
        let p3 = egui::pos2(cpos.x + r * 0.48, cpos.y - r * 0.34);
        painter.line_segment([p1, p2], tick);
        painter.line_segment([p2, p3], tick);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            Rounding::same(radius + 1.5),
            Stroke::new(2.0_f32, p.accent),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn theme_meta(id: &str, ru: bool) -> (&'static str, &'static str) {
    match id {
        "Dark" => {
            if ru {
                ("Тёмная", "Стандартная · тёмная")
            } else {
                ("Dark", "Standard · dark")
            }
        }
        "Moon" => {
            if ru {
                ("Лунная принцесса", "Тематическая · тёмная")
            } else {
                ("Moon Princess", "Themed · dark")
            }
        }
        "Ink" => {
            if ru {
                ("Тушь и красный", "Тематическая · светлая")
            } else {
                ("Ink & Red", "Themed · light")
            }
        }
        _ => {
            if ru {
                ("Светлая", "Стандартная · светлая")
            } else {
                ("Light", "Standard · light")
            }
        }
    }
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn paint_h_alpha(painter: &egui::Painter, rect: egui::Rect, base: Color32, stops: &[(f32, u8)]) {
    let mut mesh = egui::Mesh::default();
    for (pos, alpha) in stops {
        let x = rect.left() + rect.width() * pos;
        let col = rgba(base.r(), base.g(), base.b(), *alpha);
        mesh.colored_vertex(egui::pos2(x, rect.top()), col);
        mesh.colored_vertex(egui::pos2(x, rect.bottom()), col);
    }
    for i in 0..stops.len() - 1 {
        let tl = (2 * i) as u32;
        let bl = tl + 1;
        let tr = tl + 2;
        let br = tl + 3;
        mesh.add_triangle(tl, tr, br);
        mesh.add_triangle(tl, br, bl);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_v_alpha(painter: &egui::Painter, rect: egui::Rect, base: Color32, top_a: u8, bottom_a: u8) {
    let mut mesh = egui::Mesh::default();
    let top = rgba(base.r(), base.g(), base.b(), top_a);
    let bottom = rgba(base.r(), base.g(), base.b(), bottom_a);
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Paints a miniature window for one theme inside `rect`.
fn paint_preview(
    painter: &egui::Painter,
    rect: egui::Rect,
    id: &str,
    tex: Option<(egui::TextureId, [usize; 2])>,
) {
    let pv = Palette::for_theme(id);
    let rad = 6.0;
    let clip = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let pv_bg = Color32::from_rgb(pv.bg.r(), pv.bg.g(), pv.bg.b());
    clip.rect_filled(rect, Rounding::same(rad), pv_bg);

    // Artwork of the themed skins (same framing as the full-window layout).
    match id {
        "Moon" => {
            if let Some((tex, [iw, ih])) = tex {
                let (iw, ih) = (iw as f32, ih as f32);
                if iw > 0.0 && ih > 0.0 {
                    let dh = rect.height() * 2.0;
                    let dw = iw * dh / ih;
                    let img = egui::Rect::from_min_size(
                        egui::pos2(rect.right() - dw, rect.center().y - dh * 0.5),
                        egui::vec2(dw, dh),
                    );
                    clip.image(
                        tex,
                        img,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    // Left fade so the miniature sidebar stays readable.
                    paint_h_alpha(&clip, rect, pv_bg, &[(0.0, 217), (0.7, 38), (1.0, 38)]);
                }
            }
        }
        "Ink" => {
            if let Some((tex, [iw, ih])) = tex {
                let (iw, ih) = (iw as f32, ih as f32);
                if iw > 0.0 && ih > 0.0 {
                    // Cover-fit, anchored to the top quarter (portrait on the
                    // right, paper around it), like the approved mockup.
                    let dw = rect.width();
                    let dh = (dw * ih / iw).max(rect.height());
                    let crop = (dh - rect.height()).max(0.0);
                    let img = egui::Rect::from_min_size(
                        egui::pos2(rect.left(), rect.top() - crop * 0.25),
                        egui::vec2(dw, dh),
                    );
                    clip.image(
                        tex,
                        img,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    paint_v_alpha(&clip, rect, pv_bg, 64, 13);
                }
            }
        }
        _ => {}
    }

    // Top bar strip with rounded top corners.
    let tbh = (rect.height() * 0.18).clamp(6.0, 9.5);
    let tbar = match id {
        "Moon" => rgba(6, 9, 17, 224),
        "Ink" => rgba(250, 250, 248, 232),
        "Dark" => Color32::from_rgb(0x26, 0x27, 0x2E),
        _ => Color32::WHITE,
    };
    clip.rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), tbh)),
        Rounding {
            nw: rad,
            ne: rad,
            sw: 0.0,
            se: 0.0,
        },
        tbar,
    );
    let border_soft = mix_color(pv.border, pv_bg, 0.15);
    clip.hline(rect.x_range(), rect.top() + tbh, Stroke::new(1.0_f32, border_soft));

    let body_top = rect.top() + tbh + 1.0;
    let side_w = (rect.width() * 0.22).max(14.0);
    let side = egui::Rect::from_min_max(
        egui::pos2(rect.left(), body_top),
        egui::pos2(rect.left() + side_w, rect.bottom()),
    );
    let side_col = match id {
        "Moon" => rgba(6, 9, 17, 209),
        "Ink" => rgba(248, 247, 244, 224),
        "Dark" => Color32::from_rgb(0x22, 0x23, 0x29),
        _ => Color32::from_rgb(0xEB, 0xED, 0xF1),
    };
    clip.rect_filled(
        side,
        Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: rad,
            se: 0.0,
        },
        side_col,
    );
    clip.vline(
        side.right(),
        side.y_range(),
        Stroke::new(1.0_f32, border_soft),
    );

    // Sidebar menu lines (first one is the selected item).
    let compact = rect.height() < 46.0;
    let lh = if compact { 2.0 } else { 2.5 };
    let lgap = if compact { 3.2 } else { 4.0 };
    let lx = side.left() + 3.0;
    let lw = (side_w - 7.0).max(4.0);
    let mut ly = body_top + lgap;
    for (i, frac) in [0.64f32, 0.42, 0.52].into_iter().enumerate() {
        let col = if i == 0 {
            pv.accent
        } else {
            rgba(pv.text.r(), pv.text.g(), pv.text.b(), 105)
        };
        clip.rect_filled(
            egui::Rect::from_min_size(egui::pos2(lx, ly), egui::vec2(lw * frac, lh)),
            Rounding::same(lh * 0.5),
            col,
        );
        ly += lh + lgap;
    }

    // Content card with two text lines and the semantic button row.
    let cpad = if compact { 4.0 } else { 5.0 };
    let card = egui::Rect::from_min_max(
        egui::pos2(side.right() + cpad, body_top + cpad),
        egui::pos2(rect.right() - cpad, rect.bottom() - cpad),
    );
    let card_fill = match id {
        "Moon" => rgba(12, 18, 32, 219),
        "Ink" => rgba(255, 255, 255, 217),
        "Dark" => Color32::from_rgb(0x2C, 0x2E, 0x36),
        _ => Color32::WHITE,
    };
    clip.rect_filled(card, Rounding::same(3.5), card_fill);
    clip.rect_stroke(
        card,
        Rounding::same(3.5),
        Stroke::new(1.0_f32, mix_color(pv.border, card_fill, 0.35)),
    );
    let ip = if compact { 4.0 } else { 5.0 };
    let inner = card.shrink(ip);
    for (i, frac) in [0.70f32, 0.45].into_iter().enumerate() {
        let line = egui::Rect::from_min_size(
            egui::pos2(inner.left(), inner.top() + i as f32 * 5.0),
            egui::vec2(inner.width() * frac, 2.0),
        );
        clip.rect_filled(
            line,
            Rounding::same(1.0),
            rgba(pv.text.r(), pv.text.g(), pv.text.b(), 84),
        );
    }
    let bh = if compact { 6.0 } else { 7.0 };
    let bgap = 2.0;
    let bw = ((inner.width() - bgap * 2.0) / 3.0).max(4.0);
    let by = inner.bottom() - bh;
    let fills = [
        mix_color(pv.primary_top, pv.primary_bottom, 0.5),
        mix_color(pv.danger_top, pv.danger_bottom, 0.5),
        pv.normal_bg,
    ];
    for (i, fill) in fills.into_iter().enumerate() {
        let r = egui::Rect::from_min_size(
            egui::pos2(inner.left() + i as f32 * (bw + bgap), by),
            egui::vec2(bw, bh),
        );
        clip.rect_filled(r, Rounding::same(2.0), fill);
        if i == 2 {
            clip.rect_stroke(
                r,
                Rounding::same(2.0),
                Stroke::new(1.0_f32, pv.normal_border),
            );
        }
    }

    // Preview frame.
    let frame = match id {
        "Moon" => Color32::from_rgb(0x2A, 0x3A, 0x58),
        "Ink" => Color32::from_rgb(0x1B, 0x1C, 0x22),
        "Dark" => Color32::from_rgb(0x3B, 0x3D, 0x47),
        _ => Color32::from_rgb(0xD3, 0xD7, 0xE0),
    };
    clip.rect_stroke(
        rect.shrink(0.5),
        Rounding::same(rad),
        Stroke::new(1.0_f32, frame),
    );
}
