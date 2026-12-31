//! Modal dialogs, notifications, toasts and the built-in help window.
//!
//! All overlay UI lives here: the notification history panel, help viewer,
//! toast queue, generic confirmation modal, file-integrity dialog and manager
//! backup restore dialog. These methods only paint overlays and dispatch
//! user choices through `Action` / `ModalCmd`.
use super::*;
use crate::{core, help};
use eframe::egui;
use egui::{Color32, RichText, Rounding, Sense, Stroke};

/// Whether an outside click may dismiss a dialog this frame. A dialog that was
/// closed or replaced (`prev_open == false` or a different `key`) is fresh:
/// the click that opened it must not be treated as an outside click.
pub(super) fn modal_allows_outside_click(prev_open: bool, prev_key: u64, key: u64) -> bool {
    prev_open && prev_key == key
}

/// Picks a button style from the command semantics, not from its localized
/// caption. Custom labels such as "Остаться" or "Покинуть без сохранения" must
/// stay neutral/dangerous instead of accidentally becoming primary.
fn modal_button_kind(cmd: &ModalCmd, label: &str) -> BtnKind {
    if matches!(
        cmd,
        ModalCmd::ClearResults
            | ModalCmd::ReinstallZapret
            | ModalCmd::DeleteAppData
            | ModalCmd::DiscardListEdits(_)
            | ModalCmd::LeaveLists(_)
            | ModalCmd::ExitDiscardLists
            | ModalCmd::DpiRemoveConfirm
            | ModalCmd::DpiClearReportsConfirm
            | ModalCmd::DpiDeleteBackupConfirm(_)
            | ModalCmd::TgProxyRemoveConfirm
            | ModalCmd::TgProxyDeleteBackupConfirm(_)
            | ModalCmd::TgProxyStopExternalConfirm
            | ModalCmd::HideConfirmNew
    ) {
        BtnKind::Danger
    } else if matches!(
        cmd,
        ModalCmd::Close
            | ModalCmd::OpenChangelog
            | ModalCmd::ExitApp
            | ModalCmd::DpiShowModuleFile
            | ModalCmd::DpiLaunchModule
            | ModalCmd::TgProxyShowModuleFile
            | ModalCmd::TgProxyLaunchModule
            | ModalCmd::CancelHideEnable
    ) {
        BtnKind::Normal
    } else if matches!(
        cmd,
        ModalCmd::CloseToTray
            | ModalCmd::SaveListsAndLeave(_)
            | ModalCmd::SaveListsAndExit
            | ModalCmd::ResetSettings
            | ModalCmd::HideConfirmEnable
    ) {
        BtnKind::Primary
    } else if label.contains("Закрыть")
        || label.contains("Отмена")
        || label.contains("Cancel")
        || label.contains("Остаться")
        || label.contains("Stay")
        || label.contains("Вручную")
        || label.contains("Manually")
        || label.contains("Добавить")
        || label.contains("Append")
        || label == "ОК"
        || label == "OK"
        || label == "Позже"
        || label == "Later"
        || label == "Взять из приложения"
        || label == "Use embedded"
        || label == "Нет"
        || label == "No"
    {
        BtnKind::Normal
    } else {
        BtnKind::Primary
    }
}

/// Matches the native help window title bar to the app theme. On Windows 11
/// this also recolours the caption, border and title text; older Windows
/// versions simply ignore the colour attributes and use the dark flag.
#[cfg(target_os = "windows")]
fn apply_help_titlebar(ru: bool, dark: bool, p: &Palette) -> bool {
    use std::ffi::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    }
    // raw-dylib links straight against the system DLL without needing an
    // import library from the MinGW toolchain.
    #[link(name = "dwmapi", kind = "raw-dylib")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            attr: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }
    fn colorref(c: Color32) -> u32 {
        (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
    }
    let title = if ru {
        "Справка — ZapretDeck"
    } else {
        "Help — ZapretDeck"
    };
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
        if hwnd.is_null() {
            return false;
        }
        let flag: i32 = if dark { 1 } else { 0 };
        let flag_ptr = &flag as *const i32 as *const c_void;
        // 20 — Windows 10 2004+, 19 — Windows 10 1809/1903.
        let _ = DwmSetWindowAttribute(hwnd, 20, flag_ptr, 4);
        let _ = DwmSetWindowAttribute(hwnd, 19, flag_ptr, 4);
        // 35 caption, 36 text, 34 border (Windows 11+).
        let caption = colorref(p.bg);
        let text = colorref(p.text);
        let border = colorref(p.border);
        let _ = DwmSetWindowAttribute(
            hwnd,
            35,
            &caption as *const u32 as *const c_void,
            4,
        );
        let _ = DwmSetWindowAttribute(hwnd, 36, &text as *const u32 as *const c_void, 4);
        let _ = DwmSetWindowAttribute(
            hwnd,
            34,
            &border as *const u32 as *const c_void,
            4,
        );
        true
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_help_titlebar(_ru: bool, _dark: bool, _p: &Palette) -> bool {
    false
}

/// Empty state for a help search with no results. Returns true when the user
/// pressed "Reset search".
fn draw_help_empty_state(
    ui: &mut egui::Ui,
    p: &Palette,
    ru: bool,
    query: &str,
    height: f32,
) -> bool {
    let mut reset = false;
    let full_w = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(full_w, height.max(140.0)),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.add_space((height * 0.16).clamp(16.0, 72.0));
            ui.label(
                RichText::new("\u{E721}") // Search
                    .font(font_icon(24.0))
                    .color(p.text_secondary),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(if ru {
                    "Ничего не найдено"
                } else {
                    "Nothing found"
                })
                .font(font_semi(TEXT_CARD))
                .color(p.text),
            );
            ui.add_space(4.0);
            let q = query.trim();
            let desc = if ru {
                format!(
                    "По запросу «{q}» ничего нет. Измените запрос или сбросьте поиск."
                )
            } else {
                format!(
                    "Nothing matches “{q}”. Change the query or reset the search."
                )
            };
            let desc_w = ui.available_width().min(460.0).max(160.0);
            ui.allocate_ui_with_layout(
                egui::vec2(desc_w, 0.0),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(desc).size(TEXT_MUTED).color(p.text_secondary),
                        )
                        .wrap(),
                    );
                },
            );
            ui.add_space(12.0);
            if draw_btn(
                ui,
                p,
                if ru {
                    "Сбросить поиск"
                } else {
                    "Reset search"
                },
                BtnKind::Normal,
                true,
            ) {
                reset = true;
            }
        },
    );
    reset
}

impl App {
    /// Notification history, opened from the bell in the top-left corner.
    /// Entries are kept on disk until the user presses "Clear history".
    pub(super) fn draw_notifications(&mut self, ctx: &egui::Context) {
        if !self.notif_open {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let mut open = true;
        let title = self.lv("Уведомления", "Notifications");
        let clear = self.lv("Очистить историю", "Clear history");
        let empty = self.lv("Уведомлений пока нет.", "No notifications yet.");
        let mut clear_clicked = false;

        let win_resp = egui::Window::new(title.clone())
            .id(egui::Id::new("notifications_window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            // Below the top bar and to the right of the sidebar, so the history
            // does not cover the navigation.
            .anchor(egui::Align2::LEFT_TOP, egui::vec2(248.0, 58.0))
            .default_width(400.0)
            .frame(
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(14.0)),
            )
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(title.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip = self.lv("Закрыть", "Close");
                        if glyph_button(ui, &p, "\u{E8BB}", 11.0, &tip, 34.0)
                            .on_hover_text(tip.clone())
                            .clicked()
                        {
                            open = false;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if draw_btn(ui, &p, &clear, BtnKind::Normal, !self.notices.is_empty()) {
                        clear_clicked = true;
                    }
                });
                draw_separator(ui, &p, 8.0, 8.0);
                if self.notices.is_empty() {
                    draw_muted(ui, &p, &empty);
                } else {
                    style_floating_scroll(ui, &p);
                    egui::ScrollArea::vertical()
                    .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                        .id_salt("notif_scroll")
                        .max_height(360.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for n in &self.notices {
                                let color = match n.kind {
                                    NoticeKind::Info => p.accent,
                                    NoticeKind::Success => p.success,
                                    NoticeKind::Warning => p.warning,
                                    NoticeKind::Error => p.error,
                                };
                                ui.horizontal(|ui| {
                                    let (dot, _) = ui.allocate_exact_size(
                                        egui::vec2(12.0, 18.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        egui::pos2(dot.left() + 5.0, dot.center().y),
                                        3.5,
                                        color,
                                    );
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(n.time.as_str())
                                                .size(TEXT_CAPTION)
                                                .color(p.text_secondary),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(n.text.as_str())
                                                    .size(TEXT_MUTED)
                                                    .color(p.text),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                                draw_separator(ui, &p, 5.0, 5.0);
                            }
                        });
                }
            });

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            open = false;
        }
        if let Some(resp) = win_resp {
            let rect = resp.response.rect;
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer.interact_pos().map_or(false, |pos| {
                        !rect.contains(pos)
                            // The bell itself toggles the panel in the top bar.
                            && !(pos.y < 56.0 && pos.x < 320.0)
                    })
            });
            if clicked_outside {
                open = false;
            }
        }
        if clear_clicked {
            self.notices.clear();
            self.save_notices();
        }
        if !open {
            self.notif_open = false;
        }
    }

    /// Separate native help window: a real OS viewport that can be moved
    /// anywhere on the desktop, including outside the main window. Falls back
    /// to an embedded egui window only if the backend lacks viewport support.
    pub(super) fn draw_help_window(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            self.help_chrome_key = None;
            return;
        }
        let ru = self.settings.lang == "ru";
        let title = if ru {
            "Справка — ZapretDeck"
        } else {
            "Help — ZapretDeck"
        };
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size([420.0, 320.0])
            .with_resizable(true);
        if let Some((w, h, rgba)) = decode_icon() {
            builder = builder.with_icon(egui::viewport::IconData {
                rgba,
                width: w as u32,
                height: h as u32,
            });
        }
        let viewport_id = egui::ViewportId::from_hash_of("zapretdeck_help");
        ctx.show_viewport_immediate(viewport_id, builder, |ctx, class| {
            self.help_viewport_ui(ctx, class);
        });
    }

    pub(super) fn help_viewport_ui(&mut self, ctx: &egui::Context, class: egui::ViewportClass) {
        // Keyboard focus may be in the help window itself (it is a separate
        // OS viewport), so handle F1/Esc here as well as in the main window.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1))
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.help_open = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.help_open = false;
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        if class == egui::ViewportClass::Embedded {
            // Backend without native multi-viewport support: use an embedded
            // window inside the main viewport instead.
            let topics = help::topics();
            if topics.is_empty() {
                return;
            }
            let mut open = true;
            let title = if ru { "Справка" } else { "Help" };
            let screen = ctx.screen_rect();
            let body_h = (screen.height() * 0.58).clamp(220.0, 560.0);
            let default_w = 860.0_f32.min((screen.width() - 32.0).max(420.0));
            let default_pos = egui::pos2(
                (screen.center().x - default_w / 2.0).max(screen.left() + 12.0),
                screen.top() + 64.0,
            );
            let default_h = (body_h + 86.0).min(screen.height() - 64.0).max(360.0);
            egui::Window::new(title)
                .id(egui::Id::new("help_window"))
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
                        .inner_margin(Margin::same(14.0)),
                )
                .show(ctx, |ui| {
                    ui.set_width(ui.available_width());
                    self.draw_help_content(ui, &p, ru, body_h);
                });
            if !open {
                self.help_open = false;
            }
            return;
        }
        // Native viewport: fills its own OS window. Its content height follows
        // the current window size, so resizing keeps the layout usable.
        let chrome_key = format!("{}|{}", self.settings.theme, ru);
        if self.help_chrome_key.as_deref() != Some(chrome_key.as_str())
            && apply_help_titlebar(ru, is_dark_theme(&self.settings.theme), &p)
        {
            self.help_chrome_key = Some(chrome_key);
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg)
                    .inner_margin(Margin::same(10.0)),
            )
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(14.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let body_h = (ui.available_height() - 2.0).max(120.0);
                        self.draw_help_content(ui, &p, ru, body_h);
                    });
            });
    }

    pub(super) fn draw_help_content(&mut self, ui: &mut egui::Ui, p: &Palette, ru: bool, body_h: f32) {
        let topics = help::topics();
        if topics.is_empty() {
            return;
        }
        let drag_scroll = self.settings.drag_scroll_by_mouse;
        let mut selected = self.help_selected.min(topics.len() - 1);
        let mut query = self.help_query.clone();
        let search_label = if ru {
            "Поиск по справке"
        } else {
            "Search help"
        };
        let search_hint = if ru {
            "Например: списки, DPI…"
        } else {
            "For example: lists, Telegram, DPI…"
        };
        let clear_tip = if ru {
            "Очистить поиск"
        } else {
            "Clear search"
        };
        let no_results = if ru {
            "Ничего не найдено."
        } else {
            "Nothing found."
        };
        let visible: Vec<usize> = topics
            .iter()
            .enumerate()
            .filter(|(_, t)| help::matches_query(t, &query, ru))
            .map(|(i, _)| i)
            .collect();
        // When a search query hides the currently opened topic, jump to the
        // first matching one so the article always matches what is typed.
        let mut scroll_selected_into_view = false;
        if !query.trim().is_empty() && !visible.contains(&selected) {
            if let Some(&first) = visible.first() {
                selected = first;
                scroll_selected_into_view = true;
            }
        }
        let mut reset_search = false;
        let wide = ui.available_width() >= 620.0;
        if wide {
            // A little wider than before so the search placeholder and the
            // longest topic titles fit without clipping.
            let toc_w = 240.0_f32.min((ui.available_width() * 0.34).max(160.0));
            let toc_h = (body_h - 64.0).max(100.0);
            let search_w = (toc_w - 4.0).max(100.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(toc_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let lbl = ui.label(
                            RichText::new(search_label)
                                .font(font_semi(TEXT_MUTED))
                                .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        let edit_resp = draw_search_input(
                            ui,
                            p,
                            &mut query,
                            search_w,
                            search_hint,
                            clear_tip,
                        );
                        let _ = edit_resp.labelled_by(lbl.id);
                        ui.add_space(8.0);
                        style_floating_scroll(ui, p);
                        egui::ScrollArea::vertical()
                            .drag_to_scroll(drag_scroll)
                            .id_salt("help_toc_scroll")
                            .max_height(toc_h)
                            .min_scrolled_height(toc_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Leave the floating scrollbar column clear.
                                let list_w = (ui.available_width() - 8.0).max(80.0);
                                ui.set_width(list_w);
                                if visible.is_empty() {
                                    ui.add_space(4.0);
                                    draw_muted(ui, p, no_results);
                                } else {
                                    let mut last_cat: Option<&'static str> = None;
                                    let mut selected_rect: Option<egui::Rect> = None;
                                    for &idx in &visible {
                                        let t = &topics[idx];
                                        let cat = help::category(t, ru);
                                        if last_cat != Some(cat) {
                                            if last_cat.is_some() {
                                                ui.add_space(8.0);
                                            }
                                            ui.horizontal(|ui| {
                                                ui.add_space(15.0);
                                                ui.label(
                                                    RichText::new(cat)
                                                        .font(font_semi(TEXT_CAPTION))
                                                        .color(p.text_secondary),
                                                );
                                            });
                                            ui.add_space(2.0);
                                            last_cat = Some(cat);
                                        }
                                        if idx == selected && scroll_selected_into_view {
                                            let top_left = ui.cursor().min;
                                            let w = ui.available_width();
                                            selected_rect = Some(egui::Rect::from_min_size(
                                                top_left,
                                                egui::vec2(w, 26.0),
                                            ));
                                        }
                                        if nav_sub_item(
                                            ui,
                                            p,
                                            help::title(t, ru),
                                            idx == selected,
                                        ) {
                                            selected = idx;
                                        }
                                    }
                                    if let Some(rect) = selected_rect {
                                        ui.scroll_to_rect(
                                            rect.expand2(egui::vec2(0.0, 8.0)),
                                            Some(egui::Align::Center),
                                        );
                                    }
                                }
                            });
                    },
                );
                ui.add_space(8.0);
                let (div_rect, _) =
                    ui.allocate_exact_size(egui::vec2(1.0, body_h), Sense::hover());
                ui.painter()
                    .rect_filled(div_rect, Rounding::ZERO, p.border);
                ui.add_space(8.0);
                let article_w = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(article_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        if visible.is_empty() {
                            if draw_help_empty_state(ui, p, ru, &query, body_h) {
                                reset_search = true;
                            }
                        } else {
                            draw_help_article(
                                ui,
                                p,
                                &topics[selected],
                                ru,
                                body_h,
                                drag_scroll,
                            );
                        }
                    },
                );
            });
        } else {
            // Narrow layout: the table of contents collapses into a dropdown
            // above the article.
            let full_w = ui.available_width().max(120.0);
            // Same outer width as the ComboBox below, so both right edges line up.
            let field_w = (full_w - 4.0).max(140.0);
            let lbl = ui.label(
                RichText::new(search_label)
                    .font(font_semi(TEXT_MUTED))
                    .color(p.text_secondary),
            );
            ui.add_space(4.0);
            let edit_resp =
                draw_search_input(ui, p, &mut query, field_w, search_hint, clear_tip);
            let _ = edit_resp.labelled_by(lbl.id);
            ui.add_space(6.0);
            let article_h = (body_h - 74.0).max(140.0);
            if visible.is_empty() {
                if draw_help_empty_state(ui, p, ru, &query, article_h) {
                    reset_search = true;
                }
            } else {
                egui::ComboBox::from_id_salt("help_topic_select").app_style(&p)
                    .width(field_w)
                    .selected_text(help::title(&topics[selected], ru))
                    .show_ui(ui, |ui| {
                        for &idx in &visible {
                            ui.selectable_value(
                                &mut selected,
                                idx,
                                help::title(&topics[idx], ru),
                            );
                        }
                    });
                ui.add_space(8.0);
                draw_help_article(
                    ui,
                    p,
                    &topics[selected],
                    ru,
                    article_h,
                    drag_scroll,
                );
            }
        }
        if reset_search {
            query.clear();
        }
        self.help_query = query;
        self.help_selected = selected;
    }

    /// Auto-dismissing overlay in the bottom-right corner: no Close/OK button.
    pub(super) fn draw_toast(&mut self, ctx: &egui::Context) {
        let (text, started) = match &self.toast {
            Some((t, when)) => (t.clone(), *when),
            None => return,
        };
        if started.elapsed() > Duration::from_secs(6) {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        egui::Area::new(egui::Id::new("toast_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -44.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(text.as_str()).size(TEXT_MUTED).color(p.text),
                            )
                            .wrap(),
                        );
                    });
            });
    }

    pub(super) fn draw_modal(&mut self, ctx: &egui::Context) {
        // A dialog ignores outside clicks on its first frame: the click that
        // opened it (for example the title-bar X button) is outside its rect
        // and would otherwise dismiss the dialog immediately.
        let modal = match self.modal.take() {
            Some(m) => m,
            None => {
                self.modal_prev_open = false;
                return;
            }
        };
        // A persistent egui `Area` reuses its previous frame size as the next
        // frame's `max_rect`, so a short dialog opened after a tall one (for
        // example, after the test-results list) inherited the tall height and
        // its footer stretched to fill the stale space. Give every dialog its
        // own area id so its size is always derived from its own contents.
        // The id must also change when a dialog replaces another one that is
        // still open (buttons/commands opening a follow-up message), hence the
        // content fingerprint.
        let mut key_hasher = DefaultHasher::new();
        modal.title.hash(&mut key_hasher);
        modal.body.hash(&mut key_hasher);
        for (label, _) in &modal.cmds {
            label.hash(&mut key_hasher);
        }
        self.modal_check
            .as_ref()
            .map(|(label, _)| label)
            .hash(&mut key_hasher);
        let modal_key = key_hasher.finish();
        let outside_click_allowed =
            modal_allows_outside_click(self.modal_prev_open, self.modal_key, modal_key);
        let modal_fresh = !outside_click_allowed;
        if modal_fresh {
            self.modal_gen = self.modal_gen.wrapping_add(1);
        }
        self.modal_key = modal_key;
        self.modal_prev_open = true;
        let p = Palette::for_theme(&self.settings.theme);
        let warn_permanent = self.lv(
            "Файлы будут удалены безвозвратно.",
            "The files will be deleted permanently.",
        );
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("modal_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        // Dialogs scale with the window: a narrow window gets a narrower popup
        // and a shorter scrollable body, so the text and the buttons never clip
        // at the minimum window size (760x540).
        let content_w = (screen.width() * 0.55 - 40.0).clamp(280.0, 600.0);
        let body_h = (screen.height() * 0.45).clamp(120.0, 380.0);
        let mut chosen: Option<ModalCmd> = None;
        let cancel_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        });
        let mut dialog_rect = egui::Rect::NOTHING;
        egui::Area::new(egui::Id::new(("modal_area", self.modal_gen)))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                // Capture hover and clicks over the whole window so the main
                // UI underneath cannot be used while a modal is open. The
                // dialog's own widgets are added after this blocker and win
                // hit-testing inside the dialog.
                ui.interact(
                    screen,
                    ui.id().with("modal_blocker"),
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
                            RichText::new(modal.title.as_str())
                                .font(font_semi(TEXT_SECTION))
                                .color(p.text),
                        );
                        ui.add_space(12.0);
                        style_floating_scroll(ui, &p);
                        let body_scroll = egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                            .id_salt(("modal_body", self.modal_gen))
                            .max_height(body_h)
                            .auto_shrink([false, true]);
                        body_scroll.show(ui, |ui| {
                                // Reserve a right gutter so the floating scrollbar
                                // never covers the dialog text (e.g. the one-time
                                // "What's new" note shown after an update).
                                let content_w =
                                    (ui.available_width() - SCROLL_CONTENT_GUTTER).max(160.0);
                                ui.set_width(content_w);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(modal.body.as_str())
                                            .font(font_reg(TEXT_BODY))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            });
                        if let Some((label, checked)) = self.modal_check.as_mut() {
                            ui.add_space(10.0);
                            let mut value = *checked;
                            let _ = draw_check(ui, &p, &mut value, label);
                            if value != *checked {
                                *checked = value;
                            }
                            if !value && self.modal_check_warn {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(warn_permanent.as_str())
                                            .font(font_reg(TEXT_MUTED))
                                            .color(p.error),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                        ui.add_space(14.0);
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                for (label, cmd) in modal.cmds.iter().rev() {
                                    let kind = modal_button_kind(cmd, label);
                                    if draw_btn(ui, &p, label, kind, true) {
                                        chosen = Some(cmd.clone());
                                    }
                                    ui.add_space(8.0);
                                }
                            },
                        );
                    });
                dialog_rect = frame.response.rect;
            });
        if chosen.is_none() && cancel_key {
            if let Some((_, cmd)) = modal
                .cmds
                .iter()
                .find(|(_, c)| matches!(c, ModalCmd::Close))
            {
                chosen = Some(cmd.clone());
            }
        }
        if chosen.is_none() && outside_click_allowed {
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer
                        .interact_pos()
                        .map_or(false, |pos| !dialog_rect.contains(pos))
            });
            if clicked_outside {
                if let Some((_, cmd)) = modal
                    .cmds
                    .iter()
                    .find(|(_, c)| matches!(c, ModalCmd::Close))
                {
                    chosen = Some(cmd.clone());
                }
            }
        }

        match chosen {
            None => self.modal = Some(modal),
            Some(ModalCmd::Close) => {
                self.modal = None;
                self.modal_check = None;
                self.modal_check_warn = false;
            }
            Some(cmd) => {
                self.modal = None;
                self.run_modal_cmd(cmd);
                if self.modal.is_some() {
                    // A follow-up dialog was opened by this command: treat it
                    // as fresh on the next frame.
                    self.modal_prev_open = false;
                }
                if self.quitting {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Custom "Обновление файла hosts" dialog: preview of new entries, backup
    /// warning, rollback button and the backup restore picker.
    pub(super) fn draw_hosts_dialog(&mut self, ctx: &egui::Context) {
        if self.hosts_dialog.is_none() || self.modal.is_some() {
            return;
        }
        let Some(mut d) = self.hosts_dialog.take() else {
            return;
        };
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum HostsAction {
            None,
            Close,
            Manual,
            Append,
            Replace,
            GotoRestore,
            Back,
            Restore(usize),
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let drag_scroll = self.settings.drag_scroll_by_mouse;
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("hosts_dialog_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        let dialog_w = (screen.width() * 0.72).clamp(400.0, 660.0);
        let preview_h = (screen.height() * 0.36).clamp(100.0, 220.0);

        let path_txt = core::hosts_file_path().to_string_lossy().to_string();
        let (stats_lines, stats_entries) = d.stats;
        let stats_txt = if ru {
            format!(
                "сейчас: {} · {}",
                ru_plural(stats_lines, "строка", "строки", "строк"),
                ru_plural(stats_entries, "запись", "записи", "записей")
            )
        } else {
            format!(
                "now: {} · {}",
                en_plural(stats_lines, "line", "lines"),
                en_plural(stats_entries, "entry", "entries")
            )
        };
        let title = match d.screen {
            HostsDialogScreen::Update => self.lv("Обновление файла hosts", "Hosts file update"),
            HostsDialogScreen::UpToDate => {
                self.lv("Файл hosts актуальный", "The hosts file is up to date")
            }
            HostsDialogScreen::Restore => self.lv(
                "Восстановить hosts из резервной копии?",
                "Restore hosts from a backup?",
            ),
        }
        .to_string();
        let will_add = if ru {
            format!(
                "Будет добавлено: {}",
                ru_plural(d.new_lines.len(), "запись", "записи", "записей")
            )
        } else {
            format!(
                "Will be added: {}",
                en_plural(d.new_lines.len(), "entry", "entries")
            )
        };
        let add_hint = self
            .lv(
                "уже существующие записи не дублируются, комментарии и пустые строки пропускаются",
                "existing entries are not duplicated; comments and blank lines are skipped",
            )
            .to_string();
        let warn_text = self
            .lv(
                "Файл hosts действует на всю систему. Перед изменением автоматически создаётся резервная копия; запись — только по нажатию кнопки.",
                "The hosts file affects the whole system. A backup is created automatically before the change; the file is written only when you press a button.",
            )
            .to_string();
        let b_rollback = self.lv("Откатить hosts…", "Roll back hosts…").to_string();
        let b_manual = self.lv("Вручную", "Manually").to_string();
        let b_cancel = self.lv("Отмена", "Cancel").to_string();
        let b_close = self.lv("Закрыть", "Close").to_string();
        let b_replace = self.lv("Заменить полностью", "Replace completely").to_string();
        let b_append = self.lv("Добавить записи", "Append entries").to_string();
        let b_restore = self.lv("Восстановить", "Restore").to_string();
        let backups_cap = if ru {
            format!(
                "резервных копий: {} · последняя {}",
                d.backups.len(),
                d.backups
                    .first()
                    .map(|b| b.label.as_str())
                    .unwrap_or("-")
            )
        } else {
            format!(
                "backups: {} · latest {}",
                d.backups.len(),
                d.backups
                    .first()
                    .map(|b| b.label.as_str())
                    .unwrap_or("-")
            )
        };
        let check_title = self
            .lv(
                "Установленные записи совпадают со списком",
                "The installed entries match the list",
            )
            .to_string();
        let check_sub = self
            .lv(
                "Добавлять нечего. Изменения в файл не вносились.",
                "Nothing to add. The file was not changed.",
            )
            .to_string();
        let restore_note = self
            .lv(
                "Текущий файл hosts сначала будет сохранён в резервную копию («перед восстановлением»), затем заменён содержимым выбранной копии — целиком, байт в байт.",
                "The current hosts file is first saved to a backup (“before restoring”), then replaced with the selected copy byte for byte.",
            )
            .to_string();
        let restore_cap = if ru {
            format!(
                "Хранятся последние {} копий в %APPDATA%\\ZapretDeck\\backups\\hosts\\.",
                core::HOSTS_BACKUPS_KEEP
            )
        } else {
            format!(
                "The latest {} backups are kept in %APPDATA%\\ZapretDeck\\backups\\hosts\\.",
                core::HOSTS_BACKUPS_KEEP
            )
        };
        let no_backups = self
            .lv("Резервных копий пока нет.", "There are no backups yet.")
            .to_string();
        let reason_labels: Vec<String> = d
            .backups
            .iter()
            .map(|b| match b.reason.as_str() {
                "add" => self
                    .lv("перед добавлением записей", "before adding entries")
                    .to_string(),
                "replace" => self
                    .lv("перед заменой файла", "before replacing the file")
                    .to_string(),
                "restore" => self
                    .lv("перед восстановлением", "before restoring")
                    .to_string(),
                other => other.to_string(),
            })
            .collect();

        let mut action = HostsAction::None;
        // A persistent egui Area reuses its previous frame size as the next
        // max_rect. Give every opened dialog and every screen (update /
        // up-to-date / restore) its own Area id, otherwise a short screen
        // inherits the tall height of the update screen and stretches with a
        // huge empty gap.
        let screen_key: u8 = match d.screen {
            HostsDialogScreen::Update => 0,
            HostsDialogScreen::UpToDate => 1,
            HostsDialogScreen::Restore => 2,
        };
        let area_id = egui::Id::new(("hosts_dialog_area", self.hosts_dialog_gen, screen_key));
        egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("hosts_dialog_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(dialog_w + 40.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        ui.label(
                            RichText::new(title.as_str())
                                .font(font_semi(TEXT_SECTION))
                                .color(p.text),
                        );
                        ui.add_space(12.0);

                        let draw_fileline = |ui: &mut egui::Ui| {
                            egui::Frame::none()
                                .fill(p.surface_alt)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .rounding(Rounding::same(9.0))
                                .inner_margin(Margin::symmetric(12.0, 9.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(path_txt.as_str())
                                                .font(font_mono(TEXT_MONO_SMALL))
                                                .color(p.text),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(stats_txt.as_str())
                                                        .font(font_reg(TEXT_CAPTION))
                                                        .color(p.text_secondary),
                                                );
                                            },
                                        );
                                    });
                                });
                        };
                        let draw_rollback_row = |ui: &mut egui::Ui,
                                                 action: &mut HostsAction| {
                            if d.backups.is_empty() {
                                return;
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if draw_btn(
                                    ui,
                                    &p,
                                    &b_rollback,
                                    BtnKind::Normal,
                                    true,
                                ) {
                                    *action = HostsAction::GotoRestore;
                                }
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(backups_cap.as_str())
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                );
                            });
                        };

                        match d.screen {
                            HostsDialogScreen::Update => {
                                draw_fileline(ui);
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(will_add.as_str())
                                        .font(font_semi(TEXT_BODY))
                                        .color(p.text),
                                );
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(add_hint.as_str())
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(8.0);
                                egui::Frame::none()
                                    .fill(p.console_bg)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .rounding(Rounding::same(9.0))
                                    .inner_margin(Margin::symmetric(14.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        style_floating_scroll(ui, &p);
                                        egui::ScrollArea::vertical()
                                            .id_salt("hosts_dialog_preview")
                                            .drag_to_scroll(drag_scroll)
                                            .max_height(preview_h)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                let w = (ui.available_width() - 12.0)
                                                    .max(120.0);
                                                ui.set_width(w);
                                                for line in &d.new_lines {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(line.as_str())
                                                                .font(font_mono(
                                                                    TEXT_MONO_SMALL,
                                                                ))
                                                                .color(p.console_text),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            });
                                    });
                                ui.add_space(10.0);
                                egui::Frame::none()
                                    .fill(Color32::from_rgba_unmultiplied(
                                        p.warning.r(),
                                        p.warning.g(),
                                        p.warning.b(),
                                        20,
                                    ))
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(
                                            p.warning.r(),
                                            p.warning.g(),
                                            p.warning.b(),
                                            90,
                                        ),
                                    ))
                                    .rounding(Rounding::same(9.0))
                                    .inner_margin(Margin::symmetric(12.0, 9.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(warn_text.as_str())
                                                    .font(font_reg(TEXT_CAPTION))
                                                    .color(p.warning),
                                            )
                                            .wrap(),
                                        );
                                    });
                                draw_rollback_row(ui, &mut action);
                                ui.add_space(14.0);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_append,
                                            BtnKind::Primary,
                                            true,
                                        ) {
                                            action = HostsAction::Append;
                                        }
                                        ui.add_space(8.0);
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_replace,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Replace;
                                        }
                                        ui.add_space(8.0);
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_manual,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Manual;
                                        }
                                        ui.add_space(8.0);
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_cancel,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Close;
                                        }
                                    },
                                );
                            }
                            HostsDialogScreen::UpToDate => {
                                ui.horizontal(|ui| {
                                    egui::Frame::none()
                                        .fill(Color32::from_rgba_unmultiplied(
                                            p.success.r(),
                                            p.success.g(),
                                            p.success.b(),
                                            30,
                                        ))
                                        .rounding(Rounding::same(16.0))
                                        .inner_margin(Margin::symmetric(10.0, 5.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new("✓")
                                                    .font(font_semi(16.0))
                                                    .color(p.success),
                                            );
                                        });
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(check_title.as_str())
                                                .font(font_semi(TEXT_CARD))
                                                .color(p.text),
                                        );
                                        ui.label(
                                            RichText::new(check_sub.as_str())
                                                .font(font_reg(TEXT_CAPTION))
                                                .color(p.text_secondary),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                draw_fileline(ui);
                                draw_rollback_row(ui, &mut action);
                                ui.add_space(14.0);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_close,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Close;
                                        }
                                        ui.add_space(8.0);
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_manual,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Manual;
                                        }
                                    },
                                );
                            }
                            HostsDialogScreen::Restore => {
                                if d.backups.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(no_backups.as_str())
                                                .font(font_reg(TEXT_BODY))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                }
                                for i in 0..d.backups.len() {
                                    let b = d.backups[i].clone();
                                    let selected = d.restore_sel == i;
                                    let fill = if selected {
                                        p.accent_soft
                                    } else {
                                        p.surface_alt
                                    };
                                    let stroke_col = if selected {
                                        p.accent
                                    } else {
                                        p.border
                                    };
                                    let lines_txt = if ru {
                                        ru_plural(b.lines, "строка", "строки", "строк")
                                    } else {
                                        en_plural(b.lines, "line", "lines")
                                    };
                                    let right_txt = format!(
                                        "{lines_txt} · {}",
                                        human_size(b.bytes, ru)
                                    );
                                    let reason_txt = reason_labels
                                        .get(i)
                                        .cloned()
                                        .unwrap_or_default();
                                    let fr = egui::Frame::none()
                                        .fill(fill)
                                        .stroke(Stroke::new(1.0_f32, stroke_col))
                                        .rounding(Rounding::same(9.0))
                                        .inner_margin(Margin::symmetric(12.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                if ui.radio(selected, "").clicked() {
                                                    d.restore_sel = i;
                                                }
                                                ui.add_space(2.0);
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(b.label.as_str())
                                                            .font(font_semi(TEXT_BODY))
                                                            .color(p.text),
                                                    );
                                                    ui.label(
                                                        RichText::new(reason_txt.as_str())
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                    );
                                                });
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(right_txt.as_str())
                                                                .font(font_reg(TEXT_CAPTION))
                                                                .color(p.text_secondary),
                                                        );
                                                    },
                                                );
                                            });
                                        });
                                    if d.restore_sel != i {
                                        let click = ui.interact(
                                            fr.response.rect,
                                            ui.id().with(("hosts_backup_row", i)),
                                            Sense::click(),
                                        );
                                        if click.clicked() {
                                            d.restore_sel = i;
                                        }
                                    }
                                    ui.add_space(6.0);
                                }
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(restore_note.as_str())
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(6.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(restore_cap.as_str())
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(14.0);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let has_backups = !d.backups.is_empty();
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_restore,
                                            BtnKind::Primary,
                                            has_backups,
                                        ) {
                                            action = HostsAction::Restore(d.restore_sel);
                                        }
                                        ui.add_space(8.0);
                                        if draw_btn(
                                            ui,
                                            &p,
                                            &b_cancel,
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            action = HostsAction::Back;
                                        }
                                    },
                                );
                            }
                        }
                    });
            });

        let esc = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        });
        if action == HostsAction::None && esc {
            action = HostsAction::Close;
        }
        match action {
            HostsAction::None => {
                self.hosts_dialog = Some(d);
            }
            HostsAction::Close => {
                self.hosts_dialog = None;
            }
            HostsAction::GotoRestore => {
                d.restore_back = d.screen;
                d.screen = HostsDialogScreen::Restore;
                d.restore_sel = 0;
                d.backups = core::list_hosts_backups();
                self.hosts_dialog = Some(d);
            }
            HostsAction::Back => {
                d.screen = d.restore_back;
                self.hosts_dialog = Some(d);
            }
            HostsAction::Manual => {
                let content = d.content.clone();
                self.hosts_dialog = None;
                self.open_hosts_manual(content);
            }
            HostsAction::Append => {
                let content = d.content.clone();
                if self.hosts_apply_append(&content).is_ok() {
                    self.hosts_dialog = None;
                } else {
                    d.backups = core::list_hosts_backups();
                    self.hosts_dialog = Some(d);
                }
            }
            HostsAction::Replace => {
                let content = d.content.clone();
                if self.hosts_apply_replace(&content).is_ok() {
                    self.hosts_dialog = None;
                } else {
                    d.backups = core::list_hosts_backups();
                    self.hosts_dialog = Some(d);
                }
            }
            HostsAction::Restore(i) => {
                if let Some(b) = d.backups.get(i).cloned() {
                    let content = d.content.clone();
                    if self.hosts_apply_restore(&content, &b).is_ok() {
                        self.hosts_dialog = None;
                    } else {
                        d.backups = core::list_hosts_backups();
                        if d.restore_sel >= d.backups.len() {
                            d.restore_sel = 0;
                        }
                        self.hosts_dialog = Some(d);
                    }
                } else {
                    self.hosts_dialog = Some(d);
                }
            }
        }
    }

    /// Structured result of the full file-integrity check.
    pub(super) fn draw_integrity_dialog(&mut self, ctx: &egui::Context) {
        if !self.integrity_dialog_open || self.modal.is_some() {
            return;
        }
        let Some(report) = self.integrity.clone() else {
            self.integrity_dialog_open = false;
            return;
        };
        #[derive(Clone, Copy)]
        enum IntegrityCmd {
            Close,
            Repeat,
            Reinstall,
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let drag_scroll = self.settings.drag_scroll_by_mouse;
        let title = self.lv("Целостность файлов", "File integrity");
        let status = if report.has_issues() {
            self.lv("Обнаружены отличия", "Differences found")
        } else {
            self.lv("Файлы в порядке", "Files are in order")
        };
        let status_color = if report.has_issues() {
            p.error
        } else {
            p.success
        };
        let reference = if ru {
            format!("Версия {} · проверено {}", report.version, report.checked_at)
        } else {
            format!("Version {} · checked {}", report.version, report.checked_at)
        };
        let l_missing = self.lv("Отсутствующие файлы", "Missing files");
        let l_modified = self.lv("Изменённые файлы", "Modified files");
        let l_extra = self.lv(
            "Дополнительные файлы zapret",
            "Extra zapret files",
        );
        let l_foreign = self.lv("Посторонние файлы", "Unrelated files");
        let l_hide = self.lv("Скрытие WinDivert", "WinDivert hiding");
        let hide_value = if report.hide_mismatch {
            self.lv(
                "включено, но файлы не соответствуют скрытым",
                "enabled, but the files do not match the hidden set",
            )
        } else if report.hide_active {
            self.lv(
                "включено — файлы изменены намеренно",
                "enabled — files are modified intentionally",
            )
        } else {
            self.lv("выключено", "disabled")
        };
        let hide_color = if report.hide_mismatch {
            p.error
        } else if report.hide_active {
            p.success
        } else {
            p.text_secondary
        };
        let extra_note = self.lv(
            "Эти файлы не входят в официальный архив и не считаются ошибкой.",
            "These files are not part of the official archive and are not treated as errors.",
        );
        let foreign_note = self.lv(
            "Не относятся к zapret и не учитываются проверкой. Их можно исключить из списка.",
            "Not related to zapret and not counted as issues. You can exclude them from the list.",
        );
        let exclude_label = self.lv("Исключить", "Exclude");
        let b_close = self.lv("Закрыть", "Close");
        let b_repeat = self.lv("Повторить", "Check again");
        let b_reinstall = self.lv("Переустановить zapret", "Reinstall zapret");

        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("integrity_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );
        let content_w = (screen.width() * 0.60 - 40.0).clamp(360.0, 680.0);
        let body_h = (screen.height() * 0.55).clamp(180.0, 460.0);
        let mut chosen: Option<IntegrityCmd> = None;
        let mut exclude_clicked: Option<String> = None;
        egui::Area::new(egui::Id::new((
            "integrity_area",
            report.checked_at.clone(),
            report.version.clone(),
        )))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.interact(
                screen,
                ui.id().with("integrity_blocker"),
                Sense {
                    click: true,
                    drag: false,
                    focusable: false,
                },
            );
            ui.set_max_width(content_w + 40.0);
            egui::Frame::none()
                .fill(p.surface)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(12.0))
                .inner_margin(Margin::same(20.0))
                .show(ui, |ui| {
                    ui.set_width(content_w);
                    ui.label(
                        RichText::new(title.as_str())
                            .font(font_semi(TEXT_SECTION))
                            .color(p.text),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(status.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(status_color),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(reference.as_str())
                            .size(TEXT_MUTED)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    style_floating_scroll(ui, &p);
                    egui::ScrollArea::vertical()
                        .drag_to_scroll(drag_scroll)
                        .id_salt((
                            "integrity_body",
                            report.checked_at.clone(),
                            report.version.clone(),
                        ))
                        .max_height(body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let missing_color = if report.missing.is_empty() {
                                p.success
                            } else {
                                p.error
                            };
                            let modified_color = if report.modified.is_empty() {
                                p.success
                            } else {
                                p.error
                            };
                            let extra_color = if report.extra.is_empty() {
                                p.text_secondary
                            } else {
                                p.warning
                            };
                            let foreign_color = if report.foreign.is_empty() {
                                p.text_secondary
                            } else {
                                p.text
                            };
                            let summary = [
                                (l_missing.as_str(), report.missing.len(), missing_color),
                                (l_modified.as_str(), report.modified.len(), modified_color),
                                (l_extra.as_str(), report.extra.len(), extra_color),
                                (l_foreign.as_str(), report.foreign.len(), foreign_color),
                            ];
                            for (label, count, color) in summary {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(label)
                                            .font(font_reg(TEXT_BODY))
                                            .color(p.text_secondary),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(count.to_string())
                                            .font(font_semi(TEXT_BODY))
                                            .color(color),
                                    );
                                });
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(l_hide.as_str())
                                        .font(font_reg(TEXT_BODY))
                                        .color(p.text_secondary),
                                );
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(hide_value.as_str())
                                            .font(font_semi(TEXT_BODY))
                                            .color(hide_color),
                                    )
                                    .wrap(),
                                );
                            });
                            if !report.missing.is_empty() {
                                draw_integrity_section(
                                    ui,
                                    &p,
                                    &l_missing,
                                    &report.missing,
                                    "−",
                                    p.error,
                                    None,
                                    None,
                                    &mut exclude_clicked,
                                );
                            }
                            if !report.modified.is_empty() {
                                draw_integrity_section(
                                    ui,
                                    &p,
                                    &l_modified,
                                    &report.modified,
                                    "~",
                                    p.error,
                                    None,
                                    None,
                                    &mut exclude_clicked,
                                );
                            }
                            if !report.extra.is_empty() {
                                draw_integrity_section(
                                    ui,
                                    &p,
                                    &l_extra,
                                    &report.extra,
                                    "+",
                                    p.warning,
                                    Some(&extra_note),
                                    Some(&exclude_label),
                                    &mut exclude_clicked,
                                );
                            }
                            if !report.foreign.is_empty() {
                                draw_integrity_section(
                                    ui,
                                    &p,
                                    &l_foreign,
                                    &report.foreign,
                                    "+",
                                    p.text_secondary,
                                    Some(&foreign_note),
                                    Some(&exclude_label),
                                    &mut exclude_clicked,
                                );
                            }
                        });
                    ui.add_space(14.0);
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if draw_btn(ui, &p, &b_close, BtnKind::Normal, true) {
                                chosen = Some(IntegrityCmd::Close);
                            }
                            ui.add_space(8.0);
                            if draw_btn(ui, &p, &b_repeat, BtnKind::Normal, true) {
                                chosen = Some(IntegrityCmd::Repeat);
                            }
                            ui.add_space(8.0);
                            if draw_btn(ui, &p, &b_reinstall, BtnKind::Danger, true) {
                                chosen = Some(IntegrityCmd::Reinstall);
                            }
                        },
                    );
                });
        });

        match chosen {
            None => {}
            Some(IntegrityCmd::Close) => self.integrity_dialog_open = false,
            Some(IntegrityCmd::Repeat) => {
                self.integrity_dialog_open = false;
                self.apply_action(Action::FileCheck);
            }
            Some(IntegrityCmd::Reinstall) => self.open_reinstall_confirm(),
        }
        if let Some(path) = exclude_clicked {
            let low = path.replace('\\', "/").to_lowercase();
            if let Some((parent, _)) = low.rsplit_once('/') {
                let body = if ru {
                    format!(
                        "Файл {low} не относится к zapret?\n\nИсключите только этот файл или всю папку {parent} из проверки. Исключённые пути не будут показываться как дополнительные и посторонние. Официальные файлы zapret проверяются всегда."
                    )
                } else {
                    format!(
                        "Is {low} unrelated to zapret?\n\nExclude only this file or the whole folder {parent} from the check. Excluded paths will not be shown as extra or unrelated files. Official zapret files are always checked."
                    )
                };
                let folder_pattern = format!("{parent}/");
                self.modal = Some(Modal {
                    title: self
                        .lv("Исключить из проверки?", "Exclude from the check?")
                        .to_string(),
                    body,
                    cmds: vec![
                        (
                            self.lv("Только файл", "File only").to_string(),
                            ModalCmd::ExcludeIntegrityFile(low),
                        ),
                        (
                            self.lv("Всю папку", "Whole folder").to_string(),
                            ModalCmd::ExcludeIntegrityFolder(folder_pattern),
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            } else {
                self.exclude_integrity_pattern(low);
            }
        }
    }

    pub(super) fn exclude_integrity_pattern(&mut self, pattern: String) {
        let pattern = core::normalize_exclusion_pattern(&pattern);
        if pattern.is_empty() {
            return;
        }
        if !self
            .settings
            .integrity_excluded
            .iter()
            .any(|p| p == &pattern)
        {
            self.settings.integrity_excluded.push(pattern.clone());
            self.settings.integrity_excluded.sort();
            self.save_settings();
        }
        if let Some(report) = self.integrity.as_mut() {
            let excluded = &self.settings.integrity_excluded;
            report.extra.retain(|p| {
                !core::extra_is_excluded(&p.to_lowercase(), excluded)
            });
            report.foreign.retain(|p| {
                !core::extra_is_excluded(&p.to_lowercase(), excluded)
            });
            report.save();
        }
        self.push_zapret_log(&format!(
            "[INFO] Excluded from integrity check: {pattern}"
        ));
    }

    /// "Восстановить из бэкапа": lists every available backup with its own
    /// Restore button, so the user can pick any of the kept backups.
    pub(super) fn draw_backup_dialog(&mut self, ctx: &egui::Context) {
        let Some(backups) = self.backup_dialog.take() else {
            return;
        };
        let p = Palette::for_theme(&self.settings.theme);
        let screen = ctx.screen_rect();
        let title = self.lv("Восстановление из бэкапа", "Restore from backup");
        let desc = if backups.is_empty() {
            self.lv("Бэкап не найден.", "No backup was found.")
        } else {
            self.lv(
                "Выберите бэкап для восстановления. Текущие файлы будут заменены, приложение перезапустится, обход восстановится. Автообновление версии из выбранного бэкапа будет приостановлено.",
                "Choose a backup to restore. The current files will be replaced, the app restarts and the bypass is restored. Auto-update for the version from the selected backup will be paused.",
            )
        };
        let b_restore = self.lv("Восстановить", "Restore");
        let b_close = self.lv("Закрыть", "Close");
        let can_restore = !self.busy
            && !self.shared.testing.load(Ordering::SeqCst)
            && !self.update_prepping
            && !self.shared.apply_claimed.load(Ordering::SeqCst);

        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("backups_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        let content_w = (screen.width() * 0.65 - 40.0).clamp(320.0, 680.0);
        let mut chosen: Option<PathBuf> = None;
        let mut close = false;
        egui::Area::new(egui::Id::new("backups_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                // Block the main window while this dialog is open.
                ui.interact(
                    screen,
                    ui.id().with("backups_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(content_w + 40.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(content_w);
                        ui.label(
                            RichText::new(title.as_str())
                                .font(font_semi(TEXT_SECTION))
                                .color(p.text),
                        );
                        ui.add_space(10.0);
                        draw_muted(ui, &p, &desc);
                        if !backups.is_empty() {
                            ui.add_space(14.0);
                            let max_h = (screen.height() * 0.5).clamp(140.0, 360.0);
                            style_floating_scroll(ui, &p);
                            egui::ScrollArea::vertical()
                            .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                                .id_salt("backups_scroll")
                                .max_height(max_h)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let label_w = (content_w - 120.0).max(120.0);
                                    for (idx, path) in backups.iter().enumerate() {
                                        let name = path
                                            .file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_else(|| path.display().to_string());
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(label_w);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(name.as_str())
                                                            .font(font_semi(TEXT_BODY))
                                                            .color(p.text),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(
                                                            path.display().to_string(),
                                                        )
                                                        .font(font_mono(TEXT_MONO_SMALL))
                                                        .color(p.text_secondary),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(
                                                    egui::Align::Center,
                                                ),
                                                |ui| {
                                                    if draw_btn(
                                                        ui,
                                                        &p,
                                                        &b_restore,
                                                        BtnKind::Primary,
                                                        can_restore,
                                                    ) {
                                                        chosen = Some(path.clone());
                                                    }
                                                },
                                            );
                                        });
                                        if idx + 1 < backups.len() {
                                            draw_separator(ui, &p, 8.0, 8.0);
                                        }
                                    }
                                });
                        }
                        ui.add_space(14.0);
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if draw_btn(ui, &p, &b_close, BtnKind::Normal, true) {
                                    close = true;
                                }
                            },
                        );
                    });
            });

        if let Some(path) = chosen {
            self.start_rollback(path);
        } else if !close {
            self.backup_dialog = Some(backups);
        }
    }

}
