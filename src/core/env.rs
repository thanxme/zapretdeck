//! Environment layout and zapret distribution profile detection.
//!
//! `Env` points at the zapret folder; `ZapretProfile` inspects `service.bat` and
//! helper scripts to detect which features the installed zapret version supports.
use super::*;

// ===================== Environment =====================
#[derive(Clone)]
pub struct Env {
    pub base: PathBuf,
}

impl Env {
    pub fn from_exe() -> Env {
        let base = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        Env { base }
    }

    pub fn service_bat(&self) -> PathBuf {
        self.base.join("service.bat")
    }
    pub fn bin(&self) -> PathBuf {
        self.base.join("bin")
    }
    pub fn lists(&self) -> PathBuf {
        self.base.join("lists")
    }
    pub fn utils(&self) -> PathBuf {
        self.base.join("utils")
    }
    pub fn valid(&self) -> bool {
        self.service_bat().is_file() && self.bin().is_dir()
    }

    pub fn strategies(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.base) {
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().map(|x| x.eq_ignore_ascii_case("bat")) != Some(true) {
                    continue;
                }
                let name = match e.file_name().to_str() {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                if name.to_lowercase().starts_with("service") {
                    continue;
                }
                out.push(name);
            }
        }
        out.sort_by(|a, b| natural_key(a).cmp(&natural_key(b)));
        out
    }

}

/// Capability profile of the installed zapret family. Zapret 1.8/1.9, 1.10
/// and 2.0+ differ in file layout, flag formats and service.bat prompts; all
/// version-specific behavior is selected through this profile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GameFilterKind {
    // 1.8/1.9: bin\game_filter.enabled, file existence only, on/off.
    BinFlag,
    // 1.10: utils\game_filter.enabled, a single line all/tcp/udp.
    SingleLine,
    // 2.0+: utils\game_filter.enabled, mode=/tcp=/udp= lines.
    KeyValue,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IpSetKind {
    // 1.8: disabled list is the 0.0.0.0/32 stub, only none/loaded.
    LegacyTwoState,
    // 1.9+: any/none/loaded with the 203.0.113.113/32 stub.
    Modern,
}

#[derive(Clone, Debug)]
pub struct ZapretProfile {
    pub game_filter: GameFilterKind,
    pub ipset: IpSetKind,
    pub has_tests: bool,
    pub has_hosts_update: bool,
    pub has_active_fakes: bool,
    pub has_youtube_ws: bool,
    pub has_check_updates_flag: bool,
    // Prompt prefixes used to drive the original service.bat.
    pub main_prompt: &'static str,
    pub strategy_prompt: &'static str,
}

pub(crate) fn version_parts(version: &str) -> (i64, i64) {
    let mut it = version.trim().trim_start_matches('v').split('.');
    let major = it
        .next()
        .and_then(|p| p.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let minor = it
        .next()
        .and_then(|p| p.trim().parse::<i64>().ok())
        .unwrap_or(0);
    (major, minor)
}

pub(crate) fn version_at_least(version: &str, major: i64, minor: i64) -> bool {
    version_parts(version) >= (major, minor)
}

impl ZapretProfile {
    pub fn detect(env: &Env) -> ZapretProfile {
        ZapretProfile::detect_dir(&env.base)
    }

    /// Detects capabilities without requiring the app to be located there.
    /// Used for staged update folders before a swap as well.
    pub fn detect_dir(base: &Path) -> ZapretProfile {
        let version = local_version_in(base);
        let known_version = !version.is_empty() && version != "0.0.0";
        let bat_bytes = fs::read(base.join("service.bat")).unwrap_or_default();
        let bat = String::from_utf8_lossy(&bat_bytes).to_lowercase();
        let has_bat = !bat.is_empty();

        let has_utils_flag = bat.contains("utils\\game_filter.enabled")
            || bat.contains("utils/game_filter.enabled");
        let has_bin_flag = bat.contains("bin\\game_filter.enabled")
            || bat.contains("bin/game_filter.enabled");
        let game_filter = if has_utils_flag {
            if bat.contains("gamefiltertcprange")
                || bat.contains("save_game_filter_settings")
            {
                GameFilterKind::KeyValue
            } else {
                GameFilterKind::SingleLine
            }
        } else if has_bin_flag {
            GameFilterKind::BinFlag
        } else if known_version && version_at_least(&version, 2, 0) {
            GameFilterKind::KeyValue
        } else if known_version && version_at_least(&version, 1, 10) {
            GameFilterKind::SingleLine
        } else if known_version {
            GameFilterKind::BinFlag
        } else if base.join("utils").join("game_filter.enabled").is_file() {
            GameFilterKind::SingleLine
        } else if base.join("bin").join("game_filter.enabled").is_file() {
            GameFilterKind::BinFlag
        } else {
            GameFilterKind::KeyValue
        };

        // The markers may be escaped for findstr (`0\.0\.0\.0/32`).
        let legacy_ipset_marker =
            bat.contains("0\\.0\\.0\\.0/32") || bat.contains("0.0.0.0/32");
        let modern_ipset_marker = bat.contains("203\\.0\\.113\\.113/32")
            || bat.contains("203.0.113.113/32");
        let ipset = if legacy_ipset_marker {
            IpSetKind::LegacyTwoState
        } else if modern_ipset_marker {
            IpSetKind::Modern
        } else if known_version && !version_at_least(&version, 1, 9) {
            IpSetKind::LegacyTwoState
        } else {
            IpSetKind::Modern
        };

        let has_tests = base.join("utils").join("test zapret.ps1").is_file();
        let has_hosts_update = if has_bat {
            bat.contains("hosts_update")
        } else {
            known_version && version_at_least(&version, 1, 10)
        };
        let has_active_fakes = bat.contains("replace_active_fakes")
            || (base.join("bin").join("ACTIVE_DISCORD_UDP.bin").is_file()
                && base.join("bin").join("ACTIVE_GAME_UDP.bin").is_file());
        let has_youtube_ws =
            bat.contains("youtube_ws_switch") || bat.contains("youtube_ws.enabled");
        let has_check_updates_flag = if has_bat {
            bat.contains("check_updates.enabled") || bat.contains("check_updates_switch")
        } else {
            known_version && version_at_least(&version, 1, 10)
        };

        // 1.8/1.9 main menu asks "Enter choice (0-8):". 1.10/2.0 also contain
        // "Enter choice: " in the "replace active fakes" prompt, so require
        // the open parenthesis to distinguish the main menu.
        let main_prompt = if bat.contains("enter choice (") {
            "Enter choice ("
        } else {
            "Select option (0-"
        };
        let strategy_prompt = if bat.contains("input file index") {
            "Input file index"
        } else if bat.contains("input option (0-") {
            "Input option (0-"
        } else if has_bat {
            // 2.0: "Select option (0-N, default: 0):" in the install menu;
            // the ", default: 0)" suffix distinguishes it from the main menu.
            ", default: 0)"
        } else if known_version && version_at_least(&version, 2, 0) {
            ", default: 0)"
        } else if known_version && version_at_least(&version, 1, 10) {
            "Input option (0-"
        } else if known_version {
            "Input file index"
        } else {
            ", default: 0)"
        };

        ZapretProfile {
            game_filter,
            ipset,
            has_tests,
            has_hosts_update,
            has_active_fakes,
            has_youtube_ws,
            has_check_updates_flag,
            main_prompt,
            strategy_prompt,
        }
    }
}

pub(crate) fn natural_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut num = String::new();
    let flush = |out: &mut String, num: &mut String| {
        if !num.is_empty() {
            out.push_str(&format!("{:0>8}", num));
            num.clear();
        }
    };
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            flush(&mut out, &mut num);
            out.push(ch.to_ascii_lowercase());
        }
    }
    flush(&mut out, &mut num);
    out
}

