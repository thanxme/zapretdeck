//! "Setup and maintenance" wizard (roadmap 2.5, variant C): export/import of
//! the ZapretDeck profile and the support report, as a compact four-step
//! overlay (what to do → contents → review → done).
//!
//! The same wizard is opened from "Application settings → Setup and
//! maintenance" and from the first screen of the first-run setup wizard.
//! Nothing is sent anywhere: files are written only through the native save
//! dialog, the report is copied to the clipboard only on an explicit click.
use super::*;
use crate::core;
use crate::tgproxy;
use eframe::egui;
use egui::{Color32, Margin, RichText, Rounding, Sense, Stroke};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TransferAction {
    Save,
    Import,
    Report,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TransferStep {
    Choice,
    Compose,
    Check,
    Done,
}

impl TransferStep {
    fn index(self) -> usize {
        match self {
            TransferStep::Choice => 0,
            TransferStep::Compose => 1,
            TransferStep::Check => 2,
            TransferStep::Done => 3,
        }
    }
}

pub(super) struct TransferWizard {
    pub(super) step: TransferStep,
    pub(super) action: Option<TransferAction>,
    // Export: what to include.
    pub(super) inc_settings: bool,
    pub(super) inc_lists: bool,
    pub(super) inc_strategy: bool,
    pub(super) inc_tgproxy: bool,
    pub(super) inc_secret: bool,
    // Report: what to include.
    pub(super) rep_logs: bool,
    pub(super) rep_settings: bool,
    pub(super) rep_dpi: bool,
    pub(super) rep_components: bool,
    // Import: chosen file, parsed profile and its preview.
    pub(super) import_path: Option<PathBuf>,
    pub(super) import_error: Option<String>,
    pub(super) import_profile: Option<core::Profile>,
    pub(super) preview: Option<core::ImportPreview>,
    // Report preview.
    pub(super) report_text: String,
    pub(super) report_net: bool,
    pub(super) report_lines: usize,
    pub(super) report_bytes: usize,
    pub(super) report_redacted: usize,
    // Last action error shown on the review step.
    pub(super) error: Option<String>,
    // Done step.
    pub(super) done_title: String,
    pub(super) done_lines: Vec<String>,
}

impl TransferWizard {
    pub(super) fn new() -> TransferWizard {
        TransferWizard {
            step: TransferStep::Choice,
            action: None,
            inc_settings: true,
            inc_lists: true,
            inc_strategy: true,
            inc_tgproxy: true,
            inc_secret: false,
            rep_logs: true,
            rep_settings: true,
            rep_dpi: true,
            rep_components: true,
            import_path: None,
            import_error: None,
            import_profile: None,
            preview: None,
            report_text: String::new(),
            report_net: false,
            report_lines: 0,
            report_bytes: 0,
            report_redacted: 0,
            error: None,
            done_title: String::new(),
            done_lines: Vec::new(),
        }
    }
}

enum TransferCmd {
    Close,
    SelectAction(TransferAction),
    Next,
    Back,
    PickImportFile,
    SaveProfile,
    ApplyImport,
    CopyReport,
    SaveReport,
    Finish,
}

fn alpha_color(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

fn opaque_over(bg: Color32, fg: Color32) -> Color32 {
    let a = fg.a() as u32;
    let inv = 255 - a;
    let mix = |f: u8, b: u8| -> u8 { ((f as u32) + (b as u32) * inv / 255).min(255) as u8 };
    Color32::from_rgba_premultiplied(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
        255,
    )
}

fn mode_label(ru: bool, mode: &str) -> String {
    match mode {
        "service" => {
            if ru {
                "служба Windows"
            } else {
                "Windows service"
            }
        }
        "manual" => {
            if ru {
                "вручную"
            } else {
                "manual"
            }
        }
        _ => {
            if ru {
                "не запущен"
            } else {
                "not running"
            }
        }
    }
    .to_string()
}

fn setting_label(ru: bool, key: &str) -> String {
    let s = match key {
        "theme" => if ru { "Тема" } else { "Theme" },
        "lang" => if ru { "Язык" } else { "Language" },
        "game_mode" => if ru { "Игровой режим" } else { "Game mode" },
        "gf_tcp" => "Game filter TCP",
        "gf_udp" => "Game filter UDP",
        "update_mode" => if ru { "Обновления zapret" } else { "zapret updates" },
        "auto_select" => if ru { "Автоподбор стратегии" } else { "Auto-select strategy" },
        "auto_select_hours" => if ru { "Интервал автоподбора, ч" } else { "Auto-select interval, h" },
        "auto_select_mode" => if ru { "Режим автоподбора" } else { "Auto-select mode" },
        "update_check_hours" => if ru { "Интервал проверки обновлений, ч" } else { "Update check interval, h" },
        "update_check_on_startup" => if ru { "Проверять обновления при запуске" } else { "Check updates on startup" },
        "create_backup" => if ru { "Бэкап перед обновлением" } else { "Backup before update" },
        "keep_backups" => if ru { "Хранить бэкапов" } else { "Keep backups" },
        "manager_update_mode" => if ru { "Обновления ZapretDeck" } else { "ZapretDeck updates" },
        "manager_update_hours" => if ru { "Интервал обновлений ZapretDeck, ч" } else { "ZapretDeck update interval, h" },
        "manager_create_backup" => if ru { "Бэкап перед самообновлением" } else { "Backup before self-update" },
        "manager_keep_backups" => if ru { "Хранить бэкапов ZapretDeck" } else { "Keep ZapretDeck backups" },
        "close_to_tray" => if ru { "Закрывать в трей" } else { "Close to tray" },
        "drag_scroll_by_mouse" => if ru { "Прокрутка перетаскиванием" } else { "Drag scrolling" },
        "sidebar_collapsed" => if ru { "Скрытая боковая панель" } else { "Collapsed sidebar" },
        "hide_windivert" => if ru { "Скрывать WinDivert" } else { "Hide WinDivert" },
        "tray_notifications" => if ru { "Уведомления в трее" } else { "Tray notifications" },
        "log_to_file" => if ru { "Журнал приложения на диск" } else { "App log to disk" },
        "zapret_log_to_file" => if ru { "Журнал zapret на диск" } else { "zapret log to disk" },
        "tgproxy_log_to_file" => if ru { "Журнал Telegram-прокси на диск" } else { "Telegram proxy log to disk" },
        "integrity_auto" => if ru { "Автопроверка целостности" } else { "Auto integrity check" },
        "integrity_schedule" => if ru { "Расписание проверки целостности" } else { "Integrity check schedule" },
        "watchdog_enabled" => if ru { "Сторож соединения" } else { "Connection watchdog" },
        "watchdog_interval" => if ru { "Интервал сторожа, с" } else { "Watchdog interval, s" },
        "watchdog_restart" => if ru { "Сторож: перезапуск обхода" } else { "Watchdog: restart bypass" },
        "watchdog_reselect" => if ru { "Сторож: автоподбор стратегии" } else { "Watchdog: auto-select strategy" },
        "watchdog_monitor" => if ru { "Сторож: мониторинг" } else { "Watchdog: monitoring" },
        "watchdog_rule" => if ru { "Сторож: правило успеха" } else { "Watchdog: success rule" },
        "watchdog_rule_internet" => if ru { "Сторож: проверка интернета" } else { "Watchdog: internet check" },
        "watchdog_rule_required" => if ru { "Сторож: обязательные цели" } else { "Watchdog: required targets" },
        "watchdog_rule_optional" => if ru { "Сторож: необязательные цели" } else { "Watchdog: optional targets" },
        "watchdog_rule_internet_down" => if ru { "Сторож: без интернета" } else { "Watchdog: no internet" },
        "tgproxy_engine" => if ru { "Движок Telegram-прокси" } else { "Telegram proxy engine" },
        "dpi_engine" => if ru { "Движок DPI-детектора" } else { "DPI detector engine" },
        "dpi_tests" => if ru { "Тесты DPI-детектора" } else { "DPI detector tests" },
        "dpi_domains" => if ru { "Домены DPI-детектора" } else { "DPI detector domains" },
        "dpi_concurrency" => if ru { "Потоков DPI-детектора" } else { "DPI detector concurrency" },
        "dpi_connect_timeout" => if ru { "Таймаут подключения DPI, с" } else { "DPI connect timeout, s" },
        "dpi_read_timeout" => if ru { "Таймаут чтения DPI, с" } else { "DPI read timeout, s" },
        "dpi_ipv6" => if ru { "DPI: проверять IPv6" } else { "DPI: test IPv6" },
        "dpi_proxy" => if ru { "Прокси DPI-детектора" } else { "DPI detector proxy" },
        "dpi_verbose" => if ru { "DPI: подробный журнал" } else { "DPI: verbose log" },
        "dpi_log_to_file" => if ru { "Журнал DPI на диск" } else { "DPI log to disk" },
        "dpi_log_display_lines" => if ru { "Строк журнала DPI" } else { "DPI log lines" },
        "dpi_reports_autoclean" => if ru { "Автоочистка отчётов DPI" } else { "Auto-clean DPI reports" },
        "dpi_reports_keep_count" => if ru { "Хранить отчётов DPI" } else { "Keep DPI reports" },
        "dpi_reports_keep_days" => if ru { "Хранить отчёты DPI, дней" } else { "Keep DPI reports, days" },
        "ui_scale" => if ru { "Масштаб интерфейса, %" } else { "Interface scale, %" },
        "auto_update" | "update_check" => return key.to_string(),
        _ => return key.to_string(),
    };
    s.to_string()
}

fn setting_value(ru: bool, key: &str, value: &str) -> String {
    match key {
        "theme" => theme_name(value, ru).to_string(),
        "lang" => if value == "ru" { "Русский" } else { "English" }.to_string(),
        "update_mode" | "manager_update_mode" => match value {
            "auto" => if ru { "автоматически" } else { "automatic" },
            "notify" => if ru { "уведомлять" } else { "notify" },
            "off" => if ru { "выключено" } else { "off" },
            _ => value,
        }
        .to_string(),
        "auto_select_mode" => match value {
            "trigger" => if ru { "по срабатыванию сторожа" } else { "watchdog trigger" },
            _ => if ru { "по расписанию" } else { "schedule" },
        }
        .to_string(),
        "watchdog_rule" => match value {
            "soft" => if ru { "мягкое" } else { "soft" },
            "custom" => if ru { "своё" } else { "custom" },
            _ => if ru { "строгое" } else { "strict" },
        }
        .to_string(),
        "tgproxy_engine" | "dpi_engine" => match value {
            "native" => if ru { "встроенный" } else { "built-in" },
            "official" => if ru { "официальный модуль" } else { "official module" },
            _ => value,
        }
        .to_string(),
        "integrity_schedule" => match value {
            "weekly" => if ru { "еженедельно" } else { "weekly" },
            "startup_weekly" => if ru { "при запуске и раз в неделю" } else { "on startup and weekly" },
            _ => if ru { "ежедневно" } else { "daily" },
        }
        .to_string(),
        "watchdog_rule_internet" => match value {
            "all" => if ru { "все цели" } else { "all targets" },
            _ => if ru { "любая цель" } else { "any target" },
        }
        .to_string(),
        "watchdog_rule_optional" => match value {
            "any" => if ru { "достаточно одной" } else { "any one" },
            "ignore" => if ru { "не учитывать" } else { "ignore" },
            _ => if ru { "большинство" } else { "majority" },
        }
        .to_string(),
        "watchdog_rule_internet_down" => match value {
            "failure" => if ru { "считать сбоем" } else { "failure" },
            _ => if ru { "пауза" } else { "pause" },
        }
        .to_string(),
        "dpi_tests" => format!("[{value}]"),
        "close_to_tray" | "drag_scroll_by_mouse" | "sidebar_collapsed" | "hide_windivert"
        | "tray_notifications" | "log_to_file" | "zapret_log_to_file" | "tgproxy_log_to_file"
        | "integrity_auto" | "watchdog_enabled" | "watchdog_restart" | "watchdog_reselect"
        | "watchdog_monitor" | "auto_select" | "update_check_on_startup" | "create_backup"
        | "manager_update_on_startup" | "manager_create_backup" | "dpi_ipv6" | "dpi_verbose"
        | "dpi_log_to_file" | "dpi_reports_autoclean" => {
            if value == "1" {
                if ru { "вкл" } else { "on" }.to_string()
            } else {
                if ru { "выкл" } else { "off" }.to_string()
            }
        }
        _ => value.to_string(),
    }
}

fn entries_label(ru: bool, n: usize) -> String {
    if !ru {
        return if n == 1 {
            "1 entry".to_string()
        } else {
            format!("{n} entries")
        };
    }
    let m10 = n % 10;
    let m100 = n % 100;
    let word = if (11..=14).contains(&m100) {
        "строк"
    } else if m10 == 1 {
        "строка"
    } else if (2..=4).contains(&m10) {
        "строки"
    } else {
        "строк"
    };
    format!("{n} {word}")
}

fn existing_lists_count(lists_dir: &Path) -> usize {
    crate::lists::ListKind::ALL
        .iter()
        .filter(|kind| {
            crate::lists::read_for_edit(&crate::lists::file_path(lists_dir, **kind))
                .ok()
                .flatten()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false)
        })
        .count()
}

fn paint_step_badge(
    ui: &mut egui::Ui,
    p: &Palette,
    index: usize,
    state: u8, // 0 done, 1 current, 2 upcoming
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
    let (circle_col, text_col) = match state {
        0 => (alpha_color(p.success, 45), p.success),
        1 => (p.accent_solid, p.primary_text),
        _ => (p.surface, p.text_secondary),
    };
    ui.painter().circle_filled(rect.center(), 9.5, circle_col);
    if state == 0 {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "\u{E73E}",
            font_icon(10.0),
            text_col,
        );
    } else {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{}", index + 1),
            font_semi(10.5),
            text_col,
        );
    }
}

/// A checkbox row with a title and a muted description line under it.
fn check_row(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut bool,
    title: impl AsRef<str>,
    desc: impl AsRef<str>,
    warn: bool,
) -> bool {
    let title = title.as_ref();
    let desc = desc.as_ref();
    let changed = draw_check(ui, p, value, title);
    if !desc.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(26.0);
            ui.add(
                egui::Label::new(
                    RichText::new(desc)
                        .font(font_reg(TEXT_CAPTION))
                        .color(if warn { p.warning } else { p.text_secondary }),
                )
                .wrap(),
            );
        });
    }
    ui.add_space(5.0);
    changed
}

fn info_box(ui: &mut egui::Ui, p: &Palette, kind: u8, text: impl AsRef<str>) {
    let text = text.as_ref();
    // kind: 0 neutral info, 1 warning, 2 success
    let accent = match kind {
        1 => p.warning,
        2 => p.success,
        _ => p.accent,
    };
    egui::Frame::none()
        .fill(alpha_color(accent, 14))
        .stroke(Stroke::new(1.0_f32, alpha_color(accent, 80)))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(9.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                )
                .wrap(),
            );
        });
}

fn section_panel<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    title: impl AsRef<str>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) {
    let title = title.as_ref();
    egui::Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .font(font_semi(TEXT_CAPTION))
                    .color(p.text),
            );
            ui.add_space(3.0);
            add_contents(ui);
        });
    ui.add_space(6.0);
}

fn diff_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: impl AsRef<str>,
    old: impl AsRef<str>,
    new: impl AsRef<str>,
) {
    let (label, old, new) = (label.as_ref(), old.as_ref(), new.as_ref());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new(format!("{label}:"))
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
        );
        if !old.is_empty() && old != "—" {
            ui.label(
                RichText::new(old)
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary)
                    .strikethrough(),
            );
        }
        ui.label(
            RichText::new("→")
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
        );
        ui.label(
            RichText::new(new)
                .font(font_semi(TEXT_CAPTION))
                .color(p.success),
        );
    });
}

fn tag(ui: &mut egui::Ui, p: &Palette, text: impl AsRef<str>, warn: bool) {
    let text = text.as_ref();
    let accent = if warn { p.warning } else { p.success };
    egui::Frame::none()
        .fill(alpha_color(accent, 22))
        .stroke(Stroke::new(1.0_f32, alpha_color(accent, 90)))
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(5.0, 1.0))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(font_semi(10.0))
                    .color(accent),
            );
        });
}

impl App {
    pub(super) fn open_transfer_wizard(&mut self) {
        self.transfer = Some(TransferWizard::new());
    }

    fn current_strategy_display(&self) -> Option<String> {
        self.selected
            .clone()
            .or_else(|| self.last_manual.clone())
            .map(|s| core::strategy_display_name(&s))
    }

    fn current_strategy_mode(&self) -> &'static str {
        match self.status.service.as_str() {
            "running" | "stopped" => "service",
            _ => {
                if self.status.winws {
                    "manual"
                } else {
                    "none"
                }
            }
        }
    }

    fn import_error_text(&self, code: &str) -> String {
        let ru = self.settings.lang == "ru";
        if code == "unsupported_schema" {
            return if ru {
                "Файл создан другой версией формата профиля (поддерживается только schema 1)."
                    .into()
            } else {
                "The file uses a different profile schema (only schema 1 is supported).".into()
            };
        }
        if code == "too_large" {
            return if ru {
                "Файл слишком большой для профиля.".into()
            } else {
                "The file is too large to be a profile.".into()
            };
        }
        if code == "invalid_json" || code == "invalid_format" {
            return if ru {
                "Это не JSON-файл профиля ZapretDeck.".into()
            } else {
                "This is not a ZapretDeck profile JSON file.".into()
            };
        }
        if let Some(list) = code.strip_prefix("invalid_list:") {
            return if ru {
                format!("Некорректное содержимое пользовательского списка {list} — импорт отменён, файл не изменён.")
            } else {
                format!("The user list {list} contains invalid entries — the import is cancelled, nothing was changed.")
            };
        }
        if let Some(list) = code.strip_prefix("list_too_large:") {
            return if ru {
                format!("Список {list} слишком большой для импорта.")
            } else {
                format!("The list {list} is too large to import.")
            };
        }
        if code == "invalid_strategy" {
            return if ru {
                "Некорректное имя стратегии в профиле.".into()
            } else {
                "The profile contains an invalid strategy name.".into()
            };
        }
        if code == "invalid_tgproxy" {
            return if ru {
                "Настройки Telegram-прокси в профиле некорректны.".into()
            } else {
                "The Telegram proxy settings in the profile are invalid.".into()
            };
        }
        if ru {
            format!("Не удалось прочитать профиль ({code}).")
        } else {
            format!("Could not read the profile ({code}).")
        }
    }

    fn pick_import_profile_file(&mut self, wiz: &mut TransferWizard) {
        let title = self.lv("Выберите профиль ZapretDeck", "Choose a ZapretDeck profile");
        let f1 = self.lv("Профиль ZapretDeck (*.json)", "ZapretDeck profile (*.json)");
        let f2 = self.lv("Все файлы (*.*)", "All files (*.*)");
        let dir = wiz
            .import_path
            .as_ref()
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .or_else(core::desktop_dir);
        let picked = core::file_dialog(
            false,
            &title,
            &[(f1.as_str(), "*.json"), (f2.as_str(), "*.*")],
            "",
            "",
            dir.as_deref(),
        );
        let Some(path) = picked else {
            return;
        };
        wiz.import_path = Some(path.clone());
        wiz.import_profile = None;
        wiz.preview = None;
        wiz.error = None;
        let too_big = std::fs::metadata(&path)
            .map(|m| m.len() as usize > core::PROFILE_MAX_BYTES)
            .unwrap_or(false);
        if too_big {
            wiz.import_error = Some(self.import_error_text("too_large"));
            return;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => match core::parse_profile(&text) {
                Ok(profile) => {
                    wiz.import_error = None;
                    wiz.import_profile = Some(profile);
                }
                Err(code) => {
                    wiz.import_error = Some(self.import_error_text(&code));
                }
            },
            Err(_) => {
                wiz.import_error = Some(self.lv(
                    "Не удалось открыть файл. Проверьте права доступа и повторите.",
                    "Could not open the file. Check the access rights and try again.",
                ));
            }
        }
    }

    fn build_current_profile(&self, wiz: &TransferWizard) -> core::Profile {
        let opts = core::ExportOptions {
            settings: wiz.inc_settings,
            lists: wiz.inc_lists,
            strategy: wiz.inc_strategy,
            tgproxy: wiz.inc_tgproxy,
            tg_secret: wiz.inc_secret,
        };
        let selected = self.current_strategy_display();
        let mode = self.current_strategy_mode();
        let (tg, _) = tgproxy::load_config_values(&self.settings.lang);
        let now = core::now_string();
        let zapret_ver = core::local_version(&self.env);
        core::build_profile(
            &opts,
            &core::BuildInput {
                settings: &self.settings,
                lists_dir: &self.env.lists(),
                strategy: selected.as_deref(),
                strategy_mode: mode,
                tg: if wiz.inc_tgproxy { Some(&tg) } else { None },
                zapret_version: &zapret_ver,
                now: &now,
            },
        )
    }

    fn refresh_import_preview(&self, wiz: &mut TransferWizard) {
        let Some(profile) = wiz.import_profile.as_ref() else {
            wiz.preview = None;
            return;
        };
        let (tg, _) = tgproxy::load_config_values(&self.settings.lang);
        let ctx = core::PreviewContext {
            settings: &self.settings,
            lists_dir: &self.env.lists(),
            strategies: &self.strategies,
            selected_strategy: self.selected.as_deref(),
            tg: &tg,
            ru: self.settings.lang == "ru",
        };
        wiz.preview = Some(core::preview_import(profile, &ctx));
    }

    fn prepare_transfer_report(&self, wiz: &mut TransferWizard) {
        let mut san = core::Sanitizer::new();
        san.add_environment(&self.env.base);
        san.add_secret(&self.tg_secret);
        let (cfg, _) = tgproxy::load_config_values(&self.settings.lang);
        san.add_secret(&cfg.secret);
        let yes = |b: bool| if b { "yes" } else { "no" };
        let caps = format!(
            "tests {}, hosts update {}, youtube ws {}, active fakes {}",
            yes(self.profile.has_tests),
            yes(self.profile.has_hosts_update),
            yes(self.profile.has_youtube_ws),
            yes(self.profile.has_active_fakes)
        );
        let driver = format!("{:?}", core::hide_state(&self.env)).to_lowercase();
        let strategy = self
            .status
            .strategy
            .clone()
            .or_else(|| self.current_strategy_display());
        let dpi_summary: Vec<String> = crate::dpi_report::load_history()
            .into_iter()
            .next()
            .map(|h| {
                vec![format!(
                    "last check: {} · engine {} · tests {} · verdict {}",
                    h.started,
                    if h.engine.is_empty() { "—" } else { &h.engine },
                    if h.tests.is_empty() { "—" } else { &h.tests },
                    if h.verdict.is_empty() { "—" } else { &h.verdict },
                )]
            })
            .unwrap_or_default();
        let settings_lines: Vec<String> = if wiz.rep_settings {
            self.settings
                .to_portable_ini()
                .lines()
                .map(|l| l.to_string())
                .collect()
        } else {
            Vec::new()
        };
        let logs: Vec<(String, Vec<String>)> = if wiz.rep_logs {
            // Prefer the persisted logs (they include previous sessions); when
            // logging to disk is off, fall back to the current in-memory log
            // buffers so the report still carries recent lines.
            let app_mem: Vec<String> = self.log.iter().map(|e| e.plain_line()).collect();
            let zapret_mem: Vec<String> = self.zapret_log.iter().map(|e| e.plain_line()).collect();
            let tg_mem: Vec<String> = self.tg_log.iter().map(|e| e.plain_line()).collect();
            let dpi_mem: Vec<String> = self.dpi_log.clone();
            vec![
                (
                    "app".to_string(),
                    merge_report_log(core::read_app_log_tail(core::REPORT_LOG_LINES), app_mem),
                ),
                (
                    "zapret".to_string(),
                    merge_report_log(
                        core::read_zapret_log_tail(core::REPORT_LOG_LINES),
                        zapret_mem,
                    ),
                ),
                (
                    "tgproxy".to_string(),
                    merge_report_log(
                        core::read_tgproxy_log_tail(core::REPORT_LOG_LINES),
                        tg_mem,
                    ),
                ),
                (
                    "dpi".to_string(),
                    merge_report_log(core::read_dpi_log_tail(core::REPORT_LOG_LINES), dpi_mem),
                ),
            ]
        } else {
            Vec::new()
        };
        let input = core::ReportInput {
            generated: core::now_string(),
            app_version: core::APP_VERSION.to_string(),
            os: core::windows_version_label(),
            admin: core::is_admin(),
            zapret_version: core::local_version(&self.env),
            zapret_caps: caps,
            strategy,
            bypass_running: self.status.winws,
            service: self.status.service.clone(),
            driver,
            tg_engine: self.settings.tgproxy_engine.clone(),
            tg_component: tgproxy::installed_info().map(|i| i.version),
            tg_native_running: self.tgproxy_native_is_running() || self.native_proxy.is_some(),
            dpi_engine: self.settings.dpi_engine.clone(),
            dpi_component: crate::dpi::installed_info().map(|i| i.version),
            dpi_summary,
            settings_lines,
            logs,
        };
        let opts = core::ReportOptions {
            logs: wiz.rep_logs,
            settings: wiz.rep_settings,
            dpi: wiz.rep_dpi,
            components: wiz.rep_components,
        };
        let out = core::build_report(&input, &opts, &san);
        wiz.report_lines = out.text.lines().count();
        wiz.report_bytes = out.text.len();
        wiz.report_redacted = out.redacted;
        wiz.report_net = out.has_network_data;
        wiz.report_text = out.text;
    }

    fn default_file_name(&self, prefix: &str, ext: &str) -> String {
        let now = core::now_string();
        let date: String = now.chars().take(10).collect();
        format!("{prefix}-{date}.{ext}")
    }

    fn save_profile_to_file(&mut self, wiz: &mut TransferWizard) {
        let name = self.default_file_name("zapretdeck-profile", "json");
        let title = self.lv("Сохранить профиль ZapretDeck", "Save ZapretDeck profile");
        let f1 = self.lv("Профиль ZapretDeck (*.json)", "ZapretDeck profile (*.json)");
        let f2 = self.lv("Все файлы (*.*)", "All files (*.*)");
        let picked = core::file_dialog(
            true,
            &title,
            &[(f1.as_str(), "*.json"), (f2.as_str(), "*.*")],
            "json",
            &name,
            core::desktop_dir().as_deref(),
        );
        let Some(path) = picked else {
            return;
        };
        let profile = self.build_current_profile(wiz);
        let json = core::profile_to_json(&profile);
        match core::write_atomic(&path, json.as_bytes()) {
            Ok(()) => {
                let fname = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut lines = Vec::new();
                lines.push(format!(
                    "{}: {}",
                    self.lv("Файл", "File"),
                    path.display()
                ));
                lines.push(format!(
                    "{}: {} · {} {} · {} {}",
                    self.lv("Размер", "Size"),
                    format_bytes(json.len()),
                    profile.settings.len(),
                    self.lv("настроек", "settings"),
                    profile.lists.entries.len(),
                    self.lv("списков", "lists")
                ));
                if profile.strategy.is_some() {
                    lines.push(format!(
                        "{}: {}",
                        self.lv("Стратегия", "Strategy"),
                        profile.strategy.as_ref().map(|s| s.name.as_str()).unwrap_or("")
                    ));
                }
                if let Some(tg) = &profile.tgproxy {
                    lines.push(format!(
                        "{}: {}",
                        self.lv("Telegram-прокси", "Telegram proxy"),
                        if tg.secret.is_some() {
                            self.lv("настройки + секрет", "settings + secret")
                        } else {
                            self.lv("настройки без секрета", "settings without secret")
                        }
                    ));
                }
                wiz.done_title = self.lv("Профиль сохранён", "Profile saved");
                wiz.done_lines = lines;
                wiz.step = TransferStep::Done;
                wiz.error = None;
                self.notify(
                    NoticeKind::Success,
                    self.lv(
                        &format!("Профиль сохранён: {fname}"),
                        &format!("Profile saved: {fname}"),
                    ),
                );
            }
            Err(e) => {
                wiz.error = Some(self.lv(
                    &format!("Не удалось сохранить профиль: {e}"),
                    &format!("Could not save the profile: {e}"),
                ));
            }
        }
    }

    fn apply_profile_import(
        &mut self,
        ctx: &egui::Context,
        profile: &core::Profile,
    ) -> Result<Vec<String>, String> {
        let ru = self.settings.lang == "ru";
        let now = core::now_string();
        let lang = self.settings.lang.clone();
        let (tg_cur, _) = tgproxy::load_config_values(&lang);
        // 1. Backup of the current state before anything is changed.
        let root = core::profile_backups_root();
        let meta = format!(
            "source: profile import · profile app {} · profile created {}",
            profile.app_version, profile.created_at
        );
        let backup = core::backup_profile_in(
            &root,
            &self.settings.to_portable_ini(),
            &self.env.lists(),
            Some(&tg_cur),
            &meta,
            &now,
        )?;
        core::prune_profile_backups_in(&root, core::PROFILE_BACKUPS_KEEP);
        let backup_name = backup
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut lines: Vec<String> = Vec::new();

        // 2. Settings.
        if !profile.settings.is_empty() {
            let old_theme = self.settings.theme.clone();
            let old_lang = self.settings.lang.clone();
            let old_scale = self.settings.ui_scale;
            let old_tray_notify = self.settings.tray_notifications;
            let old_tg_log = self.settings.tgproxy_log_to_file;
            let n = self
                .settings
                .apply_portable_ini(&core::settings_to_ini(&profile.settings));
            if n > 0 {
                self.save_settings();
                if self.settings.theme != old_theme {
                    apply_theme(ctx, &self.settings.theme);
                }
                if self.settings.lang != old_lang {
                    self.refresh_tray_tip();
                    tray::set_lang(self.settings.lang == "ru");
                }
                if self.settings.ui_scale != old_scale {
                    ctx.set_zoom_factor(self.settings.ui_scale.clamp(100, 150) as f32 / 100.0);
                }
                if self.settings.tray_notifications != old_tray_notify {
                    tray::set_notifications(self.settings.tray_notifications);
                }
                if self.settings.tgproxy_log_to_file != old_tg_log {
                    nativeproxy::set_file_logging(self.settings.tgproxy_log_to_file);
                }
                self.game_mode = self.settings.game_mode;
                self.gf_tcp = self.settings.gf_tcp.clone();
                self.gf_udp = self.settings.gf_udp.clone();
                lines.push(if ru {
                    format!("Настройки применены: ключей — {n}.")
                } else {
                    format!("Settings applied: {n} key(s).")
                });
            } else {
                lines.push(if ru {
                    "Настройки: без изменений.".to_string()
                } else {
                    "Settings: no changes.".to_string()
                });
            }
        }

        // 3. User lists.
        if !profile.lists.entries.is_empty() {
            let mut applied = 0usize;
            for (name, text) in &profile.lists.entries {
                let Some(kind) = core::ProfileLists::kind_of(name) else {
                    continue;
                };
                match crate::lists::save(&self.env.lists(), kind, text, &crate::lists::backup_root())
                {
                    Ok(outcome) => {
                        applied += 1;
                        lines.push(if ru {
                            format!("Список {name}: сохранён ({} байт).", outcome.bytes)
                        } else {
                            format!("List {name}: saved ({} bytes).", outcome.bytes)
                        });
                    }
                    Err(e) => {
                        lines.push(if ru {
                            format!("Список {name}: не применён ({e}).")
                        } else {
                            format!("List {name}: not applied ({e}).")
                        });
                    }
                }
            }
            if applied > 0 {
                self.lists_restart_needed = true;
                self.last_lists_poll = None;
            }
        }

        // 4. Strategy selection (only if the strategy is installed here).
        if let Some(st) = &profile.strategy {
            let installed = self.strategies.iter().find(|s| {
                s.eq_ignore_ascii_case(&st.name)
                    || s.eq_ignore_ascii_case(&format!("{}.bat", st.name))
                    || core::strategy_display_name(s).eq_ignore_ascii_case(&st.name)
            });
            match installed {
                Some(actual) => {
                    self.selected = Some(actual.clone());
                    lines.push(if ru {
                        format!(
                            "Стратегия: выбрана «{}» (режим запуска не меняется).",
                            core::strategy_display_name(actual)
                        )
                    } else {
                        format!(
                            "Strategy: “{}” selected (the run mode is not changed).",
                            core::strategy_display_name(actual)
                        )
                    });
                }
                None => {
                    lines.push(if ru {
                        format!(
                            "Стратегия «{}» не найдена в этой папке zapret — выбор пропущен.",
                            st.name
                        )
                    } else {
                        format!(
                            "Strategy “{}” is not installed in this zapret folder — selection skipped.",
                            st.name
                        )
                    });
                }
            }
        }

        // 5. Telegram proxy settings (never touches zapret files or the service).
        if let Some(t) = &profile.tgproxy {
            match t.to_values_overlay(&tg_cur, t.secret.is_some()) {
                Ok(values) => {
                    let changed = values != tg_cur;
                    if self.tgproxy_save_values(
                        values,
                        "Настройки Telegram-прокси применены из профиля.",
                        "Telegram proxy settings applied from the profile.",
                    ) {
                        self.tgproxy_load_config_form();
                    }
                    let secret_from_profile = t.secret.is_some();
                    lines.push(if changed || secret_from_profile {
                        if ru {
                            if secret_from_profile {
                                "Telegram-прокси: настройки применены; секрет — из профиля."
                                    .to_string()
                            } else {
                                "Telegram-прокси: настройки применены; секрет не изменён."
                                    .to_string()
                            }
                        } else if secret_from_profile {
                            "Telegram proxy: settings applied; secret from the profile.".to_string()
                        } else {
                            "Telegram proxy: settings applied; the secret was not changed."
                                .to_string()
                        }
                    } else if ru {
                        "Telegram-прокси: без изменений.".to_string()
                    } else {
                        "Telegram proxy: no changes.".to_string()
                    });
                }
                Err(_) => {
                    lines.push(if ru {
                        "Telegram-прокси: настройки в профиле некорректны — пропущено.".to_string()
                    } else {
                        "Telegram proxy: the profile settings are invalid — skipped.".to_string()
                    });
                }
            }
        }

        lines.push(if ru {
            format!("Резервная копия: %APPDATA%\\ZapretDeck\\backups\\{backup_name}")
        } else {
            format!("Backup: %APPDATA%\\ZapretDeck\\backups\\{backup_name}")
        });
        lines.push(if ru {
            "Файлы zapret, драйверы и служба не изменялись.".to_string()
        } else {
            "zapret files, drivers and the service were not changed.".to_string()
        });
        Ok(lines)
    }

    fn copy_report(&mut self, wiz: &mut TransferWizard) {
        if wiz.report_text.is_empty() {
            return;
        }
        if tgproxy::copy_to_clipboard(&wiz.report_text) {
            wiz.done_title = self.lv("Отчёт скопирован", "Report copied");
            wiz.done_lines = vec![
                self.lv(
                    &format!(
                        "В буфере обмена: {} строк · {}",
                        wiz.report_lines,
                        format_bytes(wiz.report_bytes)
                    ),
                    &format!(
                        "In the clipboard: {} lines · {}",
                        wiz.report_lines,
                        format_bytes(wiz.report_bytes)
                    ),
                ),
                self.lv(
                    "Вставьте его в issue на GitHub или на форум. Отчёт никуда не отправляется автоматически.",
                    "Paste it into a GitHub issue or the forum. The report is not sent anywhere automatically.",
                ),
            ];
            wiz.step = TransferStep::Done;
            wiz.error = None;
            self.notify(
                NoticeKind::Success,
                self.lv(
                    "Отчёт для поддержки скопирован в буфер обмена.",
                    "Support report copied to the clipboard.",
                ),
            );
        } else {
            wiz.error = Some(self.lv(
                "Не удалось скопировать отчёт в буфер обмена. Попробуйте сохранить его в файл.",
                "Could not copy the report to the clipboard. Try saving it to a file.",
            ));
        }
    }

    fn save_report_to_file(&mut self, wiz: &mut TransferWizard) {
        let name = self.default_file_name("zapretdeck-support", "md");
        let title = self.lv("Сохранить отчёт для поддержки", "Save support report");
        let f1 = self.lv("Markdown (*.md)", "Markdown (*.md)");
        let f2 = self.lv("Все файлы (*.*)", "All files (*.*)");
        let picked = core::file_dialog(
            true,
            &title,
            &[(f1.as_str(), "*.md"), (f2.as_str(), "*.*")],
            "md",
            &name,
            core::desktop_dir().as_deref(),
        );
        let Some(path) = picked else {
            return;
        };
        match core::write_atomic(&path, wiz.report_text.as_bytes()) {
            Ok(()) => {
                let fname = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                wiz.done_title = self.lv("Отчёт сохранён", "Report saved");
                wiz.done_lines = vec![
                    format!("{}: {}", self.lv("Файл", "File"), path.display()),
                    format!(
                        "{}: {} · {} {}",
                        self.lv("Размер", "Size"),
                        format_bytes(wiz.report_bytes),
                        wiz.report_lines,
                        self.lv("строк", "lines")
                    ),
                    self.lv(
                        "Отчёт не отправляется автоматически — приложите его к issue или сообщению на форуме.",
                        "The report is not sent automatically — attach it to an issue or a forum post.",
                    )
                    .to_string(),
                ];
                wiz.step = TransferStep::Done;
                wiz.error = None;
                self.notify(
                    NoticeKind::Success,
                    self.lv(
                        &format!("Отчёт сохранён: {fname}"),
                        &format!("Report saved: {fname}"),
                    ),
                );
            }
            Err(e) => {
                wiz.error = Some(self.lv(
                    &format!("Не удалось сохранить отчёт: {e}"),
                    &format!("Could not save the report: {e}"),
                ));
            }
        }
    }

    /// Overlay for the "Setup and maintenance" wizard. Drawn after the setup
    /// wizard and before modal dialogs.
    pub(super) fn draw_transfer_wizard(&mut self, ctx: &egui::Context) {
        let Some(mut wiz) = self.transfer.take() else {
            return;
        };
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let mut cmd: Option<TransferCmd> = None;
        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("transfer_wizard_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 150),
        );

        let dialog_w = (screen.width() * 0.76).clamp(620.0, 920.0);
        let body_h = (screen.height() - 250.0).clamp(330.0, 560.0);
        let step = wiz.step;

        egui::Area::new(egui::Id::new("transfer_wizard_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("transfer_wizard_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(dialog_w + 40.0);
                egui::Frame::none()
                    .fill(opaque_over(p.bg, p.surface))
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::same(0.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        // ---- Header ------------------------------------
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(20.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(self.lv(
                                                "Настройка и обслуживание",
                                                "Setup and maintenance",
                                            ))
                                            .font(font_semi(TEXT_SECTION))
                                            .color(p.text),
                                        );
                                        let step_txt = if step == TransferStep::Done {
                                            self.lv("Готово", "Done")
                                        } else {
                                            format!(
                                                "{} {} {} 3",
                                                self.l("Шаг", "Step"),
                                                step.index() + 1,
                                                self.l("из", "of")
                                            )
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{step_txt} · {}",
                                                self.lv(
                                                    "локально · можно закрыть без изменений",
                                                    "local · you can close without changes"
                                                )
                                            ))
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.text_secondary),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Min),
                                        |ui| {
                                            if draw_btn(ui, &p, "✕", BtnKind::Normal, true) {
                                                cmd = Some(TransferCmd::Close);
                                            }
                                        },
                                    );
                                });
                            });
                        draw_separator(ui, &p, 0.0, 0.0);

                        // ---- Body: steps (left) + current step (right) --
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(18.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 14.0;
                                    let steps_w = 214.0;
                                    egui::Frame::none()
                                        .fill(alpha_color(p.surface_alt, 190))
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .rounding(Rounding::same(10.0))
                                        .inner_margin(Margin::symmetric(8.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(steps_w);
                                                // Same outer height as the right panel (see
                                                // `set_min_height(body_h - 22.0)` there): inner
                                                // margins are 8 px top and bottom here.
                                                ui.set_min_height((body_h - 16.0).max(120.0));
                                                let steps: [(&str, &str, &str, &str); 4] = [
                                                    (
                                                        "Что сделать?",
                                                        "экспорт, импорт или отчёт",
                                                        "What to do?",
                                                        "export, import or report",
                                                    ),
                                                    (
                                                        "Состав",
                                                        "что включить в файл",
                                                        "Contents",
                                                        "what to include",
                                                    ),
                                                    (
                                                        "Проверка",
                                                        "предпросмотр и сохранение",
                                                        "Review",
                                                        "preview and save",
                                                    ),
                                                    (
                                                        "Готово",
                                                        "файл сохранён или скопирован",
                                                        "Done",
                                                        "saved or copied",
                                                    ),
                                                ];
                                                let cur = step.index();
                                                for (i, (ru_t, ru_s, en_t, en_s)) in
                                                    steps.iter().enumerate()
                                                {
                                                    let is_cur = i == cur;
                                                    let state = if is_cur {
                                                        1
                                                    } else if i < cur {
                                                        0
                                                    } else {
                                                        2
                                                    };
                                                    egui::Frame::none()
                                                        .fill(if is_cur {
                                                            p.accent_soft
                                                        } else {
                                                            Color32::TRANSPARENT
                                                        })
                                                        .stroke(if is_cur {
                                                            Stroke::new(
                                                                1.0_f32,
                                                                alpha_color(p.accent, 110),
                                                            )
                                                        } else {
                                                            Stroke::NONE
                                                        })
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(7.0, 6.0))
                                                        .show(ui, |ui| {
                                                            ui.set_width(steps_w - 14.0);
                                                            ui.horizontal_top(|ui| {
                                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                                paint_step_badge(ui, &p, i, state);
                                                                ui.vertical(|ui| {
                                                                    ui.spacing_mut()
                                                                        .item_spacing
                                                                        .y = 1.0;
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(if ru {
                                                                                *ru_t
                                                                            } else {
                                                                                *en_t
                                                                            })
                                                                            .font(font_semi(
                                                                                TEXT_CAPTION,
                                                                            ))
                                                                            .color(if is_cur {
                                                                                p.text
                                                                            } else {
                                                                                p.text_secondary
                                                                            }),
                                                                        )
                                                                        .wrap(),
                                                                    );
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(if ru {
                                                                                *ru_s
                                                                            } else {
                                                                                *en_s
                                                                            })
                                                                            .font(font_reg(10.5))
                                                                            .color(p.text_secondary),
                                                                        )
                                                                        .wrap(),
                                                                    );
                                                                });
                                                            });
                                                        });
                                                    ui.add_space(3.0);
                                                }
                                            });
                                        });

                                    // Right column: current step.
                                    egui::Frame::none()
                                        .fill(p.surface_alt)
                                        .stroke(Stroke::new(1.0_f32, p.border))
                                        .rounding(Rounding::same(10.0))
                                        .inner_margin(Margin::symmetric(14.0, 11.0))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                let right_w = (dialog_w - 300.0).max(280.0);
                                                ui.set_width(right_w);
                                                // Both columns are exactly `body_h` tall: inner
                                                // margins here are 11 px top and bottom.
                                                ui.set_min_height((body_h - 22.0).max(120.0));
                                                style_floating_scroll(ui, &p);
                                                // Reserve the action row (button ~35 px + spacing).
                                                let btn_row_h = 38.0 + 4.0;
                                                let content_h =
                                                    (body_h - 22.0 - btn_row_h).max(150.0);
                                                egui::ScrollArea::vertical()
                                                    .id_salt(("transfer_scroll", step.index(), action_index(wiz.action)))
                                                    .max_height(content_h)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.set_width(
                                                            (ui.available_width()
                                                                - SCROLL_CONTENT_GUTTER)
                                                                .max(180.0),
                                                        );
                                                        match step {
                                                            TransferStep::Choice => {
                                                                self.transfer_choice_ui(
                                                                    ui, &p, ru, &mut wiz, &mut cmd,
                                                                )
                                                            }
                                                            TransferStep::Compose => {
                                                                self.transfer_compose_ui(
                                                                    ui, &p, ru, &mut wiz, &mut cmd,
                                                                )
                                                            }
                                                            TransferStep::Check => {
                                                                self.transfer_check_ui(
                                                                    ui, &p, ru, &mut wiz, &mut cmd,
                                                                    body_h,
                                                                )
                                                            }
                                                            TransferStep::Done => {
                                                                self.transfer_done_ui(ui, &p, ru, &wiz)
                                                            }
                                                        }
                                                    });
                                                ui.add_space(4.0);
                                                self.transfer_buttons_ui(
                                                    ui, &p, ru, &mut wiz, &mut cmd,
                                                );
                                            });
                                        });
                                });
                            });
                        draw_separator(ui, &p, 0.0, 0.0);
                        // ---- Footer ------------------------------------
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(20.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (rect, _) = ui
                                        .allocate_exact_size(egui::vec2(10.0, 16.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        3.5,
                                        p.success,
                                    );
                                    ui.label(
                                        RichText::new(self.lv(
                                            "Локально · без телеметрии",
                                            "Local · no telemetry",
                                        ))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.success),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(self.lv(
                                            "Операции можно отменить до применения",
                                            "Operations can be cancelled before applying",
                                        ))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                    );
                                });
                            });
                    });
            });

        let closed = esc || matches!(cmd, Some(TransferCmd::Close) | Some(TransferCmd::Finish));
        if let Some(c) = cmd {
            if !closed {
                match c {
                    TransferCmd::Close | TransferCmd::Finish => {}
                    TransferCmd::SelectAction(a) => {
                        wiz.action = Some(a);
                        wiz.error = None;
                    }
                    TransferCmd::Next => match wiz.step {
                        TransferStep::Choice => {
                            if wiz.action.is_some() {
                                wiz.step = TransferStep::Compose;
                                wiz.error = None;
                            }
                        }
                        TransferStep::Compose => {
                            wiz.error = None;
                            match wiz.action {
                                Some(TransferAction::Import) => {
                                    if wiz.import_profile.is_some() {
                                        self.refresh_import_preview(&mut wiz);
                                        wiz.step = TransferStep::Check;
                                    }
                                }
                                Some(TransferAction::Report) => {
                                    self.prepare_transfer_report(&mut wiz);
                                    wiz.step = TransferStep::Check;
                                }
                                Some(TransferAction::Save) => {
                                    wiz.step = TransferStep::Check;
                                }
                                None => {}
                            }
                        }
                        TransferStep::Check | TransferStep::Done => {}
                    },
                    TransferCmd::Back => match wiz.step {
                        TransferStep::Compose => {
                            wiz.step = TransferStep::Choice;
                            wiz.error = None;
                        }
                        TransferStep::Check => {
                            wiz.step = TransferStep::Compose;
                            wiz.error = None;
                        }
                        _ => {}
                    },
                    TransferCmd::PickImportFile => {
                        self.pick_import_profile_file(&mut wiz);
                    }
                    TransferCmd::SaveProfile => {
                        self.save_profile_to_file(&mut wiz);
                    }
                    TransferCmd::ApplyImport => {
                        if let Some(profile) = wiz.import_profile.clone() {
                            match self.apply_profile_import(ctx, &profile) {
                                Ok(lines) => {
                                    wiz.done_title =
                                        self.lv("Импорт применён", "Import applied");
                                    wiz.done_lines = lines;
                                    wiz.step = TransferStep::Done;
                                    wiz.error = None;
                                    self.notify(
                                        NoticeKind::Success,
                                        self.lv(
                                            "Профиль импортирован. Резервная копия сохранена в папке резервных копий.",
                                            "Profile imported. A backup of the previous state was saved.",
                                        ),
                                    );
                                }
                                Err(e) => {
                                    wiz.error = Some(self.lv(
                                        &format!(
                                            "Не удалось создать резервную копию, импорт отменён: {e}"
                                        ),
                                        &format!(
                                            "Could not create the backup, import cancelled: {e}"
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                    TransferCmd::CopyReport => self.copy_report(&mut wiz),
                    TransferCmd::SaveReport => self.save_report_to_file(&mut wiz),
                }
            }
        }
        if !closed {
            self.transfer = Some(wiz);
        }
    }

    fn transfer_choice_ui(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut TransferWizard,
        cmd: &mut Option<TransferCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Что сделать?", "What would you like to do?"))
                .font(font_semi(TEXT_CARD))
                .color(p.text),
        );
        ui.add_space(8.0);
        let options: [(TransferAction, &str, &str, &str, &str, &str); 3] = [
            (
                TransferAction::Save,
                "\u{E74E}",
                "Сохранить профиль",
                "Настройки приложения, пользовательские списки и выбранная стратегия в один JSON-файл. Секреты и пути не включаются по умолчанию.",
                "Save profile",
                "Application settings, user lists and the selected strategy in one JSON file. Secrets and local paths are not included by default.",
            ),
            (
                TransferAction::Import,
                "\u{E898}",
                "Импортировать профиль",
                "Проверка схемы и значений → предпросмотр «что изменится» → резервная копия текущего состояния → применение без перезапуска.",
                "Import profile",
                "Schema and value checks → “what changes” preview → backup of the current state → applied without a restart.",
            ),
            (
                TransferAction::Report,
                "\u{E8C8}",
                "Отчёт для поддержки",
                "Версии, режим обхода, последние строки журналов и DPI-сводка. Имена, пути и секреты заменяются плейсхолдерами.",
                "Support report",
                "Versions, bypass mode, recent log lines and the DPI summary. Names, paths and secrets are replaced with placeholders.",
            ),
        ];
        for (action, icon, ru_t, ru_d, en_t, en_d) in options {
            let selected = wiz.action == Some(action);
            let (title, desc) = if ru { (ru_t, ru_d) } else { (en_t, en_d) };
            let row = egui::Frame::none()
                .fill(if selected {
                    alpha_color(p.accent, 22)
                } else {
                    p.surface
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if selected {
                        p.accent
                    } else {
                        p.border
                    },
                ))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(11.0, 9.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (irect, _) =
                            ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::hover());
                        ui.painter().rect_filled(
                            irect,
                            Rounding::same(8.0),
                            alpha_color(p.accent, if selected { 46 } else { 26 }),
                        );
                        ui.painter().rect_stroke(
                            irect,
                            Rounding::same(8.0),
                            Stroke::new(1.0_f32, alpha_color(p.accent, 110)),
                        );
                        ui.painter().text(
                            irect.center(),
                            egui::Align2::CENTER_CENTER,
                            icon,
                            font_icon(16.0),
                            p.accent,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(title)
                                    .font(font_semi(TEXT_BODY))
                                    .color(p.text),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(desc)
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("›")
                                        .font(font_reg(16.0))
                                        .color(p.text_secondary),
                                );
                            },
                        );
                    });
                })
                .response;
            let resp = ui.interact(
                row.rect,
                ui.id().with(("transfer_choice", action_index(Some(action)))),
                Sense::click(),
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                *cmd = Some(TransferCmd::SelectAction(action));
            }
            ui.add_space(7.0);
        }
        ui.add_space(2.0);
        info_box(
            ui,
            p,
            0,
            self.lv(
                "Безопасно по умолчанию: импорт не трогает файлы zapret, драйверы, службу и Telegram-клиент; отчёт сначала открывается в предпросмотре. Секрет tg-прокси переносится только по отдельному флажку.",
                "Safe by default: importing does not touch zapret files, drivers, the service or the Telegram client; the report is previewed first. The Telegram proxy secret is transferred only when its own checkbox is enabled.",
            ),
        );
    }

    fn transfer_compose_ui(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut TransferWizard,
        cmd: &mut Option<TransferCmd>,
    ) {
        match wiz.action {
            Some(TransferAction::Save) => {
                ui.label(
                    RichText::new(self.lv("Что сохранить в профиль?", "What to include in the profile?"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(3.0);
                draw_muted(
                    ui,
                    p,
                    self.lv(
                        "Отметьте разделы. Пароли, абсолютные пути и история обновлений в профиль не входят.",
                        "Select the sections. Passwords, absolute paths and update history are never included.",
                    ),
                );
                ui.add_space(9.0);
                let lists_count = existing_lists_count(&self.env.lists());
                check_row(
                    ui,
                    p,
                    &mut wiz.inc_settings,
                    self.lv("Настройки приложения", "Application settings"),
                    self.lv(
                        "интерфейс и язык, сторож, DPI-детектор, обновления — без путей и размеров окна",
                        "interface and language, watchdog, DPI detector, updates — without paths and window size",
                    ),
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.inc_lists,
                    self.lv("Пользовательские списки", "User lists"),
                    &self.lv(
                        &format!(
                            "list-general-user.txt, list-exclude-user.txt, ipset-exclude-user.txt · найдено файлов: {lists_count}"
                        ),
                        &format!(
                            "list-general-user.txt, list-exclude-user.txt, ipset-exclude-user.txt · files found: {lists_count}"
                        ),
                    ),
                    false,
                );
                let strategy_now = match (self.current_strategy_display(), self.current_strategy_mode()) {
                    (Some(name), mode) => format!("{name} · {}", mode_label(ru, mode)),
                    (None, _) => self.lv("стратегия не выбрана", "no strategy selected").to_string(),
                };
                check_row(
                    ui,
                    p,
                    &mut wiz.inc_strategy,
                    self.lv("Выбранная стратегия и режим запуска", "Selected strategy and run mode"),
                    &strategy_now,
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.inc_tgproxy,
                    self.lv("Настройки Telegram-прокси", "Telegram proxy settings"),
                    self.lv(
                        "адрес, DC → IP, домены, буфер и пул — без секрета",
                        "address, DC → IP, domains, buffer and pool — without the secret",
                    ),
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.inc_secret,
                    self.lv("Секрет Telegram-прокси", "Telegram proxy secret"),
                    self.lv(
                        "включайте только для доверенного файла: секрет попадёт в JSON открытым текстом",
                        "enable only for a trusted file: the secret will be stored in the JSON in clear text",
                    ),
                    true,
                );
                ui.add_space(3.0);
                info_box(
                    ui,
                    p,
                    0,
                    self.lv(
                        "В профиле: один JSON-файл (schema 1) с отмеченными разделами. Не входят: секрет tg-прокси (если не отмечен), пароли, абсолютные пути, история обновлений, кэши и отчёты.",
                        "In the profile: one JSON file (schema 1) with the selected sections. Not included: the Telegram proxy secret (unless selected), passwords, absolute paths, update history, caches and reports.",
                    ),
                );
            }
            Some(TransferAction::Import) => {
                ui.label(
                    RichText::new(self.lv("Импорт профиля", "Import profile"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(3.0);
                draw_muted(
                    ui,
                    p,
                    self.lv(
                        "Выберите JSON-файл профиля ZapretDeck (schema 1). Файл проверяется сразу; ничего не меняется до нажатия «Применить импорт».",
                        "Choose a ZapretDeck profile JSON file (schema 1). The file is validated immediately; nothing changes until “Apply import” is pressed.",
                    ),
                );
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(9.0))
                    .inner_margin(Margin::symmetric(10.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match (&wiz.import_path, &wiz.import_error, &wiz.import_profile) {
                            (Some(path), _, Some(profile)) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(path.display().to_string())
                                            .font(font_mono(TEXT_CAPTION))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    tag(ui, p, self.lv("Схема 1 поддерживается", "Schema 1 supported"), false);
                                    tag(ui, p, self.lv("Значения проверены", "Values checked"), false);
                                    if profile
                                        .tgproxy
                                        .as_ref()
                                        .and_then(|t| t.secret.as_ref())
                                        .is_some()
                                    {
                                        tag(
                                            ui,
                                            p,
                                            self.lv("секрет в файле", "secret in file"),
                                            true,
                                        );
                                    } else {
                                        tag(
                                            ui,
                                            p,
                                            self.lv("секреты не включены", "no secrets included"),
                                            false,
                                        );
                                    }
                                });
                                ui.add_space(5.0);
                                draw_muted(
                                    ui,
                                    p,
                                    self.lv(
                                        &format!(
                                            "ZapretDeck v{} · создан {} · настроек: {} · списков: {}",
                                            if profile.app_version.is_empty() { "?" } else { &profile.app_version },
                                            if profile.created_at.is_empty() { "—" } else { &profile.created_at },
                                            profile.settings.len(),
                                            profile.lists.entries.len()
                                        ),
                                        &format!(
                                            "ZapretDeck v{} · created {} · settings: {} · lists: {}",
                                            if profile.app_version.is_empty() { "?" } else { &profile.app_version },
                                            if profile.created_at.is_empty() { "—" } else { &profile.created_at },
                                            profile.settings.len(),
                                            profile.lists.entries.len()
                                        ),
                                    ),
                                );
                            }
                            (Some(path), Some(err), _) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(path.display().to_string())
                                            .font(font_mono(TEXT_CAPTION))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(5.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err.as_str())
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.error),
                                    )
                                    .wrap(),
                                );
                            }
                            _ => {
                                draw_muted(
                                    ui,
                                    p,
                                    self.lv("Файл не выбран.", "No file selected."),
                                );
                            }
                        }
                        ui.add_space(9.0);
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Выбрать файл…", "Choose file…"),
                            BtnKind::Normal,
                            true,
                        ) {
                            *cmd = Some(TransferCmd::PickImportFile);
                        }
                    });
                ui.add_space(9.0);
                info_box(
                    ui,
                    p,
                    0,
                    self.lv(
                        "Импорт не изменяет файлы zapret, драйверы, службу Windows и Telegram-клиент. Неизвестные поля и абсолютные пути из файла игнорируются.",
                        "Importing does not change zapret files, drivers, the Windows service or the Telegram client. Unknown fields and absolute paths from the file are ignored.",
                    ),
                );
            }
            Some(TransferAction::Report) => {
                ui.label(
                    RichText::new(self.lv("Что включить в отчёт?", "What to include in the report?"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(3.0);
                draw_muted(
                    ui,
                    p,
                    self.lv(
                        "Версии, окружение, режим обхода и стратегия включаются всегда. Отчёт не отправляется автоматически.",
                        "Versions, environment, bypass mode and strategy are always included. The report is never sent automatically.",
                    ),
                );
                ui.add_space(9.0);
                check_row(
                    ui,
                    p,
                    &mut wiz.rep_logs,
                    self.lv("Журналы · последние 200 строк каждого журнала", "Logs · last 200 lines of each log"),
                    self.lv(
                        "приложение, zapret, Telegram-прокси и DPI-детектор — с заменой путей и секретов",
                        "application, zapret, Telegram proxy and DPI detector — with paths and secrets replaced",
                    ),
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.rep_settings,
                    self.lv("Настройки · без секретов", "Settings · no secrets"),
                    self.lv(
                        "переносимые настройки приложения; пароли и секреты вырезаются",
                        "portable application settings; passwords and secrets are redacted",
                    ),
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.rep_dpi,
                    self.lv("Сводка DPI-детектора", "DPI detector summary"),
                    self.lv(
                        "последний вердикт, время проверки, движок и набор тестов",
                        "last verdict, check time, engine and test set",
                    ),
                    false,
                );
                check_row(
                    ui,
                    p,
                    &mut wiz.rep_components,
                    self.lv("Установленные компоненты", "Installed components"),
                    self.lv(
                        "версии tg-ws-proxy и dpi-detector, режим движка Telegram-прокси",
                        "tg-ws-proxy and dpi-detector versions, Telegram proxy engine mode",
                    ),
                    false,
                );
                ui.add_space(3.0);
                info_box(
                    ui,
                    p,
                    1,
                    self.lv(
                        "В журналах могут оставаться домены и IP-адреса сайтов — отчёт всегда открывается в предпросмотре, а журналы можно отключить до копирования.",
                        "Logs may still contain domains and IP addresses of websites — the report is always previewed first, and logs can be turned off before copying.",
                    ),
                );
            }
            None => {}
        }
    }

    fn transfer_check_ui(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut TransferWizard,
        _cmd: &mut Option<TransferCmd>,
        body_h: f32,
    ) {
        if let Some(err) = &wiz.error {
            egui::Frame::none()
                .fill(alpha_color(p.error, 18))
                .stroke(Stroke::new(1.0_f32, alpha_color(p.error, 110)))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.error),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(7.0);
        }
        match wiz.action {
            Some(TransferAction::Save) => {
                ui.label(
                    RichText::new(self.lv("Проверка профиля", "Profile review"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(7.0);
                let mut count_settings = 0usize;
                if wiz.inc_settings {
                    count_settings = self
                        .settings
                        .to_portable_ini()
                        .lines()
                        .filter(|l| !l.is_empty())
                        .count();
                }
                let lists_count = existing_lists_count(&self.env.lists());
                let strategy_now = match (self.current_strategy_display(), self.current_strategy_mode()) {
                    (Some(name), mode) => format!("{name} · {}", mode_label(ru, mode)),
                    (None, _) => self.lv("не выбрана", "not selected").to_string(),
                };
                section_panel(
                    ui,
                    p,
                    &self.lv("В профиль войдёт", "Included in the profile"),
                    |ui| {
                        let mut row = |on: bool, title: String, detail: String| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(if on { "✓" } else { "—" })
                                        .font(font_semi(TEXT_CAPTION))
                                        .color(if on { p.success } else { p.text_secondary }),
                                );
                                ui.label(
                                    RichText::new(format!("{title}:"))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(if on { p.text } else { p.text_secondary }),
                                );
                                ui.label(
                                    RichText::new(detail)
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                );
                            });
                        };
                        row(
                            wiz.inc_settings,
                            self.lv("Настройки приложения", "Application settings"),
                            self.lv(
                                &format!("ключей: {count_settings}"),
                                &format!("keys: {count_settings}"),
                            ),
                        );
                        row(
                            wiz.inc_lists,
                            self.lv("Пользовательские списки", "User lists"),
                            self.lv(
                                &format!("файлов на диске: {lists_count}"),
                                &format!("files on disk: {lists_count}"),
                            ),
                        );
                        row(
                            wiz.inc_strategy,
                            self.lv("Стратегия", "Strategy"),
                            strategy_now.clone(),
                        );
                        row(
                            wiz.inc_tgproxy,
                            self.lv("Telegram-прокси", "Telegram proxy"),
                            if wiz.inc_secret {
                                self.lv("настройки + секрет", "settings + secret")
                            } else {
                                self.lv("настройки без секрета", "settings without secret")
                            },
                        );
                    },
                );
                section_panel(
                    ui,
                    p,
                    &self.lv("Файл", "File"),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.default_file_name("zapretdeck-profile", "json"))
                                    .font(font_mono(TEXT_CAPTION))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                        ui.label(
                            RichText::new(self.lv(
                                "JSON · schema 1 · абсолютные пути и пароли не включаются",
                                "JSON · schema 1 · absolute paths and passwords are not included",
                            ))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                        );
                    },
                );
                if wiz.inc_secret {
                    info_box(
                        ui,
                        p,
                        1,
                        self.lv(
                            "Секрет Telegram-прокси будет записан в JSON открытым текстом. Передавайте такой файл только доверенным способом.",
                            "The Telegram proxy secret will be written to the JSON in clear text. Share such a file only through a trusted channel.",
                        ),
                    );
                } else {
                    info_box(
                        ui,
                        p,
                        0,
                        self.lv(
                            "Файл сохраняется только по кнопке через диалог Windows. Ничего не отправляется в интернет.",
                            "The file is written only by the button through the Windows dialog. Nothing is sent to the internet.",
                        ),
                    );
                }
            }
            Some(TransferAction::Import) => {
                let Some(pv) = &wiz.preview else {
                    draw_muted(ui, p, self.lv("Предпросмотр недоступен.", "Preview is not available."));
                    return;
                };
                ui.label(
                    RichText::new(self.lv("Предпросмотр импорта", "Import preview"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    tag(ui, p, self.lv("Схема 1 поддерживается", "Schema 1 supported"), false);
                    tag(ui, p, self.lv("Значения проверены", "Values checked"), false);
                    let has_secret = wiz
                        .import_profile
                        .as_ref()
                        .and_then(|pr| pr.tgproxy.as_ref())
                        .and_then(|t| t.secret.as_ref())
                        .is_some();
                    if has_secret {
                        tag(ui, p, self.lv("секрет в файле", "secret in file"), true);
                    } else {
                        tag(ui, p, self.lv("секреты не включены", "no secrets included"), false);
                    }
                });
                ui.add_space(5.0);
                let src = match (&pv.app_version, &pv.created_at) {
                    (v, d) if !v.is_empty() || !d.is_empty() => format!(
                        "{} v{} · {} {}",
                        self.lv("Профиль ZapretDeck", "ZapretDeck profile"),
                        if v.is_empty() { "?" } else { v },
                        self.lv("создан", "created"),
                        if d.is_empty() { "—" } else { d }
                    ),
                    _ => self.lv("Профиль ZapretDeck", "ZapretDeck profile").to_string(),
                };
                draw_muted(ui, p, src);
                ui.add_space(8.0);

                // Settings diff.
                section_panel(
                    ui,
                    p,
                    &self.lv("Настройки приложения", "Application settings"),
                    |ui| {
                        if pv.settings_diff.is_empty() {
                            draw_muted(ui, p, self.lv("без изменений", "no changes"));
                        } else {
                            for (key, old, new) in pv.settings_diff.iter().take(10) {
                                diff_row(
                                    ui,
                                    p,
                                    &setting_label(ru, key),
                                    &setting_value(ru, key, old),
                                    &setting_value(ru, key, new),
                                );
                            }
                            if pv.settings_diff.len() > 10 {
                                draw_muted(
                                    ui,
                                    p,
                                    self.lv(
                                        &format!(
                                            "…и ещё изменений: {}",
                                            pv.settings_diff.len() - 10
                                        ),
                                        &format!(
                                            "…and {} more change(s)",
                                            pv.settings_diff.len() - 10
                                        ),
                                    ),
                                );
                            }
                        }
                    },
                );

                // User lists.
                section_panel(
                    ui,
                    p,
                    &self.lv("Пользовательские списки", "User lists"),
                    |ui| {
                        if pv.lists.is_empty() {
                            draw_muted(ui, p, self.lv("в профиле нет списков", "no lists in the profile"));
                        }
                        for l in &pv.lists {
                            match l.change {
                                core::ListChange::Same => {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} — {}",
                                            l.name,
                                            self.lv("без изменений", "no changes")
                                        ))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                    );
                                }
                                core::ListChange::Update => diff_row(
                                    ui,
                                    p,
                                    &l.name,
                                    &entries_label(ru, l.old_entries),
                                    &entries_label(ru, l.new_entries),
                                ),
                                core::ListChange::Create => diff_row(
                                    ui,
                                    p,
                                    &l.name,
                                    &self.lv("нет файла", "no file"),
                                    &format!(
                                        "{} · {}",
                                        self.lv("создать", "create"),
                                        entries_label(ru, l.new_entries)
                                    ),
                                ),
                            }
                        }
                    },
                );

                // Strategy and run mode.
                section_panel(
                    ui,
                    p,
                    &self.lv("Стратегия и режим запуска", "Strategy and run mode"),
                    |ui| {
                        match &pv.strategy {
                            None => {
                                draw_muted(
                                    ui,
                                    p,
                                    self.lv("в профиле нет стратегии", "no strategy in the profile"),
                                );
                            }
                            Some(st) => {
                                diff_row(
                                    ui,
                                    p,
                                    self.lv("Стратегия", "Strategy"),
                                    st.old.as_deref().unwrap_or("—"),
                                    &st.new,
                                );
                                ui.label(
                                    RichText::new(self.lv(
                                        &format!(
                                            "Режим запуска в профиле: {} — импорт не устанавливает службу и не запускает обход.",
                                            mode_label(ru, &st.new_mode)
                                        ),
                                        &format!(
                                            "Run mode in the profile: {} — importing does not install the service or start the bypass.",
                                            mode_label(ru, &st.new_mode)
                                        ),
                                    ))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                                );
                                if !st.installed {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(self.lv(
                                                "Такой стратегии нет в этой папке zapret — выбор стратегии будет пропущен.",
                                                "This strategy is not installed in this zapret folder — the selection will be skipped.",
                                            ))
                                            .font(font_reg(TEXT_CAPTION))
                                            .color(p.warning),
                                        )
                                        .wrap(),
                                    );
                                }
                            }
                        }
                    },
                );

                // Telegram proxy.
                section_panel(
                    ui,
                    p,
                    &self.lv("Настройки Telegram-прокси", "Telegram proxy settings"),
                    |ui| {
                        if wiz
                            .import_profile
                            .as_ref()
                            .and_then(|pr| pr.tgproxy.as_ref())
                            .is_none()
                        {
                            draw_muted(
                                ui,
                                p,
                                self.lv(
                                    "в профиле нет настроек Telegram-прокси",
                                    "no Telegram proxy settings in the profile",
                                ),
                            );
                        } else if pv.tgproxy_changes.is_empty() {
                            draw_muted(ui, p, self.lv("без изменений", "no changes"));
                        } else {
                            for (label, old, new) in &pv.tgproxy_changes {
                                diff_row(ui, p, label, old, new);
                            }
                        }
                    },
                );

                if !pv.warnings.is_empty() {
                    for w in &pv.warnings {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new("!")
                                    .font(font_semi(TEXT_CAPTION))
                                    .color(p.warning),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(w.as_str())
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.warning),
                                )
                                .wrap(),
                            );
                        });
                    }
                    ui.add_space(4.0);
                }
                info_box(
                    ui,
                    p,
                    0,
                    self.lv(
                        "Перед применением текущие настройки и списки сохраняются в %APPDATA%\\ZapretDeck\\backups\\profile-<дата>. Импорт применяет значения сразу, без перезапуска; пароли, абсолютные пути и неизвестные поля из файла игнорируются.",
                        "Before applying, the current settings and lists are saved to %APPDATA%\\ZapretDeck\\backups\\profile-<date>. The import applies values immediately without a restart; passwords, absolute paths and unknown fields from the file are ignored.",
                    ),
                );
            }
            Some(TransferAction::Report) => {
                ui.label(
                    RichText::new(self.lv(
                        "Предпросмотр отчёта для поддержки",
                        "Support report preview",
                    ))
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
                );
                ui.add_space(4.0);
                let mut meta = format!(
                    "{} · {} {}",
                    format_bytes(wiz.report_bytes),
                    wiz.report_lines,
                    self.lv("строк", "lines")
                );
                meta.push_str(&format!(
                    " · {} · {}",
                    self.lv("пути и имя ПК скрыты", "paths and PC name hidden"),
                    if wiz.report_redacted > 0 {
                        self.lv(
                            &format!("секретов вырезано: {}", wiz.report_redacted),
                            &format!("secrets redacted: {}", wiz.report_redacted),
                        )
                    } else {
                        self.lv("секреты вырезаны", "secrets redacted")
                    }
                ));
                if wiz.report_net {
                    meta.push_str(&format!(" · {}", self.lv("домены/IP остаются", "domains/IP remain")));
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(meta)
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                // Own scroll area for the long Markdown preview; the height
                // leaves room for the meta line and the info banner below so
                // the step fits without an outer scrollbar.
                let preview_h = (body_h - 215.0).max(110.0);
                egui::Frame::none()
                    .fill(p.console_bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(9.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        style_floating_scroll(ui, p);
                        egui::ScrollArea::vertical()
                            .id_salt("transfer_report_preview")
                            .max_height(preview_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(
                                    (ui.available_width() - SCROLL_CONTENT_GUTTER).max(160.0),
                                );
                                ui.add(
                                    egui::TextEdit::multiline(&mut wiz.report_text)
                                        .frame(false)
                                        .interactive(false)
                                        .text_color(p.console_text)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(16)
                                        .font(font_mono(11.0)),
                                );
                            });
                    });
                ui.add_space(7.0);
                if wiz.report_net {
                    info_box(
                        ui,
                        p,
                        1,
                        self.lv(
                            "Проверьте перед копированием: в журналах могут оставаться домены и IP-адреса сайтов. Отчёт не отправляется автоматически — только копируется в буфер или сохраняется в файл.",
                            "Check before copying: logs may still contain domains and IP addresses of websites. The report is never sent automatically — it is only copied to the clipboard or saved to a file.",
                        ),
                    );
                } else {
                    info_box(
                        ui,
                        p,
                        2,
                        self.lv(
                            "Домены и IP-адреса сайтов в отчёте не найдены. Отчёт не отправляется автоматически — только копируется в буфер или сохраняется в файл.",
                            "No website domains or IP addresses were found in the report. The report is never sent automatically — it is only copied to the clipboard or saved to a file.",
                        ),
                    );
                }
            }
            None => {}
        }
    }

    fn transfer_done_ui(&self, ui: &mut egui::Ui, p: &Palette, _ru: bool, wiz: &TransferWizard) {
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(46.0, 46.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 22.0, alpha_color(p.success, 40));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "\u{E73E}",
                font_icon(20.0),
                p.success,
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(wiz.done_title.as_str())
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
            );
            ui.add_space(8.0);
        });
        ui.add_space(4.0);
        egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(11.0, 9.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for line in &wiz.done_lines {
                    ui.add(
                        egui::Label::new(
                            RichText::new(line.as_str())
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(2.0);
                }
            });
    }

    fn transfer_buttons_ui(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        _ru: bool,
        wiz: &mut TransferWizard,
        cmd: &mut Option<TransferCmd>,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            match wiz.step {
                TransferStep::Choice => {
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Отмена", "Cancel"),
                        BtnKind::Normal,
                        true,
                    ) {
                        *cmd = Some(TransferCmd::Close);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Далее", "Next"),
                            BtnKind::Primary,
                            wiz.action.is_some(),
                        ) {
                            *cmd = Some(TransferCmd::Next);
                        }
                    });
                }
                TransferStep::Compose => {
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Назад", "Back"),
                        BtnKind::Normal,
                        true,
                    ) {
                        *cmd = Some(TransferCmd::Back);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_next = match wiz.action {
                            Some(TransferAction::Import) => wiz.import_profile.is_some(),
                            _ => wiz.action.is_some(),
                        };
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Далее", "Next"),
                            BtnKind::Primary,
                            can_next,
                        ) {
                            *cmd = Some(TransferCmd::Next);
                        }
                    });
                }
                TransferStep::Check => {
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Назад", "Back"),
                        BtnKind::Normal,
                        true,
                    ) {
                        *cmd = Some(TransferCmd::Back);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match wiz.action {
                            Some(TransferAction::Save) => {
                                if draw_btn(
                                    ui,
                                    p,
                                    &self.lv("Сохранить профиль…", "Save profile…"),
                                    BtnKind::Primary,
                                    true,
                                ) {
                                    *cmd = Some(TransferCmd::SaveProfile);
                                }
                            }
                            Some(TransferAction::Import) => {
                                if draw_btn(
                                    ui,
                                    p,
                                    &self.lv("Применить импорт", "Apply import"),
                                    BtnKind::Primary,
                                    wiz.import_profile.is_some(),
                                ) {
                                    *cmd = Some(TransferCmd::ApplyImport);
                                }
                            }
                            Some(TransferAction::Report) => {
                                if draw_btn(
                                    ui,
                                    p,
                                    &self.lv("Скопировать отчёт", "Copy report"),
                                    BtnKind::Primary,
                                    !wiz.report_text.is_empty(),
                                ) {
                                    *cmd = Some(TransferCmd::CopyReport);
                                }
                                ui.add_space(2.0);
                                if draw_btn(
                                    ui,
                                    p,
                                    &self.lv("Сохранить .md…", "Save .md…"),
                                    BtnKind::Normal,
                                    !wiz.report_text.is_empty(),
                                ) {
                                    *cmd = Some(TransferCmd::SaveReport);
                                }
                            }
                            None => {}
                        }
                    });
                }
                TransferStep::Done => {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Готово", "Done"),
                            BtnKind::Primary,
                            true,
                        ) {
                            *cmd = Some(TransferCmd::Finish);
                        }
                    });
                }
            }
        });
    }
}

fn action_index(a: Option<TransferAction>) -> usize {
    match a {
        Some(TransferAction::Save) => 0,
        Some(TransferAction::Import) => 1,
        Some(TransferAction::Report) => 2,
        None => 3,
    }
}

/// Persisted log tail when present, otherwise the last lines of the
/// in-memory buffer of the current session.
fn merge_report_log(disk: Vec<String>, mem: Vec<String>) -> Vec<String> {
    if !disk.is_empty() {
        return disk;
    }
    let skip = mem.len().saturating_sub(core::REPORT_LOG_LINES);
    mem[skip..].to_vec()
}

fn format_bytes(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_report_log_prefers_disk_and_falls_back_to_memory() {
        assert_eq!(
            merge_report_log(vec!["disk".into()], vec!["mem".into()]),
            vec!["disk".to_string()]
        );
        assert_eq!(
            merge_report_log(vec![], vec!["m1".into(), "m2".into()]),
            vec!["m1".to_string(), "m2".to_string()]
        );
        assert!(merge_report_log(vec![], vec![]).is_empty());
        let mem: Vec<String> = (0..250).map(|i| i.to_string()).collect();
        let out = merge_report_log(vec![], mem);
        assert_eq!(out.len(), core::REPORT_LOG_LINES);
        assert_eq!(out[0], "50");
        assert_eq!(out[out.len() - 1], "249");
    }

    #[test]
    fn entries_label_pluralizes_russian() {
        assert_eq!(entries_label(true, 1), "1 строка");
        assert_eq!(entries_label(true, 2), "2 строки");
        assert_eq!(entries_label(true, 5), "5 строк");
        assert_eq!(entries_label(true, 11), "11 строк");
        assert_eq!(entries_label(true, 12), "12 строк");
        assert_eq!(entries_label(true, 21), "21 строка");
        assert_eq!(entries_label(true, 22), "22 строки");
        assert_eq!(entries_label(false, 1), "1 entry");
        assert_eq!(entries_label(false, 3), "3 entries");
    }
}