//! Sidebar navigation helpers and top-bar/icon buttons.
//!
//! Maps tabs and subsections to their labels/icons and paints navigation
//! glyphs. Page content and navigation state live in `app.rs` / tab modules.
use super::*;
use eframe::egui;
use egui::{Color32, Rounding, Sense, Stroke};

pub(super) fn nav_default_key(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "overview_status",
        Tab::Watchdog => "watchdog_monitoring",
        Tab::Strategies => "strategies_list",
        Tab::Finder => "finder_auto",
        Tab::Lists => "lists_general",
        Tab::ZapretSettings => "zapret_settings_log",
        Tab::TgProxy => "tgproxy_connection",
        Tab::Dpi => "dpi_run",
        Tab::AppSettings => "app_settings_launch",
    }
}

/// Small indented submenu row used for the contextual sections of the active
/// main tab in the sidebar.
pub(super) fn nav_sub_item(ui: &mut egui::Ui, p: &Palette, text: &str, selected: bool) -> bool {
    nav_sub_item_icon(ui, p, text, selected, None)
}

pub(super) fn nav_sub_item_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &str,
    selected: bool,
    icon: Option<&str>,
) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text)
    });
    let inset = rect.shrink2(egui::vec2(15.0, 1.5));
    let bg = if selected {
        p.sel_bg
    } else if resp.hovered() {
        p.surface_alt
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(inset, Rounding::same(6.0), bg);
    if selected && p.sel_bar.a() > 0 {
        let bar = egui::Rect::from_min_size(
            egui::pos2(inset.left(), inset.center().y - 7.0),
            egui::vec2(2.0, 14.0),
        );
        ui.painter().rect_filled(bar, Rounding::same(1.0), p.sel_bar);
    }
    let font = if selected {
        font_semi(MENU_SUB)
    } else {
        font_reg(MENU_SUB)
    };
    let color = if selected {
        p.sel_text
    } else {
        p.text_secondary
    };
    let text_x = if let Some(glyph) = icon {
        ui.painter().text(
            egui::pos2(inset.left() + 15.0, inset.center().y),
            egui::Align2::LEFT_CENTER,
            glyph,
            font_icon(12.0),
            color,
        );
        inset.left() + 33.0
    } else {
        inset.left() + 8.0
    };
    ui.painter().text(
        egui::pos2(text_x, inset.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        color,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, inset, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn nav_group_caption(ui: &mut egui::Ui, p: &Palette, text: &str, icon: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    let color = p.text_secondary;
    ui.painter().text(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        font_icon(12.0),
        color,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font_semi(MENU_GROUP),
        color,
    );
}

pub(super) fn nav_group_divider(ui: &mut egui::Ui, p: &Palette) {
    ui.add_space(6.0);
    let (line_rect, _) = ui
        .allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(line_rect.left() + 18.0, line_rect.top()),
            egui::pos2(line_rect.right() - 22.0, line_rect.bottom()),
        ),
        Rounding::ZERO,
        p.border,
    );
    ui.add_space(6.0);
}

pub(super) fn rail_divider(ui: &mut egui::Ui, p: &Palette) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 1.0), Sense::hover());
        ui.painter().rect_filled(rect, Rounding::ZERO, p.border);
    });
    ui.add_space(4.0);
}

pub(super) fn nav_item_icon(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &str,
    selected: bool,
    icon: &str,
) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text)
    });
    let inset = rect.shrink2(egui::vec2(6.0, 0.0));
    let bg = if selected {
        p.sel_bg
    } else if resp.hovered() {
        p.surface_alt
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(inset, Rounding::same(8.0), bg);
    if selected && p.sel_bar.a() > 0 {
        let bar = egui::Rect::from_min_size(
            egui::pos2(inset.left(), inset.top() + 8.0),
            egui::vec2(2.0, (inset.height() - 16.0).max(4.0)),
        );
        ui.painter().rect_filled(bar, Rounding::same(1.0), p.sel_bar);
    }
    let font = if selected {
        font_semi(MENU_SECTION)
    } else {
        font_reg(MENU_SECTION)
    };
    let color = if selected { p.sel_text } else { p.text };
    ui.painter().text(
        egui::pos2(inset.left() + 12.0, inset.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        font_icon(14.0),
        color,
    );
    ui.painter().text(
        egui::pos2(inset.left() + 36.0, inset.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        color,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, inset, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Segoe MDL2 Assets glyph for each top-level section.
pub(super) fn tab_icon(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "\u{E80F}",       // Home
        Tab::Watchdog => "\u{E9D9}",       // Diagnostic (connection watchdog)
        Tab::Strategies => "\u{E768}",     // Play
        Tab::Finder => "\u{E945}",         // LightningBolt
        Tab::Lists => "\u{E8FD}",          // BulletedList
        Tab::ZapretSettings => "\u{E90F}", // Repair
        Tab::TgProxy => "\u{E724}",        // Send
        Tab::Dpi => "\u{E83D}",            // Shield
        Tab::AppSettings => "\u{E713}",    // Settings
    }
}

/// Segoe MDL2 Assets glyph for each sidebar/page subsection.
pub(super) fn section_icon(key: &str) -> Option<&'static str> {
    Some(match key {
        // Overview
        "overview_status" => "\u{E946}",  // Info
        "watchdog_monitoring" => "\u{E81C}", // History
        "watchdog_targets" => "\u{E8FD}",   // BulletedList
        "watchdog_settings" => "\u{E713}",  // Settings
        "overview_actions" => "\u{E768}", // Play
        "overview_filters" => "\u{E71C}", // Filter
        // Strategy finder
        "finder_auto" => "\u{E945}",  // LightningBolt
        "finder_tests" => "\u{E9D9}", // Diagnostic
        // Lists
        "lists_general" => "\u{E774}",    // Globe
        "lists_exclude" => "\u{E72E}",    // Lock
        "lists_ip_exclude" => "\u{E839}", // Ethernet
        // zapret settings
        "zapret_settings_log" => "\u{E81C}",       // History (journal)
        "zapret_settings_updates" => "\u{E895}",   // Sync
        "zapret_settings_integrity" => "\u{E72E}", // Lock
        "zapret_settings_hide" => "\u{E890}",      // View
        "zapret_settings_location" => "\u{E838}",  // FolderOpen
        // Telegram proxy
        "tgproxy_connection" => "\u{E71B}",  // Link
        "tgproxy_settings" => "\u{E713}",    // Settings
        "tgproxy_log" => "\u{E81C}",         // History (journal)
        "tgproxy_integrity" => "\u{E896}",   // Download
        "dpi_run" => "\u{E721}",             // Search
        "dpi_settings" => "\u{E713}",        // Settings
        "dpi_log" => "\u{E81C}",             // History (journal)
        "dpi_module" => "\u{E896}",          // Download
        // App settings
        "app_settings_launch" => "\u{E7E8}",    // PowerButton
        "app_settings_interface" => "\u{E790}", // Color
        "app_settings_log" => "\u{E81C}",       // History (journal)
        "app_settings_update" => "\u{E895}",    // Sync
        "app_settings_wizard" => "\u{E7BE}",    // Education (setup wizard)
        "app_settings_reset" => "\u{E74D}",     // Delete
        _ => return None,
    })
}
pub(super) fn is_tgproxy_section_key(key: &str) -> bool {
    matches!(
        key,
        "tgproxy_connection" | "tgproxy_settings" | "tgproxy_log" | "tgproxy_integrity"
    )
}

pub(super) fn is_dpi_section_key(key: &str) -> bool {
    matches!(
        key,
        "dpi_run" | "dpi_settings" | "dpi_log" | "dpi_module"
    )
}

/// Square icon button used by the collapsed sidebar rail.
pub(super) fn rail_button(
    ui: &mut egui::Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
    selected: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    let btn = egui::Rect::from_center_size(rect.center(), egui::vec2(40.0, 40.0));
    let bg = if selected {
        p.sel_bg
    } else if resp.hovered() {
        p.surface_alt
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(btn, Rounding::same(10.0), bg);
    if selected {
        let bar = if p.sel_bar.a() > 0 { p.sel_bar } else { p.accent };
        ui.painter().rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 2.0, rect.center().y - 9.0),
                egui::vec2(3.0, 18.0),
            ),
            Rounding::same(1.5),
            bar,
        );
    }
    let color = if selected {
        p.sel_text
    } else if resp.hovered() {
        p.text
    } else {
        p.text_secondary
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        font_icon(18.0),
        color,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, btn, 10.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn chrome_button(
    ui: &mut egui::Ui,
    p: &Palette,
    glyph: &str,
    label: &str,
    close: bool,
    width: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 52.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() {
        let bg = if close {
            c(0xE8, 0x11, 0x23)
        } else {
            p.surface_alt
        };
        ui.painter().rect_filled(rect, Rounding::ZERO, bg);
    }
    let color = if close && resp.hovered() {
        Color32::WHITE
    } else {
        p.text
    };
    ui.painter()
        .text(rect.center(), egui::Align2::CENTER_CENTER, glyph, font_icon(10.0), color);
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect.shrink(3.0), 2.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Hamburger toggle that shows/hides the left navigation menu.
pub(super) fn sidebar_toggle_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 30.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() || resp.has_focus() {
        ui.painter()
            .rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "\u{E700}", // Segoe MDL2 Assets: GlobalNavButton
        font_icon(13.0),
        if resp.hovered() || resp.has_focus() {
            p.accent
        } else {
            p.text_secondary
        },
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Bell that opens the notification history; the dot marks unread entries.
pub(super) fn bell_button(
    ui: &mut egui::Ui,
    p: &Palette,
    unread: bool,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 30.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "\u{EA8F}", // Segoe MDL2 Assets: Ringer
        font_icon(12.0),
        if unread { p.accent } else { p.text_secondary },
    );
    if unread {
        ui.painter().circle_filled(
            egui::pos2(rect.right() - 7.0, rect.top() + 7.0),
            3.0,
            p.accent,
        );
    }
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Question-mark button that opens the built-in help window.
pub(super) fn help_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 30.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() || resp.has_focus() {
        ui.painter()
            .rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    }
    let fg = if resp.hovered() || resp.has_focus() {
        p.accent
    } else {
        p.text_secondary
    };
    ui.painter().circle_stroke(
        rect.center(),
        8.5,
        Stroke::new(1.4_f32, fg),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        font_semi(12.5),
        fg,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &str,
    size: f32,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, 32.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font_reg(size),
        p.text,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Square button with a Segoe MDL2 Assets glyph (as opposed to `icon_button`,
/// which paints a text glyph with the regular font).
pub(super) fn glyph_button(
    ui: &mut egui::Ui,
    p: &Palette,
    glyph: &str,
    size: f32,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, 32.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
    });
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        font_icon(size),
        p.text,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 6.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Clickable version badge in the title bar: opens the zapret folder.
pub(super) fn badge(ui: &mut egui::Ui, p: &Palette, text: &str, tip: &str) -> egui::Response {
    let gal = ui.fonts(|f| {
        f.layout_no_wrap(text.to_owned(), font_semi(TEXT_CAPTION), p.accent)
    });
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(gal.size().x + 20.0, 22.0),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip)
    });
    let bg = if resp.hovered() {
        p.border
    } else {
        p.accent_soft
    };
    ui.painter().rect_filled(rect, Rounding::same(11.0), bg);
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font_semi(TEXT_CAPTION),
        p.accent,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 11.0);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip.to_owned())
}

pub(super) fn pill(
    ui: &mut egui::Ui,
    p: &Palette,
    dot: Color32,
    text: &str,
    clickable: bool,
    tip: &str,
) -> egui::Response {
    let gal = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font_reg(TEXT_MUTED), p.text_secondary));
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(10.0 + 8.0 + 6.0 + gal.size().x + 10.0, 24.0),
        sense,
    );
    if clickable {
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text)
        });
    }
    let bg = if clickable && resp.hovered() {
        p.border
    } else {
        p.surface_alt
    };
    ui.painter().rect_filled(rect, Rounding::same(12.0), bg);
    ui.painter().circle_filled(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        4.0,
        dot,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font_reg(TEXT_MUTED),
        p.text_secondary,
    );
    if clickable {
        if resp.has_focus() {
            paint_focus_ring(ui, p, rect, 10.0);
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
    } else {
        resp
    }
}

