//! Per-network strategy memory (2.3).
//!
//! Stores a small local map `network id -> { display name, kind, strategy,
//! updated_at }` in `%APPDATA%\ZapretDeck\network-strategies.json` (written
//! atomically). Network names are personal data: the file never leaves the
//! machine and names are not written to the application log.
//!
//! The module also owns the pure decision function used by the background
//! scheduler: when the network changes, should the running bypass switch to
//! the strategy pinned for the new network?

use super::*;
use crate::tgproxy::Json;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetStrategyEntry {
    /// Display name shown in the UI (Wi-Fi SSID or adapter friendly name).
    pub name: String,
    /// `"wifi"` or `"ethernet"`.
    pub kind: String,
    /// Strategy file name, for example `general (alt 2).bat`.
    pub strategy: String,
    /// Local timestamp of the last pin/change (display only).
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetStrategies {
    /// Global "switch strategy when the network changes" toggle. The feature
    /// only acts for networks that have a pinned strategy, so it defaults to
    /// enabled.
    pub enabled: bool,
    pub entries: BTreeMap<String, NetStrategyEntry>,
}

impl Default for NetStrategies {
    fn default() -> Self {
        Self {
            enabled: true,
            entries: BTreeMap::new(),
        }
    }
}

impl NetStrategies {
    pub fn entry(&self, id: &str) -> Option<&NetStrategyEntry> {
        self.entries.get(id)
    }

    /// Entries newest first, then by display name.
    pub fn entries_sorted(&self) -> Vec<(String, NetStrategyEntry)> {
        let mut out: Vec<(String, NetStrategyEntry)> = self
            .entries
            .iter()
            .map(|(id, e)| (id.clone(), e.clone()))
            .collect();
        out.sort_by(|a, b| {
            b.1.updated_at
                .cmp(&a.1.updated_at)
                .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
                .then_with(|| a.0.cmp(&b.0))
        });
        out
    }

    /// Pins `strategy` to the network `id`. Returns true when the stored map
    /// changed.
    pub fn remember(
        &mut self,
        id: &str,
        net: &NetIdentity,
        strategy: &str,
        now: &str,
    ) -> bool {
        let strategy = strategy.trim();
        if id.trim().is_empty() || strategy.is_empty() || net.name.trim().is_empty() {
            return false;
        }
        let entry = NetStrategyEntry {
            name: net.name.trim().to_string(),
            kind: normalize_kind(&net.kind),
            strategy: strategy.to_string(),
            updated_at: now.to_string(),
        };
        if self.entries.get(id) == Some(&entry) {
            return false;
        }
        self.entries.insert(id.to_string(), entry);
        true
    }

    pub fn remove(&mut self, id: &str) -> bool {
        self.entries.remove(id).is_some()
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.entries.is_empty();
        self.entries.clear();
        had
    }

    /// Renames the display name only; the network id (and therefore the pin)
    /// stays the same.
    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        match self.entries.get_mut(id) {
            Some(e) if e.name != name => {
                e.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    /// Changes the pinned strategy of an existing entry and refreshes its
    /// timestamp.
    pub fn set_strategy(&mut self, id: &str, strategy: &str, now: &str) -> bool {
        let strategy = strategy.trim();
        if strategy.is_empty() {
            return false;
        }
        match self.entries.get_mut(id) {
            Some(e) if e.strategy != strategy => {
                e.strategy = strategy.to_string();
                e.updated_at = now.to_string();
                true
            }
            _ => false,
        }
    }
}

fn normalize_kind(kind: &str) -> String {
    let k = kind.trim().to_lowercase();
    if k == NET_KIND_WIFI {
        k
    } else {
        NET_KIND_ETHERNET.to_string()
    }
}

pub fn net_strategies_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("network-strategies.json")
}

pub fn load_net_strategies() -> NetStrategies {
    load_net_strategies_from(&net_strategies_path())
}

pub fn load_net_strategies_from(path: &Path) -> NetStrategies {
    match fs::read_to_string(path) {
        Ok(text) => parse_net_strategies(&text),
        Err(_) => NetStrategies::default(),
    }
}

pub fn save_net_strategies(store: &NetStrategies) -> Result<(), String> {
    save_net_strategies_to(&net_strategies_path(), store)
}

pub fn save_net_strategies_to(path: &Path, store: &NetStrategies) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("network strategies dir: {e}"))?;
    }
    write_atomic(path, serialize_net_strategies(store).as_bytes())
        .map_err(|e| format!("save network strategies: {e}"))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn serialize_net_strategies(store: &NetStrategies) -> String {
    let mut out = String::from("{\n  \"schema\": 1,\n  \"enabled\": ");
    out.push_str(if store.enabled { "true" } else { "false" });
    out.push_str(",\n  \"networks\": {");
    if store.entries.is_empty() {
        out.push_str("}\n}\n");
        return out;
    }
    out.push('\n');
    let items: Vec<(&String, &NetStrategyEntry)> = store.entries.iter().collect();
    for (i, (id, e)) in items.iter().enumerate() {
        out.push_str(&format!(
            "    {}: {{ \"name\": {}, \"kind\": {}, \"strategy\": {}, \"updated_at\": {} }}",
            json_escape(id),
            json_escape(&e.name),
            json_escape(&normalize_kind(&e.kind)),
            json_escape(&e.strategy),
            json_escape(&e.updated_at)
        ));
        if i + 1 < items.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  }\n}\n");
    out
}

/// Tolerant parser: a corrupt or unknown file yields the default (enabled,
/// no pinned networks) instead of failing the app.
pub fn parse_net_strategies(text: &str) -> NetStrategies {
    let mut store = NetStrategies::default();
    let top = match crate::tgproxy::parse_json(text) {
        Ok(Json::Obj(top)) => top,
        _ => return store,
    };
    fn field<'a>(obj: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
        obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    if let Some(Json::Bool(enabled)) = field(&top, "enabled") {
        store.enabled = *enabled;
    }
    if let Some(Json::Obj(networks)) = field(&top, "networks") {
        for (id, value) in networks {
            let Json::Obj(fields) = value else {
                continue;
            };
            let text_of = |key: &str| -> String {
                match field(fields, key) {
                    Some(Json::Str(s)) => s.trim().to_string(),
                    _ => String::new(),
                }
            };
            let name = text_of("name");
            let kind = normalize_kind(&text_of("kind"));
            let strategy = text_of("strategy");
            let updated_at = text_of("updated_at");
            let id = id.trim();
            if id.is_empty() || name.is_empty() || strategy.is_empty() {
                continue;
            }
            store.entries.insert(
                id.to_string(),
                NetStrategyEntry {
                    name,
                    kind,
                    strategy,
                    updated_at,
                },
            );
        }
    }
    store
}

/// Strategy name without the `.bat` suffix and case, for comparisons with the
/// names reported by the service/winws window title.
pub fn strategy_key(name: &str) -> String {
    let mut s = name.trim().to_lowercase();
    if let Some(stripped) = s.strip_suffix(".bat") {
        s = stripped.trim().to_string();
    }
    s
}

/// What the background scheduler should do with the bypass right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchPlan {
    /// Nothing to do (disabled, no pin, bypass stopped, already on it).
    None,
    /// A switch is needed, but tests/updates/dialogs are in progress: retry
    /// after they finish while the network stays the same.
    Defer,
    /// The pinned strategy file is not installed (for example after a zapret
    /// update); switch is skipped and the user is notified once.
    Missing(String),
    /// Switch the running bypass to this strategy (same launch method).
    Switch(String),
}

/// Pure decision function. `running_strategy` is `Some` only while the bypass
/// is active (service running or standalone winws); a stopped bypass is never
/// started by a network change.
pub fn plan_network_switch(
    enabled: bool,
    network_changed: bool,
    entry: Option<&NetStrategyEntry>,
    available: &[String],
    running_strategy: Option<&str>,
    busy: bool,
) -> SwitchPlan {
    if !enabled || !network_changed {
        return SwitchPlan::None;
    }
    let Some(entry) = entry else {
        return SwitchPlan::None;
    };
    let Some(running) = running_strategy else {
        return SwitchPlan::None;
    };
    if running.trim().is_empty() {
        return SwitchPlan::None;
    }
    let wanted = strategy_key(&entry.strategy);
    if wanted.is_empty() {
        return SwitchPlan::None;
    }
    if available.is_empty() {
        return SwitchPlan::None;
    }
    if !available.iter().any(|a| strategy_key(a) == wanted) {
        return SwitchPlan::Missing(entry.strategy.clone());
    }
    if strategy_key(running) == wanted {
        return SwitchPlan::None;
    }
    if busy {
        return SwitchPlan::Defer;
    }
    SwitchPlan::Switch(entry.strategy.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(id: &str, name: &str, kind: &str) -> NetIdentity {
        NetIdentity {
            id: id.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            detail: String::new(),
        }
    }

    fn entry(name: &str, strategy: &str) -> NetStrategyEntry {
        NetStrategyEntry {
            name: name.to_string(),
            kind: "wifi".to_string(),
            strategy: strategy.to_string(),
            updated_at: "2027-01-01 12:00:00".to_string(),
        }
    }

    #[test]
    fn remember_update_rename_remove_and_clear() {
        let mut store = NetStrategies::default();
        assert!(store.enabled);
        let home = net("a1b2c3d4e5f60718", "Home", "wifi");
        assert!(store.remember(&home.id, &home, "general (alt 2).bat", "2027-01-01 12:00:00"));
        assert!(!store.remember(&home.id, &home, "general (alt 2).bat", "2027-01-01 12:00:00"));
        assert_eq!(store.entry(&home.id).unwrap().strategy, "general (alt 2).bat");
        assert_eq!(store.entry(&home.id).unwrap().name, "Home");
        // Re-pinning replaces the strategy and timestamp.
        assert!(store.remember(&home.id, &home, "general (alt 3).bat", "2027-01-02 09:00:00"));
        assert_eq!(store.entry(&home.id).unwrap().strategy, "general (alt 3).bat");
        assert_eq!(store.entry(&home.id).unwrap().updated_at, "2027-01-02 09:00:00");
        // Rename changes only the display name.
        assert!(store.rename(&home.id, "Дом"));
        assert_eq!(store.entry(&home.id).unwrap().name, "Дом");
        assert!(!store.rename(&home.id, "   "));
        // Change strategy directly refreshes the timestamp.
        assert!(store.set_strategy(&home.id, "general.bat", "2027-01-03 10:00:00"));
        assert_eq!(store.entry(&home.id).unwrap().updated_at, "2027-01-03 10:00:00");
        assert!(!store.set_strategy(&home.id, "general.bat", "2027-01-04 10:00:00"));
        // Empty ids / strategies are ignored.
        assert!(!store.remember("", &home, "general.bat", "now"));
        assert!(!store.remember(&home.id, &home, "  ", "now"));
        assert!(store.remove(&home.id));
        assert!(!store.remove(&home.id));
        assert!(store.remember(&home.id, &home, "general.bat", "now"));
        assert!(store.clear());
        assert!(!store.clear());
        assert!(store.entries.is_empty());
    }

    #[test]
    fn entries_are_sorted_newest_first() {
        let mut store = NetStrategies::default();
        let a = net("id-a", "Old", "wifi");
        let b = net("id-b", "New", "ethernet");
        let c = net("id-c", "Alpha", "wifi");
        store.remember(&a.id, &a, "a.bat", "2026-12-20 08:00:00");
        store.remember(&b.id, &b, "b.bat", "2027-01-01 12:00:00");
        store.remember(&c.id, &c, "c.bat", "2026-12-28 19:00:00");
        let ids: Vec<String> = store.entries_sorted().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec!["id-b", "id-c", "id-a"]);
    }

    #[test]
    fn roundtrip_keeps_unicode_and_special_characters() {
        let mut store = NetStrategies::default();
        store.enabled = false;
        let ssid = net("0011223344556677", "Дом \"Миши\" \\ 5G\t\u{1}", "wifi");
        assert!(store.remember(
            &ssid.id,
            &ssid,
            "general (FAKE TLS AUTO).bat",
            "2027-01-01 12:40:00"
        ));
        let eth = net("8899aabbccddeeff", "Ethernet 2", "ethernet");
        assert!(store.remember(&eth.id, &eth, "general.bat", "2026-12-28 19:05:00"));
        let text = serialize_net_strategies(&store);
        let back = parse_net_strategies(&text);
        assert_eq!(back, store);
        assert!(text.contains("\"schema\": 1"));
        assert!(text.contains("\"enabled\": false"));
        assert!(text.contains("Дом \\\"Миши\\\""));

        let defaults = serialize_net_strategies(&NetStrategies::default());
        assert!(defaults.contains("\"enabled\": true"));
        assert!(defaults.contains("\"networks\": {}"));
        assert_eq!(parse_net_strategies(&defaults), NetStrategies::default());
    }

    #[test]
    fn corrupt_or_partial_json_falls_back_safely() {
        assert_eq!(parse_net_strategies("not json"), NetStrategies::default());
        assert_eq!(parse_net_strategies("{}"), NetStrategies::default());
        // enabled survives even when the map is broken; invalid entries are skipped.
        let text = r#"{"schema":1,"enabled":false,"networks":{
            "good":{"name":"Home","kind":"wifi","strategy":"general.bat","updated_at":"t"},
            "noname":{"name":"","kind":"wifi","strategy":"general.bat"},
            "nostrategy":{"name":"Cafe","kind":"wifi"},
            "badkind":{"name":"LAN","kind":"weird","strategy":"g.bat","updated_at":"t"}
        }}"#;
        let store = parse_net_strategies(text);
        assert!(!store.enabled);
        assert_eq!(store.entries.len(), 2);
        assert_eq!(store.entry("good").unwrap().name, "Home");
        assert_eq!(store.entry("badkind").unwrap().kind, "ethernet");
        assert!(store.entry("noname").is_none());
        assert!(store.entry("nostrategy").is_none());
    }

    #[test]
    fn file_roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!(
            "zapret-rust-test-netstrategies-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("network-strategies.json");
        assert_eq!(load_net_strategies_from(&path), NetStrategies::default());
        let mut store = NetStrategies::default();
        let home = net("a1b2c3d4e5f60718", "Home", "wifi");
        store.remember(&home.id, &home, "general.bat", "2027-01-01 12:00:00");
        save_net_strategies_to(&path, &store).unwrap();
        assert_eq!(load_net_strategies_from(&path), store);
        // Corrupt file on disk -> defaults, no panic.
        fs::write(&path, b"{ broken").unwrap();
        assert_eq!(load_net_strategies_from(&path), NetStrategies::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_switch_table() {
        let pinned = entry("Home", "general (alt 2).bat");
        let avail = vec![
            "general.bat".to_string(),
            "general (alt 2).bat".to_string(),
            "general (alt 3).bat".to_string(),
        ];
        // Disabled or unchanged network: nothing.
        assert_eq!(
            plan_network_switch(false, true, Some(&pinned), &avail, Some("general.bat"), false),
            SwitchPlan::None
        );
        assert_eq!(
            plan_network_switch(true, false, Some(&pinned), &avail, Some("general.bat"), false),
            SwitchPlan::None
        );
        // No pin for this network.
        assert_eq!(
            plan_network_switch(true, true, None, &avail, Some("general.bat"), false),
            SwitchPlan::None
        );
        // Bypass is stopped: never starts it on a network change.
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &avail, None, false),
            SwitchPlan::None
        );
        // Already running the pinned strategy (case/suffix-insensitive).
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &avail, Some("General (Alt 2)"), false),
            SwitchPlan::None
        );
        // Pinned file is not installed (empty list means unknown env: silent).
        assert_eq!(
            plan_network_switch(
                true,
                true,
                Some(&pinned),
                &["general.bat".to_string()],
                Some("general.bat"),
                false
            ),
            SwitchPlan::Missing("general (alt 2).bat".to_string())
        );
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &[], Some("general.bat"), false),
            SwitchPlan::None
        );
        // Busy: defer instead of dropping or switching mid-operation.
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &avail, Some("general.bat"), true),
            SwitchPlan::Defer
        );
        // Normal switch.
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &avail, Some("general.bat"), false),
            SwitchPlan::Switch("general (alt 2).bat".to_string())
        );
        // Running strategy without .bat suffix is still the same strategy.
        assert_eq!(
            plan_network_switch(true, true, Some(&pinned), &avail, Some("general (alt 2)"), false),
            SwitchPlan::None
        );
    }
}
