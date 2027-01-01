//! DPI detector presentation helpers.
//!
//! Formats native-engine stages/events and renders result panels, legends and
//! color coding for DPI checks (same status vocabulary as Runnin4ik/dpi-detector).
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

/// Tinted background for the verdict badge (kept in the same family as the
/// verdict color).
pub(super) fn dpi_verdict_bg(p: &Palette, verdict: &str) -> Color32 {
    match verdict {
        "ok" => p.success.gamma_multiply(0.28),
        "partial" => p.warning.gamma_multiply(0.28),
        "blocked" | "error" => p.error.gamma_multiply(0.28),
        _ => p.surface,
    }
}

/// Verdict badge (dot + label) used in the results header and in the legend.
pub(super) fn dpi_verdict_badge(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    verdict_key: &str,
) {
    let color = dpi_verdict_color(p, verdict_key);
    let bg = dpi_verdict_bg(p, verdict_key);
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, color))
        .rounding(Rounding::same(11.0))
        .inner_margin(Margin::symmetric(9.0, 3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, color);
                ui.label(
                    RichText::new(label)
                        .font(font_semi(TEXT_CAPTION))
                        .color(color),
                );
            });
        });
}

/// Tile for one recent check in the history strip.
pub(super) fn dpi_history_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    date: &str,
    verdict: &str,
    verdict_key: &str,
    selected: bool,
) -> egui::Response {
    let color = dpi_verdict_color(p, verdict_key);
    let date_font = font_semi(12.5);
    let verdict_font = font_semi(11.5);
    let gal_date = ui.fonts(|f| f.layout_no_wrap(date.to_owned(), date_font.clone(), p.text));
    let gal_verdict = ui.fonts(|f| f.layout_no_wrap(verdict.to_owned(), verdict_font.clone(), color));
    let w = (gal_date.size().x.max(11.0 + gal_verdict.size().x) + 20.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 44.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            selected,
            format!("{date} {verdict}"),
        )
    });
    let fill = if selected { p.accent_soft } else { p.surface_alt };
    let stroke = if selected {
        Stroke::new(1.2_f32, p.accent)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, p.accent.gamma_multiply(0.7))
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    ui.painter().rect(rect, Rounding::same(8.0), fill, stroke);
    ui.painter()
        .galley(egui::pos2(rect.left() + 10.0, rect.top() + 5.0), gal_date, p.text);
    ui.painter().circle_filled(
        egui::pos2(rect.left() + 13.5, rect.top() + 31.5),
        3.5,
        color,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + 22.0, rect.top() + 23.0),
        gal_verdict,
        color,
    );
    if selected && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    resp
}

fn dpi_parse_started(started: &str) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let (date, rest) = started.trim().split_once(' ')?;
    let mut d = date.split('-');
    let year: i32 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    let mut t = rest.split(':');
    let hour: u32 = t.next()?.parse().ok()?;
    let minute: u32 = t.next()?.parse().ok()?;
    let second: u32 = t
        .next()
        .and_then(|v| v.get(..2).unwrap_or(v).parse().ok())
        .unwrap_or(0);
    Some((year, month, day, hour, minute, second))
}

/// "2026-12-30 10:02:07" -> "30.12 10:02" (history tile date).
pub(super) fn dpi_short_started(started: &str) -> String {
    match dpi_parse_started(started) {
        Some((_, month, day, hour, minute, _)) => {
            format!("{day:02}.{month:02} {hour:02}:{minute:02}")
        }
        None => started.to_string(),
    }
}

/// "2026-12-30 10:02:07" -> "30.12.2026 10:02:07" (list/meta date).
pub(super) fn dpi_long_started(started: &str) -> String {
    match dpi_parse_started(started) {
        Some((year, month, day, hour, minute, second)) => format!(
            "{day:02}.{month:02}.{year:04} {hour:02}:{minute:02}:{second:02}"
        ),
        None => started.to_string(),
    }
}

/// "0123" -> "0–3", "013" -> "0–1, 3", "" -> "—".
pub(super) fn dpi_format_tests(tests: &str) -> String {
    let mut nums: Vec<u32> = tests.chars().filter_map(|c| c.to_digit(10)).collect();
    if nums.is_empty() {
        return "—".to_string();
    }
    nums.sort_unstable();
    nums.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut start = nums[0];
    let mut prev = nums[0];
    for &n in &nums[1..] {
        if n == prev + 1 {
            prev = n;
            continue;
        }
        parts.push(if start == prev {
            start.to_string()
        } else {
            format!("{start}–{prev}")
        });
        start = n;
        prev = n;
    }
    parts.push(if start == prev {
        start.to_string()
    } else {
        format!("{start}–{prev}")
    });
    parts.join(", ")
}

pub(super) fn dpi_duration_text(duration_s: f32) -> String {
    if duration_s > 0.001 {
        format!("{:.1} s", duration_s)
    } else {
        "—".to_string()
    }
}

pub(super) fn dpi_tone_color(p: &Palette, kind: &str) -> Color32 {
    match kind {
        "ok" => p.success,
        "warn" => p.warning,
        "err" => p.error,
        "fake" | "fakeip" => p.warning,
        _ => p.text_secondary,
    }
}

/// Legend of verdict badges (same style as the results header and history
/// tiles) and status groups with the same vocabulary as Runnin4ik/dpi-detector
/// 4.2.4 (MIT).
pub(super) fn dpi_legend_ui(ui: &mut egui::Ui, p: &Palette, ru: bool) {
    egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(if ru {
                        "Легенда: итог проверки и статусы в результатах"
                    } else {
                        "Legend: verdict and result statuses"
                    })
                    .font(font_semi(TEXT_BODY))
                    .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(if ru {
                            "статусы соответствуют официальному модулю Runnin4ik/dpi-detector 4.2.4"
                        } else {
                            "statuses match the official Runnin4ik/dpi-detector 4.2.4 module"
                        })
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                    );
                });
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(if ru { "ИТОГ ПРОВЕРКИ" } else { "CHECK VERDICT" })
                    .font(font_semi(11.0))
                    .color(p.text_secondary),
            );
            ui.add_space(6.0);
            let verdicts: [(&str, &str, &str); 6] = if ru {
                [
                    ("ok", "ОК", "Все проверки пройдены."),
                    ("partial", "ЧАСТИЧНО", "Пройдена только часть проверок."),
                    ("blocked", "ЕСТЬ БЛОКИРОВКИ", "Найдены признаки блокировки или подмены."),
                    ("error", "ОШИБКА", "Проверка не выполнена: сбой запуска или движка."),
                    ("unknown", "НЕТ ДАННЫХ", "Недостаточно данных для итога."),
                    (
                        "cancelled",
                        "ПРОВЕРКА ОСТАНОВЛЕНА",
                        "Прервана пользователем; показаны полученные результаты.",
                    ),
                ]
            } else {
                [
                    ("ok", "OK", "All checks passed."),
                    ("partial", "PARTIAL", "Only some checks passed."),
                    (
                        "blocked",
                        "BLOCKING DETECTED",
                        "Signs of blocking or substitution detected.",
                    ),
                    ("error", "ERROR", "The check did not run: startup or engine failure."),
                    ("unknown", "NO DATA", "Not enough data for a verdict."),
                    (
                        "cancelled",
                        "CHECK STOPPED",
                        "Stopped by the user; partial results are shown.",
                    ),
                ]
            };
            let gap = 8.0;
            let col_w = ((ui.available_width() - gap * 2.0) / 3.0).max(120.0);
            for row in verdicts.chunks(3) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (i, (key, label, desc)) in row.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(gap);
                        }
                        ui.allocate_ui_with_layout(
                            egui::vec2(col_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(col_w);
                                dpi_verdict_badge(ui, p, label, key);
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*desc)
                                            .font(font_reg(11.5))
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                    }
                });
                ui.add_space(6.0);
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(if ru {
                    "СТАТУСЫ В РЕЗУЛЬТАТАХ"
                } else {
                    "STATUSES IN RESULTS"
                })
                .font(font_semi(11.0))
                .color(p.text_secondary),
            );
            ui.add_space(6.0);
            let groups: Vec<(&str, Vec<(&str, Color32, &str)>)> = if ru {
                vec![
                    (
                        "TLS / DPI",
                        vec![
                            ("TLS DPI", p.error, "DPI обрывает или манипулирует TLS: EOF, bad record, handshake abort."),
                            ("TLS MITM", p.error, "Man-in-the-Middle: подменён сертификат (Unknown CA, Cert expired, Hostname mismatch)."),
                            ("NO CA BUNDLE", p.warning, "В системе отсутствуют корневые сертификаты (CA bundle) для проверки."),
                            ("TLS BLOCK", p.error, "Блокировка версии TLS или протокола целиком (protocol_version alert)."),
                            ("TLS RST", p.error, "Активный TCP RST на ClientHello (сброс TLS-хендшейка)."),
                            ("TLS DROP", p.error, "Таймаут TLS-хендшейка — пакеты молча отброшены (нет RST)."),
                            ("UNKNOWN", p.text_secondary, "Неизвестная ошибка (в скобках — тип исключения)."),
                            ("NO TLS1.3", p.error, "Сервер не поддерживает TLS 1.3 (норма для старых серверов)."),
                        ],
                    ),
                    (
                        "TCP / Соединение",
                        vec![
                            ("TCP RST", p.error, "Соединение сброшено (TCP RST-пакет от DPI или сервера)."),
                            ("SYN DROP", p.error, "Таймаут TCP-соединения — SYN отправлен, ответа нет."),
                            ("ABORT", p.error, "Соединение прервано (ConnectionAborted / BrokenPipe)."),
                            ("REFUSED", p.error, "TCP-соединение отклонено (ECONNREFUSED)."),
                            ("TIMEOUT", p.error, "Таймаут: SYN Drop, Read timeout или OS timeout."),
                            ("NET UNREACH", p.error, "Нет маршрута до сети (ICMP unreachable)."),
                            ("HOST UNREACH", p.error, "Нет маршрута до хоста."),
                            ("OS ERR", p.error, "Прочие OS-ошибки (errno)."),
                        ],
                    ),
                    (
                        "DNS",
                        vec![
                            ("DNS FAIL", p.warning, "Домен не разрешился через системный резолвер."),
                            ("DNS FAKE", p.error, "IP домена совпадает с известной заглушкой провайдера."),
                            ("LOCAL IP", p.warning, "DNS вернул локальный или приватный адрес (AdGuard/hosts/Pi-hole?)."),
                            ("TIMEOUT", p.error, "DNS-сервер не ответил в отведённое время."),
                            ("BLOCKED", p.error, "DoH-сервер заблокирован провайдером (HTTP не прошёл)."),
                            ("NXDOMAIN", p.error, "Домен не существует по мнению этого сервера."),
                        ],
                    ),
                    (
                        "HTTP / Блокировки",
                        vec![
                            ("BLOCKED", p.error, "HTTP 451 — недоступно по юридическим причинам."),
                            ("ISP PAGE", p.error, "Resolved IP является заглушкой провайдера (DNS-подмена)."),
                            ("REDIR (зелёный)", p.success, "Редирект на тот же домен или поддомен — норма."),
                            ("REDIR (красный)", p.error, "Редирект на чужой домен — подозрительно."),
                        ],
                    ),
                    (
                        "TCP 16–20KB тест",
                        vec![
                            ("DETECTED", p.error, "Обрыв соединения после отправки 14–36 KB."),
                            ("OK", p.success, "Все 10 запросов (до 40 КБ) прошли без обрыва."),
                            ("MIXED", p.warning, "Смешанные результаты — балансировка DPI у провайдера."),
                        ],
                    ),
                    (
                        "Прочее",
                        vec![
                            ("OK", p.success, "Сайт доступен (200–4xx без признаков блокировки)."),
                            ("READ TIMEOUT", p.error, "Сервер принял запрос, но ответ не пришёл вовремя: DPI-обрыв или замедление, потери пакетов или перегрузка сервера."),
                            ("POOL TIMEOUT", p.error, "Исчерпан пул сокетов — снизьте число параллельных запросов."),
                            ("—", p.text_secondary, "Нет данных или значение не применимо."),
                        ],
                    ),
                    (
                        "Telegram и белые SNI",
                        vec![
                            ("ОК · ЗАМЕДЛЕНИЕ · ОБРЫВ", p.warning, "Скорость медиа-трафика Telegram: норма, замедление, обрыв загрузки или выгрузки."),
                            ("НЕДОСТУПНО · ОШИБКА · ЧАСТИЧНО", p.error, "Медиа-трафик Telegram недоступен, проверка не выполнена или ответила только часть дата-центров."),
                            ("Найден · Не найден · Бан/рейт-лимит", p.text_secondary, "Результат поиска белого SNI для AS; пометка «бан после» — рабочий SNI найден, но далее AS начал отклонять соединения."),
                        ],
                    ),
                ]
            } else {
                vec![
                    (
                        "TLS / DPI",
                        vec![
                            ("TLS DPI", p.error, "DPI breaks or manipulates TLS: EOF, bad record, handshake abort."),
                            ("TLS MITM", p.error, "Man-in-the-Middle: substituted certificate (Unknown CA, Cert expired, Hostname mismatch)."),
                            ("NO CA BUNDLE", p.warning, "No root certificates (CA bundle) in the system for verification."),
                            ("TLS BLOCK", p.error, "A TLS version or the whole protocol is blocked (protocol_version alert)."),
                            ("TLS RST", p.error, "Active TCP RST on ClientHello (TLS handshake reset)."),
                            ("TLS DROP", p.error, "TLS handshake timeout — packets are silently dropped (no RST)."),
                            ("UNKNOWN", p.text_secondary, "Unknown error (exception type in parentheses)."),
                            ("NO TLS1.3", p.error, "Server does not support TLS 1.3 (normal for old servers)."),
                        ],
                    ),
                    (
                        "TCP / Connection",
                        vec![
                            ("TCP RST", p.error, "Connection reset (TCP RST packet from DPI or server)."),
                            ("SYN DROP", p.error, "TCP connection timeout — SYN sent, no reply."),
                            ("ABORT", p.error, "Connection aborted (ConnectionAborted / BrokenPipe)."),
                            ("REFUSED", p.error, "TCP connection refused (ECONNREFUSED)."),
                            ("TIMEOUT", p.error, "Timeout: SYN drop, read timeout or OS timeout."),
                            ("NET UNREACH", p.error, "No route to network (ICMP unreachable)."),
                            ("HOST UNREACH", p.error, "No route to host."),
                            ("OS ERR", p.error, "Other OS errors (errno)."),
                        ],
                    ),
                    (
                        "DNS",
                        vec![
                            ("DNS FAIL", p.warning, "The domain did not resolve via the system resolver."),
                            ("DNS FAKE", p.error, "The domain IP matches a known provider stub."),
                            ("LOCAL IP", p.warning, "DNS returned a local or private address (AdGuard/hosts/Pi-hole?)."),
                            ("TIMEOUT", p.error, "The DNS server did not respond in time."),
                            ("BLOCKED", p.error, "The DoH server is blocked by the provider (HTTP failed)."),
                            ("NXDOMAIN", p.error, "The domain does not exist according to this server."),
                        ],
                    ),
                    (
                        "HTTP / Blocking",
                        vec![
                            ("BLOCKED", p.error, "HTTP 451 — unavailable for legal reasons."),
                            ("ISP PAGE", p.error, "The resolved IP is a provider stub (DNS substitution)."),
                            ("REDIR (green)", p.success, "Redirect to the same domain or subdomain — normal."),
                            ("REDIR (red)", p.error, "Redirect to a foreign domain — suspicious."),
                        ],
                    ),
                    (
                        "TCP 16–20KB test",
                        vec![
                            ("DETECTED", p.error, "Connection drop after sending 14–36 KB."),
                            ("OK", p.success, "All 10 requests (up to 40 KB) completed without a drop."),
                            ("MIXED", p.warning, "Mixed results — DPI load balancing at the provider."),
                        ],
                    ),
                    (
                        "Misc",
                        vec![
                            ("OK", p.success, "Site is available (200–4xx without blocking signs)."),
                            ("READ TIMEOUT", p.error, "The server accepted the request but no response arrived in time: DPI drop or slowdown, packet loss or server overload."),
                            ("POOL TIMEOUT", p.error, "Socket pool exhausted — reduce concurrency."),
                            ("—", p.text_secondary, "No data or not applicable."),
                        ],
                    ),
                    (
                        "Telegram and whitelist SNI",
                        vec![
                            ("OK · SLOW · DROP", p.warning, "Telegram media speed: normal, slow, stalled download or upload."),
                            ("BLOCKED · ERROR · PARTIAL", p.error, "Telegram media traffic is blocked, the check failed, or only some data centers answered."),
                            ("Found · Not found · Ban/rate limit", p.text_secondary, "Whitelist SNI search result for an AS; “ban after” marks a working SNI found before the AS started rejecting connections."),
                        ],
                    ),
                ]
            };
            let sgap = 14.0;
            let scol_w = ((ui.available_width() - sgap) / 2.0).max(150.0);
            for (title, items) in &groups {
                ui.label(
                    RichText::new(*title)
                        .font(font_semi(11.5))
                        .color(p.accent),
                );
                ui.add_space(3.0);
                for chunk in items.chunks(2) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (i, (tokens, color, desc)) in chunk.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(sgap);
                            }
                            ui.allocate_ui_with_layout(
                                egui::vec2(scol_w, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(scol_w);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(*tokens)
                                                .font(font_semi(12.0))
                                                .color(*color),
                                        )
                                        .wrap(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(*desc)
                                                .font(font_reg(11.5))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        }
                    });
                    ui.add_space(4.0);
                }
                ui.add_space(4.0);
            }
        });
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
                ("Обычные строки", raw, "Информационный вывод движка DPI-детектора."),
                ("── дата · событие ──", p.text_secondary, "Строки начала и завершения сессии проверки."),
                ("Метки на полосе прокрутки", accent, "Отметки дат начала сессий; при наведении показывается дата."),
            ]);
        } else {
            items.extend([
                ("ERROR / FAIL / DETECTED / TIMEOUT", err, "Errors, blocking, drops, timeouts."),
                ("DNS FAKE / TCP RST", err, "Sign of DNS substitution or connection reset."),
                ("WARN / ALERT / LOCAL IP / ПОДМЕНА / ЗАМЕДЛЕНИЕ", warn, "Warnings, suspicious DNS answers, slowdown."),
                ("OK / ✓ / ЗАВЕРШЕНО / УСПЕШНО / ВЫПОЛНЕНО", ok, "Successful checks and completed operations."),
                ("Regular lines", raw, "Informational output of the DPI detector engine."),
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
                // Invisible wheel strip over the floating scrollbar: the wheel
                // scrolls this panel only there; outside it scrolls the page.
                let zone_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                        log_origin.y,
                    ),
                    egui::vec2(RESULTS_SCROLL_ZONE_W, VIEW_H),
                );
                let pointer_in_zone = ui.ctx().pointer_latest_pos().map_or(false, |pos| {
                    zone_rect.contains(pos) && ui.clip_rect().contains(pos)
                });
                let held_scroll = if pointer_in_zone {
                    None
                } else {
                    Some(ui.ctx().input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)))
                };
                let base_style = ui.style().clone();
                let content_w = (log_w - RESULTS_SCROLL_COL_W).max(80.0);
                ui.scope(|ui| {
                    style_floating_scroll(ui, p);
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
            mixed,
            elapsed_ms,
        } => {
            if ru {
                format!(
                    "TCP 16–20 KB: OK {ok}/{total} | блок. {blocked} | смеш. {mixed} | {:.1} s",
                    *elapsed_ms as f64 / 1000.0
                )
            } else {
                format!(
                    "TCP 16–20 KB: OK {ok}/{total} | blocked {blocked} | mixed {mixed} | {:.1} s",
                    *elapsed_ms as f64 / 1000.0
                )
            }
        }
        NativeEvent::TcpRow {
            id,
            asn,
            provider,
            ip,
            status,
            detail,
        } => format!("{id} {asn} {provider} {ip}: {status} ({detail})"),
        NativeEvent::SniRow {
            asn,
            ip,
            found,
            ban,
            detail,
        } => {
            let names = if found.is_empty() {
                if ru { "—" } else { "—" }.to_string()
            } else {
                found.join(", ")
            };
            if *ban {
                if ru {
                    format!("SNI {asn} ({ip}): {names} · бан: {detail}")
                } else {
                    format!("SNI {asn} ({ip}): {names} · ban: {detail}")
                }
            } else {
                format!("SNI {asn} ({ip}): {names}")
            }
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
        let ip_line = |label: &str, ii: &dpi_native::IpInfo, fallback: &Option<String>| {
            let ip = ii.ip.clone().or_else(|| fallback.clone());
            let mut parts: Vec<String> = Vec::new();
            parts.push(format!("{label}: {}", ip.as_deref().unwrap_or("-")));
            if ii.timed_out {
                parts.push("timeout".into());
            }
            if let Some(sn) = &ii.subnet {
                parts.push(format!("Subnet: {sn}"));
            }
            if let Some(ms) = ii.ttlb_ms {
                parts.push(format!("TTLB: {ms} ms"));
            }
            if let Some(a) = &ii.asn {
                parts.push(format!("ASN: AS{a}"));
            }
            if let Some(o) = &ii.org {
                if !o.is_empty() {
                    parts.push(format!("Org: {o}"));
                }
            }
            if let Some(c) = &ii.cc {
                if !c.is_empty() {
                    parts.push(format!("Location: {c}"));
                }
            }
            parts.join(" | ")
        };
        match &info.v4 {
            Some(v4) => s.push_str(&ip_line("IPv4", v4, &info.ipv4)),
            None => s.push_str(&format!("IPv4: {}", info.ipv4.as_deref().unwrap_or("-"))),
        }
        s.push('\n');
        match &info.v6 {
            Some(v6) => s.push_str(&ip_line("IPv6", v6, &info.ipv6)),
            None => s.push_str(&format!("IPv6: {}", info.ipv6.as_deref().unwrap_or("-"))),
        }
        s.push('\n');
        if info.no_public_ip {
            s.push_str("No public IP: true\n");
        }
        let sys = &info.system;
        if let Some(os) = &sys.os {
            s.push_str(&format!("OS: {os}\n"));
        }
        let mark_doh = |ip: &str| -> String {
            if sys.doh.iter().any(|d| d == ip) {
                format!("{ip}(DoH)")
            } else {
                ip.to_string()
            }
        };
        if !sys.active.is_empty() {
            let ips: Vec<String> = sys.active.iter().map(|(ip, _)| mark_doh(ip)).collect();
            let tail = sys
                .active_name
                .as_ref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            s.push_str(&format!("System DNS: {}{tail}\n", ips.join(", ")));
        } else if !info.dns.is_empty() {
            s.push_str(&format!("System DNS: {}\n", info.dns.join(", ")));
        }
        if let (Some(name), Some(ip)) = (&sys.active_name, &sys.active_ip) {
            s.push_str(&format!("Active interface: {ip} ({name})\n"));
        }
        for (ip, name) in &sys.other_static {
            s.push_str(&format!("Inactive DNS: {} ({name})\n", mark_doh(ip)));
        }
        if let Some(up) = &sys.upstream {
            let label = sys
                .upstream_label
                .as_deref()
                .unwrap_or("Router resolver");
            s.push_str(&format!("{label}: {up}\n"));
        }
        s.push_str(&format!(
            "Bypass/VPN: {}\n\n",
            if info.bypass.is_empty() {
                "-".to_string()
            } else {
                info.bypass.join(", ")
            }
        ));
    }
    if let Some(dns) = &rep.dns {
        s.push_str(&format!(
            "== DNS ==\nUDP {}/{} · DoH {}/{} · DoT {}/{}\n",
            dns.udp_ok, dns.udp_total, dns.doh_ok, dns.doh_total, dns.dot_ok, dns.dot_total
        ));
        s.push_str(&format!(
            "Resolver hijack: {} ({} of {})\n",
            if dns.hijacked_brands.is_empty() {
                "-".to_string()
            } else {
                dns.hijacked_brands.join(", ")
            },
            dns.hijacked_brands.len(),
            dns.resolvers_total
        ));
        s.push_str(&format!(
            "Answer substitution: {} of {} UDP resolvers (FakeIP: {}, other: {})\n",
            dns.subst_sub,
            dns.subst_total,
            dns.fakeip_sub,
            dns.subst_sub.saturating_sub(dns.fakeip_sub)
        ));
        if let Some(stub) = &dns.top_stub {
            s.push_str(&format!(
                "Top stub IP: {stub}{}\n",
                if dns.top_stub_fakeip { " (FakeIP)" } else { "" }
            ));
        }
        for h in &dns.hijack {
            s.push_str(&format!("HIJACK: {h}\n"));
        }
        let cells_txt = |cells: &[dpi_native::DnsCell]| -> String {
            if cells.is_empty() {
                "-".to_string()
            } else {
                cells
                    .iter()
                    .map(|c| format!("{} [{}]", c.text, c.kind))
                    .collect::<Vec<_>>()
                    .join(" / ")
            }
        };
        for r in &dns.providers {
            let egress: Vec<String> = r.egress.iter().map(|c| c.text.clone()).collect();
            s.push_str(&format!(
                "{} | DoH: {} | DoT: {} | UDP: {} | Egress: {} | Substitution: {}\n",
                r.name,
                cells_txt(&r.doh),
                cells_txt(&r.dot),
                cells_txt(&r.udp),
                if egress.is_empty() { "-".to_string() } else { egress.join(" / ") },
                cells_txt(&r.subst)
            ));
        }
        if !dns.allowed.is_empty() {
            s.push_str(&format!("Allowed domains: {}\n", dns.allowed.join(", ")));
        }
        if !dns.forbidden.is_empty() {
            s.push_str(&format!("Check domains: {}\n", dns.forbidden.join(", ")));
        }
        s.push('\n');
    }
    if let Some(dom) = &rep.domains {
        s.push_str(&format!(
            "== Domains ==\nTotal: {} · HTTP {}/{} · TLS1.2 {}/{} · TLS1.3 {}/{} · blocked {} · DNS FAIL {} · no IPv6 {}\n",
            dom.total, dom.http_ok, dom.total, dom.tls12_ok, dom.total, dom.tls13_ok, dom.total,
            dom.blocked, dom.dns_fail, dom.no_ipv6_count
        ));
        for r in &dom.rows {
            let detail = if r.detail.trim().is_empty() {
                String::new()
            } else {
                format!(" | {}", r.detail.replace('\n', " / "))
            };
            s.push_str(&format!(
                "{} [{}] HTTP={}({}) TLS1.2={}({}) TLS1.3={}({}){}\n",
                r.domain, r.ip, r.http, r.http_kind, r.tls12, r.tls12_kind, r.tls13,
                r.tls13_kind, detail
            ));
        }
        if dom.fakeip_stub_count > 0
            || !dom.isp_stubs.is_empty()
            || !dom.local_stubs.is_empty()
            || dom.real_dns_fail > 0
        {
            s.push_str(&format!("DNS notes: FakeIP {} domains", dom.fakeip_stub_count));
            if !dom.isp_stubs.is_empty() {
                let list: Vec<String> = dom
                    .isp_stubs
                    .iter()
                    .map(|(ip, n)| format!("{ip} x{n}"))
                    .collect();
                s.push_str(&format!(" · ISP stubs: {}", list.join(", ")));
            }
            if !dom.local_stubs.is_empty() {
                let list: Vec<String> = dom
                    .local_stubs
                    .iter()
                    .map(|(ip, n)| format!("{ip} x{n}"))
                    .collect();
                s.push_str(&format!(" · local IPs: {}", list.join(", ")));
            }
            s.push_str(&format!(" · DNS FAIL {} sites", dom.real_dns_fail));
            s.push('\n');
        }
        s.push('\n');
    }
    if let Some(tcp) = &rep.tcp16 {
        s.push_str(&format!(
            "== TCP 16-20KB ==\nOK {}/{} · blocked {} · mixed {} · {:.1} s\n",
            tcp.ok, tcp.total, tcp.blocked, tcp.mixed, tcp.elapsed_ms as f64 / 1000.0
        ));
        for r in &tcp.rows {
            s.push_str(&format!(
                "{} {} {} {}:{} [{}] {} ({})\n",
                r.id, r.asn, r.provider, r.ip, r.port, r.status, r.kind, r.detail
            ));
        }
        s.push('\n');
    }
    if let Some(sni) = &rep.sni {
        s.push_str(&format!(
            "== Whitelist SNI ==\nDetected AS: {} · found AS: {} · SNI list: {} · no blocked AS: {}\n",
            sni.detected_as, sni.found_as, sni.sni_total, sni.no_blocked_as
        ));
        for g in &sni.groups {
            let mut found_txt = if g.found.is_empty() {
                "-".to_string()
            } else {
                g.found
                    .iter()
                    .enumerate()
                    .map(|(i, n)| match g.found_notes.get(i).filter(|x| !x.trim().is_empty()) {
                        Some(note) => format!("{n} {note}"),
                        None => n.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if g.ban_after {
                found_txt.push_str(&format!(" | ban after: {}", g.ban_detail));
            }
            s.push_str(&format!(
                "{} {} ({}): [{}] {}\n",
                g.provider, g.asn, g.ip, g.status, found_txt
            ));
        }
        s.push('\n');
    }
    if let Some(tg) = &rep.telegram {
        s.push_str(&format!(
            "== Telegram ==\nVerdict: {}\nDC: {}/{}\n",
            tg.verdict, tg.dc_ok, tg.dc_total
        ));
        for d in &tg.dc_rows {
            match d.ms {
                Some(ms) if d.reachable => {
                    s.push_str(&format!("DC {} ({}): {} ms\n", d.name, d.ip, ms))
                }
                _ => s.push_str(&format!(
                    "DC {} ({}): {}\n",
                    d.name,
                    d.ip,
                    if d.reachable { "reachable" } else { "-" }
                )),
            }
        }
        let speed_line = |label: &str, x: &dpi_native::TgSpeed| -> String {
            format!(
                "{label}: {} · avg {:.0} B/s · peak {:.0} B/s · {} bytes · {:.1} s{}\n",
                x.status,
                x.avg_bps,
                x.peak_bps,
                x.bytes,
                x.duration_s,
                x.drop_at_sec
                    .map(|v| format!(" · drop at {v}s"))
                    .unwrap_or_default()
            )
        };
        s.push_str(&speed_line("Download", &tg.download));
        s.push_str(&speed_line("Upload", &tg.upload));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::{dpi_format_tests, dpi_long_started, dpi_short_started};

    #[test]
    fn dpi_history_formatters() {
        assert_eq!(dpi_short_started("2026-12-30 10:02:07"), "30.12 10:02");
        assert_eq!(
            dpi_long_started("2026-12-30 10:02:07"),
            "30.12.2026 10:02:07"
        );
        assert_eq!(dpi_short_started("не дата"), "не дата");
        assert_eq!(dpi_long_started(""), "");
        assert_eq!(dpi_format_tests("0123"), "0–3");
        assert_eq!(dpi_format_tests("012345"), "0–5");
        assert_eq!(dpi_format_tests("013"), "0–1, 3");
        assert_eq!(dpi_format_tests("2"), "2");
        assert_eq!(dpi_format_tests("3210"), "0–3");
        assert_eq!(dpi_format_tests(""), "—");
    }
}

