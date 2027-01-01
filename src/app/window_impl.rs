//! Window shell integration: resize handling and eframe application callbacks.
//!
//! `handle_resize` tracks edge/corner dragging for the frameless window; the
//! `eframe::App` implementation runs the per-frame update loop and exit hook.
use super::*;
use crate::{core, tgproxy, tray};
use eframe::egui;

impl App {
    pub(super) fn handle_resize(&mut self, ctx: &egui::Context) {
        if self.maximized {
            return;
        }
        // Do not start resizing the window from under an open modal dialog.
        if self.modal.is_some() || self.backup_dialog.is_some() {
            return;
        }
        let screen = ctx.screen_rect();
        let pos = match ctx.input(|i| i.pointer.hover_pos()) {
            Some(p) => p,
            None => return,
        };
        let m = 6.0;
        let left = pos.x <= screen.left() + m;
        let right = pos.x >= screen.right() - m;
        let top = pos.y <= screen.top() + m;
        let bottom = pos.y >= screen.bottom() - m;
        let dir = match (left, right, top, bottom) {
            (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
            (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
            (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
            (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
            (true, _, _, _) => Some(egui::ResizeDirection::West),
            (_, true, _, _) => Some(egui::ResizeDirection::East),
            (_, _, true, _) => Some(egui::ResizeDirection::North),
            (_, _, _, true) => Some(egui::ResizeDirection::South),
            _ => None,
        };
        if let Some(dir) = dir {
            ctx.set_cursor_icon(match dir {
                egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
                    egui::CursorIcon::ResizeNwSe
                }
                egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
                    egui::CursorIcon::ResizeNeSw
                }
                egui::ResizeDirection::North | egui::ResizeDirection::South => {
                    egui::CursorIcon::ResizeVertical
                }
                _ => egui::CursorIcon::ResizeHorizontal,
            });
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Ok(mut guard) = self.ctx_holder.lock() {
            if guard.is_none() {
                *guard = Some(ctx.clone());
            }
        }
        self.ensure_icon(ctx);
        if !self.window_rounded {
            self.window_rounded = true;
            #[cfg(target_os = "windows")]
            {
                apply_rounded_window_corners(frame);
                apply_window_icon(frame);
            }
        }

        let manual_nav_input = ctx.input(|i| {
            i.raw_scroll_delta.x != 0.0
                || i.raw_scroll_delta.y != 0.0
                || i.pointer.any_pressed()
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::PageUp
                                | egui::Key::PageDown
                                | egui::Key::Home
                                | egui::Key::End
                                | egui::Key::ArrowUp
                                | egui::Key::ArrowDown,
                            pressed: true,
                            ..
                        }
                    )
                })
        });
        if manual_nav_input {
            self.nav_pinned_key = None;
        }

        let viewport = ctx.input(|i| i.viewport().clone());
        self.maximized = viewport.maximized.unwrap_or(false);
        // Used to decide whether a Windows notification is needed in addition
        // to the in-app toast (only when the window is not in the foreground).
        let focused_now = viewport.focused.unwrap_or(true);
        let focus_gained = focused_now && !self.window_focused;
        self.window_focused = focused_now;
        if viewport.close_requested() && !self.quitting {
            if self.request_close(ctx) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        while let Ok(msg) = self.rx.try_recv() {
            self.handle(msg);
        }
        // Publish whether any dialog/overlay is open: the background network
        // poller defers automatic strategy switches while the user is in a
        // dialog (so a switch never interrupts or hides it).
        self.shared.modal_open.store(
            self.modal.is_some()
                || self.wizard.is_some()
                || self.hosts_dialog.is_some()
                || self.net_dialog.is_some()
                || self.integrity_dialog_open
                || self.backup_dialog.is_some()
                || self.changelog_open
                || self.help_open
                || self.notif_open
                || self.wd_target_dialog.is_some()
                || self.wd_rule_dialog.is_some(),
            Ordering::Relaxed,
        );
        // F1 toggles the built-in help window; Esc closes it. Modal dialogs
        // keep priority for Esc while they are open.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1))
            && self.modal.is_none()
        {
            self.help_open = !self.help_open;
            if self.help_open {
                self.notif_open = false;
            }
        }
        if self.help_open
            && self.modal.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.help_open = false;
        }
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_user_input = Instant::now();
            *core::lock(&self.shared.last_input) = self.last_user_input;
        }
        // Unsaved list edits count as user activity and block automatic
        // updates (both the UI path and the background worker path).
        let unsaved_lists = self.has_unsaved_lists();
        self.shared
            .unsaved_lists
            .store(unsaved_lists, Ordering::SeqCst);
        if unsaved_lists {
            self.last_user_input = Instant::now();
            *core::lock(&self.shared.last_input) = self.last_user_input;
        }
        self.tick_timers(ctx);
        if self.force_apply_requested {
            self.force_apply_requested = false;
            self.try_apply_pending(ctx, true);
        }
        self.try_apply_pending(ctx, false);
        self.handle_resize(ctx);

        let palette = Palette::for_theme(&self.settings.theme);
        // Paint the fixed theme artwork on the background layer before any
        // panel; panels and cards are translucent and blend over it.
        self.theme_bg.paint(ctx, &self.settings.theme);
        let bg = palette.sidebar;
        let tab = self.tab;
        if tab != self.last_tab {
            self.last_tab = tab;
            let pending_nav = self.nav_scroll_pending_key;
            if pending_nav.is_none() {
                self.nav_pinned_key = None;
            }
            self.nav_active = pending_nav.unwrap_or_else(|| nav_default_key(tab));
            self.nav_skip_spy = pending_nav.is_some();
            self.nav_anchors.clear();
            self.nav_pending_offset = None;
            self.nav_scrollable = false;
            self.nav_page_offset = 0.0;
            self.nav_view_top = 0.0;
            if tab == Tab::Overview {
                self.refresh_status_async();
            }
            if tab == Tab::Watchdog {
                self.status = core::read_status(&self.env);
                self.sync_watchdog_history();
            }
            if tab == Tab::Strategies {
                if let Some(run) =
                    match_running_strategy(&self.strategies, self.status.strategy.as_deref())
                {
                    self.selected = Some(run);
                }
                self.scroll_strategy_to_selected = true;
            }
            if tab == Tab::Finder && self.busy_kind != BusyKind::Test {
                self.refresh_results();
            }
            if tab == Tab::TgProxy {
                self.tgproxy_reload_all();
            }
            if tab == Tab::Dpi {
                self.status = core::read_status(&self.env);
                self.dpi_reload_all();
            }
            if tab == Tab::Lists {
                self.last_lists_poll = None;
            }
        }
        if tab == Tab::Dpi {
            let due = self
                .dpi_last_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1500));
            if due {
                self.dpi_present = dpi::is_installed();
                self.dpi_installed = dpi::installed_info();
                self.dpi_last_poll = Some(Instant::now());
            }
        }
        if tab == Tab::TgProxy {
            let due = self
                .tg_last_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1500));
            if due {
                self.tg_present = tgproxy::is_installed();
                self.tg_installed = tgproxy::installed_info();
                self.tg_status = tgproxy::status();
                self.tg_import_candidate =
                    tgproxy::discover_external_config(&self.settings.lang).map(|(p, _)| p);
                self.tg_last_poll = Some(Instant::now());
            }
        }
        if tab == Tab::Lists {
            let due = self
                .last_lists_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1000));
            if due {
                self.last_lists_poll = Some(Instant::now());
                self.poll_list_files();
            }
        } else {
            self.last_lists_poll = None;
        }
        if focus_gained && tab == Tab::Overview {
            self.refresh_status_async();
        }
        // Periodic status polling runs only while the Overview tab is visible
        // and the window is shown (not minimized / hidden in the tray).
        self.shared.status_poll_active.store(
            tab == Tab::Overview && !self.quitting && tray::main_window_visible(),
            Ordering::Relaxed,
        );

        egui::TopBottomPanel::top("topbar")
            .exact_height(52.0)
            .frame(egui::Frame::none().fill(bg))
            .show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(30.0)
            .frame(egui::Frame::none().fill(bg))
            .show(ctx, |ui| self.status_bar(ui));
        if self.settings.sidebar_collapsed {
            egui::SidePanel::left("nav")
                .resizable(false)
                .exact_width(56.0)
                .frame(egui::Frame::none().fill(bg))
                .show(ctx, |ui| self.side_rail(ui));
        } else {
            egui::SidePanel::left("nav")
                .resizable(false)
                .exact_width(240.0)
                .frame(egui::Frame::none().fill(bg))
                .show(ctx, |ui| self.side(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                // One scrollbar style for every tab, including Strategies and
                // Strategy finder which render outside the shared page scroll.
                style_floating_scroll(ui, &palette);
                match tab {
                Tab::Overview
                | Tab::Watchdog
                | Tab::ZapretSettings
                | Tab::AppSettings
                | Tab::TgProxy
                | Tab::Dpi => {
                    if matches!(
                        tab,
                        Tab::Overview
                            | Tab::Watchdog
                            | Tab::ZapretSettings
                            | Tab::AppSettings
                            | Tab::TgProxy
                            | Tab::Dpi
                    ) {
                        let title = match tab {
                            Tab::Overview => self.lv("Главное", "Overview"),
                            Tab::Watchdog => {
                                self.lv("Сторож соединения", "Connection watchdog")
                            }
                            Tab::ZapretSettings => {
                                self.lv("Настройки zapret", "zapret settings")
                            }
                            Tab::AppSettings => {
                                self.lv("Настройки приложения", "App settings")
                            }
                            Tab::TgProxy => self.lv("Telegram-прокси", "Telegram proxy"),
                            Tab::Dpi => self.lv("DPI-детектор", "DPI detector"),
                            _ => String::new(),
                        };
                        egui::Frame::none()
                            .inner_margin(Margin {
                                left: 24.0,
                                right: 24.0,
                                top: 12.0,
                                bottom: 8.0,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.page_header(ui, tab, &title);
                            });
                    }
                    // The scroll bar lives at the very edge of the window; the
                    // page margin sits inside the scroll area so all tabs share
                    // the same bar position.
                    let mut page_area = egui::ScrollArea::vertical()
                    .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                        .id_salt(("page_scroll", tab as u8))
                        .auto_shrink([false, false]);
                    if let Some(offset) = self.nav_pending_offset.take() {
                        page_area = page_area.vertical_scroll_offset(offset);
                    }
                    let page_scroll = page_area.show(ui, |ui| {
                            egui::Frame::none()
                                .inner_margin(Margin::same(24.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if tab == Tab::Overview {
                                        self.overview(ui);
                                    } else if tab == Tab::Watchdog {
                                        self.watchdog_tab(ui);
                                    } else if tab == Tab::ZapretSettings {
                                        self.settings_tab(ui, SettingsPart::Zapret);
                                    } else if tab == Tab::AppSettings {
                                        self.settings_tab(ui, SettingsPart::App);
                                    } else if tab == Tab::Dpi {
                                        self.dpi_tab(ui);
                                    } else {
                                        self.tgproxy_tab(ui);
                                    }
                                });
                        });
                    let scrollable =
                        page_scroll.content_size.y > page_scroll.inner_rect.height() + 1.0;
                    let max_offset = (page_scroll.content_size.y
                        - page_scroll.inner_rect.height())
                    .max(0.0);
                    let at_bottom =
                        scrollable && page_scroll.state.offset.y >= max_offset - 2.0;
                    // A sidebar click on a section of another tab (or a
                    // settings chip) lands here: anchors are known only after
                    // that page has been laid out.
                    let mut nav_jump_pending = false;
                    // A click inside the page (e.g. "Открыть журнал") may have
                    // switched tabs during this frame. Keep the pending key for
                    // the next frame, when the new tab's anchors are known;
                    // otherwise it would be consumed against the old anchors
                    // and silently dropped.
                    if self.tab == tab {
                        if let Some(key) = self.nav_scroll_pending_key.take() {
                            if let Some((_, y)) =
                                self.nav_anchors.iter().find(|(k, _)| *k == key)
                            {
                                let target = (page_scroll.state.offset.y
                                    + (*y - page_scroll.inner_rect.top()))
                                    .clamp(0.0, max_offset);
                                self.nav_pending_offset = Some(target);
                                self.nav_active = key;
                                self.nav_pinned_key = Some(key);
                                nav_jump_pending = true;
                                if tray::main_window_visible() {
                                    ui.ctx().request_repaint();
                                }
                            }
                        }
                        self.finish_nav_spy(
                            page_scroll.state.offset.y,
                            page_scroll.inner_rect.top(),
                            at_bottom,
                            scrollable,
                        );
                    } else {
                        ui.ctx().request_repaint();
                    }
                    if nav_jump_pending {
                        // The offset is applied on the next frame; suppress the
                        // scroll-spy for that frame so the clicked item stays lit.
                        self.nav_skip_spy = true;
                    }
                }
                Tab::Lists => {
                    // The Lists tab has its own layout: pinned header/tabs,
                    // action row and restart banner above a page scroll area.
                    self.lists_page(ui);
                }
                Tab::Strategies => {
                    egui::Frame::none()
                        .inner_margin(Margin::same(24.0))
                        .show(ui, |ui| self.strategies_tab(ui));
                }
                Tab::Finder => {
                    self.finder_panel(ui);
                }
                }
            });

        self.draw_notifications(ctx);
        self.draw_help_window(ctx);
        self.draw_changelog_window(ctx);
        self.draw_integrity_dialog(ctx);
        self.draw_backup_dialog(ctx);
        self.draw_wizard(ctx);
        self.draw_transfer_wizard(ctx);
        self.draw_hosts_dialog(ctx);
        self.draw_watchdog_target_dialog(ctx);
        self.draw_watchdog_rule_dialog(ctx);
        self.draw_watchdog_detail(ctx);
        self.draw_net_dialog(ctx);
        self.draw_dpi_fix_wizard(ctx);
        self.draw_dpi_action_log(ctx);
        self.draw_modal(ctx);
        self.draw_toast(ctx);
        let active = self.busy
            || self.dpi_running
            || self.progress.is_some()
            || self.shared.testing.load(Ordering::Relaxed)
            || self.shared.dpi_op_busy.load(Ordering::Relaxed)
            || self.shared.tgproxy_busy.load(Ordering::Relaxed)
            || self.shared.update_running.load(Ordering::Relaxed)
            || self.shared.lists_running.load(Ordering::Relaxed);
        // Background workers wake the UI through UiSender, so idle pages such
        // as Overview / Telegram connection do not need a polling repaint at
        // all. Keep a 1 s cadence only for pages that display live polling
        // data (lists file checks, DPI status, settings countdowns, logs).
        // While the window is hidden in the tray, do not schedule repaints:
        // eframe/winit would otherwise spin in ControlFlow::Poll because a
        // hidden window never delivers RedrawRequested (100% CPU on one core).
        if tray::main_window_visible() {
            if active {
                ctx.request_repaint_after(Duration::from_millis(150));
            } else {
                let periodic = matches!(
                    self.tab,
                    Tab::Lists | Tab::Dpi | Tab::AppSettings | Tab::Watchdog
                )
                    || (self.tab == Tab::TgProxy && self.nav_active == "tgproxy_log");
                if periodic {
                    ctx.request_repaint_after(Duration::from_millis(1000));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.no_save_on_exit {
            self.save_settings();
            let hist = core::lock(&self.shared.watchdog_history).clone();
            let _ = core::save_watchdog_history(&hist);
        }
    }
}
