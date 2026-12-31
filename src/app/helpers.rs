//! Small domain helpers shared by pages and dialogs.
//!
//! Formats status/result messages, validates port ranges, handles DPI colors
//! and temporary file signatures. Kept free-standing so both UI and tests can
//! use them without touching the main `App` state.
use super::*;
use crate::core;
use eframe::egui;
use egui::Color32;

/// Russian counted noun: `ru_plural(3, "строка", "строки", "строк")` →
/// "3 строки".
pub(super) fn ru_plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let m10 = n % 10;
    let m100 = n % 100;
    let word = if m10 == 1 && m100 != 11 {
        one
    } else if (2..=5).contains(&m10) && !(12..=15).contains(&m100) {
        few
    } else {
        many
    };
    format!("{n} {word}")
}

/// English counted noun: `en_plural(1, "line", "lines")` → "1 line".
pub(super) fn en_plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Compact byte size for the backup list (`3.1 КБ` / `3.1 KB`).
pub(super) fn human_size(bytes: u64, ru: bool) -> String {
    if bytes >= 1024 {
        format!(
            "{:.1} {}",
            bytes as f64 / 1024.0,
            if ru { "КБ" } else { "KB" }
        )
    } else {
        format!("{bytes} {}", if ru { "Б" } else { "B" })
    }
}

pub(super) fn file_sig(path: &std::path::Path) -> u64 {
    let meta = std::fs::metadata(path).ok();
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let len = meta.map(|m| m.len()).unwrap_or(0);
    mtime ^ len.rotate_left(17)
}

pub(super) fn split_range(s: &str) -> (String, String) {
    match s.split_once('-') {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => ("1024".to_string(), "65535".to_string()),
    }
}

pub(super) fn valid_port(min: &str, max: &str) -> bool {
    match (min.trim().parse::<u32>(), max.trim().parse::<u32>()) {
        (Ok(a), Ok(b)) => a >= 1024 && b <= 65535 && a < b,
        _ => false,
    }
}

/// Returns a normalized `min-max` range when the fields hold a valid range.
pub(super) fn port_range(min: &str, max: &str) -> Option<String> {
    if valid_port(min, max) {
        Some(format!("{}-{}", min.trim(), max.trim()))
    } else {
        None
    }
}

/// Fixed-width row label so TCP and UDP inputs line up on both rows.
/// Shortens a long path or URL by replacing its middle with an ellipsis.
pub(super) fn shorten_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return text.to_string();
    }
    let head = (max_chars - 1) / 2;
    let tail = max_chars - 1 - head;
    let left: String = chars[..head].iter().collect();
    let right: String = chars[chars.len() - tail..].iter().collect();
    format!("{left}…{right}")
}

pub(super) fn port_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(38.0, 30.0), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        font_reg(TEXT_BODY),
        p.text_secondary,
    );
}

pub(super) fn port_dash(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 30.0), Sense::hover());
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "—",
        font_reg(TEXT_BODY),
        p.text_secondary,
    );
}

/// Short result text for an IPSet/hosts update, shared by the UI thread (which
/// also records it in the history) and the background thread (which raises the
/// Windows notification when the window is hidden).
pub(super) fn list_result(ru: bool, hosts: bool, outcome: core::ListOutcome) -> (NoticeKind, String) {
    let l = |ru_s: &str, en: &str| if ru { ru_s.to_string() } else { en.to_string() };
    match outcome {
        core::ListOutcome::Updated => {
            if hosts {
                (
                    NoticeKind::Success,
                    l(
                        "Файл hosts обновлён: новые записи добавлены.",
                        "The hosts file was updated: new entries were appended.",
                    ),
                )
            } else {
                (
                    NoticeKind::Success,
                    l(
                        "Список IPSet обновлён в папке lists.",
                        "The IPSet list was updated in the lists folder.",
                    ),
                )
            }
        }
        core::ListOutcome::AlreadyUpToDate => (
            NoticeKind::Info,
            if hosts {
                l("Файл hosts уже актуальный.", "The hosts file is already up to date.")
            } else {
                l(
                    "Список IPSet уже актуальный.",
                    "The IPSet list is already up to date.",
                )
            },
        ),
        core::ListOutcome::DownloadFailed => (
            NoticeKind::Error,
            if hosts {
                l(
                    "Не удалось скачать hosts. Проверьте подключение к интернету.",
                    "Could not download the hosts file. Check the internet connection.",
                )
            } else {
                l(
                    "Не удалось скачать IPSet. Проверьте подключение к интернету.",
                    "Could not download the IPSet list. Check the internet connection.",
                )
            },
        ),
        // Handled by note_github_unavailable before list_result is called.
        core::ListOutcome::GithubUnavailable => (
            NoticeKind::Warning,
            l(
                "GitHub недоступен. Проверьте подключение к интернету.",
                "GitHub is unreachable. Check your internet connection.",
            ),
        ),
        core::ListOutcome::SaveFailed => (
            NoticeKind::Error,
            if hosts {
                l(
                    "Не удалось сохранить hosts. Запустите приложение от администратора.",
                    "Could not save the hosts file. Run the app as administrator.",
                )
            } else {
                l(
                    "Не удалось сохранить список IPSet. Запустите приложение от администратора.",
                    "Could not save the IPSet list. Run the app as administrator.",
                )
            },
        ),
    }
}

pub(super) fn manual_result(ru: bool, name: &str, code: i32) -> (NoticeKind, String) {
    if code == 0 {
        let text = if ru {
            format!("Стратегия «{name}» запущена вручную. Обход работает.")
        } else {
            format!("The strategy «{name}» was started manually. The bypass is running.")
        };
        (NoticeKind::Success, text)
    } else {
        let text = if ru {
            format!(
                "Не удалось запустить стратегию «{name}». Подробности — на вкладке «Лог»."
            )
        } else {
            format!(
                "Could not start the strategy «{name}». See the Log tab for details."
            )
        };
        (NoticeKind::Error, text)
    }
}

pub(super) fn install_result(ru: bool, name: &str, code: i32, state: &str) -> (NoticeKind, String) {
    if state == "running" {
        let text = if ru {
            format!(
                "Стратегия «{name}» установлена как служба Windows и запущена. Обход будет стартовать автоматически."
            )
        } else {
            format!(
                "The strategy «{name}» was installed as a Windows service and started. It will now run automatically."
            )
        };
        (NoticeKind::Success, text)
    } else if state == "not_installed" {
        let text = if ru {
            format!(
                "Не удалось установить стратегию «{name}» как службу. Убедитесь, что программа запущена от имени администратора, и посмотрите вкладку «Лог»."
            )
        } else {
            format!(
                "Could not install the strategy «{name}» as a service. Make sure the program runs as administrator and check the Log tab."
            )
        };
        (NoticeKind::Error, text)
    } else {
        let mut text = if ru {
            format!(
                "Служба для стратегии «{name}» создана, но не запустилась. Подробности — на вкладке «Лог»."
            )
        } else {
            format!(
                "The service for the strategy «{name}» was created but did not start. See the Log tab for details."
            )
        };
        if code != 0 {
            text.push_str(&format!(
                " ({} {code})",
                if ru { "код" } else { "exit code" }
            ));
        }
        (NoticeKind::Warning, text)
    }
}

pub(super) fn stop_bypass_result(
    ru: bool,
    code: i32,
    stopped: bool,
    had_service: bool,
) -> (NoticeKind, String) {
    let l = |ru_s: &str, en: &str| if ru { ru_s.to_string() } else { en.to_string() };
    if code == 0 && stopped {
        let text = if had_service {
            l(
                "Обход остановлен. Служба удалена, драйвер выгружен.",
                "Bypass stopped. The service was removed and the driver unloaded.",
            )
        } else {
            l(
                "Обход остановлен. Драйвер выгружен.",
                "Bypass stopped. The driver was unloaded.",
            )
        };
        (NoticeKind::Success, text)
    } else if stopped {
        (
            NoticeKind::Warning,
            l(
                "Обход остановлен, но команда завершилась с ошибкой. Подробности — на вкладке «Лог».",
                "Bypass stopped, but the command reported an error. See the Log tab for details.",
            ),
        )
    } else {
        (
            NoticeKind::Error,
            l(
                "Не удалось полностью остановить обход. Подробности — на вкладке «Лог».",
                "Could not fully stop the bypass. See the Log tab for details.",
            ),
        )
    }
}

pub(super) fn dpi_status_color(p: &Palette, s: &str) -> Color32 {
    let up = s.to_ascii_uppercase();
    if s == "OK" || s == "OPEN" || s.starts_with("OK (") {
        p.success
    } else if s == "NO"
        || up.contains("DETECTED")
        || up.contains("FAIL")
        || up.contains("ALERT")
        || up.contains("BLOCK")
        || up.contains("RST")
        || up.contains("TIMEOUT")
        || up.contains("INJECT")
        || up.contains("REFUSED")
        || up.contains("PROXY ERR")
        || up.contains("EOF")
        || up.contains("NO ANSWER")
        || up.starts_with("RCODE")
    {
        p.error
    } else {
        p.warning
    }
}

pub(super) fn dpi_line_day(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("── ")?;
    let day = rest.get(0..10)?;
    let b = day.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(|c| c.is_ascii_digit())
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[8..10].iter().all(|c| c.is_ascii_digit())
    {
        Some(day.to_string())
    } else {
        None
    }
}

pub(super) fn dpi_error_line_color(p: &Palette, line: &str) -> Color32 {
    let up = line.to_ascii_uppercase();
    let has_token = |token: &str| {
        up.split(|c: char| !c.is_alphanumeric())
            .any(|w| w == token)
    };
    if up.contains("DETECTED")
        || up.contains("ERROR")
        || up.contains("FAIL")
        || up.contains("DNS FAKE")
        || up.contains("TIMEOUT")
        || up.contains("TCP RST")
        || up.contains("БЛОК")
        || up.contains("ОШИБК")
        || up.contains("НЕДОСТУП")
    {
        p.error
    } else if up.contains("WARN")
        || up.contains("ALERT")
        || up.contains("LOCAL IP")
        || up.contains("ПОДМЕНА")
        || up.contains("ЗАМЕДЛ")
    {
        p.warning
    } else if has_token("OK")
        || up.contains('✓')
        || up.contains("ГОТОВ")
        || up.contains("ЗАВЕРШ")
        || up.contains("УСПЕШ")
        || up.contains("ВЫПОЛН")
    {
        p.success
    } else {
        p.console_text
    }
}

