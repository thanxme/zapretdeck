//! Theme, color palette, Windows visual integration and fonts.
//!
//! Centralizes all colors and text styles used by the egui interface. The
//! palette values mirror the original Themes/Colors.*.xaml files; widgets and
//! pages only reference `Palette` fields instead of hard-coded colors.
use super::{TEXT_BODY, TEXT_CAPTION, TEXT_MONO, TEXT_TITLE};
use eframe::egui;
use egui::{Color32, FontFamily, FontId, Margin, Rounding, Stroke};

// ===================== Color palette =====================

/// Colour palette of one of the built-in themes.
///
/// * `Light` / `Dark` — the original neutral themes (no artwork);
/// * `Moon` — "Лунная принцесса" (dark, silver/ice accent, crimson danger,
///   translucent panels over the embedded artwork);
/// * `Ink` — "Тушь и красный" (paper/ink, red accent, translucent panels over
///   the embedded artwork).
#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) bg: Color32,
    pub(super) surface: Color32,
    pub(super) surface_alt: Color32,
    pub(super) sidebar: Color32,
    pub(super) border: Color32,
    pub(super) text: Color32,
    pub(super) text_secondary: Color32,
    pub(super) text_on_accent: Color32,
    pub(super) accent: Color32,
    pub(super) accent_hover: Color32,
    /// Solid accent used behind `text_on_accent` (selected chips, checkboxes).
    /// Kept separate from `accent` so dark themes keep AA contrast for text
    /// while bright accent remains readable as a link/icon colour.
    pub(super) accent_solid: Color32,
    pub(super) accent_solid_hover: Color32,
    pub(super) accent_soft: Color32,
    pub(super) success: Color32,
    pub(super) warning: Color32,
    pub(super) error: Color32,
    pub(super) console_bg: Color32,
    pub(super) console_text: Color32,
    /// Selected navigation item (plate, text, left indicator bar; a
    /// transparent bar keeps the neutral themes' plain highlight).
    pub(super) sel_bg: Color32,
    pub(super) sel_text: Color32,
    pub(super) sel_bar: Color32,
    /// Primary button: vertical gradient top -> bottom, hover variant, label
    /// and border colours.
    pub(super) primary_top: Color32,
    pub(super) primary_bottom: Color32,
    pub(super) primary_hover_top: Color32,
    pub(super) primary_hover_bottom: Color32,
    pub(super) primary_text: Color32,
    pub(super) primary_border: Color32,
    /// Danger button (same structure as the primary button).
    pub(super) danger_top: Color32,
    pub(super) danger_bottom: Color32,
    pub(super) danger_hover_top: Color32,
    pub(super) danger_hover_bottom: Color32,
    pub(super) danger_text: Color32,
    pub(super) danger_border: Color32,
    /// Ordinary button: fill, hover fill, border and label.
    pub(super) normal_bg: Color32,
    pub(super) normal_hover: Color32,
    pub(super) normal_border: Color32,
    pub(super) normal_text: Color32,
}

pub(super) fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Same colour without transparency (for native windows, popups and captions
/// where the alpha channel is ignored or would leak the background through).
pub(super) fn opaque(color: Color32) -> Color32 {
    Color32::from_rgb(color.r(), color.g(), color.b())
}

pub(super) fn is_dark_theme(theme: &str) -> bool {
    matches!(theme, "Dark" | "Moon")
}

/// Index of the theme (`Light` = 0, `Dark` = 1, `Moon` = 2, `Ink` = 3; used as a cache key by pages that paint
/// colour-dependent content).
pub(super) fn theme_index(theme: &str) -> u32 {
    match theme {
        "Dark" => 1,
        "Moon" => 2,
        "Ink" => 3,
        _ => 0,
    }
}

/// Top-bar sun/moon button: swaps light and dark inside the same family
/// (standard `Light` <-> `Dark`, themed `Moon` <-> `Ink`).
pub(super) fn next_theme_in_family(theme: &str) -> &'static str {
    match theme {
        "Dark" => "Light",
        "Moon" => "Ink",
        "Ink" => "Moon",
        _ => "Dark",
    }
}

/// Display name of a theme in the current UI language.
pub(super) fn theme_name(theme: &str, ru: bool) -> &'static str {
    match theme {
        "Dark" => {
            if ru {
                "Тёмная"
            } else {
                "Dark"
            }
        }
        "Moon" => {
            if ru {
                "Лунная принцесса"
            } else {
                "Moon Princess"
            }
        }
        "Ink" => {
            if ru {
                "Тушь и красный"
            } else {
                "Ink & Red"
            }
        }
        _ => {
            if ru {
                "Светлая"
            } else {
                "Light"
            }
        }
    }
}

impl Palette {
    pub(super) fn for_theme(theme: &str) -> Palette {
        match theme {
            "Dark" => Self::neutral_dark(),
            "Moon" => Self::moon(),
            "Ink" => Self::ink(),
            _ => Self::neutral_light(),
        }
    }

    /// Standard neutral light theme (as before the themed skins).
    fn neutral_light() -> Palette {
        Palette {
            bg: c(0xF5, 0xF6, 0xF8),
            surface: c(0xFF, 0xFF, 0xFF),
            surface_alt: c(0xED, 0xEF, 0xF3),
            sidebar: c(0xEB, 0xED, 0xF1),
            border: c(0xDD, 0xE0, 0xE6),
            text: c(0x1A, 0x1D, 0x21),
            text_secondary: c(0x50, 0x58, 0x66),
            text_on_accent: c(0xFF, 0xFF, 0xFF),
            accent: c(0x58, 0x65, 0xF2),
            accent_hover: c(0x47, 0x52, 0xC4),
            accent_solid: c(0x58, 0x65, 0xF2),
            accent_solid_hover: c(0x47, 0x52, 0xC4),
            accent_soft: c(0xEC, 0xEE, 0xFE),
            success: c(0x2E, 0x7D, 0x32),
            warning: c(0xB4, 0x53, 0x09),
            error: c(0xD3, 0x2F, 0x2F),
            console_bg: c(0x16, 0x18, 0x1D),
            console_text: c(0xE5, 0xE7, 0xEB),
            sel_bg: c(0xEC, 0xEE, 0xFE),
            sel_text: c(0x47, 0x52, 0xC4),
            sel_bar: Color32::TRANSPARENT,
            primary_top: c(0x58, 0x65, 0xF2),
            primary_bottom: c(0x58, 0x65, 0xF2),
            primary_hover_top: c(0x47, 0x52, 0xC4),
            primary_hover_bottom: c(0x47, 0x52, 0xC4),
            primary_text: c(0xFF, 0xFF, 0xFF),
            primary_border: c(0x58, 0x65, 0xF2),
            // Same danger colours the neutral themes used before the skins.
            danger_top: c(0xB9, 0x1C, 0x1C),
            danger_bottom: c(0xB9, 0x1C, 0x1C),
            danger_hover_top: c(0xC4, 0x2B, 0x2B),
            danger_hover_bottom: c(0xC4, 0x2B, 0x2B),
            danger_text: c(0xFF, 0xFF, 0xFF),
            danger_border: c(0xB9, 0x1C, 0x1C),
            normal_bg: c(0xFF, 0xFF, 0xFF),
            normal_hover: c(0xED, 0xEF, 0xF3),
            normal_border: c(0xDD, 0xE0, 0xE6),
            normal_text: c(0x1A, 0x1D, 0x21),
        }
    }

    /// Standard neutral dark theme (as before the themed skins).
    fn neutral_dark() -> Palette {
        Palette {
            bg: c(0x1E, 0x1F, 0x24),
            surface: c(0x26, 0x27, 0x2E),
            surface_alt: c(0x2C, 0x2E, 0x36),
            sidebar: c(0x22, 0x23, 0x29),
            border: c(0x34, 0x36, 0x3F),
            text: c(0xE8, 0xEA, 0xF0),
            text_secondary: c(0xAD, 0xB3, 0xBE),
            text_on_accent: c(0xFF, 0xFF, 0xFF),
            accent: c(0x7B, 0x8C, 0xFF),
            accent_hover: c(0x93, 0xA0, 0xFF),
            accent_solid: c(0x4C, 0x5A, 0xE0),
            accent_solid_hover: c(0x56, 0x64, 0xE6),
            accent_soft: c(0x2E, 0x33, 0x52),
            success: c(0x66, 0xBB, 0x6A),
            warning: c(0xFF, 0xB7, 0x4D),
            error: c(0xEF, 0x53, 0x50),
            console_bg: c(0x16, 0x18, 0x1D),
            console_text: c(0xE5, 0xE7, 0xEB),
            sel_bg: c(0x2E, 0x33, 0x52),
            sel_text: c(0x93, 0xA0, 0xFF),
            sel_bar: Color32::TRANSPARENT,
            primary_top: c(0x4C, 0x5A, 0xE0),
            primary_bottom: c(0x4C, 0x5A, 0xE0),
            primary_hover_top: c(0x56, 0x64, 0xE6),
            primary_hover_bottom: c(0x56, 0x64, 0xE6),
            primary_text: c(0xFF, 0xFF, 0xFF),
            primary_border: c(0x4C, 0x5A, 0xE0),
            // Same danger colours the neutral themes used before the skins.
            danger_top: c(0xB9, 0x1C, 0x1C),
            danger_bottom: c(0xB9, 0x1C, 0x1C),
            danger_hover_top: c(0xC4, 0x2B, 0x2B),
            danger_hover_bottom: c(0xC4, 0x2B, 0x2B),
            danger_text: c(0xFF, 0xFF, 0xFF),
            danger_border: c(0xB9, 0x1C, 0x1C),
            normal_bg: c(0x26, 0x27, 0x2E),
            normal_hover: c(0x2C, 0x2E, 0x36),
            normal_border: c(0x34, 0x36, 0x3F),
            normal_text: c(0xE8, 0xEA, 0xF0),
        }
    }

    /// "Лунная принцесса": deep navy black, steel borders, silver-ice primary,
    /// eclipse-crimson danger; panels/cards are translucent over the artwork.
    fn moon() -> Palette {
        Palette {
            bg: c(0x06, 0x08, 0x0F),
            surface: rgba(0x0C, 0x12, 0x20, 219),
            surface_alt: rgba(0x13, 0x1C, 0x30, 230),
            sidebar: rgba(0x06, 0x09, 0x11, 209),
            border: c(0x2A, 0x3A, 0x58),
            text: c(0xEA, 0xF1, 0xFC),
            text_secondary: c(0x91, 0xA3, 0xC2),
            text_on_accent: c(0x06, 0x10, 0x1F),
            accent: c(0xA9, 0xC4, 0xF5),
            accent_hover: c(0xC6, 0xDA, 0xFC),
            accent_solid: c(0x9D, 0xBC, 0xF0),
            accent_solid_hover: c(0xB4, 0xCE, 0xF8),
            accent_soft: rgba(0xA9, 0xC4, 0xF5, 41),
            success: c(0x8F, 0xD3, 0xC7),
            warning: c(0xE0, 0xB8, 0x72),
            error: c(0xE1, 0x5A, 0x69),
            console_bg: c(0x05, 0x07, 0x0D),
            console_text: c(0xE4, 0xEC, 0xF8),
            sel_bg: rgba(0xA9, 0xC4, 0xF5, 46),
            sel_text: c(0xF3, 0xF8, 0xFF),
            sel_bar: c(0xC6, 0xDA, 0xFC),
            primary_top: c(0xC6, 0xDA, 0xFC),
            primary_bottom: c(0x9D, 0xBC, 0xF0),
            primary_hover_top: c(0xDC, 0xE8, 0xFF),
            primary_hover_bottom: c(0xB4, 0xCE, 0xF8),
            primary_text: c(0x06, 0x10, 0x1F),
            primary_border: c(0xDC, 0xE8, 0xFF),
            danger_top: c(0xB6, 0x25, 0x3B),
            danger_bottom: c(0x8E, 0x17, 0x28),
            danger_hover_top: c(0xD4, 0x2C, 0x44),
            danger_hover_bottom: c(0xA3, 0x1B, 0x2E),
            danger_text: c(0xFF, 0xF2, 0xF4),
            danger_border: c(0x7E, 0x14, 0x24),
            normal_bg: rgba(0x11, 0x1A, 0x2C, 219),
            normal_hover: rgba(0x1A, 0x27, 0x40, 235),
            normal_border: c(0x33, 0x49, 0x6F),
            normal_text: c(0xDC, 0xE7, 0xF8),
        }
    }

    /// "Тушь и красный": paper background, ink borders and text, black-ink
    /// primary, red danger, white normal buttons with ink border.
    fn ink() -> Palette {
        Palette {
            bg: c(0xF2, 0xF1, 0xED),
            surface: rgba(0xFF, 0xFF, 0xFF, 217),
            surface_alt: rgba(0xEE, 0xEE, 0xEC, 235),
            sidebar: rgba(0xF8, 0xF7, 0xF4, 224),
            border: c(0x1B, 0x1C, 0x22),
            text: c(0x11, 0x12, 0x16),
            text_secondary: c(0x5B, 0x5D, 0x67),
            text_on_accent: c(0xFF, 0xFF, 0xFF),
            accent: c(0xC9, 0x14, 0x2A),
            accent_hover: c(0xE0, 0x1B, 0x33),
            accent_solid: c(0xC9, 0x14, 0x2A),
            accent_solid_hover: c(0xDD, 0x1A, 0x31),
            accent_soft: c(0xE6, 0xE5, 0xE2),
            success: c(0x2E, 0x7D, 0x5B),
            warning: c(0x9C, 0x64, 0x18),
            error: c(0xC9, 0x14, 0x2A),
            console_bg: c(0x12, 0x13, 0x18),
            console_text: c(0xEC, 0xEF, 0xF5),
            sel_bg: c(0x17, 0x18, 0x1D),
            sel_text: c(0xFF, 0xFF, 0xFF),
            sel_bar: c(0xE0, 0x1B, 0x33),
            primary_top: c(0x2B, 0x2D, 0x36),
            primary_bottom: c(0x13, 0x14, 0x18),
            primary_hover_top: c(0x3B, 0x3E, 0x4A),
            primary_hover_bottom: c(0x1E, 0x20, 0x27),
            primary_text: c(0xFF, 0xFF, 0xFF),
            primary_border: c(0x0E, 0x0F, 0x12),
            danger_top: c(0xE0, 0x1B, 0x33),
            danger_bottom: c(0xB8, 0x12, 0x26),
            danger_hover_top: c(0xF2, 0x2A, 0x42),
            danger_hover_bottom: c(0xCC, 0x17, 0x30),
            danger_text: c(0xFF, 0xFF, 0xFF),
            danger_border: c(0x9E, 0x10, 0x20),
            normal_bg: c(0xFF, 0xFF, 0xFF),
            normal_hover: c(0xF1, 0xF1, 0xEF),
            normal_border: c(0x1B, 0x1C, 0x22),
            normal_text: c(0x11, 0x12, 0x16),
        }
    }
}

/// Black or white, whichever stays readable on top of `bg`.
pub(super) fn readable_text_on(bg: Color32) -> Color32 {
    let l = 0.2126 * (bg.r() as f32 / 255.0)
        + 0.7152 * (bg.g() as f32 / 255.0)
        + 0.0722 * (bg.b() as f32 / 255.0);
    if l > 0.5 {
        Color32::from_rgb(0x1A, 0x1D, 0x21)
    } else {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    }
}

/// Slightly lightens/darkens an opaque color without changing its alpha.
pub(super) fn shade(color: Color32, factor: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (color.r() as f32 * factor).clamp(0.0, 255.0) as u8,
        (color.g() as f32 * factor).clamp(0.0, 255.0) as u8,
        (color.b() as f32 * factor).clamp(0.0, 255.0) as u8,
        color.a(),
    )
}

/// Linear blend of two colours in RGB; alpha is taken from `a` (or from `b`
/// when `a` is fully transparent).
pub(super) fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    let alpha = if a.a() == 0 { b.a() } else { a.a() };
    Color32::from_rgba_unmultiplied(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()), alpha)
}

pub(super) fn font_semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub(super) fn font_reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub(super) fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub(super) fn font_icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}


// ===================== egui visuals, fonts and window chrome =====================

pub(super) fn apply_theme(ctx: &egui::Context, theme: &str) {
    let p = Palette::for_theme(theme);
    let dark = is_dark_theme(theme);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.bg;
    v.extreme_bg_color = opaque(p.surface);
    v.faint_bg_color = opaque(p.surface_alt);
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_shadow = egui::epaint::Shadow::NONE;
    v.popup_shadow = egui::epaint::Shadow::NONE;
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.rounding = Rounding::same(8.0);
    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.inactive.weak_bg_fill = p.surface;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.rounding = Rounding::same(8.0);
    v.widgets.hovered.bg_fill = p.surface_alt;
    v.widgets.hovered.weak_bg_fill = p.surface_alt;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.rounding = Rounding::same(8.0);
    v.widgets.active.bg_fill = p.accent_soft;
    v.widgets.active.weak_bg_fill = p.accent_soft;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.active.rounding = Rounding::same(8.0);
    v.widgets.open.bg_fill = p.surface;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v.hyperlink_color = p.accent;
    v.text_cursor.stroke = Stroke::new(1.5_f32, p.text);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        // ComboBox is the only native egui widget here: 7.5 px vertical padding
        // makes it the same height as draw_input / draw_button (36 px).
        s.spacing.button_padding = egui::vec2(14.0, 7.5);
        s.spacing.window_margin = Margin::same(0.0);
        s.spacing.menu_margin = Margin::same(4.0);
        // Defaults for every ScrollArea; the app's floating-scrollbar helper
        // overrides colours locally.
        s.spacing.scroll.floating = true;
        s.spacing.scroll.foreground_color = false;
        s.spacing.scroll.bar_width = 7.0;
        s.spacing.scroll.floating_width = 7.0;
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.spacing.scroll.bar_inner_margin = 2.0;
        s.spacing.scroll.bar_outer_margin = 2.0;
        s.spacing.scroll.handle_min_length = 28.0;
        s.spacing.scroll.dormant_background_opacity = 0.0;
        s.spacing.scroll.active_background_opacity = 0.0;
        s.spacing.scroll.interact_background_opacity = 0.0;
        s.spacing.scroll.dormant_handle_opacity = 1.0;
        s.spacing.scroll.active_handle_opacity = 1.0;
        s.spacing.scroll.interact_handle_opacity = 1.0;
        s.text_styles
            .insert(egui::TextStyle::Body, FontId::new(TEXT_BODY, FontFamily::Proportional));
        s.text_styles
            .insert(egui::TextStyle::Button, FontId::new(TEXT_BODY, FontFamily::Proportional));
        s.text_styles
            .insert(egui::TextStyle::Small, FontId::new(TEXT_CAPTION, FontFamily::Proportional));
        s.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::new(TEXT_TITLE, FontFamily::Name("semibold".into())),
        );
        s.text_styles
            .insert(egui::TextStyle::Monospace, FontId::new(TEXT_MONO, FontFamily::Monospace));
    });
}

/// Sets the window/taskbar icons from the executable's embedded icon resource.
/// Winit's window icon path on Windows updates only the small icon; sending
/// both WM_SETICON values keeps the taskbar and Alt+Tab icon in sync with the
/// current app.ico even when Explorer has an old cached icon for the path.
#[cfg(target_os = "windows")]
pub(super) fn apply_window_icon(frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            typ: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn SendMessageW(
            hwnd: *mut c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const IMAGE_ICON: u32 = 1;

    if let Ok(handle) = frame.window_handle() {
        if let RawWindowHandle::Win32(win) = handle.as_raw() {
            let hwnd = win.hwnd.get() as *mut c_void;
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let resource = 1usize as *const u16; // ICON id 1 from app.rc
                let small = LoadImageW(hinst, resource, IMAGE_ICON, 16, 16, 0);
                let big = LoadImageW(hinst, resource, IMAGE_ICON, 32, 32, 0);
                if !small.is_null() {
                    SendMessageW(hwnd, WM_SETICON, ICON_SMALL, small as isize);
                }
                if !big.is_null() {
                    SendMessageW(hwnd, WM_SETICON, ICON_BIG, big as isize);
                }
            }
        }
    }
}

pub(super) fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |key: &str, path: &str| -> bool {
        match std::fs::read(path) {
            Ok(bytes) => {
                fonts
                    .font_data
                    .insert(key.to_owned(), egui::FontData::from_owned(bytes));
                true
            }
            Err(_) => false,
        }
    };
    let segoe = add("segoe", r"C:\Windows\Fonts\segoeui.ttf");
    let semibold = add("semibold", r"C:\Windows\Fonts\seguisb.ttf");
    let icons = add("icons", r"C:\Windows\Fonts\segmdl2.ttf");
    let consola = add("consola", r"C:\Windows\Fonts\consola.ttf");
    // Symbol fallback: Segoe UI lacks glyphs such as "✓" (U+2713) and renders
    // them as tofu boxes. Appended after the main fonts so it is only used for
    // characters the primary fonts do not cover.
    let symbols_ok = add("symbols", r"C:\Windows\Fonts\seguisym.ttf");
    if symbols_ok {
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Monospace,
        ] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("symbols".to_owned());
        }
    }

    if segoe {
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("segoe".to_owned());
    }
    let prop_fallback = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut semi_family: Vec<String> = Vec::new();
    if semibold {
        semi_family.push("semibold".to_owned());
    }
    semi_family.extend(prop_fallback.iter().cloned());
    fonts
        .families
        .insert(egui::FontFamily::Name("semibold".into()), semi_family);
    let mut icon_family: Vec<String> = Vec::new();
    if icons {
        icon_family.push("icons".to_owned());
    }
    icon_family.extend(prop_fallback.iter().cloned());
    fonts
        .families
        .insert(egui::FontFamily::Name("icons".into()), icon_family);
    if consola {
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "consola".to_owned());
    }
    ctx.set_fonts(fonts);
}

/// Applies rounded corners to the borderless main window (Windows 11 DWM).
/// On older Windows the call simply fails and the window stays square.
#[cfg(target_os = "windows")]
pub(super) fn apply_rounded_window_corners(frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }

    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) -> i32;

    // DWMWA_WINDOW_CORNER_PREFERENCE / DWMWCP_ROUND
    const CORNER_PREFERENCE: u32 = 33;
    const ROUND: i32 = 2;

    if let Ok(handle) = frame.window_handle() {
        if let RawWindowHandle::Win32(win) = handle.as_raw() {
            let hwnd = win.hwnd.get() as *mut c_void;
            let dll: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
            unsafe {
                let module = LoadLibraryW(dll.as_ptr());
                if module.is_null() {
                    return;
                }
                let proc = GetProcAddress(module, b"DwmSetWindowAttribute\0".as_ptr());
                if proc.is_null() {
                    return;
                }
                let set: DwmSetWindowAttributeFn = std::mem::transmute(proc);
                set(
                    hwnd,
                    CORNER_PREFERENCE,
                    &ROUND as *const i32 as *const c_void,
                    std::mem::size_of::<i32>() as u32,
                );
            }
        }
    }
}

