//! Persistent application settings (`settings-rust.ini`) and update history.
//!
//! Defines the `Settings` struct with defaults and backward-compatible INI loading/saving.
//! All fields are plain values; unknown keys are ignored on load.
use super::*;

// ===================== Settings =====================
#[derive(Clone, Default)]
pub struct HistoryEntry {
    pub ts: String,
    pub strategy: String,
    pub t1: String,
    pub t2: String,
    pub total: String,
}

#[derive(Clone)]
pub struct Settings {
    pub theme: String, // "Light" | "Dark" (standard) | "Moon" | "Ink" (themed)
    pub lang: String,  // "ru" | "en"
    pub game_mode: u8, // 0 disabled, 1 tcp, 2 udp, 3 all
    pub gf_tcp: String,
    pub gf_udp: String,
    pub start_with_windows: bool,
    // Launch with administrator rights without a UAC prompt through Windows
    // Task Scheduler tasks (also used for the "Start with Windows" logon task).
    pub silent_elevation: bool,
    // Update mode: "off" | "notify" | "auto". The older auto_update /
    // update_check fields are kept in sync for the zapret utils flag and for
    // settings files written by previous builds.
    pub update_mode: String,
    pub auto_update: bool,
    pub auto_select: bool,
    pub auto_select_hours: u32,
    pub update_check: bool,
    pub update_check_hours: u32,
    // Run an update check shortly after app startup.
    pub update_check_on_startup: bool,
    pub create_backup: bool,
    pub keep_backups: u32,
    // ZapretDeck self-update policy (separate from zapret updates).
    // "off" | "notify" | "auto".
    pub manager_update_mode: String,
    pub manager_update_hours: u32,
    pub manager_update_on_startup: bool,
    pub manager_create_backup: bool,
    pub manager_keep_backups: u32,
    // What the window close button does: hide to the tray or exit the app.
    pub close_to_tray: bool,
    // Whether the one-time "close or tray" question has been answered.
    pub close_ask_done: bool,
    // Whether the first-run setup wizard was completed or skipped.
    pub onboarding_done: bool,
    // Step to resume the wizard at after an elevated relaunch (0 = first step).
    pub onboarding_step: u8,
    // Whether pages and lists can be scrolled by dragging with a mouse button.
    pub drag_scroll_by_mouse: bool,
    // Whether the left navigation menu is hidden to give more room to content.
    pub sidebar_collapsed: bool,
    // Hide WinDivert from anti-cheats using windivert-hide files downloaded
    // from the upstream repository (they are not embedded into the exe).
    pub hide_windivert: bool,
    // Show Windows tray balloons when the window is hidden/unfocused.
    pub tray_notifications: bool,
    // Persist the application log to rotating files under AppData.
    pub log_to_file: bool,
    // Persist the zapret log to logs\zapret.log with the same rotation.
    pub zapret_log_to_file: bool,
    // Persist the Telegram-proxy manager log (native engine + proxy service
    // events) to logs\tgproxy.log with the same rotation as app.log.
    pub tgproxy_log_to_file: bool,
    // Background integrity check after actions and on a schedule:
    // "daily" | "weekly" | "startup_weekly".
    pub integrity_auto: bool,
    pub integrity_schedule: String,
    // Paths manually marked as unrelated to zapret (relative, '/', folders
    // end with '/', lower-case).
    pub integrity_excluded: Vec<String>,
    // Telegram proxy engine: "official" (downloaded tg-ws-proxy) or "native"
    // (built-in Rust engine).
    pub tgproxy_engine: String,
    // Official Telegram proxy client (tg-ws-proxy) update policy, separate
    // from the zapret update settings.
    pub tgproxy_update_mode: String,
    pub tgproxy_update_hours: u32,
    pub tgproxy_update_on_startup: bool,
    pub tgproxy_keep_backups: u32,
    // DPI Detector: engine "native" (built-in Rust checks) or "official"
    // (downloaded Runnin4ik/dpi-detector module).
    pub dpi_engine: String,
    pub dpi_tests: String,
    pub dpi_domains: String,
    pub dpi_concurrency: u32,
    pub dpi_connect_timeout: f32,
    pub dpi_read_timeout: f32,
    pub dpi_ipv6: bool,
    pub dpi_proxy: String,
    pub dpi_verbose: bool,
    pub dpi_log_to_file: bool,
    pub dpi_log_display_lines: u32,
    pub ui_scale: u32,
    pub dpi_update_mode: String,
    pub dpi_update_hours: u32,
    pub dpi_update_on_startup: bool,
    pub dpi_keep_backups: u32,
    // Automatic cleanup of saved DPI reports and run history.
    pub dpi_reports_autoclean: bool,
    pub dpi_reports_keep_count: u32,
    pub dpi_reports_keep_days: u32,
    pub window_w: f32,
    pub window_h: f32,
    // Last application version whose "What's new" window was shown. Empty on
    // a fresh install, so new users do not get an update popup.
    pub last_seen_version: String,
    pub history: Vec<HistoryEntry>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "Light".into(),
            lang: if sys_lang_ru() { "ru".into() } else { "en".into() },
            game_mode: 0,
            gf_tcp: "1024-65535".into(),
            gf_udp: "1024-65535".into(),
            start_with_windows: false,
            silent_elevation: false,
            update_mode: "off".into(),
            auto_update: false,
            auto_select: false,
            auto_select_hours: 6,
            update_check: false,
            update_check_hours: 6,
            update_check_on_startup: true,
            create_backup: true,
            keep_backups: 3,
            manager_update_mode: "notify".into(),
            manager_update_hours: 6,
            manager_update_on_startup: true,
            manager_create_backup: true,
            manager_keep_backups: 3,
            close_to_tray: false,
            close_ask_done: false,
            onboarding_done: false,
            onboarding_step: 0,
            drag_scroll_by_mouse: false,
            sidebar_collapsed: false,
            hide_windivert: false,
            tray_notifications: true,
            log_to_file: false,
            zapret_log_to_file: false,
            tgproxy_log_to_file: false,
            integrity_auto: false,
            integrity_schedule: "daily".into(),
            integrity_excluded: Vec::new(),
            tgproxy_engine: "official".into(),
            tgproxy_update_mode: "off".into(),
            tgproxy_update_hours: 6,
            tgproxy_update_on_startup: true,
            tgproxy_keep_backups: 5,
            dpi_engine: "native".into(),
            dpi_tests: "0123".into(),
            dpi_domains: String::new(),
            dpi_concurrency: 20,
            dpi_connect_timeout: 8.0,
            dpi_read_timeout: 8.0,
            dpi_ipv6: false,
            dpi_proxy: String::new(),
            dpi_verbose: false,
            dpi_log_to_file: false,
            dpi_log_display_lines: 1500,
            ui_scale: 100,
            dpi_update_mode: "off".into(),
            dpi_update_hours: 6,
            dpi_update_on_startup: true,
            dpi_keep_backups: 3,
            dpi_reports_autoclean: true,
            dpi_reports_keep_count: 10,
            dpi_reports_keep_days: 30,
            window_w: 1120.0,
            window_h: 820.0,
            last_seen_version: String::new(),
            history: Vec::new(),
        }
    }
}

pub(crate) fn sys_lang_ru() -> bool {
    // Primary language id 0x19 == Russian (LANG_RUSSIAN).
    let lang = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
    if lang == 0x19 {
        return true;
    }
    for k in ["LANG", "LC_ALL", "LC_MESSAGES"] {
        if let Ok(v) = std::env::var(k) {
            if v.to_lowercase().starts_with("ru") {
                return true;
            }
        }
    }
    false
}

pub(crate) fn settings_path() -> PathBuf {
    let dir = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    dir.join("ZapretDeck").join("settings-rust.ini")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let path = settings_path();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => return s,
        };
        let mut mode_seen = false;
        let mut tg_mode_seen = false;
        let mut tg_hours_seen = false;
        let mut tg_startup_seen = false;
        let mut last_seen_seen = false;
        let mut onboarding_seen = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = match line.split_once('=') {
                Some(x) => x,
                None => continue,
            };
            match k.trim() {
                "theme" => {
                    let t = v.trim();
                    s.theme = match t {
                        "Light" | "Dark" | "Moon" | "Ink" => t.to_string(),
                        _ => "Light".to_string(),
                    };
                }
                "lang" => s.lang = v.trim().to_string(),
                "game_mode" => s.game_mode = v.trim().parse().unwrap_or(0),
                "gf_tcp" => s.gf_tcp = v.trim().to_string(),
                "gf_udp" => s.gf_udp = v.trim().to_string(),
                "start_with_windows" => s.start_with_windows = v.trim() == "1",
                "silent_elevation" => s.silent_elevation = v.trim() == "1",
                "update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                    mode_seen = true;
                }
                "auto_update" => s.auto_update = v.trim() == "1",
                "auto_select" => s.auto_select = v.trim() == "1",
                "auto_select_hours" => s.auto_select_hours = v.trim().parse().unwrap_or(6),
                "update_check" => s.update_check = v.trim() == "1",
                "update_check_hours" => {
                    s.update_check_hours = v.trim().parse().unwrap_or(6).max(1)
                }
                "update_check_on_startup" => {
                    s.update_check_on_startup = v.trim() == "1";
                }
                "create_backup" => s.create_backup = v.trim() == "1",
                "keep_backups" => {
                    s.keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "manager_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.manager_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "notify".into()
                    };
                }
                "manager_update_hours" => {
                    s.manager_update_hours = v.trim().parse().unwrap_or(6).clamp(1, 168)
                }
                "manager_update_on_startup" => {
                    s.manager_update_on_startup = v.trim() != "0"
                }
                "manager_create_backup" => {
                    s.manager_create_backup = v.trim() != "0"
                }
                "manager_keep_backups" => {
                    s.manager_keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "close_to_tray" => s.close_to_tray = v.trim() == "1",
                "close_ask_done" => s.close_ask_done = v.trim() == "1",
                "drag_scroll_by_mouse" => s.drag_scroll_by_mouse = v.trim() == "1",
                "sidebar_collapsed" => s.sidebar_collapsed = v.trim() == "1",
                "hide_windivert" => s.hide_windivert = v.trim() == "1",
                "tray_notifications" => {
                    s.tray_notifications = v.trim() != "0";
                }
                "log_to_file" => s.log_to_file = v.trim() == "1",
                "zapret_log_to_file" => s.zapret_log_to_file = v.trim() == "1",
                "tgproxy_log_to_file" => s.tgproxy_log_to_file = v.trim() == "1",
                "integrity_auto" => s.integrity_auto = v.trim() == "1",
                "integrity_schedule" => {
                    let m = v.trim().to_lowercase();
                    s.integrity_schedule = if matches!(
                        m.as_str(),
                        "daily" | "weekly" | "startup_weekly"
                    ) {
                        m
                    } else {
                        "daily".into()
                    };
                }
                "integrity_excluded" => {
                    let pattern = normalize_exclusion_pattern(v);
                    if !pattern.is_empty()
                        && !s.integrity_excluded.iter().any(|p| p == &pattern)
                    {
                        s.integrity_excluded.push(pattern);
                    }
                }
                "tgproxy_engine" => {
                    let m = v.trim().to_lowercase();
                    s.tgproxy_engine = if m == "native" {
                        "native".into()
                    } else {
                        "official".into()
                    };
                }
                "tgproxy_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.tgproxy_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                    tg_mode_seen = true;
                }
                "tgproxy_update_hours" => {
                    s.tgproxy_update_hours = v.trim().parse().unwrap_or(6).max(1);
                    tg_hours_seen = true;
                }
                "tgproxy_update_on_startup" => {
                    s.tgproxy_update_on_startup = v.trim() == "1";
                    tg_startup_seen = true;
                }
                "tgproxy_keep_backups" => {
                    s.tgproxy_keep_backups = v.trim().parse().unwrap_or(5).clamp(1, 10);
                }
                "dpi_engine" => {
                    let m = v.trim().to_lowercase();
                    s.dpi_engine = if m == "official" {
                        "official".into()
                    } else {
                        "native".into()
                    };
                }
                "dpi_tests" => s.dpi_tests = v.trim().to_string(),
                "dpi_domains" => s.dpi_domains = v.trim().replace("\\n", "\n"),
                "dpi_concurrency" => {
                    s.dpi_concurrency = v.trim().parse().unwrap_or(20).clamp(1, 100)
                }
                "dpi_connect_timeout" => {
                    s.dpi_connect_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_read_timeout" => {
                    s.dpi_read_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_ipv6" => s.dpi_ipv6 = v.trim() == "1",
                "dpi_proxy" => s.dpi_proxy = v.trim().to_string(),
                "dpi_verbose" => s.dpi_verbose = v.trim() == "1",
                "dpi_log_to_file" => s.dpi_log_to_file = v.trim() == "1",
                "dpi_log_display_lines" => {
                    s.dpi_log_display_lines = v.trim().parse().unwrap_or(1500).clamp(100, 4000)
                }
                "ui_scale" => {
                    s.ui_scale = v.trim().parse().unwrap_or(100).clamp(100, 150)
                }
                "dpi_update_mode" => {
                    let m = v.trim().to_lowercase();
                    s.dpi_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                }
                "dpi_update_hours" => {
                    s.dpi_update_hours = v.trim().parse().unwrap_or(6).clamp(1, 168)
                }
                "dpi_update_on_startup" => s.dpi_update_on_startup = v.trim() == "1",
                "dpi_keep_backups" => {
                    s.dpi_keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "dpi_reports_autoclean" => {
                    s.dpi_reports_autoclean = v.trim() != "0"
                }
                "dpi_reports_keep_count" => {
                    s.dpi_reports_keep_count = v.trim().parse().unwrap_or(10).clamp(0, 1000)
                }
                "dpi_reports_keep_days" => {
                    s.dpi_reports_keep_days = v.trim().parse().unwrap_or(30).clamp(0, 3650)
                }
                "window_w" => s.window_w = v.trim().parse().unwrap_or(1120.0),
                "window_h" => s.window_h = v.trim().parse().unwrap_or(820.0),
                "last_seen_version" => {
                    s.last_seen_version = v.trim().to_string();
                    last_seen_seen = true;
                }
                "onboarding_done" => {
                    s.onboarding_done = v.trim() == "1";
                    onboarding_seen = true;
                }
                "onboarding_step" => {
                    s.onboarding_step = v.trim().parse().unwrap_or(0).min(5)
                }
                "history" => {
                    // ts|strategy|t1|t2|total
                    let parts: Vec<&str> = v.split('|').collect();
                    if parts.len() == 5 {
                        s.history.push(HistoryEntry {
                            ts: parts[0].to_string(),
                            strategy: parts[1].to_string(),
                            t1: parts[2].to_string(),
                            t2: parts[3].to_string(),
                            total: parts[4].to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        if !mode_seen {
            s.update_mode = if s.auto_update {
                "auto".into()
            } else if s.update_check {
                "notify".into()
            } else {
                "off".into()
            };
        }
        s.auto_update = s.update_mode == "auto";
        s.update_check = s.update_mode != "off";
        // First run after the separate Telegram-proxy update settings were
        // introduced: inherit the current zapret update policy so behaviour
        // does not change unexpectedly.
        if !tg_mode_seen {
            s.tgproxy_update_mode = s.update_mode.clone();
        }
        if !tg_hours_seen {
            s.tgproxy_update_hours = s.update_check_hours.max(1);
        }
        if !tg_startup_seen {
            s.tgproxy_update_on_startup = s.update_check_on_startup;
        }
        s.tgproxy_update_hours = s.tgproxy_update_hours.max(1);
        s.tgproxy_keep_backups = s.tgproxy_keep_backups.clamp(1, 10);
        s.dpi_tests = {
            let mut clean = String::new();
            for ch in s.dpi_tests.chars() {
                if ('0'..='6').contains(&ch) && !clean.contains(ch) {
                    clean.push(ch);
                }
            }
            if clean.is_empty() {
                "0123".into()
            } else {
                clean
            }
        };
        s.dpi_concurrency = s.dpi_concurrency.clamp(1, 100);
        if !s.dpi_connect_timeout.is_finite() {
            s.dpi_connect_timeout = 8.0;
        }
        s.dpi_connect_timeout = s.dpi_connect_timeout.clamp(1.0, 60.0);
        if !s.dpi_read_timeout.is_finite() {
            s.dpi_read_timeout = 8.0;
        }
        s.dpi_read_timeout = s.dpi_read_timeout.clamp(1.0, 60.0);
        if !matches!(s.dpi_update_mode.as_str(), "auto" | "notify" | "off") {
            s.dpi_update_mode = "off".into();
        }
        s.dpi_update_hours = s.dpi_update_hours.clamp(1, 168);
        s.dpi_keep_backups = s.dpi_keep_backups.clamp(1, 10);
        s.dpi_log_display_lines = s.dpi_log_display_lines.clamp(100, 4000);
        s.ui_scale = s.ui_scale.clamp(100, 150);
        s.dpi_reports_keep_count = s.dpi_reports_keep_count.min(1000);
        s.dpi_reports_keep_days = s.dpi_reports_keep_days.min(3650);
        // Settings written before the "What's new" feature have no
        // last_seen_version key. Treat such an existing profile as an upgrade
        // from an older version so the one-time changelog is shown once.
        // A fresh install has no settings file and returns earlier, staying
        // silent.
        if !last_seen_seen {
            s.last_seen_version = "0.0.0".into();
        }
        // Existing profiles from builds without the setup wizard are treated
        // as already configured; only a fresh install shows the wizard.
        if !onboarding_seen {
            s.onboarding_done = true;
        }
        s
    }

    pub fn save(&self) {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let mut out = String::new();
        out.push_str(&format!("theme={}\n", self.theme));
        out.push_str(&format!("lang={}\n", self.lang));
        out.push_str(&format!("game_mode={}\n", self.game_mode));
        out.push_str(&format!("gf_tcp={}\n", self.gf_tcp));
        out.push_str(&format!("gf_udp={}\n", self.gf_udp));
        out.push_str(&format!("start_with_windows={}\n", if self.start_with_windows { 1 } else { 0 }));
        out.push_str(&format!(
            "silent_elevation={}\n",
            if self.silent_elevation { 1 } else { 0 }
        ));
        out.push_str(&format!("update_mode={}\n", self.update_mode));
        out.push_str(&format!(
            "auto_update={}\n",
            if self.update_mode == "auto" { 1 } else { 0 }
        ));
        out.push_str(&format!("auto_select={}\n", if self.auto_select { 1 } else { 0 }));
        out.push_str(&format!("auto_select_hours={}\n", self.auto_select_hours));
        out.push_str(&format!(
            "update_check={}\n",
            if self.update_mode != "off" { 1 } else { 0 }
        ));
        out.push_str(&format!("update_check_hours={}\n", self.update_check_hours));
        out.push_str(&format!(
            "update_check_on_startup={}\n",
            if self.update_check_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!("create_backup={}\n", if self.create_backup { 1 } else { 0 }));
        out.push_str(&format!("keep_backups={}\n", self.keep_backups.clamp(1, 10)));
        out.push_str(&format!("manager_update_mode={}\n", self.manager_update_mode));
        out.push_str(&format!(
            "manager_update_hours={}\n",
            self.manager_update_hours.clamp(1, 168)
        ));
        out.push_str(&format!(
            "manager_update_on_startup={}\n",
            if self.manager_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "manager_create_backup={}\n",
            if self.manager_create_backup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "manager_keep_backups={}\n",
            self.manager_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!("close_to_tray={}\n", if self.close_to_tray { 1 } else { 0 }));
        out.push_str(&format!("close_ask_done={}\n", if self.close_ask_done { 1 } else { 0 }));
        out.push_str(&format!(
            "drag_scroll_by_mouse={}\n",
            if self.drag_scroll_by_mouse { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "sidebar_collapsed={}\n",
            if self.sidebar_collapsed { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "hide_windivert={}\n",
            if self.hide_windivert { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "tray_notifications={}\n",
            if self.tray_notifications { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "log_to_file={}\n",
            if self.log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "zapret_log_to_file={}\n",
            if self.zapret_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "tgproxy_log_to_file={}\n",
            if self.tgproxy_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "integrity_auto={}\n",
            if self.integrity_auto { 1 } else { 0 }
        ));
        out.push_str(&format!("integrity_schedule={}\n", self.integrity_schedule));
        out.push_str(&format!("tgproxy_engine={}\n", self.tgproxy_engine));
        out.push_str(&format!(
            "tgproxy_update_mode={}\n",
            self.tgproxy_update_mode
        ));
        out.push_str(&format!(
            "tgproxy_update_hours={}\n",
            self.tgproxy_update_hours.max(1)
        ));
        out.push_str(&format!(
            "tgproxy_update_on_startup={}\n",
            if self.tgproxy_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "tgproxy_keep_backups={}\n",
            self.tgproxy_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!("dpi_engine={}\n", self.dpi_engine));
        out.push_str(&format!("dpi_tests={}\n", self.dpi_tests));
        out.push_str(&format!(
            "dpi_domains={}\n",
            self.dpi_domains
                .replace("\r\n", "\n")
                .replace('\r', "")
                .replace('\n', "\\n")
        ));
        out.push_str(&format!(
            "dpi_concurrency={}\n",
            self.dpi_concurrency.clamp(1, 100)
        ));
        out.push_str(&format!("dpi_connect_timeout={}\n", self.dpi_connect_timeout));
        out.push_str(&format!("dpi_read_timeout={}\n", self.dpi_read_timeout));
        out.push_str(&format!(
            "dpi_ipv6={}\n",
            if self.dpi_ipv6 { 1 } else { 0 }
        ));
        out.push_str(&format!("dpi_proxy={}\n", self.dpi_proxy.replace('\n', " ")));
        out.push_str(&format!(
            "dpi_verbose={}\n",
            if self.dpi_verbose { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_log_to_file={}\n",
            if self.dpi_log_to_file { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_log_display_lines={}\n",
            self.dpi_log_display_lines.clamp(100, 4000)
        ));
        out.push_str(&format!("ui_scale={}\n", self.ui_scale.clamp(100, 150)));
        out.push_str(&format!("dpi_update_mode={}\n", self.dpi_update_mode));
        out.push_str(&format!(
            "dpi_update_hours={}\n",
            self.dpi_update_hours.clamp(1, 168)
        ));
        out.push_str(&format!(
            "dpi_update_on_startup={}\n",
            if self.dpi_update_on_startup { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_keep_backups={}\n",
            self.dpi_keep_backups.clamp(1, 10)
        ));
        out.push_str(&format!(
            "dpi_reports_autoclean={}\n",
            if self.dpi_reports_autoclean { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "dpi_reports_keep_count={}\n",
            self.dpi_reports_keep_count.min(1000)
        ));
        out.push_str(&format!(
            "dpi_reports_keep_days={}\n",
            self.dpi_reports_keep_days.min(3650)
        ));
        for path in &self.integrity_excluded {
            out.push_str(&format!("integrity_excluded={path}\n"));
        }
        out.push_str(&format!("window_w={}\n", self.window_w));
        out.push_str(&format!("window_h={}\n", self.window_h));
        if !self.last_seen_version.is_empty() {
            out.push_str(&format!("last_seen_version={}\n", self.last_seen_version));
        }
        out.push_str(&format!(
            "onboarding_done={}\n",
            if self.onboarding_done { 1 } else { 0 }
        ));
        if self.onboarding_step != 0 {
            out.push_str(&format!("onboarding_step={}\n", self.onboarding_step.min(5)));
        }
        for h in &self.history {
            out.push_str(&format!(
                "history={}|{}|{}|{}|{}\n",
                h.ts, h.strategy, h.t1, h.t2, h.total
            ));
        }
        let _ = write_atomic(&path, out.as_bytes());
    }
}

