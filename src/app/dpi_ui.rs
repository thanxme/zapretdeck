//! DPI detector presentation helpers.
//!
//! Localizes official module output, formats native-engine stages/events and
//! renders result panels, legends and color coding for DPI checks.
use super::*;
use crate::dpi_native;
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};

pub(super) fn dpi_ratio_color(p: &Palette, ok: usize, total: usize) -> Color32 {
    if total == 0 || ok == total {
        p.success
    } else if ok == 0 {
        p.error
    } else {
        p.warning
    }
}

pub(super) fn dpi_verdict_color(p: &Palette, verdict: &str) -> Color32 {
    match verdict {
        "ok" => p.success,
        "partial" => p.warning,
        "blocked" | "error" => p.error,
        _ => p.text_secondary,
    }
}

pub(super) fn dpi_tone_color(p: &Palette, kind: &str) -> Color32 {
    match kind {
        "ok" => p.success,
        "warn" => p.warning,
        "err" => p.error,
        _ => p.text_secondary,
    }
}

pub(super) fn dpi_section_order(key: &str) -> u8 {
    match key {
        "summary" => 0,
        "network" => 1,
        "dns" => 2,
        "domains" => 3,
        "tcp" => 4,
        "sni" => 5,
        "telegram" => 6,
        _ => 7,
    }
}

/// Translates known labels/statuses from the official module's Russian report
/// when the UI language is English. Unknown text is returned unchanged.
pub(super) fn dpi_localize_official_text(text: &str, ru: bool) -> String {
    if ru {
        return text.to_string();
    }
    let t = text.trim();
    if t.is_empty() {
        return String::new();
    }
    let mapped = match t {
        "DNS доступность" => Some("DNS availability"),
        "Подмена резолвера" => Some("Resolver substitution"),
        "FakeIP ответов" => Some("FakeIP responses"),
        "Подмена ответов" => Some("Answer substitution"),
        "Домены" => Some("Domains"),
        "TCP 16-20KB" | "TCP 16–20KB" => Some("TCP 16–20 KB"),
        "TG Скачивание" => Some("TG Download"),
        "TG Загрузка" => Some("TG Upload"),
        "TG Датацентры" => Some("TG Data centers"),
        "Информация о сети и системе" => Some("Network and system information"),
        "Внешний IPv4" => Some("External IPv4"),
        "Внешний IPv6" => Some("External IPv6"),
        "Системный DNS" => Some("System DNS"),
        "Активный интерфейс" => Some("Active interface"),
        "Резолвер роутера" => Some("Router resolver"),
        "Локальный обход DPI на устройстве" => Some("Local DPI bypass on device"),
        "ОС" => Some("OS"),
        "ОБНАРУЖЕНА" | "ОБНАРУЖЕНО" => Some("DETECTED"),
        "НЕДОСТУПНО" | "НЕДОСТУПНЫ" => Some("BLOCKED"),
        "ЗАМЕДЛЕНИЕ + ОБРЫВ" | "ЗАМЕДЛЕНИЕ+ОБРЫВ" => Some("SLOW + DROP"),
        "ЗАМЕДЛЕНИЕ" => Some("SLOW"),
        "ОБРЫВ" => Some("DROP"),
        "ОШИБКА" => Some("ERROR"),
        "ОК" => Some("OK"),
        "Найден" => Some("Found"),
        "Не найден" => Some("Not found"),
        "Ограничение" => Some("Limited"),
        "недоступен" | "недоступна" | "недоступно" => Some("unavailable"),
        "ИНФОРМАЦИЯ О DNS РЕЗОЛВЕ:" => Some("DNS RESOLVER INFORMATION:"),
        "Провайдер подменяет ответы UDP DNS на заглушки или ложные NXDOMAIN/EMPTY/TIMEOUT" => {
            Some("Your ISP substitutes UDP DNS responses with stubs or fake NXDOMAIN/EMPTY/TIMEOUT")
        }
        "Рекомендация: настройте DoH на устройстве/роутере, если еще не сделали этого." => {
            Some("Recommendation: configure DoH on your device/router if you haven't already.")
        }
        "Рекомендация: Настройте DoH на вашем устройстве и роутере" => {
            Some("Recommendation: configure DoH on your device and router")
        }
        "Трафик перехватывается Fake-IP" => Some("Traffic is intercepted by Fake-IP"),
        "Смешанные результаты проверки" => Some("Mixed check results"),
        _ => None,
    };
    if let Some(m) = mapped {
        return m.to_string();
    }
    if let Some(rest) = t.strip_prefix("Подмена ") {
        return format!("Spoof {rest}");
    }
    if let Some(rest) = t
        .strip_prefix("НЕДОСТУПНЫ ")
        .or_else(|| t.strip_prefix("НЕДОСТУПНО "))
    {
        return format!("BLOCKED {rest}");
    }
    if let Some(rest) = t.strip_prefix("ОК ") {
        return format!("OK {rest}");
    }
    if let Some(rest) = t.strip_prefix("блок. ") {
        return format!("blocked {rest}");
    }
    if let Some(rest) = t.strip_prefix("смеш. ") {
        return format!("mixed {rest}");
    }
    if let Some(rest) = t.strip_prefix("Ваш интернет-провайдер перехватывает DNS-запросы") {
        return format!("Your ISP intercepts DNS queries{rest}");
    }
    if let Some(rest) = t.strip_prefix("У ") {
        if rest.ends_with("обнаружен DNS FAIL") {
            if let Some(num) = rest.split_whitespace().next() {
                return format!("DNS FAIL detected on {num} sites");
            }
        }
    }
    if let Some(rest) = t
        .strip_prefix("обнаружен DNS FAIL")
        .or_else(|| t.strip_prefix("Обнаружен DNS FAIL"))
    {
        return format!("DNS FAIL detected{rest}");
    }
    if let Some(rest) = t.strip_prefix("Трафик перехватывается Fake-IP") {
        return format!("Traffic is intercepted by Fake-IP{rest}");
    }
    if let Some(rest) = t.strip_prefix("DNS вернул ") {
        let translated = rest
            .replace("локальный", "local")
            .replace("приватный", "private")
            .replace("адрес", "address");
        return format!("DNS returned {translated}");
    }
    if let Some(rest) = t.strip_prefix("Найдено белых SNI") {
        return format!("Whitelist SNI found{rest}");
    }
    if let Some(rest) = t.strip_prefix("Белые SNI не найдены") {
        return format!("No whitelist SNI found{rest}");
    }
    if let Some(rest) = t.strip_prefix("Ни одна AS не заблокирована") {
        return format!("No AS is blocked{rest}");
    }
    if let Some(rest) = t.strip_prefix("Смешанные результаты") {
        return format!("Mixed results{rest}");
    }
    if let Some(rest) = t.strip_prefix("Рекомендация: ") {
        return format!("Recommendation: {rest}");
    }
    if let Some(rest) = t.strip_prefix("у ") {
        if rest.contains("UDP") {
            return rest.to_string();
        }
    }
    t.replace(": таймаут", ": timeout")
        .replace("выход н/д", "exit n/a")
}

pub(super) fn dpi_legend_ui(ui: &mut egui::Ui, p: &Palette, ru: bool, official: bool) {
    let mut items: Vec<(&str, &str, &str)> = Vec::new();
    if ru {
        items.extend([
            ("ЧАСТИЧНО", "yellow", "Пройдена только часть проверок."),
            ("ЕСТЬ БЛОКИРОВКИ", "red", "Обнаружены признаки блокировки или подмены."),
            ("НЕТ ДАННЫХ", "gray", "Недостаточно данных для итога."),
            ("ПРОВЕРКА ОСТАНОВЛЕНА", "gray", "Проверка прервана пользователем."),
        ]);
        if official {
            items.extend([
                ("OK / ОК", "green", "Проверка или запрос выполнены успешно."),
                ("FAIL / DNS FAIL / TIMEOUT / ОШИБКА / ERROR", "red", "Проверка не пройдена: ошибка, тайм-аут или домен не разрешился через DNS."),
                ("НЕДОСТУПНО / НЕДОСТУПНЫ", "red", "Ресурс или дата-центр недоступны."),
                ("ЗАМЕДЛЕНИЕ / ОБРЫВ / ЗАМЕДЛЕНИЕ+ОБРЫВ", "yellow", "Замедление или обрыв загрузки."),
                ("TLS DROP / TCP DROP / SYN DROP", "red", "Пакеты отброшены, соединение не установлено или оборвано."),
                ("MIXED", "yellow", "Смешанные результаты проверки."),
                ("REDIR", "green", "Перенаправление (редирект)."),
                ("ISP PAGE", "red", "Страница-заглушка провайдера."),
                ("Найден / Не найден / Ограничение", "gray", "Результат поиска белого SNI."),
                ("—", "gray", "Нет данных или значение не применимо."),
            ]);
        } else {
            items.extend([
                ("OK / ОК", "green", "Проверка или запрос выполнены успешно."),
                ("FAIL / DNS FAIL / ОШИБКА / ERROR", "red", "Проверка не пройдена, домен не разрешился через DNS или произошла ошибка."),
                ("TIMEOUT / TCP RST / REFUSED / EOF / TLS ALERT …", "red", "Тайм-аут, сброс или отказ соединения, неожиданное закрытие, отказ TLS."),
                ("INJECTED HTTP", "red", "Вместо TLS получен HTTP-ответ — признак подмены или блокировки."),
                ("DNS FAKE / LOCAL IP", "yellow", "DNS вернул fake-IP (198.18.0.0/15) или локальный/приватный адрес — возможна подмена."),
                ("DETECTED", "red", "Обнаружен обрыв или блокировка (TCP 16–20 KB, SNI)."),
                ("НЕДОСТУПНО / BLOCKED", "red", "Ресурс или медиа-трафик Telegram недоступны."),
                ("ЗАМЕДЛЕНИЕ / ЗАМЕДЛЕНИЕ + ОБРЫВ", "yellow", "Замедление или обрыв загрузки Telegram."),
                ("—", "gray", "Нет данных или значение не применимо."),
            ]);
        }
    } else {
        items.extend([
            ("PARTIAL", "yellow", "Only some checks passed."),
            ("BLOCKING DETECTED", "red", "Signs of blocking or substitution detected."),
            ("NO DATA", "gray", "Not enough data for a verdict."),
            ("CHECK STOPPED", "gray", "The check was stopped by the user."),
        ]);
        if official {
            items.extend([
                ("OK", "green", "The check or request succeeded."),
                ("FAIL / DNS FAIL / TIMEOUT / ERROR", "red", "The check failed: error, timeout, or the domain could not be resolved via DNS."),
                ("BLOCKED", "red", "The resource or data center is unavailable."),
                ("SLOW / DROP / SLOW + DROP", "yellow", "Slowdown or download drop."),
                ("TLS DROP / TCP DROP / SYN DROP", "red", "Packets dropped; connection not established or interrupted."),
                ("MIXED", "yellow", "Mixed check results."),
                ("REDIR", "green", "Redirect."),
                ("ISP PAGE", "red", "ISP stub page."),
                ("Found / Not found / Limited", "gray", "Whitelist SNI search result."),
                ("—", "gray", "No data or not applicable."),
            ]);
        } else {
            items.extend([
                ("OK", "green", "The check or request succeeded."),
                ("FAIL / DNS FAIL / ERROR", "red", "The check failed, the domain could not be resolved via DNS, or an error occurred."),
                ("TIMEOUT / TCP RST / REFUSED / EOF / TLS ALERT …", "red", "Timeout, connection reset or refused, unexpected close, TLS rejection."),
                ("INJECTED HTTP", "red", "HTTP response instead of TLS — sign of injection or blocking."),
                ("DNS FAKE / LOCAL IP", "yellow", "DNS returned a fake IP (198.18.0.0/15) or a local/private address — possible substitution."),
                ("DETECTED", "red", "Drop or block detected (TCP 16–20 KB, SNI)."),
                ("BLOCKED", "red", "The resource or Telegram media traffic is unavailable."),
                ("SLOW / SLOW + DROP", "yellow", "Slowdown or download drop."),
                ("—", "gray", "No data or not applicable."),
            ]);
        }
    }
    draw_muted(
        ui,
        p,
        if ru {
            "Что означают статусы и итог проверки:"
        } else {
            "What check statuses and the verdict mean:"
        },
    );
    ui.add_space(4.0);
    for (status_text, tone, desc) in items {
        let color = match tone {
            "green" => p.success,
            "yellow" => p.warning,
            "red" => p.error,
            _ => p.text_secondary,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(status_text)
                    .font(font_semi(TEXT_MUTED))
                    .color(color),
            );
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(RichText::new(desc).size(TEXT_BODY).color(p.text)).wrap(),
            );
        });
        draw_separator(ui, p, 3.0, 5.0);
    }
}

pub(super) fn log_legend_ui(ui: &mut egui::Ui, p: &Palette, ru: bool, kind: LogLegendKind) {
    let err = c(0xFF, 0x6B, 0x6B);
    let warn = c(0xFF, 0xB7, 0x4D);
    let ok = c(0x7F, 0xD4, 0x8A);
    let accent = c(0x93, 0xA0, 0xFF);
    let raw = c(0xA8, 0xB0, 0xBE);
    let mut items: Vec<(&str, Color32, &str)> = Vec::new();
    if kind == LogLegendKind::Dpi {
        if ru {
            items.extend([
                ("ERROR / FAIL / DETECTED / TIMEOUT", err, "Ошибки, блокировки, обрывы, тайм-ауты."),
                ("DNS FAKE / TCP RST", err, "Признак подмены DNS или сброса соединения."),
                ("WARN / ALERT / LOCAL IP / ПОДМЕНА / ЗАМЕДЛЕНИЕ", warn, "Предупреждения, подозрительные DNS-ответы, замедление."),
                ("OK / ✓ / ЗАВЕРШЕНО / УСПЕШНО / ВЫПОЛНЕНО", ok, "Успешные проверки и завершённые операции."),
                ("Обычные строки", raw, "Информационный вывод нативного движка и официального модуля."),
                ("── дата · событие ──", p.text_secondary, "Строки начала и завершения сессии проверки."),
                ("Метки на полосе прокрутки", accent, "Отметки дат начала сессий; при наведении показывается дата."),
            ]);
        } else {
            items.extend([
                ("ERROR / FAIL / DETECTED / TIMEOUT", err, "Errors, blocking, drops, timeouts."),
                ("DNS FAKE / TCP RST", err, "Sign of DNS substitution or connection reset."),
                ("WARN / ALERT / LOCAL IP / ПОДМЕНА / ЗАМЕДЛЕНИЕ", warn, "Warnings, suspicious DNS answers, slowdown."),
                ("OK / ✓ / ЗАВЕРШЕНО / УСПЕШНО / ВЫПОЛНЕНО", ok, "Successful checks and completed operations."),
                ("Regular lines", raw, "Informational output of the native engine and official module."),
                ("── date · event ──", p.text_secondary, "Start and finish lines of a check session."),
                ("Scrollbar marks", accent, "Session date marks; hover a mark to see the date."),
            ]);
        }
    } else if kind == LogLegendKind::App {
        if ru {
            items.extend([
                ("INFO / события", accent, "Информационные события приложения."),
                ("UI", accent, "Действия пользователя в интерфейсе и изменения настроек приложения."),
                ("WARN / WARNING", warn, "Предупреждения приложения."),
                ("ERROR", err, "Ошибки операций приложения."),
                ("Метки на полосе прокрутки", accent, "Отметки дней; при наведении показывается дата."),
            ]);
        } else {
            items.extend([
                ("INFO / events", accent, "Informational application events."),
                ("UI", accent, "User interface actions and app settings changes."),
                ("WARN / WARNING", warn, "Application warnings."),
                ("ERROR", err, "Application operation errors."),
                ("Scrollbar marks", accent, "Day marks; hover a mark to see the date."),
            ]);
        }
    } else if kind == LogLegendKind::Zapret {
        if ru {
            items.extend([
                ("INFO / события", accent, "Информационные события zapret."),
                ("WARN / WARNING", warn, "Предупреждения, смешанные результаты, проверки."),
                ("ERROR", err, "Ошибки запуска, службы, обновления и проверки файлов."),
                ("TEST / AUTO / DONE", ok, "Ход тестов, автоподбор, завершение операций и лучшая стратегия."),
                ("Весь вывод", raw, "Сырые строки service.bat, winws и тестов; ошибки и предупреждения подсвечиваются, остальные — серым."),
                ("Метки на полосе прокрутки", accent, "Отметки дней; при наведении показывается дата."),
            ]);
        } else {
            items.extend([
                ("INFO / events", accent, "Informational zapret events."),
                ("WARN / WARNING", warn, "Warnings, mixed results, checks."),
                ("ERROR", err, "Startup, service, update and file-check errors."),
                ("TEST / AUTO / DONE", ok, "Test progress, auto-selection, operation completion and best strategy."),
                ("All output", raw, "Raw service.bat, winws and test lines; errors and warnings are highlighted, the rest is gray."),
                ("Scrollbar marks", accent, "Day marks; hover a mark to see the date."),
            ]);
        }
    } else if ru {
        items.extend([
            ("INFO / события", accent, "Информационные события менеджера, движка и официального клиента."),
            ("WARN / WARNING", warn, "Предупреждения, замедление, смешанные результаты."),
            ("ERROR", err, "Ошибки, тайм-ауты, обрывы и блокировки."),
            ("TEST / AUTO / DONE", ok, "Успешные операции и завершённые действия."),
            ("Весь вывод", raw, "Сырые строки менеджера и официального клиента; ошибки и предупреждения подсвечиваются, остальные — серым."),
            ("Метки на полосе прокрутки", accent, "Отметки дней; при наведении показывается дата."),
        ]);
    } else {
        items.extend([
            ("INFO / events", accent, "Informational events of the manager, engine and official client."),
            ("WARN / WARNING", warn, "Warnings, slowdown, mixed results."),
            ("ERROR", err, "Errors, timeouts, drops and blocking."),
            ("TEST / AUTO / DONE", ok, "Successful operations and completed actions."),
            ("All output", raw, "Raw manager and official client lines; errors and warnings are highlighted, the rest is gray."),
            ("Scrollbar marks", accent, "Day marks; hover a mark to see the date."),
        ]);
    }
    draw_muted(
        ui,
        p,
        if ru {
            "Что означают цвета и метки в журнале:"
        } else {
            "What log colors and marks mean:"
        },
    );
    ui.add_space(4.0);
    for (label, color, desc) in items {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(label)
                    .font(font_semi(TEXT_MUTED))
                    .color(color),
            );
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(RichText::new(desc).size(TEXT_BODY).color(p.text)).wrap(),
            );
        });
        draw_separator(ui, p, 3.0, 5.0);
    }
}

pub(super) fn dpi_results_panel(
    ui: &mut egui::Ui,
    p: &Palette,
    expanded: bool,
    drag: bool,
    content: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(p.console_bg)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if expanded {
                // Expanded: no inner scroll, the whole page scrolls.
                ui.scope(|ui| {
                    ui.set_width(ui.available_width());
                    content(ui);
                });
            } else {
                const VIEW_H: f32 = 420.0;
                let log_origin = ui.cursor().min;
                let log_w = ui.available_width();
                let zone_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                        log_origin.y,
                    ),
                    egui::vec2(RESULTS_SCROLL_ZONE_W, VIEW_H),
                );
                ui.painter().rect_filled(
                    zone_rect,
                    Rounding::same(6.0),
                    console_scroll_track(),
                );
                let zone_divider = Color32::from_rgba_unmultiplied(0x93, 0xA0, 0xFF, 46);
                ui.painter().line_segment(
                    [
                        egui::pos2(zone_rect.left() + 0.5, zone_rect.top() + 5.0),
                        egui::pos2(zone_rect.left() + 0.5, zone_rect.bottom() - 5.0),
                    ],
                    Stroke::new(1.0_f32, zone_divider),
                );
                let pointer_in_zone = ui.ctx().pointer_latest_pos().map_or(false, |pos| {
                    zone_rect.contains(pos) && ui.clip_rect().contains(pos)
                });
                // Like the Settings log and Strategy finder results: the wheel
                // scrolls this panel only while the pointer is over the right
                // scroll band; outside it scrolls the page.
                let held_scroll = if pointer_in_zone {
                    None
                } else {
                    Some(ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)))
                };
                let base_style = ui.style().clone();
                let content_w = (log_w - RESULTS_SCROLL_COL_W).max(80.0);
                ui.scope(|ui| {
                    style_scroll_rail(ui, p);
                    egui::ScrollArea::vertical()
                        .drag_to_scroll(drag)
                        .id_salt("dpi_results_panel_scroll")
                        .max_height(VIEW_H)
                        .min_scrolled_height(VIEW_H)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_style(base_style.clone());
                            ui.set_max_width(content_w);
                            content(ui);
                        });
                });
                if let Some(delta) = held_scroll {
                    ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                }
            }
        });
}

pub(super) fn native_stage_text(code: &dpi_native::StageCode, ru: bool) -> String {
    use dpi_native::StageCode;
    match code {
        StageCode::NetInfo => {
            if ru {
                "Информация о сети и системе".to_string()
            } else {
                "Network and system information".to_string()
            }
        }
        StageCode::DnsUdp => {
            if ru {
                "DNS: проверка UDP-серверов".to_string()
            } else {
                "DNS: checking UDP servers".to_string()
            }
        }
        StageCode::DnsDoh => {
            if ru {
                "DNS: проверка DoH".to_string()
            } else {
                "DNS: checking DoH".to_string()
            }
        }
        StageCode::DnsDot => {
            if ru {
                "DNS: проверка DoT".to_string()
            } else {
                "DNS: checking DoT".to_string()
            }
        }
        StageCode::DnsHijack => {
            if ru {
                "DNS: проверка подмены ответов".to_string()
            } else {
                "DNS: checking answer substitution".to_string()
            }
        }
        StageCode::DomainsResolve => {
            if ru {
                "Домены: DNS-резолвинг".to_string()
            } else {
                "Domains: DNS resolution".to_string()
            }
        }
        StageCode::DomainsTls13 => {
            if ru {
                "Домены: TLS 1.3".to_string()
            } else {
                "Domains: TLS 1.3".to_string()
            }
        }
        StageCode::DomainsTls12 => {
            if ru {
                "Домены: TLS 1.2".to_string()
            } else {
                "Domains: TLS 1.2".to_string()
            }
        }
        StageCode::DomainsHttp => {
            if ru {
                "Домены: HTTP".to_string()
            } else {
                "Domains: HTTP".to_string()
            }
        }
        StageCode::Tcp16 => {
            if ru {
                "TCP 16–20 KB: проверка целей".to_string()
            } else {
                "TCP 16–20 KB: checking targets".to_string()
            }
        }
        StageCode::Sni { asn, ip } => {
            if ru {
                format!("Белые SNI: {asn} ({ip})")
            } else {
                format!("Whitelist SNI: {asn} ({ip})")
            }
        }
        StageCode::Telegram => {
            if ru {
                "Telegram: проверка дата-центров, скачивания и загрузки".to_string()
            } else {
                "Telegram: checking data centers, download and upload".to_string()
            }
        }
    }
}

pub(super) fn native_event_text(ev: &dpi_native::NativeEvent, ru: bool) -> String {
    use dpi_native::NativeEvent;
    match ev {
        NativeEvent::Verbose {
            concurrency,
            connect_timeout,
            read_timeout,
            ipv6,
            proxy,
        } => format!(
            "Verbose: concurrency={concurrency}, connect_timeout={connect_timeout:?}, read_timeout={read_timeout:?}, ipv6={ipv6}, proxy={}",
            proxy.as_deref().unwrap_or("-")
        ),
        NativeEvent::Ipv4(v) => format!(
            "{}: {}",
            if ru { "Внешний IPv4" } else { "External IPv4" },
            v.as_deref()
                .unwrap_or(if ru { "не определён" } else { "not detected" })
        ),
        NativeEvent::Ipv6(v) => format!(
            "{}: {}",
            if ru { "Внешний IPv6" } else { "External IPv6" },
            v.as_deref()
                .unwrap_or(if ru { "не определён" } else { "not detected" })
        ),
        NativeEvent::SystemDns(list) => format!(
            "{}: {}",
            if ru { "Системный DNS" } else { "System DNS" },
            if list.is_empty() {
                if ru { "не определён" } else { "not detected" }.to_string()
            } else {
                list.join(", ")
            }
        ),
        NativeEvent::Bypass(list) => format!(
            "{}: {}",
            if ru {
                "Обходы DPI / VPN"
            } else {
                "DPI bypass / VPN"
            },
            if list.is_empty() {
                if ru { "не обнаружены" } else { "not detected" }.to_string()
            } else {
                list.join(", ")
            }
        ),
        NativeEvent::DnsSummary {
            udp_ok,
            udp_total,
            doh_ok,
            doh_total,
            dot_ok,
            dot_total,
        } => format!(
            "DNS: UDP {udp_ok}/{udp_total}, DoH {doh_ok}/{doh_total}, DoT {dot_ok}/{dot_total}"
        ),
        NativeEvent::DnsHijack(detail) => {
            if ru {
                format!("DNS подмена: {detail}")
            } else {
                format!("DNS hijack: {detail}")
            }
        }
        NativeEvent::DomainsSummary {
            total,
            http_ok,
            tls12_ok,
            tls13_ok,
            blocked,
        } => {
            if ru {
                format!(
                    "Домены: {total} | HTTP {http_ok}/{total} | TLS 1.2 {tls12_ok}/{total} | TLS 1.3 {tls13_ok}/{total} | с блокировками {blocked}"
                )
            } else {
                format!(
                    "Domains: {total} | HTTP {http_ok}/{total} | TLS 1.2 {tls12_ok}/{total} | TLS 1.3 {tls13_ok}/{total} | blocked {blocked}"
                )
            }
        }
        NativeEvent::DomainRow {
            domain,
            ip,
            http,
            tls12,
            tls13,
        } => format!("{domain} [{ip}] HTTP={http} TLS1.2={tls12} TLS1.3={tls13}"),
        NativeEvent::TcpSummary {
            ok,
            total,
            blocked,
            elapsed_ms,
        } => format!(
            "TCP 16–20 KB: OK {ok}/{total} | DETECTED {blocked} | {:.1} s",
            *elapsed_ms as f64 / 1000.0
        ),
        NativeEvent::TcpRow {
            id,
            asn,
            provider,
            ip,
            status,
            detail,
        } => format!("{id} {asn} {provider} {ip}: {status} ({detail})"),
        NativeEvent::SniRow { asn, ip, found } => {
            format!("SNI {asn} ({ip}): {}", found.join(", "))
        }
        NativeEvent::TelegramDc { ok, total } => {
            if ru {
                format!("Telegram DC: {ok}/{total} доступны")
            } else {
                format!("Telegram DC: {ok}/{total} available")
            }
        }
        NativeEvent::TelegramSummary {
            verdict,
            dc_ok,
            dc_total,
            download_status,
            download_mb,
            upload_status,
            upload_mb,
        } => {
            if ru {
                format!(
                    "Telegram: {verdict} | DC {dc_ok}/{dc_total} | скачивание {download_status} ({download_mb:.1} MB) | загрузка {upload_status} ({upload_mb:.1} MB)"
                )
            } else {
                format!(
                    "Telegram: {verdict} | DC {dc_ok}/{dc_total} | download {download_status} ({download_mb:.1} MB) | upload {upload_status} ({upload_mb:.1} MB)"
                )
            }
        }
    }
}

pub(super) fn dpi_native_report_text(
    rep: &dpi_native::NativeReport,
    started: &str,
    elapsed: f32,
    tests: &str,
) -> String {
    let mut s = String::new();
    // Saved reports use a stable English technical format independent of the
    // UI language; localized labels are shown in the app UI.
    s.push_str(&format!(
        "ZapretDeck — DPI detector report (native engine)\nStarted: {started}\nChecks: {tests}\nDuration: {:.1} s\n\n",
        elapsed
    ));
    if let Some(info) = &rep.net {
        s.push_str("== Network and system ==\n");
        s.push_str(&format!("IPv4: {}\n", info.ipv4.as_deref().unwrap_or("-")));
        s.push_str(&format!("IPv6: {}\n", info.ipv6.as_deref().unwrap_or("-")));
        s.push_str(&format!("DNS: {}\n", info.dns.join(", ")));
        s.push_str(&format!("Bypass/VPN: {}\n\n", info.bypass.join(", ")));
    }
    if let Some(dns) = &rep.dns {
        s.push_str(&format!(
            "== DNS ==\nUDP {}/{} · DoH {}/{} · DoT {}/{}\n",
            dns.udp_ok, dns.udp_total, dns.doh_ok, dns.doh_total, dns.dot_ok, dns.dot_total
        ));
        for h in &dns.hijack {
            s.push_str(&format!("HIJACK: {h}\n"));
        }
        for r in &dns.rows {
            s.push_str(&format!(
                "{} {} {} [{}] {} {}\n",
                r.kind,
                r.name,
                r.target,
                if r.ok { "OK" } else { "FAIL" },
                r.detail,
                ""
            ));
        }
        s.push('\n');
    }
    if let Some(dom) = &rep.domains {
        s.push_str(&format!(
            "== Domains ==\nTotal: {} · HTTP {}/{} · TLS1.2 {}/{} · TLS1.3 {}/{} · blocked {}\n",
            dom.total, dom.http_ok, dom.total, dom.tls12_ok, dom.total, dom.tls13_ok, dom.total, dom.blocked
        ));
        for r in &dom.rows {
            s.push_str(&format!(
                "{} [{}] HTTP={} TLS1.2={} TLS1.3={}\n",
                r.domain, r.ip, r.http, r.tls12, r.tls13
            ));
        }
        s.push('\n');
    }
    if let Some(tcp) = &rep.tcp16 {
        s.push_str(&format!(
            "== TCP 16-20KB ==\nOK {}/{} · drops {} · {:.1} s\n",
            tcp.ok, tcp.total, tcp.blocked, tcp.elapsed_ms as f64 / 1000.0
        ));
        for r in &tcp.rows {
            s.push_str(&format!(
                "{} {} {} {}:{} [{}] {}\n",
                r.id, r.asn, r.provider, r.ip, r.port, r.status, r.detail
            ));
        }
        s.push('\n');
    }
    if let Some(sni) = &rep.sni {
        s.push_str("== Whitelist SNI ==\n");
        for g in &sni.groups {
            s.push_str(&format!("{} ({}): {}\n", g.asn, g.ip, g.found.join(", ")));
        }
        s.push('\n');
    }
    if let Some(tg) = &rep.telegram {
        s.push_str(&format!(
            "== Telegram ==\nVerdict: {}\nDC: {}/{}\nDownload: {} · {:.0} B/s · {} bytes · {:.1} s\nUpload: {} · {:.0} B/s · {} bytes · {:.1} s\n",
            tg.verdict,
            tg.dc_ok,
            tg.dc_total,
            tg.download.status,
            tg.download.avg_bps,
            tg.download.bytes,
            tg.download.duration_s,
            tg.upload.status,
            tg.upload.avg_bps,
            tg.upload.bytes,
            tg.upload.duration_s
        ));
    }
    s
}

