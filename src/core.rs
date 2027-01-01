// Core (non-UI) logic for the Rust port of ZapretDeck.
// Everything here shells out to the original zapret .bat/.ps1 files or reads
// their state files / the registry. The bypass logic itself is never re-implemented.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_ACCESS_DENIED: u32 = 5;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WINDOW_TITLE: &str = concat!("ZapretDeck ", env!("CARGO_PKG_VERSION"));
pub const APP_NAME: &str = "ZapretDeck";


// ===================== Core subsystems (src/core/) =====================
mod action_log;
mod backups;
mod changelog;
mod crypto;
mod dns_fix;
mod dpi_diagnosis;
mod env;
mod fakes;
mod fsutil;
mod hide;
mod http;
mod integrity;
mod lists_sync;
mod logs;
mod net_strategies;
mod netinfo;
mod ops;
mod platform;
mod process;
mod profile;
mod services;
mod settings;
mod status;
mod support_report;
mod sync;
mod test_results;
mod update_core;
mod watchdog;
mod watchdog_history;
mod watchdog_rule;
mod watchdog_targets;
mod zip;

// Re-export subsystem items at the `core::` root so callers and tests
// continue to use `core::<item>` without module paths.
pub(crate) use action_log::*;
pub(crate) use backups::*;
pub(crate) use changelog::*;
pub(crate) use crypto::*;
pub(crate) use dns_fix::*;
pub(crate) use dpi_diagnosis::*;
pub(crate) use env::*;
pub(crate) use fakes::*;
pub(crate) use fsutil::*;
pub(crate) use hide::*;
pub(crate) use http::*;
pub(crate) use integrity::*;
pub(crate) use lists_sync::*;
pub(crate) use logs::*;
pub(crate) use net_strategies::*;
pub(crate) use netinfo::*;
pub(crate) use ops::*;
pub(crate) use platform::*;
pub(crate) use process::*;
pub(crate) use profile::*;
pub(crate) use services::*;
pub(crate) use settings::*;
pub(crate) use support_report::*;
pub(crate) use status::*;
pub(crate) use sync::*;
pub(crate) use test_results::*;
pub(crate) use update_core::*;
pub(crate) use watchdog::*;
pub(crate) use watchdog_history::*;
pub(crate) use watchdog_rule::*;
pub(crate) use watchdog_targets::*;
pub(crate) use zip::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};

    static TMP_ID: AtomicUsize = AtomicUsize::new(0);

    fn temp_base(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "zapret-rust-test-{tag}-{}-{}",
            std::process::id(),
            TMP_ID.fetch_add(1, AOrdering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write_bat(base: &Path, text: &str) {
        fs::write(base.join("service.bat"), text).unwrap();
    }

    #[test]
    fn profile_detection_for_all_families() {
        let b18 = temp_base("p18");
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nset /p menu_choice=Enter choice (0-8):\r\nset /p \"choice=Input file index (number): \"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        let p18 = ZapretProfile::detect_dir(&b18);
        assert_eq!(p18.game_filter, GameFilterKind::BinFlag);
        assert_eq!(p18.ipset, IpSetKind::LegacyTwoState);
        assert!(!p18.has_tests && !p18.has_hosts_update && !p18.has_active_fakes);
        assert!(!p18.has_youtube_ws && !p18.has_check_updates_flag);
        assert_eq!(p18.main_prompt, "Enter choice (");
        assert_eq!(p18.strategy_prompt, "Input file index");

        let b19 = temp_base("p19");
        fs::create_dir_all(b19.join("bin")).unwrap();
        write_bat(
            &b19,
            "set \"LOCAL_VERSION=1.9.0\"\r\nset /p menu_choice=Enter choice (0-8):\r\nset /p \"choice=Input file index (number): \"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^203\\.0\\.113\\.113/32$\"\r\n",
        );
        let p19 = ZapretProfile::detect_dir(&b19);
        assert_eq!(p19.game_filter, GameFilterKind::BinFlag);
        assert_eq!(p19.ipset, IpSetKind::Modern);
        assert!(!p19.has_tests && !p19.has_hosts_update && !p19.has_active_fakes);
        assert!(!p19.has_youtube_ws);
        assert_eq!(p19.main_prompt, "Enter choice (");
        assert_eq!(p19.strategy_prompt, "Input file index");

        let b110 = temp_base("p110");
        fs::create_dir_all(b110.join("utils")).unwrap();
        fs::write(b110.join("utils").join("test zapret.ps1"), "").unwrap();
        write_bat(
            &b110,
            "set \"LOCAL_VERSION=1.10.0\"\r\nset /p menu_choice=   Select option (0-12): \r\nset /p \"choice=Input option (0-!count!, default: 0): \"\r\nset /p \"replace_choice=Enter choice: \"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nfindstr /C:\"203.0.113.113/32\"\r\nif exist \"%~dp0utils\\check_updates.enabled\"\r\n:hosts_update\r\n:replace_active_fakes\r\n",
        );
        let p110 = ZapretProfile::detect_dir(&b110);
        assert_eq!(p110.game_filter, GameFilterKind::SingleLine);
        assert_eq!(p110.ipset, IpSetKind::Modern);
        assert!(p110.has_tests && p110.has_hosts_update && p110.has_active_fakes);
        assert!(!p110.has_youtube_ws);
        assert!(p110.has_check_updates_flag);
        assert_eq!(p110.main_prompt, "Select option (0-");
        assert_eq!(p110.strategy_prompt, "Input option (0-");

        let b20 = temp_base("p20");
        fs::create_dir_all(b20.join("utils")).unwrap();
        fs::write(b20.join("utils").join("test zapret.ps1"), "").unwrap();
        write_bat(
            &b20,
            "set \"LOCAL_VERSION=2.0.0\"\r\nset /p \"menu_choice=   Select option (0-13): \"\r\nset /p \"choice=Select option (0-!count!, default: 0): \"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n:save_game_filter_settings\r\nfindstr /C:\"203.0.113.113/32\"\r\n:hosts_update\r\n:replace_active_fakes\r\n:youtube_ws_switch\r\nif exist utils\\check_updates.enabled\r\n",
        );
        let p20 = ZapretProfile::detect_dir(&b20);
        assert_eq!(p20.game_filter, GameFilterKind::KeyValue);
        assert_eq!(p20.ipset, IpSetKind::Modern);
        assert!(p20.has_tests && p20.has_hosts_update && p20.has_active_fakes);
        assert!(p20.has_youtube_ws && p20.has_check_updates_flag);
        assert_eq!(p20.main_prompt, "Select option (0-");
        assert_eq!(p20.strategy_prompt, ", default: 0)");

        for b in [b18, b19, b110, b20] {
            let _ = fs::remove_dir_all(b);
        }
    }

    #[test]
    fn game_filter_adapters_use_version_format() {
        let b18 = temp_base("gf18");
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nset \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\n",
        );
        assert!(write_game_filter_at(&b18, 3, "1024-65535", "1024-65535"));
        assert_eq!(read_game_filter_at(&b18).mode, 3);
        assert!(b18.join("bin").join("game_filter.enabled").is_file());
        assert!(write_game_filter_at(&b18, 0, "1024-65535", "1024-65535"));
        assert!(!b18.join("bin").join("game_filter.enabled").exists());
        assert_eq!(read_game_filter_at(&b18).mode, 0);

        let b110 = temp_base("gf110");
        fs::create_dir_all(b110.join("utils")).unwrap();
        write_bat(
            &b110,
            "set \"LOCAL_VERSION=1.10.0\"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        assert!(write_game_filter_at(&b110, 2, "1-2", "3-4"));
        assert_eq!(
            fs::read_to_string(b110.join("utils").join("game_filter.enabled")).unwrap(),
            "udp\r\n"
        );
        assert_eq!(read_game_filter_at(&b110).mode, 2);
        assert!(write_game_filter_at(&b110, 0, "1024-65535", "1024-65535"));
        assert!(!b110.join("utils").join("game_filter.enabled").exists());
        assert_eq!(read_game_filter_at(&b110).mode, 0);

        let b20 = temp_base("gf20");
        fs::create_dir_all(b20.join("utils")).unwrap();
        write_bat(
            &b20,
            "set \"LOCAL_VERSION=2.0.0\"\r\nset \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n",
        );
        assert!(write_game_filter_at(&b20, 1, "2000-3000", "4000-5000"));
        let st = read_game_filter_at(&b20);
        assert_eq!(st.mode, 1);
        assert_eq!(st.tcp, "2000-3000");
        assert_eq!(st.udp, "4000-5000");

        for b in [b18, b110, b20] {
            let _ = fs::remove_dir_all(b);
        }
    }

    #[test]
    fn legacy_ipset_two_state_roundtrip() {
        let b18 = temp_base("ip18");
        fs::create_dir_all(b18.join("lists")).unwrap();
        fs::create_dir_all(b18.join("bin")).unwrap();
        write_bat(
            &b18,
            "set \"LOCAL_VERSION=1.8.0\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        let env = Env { base: b18.clone() };
        let list = env.lists().join("ipset-all.txt");
        let backup = env.lists().join("ipset-all.txt.backup");
        fs::write(&list, "1.2.3.0/24\r\n").unwrap();
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "loaded");

        assert!(set_ipsets(&env, "none"));
        assert!(fs::read_to_string(&list).unwrap().contains("0.0.0.0/32"));
        assert_eq!(fs::read_to_string(&backup).unwrap().trim(), "1.2.3.0/24");
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "none");

        assert!(set_ipsets(&env, "loaded"));
        assert_eq!(fs::read_to_string(&list).unwrap().trim(), "1.2.3.0/24");
        assert!(!backup.exists());
        let profile = ZapretProfile::detect(&env);
        assert_eq!(read_ipset(&env, &profile), "loaded");
        let _ = fs::remove_dir_all(b18);
    }

    #[test]
    fn menu_strategy_index_matches_printed_list() {
        let old = "Pick one of the options:\r\n1. general (ALT).bat\r\n10. general (ALT2).bat\r\n2. general (ALT10).bat\r\n";
        assert_eq!(
            menu_strategy_index(old, "general (ALT10).bat").as_deref(),
            Some("2")
        );
        let new = "  1. general (ALT).bat\r\n  2. general (ALT2).bat\r\n  3. general (ALT10).bat\r\n";
        assert_eq!(
            menu_strategy_index(new, "general (ALT10).bat").as_deref(),
            Some("3")
        );
        assert_eq!(menu_strategy_index(new, "missing.bat"), None);
    }

    #[test]
    fn parse_legacy_110_report_without_header() {
        let base = temp_base("rep110");
        let std_file = base.join("test_results_2026-01-02_03-04-05.txt");
        fs::write(
            &std_file,
            "Config: general.bat (Type: standard)\r\n=== ANALYTICS ===\r\ngeneral.bat : HTTP OK: 3, ERR: 0, UNSUP: 0, Ping OK: 2, Fail: 0\r\nBest strategy: general.bat\r\n",
        )
        .unwrap();
        let r = parse_test_report(&std_file).unwrap();
        assert!(r.complete);
        assert_eq!(r.kind, "standard");
        assert_eq!(r.best.as_deref(), Some("general.bat"));
        assert_eq!(r.strategies.len(), 1);
        assert_eq!(r.tested, 1);
        assert_eq!(r.total, 1);

        let dpi_file = base.join("test_results_2026-01-02_03-10-00.txt");
        fs::write(
            &dpi_file,
            "Config: general.bat (Type: dpi)\r\n=== ANALYTICS ===\r\ngeneral.bat : OK: 2, FAIL: 1, UNSUP: 0, BLOCKED: 1\r\nBest strategy: general.bat\r\n",
        )
        .unwrap();
        let r = parse_test_report(&dpi_file).unwrap();
        assert!(r.complete);
        assert_eq!(r.kind, "dpi");
        assert_eq!(r.strategies.len(), 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn menu_responder_install_flow_old_and_new() {
        // 1.8/1.9 prompts: Enter choice + Input file index.
        let mut old = MenuResponder::new(
            vec![
                ("Enter choice (".into(), "1".into()),
                ("Enter choice (".into(), "0".into()),
            ],
            vec![("Press any key to continue".into(), "".into())],
        )
        .on_prompt(
            "Input file index",
            Box::new(|| "2".into()),
        );
        assert_eq!(old.feed("Enter choice (0-8): "), Some("1".into()));
        assert_eq!(
            old.feed("1. a.bat\r\n2. b.bat\r\nInput file index (number): "),
            Some("2".into())
        );
        assert_eq!(old.feed("Press any key to continue . . ."), Some("".into()));
        assert_eq!(old.feed("Enter choice (0-8): "), Some("0".into()));

        // 2.0 prompts: both menus share "Select option (0-"; the install
        // prompt is distinguished by ", default: 0)".
        let mut new = MenuResponder::new(
            vec![
                ("Select option (0-".into(), "1".into()),
                ("Select option (0-".into(), "0".into()),
            ],
            vec![("Press any key to continue".into(), "".into())],
        )
        .on_prompt(", default: 0)", Box::new(|| "3".into()));
        assert_eq!(new.feed("Select option (0-13): "), Some("1".into()));
        assert_eq!(
            new.feed("  1. a.bat\r\n  3. c.bat\r\nSelect option (0-2, default: 0): "),
            Some("3".into())
        );
        assert_eq!(new.feed("Select option (0-13): "), Some("0".into()));
    }

    fn run_fake_diagnostics(bat: &str, conflict: Option<&str>, cache: &str) -> String {
        let base = temp_base("diag");
        write_bat(&base, bat);
        let env = Env { base: base.clone() };
        let raw = Arc::new(Mutex::new(String::new()));
        let raw_log = raw.clone();
        let mut log = |s: &str| {
            let mut r = raw_log.lock().unwrap();
            r.push_str(s);
            r.push('\n');
        };
        let conflicts_called = Arc::new(AtomicBool::new(false));
        let conflicts_flag = conflicts_called.clone();
        let conflict_answer = conflict.map(|s| s.to_string());
        let ask_conflicts = Box::new(move |_raw: &str| {
            conflicts_flag.store(true, AOrdering::SeqCst);
            conflict_answer.clone().unwrap_or_else(|| "N".to_string())
        });
        let cache_answer = cache.to_string();
        let ask_cache = Box::new(move |_raw: &str| cache_answer.clone());
        let cancel = AtomicBool::new(false);
        let code = diagnostics(&env, &mut log, &cancel, ask_conflicts, ask_cache);
        let out = raw.lock().unwrap().clone();
        assert_eq!(code, 0, "output: {out}");
        if conflict.is_none() {
            assert!(!conflicts_called.load(AOrdering::SeqCst));
        } else {
            assert!(conflicts_called.load(AOrdering::SeqCst));
        }
        let _ = fs::remove_dir_all(base);
        out
    }

    #[test]
    fn diagnostics_prompts_old_18() {
        let bat = "@echo off\r\nif \"%~1\"==\"admin\" goto menu\r\nexit /b 0\r\n:menu\r\nset /p menu_choice=Enter choice (0-8):\r\nif \"%menu_choice%\"==\"4\" goto service_diagnostics\r\nif \"%menu_choice%\"==\"0\" exit /b 0\r\ngoto menu\r\n:service_diagnostics\r\necho Diagnostics output\r\nset /p \"CHOICE=Do you want to clear the Discord cache? (Y/N) (default: Y)  \"\r\necho cache_reply=%CHOICE%\r\npause\r\ngoto menu\r\n";
        let out = run_fake_diagnostics(bat, None, "N");
        assert!(out.contains("Diagnostics output"), "output: {out}");
        assert!(out.contains("cache_reply=N"), "output: {out}");
    }

    #[test]
    fn diagnostics_prompts_new_20() {
        let bat = "@echo off\r\nset \"LOCAL_VERSION=2.0.0\"\r\nif \"%~1\"==\"admin\" goto menu\r\nexit /b 0\r\n:menu\r\nset /p \"menu_choice=   Select option (0-13): \"\r\nif \"%menu_choice%\"==\"12\" goto service_diagnostics\r\nif \"%menu_choice%\"==\"0\" exit /b 0\r\ngoto menu\r\n:service_diagnostics\r\necho Diagnostics output\r\nset /p \"CHOICE=Do you want to remove these conflicting services? (Y/N) (default: N) \"\r\necho conflict_reply=%CHOICE%\r\nset /p \"CHOICE=Do you want to clear the Discord cache (Stable, PTB, Canary, Development)? (Y/N) (default: Y) \"\r\necho cache_reply=%CHOICE%\r\npause\r\ngoto menu\r\n";
        let out = run_fake_diagnostics(bat, Some("Y"), "N");
        assert!(out.contains("Diagnostics output"), "output: {out}");
        assert!(out.contains("conflict_reply=Y"), "output: {out}");
        assert!(out.contains("cache_reply=N"), "output: {out}");
    }

    fn fake_report(
        file: &str,
        kind: &str,
        epoch: i64,
        tested: u32,
        total: u32,
        best: &str,
        rows: &[(&str, f64)],
    ) -> TestReport {
        TestReport {
            file: file.into(),
            started: "2026-12-18 20:48:52".into(),
            epoch,
            kind: kind.into(),
            tested,
            total,
            strategies: rows
                .iter()
                .map(|(name, frac)| ReportStrategy {
                    name: (*name).into(),
                    frac: *frac,
                    detail: String::new(),
                })
                .collect(),
            complete: true,
            best: Some(best.into()),
        }
    }

    #[test]
    fn combined_scores_count_missing_suite_as_zero() {
        let std = fake_report(
            "s.txt",
            "standard",
            100,
            23,
            24,
            "general (ALT11).bat",
            &[
                ("general (ALT14).bat", 1.0),
                ("general (SIMPLE FAKE).bat", 1.0),
            ],
        );
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "general (ALT14).bat",
            &[
                ("general (ALT14).bat", 0.95),
                ("general (SIMPLE FAKE).bat", 0.79),
                ("general (ALT10).bat", 0.98),
            ],
        );
        let scores = scores_from_reports(Some(&std), Some(&dpi));
        assert_eq!(
            scores.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec![
                "general (ALT14).bat",
                "general (SIMPLE FAKE).bat",
                "general (ALT10).bat"
            ]
        );
        let a14 = &scores[0];
        assert!(a14.has_t1 && a14.has_t2);
        assert!((a14.total - 97.5).abs() < 1e-9);
        let a10 = &scores[2];
        assert!(!a10.has_t1 && a10.has_t2);
        assert!((a10.t2 - 98.0).abs() < 1e-9);
        // Missing HTTP suite contributes 0%, so 98% DPI becomes 49% total.
        assert!((a10.total - 49.0).abs() < 1e-9);
        assert!((scores[1].total - 89.5).abs() < 1e-9);

        // A single-suite run keeps using the only available share.
        let dpi_only = scores_from_reports(None, Some(&dpi));
        let only_a10 = dpi_only
            .iter()
            .find(|s| s.name == "general (ALT10).bat")
            .unwrap();
        assert!(!only_a10.has_t1 && only_a10.has_t2);
        assert!((only_a10.total - 98.0).abs() < 1e-9);
    }

    #[test]
    fn combined_run_counts_only_strategies_in_both_suites() {
        let std = fake_report(
            "s.txt",
            "standard",
            100,
            23,
            24,
            "A",
            &[("A", 1.0), ("B", 0.8)],
        );
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "A",
            &[("A", 0.9), ("B", 0.94), ("C", 0.98)],
        );
        let reports = vec![std, dpi];
        let run = make_run(RunKind::All, Some(0), Some(1), false, &reports);
        assert_eq!(run.tested, 2);
        assert_eq!(run.total, 24);
        assert_eq!(run.http_counts, Some((23, 24)));
        assert_eq!(run.dpi_counts, Some((24, 24)));
        assert_eq!(
            run.strategies
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "B", "C"]
        );
        let c = run.strategies.iter().find(|s| s.name == "C").unwrap();
        assert!(!c.has_t1 && c.has_t2);
        assert!((c.total - 49.0).abs() < 1e-9);
        // The history block and the result dialog/notification agree.
        let scores = scores_from_reports(Some(&reports[0]), Some(&reports[1]));
        assert_eq!(scores[0].name, run.strategies[0].name);
        let c_score = scores.iter().find(|s| s.name == "C").unwrap();
        assert!((c_score.total - c.total).abs() < 1e-9);
    }

    #[test]
    fn single_suite_run_keeps_counts_and_share() {
        let dpi = fake_report(
            "d.txt",
            "dpi",
            200,
            24,
            24,
            "A",
            &[("A", 0.9), ("B", 0.8)],
        );
        let reports = vec![dpi];
        let run = make_run(RunKind::Dpi, None, Some(0), false, &reports);
        assert_eq!(run.tested, 24);
        assert_eq!(run.total, 24);
        assert_eq!(run.http_counts, None);
        assert_eq!(run.dpi_counts, Some((24, 24)));
        assert!((run.strategies[0].total - 90.0).abs() < 1e-9);
        assert!((run.strategies[1].total - 80.0).abs() < 1e-9);
    }

    #[test]
    fn elevated_task_xml_has_required_privileges_and_trigger() {
        let run = elevated_task_xml(r"C:\zapret\ZapretDeck.exe", "", false);
        assert!(run.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(run.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(run.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(run.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(run.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(run.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(run.contains("<Command>C:\\zapret\\ZapretDeck.exe</Command>"));
        assert!(run.contains("<WorkingDirectory>C:\\zapret</WorkingDirectory>"));
        assert!(!run.contains("<LogonTrigger>"));
        assert!(!run.contains("<Arguments>"));

        let auto = elevated_task_xml(r"C:\zapret\ZapretDeck.exe", "--background", true);
        assert!(auto.contains("<LogonTrigger>"));
        assert!(auto.contains("<Arguments>--background</Arguments>"));
        // XML special characters are escaped.
        let odd = elevated_task_xml(r"C:\A & B\ZapretDeck.exe", "--background", true);
        assert!(odd.contains("C:\\A &amp; B\\ZapretDeck.exe"));
        assert!(!odd.contains("& B"));
    }

    #[test]
    fn service_image_matches_normalizes_registry_paths() {
        let expected = Path::new(r"C:\zapret\bin\WinDivert64.sys");
        assert!(service_image_matches(
            Some(r"\??\C:\zapret\bin\WinDivert64.sys"),
            expected
        ));
        assert!(service_image_matches(
            Some("\"c:\\ZAPRET\\bin\\windivert64.sys\""),
            expected
        ));
        assert!(service_image_matches(
            Some(r"C:/zapret/bin/WinDivert64.sys"),
            expected
        ));
        // A driver service left over from another folder must not match.
        assert!(!service_image_matches(
            Some(r"\??\C:\Users\me\Projects\zapretdeck\target\release\bin\WinDivert64.sys"),
            expected
        ));
        assert!(!service_image_matches(
            Some(r"C:\zapret\bin\Monkey64.sys"),
            expected
        ));
        assert!(!service_image_matches(None, expected));
        assert!(!service_image_matches(Some(""), expected));
    }

    #[test]
    fn extract_zip_roundtrip_and_rejects_traversal() {
        use std::io::Write as _;
        let root = temp_base("zip");
        let zip_path = root.join("archive.zip");
        {
            let file = fs::File::create(&zip_path).unwrap();
            let mut w = ::zip::ZipWriter::new(file);
            let opts = ::zip::write::SimpleFileOptions::default()
                .compression_method(::zip::CompressionMethod::Deflated);
            w.start_file("top/file.txt", opts).unwrap();
            w.write_all(b"hello zip").unwrap();
            w.add_directory("empty", opts).unwrap();
            w.finish().unwrap();
        }
        let out = root.join("out");
        extract_zip(&zip_path, &out).unwrap();
        assert_eq!(
            fs::read(out.join("top").join("file.txt")).unwrap(),
            b"hello zip"
        );
        assert!(out.join("empty").is_dir());
        // Traversal entries are rejected and never written outside `dest`.
        let bad = root.join("bad.zip");
        {
            let file = fs::File::create(&bad).unwrap();
            let mut w = ::zip::ZipWriter::new(file);
            let opts = ::zip::write::SimpleFileOptions::default();
            w.start_file("../evil.txt", opts).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let out2 = root.join("out2");
        assert!(extract_zip(&bad, &out2).is_err());
        assert!(!root.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn shortcut_roundtrip_uses_com() {
        let root = temp_base("shortcut");
        let exe = root.join("ZapretDeck.exe");
        fs::write(&exe, b"MZ").unwrap();
        let lnk = root.join("ZapretDeck.lnk");
        assert!(create_shortcut_at(&exe, &lnk));
        assert!(lnk.is_file());
        let target = shortcut_target(&lnk).expect("shortcut target");
        // The shell link may store/resolve 8.3 short names (for example when
        // TEMP is `%USERPROFILE%\AppData\Local\Temp` on a CI runner whose
        // profile name is longer than 8 characters), so compare the resolved
        // long paths rather than the raw spelling.
        let norm = |p: &Path| -> String {
            fs::canonicalize(p)
                .unwrap_or_else(|_| p.to_path_buf())
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_lowercase()
                .replace('/', "\\")
        };
        assert_eq!(norm(&target), norm(&exe));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_script_must_exists_inside_utils() {
        let base = temp_base("test-script");
        fs::create_dir_all(base.join("utils")).unwrap();
        let env = Env { base: base.clone() };
        assert!(validated_test_script(&env).is_err());
        fs::write(base.join("utils").join("test zapret.ps1"), "").unwrap();
        assert!(validated_test_script(&env).is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn port_owner_finds_listening_socket_pid() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (pid, _) = port_owner(port).expect("owner of listening port");
        assert_eq!(pid, std::process::id());
        drop(listener);
    }

    #[test]
    fn hosts_append_replace_restore_with_backups() {
        let root = temp_base("hosts");
        let hosts = root.join("hosts");
        let backups = root.join("backups");
        fs::write(&hosts, "# header\r\n127.0.0.1 localhost\r\n").unwrap();
        let list = "# list comment\n149.154.167.220 my.telegram.org\n149.154.167.220 desktop.telegram.org\n127.0.0.1  LOCALHOST\n";
        // Existing entries (case/space-insensitive) and comments are skipped.
        assert_eq!(
            hosts_new_lines_at(&hosts, list),
            vec![
                "149.154.167.220 my.telegram.org",
                "149.154.167.220 desktop.telegram.org"
            ]
        );
        assert_eq!(update_hosts_append_at(&hosts, &backups, list).unwrap(), 2);
        let text = fs::read_to_string(&hosts).unwrap();
        assert!(text.starts_with("# header\r\n127.0.0.1 localhost\r\n"));
        assert!(text.contains("149.154.167.220 my.telegram.org\r\n"));
        assert!(text.ends_with("\r\n"));
        // Second append adds nothing and makes no new backup.
        assert_eq!(update_hosts_append_at(&hosts, &backups, list).unwrap(), 0);
        let list1 = list_hosts_backups_at(&backups);
        assert_eq!(list1.len(), 1);
        assert_eq!(list1[0].reason, "add");
        assert_eq!(
            fs::read(&list1[0].path).unwrap(),
            b"# header\r\n127.0.0.1 localhost\r\n"
        );
        // Full replacement writes the list with CRLF and a trailing newline.
        let n =
            update_hosts_replace_at(&hosts, &backups, "1.1.1.1 a.example\n2.2.2.2 b.example\n")
                .unwrap();
        assert_eq!(n, 2);
        assert_eq!(
            fs::read_to_string(&hosts).unwrap(),
            "1.1.1.1 a.example\r\n2.2.2.2 b.example\r\n"
        );
        let list2 = list_hosts_backups_at(&backups);
        assert_eq!(list2[0].reason, "replace");
        // Restore the "add" backup: current hosts is saved as a restore backup.
        let add_backup = list2
            .iter()
            .find(|b| b.reason == "add")
            .unwrap()
            .path
            .clone();
        restore_hosts_from_backup_at(&hosts, &backups, &add_backup).unwrap();
        assert_eq!(fs::read(&hosts).unwrap(), fs::read(&add_backup).unwrap());
        let list3 = list_hosts_backups_at(&backups);
        assert_eq!(list3[0].reason, "restore");
        assert_eq!(
            fs::read(&list3[0].path).unwrap(),
            b"1.1.1.1 a.example\r\n2.2.2.2 b.example\r\n"
        );
        assert_eq!(list3[0].label.len(), 16);
        // Rotation keeps only the latest HOSTS_BACKUPS_KEEP copies.
        for _ in 0..12 {
            backup_hosts_at(&hosts, &backups, "add").unwrap();
        }
        assert_eq!(list_hosts_backups_at(&backups).len(), HOSTS_BACKUPS_KEEP);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_silent_elevation_roundtrip() {
        let base = temp_base("settings-silent");
        let old = std::env::var_os("APPDATA");
        std::env::set_var("APPDATA", &base);
        let mut s = Settings::default();
        assert!(!s.silent_elevation);
        s.silent_elevation = true;
        s.start_with_windows = true;
        s.save();
        let loaded = Settings::load();
        assert!(loaded.silent_elevation);
        assert!(loaded.start_with_windows);
        match old {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }
}
