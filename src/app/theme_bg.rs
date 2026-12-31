//! Embedded artwork backgrounds for the themed skins:
//! - `Moon` ("Лунная принцесса") — dark artwork of the princess;
//! - `Ink`  ("Тушь и красный")   — the user's light artwork (portrait on the
//!   right, its left edge dissolving into paper `#F2F1ED`).
//!
//! The two standard neutral themes (`Light` / `Dark`) paint no artwork. The
//! images are decoded once per skin with `jpeg-decoder`, cached as egui
//! textures and painted on the background layer under the translucent UI. The
//! same textures are reused by the small theme preview cards.
use super::*;
use eframe::egui;

const DARK_BG: &[u8] = include_bytes!("../../assets/themes/dark.jpg");
const LIGHT_BG: &[u8] = include_bytes!("../../assets/themes/light.jpg");

#[derive(Default)]
pub(super) struct ThemeBg {
    dark: Option<egui::TextureHandle>,
    light: Option<egui::TextureHandle>,
}

fn decode_bg(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let data = decoder.decode().ok()?;
    let info = decoder.info()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            if data.len() < w * h * 3 {
                return None;
            }
            for px in data.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            if data.len() < w * h {
                return None;
            }
            for v in data.iter().take(w * h) {
                rgba.extend_from_slice(&[*v, *v, *v, 255]);
            }
        }
        _ => return None,
    }
    Some((w, h, rgba))
}

/// Fills `rect` with a four-corner colour gradient (used for soft fades from
/// the background image into the base colour and for the scrim).
fn paint_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    tl: Color32,
    tr: Color32,
    bl: Color32,
    br: Color32,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), tl);
    mesh.colored_vertex(rect.right_top(), tr);
    mesh.colored_vertex(rect.right_bottom(), br);
    mesh.colored_vertex(rect.left_bottom(), bl);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// Horizontal multi-stop alpha gradient of one base colour over `rect`.
/// `stops` are `(position 0..1, alpha 0..255)` pairs in ascending order.
fn paint_h_alpha_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    base: Color32,
    stops: &[(f32, u8)],
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 || stops.len() < 2 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for (pos, alpha) in stops {
        let x = rect.left() + rect.width() * pos;
        let col = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), *alpha);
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

impl ThemeBg {
    /// Lazily decodes and uploads the artwork of a themed skin. Returns the
    /// texture id and its pixel size.
    fn ensure_tex(
        &mut self,
        ctx: &egui::Context,
        themed: &str,
    ) -> Option<(egui::TextureId, [usize; 2])> {
        let slot = match themed {
            "Moon" => &mut self.dark,
            "Ink" => &mut self.light,
            _ => return None,
        };
        if slot.is_none() {
            let bytes = if themed == "Moon" { DARK_BG } else { LIGHT_BG };
            if let Some((w, h, rgba)) = decode_bg(bytes) {
                let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                *slot = Some(ctx.load_texture(
                    if themed == "Moon" {
                        "theme_bg_moon"
                    } else {
                        "theme_bg_ink"
                    },
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        slot.as_ref().map(|t| (t.id(), t.size()))
    }

    /// Artwork texture for the small theme preview cards (same cached
    /// textures as the full-window backgrounds).
    pub(super) fn preview_tex(
        &mut self,
        ctx: &egui::Context,
        themed: &str,
    ) -> Option<(egui::TextureId, [usize; 2])> {
        self.ensure_tex(ctx, themed)
    }

    /// Paints the base colour, the embedded artwork for the active themed
    /// skin and its scrim/fades. Must be called at the start of the frame,
    /// before any panel: the image lives on egui's Background layer, while the
    /// panels and cards are translucent and blend over it.
    pub(super) fn paint(&mut self, ctx: &egui::Context, theme: &str) {
        let p = Palette::for_theme(theme);
        let screen = ctx.screen_rect();
        if screen.width() < 10.0 || screen.height() < 10.0 {
            return;
        }
        // Paint on egui's root background layer BEFORE the panels are added so
        // the translucent panel/card fills blend over the artwork. A separate
        // layer id would be ordered above the panel content and hide the UI.
        let painter = ctx.layer_painter(egui::LayerId::background());
        let base = Color32::from_rgb(p.bg.r(), p.bg.g(), p.bg.b());
        painter.rect_filled(screen, Rounding::ZERO, base);

        match theme {
            "Moon" => {
                let Some((tex, [iw, ih])) = self.ensure_tex(ctx, "Moon") else {
                    return;
                };
                let (iw, ih) = (iw as f32, ih as f32);
                if iw <= 0.0 || ih <= 0.0 {
                    return;
                }
                // Height-fit with a slight zoom, anchored to the right edge
                // and centred vertically (same framing as the approved mockup:
                // the princess fills the right part of the window).
                let dh = screen.height() * 1.22;
                let dw = iw * dh / ih;
                let img_rect = egui::Rect::from_min_size(
                    egui::pos2(screen.right() - dw, screen.center().y - dh * 0.5),
                    egui::vec2(dw, dh),
                );
                painter.image(
                    tex,
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                // Left-to-right navy scrim: solid base at the left 18%, 62%
                // at 44%, 10% from 78% to the right edge, so the sidebar and
                // content stay readable while the artwork glows on the right.
                paint_h_alpha_gradient(
                    &painter,
                    screen,
                    base,
                    &[(0.0, 255), (0.18, 255), (0.44, 158), (0.78, 26), (1.0, 26)],
                );
                // Vertical scrim: a little darker at the top (top bar) and
                // bottom (status bar).
                let top = Color32::from_rgba_unmultiplied(p.bg.r(), p.bg.g(), p.bg.b(), 71);
                let bottom = Color32::from_rgba_unmultiplied(p.bg.r(), p.bg.g(), p.bg.b(), 133);
                paint_gradient(&painter, screen, top, top, bottom, bottom);
            }
            "Ink" => {
                let Some((tex, [iw, ih])) = self.ensure_tex(ctx, "Ink") else {
                    return;
                };
                let (iw, ih) = (iw as f32, ih as f32);
                if iw <= 0.0 || ih <= 0.0 {
                    return;
                }
                // The asset is pre-composed for the window (portrait on the
                // right, paper on the left). Height-fit anchored right keeps
                // the portrait full-height; wider windows simply show more
                // paper on the left, narrower ones crop paper on the left.
                let dh = screen.height();
                let dw = iw * dh / ih;
                let img_rect = egui::Rect::from_min_size(
                    egui::pos2(screen.right() - dw, screen.center().y - dh * 0.5),
                    egui::vec2(dw, dh),
                );
                painter.image(
                    tex,
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                // Light paper veil over the artwork (28% at the top to 10% at
                // the bottom) so translucent cards and menus keep contrast.
                let top = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 71);
                let bottom = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 26);
                paint_gradient(&painter, screen, top, top, bottom, bottom);
            }
            // Standard neutral themes: plain palette background, no artwork.
            _ => {}
        }
    }
}
