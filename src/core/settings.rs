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
    // What starts auto-selection: "schedule" (every auto_select_hours) or
    // "trigger" (watchdog monitoring: availability < 99% or 3+ failures in
    // 24 hours, at most once per 12 hours).
    pub auto_select_mode: String,
    // Unix time of the last automatic full strategy test (scheduled,
    // triggered or started by the watchdog); used for the trigger cooldown.
    pub auto_select_last_ts: u64,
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
    // Connection watchdog (2.2): master toggle, probe interval, repair actions
    // and local monitoring history.
    pub watchdog_enabled: bool,
    pub watchdog_interval: u32,
    pub watchdog_restart: bool,
    pub watchdog_reselect: bool,
    pub watchdog_monitor: bool,
    // Configurable success rule (see core::watchdog_rule): preset mode
    // (strict | soft | custom) and the custom-rule fields.
    pub watchdog_rule: String,
    pub watchdog_rule_internet: String,
    pub watchdog_rule_required: String,
    pub watchdog_rule_optional: String,
    pub watchdog_rule_internet_down: String,
    // Telegram proxy engine: "official" (downloaded tg-ws-proxy) or "native"
    // (built-in Rust engine). The official client only supports download /
    // open / remove, so update settings are not stored anymore.
    pub tgproxy_engine: String,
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
            auto_select_mode: "schedule".into(),
            auto_select_last_ts: 0,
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
            watchdog_enabled: true,
            watchdog_interval: 60,
            watchdog_restart: true,
            watchdog_reselect: false,
            watchdog_monitor: true,
            watchdog_rule: "strict".into(),
            watchdog_rule_internet: "any".into(),
            watchdog_rule_required: "yt,dc".into(),
            watchdog_rule_optional: "majority".into(),
            watchdog_rule_internet_down: "pause".into(),
            tgproxy_engine: "official".into(),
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

/// Presence flags collected while parsing an INI text.
#[derive(Default)]
struct IniFlags {
    mode_seen: bool,
    last_seen_seen: bool,
    onboarding_seen: bool,
}

/// INI keys that describe this machine or local history and are never
/// exported to a profile or imported from one.
pub(crate) const NON_PORTABLE_SETTINGS: &[&str] = &[
    "window_w",
    "window_h",
    "last_seen_version",
    "onboarding_done",
    "onboarding_step",
    "history",
    "integrity_excluded",
    "auto_select_last_ts",
    "start_with_windows",
    "silent_elevation",
    "close_ask_done",
];

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let path = settings_path();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => return s,
        };
        let mut flags = IniFlags::default();
        s.apply_ini_text(&text, &mut flags);
        if !flags.mode_seen {
            s.update_mode = if s.auto_update {
                "auto".into()
            } else if s.update_check {
                "notify".into()
            } else {
                "off".into()
            };
        }
        s.normalize_loaded();
        // Settings written before the "What's new" feature have no
        // last_seen_version key. Treat such an existing profile as an upgrade
        // from an older version so the one-time changelog is shown once.
        // A fresh install has no settings file and returns earlier, staying
        // silent.
        if !flags.last_seen_seen {
            s.last_seen_version = "0.0.0".into();
        }
        // Existing profiles from builds without the setup wizard are treated
        // as already configured; only a fresh install shows the wizard.
        if !flags.onboarding_seen {
            s.onboarding_done = true;
        }
        s
    }

    fn apply_ini_text(&mut self, text: &str, flags: &mut IniFlags) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = match line.split_once('=') {
                Some(x) => x,
                None => continue,
            };
            self.apply_ini_key(k.trim(), v, flags);
        }
    }

    fn apply_ini_key(&mut self, key: &str, v: &str, flags: &mut IniFlags) {
        match key {
                "theme" => {
                    let t = v.trim();
                    self.theme = match t {
                        "Light" | "Dark" | "Moon" | "Ink" => t.to_string(),
                        _ => "Light".to_string(),
                    };
                }
                "lang" => self.lang = v.trim().to_string(),
                "game_mode" => self.game_mode = v.trim().parse().unwrap_or(0),
                "gf_tcp" => self.gf_tcp = v.trim().to_string(),
                "gf_udp" => self.gf_udp = v.trim().to_string(),
                "start_with_windows" => self.start_with_windows = v.trim() == "1",
                "silent_elevation" => self.silent_elevation = v.trim() == "1",
                "update_mode" => {
                    let m = v.trim().to_lowercase();
                    self.update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "off".into()
                    };
                    flags.mode_seen = true;
                }
                "auto_update" => self.auto_update = v.trim() == "1",
                "auto_select" => self.auto_select = v.trim() == "1",
                "auto_select_hours" => self.auto_select_hours = v.trim().parse().unwrap_or(6),
                "auto_select_mode" => {
                    self.auto_select_mode = if v.trim() == "trigger" {
                        "trigger".into()
                    } else {
                        "schedule".into()
                    };
                }
                "auto_select_last_ts" => {
                    self.auto_select_last_ts = v.trim().parse().unwrap_or(0);
                }
                "update_check" => self.update_check = v.trim() == "1",
                "update_check_hours" => {
                    self.update_check_hours = v.trim().parse().unwrap_or(6).max(1)
                }
                "update_check_on_startup" => {
                    self.update_check_on_startup = v.trim() == "1";
                }
                "create_backup" => self.create_backup = v.trim() == "1",
                "keep_backups" => {
                    self.keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "manager_update_mode" => {
                    let m = v.trim().to_lowercase();
                    self.manager_update_mode = if m == "auto" || m == "notify" || m == "off" {
                        m
                    } else {
                        "notify".into()
                    };
                }
                "manager_update_hours" => {
                    self.manager_update_hours = v.trim().parse().unwrap_or(6).clamp(1, 168)
                }
                "manager_update_on_startup" => {
                    self.manager_update_on_startup = v.trim() != "0"
                }
                "manager_create_backup" => {
                    self.manager_create_backup = v.trim() != "0"
                }
                "manager_keep_backups" => {
                    self.manager_keep_backups = v.trim().parse().unwrap_or(3).clamp(1, 10)
                }
                "close_to_tray" => self.close_to_tray = v.trim() == "1",
                "close_ask_done" => self.close_ask_done = v.trim() == "1",
                "drag_scroll_by_mouse" => self.drag_scroll_by_mouse = v.trim() == "1",
                "sidebar_collapsed" => self.sidebar_collapsed = v.trim() == "1",
                "hide_windivert" => self.hide_windivert = v.trim() == "1",
                "tray_notifications" => {
                    self.tray_notifications = v.trim() != "0";
                }
                "log_to_file" => self.log_to_file = v.trim() == "1",
                "zapret_log_to_file" => self.zapret_log_to_file = v.trim() == "1",
                "tgproxy_log_to_file" => self.tgproxy_log_to_file = v.trim() == "1",
                "integrity_auto" => self.integrity_auto = v.trim() == "1",
                "integrity_schedule" => {
                    let m = v.trim().to_lowercase();
                    self.integrity_schedule = if matches!(
                        m.as_str(),
                        "daily" | "weekly" | "startup_weekly"
                    ) {
                        m
                    } else {
                        "daily".into()
                    };
                }
                "watchdog_enabled" => self.watchdog_enabled = v.trim() != "0",
                "watchdog_interval" => {
                    let secs: u64 = v.trim().parse().unwrap_or(60);
                    self.watchdog_interval = if WATCHDOG_INTERVALS.contains(&secs) {
                        secs as u32
                    } else {
                        60
                    };
                }
                "watchdog_restart" => self.watchdog_restart = v.trim() != "0",
                "watchdog_reselect" => self.watchdog_reselect = v.trim() == "1",
                "watchdog_monitor" => self.watchdog_monitor = v.trim() != "0",
                "watchdog_rule" => {
                    self.watchdog_rule = match v.trim() {
                        RULE_SOFT => RULE_SOFT,
                        RULE_CUSTOM => RULE_CUSTOM,
                        _ => RULE_STRICT,
                    }
                    .into();
                }
                "watchdog_rule_internet" => {
                    self.watchdog_rule_internet = if v.trim() == INTERNET_ALL {
                        INTERNET_ALL
                    } else {
                        INTERNET_ANY
                    }
                    .into();
                }
                "watchdog_rule_required" => {
                    self.watchdog_rule_required = required_to_string(&parse_required_list(v));
                }
                "watchdog_rule_optional" => {
                    self.watchdog_rule_optional = match v.trim() {
                        OPTIONAL_ANY => OPTIONAL_ANY,
                        OPTIONAL_IGNORE => OPTIONAL_IGNORE,
                        _ => OPTIONAL_MAJORITY,
                    }
                    .into();
                }
                "watchdog_rule_internet_down" => {
                    self.watchdog_rule_internet_down = if v.trim() == OFFLINE_FAILURE {
                        OFFLINE_FAILURE
                    } else {
                        OFFLINE_PAUSE
                    }
                    .into();
                }
                "integrity_excluded" => {
                    let pattern = normalize_exclusion_pattern(v);
                    if !pattern.is_empty()
                        && !self.integrity_excluded.iter().any(|p| p == &pattern)
                    {
                        self.integrity_excluded.push(pattern);
                    }
                }
                "tgproxy_engine" => {
                    let m = v.trim().to_lowercase();
                    self.tgproxy_engine = if m == "native" {
                        "native".into()
                    } else {
                        "official".into()
                    };
                }
                // Legacy keys tgproxy_update_mode / tgproxy_update_hours /
                // tgproxy_update_on_startup / tgproxy_keep_backups from builds
                // before official modules were simplified are ignored.
                "dpi_engine" => {
                    let m = v.trim().to_lowercase();
                    self.dpi_engine = if m == "official" {
                        "official".into()
                    } else {
                        "native".into()
                    };
                }
                "dpi_tests" => self.dpi_tests = v.trim().to_string(),
                "dpi_domains" => self.dpi_domains = v.trim().replace("\\n", "\n"),
                "dpi_concurrency" => {
                    self.dpi_concurrency = v.trim().parse().unwrap_or(20).clamp(1, 100)
                }
                "dpi_connect_timeout" => {
                    self.dpi_connect_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_read_timeout" => {
                    self.dpi_read_timeout = v.trim().parse().unwrap_or(8.0)
                }
                "dpi_ipv6" => self.dpi_ipv6 = v.trim() == "1",
                "dpi_proxy" => self.dpi_proxy = v.trim().to_string(),
                "dpi_verbose" => self.dpi_verbose = v.trim() == "1",
                "dpi_log_to_file" => self.dpi_log_to_file = v.trim() == "1",
                "dpi_log_display_lines" => {
                    self.dpi_log_display_lines = v.trim().parse().unwrap_or(1500).clamp(100, 4000)
                }
                "ui_scale" => {
                    self.ui_scale = v.trim().parse().unwrap_or(100).clamp(100, 150)
                }
                // Legacy dpi_update_* / dpi_keep_backups keys are ignored.
                "dpi_reports_autoclean" => {
                    self.dpi_reports_autoclean = v.trim() != "0"
                }
                "dpi_reports_keep_count" => {
                    self.dpi_reports_keep_count = v.trim().parse().unwrap_or(10).clamp(0, 1000)
                }
                "dpi_reports_keep_days" => {
                    self.dpi_reports_keep_days = v.trim().parse().unwrap_or(30).clamp(0, 3650)
                }
                "window_w" => self.window_w = v.trim().parse().unwrap_or(1120.0),
                "window_h" => self.window_h = v.trim().parse().unwrap_or(820.0),
                "last_seen_version" => {
                    self.last_seen_version = v.trim().to_string();
                    flags.last_seen_seen = true;
                }
                "onboarding_done" => {
                    self.onboarding_done = v.trim() == "1";
                    flags.onboarding_seen = true;
                }
                "onboarding_step" => {
                    self.onboarding_step = v.trim().parse().unwrap_or(0).min(5)
                }
                "history" => {
                    // ts|strategy|t1|t2|total
                    let parts: Vec<&str> = v.split('|').collect();
                    if parts.len() == 5 {
                        self.history.push(HistoryEntry {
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

    fn normalize_loaded(&mut self) {
        self.auto_update = self.update_mode == "auto";
        self.update_check = self.update_mode != "off";
        self.dpi_tests = {
            let mut clean = String::new();
            for ch in self.dpi_tests.chars() {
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
        self.dpi_concurrency = self.dpi_concurrency.clamp(1, 100);
        if !self.dpi_connect_timeout.is_finite() {
            self.dpi_connect_timeout = 8.0;
        }
        self.dpi_connect_timeout = self.dpi_connect_timeout.clamp(1.0, 60.0);
        if !self.dpi_read_timeout.is_finite() {
            self.dpi_read_timeout = 8.0;
        }
        self.dpi_read_timeout = self.dpi_read_timeout.clamp(1.0, 60.0);
        self.dpi_log_display_lines = self.dpi_log_display_lines.clamp(100, 4000);
        self.ui_scale = self.ui_scale.clamp(100, 150);
        self.dpi_reports_keep_count = self.dpi_reports_keep_count.min(1000);
        self.dpi_reports_keep_days = self.dpi_reports_keep_days.min(3650);
    }

    pub fn save(&self) {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let out = self.to_ini();
        let _ = write_atomic(&path, out.as_bytes());
    }

    /// Full INI text of every setting (the format of `settings-rust.ini`).
    pub(crate) fn to_ini(&self) -> String {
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
            "auto_select_mode={}\n",
            if self.auto_select_mode == "trigger" {
                "trigger"
            } else {
                "schedule"
            }
        ));
        out.push_str(&format!(
            "auto_select_last_ts={}\n",
            self.auto_select_last_ts
        ));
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
        out.push_str(&format!(
            "watchdog_enabled={}\n",
            if self.watchdog_enabled { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "watchdog_interval={}\n",
            if WATCHDOG_INTERVALS.contains(&(self.watchdog_interval as u64)) {
                self.watchdog_interval
            } else {
                60
            }
        ));
        out.push_str(&format!(
            "watchdog_restart={}\n",
            if self.watchdog_restart { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "watchdog_reselect={}\n",
            if self.watchdog_reselect { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "watchdog_monitor={}\n",
            if self.watchdog_monitor { 1 } else { 0 }
        ));
        // Raw rule fields (not the resolved preset) so that a custom rule
        // configured earlier survives switching to a preset and back.
        out.push_str(&format!(
            "watchdog_rule={}\n",
            match self.watchdog_rule.as_str() {
                RULE_SOFT => RULE_SOFT,
                RULE_CUSTOM => RULE_CUSTOM,
                _ => RULE_STRICT,
            }
        ));
        out.push_str(&format!(
            "watchdog_rule_internet={}\n",
            if self.watchdog_rule_internet == INTERNET_ALL {
                INTERNET_ALL
            } else {
                INTERNET_ANY
            }
        ));
        out.push_str(&format!(
            "watchdog_rule_required={}\n",
            required_to_string(&parse_required_list(&self.watchdog_rule_required))
        ));
        out.push_str(&format!(
            "watchdog_rule_optional={}\n",
            match self.watchdog_rule_optional.as_str() {
                OPTIONAL_ANY => OPTIONAL_ANY,
                OPTIONAL_IGNORE => OPTIONAL_IGNORE,
                _ => OPTIONAL_MAJORITY,
            }
        ));
        out.push_str(&format!(
            "watchdog_rule_internet_down={}\n",
            if self.watchdog_rule_internet_down == OFFLINE_FAILURE {
                OFFLINE_FAILURE
            } else {
                OFFLINE_PAUSE
            }
        ));
        out.push_str(&format!("tgproxy_engine={}\n", self.tgproxy_engine));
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
        out
    }

    /// Portable snapshot for a profile export: every setting except
    /// machine-dependent keys (window geometry, onboarding/update history,
    /// local integrity exclusions, autostart registration, one-time prompts).
    pub(crate) fn to_portable_ini(&self) -> String {
        let mut out = String::new();
        for line in self.to_ini().lines() {
            let key = line.split_once('=').map(|(k, _)| k).unwrap_or("");
            if !NON_PORTABLE_SETTINGS.contains(&key) {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }

    /// Applies a portable INI text on top of the current values. Keys that are
    /// not portable or unknown are ignored; values are validated and clamped
    /// exactly like on load. Returns the number of applied key lines.
    pub(crate) fn apply_portable_ini(&mut self, text: &str) -> usize {
        let mut flags = IniFlags {
            mode_seen: true,
            last_seen_seen: true,
            onboarding_seen: true,
        };
        let mut applied = 0usize;
        let known = Self::portable_keys();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            if NON_PORTABLE_SETTINGS.contains(&key) || !known.iter().any(|k| k == key) {
                continue;
            }
            self.apply_ini_key(key, v, &mut flags);
            applied += 1;
        }
        self.normalize_loaded();
        applied
    }

    /// Canonical INI keys a profile may carry (machine-dependent keys are
    /// excluded). Used to ignore unknown or non-portable fields on import.
    pub(crate) fn portable_keys() -> Vec<String> {
        Settings::default()
            .to_portable_ini()
            .lines()
            .filter_map(|line| line.split_once('=').map(|(k, _)| k.to_string()))
            .collect()
    }

    /// Current value of one portable key in its canonical INI form.
    pub(crate) fn portable_value(&self, key: &str) -> Option<String> {
        self.to_portable_ini().lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k == key).then(|| v.to_string())
        })
    }

    /// Changed portable keys between the current settings and `text`:
    /// `(key, old value, new value)` after validation/clamping.
    pub(crate) fn portable_diff(&self, text: &str) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else {
                continue;
            };
            let key = k.trim();
            if seen.iter().any(|s| s == key) || NON_PORTABLE_SETTINGS.contains(&key) {
                continue;
            }
            let old = self.portable_value(key).unwrap_or_default();
            let mut trial = self.clone();
            trial.apply_portable_ini(&format!("{key}={v}"));
            let new = trial.portable_value(key).unwrap_or_default();
            if old != new {
                seen.push(key.to_string());
                out.push((key.to_string(), old, new));
            }
        }
        out
    }
}

impl Settings {
    /// Effective watchdog success rule resolved from the preset mode and the
    /// custom-rule fields.
    pub fn watchdog_success_rule(&self) -> SuccessRule {
        SuccessRule::from_settings(
            &self.watchdog_rule,
            &self.watchdog_rule_internet,
            &self.watchdog_rule_required,
            &self.watchdog_rule_optional,
            &self.watchdog_rule_internet_down,
        )
    }
}
