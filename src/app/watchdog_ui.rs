//! Connection watchdog page (2.2): monitoring card, check targets, settings,
//! add/edit target dialog and the detailed monitoring modal.
//!
//! The page is a top-level sidebar item right under "Главное". All strings
//! are localized (RU/EN); history and targets come from shared background
//! state and are cached until their generation changes.

use super::*;
use crate::core;
use eframe::egui;
use egui::{Align, Color32, Layout, Margin, RichText, Rounding, Sense, Stroke};

#[derive(Clone, Debug)]
pub(super) struct WatchdogDetailState {
    pub tab: u8, // 0 overview, 1 checks, 2 incidents
    pub period: core::Period,
    pub filter: u8, // 0 all, 1 failures, 2 actions
    pub selected_check: Option<usize>,
    /// Overview availability view: 0 = heatmap (default), 1 = selected lines.
    pub view: u8,
    /// Heatmap: selected target host for the single-target latency chart.
    pub selected_target: Option<String>,
    /// Heatmap filter: 0 = all enabled targets, 1 = problem targets only.
    pub heat_filter: u8,
    pub heat_search: String,
    /// Lines view: selected target hosts (max 8; the gateway is always drawn).
    pub line_selected: Vec<String>,
    pub line_search: String,
    pub line_ready: bool,
}

impl Default for WatchdogDetailState {
    fn default() -> Self {
        Self {
            tab: 0,
            period: core::Period::Day,
            filter: 0,
            selected_check: None,
            view: 0,
            selected_target: None,
            heat_filter: 0,
            heat_search: String::new(),
            line_selected: Vec::new(),
            line_search: String::new(),
            line_ready: false,
        }
    }
}

/// State of the "Свой…" success-rule constructor dialog.
#[derive(Clone, Debug)]
pub(super) struct WatchdogRuleDialogState {
    pub internet: String,
    pub required: Vec<String>,
    pub optional: String,
    pub internet_down: String,
}

impl WatchdogRuleDialogState {
    pub(super) fn from_rule(rule: &core::SuccessRule) -> Self {
        Self {
            internet: if rule.internet == core::INTERNET_ALL {
                core::INTERNET_ALL.into()
            } else {
                core::INTERNET_ANY.into()
            },
            required: rule.required.clone(),
            optional: rule.optional.clone(),
            internet_down: if rule.internet_down == core::OFFLINE_FAILURE {
                core::OFFLINE_FAILURE.into()
            } else {
                core::OFFLINE_PAUSE.into()
            },
        }
    }
    fn current(&self) -> core::SuccessRule {
        core::SuccessRule::custom(
            &self.internet,
            self.required.clone(),
            &self.optional,
            &self.internet_down,
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct WatchdogTargetDialogState {
    pub edit_id: Option<String>,
    pub name: String,
    pub url: String,
    pub group: core::TargetGroup,
    pub error_code: Option<String>,
    pub checking: bool,
    pub check_result: Option<Result<u32, String>>,
}

impl WatchdogTargetDialogState {
    pub(super) fn new_add() -> Self {
        Self {
            edit_id: None,
            name: String::new(),
            url: String::new(),
            group: core::TargetGroup::Service,
            error_code: None,
            checking: false,
            check_result: None,
        }
    }
    pub(super) fn new_edit(t: &core::TargetDef) -> Self {
        Self {
            edit_id: Some(t.id.clone()),
            name: t.name.clone(),
            url: t.url.clone(),
            group: t.group,
            error_code: None,
            checking: false,
            check_result: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WdModalAction {
    None,
    Close,
    OpenLog,
}

enum TargetUiAction {
    Add,
    Edit(core::TargetDef),
    Delete(String),
    Toggle(String),
    Reset,
}

enum TargetDialogAction {
    None,
    Close,
    Check,
    Save,
}

enum RuleDialogAction {
    None,
    Close,
    Save,
}

// ===================== helpers =====================

fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

// ===================== success rule helpers =====================

fn is_required_target(rule: &core::SuccessRule, t: &core::TargetDef) -> bool {
    t.group == core::TargetGroup::Service && rule.is_required(&t.id)
}

fn rule_mode_label(ru: bool, mode: &str) -> &'static str {
    match mode {
        core::RULE_SOFT => {
            if ru {
                "Мягкий — большинство сервисов"
            } else {
                "Soft — majority of services"
            }
        }
        core::RULE_CUSTOM => {
            if ru {
                "Свой…"
            } else {
                "Custom…"
            }
        }
        _ => {
            if ru {
                "Строгий (рекомендуется)"
            } else {
                "Strict (recommended)"
            }
        }
    }
}

/// One-line rule summary for the "Правило успеха" card and dialogs:
/// "Шлюз (ARP) · Интернет: ≥ 1 из 2 · Обязательно: YouTube, Discord ·
/// Дополнительно (замечание): большинство (≥ 2 из 3)".
fn rule_summary_text(ru: bool, rule: &core::SuccessRule, targets: &[core::TargetDef]) -> String {
    let tot = core::rule_totals(targets, rule);
    let mut parts: Vec<String> = Vec::new();
    parts.push(if ru {
        "Шлюз (ARP)".to_string()
    } else {
        "Gateway (ARP)".to_string()
    });
    if tot.internet.total > 0 {
        parts.push(if rule.internet == core::INTERNET_ALL {
            if ru {
                format!("Интернет: все {}", tot.internet.total)
            } else {
                format!("Internet: all {}", tot.internet.total)
            }
        } else if ru {
            format!("Интернет: ≥ 1 из {}", tot.internet.total)
        } else {
            format!("Internet: ≥ 1 of {}", tot.internet.total)
        });
    }
    if rule.is_soft() {
        if tot.optional.total > 0 {
            parts.push(if ru {
                format!(
                    "Сервисы обхода: большинство (≥ {} из {})",
                    tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    "Bypass services: majority (≥ {} of {})",
                    tot.optional.need, tot.optional.total
                )
            });
        }
        return parts.join(" · ");
    }
    let req: Vec<String> = targets
        .iter()
        .filter(|t| is_required_target(rule, t))
        .map(|t| t.name.clone())
        .collect();
    if !req.is_empty() {
        parts.push(if ru {
            format!("Обязательно: {}", req.join(", "))
        } else {
            format!("Required: {}", req.join(", "))
        });
    }
    if tot.optional.total > 0 {
        match rule.optional.as_str() {
            core::OPTIONAL_IGNORE => {}
            core::OPTIONAL_ANY => parts.push(if ru {
                format!(
                    "Дополнительно (замечание): хотя бы один из {}",
                    tot.optional.total
                )
            } else {
                format!(
                    "Optional (warning): at least one of {}",
                    tot.optional.total
                )
            }),
            _ => parts.push(if ru {
                format!(
                    "Дополнительно (замечание): большинство (≥ {} из {})",
                    tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    "Optional (warning): majority (≥ {} of {})",
                    tot.optional.need, tot.optional.total
                )
            }),
        }
    }
    parts.join(" · ")
}

/// Formula text for the rule constructor footer preview.
fn rule_formula_text(ru: bool, rule: &core::SuccessRule, targets: &[core::TargetDef]) -> String {
    let base_names: Vec<&str> = targets
        .iter()
        .filter(|t| t.group == core::TargetGroup::Base && t.enabled)
        .map(|t| t.name.as_str())
        .collect();
    let internet_expr = match base_names.len() {
        0 => {
            if ru {
                "интернет (нет базовых целей)".to_string()
            } else {
                "internet (no base targets)".to_string()
            }
        }
        1 => base_names[0].to_string(),
        _ => {
            let joiner = if ru { " И " } else { " AND " };
            let joiner2 = if ru { " ИЛИ " } else { " OR " };
            if rule.internet == core::INTERNET_ALL {
                format!("({})", base_names.join(joiner))
            } else {
                format!("({})", base_names.join(joiner2))
            }
        }
    };
    let tot = core::rule_totals(targets, rule);
    let mut head = if ru {
        format!("успех = шлюз (ARP) И {internet_expr}")
    } else {
        format!("success = gateway (ARP) AND {internet_expr}")
    };
    if rule.is_soft() {
        if tot.optional.total > 0 {
            head.push_str(&if ru {
                format!(
                    " И сервисы обхода: ≥ {} из {}",
                    tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    " AND bypass services: ≥ {} of {}",
                    tot.optional.need, tot.optional.total
                )
            });
        }
        return if ru {
            format!("Итог правила: {head}.")
        } else {
            format!("Rule result: {head}.")
        };
    }
    let req: Vec<&str> = targets
        .iter()
        .filter(|t| is_required_target(rule, t))
        .map(|t| t.name.as_str())
        .collect();
    for name in req {
        head.push_str(&if ru {
            format!(" И {name}")
        } else {
            format!(" AND {name}")
        });
    }
    let mut tail = String::new();
    if tot.optional.total > 0 {
        match rule.optional.as_str() {
            core::OPTIONAL_IGNORE => tail.push_str(if ru {
                " Дополнительные сервисы не учитываются."
            } else {
                " Optional services are ignored."
            }),
            core::OPTIONAL_ANY => tail.push_str(&if ru {
                format!(
                    " Замечание — если ни один из дополнительных ({} целей) не ответил.",
                    tot.optional.total
                )
            } else {
                format!(
                    " Warning — if none of the {} optional targets answered.",
                    tot.optional.total
                )
            }),
            _ => tail.push_str(&if ru {
                format!(
                    " Замечание — если дополнительные ({}) ответили меньше {} из {}.",
                    tot.optional.total, tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    " Warning — if fewer than {} of {} optional targets answered.",
                    tot.optional.need, tot.optional.total
                )
            }),
        }
    }
    tail.push_str(if rule.pauses_when_offline() {
        if ru {
            " При недоступном интернете (шлюз или базовая цель) обход не перезапускается."
        } else {
            " When the internet is unavailable (gateway or a base target), the bypass is not restarted."
        }
    } else if ru {
        " Недоступный интернет считается сбоем обхода."
    } else {
        " An unavailable internet counts as a bypass failure."
    });
    if ru {
        format!("Итог правила: {head}.{tail}")
    } else {
        format!("Rule result: {head}.{tail}")
    }
}

fn hms(ts: u64) -> String {
    if ts == 0 {
        return "—".to_string();
    }
    let (_, _, _, h, m, s) = core::local_time_from_unix(ts);
    format!("{h:02}:{m:02}:{s:02}")
}

fn hm(ts: u64) -> String {
    if ts == 0 {
        return "—".to_string();
    }
    let (_, _, _, h, m, _) = core::local_time_from_unix(ts);
    format!("{h:02}:{m:02}")
}

fn date_hm(ts: u64) -> String {
    if ts == 0 {
        return "—".to_string();
    }
    let (_, mo, d, h, m, _) = core::local_time_from_unix(ts);
    format!("{d:02}.{mo:02} {h:02}:{m:02}")
}

fn duration_text(ru: bool, secs: u64) -> String {
    if secs < 60 {
        if ru {
            format!("{secs} с")
        } else {
            format!("{secs}s")
        }
    } else if secs < 3600 {
        let m = secs / 60;
        if ru {
            format!("{m} мин")
        } else {
            format!("{m} min")
        }
    } else {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if ru {
            if m > 0 {
                format!("{h} ч {m} мин")
            } else {
                format!("{h} ч")
            }
        } else if m > 0 {
            format!("{h}h {m}m")
        } else {
            format!("{h}h")
        }
    }
}

fn ago_text(ru: bool, now: u64, ts: u64) -> String {
    if ts == 0 {
        return if ru {
            "ещё не было".into()
        } else {
            "none yet".into()
        };
    }
    let secs = now.saturating_sub(ts);
    if secs < 5 {
        if ru {
            "только что".into()
        } else {
            "just now".into()
        }
    } else if secs < 60 {
        if ru {
            format!("{secs} с назад")
        } else {
            format!("{secs}s ago")
        }
    } else if ru {
        format!("{} назад", duration_text(true, secs))
    } else {
        format!("{} ago", duration_text(false, secs))
    }
}

fn ms_text(ru: bool, ms: Option<u32>) -> String {
    match ms {
        Some(v) if ru => format!("{v} мс"),
        Some(v) => format!("{v} ms"),
        None => "—".to_string(),
    }
}

fn number_ru(text: &str, ru: bool) -> String {
    if ru {
        text.replace('.', ",")
    } else {
        text.to_string()
    }
}

/// Fixed palette for per-target chart lines (readable on dark and light).
fn target_color(idx: usize) -> Color32 {
    match idx % 8 {
        0 => Color32::from_rgb(0x4F, 0x8B, 0xD6),
        1 => Color32::from_rgb(0x2E, 0x9D, 0x6A),
        2 => Color32::from_rgb(0xD9, 0x82, 0x2B),
        3 => Color32::from_rgb(0x8C, 0x6F, 0xE0),
        4 => Color32::from_rgb(0x26, 0x96, 0xB0),
        5 => Color32::from_rgb(0xD6, 0x5C, 0x8C),
        6 => Color32::from_rgb(0x8A, 0x9F, 0x2E),
        _ => Color32::from_rgb(0xD0, 0x56, 0x56),
    }
}

fn gateway_color() -> Color32 {
    Color32::from_rgb(0x80, 0x90, 0xA8)
}

fn action_code_text(ru: bool, code: &str) -> String {
    let l = |r: &str, e: &str| {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    match code {
        "" => "—".to_string(),
        "degraded" => l("деградация: 3 неудачи подряд", "degraded: 3 failures in a row"),
        "gateway" => l("шлюз недоступен", "gateway unreachable"),
        "pause" => l("пауза 30 мин", "paused for 30 min"),
        "limit" => l("лимит 3 инцидента в час · пауза", "limit 3 incidents/hour · paused"),
        "reselect" => l("запуск подбора стратегии", "strategy reselect started"),
        "recovered" => l("восстановлено", "recovered"),
        other => {
            if let Some(rest) = other.strip_prefix("restart ") {
                let n = rest.split('/').next().unwrap_or(rest);
                l(
                    &format!("перезапуск {rest} (попытка {n})"),
                    &format!("restart {rest} (attempt {n})"),
                )
            } else {
                other.to_string()
            }
        }
    }
}

fn incident_kind_text(ru: bool, kind: &str) -> String {
    let l = |r: &str, e: &str| {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    match kind {
        "bypass_stopped" => l("Обход остановился", "Bypass stopped"),
        "gateway_down" => l(
            "Шлюз недоступен — проблема не в обходе",
            "Gateway unreachable — outside the bypass",
        ),
        _ => l(
            "Сервисы недоступны при работающем обходе",
            "Services unreachable while the bypass is running",
        ),
    }
}

fn incident_result_text(ru: bool, result: &str) -> String {
    let l = |r: &str, e: &str| {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    match result {
        "recovered" => l("восстановлено", "recovered"),
        "paused" => l("пауза", "paused"),
        "out_of_scope" => l("вне обхода", "outside bypass"),
        "cancelled" => l("отменено", "cancelled"),
        _ => result.to_string(),
    }
}

fn result_color(result: &str, p: &Palette) -> Color32 {
    match result {
        "recovered" => p.success,
        "paused" => p.error,
        "out_of_scope" => p.warning,
        _ => p.text_secondary,
    }
}

fn pause_reason_text(ru: bool, reason: core::PauseReason) -> String {
    let l = |r: &str, e: &str| {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    match reason {
        core::PauseReason::NoRecovery => l("связь не восстановлена", "connection not recovered"),
        core::PauseReason::ReselectFailed => {
            l("подбор стратегии не помог", "strategy reselect did not help")
        }
        core::PauseReason::NetworkDown => l("нет сети (шлюз недоступен)", "no network (gateway unreachable)"),
        core::PauseReason::Limit => l("лимит 3 инцидента в час", "limit of 3 incidents per hour"),
    }
}

fn target_input_error_text(ru: bool, code: &str) -> String {
    let l = |r: &str, e: &str| {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    match code {
        "empty_name" => l("Введите название цели.", "Enter a target name."),
        "name_too_long" => l(
            "Название слишком длинное (до 48 символов).",
            "The name is too long (up to 48 characters).",
        ),
        "empty_url" => l("Введите адрес https://…", "Enter an https:// address."),
        "not_https" => l(
            "Нужен адрес https://… — HTTP не поддерживается. Например: https://example.com/",
            "An https:// address is required — HTTP is not supported. For example: https://example.com/",
        ),
        "bad_host" => l(
            "Некорректный адрес. Укажите домен без пробелов, например https://example.com/",
            "Invalid address. Enter a host without spaces, for example https://example.com/",
        ),
        "url_too_long" => l("Слишком длинный адрес (до 512 символов).", "The address is too long (up to 512 characters)."),
        "duplicate_url" => l("Эта цель уже есть в списке.", "This target is already in the list."),
        "limit_reached" => l(
            "Достигнут лимит: не более 50 целей (5 встроенных + 45 своих).",
            "Limit reached: at most 50 targets (5 built-in + 45 custom).",
        ),
        _ => l("Проверьте поля.", "Check the fields."),
    }
}

fn target_check_text(ru: bool, res: &Result<u32, String>) -> (String, bool) {
    match res {
        Ok(ms) => (
            if ru {
                format!("Адрес отвечает · {ms} мс")
            } else {
                format!("Address answered · {ms} ms")
            },
            true,
        ),
        Err(e) => {
            let code = e.strip_prefix("http:").unwrap_or(e);
            let msg = if let Some(code) = e.strip_prefix("http:") {
                if ru {
                    format!("Адрес ответил ошибкой HTTP {code}")
                } else {
                    format!("The address returned HTTP {code}")
                }
            } else if code == "network" {
                if ru {
                    "Нет ответа: сеть недоступна или истёк таймаут 4 с".to_string()
                } else {
                    "No response: network error or 4 s timeout".to_string()
                }
            } else if ru {
                "Не удалось проверить адрес".to_string()
            } else {
                "Could not check the address".to_string()
            };
            (msg, false)
        }
    }
}

/// Fits a single-line string into `max_w`, adding an ellipsis when needed.
fn fit_text(ui: &egui::Ui, text: &str, font: egui::FontId, max_w: f32) -> String {
    let max_w = max_w.max(8.0);
    let full_w = ui
        .fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x);
    if full_w <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let cand: String = chars[..mid].iter().collect::<String>() + "…";
        let w = ui
            .fonts(|f| f.layout_no_wrap(cand, font.clone(), Color32::WHITE).size().x);
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn line_galley(
    ui: &egui::Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, color))
}

fn paint_text_clipped(
    painter: &egui::Painter,
    ui: &egui::Ui,
    rect: egui::Rect,
    text: &str,
    font: egui::FontId,
    color: Color32,
    align: egui::Align2,
) {
    let max_w = (rect.width() - 4.0).max(8.0);
    let fitted = fit_text(ui, text, font.clone(), max_w);
    let gal = line_galley(ui, &fitted, font, color);
    let size = gal.size();
    // `Painter::galley` takes the top-left corner of the galley; align it
    // explicitly inside the cell so right/centre aligned text is not clipped.
    let pos = match align {
        egui::Align2::RIGHT_CENTER => egui::pos2(
            rect.right() - 2.0 - size.x,
            rect.center().y - size.y * 0.5,
        ),
        egui::Align2::CENTER_CENTER => egui::pos2(
            rect.center().x - size.x * 0.5,
            rect.center().y - size.y * 0.5,
        ),
        _ => egui::pos2(rect.left() + 2.0, rect.center().y - size.y * 0.5),
    };
    painter.with_clip_rect(rect).galley(pos, gal, color);
}

/// Height of a standard app button (same formula as `draw_button_impl`), so
/// search fields and combo rows can be aligned with buttons on the same row.
fn wd_control_height(ui: &egui::Ui) -> f32 {
    let gal = ui.fonts(|f| {
        f.layout_no_wrap("Ag".to_owned(), font_reg(TEXT_BODY), Color32::WHITE)
    });
    (gal.size().y + 16.0).max(33.0)
}

/// Search field with a magnifier icon on the right (the same look as the
/// strategies page search). The field is allocated at the button height and
/// painted manually, so in a row it sits exactly on the buttons' level (a
/// `Frame` inside `ui.horizontal` is shifted a few pixels down). When the
/// field has text, the magnifier turns into a clear cross.
fn draw_wd_search(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut String,
    width: f32,
    hint: &str,
    clear_tip: &str,
) -> egui::Response {
    let h = wd_control_height(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(8.0), p.surface);
    ui.painter().rect_stroke(
        rect,
        Rounding::same(8.0),
        Stroke::new(1.0_f32, p.border),
    );
    let pad = 10.0;
    let icon_w = 24.0;
    let edit_w = (width - pad * 2.0 - icon_w).max(40.0);
    let content = egui::Rect::from_min_max(
        egui::pos2(rect.left() + pad, rect.top()),
        egui::pos2(rect.right() - pad, rect.bottom()),
    );
    let can_clear = !value.is_empty();
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let edit = ui.add(
                egui::TextEdit::singleline(value)
                    .frame(false)
                    .hint_text(hint)
                    .text_color(p.text)
                    .desired_width(edit_w)
                    .margin(egui::vec2(0.0, 0.0))
                    .vertical_align(egui::Align::Center)
                    .min_size(egui::vec2(edit_w, 22.0)),
            );
            if can_clear {
                let (brect, bresp) =
                    ui.allocate_exact_size(egui::vec2(icon_w, 24.0), Sense::click());
                let bresp = bresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                bresp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, clear_tip)
                });
                let hot = bresp.hovered() || bresp.has_focus();
                if hot {
                    ui.painter().rect_filled(
                        brect.shrink(2.0),
                        Rounding::same(5.0),
                        p.surface_alt,
                    );
                }
                ui.painter().text(
                    brect.center(),
                    egui::Align2::CENTER_CENTER,
                    "\u{E711}", // Segoe MDL2 Assets: Cancel (X)
                    font_icon(11.0),
                    if hot { p.accent } else { p.text_secondary },
                );
                if bresp.has_focus() {
                    paint_focus_ring(ui, p, brect, 6.0);
                }
                if bresp.on_hover_text(clear_tip).clicked() {
                    value.clear();
                }
            } else {
                let (irect, _) =
                    ui.allocate_exact_size(egui::vec2(icon_w, 24.0), Sense::hover());
                ui.painter().text(
                    irect.center(),
                    egui::Align2::CENTER_CENTER,
                    "\u{E721}", // Segoe MDL2 Assets: Search
                    font_icon(15.0),
                    p.text_secondary,
                );
            }
            edit
        },
    )
    .inner
}

/// Custom-painted close button: 30×30, centred X, highlight on hover/focus.
fn wd_close_button(ui: &mut egui::Ui, p: &Palette, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let active = resp.hovered() || resp.has_focus();
    if active {
        ui.painter().rect_filled(rect, Rounding::same(8.0), p.accent_soft);
        ui.painter().rect_stroke(
            rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, p.border),
        );
    }
    let c = rect.center();
    let d = 4.2;
    let color = if active { p.text } else { p.text_secondary };
    let stroke = Stroke::new(1.6_f32, color);
    ui.painter().line_segment([egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)], stroke);
    ui.painter().line_segment([egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)], stroke);
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    let resp = resp.on_hover_text(tip);
    resp.clicked()
}

/// Small painted toggle used in custom-painted target rows.
fn wd_painted_toggle(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: egui::Rect,
    enabled: bool,
    id: egui::Id,
) -> bool {
    let size = egui::vec2(36.0, 19.0);
    let r = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - size.y * 0.5),
        size,
    );
    let resp = ui
        .interact(r, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, border, knob) = if enabled {
        (p.accent_solid, p.primary_border, p.text_on_accent)
    } else if resp.hovered() {
        (p.normal_hover, p.border, p.text_secondary)
    } else {
        (p.normal_bg, p.border, p.text_secondary)
    };
    ui.painter().rect_filled(r, Rounding::same(10.0), fill);
    ui.painter().rect_stroke(r, Rounding::same(10.0), Stroke::new(1.0_f32, border));
    let kx = if enabled { r.right() - 10.0 } else { r.left() + 10.0 };
    ui.painter().circle_filled(egui::pos2(kx, r.center().y), 6.0, knob);
    if resp.has_focus() {
        paint_focus_ring(ui, p, r, 6.0);
    }
    resp.clicked()
}

fn rule_section_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font_semi(TEXT_CAPTION))
            .color(p.text_secondary),
    );
}

/// Small painted padlock badge used for targets that cannot be disabled
/// (required by the rule, or the last enabled base target).
fn draw_lock_badge(ui: &mut egui::Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), Sense::hover());
    let b = egui::Rect::from_center_size(r.center(), egui::vec2(24.0, 18.0));
    ui.painter().rect_filled(b, Rounding::same(5.0), alpha(p.warning, 32));
    ui.painter()
        .rect_stroke(b, Rounding::same(5.0), Stroke::new(1.0_f32, alpha(p.warning, 110)));
    let c = b.center();
    ui.painter().circle_stroke(
        egui::pos2(c.x, c.y - 1.4),
        2.8,
        Stroke::new(1.4_f32, p.warning),
    );
    let body = egui::Rect::from_center_size(egui::pos2(c.x, c.y + 2.3), egui::vec2(9.0, 6.5));
    ui.painter().rect_filled(body, Rounding::same(2.0), p.warning);
}

/// Painted checkbox chip for the required-services list in the rule dialog.
fn rule_check_chip(ui: &mut egui::Ui, p: &Palette, label: &str, checked: bool) -> bool {
    let font = if checked {
        font_semi(TEXT_BODY)
    } else {
        font_reg(TEXT_BODY)
    };
    let text_w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_string(), font.clone(), p.text)
            .size()
            .x
    });
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(text_w + 44.0, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, stroke, col) = if checked {
        (p.accent_soft, p.primary_border, p.text)
    } else if resp.hovered() {
        (p.normal_hover, p.border, p.text)
    } else {
        (p.normal_bg, p.border, p.text_secondary)
    };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    ui.painter()
        .rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, stroke));
    let box_r = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 17.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    if checked {
        ui.painter()
            .rect_filled(box_r, Rounding::same(3.0), p.accent_solid);
        let tick = Stroke::new(1.7_f32, p.text_on_accent);
        let c = box_r.center();
        ui.painter().line_segment(
            [egui::pos2(c.x - 3.6, c.y + 0.2), egui::pos2(c.x - 0.9, c.y + 2.9)],
            tick,
        );
        ui.painter().line_segment(
            [egui::pos2(c.x - 0.9, c.y + 2.9), egui::pos2(c.x + 4.0, c.y - 2.6)],
            tick,
        );
    } else {
        ui.painter()
            .rect_stroke(box_r, Rounding::same(3.0), Stroke::new(1.0_f32, p.border));
    }
    let fitted = fit_text(ui, label, font.clone(), text_w);
    let gal = line_galley(ui, &fitted, font, col);
    ui.painter().galley(
        egui::pos2(rect.left() + 32.0, rect.center().y - gal.size().y * 0.5),
        gal,
        col,
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    resp.clicked()
}

// ===================== App implementation =====================

impl App {
    pub(super) fn sync_watchdog_history(&mut self) {
        let gen = self.shared.watchdog_history_gen.load(Ordering::SeqCst);
        if gen != self.wd_history_gen {
            self.wd_history_cache = core::lock(&self.shared.watchdog_history).clone();
            self.wd_history_gen = gen;
        }
    }

    fn wd_targets(&self) -> Vec<core::TargetDef> {
        core::lock(&self.shared.watchdog_targets).clone()
    }

    /// Publishes the effective success rule (preset or custom) to the worker.
    fn publish_watchdog_rule(&mut self) {
        let rule = self.settings.watchdog_success_rule();
        *core::lock(&self.shared.watchdog_rule) = rule;
    }

    /// Makes the targets consistent with the rule: required services are
    /// always enabled and at least one base (internet) target stays enabled.
    fn ensure_rule_targets_enabled(&mut self) {
        let rule = self.settings.watchdog_success_rule();
        let mut targets = self.wd_targets();
        let mut changed = false;
        let any_base = targets
            .iter()
            .any(|t| t.group == core::TargetGroup::Base && t.enabled);
        for t in targets.iter_mut() {
            let force = is_required_target(&rule, t)
                || (!any_base
                    && t.builtin
                    && t.group == core::TargetGroup::Base);
            if force && !t.enabled {
                t.enabled = true;
                changed = true;
            }
        }
        if changed {
            match core::save_watchdog_targets(&targets) {
                Ok(()) => *core::lock(&self.shared.watchdog_targets) = targets,
                Err(e) => {
                    let text = self.lv(
                        &format!("Не удалось сохранить цели проверки: {e}"),
                        &format!("Could not save check targets: {e}"),
                    );
                    self.notify(NoticeKind::Warning, text.to_string());
                }
            }
        }
    }

    fn remove_required_id(&mut self, id: &str) {
        let ids = core::parse_required_list(&self.settings.watchdog_rule_required);
        if ids.iter().any(|x| x == id) {
            let ids: Vec<String> = ids.into_iter().filter(|x| x != id).collect();
            self.settings.watchdog_rule_required = core::required_to_string(&ids);
            self.settings.save();
            self.publish_watchdog_rule();
        }
    }

    /// Switches the success-rule preset. Choosing "custom" starts from the
    /// currently effective rule so the constructor opens with those values.
    fn set_watchdog_rule_mode(&mut self, mode: &str) {
        if mode == core::RULE_CUSTOM {
            let eff = self.settings.watchdog_success_rule();
            self.settings.watchdog_rule_internet = eff.internet.clone();
            self.settings.watchdog_rule_required = core::required_to_string(&eff.required);
            self.settings.watchdog_rule_optional = eff.optional.clone();
            self.settings.watchdog_rule_internet_down = eff.internet_down.clone();
        }
        self.settings.watchdog_rule = match mode {
            core::RULE_SOFT => core::RULE_SOFT,
            core::RULE_CUSTOM => core::RULE_CUSTOM,
            _ => core::RULE_STRICT,
        }
        .into();
        self.settings.save();
        self.publish_watchdog_rule();
        self.ensure_rule_targets_enabled();
        let log = format!("[WATCHDOG] success rule: {}", self.settings.watchdog_rule);
        self.push_app_log(&log);
    }

    fn save_rule_dialog(&mut self) {
        let Some(d) = self.wd_rule_dialog.take() else {
            return;
        };
        let targets = self.wd_targets();
        let mut req: Vec<String> = Vec::new();
        for id in &d.required {
            if targets
                .iter()
                .any(|t| t.group == core::TargetGroup::Service && &t.id == id)
                && !req.contains(id)
            {
                req.push(id.clone());
            }
        }
        self.settings.watchdog_rule = core::RULE_CUSTOM.into();
        self.settings.watchdog_rule_internet = if d.internet == core::INTERNET_ALL {
            core::INTERNET_ALL.into()
        } else {
            core::INTERNET_ANY.into()
        };
        self.settings.watchdog_rule_required = core::required_to_string(&req);
        self.settings.watchdog_rule_optional = match d.optional.as_str() {
            core::OPTIONAL_ANY => core::OPTIONAL_ANY,
            core::OPTIONAL_IGNORE => core::OPTIONAL_IGNORE,
            _ => core::OPTIONAL_MAJORITY,
        }
        .into();
        self.settings.watchdog_rule_internet_down =
            if d.internet_down == core::OFFLINE_FAILURE {
                core::OFFLINE_FAILURE.into()
            } else {
                core::OFFLINE_PAUSE.into()
            };
        self.settings.save();
        self.publish_watchdog_rule();
        self.ensure_rule_targets_enabled();
        self.push_app_log("[WATCHDOG] success rule: custom updated");
    }

    fn watchdog_dot(&self, p: &Palette) -> Color32 {
        let s = &self.wd_snapshot;
        if !self.settings.watchdog_enabled || s.phase == core::WatchdogPhase::Disabled {
            return p.text_secondary;
        }
        match s.phase {
            core::WatchdogPhase::Monitoring => {
                if s.fail_streak > 0 {
                    p.warning
                } else {
                    p.success
                }
            }
            core::WatchdogPhase::Restarting | core::WatchdogPhase::Reselecting => p.warning,
            core::WatchdogPhase::Paused => p.error,
            core::WatchdogPhase::Idle | core::WatchdogPhase::Disabled => p.text_secondary,
        }
    }

    /// Status value for the watchdog page (without the leading "Сейчас:").
    fn watchdog_status_full(&self, now: u64) -> String {
        let s = &self.wd_snapshot;
        let l = |r: &str, e: &str| self.lv(r, e).to_string();
        if !self.settings.watchdog_enabled || s.phase == core::WatchdogPhase::Disabled {
            return l("выключен — проверки не выполняются", "off — no checks are running");
        }
        match s.phase {
            core::WatchdogPhase::Idle => {
                l("не следит — обход остановлен", "not watching — bypass is stopped")
            }
            core::WatchdogPhase::Monitoring => {
                if s.last_check_ts == 0 {
                    l("следит · первая проверка скоро", "watching · first check soon")
                } else if s.fail_streak > 0 {
                    if self.settings.lang == "ru" {
                        format!(
                            "следит · сбой {} из 3 · проверка {}",
                            s.fail_streak,
                            ago_text(true, now, s.last_check_ts)
                        )
                    } else {
                        format!(
                            "watching · failure {} of 3 · checked {}",
                            s.fail_streak,
                            ago_text(false, now, s.last_check_ts)
                        )
                    }
                } else if self.settings.lang == "ru" {
                    format!("всё работает · проверка {}", ago_text(true, now, s.last_check_ts))
                } else {
                    format!("all good · checked {}", ago_text(false, now, s.last_check_ts))
                }
            }
            core::WatchdogPhase::Restarting => {
                let attempt = s.restart_attempt.clamp(1, core::WATCHDOG_MAX_RESTARTS);
                if self.settings.lang == "ru" {
                    format!("связь пропала · перезапуск обхода (попытка {attempt} из 3)")
                } else {
                    format!("connection lost · restarting bypass (attempt {attempt} of 3)")
                }
            }
            core::WatchdogPhase::Reselecting => l(
                "перезапуск не помог · подбираю новую стратегию…",
                "restart did not help · selecting a new strategy…",
            ),
            core::WatchdogPhase::Paused => {
                let reason = s.pause_reason.unwrap_or(core::PauseReason::NoRecovery);
                let left = s.paused_until.unwrap_or(now).saturating_sub(now);
                let mins = ((left + 59) / 60).max(1);
                if self.settings.lang == "ru" {
                    format!("{} · пауза ещё {mins} мин", pause_reason_text(true, reason))
                } else {
                    format!("{} · paused for {mins} more min", pause_reason_text(false, reason))
                }
            }
            core::WatchdogPhase::Disabled => l("выключен", "off"),
        }
    }

    /// Short status for the Overview "Сторож соединения" row (no link).
    pub(super) fn watchdog_status_short(&self, now: u64, p: &Palette) -> (String, Color32) {
        let s = &self.wd_snapshot;
        let l = |r: &str, e: &str| self.lv(r, e).to_string();
        if !self.settings.watchdog_enabled || s.phase == core::WatchdogPhase::Disabled {
            return (l("выключен", "off"), p.text_secondary);
        }
        match s.phase {
            core::WatchdogPhase::Idle => (
                l("не следит (обход остановлен)", "not watching (bypass stopped)"),
                p.text_secondary,
            ),
            core::WatchdogPhase::Monitoring => {
                let mut txt = l("следит", "watching");
                if self.settings.lang == "ru" {
                    let st = core::stats_for(&self.wd_history_cache, core::Period::Day, now);
                    if st.checks > 0 {
                        txt.push_str(&format!(
                            " · {}% за 24 ч",
                            number_ru(&format!("{:.0}", st.availability), true)
                        ));
                    }
                    if s.last_check_ts > 0 {
                        txt.push_str(&format!(" · {}", ago_text(true, now, s.last_check_ts)));
                    }
                } else {
                    let st = core::stats_for(&self.wd_history_cache, core::Period::Day, now);
                    if st.checks > 0 {
                        txt.push_str(&format!(" · {}% in 24h", format!("{:.0}", st.availability)));
                    }
                    if s.last_check_ts > 0 {
                        txt.push_str(&format!(" · {}", ago_text(false, now, s.last_check_ts)));
                    }
                }
                (txt, self.watchdog_dot(p))
            }
            core::WatchdogPhase::Restarting => {
                let attempt = s.restart_attempt.clamp(1, core::WATCHDOG_MAX_RESTARTS);
                if self.settings.lang == "ru" {
                    (
                        format!("связь пропала · перезапуск обхода (попытка {attempt} из 3)"),
                        p.warning,
                    )
                } else {
                    (
                        format!("connection lost · restarting bypass (attempt {attempt} of 3)"),
                        p.warning,
                    )
                }
            }
            core::WatchdogPhase::Reselecting => (
                l("подбираю новую стратегию…", "selecting a new strategy…"),
                p.warning,
            ),
            core::WatchdogPhase::Paused => {
                let reason = s.pause_reason.unwrap_or(core::PauseReason::NoRecovery);
                let left = s.paused_until.unwrap_or(now).saturating_sub(now);
                let mins = ((left + 59) / 60).max(1);
                if self.settings.lang == "ru" {
                    (
                        format!("{} · пауза {mins} мин", pause_reason_text(true, reason)),
                        p.error,
                    )
                } else {
                    (
                        format!("{} · paused {mins} min", pause_reason_text(false, reason)),
                        p.error,
                    )
                }
            }
            core::WatchdogPhase::Disabled => (l("выключен", "off"), p.text_secondary),
        }
    }

    /// Opens "App settings → Application log" at the journal section.
    pub(super) fn open_app_log(&mut self) {
        self.wd_detail = None;
        self.nav_pending_offset = None;
        self.navigate_to_tab(Tab::AppSettings);
        // Set the jump keys explicitly: the journal card may be far below the
        // fold, and this works both when switching tabs and when already there.
        self.nav_scroll_pending_key = Some("app_settings_log");
        self.nav_active = "app_settings_log";
        self.nav_pinned_key = Some("app_settings_log");
        self.nav_skip_spy = true;
    }

    pub(super) fn publish_watchdog_reselect(&self, ok: bool, cancelled: bool, strategy: &str) {
        *core::lock(&self.shared.watchdog_reselect_outcome) = Some(core::ReselectOutcome {
            ok,
            cancelled,
            strategy: strategy.to_string(),
        });
    }

    pub(super) fn handle_watchdog_update(&mut self, snap: core::WatchdogSnapshot) {
        self.wd_snapshot = snap;
    }

    pub(super) fn handle_watchdog_target_check(&mut self, res: Result<u32, String>) {
        if let Some(d) = self.wd_target_dialog.as_mut() {
            d.checking = false;
            d.check_result = Some(res);
        }
    }

    /// Formats, logs and notifies about a watchdog transition. Routine checks
    /// never generate events, so the log/notifications stay short.
    pub(super) fn handle_watchdog_event(&mut self, ev: core::WEvent) {
        let ru = self.settings.lang == "ru";
        let l = |r: &str, e: &str| -> String {
            if ru {
                r.to_string()
            } else {
                e.to_string()
            }
        };
        match ev {
            core::WEvent::Degraded { kind } => {
                let text = match kind {
                    core::IncidentKind::BypassStopped => {
                        l("деградация: обход остановился", "degraded: bypass stopped")
                    }
                    core::IncidentKind::GatewayDown => l(
                        "деградация: шлюз недоступен (3 неудачи подряд)",
                        "degraded: gateway unreachable (3 failures in a row)",
                    ),
                    core::IncidentKind::ProbesFailed => l(
                        "деградация: 3 неудачные проверки подряд",
                        "degraded: 3 failed checks in a row",
                    ),
                };
                self.push_app_log(&format!("[WATCHDOG] {text}"));
            }
            core::WEvent::Restarting {
                attempt,
                total,
                kind,
                as_service,
                strategy: _,
            } => {
                let how = if as_service {
                    l("служба «zapret»", "service «zapret»")
                } else {
                    l("вручную", "manually")
                };
                self.push_app_log(&format!(
                    "[WATCHDOG] {} {attempt}/{total}",
                    l("перезапуск обхода", "restarting bypass")
                ));
                let text = match kind {
                    core::IncidentKind::BypassStopped => {
                        if ru {
                            format!("Сторож: обход остановился — перезапускаю ({how}, попытка {attempt} из {total})…")
                        } else {
                            format!("Watchdog: the bypass stopped — restarting ({how}, attempt {attempt} of {total})…")
                        }
                    }
                    _ => {
                        if ru {
                            format!("Сторож: интернет недоступен — перезапускаю обход ({how}, попытка {attempt} из {total})…")
                        } else {
                            format!("Watchdog: the internet is unreachable — restarting the bypass ({how}, attempt {attempt} of {total})…")
                        }
                    }
                };
                self.notify(NoticeKind::Warning, text);
            }
            core::WEvent::RestartFailed { attempt, total, .. } => {
                self.push_app_log(&format!(
                    "[WATCHDOG] {} {attempt}/{total}",
                    l("перезапуск не помог", "restart did not help")
                ));
            }
            core::WEvent::Recovered {
                after_restart,
                strategy,
            } => {
                if strategy.trim().is_empty() {
                    self.push_app_log(&format!(
                        "[WATCHDOG] {}",
                        l("соединение восстановлено", "connection recovered")
                    ));
                } else {
                    self.push_app_log(&format!(
                        "[WATCHDOG] {}: {strategy}",
                        l("соединение восстановлено", "connection recovered")
                    ));
                }
                let text = if after_restart {
                    l(
                        "Соединение восстановлено: обход перезапущен.",
                        "Connection restored: the bypass was restarted.",
                    )
                } else {
                    l(
                        "Соединение восстановлено: сервисы снова доступны.",
                        "Connection restored: the services are reachable again.",
                    )
                };
                self.notify(NoticeKind::Success, text);
            }
            core::WEvent::ReselectStarted => {
                self.push_app_log(&format!(
                    "[WATCHDOG] {}",
                    l(
                        "перезапуск не помог — запуск подбора стратегии",
                        "restart did not help — starting strategy reselect"
                    )
                ));
                self.notify(
                    NoticeKind::Warning,
                    l(
                        "Перезапуск не помог — запускаю подбор новой стратегии…",
                        "Restart did not help — starting a strategy reselect…",
                    ),
                );
            }
            core::WEvent::ReselectFailed => {
                self.push_app_log(&format!(
                    "[WATCHDOG] {}",
                    l("автоподбор не помог", "automatic reselect did not help")
                ));
            }
            core::WEvent::ReselectCompleted { strategy } => {
                let net = self
                    .net_current
                    .as_ref()
                    .map(|n| n.name.clone())
                    .filter(|n| !n.is_empty())
                    .or_else(|| {
                        if self.wd_snapshot.network_name.is_empty() {
                            None
                        } else {
                            Some(self.wd_snapshot.network_name.clone())
                        }
                    });
                self.push_app_log(&format!(
                    "[WATCHDOG] {}: {strategy}",
                    l(
                        "автоподбор завершён, стратегия применена",
                        "reselect finished, strategy applied"
                    )
                ));
                let text = if let Some(name) = net {
                    if ru {
                        format!("Подобрана стратегия {strategy} — обход переключён и сохранён для сети «{name}».")
                    } else {
                        format!("Strategy {strategy} selected — the bypass was switched and saved for network “{name}”.")
                    }
                } else if ru {
                    format!("Подобрана стратегия {strategy} — обход переключён.")
                } else {
                    format!("Strategy {strategy} selected — the bypass was switched.")
                };
                self.notify(NoticeKind::Success, text);
            }
            core::WEvent::Paused { reason, seconds } => {
                let log = if ru {
                    format!(
                        "пауза {} мин: {}",
                        (seconds / 60).max(1),
                        pause_reason_text(true, reason)
                    )
                } else {
                    format!(
                        "paused for {} min: {}",
                        (seconds / 60).max(1),
                        pause_reason_text(false, reason)
                    )
                };
                self.push_app_log(&format!("[WATCHDOG] {log}"));
                let mins = (seconds / 60).max(1);
                let (kind, text) = match reason {
                    core::PauseReason::NoRecovery => (
                        NoticeKind::Error,
                        if ru {
                            format!("Соединение не восстановлено. Похоже, проблема не в обходе — проверьте интернет или провайдера. Пауза {mins} мин.")
                        } else {
                            format!("The connection was not restored. The problem seems to be outside the bypass — check the internet or your provider. Paused for {mins} min.")
                        },
                    ),
                    core::PauseReason::ReselectFailed => (
                        NoticeKind::Error,
                        if ru {
                            format!("Автоподбор не помог восстановить соединение. Пауза {mins} мин.")
                        } else {
                            format!("Automatic reselect did not restore the connection. Paused for {mins} min.")
                        },
                    ),
                    core::PauseReason::NetworkDown => (
                        NoticeKind::Warning,
                        if ru {
                            format!("Шлюз недоступен — похоже, проблема не в обходе (роутер или провайдер). Пауза {mins} мин.")
                        } else {
                            format!("The gateway is unreachable — this looks like a router/provider issue, not the bypass. Paused for {mins} min.")
                        },
                    ),
                    core::PauseReason::Limit => (
                        NoticeKind::Warning,
                        if ru {
                            format!("Сторож: слишком частые сбои (лимит 3 инцидента в час). Пауза {mins} мин.")
                        } else {
                            format!("Watchdog: too many incidents (limit of 3 per hour). Paused for {mins} min.")
                        },
                    ),
                };
                self.notify(kind, text);
            }
            core::WEvent::PauseEnded => {
                self.push_app_log(&format!(
                    "[WATCHDOG] {}",
                    l(
                        "пауза закончилась — снова слежу за соединением",
                        "pause is over — watching the connection again"
                    )
                ));
            }
            core::WEvent::IncidentCancelled => {
                self.push_app_log(&format!(
                    "[WATCHDOG] {}",
                    l(
                        "инцидент отменён (сеть изменена или обход остановлен)",
                        "incident cancelled (network changed or bypass stopped)"
                    )
                ));
            }
        }
    }

    fn apply_watchdog_settings(
        &mut self,
        enabled: bool,
        interval: u32,
        restart: bool,
        reselect: bool,
        monitor: bool,
    ) {
        let mut changed = false;
        if enabled != self.settings.watchdog_enabled {
            self.settings.watchdog_enabled = enabled;
            self.shared.watchdog_enabled.store(enabled, Ordering::SeqCst);
            let label = self.lv("Следить за соединением", "Watch connection").to_string();
            self.notify_toggle(&label, enabled);
            changed = true;
        }
        if interval != self.settings.watchdog_interval
            && core::WATCHDOG_INTERVALS.contains(&(interval as u64))
        {
            self.settings.watchdog_interval = interval;
            self.shared
                .watchdog_interval
                .store(interval as u64, Ordering::SeqCst);
            changed = true;
        }
        if restart != self.settings.watchdog_restart {
            self.settings.watchdog_restart = restart;
            self.shared.watchdog_restart.store(restart, Ordering::SeqCst);
            let label = self
                .lv("Перезапускать обход при сбое", "Restart the bypass on failure")
                .to_string();
            self.notify_toggle(&label, restart);
            changed = true;
        }
        if reselect != self.settings.watchdog_reselect {
            self.settings.watchdog_reselect = reselect;
            self.shared.watchdog_reselect.store(reselect, Ordering::SeqCst);
            let label = self
                .lv(
                    "Подбирать новую стратегию, если перезапуск не помог",
                    "Reselect a strategy if the restart did not help",
                )
                .to_string();
            self.notify_toggle(&label, reselect);
            changed = true;
        }
        if monitor != self.settings.watchdog_monitor {
            self.settings.watchdog_monitor = monitor;
            self.shared.watchdog_monitor.store(monitor, Ordering::SeqCst);
            let label = self
                .lv("Вести историю мониторинга", "Keep monitoring history")
                .to_string();
            self.notify_toggle(&label, monitor);
            changed = true;
        }
        // Auto-selection by the monitoring trigger cannot work without the
        // watchdog and its history; turning either off turns that mode off.
        if self.settings.auto_select
            && self.settings.auto_select_mode == "trigger"
            && (!self.settings.watchdog_enabled || !self.settings.watchdog_monitor)
        {
            self.settings.auto_select = false;
            self.shared.auto_enabled.store(false, Ordering::SeqCst);
            let secs = self.settings.auto_select_hours.max(1) as u64 * 3600;
            *core::lock(&self.shared.next_run) = Instant::now() + Duration::from_secs(secs);
            let label = self
                .lv("Автоподбор стратегий", "Strategy auto-selection")
                .to_string();
            self.notify_toggle(&label, false);
            self.push_zapret_log(
                "[AUTO] Strategy auto-selection (monitoring trigger) turned off: the watchdog or its monitoring history was disabled.",
            );
            changed = true;
        }
        if changed {
            self.save_settings();
        }
    }

    fn request_watchdog_probe(&mut self) {
        let s = &self.wd_snapshot;
        if !self.settings.watchdog_enabled || s.phase == core::WatchdogPhase::Disabled {
            self.notify_quiet(
                NoticeKind::Info,
                self.lv("Сторож соединения выключен.", "The connection watchdog is off."),
            );
            return;
        }
        if s.phase == core::WatchdogPhase::Idle || !s.bypass_active {
            self.notify_quiet(
                NoticeKind::Info,
                self.lv(
                    "Обход не запущен — сторож не проверяет соединение.",
                    "The bypass is not running — the watchdog is not checking the connection.",
                ),
            );
            return;
        }
        if s.phase == core::WatchdogPhase::Paused {
            self.toast(
                self.lv(
                    "Сторож на паузе — проверка возобновится после её окончания.",
                    "The watchdog is paused — checks resume after the pause.",
                )
                .to_string(),
            );
            return;
        }
        let busy = self.busy
            || self.shared.testing.load(Ordering::Relaxed)
            || self.shared.op_busy.load(Ordering::Relaxed)
            || self.shared.update_running.load(Ordering::Relaxed)
            || self.shared.lists_running.load(Ordering::Relaxed)
            || self.shared.watchdog_busy.load(Ordering::Relaxed);
        if busy
            || matches!(
                s.phase,
                core::WatchdogPhase::Restarting | core::WatchdogPhase::Reselecting
            )
        {
            self.toast(
                self.lv(
                    "Сейчас идёт другая операция — проверка начнётся, когда она закончится.",
                    "Another operation is in progress — the check will start when it finishes.",
                )
                .to_string(),
            );
            return;
        }
        self.shared.watchdog_probe_now.store(true, Ordering::SeqCst);
        self.push_app_log("[WATCHDOG] Manual check requested");
    }

    fn store_watchdog_targets(&mut self, targets: Vec<core::TargetDef>, log: &str) {
        match core::save_watchdog_targets(&targets) {
            Ok(()) => {
                *core::lock(&self.shared.watchdog_targets) = targets;
                if !log.is_empty() {
                    self.push_app_log(log);
                }
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        &format!("Не удалось сохранить цели проверки: {e}"),
                        &format!("Could not save check targets: {e}"),
                    )
                    .to_string(),
                );
            }
        }
    }

    fn toggle_watchdog_target(&mut self, id: &str) {
        let rule = self.settings.watchdog_success_rule();
        let mut targets = self.wd_targets();
        let Some(pos) = targets.iter().position(|t| t.id == id) else {
            return;
        };
        let t = &targets[pos];
        if t.enabled {
            if is_required_target(&rule, t) {
                let text = self.lv(
                    "Цель обязательна по правилу успеха — снимите роль в правиле или смените режим.",
                    "This target is required by the success rule — remove its role in the rule or change the preset.",
                );
                self.notify_quiet(NoticeKind::Info, text.to_string());
                return;
            }
            if t.group == core::TargetGroup::Base {
                let base_on = targets
                    .iter()
                    .filter(|x| x.group == core::TargetGroup::Base && x.enabled)
                    .count();
                if base_on <= 1 {
                    let text = self.lv(
                        "Нужна хотя бы одна включённая базовая цель (интернет).",
                        "At least one enabled base target (internet) is required.",
                    );
                    self.notify_quiet(NoticeKind::Info, text.to_string());
                    return;
                }
            }
        }
        let t = &mut targets[pos];
        t.enabled = !t.enabled;
        let host = t.host();
        let enabled = t.enabled;
        let log = format!(
            "[WATCHDOG] target {host} {}",
            if enabled { "enabled" } else { "disabled" }
        );
        self.store_watchdog_targets(targets, &log);
    }

    fn delete_watchdog_target(&mut self, id: &str) {
        let mut targets = self.wd_targets();
        let host = targets
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.host())
            .unwrap_or_default();
        if core::remove_custom_target(&mut targets, id) {
            let had_rule = core::parse_required_list(&self.settings.watchdog_rule_required)
                .iter()
                .any(|x| x == id);
            if had_rule {
                self.remove_required_id(id);
            }
            let log = if had_rule {
                format!("[WATCHDOG] target {host} removed (also removed from the custom rule)")
            } else {
                format!("[WATCHDOG] target {host} removed")
            };
            self.store_watchdog_targets(targets, &log);
            // Deleting a custom target could leave no enabled base target.
            self.ensure_rule_targets_enabled();
        }
    }

    fn reset_watchdog_builtins(&mut self) {
        let mut targets = self.wd_targets();
        core::reset_builtin_targets(&mut targets);
        self.store_watchdog_targets(targets, "[WATCHDOG] built-in targets reset to defaults");
    }

    fn save_target_dialog(&mut self) {
        let Some(d) = self.wd_target_dialog.as_ref() else {
            return;
        };
        let mut targets = self.wd_targets();
        let result = match d.edit_id.as_deref() {
            Some(id) => core::update_custom_target(&mut targets, id, &d.name, &d.url, d.group)
                .map(|()| format!("[WATCHDOG] target {} updated", core::host_from_url(&d.url))),
            None => core::add_custom_target(&mut targets, &d.name, &d.url, d.group)
                .map(|t| format!("[WATCHDOG] target {} added", t.host())),
        };
        match result {
            Ok(log) => {
                let edited_id = d.edit_id.clone();
                let new_group = d.group;
                self.store_watchdog_targets(targets, &log);
                self.wd_target_dialog = None;
                // A required custom target moved to the "internet" group is no
                // longer a bypass service; drop its required role.
                if let Some(id) = edited_id {
                    if new_group == core::TargetGroup::Base {
                        self.remove_required_id(&id);
                    }
                }
                self.ensure_rule_targets_enabled();
            }
            Err(e) => {
                if let Some(d) = self.wd_target_dialog.as_mut() {
                    d.error_code = Some(e.code().to_string());
                }
            }
        }
    }

    fn start_target_check(&mut self, url_input: &str) {
        let Some(d) = self.wd_target_dialog.as_mut() else {
            return;
        };
        match core::normalize_target_url(url_input) {
            Ok(url) => {
                d.error_code = None;
                d.check_result = None;
                d.checking = true;
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let started = Instant::now();
                    let res = match core::http_probe(&url, core::WATCHDOG_PROBE_TIMEOUT_SECS) {
                        Ok(()) => Ok((started.elapsed().as_millis() as u32).max(1)),
                        Err(core::HttpError::Http(code)) => Err(format!("http:{code}")),
                        Err(core::HttpError::Network) => Err("network".to_string()),
                        Err(core::HttpError::Local) => Err("local".to_string()),
                    };
                    let _ = tx.send(Msg::WatchdogTargetCheck(res));
                });
            }
            Err(e) => {
                d.error_code = Some(e.code().to_string());
            }
        }
    }

    /// Top-level "Сторож соединения" page: monitoring, check targets, settings.
    pub(super) fn watchdog_tab(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        self.sync_watchdog_history();
        let now = core::unix_now();
        let targets = self.wd_targets();
        let rule = self.settings.watchdog_success_rule();
        let enabled_base = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Base && t.enabled)
            .count();
        let enabled_svc = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Service && t.enabled)
            .count();

        self.nav_anchors.clear();

        let mut enabled = self.settings.watchdog_enabled;
        let mut interval = self.settings.watchdog_interval;
        let mut restart = self.settings.watchdog_restart;
        let mut reselect = self.settings.watchdog_reselect;
        let mut monitor = self.settings.watchdog_monitor;
        let mut probe_now = false;

        let t_title = self.lv("Следить за соединением", "Watch the connection").to_string();
        let t_hint = self
            .lv(
                "Раз в выбранный интервал проверяет доступность интернета и сервисов обхода по правилу успеха, пока обход запущен. При 3 неудачных проверках подряд перезапускает обход и, если включено, подбирает новую стратегию. Остановленный вами обход сторож не запускает.",
                "Every selected interval it checks whether the internet and the bypass services are reachable according to the success rule while the bypass is running. After 3 failed checks in a row it restarts the bypass and, if enabled, reselects a strategy. The watchdog never starts a bypass you stopped.",
            )
            .to_string();
        let t_interval = self.lv("Интервал проверки", "Check interval").to_string();
        let t_threshold = self
            .lv("Порог: 3 неудачные проверки подряд", "Threshold: 3 failed checks in a row")
            .to_string();
        let t_restart = self.lv("Перезапускать обход при сбое", "Restart the bypass on failure").to_string();
        let t_restart_hint = self
            .lv(
                "До 3 попыток: сразу, затем через 15 с, 1 мин и 5 мин перед подбором или паузой. Тот же способ запуска — служба или вручную.",
                "Up to 3 attempts: immediately, then after 15 s, 1 min and 5 min before reselect or pause. The same launch method is kept — service or manual.",
            )
            .to_string();
        let t_reselect = self
            .lv(
                "Подбирать новую стратегию, если перезапуск не помог",
                "Reselect a strategy if the restart did not help",
            )
            .to_string();
        let t_reselect_hint = self
            .lv(
                "Запускает тесты стратегий (несколько минут) и применяет лучшую, сохраняя её за текущей сетью. Не заменяет стратегию, закреплённую за сетью, и не работает без тестов zapret.",
                "Runs strategy tests (several minutes), applies the best one and remembers it for the current network. It never replaces a strategy pinned for the network and requires the zapret tests.",
            )
            .to_string();
        let t_monitor = self.lv("Вести историю мониторинга", "Keep monitoring history").to_string();
        let t_monitor_hint = self
            .lv(
                "5-минутные срезы за 7 дней, последние 300 проверок и 50 инцидентов в локальном файле (~250–350 КБ). Без имён сетей и URL.",
                "5-minute slices for 7 days, the last 300 checks and 50 incidents in a local file (~250–350 KB). No network names or URLs.",
            )
            .to_string();
        let t_note = self
            .lv(
                "Проверки не запускаются во время тестов, обновлений и открытых диалогов. Действия сторожа записываются в журнал приложения.",
                "Checks do not run during tests, updates and open dialogs. Watchdog actions are written to the application log.",
            )
            .to_string();
        let t_probe_now = self.lv("Проверить сейчас", "Check now").to_string();
        let t_now_label = self.lv("Сейчас:", "Now:").to_string();
        let t_off = self.lv("выключен", "off").to_string();
        let status_now = self.watchdog_status_full(now);
        let dot_color = self.watchdog_dot(&p);
        let interval_label = |v: u32| -> String {
            if ru {
                match v {
                    30 => "30 секунд".to_string(),
                    60 => "60 секунд".to_string(),
                    120 => "2 минуты".to_string(),
                    _ => "5 минут".to_string(),
                }
            } else {
                match v {
                    30 => "30 seconds".to_string(),
                    60 => "60 seconds".to_string(),
                    120 => "2 minutes".to_string(),
                    _ => "5 minutes".to_string(),
                }
            }
        };

        // ===== Monitoring card =====
        self.nav_anchor(ui, "watchdog_monitoring");
        let mut open_detail = false;
        let mut open_log = false;
        let st = core::stats_for(&self.wd_history_cache, core::Period::Day, now);
        let slots = core::half_hour_slots(&self.wd_history_cache, now);
        let show_history = self.settings.watchdog_monitor;
        let t_mon_title = self.lv("Мониторинг соединения", "Connection monitoring").to_string();
        let t_mon_hint = if ru {
            format!(
                "Результаты проверок сторожа за последние 24 часа: доступность, задержка ответа и действия по починке. Проверяются {} базовые цели и {} сервисов обхода + шлюз. «Подробнее…» — доступность по целям (тепловая карта или линии по выбранным целям), инциденты и разбор каждой проверки (за 1 ч / 24 ч / 7 дней).",
                enabled_base, enabled_svc
            )
        } else {
            format!(
                "Watchdog check results for the last 24 hours: availability, response latency and repair actions. {} base targets and {} bypass services plus the gateway are checked. “Details…” shows target availability (a heatmap or lines for selected targets), incidents and every check (1 h / 24 h / 7 days).",
                enabled_base, enabled_svc
            )
        };
        let t_details = self.lv("Подробнее…", "Details…").to_string();
        let t_open_log = self.lv("Открыть журнал", "Open log").to_string();
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_mon_title.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if draw_btn(ui, &p, &t_open_log, BtnKind::Normal, true) {
                        open_log = true;
                    }
                    ui.add_space(6.0);
                    if draw_btn(ui, &p, &t_details, BtnKind::Primary, show_history) {
                        open_detail = true;
                    }
                });
            });
            ui.add_space(4.0);
            draw_muted(ui, &p, &t_mon_hint);
            if !show_history {
                ui.add_space(10.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Мониторинг выключен: новые проверки не записываются. Включите «Вести историю мониторинга», чтобы видеть сводку, график и разбор проверок.",
                        "Monitoring is off: new checks are not recorded. Turn on “Keep monitoring history” to see the summary, chart and check details.",
                    ),
                );
                return;
            }
            ui.add_space(10.0);
            let pct = if st.checks > 0 {
                format!("{}%", number_ru(&format!("{:.1}", st.availability), ru))
            } else {
                "—".to_string()
            };
            let avail_color = if st.checks == 0 {
                p.text
            } else if st.availability >= 99.0 {
                p.success
            } else if st.availability >= 95.0 {
                p.warning
            } else {
                p.error
            };
            kpi_grid(
                ui,
                &p,
                &[
                    (
                        self.lv("Доступность 24 ч", "Availability 24h").to_string(),
                        pct,
                        avail_color,
                    ),
                    (
                        self.lv("Проверок 24 ч", "Checks 24h").to_string(),
                        st.checks.to_string(),
                        p.text,
                    ),
                    (
                        self.lv("Неудачных", "Failed").to_string(),
                        st.failed.to_string(),
                        if st.failed > 0 { p.warning } else { p.text },
                    ),
                    (
                        self.lv("Перезапусков", "Restarts").to_string(),
                        st.restarts.to_string(),
                        p.text,
                    ),
                    (
                        self.lv("Подборов стратегии", "Reselects").to_string(),
                        st.reselects.to_string(),
                        p.text,
                    ),
                    (
                        self.lv("Средний ответ", "Avg response").to_string(),
                        ms_text(ru, st.avg_ms),
                        p.text,
                    ),
                ],
                TEXT_CAPTION,
                TEXT_SECTION,
                136.0,
            );
            ui.add_space(10.0);

            // 24-hour half-hour strip.
            let strip_title = self
                .lv(
                    "Последние 24 часа · каждый столбик — 30 минут",
                    "Last 24 hours · each bar is 30 minutes",
                )
                .to_string();
            let legend = [
                (p.success, self.lv("всё хорошо", "all good").to_string()),
                (
                    p.warning,
                    self.lv("были сбои / починка", "failures / repair").to_string(),
                ),
                (
                    p.error,
                    self.lv("не восстановлено", "not recovered").to_string(),
                ),
                (
                    p.surface_alt,
                    self.lv("обход остановлен / выключен", "bypass stopped / off")
                        .to_string(),
                ),
            ];
            let avail = ui.available_width();
            let title_w = ui.fonts(|f| {
                f.layout_no_wrap(strip_title.clone(), font_semi(TEXT_MUTED), p.text_secondary)
                    .size()
                    .x
            });
            let legend_w: f32 = legend
                .iter()
                .map(|(_, label)| {
                    ui.fonts(|f| {
                        f.layout_no_wrap(label.clone(), font_reg(TEXT_CAPTION), p.text_secondary)
                            .size()
                            .x
                    }) + 14.0
                })
                .sum();
            let legend_below = title_w + legend_w + 18.0 > avail;
            let (hdr_rect, _) =
                ui.allocate_exact_size(egui::vec2(avail, 22.0), Sense::hover());
            ui.painter().text(
                hdr_rect.left_center(),
                egui::Align2::LEFT_CENTER,
                strip_title,
                font_semi(TEXT_MUTED),
                p.text_secondary,
            );
            let leg_rect = if legend_below {
                let (r, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), Sense::hover());
                r
            } else {
                hdr_rect
            };
            let mut lx = leg_rect.right();
            for (col, label) in legend.iter().rev() {
                let gal = ui.fonts(|f| {
                    f.layout_no_wrap(label.clone(), font_reg(TEXT_CAPTION), p.text_secondary)
                });
                let w = gal.size().x + 14.0;
                lx -= w;
                let sw = egui::Rect::from_min_size(
                    egui::pos2(lx, leg_rect.center().y - 4.0),
                    egui::vec2(8.0, 8.0),
                );
                ui.painter().rect_filled(sw, Rounding::same(2.0), *col);
                ui.painter().galley(
                    egui::pos2(lx + 12.0, leg_rect.center().y - gal.size().y * 0.5),
                    gal,
                    p.text_secondary,
                );
            }
            ui.add_space(2.0);
            let (strip_rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
            if strip_rect.width() > 40.0 {
                let gap = 2.0;
                let n = slots.len().max(1) as f32;
                let w = ((strip_rect.width() - gap * (n - 1.0)) / n).max(1.0);
                for (i, s) in slots.iter().enumerate() {
                    let x = strip_rect.left() + i as f32 * (w + gap);
                    let r = egui::Rect::from_min_size(
                        egui::pos2(x, strip_rect.top()),
                        egui::vec2(w, strip_rect.height()),
                    );
                    match s {
                        core::SlotState::Ok => {
                            ui.painter().rect_filled(r, Rounding::same(2.0), p.success);
                        }
                        core::SlotState::Warn => {
                            ui.painter().rect_filled(r, Rounding::same(2.0), p.warning);
                        }
                        core::SlotState::Err => {
                            ui.painter().rect_filled(r, Rounding::same(2.0), p.error);
                        }
                        core::SlotState::Off => {
                            ui.painter().rect_filled(r, Rounding::same(2.0), p.surface_alt);
                            ui.painter()
                                .rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0_f32, p.border));
                        }
                    }
                }
            }
            ui.add_space(3.0);
            let (axis_rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.0), Sense::hover());
            let first_slot = now - now % 1800 - 47 * 1800;
            for (frac, ts) in [
                (0.0_f32, first_slot),
                (0.25, first_slot + 12 * 1800),
                (0.5, first_slot + 24 * 1800),
                (0.75, first_slot + 36 * 1800),
                (1.0, now),
            ] {
                let label = if frac == 1.0 {
                    self.lv("сейчас", "now").to_string()
                } else {
                    hm(ts)
                };
                let align = if frac == 0.0 {
                    egui::Align2::LEFT_CENTER
                } else if frac == 1.0 {
                    egui::Align2::RIGHT_CENTER
                } else {
                    egui::Align2::CENTER_CENTER
                };
                ui.painter().text(
                    egui::pos2(axis_rect.left() + axis_rect.width() * frac, axis_rect.center().y),
                    align,
                    label,
                    font_reg(TEXT_CAPTION),
                    p.text_secondary,
                );
            }
            ui.add_space(8.0);

            // Last 10 checks.
            let (h_rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::hover());
            ui.painter().text(
                h_rect.left_center(),
                egui::Align2::LEFT_CENTER,
                self.lv("Время", "Time"),
                font_semi(TEXT_CAPTION),
                p.text_secondary,
            );
            ui.painter().text(
                egui::pos2(h_rect.left() + 92.0, h_rect.center().y),
                egui::Align2::LEFT_CENTER,
                self.lv("Проверка", "Check"),
                font_semi(TEXT_CAPTION),
                p.text_secondary,
            );
            ui.painter().text(
                egui::pos2(h_rect.left() + 330.0, h_rect.center().y),
                egui::Align2::LEFT_CENTER,
                self.lv("Действие", "Action"),
                font_semi(TEXT_CAPTION),
                p.text_secondary,
            );
            ui.painter()
                .hline(h_rect.x_range(), h_rect.bottom() - 1.0, Stroke::new(1.0_f32, p.border));
            if self.wd_history_cache.checks.is_empty() {
                ui.add_space(6.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Проверок пока нет — они появятся после запуска обхода.",
                        "No checks yet — they will appear once the bypass is running.",
                    ),
                );
            } else {
                for c in self.wd_history_cache.checks.iter().take(10) {
                    let (row, _) =
                        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
                    let cy = row.center().y;
                    let painter = ui.painter().with_clip_rect(row);
                    painter.text(
                        egui::pos2(row.left(), cy),
                        egui::Align2::LEFT_CENTER,
                        hms(c.time),
                        font_mono(TEXT_CAPTION),
                        p.text_secondary,
                    );
                    let chk = check_result_text(ru, c);
                    painter.text(
                        egui::pos2(row.left() + 92.0, cy),
                        egui::Align2::LEFT_CENTER,
                        fit_text(ui, &format!("{}  {chk}", if c.ok { "✓" } else { "✕" }), font_semi(TEXT_CAPTION), 226.0),
                        font_semi(TEXT_CAPTION),
                        if c.ok { p.success } else { p.error },
                    );
                    painter.text(
                        egui::pos2(row.left() + 330.0, cy),
                        egui::Align2::LEFT_CENTER,
                        fit_text(ui, &action_code_text(ru, &c.action), font_reg(TEXT_CAPTION), (row.right() - row.left() - 336.0).max(20.0)),
                        font_reg(TEXT_CAPTION),
                        if c.action.is_empty() { p.text_secondary } else { p.text },
                    );
                    painter.hline(
                        row.x_range(),
                        row.bottom() - 1.0,
                        Stroke::new(1.0_f32, alpha(p.border, 110)),
                    );
                }
            }
        });

        // ===== Targets section =====
        ui.add_space(14.0);
        self.nav_anchor(ui, "watchdog_targets");
        self.watchdog_targets_section(ui, &p, &targets, &rule, ru);

        // ===== Settings card =====
        ui.add_space(14.0);
        self.nav_anchor(ui, "watchdog_settings");
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Сторож соединения", "Connection watchdog"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let _ = draw_toggle(ui, &p, &mut enabled, &t_title);
                });
            });
            ui.add_space(6.0);
            draw_muted(ui, &p, &t_hint);
            draw_separator(ui, &p, 12.0, 10.0);
            ui.add_enabled_ui(enabled, |ui| {
                // Same row style as "Масштаб интерфейса" in App settings:
                // bold primary label + standard ComboBox via combo_row.
                ui.horizontal(|ui| {
                    combo_row(
                        ui,
                        &t_interval,
                        font_semi(TEXT_CARD),
                        p.text,
                        12.0,
                        |ui| {
                            egui::ComboBox::from_id_salt("wd_interval")
                                .app_style(&p)
                                .width(150.0)
                                .selected_text(interval_label(interval))
                                .show_ui(ui, |ui| {
                                    for preset in core::WATCHDOG_INTERVALS {
                                        ui.selectable_value(
                                            &mut interval,
                                            preset as u32,
                                            interval_label(preset as u32),
                                        );
                                    }
                                })
                                .response
                        },
                    );
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_threshold.as_str())
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                });
                ui.add_space(6.0);
                draw_separator(ui, &p, 4.0, 10.0);
                let _ = draw_toggle(ui, &p, &mut restart, &t_restart);
                ui.add_space(4.0);
                ui.indent("wd_restart_hint", |ui| draw_muted(ui, &p, &t_restart_hint));
                ui.add_space(8.0);
                let _ = draw_toggle(ui, &p, &mut reselect, &t_reselect);
                ui.add_space(4.0);
                ui.indent("wd_reselect_hint", |ui| draw_muted(ui, &p, &t_reselect_hint));
                ui.add_space(8.0);
                let _ = draw_toggle(ui, &p, &mut monitor, &t_monitor);
                ui.add_space(4.0);
                ui.indent("wd_monitor_hint", |ui| draw_muted(ui, &p, &t_monitor_hint));
            });
            draw_separator(ui, &p, 12.0, 10.0);
            egui::Frame::none()
                .fill(p.surface_alt)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    centered_row(ui, 34.0, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if draw_btn(ui, &p, &t_probe_now, BtnKind::Normal, enabled) {
                                probe_now = true;
                            }
                            ui.add_space(10.0);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(egui::vec2(9.0, 18.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, dot_color);
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(t_now_label.as_str())
                                        .font(font_reg(TEXT_MUTED))
                                        .color(p.text_secondary),
                                );
                                ui.add_space(4.0);
                                let val = if enabled { status_now.as_str() } else { t_off.as_str() };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(val)
                                            .font(font_semi(TEXT_MUTED))
                                            .color(p.text),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    });
                });
            ui.add_space(8.0);
            ui.label(
                RichText::new(t_note.as_str())
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary),
            );
        });

        // Apply changes after all cards were drawn (avoids borrow conflicts).
        self.apply_watchdog_settings(enabled, interval, restart, reselect, monitor);
        if probe_now {
            self.request_watchdog_probe();
        }
        if open_detail {
            self.wd_detail = Some(WatchdogDetailState::default());
        }
        if open_log {
            self.open_app_log();
        }
    }

    fn watchdog_targets_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        targets: &[core::TargetDef],
        rule: &core::SuccessRule,
        ru: bool,
    ) {
        let mut action: Option<TargetUiAction> = None;
        let mut new_mode: Option<String> = None;
        let mut open_rule_dialog = false;

        let enabled_total = targets.iter().filter(|t| t.enabled).count();
        let custom_total = core::custom_count(targets);
        let tot = core::rule_totals(targets, rule);
        let summary = rule_summary_text(ru, rule, targets);

        let t_rule = self.lv("Правило успеха", "Success rule").to_string();
        let t_mode = self.lv("Режим проверки", "Check mode").to_string();
        let t_edit = self.lv("Изменить…", "Edit…").to_string();
        let t_counter = if ru {
            format!("Целей: {} из {}", enabled_total, core::WD_MAX_TARGETS)
        } else {
            format!("Targets: {} of {}", enabled_total, core::WD_MAX_TARGETS)
        };
        let t_custom = if ru {
            format!(
                "Пользовательских целей: {} из {}",
                custom_total,
                core::WD_MAX_CUSTOM_TARGETS
            )
        } else {
            format!(
                "Custom targets: {} of {}",
                custom_total,
                core::WD_MAX_CUSTOM_TARGETS
            )
        };
        let t_rule_hint = if rule.mode == core::RULE_CUSTOM {
            self.lv(
                "Свой режим: роли и пороги заданы вручную в конструкторе правила.",
                "Custom mode: roles and thresholds are set manually in the rule constructor.",
            )
        } else if rule.is_soft() {
            self.lv(
                "Мягкий режим: интернет — хотя бы одна базовая цель, сервисы обхода — строгое большинство включённых.",
                "Soft mode: internet — at least one base target, bypass services — a strict majority of the enabled ones.",
            )
        } else {
            self.lv(
                "Строгий режим: интернет — хотя бы одна базовая цель, YouTube и Discord обязательны, остальные сервисы влияют только на замечание.",
                "Strict mode: internet — at least one base target, YouTube and Discord are required, the rest only add a warning.",
            )
        }
        .to_string();
        let t_list_hint = self
            .lv(
                "Тумблер выключает проверку цели. Обязательные по правилу цели и последняя включённая базовая цель не выключаются.",
                "The toggle disables a target. Targets required by the rule and the last enabled base target cannot be switched off.",
            )
            .to_string();
        let mode_now = match rule.mode.as_str() {
            core::RULE_SOFT => core::RULE_SOFT,
            core::RULE_CUSTOM => core::RULE_CUSTOM,
            _ => core::RULE_STRICT,
        };

        // ===== Targets list strings =====
        let t_list_title = self.lv("Список целей", "Targets").to_string();
        let t_search_ph = self
            .lv("Название или хост", "Name or host")
            .to_string();
        let t_search_clear = self.lv("Очистить", "Clear").to_string();
        let t_builtin = self.lv("встроенная", "built-in").to_string();
        let t_own = self.lv("своя", "custom").to_string();
        let t_edit_t = self.lv("Изменить", "Edit").to_string();
        let t_delete = self.lv("Удалить", "Delete").to_string();
        let t_disabled_note = self
            .lv(
                "выключена — не проверяется и не влияет на порог",
                "disabled — not checked and does not affect the threshold",
            )
            .to_string();
        let t_not_editable = self.lv("не редактируется", "not editable").to_string();
        let t_gw_host = if self.wd_snapshot.gateway_ip.is_empty() {
            "—".to_string()
        } else {
            self.wd_snapshot.gateway_ip.clone()
        };
        let t_badge_arp = "ARP".to_string();
        let t_req_badge = self.lv("обязательная", "required").to_string();
        let t_opt_badge = self.lv("дополнительная", "optional").to_string();
        let t_pinned = self
            .lv("закреплена правилом", "required by rule")
            .to_string();
        let t_lock_req = self
            .lv(
                "Обязательная цель — нельзя выключить, пока она обязательна в правиле",
                "Required target — it cannot be disabled while the rule requires it",
            )
            .to_string();
        let t_lock_base = self
            .lv(
                "Нужна хотя бы одна включённая базовая цель (интернет)",
                "At least one enabled base target (internet) is required",
            )
            .to_string();
        let t_base_group = self
            .lv("Интернет (базовые цели)", "Internet (base targets)")
            .to_string();
        let t_svc_group = self.lv("Сервисы обхода", "Bypass services").to_string();
        let t_gw_group = self.lv("Шлюз", "Gateway").to_string();
        let t_gw_need = self
            .lv("ARP · проверяется всегда", "ARP · always checked")
            .to_string();
        let t_add = self.lv("+ Добавить цель", "+ Add target").to_string();
        let t_reset = self.lv("Сбросить встроенные", "Reset built-ins").to_string();
        let t_not_found = self.lv("Ничего не найдено", "Nothing found").to_string();
        let base_total = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Base)
            .count();
        let svc_total_all = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Service)
            .count();
        let t_base_need = if tot.internet.total == 0 {
            if ru {
                "нет включённых базовых целей".to_string()
            } else {
                "no enabled base targets".to_string()
            }
        } else if rule.internet == core::INTERNET_ALL {
            if ru {
                format!(
                    "включено {} из {} · нужно все {}",
                    tot.internet.total, base_total, tot.internet.total
                )
            } else {
                format!(
                    "enabled {} of {} · all {} required",
                    tot.internet.total, base_total, tot.internet.total
                )
            }
        } else if ru {
            format!(
                "включено {} из {} · нужно ≥ {} из {}",
                tot.internet.total, base_total, tot.internet.need, tot.internet.total
            )
        } else {
            format!(
                "enabled {} of {} · need ≥ {} of {}",
                tot.internet.total, base_total, tot.internet.need, tot.internet.total
            )
        };
        let t_svc_need = if rule.is_soft() {
            if ru {
                format!(
                    "включено {} из {} · нужно ≥ {} из {}",
                    tot.optional.total, svc_total_all, tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    "enabled {} of {} · need ≥ {} of {}",
                    tot.optional.total, svc_total_all, tot.optional.need, tot.optional.total
                )
            }
        } else if tot.optional.total > 0 && rule.optional != core::OPTIONAL_IGNORE {
            if ru {
                format!(
                    "обязательных {} · дополнительных {} · порог доп. ≥ {} из {}",
                    tot.required.total, tot.optional.total, tot.optional.need, tot.optional.total
                )
            } else {
                format!(
                    "required {} · optional {} · optional need ≥ {} of {}",
                    tot.required.total, tot.optional.total, tot.optional.need, tot.optional.total
                )
            }
        } else if ru {
            format!(
                "обязательных {} · дополнительных {}",
                tot.required.total, tot.optional.total
            )
        } else {
            format!(
                "required {} · optional {}",
                tot.required.total, tot.optional.total
            )
        };
        let t_foot = if ru {
            format!(
                "{} из {} целей · лимит 1 проверка на цель за интервал",
                enabled_total,
                core::WD_MAX_TARGETS
            )
        } else {
            format!(
                "{} of {} targets · 1 check per target per interval",
                enabled_total,
                core::WD_MAX_TARGETS
            )
        };
        let q_pre = self.wd_target_search.trim().to_lowercase();
        let found_pre = targets
            .iter()
            .filter(|t| {
                q_pre.is_empty()
                    || t.name.to_lowercase().contains(&q_pre)
                    || t.host().to_lowercase().contains(&q_pre)
                    || t.url.to_lowercase().contains(&q_pre)
            })
            .count();
        let t_found = if ru {
            format!("Найдено: {found_pre}")
        } else {
            format!("Found: {found_pre}")
        };

        let base_on = tot.internet.total;
        let search = &mut self.wd_target_search;
        draw_card(ui, p, |ui| {
            // ===== Success rule =====
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_rule.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::Frame::none()
                        .fill(p.accent_soft)
                        .stroke(Stroke::new(1.0_f32, alpha(p.accent, 80)))
                        .rounding(Rounding::same(5.0))
                        .inner_margin(Margin::symmetric(8.0, 2.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(t_counter.as_str())
                                    .font(font_semi(TEXT_CAPTION))
                                    .color(p.accent),
                            );
                        });
                });
            });
            ui.add_space(10.0);
            draw_muted(ui, p, &t_rule_hint);
            ui.add_space(12.0);
            centered_row(ui, 36.0, |ui| {
                let combo_resp = combo_row(
                    ui,
                    &t_mode,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    12.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("wd_rule_mode")
                            .app_style(p)
                            .width(300.0)
                            .selected_text(rule_mode_label(ru, mode_now))
                            .show_ui(ui, |ui| {
                                for m in [core::RULE_STRICT, core::RULE_SOFT, core::RULE_CUSTOM] {
                                    if ui
                                        .selectable_label(mode_now == m, rule_mode_label(ru, m))
                                        .clicked()
                                        && m != mode_now
                                    {
                                        new_mode = Some(m.to_string());
                                    }
                                }
                            })
                            .response
                    },
                );
                if mode_now == core::RULE_CUSTOM {
                    // Align the button with the combo box's visible rect: a
                    // native ComboBox sits a few pixels lower inside a row, so
                    // plain row centering puts the button above it.
                    ui.add_space(10.0);
                    let h = wd_control_height(ui);
                    let cy = combo_resp.rect.center().y;
                    let x = ui.cursor().min.x;
                    let btn_rect = egui::Rect::from_min_size(
                        egui::pos2(x, cy - h * 0.5),
                        egui::vec2((ui.max_rect().right() - x).max(40.0), h),
                    );
                    let clicked = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(Layout::left_to_right(Align::Min)),
                            |ui| draw_btn(ui, p, &t_edit, BtnKind::Normal, true),
                        )
                        .inner;
                    if clicked {
                        open_rule_dialog = true;
                    }
                }
            });
            ui.add_space(10.0);
            egui::Frame::none()
                .fill(p.surface_alt)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(summary.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                });

            draw_separator(ui, p, 16.0, 16.0);

            // ===== Targets list =====
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_list_title.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(t_custom.as_str())
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                });
            });
            ui.add_space(10.0);
            draw_muted(ui, p, &t_list_hint);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let _ = draw_wd_search(
                    ui,
                    p,
                    search,
                    340.0,
                    &t_search_ph,
                    &t_search_clear,
                );
                if !search.trim().is_empty() {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(t_found.as_str())
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                }
            });
            ui.add_space(8.0);
            let q = search.trim().to_lowercase();
            let base: Vec<&core::TargetDef> = targets
                .iter()
                .filter(|t| t.group == core::TargetGroup::Base)
                .filter(|t| {
                    q.is_empty()
                        || t.name.to_lowercase().contains(&q)
                        || t.host().to_lowercase().contains(&q)
                        || t.url.to_lowercase().contains(&q)
                })
                .collect();
            let svc: Vec<&core::TargetDef> = targets
                .iter()
                .filter(|t| t.group == core::TargetGroup::Service)
                .filter(|t| {
                    q.is_empty()
                        || t.name.to_lowercase().contains(&q)
                        || t.host().to_lowercase().contains(&q)
                        || t.url.to_lowercase().contains(&q)
                })
                .collect();
            let mut group = |ui: &mut egui::Ui, title: &str, need: &str, list: &[&core::TargetDef]| {
                target_group_header(ui, p, title, need);
                for t in list {
                    let required = is_required_target(rule, t);
                    let locked_base = !required
                        && t.group == core::TargetGroup::Base
                        && t.enabled
                        && base_on <= 1;
                    let role_badge: u8 = if required {
                        1
                    } else if t.group == core::TargetGroup::Service && !rule.is_soft() {
                        2
                    } else {
                        0
                    };
                    let lock_tip = if required {
                        t_lock_req.as_str()
                    } else {
                        t_lock_base.as_str()
                    };
                    target_row_ui(
                        ui,
                        p,
                        t,
                        &t_builtin,
                        &t_own,
                        &t_edit_t,
                        &t_delete,
                        &t_disabled_note,
                        &t_req_badge,
                        &t_opt_badge,
                        &t_pinned,
                        role_badge,
                        required || locked_base,
                        lock_tip,
                        &mut action,
                    );
                }
            };
            if !base.is_empty() {
                group(ui, &t_base_group, &t_base_need, &base);
            }
            if !svc.is_empty() {
                ui.add_space(6.0);
                group(ui, &t_svc_group, &t_svc_need, &svc);
            }
            if base.is_empty() && svc.is_empty() {
                ui.add_space(4.0);
                draw_muted(ui, p, &t_not_found);
            }
            ui.add_space(6.0);
            target_group_header(ui, p, &t_gw_group, &t_gw_need);
            gateway_row_ui(ui, p, &t_gw_group, &t_not_editable, &t_badge_arp, &t_gw_host);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let can_add = core::can_add_custom(targets);
                if draw_btn(ui, p, &t_add, BtnKind::Primary, can_add) {
                    action = Some(TargetUiAction::Add);
                }
                ui.add_space(8.0);
                if draw_btn(ui, p, &t_reset, BtnKind::Normal, true) {
                    action = Some(TargetUiAction::Reset);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(t_foot.as_str())
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                });
            });
        });

        if let Some(m) = new_mode {
            if m == core::RULE_CUSTOM {
                self.set_watchdog_rule_mode(core::RULE_CUSTOM);
                let eff = self.settings.watchdog_success_rule();
                self.wd_rule_dialog = Some(WatchdogRuleDialogState::from_rule(&eff));
            } else {
                self.set_watchdog_rule_mode(&m);
            }
        }
        if open_rule_dialog {
            let eff = self.settings.watchdog_success_rule();
            self.wd_rule_dialog = Some(WatchdogRuleDialogState::from_rule(&eff));
        }

        match action {
            Some(TargetUiAction::Add) => {
                if core::can_add_custom(&self.wd_targets()) {
                    self.wd_target_dialog = Some(WatchdogTargetDialogState::new_add());
                }
            }
            Some(TargetUiAction::Edit(t)) => {
                self.wd_target_dialog = Some(WatchdogTargetDialogState::new_edit(&t));
            }
            Some(TargetUiAction::Delete(id)) => self.delete_watchdog_target(&id),
            Some(TargetUiAction::Toggle(id)) => self.toggle_watchdog_target(&id),
            Some(TargetUiAction::Reset) => self.reset_watchdog_builtins(),
            None => {}
        }
    }

    pub(super) fn draw_watchdog_target_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.wd_target_dialog.take() else {
            return;
        };
        if self.modal.is_some() || self.wizard.is_some() {
            self.wd_target_dialog = Some(d);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let is_edit = d.edit_id.is_some();
        let title = if is_edit {
            self.lv("Изменить цель", "Edit target").to_string()
        } else {
            self.lv("Добавить цель", "Add target").to_string()
        };
        let t_name = self.lv("Название", "Name").to_string();
        let t_addr = self.lv("Адрес", "Address").to_string();
        let t_group = self.lv("Группа", "Group").to_string();
        let t_base = self.lv("Базовая цель — интернет", "Base target — internet").to_string();
        let t_svc = self
            .lv(
                "Сервис обхода — то, для чего нужен обход",
                "Bypass service — what the bypass is used for",
            )
            .to_string();
        let t_hint = self
            .lv(
                "Только https://. Успех — ответ 200–399; тело ответа не скачивается, таймаут 4 с. Адрес хранится только на этом компьютере.",
                "https:// only. Success — HTTP 200–399; the response body is not downloaded, timeout 4 s. The address is stored on this computer only.",
            )
            .to_string();
        let t_check = self.lv("Проверить адрес", "Check address").to_string();
        let t_cancel = self.lv("Отмена", "Cancel").to_string();
        let t_save = if is_edit {
            self.lv("Сохранить", "Save").to_string()
        } else {
            self.lv("Добавить", "Add").to_string()
        };
        let t_checking = self.lv("Проверка…", "Checking…").to_string();
        let t_tip = self.lv("Закрыть (Esc)", "Close (Esc)").to_string();
        let targets = self.wd_targets();
        let rule = self.settings.watchdog_success_rule();
        let err_text = d.error_code.as_deref().map(|c| target_input_error_text(ru, c));
        let info = if let Some(msg) = err_text.as_ref() {
            if ru {
                format!("{msg} Пользовательских целей: {} из {}.", d_custom_label(&targets, d.edit_id.as_deref()), core::WD_MAX_CUSTOM_TARGETS)
            } else {
                format!("{msg} Custom targets: {} of {}.", d_custom_label(&targets, d.edit_id.as_deref()), core::WD_MAX_CUSTOM_TARGETS)
            }
        } else {
            let mut preview = targets.clone();
            if let Some(id) = d.edit_id.as_deref() {
                if let Some(t) = preview.iter_mut().find(|t| t.id == id) {
                    t.group = d.group;
                }
            } else {
                preview.push(core::TargetDef {
                    id: "preview".into(),
                    name: d.name.clone(),
                    url: "https://preview.invalid/".into(),
                    group: d.group,
                    builtin: false,
                    enabled: true,
                });
            }
            let summary = rule_summary_text(ru, &rule, &preview);
            if ru {
                format!(
                    "После сохранения: {summary}. Пользовательских целей: {} из {}.",
                    d_custom_label(&targets, d.edit_id.as_deref()).min(core::WD_MAX_CUSTOM_TARGETS),
                    core::WD_MAX_CUSTOM_TARGETS
                )
            } else {
                format!(
                    "After saving: {summary}. Custom targets: {} of {}.",
                    d_custom_label(&targets, d.edit_id.as_deref()).min(core::WD_MAX_CUSTOM_TARGETS),
                    core::WD_MAX_CUSTOM_TARGETS
                )
            }
        };
        let mut action = TargetDialogAction::None;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("wd_target_dialog_dim"),
        ))
        .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 150));

        egui::Area::new(egui::Id::new("wd_target_dialog_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let w = (screen.width() - 40.0).clamp(360.0, 590.0);
                egui::Frame::none()
                    .fill(p.bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::symmetric(20.0, 14.0))
                    .show(ui, |ui| {
                        ui.set_width(w - 40.0);
                        // Header: title left, close button right, vertically centred.
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(title.as_str())
                                        .font(font_semi(TEXT_SECTION))
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if wd_close_button(ui, &p, &t_tip) {
                                        action = TargetDialogAction::Close;
                                    }
                                });
                            },
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(t_name.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        );
                        ui.add_space(3.0);
                        let err_name = d
                            .error_code
                            .as_deref()
                            .map_or(false, |c| matches!(c, "empty_name" | "name_too_long"));
                        egui::Frame::none()
                            .stroke(Stroke::new(
                                if err_name { 1.5_f32 } else { 0.0_f32 },
                                if err_name { p.error } else { Color32::TRANSPARENT },
                            ))
                            .rounding(Rounding::same(8.0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut d.name)
                                        .desired_width(f32::INFINITY)
                                        .margin(egui::vec2(10.0, 8.0)),
                                );
                            });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(t_addr.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        );
                        ui.add_space(3.0);
                        let err_field = d.error_code.as_deref().map_or(false, |c| {
                            matches!(
                                c,
                                "empty_url" | "not_https" | "bad_host" | "url_too_long" | "duplicate_url"
                            )
                        });
                        let url_resp = egui::Frame::none()
                            .stroke(Stroke::new(
                                if err_field { 1.5_f32 } else { 0.0_f32 },
                                if err_field { p.error } else { Color32::TRANSPARENT },
                            ))
                            .rounding(Rounding::same(8.0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut d.url)
                                        .hint_text("https://example.com/")
                                        .desired_width(f32::INFINITY)
                                        .margin(egui::vec2(10.0, 8.0)),
                                );
                            });
                        let _ = url_resp;
                        if err_field {
                            if let Some(code) = d.error_code.as_deref() {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(target_input_error_text(ru, code))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.error),
                                );
                            }
                        } else {
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(t_hint.as_str())
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            );
                        }
                        if let Some(res) = d.check_result.as_ref() {
                            let (msg, ok) = target_check_text(ru, res);
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(msg)
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(if ok { p.success } else { p.error }),
                            );
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(t_group.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if draw_radio(ui, &p, d.group == core::TargetGroup::Base, &t_base) {
                                d.group = core::TargetGroup::Base;
                                d.error_code = None;
                            }
                            ui.add_space(8.0);
                            if draw_radio(ui, &p, d.group == core::TargetGroup::Service, &t_svc) {
                                d.group = core::TargetGroup::Service;
                                d.error_code = None;
                            }
                        });
                        ui.add_space(10.0);
                        egui::Frame::none()
                            .fill(p.surface_alt)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(11.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(info.as_str())
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                );
                            });
                        ui.add_space(10.0);
                        draw_separator(ui, &p, 0.0, 8.0);
                        ui.horizontal(|ui| {
                            if draw_btn(
                                ui,
                                &p,
                                if d.checking { &t_checking } else { &t_check },
                                BtnKind::Normal,
                                !d.checking,
                            ) {
                                action = TargetDialogAction::Check;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let save_enabled = !d.checking
                                    && !matches!(
                                        d.error_code.as_deref(),
                                        Some("limit_reached")
                                    );
                                if draw_btn(ui, &p, &t_save, BtnKind::Primary, save_enabled) {
                                    action = TargetDialogAction::Save;
                                }
                                ui.add_space(8.0);
                                if draw_btn(ui, &p, &t_cancel, BtnKind::Normal, true) {
                                    action = TargetDialogAction::Close;
                                }
                            });
                        });
                    });
            });

        match action {
            TargetDialogAction::Close => {}
            TargetDialogAction::Check => {
                let url = d.url.clone();
                self.wd_target_dialog = Some(d);
                self.start_target_check(&url);
            }
            TargetDialogAction::Save => {
                self.wd_target_dialog = Some(d);
                self.save_target_dialog();
            }
            TargetDialogAction::None => {
                self.wd_target_dialog = Some(d);
            }
        }
    }

    /// Constructor dialog for the custom success rule ("Свой…").
    pub(super) fn draw_watchdog_rule_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.wd_rule_dialog.take() else {
            return;
        };
        if self.modal.is_some() || self.wizard.is_some() || self.wd_target_dialog.is_some() {
            self.wd_rule_dialog = Some(d);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let targets = self.wd_targets();
        let base_enabled = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Base && t.enabled)
            .count();
        let base_names: Vec<String> = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Base && t.enabled)
            .map(|t| t.name.clone())
            .collect();
        let services: Vec<core::TargetDef> = targets
            .iter()
            .filter(|t| t.group == core::TargetGroup::Service)
            .cloned()
            .collect();

        let t_title = self.lv("Правило успеха", "Success rule").to_string();
        let t_tip = self.lv("Закрыть (Esc)", "Close (Esc)").to_string();
        let s_net = self.lv("СЕТЬ", "NETWORK").to_string();
        let t_gw = self.lv("Шлюз (ARP)", "Gateway (ARP)").to_string();
        let t_gw_note = self
            .lv(
                "проверяется всегда и не зависит от правила",
                "always checked and not controlled by the rule",
            )
            .to_string();
        let t_internet = self.lv("Интернет", "Internet").to_string();
        let opt_internet_any = if ru {
            format!("≥ 1 из {base_enabled}")
        } else {
            format!("≥ 1 of {base_enabled}")
        };
        let opt_internet_all = if ru {
            format!("все {base_enabled} (оба обязательны)")
        } else {
            format!("all {base_enabled} (every one)")
        };
        let t_internet_right = base_names.join(", ");
        let s_req = self
            .lv("ОБЯЗАТЕЛЬНЫЕ СЕРВИСЫ ОБХОДА", "REQUIRED BYPASS SERVICES")
            .to_string();
        let t_req_hint = self
            .lv(
                "Должны отвечать все выбранные. Такие цели нельзя выключить тумблером в списке — только снять роль здесь.",
                "Every selected target must answer. They cannot be switched off in the target list — remove the role here instead.",
            )
            .to_string();
        let t_no_services = self
            .lv(
                "Сервисов обхода пока нет — добавьте цели на странице «Цели проверки».",
                "No bypass services yet — add targets on the “Check targets” page.",
            )
            .to_string();
        let s_opt = self
            .lv("ДОПОЛНИТЕЛЬНЫЕ СЕРВИСЫ", "OPTIONAL SERVICES")
            .to_string();
        let t_how = self.lv("Как учитывать", "How to count").to_string();
        let opt_majority = self
            .lv("Большинство включённых", "Majority of enabled")
            .to_string();
        let opt_any = self.lv("Хотя бы один", "At least one").to_string();
        let opt_ignore = self.lv("Не учитывать", "Do not count").to_string();
        let t_opt_hint = self
            .lv(
                "Провал дополнительных — только жёлтое «с замечаниями», без перезапуска и подбора.",
                "Optional failures only add a yellow “with warning” mark — no restart or reselect.",
            )
            .to_string();
        let s_off = self
            .lv("ЕСЛИ ИНТЕРНЕТ НЕДОСТУПЕН", "WHEN THE INTERNET IS UNAVAILABLE")
            .to_string();
        let off_pause = self
            .lv(
                "Вне обхода — не перезапускать обход (пауза)",
                "Outside the bypass — do not restart the bypass (pause)",
            )
            .to_string();
        let off_fail = self
            .lv("Считать сбоем обхода", "Count as a bypass failure")
            .to_string();
        let t_off_hint = self
            .lv(
                "«Интернет недоступен» = не отвечает шлюз или не выполнено условие по базовым целям.",
                "“Internet unavailable” = the gateway does not answer or the base-target condition is not met.",
            )
            .to_string();
        let t_reset = self
            .lv("Сбросить по умолчанию", "Reset to defaults")
            .to_string();
        let t_cancel = self.lv("Отмена", "Cancel").to_string();
        let t_save = self.lv("Сохранить", "Save").to_string();

        let mut action = RuleDialogAction::None;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("wd_rule_dialog_dim"),
        ))
        .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 150));

        egui::Area::new(egui::Id::new("wd_rule_dialog_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let w = (screen.width() - 40.0).clamp(420.0, 740.0);
                egui::Frame::none()
                    .fill(p.bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::symmetric(20.0, 14.0))
                    .show(ui, |ui| {
                        ui.set_width(w - 40.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(t_title.as_str())
                                        .font(font_semi(TEXT_SECTION))
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if wd_close_button(ui, &p, &t_tip) {
                                        action = RuleDialogAction::Close;
                                    }
                                });
                            },
                        );
                        draw_separator(ui, &p, 6.0, 4.0);

                        // ===== Network =====
                        rule_section_title(ui, &p, &s_net);
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            draw_lock_badge(ui, &p);
                            ui.label(
                                RichText::new(t_gw.as_str())
                                    .font(font_reg(TEXT_BODY))
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t_gw_note.as_str())
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            );
                        });
                        ui.add_space(6.0);
                        centered_row(ui, 36.0, |ui| {
                            let cur = if d.internet == core::INTERNET_ALL {
                                opt_internet_all.as_str()
                            } else {
                                opt_internet_any.as_str()
                            };
                            combo_row(
                                ui,
                                &t_internet,
                                font_reg(TEXT_BODY),
                                p.text,
                                12.0,
                                |ui| {
                                    let combo_w = (ui.available_width() * 0.42).clamp(180.0, 270.0);
                                    egui::ComboBox::from_id_salt("wd_rule_internet")
                                        .app_style(&p)
                                        .width(combo_w)
                                        .selected_text(cur)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut d.internet,
                                                core::INTERNET_ANY.to_string(),
                                                opt_internet_any.as_str(),
                                            );
                                            ui.selectable_value(
                                                &mut d.internet,
                                                core::INTERNET_ALL.to_string(),
                                                opt_internet_all.as_str(),
                                            );
                                        })
                                        .response
                                },
                            );
                            if !t_internet_right.is_empty() {
                                ui.add_space(12.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(t_internet_right.as_str())
                                                .font(font_reg(TEXT_CAPTION))
                                                .color(p.text_secondary),
                                        )
                                        .truncate(),
                                    );
                                });
                            }
                        });
                        draw_separator(ui, &p, 8.0, 6.0);

                        // ===== Required services =====
                        rule_section_title(ui, &p, &s_req);
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new(t_req_hint.as_str())
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                        );
                        ui.add_space(5.0);
                        if services.is_empty() {
                            ui.label(
                                RichText::new(t_no_services.as_str())
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            );
                        } else {
                            style_floating_scroll(ui, &p);
                            egui::ScrollArea::vertical()
                                .id_salt("wd_rule_req_scroll")
                                .max_height(106.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width() - 12.0).max(120.0));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                                        for t in &services {
                                            let checked = d.required.iter().any(|x| x == &t.id);
                                            if rule_check_chip(ui, &p, &t.name, checked) {
                                                if checked {
                                                    d.required.retain(|x| x != &t.id);
                                                } else {
                                                    d.required.push(t.id.clone());
                                                }
                                            }
                                        }
                                    });
                                });
                        }
                        draw_separator(ui, &p, 8.0, 6.0);

                        // ===== Optional services =====
                        rule_section_title(ui, &p, &s_opt);
                        ui.add_space(4.0);
                        centered_row(ui, 36.0, |ui| {
                            let opt_label = match d.optional.as_str() {
                                core::OPTIONAL_ANY => opt_any.as_str(),
                                core::OPTIONAL_IGNORE => opt_ignore.as_str(),
                                _ => opt_majority.as_str(),
                            };
                            combo_row(
                                ui,
                                &t_how,
                                font_reg(TEXT_BODY),
                                p.text,
                                12.0,
                                |ui| {
                                    let combo_w = (ui.available_width() - 12.0).clamp(180.0, 290.0);
                                    egui::ComboBox::from_id_salt("wd_rule_optional")
                                        .app_style(&p)
                                        .width(combo_w)
                                        .selected_text(opt_label)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut d.optional,
                                                core::OPTIONAL_MAJORITY.to_string(),
                                                opt_majority.as_str(),
                                            );
                                            ui.selectable_value(
                                                &mut d.optional,
                                                core::OPTIONAL_ANY.to_string(),
                                                opt_any.as_str(),
                                            );
                                            ui.selectable_value(
                                                &mut d.optional,
                                                core::OPTIONAL_IGNORE.to_string(),
                                                opt_ignore.as_str(),
                                            );
                                        })
                                        .response
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t_opt_hint.as_str())
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                        );
                        draw_separator(ui, &p, 8.0, 6.0);

                        // ===== Offline behavior =====
                        rule_section_title(ui, &p, &s_off);
                        ui.add_space(4.0);
                        centered_row(ui, 36.0, |ui| {
                            let off_label = if d.internet_down == core::OFFLINE_FAILURE {
                                off_fail.as_str()
                            } else {
                                off_pause.as_str()
                            };
                            let combo_w = (ui.available_width() - 4.0).clamp(200.0, 440.0);
                            egui::ComboBox::from_id_salt("wd_rule_offline")
                                .app_style(&p)
                                .width(combo_w)
                                .selected_text(off_label)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut d.internet_down,
                                        core::OFFLINE_PAUSE.to_string(),
                                        off_pause.as_str(),
                                    );
                                    ui.selectable_value(
                                        &mut d.internet_down,
                                        core::OFFLINE_FAILURE.to_string(),
                                        off_fail.as_str(),
                                    );
                                });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t_off_hint.as_str())
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                        );
                        ui.add_space(10.0);

                        // ===== Formula preview =====
                        let rule_now = d.current();
                        let formula = rule_formula_text(ru, &rule_now, &targets);
                        egui::Frame::none()
                            .fill(p.surface_alt)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(11.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(formula.as_str())
                                        .font(font_reg(TEXT_MUTED))
                                        .color(p.text_secondary),
                                );
                            });
                        draw_separator(ui, &p, 10.0, 6.0);
                        ui.horizontal(|ui| {
                            if draw_btn(ui, &p, &t_reset, BtnKind::Normal, true) {
                                d.internet = core::INTERNET_ANY.to_string();
                                d.required = core::STRICT_REQUIRED_IDS
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect();
                                d.optional = core::OPTIONAL_MAJORITY.to_string();
                                d.internet_down = core::OFFLINE_PAUSE.to_string();
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if draw_btn(ui, &p, &t_save, BtnKind::Primary, true) {
                                    action = RuleDialogAction::Save;
                                }
                                ui.add_space(8.0);
                                if draw_btn(ui, &p, &t_cancel, BtnKind::Normal, true) {
                                    action = RuleDialogAction::Close;
                                }
                            });
                        });
                    });
            });

        match action {
            RuleDialogAction::Close => {}
            RuleDialogAction::Save => {
                self.wd_rule_dialog = Some(d);
                self.save_rule_dialog();
            }
            RuleDialogAction::None => {
                self.wd_rule_dialog = Some(d);
            }
        }
    }

    /// Modal "Мониторинг соединения" (overview / checks / incidents).
    pub(super) fn draw_watchdog_detail(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.wd_detail.take() else {
            return;
        };
        if self.modal.is_some() || self.wizard.is_some() {
            self.wd_detail = Some(d);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return;
        }
        self.sync_watchdog_history();
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let hist = self.wd_history_cache.clone();
        let targets = self.wd_targets();
        let gw_ip = self.wd_snapshot.gateway_ip.clone();
    let rule = self.settings.watchdog_success_rule();
    let action = detail_modal_ui(ctx, &mut d, &hist, &targets, &rule, &gw_ip, &p, ru);
        match action {
            WdModalAction::Close => {}
            WdModalAction::OpenLog => self.open_app_log(),
            WdModalAction::None => {
                self.wd_detail = Some(d);
            }
        }
    }
}

fn d_custom_label(targets: &[core::TargetDef], edit_id: Option<&str>) -> usize {
    let mut n = core::custom_count(targets);
    if edit_id.is_none() {
        n = (n + 1).min(core::WD_MAX_CUSTOM_TARGETS);
    }
    n
}

// ===================== target list helpers =====================

fn fit_check_text(ru: bool, c: &core::CheckRecord) -> String {
    let total = c.targets.len();
    let ok_count = c.targets.iter().filter(|t| t.ok).count();
    if total == 0 {
        return if ru {
            "нет данных".to_string()
        } else {
            "no data".to_string()
        };
    }
    if c.ok {
        if ru {
            format!("{ok_count} из {total} · ср. {}", ms_text(true, c.avg_ms))
        } else {
            format!("{ok_count} of {total} · avg {}", ms_text(false, c.avg_ms))
        }
    } else {
        if ru {
            format!("{ok_count} из {total} · нет ответа")
        } else {
            format!("{ok_count} of {total} · no response")
        }
    }
}

fn check_result_text(ru: bool, c: &core::CheckRecord) -> String {
    fit_check_text(ru, c)
}

// ===================== target list painting =====================

fn target_group_header(ui: &mut egui::Ui, p: &Palette, title: &str, need: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let title_up = if title.is_ascii() {
        title.to_uppercase()
    } else {
        title.to_string()
    };
    painter.text(
        egui::pos2(rect.left() + 4.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title_up,
        font_semi(TEXT_CAPTION),
        p.text_secondary,
    );
    let need_text = fit_text(
        ui,
        need,
        font_reg(TEXT_CAPTION),
        (rect.width() * 0.62).max(60.0),
    );
    let gal = line_galley(ui, &need_text, font_reg(TEXT_CAPTION), p.text_secondary);
    let pill_w = gal.size().x + 14.0;
    let pill = egui::Rect::from_min_size(
        egui::pos2(rect.right() - 2.0 - pill_w, rect.center().y - 10.0),
        egui::vec2(pill_w, 20.0),
    );
    painter.rect_filled(pill, Rounding::same(5.0), p.surface_alt);
    painter.rect_stroke(pill, Rounding::same(5.0), Stroke::new(1.0_f32, p.border));
    painter.galley(
        egui::pos2(pill.left() + 7.0, pill.center().y - gal.size().y * 0.5),
        gal,
        p.text_secondary,
    );
    painter.hline(
        rect.x_range(),
        rect.bottom() - 1.0,
        Stroke::new(1.0_f32, p.border),
    );
}

#[allow(clippy::too_many_arguments)]
fn target_row_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    t: &core::TargetDef,
    t_builtin: &str,
    t_own: &str,
    t_edit: &str,
    t_delete: &str,
    t_disabled_note: &str,
    t_req_badge: &str,
    t_opt_badge: &str,
    t_pinned: &str,
    role_badge: u8,
    locked: bool,
    lock_tip: &str,
    action: &mut Option<TargetUiAction>,
) {
    let w = ui.available_width().max(320.0);
    let h = 48.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.hline(
        rect.x_range(),
        rect.bottom() - 1.0,
        Stroke::new(1.0_f32, alpha(p.border, 140)),
    );
    let enabled = t.enabled;
    if locked {
        // Required targets and the last enabled base target cannot be disabled:
        // a small padlock badge replaces the toggle.
        let hit = egui::Rect::from_min_size(rect.min, egui::vec2(44.0, h));
        let resp = ui
            .interact(hit, ui.id().with(("wd_target_lock", &t.id)), Sense::hover())
            .on_hover_text(lock_tip);
        let b = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 20.0, rect.center().y),
            egui::vec2(30.0, 20.0),
        );
        let fill = if resp.hovered() {
            alpha(p.warning, 58)
        } else {
            alpha(p.warning, 30)
        };
        painter.rect_filled(b, Rounding::same(6.0), fill);
        painter.rect_stroke(
            b,
            Rounding::same(6.0),
            Stroke::new(1.0_f32, alpha(p.warning, 125)),
        );
        let c = b.center();
        painter.circle_stroke(
            egui::pos2(c.x, c.y - 1.6),
            3.1,
            Stroke::new(1.5_f32, p.warning),
        );
        let body = egui::Rect::from_center_size(egui::pos2(c.x, c.y + 2.6), egui::vec2(10.0, 7.5));
        painter.rect_filled(body, Rounding::same(2.0), p.warning);
    } else {
        let toggle_rect = egui::Rect::from_min_size(rect.min, egui::vec2(44.0, h));
        if wd_painted_toggle(
            ui,
            p,
            toggle_rect,
            enabled,
            ui.id().with(("wd_target_toggle", &t.id)),
        ) {
            *action = Some(TargetUiAction::Toggle(t.id.clone()));
        }
    }

    let name_x = rect.left() + 46.0;
    let name_w = (rect.width() * 0.36).clamp(170.0, 360.0);
    let actions_w = 132.0;
    let addr_x = name_x + name_w + 8.0;
    let addr_w = (rect.right() - 4.0 - actions_w - 8.0 - addr_x).max(60.0);
    let name_col = if enabled { p.text } else { p.text_secondary };
    let host_col = if enabled { p.text_secondary } else { alpha(p.text_secondary, 150) };

    let tag = if t.builtin { t_builtin } else { t_own };
    let tag_font = font_reg(TEXT_CAPTION);
    let tag_w = ui
        .fonts(|f| f.layout_no_wrap(tag.to_string(), tag_font.clone(), p.text_secondary).size().x)
        + 10.0;
    let badge_text = match role_badge {
        1 => Some(t_req_badge),
        2 => Some(t_opt_badge),
        _ => None,
    };
    let badge_font = font_semi(TEXT_CAPTION);
    let badge_w = badge_text
        .map(|b| {
            ui.fonts(|f| f.layout_no_wrap(b.to_string(), badge_font.clone(), p.warning).size().x)
                + 10.0
        })
        .unwrap_or(0.0);
    let decorations_w = tag_w + 5.0 + if badge_w > 0.0 { badge_w + 5.0 } else { 0.0 };
    let name_font = font_semi(TEXT_BODY);
    let name_fit = fit_text(
        ui,
        &t.name,
        name_font.clone(),
        (name_w - decorations_w).max(30.0),
    );
    let name_gal = line_galley(ui, &name_fit, name_font, name_col);
    let name_gal_w = name_gal.size().x;
    painter.galley(
        egui::pos2(name_x, rect.top() + 6.0),
        name_gal,
        name_col,
    );
    let tag_x = name_x + name_gal_w + 5.0;
    let tag_pill = egui::Rect::from_min_size(
        egui::pos2(tag_x, rect.top() + 8.0),
        egui::vec2(tag_w, 18.0),
    );
    let own = !t.builtin;
    painter.rect_filled(
        tag_pill,
        Rounding::same(4.0),
        if own { p.accent_soft } else { p.surface_alt },
    );
    painter.rect_stroke(
        tag_pill,
        Rounding::same(4.0),
        Stroke::new(1.0_f32, if own { alpha(p.accent, 90) } else { p.border }),
    );
    painter.text(
        tag_pill.center(),
        egui::Align2::CENTER_CENTER,
        tag,
        tag_font,
        if own { p.accent } else { p.text_secondary },
    );
    if let Some(text) = badge_text {
        let b = egui::Rect::from_min_size(
            egui::pos2(tag_pill.right() + 5.0, rect.top() + 8.0),
            egui::vec2(badge_w, 18.0),
        );
        let (fill, stroke, col) = if role_badge == 1 {
            (alpha(p.warning, 32), alpha(p.warning, 120), p.warning)
        } else {
            (p.surface_alt, p.border, p.text_secondary)
        };
        painter.rect_filled(b, Rounding::same(4.0), fill);
        painter.rect_stroke(b, Rounding::same(4.0), Stroke::new(1.0_f32, stroke));
        let fitted = fit_text(ui, text, badge_font.clone(), b.width() - 2.0);
        let gal = line_galley(ui, &fitted, badge_font, col);
        painter.galley(
            egui::pos2(b.center().x - gal.size().x * 0.5, b.center().y - gal.size().y * 0.5),
            gal,
            col,
        );
    }
    let host_font = font_reg(TEXT_CAPTION);
    let host_fit = fit_text(ui, &t.host(), host_font.clone(), name_w);
    painter.text(
        egui::pos2(name_x, rect.top() + 35.0),
        egui::Align2::LEFT_CENTER,
        host_fit,
        host_font,
        host_col,
    );

    let addr = if enabled {
        t.url.as_str()
    } else {
        t_disabled_note
    };
    let addr_font = font_reg(TEXT_CAPTION);
    let addr_fit = fit_text(ui, addr, addr_font.clone(), addr_w);
    painter.text(
        egui::pos2(addr_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        addr_fit,
        addr_font,
        if enabled { p.text_secondary } else { alpha(p.text_secondary, 150) },
    );

    if !t.builtin {
        // Right-aligned clickable links: Удалить, Изменить.
        let font = font_semi(TEXT_CAPTION);
        let del_gal = line_galley(ui, t_delete, font.clone(), p.error);
        let edit_gal = line_galley(ui, t_edit, font.clone(), p.accent);
        let del_w = del_gal.size().x;
        let edit_w = edit_gal.size().x;
        let del_rect = egui::Rect::from_min_size(
            egui::pos2(rect.right() - 4.0 - del_w - 4.0, rect.center().y - 12.0),
            egui::vec2(del_w + 8.0, 24.0),
        );
        let edit_rect = egui::Rect::from_min_size(
            egui::pos2(del_rect.left() - 12.0 - edit_w - 4.0, rect.center().y - 12.0),
            egui::vec2(edit_w + 8.0, 24.0),
        );
        let del_resp = ui
            .interact(del_rect, ui.id().with(("wd_tgt_del", &t.id)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let edit_resp = ui
            .interact(edit_rect, ui.id().with(("wd_tgt_edit", &t.id)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().galley(
            egui::pos2(del_rect.left() + 4.0, del_rect.center().y - del_gal.size().y * 0.5),
            del_gal,
            p.error,
        );
        ui.painter().galley(
            egui::pos2(edit_rect.left() + 4.0, edit_rect.center().y - edit_gal.size().y * 0.5),
            edit_gal,
            if edit_resp.hovered() { p.accent_hover } else { p.accent },
        );
        if del_resp.clicked() {
            *action = Some(TargetUiAction::Delete(t.id.clone()));
        }
        if edit_resp.clicked() {
            *action = Some(TargetUiAction::Edit(t.clone()));
        }
    } else {
        // Built-in targets: "required by rule" for mandatory ones, a dash otherwise.
        let txt = if role_badge == 1 { t_pinned } else { "—" };
        let note_font = font_reg(TEXT_CAPTION);
        let fitted = fit_text(ui, txt, note_font.clone(), actions_w - 4.0);
        painter.text(
            egui::pos2(rect.right() - 4.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            fitted,
            note_font,
            if role_badge == 1 {
                alpha(p.text_secondary, 200)
            } else {
                alpha(p.text_secondary, 110)
            },
        );
    }
}

fn gateway_row_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    not_editable: &str,
    badge: &str,
    host: &str,
) {
    let w = ui.available_width().max(320.0);
    let h = 48.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    let painter = ui.painter_at(rect);
    let name_x = rect.left() + 46.0;
    let title_font = font_semi(TEXT_BODY);
    let title_fit = fit_text(ui, title, title_font.clone(), 190.0);
    let title_gal = line_galley(ui, &title_fit, title_font, p.text);
    let title_w = title_gal.size().x;
    painter.galley(
        egui::pos2(name_x, rect.top() + 15.0 - title_gal.size().y * 0.5),
        title_gal,
        p.text,
    );
    let badge_font = font_reg(TEXT_CAPTION);
    let badge_rect = egui::Rect::from_min_size(
        egui::pos2(name_x + title_w + 6.0, rect.top() + 8.0),
        egui::vec2(
            ui.fonts(|f| f.layout_no_wrap(badge.to_string(), badge_font.clone(), p.text_secondary).size().x)
                + 10.0,
            18.0,
        ),
    );
    painter.rect_filled(badge_rect, Rounding::same(4.0), p.surface_alt);
    painter.rect_stroke(badge_rect, Rounding::same(4.0), Stroke::new(1.0_f32, p.border));
    painter.text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        badge,
        badge_font,
        p.text_secondary,
    );
    let small_font = font_reg(TEXT_CAPTION);
    painter.text(
        egui::pos2(name_x, rect.top() + 35.0),
        egui::Align2::LEFT_CENTER,
        fit_text(ui, host, small_font.clone(), 200.0),
        small_font.clone(),
        p.text_secondary,
    );
    let name_w = (rect.width() * 0.36).clamp(170.0, 360.0);
    let addr_x = name_x + name_w + 8.0;
    let addr_w = (rect.right() - 4.0 - 132.0 - 8.0 - addr_x).max(60.0);
    let addr = fit_text(ui, host, small_font.clone(), addr_w);
    painter.text(
        egui::pos2(addr_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        addr,
        small_font.clone(),
        p.text_secondary,
    );
    let ne = fit_text(ui, not_editable, small_font.clone(), 132.0);
    painter.text(
        egui::pos2(rect.right() - 4.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        ne,
        small_font,
        alpha(p.text_secondary, 180),
    );
}

// ===================== metric tiles =====================

fn kpi_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    color: Color32,
    width: f32,
    label_size: f32,
    value_size: f32,
) {
    let height = 50.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, Rounding::same(8.0), p.surface_alt);
    painter.rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, p.border));
    let inner_left = rect.left() + 10.0;
    let max_w = (rect.width() - 20.0).max(20.0);
    let label_fit = fit_text(ui, label, font_reg(label_size), max_w);
    let label_gal = line_galley(ui, &label_fit, font_reg(label_size), p.text_secondary);
    painter.galley(egui::pos2(inner_left, rect.top() + 6.0), label_gal, p.text_secondary);
    let value_joined = value.replace(' ', "\u{00A0}");
    let value_gal = {
        let mut font = font_semi(value_size);
        let mut gal = ui.fonts(|f| {
            f.layout_no_wrap(value_joined.clone(), font.clone(), color)
        });
        while gal.size().x > max_w && font.size > TEXT_CAPTION {
            font.size -= 0.5;
            gal = ui.fonts(|f| f.layout_no_wrap(value_joined.clone(), font.clone(), color));
        }
        gal
    };
    painter.galley(egui::pos2(inner_left, rect.top() + 23.0), value_gal, color);
}

/// Even grid of metric tiles (6 → 6/3/2/1, 8 → 8/4/2/1 columns).
fn kpi_grid(
    ui: &mut egui::Ui,
    p: &Palette,
    tiles: &[(String, String, Color32)],
    label_size: f32,
    value_size: f32,
    min_tile_w: f32,
) {
    let n = tiles.len();
    if n == 0 {
        return;
    }
    let gap = 8.0;
    let avail = ui.available_width().max(80.0);
    let candidates: Vec<usize> = if n == 8 {
        vec![8, 4, 2, 1]
    } else if n == 6 {
        vec![6, 3, 2, 1]
    } else {
        vec![n, 1]
    };
    let cols = candidates
        .iter()
        .copied()
        .find(|c| (avail - gap * (*c as f32 - 1.0)) / *c as f32 >= min_tile_w)
        .unwrap_or(1);
    let w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32)
        .max(60.0)
        .floor();
    for (row, chunk) in tiles.chunks(cols).enumerate() {
        if row > 0 {
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (label, value, color) in chunk {
                kpi_tile(ui, p, label, value, *color, w, label_size, value_size);
            }
        });
    }
}

// ===================== detailed monitoring modal =====================

fn detail_modal_ui(
    ctx: &egui::Context,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    targets: &[core::TargetDef],
    rule: &core::SuccessRule,
    gateway_ip: &str,
    p: &Palette,
    ru: bool,
) -> WdModalAction {
    let l = |r: &'static str, e: &'static str| -> String {
        if ru {
            r.to_string()
        } else {
            e.to_string()
        }
    };
    let screen = ctx.screen_rect();
    let mut action = WdModalAction::None;

    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("wd_detail_dim"),
    ))
    .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 150));

    let modal_w = (screen.width() - 40.0).clamp(640.0, 1280.0);
    let modal_h = (screen.height() - 44.0).clamp(420.0, 760.0);
    let body_h = (modal_h - 168.0).max(200.0);
    let now = core::unix_now();
    let tip_close = l("Закрыть (Esc)", "Close (Esc)");

    egui::Area::new(egui::Id::new("wd_detail_area"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(p.bg)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(14.0))
                .inner_margin(Margin::symmetric(18.0, 14.0))
                .show(ui, |ui| {
                    ui.set_width((modal_w - 36.0).max(400.0));
                    // Header row: title left; periods, stamp, refresh and close right.
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 34.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(l("Мониторинг соединения", "Connection monitoring"))
                                    .font(font_semi(TEXT_SECTION))
                                    .color(p.text),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if wd_close_button(ui, p, &tip_close) {
                                    action = WdModalAction::Close;
                                }
                                ui.add_space(6.0);
                                if draw_btn(ui, p, &l("Обновить", "Refresh"), BtnKind::Normal, true) {
                                    // Re-render from the cached history on the next frame.
                                }
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        l("обновлено", "updated"),
                                        hms(now)
                                    ))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                                );
                                ui.add_space(8.0);
                                for per in [core::Period::Week, core::Period::Day, core::Period::Hour] {
                                    let label = match per {
                                        core::Period::Hour => l("1 час", "1 hour"),
                                        core::Period::Day => l("24 часа", "24 hours"),
                                        core::Period::Week => l("7 дней", "7 days"),
                                    };
                                    if draw_btn(
                                        ui,
                                        p,
                                        &label,
                                        if d.period == per { BtnKind::Primary } else { BtnKind::Normal },
                                        true,
                                    ) {
                                        d.period = per;
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                        },
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let tabs: [(&str, u8, usize); 3] = [
                            (&l("Обзор", "Overview"), 0, 0),
                            (&l("Проверки", "Checks"), 1, hist.checks.len()),
                            (&l("Инциденты", "Incidents"), 2, hist.incidents.len()),
                        ];
                        for (label, tab, count) in tabs {
                            let text = if count > 0 && tab > 0 {
                                format!("{label}  {count}")
                            } else {
                                label.to_string()
                            };
                            if draw_btn(
                                ui,
                                p,
                                &text,
                                if d.tab == tab { BtnKind::Primary } else { BtnKind::Normal },
                                true,
                            ) {
                                d.tab = tab;
                            }
                            ui.add_space(4.0);
                        }
                    });
                    draw_separator(ui, &p, 6.0, 4.0);
                    style_floating_scroll(ui, p);
                    egui::ScrollArea::vertical()
                        .id_salt(("wd_detail_scroll", d.tab))
                        .max_height(body_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            // Reserve a gutter for the floating scrollbar so it never overlaps content.
                            ui.set_width((ui.available_width() - 12.0).max(100.0));
                            match d.tab {
                                1 => checks_tab_ui(ui, d, hist, targets, rule, gateway_ip, p, ru),
                                2 => incidents_tab_ui(ui, d, hist, p, ru),
                                _ => overview_tab_ui(ui, d, hist, targets, rule, p, ru, now),
                            }
                        });
                    ui.add_space(4.0);
                    match d.tab {
                        1 => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(l(
                                        "Разбор выбранной проверки: каждая цель, состояние обхода, сеть и решение сторожа. Данные не отправляются.",
                                        "The selected check shows every target, bypass state, network and the watchdog decision. Nothing is uploaded.",
                                    ))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if draw_btn(ui, p, &l("Открыть журнал", "Open log"), BtnKind::Normal, true) {
                                        action = WdModalAction::OpenLog;
                                    }
                                });
                            });
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(l(
                                        "Хранение: 5-минутные срезы за 7 дней, последние 300 проверок и 50 инцидентов · ~250–350 КБ · имена сетей и URL не сохраняются",
                                        "Storage: 5-minute slices for 7 days, last 300 checks and 50 incidents · ~250–350 KB · no network names or URLs",
                                    ))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                                );
                            });
                        }
                    }
                });
        });
    action
}

fn period_label(ru: bool, period: core::Period) -> &'static str {
    match period {
        core::Period::Hour => {
            if ru {
                "за 1 час"
            } else {
                "over 1 hour"
            }
        }
        core::Period::Week => {
            if ru {
                "за 7 дней"
            } else {
                "over 7 days"
            }
        }
        _ => {
            if ru {
                "за 24 часа"
            } else {
                "over 24 hours"
            }
        }
    }
}

fn chart_x_text(ru: bool, ts: u64, period: core::Period, is_now: bool) -> String {
    if is_now {
        return if ru {
            "сейчас".to_string()
        } else {
            "now".to_string()
        };
    }
    match period {
        core::Period::Week => {
            let (_, mo, d, _, _, _) = core::local_time_from_unix(ts);
            format!("{d:02}.{mo:02}")
        }
        _ => hm(ts),
    }
}

fn series_color(t: &core::TargetDef, idx: usize) -> Color32 {
    let _ = t;
    target_color(idx)
}

/// Paints one or more latency lines over the selected period. Each series is
/// `(history host key, colour)`; the gateway key `"gateway"` works too.
#[allow(clippy::too_many_arguments)]
fn paint_series_chart(
    ui: &mut egui::Ui,
    hist: &core::WatchdogHistory,
    series: &[(&str, Color32)],
    period: core::Period,
    now: u64,
    p: &Palette,
    ru: bool,
    height: f32,
    mark_target_failures: bool,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let left = rect.left() + 46.0;
    let right = rect.right() - 10.0;
    let top = rect.top() + 18.0;
    let bottom = rect.bottom() - 24.0;
    if right - left < 80.0 || bottom - top < 36.0 {
        return;
    }
    let secs = period.secs();
    let start = now.saturating_sub(secs);
    let span = secs as f32;
    let x_of = |t: u64| -> f32 {
        let frac = (t.saturating_sub(start).min(secs) as f32 / span).clamp(0.0, 1.0);
        left + frac * (right - left)
    };
    let mut slice_list: Vec<&core::HistorySlice> = hist
        .slices
        .iter()
        .filter(|s| s.start + core::WATCHDOG_SLICE_SECS > start && s.start <= now)
        .collect();
    slice_list.sort_by_key(|s| s.start);
    let has_data = !slice_list.is_empty();

    // Y scale from the shown series only.
    let hosts: Vec<&str> = series.iter().map(|s| s.0).collect();
    let cutoff = now.saturating_sub(secs);
    let mut worst = 0u32;
    for s in hist.slices.iter().filter(|s| s.start >= cutoff && s.start <= now) {
        for ts in &s.targets {
            if hosts.iter().any(|h| *h == ts.host) {
                if let Some(v) = ts.avg_ms() {
                    worst = worst.max(v);
                }
            }
        }
    }
    let (ymax, grid_vals): (f32, Vec<u32>) = if worst <= 300 {
        (320.0, vec![0, 100, 200, 300])
    } else {
        let y = (((worst + 99) / 100) * 100).min(20_000) as f32;
        (y, vec![0, (y / 2.0) as u32, y as u32])
    };
    let y_of = |v: f32| -> f32 { bottom - (v / ymax).clamp(0.0, 1.0) * (bottom - top) };
    for v in &grid_vals {
        let y = y_of(*v as f32);
        painter.hline(left..=right, y, Stroke::new(1.0_f32, alpha(p.border, 150)));
        painter.text(
            egui::pos2(left - 6.0, y),
            egui::Align2::RIGHT_CENTER,
            v.to_string(),
            font_reg(TEXT_CAPTION),
            p.text_secondary,
        );
    }
    painter.text(
        egui::pos2(left - 6.0, top - 8.0),
        egui::Align2::RIGHT_CENTER,
        if ru { "мс" } else { "ms" },
        font_reg(TEXT_CAPTION),
        p.text_secondary,
    );
    if !has_data {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if ru {
                "Пока нет данных за выбранный период"
            } else {
                "No data for the selected period yet"
            },
            font_reg(TEXT_MUTED),
            p.text_secondary,
        );
    }
    // Background bands: red — failure/paused slices, yellow — repair slices.
    for s in &slice_list {
        let col = match core::slice_state(s) {
            core::SlotState::Err => Some(alpha(p.error, 55)),
            core::SlotState::Warn => Some(alpha(p.warning, 45)),
            _ => None,
        };
        if let Some(col) = col {
            let x0 = x_of(s.start);
            let x1 = x_of(s.start + core::WATCHDOG_SLICE_SECS);
            let r = egui::Rect::from_min_max(
                egui::pos2(x0, top),
                egui::pos2(x1.max(x0 + 2.0), bottom),
            );
            painter.rect_filled(r, Rounding::ZERO, col);
        }
    }
    // Series lines.
    for (host, color) in series {
        let mut prev: Option<(f32, f32, u64)> = None;
        for s in &slice_list {
            let Some(avg) = core::slice_target_avg(s, host) else {
                prev = None;
                continue;
            };
            let cx = x_of(s.start + core::WATCHDOG_SLICE_SECS / 2);
            let cy = y_of(avg as f32);
            if let Some((px, py, pt)) = prev {
                if s.start.saturating_sub(pt) <= core::WATCHDOG_SLICE_SECS * 3 {
                    painter.line_segment(
                        [egui::pos2(px, py), egui::pos2(cx, cy)],
                        Stroke::new(1.8_f32, *color),
                    );
                }
            }
            prev = Some((cx, cy, s.start));
        }
    }
    // Failure marks.
    for s in &slice_list {
        let failed = if mark_target_failures {
            series.iter().any(|(host, _)| {
                s.target(host).map_or(false, |t| t.failed > 0)
            })
        } else {
            s.failed > 0
        };
        if failed {
            let cx = x_of(s.start + core::WATCHDOG_SLICE_SECS / 2);
            painter.text(
                egui::pos2(cx, bottom - 4.0),
                egui::Align2::CENTER_CENTER,
                "✕",
                font_semi(TEXT_CAPTION),
                p.error,
            );
        }
    }
    // X axis labels.
    let labels: [(f32, u64, bool); 5] = [
        (0.0, start, false),
        (0.25, start + secs / 4, false),
        (0.5, start + secs / 2, false),
        (0.75, start + secs * 3 / 4, false),
        (1.0, now, true),
    ];
    for (frac, ts, is_now) in labels {
        let x = left + frac * (right - left);
        let align = if frac == 0.0 {
            egui::Align2::LEFT_CENTER
        } else if frac == 1.0 {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::CENTER_CENTER
        };
        painter.text(
            egui::pos2(x, bottom + 13.0),
            align,
            chart_x_text(ru, ts, period, is_now),
            font_reg(TEXT_CAPTION),
            p.text_secondary,
        );
    }
}

fn target_avail_pct(stat: &core::TargetStat) -> Option<f32> {
    if stat.checks == 0 {
        None
    } else {
        Some(stat.ok as f32 / stat.checks as f32 * 100.0)
    }
}

/// Heatmap bucket count and bucket length (seconds) for the period.
fn heat_buckets(period: core::Period) -> (u32, u64) {
    match period {
        core::Period::Hour => (12, 300),
        core::Period::Week => (28, 6 * 3600),
        _ => (48, 1800),
    }
}

/// Cell states for one target: 0 = no data, 1 = ok, 2 = partial failures,
/// 3 = only failures.
fn heat_cells_for(
    hist: &core::WatchdogHistory,
    host: &str,
    period: core::Period,
    now: u64,
) -> Vec<u8> {
    let (n, blen) = heat_buckets(period);
    let n = n as usize;
    let secs = period.secs();
    let start = now.saturating_sub(secs);
    let mut ok = vec![0u32; n];
    let mut failed = vec![0u32; n];
    for s in &hist.slices {
        if s.start + core::WATCHDOG_SLICE_SECS <= start || s.start > now {
            continue;
        }
        let Some(t) = s.target(host) else {
            continue;
        };
        if t.ok == 0 && t.failed == 0 {
            continue;
        }
        let mid = s.start + core::WATCHDOG_SLICE_SECS / 2;
        let idx = (((mid.saturating_sub(start)) / blen) as usize).min(n - 1);
        ok[idx] += t.ok;
        failed[idx] += t.failed;
    }
    (0..n)
        .map(|i| {
            if ok[i] == 0 && failed[i] == 0 {
                0
            } else if failed[i] == 0 {
                1
            } else if ok[i] > 0 {
                2
            } else {
                3
            }
        })
        .collect()
}

fn modal_card(
    ui: &mut egui::Ui,
    p: &Palette,
    add: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn paint_role_tag(
    painter: &egui::Painter,
    ui: &egui::Ui,
    p: &Palette,
    x: f32,
    cy: f32,
    text: &str,
    required: bool,
) -> f32 {
    let font = font_semi(TEXT_CAPTION);
    let tw = ui
        .fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), p.text_secondary).size().x);
    let r = egui::Rect::from_min_size(egui::pos2(x, cy - 9.0), egui::vec2(tw + 10.0, 18.0));
    let (fill, stroke, col) = if required {
        (alpha(p.warning, 32), alpha(p.warning, 120), p.warning)
    } else {
        (alpha(p.accent, 18), alpha(p.accent, 70), p.text_secondary)
    };
    painter.rect_filled(r, Rounding::same(4.0), fill);
    painter.rect_stroke(r, Rounding::same(4.0), Stroke::new(1.0_f32, stroke));
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        col,
    );
    r.width()
}

/// Outer width of a selected-target chip, so chip rows can be wrapped manually.
fn overview_chip_width(ui: &egui::Ui, label: &str, removable: bool) -> f32 {
    let text_w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_owned(), font_reg(TEXT_CAPTION), Color32::WHITE)
            .size()
            .x
    });
    let cross_w = if removable {
        ui.fonts(|f| {
            f.layout_no_wrap("✕".to_owned(), font_reg(TEXT_CAPTION), Color32::WHITE)
                .size()
                .x
        }) + 5.0
    } else {
        0.0
    };
    // Frame padding 8+8, dot 8, gap 5, label, optional cross, gap 5.
    8.0 + 8.0 + 5.0 + text_w + cross_w + 8.0
}

/// Popup target picker for the "By target" chart: a search field and the list
/// of enabled targets not selected yet. Returns the host picked this frame.
#[allow(clippy::too_many_arguments)]
fn line_picker_popup(
    ui: &mut egui::Ui,
    p: &Palette,
    ru: bool,
    anchor: &egui::Response,
    picker_id: egui::Id,
    selected: &[String],
    enabled: &[(usize, &core::TargetDef)],
    stats: &[core::TargetStat],
    search: &mut String,
) -> Option<String> {
    let hint = if ru { "Поиск цели…" } else { "Search target…" };
    let clear_tip = if ru { "Очистить" } else { "Clear" };
    let mut picked: Option<String> = None;
    let popup_w = 324.0;
    let screen = ui.ctx().screen_rect();
    let px = (anchor.rect.right() - popup_w).clamp(
        screen.left() + 8.0,
        (screen.right() - popup_w - 8.0).max(screen.left() + 8.0),
    );
    let pos = egui::pos2(px, anchor.rect.bottom() + 4.0);
    let area = egui::Area::new(picker_id.with("area"))
        .kind(egui::UiKind::Popup)
        // Tooltip order: above the "Connection monitoring" modal (Foreground).
        .order(egui::Order::Tooltip)
        .movable(false)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(popup_w - 20.0);
                if selected.len() >= 8 {
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(if ru {
                                "На графике уже 8 целей — уберите одну, чтобы добавить другую."
                            } else {
                                "8 targets are already shown — remove one to add another."
                            })
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                    return;
                }
                let _ = draw_wd_search(ui, p, search, popup_w - 20.0, hint, clear_tip);
                ui.add_space(4.0);
                let q = search.trim().to_lowercase();
                let cands: Vec<(usize, &core::TargetDef)> = enabled
                    .iter()
                    .copied()
                    .filter(|(_, t)| !selected.contains(&t.host()))
                    .filter(|(_, t)| {
                        q.is_empty()
                            || t.name.to_lowercase().contains(&q)
                            || t.host().to_lowercase().contains(&q)
                    })
                    .collect();
                if cands.is_empty() {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(if ru { "Ничего не найдено" } else { "Nothing found" })
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                } else {
                    style_floating_scroll(ui, p);
                    egui::ScrollArea::vertical()
                        .id_salt("wd_line_picker_scroll")
                        .max_height(216.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 12.0).max(120.0));
                            for &(idx, t) in &cands {
                                let s = &stats[idx];
                                let pct = match target_avail_pct(s) {
                                    None => "—".to_string(),
                                    Some(av) => {
                                        format!("{}%", number_ru(&format!("{:.1}", av), ru))
                                    }
                                };
                                let right = if ru {
                                    format!("{pct} · сбоев {}", s.fails)
                                } else {
                                    format!("{pct} · fails {}", s.fails)
                                };
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 28.0),
                                    Sense::click(),
                                );
                                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                let painter = ui.painter_at(rect);
                                if resp.hovered() {
                                    painter.rect_filled(
                                        rect,
                                        Rounding::same(6.0),
                                        alpha(p.accent, 16),
                                    );
                                }
                                let cy = rect.center().y;
                                painter.circle_filled(
                                    egui::pos2(rect.left() + 10.0, cy),
                                    3.5,
                                    series_color(t, idx),
                                );
                                let rfont = font_reg(TEXT_CAPTION);
                                let rw = ui.fonts(|f| {
                                    f.layout_no_wrap(
                                        right.clone(),
                                        rfont.clone(),
                                        p.text_secondary,
                                    )
                                    .size()
                                    .x
                                });
                                let name_max = (rect.width() - 22.0 - rw - 10.0).max(30.0);
                                let nfont = font_reg(TEXT_BODY);
                                let name = fit_text(ui, &t.name, nfont.clone(), name_max);
                                painter.text(
                                    egui::pos2(rect.left() + 20.0, cy),
                                    egui::Align2::LEFT_CENTER,
                                    name,
                                    nfont,
                                    p.text,
                                );
                                painter.text(
                                    egui::pos2(rect.right() - 2.0, cy),
                                    egui::Align2::RIGHT_CENTER,
                                    right,
                                    rfont,
                                    p.text_secondary,
                                );
                                let resp = resp.on_hover_text(t.host());
                                if resp.clicked() {
                                    picked = Some(t.host());
                                }
                            }
                        });
                }
            });
        });
    if anchor.clicked_elsewhere() && area.response.clicked_elsewhere() {
        ui.memory_mut(|m| m.close_popup());
    }
    picked
}

/// Compact "+" chip used to add a target to the "By target" chart. It matches
/// the height of the selected-target chips; clicking it opens the target picker
/// popup with a search field and the list of remaining targets.
fn overview_add_chip(
    ui: &mut egui::Ui,
    p: &Palette,
    height: f32,
    active: bool,
    tip: &str,
) -> egui::Response {
    let w = height + 6.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, height), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered() || resp.has_focus();
    let (fill, stroke, col) = if active {
        (p.accent_soft, p.accent, p.accent)
    } else if hovered {
        (p.accent_soft, alpha(p.accent, 140), p.accent)
    } else {
        (p.surface_alt, p.border, p.text)
    };
    ui.painter().rect_filled(rect, Rounding::same(7.0), fill);
    ui.painter()
        .rect_stroke(rect, Rounding::same(7.0), Stroke::new(1.0_f32, stroke));
    let c = rect.center();
    let arm = 4.5;
    ui.painter().line_segment(
        [egui::pos2(c.x - arm, c.y), egui::pos2(c.x + arm, c.y)],
        Stroke::new(1.6_f32, col),
    );
    ui.painter().line_segment(
        [egui::pos2(c.x, c.y - arm), egui::pos2(c.x, c.y + arm)],
        Stroke::new(1.6_f32, col),
    );
    if resp.has_focus() {
        paint_focus_ring(ui, p, rect, 7.0);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    resp.on_hover_text(tip)
}

/// A selected-target chip: colour dot, label and (optionally) a remove cross.
fn overview_chip(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    color: Color32,
    removable: bool,
) -> bool {
    let mut removed = false;
    egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(7.0))
        .inner_margin(Margin::symmetric(8.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, color);
                ui.label(
                    RichText::new(label)
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text),
                );
                if removable {
                    let resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new("✕")
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        removed = true;
                    }
                }
            });
        });
    removed
}

fn overview_tab_ui(
    ui: &mut egui::Ui,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    targets: &[core::TargetDef],
    rule: &core::SuccessRule,
    p: &Palette,
    ru: bool,
    now: u64,
) {
    let st = core::stats_for(hist, d.period, now);
    let pct = if st.checks > 0 {
        format!("{}%", number_ru(&format!("{:.1}", st.availability), ru))
    } else {
        "—".to_string()
    };
    let avail_color = if st.checks == 0 {
        p.text
    } else if st.availability >= 99.0 {
        p.success
    } else if st.availability >= 95.0 {
        p.warning
    } else {
        p.error
    };
    let l_owned = |r: &str, e: &str| if ru { r.to_string() } else { e.to_string() };
    kpi_grid(
        ui,
        p,
        &[
            (l_owned("Доступность", "Availability"), pct, avail_color),
            (l_owned("Проверок", "Checks"), st.checks.to_string(), p.text),
            (
                l_owned("Неудачных", "Failed"),
                st.failed.to_string(),
                if st.failed > 0 { p.warning } else { p.text },
            ),
            (l_owned("Инцидентов", "Incidents"), st.incidents.to_string(), p.text),
            (l_owned("Перезапусков", "Restarts"), st.restarts.to_string(), p.text),
            (l_owned("Подборов", "Reselects"), st.reselects.to_string(), p.text),
            (l_owned("Средний ответ", "Avg response"), ms_text(ru, st.avg_ms), p.text),
            (l_owned("p95 ответ", "p95 response"), ms_text(ru, st.p95_ms), p.text),
        ],
        TEXT_CAPTION,
        TEXT_SECTION,
        126.0,
    );
    ui.add_space(8.0);

    let enabled: Vec<(usize, &core::TargetDef)> = targets
        .iter()
        .enumerate()
        .filter(|(_, t)| t.enabled)
        .collect();
    if enabled.is_empty() {
        ui.label(
            RichText::new(l_owned(
                "Нет включённых целей проверки — включите цели на странице «Цели проверки».",
                "No check targets are enabled — turn targets on in “Check targets”.",
            ))
            .font(font_reg(TEXT_MUTED))
            .color(p.text_secondary),
        );
        return;
    }
    let stats = core::target_stats(hist, targets, d.period, now);

    // ===== Availability card with the two views =====
    modal_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            let title = if ru {
                format!("Доступность по целям · {}", period_label(ru, d.period))
            } else {
                format!("Target availability · {}", period_label(ru, d.period))
            };
            ui.label(
                RichText::new(title)
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let t_lines = if ru { "По целям" } else { "By target" };
                let t_heat = if ru { "Тепловая карта" } else { "Heatmap" };
                if draw_btn(
                    ui,
                    p,
                    t_lines,
                    if d.view == 1 { BtnKind::Primary } else { BtnKind::Normal },
                    true,
                ) {
                    d.view = 1;
                }
                ui.add_space(4.0);
                if draw_btn(
                    ui,
                    p,
                    t_heat,
                    if d.view == 0 { BtnKind::Primary } else { BtnKind::Normal },
                    true,
                ) {
                    d.view = 0;
                }
            });
        });
        ui.add_space(6.0);
        if d.view == 0 {
            overview_heatmap_ui(ui, d, hist, &enabled, &stats, rule, p, ru, now);
        } else {
            overview_lines_ui(ui, d, hist, &enabled, &stats, rule, p, ru, now);
        }
    });

    // ===== Selected target latency (heatmap view) =====
    if d.view == 0 {
        ui.add_space(8.0);
        overview_selected_chart_ui(ui, d, hist, &enabled, &stats, rule, p, ru, now);
    }
}

#[allow(clippy::too_many_arguments)]
fn overview_heatmap_ui(
    ui: &mut egui::Ui,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    enabled: &[(usize, &core::TargetDef)],
    stats: &[core::TargetStat],
    rule: &core::SuccessRule,
    p: &Palette,
    ru: bool,
    now: u64,
) {
    let stat_of = |idx: usize| -> &core::TargetStat { &stats[idx] };
    let problem_count = enabled
        .iter()
        .filter(|(idx, _)| stat_of(*idx).fails > 0)
        .count();

    // Toolbar: filter chips, search, sorting hint.
    ui.horizontal(|ui| {
        let t_all = if ru {
            format!("Все {}", enabled.len())
        } else {
            format!("All {}", enabled.len())
        };
        let t_bad = if ru {
            format!("Проблемные {}", problem_count)
        } else {
            format!("Problems {}", problem_count)
        };
        if draw_btn(
            ui,
            p,
            &t_all,
            if d.heat_filter == 0 { BtnKind::Primary } else { BtnKind::Normal },
            true,
        ) {
            d.heat_filter = 0;
        }
        ui.add_space(4.0);
        if draw_btn(
            ui,
            p,
            &t_bad,
            if d.heat_filter == 1 { BtnKind::Primary } else { BtnKind::Normal },
            true,
        ) {
            d.heat_filter = 1;
        }
        ui.add_space(8.0);
        let hint = if ru { "Поиск цели…" } else { "Search target…" };
        let clear_tip = if ru { "Очистить" } else { "Clear" };
        let _ = draw_wd_search(ui, p, &mut d.heat_search, 220.0, hint, clear_tip);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(if ru {
                    "Сортировка: сначала проблемные"
                } else {
                    "Sorted: problems first"
                })
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
            );
        });
    });
    ui.add_space(6.0);

    // Rows: required, internet, optional (problems first), filtered by search.
    let mut rows: Vec<(usize, &core::TargetDef)> = enabled.to_vec();
    let rank = |t: &core::TargetDef| -> u8 {
        if t.group == core::TargetGroup::Service && rule.is_required(&t.id) {
            0
        } else if t.group == core::TargetGroup::Base {
            1
        } else {
            2
        }
    };
    rows.sort_by(|a, b| {
        let ra = rank(a.1);
        let rb = rank(b.1);
        ra.cmp(&rb)
            .then_with(|| {
                if ra == 2 {
                    stat_of(b.0).fails.cmp(&stat_of(a.0).fails)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    let q = d.heat_search.trim().to_lowercase();
    let visible: Vec<(usize, &core::TargetDef)> = rows
        .iter()
        .copied()
        .filter(|(idx, t)| {
            (d.heat_filter == 0 || stat_of(*idx).fails > 0)
                && (q.is_empty()
                    || t.name.to_lowercase().contains(&q)
                    || t.host().to_lowercase().contains(&q))
        })
        .collect();

    // Keep a valid selection; default to the worst target.
    let valid_selected = d
        .selected_target
        .as_ref()
        .map_or(false, |h| enabled.iter().any(|(_, t)| &t.host() == h));
    if !valid_selected {
        let mut worst: Option<(usize, u32, f32)> = None;
        for (idx, t) in enabled {
            let s = stat_of(*idx);
            let av = target_avail_pct(s).unwrap_or(100.0);
            let cand = (*idx, s.fails, av);
            if worst.map_or(true, |w| {
                cand.1 > w.1 || (cand.1 == w.1 && cand.2 < w.2)
            }) {
                worst = Some(cand);
            }
            let _ = t;
        }
        d.selected_target = worst.map(|w| targets_host(enabled, w.0));
    }

    let (n_buckets, _) = heat_buckets(d.period);
    let n_buckets = n_buckets as usize;

    let row_w = (ui.available_width() - 12.0).max(300.0);
    let name_w = (row_w * 0.32).clamp(180.0, 320.0);
    let pct_w = 64.0;
    let fail_w = 46.0;
    let gap = 8.0;
    let cells_x = name_w + pct_w + fail_w + gap * 3.0;
    let cells_w = (row_w - cells_x).max(120.0);
    let cell_gap = 2.0;
    let cell_w = ((cells_w - cell_gap * (n_buckets as f32 - 1.0)) / n_buckets as f32).max(2.0);

    let t_req = if ru { "обязательная" } else { "required" };
    let t_opt = if ru { "дополнительная" } else { "optional" };
    let t_own = if ru { "своя" } else { "custom" };

    // Heatmap axis + rows share the same columns; rows scroll inside the card.
    let (axis_rect, _) = ui.allocate_exact_size(egui::vec2(row_w, 22.0), Sense::hover());
    {
        let painter = ui.painter_at(axis_rect);
        let x0 = axis_rect.left();
        let cy = axis_rect.center().y;
        let hfont = font_semi(TEXT_CAPTION);
        painter.text(
            egui::pos2(x0 + 4.0, cy),
            egui::Align2::LEFT_CENTER,
            if ru { "ЦЕЛЬ" } else { "TARGET" },
            hfont.clone(),
            p.text_secondary,
        );
        painter.text(
            egui::pos2(x0 + name_w + gap + pct_w, cy),
            egui::Align2::RIGHT_CENTER,
            if ru { "ДОСТУПНОСТЬ" } else { "AVAILABILITY" },
            hfont.clone(),
            p.text_secondary,
        );
        painter.text(
            egui::pos2(x0 + name_w + pct_w + fail_w + gap * 2.0, cy),
            egui::Align2::RIGHT_CENTER,
            if ru { "СБОИ" } else { "FAILS" },
            hfont.clone(),
            p.text_secondary,
        );
        let cx0 = x0 + cells_x;
        for (frac, is_last) in [(0.0_f32, false), (0.25, false), (0.5, false), (0.75, false), (1.0, true)] {
            let ts = axis_ts(now, d.period, frac, is_last);
            let x = cx0 + frac * cells_w;
            let (pos, align) = if frac == 0.0 {
                (egui::pos2(x, cy), egui::Align2::LEFT_CENTER)
            } else if is_last {
                (egui::pos2(x, cy), egui::Align2::RIGHT_CENTER)
            } else {
                (egui::pos2(x, cy), egui::Align2::CENTER_CENTER)
            };
            painter.text(pos, align, chart_x_text(ru, ts, d.period, is_last), font_reg(TEXT_CAPTION), p.text_secondary);
        }
    }
    ui.add_space(2.0);
    let row_h = 26.0;
    let max_h = 11.0 * row_h + 4.0;
    style_floating_scroll(ui, p);
    let mut selected_click: Option<String> = None;
    egui::ScrollArea::vertical()
        .id_salt("wd_heat_scroll")
        .max_height(max_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(row_w);
            if visible.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if ru {
                        "Нет целей под выбранный фильтр"
                    } else {
                        "No targets match the filter"
                    })
                    .font(font_reg(TEXT_MUTED))
                    .color(p.text_secondary),
                );
                return;
            }
            for (idx, t) in &visible {
                let s = stat_of(*idx);
                let host = t.host();
                let is_sel = d
                    .selected_target
                    .as_deref()
                    .map_or(false, |h| h == host.as_str());
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(row_w - 2.0, row_h),
                    Sense::click(),
                );
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let painter = ui.painter_at(rect);
                if is_sel {
                    painter.rect_filled(rect, Rounding::same(5.0), alpha(p.warning, 26));
                    painter.rect_stroke(
                        rect,
                        Rounding::same(5.0),
                        Stroke::new(1.0_f32, alpha(p.warning, 95)),
                    );
                } else if resp.hovered() {
                    painter.rect_filled(rect, Rounding::same(5.0), alpha(p.accent, 14));
                }
                let x0 = rect.left();
                let cy = rect.center().y;
                let color = series_color(t, *idx);
                let dot = egui::Rect::from_center_size(egui::pos2(x0 + 10.0, cy), egui::vec2(7.0, 7.0));
                painter.circle_filled(dot.center(), 3.5, color);
                let tag = if t.group == core::TargetGroup::Service && rule.is_required(&t.id) {
                    Some((t_req, true))
                } else if !t.builtin {
                    Some((t_own, false))
                } else if t.group == core::TargetGroup::Service {
                    Some((t_opt, false))
                } else {
                    None
                };
                let tag_w = tag
                    .map(|(txt, _)| {
                        ui.fonts(|f| {
                            f.layout_no_wrap(txt.to_string(), font_semi(TEXT_CAPTION), p.text_secondary)
                                .size()
                                .x
                        }) + 10.0
                    })
                    .unwrap_or(0.0);
                let name_max = (name_w - 26.0 - if tag_w > 0.0 { tag_w + 6.0 } else { 0.0 }).max(30.0);
                let name_font = font_reg(TEXT_BODY);
                let name = fit_text(ui, &t.name, name_font.clone(), name_max);
                let gal = line_galley(ui, &name, name_font, p.text);
                let ng_w = gal.size().x;
                painter.galley(egui::pos2(x0 + 20.0, cy - gal.size().y * 0.5), gal, p.text);
                if let Some((txt, req)) = tag {
                    paint_role_tag(&painter, ui, p, x0 + 20.0 + ng_w + 6.0, cy, txt, req);
                }
                // Availability
                let (pct_txt, pct_col) = match target_avail_pct(s) {
                    None => ("—".to_string(), p.text_secondary),
                    Some(av) => {
                        let txt = format!("{}%", number_ru(&format!("{:.1}", av), ru));
                        let col = if s.fails == 0 {
                            p.success
                        } else if av < 97.0 {
                            p.error
                        } else {
                            p.warning
                        };
                        (txt, col)
                    }
                };
                paint_text_clipped(
                    &painter,
                    ui,
                    egui::Rect::from_min_size(
                        egui::pos2(x0 + name_w + gap, rect.top()),
                        egui::vec2(pct_w, rect.height()),
                    ),
                    &pct_txt,
                    font_semi(TEXT_CAPTION),
                    pct_col,
                    egui::Align2::RIGHT_CENTER,
                );
                paint_text_clipped(
                    &painter,
                    ui,
                    egui::Rect::from_min_size(
                        egui::pos2(x0 + name_w + pct_w + gap * 2.0, rect.top()),
                        egui::vec2(fail_w, rect.height()),
                    ),
                    &s.fails.to_string(),
                    font_reg(TEXT_CAPTION),
                    if s.fails > 0 { p.warning } else { p.text_secondary },
                    egui::Align2::RIGHT_CENTER,
                );
                // Cells
                let cells = heat_cells_for(hist, &host, d.period, now);
                let cx0 = x0 + cells_x;
                for (bi, state) in cells.iter().enumerate() {
                    let cr = egui::Rect::from_min_size(
                        egui::pos2(cx0 + bi as f32 * (cell_w + cell_gap), cy - 5.5),
                        egui::vec2(cell_w, 11.0),
                    );
                    match *state {
                        1 => {
                            painter.rect_filled(cr, Rounding::same(2.0), alpha(p.success, 200));
                        }
                        2 => {
                            painter.rect_filled(cr, Rounding::same(2.0), p.warning);
                        }
                        3 => {
                            painter.rect_filled(cr, Rounding::same(2.0), p.error);
                        }
                        _ => {
                            painter.rect_filled(cr, Rounding::same(2.0), alpha(p.border, 90));
                        }
                    }
                }
                if resp.clicked() {
                    selected_click = Some(host.clone());
                }
                let _ = resp.on_hover_text(format!(
                    "{} · {} · {}",
                    t.name,
                    t.host(),
                    ms_text(ru, s.avg_ms)
                ));
            }
        });
    if let Some(h) = selected_click {
        d.selected_target = Some(h);
    }

    // Footer: count and colour legend.
    ui.add_space(3.0);
    let shown = visible.len();
    let total = enabled.len();
    let t_shown = if ru {
        format!("Показаны {shown} из {total}")
    } else {
        format!("Showing {shown} of {total}")
    };
    let legend = [
        (alpha(p.success, 200), if ru { "всё хорошо" } else { "all good" }),
        (p.warning, if ru { "часть проверок не прошла" } else { "some checks failed" }),
        (p.error, if ru { "сбой" } else { "failure" }),
        (alpha(p.border, 110), if ru { "нет данных" } else { "no data" }),
    ];
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t_shown)
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (col, label) in legend.iter().rev() {
                ui.label(
                    RichText::new(*label)
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                );
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 8.0), Sense::hover());
                ui.painter().rect_filled(r, Rounding::same(2.0), *col);
                ui.add_space(6.0);
            }
        });
    });
}

fn targets_host(enabled: &[(usize, &core::TargetDef)], idx: usize) -> String {
    enabled
        .iter()
        .find(|(i, _)| *i == idx)
        .map(|(_, t)| t.host())
        .unwrap_or_default()
}

fn axis_ts(now: u64, period: core::Period, frac: f32, is_last: bool) -> u64 {
    if is_last {
        return now;
    }
    let secs = period.secs();
    now.saturating_sub(secs) + (secs as f32 * frac) as u64
}

#[allow(clippy::too_many_arguments)]
fn overview_selected_chart_ui(
    ui: &mut egui::Ui,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    enabled: &[(usize, &core::TargetDef)],
    stats: &[core::TargetStat],
    rule: &core::SuccessRule,
    p: &Palette,
    ru: bool,
    now: u64,
) {
    let Some(host) = d.selected_target.clone() else {
        return;
    };
    let Some((idx, t)) = enabled
        .iter()
        .find(|(_, t)| t.host() == host)
        .copied()
    else {
        return;
    };
    let s = &stats[idx];
    let color = series_color(t, idx);
    modal_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            let title = if ru {
                format!("{} · задержка {}", t.name, period_label(ru, d.period))
            } else {
                format!("{} · latency {}", t.name, period_label(ru, d.period))
            };
            ui.label(
                RichText::new(title)
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
            );
            let role = if t.group == core::TargetGroup::Service && rule.is_required(&t.id) {
                Some(if ru { "обязательная" } else { "required" })
            } else if !t.builtin {
                Some(if ru { "своя" } else { "custom" })
            } else if rule.is_soft() {
                None
            } else if t.group == core::TargetGroup::Service {
                Some(if ru { "дополнительная" } else { "optional" })
            } else {
                None
            };
            if let Some(role) = role {
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), Sense::hover());
                let _ = r;
                let req = role == (if ru { "обязательная" } else { "required" });
                egui::Frame::none()
                    .fill(if req { alpha(p.warning, 32) } else { alpha(p.accent, 18) })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if req { alpha(p.warning, 120) } else { alpha(p.accent, 70) },
                    ))
                    .rounding(Rounding::same(4.0))
                    .inner_margin(Margin::symmetric(6.0, 1.5))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(role)
                                .font(font_semi(TEXT_CAPTION))
                                .color(if req { p.warning } else { p.text_secondary }),
                        );
                    });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let link_label = if ru {
                    "Открыть разбор проверок →"
                } else {
                    "Open check details →"
                };
                let link = ui
                    .add(
                        egui::Label::new(
                            RichText::new(link_label)
                                .font(font_semi(TEXT_MUTED))
                                .color(p.accent),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    // Jump to the latest check where this target failed, or
                    // the latest check mentioning it at all.
                    let mut pick: Option<usize> = None;
                    for (i, c) in hist.checks.iter().enumerate() {
                        let Some(pb) = c.targets.iter().find(|x| x.host == host) else {
                            continue;
                        };
                        if !pb.ok {
                            pick = Some(i);
                            break;
                        }
                        if pick.is_none() {
                            pick = Some(i);
                        }
                    }
                    d.tab = 1;
                    d.filter = 0;
                    d.selected_check = pick;
                }
                ui.add_space(10.0);
                let pct = match target_avail_pct(s) {
                    None => "—".to_string(),
                    Some(av) => format!("{}%", number_ru(&format!("{:.1}", av), ru)),
                };
                let stats_txt = if ru {
                    format!(
                        "{} · сбоев {} · ср. {} · худший {}",
                        pct,
                        s.fails,
                        ms_text(ru, s.avg_ms),
                        ms_text(ru, s.worst_ms)
                    )
                } else {
                    format!(
                        "{} · fails {} · avg {} · worst {}",
                        pct,
                        s.fails,
                        ms_text(ru, s.avg_ms),
                        ms_text(ru, s.worst_ms)
                    )
                };
                ui.label(
                    RichText::new(stats_txt)
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                );
            });
        });
        ui.add_space(2.0);
        paint_series_chart(
            ui,
            hist,
            &[(host.as_str(), color)],
            d.period,
            now,
            p,
            ru,
            132.0,
            true,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn overview_lines_ui(
    ui: &mut egui::Ui,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    enabled: &[(usize, &core::TargetDef)],
    stats: &[core::TargetStat],
    rule: &core::SuccessRule,
    p: &Palette,
    ru: bool,
    now: u64,
) {
    let stat_of = |idx: usize| -> &core::TargetStat { &stats[idx] };
    // Initial selection: required services + problem targets (up to 8).
    if !d.line_ready {
        d.line_ready = true;
        if d.line_selected.is_empty() {
            let mut picked: Vec<usize> = Vec::new();
            if !rule.is_soft() {
                for (idx, t) in enabled {
                    if t.group == core::TargetGroup::Service && rule.is_required(&t.id) {
                        picked.push(*idx);
                    }
                }
            }
            let mut problems: Vec<(usize, u32)> = enabled
                .iter()
                .filter(|(idx, _)| stat_of(*idx).fails > 0)
                .map(|(idx, _)| (*idx, stat_of(*idx).fails))
                .collect();
            problems.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            for (idx, _) in problems {
                if !picked.contains(&idx) {
                    picked.push(idx);
                }
            }
            if picked.is_empty() {
                for (idx, t) in enabled {
                    if t.group == core::TargetGroup::Base {
                        picked.push(*idx);
                    }
                }
            }
            if picked.is_empty() {
                picked.push(enabled[0].0);
            }
            picked.truncate(8);
            d.line_selected = picked
                .into_iter()
                .map(|idx| targets_host(enabled, idx))
                .collect();
        }
    }
    // Drop hosts that no longer exist / are disabled, dedupe, cap at 8.
    let mut clean: Vec<String> = Vec::new();
    for h in d.line_selected.drain(..) {
        if clean.len() >= 8 {
            break;
        }
        if enabled.iter().any(|(_, t)| t.host() == h) && !clean.contains(&h) {
            clean.push(h);
        }
    }
    d.line_selected = clean;

    // Chips = legend + controls. Wrapping is done manually: a chip is an
    // egui Frame, and outer Frame allocations do not participate in
    // `horizontal_wrapped`, so at 1024×800 a long chip row would widen the
    // whole modal past the screen instead of wrapping.
    let mut remove: Option<String> = None;
    let mut plus_resp: Option<egui::Response> = None;
    let gap = 6.0_f32;
    let row_w = ui.available_width();
    let mut chips: Vec<(String, String, f32)> = Vec::new();
    for h in &d.line_selected {
        let Some((idx, t)) = enabled.iter().find(|(_, t)| t.host() == *h).copied() else {
            continue;
        };
        let s = stat_of(idx);
        let pct = match target_avail_pct(s) {
            None => "—".to_string(),
            Some(av) => format!("{}%", number_ru(&format!("{:.1}", av), ru)),
        };
        let label = format!("{} {pct}", t.name);
        let w = overview_chip_width(ui, &label, true);
        chips.push((h.clone(), label, w));
    }
    let gw_label = if ru { "Шлюз" } else { "Gateway" };
    let gw_w = overview_chip_width(ui, gw_label, false);
    // The add button is a compact "+" chip: the same height as the selected
    // target chips; clicking it opens the target picker under the button.
    let cap_h = ui.fonts(|f| {
        f.layout_no_wrap("Ag".to_owned(), font_reg(TEXT_CAPTION), Color32::WHITE)
            .size()
            .y
    });
    let chip_h = cap_h + 8.0;
    let plus_w = chip_h + 6.0;
    let n_chips = chips.len();
    let add_id = n_chips + 1;
    let item_w = |id: usize| -> f32 {
        if id < n_chips {
            chips[id].2
        } else if id == n_chips {
            gw_w
        } else {
            plus_w
        }
    };
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row: Vec<usize> = Vec::new();
    let mut used = 0.0_f32;
    for id in 0..=add_id {
        let w = item_w(id);
        let needed = if row.is_empty() { w } else { used + gap + w };
        if !row.is_empty() && needed > row_w + 0.5 {
            rows.push(std::mem::take(&mut row));
            used = 0.0;
        }
        used += if row.is_empty() { w } else { gap + w };
        row.push(id);
    }
    if !row.is_empty() {
        rows.push(row);
    }
    let picker_id = ui.make_persistent_id("wd_line_picker");
    let picker_active = ui.memory(|m| m.is_popup_open(picker_id));
    let plus_tip = if ru {
        "Добавить цель на график"
    } else {
        "Add a target to the chart"
    };
    for ids in rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(gap, 6.0);
            for id in ids {
                if id < n_chips {
                    let (host, label, _) = &chips[id];
                    if let Some((idx, t)) = enabled
                        .iter()
                        .find(|(_, t)| t.host() == *host)
                        .copied()
                    {
                        if overview_chip(ui, p, label, series_color(t, idx), true) {
                            remove = Some(host.clone());
                        }
                    }
                } else if id == n_chips {
                    // The gateway line is always shown.
                    let _ = overview_chip(ui, p, gw_label, gateway_color(), false);
                } else {
                    let resp = overview_add_chip(ui, p, chip_h, picker_active, plus_tip);
                    if resp.clicked() {
                        let opening = !ui.memory(|m| m.is_popup_open(picker_id));
                        ui.memory_mut(|m| m.toggle_popup(picker_id));
                        if opening {
                            d.line_search.clear();
                        }
                    }
                    plus_resp = Some(resp);
                }
            }
        });
    }
    if let Some(h) = remove {
        d.line_selected.retain(|x| x != &h);
    }
    // Target picker: our own popup Area right-aligned to the "+" chip (then
    // clamped to the screen), so near the window's right edge it stays fully
    // visible (egui's popup_below_widget is always left-aligned to the widget).
    let picker_open = ui.memory(|m| m.is_popup_open(picker_id));
    if picker_open {
        if let Some(anchor) = plus_resp {
            if let Some(h) = line_picker_popup(
                ui,
                p,
                ru,
                &anchor,
                picker_id,
                &d.line_selected,
                enabled,
                stats,
                &mut d.line_search,
            ) {
                if d.line_selected.len() < 8 && !d.line_selected.contains(&h) {
                    d.line_selected.push(h);
                    d.line_search.clear();
                }
                ui.memory_mut(|m| m.close_popup());
            }
        }
    }
    ui.add_space(4.0);

    // Build series: selected targets (stable colour = index in all targets)
    // plus the gateway line. `keys` owns the host strings used as history keys.
    let keys: Vec<String> = d.line_selected.clone();
    let gw_key = core::WD_GATEWAY_KEY.to_string();
    let mut series_refs: Vec<(&str, Color32)> = Vec::new();
    for h in &keys {
        if let Some((idx, _)) = enabled.iter().find(|(_, t)| t.host() == *h) {
            series_refs.push((h.as_str(), target_color(*idx)));
        }
    }
    series_refs.push((gw_key.as_str(), gateway_color()));
    if d.line_selected.is_empty() {
        let h = 205.0;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::hover());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if ru {
                "Выберите цели для графика кнопкой «+ Добавить цель»"
            } else {
                "Pick targets for the chart with “+ Add target”"
            },
            font_reg(TEXT_MUTED),
            p.text_secondary,
        );
    } else {
        paint_series_chart(
            ui,
            hist,
            &series_refs,
            d.period,
            now,
            p,
            ru,
            205.0,
            false,
        );
    }
    ui.add_space(3.0);
    ui.label(
        RichText::new(if ru {
            "Цвет линии совпадает с точкой в чипе и в списке целей. Красные крестики внизу — срезы со сбоем; разрыв линии — нет данных."
        } else {
            "The line colour matches the dot in the chip and in the target list. Red crosses at the bottom mark failed slices; a gap means no data."
        })
        .font(font_reg(TEXT_CAPTION))
        .color(p.text_secondary),
    );
}

#[derive(Clone, Copy)]
struct ChecksCols {
    time: f32,
    result: f32,
    internet: f32,
    required: f32,
    optional: f32,
    gw: f32,
    bypass: f32,
    avg: f32,
    action: f32,
    link: f32,
    gap: f32,
}

fn checks_cols(avail: f32) -> ChecksCols {
    let gap = 6.0;
    let time = 62.0;
    let result = 108.0;
    let internet = 64.0;
    let required = 58.0;
    let optional = 58.0;
    let gw = 44.0;
    let bypass = (avail * 0.09).clamp(74.0, 104.0);
    let avg = 56.0;
    let link = 56.0;
    let fixed =
        time + result + internet + required + optional + gw + bypass + avg + link + gap * 9.0;
    let action = (avail - fixed).max(80.0);
    ChecksCols {
        time,
        result,
        internet,
        required,
        optional,
        gw,
        bypass,
        avg,
        action,
        link,
        gap,
    }
}

fn card_kv_row(ui: &mut egui::Ui, p: &Palette, k: &str, v: &str, color: Option<Color32>, mono: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let kw = rect.width() * 0.40;
    let kf = font_reg(TEXT_CAPTION);
    let kfit = fit_text(ui, k, kf.clone(), kw);
    let kg = line_galley(ui, &kfit, kf, p.text_secondary);
    painter.with_clip_rect(rect).galley(
        egui::pos2(rect.left(), rect.center().y - kg.size().y * 0.5),
        kg,
        p.text_secondary,
    );
    let vrect = egui::Rect::from_min_max(egui::pos2(rect.left() + kw + 8.0, rect.top()), rect.max);
    let vfont = if mono {
        font_mono(TEXT_CAPTION)
    } else {
        font_reg(TEXT_CAPTION)
    };
    paint_text_clipped(
        &painter,
        ui,
        vrect,
        v,
        vfont,
        color.unwrap_or(p.text),
        egui::Align2::RIGHT_CENTER,
    );
}

fn check_tally(
    c: &core::CheckRecord,
    targets: &[core::TargetDef],
    rule: &core::SuccessRule,
) -> core::RuleTally {
    let mut bools: Vec<bool> = Vec::new();
    for t in targets.iter().filter(|t| t.enabled) {
        let host = t.host();
        let ok = c
            .targets
            .iter()
            .find(|p| p.host == host)
            .map_or(false, |p| p.ok);
        bools.push(ok);
    }
    core::evaluate_rule(targets, rule, Some(&bools))
}

fn group_count_text(t: &core::GroupTally) -> String {
    if t.total == 0 {
        "—".to_string()
    } else {
        format!("{}/{}", t.ok, t.total)
    }
}

/// Human summary of the rule evaluation for the decision card:
/// "интернет 2/2 · обязательные 2/2 · дополнительные 38/46 (нужно ≥ 24 · замечание)".
fn check_rule_line(ru: bool, rule: &core::SuccessRule, t: &core::RuleTally) -> String {
    let mut parts: Vec<String> = Vec::new();
    if t.internet.total > 0 {
        parts.push(if ru {
            format!("интернет {}/{}", t.internet.ok, t.internet.total)
        } else {
            format!("internet {}/{}", t.internet.ok, t.internet.total)
        });
    }
    if rule.is_soft() {
        if t.optional.total > 0 {
            parts.push(if ru {
                format!("сервисы {}/{}", t.optional.ok, t.optional.total)
            } else {
                format!("services {}/{}", t.optional.ok, t.optional.total)
            });
        }
    } else {
        if t.required.total > 0 {
            parts.push(if ru {
                format!("обяз. {}/{}", t.required.ok, t.required.total)
            } else {
                format!("req. {}/{}", t.required.ok, t.required.total)
            });
        }
        if t.optional.total > 0 {
            if rule.optional == core::OPTIONAL_IGNORE {
                parts.push(if ru {
                    format!("доп. {} не учтены", t.optional.total)
                } else {
                    format!("opt. {} ignored", t.optional.total)
                });
            } else {
                parts.push(if ru {
                    format!("доп. {}/{}", t.optional.ok, t.optional.total)
                } else {
                    format!("opt. {}/{}", t.optional.ok, t.optional.total)
                });
            }
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(" · ")
    }
}

#[allow(clippy::too_many_arguments)]
fn checks_tab_ui(
    ui: &mut egui::Ui,
    d: &mut WatchdogDetailState,
    hist: &core::WatchdogHistory,
    targets: &[core::TargetDef],
    rule: &core::SuccessRule,
    gateway_ip: &str,
    p: &Palette,
    ru: bool,
) {
    let l_owned = |r: &str, e: &str| if ru { r.to_string() } else { e.to_string() };
    ui.horizontal_wrapped(|ui| {
        for (f, label, count) in [
            (0u8, l_owned("Все", "All"), hist.checks.len()),
            (
                1,
                l_owned("Ошибки", "Failures"),
                hist.checks.iter().filter(|c| !c.ok).count(),
            ),
            (
                2,
                l_owned("Действия", "Actions"),
                hist.checks.iter().filter(|c| !c.action.is_empty()).count(),
            ),
        ] {
            let text = format!("{label}  {count}");
            if draw_btn(
                ui,
                p,
                &text,
                if d.filter == f {
                    BtnKind::Primary
                } else {
                    BtnKind::Normal
                },
                true,
            ) {
                d.filter = f;
            }
            ui.add_space(4.0);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(l_owned(
                    "показаны последние 300 проверок",
                    "last 300 checks are shown",
                ))
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
            );
        });
    });
    ui.add_space(6.0);
    if hist.checks.is_empty() {
        ui.label(
            RichText::new(l_owned(
                "Проверок пока нет — они появятся после запуска обхода.",
                "No checks yet — they will appear once the bypass is running.",
            ))
            .font(font_reg(TEXT_MUTED))
            .color(p.text_secondary),
        );
        return;
    }
    let cols = checks_cols(ui.available_width());
    let header_h = 26.0;
    let (hrect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), header_h), Sense::hover());
    {
        let painter = ui.painter_at(hrect);
        let mut x = hrect.left();
        let mut cell = |w: f32, text: &str| {
            let r = egui::Rect::from_min_size(
                egui::pos2(x, hrect.top()),
                egui::vec2(w, hrect.height()),
            );
            paint_text_clipped(
                &painter,
                ui,
                r,
                text,
                font_semi(TEXT_CAPTION),
                p.text_secondary,
                egui::Align2::LEFT_CENTER,
            );
            x += w + cols.gap;
        };
        cell(cols.time, if ru { "Время" } else { "Time" });
        cell(cols.result, if ru { "Итог" } else { "Result" });
        cell(cols.internet, if ru { "Интернет" } else { "Internet" });
        cell(cols.required, if ru { "Обязат." } else { "Required" });
        cell(cols.optional, if ru { "Дополн." } else { "Optional" });
        cell(cols.gw, if ru { "Шлюз" } else { "GW" });
        cell(cols.bypass, if ru { "Обход" } else { "Bypass" });
        cell(cols.avg, if ru { "Ср. мс" } else { "Avg ms" });
        cell(cols.action, if ru { "Действие" } else { "Action" });
        cell(cols.link, "");
        painter.hline(
            hrect.x_range(),
            hrect.bottom() - 1.0,
            Stroke::new(1.0_f32, p.border),
        );
    }
    let mut toggle: Option<usize> = None;
    let row_h = 36.0;
    let t_warn = if ru { "с замечанием" } else { "warning" };
    let t_ok = if ru { "успех" } else { "ok" };
    let t_fail = if ru { "сбой" } else { "failed" };
    for (idx, c) in hist.checks.iter().enumerate() {
        if d.filter == 1 && c.ok {
            continue;
        }
        if d.filter == 2 && c.action.is_empty() {
            continue;
        }
        let selected = d.selected_check == Some(idx);
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), row_h),
            Sense::click(),
        );
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let painter = ui.painter_at(rect);
        if selected {
            painter.rect_filled(rect, Rounding::ZERO, alpha(p.warning, 18));
        } else if resp.hovered() {
            painter.rect_filled(rect, Rounding::ZERO, alpha(p.accent, 12));
        }
        painter.hline(
            rect.x_range(),
            rect.bottom() - 1.0,
            Stroke::new(1.0_f32, alpha(p.border, 120)),
        );
        let cy = rect.center().y;
        let mut x = rect.left();
        let mut next = |w: f32| -> egui::Rect {
            let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
            x += w + cols.gap;
            r
        };
        // Time
        let r = next(cols.time);
        paint_text_clipped(
            &painter,
            ui,
            r,
            &hms(c.time),
            font_mono(TEXT_CAPTION),
            p.text_secondary,
            egui::Align2::LEFT_CENTER,
        );
        // Result
        let r = next(cols.result);
        let (res_txt, res_col) = if c.ok && c.degraded {
            (format!("✓ {t_warn}"), p.warning)
        } else if c.ok {
            (format!("✓ {t_ok}"), p.success)
        } else {
            (format!("✕ {t_fail}"), p.error)
        };
        paint_text_clipped(
            &painter,
            ui,
            r,
            &res_txt,
            font_semi(TEXT_CAPTION),
            res_col,
            egui::Align2::LEFT_CENTER,
        );
        // Group summaries
        let tally = check_tally(c, targets, rule);
        let r = next(cols.internet);
        let internet_col = if tally.internet.total == 0 {
            p.text_secondary
        } else if tally.internet.met {
            p.success
        } else {
            p.error
        };
        paint_text_clipped(
            &painter,
            ui,
            r,
            &group_count_text(&tally.internet),
            font_reg(TEXT_CAPTION),
            internet_col,
            egui::Align2::LEFT_CENTER,
        );
        let r = next(cols.required);
        let required_col = if tally.required.total == 0 {
            p.text_secondary
        } else if tally.required.met {
            p.success
        } else {
            p.error
        };
        paint_text_clipped(
            &painter,
            ui,
            r,
            &group_count_text(&tally.required),
            font_reg(TEXT_CAPTION),
            required_col,
            egui::Align2::LEFT_CENTER,
        );
        let r = next(cols.optional);
        let (opt_txt, opt_col) = if tally.optional.total == 0
            || (!rule.is_soft() && rule.optional == core::OPTIONAL_IGNORE)
        {
            ("—".to_string(), p.text_secondary)
        } else if tally.optional.met {
            (group_count_text(&tally.optional), p.success)
        } else if rule.is_soft() {
            (group_count_text(&tally.optional), p.error)
        } else {
            (group_count_text(&tally.optional), p.warning)
        };
        paint_text_clipped(
            &painter,
            ui,
            r,
            &opt_txt,
            font_reg(TEXT_CAPTION),
            opt_col,
            egui::Align2::LEFT_CENTER,
        );
        // Gateway
        let r = next(cols.gw);
        let (gw_txt, gw_col) = if c.gateway_ok {
            (
                format!("✓ {}", c.gateway_ms.map(|v| v.to_string()).unwrap_or_default()),
                p.success,
            )
        } else {
            ("✕".to_string(), p.error)
        };
        paint_text_clipped(&painter, ui, r, &gw_txt, font_reg(TEXT_CAPTION), gw_col, egui::Align2::LEFT_CENTER);
        // Bypass (two lines)
        let r = next(cols.bypass);
        let mode = if c.bypass_mode == "service" {
            if ru { "служба" } else { "service" }
        } else if c.bypass_mode == "manual" {
            if ru { "вручную" } else { "manual" }
        } else {
            "—"
        };
        let top_r = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), cy + 1.0));
        let bot_r = egui::Rect::from_min_max(egui::pos2(r.left(), cy + 1.0), r.max);
        paint_text_clipped(
            &painter,
            ui,
            top_r,
            mode,
            font_reg(TEXT_CAPTION),
            if c.bypass_mode.is_empty() { p.text_secondary } else { p.text },
            egui::Align2::LEFT_CENTER,
        );
        if !c.strategy.is_empty() {
            paint_text_clipped(
                &painter,
                ui,
                bot_r,
                &c.strategy,
                font_reg(TEXT_CAPTION),
                p.text_secondary,
                egui::Align2::LEFT_CENTER,
            );
        }
        // Average latency
        let r = next(cols.avg);
        paint_text_clipped(
            &painter,
            ui,
            r,
            &ms_text(ru, c.avg_ms),
            font_reg(TEXT_CAPTION),
            if c.avg_ms.is_some() { p.text } else { p.text_secondary },
            egui::Align2::LEFT_CENTER,
        );
        // Watchdog action
        let r = next(cols.action);
        let act = action_code_text(ru, &c.action);
        paint_text_clipped(
            &painter,
            ui,
            r,
            &act,
            font_reg(TEXT_CAPTION),
            if c.action.is_empty() { p.text_secondary } else { p.warning },
            egui::Align2::LEFT_CENTER,
        );
        // Details link
        let r = next(cols.link);
        paint_text_clipped(
            &painter,
            ui,
            r,
            if selected {
                if ru { "Скрыть" } else { "Hide" }
            } else if ru {
                "Разбор"
            } else {
                "Open"
            },
            font_semi(TEXT_CAPTION),
            if selected { p.warning } else { p.accent },
            egui::Align2::RIGHT_CENTER,
        );
        if resp.clicked() {
            toggle = Some(idx);
        }
        if selected {
            check_detail_cards_ui(ui, p, ru, c, targets, rule, gateway_ip);
        }
    }
    if let Some(idx) = toggle {
        d.selected_check = if d.selected_check == Some(idx) {
            None
        } else {
            Some(idx)
        };
    }
}

fn check_summary_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    value: &str,
    color: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let lw = rect.width() * 0.52;
    paint_text_clipped(
        &painter,
        ui,
        egui::Rect::from_min_size(rect.min, egui::vec2(lw, rect.height())),
        label,
        font_reg(TEXT_CAPTION),
        p.text_secondary,
        egui::Align2::LEFT_CENTER,
    );
    paint_text_clipped(
        &painter,
        ui,
        egui::Rect::from_min_max(egui::pos2(rect.left() + lw, rect.top()), rect.max),
        value,
        font_semi(TEXT_CAPTION),
        color,
        egui::Align2::RIGHT_CENTER,
    );
}

fn detail_card_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    let painter = ui.painter_at(rect);
    paint_text_clipped(
        &painter,
        ui,
        rect,
        text,
        font_semi(TEXT_CAPTION),
        p.text_secondary,
        egui::Align2::LEFT_CENTER,
    );
}

#[allow(clippy::too_many_arguments)]
fn check_detail_cards_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    ru: bool,
    c: &core::CheckRecord,
    targets: &[core::TargetDef],
    rule: &core::SuccessRule,
    gateway_ip: &str,
) {
    let enabled: Vec<&core::TargetDef> = targets.iter().filter(|t| t.enabled).collect();
    let tally = check_tally(c, targets, rule);
    let title_h = 20.0;
    let summary_h = 20.0;
    let list_h = 132.0;
    let sep_h = 9.0;
    let card1_h = title_h + summary_h * 3.0 + sep_h + list_h;
    let row_h = 20.0;
    let bypass_h = title_h + 5.0 * row_h;
    let decision_h = title_h + 3.0 * row_h;
    let avail = ui.available_width();
    let gap = 8.0;
    // Three equal-height cards need enough width for the rule summary; on a
    // narrow window (1024×800) they stack vertically instead.
    let three = avail >= 980.0;
    let col_w = ((avail - gap * 2.0) / 3.0).max(200.0);

    let mode = if c.bypass_mode == "service" {
        if ru { "служба" } else { "service" }
    } else if c.bypass_mode == "manual" {
        if ru { "вручную" } else { "manual" }
    } else {
        "—"
    };
    let mut failure = if c.ok {
        if c.degraded {
            if ru {
                "нет обязательных сбоев · есть замечание"
            } else {
                "no required failures · warning"
            }
            .to_string()
        } else if ru {
            "нет — проверка успешна".to_string()
        } else {
            "none — check passed".to_string()
        }
    } else if !c.gateway_ok {
        if ru {
            "шлюз недоступен (ARP)".to_string()
        } else {
            "gateway unreachable (ARP)".to_string()
        }
    } else {
        let okc = c.targets.iter().filter(|t| t.ok).count();
        if ru {
            format!("ответили {okc} из {} целей", c.targets.len())
        } else {
            format!("{okc} of {} targets answered", c.targets.len())
        }
    };
    if c.strategy.is_empty() && !c.ok {
        failure.push_str(if ru {
            " · обход не запущен"
        } else {
            " · bypass not running"
        });
    }
    let mut action_text = action_code_text(ru, &c.action);
    if c.action.is_empty() {
        action_text = if ru {
            "— (не требуется)"
        } else {
            "— (not required)"
        }
        .to_string();
    }
    let rule_txt = check_rule_line(ru, rule, &tally);
    let rule_col = if c.ok && c.degraded {
        p.warning
    } else if c.ok {
        p.success
    } else {
        p.error
    };
    let gw_key = if gateway_ip.is_empty() {
        if ru {
            "шлюз"
        } else {
            "gateway"
        }
    } else {
        gateway_ip
    };
    let (gv, gc) = if c.gateway_ok {
        (
            if ru {
                format!("✓ доступен · ARP {}", ms_text(ru, c.gateway_ms))
            } else {
                format!("✓ reachable · ARP {}", ms_text(ru, c.gateway_ms))
            },
            p.success,
        )
    } else {
        (
            if ru {
                "✕ недоступен (ARP)".to_string()
            } else {
                "✕ unreachable (ARP)".to_string()
            },
            p.error,
        )
    };
    let (proc, pcol) = if c.bypass_mode.is_empty() {
        (
            if ru { "не запущен" } else { "not running" },
            p.text_secondary,
        )
    } else if c.bypass_mode == "service" {
        (
            if ru { "служба запущена" } else { "service running" },
            p.success,
        )
    } else {
        (
            if ru { "winws запущен" } else { "winws running" },
            p.success,
        )
    };

    let card_frame = |ui: &mut egui::Ui,
                      width: f32,
                      own_h: f32,
                      body: &mut dyn FnMut(&mut egui::Ui)| {
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(9.0))
            .inner_margin(Margin::symmetric(11.0, 9.0))
            .show(ui, |ui| {
                ui.set_width((width - 22.0).max(100.0));
                if three {
                    ui.set_min_height(card1_h);
                }
                body(ui);
                if three && own_h < card1_h {
                    ui.add_space(card1_h - own_h);
                }
            });
    };
    let t_internet = if ru { "Интернет" } else { "Internet" };
    let t_required = if ru { "Обязательные" } else { "Required" };
    let t_optional = if ru {
        if rule.is_soft() {
            "Сервисы обхода"
        } else {
            "Дополнительные"
        }
    } else if rule.is_soft() {
        "Bypass services"
    } else {
        "Optional"
    };
    let t_ignored = if ru { "не учитываются" } else { "ignored" };
    let t_na = "—";
    let mut body_targets = |ui: &mut egui::Ui| {
        detail_card_title(ui, p, if ru { "ЦЕЛИ ПРОВЕРКИ" } else { "PROBE TARGETS" });
        let internet_val = group_count_text(&tally.internet);
        let internet_col = if tally.internet.total == 0 {
            p.text_secondary
        } else if tally.internet.met {
            p.success
        } else {
            p.error
        };
        check_summary_row(ui, p, t_internet, &internet_val, internet_col);
        let (req_val, req_col) = if tally.required.total == 0 {
            (t_na.to_string(), p.text_secondary)
        } else {
            (
                group_count_text(&tally.required),
                if tally.required.met { p.success } else { p.error },
            )
        };
        check_summary_row(ui, p, t_required, &req_val, req_col);
        let (opt_val, opt_col) = if tally.optional.total == 0 {
            (t_na.to_string(), p.text_secondary)
        } else if !rule.is_soft() && rule.optional == core::OPTIONAL_IGNORE {
            (t_ignored.to_string(), p.text_secondary)
        } else {
            (
                group_count_text(&tally.optional),
                if tally.optional.met {
                    p.success
                } else if rule.is_soft() {
                    p.error
                } else {
                    p.warning
                },
            )
        };
        check_summary_row(ui, p, t_optional, &opt_val, opt_col);
        draw_separator(ui, p, 2.0, 6.0);
        style_floating_scroll(ui, p);
        egui::ScrollArea::vertical()
            .id_salt("wd_check_targets_scroll")
            .max_height(list_h)
            .min_scrolled_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 12.0).max(80.0));
                for t in &enabled {
                    let host = t.host();
                    let (v, col) = match c.targets.iter().find(|x| x.host == host) {
                        Some(x) if x.ok => (format!("✓ {}", ms_text(ru, x.ms)), p.success),
                        Some(x) if x.timeout => (
                            if ru {
                                "✕ нет ответа, 4 с".to_string()
                            } else {
                                "✕ no response, 4 s".to_string()
                            },
                            p.error,
                        ),
                        Some(_) => ("—".to_string(), p.text_secondary),
                        None => (
                            if ru {
                                "— не проверялась"
                            } else {
                                "— not checked"
                            }
                            .to_string(),
                            p.text_secondary,
                        ),
                    };
                    card_kv_row(ui, p, &host, &v, Some(col), false);
                }
                let gw_ok_value = gv.as_str();
                card_kv_row(ui, p, gw_key, gw_ok_value, Some(gc), false);
            });
    };
    let mut body_bypass = |ui: &mut egui::Ui| {
        detail_card_title(
            ui,
            p,
            if ru {
                "СОСТОЯНИЕ ОБХОДА"
            } else {
                "BYPASS STATE"
            },
        );
        card_kv_row(
            ui,
            p,
            if ru {
                "Способ запуска"
            } else {
                "Launch method"
            },
            mode,
            None,
            false,
        );
        card_kv_row(
            ui,
            p,
            if ru { "Стратегия" } else { "Strategy" },
            if c.strategy.is_empty() {
                "—"
            } else {
                &c.strategy
            },
            None,
            false,
        );
        card_kv_row(
            ui,
            p,
            if ru { "Процесс" } else { "Process" },
            proc,
            Some(pcol),
            false,
        );
        card_kv_row(
            ui,
            p,
            if ru { "Сеть" } else { "Network" },
            if c.network_id.is_empty() {
                "—"
            } else {
                &c.network_id
            },
            Some(p.text_secondary),
            true,
        );
        card_kv_row(
            ui,
            p,
            if ru { "Факт сбоя" } else { "Failure" },
            &failure,
            Some(if c.ok {
                if c.degraded {
                    p.warning
                } else {
                    p.success
                }
            } else {
                p.error
            }),
            false,
        );
    };
    let mut body_decision = |ui: &mut egui::Ui| {
        detail_card_title(
            ui,
            p,
            if ru {
                "РЕШЕНИЕ СТОРОЖА"
            } else {
                "WATCHDOG DECISION"
            },
        );
        card_kv_row(
            ui,
            p,
            if ru { "Действие" } else { "Action" },
            &action_text,
            Some(if c.action.is_empty() {
                p.text_secondary
            } else {
                p.warning
            }),
            false,
        );
        card_kv_row(
            ui,
            p,
            if ru {
                "Правило успеха"
            } else {
                "Success rule"
            },
            &rule_txt,
            Some(rule_col),
            false,
        );
        let log = if c.action.is_empty() {
            "—".to_string()
        } else {
            format!("[WATCHDOG] {}", c.action)
        };
        card_kv_row(
            ui,
            p,
            if ru {
                "Запись в журнал"
            } else {
                "Log entry"
            },
            &log,
            Some(p.text_secondary),
            true,
        );
    };
    ui.add_space(3.0);
    if three {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let col_h = card1_h + 18.0;
            ui.allocate_ui_with_layout(
                egui::vec2(col_w, col_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(col_w);
                    card_frame(ui, col_w, card1_h, &mut body_targets);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(col_w, col_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(col_w);
                    card_frame(ui, col_w, bypass_h, &mut body_bypass);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(col_w, col_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(col_w);
                    card_frame(ui, col_w, decision_h, &mut body_decision);
                },
            );
        });
    } else {
        card_frame(ui, avail, card1_h, &mut body_targets);
        ui.add_space(6.0);
        card_frame(ui, avail, bypass_h, &mut body_bypass);
        ui.add_space(6.0);
        card_frame(ui, avail, decision_h, &mut body_decision);
    }
    ui.add_space(4.0);
}


fn incidents_tab_ui(
    ui: &mut egui::Ui,
    d: &WatchdogDetailState,
    hist: &core::WatchdogHistory,
    p: &Palette,
    ru: bool,
) {
    let now = core::unix_now();
    let cutoff = now.saturating_sub(d.period.secs());
    let list: Vec<&core::WatchdogIncident> = hist
        .incidents
        .iter()
        .filter(|i| i.started_at >= cutoff && i.started_at <= now)
        .collect();
    if list.is_empty() {
        ui.label(
            RichText::new(if ru {
                "Инцидентов за выбранный период нет."
            } else {
                "No incidents in the selected period."
            })
            .font(font_reg(TEXT_MUTED))
            .color(p.text_secondary),
        );
        return;
    }
    for inc in list {
        let col = result_color(&inc.result, p);
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(12.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} – {}",
                            date_hm(inc.started_at),
                            hm(inc.ended_at)
                        ))
                        .font(font_mono(TEXT_CAPTION))
                        .color(p.text_secondary),
                    );
                    ui.label(
                        RichText::new(incident_kind_text(ru, &inc.kind))
                            .font(font_semi(TEXT_BODY))
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            incident_result_text(ru, &inc.result),
                            duration_text(ru, inc.ended_at.saturating_sub(inc.started_at))
                        ))
                        .font(font_semi(TEXT_CAPTION))
                        .color(col),
                    );
                });
                ui.add_space(2.0);
                let mut lines = Vec::new();
                if !inc.strategy.is_empty() {
                    lines.push(if ru {
                        format!("Стратегия до сбоя: {}", inc.strategy)
                    } else {
                        format!("Strategy before the failure: {}", inc.strategy)
                    });
                }
                if inc.restarts > 0 {
                    lines.push(if ru {
                        format!("Перезапусков обхода: {}", inc.restarts)
                    } else {
                        format!("Bypass restarts: {}", inc.restarts)
                    });
                }
                if inc.reselect {
                    lines.push(if ru {
                        "Запускался автоподбор новой стратегии".to_string()
                    } else {
                        "Automatic strategy reselect was started".to_string()
                    });
                }
                if !inc.final_strategy.is_empty() {
                    lines.push(if ru {
                        format!("Новая стратегия: {}", inc.final_strategy)
                    } else {
                        format!("New strategy: {}", inc.final_strategy)
                    });
                }
                if !inc.network_id.is_empty() {
                    lines.push(if ru {
                        format!("Сеть (id): {}", inc.network_id)
                    } else {
                        format!("Network (id): {}", inc.network_id)
                    });
                }
                for line in lines {
                    ui.label(
                        RichText::new(line)
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                }
            });
        ui.add_space(6.0);
    }
}
