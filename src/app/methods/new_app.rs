use super::*;

impl App {
    pub(in crate::app) fn new(env: core::Env, settings: core::Settings, background: bool) -> App {
        let (raw_tx, rx) = mpsc::channel::<Msg>();
        let ctx_holder = Arc::new(Mutex::new(None::<egui::Context>));
        let tx = UiSender::new(raw_tx, ctx_holder.clone());
        // If a previous run was interrupted during a strategy test, restore
        // the user's YouTube WS mode before reading the status.
        core::recover_test_youtube_ws(&env);
        let mut settings = settings;
        tray::set_notifications(settings.tray_notifications);
        let mut hide_state_changed = false;
        if env.valid() {
            match core::hide_state(&env) {
                core::HideState::Hidden if !settings.hide_windivert => {
                    // An interrupted enable/disable: the setting is off, so
                    // put the original WinDivert files back.
                    hide_state_changed = true;
                    if core::disable_hidden_driver(&env).is_ok() {
                        core::clear_hide_backup(&env);
                    } else {
                        settings.hide_windivert = true;
                        settings.save();
                    }
                }
                core::HideState::Normal if settings.hide_windivert => {
                    // The toggle is on but the files are official (for example
                    // after an external zapret replacement). Hiding is never
                    // re-applied automatically: turn the toggle off and leave
                    // a notification; the cached files make re-enabling easy.
                    settings.hide_windivert = false;
                    settings.save();
                    core::set_pending_notice(&core::hide_reset_notice(&settings.lang));
                }
                _ => {}
            }
        }
        let saved_integrity = if hide_state_changed {
            core::clear_saved_integrity();
            None
        } else {
            core::FileCheck::load()
        };
        let status = core::read_status(&env);
        let strategies = env.strategies();
        let zapret_ver = core::local_version(&env);
        let profile = core::ZapretProfile::detect(&env);
        let shared = Shared::new(&settings, profile.has_tests);
        let wd_snapshot = core::lock(&shared.watchdog_snapshot).clone();
        let wd_history_cache = core::lock(&shared.watchdog_history).clone();
        let wd_history_gen = shared.watchdog_history_gen.load(Ordering::SeqCst);
        // App-level settings are the source of truth for the toggles; the
        // zapret utils flag is only a mirror kept in sync below.
        let manager_updates_off = settings.manager_update_mode == "off";
        let env_valid_at_startup = env.valid();
        let (gf_tcp_min, gf_tcp_max) = split_range(&status.gf_tcp);
        let (gf_udp_min, gf_udp_max) = split_range(&status.gf_udp);
        let fmt_timeout = |v: f32| {
            let s = format!("{:.1}", v);
            if settings.lang == "ru" {
                s.replace('.', ",")
            } else {
                s
            }
        };
        let dpi_connect_timeout_edit = fmt_timeout(settings.dpi_connect_timeout);
        let dpi_read_timeout_edit = fmt_timeout(settings.dpi_read_timeout);
        let dpi_proxy_edit = settings.dpi_proxy.clone();
        let dpi_domains_open = !settings.dpi_domains.trim().is_empty();
        let dpi_concurrency_edit = settings.dpi_concurrency.clamp(1, 100);
        let list_edits = lists::ListKind::ALL
            .iter()
            .map(|&kind| ListEditState::load(&env.lists(), kind))
            .collect();
        // Prefer the strategy that is actually running (manual or service) over
        // the first file in the list, so the Strategies page matches Overview.
        let initial_selected = match_running_strategy(&strategies, status.strategy.as_deref())
            .or_else(|| strategies.first().cloned());
        // Per-network strategy memory: the saved map is read synchronously;
        // the current network is detected by the background poller within a
        // couple of seconds (GetAdaptersAddresses + WLAN/ARP must not block UI).
        let net_store = core::load_net_strategies();

        let mut app = App {
            game_mode: status.game_mode,
            gf_tcp: status.gf_tcp.clone(),
            gf_udp: status.gf_udp.clone(),
            ipset_mode: status.ipset.clone(),
            youtube_ws: status.youtube_ws.clone(),
            profile,
            is_admin: core::is_admin(),
            selected: initial_selected,
            scroll_strategy_to_selected: false,
            env,
            settings,
            status,
            strategies,
            search: String::new(),
            tab: Tab::Overview,
            log: Vec::new(),
            log_show_raw: false,
            log_expanded: false,
            log_legend_open: false,
            log_gen: 0,
            log_vcache: LogLayoutCache::default(),
            zapret_log: Vec::new(),
            zapret_log_show_raw: false,
            zapret_log_expanded: false,
            zapret_log_legend_open: false,
            zapret_log_gen: 0,
            zapret_log_vcache: LogLayoutCache::default(),
            tg_log_show_raw: false,
            tg_log_expanded: false,
            tg_log_legend_open: false,
            tg_log_gen: 0,
            tg_log_vcache: LogLayoutCache::default(),
            tg_log: Vec::new(),
            tg_official_log: Vec::new(),
            tg_official_log_refresh_at: 0.0,
            tg_official_log_gen: 0,
            tx: tx.clone(),
            rx,
            ctx_holder: ctx_holder.clone(),
            shared,
            busy: false,
            busy_kind: BusyKind::Idle,
            busy_label: String::new(),
            progress: None,
            progress_view: 0.0,
            progress_stage: None,
            progress_indeterminate: false,
            busy_started: None,
            progress_cancel: None,
            results: Vec::new(),
            best: None,
            results_cache: HashMap::new(),
            test_runs: Vec::new(),
            results_scan: ResultsScan::Missing,
            results_expanded: false,
            finder_marks: Vec::new(),
            results_gen: 0,
            test_files_before: Vec::new(),
            last_tab: Tab::Overview,
            nav_active: "overview_status",
            nav_skip_spy: false,
            nav_anchors: Vec::new(),
            nav_page_offset: 0.0,
            nav_view_top: 0.0,
            nav_scrollable: false,
            nav_pending_offset: None,
            nav_scroll_pending_key: None,
            nav_pinned_key: None,
            last_tg_section: "tgproxy_connection",
            last_dpi_section: "dpi_run",
            modal_check: None,
            modal_check_warn: false,
            no_save_on_exit: false,
            diag_raw: None,
            diag_reply: None,
            last_manual: None,
            last_install: None,
            stop_bypass_had_service: false,
            modal: None,
            modal_prev_open: false,
            modal_gen: 0,
            modal_key: 0,
            toast: None,
            toast_kind: None,
            toast_queue: Vec::new(),
            remote_new: None,
            update_state: UpdateState::Disabled,
            update_prepping: false,
            pending_plan: None,
            pending_auto: false,
            force_apply_requested: false,
            auto_progress: None,
            manager_update_state: if manager_updates_off {
                ManagerUpdateState::Disabled
            } else {
                ManagerUpdateState::Idle
            },
            manager_remote: None,
            manager_error: None,
            manager_last_check: None,
            manager_auto: false,
            manager_install_after_download: false,
            manager_notified_version: None,
            last_user_input: Instant::now(),
            last_status_refresh: None,
            notified_remote: None,
            github_notified: false,
            github_offline_pending: false,
            maximized: false,
            quitting: false,
            hide_at: if background {
                Some(Instant::now() + Duration::from_millis(1200))
            } else {
                None
            },
            fakes_discord: None,
            fakes_game: None,
            backup_dialog: None,
            integrity: saved_integrity,
            integrity_error: false,
            integrity_dialog_open: false,
            reinstall_prepping: false,
            hide_pending: None,
            pending_hide_files: None,
        hosts_dialog: None,
        hosts_dialog_gen: 0,
            icon_tex: None,
            ipset_list: if env_valid_at_startup {
                core::ListStatus::Checking
            } else {
                core::ListStatus::Unknown
            },
            hosts_list: if env_valid_at_startup {
                core::ListStatus::Checking
            } else {
                core::ListStatus::Unknown
            },
            list_sig: None,
            pending_ipset_restart: false,
            zapret_ver,
            list_edits,
            lists_restart_needed: false,
            last_lists_poll: None,
            tg_present: false,
            tg_installed: None,
            tg_status: tgproxy::ProcessStatus::Stopped,
            tg_busy_label: None,
            tg_last_poll: None,
            tg_config_error: false,
            tg_basic_error: None,
            tg_advanced_error: None,
            tg_import_candidate: None,
            tg_advanced_open: false,
            native_proxy: None,
            tg_handshake_warned: false,
            tg_host: String::new(),
            tg_port: String::new(),
            tg_secret: String::new(),
            tg_dc_ip: String::new(),
            tg_cfproxy: true,
            tg_h2: true,
            tg_user_enabled: false,
            tg_user_domains: String::new(),
            tg_worker_enabled: false,
            tg_worker_domains: String::new(),
            tg_buf_kb: String::new(),
            tg_pool_size: String::new(),
            tg_log_max_mb: String::new(),
            tg_force_test_dc: false,
            tg_no_secure: false,
            tg_verbose: false,
            dpi_present: false,
            dpi_installed: None,
            dpi_busy: false,
            dpi_busy_label: None,
            dpi_last_poll: None,
            dpi_running: false,
            dpi_cancel: Arc::new(AtomicBool::new(false)),
            dpi_child_pid: Arc::new(AtomicU32::new(0)),
            dpi_log: Vec::new(),
            dpi_log_gen: 0,
            dpi_official_log_gen: 0,
            dpi_log_vcache: LogLayoutCache::default(),
            dpi_report: None,
            dpi_result_gen: 0,
            dpi_results_cache: ResultBlocksCache::default(),
            dpi_stage: String::new(),
            dpi_progress: None,
            dpi_official_code: None,
            dpi_connect_timeout_edit,
            dpi_read_timeout_edit,
            dpi_proxy_edit,
            dpi_settings_error: None,
            dpi_run_tests: Vec::new(),
            dpi_total_weight: 1.0,
            dpi_completed_weight: 0.0,
            dpi_current_test: None,
            dpi_local_frac: 0.0,
            dpi_started_at: None,
            dpi_tg_dl_frac: 0.0,
            dpi_tg_ul_frac: 0.0,
            dpi_auto_ui_busy: false,
            dpi_domains_open,
            dpi_advanced_open: false,
            dpi_concurrency_edit,
            dpi_official_log: Vec::new(),
            dpi_log_expanded: false,
            dpi_log_legend_open: false,
            dpi_official_report: None,
            dpi_history: Vec::new(),
            dpi_selected_history: None,
            dpi_selected_native_history: None,
            dpi_selected_official_history: None,
            dpi_history_filter: String::new(),
            dpi_history_open: false,
            dpi_legend_open: false,
            dpi_results_expanded: false,
            dpi_reports_count: 0,
            dpi_reports_bytes: 0,
            dpi_report_header: None,
            dpi_run_started_text: String::new(),
            dpi_run_tests_text: String::new(),
            dpi_run_report_path: None,
            notices: load_notices(),
            notif_open: false,
            help_open: false,
            help_query: String::new(),
            help_selected: 0,
            help_chrome_key: None,
            changelog_open: false,
            changelog_prev_open: false,
            wizard: None,
            wizard_pending_test: false,
            transfer: None,
            window_focused: !background,
            window_rounded: false,
            theme_bg: theme_bg::ThemeBg::default(),
            net_current: None,
            net_enabled: net_store.enabled,
            net_entries: net_store.entries_sorted(),
            net_dialog: None,
            wd_snapshot,
            wd_history_cache,
            wd_history_gen,
            wd_detail: None,
            wd_target_dialog: None,
            wd_rule_dialog: None,
            wd_target_search: String::new(),
            dpi_fix: DpiFixState::new(),
            gf_tcp_min,
            gf_tcp_max,
            gf_udp_min,
            gf_udp_max,
        };

        app.tgproxy_reload_all();
        app.dpi_reload_all();
        app.dpi_autoclean_storage();
        app.dpi_select_latest_history();
        let dpi_log_limit = app.settings.dpi_log_display_lines.clamp(100, 4000) as usize;
        app.dpi_log = core::read_dpi_log_tail(dpi_log_limit);
        app.dpi_official_log = core::read_dpi_official_log_tail(dpi_log_limit);
        app.dpi_log_gen = app.dpi_log_gen.wrapping_add(1);
        app.dpi_official_log_gen = app.dpi_official_log_gen.wrapping_add(1);

        // Status is read once here (startup) and again only after actions that
        // can change it (starting a strategy manually/as a service, stopping,
        // list updates). No background polling: it burned CPU in the tray.

        // A completed helper leaves a result file: show it once, record the
        // update in the history and, for auto-updates, start auto-selection.
        if let Some(res) = update::take_result() {
            app.handle_update_result(res);
        }
        tray::set_pending_update(false);
        update::cleanup_stages(&app.env);
        // Self-update handshake: clean stale helper files, signal the helper
        // that this instance started, then report the update/rollback once.
        update::cleanup_manager_staging();
        update::write_manager_start_marker();
        match update::manager_start_notice() {
            Some(update::ManagerStartNotice::Updated { from }) => {
                let text = app.lv(
                    &format!(
                        "ZapretDeck обновлён до версии v{} (ранее v{}).",
                        core::APP_VERSION, from
                    ),
                    &format!(
                        "ZapretDeck was updated to v{} (previously v{}).",
                        core::APP_VERSION, from
                    ),
                );
                app.push_app_log(&format!("[UPDATE] {text}"));
                app.notify(NoticeKind::Success, text);
            }
            Some(update::ManagerStartNotice::RolledBack { failed }) => {
                let text = app.lv(
                    &format!(
                        "Не удалось запустить версию v{failed}; восстановлена версия v{}.",
                        core::APP_VERSION
                    ),
                    &format!(
                        "Could not start v{failed}; restored version v{}.",
                        core::APP_VERSION
                    ),
                );
                app.push_app_log(&format!("[ERROR] {text}"));
                app.notify(NoticeKind::Warning, text);
            }
            Some(update::ManagerStartNotice::Restored { from }) => {
                let text = app.lv(
                    &format!(
                        "Восстановлена версия ZapretDeck v{} (ранее была v{from}).",
                        core::APP_VERSION
                    ),
                    &format!(
                        "Restored ZapretDeck v{} (previously v{from}).",
                        core::APP_VERSION
                    ),
                );
                app.push_app_log(&format!("[UPDATE] {text}"));
                app.notify(NoticeKind::Success, text);
            }
            None => {}
        }
        if app.env.valid() && app.profile.has_active_fakes {
            core::ensure_fake_defaults(&app.env);
            app.sync_fakes_selection();
        }
        // The folder may have a new name after the swap; refresh autostart.
        // In silent-elevation mode also make sure the Task Scheduler tasks
        // exist and point at the current executable.
        if core::is_start_with_windows() && !app.settings.start_with_windows {
            app.settings.start_with_windows = true;
            app.save_settings();
        }
        if app.settings.start_with_windows || app.settings.silent_elevation {
            core::set_start_with_windows(
                app.settings.start_with_windows,
                app.settings.silent_elevation,
            );
        }

        // The scheduler performs the startup check and the periodic ones; it
        // also stages/installs auto updates, which must keep working while the
        // window is hidden in the tray and the egui loop is paused.
        if app.env.valid() {
            core::set_auto_update(&app.env, app.settings.auto_update);
            if app.settings.update_check {
                app.update_state = UpdateState::Checking;
                *core::lock(&app.shared.next_update) = Instant::now();
            } else {
                app.update_state = UpdateState::Disabled;
            }
        } else {
            app.show_missing_offer();
        }
        app.refresh_tray_tip();
        app.refresh_results();
        app.log = core::read_app_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .filter(plain_app_entry_allowed)
            .collect();
        app.zapret_log = core::read_zapret_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .collect();
        app.tg_log = core::read_tgproxy_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .collect();
        app.log_gen = app.log_gen.wrapping_add(1);
        app.zapret_log_gen = app.zapret_log_gen.wrapping_add(1);
        app.tg_log_gen = app.tg_log_gen.wrapping_add(1);
        nativeproxy::set_file_logging(app.settings.tgproxy_log_to_file);
        let (tg_line_tx, tg_line_rx) = mpsc::channel::<String>();
        let fwd_tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(line) = tg_line_rx.recv() {
                if fwd_tx.send(Msg::TgProxyLogLine(line)).is_err() {
                    break;
                }
            }
        });
        nativeproxy::set_log_sink(tg_line_tx);
        if let Some(text) = core::take_pending_notice() {
            app.notify(NoticeKind::Warning, text);
        }
        // Restore the native Telegram proxy when it was running before the
        // application was closed. An explicit Stop removes the marker, so a
        // stopped proxy stays stopped.
        if tgproxy::native_was_running() {
            if app.settings.tgproxy_engine == "native" {
                match app.tgproxy_native_start() {
                    Ok(()) => {
                        app.push_tg_log(
                            "[INFO] Native Telegram proxy started automatically after restart.",
                        );
                        let text = app.lv(
                            "Нативный движок Telegram-прокси запущен автоматически.",
                            "The native Telegram proxy engine was started automatically.",
                        );
                        app.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        let msg = app.tgproxy_native_error_text(&e);
                        app.push_tg_log(&format!(
                            "[ERROR] Native Telegram proxy autostart failed: {e}"
                        ));
                        app.notify(NoticeKind::Error, msg);
                    }
                }
            } else {
                tgproxy::mark_native_running(false);
            }
        }

        // Background scheduler: auto strategy selection + update checks. It runs
        // independently of the UI so it keeps working while hidden in the tray.
        start_scheduler(app.env.clone(), tx.clone(), app.shared.clone());

        // Show "What's new" once after an update to a newer version. A fresh
        // install (empty last_seen_version) only records the current version.
        let previous_seen = app.settings.last_seen_version.clone();
        if previous_seen != core::APP_VERSION && app.modal.is_none() {
            app.settings.last_seen_version = core::APP_VERSION.to_string();
            app.save_settings();
            if !previous_seen.is_empty() {
                app.show_whats_new_modal();
            }
        }

        // First launch after a fresh install: open the setup wizard. Existing
        // profiles are migrated as already configured in Settings::load.
        if !app.settings.onboarding_done {
            app.start_wizard();
        }

        app
    }
}
