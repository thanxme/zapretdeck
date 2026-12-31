//! Message pump, background result processing and periodic UI timers.
//!
//! Handles every `Msg` sent by worker threads (logs, progress, status updates,
//! test/update/DPI/Telegram results), builds diagnostic popup bodies and advances
//! toast/timer state each frame. All state changes go through `App`.
use super::*;
use crate::{core, dpi, dpi_report, tgproxy, tray, update};
use eframe::egui;
mod core_msg;
mod dpi_msg;
mod tgproxy_msg;
mod update_msg;

impl App {
    // ===================== message handling =====================
    pub(super) fn handle(&mut self, msg: Msg) {
        // Route each worker message to the module that owns its state.
        if matches!(
            &msg,
            Msg::TgProxyInstallDone { .. }
                | Msg::TgProxyChecked { .. }
                | Msg::TgProxyActionDone { .. }
                | Msg::TgProxyRollbackDone(_)
                | Msg::TgProxyRemoveDone(_)
                | Msg::TgProxyIntegrityDone(_)
                | Msg::TgProxyAutoIntegrity(_)
                | Msg::TgProxyLogLine(_)
                | Msg::TgProxySwitchDone { .. }
        ) {
            self.handle_tgproxy_msg(msg);
        } else if matches!(
            &msg,
            Msg::DpiStage(_)
                | Msg::DpiProgress { .. }
                | Msg::DpiLine { .. }
                | Msg::DpiNativeLine(_)
                | Msg::DpiDone(_)
                | Msg::DpiOfficialDone { .. }
                | Msg::DpiAutoUpdate(_)
                | Msg::DpiCheckDone { .. }
                | Msg::DpiInstallDone { .. }
                | Msg::DpiRollbackDone(_)
                | Msg::DpiRemoveDone(_)
                | Msg::DpiIntegrityDone(_)
        ) {
            self.handle_dpi_msg(msg);
        } else if matches!(
            &msg,
            Msg::TestBegin { .. }
                | Msg::TestDone { .. }
                | Msg::UpdateCheck { .. }
                | Msg::UpdateProgress { .. }
                | Msg::UpdatePrepared { .. }
                | Msg::UpdatePrepareFailed { .. }
                | Msg::AutoUpdateStaged { .. }
                | Msg::AutoUpdateCancelled
                | Msg::ManagerChecked { .. }
                | Msg::ManagerProgress(_)
                | Msg::ManagerDownloaded { .. }
                | Msg::AutoFileCheck(_)
        ) {
            self.handle_update_msg(msg);
        } else {
            self.handle_core_msg(msg);
        }
    }
    /// Requests a background integrity check if the automatic check is on.
    /// The scheduler picks the due timer up within a couple of seconds.
    pub(super) fn trigger_auto_integrity(&mut self) {
        if self.settings.integrity_auto {
            *core::lock(&self.shared.next_integrity) = Instant::now();
        }
    }

    pub(super) fn result_text(&self, kind: OpKind) -> (String, String) {
        let (title, body) = match kind {
            OpKind::Manual => (
                self.lv("Запуск стратегии", "Run strategy"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия запущена вручную. Процесс обхода (winws.exe или winws2.exe) должен работать.",
                        "The strategy was started manually. The bypass process (winws.exe or winws2.exe) should now be running."
                    ),
                    self.l(
                        "Как проверить: диспетчер задач → вкладка «Подробности» → процесс winws.exe или winws2.exe.",
                        "To verify: Task Manager → Details tab → look for winws.exe or winws2.exe."
                    )
                ),
            ),
            OpKind::Install => (
                self.lv("Установка службы", "Install service"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия установлена как служба Windows и запущена. Обход будет стартовать автоматически.",
                        "The strategy was installed as a Windows service and started. It will now run automatically."
                    ),
                    self.l(
                        "Как проверить: Win+R → services.msc → служба «zapret» в состоянии «Выполняется».",
                        "To verify: Win+R → services.msc → the «zapret» service is Running."
                    )
                ),
            ),
            OpKind::StopBypass => (
                self.lv("Остановка обхода", "Stop bypass"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Обход остановлен. Если он работал как служба Windows, служба «zapret» остановлена и удалена; драйвер WinDivert выгружен.",
                        "The bypass was stopped. If it ran as a Windows service, the «zapret» service was stopped and removed; the WinDivert driver was unloaded."
                    ),
                    self.l(
                        "Как проверить: в диспетчере задач нет процесса winws.exe или winws2.exe, а в services.msc нет запущенной службы «zapret».",
                        "To verify: Task Manager shows no winws.exe or winws2.exe process and services.msc shows no running «zapret» service."
                    )
                ),
            ),
            OpKind::Diagnostics => (
                self.lv("Диагностика", "Diagnostics"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Диагностика завершена. Полный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "Diagnostics finished. The full output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: убедитесь, что нет конфликтующих служб и процесс winws.exe или winws2.exe запускается.",
                        "To verify: ensure there are no conflicting services and winws.exe or winws2.exe can start."
                    )
                ),
            ),
            OpKind::Update => (
                self.lv("Установка zapret", "zapret install"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Файлы zapret установлены или обновлены. Активная стратегия/служба перезапущена автоматически.",
                        "The zapret files were installed or updated. The active strategy/service was restarted automatically."
                    ),
                    self.l(
                        "Как проверить: закройте это окно — версия в заголовке и статус обновятся, а файлы появятся в папке zapret.",
                        "To verify: close this window — the version in the title bar and the status refresh, and the files appear in the zapret folder."
                    )
                ),
            ),
            OpKind::Menu => (
                self.lv("Операция", "Operation"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Операция выполнена. Подробный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "The operation finished. The detailed output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: откройте вкладку «Главное» — статус обновится автоматически.",
                        "To verify: open the Overview tab — the status refreshes automatically."
                    )
                ),
            ),
        };
        (title, body)
    }

    /// Human-readable diagnostics result: the detected problems with concrete
    /// remediation steps plus only the check results reported by `service.bat`
    /// (no raw log dump).
    pub(super) fn diagnostics_body(&self, raw: &str, code: i32) -> String {
        const CHECKS: [(&str, &str, &str); 19] = [
            (
                "Base Filtering Engine is not running",
                "Запустите службу «Base Filtering Engine»: Win+R → services.msc → найдите «Base Filtering Engine» → Запустить.",
                "Start the \"Base Filtering Engine\" service: Win+R → services.msc → find \"Base Filtering Engine\" → Start.",
            ),
            (
                "System proxy is enabled",
                "Отключите системный прокси: Параметры → Сеть и Интернет → Прокси → Выкл.",
                "Disable the system proxy: Settings → Network & Internet → Proxy → Off.",
            ),
            (
                "Failed to enable TCP timestamps",
                "Включите TCP timestamps вручную: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
                "Enable TCP timestamps manually: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
            ),
            (
                "Adguard process found",
                "Закройте или удалите Adguard — он может мешать Discord.",
                "Close or uninstall Adguard — it can interfere with Discord.",
            ),
            (
                "Killer services found",
                "Отключите или удалите службы Killer.",
                "Disable or uninstall the Killer services.",
            ),
            (
                "Intel Connectivity Network Service found",
                "Отключите службу «Intel Connectivity Network Service».",
                "Disable the \"Intel Connectivity Network Service\".",
            ),
            (
                "Check Point services found",
                "Удалите Check Point.",
                "Uninstall Check Point.",
            ),
            (
                "SmartByte services found",
                "Отключите SmartByte: Win+R → services.msc → SmartByte → Отключить.",
                "Disable SmartByte: Win+R → services.msc → SmartByte → Disable.",
            ),
            (
                "Cyrillic characters",
                "Переместите zapret в папку без кириллицы, например C:\\zapret.",
                "Move zapret to a folder without Cyrillic characters, e.g. C:\\zapret.",
            ),
            (
                "OneDrive folder",
                "Переместите zapret из папки OneDrive.",
                "Move zapret out of the OneDrive folder.",
            ),
            (
                "WinDivert64.sys file NOT found",
                "Файл WinDivert64.sys отсутствует в папке bin — переустановите zapret.",
                "The WinDivert64.sys file is missing from the bin folder — reinstall zapret.",
            ),
            (
                "VPN services found",
                "Отключите все VPN.",
                "Disable all VPNs.",
            ),
            (
                "configured secure DNS",
                "Настройте безопасный DNS в браузере или в настройках Windows.",
                "Configure secure DNS in your browser or in Windows settings.",
            ),
            (
                "hosts file contains entries",
                "Удалите записи youtube.com / youtu.be из файла hosts.",
                "Remove youtube.com / youtu.be entries from the hosts file.",
            ),
            (
                "Failed to delete WinDivert",
                "Удалите службу WinDivert вручную: Win+R → cmd → sc delete WinDivert.",
                "Remove the WinDivert service manually: Win+R → cmd → sc delete WinDivert.",
            ),
            (
                "Conflicting bypass services",
                "Удалите конфликтующие службы обхода.",
                "Remove the conflicting bypass services.",
            ),
            (
                "Unable to close ",
                "Закройте Discord вручную и повторите очистку кэша.",
                "Close Discord manually and repeat the cache cleanup.",
            ),
            (
                "Failed to remove service",
                "Не удалось удалить конфликтующую службу вручную: Win+R → cmd → sc delete <имя службы>.",
                "Could not remove the conflicting service manually: Win+R → cmd → sc delete <service name>.",
            ),
            (
                "Discord installations were not found",
                "Discord не обнаружен — очистка кэша не требуется.",
                "Discord was not found — no cache cleanup is needed.",
            ),
        ];

        let ru = self.settings.lang == "ru";
        let lower = raw.to_lowercase();
        let mut fixes: Vec<String> = Vec::new();
        let push_fix = |fixes: &mut Vec<String>, text: &str| {
            if !fixes.iter().any(|x| x == text) {
                fixes.push(text.to_string());
            }
        };
        for (kw, r, e) in CHECKS.iter() {
            let key = kw.to_lowercase();
            if !lower.contains(&key) {
                continue;
            }
            // The script may report an issue and then resolve it later (for
            // example, WinDivert is removed after conflicting services or the
            // conflicting services are removed by the user's "Yes" answer).
            if key == "failed to delete windivert" && lower.contains("windivert successfully") {
                continue;
            }
            if key == "conflicting bypass services"
                && lower.contains("successfully removed service")
                && !lower.contains("failed to remove service")
            {
                continue;
            }
            push_fix(&mut fixes, if ru { r } else { e });
        }
        // Cache deletion uses variable paths, so match it separately from the
        // WinDivert-specific "Failed to delete WinDivert" check above.
        if lower
            .lines()
            .any(|l| l.contains("failed to delete") && !l.contains("windivert"))
        {
            push_fix(
                &mut fixes,
                if ru {
                    "Не удалось удалить файлы кэша Discord. Закройте Discord вручную и повторите."
                } else {
                    "Could not delete the Discord cache files. Close Discord manually and repeat."
                },
            );
        }

        let mut body = String::new();
        if code != 0 {
            body.push_str(self.l(
                "Проверку не удалось завершить. Подробности — в разделе «Настройки zapret → Журнал zapret».",
                "The check could not be completed. See “zapret settings → zapret log” for details.",
            ));
        }
        if !fixes.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(self.l(
                "Замечания и рекомендации:",
                "Notes and recommendations:",
            ));
            for fix in fixes {
                body.push_str("\n\n• ");
                body.push_str(&fix);
            }
        } else if code == 0 {
            body.push_str(self.l(
                "Проблем не обнаружено. Все проверки пройдены.",
                "No problems found. All checks passed.",
            ));
        }
        body
    }

    /// Extra diagnostics built into ZapretDeck (beyond service.bat):
    /// bypass/service/driver state, WinDivert hiding, driver files, saved
    /// integrity result and administrator rights.
    pub(super) fn diagnostics_extra_body(&self) -> String {
        let ru = self.settings.lang == "ru";
        let st = &self.status;
        let hidden_active = self.settings.hide_windivert
            && self.env.valid()
            && core::hide_state(&self.env) == core::HideState::Hidden;
        let bypass = if st.service == "running" {
            self.l("работает (служба «zapret»)", "running (service «zapret»)")
                .to_string()
        } else if st.winws {
            self.l("работает (вручную)", "running (manually)").to_string()
        } else {
            self.l("остановлен", "stopped").to_string()
        };
        let strategy = match st.strategy.as_ref().filter(|s| !s.trim().is_empty()) {
            Some(name) if st.service == "running" || st.winws => {
                if ru {
                    format!("запущена: {name}")
                } else {
                    format!("running: {name}")
                }
            }
            Some(name) => {
                if ru {
                    format!("последняя: {name}")
                } else {
                    format!("last: {name}")
                }
            }
            None => self.l("не выбрана", "not selected").to_string(),
        };
        let service = state_label(ru, &st.service);
        let driver = driver_label(ru, &st.driver, hidden_active);
        let hide_state = if !self.env.valid() {
            self.l("файлы zapret не найдены", "zapret files not found")
                .to_string()
        } else {
            match (self.settings.hide_windivert, core::hide_state(&self.env)) {
                (false, core::HideState::Normal) => {
                    self.l("выключено", "disabled").to_string()
                }
                (true, core::HideState::Hidden) => self
                    .l(
                        "включено, скрытые файлы на месте",
                        "enabled, hidden files are in place",
                    )
                    .to_string(),
                (false, core::HideState::Hidden) => self
                    .l(
                        "выключено, но обнаружены скрытые файлы",
                        "disabled, but hidden files were found",
                    )
                    .to_string(),
                (true, core::HideState::Normal) => self
                    .l(
                        "включено, но используются официальные файлы",
                        "enabled, but official files are in use",
                    )
                    .to_string(),
                (false, core::HideState::Unknown) => self
                    .l(
                        "выключено (файлы WinDivert не найдены или неполные)",
                        "disabled (WinDivert files are missing or incomplete)",
                    )
                    .to_string(),
                (true, core::HideState::Unknown) => self
                    .l(
                        "включено (состояние файлов WinDivert не определено)",
                        "enabled (WinDivert file state is unknown)",
                    )
                    .to_string(),
            }
        };
        let has_win_sys = self.env.bin().join("WinDivert64.sys").is_file();
        let has_monkey = self.env.bin().join("Monkey64.sys").is_file();
        let driver_files = if ru {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "есть" } else { "нет" },
                if has_monkey { "есть" } else { "нет" }
            )
        } else {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "present" } else { "missing" },
                if has_monkey { "present" } else { "missing" }
            )
        };
        let integrity = if let Some(report) = &self.integrity {
            if report.has_issues() {
                if ru {
                    format!(
                        "отличия: {} (проверено {})",
                        report.critical_count(),
                        report.checked_at
                    )
                } else {
                    format!(
                        "differences: {} (checked {})",
                        report.critical_count(),
                        report.checked_at
                    )
                }
            } else {
                self.l("без отличий", "no differences").to_string()
                    + &format!(" ({})", report.checked_at)
            }
        } else if self.integrity_error {
            self.l("ошибка проверки", "check failed").to_string()
        } else {
            self.l("не проверялась", "not checked").to_string()
        };
        let admin = if self.is_admin {
            self.l("да", "yes")
        } else {
            self.l("нет", "no")
        };
        let lines = [
            format!("{}: {}", self.lv("Обход", "Bypass"), bypass),
            format!("{}: {}", self.lv("Стратегия", "Strategy"), strategy),
            format!(
                "{}: {}",
                self.lv("Служба «zapret»", "Service «zapret»"),
                service
            ),
            format!(
                "{}: {}",
                self.lv("Драйвер «WinDivert»", "Driver «WinDivert»"),
                driver
            ),
            format!(
                "{}: {}",
                self.lv("Скрытие WinDivert", "WinDivert hiding"),
                hide_state
            ),
            format!("{}: {}", self.lv("Файлы драйвера", "Driver files"), driver_files),
            format!("{}: {}", self.lv("Целостность файлов", "File integrity"), integrity),
            format!("{}: {}", self.lv("Права администратора", "Administrator rights"), admin),
        ];
        let mut out = self
            .lv(
                "Дополнительная диагностика ZapretDeck:",
                "Additional ZapretDeck diagnostics:",
            )
            .to_string();
        for line in lines {
            out.push_str("\n\n• ");
            out.push_str(&line);
        }
        out
    }

    pub(super) fn tick_timers(&mut self, ctx: &egui::Context) {
        if self
            .toast
            .as_ref()
            .map_or(false, |(_, t)| t.elapsed() > Duration::from_secs(6))
        {
            self.pop_toast_queue();
        }
        if (self.toast.is_some() || !self.toast_queue.is_empty())
            && tray::main_window_visible()
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        if let Some(at) = self.hide_at {
            let now = Instant::now();
            if now >= at {
                if tray::is_ready() {
                    self.hide_at = None;
                    tray::hide_main_window();
                } else {
                    // The tray icon has not been registered yet (for example
                    // the logon task started before the taskbar existed). Keep
                    // the main window visible and check again shortly; the
                    // tray thread keeps retrying the icon in parallel. This
                    // guarantees the app always has a reachable UI.
                    self.hide_at = Some(now + Duration::from_millis(400));
                    ctx.request_repaint_after(Duration::from_millis(400));
                }
            } else if tray::main_window_visible() {
                ctx.request_repaint_after(at - now);
            }
        }

        // Remember when the current busy operation started so the progress
        // bar can wait a moment before appearing (no flicker on quick actions).
        if self.busy {
            if self.busy_started.is_none() {
                self.busy_started = Some(Instant::now());
            }
        } else {
            self.busy_started = None;
            self.progress_indeterminate = false;
        }
        // Smoothly chase the real progress value so the bar does not jump on
        // every config/file boundary, and keep repainting for the pulse.
        if let Some(target) = self.progress {
            if self.progress_indeterminate {
                self.progress_view = 0.0;
            } else {
                let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
                let k = 1.0 - (-14.0 * dt).exp();
                self.progress_view += (target - self.progress_view) * k;
                if (target - self.progress_view).abs() < 0.001 {
                    self.progress_view = target;
                }
            }
            if tray::main_window_visible() {
                ctx.request_repaint();
            }
        } else {
            self.progress_view = 0.0;
        }
        if self.busy && tray::main_window_visible() {
            ctx.request_repaint();
        }

        // Manual/UI check in auto mode downloaded a verified update: install
        // it when the user is idle or the window is hidden in the tray.
        if self.manager_update_state == ManagerUpdateState::Ready
            && self.manager_auto
            && self.settings.manager_update_mode == "auto"
            && !self.quitting
        {
            let hidden = !tray::main_window_visible();
            let idle = self.last_user_input.elapsed().as_secs() >= 180;
            if (hidden || idle) && self.manager_update_can_apply() {
                self.begin_manager_apply(true);
            }
        }

        // Persist window size changes (never the maximized size).
        if !self.maximized {
            let size = ctx.screen_rect().size();
            if (size.x - self.settings.window_w).abs() > 1.0
                || (size.y - self.settings.window_h).abs() > 1.0
            {
                self.settings.window_w = size.x;
                self.settings.window_h = size.y;
                self.save_settings();
            }
        }
    }
}
