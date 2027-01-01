//! Sidebar, top bar and page-header navigation methods of `App`.
//!
//! Handles the window title bar (including the draggable brand block),
//! sidebar/rail rendering, section anchors, scroll-spy, page header chips,
//! status bar and user-facing progress captions.
use super::*;
use crate::{core, tray};
use eframe::egui;
use egui::{Color32, Sense, Stroke};

impl App {
    pub(super) fn ensure_icon(&mut self, ctx: &egui::Context) {
        if self.icon_tex.is_some() {
            return;
        }
        if let Some((w, h, rgba)) = decode_icon() {
            let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.icon_tex =
                Some(ctx.load_texture("app_icon", image, egui::TextureOptions::LINEAR));
        }
    }

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = Palette::for_theme(&self.settings.theme);

        let bar = ui.max_rect();
        let drag = ui.interact(
            bar,
            egui::Id::new("titlebar_drag"),
            Sense {
                click: true,
                drag: true,
                focusable: false,
            },
        );
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let m = self.maximized;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!m));
        }
        ui.painter().rect_filled(bar, Rounding::ZERO, p.surface);
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0_f32, p.border),
        );

        let lang = self.settings.lang.clone();
        let theme = self.settings.theme.clone();
        let state = self.update_state;
        // At high UI scale / on small windows the logical width shrinks; use
        // compact captions so help and the zapret badge never get pushed out.
        let compact = ui.available_width() < 760.0;
        let chrome_w = if compact { 38.0 } else { 46.0 };
        let icon_w = if compact { 32.0 } else { 38.0 };
        let small_btn_w = if compact { 30.0 } else { 34.0 };
        let (update_txt, update_dot) = match state {
            UpdateState::Checking => (
                self.l("Проверка…", "Checking…").to_string(),
                p.accent,
            ),
            UpdateState::Available => (
                if compact {
                    format!("v{}", self.remote_new.clone().unwrap_or_default())
                } else {
                    format!(
                        "{} {}",
                        self.l("Доступно обновление", "Update available"),
                        self.remote_new.clone().unwrap_or_default()
                    )
                },
                p.warning,
            ),
            UpdateState::Downloading => (
                match self.auto_progress {
                    Some(v) => {
                        if compact {
                            format!(
                                "{} {}%",
                                self.l("Загрузка", "Download"),
                                (v * 100.0).round() as i32
                            )
                        } else {
                            format!(
                                "{} {}%",
                                self.l("Скачивание обновления", "Downloading update"),
                                (v * 100.0).round() as i32
                            )
                        }
                    }
                    None => self.l("Подготовка обновления", "Preparing update").to_string(),
                },
                p.accent,
            ),
            UpdateState::Ready => (
                if compact {
                    self.l("Готово", "Ready").to_string()
                } else {
                    self.l("Готово к установке", "Ready to install").to_string()
                },
                p.accent,
            ),
            UpdateState::Waiting => (
                if compact {
                    self.l("Ожидание", "Waiting").to_string()
                } else {
                    self.l("Обновление ждёт простоя", "Update waiting for idle").to_string()
                },
                p.warning,
            ),
            UpdateState::Error => (
                if compact {
                    self.l("Ошибка", "Error").to_string()
                } else {
                    self.l("Ошибка проверки", "Check failed").to_string()
                },
                p.error,
            ),
            UpdateState::UpToDate => (
                if compact {
                    self.l("Актуально", "Up to date").to_string()
                } else {
                    self.l("Актуально", "Up to date").to_string()
                },
                p.success,
            ),
            UpdateState::Disabled => (
                if compact {
                    self.l("Обновления", "Updates").to_string()
                } else {
                    self.l("Проверить обновления", "Check for updates").to_string()
                },
                p.text_secondary,
            ),
        };
        let env_valid = self.env.valid();
        let show_download = !env_valid;
        let show_update = env_valid
            && matches!(
                self.update_state,
                UpdateState::Available | UpdateState::Ready | UpdateState::Waiting
            );
        let show_header_btn = show_download || show_update;
        let version = if env_valid {
            format!("zapret v{}", self.zapret_ver)
        } else {
            self.l("zapret не найден", "zapret not found").to_string()
        };
        let icon = self.icon_tex.clone();
        let lang_label = if lang == "ru" { "EN" } else { "RU" };
        let theme_label = if is_dark_theme(&theme) { "☀" } else { "🌙" };
        let lang_tip = self
            .l("Сменить язык (RU/EN)", "Switch language (RU/EN)")
            .to_string();
        let theme_tip = self
            .l("Переключить светлую/тёмную тему", "Toggle light/dark theme")
            .to_string();
        let update_tip = self
            .l("Проверить обновления", "Check for updates")
            .to_string();
        let min_tip = self.l("Свернуть", "Minimize").to_string();
        let max_tip = if self.maximized {
            self.l("Восстановить окно", "Restore window").to_string()
        } else {
            self.l("Развернуть", "Maximize").to_string()
        };
        let max_glyph = if self.maximized { "\u{E923}" } else { "\u{E922}" };
        let close_tip = self.l("Закрыть", "Close").to_string();
        let header_update = if show_download {
            self.l("Скачать", "Download").to_string()
        } else {
            self.l("Обновить", "Update").to_string()
        };

        let unread = self.notices.iter().any(|n| n.unread);
        let notif_tip = self.lv("Уведомления", "Notifications");
        let help_tip = self.lv("Справка (F1)", "Help (F1)");
        let open_folder_tip = self.lv("Открыть папку zapret", "Open zapret folder");
        let sidebar_tip = if self.settings.sidebar_collapsed {
            self.lv("Развернуть меню", "Expand menu")
        } else {
            self.lv("Свернуть меню", "Collapse menu")
        };
        let mut toggle_sidebar = false;
        let mut toggle_notif = false;
        let mut toggle_help = false;
        let mut toggle_lang = false;
        let mut toggle_theme = false;
        let mut close_clicked = false;
        let mut minimize = false;
        let mut toggle_maximize = false;
        let mut check_update = false;
        let mut download = false;
        let mut update_now = false;
        let mut open_zapret_folder = false;

        ui.horizontal_centered(|ui| {
            ui.add_space(if compact { 4.0 } else { 10.0 });
            if sidebar_toggle_button(ui, &p, &sidebar_tip, small_btn_w)
                .on_hover_text(sidebar_tip.clone())
                .clicked()
            {
                toggle_sidebar = true;
            }
            ui.add_space(if compact { 2.0 } else { 6.0 });
            // Brand block: painted (non-selectable) text that also acts as a
            // window drag handle, like the free part of the title bar.
            {
                let brand = "ZapretDeck";
                let ver = if compact {
                    String::new()
                } else {
                    format!("v{}", core::APP_VERSION)
                };
                let name_font = font_semi(TEXT_CARD);
                let ver_font = font_reg(TEXT_CAPTION);
                let name_w = ui.fonts(|f| {
                    f.layout_no_wrap(brand.to_owned(), name_font.clone(), p.text)
                        .size()
                        .x
                });
                let ver_w = if compact {
                    0.0
                } else {
                    ui.fonts(|f| {
                        f.layout_no_wrap(ver.clone(), ver_font.clone(), p.text_secondary)
                            .size()
                            .x
                    })
                };
                let icon_w = if icon.is_some() { 24.0 + 8.0 } else { 0.0 };
                let brand_w = icon_w + name_w + if compact { 0.0 } else { 6.0 + ver_w };
                let (rect, brand_resp) = ui.allocate_exact_size(
                    egui::vec2(brand_w, 24.0),
                    Sense {
                        click: true,
                        drag: true,
                        focusable: false,
                    },
                );
                brand_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, brand)
                });
                if brand_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if brand_resp.double_clicked() {
                    let m = self.maximized;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!m));
                }
                let cy = rect.center().y;
                let mut x = rect.left();
                let painter = ui.painter();
                if let Some(tex) = &icon {
                    let icon_rect =
                        egui::Rect::from_min_size(egui::pos2(x, cy - 12.0), egui::vec2(24.0, 24.0));
                    painter.image(
                        tex.id(),
                        icon_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    x += icon_w;
                }
                painter.text(
                    egui::pos2(x, cy),
                    egui::Align2::LEFT_CENTER,
                    brand,
                    name_font,
                    p.text,
                );
                if !compact {
                    x += name_w + 6.0;
                    painter.text(
                        egui::pos2(x, cy),
                        egui::Align2::LEFT_CENTER,
                        ver.as_str(),
                        ver_font,
                        p.text_secondary,
                    );
                }
            }
            ui.add_space(if compact { 2.0 } else { 6.0 });
            if bell_button(ui, &p, unread, &notif_tip, small_btn_w)
                .on_hover_text(notif_tip.clone())
                .clicked()
            {
                toggle_notif = true;
            }
            ui.add_space(2.0);
            if help_button(ui, &p, &help_tip, small_btn_w)
                .on_hover_text(help_tip.clone())
                .clicked()
            {
                toggle_help = true;
            }
            ui.add_space(2.0);
            if badge(ui, &p, &version, &open_folder_tip).clicked() {
                open_zapret_folder = true;
            }
            if show_header_btn {
                ui.add_space(8.0);
                if draw_button(
                    ui,
                    &p,
                    &header_update,
                    BtnKind::Primary,
                    None,
                    !self.busy,
                    BtnAlign::Center,
                )
                .clicked()
                {
                    if show_download {
                        download = true;
                    } else {
                        update_now = true;
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if chrome_button(ui, &p, "\u{E8BB}", &close_tip, true, chrome_w)
                    .on_hover_text(close_tip.clone())
                    .clicked()
                {
                    close_clicked = true;
                }
                if chrome_button(ui, &p, max_glyph, &max_tip, false, chrome_w)
                    .on_hover_text(max_tip.clone())
                    .clicked()
                {
                    toggle_maximize = true;
                }
                if chrome_button(ui, &p, "\u{E921}", &min_tip, false, chrome_w)
                    .on_hover_text(min_tip.clone())
                    .clicked()
                {
                    minimize = true;
                }
                ui.add_space(4.0);
                if icon_button(ui, &p, theme_label, 13.0, &theme_tip, icon_w)
                    .on_hover_text(theme_tip.clone())
                    .clicked()
                {
                    toggle_theme = true;
                }
                if icon_button(ui, &p, lang_label, 12.5, &lang_tip, icon_w)
                    .on_hover_text(lang_tip.clone())
                    .clicked()
                {
                    toggle_lang = true;
                }
                ui.add_space(2.0);
                if pill(ui, &p, update_dot, &update_txt, true, &update_tip).clicked() {
                    check_update = true;
                }
            });
        });

        if toggle_sidebar {
            self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
            self.save_settings();
            let text = if self.settings.sidebar_collapsed {
                self.lv(
                    "Боковое меню свёрнуто в панель иконок.",
                    "Sidebar collapsed to the icon rail.",
                )
            } else {
                self.lv("Боковое меню развёрнуто.", "Sidebar expanded.")
            };
            self.push_app_log(&format!("[UI] {text}"));
        }
        if toggle_notif {
            self.notif_open = !self.notif_open;
            if self.notif_open {
                self.help_open = false;
                let mut changed = false;
                for n in &mut self.notices {
                    if n.unread {
                        n.unread = false;
                        changed = true;
                    }
                }
                if changed {
                    self.save_notices();
                }
            }
        }
        if toggle_help {
            self.help_open = !self.help_open;
            if self.help_open {
                self.notif_open = false;
            }
        }
        if toggle_lang {
            self.settings.lang = if self.settings.lang == "ru" {
                "en".into()
            } else {
                "ru".into()
            };
            self.save_settings();
            self.refresh_tray_tip();
            tray::set_lang(self.settings.lang == "ru");
        }
        if toggle_theme {
            // Light/dark toggle inside the current family: standard
            // Light <-> Dark, themed Moon <-> Ink.
            self.settings.theme = next_theme_in_family(&self.settings.theme).to_string();
            self.save_settings();
            apply_theme(&ctx, &self.settings.theme);
        }
        if check_update {
            if !self.env.valid() {
                self.show_missing_offer();
            } else {
                self.apply_action(Action::CheckUpdates);
            }
        }
        if download {
            self.download_zapret();
        }
        if update_now {
            // Header «Обновить» starts the update immediately, without a
            // confirmation dialog; the result popup appears when it finishes.
            if self.pending_plan.is_some() {
                if self.has_unsaved_lists() {
                    self.open_exit_discard_confirm();
                } else {
                    self.force_apply_requested = true;
                }
            } else if let Some(remote) = self.remote_new.clone() {
                self.start_update(remote);
            } else {
                self.apply_action(Action::CheckUpdates);
            }
        }
        if open_zapret_folder {
            self.apply_action(Action::OpenZapretFolder);
        }
        if minimize {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if toggle_maximize {
            let m = self.maximized;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!m));
        }
        if close_clicked {
            let ctx = ui.ctx().clone();
            self.request_close(&ctx);
        }
    }

    pub(super) fn nav_sections(&self, tab: Tab) -> Vec<(&'static str, String)> {
        match tab {
            Tab::Overview => vec![
                (
                    "overview_status",
                    self.lv("Статус и настройки", "Status and settings"),
                ),
                (
                    "overview_actions",
                    self.lv("Основные действия", "Main actions"),
                ),
                (
                    "overview_filters",
                    self.lv("Настройки фильтров", "Filter settings"),
                ),
            ],
            // Strategies is a single compact panel with no page scroll, so it
            // has no submenu sections.
            // The watchdog page is one scrollable page with three sections:
            // settings, check targets and monitoring.
            Tab::Watchdog => vec![
                (
                    "watchdog_monitoring",
                    self.lv("Мониторинг", "Monitoring"),
                ),
                (
                    "watchdog_targets",
                    self.lv("Цели проверки", "Check targets"),
                ),
                (
                    "watchdog_settings",
                    self.lv("Настройки", "Settings"),
                ),
            ],
            Tab::Strategies => Vec::new(),
            Tab::Finder => {
                if self.profile.has_tests {
                    vec![
                        (
                            "finder_auto",
                            self.lv("Автоподбор стратегий", "Strategy auto-selection"),
                        ),
                        ("finder_tests", self.lv("Тесты стратегий", "Strategy tests")),
                    ]
                } else {
                    Vec::new()
                }
            }
            Tab::Lists => {
                let mut sections = vec![
                    (
                        "lists_general",
                        self.lv("Домены для обхода", "Domains to bypass"),
                    ),
                    (
                        "lists_exclude",
                        self.lv("Исключения из обхода", "Bypass exclusions"),
                    ),
                    (
                        "lists_ip_exclude",
                        self.lv("Исключения IP", "IP exclusions"),
                    ),
                ];
                // Mark cards with unsaved edits in the sidebar submenu.
                for (idx, (_, label)) in sections.iter_mut().enumerate() {
                    if self.list_edits.get(idx).map_or(false, |s| s.is_dirty()) {
                        label.push_str(" •");
                    }
                }
                sections
            }
            Tab::ZapretSettings => vec![
                (
                    "zapret_settings_log",
                    self.lv("Журнал zapret", "zapret log"),
                ),
                (
                    "zapret_settings_updates",
                    self.lv("Обновления и бэкапы", "Updates and backups"),
                ),
                (
                    "zapret_settings_integrity",
                    self.lv("Целостность файлов", "File integrity"),
                ),
                (
                    "zapret_settings_hide",
                    self.lv("Скрытие WinDivert", "WinDivert hiding"),
                ),
                (
                    "zapret_settings_location",
                    self.lv("Расположение zapret", "zapret location"),
                ),
            ],
            Tab::TgProxy => {
                // The official client is a separate application: only the
                // download / open / remove block is shown, without sections.
                if self.settings.tgproxy_engine != "native" {
                    Vec::new()
                } else {
                    let mut sections = vec![
                        (
                            "tgproxy_connection",
                            self.lv("Подключение", "Connection"),
                        ),
                        (
                            "tgproxy_settings",
                            self.lv("Настройки прокси", "Proxy settings"),
                        ),
                        (
                            "tgproxy_log",
                            self.lv("Журнал Telegram-прокси", "Telegram proxy log"),
                        ),
                    ];
                    if self.tg_present {
                        sections.push((
                            "tgproxy_integrity",
                            self.lv("Официальный клиент", "Official client"),
                        ));
                    }
                    sections
                }
            }
            Tab::Dpi => {
                // The official module is a separate program: only the
                // download / open / remove block is shown, without sections.
                if self.settings.dpi_engine != "native" {
                    Vec::new()
                } else {
                    let mut sections = vec![
                        ("dpi_run", self.lv("Проверка", "Checks")),
                        (
                            "dpi_settings",
                            self.lv("Настройки DPI-детектора", "DPI detector settings"),
                        ),
                        (
                            "dpi_log",
                            self.lv("Журнал DPI-детектора", "DPI detector log"),
                        ),
                    ];
                    if self.dpi_present {
                        sections.push((
                            "dpi_module",
                            self.lv("Официальный модуль", "Official module"),
                        ));
                    }
                    sections
                }
            }
            Tab::AppSettings => vec![
                (
                    "app_settings_launch",
                    self.lv("Запуск и окно", "Launch and window"),
                ),
                (
                    "app_settings_interface",
                    self.lv("Интерфейс", "Interface"),
                ),
                (
                    "app_settings_log",
                    self.lv("Журнал приложения", "Application log"),
                ),
                (
                    "app_settings_update",
                    self.lv("Обновление ZapretDeck", "ZapretDeck update"),
                ),
                (
                    "app_settings_wizard",
                    self.lv("Настройка и обслуживание", "Setup and maintenance"),
                ),
                (
                    "app_settings_reset",
                    self.lv("Сброс и удаление данных", "Reset and data removal"),
                ),
            ],
        }
    }

    /// Records the top of a section on screen. Positions are refreshed every
    /// frame and used both for scroll-spy highlighting and for computing the
    /// scroll offset when a sidebar section is clicked.
    pub(super) fn nav_anchor(&mut self, ui: &mut egui::Ui, key: &'static str) {
        self.nav_anchors.push((key, ui.cursor().top()));
    }

    /// Requests an instant jump to a sidebar section of the current tab.
    pub(super) fn request_nav_scroll(&mut self, key: &'static str) {
        self.nav_active = key;
        self.nav_pinned_key = Some(key);
        self.nav_skip_spy = true;
        if !self.nav_scrollable {
            return;
        }
        if let Some((_, y)) = self.nav_anchors.iter().find(|(k, _)| *k == key) {
            let target = self.nav_page_offset + (*y - self.nav_view_top);
            self.nav_pending_offset = Some(target.max(0.0));
        }
    }

    /// Chooses the active sidebar item from the current page scroll position
    /// and stores the scroll metrics for sidebar clicks.
    pub(super) fn finish_nav_spy(
        &mut self,
        offset: f32,
        view_top: f32,
        at_bottom: bool,
        scrollable: bool,
    ) {
        self.nav_page_offset = offset;
        self.nav_view_top = view_top;
        self.nav_scrollable = scrollable;
        if std::mem::take(&mut self.nav_skip_spy) {
            return;
        }
        if let Some(pin) = self.nav_pinned_key {
            self.nav_active = pin;
            return;
        }
        if !scrollable || self.nav_anchors.is_empty() {
            return;
        }
        let active = if at_bottom {
            self.nav_anchors
                .last()
                .map(|(k, _)| *k)
                .unwrap_or(self.nav_active)
        } else {
            let ref_y = view_top + 105.0;
            let mut key = self.nav_anchors[0].0;
            for (k, y) in &self.nav_anchors {
                if *y <= ref_y {
                    key = *k;
                } else {
                    break;
                }
            }
            key
        };
        self.nav_active = active;
        match self.tab {
            Tab::TgProxy if is_tgproxy_section_key(active) => {
                self.last_tg_section = active;
            }
            Tab::Dpi if is_dpi_section_key(active) => {
                self.last_dpi_section = active;
            }
            _ => {}
        }
    }

    pub(super) fn nav_tab_row(&mut self, ui: &mut egui::Ui, p: &Palette, tab: Tab, label: &str) {
        if nav_item_icon(ui, p, label, self.tab == tab, tab_icon(tab)) {
            if self.tab == tab {
                // Clicking the active tab jumps back to its first section.
                let key = nav_default_key(tab);
                self.request_nav_scroll(key);
            } else {
                match tab {
                    Tab::TgProxy => {
                        self.navigate_to_section(tab, self.last_tg_section);
                    }
                    Tab::Dpi => {
                        self.navigate_to_section(tab, self.last_dpi_section);
                    }
                    _ => self.navigate_to_tab(tab),
                }
            }
        }
    }

    /// Navigates to a section that may live in another tab. When the tab
    /// changes, the jump is applied after the new page records its anchors.
    pub(super) fn navigate_to_section(&mut self, tab: Tab, key: &'static str) {
        if tab == Tab::TgProxy && is_tgproxy_section_key(key) {
            self.last_tg_section = key;
        }
        if tab == Tab::Dpi && is_dpi_section_key(key) {
            self.last_dpi_section = key;
        }
        if self.tab == tab {
            self.request_nav_scroll(key);
            return;
        }
        self.navigate_to_tab(tab);
        if self.tab == tab {
            self.nav_scroll_pending_key = Some(key);
            self.nav_active = key;
            self.nav_pinned_key = Some(key);
            self.nav_skip_spy = true;
        }
    }

    pub(super) fn side(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        ui.painter()
            .rect_filled(ui.max_rect(), Rounding::ZERO, p.sidebar);
        ui.painter().vline(
            ui.max_rect().right() - 0.5,
            ui.max_rect().y_range(),
            Stroke::new(1.0_f32, p.border),
        );

        let path = self.env.base.to_string_lossy().to_string();
        let open_tip = self.lv("Открыть папку zapret", "Open zapret folder");
        let footer_h = 38.0 + 2.0 + 30.0 + 10.0;
        let nav_h = (ui.available_height() - footer_h - 8.0).max(120.0);

        style_floating_scroll(ui, &p);
        egui::ScrollArea::vertical()
            .id_salt("side_nav_scroll")
            .max_height(nav_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_space(12.0);

                // Group 1: ZAPRET main sections. Their subsections are shown
                // as quick-jump chips at the top of each page.
                nav_group_caption(ui, &p, "ZAPRET", "\u{E7B8}"); // Package
                ui.add_space(2.0);
                let mut tabs = vec![
                    (Tab::Overview, self.lv("Главное", "Overview")),
                    (
                        Tab::Watchdog,
                        self.lv("Сторож соединения", "Connection watchdog"),
                    ),
                    (Tab::Strategies, self.lv("Стратегии", "Strategies")),
                ];
                if self.profile.has_tests {
                    tabs.push((
                        Tab::Finder,
                        self.lv("Подбор стратегии", "Strategy finder"),
                    ));
                }
                let lists_label = if self.has_unsaved_lists() {
                    format!("{} •", self.lv("Списки", "Lists"))
                } else {
                    self.lv("Списки", "Lists")
                };
                tabs.push((Tab::Lists, lists_label));
                tabs.push((
                    Tab::ZapretSettings,
                    self.lv("Настройки zapret", "zapret settings"),
                ));
                for (tab, label) in tabs {
                    self.nav_tab_row(ui, &p, tab, &label);
                }

                // Modules: a single sidebar entry each; their subsections are
                // available as chips at the top of the module page.
                nav_group_divider(ui, &p);
                let tg_label = self.lv("Telegram-прокси", "Telegram proxy");
                self.nav_tab_row(ui, &p, Tab::TgProxy, &tg_label);

                nav_group_divider(ui, &p);
                let dpi_label = self.lv("DPI-детектор", "DPI detector");
                self.nav_tab_row(ui, &p, Tab::Dpi, &dpi_label);
                ui.add_space(8.0);
            });

        // Pinned footer: app settings tab and a compact clickable zapret path.
        let remaining = (ui.available_height() - footer_h).max(8.0);
        ui.add_space(remaining);
        let app_settings_label = self.lv("Настройки приложения", "App settings");
        self.nav_tab_row(ui, &p, Tab::AppSettings, &app_settings_label);
        ui.add_space(2.0);

        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 30.0),
            egui::Sense::click(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &open_tip)
        });
        let inset = rect.shrink2(egui::vec2(6.0, 1.0));
        if resp.hovered() {
            ui.painter()
                .rect_filled(inset, Rounding::same(7.0), p.surface_alt);
        }
        let icon_color = if resp.hovered() {
            p.accent
        } else {
            p.text_secondary
        };
        ui.painter().text(
            egui::pos2(inset.left() + 12.0, inset.center().y),
            egui::Align2::LEFT_CENTER,
            "\u{E838}", // Segoe MDL2 Assets: FolderOpen
            font_icon(12.0),
            icon_color,
        );
        let text_left = inset.left() + 32.0;
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(text_left, inset.top()),
            egui::pos2((inset.right() - 6.0).max(text_left + 1.0), inset.bottom()),
        );
        let path_font = font_reg(TEXT_CAPTION);
        let mut shown_path = path.clone();
        let text_w = ui.fonts(|f| {
            f.layout_no_wrap(shown_path.clone(), path_font.clone(), p.text_secondary)
                .size()
                .x
        });
        if text_w > text_rect.width() {
            // Truncate by whole path components instead of cutting the path in
            // the middle of a folder name (e.g. "Temp" -> "p").
            let comps: Vec<&str> = path.split('\\').collect();
            shown_path = "…".to_string();
            for start in 1..comps.len() {
                let candidate = format!("…\\{}", comps[start..].join("\\"));
                let w = ui.fonts(|f| {
                    f.layout_no_wrap(candidate.clone(), path_font.clone(), p.text_secondary)
                        .size()
                        .x
                });
                if w <= text_rect.width() {
                    shown_path = candidate;
                    break;
                }
            }
        }
        let clipped = ui.painter().with_clip_rect(text_rect);
        clipped.text(
            egui::pos2(text_left, inset.center().y),
            egui::Align2::LEFT_CENTER,
            &shown_path,
            path_font,
            p.text_secondary,
        );
        if resp.has_focus() {
            paint_focus_ring(ui, &p, inset, 6.0);
        }
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{path}\n{open_tip}"));
        if resp.clicked() {
            self.apply_action(Action::OpenZapretFolder);
        }
        ui.add_space(10.0);
    }

    /// Collapsed sidebar: a narrow vertical icon rail. Each module has a
    /// single icon; its subsections live in the page header chips.
    pub(super) fn side_rail(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        ui.painter()
            .rect_filled(ui.max_rect(), Rounding::ZERO, p.sidebar);
        ui.painter().vline(
            ui.max_rect().right() - 0.5,
            ui.max_rect().y_range(),
            Stroke::new(1.0_f32, p.border),
        );

        let footer_h = 44.0 + 8.0;
        let nav_h = (ui.available_height() - footer_h - 6.0).max(120.0);

        let tg_title = self.lv("Telegram-прокси", "Telegram proxy");
        let dpi_title = self.lv("DPI-детектор", "DPI detector");
        let tab_now = self.tab;

        let mut rail_click: Option<Tab> = None;
        let mut module_click: Option<Tab> = None;

        style_floating_scroll(ui, &p);
        egui::ScrollArea::vertical()
            .id_salt("side_rail_scroll")
            .max_height(nav_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_space(8.0);

                let mut tabs = vec![
                    (Tab::Overview, self.lv("Главное", "Overview")),
                    (
                        Tab::Watchdog,
                        self.lv("Сторож соединения", "Connection watchdog"),
                    ),
                    (Tab::Strategies, self.lv("Стратегии", "Strategies")),
                ];
                if self.profile.has_tests {
                    tabs.push((
                        Tab::Finder,
                        self.lv("Подбор стратегии", "Strategy finder"),
                    ));
                }
                tabs.push((Tab::Lists, self.lv("Списки", "Lists")));
                tabs.push((
                    Tab::ZapretSettings,
                    self.lv("Настройки zapret", "zapret settings"),
                ));
                for (tab, label) in tabs {
                    let resp = rail_button(
                        ui,
                        &p,
                        tab_icon(tab),
                        &label,
                        tab_now == tab,
                    )
                    .on_hover_text(label.clone());
                    if resp.clicked() {
                        rail_click = Some(tab);
                    }
                }

                rail_divider(ui, &p);

                let tg_resp = rail_button(
                    ui,
                    &p,
                    tab_icon(Tab::TgProxy),
                    &tg_title,
                    tab_now == Tab::TgProxy,
                )
                .on_hover_text(tg_title.clone());
                if tg_resp.clicked() {
                    module_click = Some(Tab::TgProxy);
                }

                let dpi_resp = rail_button(
                    ui,
                    &p,
                    tab_icon(Tab::Dpi),
                    &dpi_title,
                    tab_now == Tab::Dpi,
                )
                .on_hover_text(dpi_title.clone());
                if dpi_resp.clicked() {
                    module_click = Some(Tab::Dpi);
                }
                ui.add_space(8.0);
            });

        let remaining = (ui.available_height() - footer_h).max(4.0);
        ui.add_space(remaining);
        let app_label = self.lv("Настройки приложения", "App settings");
        let app_resp = rail_button(
            ui,
            &p,
            tab_icon(Tab::AppSettings),
            &app_label,
            tab_now == Tab::AppSettings,
        )
        .on_hover_text(app_label.clone());
        if app_resp.clicked() {
            rail_click = Some(Tab::AppSettings);
        }
        ui.add_space(6.0);

        if let Some(tab) = rail_click {
            if self.tab == tab {
                let key = nav_default_key(tab);
                self.request_nav_scroll(key);
            } else {
                self.navigate_to_tab(tab);
            }
        }
        if let Some(tab) = module_click {
            if self.tab == tab {
                let key = nav_default_key(tab);
                self.request_nav_scroll(key);
            } else {
                let last = if tab == Tab::TgProxy {
                    self.last_tg_section
                } else {
                    self.last_dpi_section
                };
                self.navigate_to_section(tab, last);
            }
        }
    }

    pub(super) fn env_status_text(&self) -> String {
        if self.env.valid() {
            self.lv("zapret обнаружен", "zapret detected")
        } else {
            self.lv("Файлы zapret не найдены", "zapret files not found")
        }
    }

    pub(super) fn progress_stage_text(&self, stage: ProgressStage) -> String {
        match stage {
            ProgressStage::PreparingTest => self.lv("Подготовка теста", "Preparing tests"),
            ProgressStage::Test {
                suite,
                done,
                total,
            } => {
                let title = match suite {
                    TestSuite::Http => self.lv("HTTP-тест", "HTTP test"),
                    TestSuite::Dpi => self.lv("DPI-тест", "DPI test"),
                };
                if total == 0 {
                    title
                } else {
                    format!("{title} · {done}/{total}")
                }
            }
            ProgressStage::Dpi => {
                if self.dpi_stage.trim().is_empty() {
                    self.lv("Проверка DPI", "DPI check")
                } else {
                    self.dpi_stage.clone()
                }
            }
            ProgressStage::Update(phase) => match phase {
                core::UpdatePhase::Starting => {
                    self.lv("Подготовка обновления", "Preparing update")
                }
                core::UpdatePhase::Stopping => {
                    self.lv("Остановка службы", "Stopping service")
                }
                core::UpdatePhase::Backup => {
                    self.lv("Создание бэкапа", "Creating backup")
                }
                core::UpdatePhase::Download => {
                    self.lv("Скачивание обновления", "Downloading update")
                }
                core::UpdatePhase::Extracting => {
                    self.lv("Распаковка архива", "Extracting archive")
                }
                core::UpdatePhase::Replacing => self.lv("Замена файлов", "Replacing files"),
                core::UpdatePhase::Restoring => {
                    self.lv("Восстановление обхода", "Restoring bypass")
                }
            },
            ProgressStage::TgClient(phase) => match phase {
                ModulePhase::CheckUpdate => self.lv(
                    "Проверка обновлений tg-ws-proxy",
                    "Checking tg-ws-proxy updates",
                ),
                ModulePhase::Download => {
                    self.lv("Скачивание tg-ws-proxy", "Downloading tg-ws-proxy")
                }
                ModulePhase::Verify => self.lv(
                    "Проверка SHA-256 tg-ws-proxy",
                    "Verifying tg-ws-proxy SHA-256",
                ),
                ModulePhase::Install => {
                    self.lv("Установка tg-ws-proxy", "Installing tg-ws-proxy")
                }
                ModulePhase::Restart => {
                    self.lv("Перезапуск tg-ws-proxy", "Restarting tg-ws-proxy")
                }
                ModulePhase::Rollback => self.lv(
                    "Откат версии tg-ws-proxy",
                    "Rolling back tg-ws-proxy",
                ),
                ModulePhase::Remove => {
                    self.lv("Удаление tg-ws-proxy", "Removing tg-ws-proxy")
                }
                ModulePhase::Integrity => self.lv(
                    "Проверка целостности tg-ws-proxy",
                    "Checking tg-ws-proxy integrity",
                ),
                _ => self.lv("Операция с tg-ws-proxy", "tg-ws-proxy operation"),
            },
            ProgressStage::DpiModule(phase) => match phase {
                ModulePhase::CheckUpdate => self.lv(
                    "Проверка обновлений официального модуля DPI-детектор",
                    "Checking official DPI detector module updates",
                ),
                ModulePhase::Download => self.lv(
                    "Скачивание официального модуля DPI-детектор",
                    "Downloading the official DPI detector module",
                ),
                ModulePhase::Verify => self.lv(
                    "Проверка SHA-256 официального модуля DPI-детектор",
                    "Verifying the official DPI detector module SHA-256",
                ),
                ModulePhase::Install => self.lv(
                    "Установка официального модуля DPI-детектор",
                    "Installing the official DPI detector module",
                ),
                ModulePhase::Rollback => self.lv(
                    "Откат версии официального модуля DPI-детектор",
                    "Rolling back the official DPI detector module",
                ),
                ModulePhase::Remove => self.lv(
                    "Удаление официального модуля DPI-детектор",
                    "Removing the official DPI detector module",
                ),
                ModulePhase::Integrity => self.lv(
                    "Проверка целостности официального модуля DPI-детектор",
                    "Checking the official DPI detector module integrity",
                ),
                _ => self.lv(
                    "Операция с официальным модулем DPI-детектор",
                    "Official DPI detector module operation",
                ),
            },
            ProgressStage::Integrity(phase) => match phase {
                ModulePhase::CheckUpdate => {
                    self.lv("Получение версии zapret", "Resolving zapret version")
                }
                ModulePhase::Download => self.lv(
                    "Скачивание эталонного архива zapret",
                    "Downloading the zapret reference archive",
                ),
                ModulePhase::Extract => self.lv(
                    "Распаковка эталонного архива",
                    "Extracting the reference archive",
                ),
                ModulePhase::HashFiles => {
                    self.lv("Проверка файлов zapret", "Checking zapret files")
                }
                _ => self.lv("Проверка файлов", "Checking files"),
            },
            ProgressStage::ListUpdate { hosts, phase } => {
                let hosts = hosts;
                match phase {
                    ModulePhase::Install => {
                        if hosts {
                            self.lv("Запись файла hosts", "Writing the hosts file")
                        } else {
                            self.lv("Запись списка IPSet", "Writing the IPSet list")
                        }
                    }
                    _ => {
                        if hosts {
                            self.lv("Скачивание списка hosts", "Downloading the hosts list")
                        } else {
                            self.lv("Скачивание списка IPSet", "Downloading the IPSet list")
                        }
                    }
                }
            }
            ProgressStage::ManagerUpdate(phase) => match phase {
                ModulePhase::CheckUpdate => self.lv(
                    "Проверка обновлений ZapretDeck",
                    "Checking ZapretDeck updates",
                ),
                ModulePhase::Download => {
                    self.lv("Скачивание ZapretDeck", "Downloading ZapretDeck")
                }
                ModulePhase::Verify => self.lv(
                    "Проверка SHA-256 ZapretDeck",
                    "Verifying ZapretDeck SHA-256",
                ),
                ModulePhase::Install => self.lv(
                    "Установка ZapretDeck",
                    "Installing ZapretDeck",
                ),
                _ => self.lv("Обновление ZapretDeck", "ZapretDeck update"),
            },
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let rect = ui.max_rect();
        let painter = ui.painter().clone();

        painter.rect_filled(rect, Rounding::ZERO, p.sidebar);

        let progress_age = self
            .busy_started
            .map(|t| t.elapsed())
            .unwrap_or_default();
        let progress_ready = self.busy && progress_age >= PROGRESS_DELAY;
        let progress = self.progress.filter(|_| progress_ready);
        let indeterminate = progress.is_some() && self.progress_indeterminate;
        let view = match progress {
            Some(_) if !indeterminate => self.progress_view.clamp(0.0, 1.0),
            _ => 0.0,
        };
        let fill_right = rect.left() + rect.width() * view;
        let fill_rect =
            egui::Rect::from_min_max(rect.min, egui::pos2(fill_right, rect.bottom()));
        let on_fill = readable_text_on(p.accent);
        let pulse = (ui.input(|i| i.time) as f32 * 2.4).sin() * 0.5 + 0.5;
        if progress.is_some() {
            if indeterminate {
                // Unknown duration: a soft glowing segment sweeps across the
                // whole status bar, without a misleading percentage.
                let t = ui.input(|i| i.time) as f32;
                let phase = (t * 0.62).fract();
                let seg_w = (rect.width() * 0.26).max(90.0);
                let travel = (rect.width() + seg_w).max(1.0);
                let seg_left = rect.left() - seg_w + travel * phase;
                let seg = egui::Rect::from_min_max(
                    egui::pos2(seg_left.max(rect.left()), rect.top()),
                    egui::pos2((seg_left + seg_w).min(rect.right()), rect.bottom()),
                );
                painter.rect_filled(
                    seg,
                    Rounding::ZERO,
                    shade(p.accent, 0.94 + 0.06 * pulse),
                );
            } else if view > 0.0 {
                painter.rect_filled(
                    fill_rect,
                    Rounding::ZERO,
                    shade(p.accent, 0.94 + 0.06 * pulse),
                );
                if view < 1.0 {
                    painter.vline(
                        fill_right,
                        rect.y_range(),
                        Stroke::new(1.0_f32, p.accent_hover),
                    );
                }
            }
        }
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0_f32, p.border),
        );

        let (left_text, right_text) = if self.busy {
            let stage = self
                .progress_stage
                .filter(|_| progress.is_some())
                .map(|s| self.progress_stage_text(s))
                .unwrap_or_else(|| self.busy_label.clone());
            let right = match progress {
                Some(v) if !indeterminate => format!("{:.0}%", v * 100.0),
                _ => self.env_status_text(),
            };
            (stage, right)
        } else if let Some((t, _)) = &self.toast {
            (t.clone(), self.env_status_text())
        } else {
            (self.lv("Готово", "Ready"), self.env_status_text())
        };

        let font = font_reg(TEXT_MUTED);
        let base_text = p.text_secondary;
        let left_gal = painter.layout_no_wrap(left_text, font.clone(), base_text);
        let right_gal = painter.layout_no_wrap(right_text, font, base_text);
        let cy = rect.center().y;
        let left_x = rect.left() + 32.0;
        // A cancellable download shows a compact "Cancel" button at the right
        // edge of the status bar, with the percentage/status to its left.
        let cancel_label = self.lv("Отменить", "Cancel");
        let show_cancel = progress.is_some() && self.progress_cancel.is_some();
        let cancel_gal = painter.layout_no_wrap(
            cancel_label.to_string(),
            font_reg(TEXT_MUTED),
            p.text,
        );
        let cancel_w = cancel_gal.size().x + 24.0;
        let cancel_rect = egui::Rect::from_min_size(
            egui::pos2(rect.right() - 10.0 - cancel_w, cy - 11.0),
            egui::vec2(cancel_w, 22.0),
        );
        let right_reserve = if show_cancel { cancel_w + 10.0 } else { 0.0 };
        let right_x = (rect.right() - 14.0 - right_reserve - right_gal.size().x).max(left_x);
        let left_y = cy - left_gal.size().y * 0.5;
        let right_y = cy - right_gal.size().y * 0.5;
        let left_clip = egui::Rect::from_min_max(
            egui::pos2(left_x, rect.top()),
            egui::pos2((right_x - 10.0).max(left_x), rect.bottom()),
        );

        painter.with_clip_rect(left_clip).galley(
            egui::pos2(left_x, left_y),
            left_gal.clone(),
            base_text,
        );
        painter.galley(egui::pos2(right_x, right_y), right_gal.clone(), base_text);

        // Draw the same labels a second time, clipped to the filled part of the
        // bar. This keeps every glyph readable while the fill moves under it.
        if progress.is_some() && !indeterminate && view > 0.0 {
            let clip = painter.with_clip_rect(fill_rect);
            clip.galley_with_override_text_color(
                egui::pos2(left_x, left_y),
                left_gal,
                on_fill,
            );
            clip.galley_with_override_text_color(
                egui::pos2(right_x, right_y),
                right_gal,
                on_fill,
            );
        }

        if show_cancel {
            let cancel_requested = self
                .progress_cancel
                .as_ref()
                .map_or(false, |c| c.load(Ordering::SeqCst));
            let resp = ui.interact(
                cancel_rect,
                egui::Id::new("status_cancel"),
                if cancel_requested {
                    Sense::hover()
                } else {
                    Sense::click()
                },
            );
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    !cancel_requested,
                    cancel_label.clone(),
                )
            });
            if resp.clicked() {
                if let Some(cancel) = self.progress_cancel.as_ref() {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            let (fill, stroke, text_color) = if cancel_requested {
                (p.surface_alt, p.border, p.text_secondary)
            } else if resp.hovered() {
                (p.accent_soft, p.accent, p.accent)
            } else {
                (p.surface_alt, p.border, p.text)
            };
            painter.rect_filled(cancel_rect, Rounding::same(6.0), fill);
            painter.rect_stroke(cancel_rect, Rounding::same(6.0), Stroke::new(1.0_f32, stroke));
            painter.galley_with_override_text_color(
                egui::pos2(
                    cancel_rect.center().x - cancel_gal.size().x * 0.5,
                    cy - cancel_gal.size().y * 0.5,
                ),
                cancel_gal,
                text_color,
            );
            if resp.has_focus() {
                paint_focus_ring(ui, &p, cancel_rect, 6.0);
            }
            if !cancel_requested {
                let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        }

        let dot_center = egui::pos2(rect.left() + 20.0, cy);
        if self.busy {
            let radius = 3.4 + 0.9 * pulse;
            let alpha = (150.0 + 105.0 * pulse) as u8;
            let base = if progress.is_some()
                && !indeterminate
                && dot_center.x < fill_right
            {
                on_fill
            } else {
                p.accent
            };
            let color =
                Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
            painter.circle_filled(dot_center, radius, color);
        } else {
            let color = if progress.is_some() && !indeterminate && dot_center.x < fill_right {
                on_fill
            } else if self.env.valid() {
                p.success
            } else {
                p.error
            };
            painter.circle_filled(dot_center, 4.0, color);
        }
    }

}
