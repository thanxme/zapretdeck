    use super::*;

    #[test]
    fn official_text_localization_covers_warnings_and_statuses() {
        let ru = false;
        assert_eq!(
            dpi_localize_official_text("недоступен", ru),
            "unavailable"
        );
        assert_eq!(
            dpi_localize_official_text("НЕДОСТУПНЫ 0/5", ru),
            "BLOCKED 0/5"
        );
        assert_eq!(
            dpi_localize_official_text("ЗАМЕДЛЕНИЕ + ОБРЫВ", ru),
            "SLOW + DROP"
        );
        assert_eq!(
            dpi_localize_official_text(
                "Провайдер подменяет ответы UDP DNS на заглушки или ложные NXDOMAIN/EMPTY/TIMEOUT",
                ru
            ),
            "Your ISP substitutes UDP DNS responses with stubs or fake NXDOMAIN/EMPTY/TIMEOUT"
        );
        assert_eq!(
            dpi_localize_official_text("У 3 сайтов обнаружен DNS FAIL", ru),
            "DNS FAIL detected on 3 sites"
        );
        assert_eq!(
            dpi_localize_official_text("DNS: 194.0.5.3: выход н/д", ru),
            "DNS: 194.0.5.3: exit n/a"
        );
        assert_eq!(
            dpi_localize_official_text("НЕДОСТУПНО", true),
            "НЕДОСТУПНО"
        );
    }

    #[test]
    fn running_strategy_match_and_stop_bypass_wording() {
        let list = vec![
            "general (ALT).bat".to_string(),
            "general (ALT14).bat".to_string(),
        ];
        assert_eq!(
            match_running_strategy(&list, Some("general (ALT14)")),
            Some("general (ALT14).bat".to_string())
        );
        assert_eq!(
            match_running_strategy(&list, Some("GENERAL (ALT14).BAT")),
            Some("general (ALT14).bat".to_string())
        );
        assert_eq!(match_running_strategy(&list, Some("unknown")), None);
        assert_eq!(match_running_strategy(&list, None), None);

        let (kind, text) = stop_bypass_result(true, 0, true, false);
        assert!(matches!(kind, NoticeKind::Success));
        assert!(text.contains("Обход остановлен"));
        assert!(!text.contains("Служба удалена"));
        let (_, text_service) = stop_bypass_result(true, 0, true, true);
        assert!(text_service.contains("Служба удалена"));
        let (_, text_en) = stop_bypass_result(false, 0, true, false);
        assert_eq!(text_en, "Bypass stopped. The driver was unloaded.");
    }

    #[test]
    fn native_stage_and_journal_events_are_localized() {
        use dpi_native::{NativeEvent, StageCode};
        assert_eq!(
            native_stage_text(&StageCode::DnsUdp, false),
            "DNS: checking UDP servers"
        );
        assert_eq!(
            native_stage_text(
                &StageCode::Sni {
                    asn: "AS1".into(),
                    ip: "1.2.3.4".into()
                },
                true
            ),
            "Белые SNI: AS1 (1.2.3.4)"
        );
        assert_eq!(
            native_event_text(
                &NativeEvent::TelegramDc { ok: 2, total: 5 },
                false
            ),
            "Telegram DC: 2/5 available"
        );
        assert_eq!(
            native_event_text(
                &NativeEvent::DnsHijack("rutor.info".into()),
                true
            ),
            "DNS подмена: rutor.info"
        );
    }

    #[test]
    fn official_proxy_log_line_is_parsed() {
        let entry = LogEntry::from_proxy_line(
            "2026-12-16 23:00:00  INFO   tg_mtproto_proxy  proxy started",
        );
        assert_eq!(entry.ts, "2026-12-16 23:00:00");
        assert_eq!(entry.tag, "INFO");
        assert!(entry.kind == LogKind::App);
        assert!(entry.text.contains("proxy started"));
    }

    #[test]
    fn official_proxy_log_warning_and_error_levels() {
        let warn = LogEntry::from_proxy_line(
            "2026-12-16 23:00:01  WARNING  root  retry later",
        );
        assert_eq!(warn.tag, "WARN");
        assert!(warn.kind == LogKind::App);
        let err = LogEntry::from_proxy_line(
            "2026-12-16 23:00:02  ERROR  tg_ws_proxy  failed",
        );
        assert_eq!(err.tag, "ERROR");
        assert!(err.kind == LogKind::App);
    }

    #[test]
    fn official_proxy_log_unrecognized_line_is_raw() {
        let entry = LogEntry::from_proxy_line("Traceback (most recent call last):");
        assert!(entry.kind == LogKind::Raw);
        assert_eq!(entry.tag, "proxy");
    }

    #[test]
    fn native_manager_log_line_is_parsed() {
        let entry = LogEntry::from_plain(
            "2026-12-16 23:00:00 [native] direct WS connected",
        )
        .expect("native line");
        assert_eq!(entry.ts, "2026-12-16 23:00:00");
        assert_eq!(entry.tag, "native");
        assert_eq!(entry.text, "direct WS connected");
    }

    #[test]
    fn proxy_manager_event_filter() {
        assert!(is_tgproxy_log_line(
            "[INFO] Native Telegram proxy started."
        ));
        assert!(is_tgproxy_log_line(
            "[INFO] tg-ws-proxy config saved (changed=true)."
        ));
        assert!(!is_tgproxy_log_line(
            "[INFO] Strategy service started."
        ));
    }

    #[test]
    fn native_bad_handshake_line_detection() {
        assert!(is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] bad client handshake (wrong secret or protocol)"
        ));
        assert!(!is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] direct WS connected"
        ));
        assert!(!is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] stopped"
        ));
        // The UI's own warning line must never re-trigger the detector.
        assert!(!is_native_bad_handshake_line(
            "[WARN] Native Telegram proxy: bad client handshake (wrong secret or port)."
        ));
    }

    #[test]
    fn legacy_app_log_filter_keeps_only_app_events() {
        let app = LogEntry {
            ts: "2026-12-17 12:00:00".into(),
            tag: "UI".into(),
            kind: LogKind::App,
            text: "Toggle “Interface scale” switched.".into(),
        };
        assert!(plain_app_entry_allowed(&app));
        let user_list = LogEntry {
            ts: "2026-12-17 12:00:01".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "User list saved: lists\\list-general-user.txt".into(),
        };
        assert!(plain_app_entry_allowed(&user_list));
        let zapret = LogEntry {
            ts: "2026-12-17 12:00:02".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "File check 1.10.0: missing=0 modified=0".into(),
        };
        assert!(!plain_app_entry_allowed(&zapret));
        let raw = LogEntry {
            ts: "2026-12-17 12:00:03".into(),
            tag: "BAT".into(),
            kind: LogKind::Raw,
            text: "service.bat install".into(),
        };
        assert!(!plain_app_entry_allowed(&raw));
        let tg = LogEntry {
            ts: "2026-12-17 12:00:04".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "tg-ws-proxy started.".into(),
        };
        assert!(!plain_app_entry_allowed(&tg));
        let dpi = LogEntry {
            ts: "2026-12-17 12:00:05".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "DPI Detector official module installed.".into(),
        };
        assert!(!plain_app_entry_allowed(&dpi));
    }

    #[test]
    fn modal_ignores_the_click_that_opened_it() {
        // A dialog that just opened (or replaced another one) is on its first
        // frame: an outside click must not dismiss it immediately.
        assert!(!super::dialogs::modal_allows_outside_click(false, 0, 0));
        assert!(!super::dialogs::modal_allows_outside_click(true, 1, 2));
        // The dialog was already open on the previous frame: outside click closes.
        assert!(super::dialogs::modal_allows_outside_click(true, 1, 1));
    }

    #[test]
    fn dpi_controls_follow_engine_and_module_presence() {
        assert!(super::dpi_page::dpi_controls_available("native", false));
        assert!(super::dpi_page::dpi_controls_available("native", true));
        assert!(!super::dpi_page::dpi_controls_available("official", false));
        assert!(super::dpi_page::dpi_controls_available("official", true));
    }

    #[test]
    fn cleanup_buttons_require_idle_and_no_hide() {
        assert!(super::settings_page::cleanup_actions_available(false, false));
        assert!(!super::settings_page::cleanup_actions_available(true, false));
        assert!(!super::settings_page::cleanup_actions_available(false, true));
        assert!(!super::settings_page::cleanup_actions_available(true, true));
    }

    #[test]
    fn module_progress_never_reports_false_100_percent() {
        let (raw_tx, rx) = mpsc::channel::<Msg>();
        let tx = UiSender::new(raw_tx, Arc::new(Mutex::new(None)));
        send_tg_progress(&tx, "download", Some(1.0));
        send_dpi_progress(&tx, "download", Some(1.0));
        send_integrity_progress(&tx, "download", Some(1.0));
        send_integrity_progress(&tx, "hash", Some(1.0));
        send_list_progress(&tx, false, Some(1.0));
        let mut determinate = 0;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Progress { value, .. } => {
                    determinate += 1;
                    assert!(value > 0.0 && value < 1.0, "value={value}");
                }
                Msg::ProgressIndeterminate(_) => {}
                _ => panic!("unexpected message"),
            }
        }
        assert_eq!(determinate, 5);

        send_tg_progress(&tx, "download", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Download)) => {}
            _ => panic!("download without total must be indeterminate"),
        }
        send_tg_progress(&tx, "verify", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Verify)) => {}
            _ => panic!("verify stage must be indeterminate"),
        }
        send_integrity_progress(&tx, "extract", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::Integrity(ModulePhase::Extract)) => {}
            _ => panic!("extract stage must be indeterminate"),
        }
        send_list_progress(&tx, true, None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::ListUpdate {
                hosts: true,
                phase: ModulePhase::Download,
            }) => {}
            _ => panic!("list stage without total must be indeterminate"),
        }
    }
