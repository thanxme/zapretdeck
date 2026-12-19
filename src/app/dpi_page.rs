//! DPI detector page: native engine and official module management.
//!
//! Contains the DPI checks UI, settings, history/reports, progress, native and
//! official run lifecycles, module installation/updates and result tables.
use super::*;
use crate::{core, dpi, dpi_native, dpi_report};
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Controls and settings are available only for the built-in native engine or
/// when the official module is installed (same rule as the Telegram proxy).
pub(super) fn dpi_controls_available(engine: &str, present: bool) -> bool {
    engine == "native" || present
}

impl App {
    pub(super) fn dpi_reload_all(&mut self) {
        self.dpi_present = dpi::is_installed();
        self.dpi_installed = dpi::installed_info();
        self.dpi_backups = dpi::list_backups();
        self.dpi_integrity = if self.dpi_present {
            dpi::load_integrity()
        } else {
            None
        };
        self.dpi_last_poll = Some(Instant::now());
        self.dpi_refresh_storage_stats();
    }

    pub(super) fn dpi_refresh_storage_stats(&mut self) {
        let (count, bytes) = dpi::reports_stats();
        self.dpi_reports_count = count;
        self.dpi_reports_bytes = bytes;
    }

    pub(super) fn dpi_latest_official_report_path(&self) -> Option<PathBuf> {
        if let Some(meta) = &self.dpi_report_header {
            if meta.engine == "official" {
                if let Some(path) = &meta.report_path {
                    if path.is_file() {
                        return Some(path.clone());
                    }
                }
            }
        }
        for entry in &self.dpi_history {
            if entry.engine == "official" {
                if let Some(path) = &entry.report_path {
                    let p = PathBuf::from(path);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        let mut files: Vec<(PathBuf, u64, String)> = dpi::report_files()
            .into_iter()
            .filter(|(_, _, name)| name.starts_with("report-"))
            .collect();
        files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        files.into_iter().next().map(|(path, _, _)| path)
    }

    pub(super) fn dpi_open_last_report(&mut self) {
        if let Some(path) = self.dpi_latest_official_report_path() {
            let _ = std::process::Command::new("explorer.exe")
                .arg(&path)
                .spawn();
        } else {
            self.notify(
                NoticeKind::Info,
                self.lv(
                    "Сохранённый отчёт официального модуля не найден.",
                    "No saved official module report was found.",
                ),
            );
        }
    }

    pub(super) fn dpi_module_launch_blocked_reason(&self) -> Option<String> {
        if self.dpi_running {
            Some(self.lv(
                "Идёт проверка DPI — дождитесь её завершения.",
                "A DPI check is running — wait for it to finish.",
            ))
        } else if self.dpi_busy || self.shared.dpi_op_busy.load(Ordering::SeqCst) {
            Some(self.lv(
                "Выполняется операция с официальным модулем — дождитесь её завершения.",
                "An official module operation is running — wait for it to finish.",
            ))
        } else {
            None
        }
    }

    pub(super) fn open_dpi_module_modal(&mut self) {
        if !dpi::is_installed() {
            self.notify(
                NoticeKind::Info,
                self.lv(
                    "Официальный модуль DPI-детектор не установлен.",
                    "The official DPI detector module is not installed.",
                ),
            );
            return;
        }
        let ru = self.settings.lang == "ru";
        let exe = dpi::exe_path();
        let version = dpi::installed_info()
            .map(|i| format!("v{}", i.version))
            .unwrap_or_else(|| if ru { "неизвестна".to_string() } else { "unknown".to_string() });
        let blocked = self.dpi_module_launch_blocked_reason();
        let mut body = if ru {
            format!(
                "Официальный модуль DPI-детектор\nВерсия: {version}\nПуть: {}\n\n«Запустить» откроет официальный модуль в отдельном окне консоли с его интерактивным меню. «Показать файл» откроет папку модуля в проводнике и выделит exe.",
                exe.display()
            )
        } else {
            format!(
                "Official DPI detector module\nVersion: {version}\nPath: {}\n\n“Launch” opens the official module in a separate console window with its interactive menu. “Show file” opens the module folder in Explorer and selects the exe.",
                exe.display()
            )
        };
        if let Some(reason) = &blocked {
            body.push_str("\n\n");
            body.push_str(if ru {
                "Запуск сейчас недоступен: "
            } else {
                "Launch is currently unavailable: "
            });
            body.push_str(reason);
        }
        let mut cmds: Vec<(String, ModalCmd)> = Vec::new();
        if blocked.is_none() {
            cmds.push((
                self.lv("Запустить", "Launch").to_string(),
                ModalCmd::DpiLaunchModule,
            ));
        }
        cmds.push((
            self.lv("Показать файл", "Show file").to_string(),
            ModalCmd::DpiShowModuleFile,
        ));
        cmds.push((
            self.lv("Отмена", "Cancel").to_string(),
            ModalCmd::Close,
        ));
        self.modal = Some(Modal {
            title: self
                .lv(
                    "Официальный модуль DPI-детектор",
                    "Official DPI detector module",
                )
                .to_string(),
            body,
            cmds,
        });
    }

    pub(super) fn launch_dpi_official_module(&mut self) {
        if let Some(reason) = self.dpi_module_launch_blocked_reason() {
            self.notify(NoticeKind::Warning, reason);
            return;
        }
        let exe = dpi::exe_path();
        if !exe.is_file() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Официальный модуль DPI-детектор не установлен.",
                    "The official DPI detector module is not installed.",
                ),
            );
            return;
        }
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        match std::process::Command::new(&exe)
            .current_dir(dpi::component_dir())
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
        {
            Ok(_) => {
                self.push_dpi_log("[DPI] Official module opened in a separate window.");
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Error,
                    self.lv(
                        &format!("Не удалось открыть официальный модуль: {e}"),
                        &format!("Could not open the official module: {e}"),
                    ),
                );
            }
        }
    }

    pub(super) fn dpi_engine_code(&self) -> &'static str {
        if self.settings.dpi_engine == "native" {
            "native"
        } else {
            "official"
        }
    }

    pub(super) fn dpi_saved_selection(&self, engine: &str) -> Option<String> {
        if engine == "native" {
            self.dpi_selected_native_history.clone()
        } else {
            self.dpi_selected_official_history.clone()
        }
    }

    pub(super) fn dpi_set_saved_selection(&mut self, engine: &str, id: Option<String>) {
        if engine == "native" {
            self.dpi_selected_native_history = id;
        } else {
            self.dpi_selected_official_history = id;
        }
    }

    pub(super) fn dpi_reload_history(&mut self) {
        self.dpi_history = dpi_report::load_history();
        if let Some(sel) = &self.dpi_selected_history {
            if !self.dpi_history.iter().any(|e| &e.id == sel) {
                self.dpi_selected_history = None;
            }
        }
        if let Some(sel) = &self.dpi_selected_native_history {
            if !self
                .dpi_history
                .iter()
                .any(|e| &e.id == sel && e.engine == "native")
            {
                self.dpi_selected_native_history = None;
            }
        }
        if let Some(sel) = &self.dpi_selected_official_history {
            if !self
                .dpi_history
                .iter()
                .any(|e| &e.id == sel && e.engine == "official")
            {
                self.dpi_selected_official_history = None;
            }
        }
    }

    pub(super) fn dpi_autoclean_storage(&mut self) {
        let keep_count = self.settings.dpi_reports_keep_count;
        if self.settings.dpi_reports_autoclean {
            let _ = dpi::cleanup_reports(
                keep_count,
                self.settings.dpi_reports_keep_days,
            );
            let _ = dpi_report::prune_history(
                keep_count,
                self.settings.dpi_reports_keep_days,
            );
            let _ = dpi_report::import_existing_reports(if keep_count > 0 {
                Some(keep_count as usize)
            } else {
                None
            });
        } else {
            let _ = dpi_report::import_existing_reports(None);
        }
        self.dpi_refresh_storage_stats();
        self.dpi_reload_history();
    }

    pub(super) fn dpi_new_history_id(engine: &str) -> String {
        let stamp = core::now_string()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        format!("run-{stamp}-{engine}-{ms}")
    }

    pub(super) fn dpi_apply_history_entry(&mut self, entry: &dpi_report::HistoryEntry) {
        if entry.engine != self.dpi_engine_code() {
            return;
        }
        self.dpi_selected_history = Some(entry.id.clone());
        self.dpi_set_saved_selection(&entry.engine, Some(entry.id.clone()));
        self.dpi_report_header = Some(DpiReportHeader {
            started: entry.started.clone(),
            duration_s: entry.duration_s,
            engine: entry.engine.clone(),
            tests: entry.tests.clone(),
            report_path: entry.report_path.as_ref().map(PathBuf::from),
        });
        if entry.engine == "native" {
            self.dpi_report = entry.native.clone();
            self.dpi_official_report = None;
            self.dpi_official_code = None;
        } else {
            self.dpi_report = None;
            let mut off = entry.official.clone();
            if let Some(o) = off.as_mut() {
                o.verdict = entry.verdict.clone();
            }
            self.dpi_official_report = off;
            self.dpi_official_code = Some(entry.exit_code.unwrap_or(0));
        }
        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
        self.dpi_results_expanded = false;
    }

    pub(super) fn dpi_clear_displayed_result(&mut self) {
        self.dpi_report = None;
        self.dpi_official_code = None;
        self.dpi_official_report = None;
        self.dpi_report_header = None;
        self.dpi_selected_history = None;
        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
        self.dpi_results_expanded = false;
    }

    pub(super) fn dpi_select_saved_or_latest_history(&mut self) {
        let engine = self.dpi_engine_code();
        self.dpi_clear_displayed_result();
        let saved = self.dpi_saved_selection(engine);
        let entry = saved
            .and_then(|id| {
                self.dpi_history
                    .iter()
                    .find(|e| e.id == id && e.engine == engine)
                    .cloned()
            })
            .or_else(|| {
                self.dpi_history
                    .iter()
                    .find(|e| e.engine == engine)
                    .cloned()
            });
        if let Some(entry) = entry {
            self.dpi_apply_history_entry(&entry);
        }
    }

    pub(super) fn dpi_select_latest_history(&mut self) {
        if self.dpi_selected_history.is_some() {
            return;
        }
        let engine = self.dpi_engine_code();
        let saved = self.dpi_saved_selection(engine);
        let entry = saved
            .and_then(|id| {
                self.dpi_history
                    .iter()
                    .find(|e| e.id == id && e.engine == engine)
                    .cloned()
            })
            .or_else(|| {
                self.dpi_history
                    .iter()
                    .find(|e| e.engine == engine)
                    .cloned()
            });
        if let Some(entry) = entry {
            self.dpi_apply_history_entry(&entry);
        }
    }

    pub(super) fn dpi_select_history(&mut self, id: &str) {
        let engine = self.dpi_engine_code();
        if let Some(entry) = self
            .dpi_history
            .iter()
            .find(|e| e.id == id && e.engine == engine)
            .cloned()
        {
            self.dpi_apply_history_entry(&entry);
        }
    }

    pub(super) fn dpi_store_history(&mut self, entry: dpi_report::HistoryEntry) {
        self.dpi_selected_history = Some(entry.id.clone());
        if entry.engine == self.dpi_engine_code() {
            self.dpi_set_saved_selection(&entry.engine, Some(entry.id.clone()));
        }
        let _ = dpi_report::save_entry(&entry);
        self.dpi_autoclean_storage();
    }

    pub(super) fn dpi_clear_current_result(&mut self) {
        let engine = self.dpi_engine_code();
        self.dpi_set_saved_selection(engine, None);
        self.dpi_clear_displayed_result();
    }

    pub(super) fn dpi_clear_reports_and_history(&mut self) {
        let _ = dpi::clear_reports();
        let _ = dpi_report::clear_history();
        self.dpi_selected_native_history = None;
        self.dpi_selected_official_history = None;
        self.dpi_clear_displayed_result();
        self.dpi_refresh_storage_stats();
        self.dpi_reload_history();
        self.notify(
            NoticeKind::Success,
            self.lv(
                "Сохранённые отчёты и история проверок DPI-детектора очищены.",
                "Saved DPI detector reports and check history have been cleared.",
            ),
        );
    }

    pub(super) fn dpi_finish_busy(&mut self) {
        self.dpi_busy = false;
        self.dpi_busy_label = None;
        self.shared.dpi_op_busy.store(false, Ordering::SeqCst);
        if self.dpi_busy || self.dpi_running {
            return;
        }
        if self.busy_kind == BusyKind::Op
            || matches!(
                self.progress_stage,
                Some(ProgressStage::Dpi) | Some(ProgressStage::DpiModule(_))
            )
        {
            // Only clear the shared busy state when it belongs to a DPI
            // operation (strategy tests and updates set their own stages).
            if self.progress_stage == Some(ProgressStage::Dpi)
                || matches!(self.progress_stage, Some(ProgressStage::DpiModule(_)))
                || self.progress_stage.is_none()
            {
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.busy_label.clear();
                self.clear_progress();
            }
        }
        self.dpi_run_tests.clear();
        self.dpi_current_test = None;
        self.dpi_local_frac = 0.0;
        self.dpi_completed_weight = 0.0;
        self.dpi_total_weight = 1.0;
        self.dpi_tg_dl_frac = 0.0;
        self.dpi_tg_ul_frac = 0.0;
    }

    pub(super) fn dpi_weight(test: u8) -> f32 {
        match test {
            0 => 0.05,
            1 => 0.20,
            2 => 0.35,
            3 => 0.25,
            4 => 0.15,
            5 => 0.10,
            _ => 0.0,
        }
    }

    pub(super) fn dpi_phase_frac(test: u8, label: &str, done: usize, total: usize) -> f32 {
        if total == 0 {
            return 0.0;
        }
        let f = (done as f32 / total as f32).clamp(0.0, 1.0);
        match test {
            1 => {
                let (base, span) = if label.contains("UDP") {
                    (0.0, 0.33)
                } else if label.contains("DoH") {
                    (0.33, 0.34)
                } else if label.contains("DoT") {
                    (0.67, 0.33)
                } else {
                    (0.0, 1.0)
                };
                base + span * f
            }
            2 => {
                let (base, span) = if label == "DNS" {
                    (0.0, 0.15)
                } else if label.contains("1.3") {
                    (0.15, 0.28)
                } else if label.contains("1.2") {
                    (0.43, 0.28)
                } else {
                    (0.71, 0.29)
                };
                base + span * f
            }
            _ => f,
        }
    }

    pub(super) fn dpi_refresh_progress(&mut self) {
        if !self.dpi_running || self.dpi_total_weight <= 0.0 {
            return;
        }
        let current_w = self
            .dpi_current_test
            .map(Self::dpi_weight)
            .unwrap_or(0.0);
        let overall = ((self.dpi_completed_weight + current_w * self.dpi_local_frac)
            / self.dpi_total_weight)
            .clamp(0.0, 1.0);
        let target = overall.min(0.99);
        self.progress = Some(target);
        self.progress_stage = Some(ProgressStage::Dpi);
        if self.busy_label.is_empty() {
            self.busy_label = self.dpi_stage.clone();
        }
    }

    pub(super) fn dpi_error_text(&self, err: &str) -> String {
        match err {
            "cancelled" => self.lv("Операция отменена.", "Operation cancelled."),
            "github_unreachable" => self.lv(
                "GitHub недоступен. Проверьте подключение к сети и повторите попытку.",
                "GitHub is unreachable. Check your network connection and try again.",
            ),
            "checksum_missing" => self.lv(
                "В релизе GitHub не найден SHA-256 для Windows-сборки.",
                "The GitHub release does not provide a SHA-256 digest for the Windows build.",
            ),
            "checksum_mismatch" => self.lv(
                "Контрольная сумма загруженного файла не совпадает. Загрузка отменена.",
                "The downloaded file checksum does not match. Download cancelled.",
            ),
            "asset_missing" => self.lv(
                "В последнем релизе не найден файл dpi_detector для Windows 10/11.",
                "The latest release has no dpi_detector file for Windows 10/11.",
            ),
            "release_invalid" => self.lv(
                "Не удалось разобрать ответ GitHub о релизе.",
                "Could not parse the GitHub release response.",
            ),
            "download_failed" => self.lv(
                "Не удалось скачать официальный модуль.",
                "Could not download the official module.",
            ),
            "replace_failed" => self.lv(
                "Не удалось заменить файл модуля. Возможно, он запущен.",
                "Could not replace the module file. It may still be running.",
            ),
            "meta_write_failed" => self.lv(
                "Не удалось сохранить сведения об установленном модуле.",
                "Could not save the installed module metadata.",
            ),
            "backup_failed" => self.lv(
                "Не удалось сохранить резервную копию текущей версии. Операция отменена. Проверьте свободное место и права доступа к %APPDATA%\\ZapretDeck\\dpidetector.",
                "Could not save a backup of the current version. The operation was cancelled. Check free disk space and access rights to %APPDATA%\\ZapretDeck\\dpidetector.",
            ),
            "backup_invalid" => self.lv(
                "Резервная копия повреждена или недоступна.",
                "The backup copy is damaged or unavailable.",
            ),
            "backup_modified" => self.lv(
                "Целостность резервной копии нарушена: SHA-256 не совпадает. Восстановление отменено.",
                "The backup copy integrity check failed: SHA-256 mismatch. Restore cancelled.",
            ),
            "backup_delete_failed" => self.lv(
                "Не удалось удалить резервную копию. Возможно, файл занят другим процессом.",
                "Could not delete the backup copy. The file may be in use by another process.",
            ),
            "not_installed" => self.lv(
                "Официальный модуль DPI Detector не установлен.",
                "The official DPI Detector module is not installed.",
            ),
            "read_failed" => self.lv(
                "Не удалось прочитать файл модуля.",
                "Could not read the module file.",
            ),
            "remove_failed" => self.lv(
                "Не удалось удалить официальный модуль. Возможно, он запущен.",
                "Could not remove the official module. It may still be running.",
            ),
            "native_panic" => self.lv(
                "Встроенная проверка DPI завершилась внутренней ошибкой.",
                "The built-in DPI check failed with an internal error.",
            ),
            "conpty_unavailable" => self.lv(
                "Не удалось запустить официальный модуль: скрытая консоль недоступна (нужна Windows 10 1809 или новее).",
                "Could not start the official module: the hidden console is unavailable (Windows 10 1809 or newer is required).",
            ),
            "conpty_pipe" | "conpty_create" | "spawn_failed" => self.lv(
                "Не удалось запустить официальный модуль в скрытой консоли.",
                "Could not start the official module in the hidden console.",
            ),
            other => {
                if let Some(detail) = other.strip_prefix("spawn_failed: ") {
                    self.lv(
                        &format!("Не удалось запустить официальный модуль: {detail}"),
                        &format!("Could not start the official module: {detail}"),
                    )
                } else {
                    self.lv(
                        &format!("Ошибка: {other}"),
                        &format!("Error: {other}"),
                    )
                }
            }
        }
    }

    pub(super) fn dpi_native_config(&self) -> dpi_native::NativeConfig {
        let tests: Vec<u8> = self
            .settings
            .dpi_tests
            .chars()
            .filter_map(|c| c.to_digit(10).map(|d| d as u8))
            .filter(|d| *d <= 5)
            .collect();
        let proxy = self.settings.dpi_proxy.trim();
        dpi_native::NativeConfig {
            tests,
            domains: dpi_native::parse_domain_list(&self.settings.dpi_domains),
            concurrency: self.settings.dpi_concurrency.clamp(1, 100) as usize,
            connect_timeout: Duration::from_secs_f32(
                self.settings.dpi_connect_timeout.clamp(1.0, 60.0),
            ),
            read_timeout: Duration::from_secs_f32(
                self.settings.dpi_read_timeout.clamp(1.0, 60.0),
            ),
            ipv6: self.settings.dpi_ipv6,
            proxy: if proxy.is_empty() {
                None
            } else {
                Some(proxy.to_string())
            },
            verbose: self.settings.dpi_verbose,
        }
    }

    pub(super) fn dpi_apply_settings_form(&mut self, notify_success: bool) -> bool {
        let ct = self
            .dpi_connect_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let rt = self
            .dpi_read_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let mut errors: Vec<String> = Vec::new();
        let native_engine = self.settings.dpi_engine == "native";
        let mut new_ct = self.settings.dpi_connect_timeout;
        let mut new_rt = self.settings.dpi_read_timeout;
        if native_engine {
            match ct {
                Ok(v) if (1.0..=60.0).contains(&v) => new_ct = v,
                _ => errors.push(
                    self.lv(
                        "Таймаут подключения должен быть числом от 1 до 60 секунд.",
                        "Connect timeout must be a number from 1 to 60 seconds.",
                    )
                    .to_string(),
                ),
            }
            match rt {
                Ok(v) if (1.0..=60.0).contains(&v) => new_rt = v,
                _ => errors.push(
                    self.lv(
                        "Таймаут чтения должен быть числом от 1 до 60 секунд.",
                        "Read timeout must be a number from 1 to 60 seconds.",
                    )
                    .to_string(),
                ),
            }
        }
        let proxy_s = self.dpi_proxy_edit.trim().to_string();
        if !proxy_s.is_empty()
            && !["http://", "https://", "socks5://", "socks5h://"]
                .iter()
                .any(|p| proxy_s.to_ascii_lowercase().starts_with(p))
        {
            errors.push(
                self.lv(
                    "Прокси должен начинаться с http://, https:// или socks5://.",
                    "Proxy must start with http://, https:// or socks5://.",
                )
                .to_string(),
            );
        }
        if !errors.is_empty() {
            self.dpi_settings_error = Some(errors.join("\n"));
            return false;
        }
        self.dpi_settings_error = None;
        if native_engine {
            self.settings.dpi_connect_timeout = new_ct;
            self.settings.dpi_read_timeout = new_rt;
            let ru = self.settings.lang == "ru";
            self.dpi_connect_timeout_edit = if ru {
                format!("{:.1}", new_ct).replace('.', ",")
            } else {
                format!("{:.1}", new_ct)
            };
            self.dpi_read_timeout_edit = if ru {
                format!("{:.1}", new_rt).replace('.', ",")
            } else {
                format!("{:.1}", new_rt)
            };
        }
        self.settings.dpi_proxy = proxy_s;
        self.settings.dpi_concurrency = self.dpi_concurrency_edit.clamp(1, 100);
        self.dpi_concurrency_edit = self.settings.dpi_concurrency;
        self.dpi_proxy_edit = self.settings.dpi_proxy.clone();
        self.save_settings();
        if notify_success {
            self.notify_quiet(
                NoticeKind::Success,
                self.lv("Настройки DPI-детектора сохранены.", "DPI detector settings saved."),
            );
        }
        true
    }

    pub(super) fn dpi_start_run(&mut self) {
        if self.dpi_running
            || self.dpi_busy
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let tests: String = self
            .settings
            .dpi_tests
            .chars()
            .filter(|c| ('0'..='5').contains(c))
            .collect();
        if tests.is_empty() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Выберите хотя бы одну проверку.",
                    "Select at least one check.",
                ),
            );
            return;
        }
        let engine = self.settings.dpi_engine.clone();
        if engine == "official" && !self.dpi_present {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Официальный модуль DPI Detector не установлен. Скачайте его в разделе «Официальный модуль» или выберите нативный движок.",
                    "The official DPI Detector module is not installed. Download it in “Official module” or choose the native engine.",
                ),
            );
            return;
        }
        if !self.dpi_apply_settings_form(false) {
            self.request_nav_scroll("dpi_settings");
            return;
        }
        self.save_settings();
        let selected: Vec<u8> = tests
            .chars()
            .filter_map(|c| c.to_digit(10).map(|d| d as u8))
            .collect();
        let engine_label = if engine == "native" {
            self.lv("нативный движок", "native engine")
        } else {
            self.lv("официальный модуль", "official module")
        };
        if engine == "official" {
            self.dpi_official_log.clear();
            self.dpi_official_log_gen = self.dpi_official_log_gen.wrapping_add(1);
        }
        let start_line = format!(
            "── {} · {} · {} · {} ──",
            core::now_string(),
            self.lv("запуск проверки", "check started"),
            engine_label,
            tests
        );
        self.dpi_log_push(start_line.clone());
        if engine == "official" {
            self.dpi_official_log_push(start_line);
        }
        self.dpi_report = None;
        self.dpi_official_code = None;
        self.dpi_official_report = None;
        self.dpi_report_header = None;
        self.dpi_selected_history = None;
        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
        self.dpi_results_expanded = false;
        self.dpi_run_started_text = core::now_string();
        self.dpi_run_tests_text = tests.clone();
        self.dpi_run_report_path = None;
        self.dpi_progress = None;
        self.dpi_cancel.store(false, Ordering::SeqCst);
        self.dpi_running = true;
        self.shared.dpi_op_busy.store(true, Ordering::SeqCst);
        self.dpi_started_at = Some(Instant::now());
        self.dpi_stage = self.lv("Подготовка проверки…", "Preparing check…");
        self.dpi_run_tests = selected.clone();
        self.dpi_total_weight = selected
            .iter()
            .map(|t| Self::dpi_weight(*t))
            .sum::<f32>()
            .max(0.001);
        self.dpi_completed_weight = 0.0;
        self.dpi_current_test = None;
        self.dpi_local_frac = 0.0;
        self.dpi_tg_dl_frac = 0.0;
        self.dpi_tg_ul_frac = 0.0;
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self.dpi_stage.clone();
        if engine == "native" {
            self.progress = Some(0.0);
            self.progress_view = 0.0;
            self.progress_stage = Some(ProgressStage::Dpi);
        } else {
            self.progress = None;
            self.progress_view = 0.0;
            self.progress_stage = None;
        }
        let tx = self.tx.clone();
        if engine == "native" {
            let cfg = self.dpi_native_config();
            let cancel = self.dpi_cancel.clone();
            self.push_dpi_log("[DPI] Native DPI check started.");
            std::thread::spawn(move || {
                let tx_line = tx.clone();
                let upd = move |u: dpi_native::NativeUpdate| {
                    let msg = match u {
                        dpi_native::NativeUpdate::Stage(s) => Msg::DpiStage(s),
                        dpi_native::NativeUpdate::Progress {
                            test,
                            done,
                            total,
                            label,
                        } => Msg::DpiProgress {
                            test,
                            done,
                            total,
                            label,
                        },
                        dpi_native::NativeUpdate::Line(event) => Msg::DpiNativeLine(event),
                    };
                    let _ = tx_line.send(msg);
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    dpi_native::run_native(&cfg, &cancel, &upd)
                }))
                .map_err(|_| "native_panic".to_string());
                let _ = tx.send(Msg::DpiDone(result));
            });
        } else {
            let cfg = dpi::OfficialRunConfig {
                tests: tests.clone(),
                domains: dpi_native::parse_domain_list(&self.settings.dpi_domains),
                concurrency: self.settings.dpi_concurrency.clamp(1, 100),
                proxy: {
                    let p = self.settings.dpi_proxy.trim();
                    if p.is_empty() {
                        None
                    } else {
                        Some(p.to_string())
                    }
                },
                verbose: self.settings.dpi_verbose,
            };
            let stamp = core::now_string()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>();
            let report_path = dpi::reports_dir().join(format!("report-{stamp}.txt"));
            self.dpi_run_report_path = Some(report_path.clone());
            let cancel = self.dpi_cancel.clone();
            let pid = self.dpi_child_pid.clone();
            self.dpi_stage = self.lv(
                "Официальный модуль выполняет проверку…",
                "The official module is running checks…",
            );
            self.busy_label = format!("{} · {}", self.dpi_stage, tests);
            self.push_dpi_log("[DPI] Official DPI Detector module started.");
            std::thread::spawn(move || {
                let tx_line = tx.clone();
                let on_line = move |line: String| {
                    let _ = tx_line.send(Msg::DpiLine {
                        line,
                        official: true,
                    });
                };
                match dpi::run_official_streaming(&cfg, &report_path, &on_line, cancel, pid) {
                    Ok(code) => {
                        let _ = tx.send(Msg::DpiOfficialDone { code, error: None });
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::DpiOfficialDone {
                            code: -1,
                            error: Some(e),
                        });
                    }
                }
            });
        }
    }

    pub(super) fn dpi_stop_run(&mut self) {
        if !self.dpi_running {
            return;
        }
        self.dpi_cancel.store(true, Ordering::SeqCst);
        self.dpi_stage = self.lv("Останавливается…", "Stopping…");
        self.push_dpi_log("[DPI] Stop requested.");
    }

    pub(super) fn dpi_begin_module_op(&mut self, label: String, stage: ProgressStage) {
        self.dpi_busy = true;
        self.dpi_busy_label = Some(label.clone());
        self.shared.dpi_op_busy.store(true, Ordering::SeqCst);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label;
        self.progress = Some(0.0);
        self.progress_view = 0.0;
        self.progress_stage = Some(stage);
        self.progress_indeterminate = true;
        self.busy_started = Some(Instant::now());
        self.progress_cancel = None;
    }

    pub(super) fn dpi_spawn_check_update(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Проверка обновлений DPI-детектора…",
            "Checking DPI detector updates…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::CheckUpdate),
        );
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = dpi::fetch_latest();
            let _ = tx.send(Msg::DpiCheckDone {
                result,
                manual: true,
            });
        });
    }

    pub(super) fn dpi_spawn_install(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Загрузка и установка официального модуля DPI-детектора…",
            "Downloading and installing the official DPI detector module…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::CheckUpdate),
        );
        let keep = self.settings.dpi_keep_backups;
        let tx = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress_cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::install_latest_with_progress(keep, &mut progress, &cancel)
                .map(|(info, backup)| (info.version, backup));
            let _ = tx.send(Msg::DpiInstallDone {
                result,
                auto: false,
            });
        });
    }

    pub(super) fn dpi_spawn_rollback(&mut self, path: PathBuf) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Откат версии официального модуля…",
            "Rolling back the official module…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::Rollback),
        );
        let keep = self.settings.dpi_keep_backups;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::rollback_to_backup_with_progress(&path, keep, &mut progress)
                .map(|i| i.version);
            let _ = tx.send(Msg::DpiRollbackDone(result));
        });
    }

    pub(super) fn dpi_spawn_remove(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Удаление официального модуля…",
            "Removing the official module…",
        );
        self.dpi_begin_module_op(label, ProgressStage::DpiModule(ModulePhase::Remove));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::remove_module_with_progress(&mut progress);
            let _ = tx.send(Msg::DpiRemoveDone(result));
        });
    }

    pub(super) fn dpi_spawn_integrity(&mut self) {
        if self.dpi_busy
            || self.dpi_running
            || self.busy
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
        {
            return;
        }
        let label = self.lv(
            "Проверка целостности официального модуля…",
            "Checking official module integrity…",
        );
        self.dpi_begin_module_op(
            label,
            ProgressStage::DpiModule(ModulePhase::Integrity),
        );
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut progress = |token: &'static str, frac: Option<f32>| {
                send_dpi_progress(&tx, token, frac);
            };
            let result = dpi::check_integrity_with_progress(&mut progress);
            let _ = tx.send(Msg::DpiIntegrityDone(result));
        });
    }

    pub(super) fn dpi_tg_status_text(&self, status: &str) -> String {
        match status {
            "ok" => self.lv("ОК", "OK"),
            "stalled" => self.lv("ЗАМЕДЛЕНИЕ + ОБРЫВ", "SLOW + DROP"),
            "slow" => self.lv("ЗАМЕДЛЕНИЕ", "SLOW"),
            "blocked" => self.lv("НЕДОСТУПНО", "BLOCKED"),
            _ => self.lv("ОШИБКА", "ERROR"),
        }
    }

    pub(super) fn dpi_tab(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;
        let running = self.dpi_running;
        let busy = self.dpi_busy
            || (self.busy && !self.dpi_running)
            || self.shared.dpi_op_busy.load(Ordering::SeqCst)
            || self.dpi_auto_ui_busy;
        let present = self.dpi_present;
        let engine = self.settings.dpi_engine.clone();
        let engine_native = engine == "native";
        let b_download = self.lv("Скачать и установить", "Download and install");

        self.nav_anchors.clear();
        self.nav_anchor(ui, "dpi_run");
        let t_desc = self.lv(
            "Проверяет блокировки DNS, доступность доменов по HTTP и TLS, обрывы TCP 16–20 KB, белые SNI и Telegram. Встроенный нативный движок работает сразу; официальный модуль Runnin4ik/dpi-detector можно скачать и использовать вместо него.",
            "Checks DNS blocking, domain availability over HTTP and TLS, TCP 16–20 KB drops, whitelist SNI and Telegram. The built-in native engine works out of the box; the official Runnin4ik/dpi-detector module can be downloaded and used instead.",
        );

        // Engine selection and checks share one top card, like Telegram proxy.
        let mut engine_new = engine.clone();
        let mut domains_open = self.dpi_domains_open;
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Проверка DPI", "DPI check"),
            );
            draw_muted(ui, &p, &t_desc);
            ui.add_space(10.0);
            let hint = self.lv(
                "Нативный движок работает внутри ZapretDeck, не требует загрузок и показывает результаты структурированными таблицами. Официальный модуль — отдельная программа Runnin4ik/dpi-detector (MIT), скачивается по вашему решению в %APPDATA%\\ZapretDeck\\dpidetector и показывает подробный вывод в журнале. Для официального модуля нужна Windows 10 1809 или новее. При переключении результаты прошлой проверки очищаются; во время выполнения операции переключение недоступно.",
                "The native engine runs inside ZapretDeck, needs no downloads and shows structured result tables. The official module is a separate Runnin4ik/dpi-detector program (MIT), downloaded on demand into %APPDATA%\\ZapretDeck\\dpidetector and shows detailed output in the log. The official module requires Windows 10 1809 or newer. Switching clears previous results; it is not available while an operation is running.",
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Движок", "Engine"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &hint) {
                    hint_popup = Some(hint.clone());
                }
            });
            ui.add_space(8.0);
            ui.add_enabled_ui(!running && !busy, |ui| {
                ui.horizontal(|ui| {
                    if draw_radio(
                        ui,
                        &p,
                        engine_new == "native",
                        &self.lv("Нативный движок (встроенный)", "Native engine (built-in)"),
                    ) {
                        engine_new = "native".into();
                    }
                    ui.add_space(18.0);
                    if draw_radio(
                        ui,
                        &p,
                        engine_new == "official",
                        &self.lv(
                            "Официальный модуль DPI-детектор",
                            "Official DPI detector module",
                        ),
                    ) {
                        engine_new = "official".into();
                    }
                });
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                if engine_new == "native" {
                    self.lv(
                        "Встроенные проверки на Rust: без загрузки и внешних файлов. Таймауты, IPv6, прокси и подробный вывод настраиваются ниже.",
                        "Built-in Rust checks: no downloads or external files. Timeouts, IPv6, proxy and verbose output are configured below.",
                    )
                } else {
                    self.lv(
                        "Официальный модуль Runnin4ik/dpi-detector — отдельный exe, скачивается в %APPDATA%\\ZapretDeck\\dpidetector. Его подробный вывод показывается в разделе «Журнал DPI-детектора».",
                        "The official Runnin4ik/dpi-detector module is a separate exe downloaded into %APPDATA%\\ZapretDeck\\dpidetector. Its detailed output is shown in “DPI detector log”.",
                    )
                },
            );
            if engine_new == "official" && !present {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.lv(
                        "Официальный модуль ещё не установлен. Скачайте и установите его, чтобы запускать проверки официальным модулем.",
                        "The official module is not installed yet. Download and install it to run checks with the official module.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
                ui.add_space(8.0);
                if draw_btn(ui, &p, &b_download, BtnKind::Normal, !busy && !running) {
                    action = Some(Action::DpiInstallLatest);
                }
            }
            if present {
                ui.add_space(8.0);
                if draw_btn(
                    ui,
                    &p,
                    &self.lv("Открыть официальный модуль", "Open official module"),
                    BtnKind::Normal,
                    true,
                ) {
                    action = Some(Action::DpiOpenModule);
                }
            }
            if running || busy {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.lv(
                        "Смена движка недоступна, пока выполняется проверка или операция.",
                        "Engine switching is unavailable while a check or operation is running.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            // Like the official Telegram client, the official DPI module's
            // controls and settings are unavailable until it is installed.
            let controls_available = dpi_controls_available(&engine_new, present);
            if controls_available {
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);
            let checks_hint = self.lv(
                "0 — сеть и система: внешние IP, системный DNS, запущенные обходы DPI/VPN.\n1 — доступность DNS: UDP/53, DoH, DoT и признаки подмены ответов.\n2 — домены: HTTP, TLS 1.2 и TLS 1.3; для своих доменов используется введённый список вместо встроенного.\n3 — TCP 16–20 KB: поиск обрывов соединения после передачи 16–20 KB данных.\n4 — белые SNI: подбор рабочих SNI для провайдеров с обнаруженными обрывами; может занять несколько минут.\n5 — Telegram: доступность дата-центров, скачивание (~31 MB) и загрузка (~10 MB); расходует трафик и может занять до минуты.",
                "0 — network and system: external IPs, system DNS, running DPI bypass/VPN tools.\n1 — DNS availability: UDP/53, DoH, DoT and signs of answer substitution.\n2 — domains: HTTP, TLS 1.2 and TLS 1.3; custom domains replace the built-in list.\n3 — TCP 16–20 KB: detects connection drops after 16–20 KB of data.\n4 — whitelist SNI: finds working SNI values for providers with detected drops; may take a few minutes.\n5 — Telegram: data-center reachability, download (~31 MB) and upload (~10 MB); uses traffic and may take up to a minute.",
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv("Что проверять", "What to check"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &checks_hint) {
                    hint_popup = Some(checks_hint.clone());
                }
            });
            ui.add_space(8.0);
            if self.status.winws {
                ui.add(
                    egui::Label::new(
                        RichText::new(self.lv(
                            "Сейчас запущен обход zapret (winws). Результаты проверки могут быть искажены — для точной диагностики остановите обход.",
                            "The zapret bypass (winws) is running. Check results may be distorted — stop the bypass for accurate diagnostics.",
                        ))
                        .size(TEXT_BODY)
                        .color(p.warning),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
            }
            let labels = [
                self.lv("0 — Сеть и система", "0 — Network and system"),
                self.lv(
                    "1 — Доступность DNS (UDP / DoH / DoT)",
                    "1 — DNS availability (UDP / DoH / DoT)",
                ),
                self.lv(
                    "2 — Доступность доменов (HTTP / TLS 1.2 / TLS 1.3)",
                    "2 — Domain availability (HTTP / TLS 1.2 / TLS 1.3)",
                ),
                self.lv("3 — Обрывы TCP 16–20 KB", "3 — TCP 16–20 KB drops"),
                self.lv("4 — Подбор белых SNI", "4 — Whitelist SNI selection"),
                self.lv(
                    "5 — Telegram (DC и скорость)",
                    "5 — Telegram (DCs and speed)",
                ),
            ];
            let cur_tests = self.settings.dpi_tests.clone();
            let mut tests = [false; 6];
            for (i, t) in tests.iter_mut().enumerate() {
                *t = cur_tests.contains(char::from_digit(i as u32, 10).unwrap_or('x'));
            }
            let mut tests_changed = false;
            for (i, label) in labels.iter().enumerate() {
                ui.horizontal(|ui| {
                    if draw_check(ui, &p, &mut tests[i], label) {
                        tests_changed = true;
                    }
                });
            }
            if tests_changed {
                let mut s = String::new();
                for (i, on) in tests.iter().enumerate() {
                    if *on {
                        s.push(char::from_digit(i as u32, 10).unwrap_or('0'));
                    }
                }
                self.settings.dpi_tests = s;
                self.save_settings();
            }
            if !tests.iter().any(|t| *t) {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(self.lv(
                        "Выберите хотя бы одну проверку.",
                        "Select at least one check.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            ui.add_space(8.0);
            draw_separator(ui, &p, 0.0, 8.0);
            let domain_count = dpi_native::parse_domain_list(&self.settings.dpi_domains).len();
            let domains_label = if domain_count > 0 {
                self.lv(
                    &format!("Свои домены (задан список: {domain_count})"),
                    &format!("Custom domains (list set: {domain_count})"),
                )
            } else {
                self.lv("Свои домены", "Custom domains")
            };
            if draw_toggle(ui, &p, &mut domains_open, &domains_label) {
                self.dpi_domains_open = domains_open;
            }
            if domains_open {
                ui.add_space(4.0);
                let resp = draw_text_area(
                    ui,
                    &p,
                    &mut self.settings.dpi_domains,
                    (ui.available_width() - 4.0).max(220.0),
                    3,
                    "discord.com\nyoutube.com",
                );
                if resp.lost_focus() {
                    self.save_settings();
                }
                ui.add_space(4.0);
                draw_muted(
                    ui,
                    &p,
                    if engine_native || self.settings.dpi_engine == "native" {
                        self.lv(
                            "По одному домену в строке. Свой список заменяет встроенный в проверке 2.",
                            "One domain per line. A custom list replaces the built-in one in check 2.",
                        )
                    } else {
                        self.lv(
                            "По одному домену в строке. Список передаётся официальному модулю; таймауты и IPv6 в этом режиме задаются его встроенной конфигурацией.",
                            "One domain per line. The list is passed to the official module; timeouts and IPv6 in this mode come from its built-in configuration.",
                        )
                    },
                );
            }
            ui.add_space(10.0);
            if self.settings.dpi_engine == "official" && !present {
                ui.add(
                    egui::Label::new(
                        RichText::new(self.lv(
                            "Официальный модуль не установлен — нажмите «Скачать и установить» в карточке «Движок» выше или выберите нативный движок.",
                            "The official module is not installed — press “Download and install” in the “Engine” card above or choose the native engine.",
                        ))
                        .size(TEXT_BODY)
                        .color(p.warning),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
            }
            let has_tests = self
                .settings
                .dpi_tests
                .chars()
                .any(|c| ('0'..='5').contains(&c));
            let engine_sel = self.settings.dpi_engine.as_str();
            let operation_busy = self.dpi_busy
                || (self.busy && !self.dpi_running)
                || (self.shared.dpi_op_busy.load(Ordering::SeqCst) && !self.dpi_running);
            let stopping = running && self.dpi_cancel.load(Ordering::SeqCst);
            let start_enabled = !operation_busy
                && !running
                && !(engine_sel == "official" && !present)
                && has_tests;
            let stop_enabled =
                running && !operation_busy && !self.dpi_busy && !stopping;
            let stop_label = if stopping {
                self.lv("Останавливается…", "Stopping…")
            } else {
                self.lv("Остановить проверку", "Stop check")
            };
            let w2 = ((ui.available_width() - 8.0) / 2.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Запустить проверку", "Run check"),
                    BtnKind::Primary,
                    w2,
                    start_enabled,
                ) {
                    action = Some(Action::DpiRun);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &stop_label,
                    BtnKind::Danger,
                    w2,
                    stop_enabled,
                ) {
                    action = Some(Action::DpiStop);
                }
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                &self.lv(
                    "Ход проверки и процент выполнения показываются в нижней строке состояния. Кнопка «Остановить» прерывает проверку; результаты сохраняются до следующего запуска или очистки.",
                    "Check progress and percentage are shown in the bottom status bar. “Stop” interrupts the check; results remain until the next run or until cleared.",
                ),
            );
            }
        });
        if engine_new != engine && !running && !busy {
            self.settings.dpi_engine = engine_new.clone();
            self.dpi_clear_displayed_result();
            self.save_settings();
            self.dpi_select_saved_or_latest_history();
            self.push_dpi_log(&format!(
                "[DPI] DPI detector engine switched: {engine} -> {engine_new}"
            ));
            self.notify(
                NoticeKind::Info,
                self.lv(
                    &format!(
                        "Движок DPI-детектора переключён: {}.",
                        if engine_new == "native" {
                            "нативный"
                        } else {
                            "официальный модуль"
                        }
                    ),
                    &format!(
                        "DPI detector engine switched: {}.",
                        if engine_new == "native" {
                            "native"
                        } else {
                            "official module"
                        }
                    ),
                ),
            );
        }
        if !domains_open && self.dpi_domains_open {
            self.dpi_domains_open = false;
        }

        let engine_code = self.dpi_engine_code();
        let engine_is_official = engine_code == "official";
        let has_current = if engine_is_official {
            self.dpi_official_code.is_some() || self.dpi_official_report.is_some()
        } else {
            self.dpi_report.is_some()
        };
        let has_history_for_engine = self
            .dpi_history
            .iter()
            .any(|e| e.engine == engine_code);
        let has_results = has_current || has_history_for_engine;
        if has_results {
            ui.add_space(12.0);
            let history_items: Vec<(String, String)> = self
                .dpi_history
                .iter()
                .filter(|e| e.engine == engine_code)
                .map(|e| (e.id.clone(), self.dpi_history_label(e)))
                .collect();
            let selected_id = self.dpi_selected_history.clone();
            let selected_label = history_items
                .iter()
                .find(|(id, _)| selected_id.as_deref() == Some(id.as_str()))
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| {
                    if has_current {
                        self.lv("Текущая проверка", "Current check")
                    } else {
                        self.lv("Выберите проверку", "Select a check")
                    }
                });
            let verdict = self.dpi_current_verdict();
            draw_card(ui, &p, |ui| {
                let clear_label = self.lv("Очистить результаты", "Clear results");
                let open_folder_label = self.lv("Открыть папку отчётов", "Open reports folder");
                ui.label(
                    RichText::new(self.lv("Результаты проверки", "Check results"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                if !history_items.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(self.lv("История проверок", "Check history"))
                                .size(TEXT_BODY)
                                .color(p.text_secondary),
                        );
                        ui.add_space(8.0);
                        let combo_w = (ui.available_width() - 4.0).clamp(220.0, 540.0);
                        let search_hint = self
                            .lv("Поиск по дате или движку", "Search by date or engine");
                        egui::ComboBox::from_id_salt("dpi_history_combo").app_style(&p)
                            .width(combo_w)
                            .height(280.0)
                            .selected_text(selected_label.clone())
                            .show_ui(ui, |ui| {
                                ui.set_min_width(combo_w);
                                draw_input(
                                    ui,
                                    &p,
                                    &mut self.dpi_history_filter,
                                    (combo_w - 16.0).max(140.0),
                                    &search_hint,
                                );
                                ui.add_space(4.0);
                                let query = self.dpi_history_filter.trim().to_lowercase();
                                let mut shown = false;
                                for (id, label) in &history_items {
                                    if !query.is_empty()
                                        && !label.to_lowercase().contains(&query)
                                    {
                                        continue;
                                    }
                                    shown = true;
                                    if ui
                                        .selectable_label(
                                            selected_id.as_deref() == Some(id.as_str()),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        action = Some(Action::DpiSelectHistory(id.clone()));
                                    }
                                }
                                if !shown {
                                    draw_muted(
                                        ui,
                                        &p,
                                        self.lv("Ничего не найдено.", "Nothing found."),
                                    );
                                }
                            });
                    });
                }
                ui.add_space(8.0);
                if let Some(meta) = self.dpi_report_header.clone() {
                    let engine_label = if meta.engine == "native" {
                        self.lv("нативный движок", "native engine")
                    } else {
                        self.lv("официальный модуль", "official module")
                    };
                    let duration_text = if meta.duration_s > 0.001 {
                        format!("{:.1} s", meta.duration_s)
                    } else {
                        "—".to_string()
                    };
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            &format!(
                                "Запуск: {} · Движок: {} · Проверки: {} · Длительность: {}",
                                meta.started, engine_label, meta.tests, duration_text
                            ),
                            &format!(
                                "Started: {} · Engine: {} · Checks: {} · Duration: {}",
                                meta.started, engine_label, meta.tests, duration_text
                            ),
                        ),
                    );
                    if let Some(path) = &meta.report_path {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{}: {}",
                                    self.lv("Отчёт", "Report"),
                                    path.display()
                                ))
                                .font(font_mono(TEXT_MONO_SMALL))
                                .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                    }
                }
                if !verdict.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(self.lv("Итог:", "Verdict:"))
                                .font(font_semi(TEXT_CARD))
                                .color(p.text_secondary),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(self.dpi_verdict_text(&verdict))
                                .font(font_semi(TEXT_SECTION))
                                .color(dpi_verdict_color(&p, &verdict)),
                        );
                    });
                }
                ui.add_space(10.0);
                draw_separator(ui, &p, 0.0, 10.0);
                let mut expanded = self.dpi_results_expanded;
                let mut legend_open = self.dpi_legend_open;
                let toggle_label = if expanded {
                    self.lv("Свернуть", "Collapse")
                } else {
                    self.lv("Показать все", "Show all")
                };
                let legend_label = self.lv("Легенда обозначений", "Legend of values");
                let wide_toolbar = ui.available_width() >= 640.0;
                let mut view_controls = |ui: &mut egui::Ui| {
                    if draw_button(
                        ui,
                        &p,
                        &toggle_label,
                        BtnKind::Normal,
                        None,
                        has_current,
                        BtnAlign::Center,
                    )
                    .clicked()
                    {
                        expanded = !expanded;
                    }
                    ui.add_space(10.0);
                    let _ = draw_toggle(ui, &p, &mut legend_open, &legend_label);
                };
                let mut service_controls = |ui: &mut egui::Ui| {
                    if draw_button(
                        ui,
                        &p,
                        &clear_label,
                        BtnKind::Normal,
                        None,
                        !running && !busy && has_current,
                        BtnAlign::Center,
                    )
                    .clicked()
                    {
                        action = Some(Action::DpiClearResults);
                    }
                    ui.add_space(8.0);
                    if draw_button(
                        ui,
                        &p,
                        &open_folder_label,
                        BtnKind::Normal,
                        None,
                        true,
                        BtnAlign::Center,
                    )
                    .clicked()
                    {
                        action = Some(Action::DpiOpenFolder);
                    }
                };
                if wide_toolbar {
                    ui.horizontal(|ui| {
                        view_controls(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            service_controls(ui);
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        view_controls(ui);
                    });
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        service_controls(ui);
                    });
                }
                if legend_open != self.dpi_legend_open {
                    self.dpi_legend_open = legend_open;
                }
                if legend_open {
                    ui.add_space(6.0);
                    dpi_legend_ui(
                        ui,
                        &p,
                        self.settings.lang == "ru",
                        engine_is_official,
                    );
                }
                ui.add_space(10.0);
                draw_separator(ui, &p, 0.0, 10.0);
                if has_current {
                    let drag = self.settings.drag_scroll_by_mouse;
                    dpi_results_panel(ui, &p, expanded, drag, |ui| {
                        self.dpi_result_blocks_ui(ui, &p, engine_is_official);
                    });
                    self.dpi_results_expanded = expanded;
                } else {
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Выберите проверку из истории или запустите новую.",
                            "Select a check from the history or run a new one.",
                        ),
                    );
                }
            });
        }

        // Parameters section.
        self.nav_anchor(ui, "dpi_settings");
        ui.add_space(16.0);
        draw_category(ui, &p, &self.lv("Настройки DPI-детектора", "DPI detector settings"));
        let engine_is_native = self.settings.dpi_engine == "native";
        // Same rule as the Telegram proxy page: while the official module is
        // selected but not installed, its settings stay hidden behind an
        // explanatory card. The native engine works without any downloads.
        let settings_available = dpi_controls_available(&self.settings.dpi_engine, present);
        if !settings_available {
            draw_card(ui, &p, |ui| {
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Настройки DPI-детектора недоступны, пока официальный модуль не установлен. Установите его в разделе «Официальный модуль» или выберите нативный движок.",
                        "DPI detector settings are unavailable until the official module is installed. Install it in the “Official module” section or choose the native engine.",
                    ),
                );
            });
        } else {
        let ct_parsed = self
            .dpi_connect_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let rt_parsed = self
            .dpi_read_timeout_edit
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let fields_dirty = self.dpi_concurrency_edit != self.settings.dpi_concurrency
            || self.dpi_proxy_edit.trim() != self.settings.dpi_proxy
            || (engine_is_native
                && (ct_parsed
                    .map(|v| (v - self.settings.dpi_connect_timeout).abs() > 0.001)
                    .unwrap_or(true)
                    || rt_parsed
                        .map(|v| (v - self.settings.dpi_read_timeout).abs() > 0.001)
                        .unwrap_or(true)));
        let mut ipv6 = self.settings.dpi_ipv6;
        let mut verbose = self.settings.dpi_verbose;
        let mut advanced_open = self.dpi_advanced_open;
        let mut save_clicked = false;
        let settings_error_text = self.dpi_settings_error.clone();
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &self.lv("Основные настройки", "Basic settings"));
            ui.add_enabled_ui(!running && !busy, |ui| {
            ui.add_space(8.0);
            let concurrency_label = self.lv("Параллельных запросов", "Concurrent requests");
            ui.horizontal(|ui| {
                combo_row(
                    ui,
                    &concurrency_label,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_concurrency").app_style(&p)
                            .width(90.0)
                            .selected_text(self.dpi_concurrency_edit.to_string())
                            .show_ui(ui, |ui| {
                                for preset in [1u32, 5, 20, 50, 100] {
                                    ui.selectable_value(
                                        &mut self.dpi_concurrency_edit,
                                        preset,
                                        preset.to_string(),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            if engine_is_native {
                ui.add_space(8.0);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(self.lv("Таймаут подключения, s", "Connect timeout, s"))
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut self.dpi_connect_timeout_edit, 70.0, "8");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(self.lv("Таймаут чтения, s", "Read timeout, s"))
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut self.dpi_read_timeout_edit, 70.0, "8");
                });
            }
            ui.add_space(10.0);
            let proxy_hint = self.lv(
                "Прокси используется для TCP/TLS-проверок (домены, TCP 16–20 KB, SNI, Telegram). DNS-проверки (UDP/DoH/DoT) всегда идут напрямую. Официальный модуль получает прокси для всех своих проверок. Поддерживаются http://, https:// и socks5://.",
                "The proxy is used for TCP/TLS checks (domains, TCP 16–20 KB, SNI, Telegram). DNS checks (UDP/DoH/DoT) always go directly. The official module receives the proxy for all of its checks. Supported schemes: http://, https:// and socks5://.",
            );
            centered_row(ui, 34.0, |ui| {
                ui.label(
                    RichText::new(self.lv("Прокси (SOCKS5 / HTTP)", "Proxy (SOCKS5 / HTTP)"))
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(4.0);
                if draw_hint(ui, &p, &proxy_hint) {
                    hint_popup = Some(proxy_hint.clone());
                }
                ui.add_space(8.0);
                draw_input(
                    ui,
                    &p,
                    &mut self.dpi_proxy_edit,
                    270.0,
                    "socks5://127.0.0.1:1080",
                );
            });
            ui.add_space(4.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Пусто — подключаться напрямую. Поля этого блока сохраняются кнопкой или автоматически при запуске проверки.",
                    "Empty — connect directly. This block is saved by the button or automatically when a check starts.",
                ),
            );
            ui.add_space(12.0);
            let w_full = (ui.available_width() - 2.0).max(120.0);
            if draw_btn_w(
                ui,
                &p,
                &self.lv("Сохранить настройки", "Save settings"),
                BtnKind::Primary,
                w_full,
                !running && !busy,
            ) {
                save_clicked = true;
            }
            });
            if fields_dirty {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(self.lv(
                        "Есть несохранённые изменения.",
                        "There are unsaved changes.",
                    ))
                    .size(TEXT_MUTED)
                    .color(p.warning),
                );
            }
            if let Some(err) = &settings_error_text {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(err.as_str())
                            .size(TEXT_MUTED)
                            .color(p.error),
                    )
                    .wrap(),
                );
            }
        });
        if save_clicked {
            let _ = self.dpi_apply_settings_form(true);
        }
        ui.add_space(10.0);
        draw_card(ui, &p, |ui| {
            ui.add_enabled_ui(!running && !busy, |ui| {
            let adv_label = self.lv("Дополнительные настройки", "Advanced settings");
            if draw_toggle(ui, &p, &mut advanced_open, &adv_label) {
                self.dpi_advanced_open = advanced_open;
            }
            if advanced_open {
                ui.add_space(8.0);
                draw_separator(ui, &p, 0.0, 8.0);
                ui.horizontal(|ui| {
                    if engine_is_native {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut ipv6,
                            &self.lv("Использовать IPv6", "Use IPv6"),
                        );
                        ui.add_space(16.0);
                    }
                    let _ = draw_toggle(
                        ui,
                        &p,
                        &mut verbose,
                        &self.lv("Подробный вывод", "Verbose output"),
                    );
                });
                ui.add_space(6.0);
                draw_muted(
                    ui,
                    &p,
                    if engine_is_native {
                        self.lv(
                            "Тумблеры применяются сразу. При включённом подробном выводе в журнал пишутся дополнительные события проверок.",
                            "Toggles apply immediately. With verbose output enabled, additional check events are written to the log.",
                        )
                    } else {
                        self.lv(
                            "Тумблеры применяются сразу. В режиме официального модуля таймауты и IPv6 задаются его встроенной конфигурацией; из этого раздела модулю передаются ограничение параллельных запросов, прокси и подробный вывод.",
                            "Toggles apply immediately. In official module mode, timeouts and IPv6 come from its built-in configuration; concurrency, proxy and verbose output are passed from this section.",
                        )
                    },
                );
            }
            });
        });
        if advanced_open != self.dpi_advanced_open {
            self.dpi_advanced_open = advanced_open;
        }
        if !running && !busy {
            if engine_is_native && ipv6 != self.settings.dpi_ipv6 {
                self.settings.dpi_ipv6 = ipv6;
                self.save_settings();
            }
            if verbose != self.settings.dpi_verbose {
                self.settings.dpi_verbose = verbose;
                self.save_settings();
            }
        }
        }

        // Log section.
        self.nav_anchor(ui, "dpi_log");
        ui.add_space(16.0);
        draw_category(ui, &p, &self.lv("Журнал DPI-детектора", "DPI detector log"));
        let mut dpi_log_expanded = self.dpi_log_expanded;
        let mut dpi_log_limit = self.settings.dpi_log_display_lines.clamp(100, 4000);
        let mut dpi_log_legend_open = self.dpi_log_legend_open;
        draw_card(ui, &p, |ui| {
            let b_expand = self.lv("Развернуть", "Expand");
            let b_collapse = self.lv("Свернуть", "Collapse");
            let mut log_to_file = self.settings.dpi_log_to_file;
            let t_log_to_file = self.lv(
                "Сохранять журнал DPI-детектора на диск",
                "Save DPI detector log to disk",
            );
            let log_hint = self.lv(
                "Журнал хранит ход проверки и подробный вывод официального модуля. При включённой записи на диск ведутся два файла: logs\\dpi.log (нативный движок и менеджер) и logs\\dpi-official.log (подробный вывод официального модуля); каждый ротируется до 3 файлов по 2 MB. Отчёты и история управляются в карточке «Отчёты DPI-детектора» ниже; очистка журнала не удаляет отчёты и историю.",
                "The log stores check progress and detailed output of the official module. When disk logging is enabled, two files are kept: logs\\dpi.log (native engine and manager) and logs\\dpi-official.log (official module detailed output); each rotates up to 3 files of 2 MB. Reports and history are managed in the “DPI detector reports” card below; clearing the log does not delete reports or history.",
            );
            ui.horizontal(|ui| {
                let _ = draw_toggle(ui, &p, &mut log_to_file, &t_log_to_file);
                ui.add_space(4.0);
                if draw_hint(ui, &p, &log_hint) {
                    hint_popup = Some(log_hint.clone());
                }
            });
            if log_to_file != self.settings.dpi_log_to_file {
                self.settings.dpi_log_to_file = log_to_file;
                self.save_settings();
                self.notify_toggle(&t_log_to_file, log_to_file);
            }
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                if self.settings.dpi_log_to_file {
                    self.lv(
                        "Файлы: %APPDATA%\\ZapretDeck\\logs\\dpi.log и dpi-official.log — до 3 файлов по 2 MB каждый. Новые записи сохраняются автоматически.",
                        "Files: %APPDATA%\\ZapretDeck\\logs\\dpi.log and dpi-official.log — up to 3 files of 2 MB each. New entries are saved automatically.",
                    )
                } else {
                    self.lv(
                        "Новые записи не сохраняются на диск; журналы хранятся в памяти до закрытия приложения. Ранее сохранённые файлы остаются до нажатия «Очистить».",
                        "New entries are not saved to disk; the logs are kept in memory until the app closes. Previously saved files remain until you press “Clear”.",
                    )
                },
            );
            if !dpi_log_expanded {
                ui.add_space(10.0);
                if draw_log_toggle_button(ui, &p, &b_expand) {
                    dpi_log_expanded = true;
                }
                return;
            }
            let source_official = self.settings.dpi_engine == "official";
            ui.add_space(10.0);
            draw_separator(ui, &p, 0.0, 10.0);
            if source_official {
                ui.add_space(2.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Подробный вывод официального модуля за последний запуск (logs\\dpi-official.log). Если файл журнала отсутствует, ниже показывается текст последнего сохранённого отчёта.",
                        "Detailed output of the official module from the last run (logs\\dpi-official.log). If the log file is missing, the text of the latest saved report is shown below.",
                    ),
                );
                ui.add_space(8.0);
            }
            let lines_label = self.lv("Показывать строк", "Lines shown");
            ui.horizontal(|ui| {
                combo_row(
                    ui,
                    &lines_label,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_log_display_lines").app_style(&p)
                            .width(120.0)
                            .selected_text(dpi_log_limit.to_string())
                            .show_ui(ui, |ui| {
                                for preset in [500u32, 1500, 4000] {
                                    ui.selectable_value(
                                        &mut dpi_log_limit,
                                        preset,
                                        preset.to_string(),
                                    );
                                }
                            })
                            .response
                    },
                );
            });
            ui.add_space(8.0);
            let has_logs = !self.dpi_log.is_empty()
                || !self.dpi_official_log.is_empty()
                || core::dpi_log_files_exist();
            let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть папку", "Open folder"),
                    BtnKind::Normal,
                    w,
                    true,
                ) {
                    action = Some(Action::OpenLogsFolder);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Очистить", "Clear"),
                    BtnKind::Normal,
                    w,
                    !running && !busy && has_logs,
                ) {
                    action = Some(Action::DpiClearLog);
                }
            });
            ui.add_space(6.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Кнопка «Очистить» очищает оба журнала и файлы logs\\dpi.log и logs\\dpi-official.log; отчёты и история не затрагиваются.",
                    "“Clear” removes both logs and the files logs\\dpi.log and logs\\dpi-official.log; reports and history are not affected.",
                ),
            );
            ui.add_space(10.0);
            let t_legend = self.lv("Легенда журнала", "Log legend");
            let _ = draw_toggle(ui, &p, &mut dpi_log_legend_open, &t_legend);
            if dpi_log_legend_open {
                ui.add_space(6.0);
                log_legend_ui(
                    ui,
                    &p,
                    self.settings.lang == "ru",
                    LogLegendKind::Dpi,
                );
            }
            ui.add_space(10.0);
            let fallback_data: Option<(PathBuf, String)> =
                if source_official && self.dpi_official_log.is_empty() {
                    self.dpi_latest_official_report_path().and_then(|path| {
                        std::fs::read_to_string(&path)
                            .ok()
                            .map(|text| (path, text))
                    })
                } else {
                    None
                };
            if let Some((path, _)) = &fallback_data {
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        &format!(
                            "Журнал за текущую сессию пуст. Показан последний сохранённый отчёт: {}",
                            path.display()
                        ),
                        &format!(
                            "The current-session log is empty. Showing the latest saved report: {}",
                            path.display()
                        ),
                    ),
                );
                ui.add_space(4.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть последний отчёт", "Open last report"),
                    BtnKind::Normal,
                    w_full,
                    true,
                ) {
                    action = Some(Action::DpiOpenLastReport);
                }
                ui.add_space(8.0);
            }
            let empty_text = if source_official {
                if fallback_data.is_some() {
                    String::new()
                } else {
                    self.lv(
                        "Официальный модуль ещё не запускался.",
                        "The official module has not been run yet.",
                    )
                }
            } else {
                self.lv("Журнал пуст.", "The log is empty.")
            };
            let drag = self.settings.drag_scroll_by_mouse;
            let display_limit = dpi_log_limit.clamp(100, 4000) as usize;
            let ru_log = self.settings.lang == "ru";
            if let Some((_, text)) = &fallback_data {
                let total_lines = text.lines().count();
                if total_lines > display_limit {
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            &format!(
                                "Показаны последние {} из {} строк отчёта.",
                                display_limit, total_lines
                            ),
                            &format!(
                                "Showing the last {} of {} report lines.",
                                display_limit, total_lines
                            ),
                        ),
                    );
                    ui.add_space(4.0);
                }
            }
            const LOG_VIEW_H: f32 = 360.0;
            egui::Frame::none()
                .fill(p.console_bg)
                .stroke(Stroke::new(1.0_f32, p.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::same(8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(LOG_VIEW_H);
                    let log_origin = ui.cursor().min;
                    let log_w = ui.available_width();
                    let zone_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            log_origin.x + log_w - RESULTS_SCROLL_ZONE_W,
                            log_origin.y,
                        ),
                        egui::vec2(RESULTS_SCROLL_ZONE_W, LOG_VIEW_H),
                    );
                    let pointer_in_zone =
                        ui.ctx().pointer_latest_pos().map_or(false, |pos| {
                            zone_rect.contains(pos) && ui.clip_rect().contains(pos)
                        });
                    let held_scroll = if pointer_in_zone {
                        None
                    } else {
                        Some(
                            ui.ctx()
                                .input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta)),
                        )
                    };
                    let base_style = ui.style().clone();
                    let content_w = (log_w - RESULTS_SCROLL_COL_W).max(1.0);
                    let max_w = (content_w - 4.0).max(120.0);
                    let fallback_text = fallback_data
                        .as_ref()
                        .map(|(_, text)| text.as_str());
                    self.ensure_dpi_log_cache(
                        ui,
                        source_official,
                        fallback_text,
                        display_limit,
                        ru_log,
                        &p,
                        content_w,
                    );
                    let offsets = self.dpi_log_vcache.offsets.clone();
                    let row_entries = self.dpi_log_vcache.row_entries.clone();
                    let day_marks = self.dpi_log_vcache.day_marks.clone();
                    let total_h = self.dpi_log_vcache.total_h;
                    let n = self.dpi_log_vcache.row_count();
                    let entries: &[String] = if source_official {
                        &self.dpi_official_log
                    } else {
                        &self.dpi_log
                    };
                    let scroll_id = if source_official {
                        "dpi_official_log_scroll"
                    } else {
                        "dpi_manager_log_scroll"
                    };
                    let log_scroll = ui
                        .scope(|ui| {
                            style_floating_scroll(ui, &p);
                            egui::ScrollArea::vertical()
                                .drag_to_scroll(drag)
                                .id_salt(scroll_id)
                                .max_height(LOG_VIEW_H)
                                .min_scrolled_height(LOG_VIEW_H)
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .show_viewport(ui, |ui, viewport| {
                                    ui.set_style(base_style.clone());
                                    ui.set_max_width(content_w);
                                    if n == 0 {
                                        draw_muted(ui, &p, &empty_text);
                                        return;
                                    }
                                    let (first, last) = virtual_log_range(
                                        &offsets,
                                        viewport.min.y,
                                        viewport.max.y,
                                    );
                                    if first >= last {
                                        ui.add_space(total_h);
                                    } else {
                                        if first > 0 {
                                            ui.add_space(offsets[first]);
                                        }
                                        let fallback_lines: Vec<&str> = fallback_text
                                            .map(|text| text.lines().collect())
                                            .unwrap_or_default();
                                        let entry_start = entries
                                            .len()
                                            .saturating_sub(display_limit);
                                        let line_start = fallback_lines
                                            .len()
                                            .saturating_sub(display_limit);
                                        for i in first..last {
                                            let Some(&rel) = row_entries.get(i) else {
                                                continue;
                                            };
                                            let line: Option<&str> = if fallback_text.is_some() {
                                                fallback_lines
                                                    .get(line_start + rel as usize)
                                                    .copied()
                                            } else {
                                                entries
                                                    .get(entry_start + rel as usize)
                                                    .map(|s| s.as_str())
                                            };
                                            if let Some(line) = line {
                                                let color = dpi_error_line_color(&p, line);
                                                let job = simple_log_job(line, color, max_w);
                                                paint_log_row(
                                                    ui,
                                                    job,
                                                    p.console_text,
                                                );
                                            }
                                        }
                                        if last < n {
                                            ui.add_space(
                                                (total_h - offsets[last]).max(0.0),
                                            );
                                        }
                                    }
                                })
                        })
                        .inner;
                    if let Some(delta) = held_scroll {
                        ui.ctx().input_mut(|i| i.smooth_scroll_delta = delta);
                    }
                    let scrollable =
                        log_scroll.content_size.y > log_scroll.inner_rect.height() + 1.0;
                    if scrollable && !day_marks.is_empty() {
                        let content_rect = log_scroll.inner_rect;
                        let visible_track = egui::Rect::from_min_max(
                            egui::pos2(content_rect.right() - RESULTS_SCROLL_ZONE_W, content_rect.top()),
                            egui::pos2(content_rect.right(), content_rect.bottom()),
                        )
                        .intersect(ui.clip_rect());
                        if visible_track.is_positive() {
                            let (x0, x1) = floating_bar_x(content_rect.right());
                            let painter = ui.painter();
                            let mut hover_marks: Vec<(egui::Rect, &str)> = Vec::new();
                            for mark in &day_marks {
                                let yy = content_rect.top()
                                    + (mark.0 / log_scroll.content_size.y)
                                        * content_rect.height();
                                painter.rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(x0, yy - 1.0),
                                        egui::pos2(x1, yy + 1.0),
                                    ),
                                    1.0,
                                    p.accent.gamma_multiply(0.85),
                                );
                                let hit = egui::Rect::from_min_max(
                                    egui::pos2(content_rect.right() - 14.0, yy - 5.0),
                                    egui::pos2(content_rect.right(), yy + 5.0),
                                )
                                .intersect(ui.clip_rect());
                                hover_marks.push((hit, mark.1.as_str()));
                            }
                            show_marks_tooltip(ui, &hover_marks, "dpi_log_day_mark");
                        }
                    }
                });
            ui.add_space(10.0);
            if draw_log_toggle_button(ui, &p, &b_collapse) {
                dpi_log_expanded = false;
            }
        });
        if dpi_log_expanded != self.dpi_log_expanded {
            self.dpi_log_expanded = dpi_log_expanded;
        }
        if dpi_log_legend_open != self.dpi_log_legend_open {
            self.dpi_log_legend_open = dpi_log_legend_open;
        }
        if dpi_log_limit != self.settings.dpi_log_display_lines {
            self.settings.dpi_log_display_lines = dpi_log_limit;
            self.save_settings();
        }

        let ru = self.settings.lang == "ru";
        let mut reports_autoclean = self.settings.dpi_reports_autoclean;
        let mut reports_keep_count = self.settings.dpi_reports_keep_count;
        let mut reports_keep_days = self.settings.dpi_reports_keep_days;
        let reports_count = self.dpi_reports_count;
        let reports_bytes = self.dpi_reports_bytes;
        let history_count = self.dpi_history.len();
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            draw_card_title(
                ui,
                &p,
                &self.lv("Отчёты DPI-детектора", "DPI detector reports"),
            );
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Текстовые отчёты сохраняются в reports, структурированная история проверок — в history. Автоочистка удаляет самые старые файлы сверх лимита и файлы старше выбранного срока. Ручная очистка удаляет отчёты и историю проверок; журнал DPI-детектора не затрагивается.",
                    "Text reports are saved in reports, structured check history in history. Auto-cleanup removes the oldest files beyond the limit and files older than the chosen age. Manual cleanup removes reports and check history; the DPI detector log is not affected.",
                ),
            );
            ui.add_space(6.0);
            let size_txt = dpi_native::format_size(reports_bytes);
            draw_muted(
                ui,
                &p,
                self.lv(
                    &format!(
                        "Папка: %APPDATA%\\ZapretDeck\\dpidetector\\reports · Файлов отчётов: {reports_count} · История проверок: {history_count} · Размер: {size_txt}"
                    ),
                    &format!(
                        "Folder: %APPDATA%\\ZapretDeck\\dpidetector\\reports · Report files: {reports_count} · Check history: {history_count} · Size: {size_txt}"
                    ),
                ),
            );
            ui.add_space(8.0);
            draw_separator(ui, &p, 0.0, 8.0);
            let t_auto = self.lv(
                "Автоматически очищать старые отчёты и историю",
                "Automatically clean up old reports and history",
            );
            ui.horizontal(|ui| {
                let _ = draw_toggle(ui, &p, &mut reports_autoclean, &t_auto);
            });
            ui.add_space(6.0);
            let keep_count_label = |v: u32| -> String {
                if v == 0 {
                    if ru {
                        "Не ограничивать".to_string()
                    } else {
                        "Unlimited".to_string()
                    }
                } else {
                    v.to_string()
                }
            };
            let keep_days_label = |v: u32| -> String {
                if v == 0 {
                    if ru {
                        "Никогда".to_string()
                    } else {
                        "Never".to_string()
                    }
                } else if ru {
                    format!("{v} дн.")
                } else {
                    format!("{v} days")
                }
            };
            ui.add_enabled_ui(reports_autoclean, |ui| {
                let keep_count_lbl = self.lv("Хранить отчётов", "Reports to keep");
                let keep_days_lbl = self.lv("Удалять старше", "Delete older than");
                // Two dropdowns in one row: each label+combo pair sits in its
                // own top-anchored cell so both boxes share the same baseline.
                let row = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 36.0),
                    egui::Sense::hover(),
                ).0;
                let count_resp = combo_row_at(
                    ui,
                    row.min,
                    &keep_count_lbl,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_reports_keep_count")
                            .app_style(&p)
                            .width(150.0)
                            .selected_text(keep_count_label(reports_keep_count))
                            .show_ui(ui, |ui| {
                                for preset in [5u32, 10, 20, 50, 0] {
                                    ui.selectable_value(
                                        &mut reports_keep_count,
                                        preset,
                                        keep_count_label(preset),
                                    );
                                }
                            })
                            .response
                    },
                );
                combo_row_at(
                    ui,
                    egui::pos2(count_resp.rect.right() + 16.0, row.top()),
                    &keep_days_lbl,
                    font_reg(TEXT_BODY),
                    p.text_secondary,
                    10.0,
                    |ui| {
                        egui::ComboBox::from_id_salt("dpi_reports_keep_days")
                            .app_style(&p)
                            .width(130.0)
                            .selected_text(keep_days_label(reports_keep_days))
                            .show_ui(ui, |ui| {
                                for preset in [7u32, 14, 30, 90, 0] {
                                    ui.selectable_value(
                                        &mut reports_keep_days,
                                        preset,
                                        keep_days_label(preset),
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
                if reports_autoclean {
                    self.lv(
                        "Автоочистка применяется при запуске, после каждой проверки и сразу при изменении лимитов.",
                        "Auto-cleanup runs at startup, after every check and immediately when limits change.",
                    )
                } else {
                    self.lv(
                        "Автоочистка выключена: сохранённые отчёты и история остаются до ручной очистки.",
                        "Auto-cleanup is off: saved reports and history remain until manual cleanup.",
                    )
                },
            );
            ui.add_space(10.0);
            let w = ((ui.available_width() - 8.0) / 2.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть папку отчётов", "Open reports folder"),
                    BtnKind::Normal,
                    w,
                    true,
                ) {
                    action = Some(Action::DpiOpenFolder);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Очистить отчёты и историю", "Clear reports and history"),
                    BtnKind::Danger,
                    w,
                    !running && !busy,
                ) {
                    action = Some(Action::DpiClearReports);
                }
            });
        });
        if reports_autoclean != self.settings.dpi_reports_autoclean
            || reports_keep_count != self.settings.dpi_reports_keep_count
            || reports_keep_days != self.settings.dpi_reports_keep_days
        {
            self.settings.dpi_reports_autoclean = reports_autoclean;
            self.settings.dpi_reports_keep_count = reports_keep_count;
            self.settings.dpi_reports_keep_days = reports_keep_days;
            self.save_settings();
            if self.settings.dpi_reports_autoclean {
                self.dpi_autoclean_storage();
            }
            self.notify_quiet(
                NoticeKind::Info,
                self.lv(
                    "Настройки очистки отчётов DPI-детектора сохранены.",
                    "DPI detector report cleanup settings saved.",
                ),
            );
        }

        if self.settings.dpi_engine != "native" || present {
            let mut dpi_update_mode = self.settings.dpi_update_mode.clone();
            let mut dpi_update_hours = self.settings.dpi_update_hours.max(1);
            let mut dpi_update_startup = self.settings.dpi_update_on_startup;
            let mut dpi_keep_backups = self.settings.dpi_keep_backups.clamp(1, 10);
            let dpi_next_preview = if dpi_update_mode != "off" {
                let t = *self.shared.next_dpi_check.lock().unwrap();
                let left = t.saturating_duration_since(Instant::now());
                format!(
                    "{:02}:{:02}:{:02}",
                    left.as_secs() / 3600,
                    (left.as_secs() % 3600) / 60,
                    left.as_secs() % 60
                )
            } else {
                self.lv("не запланирована", "not scheduled").to_string()
            };
            let dpi_update_status_text = match dpi_update_mode.as_str() {
                "auto" => self.lv(
                    &format!(
                        "Автообновление официального модуля включено. Следующая проверка: {dpi_next_preview}"
                    ),
                    &format!(
                        "Official module auto-update is on. Next check: {dpi_next_preview}"
                    ),
                ),
                "notify" => self.lv(
                    &format!(
                        "Проверка обновлений официального модуля включена (только уведомления). Следующая проверка: {dpi_next_preview}"
                    ),
                    &format!(
                        "Official module update checks are on (notify only). Next check: {dpi_next_preview}"
                    ),
                ),
                _ => self.lv(
                    "Автообновление официального модуля выключено.",
                    "Official module auto-update is off.",
                ),
            };
            self.nav_anchor(ui, "dpi_module");
            ui.add_space(16.0);
            draw_category(ui, &p, &self.lv("Официальный модуль", "Official module"));
            if self.settings.dpi_engine == "native" && present {
                let mut official_open = self.dpi_official_open;
                draw_card(ui, &p, |ui| {
                    draw_card_title(
                        ui,
                        &p,
                        &self.lv(
                            "Официальный модуль DPI-детектор",
                            "Official DPI detector module",
                        ),
                    );
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Модуль установлен, но сейчас используется нативный движок. Управление модулем (обновления, целостность, откат, удаление) скрыто.",
                            "The module is installed, but the native engine is currently used. Module management (updates, integrity, rollback, removal) is hidden.",
                        ),
                    );
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &dpi_update_status_text);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut official_open,
                            &self.lv(
                                "Показать управление официальным модулем",
                                "Show official module management",
                            ),
                        );
                    });
                });
                if official_open != self.dpi_official_open {
                    self.dpi_official_open = official_open;
                }
            }
            let official_visible = self.settings.dpi_engine != "native" || self.dpi_official_open;
            if official_visible {
        let module_hint = self.lv(
            "Официальный консольный модуль Runnin4ik/dpi-detector распространяется по лицензии MIT. ZapretDeck скачивает его с GitHub, проверяет SHA-256 и хранит отдельно в %APPDATA%\\ZapretDeck\\dpidetector. Права администратора и установка драйверов не требуются. Для запуска нужна Windows 10 1809 или новее.",
            "The official Runnin4ik/dpi-detector console module is distributed under the MIT license. ZapretDeck downloads it from GitHub, verifies SHA-256 and stores it separately in %APPDATA%\\ZapretDeck\\dpidetector. No administrator rights or drivers are needed. Windows 10 1809 or newer is required to run it.",
        );
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.lv(
                        "Runnin4ik/dpi-detector (MIT)",
                        "Runnin4ik/dpi-detector (MIT)",
                    ))
                    .font(font_semi(TEXT_CARD))
                    .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &module_hint) {
                    hint_popup = Some(module_hint.clone());
                }
            });
            ui.add_space(8.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Официальный консольный модуль DPI Detector. ZapretDeck скачивает его с GitHub, проверяет SHA-256 и хранит отдельно от файлов zapret. Для запуска требуется Windows 10 1809 или новее; права администратора и драйверы не нужны.",
                    "The official DPI Detector console module. ZapretDeck downloads it from GitHub, verifies SHA-256 and stores it separately from zapret files. Windows 10 1809 or newer is required to run it; no administrator rights or drivers are needed.",
                ),
            );
            ui.add_space(10.0);
            if let Some(info) = &self.dpi_installed {
                ui.label(
                    RichText::new(format!(
                        "{}: v{} ({})",
                        self.lv("Установлена версия", "Installed version"),
                        info.version,
                        info.installed_at
                    ))
                    .size(TEXT_BODY)
                    .color(p.text),
                );
                if self.settings.dpi_engine == "native" {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(self.lv(
                            "Модуль установлен, но сейчас используется нативный движок.",
                            "The module is installed, but the native engine is currently used.",
                        ))
                        .size(TEXT_BODY)
                        .color(p.accent),
                    );
                }
                if !info.sha256.is_empty() {
                    let short: String = info.sha256.chars().take(16).collect();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("SHA-256: {short}…"))
                            .font(font_mono(TEXT_MONO_SMALL))
                            .color(p.text_secondary),
                    )
                    .on_hover_text(&info.sha256);
                }
                if let Some(integ) = &self.dpi_integrity {
                    ui.add_space(4.0);
                    if integ.ok {
                        ui.label(
                            RichText::new(self.lv(
                                "Целостность файла: OK.",
                                "File integrity: OK.",
                            ))
                            .size(TEXT_MUTED)
                            .color(p.success),
                        );
                    } else {
                        ui.label(
                            RichText::new(self.lv(
                                "Целостность файла нарушена — рекомендуется переустановка.",
                                "File integrity mismatch — reinstallation recommended.",
                            ))
                            .size(TEXT_MUTED)
                            .color(p.error),
                        );
                        draw_muted(
                            ui,
                            &p,
                            &format!("expected: {}\nactual: {}", integ.expected, integ.actual),
                        );
                    }
                    if !integ.checked_at.is_empty() {
                        draw_muted(
                            ui,
                            &p,
                            self.lv(
                                &format!("Проверено: {}", integ.checked_at),
                                &format!("Checked: {}", integ.checked_at),
                            ),
                        );
                    }
                }
            } else {
                ui.label(
                    RichText::new(self.lv(
                        "Официальный модуль не установлен.",
                        "The official module is not installed.",
                    ))
                    .size(TEXT_BODY)
                    .color(p.text_secondary),
                );
            }
            if let Some(rel) = &self.dpi_remote {
                ui.add_space(6.0);
                let has_update = self
                    .dpi_installed
                    .as_ref()
                    .map(|i| dpi::is_newer(&i.version, &rel.version))
                    .unwrap_or(true);
                let line = if has_update {
                    self.lv(
                        &format!("Доступна версия {} (Windows 10/11 x64).", rel.version),
                        &format!("Version {} is available (Windows 10/11 x64).", rel.version),
                    )
                } else {
                    self.lv(
                        &format!(
                            "Последняя версия: {} — обновление не требуется.",
                            rel.version
                        ),
                        &format!("Latest version: {} — no update needed.", rel.version),
                    )
                };
                ui.label(RichText::new(line).size(TEXT_MUTED).color(p.accent));
                if rel.size > 0 {
                    draw_muted(
                        ui,
                        &p,
                        &self.lv(
                            &format!(
                                "Размер загрузки: {:.1} MB.",
                                rel.size as f64 / 1048576.0
                            ),
                            &format!(
                                "Download size: {:.1} MB.",
                                rel.size as f64 / 1048576.0
                            ),
                        ),
                    );
                }
            }
            if let Some(err) = &self.dpi_remote_error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.dpi_error_text(err))
                        .size(TEXT_MUTED)
                        .color(p.warning),
                );
            }
            ui.add_space(10.0);
            let w = ((ui.available_width() - 8.0) / 2.0).max(110.0);
            let disabled = busy || running;
            if !present {
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if self.settings.dpi_engine == "native" {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_download,
                        BtnKind::Primary,
                        w_full,
                        !disabled,
                    ) {
                        action = Some(Action::DpiInstallLatest);
                    }
                    ui.add_space(8.0);
                } else {
                    draw_muted(
                        ui,
                        &p,
                        self.lv(
                            "Кнопка «Скачать и установить» находится в карточке «Движок» выше.",
                            "The “Download and install” button is in the “Engine” card above.",
                        ),
                    );
                    ui.add_space(8.0);
                }
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Открыть GitHub", "Open GitHub"),
                    BtnKind::Normal,
                    w_full,
                    true,
                ) {
                    action = Some(Action::DpiOpenRepo);
                }
            } else {
                let remote_newer = self
                    .dpi_remote
                    .as_ref()
                    .map(|rel| {
                        self.dpi_installed
                            .as_ref()
                            .map(|i| dpi::is_newer(&i.version, &rel.version))
                            .unwrap_or(true)
                    })
                    .unwrap_or(false);
                if remote_newer {
                    if let Some(rel) = &self.dpi_remote {
                        let label = self.lv(
                            &format!("Обновить до v{}", rel.version),
                            &format!("Update to v{}", rel.version),
                        );
                        let w_full = (ui.available_width() - 2.0).max(120.0);
                        if draw_btn_w(ui, &p, &label, BtnKind::Primary, w_full, !disabled) {
                            action = Some(Action::DpiInstallLatest);
                        }
                        ui.add_space(8.0);
                    }
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Проверить обновления", "Check for updates"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        action = Some(Action::DpiCheckUpdate);
                    }
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Проверить целостность", "Check integrity"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        action = Some(Action::DpiCheckIntegrity);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Переустановить", "Reinstall"),
                        BtnKind::Normal,
                        w,
                        !disabled,
                    ) {
                        action = Some(Action::DpiInstallLatest);
                    }
                    if draw_btn_w(
                        ui,
                        &p,
                        &self.lv("Открыть GitHub", "Open GitHub"),
                        BtnKind::Normal,
                        w,
                        true,
                    ) {
                        action = Some(Action::DpiOpenRepo);
                    }
                });
            }
            if present && !self.dpi_backups.is_empty() {
                ui.add_space(10.0);
                draw_separator(ui, &p, 0.0, 10.0);
                ui.label(
                    RichText::new(self.lv("Резервные копии", "Backup copies"))
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);
                let mut sel = self.dpi_restore_selected.clone();
                if !self
                    .dpi_backups
                    .iter()
                    .any(|b| sel.as_ref() == Some(&b.path))
                {
                    sel = self.dpi_backups.first().map(|b| b.path.clone());
                }
                for backup in self.dpi_backups.clone() {
                    ui.horizontal(|ui| {
                        let label = format!(
                            "v{} — {} · {}",
                            backup.version,
                            backup.saved_at,
                            dpi_native::format_size(backup.size)
                        );
                        if draw_radio(ui, &p, sel.as_ref() == Some(&backup.path), &label) {
                            sel = Some(backup.path.clone());
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if draw_btn(
                                    ui,
                                    &p,
                                    &self.lv("Удалить", "Delete"),
                                    BtnKind::Normal,
                                    !disabled,
                                ) {
                                    action = Some(Action::DpiDeleteBackup(
                                        backup.path.clone(),
                                    ));
                                }
                            },
                        );
                    });
                }
                self.dpi_restore_selected = sel.clone();
                ui.add_space(8.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Восстановить", "Restore"),
                    BtnKind::Primary,
                    w_full,
                    !disabled && sel.is_some(),
                ) {
                    if let Some(path) = sel {
                        action = Some(Action::DpiRollback(path));
                    }
                }
            }
            if present {
                ui.add_space(12.0);
                draw_separator(ui, &p, 0.0, 10.0);
                if draw_btn_w(
                    ui,
                    &p,
                    &self.lv("Удалить официальный модуль", "Remove official module"),
                    BtnKind::Danger,
                    (ui.available_width() - 2.0).max(120.0),
                    !disabled,
                ) {
                    action = Some(Action::DpiRemove);
                }
                ui.add_space(6.0);
                draw_muted(
                    ui,
                    &p,
                    self.lv(
                        "Удаляются только файлы модуля в %APPDATA%\\ZapretDeck\\dpidetector. Файлы zapret и настройки Telegram-прокси не затрагиваются.",
                        "Only module files in %APPDATA%\\ZapretDeck\\dpidetector are removed. zapret files and Telegram proxy settings are not touched.",
                    ),
                );
            }
            ui.add_space(8.0);
            draw_muted(
                ui,
                &p,
                self.lv(
                    "Сторонний компонент Runnin4ik/dpi-detector распространяется по лицензии MIT. Перед запуском проверки учитывайте, что запущенный обход DPI искажает результаты.",
                    "The third-party Runnin4ik/dpi-detector component is distributed under the MIT license. Note that a running DPI bypass distorts check results.",
                ),
            );
        });

        if present {
            ui.add_space(10.0);
            let mode_off = self.lv("Выключено", "Off");
            let mode_notify = self.lv("Только уведомлять", "Notify only");
            let mode_auto = self.lv("Автообновление", "Auto-update");
            let mode_note = if dpi_update_mode == "auto" {
                self.lv(
                    "Автообновление включено: новые версии официального модуля DPI Detector устанавливаются автоматически по расписанию, пока модуль установлен. Перед обновлением сохраняется резервная копия, файл проверяется по SHA-256.",
                    "Auto-update is on: new official DPI Detector module versions are installed automatically on schedule while the module is installed. A backup is saved before updating and the file is verified by SHA-256.",
                )
            } else if dpi_update_mode == "notify" {
                self.lv(
                    "Только уведомления: ZapretDeck проверяет обновления официального модуля и сообщает о новой версии; установка выполняется вручную.",
                    "Notifications only: ZapretDeck checks for official module updates and reports a new version; installation is manual.",
                )
            } else {
                self.lv(
                    "Автоматические проверки обновлений официального модуля выключены. Ручная проверка доступна по кнопке «Проверить обновления».",
                    "Automatic official module update checks are off. Manual checking is available with “Check for updates”.",
                )
            };
            let every_hour = self.lv("Раз в час", "Every hour");
            let every_3 = self.lv("Каждые 3 часа", "Every 3 hours");
            let every_6 = self.lv("Каждые 6 часов", "Every 6 hours");
            let every_12 = self.lv("Каждые 12 часов", "Every 12 hours");
            let every_day = self.lv("Раз в день", "Every day");
            let next_text = if dpi_update_mode != "off" {
                let t = *self.shared.next_dpi_check.lock().unwrap();
                let left = t.saturating_duration_since(Instant::now());
                format!(
                    "{:02}:{:02}:{:02}",
                    left.as_secs() / 3600,
                    (left.as_secs() % 3600) / 60,
                    left.as_secs() % 60
                )
            } else {
                self.lv("не запланирована", "not scheduled")
            };
            draw_card(ui, &p, |ui| {
                draw_card_title(
                    ui,
                    &p,
                    &self.lv("Расписание проверок и бэкапы", "Check schedule and backups"),
                );
                ui.label(
                    RichText::new(self.lv("Режим обновлений", "Update mode"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(8.0);
                egui::ComboBox::from_id_salt("dpi_update_mode").app_style(&p)
                    .width(260.0)
                    .selected_text(match dpi_update_mode.as_str() {
                        "auto" => mode_auto.clone(),
                        "notify" => mode_notify.clone(),
                        _ => mode_off.clone(),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut dpi_update_mode, "off".into(), mode_off.clone());
                        ui.selectable_value(&mut dpi_update_mode, "notify".into(), mode_notify.clone());
                        ui.selectable_value(&mut dpi_update_mode, "auto".into(), mode_auto.clone());
                    });
                ui.add_space(6.0);
                draw_muted(ui, &p, &mode_note);
                if dpi_update_mode != "off" {
                    draw_separator(ui, &p, 14.0, 14.0);
                    ui.label(
                        RichText::new(self.lv(
                            "Расписание проверки обновлений",
                            "Update check schedule",
                        ))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                    );
                    ui.add_space(8.0);
                    egui::ComboBox::from_id_salt("dpi_update_schedule").app_style(&p)
                        .width(220.0)
                        .selected_text(match dpi_update_hours {
                            1 => every_hour.clone(),
                            3 => every_3.clone(),
                            6 => every_6.clone(),
                            12 => every_12.clone(),
                            24 => every_day.clone(),
                            other => format!(
                                "{other} {}",
                                if self.settings.lang == "ru" { "ч" } else { "h" }
                            ),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dpi_update_hours, 1, every_hour.clone());
                            ui.selectable_value(&mut dpi_update_hours, 3, every_3.clone());
                            ui.selectable_value(&mut dpi_update_hours, 6, every_6.clone());
                            ui.selectable_value(&mut dpi_update_hours, 12, every_12.clone());
                            ui.selectable_value(&mut dpi_update_hours, 24, every_day.clone());
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let _ = draw_toggle(
                            ui,
                            &p,
                            &mut dpi_update_startup,
                            &self.lv(
                                "Проверять обновления при запуске",
                                "Check for updates at startup",
                            ),
                        );
                    });
                    ui.add_space(6.0);
                    let next_label = self.lv("Следующая проверка", "Next check");
                    draw_kv(ui, &p, &next_label, &next_text, None, None, None);
                }
                draw_separator(ui, &p, 14.0, 14.0);
                let keep_backups_lbl = self.lv("Хранить бэкапов", "Backups to keep");
                ui.horizontal(|ui| {
                    combo_row(
                        ui,
                        &keep_backups_lbl,
                        font_reg(TEXT_BODY),
                        p.text_secondary,
                        10.0,
                        |ui| {
                            egui::ComboBox::from_id_salt("dpi_keep_backups").app_style(&p)
                                .width(70.0)
                                .selected_text(dpi_keep_backups.to_string())
                                .show_ui(ui, |ui| {
                                    for n in [3u32, 5, 10] {
                                        ui.selectable_value(
                                            &mut dpi_keep_backups,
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
                    self.lv(
                        "Перед обновлением, переустановкой и откатом официального модуля предыдущая версия сохраняется автоматически; старые копии сверх лимита удаляются.",
                        "Before updating, reinstalling or rolling back the official module the previous version is saved automatically; old copies beyond the limit are removed.",
                    ),
                );
            });
            if dpi_update_mode != self.settings.dpi_update_mode {
                let old_mode = self.settings.dpi_update_mode.clone();
                self.settings.dpi_update_mode = dpi_update_mode.clone();
                let enabled = dpi_update_mode != "off";
                self.shared
                    .dpi_update_check
                    .store(enabled, Ordering::SeqCst);
                if !enabled {
                    *self.shared.next_dpi_check.lock().unwrap() =
                        Instant::now() + Duration::from_secs(365 * 24 * 3600);
                } else if old_mode == "off" {
                    let secs = self.settings.dpi_update_hours.max(1) as u64 * 3600;
                    let delay = if self.settings.dpi_update_on_startup {
                        45
                    } else {
                        secs
                    };
                    *self.shared.next_dpi_check.lock().unwrap() =
                        Instant::now() + Duration::from_secs(delay);
                }
                self.save_settings();
            }
            if dpi_update_hours != self.settings.dpi_update_hours {
                self.settings.dpi_update_hours = dpi_update_hours.clamp(1, 168);
                let secs = self.settings.dpi_update_hours as u64 * 3600;
                self.shared.dpi_update_secs.store(secs, Ordering::SeqCst);
                if self.settings.dpi_update_mode != "off" {
                    *self.shared.next_dpi_check.lock().unwrap() =
                        Instant::now() + Duration::from_secs(secs);
                }
                self.save_settings();
            }
            if dpi_update_startup != self.settings.dpi_update_on_startup {
                self.settings.dpi_update_on_startup = dpi_update_startup;
                if self.settings.dpi_update_mode != "off" {
                    let secs = self.settings.dpi_update_hours.max(1) as u64 * 3600;
                    let delay = if dpi_update_startup { 45 } else { secs };
                    *self.shared.next_dpi_check.lock().unwrap() =
                        Instant::now() + Duration::from_secs(delay);
                }
                self.save_settings();
            }
            if dpi_keep_backups != self.settings.dpi_keep_backups {
                self.settings.dpi_keep_backups = dpi_keep_backups.clamp(1, 10);
                self.save_settings();
                dpi::prune_backups(self.settings.dpi_keep_backups);
                self.dpi_backups = dpi::list_backups();
            }
        }
            }
        }

        if let Some(body) = hint_popup.take() {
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

    pub(super) fn dpi_verdict_text(&self, verdict: &str) -> String {
        match verdict {
            "ok" => self.lv("ОК", "OK"),
            "partial" => self.lv("ЧАСТИЧНО", "PARTIAL"),
            "blocked" => self.lv("ЕСТЬ БЛОКИРОВКИ", "BLOCKING DETECTED"),
            "cancelled" => self.lv("ПРОВЕРКА ОСТАНОВЛЕНА", "CHECK STOPPED"),
            "error" => self.lv("ОШИБКА", "ERROR"),
            _ => self.lv("НЕТ ДАННЫХ", "NO DATA"),
        }
        .to_string()
    }

    pub(super) fn dpi_history_label(&self, e: &dpi_report::HistoryEntry) -> String {
        let ru = self.settings.lang == "ru";
        let engine = if e.engine == "native" {
            if ru { "нативный" } else { "native" }
        } else if ru {
            "официальный модуль"
        } else {
            "official module"
        };
        let dur = if e.duration_s > 0.001 {
            format!("{:.1} s", e.duration_s)
        } else {
            "—".to_string()
        };
        format!(
            "{} · {} · {} · {}",
            e.started,
            engine,
            self.dpi_verdict_text(&e.verdict),
            dur
        )
    }

    pub(super) fn dpi_current_verdict(&self) -> String {
        if let Some(rep) = &self.dpi_report {
            return dpi_report::native_verdict(rep);
        }
        if let Some(off) = &self.dpi_official_report {
            if !off.verdict.is_empty() {
                return off.verdict.clone();
            }
        }
        if let Some(code) = self.dpi_official_code {
            return if code == -1 {
                "cancelled".into()
            } else if code == 0 {
                "unknown".into()
            } else {
                "error".into()
            };
        }
        String::new()
    }

    pub(super) fn dpi_result_blocks_ensure(
        &mut self,
        ui: &egui::Ui,
        p: &Palette,
        official: bool,
        width: f32,
    ) {
        let width = width.max(80.0);
        let width_q = (width * 4.0).round() as u32;
        let flags = ((self.settings.lang == "ru") as u32)
            | (((self.settings.theme == "Dark") as u32) << 1);
        let gen = self.dpi_result_gen;
        let changed = !self.dpi_results_cache.valid
            || self.dpi_results_cache.official != official
            || self.dpi_results_cache.gen != gen
            || self.dpi_results_cache.width_q != width_q
            || self.dpi_results_cache.flags != flags;
        if !changed {
            return;
        }
        let blocks = if official {
            self.dpi_official_result_blocks(p)
        } else {
            self.dpi_native_result_blocks(p)
        };
        let mut heights = Vec::with_capacity(blocks.len());
        for block in &blocks {
            heights.push(result_block_height(ui, p, block, width));
        }
        let mut offsets = Vec::with_capacity(blocks.len() + 1);
        offsets.push(0.0);
        let mut total = 0.0f32;
        for h in &heights {
            total += *h;
            offsets.push(total);
        }
        let cache = &mut self.dpi_results_cache;
        cache.valid = true;
        cache.official = official;
        cache.gen = gen;
        cache.width_q = width_q;
        cache.flags = flags;
        cache.blocks = blocks;
        cache.heights = heights;
        cache.offsets = offsets;
    }

    pub(super) fn dpi_result_blocks_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        official: bool,
    ) {
        let width = ui.available_width().max(80.0);
        self.dpi_result_blocks_ensure(ui, p, official, width);
        let n = self.dpi_results_cache.blocks.len();
        if n == 0 {
            return;
        }
        let offsets = self.dpi_results_cache.offsets.clone();
        let heights = self.dpi_results_cache.heights.clone();
        let total_h = *offsets.last().unwrap_or(&0.0);
        let top = ui.cursor().top();
        let clip = ui.clip_rect();
        let rel_top = clip.top() - top;
        let rel_bottom = clip.bottom() - top;
        if rel_bottom <= 0.0 {
            ui.add_space(total_h);
            return;
        }
        let view_top = (rel_top - 160.0).max(0.0);
        let view_bottom = rel_bottom + 160.0;
        let first = offsets
            .partition_point(|&y| y <= view_top)
            .saturating_sub(1)
            .min(n);
        let last = offsets.partition_point(|&y| y < view_bottom).min(n);
        if first >= last {
            ui.add_space(total_h);
            return;
        }
        if first > 0 {
            ui.add_space(offsets[first]);
        }
        for i in first..last {
            let block = &self.dpi_results_cache.blocks[i];
            paint_result_block(ui, p, block, heights[i], width);
        }
        if last < n {
            ui.add_space((total_h - offsets[last]).max(0.0));
        }
    }

    pub(super) fn dpi_native_result_blocks(&self, p: &Palette) -> Vec<ResultBlockKind> {
        let mut blocks: Vec<ResultBlockKind> = Vec::new();
        let Some(rep) = &self.dpi_report else {
            return blocks;
        };
        if let Some(info) = &rep.net {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Сеть и система", "Network and system"),
            });
            blocks.push(result_row_block(
                self.lv("Внешний IPv4", "External IPv4"),
                Vec::new(),
                info.ipv4.as_deref().unwrap_or("—"),
            ));
            blocks.push(result_row_block(
                self.lv("Внешний IPv6", "External IPv6"),
                Vec::new(),
                info.ipv6.as_deref().unwrap_or("—"),
            ));
            let dns_txt = if info.dns.is_empty() {
                "—".to_string()
            } else {
                info.dns.join(", ")
            };
            blocks.push(result_row_block(
                self.lv("Системный DNS", "System DNS"),
                Vec::new(),
                dns_txt,
            ));
            if info.bypass.is_empty() {
                let st = self.lv("не обнаружены", "not detected");
                blocks.push(result_row_block(
                    self.lv("Обходы DPI / VPN", "DPI bypass / VPN"),
                    vec![(st, p.success)],
                    "",
                ));
            } else {
                let st = self.lv("обнаружены", "detected");
                let bypass = info.bypass.join(", ");
                blocks.push(result_row_block(
                    self.lv("Обходы DPI / VPN", "DPI bypass / VPN"),
                    vec![(st, p.warning)],
                    bypass,
                ));
            }
        }
        if let Some(dns) = &rep.dns {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Доступность DNS", "DNS availability"),
            });
            let udp = format!("UDP {}/{}", dns.udp_ok, dns.udp_total);
            let doh = format!("DoH {}/{}", dns.doh_ok, dns.doh_total);
            let dot = format!("DoT {}/{}", dns.dot_ok, dns.dot_total);
            let statuses = vec![
                (udp, dpi_ratio_color(p, dns.udp_ok, dns.udp_total)),
                (doh, dpi_ratio_color(p, dns.doh_ok, dns.doh_total)),
                (dot, dpi_ratio_color(p, dns.dot_ok, dns.dot_total)),
            ];
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                "",
            ));
            for h in &dns.hijack {
                let st = self.lv("ОБНАРУЖЕНА", "DETECTED");
                blocks.push(result_row_block(
                    self.lv("Подмена DNS", "DNS hijack"),
                    vec![(st, p.error)],
                    h.clone(),
                ));
            }
            for r in &dns.rows {
                let status = if r.ok { "OK" } else { "FAIL" };
                let color = if r.ok { p.success } else { p.error };
                let detail = if r.detail.is_empty() {
                    r.target.clone()
                } else {
                    format!("{} — {}", r.target, r.detail)
                };
                blocks.push(result_row_block(
                    format!("{} · {}", r.kind, r.name),
                    vec![(status.to_string(), color)],
                    detail,
                ));
            }
        }
        if let Some(dom) = &rep.domains {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Домены", "Domains"),
            });
            let http = format!("HTTP {}/{}", dom.http_ok, dom.total);
            let t12 = format!("TLS 1.2 {}/{}", dom.tls12_ok, dom.total);
            let t13 = format!("TLS 1.3 {}/{}", dom.tls13_ok, dom.total);
            let mut statuses = vec![
                (http, dpi_ratio_color(p, dom.http_ok, dom.total)),
                (t12, dpi_ratio_color(p, dom.tls12_ok, dom.total)),
                (t13, dpi_ratio_color(p, dom.tls13_ok, dom.total)),
            ];
            if dom.blocked > 0 {
                let blocked_txt = format!(
                    "{} {}",
                    self.lv("с блокировками", "blocked"),
                    dom.blocked
                );
                statuses.push((blocked_txt, p.error));
            }
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                "",
            ));
            for r in &dom.rows {
                let statuses = vec![
                    (
                        format!("HTTP {}", r.http),
                        dpi_status_color(p, &r.http),
                    ),
                    (
                        format!("TLS 1.2 {}", r.tls12),
                        dpi_status_color(p, &r.tls12),
                    ),
                    (
                        format!("TLS 1.3 {}", r.tls13),
                        dpi_status_color(p, &r.tls13),
                    ),
                ];
                blocks.push(result_row_block(r.domain.clone(), statuses, r.ip.clone()));
            }
        }
        if let Some(tcp) = &rep.tcp16 {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("TCP 16–20 KB", "TCP 16–20 KB"),
            });
            let ok = format!("OK {}/{}", tcp.ok, tcp.total);
            let drops = format!("{} {}", self.lv("обрывы", "drops"), tcp.blocked);
            let mixed = format!("{} {}", self.lv("смешанные", "mixed"), tcp.mixed);
            let mut statuses = vec![(ok, dpi_ratio_color(p, tcp.ok, tcp.total))];
            if tcp.blocked > 0 {
                statuses.push((drops, p.error));
            }
            if tcp.mixed > 0 {
                statuses.push((mixed, p.warning));
            }
            let elapsed_txt = format!("{:.1} s", tcp.elapsed_ms as f64 / 1000.0);
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                elapsed_txt,
            ));
            for r in &tcp.rows {
                let (label, col) = if r.status.starts_with("OK") || r.detail.starts_with("OK") {
                    ("OK".to_string(), p.success)
                } else if r.detail.contains("DETECTED") {
                    ("DETECTED".to_string(), p.error)
                } else {
                    (r.status.clone(), p.warning)
                };
                let detail = format!("{}:{} — {}", r.ip, r.port, r.detail);
                blocks.push(result_row_block(
                    format!("{} · {} · {}", r.id, r.provider, r.asn),
                    vec![(label, col)],
                    detail,
                ));
            }
        }
        if let Some(sni) = &rep.sni {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Белые SNI", "Whitelist SNI"),
            });
            if sni.groups.is_empty() {
                blocks.push(result_muted_block(
                    self.lv(
                        "Рабочие SNI не найдены или блокируемые AS не обнаружены.",
                        "No working SNI found or no blocked AS detected.",
                    ),
                    p,
                ));
                blocks.push(ResultBlockKind::Gap(4.0));
            } else {
                let found = self.lv("Найдены", "Found");
                for g in &sni.groups {
                    let names = g.found.join(", ");
                    blocks.push(result_row_block(
                        format!("{} ({})", g.asn, g.ip),
                        vec![(found.clone(), p.success)],
                        names,
                    ));
                }
            }
        }
        if let Some(tg) = &rep.telegram {
            blocks.push(ResultBlockKind::SectionTitle {
                text: "Telegram".to_string(),
            });
            let verdict = match tg.verdict.as_str() {
                "ok" => self.lv("ОК", "OK"),
                "slow" => self.lv("ЗАМЕДЛЕНИЕ", "SLOW"),
                "partial" => self.lv("ЧАСТИЧНО", "PARTIAL"),
                "blocked" => self.lv("НЕДОСТУПНО", "BLOCKED"),
                _ => self.lv("ОШИБКА", "ERROR"),
            };
            let vcol = match tg.verdict.as_str() {
                "ok" => p.success,
                "blocked" => p.error,
                _ => p.warning,
            };
            blocks.push(result_row_block(
                self.lv("Итог", "Verdict"),
                vec![(verdict, vcol)],
                "",
            ));
            let dc_col = if tg.dc_ok == tg.dc_total {
                p.success
            } else if tg.dc_ok == 0 {
                p.error
            } else {
                p.warning
            };
            let dc_status = format!("{}/{}", tg.dc_ok, tg.dc_total);
            let dc_detail = tg
                .dc_rows
                .iter()
                .map(|d| {
                    if d.reachable {
                        format!("{} ({}): {} ms", d.name, d.ip, d.ms.unwrap_or(0))
                    } else {
                        format!("{} ({}): —", d.name, d.ip)
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            blocks.push(result_row_block(
                self.lv("Дата-центры", "Data centers"),
                vec![(dc_status, dc_col)],
                dc_detail,
            ));
            if tg.dc_ok < tg.dc_total {
                let note = if tg.dc_ok == 0 {
                    self.lv(
                        "Дата-центры не ответили на TCP-пинг. Это может быть особенностью сети или фильтрацией; итог по медиа-трафику указан отдельно.",
                        "Data centers did not answer TCP ping. This may be a network feature or filtering; the media traffic verdict is shown separately.",
                    )
                } else {
                    self.lv(
                        "Часть дата-центров не ответила на TCP-пинг — это не обязательно означает блокировку медиа-трафика.",
                        "Some data centers did not answer TCP ping — this does not necessarily mean media traffic is blocked.",
                    )
                };
                blocks.push(result_muted_block(note, p));
                blocks.push(ResultBlockKind::Gap(4.0));
            }
            let time_unit = "s";
            let dl_status = self.dpi_tg_status_text(&tg.download.status);
            let dl_drop = tg
                .download
                .drop_at_sec
                .map(|s| {
                    format!(" · {} {} {}", self.lv("обрыв на", "drop at"), s, time_unit)
                })
                .unwrap_or_default();
            let dl_detail = format!(
                "{} · {} · {:.1} {}{}",
                dpi_native::format_speed(tg.download.avg_bps),
                dpi_native::format_size(tg.download.bytes),
                tg.download.duration_s,
                time_unit,
                dl_drop
            );
            blocks.push(result_row_block(
                self.lv("Скачивание", "Download"),
                vec![(dl_status, dpi_status_color(p, &tg.download.status))],
                dl_detail,
            ));
            let ul_status = self.dpi_tg_status_text(&tg.upload.status);
            let ul_drop = tg
                .upload
                .drop_at_sec
                .map(|s| {
                    format!(" · {} {} {}", self.lv("обрыв на", "drop at"), s, time_unit)
                })
                .unwrap_or_default();
            let ul_detail = format!(
                "{} · {} · {:.1} {}{}",
                dpi_native::format_speed(tg.upload.avg_bps),
                dpi_native::format_size(tg.upload.bytes),
                tg.upload.duration_s,
                time_unit,
                ul_drop
            );
            blocks.push(result_row_block(
                self.lv("Загрузка", "Upload"),
                vec![(ul_status, dpi_status_color(p, &tg.upload.status))],
                ul_detail,
            ));
        }
        blocks
    }

    pub(super) fn dpi_official_result_blocks(&self, p: &Palette) -> Vec<ResultBlockKind> {
        let ru = self.settings.lang == "ru";
        let mut blocks: Vec<ResultBlockKind> = Vec::new();
        if let Some(code) = self.dpi_official_code {
            if code != 0 && code != -1 {
                let txt = self.lv(
                    &format!(
                        "Официальный модуль завершился с кодом {code}. Подробности — в журнале DPI."
                    ),
                    &format!(
                        "The official module exited with code {code}. See the DPI log for details."
                    ),
                );
                blocks.push(ResultBlockKind::Text {
                    text: txt,
                    font: font_reg(TEXT_BODY),
                    color: p.warning,
                    space_after: 6.0,
                });
            } else if code == -1 {
                let txt = self.lv(
                    "Проверка остановлена до завершения — показаны полученные результаты.",
                    "The check was stopped before completion — partial results are shown.",
                );
                blocks.push(ResultBlockKind::Text {
                    text: txt,
                    font: font_reg(TEXT_BODY),
                    color: p.warning,
                    space_after: 6.0,
                });
            }
        }
        let Some(rep) = &self.dpi_official_report else {
            let txt = self.lv(
                "Не удалось разобрать структурированный вывод модуля. Полный вывод доступен в журнале DPI (источник «Официальный модуль (подробно)»).",
                "Could not parse the module's structured output. The full output is available in the DPI log (source “Official module (detailed)”).",
            );
            blocks.push(result_muted_block(txt, p));
            return blocks;
        };
        let tg_media_ok = rep
            .sections
            .iter()
            .find(|s| s.key == "summary")
            .map(|s| {
                s.rows
                    .iter()
                    .filter(|r| {
                        (r.title == "TG Скачивание" || r.title == "TG Загрузка")
                            && r.statuses.iter().any(|x| x.kind == "ok")
                    })
                    .count()
                    >= 2
            })
            .unwrap_or(false);
        let tg_dc_zero = dpi_report::official_telegram_dc_zero(rep);
        let mut sections: Vec<&dpi_report::DpiSection> = rep.sections.iter().collect();
        sections.sort_by_key(|s| dpi_section_order(&s.key));
        for s in sections {
            let title = match s.key.as_str() {
                "summary" => self.lv("Итог официального модуля", "Official module summary"),
                "network" => self.lv("Сеть и система", "Network and system"),
                "dns" => self.lv("Доступность DNS", "DNS availability"),
                "domains" => self.lv("Домены", "Domains"),
                "tcp" => self.lv("TCP 16–20 KB", "TCP 16–20 KB"),
                "sni" => self.lv("Белые SNI", "Whitelist SNI"),
                "telegram" => "Telegram".to_string(),
                _ => s.title.clone(),
            };
            blocks.push(ResultBlockKind::SectionTitle { text: title });
            for row in &s.rows {
                let row_title = dpi_localize_official_text(&row.title, ru);
                let detail = dpi_localize_official_text(&row.detail, ru);
                let statuses: Vec<(String, Color32)> = row
                    .statuses
                    .iter()
                    .filter(|st| !st.text.is_empty())
                    .map(|st| {
                        (
                            dpi_localize_official_text(&st.text, ru),
                            dpi_tone_color(p, &st.kind),
                        )
                    })
                    .collect();
                blocks.push(result_row_block(row_title, statuses, detail));
                if s.key == "telegram"
                    && row.title == "TG Датацентры"
                    && tg_media_ok
                    && tg_dc_zero
                    && row.statuses.iter().any(|x| x.text.contains("0/"))
                {
                    let note = self.lv(
                        "Дата-центры не ответили на TCP-пинг. Это может быть особенностью сети или фильтрацией; итог по медиа-трафику — ОК.",
                        "Data centers did not answer TCP ping. This may be a network feature or filtering; the media traffic verdict is OK.",
                    );
                    blocks.push(result_muted_block(note, p));
                    blocks.push(ResultBlockKind::Gap(4.0));
                }
            }
        }
        blocks
    }

    pub(super) fn dpi_save_native_report(
        &mut self,
        report: &dpi_native::NativeReport,
        elapsed: f32,
    ) -> Option<PathBuf> {
        let text = dpi_native_report_text(
            report,
            &self.dpi_run_started_text,
            elapsed,
            &self.dpi_run_tests_text,
        );
        let stamp = core::now_string()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let dir = dpi::reports_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("native-report-{stamp}.txt"));
        if std::fs::write(&path, text).is_ok() {
            Some(path)
        } else {
            None
        }
    }

}
