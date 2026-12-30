use super::*;

impl App {
    pub(in crate::app) fn dpi_reload_all(&mut self) {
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

    pub(in crate::app) fn dpi_refresh_storage_stats(&mut self) {
        let (count, bytes) = dpi::reports_stats();
        self.dpi_reports_count = count;
        self.dpi_reports_bytes = bytes;
    }

    pub(in crate::app) fn dpi_latest_official_report_path(&self) -> Option<PathBuf> {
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

    pub(in crate::app) fn dpi_open_last_report(&mut self) {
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

    pub(in crate::app) fn dpi_module_launch_blocked_reason(&self) -> Option<String> {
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

    pub(in crate::app) fn open_dpi_module_modal(&mut self) {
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

    pub(in crate::app) fn launch_dpi_official_module(&mut self) {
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

    pub(in crate::app) fn dpi_engine_code(&self) -> &'static str {
        if self.settings.dpi_engine == "native" {
            "native"
        } else {
            "official"
        }
    }

    pub(in crate::app) fn dpi_saved_selection(&self, engine: &str) -> Option<String> {
        if engine == "native" {
            self.dpi_selected_native_history.clone()
        } else {
            self.dpi_selected_official_history.clone()
        }
    }

    pub(in crate::app) fn dpi_set_saved_selection(&mut self, engine: &str, id: Option<String>) {
        if engine == "native" {
            self.dpi_selected_native_history = id;
        } else {
            self.dpi_selected_official_history = id;
        }
    }

    pub(in crate::app) fn dpi_reload_history(&mut self) {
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

    pub(in crate::app) fn dpi_autoclean_storage(&mut self) {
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

    pub(in crate::app) fn dpi_new_history_id(engine: &str) -> String {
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

    pub(in crate::app) fn dpi_apply_history_entry(&mut self, entry: &dpi_report::HistoryEntry) {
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

    pub(in crate::app) fn dpi_clear_displayed_result(&mut self) {
        self.dpi_report = None;
        self.dpi_official_code = None;
        self.dpi_official_report = None;
        self.dpi_report_header = None;
        self.dpi_selected_history = None;
        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
        self.dpi_results_expanded = false;
    }

    pub(in crate::app) fn dpi_select_saved_or_latest_history(&mut self) {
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

    pub(in crate::app) fn dpi_select_latest_history(&mut self) {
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

    pub(in crate::app) fn dpi_select_history(&mut self, id: &str) {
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

    pub(in crate::app) fn dpi_store_history(&mut self, entry: dpi_report::HistoryEntry) {
        self.dpi_selected_history = Some(entry.id.clone());
        if entry.engine == self.dpi_engine_code() {
            self.dpi_set_saved_selection(&entry.engine, Some(entry.id.clone()));
        }
        let _ = dpi_report::save_entry(&entry);
        self.dpi_autoclean_storage();
    }

    pub(in crate::app) fn dpi_clear_current_result(&mut self) {
        let engine = self.dpi_engine_code();
        self.dpi_set_saved_selection(engine, None);
        self.dpi_clear_displayed_result();
    }

    pub(in crate::app) fn dpi_clear_reports_and_history(&mut self) {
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

    pub(in crate::app) fn dpi_finish_busy(&mut self) {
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

    pub(in crate::app) fn dpi_weight(test: u8) -> f32 {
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

    pub(in crate::app) fn dpi_phase_frac(test: u8, label: &str, done: usize, total: usize) -> f32 {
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

    pub(in crate::app) fn dpi_refresh_progress(&mut self) {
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

    pub(in crate::app) fn dpi_error_text(&self, err: &str) -> String {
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
}
