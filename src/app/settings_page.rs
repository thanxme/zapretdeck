//! Settings pages: zapret settings (log, updates, integrity, hiding, location) and application settings.
use super::*;
use crate::{core, tray, update};
use eframe::egui;
use egui::RichText;

/// "Reset settings" and "Delete app data" are disabled while another
/// operation is running and while WinDivert hiding is on: the cleanup routine
/// refuses to run in both cases, so the buttons must not offer it.
pub(super) fn cleanup_actions_available(cleanup_blocked: bool, hide_blocked: bool) -> bool {
    !cleanup_blocked && !hide_blocked
}

impl App {
    /// Fixed page header: title and section chips stay visible while the
    /// sections below are scrolled. Chips jump to sections on the same page.
    pub(super) fn page_header(&mut self, ui: &mut egui::Ui, tab: Tab, title: &str) {
        let p = Palette::for_theme(&self.settings.theme);
        ui.label(
            RichText::new(title)
                .font(font_semi(TEXT_TITLE))
                .color(p.text),
        );
        let sections = self.nav_sections(tab);
        if sections.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (key, label) in &sections {
                let selected = self.nav_active == *key;
                let kind = if selected {
                    BtnKind::Primary
                } else {
                    BtnKind::Normal
                };
                if draw_chip(ui, &p, label, kind, section_icon(key)) {
                    self.nav_scroll_pending_key = Some(key);
                    self.nav_active = key;
                    self.nav_pinned_key = Some(key);
                    self.nav_skip_spy = true;
                }
            }
        });
    }

    pub(super) fn settings_tab(&mut self, ui: &mut egui::Ui, part: SettingsPart) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;

        let mut start = self.settings.start_with_windows;
        let mut silent = self.settings.silent_elevation;
        let mut close_to_tray = self.settings.close_to_tray;
        let mut drag_scroll = self.settings.drag_scroll_by_mouse;
        let mut ui_scale = self.settings.ui_scale.clamp(100, 150);
        let hide_was_pending = self.hide_pending;
        let mut hide_windivert = hide_was_pending.unwrap_or(self.settings.hide_windivert);
        let mut log_to_file = self.settings.log_to_file;
        let mut log_show_raw = self.log_show_raw;
        let mut log_expanded = self.log_expanded;
        let mut log_legend_open = self.log_legend_open;
        let mut zapret_log_to_file = self.settings.zapret_log_to_file;
        let mut zapret_log_show_raw = self.zapret_log_show_raw;
        let mut zapret_log_expanded = self.zapret_log_expanded;
        let mut zapret_log_legend_open = self.zapret_log_legend_open;
        let mut integrity_auto = self.settings.integrity_auto;
        let mut integrity_schedule = self.settings.integrity_schedule.clone();
        let mut mode = self.settings.update_mode.clone();
        let mut backup = self.settings.create_backup;
        let mut keep_backups = self.settings.keep_backups;
        let mut sched = self.settings.update_check_hours;
        let mut update_startup = self.settings.update_check_on_startup;
        let mut tray_notifications = self.settings.tray_notifications;
        let mut lang = self.settings.lang.clone();
        let mut theme = self.settings.theme.clone();
        let mut mgr_update_mode = self.settings.manager_update_mode.clone();
        let mut mgr_update_hours = self.settings.manager_update_hours.clamp(1, 168);
        let mut mgr_update_startup = self.settings.manager_update_on_startup;
        let mut mgr_create_backup = self.settings.manager_create_backup;
        let mut mgr_keep_backups = self.settings.manager_keep_backups.clamp(1, 10);

        let t_launch = self.lv("Запуск и окно", "Launch and window");
        let t_interface = self.lv("Интерфейс", "Interface");
        let t_hide = self.lv("Скрытие WinDivert", "WinDivert hiding");
        let t_updates = self.lv("Обновления и бэкапы", "Updates and backups");
        let t_integrity = self.lv("Целостность файлов", "File integrity");
        let t_location = self.lv("Расположение zapret", "zapret location");
        let t_integrity_auto = self.lv(
            "Проверять целостность автоматически",
            "Check file integrity automatically",
        );
        let integrity_auto_hint = self.lv(
            "Запускает проверку файлов в фоне после обновления, переустановки, отката, восстановления из бэкапа, переключения скрытия WinDivert, обновления списков и изменения набора стратегий. При включённой проверке периодичность выбирается ниже: раз в сутки, раз в неделю или при запуске и раз в неделю. Успешные проверки и дополнительные/посторонние файлы проходят тихо; уведомление появляется только при отсутствующих или изменённых официальных файлах и несоответствии скрытия WinDivert.",
            "Runs a background file check after an update, reinstall, rollback, backup restore, WinDivert hiding toggle, list update or strategy set change. When enabled, the schedule is selected below: daily, weekly, or at startup and weekly. Successful checks and extra/unrelated files are silent; a notification appears only for missing or modified official files and a WinDivert hiding mismatch.",
        );
        let integrity_auto_note = if integrity_auto {
            match integrity_schedule.as_str() {
                "weekly" => self.lv(
                    "Включено: проверка после изменений файлов и раз в неделю, пока приложение запущено.",
                    "Enabled: after file changes and once a week while the app is running.",
                ),
                "startup_weekly" => self.lv(
                    "Включено: проверка при запуске, после изменений файлов и раз в неделю, пока приложение запущено.",
                    "Enabled: at startup, after file changes and once a week while the app is running.",
                ),
                _ => self.lv(
                    "Включено: проверка после изменений файлов и раз в сутки, пока приложение запущено.",
                    "Enabled: after file changes and once a day while the app is running.",
                ),
            }
        } else {
            self.lv(
                "По умолчанию выключено: проверка запускается только вручную из строки «Целостность».",
                "Off by default: the check runs only manually from the “Integrity” row.",
            )
        };
        let t_integrity_sched = self.lv("Периодичность проверки", "Check schedule");
        let sched_daily = self.lv("Раз в сутки", "Once a day");
        let sched_weekly = self.lv("Раз в неделю", "Once a week");
        let sched_startup_weekly = self.lv(
            "При запуске и раз в неделю",
            "At startup and once a week",
        );
        let excluded_count = self.settings.integrity_excluded.len();
        let integrity_excluded_note = if excluded_count == 0 {
            self.lv(
                "Нет файлов и папок, исключённых из проверки. Исключить нужные пути можно в окне проверки (Главное → Целостность → Проверить).",
                "No files or folders are excluded from the check. Paths can be excluded in the check window (Overview → Integrity → Check).",
            )
        } else if ru {
            format!(
                "Исключено из проверки путей: {excluded_count}. Официальные файлы zapret проверяются всегда."
            )
        } else {
            format!(
                "Paths excluded from the check: {excluded_count}. Official zapret files are always checked."
            )
        };
        let b_reset_exclusions = self.lv(
            "Сбросить исключения",
            "Clear exclusions",
        );
        let t_log_zapret = self.lv("Журнал zapret", "zapret log");
        let t_log_app = self.lv("Журнал приложения", "Application log");
        let t_reset = self.lv("Сброс и удаление данных", "Reset and data removal");
        let b_open_folder = self.lv("Открыть папку zapret", "Open zapret folder");
        let location_note = self.lv(
            "Папка, в которой zapret установлен и используется ZapretDeck. Здесь находятся стратегии, списки, служебные скрипты и файлы приложения.",
            "The folder where zapret is installed and used by ZapretDeck. It contains strategies, lists, helper scripts and application files.",
        );
        let t_start = self.lv("Запускать вместе с Windows", "Start with Windows");
        let start_hint = self.lv(
            "Запускается в фоне (в системном трее) при запуске Windows.",
            "Runs in the background (system tray) when Windows starts.",
        );
        let start_dep_note = self.lv(
            "При включении также включает «Сворачивать в трей при закрытии», чтобы приложение оставалось в трее.",
            "Enabling it also turns on “Minimize to tray on close” so the app stays in the tray.",
        );
        let t_silent = self.lv("Запускать без запроса UAC", "Start without a UAC prompt");
        let silent_dep_note = self.lv(
            "Создаёт задачи в Планировщике заданий Windows для текущего пользователя («ZapretDeck» и «ZapretDeck Autostart»): приложение запускается с правами администратора без окна UAC — при входе в Windows и с ярлыка. Требуются права администратора.",
            "Creates Windows Task Scheduler tasks for the current user (“ZapretDeck” and “ZapretDeck Autostart”): the app starts with administrator rights without a UAC prompt — at Windows logon and from the shortcut. Administrator rights are required.",
        );
        let silent_hint = self.lv(
            "Задачи планировщика создаются заново при каждом запуске с правами администратора. При выключении опции задачи удаляются, а автозапуск (если включён) возвращается в обычный режим с запросом UAC. Настройка рассчитана на учётную запись администратора.",
            "The scheduler tasks are re-created on every elevated start. Turning the option off removes the tasks and restores the regular UAC-prompt autostart (if enabled). This option is intended for an administrator account.",
        );
        let silent_no_admin_note = self.lv(
            "Сейчас приложение запущено без прав администратора — перезапустите его от имени администратора, чтобы включить эту опцию.",
            "The app is currently running without administrator rights — relaunch it as administrator to enable this option.",
        );
        let t_close_tray = self.lv(
            "Сворачивать в трей при закрытии",
            "Minimize to tray on close",
        );
        let tray_dep_note = self.lv(
            "От этой опции зависят автоподбор стратегий, автообновление и запуск вместе с Windows. При её выключении автоподбор стратегий выключится, автообновление перейдёт в режим «Только уведомлять», а запуск вместе с Windows выключится.",
            "Strategy auto-selection, auto-update and Start with Windows depend on this option. Turning it off disables strategy auto-selection and Start with Windows and switches auto-update to “Notify only”.",
        );
        let t_drag_scroll = self.lv(
            "Прокрутка перетаскиванием мыши",
            "Scroll by dragging with the mouse",
        );
        let drag_scroll_hint = self.lv(
            "Прокручивать страницы и списки перетаскиванием с зажатой кнопкой мыши. Если выключено, прокрутка работает только колесом и полосой прокрутки.",
            "Scroll pages and lists by dragging with a mouse button held down. When off, scrolling works only with the wheel and scrollbar.",
        );
        let drag_scroll_note = self.lv(
            "По умолчанию выключено. Работает для страниц, списков и журнала.",
            "Off by default. Applies to pages, lists and the log.",
        );
        let tray_note = self.lv(
            "Закрытие окна скрывает приложение в системный трей, а не завершает его.",
            "Closing the window hides the app in the system tray instead of exiting.",
        );
        let t_lang = self.lv("Язык", "Language");
        let lang_ru = "Русский".to_string();
        let lang_en = "English".to_string();
        let t_theme = self.lv("Тема", "Theme");
        let t_tray_notify = self.lv(
            "Уведомления в системном трее",
            "System tray notifications",
        );
        let tray_notify_hint = self.lv(
            "Показывать системные всплывающие уведомления Windows, когда окно свёрнуто в трей или не в фокусе. Уведомления внутри приложения и история уведомлений продолжают работать.",
            "Show Windows tray balloon notifications when the window is in the tray or unfocused. In-app notifications and notification history keep working.",
        );
        let tray_notify_note = if tray_notifications {
            self.lv(
                "Включено: системные уведомления показываются, когда окно свёрнуто или не в фокусе.",
                "Enabled: system notifications are shown when the window is hidden or unfocused.",
            )
        } else {
            self.lv(
                "Выключено: показываются только уведомления внутри приложения.",
                "Disabled: only in-app notifications are shown.",
            )
        };
        let t_hide_windivert = self.lv(
            "Скрывать WinDivert от античитов",
            "Hide WinDivert from anti-cheats",
        );
        let hide_hint = self.lv(
            "Заменяет WinDivert.dll и WinDivert64.sys на скрытые файлы windivert-hide (Monkey). Скрываются только имена службы и файла драйвера; устройство \\\\.\\WinDivert и подпись драйвера не скрываются, защита от античитов не гарантируется. Запущенный обход перезапускается тем же способом, что и был.",
            "Replaces WinDivert.dll and WinDivert64.sys with hidden windivert-hide files (Monkey). Only the driver service and file names are hidden; the \\\\.\\WinDivert device and driver signature are not, so anti-cheat protection is not guaranteed. A running bypass restarts the same way it was launched.",
        );
        let hide_note = self.lv(
            "Файлы скрытия (WinDivert.dll, Monkey64.sys) скачиваются с GitHub (bol-van/zapret-win-bundle) при включении и проверяются по SHA-256. В приложение они не встроены. После обновления zapret скрытие нужно включить заново — файлы уже будут в кэше.",
            "The hide files (WinDivert.dll, Monkey64.sys) are downloaded from GitHub (bol-van/zapret-win-bundle) when enabling and verified by SHA-256. They are not embedded into the app. After a zapret update, hiding has to be enabled again — the files are already cached.",
        );
        let t_shortcut = self.lv("Ярлык на рабочем столе", "Desktop shortcut");
        let shortcut_desc = self.lv(
            "Создать ярлык приложения на рабочем столе.",
            "Create a shortcut to this application on the desktop.",
        );
        let b_shortcut = self.lv("Создать ярлык", "Create shortcut");
        let t_check = self.lv("Режим обновлений", "Update mode");
        let mode_notify = self.lv("Только уведомлять", "Notify only");
        let mode_auto = self.lv("Автообновление", "Auto-update");
        let mode_off = self.lv("Выключено", "Off");
        let mode_hint = match mode.as_str() {
            "auto" => self.lv(
                "Новая версия скачивается в фоне. Установка идёт, когда окно свёрнуто в трей, не в фокусе или вы не работаете в приложении дольше 3 минут, либо при выходе. Обход перезапускается автоматически.",
                "A new version is downloaded in the background. Installation happens while the window is in the tray, unfocused or you have not used the app for 3 minutes, or on exit. The bypass is restarted automatically.",
            ),
            "notify" => self.lv(
                "Приложение проверяет обновления и показывает уведомление. Установка — вручную, из этого окна.",
                "The app checks for updates and shows a notification. Installation is manual, from this window.",
            ),
            _ => self.lv(
                "Автоматические проверки выключены. Доступна ручная проверка кнопкой ниже.",
                "Automatic checks are off. You can still check manually with the button below.",
            ),
        };
        let update_tray_note = self.lv(
            "Автообновление при включении также включает «Сворачивать в трей при закрытии» — обновление устанавливается, пока приложение в трее.",
            "Enabling auto-update also turns on “Minimize to tray on close” — the update installs while the app stays in the tray.",
        );
        let update_offline_warn = self.lv(
            "Полноценно работает, только пока приложение запущено (в трее). При полном выходе обновления не проверяются; после перезагрузки Windows — только при включённом «Запускать вместе с Windows».",
            "Works fully only while the app is running (in the tray). A full exit stops update checks; after a Windows restart it works only with “Start with Windows” enabled.",
        );
        let mut mode_hint_full = mode_hint.clone();
        if mode != "off" {
            if mode == "auto" {
                mode_hint_full.push_str("\n\n");
                mode_hint_full.push_str(&update_tray_note);
            }
            mode_hint_full.push_str("\n\n");
            mode_hint_full.push_str(&update_offline_warn);
        }
        let t_sched = self.lv("Расписание проверки обновлений", "Update check schedule");
        let t_update_startup = self.lv(
            "Проверять обновления при запуске",
            "Check for updates at startup",
        );
        let update_startup_hint = self.lv(
            "Если включено, проверка обновлений запускается вскоре после запуска приложения. Если выключено, первая проверка произойдёт по расписанию.",
            "When enabled, an update check runs shortly after the app starts. When disabled, the first check happens on the selected schedule.",
        );
        let sched_hint = if update_startup {
            self.lv(
                "Проверка выполняется при запуске в любом случае, затем с выбранным интервалом.",
                "Checks run at startup in any case, then at the selected interval.",
            )
        } else {
            self.lv(
                "Проверка при запуске отключена: первая проверка произойдёт с выбранным интервалом.",
                "Startup checks are off: the first check happens after the selected interval.",
            )
        };
        let l_next = self.lv("Следующая проверка", "Next check");
        let t_backup = self.lv("Создавать бэкап", "Create backup");
        let t_keep_backups = self.lv("Хранить бэкапов", "Backups to keep");
        let backup_hint = self.lv(
            "Перед обновлением, переустановкой или восстановлением из бэкапа рядом с папкой zapret создаётся бэкап. Количество хранимых бэкапов настраивается ниже.",
            "Before an update, reinstall or backup restore, a backup is created next to the zapret folder. The number of kept backups is configured below.",
        );
        let backup_note_on = self.lv(
            "Бэкап включён: перед обновлением, переустановкой или восстановлением из бэкапа рядом с папкой zapret создаётся копия текущих файлов. Папка для бэкапов:",
            "Backup is on: before an update, reinstall or backup restore, the current files are copied next to the zapret folder. Backup location:",
        );
        let backup_note_off = self.lv(
            "Бэкап отключён: при обновлении или переустановке предыдущая версия не сохранится. При переустановке также будут удалены дополнительные файлы; пользовательские списки сохраняются, если включён флажок в окне переустановки.",
            "Backup is off: the previous version will not be saved during an update or reinstall. A reinstall will also delete extra files; user lists are kept when the checkbox in the reinstall dialog is enabled.",
        );
        let auto_rename_note = self.lv(
            "Если папка называется zapret-discord-youtube-{версия}, после обновления она переименуется в новую версию и приложение перезапустится. Папку с другим именем приложение не переименовывает.",
            "If the folder is named zapret-discord-youtube-{version}, it is renamed to the new version after the update and the app restarts. A folder with a custom name is not renamed.",
        );
        let b_check = self.lv("Проверить обновления", "Check for updates");
        let b_restore = self.lv("Восстановить", "Restore");
        let b_history = self.lv("История обновлений", "Update history");
        let reset_note = self.lv(
            "Удаляет настройки (включая исключения проверки целостности), уведомления, историю обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов на диске, результаты проверки целостности и временные файлы, созданные приложением. Файлы zapret не затрагиваются. «Сбросить настройки» перезапустит приложение. «Удалить данные приложения» закроет его.",
            "Deletes the settings (including integrity check exclusions), notifications, update history, test journal, the zapret and application logs together with their log files on disk, integrity check results and temporary files created by the application. The zapret files are not touched. “Reset settings” restarts the application. “Delete app data” closes it.",
        );
        let reset_hide_warn = self.lv(
            "Сначала выключите «Скрывать WinDivert от античитов», затем повторите сброс или удаление данных.",
            "Turn off “Hide WinDivert from anti-cheats” first, then repeat the reset or data removal.",
        );
        let reset_hide_blocked = self.settings.hide_windivert
            || (self.env.valid() && core::hide_state(&self.env) != core::HideState::Normal);
        let b_reset = self.lv("Сбросить настройки", "Reset settings");
        let b_delete_data = self.lv("Удалить данные приложения", "Delete app data");
        let every_hour = self.lv("Раз в час", "Every hour");
        let every_3 = self.lv("Раз в 3 часа", "Every 3 hours");
        let every_6 = self.lv("Раз в 6 часов", "Every 6 hours");
        let every_12 = self.lv("Раз в 12 часов", "Every 12 hours");
        let every_day = self.lv("Раз в сутки", "Every day");
        let not_scheduled = if ru {
            "не запланировано".to_string()
        } else {
            "not scheduled".to_string()
        };
        let next_text = if mode != "off" {
            let t = *core::lock(&self.shared.next_update);
            let left = t.saturating_duration_since(Instant::now());
            format!(
                "{:02}:{:02}:{:02}",
                left.as_secs() / 3600,
                (left.as_secs() % 3600) / 60,
                left.as_secs() % 60
            )
        } else {
            not_scheduled.clone()
        };
        let backup_dir = {
            let parent = self
                .env
                .base
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| self.env.base.clone());
            let name = self
                .env
                .base
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            parent.join(format!("{name} backup ...")).display().to_string()
        };
        let busy = self.busy;
        let cleanup_blocked = self.cleanup_blocked();

        self.nav_anchors.clear();
        match part {
            SettingsPart::App => {
                self.nav_anchor(ui, "app_settings_launch");
                draw_category(ui, &p, &t_launch);
                draw_card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(ui, &p, &mut start, &t_start);
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &start_dep_note) {
                            hint_popup = Some(start_dep_note.clone());
                        }
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &start_hint);
                    draw_separator(ui, &p, 14.0, 14.0);
                    let can_silent = core::is_admin();
                    ui.add_enabled_ui(can_silent, |ui| {
                        ui.horizontal(|ui| {
                            let _ = draw_toggle(ui, &p, &mut silent, &t_silent);
                            ui.add_space(4.0);
                            if draw_hint(ui, &p, &silent_dep_note) {
                                hint_popup = Some(silent_dep_note.clone());
                            }
                        });
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &silent_hint);
                    if !can_silent {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(silent_no_admin_note.as_str())
                                    .size(TEXT_MUTED)
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    }
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(ui, &p, &mut close_to_tray, &t_close_tray);
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &tray_dep_note) {
                            hint_popup = Some(tray_dep_note.clone());
                        }
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &tray_note);
                    draw_separator(ui, &p, 14.0, 14.0);
                    draw_card_title(ui, &p, &t_shortcut);
                    draw_muted(ui, &p, &shortcut_desc);
                    ui.add_space(12.0);
                    if draw_btn(ui, &p, &b_shortcut, BtnKind::Normal, !busy) {
                        action = Some(Action::CreateShortcut);
                    }
                });

                self.nav_anchor(ui, "app_settings_interface");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_interface);
                draw_card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(ui, &p, &mut drag_scroll, &t_drag_scroll);
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &drag_scroll_hint) {
                            hint_popup = Some(drag_scroll_hint.clone());
                        }
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &drag_scroll_note);
                    draw_separator(ui, &p, 14.0, 14.0);
                    let scale_lbl = self.lv("Масштаб интерфейса", "Interface scale");
                    ui.horizontal(|ui| {
                        combo_row(
                            ui,
                            &scale_lbl,
                            font_semi(TEXT_CARD),
                            p.text,
                            12.0,
                            |ui| {
                                egui::ComboBox::from_id_salt("ui_scale").app_style(&p)
                                    .width(90.0)
                                    .selected_text(format!("{ui_scale}%"))
                                    .show_ui(ui, |ui| {
                                        for preset in [100u32, 125, 150] {
                                            ui.selectable_value(
                                                &mut ui_scale,
                                                preset,
                                                format!("{preset}%"),
                                            );
                                        }
                                    })
                                    .response
                            },
                        );
                    });
                    draw_separator(ui, &p, 14.0, 14.0);
                    centered_row(ui, 28.0, |ui| {
                        ui.label(
                            RichText::new(t_lang.as_str())
                                .font(font_semi(TEXT_CARD))
                                .color(p.text),
                        );
                        ui.add_space(12.0);
                        if draw_radio(ui, &p, lang == "ru", &lang_ru) {
                            lang = "ru".to_string();
                        }
                        ui.add_space(12.0);
                        if draw_radio(ui, &p, lang == "en", &lang_en) {
                            lang = "en".to_string();
                        }
                    });
                    draw_separator(ui, &p, 14.0, 14.0);
                    // Four preview cards (2×2): standard neutral themes and
                    // the themed skins, see app/theme_picker.rs.
                    ui.label(
                        RichText::new(t_theme.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.add_space(8.0);
                    {
                        let bg = &mut self.theme_bg;
                        let _ = theme_cards(ui, &p, &mut theme, bg, ru, false);
                    }
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut tray_notifications,
                            &t_tray_notify,
                        );
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &tray_notify_hint) {
                            hint_popup = Some(tray_notify_hint.clone());
                        }
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &tray_notify_note);
                });

                self.nav_anchor(ui, "app_settings_log");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_log_app);
                draw_card(ui, &p, |ui| {
                    self.log_card(
                        ui,
                        &p,
                        LogCardKind::App,
                        &mut log_to_file,
                        &mut log_show_raw,
                        &mut log_expanded,
                        &mut log_legend_open,
                        &mut hint_popup,
                        &mut action,
                    );
                });

                let t_app_update = self.lv("Обновление ZapretDeck", "ZapretDeck update");
                let t_mgr_current = self.lv("Текущая версия", "Current version");
                let t_mgr_status = self.lv("Состояние", "Status");
                let t_mgr_mode = self.lv("Режим обновлений", "Update mode");
                let t_mgr_sched =
                    self.lv("Расписание проверки обновлений", "Update check schedule");
                let t_mgr_startup = self
                    .lv("Проверять обновления при запуске", "Check for updates at startup");
                let t_mgr_backup = self.lv(
                    "Создавать резервную копию перед обновлением",
                    "Create a backup before updating",
                );
                let t_mgr_keep = self.lv("Хранить бэкапов", "Backups to keep");
                let b_mgr_check = self.lv("Проверить обновления", "Check for updates");
                let b_mgr_install_download =
                    self.lv("Скачать и установить", "Download and install");
                let b_mgr_install_ready =
                    self.lv("Установить и перезапустить", "Install and restart");
                let b_mgr_restore =
                    self.lv("Восстановить из бэкапа", "Restore from backup");
                let b_mgr_history = self.lv("История обновлений", "Update history");
                let b_mgr_whats_new = self.lv("Что нового", "What's new");
                let mgr_backup_dir_text =
                    "%APPDATA%\\ZapretDeck\\backups\\manager".to_string();
                let mgr_state = self.manager_update_state;
                let (mgr_status_text, mgr_status_color) = match mgr_state {
                    ManagerUpdateState::Disabled => (
                        self.lv(
                            "Автоматическая проверка обновлений выключена.",
                            "Automatic update checks are off.",
                        ),
                        p.text_secondary,
                    ),
                    ManagerUpdateState::Idle => (
                        self.lv(
                            "Проверка ещё не выполнялась.",
                            "No check has been performed yet.",
                        ),
                        p.text_secondary,
                    ),
                    ManagerUpdateState::Checking => (
                        self.lv("Проверка обновлений…", "Checking for updates…"),
                        p.accent,
                    ),
                    ManagerUpdateState::UpToDate => (
                        self.lv(
                            "Установлена последняя версия ZapretDeck.",
                            "The latest ZapretDeck version is installed.",
                        ),
                        p.success,
                    ),
                    ManagerUpdateState::Available => {
                        let v = self
                            .manager_remote
                            .as_ref()
                            .map(|r| r.version.clone())
                            .unwrap_or_default();
                        (
                            self.lv(
                                &format!("Доступна версия v{v}."),
                                &format!("Version v{v} is available."),
                            ),
                            p.accent,
                        )
                    }
                    ManagerUpdateState::Downloading => (
                        self.lv("Загрузка обновления…", "Downloading update…"),
                        p.accent,
                    ),
                    ManagerUpdateState::Ready => {
                        let v = self
                            .manager_remote
                            .as_ref()
                            .map(|r| r.version.clone())
                            .unwrap_or_default();
                        (
                            self.lv(
                                &format!(
                                    "Версия v{v} скачана и проверена. Готова к установке."
                                ),
                                &format!("Version v{v} is downloaded and verified. Ready to install."),
                            ),
                            p.success,
                        )
                    }
                    ManagerUpdateState::Error => (
                        self.manager_update_error_text(
                            self.manager_error.as_deref().unwrap_or(""),
                        ),
                        p.error,
                    ),
                    ManagerUpdateState::Installing => (
                        self.lv(
                            "Запуск установки и перезапуск…",
                            "Starting installation and restart…",
                        ),
                        p.accent,
                    ),
                };
                let mgr_last_check_text = self.manager_last_check.as_ref().map(|t| {
                    self.lv(
                        &format!("Последняя проверка: {t}"),
                        &format!("Last check: {t}"),
                    )
                });
                let mgr_notes = self
                    .manager_remote
                    .as_ref()
                    .map(|r| r.notes.trim().to_string())
                    .unwrap_or_default();
                let mgr_can_check = !matches!(
                    mgr_state,
                    ManagerUpdateState::Checking
                        | ManagerUpdateState::Downloading
                        | ManagerUpdateState::Installing
                );
                let mgr_can_install = self.manager_remote.is_some()
                    && matches!(
                        mgr_state,
                        ManagerUpdateState::Available | ManagerUpdateState::Ready
                    )
                    && !self.busy;
                let mgr_install_label = if mgr_state == ManagerUpdateState::Ready {
                    b_mgr_install_ready.clone()
                } else {
                    b_mgr_install_download.clone()
                };
                let mgr_busy_state = matches!(
                    mgr_state,
                    ManagerUpdateState::Checking
                        | ManagerUpdateState::Downloading
                        | ManagerUpdateState::Installing
                );
                let mgr_mode_hint = match mgr_update_mode.as_str() {
                    "auto" => self.lv(
                        "Новая версия скачивается в фоне и устанавливается, когда приложение не занято (в трее или после 3 минут бездействия). После установки приложение автоматически запустится снова.",
                        "A new version is downloaded in the background and installed when the app is idle (in the tray or after 3 minutes of inactivity). After installation the app starts again automatically.",
                    ),
                    "notify" => self.lv(
                        "Приложение проверяет обновления и показывает уведомление. Установка — вручную, из этого раздела. После установки приложение автоматически перезапустится.",
                        "The app checks for updates and shows a notification. Installation is manual, from this section. After installation the app restarts automatically.",
                    ),
                    _ => self.lv(
                        "Автоматические проверки выключены. Доступна ручная проверка кнопкой ниже.",
                        "Automatic checks are off. You can still check manually with the button below.",
                    ),
                };

                self.nav_anchor(ui, "app_settings_update");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_app_update);
                draw_card(ui, &p, |ui| {
                    let kv_col = kv_column_width(
                        ui,
                        &p,
                        &[
                            (t_mgr_current.as_str(), None),
                            (t_mgr_status.as_str(), None),
                        ],
                    );
                    draw_kv_col(
                        ui,
                        &p,
                        &t_mgr_current,
                        &format!("v{}", core::APP_VERSION),
                        kv_col,
                        false,
                        None,
                        None,
                        None,
                    );
                    draw_kv_col(
                        ui,
                        &p,
                        &t_mgr_status,
                        &mgr_status_text,
                        kv_col,
                        false,
                        None,
                        Some(mgr_status_color),
                        None,
                    );
                    if let Some(t) = &mgr_last_check_text {
                        draw_muted(ui, &p, t);
                    }
                    if !mgr_notes.is_empty()
                        && matches!(
                            mgr_state,
                            ManagerUpdateState::Available | ManagerUpdateState::Ready
                        )
                    {
                        ui.add_space(4.0);
                        draw_muted(ui, &p, &mgr_notes);
                    }
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.label(
                        RichText::new(t_mgr_mode.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.add_space(10.0);
                    egui::ComboBox::from_id_salt("manager_update_mode").app_style(&p)
                        .width(260.0)
                        .selected_text(match mgr_update_mode.as_str() {
                            "auto" => mode_auto.clone(),
                            "notify" => mode_notify.clone(),
                            _ => mode_off.clone(),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut mgr_update_mode,
                                "off".into(),
                                mode_off.clone(),
                            );
                            ui.selectable_value(
                                &mut mgr_update_mode,
                                "notify".into(),
                                mode_notify.clone(),
                            );
                            ui.selectable_value(
                                &mut mgr_update_mode,
                                "auto".into(),
                                mode_auto.clone(),
                            );
                        });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &mgr_mode_hint);
                    if mgr_update_mode != "off" {
                        draw_separator(ui, &p, 14.0, 14.0);
                        draw_card_title(ui, &p, &t_mgr_sched);
                        egui::ComboBox::from_id_salt("manager_update_schedule").app_style(&p)
                            .width(220.0)
                            .selected_text(match mgr_update_hours {
                                1 => every_hour.clone(),
                                3 => every_3.clone(),
                                6 => every_6.clone(),
                                12 => every_12.clone(),
                                24 => every_day.clone(),
                                other => format!("{other} {}", if ru { "ч" } else { "h" }),
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut mgr_update_hours,
                                    1,
                                    every_hour.clone(),
                                );
                                ui.selectable_value(
                                    &mut mgr_update_hours,
                                    3,
                                    every_3.clone(),
                                );
                                ui.selectable_value(
                                    &mut mgr_update_hours,
                                    6,
                                    every_6.clone(),
                                );
                                ui.selectable_value(
                                    &mut mgr_update_hours,
                                    12,
                                    every_12.clone(),
                                );
                                ui.selectable_value(
                                    &mut mgr_update_hours,
                                    24,
                                    every_day.clone(),
                                );
                            });
                        ui.add_space(6.0);
                        let _ = draw_toggle(ui, &p, &mut mgr_update_startup, &t_mgr_startup);
                    }
                    draw_separator(ui, &p, 14.0, 14.0);
                    let _ = draw_toggle(ui, &p, &mut mgr_create_backup, &t_mgr_backup);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        combo_row(
                            ui,
                            &t_mgr_keep,
                            font_reg(TEXT_BODY),
                            p.text_secondary,
                            10.0,
                            |ui| {
                                egui::ComboBox::from_id_salt("manager_keep_backups")
                                    .app_style(&p)
                                    .width(70.0)
                                    .selected_text(mgr_keep_backups.to_string())
                                    .show_ui(ui, |ui| {
                                        for n in [3u32, 5, 10] {
                                            ui.selectable_value(
                                                &mut mgr_keep_backups,
                                                n,
                                                n.to_string(),
                                            );
                                        }
                                    })
                                    .response
                            },
                        );
                    });
                    ui.add_space(6.0);
                    draw_muted(
                        ui,
                        &p,
                        &self.lv(
                            &format!(
                                "Резервные копии ZapretDeck сохраняются в {mgr_backup_dir_text}. После установки приложение автоматически запускается снова; при ошибке запуска восстанавливается предыдущая версия."
                            ),
                            &format!(
                                "ZapretDeck backups are stored in {mgr_backup_dir_text}. After installation the app starts again automatically; if it fails to start, the previous version is restored."
                            ),
                        ),
                    );
                    draw_separator(ui, &p, 14.0, 14.0);
                    let has_mgr_install = self.manager_remote.is_some()
                        && matches!(
                            mgr_state,
                            ManagerUpdateState::Available | ManagerUpdateState::Ready
                        );
                    let btn_count = if has_mgr_install { 5.0 } else { 4.0 };
                    let w_col =
                        ((ui.available_width() - 10.0 * (btn_count - 1.0)) / btn_count).max(80.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if draw_btn_w(
                            ui,
                            &p,
                            &b_mgr_check,
                            BtnKind::Normal,
                            w_col,
                            mgr_can_check,
                        ) {
                            action = Some(Action::ManagerCheck);
                        }
                        if has_mgr_install {
                            if draw_btn_w(
                                ui,
                                &p,
                                &mgr_install_label,
                                BtnKind::Primary,
                                w_col,
                                mgr_can_install,
                            ) {
                                action = Some(Action::ManagerInstall);
                            }
                        }
                        if draw_btn_w(
                            ui,
                            &p,
                            &b_mgr_restore,
                            BtnKind::Normal,
                            w_col,
                            !mgr_busy_state && !self.busy,
                        ) {
                            action = Some(Action::ManagerRestoreBackup);
                        }
                        if draw_btn_w(
                            ui,
                            &p,
                            &b_mgr_history,
                            BtnKind::Normal,
                            w_col,
                            true,
                        ) {
                            action = Some(Action::ManagerHistory);
                        }
                        if draw_btn_w(
                            ui,
                            &p,
                            &b_mgr_whats_new,
                            BtnKind::Normal,
                            w_col,
                            true,
                        ) {
                            action = Some(Action::OpenChangelog);
                        }
                    });
                });

                let t_setup = self.lv("Настройка и обслуживание", "Setup and maintenance");
                let t_wizard = self.lv("Мастер настройки", "Setup wizard");
                let t_wizard_desc = self.lv(
                    "Пошаговая настройка: папка zapret, проверка окружения, выбор стратегии, включение обхода, Telegram-прокси и автозапуск. Мастер можно пройти заново в любой момент.",
                    "Step-by-step setup: zapret folder, environment check, strategy selection, enabling the bypass, Telegram proxy and autostart. You can re-run the wizard at any time.",
                );
                let b_wizard = self.lv("Запустить мастер настройки", "Run setup wizard");
                let t_transfer = self.lv("Профиль и поддержка", "Profile and support");
                let t_transfer_desc = self.lv(
                    "Сохранить или импортировать настройки, пользовательские списки и выбранную стратегию одним JSON-файлом; подготовить отчёт для форума или issue без путей, имени ПК и секретов. Всё локально: отчёт никуда не отправляется автоматически.",
                    "Save or import application settings, user lists and the selected strategy in one JSON file; prepare a report for a forum or issue without paths, PC name or secrets. Everything is local: the report is never sent automatically.",
                );
                let b_transfer = self.lv(
                    "Открыть мастер переноса и отчёта",
                    "Open transfer and report wizard",
                );
                self.nav_anchor(ui, "app_settings_wizard");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_setup);
                draw_card(ui, &p, |ui| {
                    ui.label(
                        RichText::new(t_wizard.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.add_space(4.0);
                    draw_muted(ui, &p, &t_wizard_desc);
                    ui.add_space(10.0);
                    if draw_btn(ui, &p, &b_wizard, BtnKind::Normal, true) {
                        action = Some(Action::StartWizard);
                    }
                });
                ui.add_space(10.0);
                draw_card(ui, &p, |ui| {
                    ui.label(
                        RichText::new(t_transfer.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.add_space(4.0);
                    draw_muted(ui, &p, &t_transfer_desc);
                    ui.add_space(10.0);
                    if draw_btn(ui, &p, &b_transfer, BtnKind::Normal, true) {
                        action = Some(Action::OpenTransfer);
                    }
                });

                self.nav_anchor(ui, "app_settings_reset");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_reset);
                draw_card(ui, &p, |ui| {
                    draw_muted(ui, &p, &reset_note);
                    if reset_hide_blocked {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(reset_hide_warn.as_str())
                                    .size(TEXT_MUTED)
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(12.0);
                    let cleanup_enabled =
                        cleanup_actions_available(cleanup_blocked, reset_hide_blocked);
                    ui.horizontal(|ui| {
                        if draw_btn(ui, &p, &b_reset, BtnKind::Normal, cleanup_enabled) {
                            action = Some(Action::ResetSettings);
                        }
                        ui.add_space(10.0);
                        if draw_btn(
                            ui,
                            &p,
                            &b_delete_data,
                            BtnKind::Danger,
                            cleanup_enabled,
                        ) {
                            action = Some(Action::DeleteAppData);
                        }
                    });
                });
            }
            SettingsPart::Zapret => {
                self.nav_anchor(ui, "zapret_settings_log");
                draw_category(ui, &p, &t_log_zapret);
                draw_card(ui, &p, |ui| {
                    self.log_card(
                        ui,
                        &p,
                        LogCardKind::Zapret,
                        &mut zapret_log_to_file,
                        &mut zapret_log_show_raw,
                        &mut zapret_log_expanded,
                        &mut zapret_log_legend_open,
                        &mut hint_popup,
                        &mut action,
                    );
                });

                self.nav_anchor(ui, "zapret_settings_updates");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_updates);
                draw_card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t_check.as_str())
                                .font(font_semi(TEXT_CARD))
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        if draw_hint(ui, &p, &mode_hint_full) {
                            hint_popup = Some(mode_hint_full.clone());
                        }
                    });
                    ui.add_space(10.0);
                    egui::ComboBox::from_id_salt("update_mode").app_style(&p)
                        .width(260.0)
                        .selected_text(match mode.as_str() {
                            "auto" => mode_auto.clone(),
                            "notify" => mode_notify.clone(),
                            _ => mode_off.clone(),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut mode, "off".into(), mode_off.clone());
                            ui.selectable_value(
                                &mut mode,
                                "notify".into(),
                                mode_notify.clone(),
                            );
                            ui.selectable_value(&mut mode, "auto".into(), mode_auto.clone());
                        });
                    if mode != "off" {
                        draw_separator(ui, &p, 14.0, 14.0);
                        draw_card_title(ui, &p, &t_sched);
                        egui::ComboBox::from_id_salt("update_schedule").app_style(&p)
                            .width(220.0)
                            .selected_text(match sched {
                                1 => every_hour.clone(),
                                3 => every_3.clone(),
                                6 => every_6.clone(),
                                12 => every_12.clone(),
                                24 => every_day.clone(),
                                other => {
                                    format!("{other} {}", if ru { "ч" } else { "h" })
                                }
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut sched, 1, every_hour.clone());
                                ui.selectable_value(&mut sched, 3, every_3.clone());
                                ui.selectable_value(&mut sched, 6, every_6.clone());
                                ui.selectable_value(&mut sched, 12, every_12.clone());
                                ui.selectable_value(&mut sched, 24, every_day.clone());
                            });
                        ui.add_space(6.0);
                        draw_muted(ui, &p, &sched_hint);
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let _ = draw_toggle(
                                ui,
                                &p,
                                &mut update_startup,
                                &t_update_startup,
                            );
                            ui.add_space(4.0);
                            if draw_hint(ui, &p, &update_startup_hint) {
                                hint_popup = Some(update_startup_hint.clone());
                            }
                        });
                        ui.add_space(6.0);
                        draw_kv(ui, &p, &l_next, &next_text, None, None, None);
                    }
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(ui, &p, &mut backup, &t_backup);
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &backup_hint) {
                            hint_popup = Some(backup_hint.clone());
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        combo_row(
                            ui,
                            &t_keep_backups,
                            font_reg(TEXT_BODY),
                            p.text_secondary,
                            10.0,
                            |ui| {
                                egui::ComboBox::from_id_salt("keep_backups").app_style(&p)
                                    .width(70.0)
                                    .selected_text(keep_backups.to_string())
                                    .show_ui(ui, |ui| {
                                        for n in [3u32, 5, 10] {
                                            ui.selectable_value(
                                                &mut keep_backups,
                                                n,
                                                n.to_string(),
                                            );
                                        }
                                    })
                                    .response
                            },
                        );
                    });
                    ui.add_space(6.0);
                    let (note, color) = if backup {
                        (
                            format!("{}\n{}", backup_note_on, backup_dir),
                            p.text_secondary,
                        )
                    } else {
                        (backup_note_off.clone(), p.warning)
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(note).size(TEXT_MUTED).color(color),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &auto_rename_note);
                    draw_separator(ui, &p, 14.0, 14.0);
                    let w = ((ui.available_width() - 20.0) / 3.0).max(80.0);
                    ui.horizontal(|ui| {
                        if draw_btn_w(ui, &p, &b_check, BtnKind::Normal, w, !busy) {
                            action = Some(Action::CheckUpdates);
                        }
                        ui.add_space(10.0);
                        if draw_btn_w(ui, &p, &b_restore, BtnKind::Normal, w, !busy) {
                            action = Some(Action::RestoreBackup);
                        }
                        ui.add_space(10.0);
                        if draw_btn_w(ui, &p, &b_history, BtnKind::Normal, w, true) {
                            action = Some(Action::UpdateHistory);
                        }
                    });
                });

                self.nav_anchor(ui, "zapret_settings_integrity");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_integrity);
                draw_card(ui, &p, |ui| {
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut integrity_auto,
                            &t_integrity_auto,
                        );
                        ui.add_space(4.0);
                        if draw_hint(ui, &p, &integrity_auto_hint) {
                            hint_popup = Some(integrity_auto_hint.clone());
                        }
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &integrity_auto_note);
                    if integrity_auto {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            combo_row(
                                ui,
                                &t_integrity_sched,
                                font_reg(TEXT_BODY),
                                p.text_secondary,
                                10.0,
                                |ui| {
                                    egui::ComboBox::from_id_salt("integrity_schedule")
                                        .app_style(&p)
                                        .width(260.0)
                                        .selected_text(match integrity_schedule.as_str() {
                                            "weekly" => sched_weekly.clone(),
                                            "startup_weekly" => sched_startup_weekly.clone(),
                                            _ => sched_daily.clone(),
                                        })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut integrity_schedule,
                                                "daily".into(),
                                                sched_daily.clone(),
                                            );
                                            ui.selectable_value(
                                                &mut integrity_schedule,
                                                "weekly".into(),
                                                sched_weekly.clone(),
                                            );
                                            ui.selectable_value(
                                                &mut integrity_schedule,
                                                "startup_weekly".into(),
                                                sched_startup_weekly.clone(),
                                            );
                                        })
                                        .response
                                },
                            );
                        });
                    }
                    ui.add_space(10.0);
                    draw_muted(ui, &p, &integrity_excluded_note);
                    if excluded_count > 0 {
                        ui.add_space(10.0);
                        if draw_btn(
                            ui,
                            &p,
                            &b_reset_exclusions,
                            BtnKind::Normal,
                            !busy,
                        ) {
                            action = Some(Action::ResetIntegrityExclusions);
                        }
                    }
                });

                self.nav_anchor(ui, "zapret_settings_hide");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_hide);
                draw_card(ui, &p, |ui| {
                    let can_toggle_hide = !busy
                        && !self.shared.testing.load(Ordering::SeqCst)
                        && !self.update_prepping
                        && !self.shared.apply_claimed.load(Ordering::SeqCst)
                        && hide_was_pending.is_none();
                    ui.add_enabled_ui(can_toggle_hide, |ui| {
                        ui.horizontal(|ui| {
                            let _ = draw_toggle(
                                ui,
                                &p,
                                &mut hide_windivert,
                                &t_hide_windivert,
                            );
                            ui.add_space(4.0);
                            if draw_hint(ui, &p, &hide_hint) {
                                hint_popup = Some(hide_hint.clone());
                            }
                        });
                    });
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &hide_note);
                });

                self.nav_anchor(ui, "zapret_settings_location");
                ui.add_space(12.0);
                draw_category(ui, &p, &t_location);
                draw_card(ui, &p, |ui| {
                    draw_muted(ui, &p, &location_note);
                    ui.add_space(8.0);
                    let path = self.env.base.to_string_lossy().to_string();
                    ui.add(
                        egui::Label::new(
                            RichText::new(path)
                                .font(font_mono(TEXT_MONO_SMALL))
                                .color(p.text),
                        )
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    if draw_btn(
                        ui,
                        &p,
                        &b_open_folder,
                        BtnKind::Normal,
                        self.env.base.is_dir(),
                    ) {
                        action = Some(Action::OpenZapretFolder);
                    }
                });
            }
        }


        if start != self.settings.start_with_windows {
            let applied = core::set_start_with_windows(start, self.settings.silent_elevation);
            if !applied && self.settings.silent_elevation {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Не удалось обновить задачи Планировщика заданий. Запустите ZapretDeck от имени администратора и попробуйте снова.",
                        "Could not update the Task Scheduler tasks. Run ZapretDeck as administrator and try again.",
                    ),
                );
            } else {
                self.settings.start_with_windows = start;
                let tray_was = self.settings.close_to_tray;
                if start {
                    // The autostart entry launches the app hidden in the tray, so
                    // closing the window should keep it there too.
                    self.settings.close_to_tray = true;
                    self.settings.close_ask_done = true;
                    close_to_tray = true;
                }
                self.save_settings();
                if start && !tray_was {
                    let tray_label = self.lv(
                        "Сворачивать в трей при закрытии",
                        "Minimize to tray on close",
                    );
                    self.notify_toggle(&tray_label, true);
                }
                self.notify_toggle(&t_start, start);
            }
        }
        if silent != self.settings.silent_elevation && core::is_admin() {
            let applied = core::set_start_with_windows(self.settings.start_with_windows, silent);
            if applied {
                self.settings.silent_elevation = silent;
                self.save_settings();
                self.notify_toggle(&t_silent, silent);
            } else {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Не удалось создать задачи в Планировщике заданий Windows. Запустите ZapretDeck от имени администратора и попробуйте снова.",
                        "Could not create the Windows Task Scheduler tasks. Run ZapretDeck as administrator and try again.",
                    ),
                );
            }
        }
        if drag_scroll != self.settings.drag_scroll_by_mouse {
            self.settings.drag_scroll_by_mouse = drag_scroll;
            self.save_settings();
            self.notify_toggle(&t_drag_scroll, drag_scroll);
        }
        if ui_scale != self.settings.ui_scale {
            self.settings.ui_scale = ui_scale.clamp(100, 150);
            self.save_settings();
            ui.ctx()
                .set_zoom_factor(self.settings.ui_scale as f32 / 100.0);
            self.notify_quiet(
                NoticeKind::Info,
                self.lv(
                    &format!("Масштаб интерфейса изменён: {}%.", self.settings.ui_scale),
                    &format!("Interface scale changed: {}%.", self.settings.ui_scale),
                ),
            );
        }
        if lang != self.settings.lang {
            self.settings.lang = lang;
            self.save_settings();
            self.refresh_tray_tip();
            tray::set_lang(self.settings.lang == "ru");
        }
        if theme != self.settings.theme {
            self.settings.theme = theme;
            self.save_settings();
            apply_theme(ui.ctx(), &self.settings.theme);
        }
        if tray_notifications != self.settings.tray_notifications {
            self.settings.tray_notifications = tray_notifications;
            self.save_settings();
            tray::set_notifications(tray_notifications);
            self.notify_toggle(&t_tray_notify, tray_notifications);
        }
        if keep_backups != self.settings.keep_backups {
            self.settings.keep_backups = keep_backups.clamp(1, 10);
            self.save_settings();
        }
        if update_startup != self.settings.update_check_on_startup {
            self.settings.update_check_on_startup = update_startup;
            self.save_settings();
            if self.settings.update_check {
                let secs = self.settings.update_check_hours.max(1) as u64 * 3600;
                let delay = if update_startup { 2 } else { secs };
                *core::lock(&self.shared.next_update) =
                    Instant::now() + Duration::from_secs(delay);
            }
        }
        if integrity_schedule != self.settings.integrity_schedule {
            self.settings.integrity_schedule = integrity_schedule.clone();
            self.save_settings();
            let secs: u64 = match integrity_schedule.as_str() {
                "weekly" | "startup_weekly" => 7 * 86_400,
                _ => 86_400,
            };
            self.shared.integrity_secs.store(secs, Ordering::SeqCst);
            if self.settings.integrity_auto {
                let delay = if integrity_schedule == "startup_weekly" {
                    2
                } else {
                    secs
                };
                *core::lock(&self.shared.next_integrity) =
                    Instant::now() + Duration::from_secs(delay);
            }
        }
        if log_show_raw != self.log_show_raw {
            self.log_show_raw = log_show_raw;
        }
        if log_expanded != self.log_expanded {
            self.log_expanded = log_expanded;
        }
        if log_legend_open != self.log_legend_open {
            self.log_legend_open = log_legend_open;
        }
        if log_to_file != self.settings.log_to_file {
            self.settings.log_to_file = log_to_file;
            self.save_settings();
            let label = self.lv("Сохранять журнал на диск", "Save log to disk");
            self.notify_toggle(&label, log_to_file);
        }
        if zapret_log_show_raw != self.zapret_log_show_raw {
            self.zapret_log_show_raw = zapret_log_show_raw;
        }
        if zapret_log_expanded != self.zapret_log_expanded {
            self.zapret_log_expanded = zapret_log_expanded;
        }
        if zapret_log_legend_open != self.zapret_log_legend_open {
            self.zapret_log_legend_open = zapret_log_legend_open;
        }
        if zapret_log_to_file != self.settings.zapret_log_to_file {
            self.settings.zapret_log_to_file = zapret_log_to_file;
            self.save_settings();
            let label = self.lv(
                "Сохранять журнал zapret на диск",
                "Save zapret log to disk",
            );
            self.notify_toggle(&label, zapret_log_to_file);
        }
        if integrity_auto != self.settings.integrity_auto {
            self.settings.integrity_auto = integrity_auto;
            self.save_settings();
            self.shared
                .integrity_auto
                .store(integrity_auto, Ordering::SeqCst);
            if integrity_auto {
                *core::lock(&self.shared.next_integrity) =
                    Instant::now() + Duration::from_secs(2);
            }
            self.notify_toggle(&t_integrity_auto, integrity_auto);
        }
        let hide_changed = hide_was_pending.is_none()
            && hide_windivert != self.settings.hide_windivert
            && !busy
            && !self.shared.testing.load(Ordering::SeqCst)
            && !self.update_prepping
            && !self.shared.apply_claimed.load(Ordering::SeqCst);
        if hide_changed {
            if hide_windivert {
                self.begin_hide_enable();
            } else {
                self.begin_hide_disable();
            }
        }
        if close_to_tray != self.settings.close_to_tray {
            self.settings.close_to_tray = close_to_tray;
            // An explicit toggle answers the one-time "close or tray" question.
            self.settings.close_ask_done = true;
            self.save_settings();
            if !close_to_tray {
                // Auto-selection and auto-update only work while the app keeps
                // running in the tray, so turning the tray off disables them.
                if self.settings.auto_select {
                    self.settings.auto_select = false;
                    self.shared.auto_enabled.store(false, Ordering::SeqCst);
                    let secs = self.settings.auto_select_hours.max(1) as u64 * 3600;
                    *core::lock(&self.shared.next_run) =
                        Instant::now() + Duration::from_secs(secs);
                    self.save_settings();
                    let auto_label = self.lv(
                        "Автоподбор стратегий",
                        "Strategy auto-selection",
                    );
                    self.notify_toggle(&auto_label, false);
                }
                if self.settings.update_mode == "auto" {
                    self.apply_update_mode("notify");
                    mode = "notify".to_string();
                }
                if self.settings.start_with_windows {
                    self.settings.start_with_windows = false;
                    core::set_start_with_windows(false, self.settings.silent_elevation);
                    self.save_settings();
                    let start_label = self.lv(
                        "Запускать вместе с Windows",
                        "Start with Windows",
                    );
                    self.notify_toggle(&start_label, false);
                }
            }
            self.notify_toggle(&t_close_tray, close_to_tray);
        }
        if mode != self.settings.update_mode {
            self.apply_update_mode(&mode);
        }
        if backup != self.settings.create_backup {
            self.settings.create_backup = backup;
            self.save_settings();
            self.notify_toggle(&t_backup, backup);
        }
        if sched != self.settings.update_check_hours {
            self.settings.update_check_hours = sched;
            let secs = sched.max(1) as u64 * 3600;
            self.shared.update_secs.store(secs, Ordering::SeqCst);
            if self.settings.update_check {
                *core::lock(&self.shared.next_update) =
                    Instant::now() + Duration::from_secs(secs);
            }
            self.save_settings();
        }
        if mgr_update_mode != self.settings.manager_update_mode {
            self.settings.manager_update_mode = mgr_update_mode.clone();
            let enabled = mgr_update_mode != "off";
            self.save_settings();
            self.shared
                .manager_update_check
                .store(enabled, Ordering::SeqCst);
            let secs = mgr_update_hours.max(1) as u64 * 3600;
            self.shared
                .manager_update_secs
                .store(secs, Ordering::SeqCst);
            if enabled {
                let delay = if mgr_update_startup { 2 } else { secs };
                *core::lock(&self.shared.next_manager_update) =
                    Instant::now() + Duration::from_secs(delay);
            }
            if !enabled {
                self.manager_auto = false;
                if matches!(
                    self.manager_update_state,
                    ManagerUpdateState::Idle
                        | ManagerUpdateState::UpToDate
                        | ManagerUpdateState::Checking
                        | ManagerUpdateState::Error
                ) {
                    self.manager_update_state = if self.manager_remote.is_some() {
                        ManagerUpdateState::Available
                    } else {
                        ManagerUpdateState::Disabled
                    };
                }
            } else if self.manager_update_state == ManagerUpdateState::Disabled {
                self.manager_update_state = ManagerUpdateState::Idle;
            }
            let mode_label = match mgr_update_mode.as_str() {
                "auto" => mode_auto.clone(),
                "notify" => mode_notify.clone(),
                _ => mode_off.clone(),
            };
            let text = self.lv(
                &format!("Режим обновлений ZapretDeck переключён: {mode_label}."),
                &format!("ZapretDeck update mode switched: {mode_label}."),
            );
            self.push_app_log(&format!("[UI] {text}"));
            self.notify_quiet(NoticeKind::Info, text);
            if enabled
                && mgr_update_mode == "auto"
                && self.manager_update_state == ManagerUpdateState::Available
            {
                if let Some(rel) = self.manager_remote.clone() {
                    self.start_manager_download(rel, true, false);
                }
            }
        }
        if mgr_update_hours != self.settings.manager_update_hours {
            let hours = mgr_update_hours.clamp(1, 168);
            self.settings.manager_update_hours = hours;
            let secs = hours as u64 * 3600;
            self.shared
                .manager_update_secs
                .store(secs, Ordering::SeqCst);
            if self.settings.manager_update_mode != "off" {
                *core::lock(&self.shared.next_manager_update) =
                    Instant::now() + Duration::from_secs(secs);
            }
            self.save_settings();
        }
        if mgr_update_startup != self.settings.manager_update_on_startup {
            self.settings.manager_update_on_startup = mgr_update_startup;
            if self.settings.manager_update_mode != "off" {
                let secs = self.settings.manager_update_hours.max(1) as u64 * 3600;
                let delay = if mgr_update_startup { 2 } else { secs };
                *core::lock(&self.shared.next_manager_update) =
                    Instant::now() + Duration::from_secs(delay);
            }
            self.save_settings();
        }
        if mgr_create_backup != self.settings.manager_create_backup {
            self.settings.manager_create_backup = mgr_create_backup;
            self.save_settings();
            let mgr_backup_label = self.lv(
                "Создавать резервную копию перед обновлением",
                "Create a backup before updating",
            );
            self.notify_toggle(&mgr_backup_label, mgr_create_backup);
        }
        if mgr_keep_backups != self.settings.manager_keep_backups {
            let keep = mgr_keep_backups.clamp(1, 10);
            self.settings.manager_keep_backups = keep;
            self.save_settings();
            update::prune_manager_backups(keep);
        }        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }

        if let Some(a) = action {
            self.apply_action(a);
        }
    }

}
