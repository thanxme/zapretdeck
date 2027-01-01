//! Local action journal for safe system fixes made from the DPI diagnostic page.
//!
//! Every DNS change is written to `%APPDATA%\ZapretDeck\actions.log` *before*
//! Windows settings are touched, together with the backup needed to undo it.
//! The file lives next to the other app data, is never uploaded anywhere and
//! can be removed together with app data only after active changes are
//! reverted (the UI guards that path).

use super::{now_string, write_atomic};
use std::fs;
use std::path::{Path, PathBuf};

const ACTIONS_FILE: &str = "actions.log";
const ACTIONS_HEADER: &str = "ZapretDeck actions v1";
const MAX_RECORDS: usize = 200;

/// Type of a user-visible system change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    DnsDoh,
}

impl ActionKind {
    fn as_str(self) -> &'static str {
        match self {
            ActionKind::DnsDoh => "dns_doh",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "dns_doh" => Some(ActionKind::DnsDoh),
            _ => None,
        }
    }
}

/// Lifecycle of one change. `Pending` is written before touching Windows and
/// stays active after a crash so the UI can offer a rollback on next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionStatus {
    Pending,
    Applied,
    Reverted,
    AutoReverted,
    Failed,
}

impl ActionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ActionStatus::Pending => "pending",
            ActionStatus::Applied => "applied",
            ActionStatus::Reverted => "reverted",
            ActionStatus::AutoReverted => "auto_reverted",
            ActionStatus::Failed => "failed",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(ActionStatus::Pending),
            "applied" => Some(ActionStatus::Applied),
            "reverted" => Some(ActionStatus::Reverted),
            "auto_reverted" => Some(ActionStatus::AutoReverted),
            "failed" => Some(ActionStatus::Failed),
            _ => None,
        }
    }
    pub fn is_active(self) -> bool {
        matches!(self, ActionStatus::Pending | ActionStatus::Applied)
    }
}

/// One recorded change with enough data to display it and to roll it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionRecord {
    pub id: String,
    pub kind: ActionKind,
    pub status: ActionStatus,
    pub created_at: String,
    pub reverted_at: String,
    pub adapter_name: String,
    pub adapter_guid: String,
    pub was_static_v4: bool,
    pub orig_v4: String,
    pub was_static_v6: bool,
    pub orig_v6: String,
    pub resolver_id: String,
    pub resolver_name: String,
    pub new_v4: String,
    pub new_v6: String,
    pub doh_template: String,
    pub verdict_before: String,
    pub verdict_after: String,
    pub last_error: String,
}

impl ActionRecord {
    pub fn is_active(&self) -> bool {
        self.status.is_active()
    }

    pub fn display_servers(&self) -> String {
        let mut parts = Vec::new();
        if !self.new_v4.is_empty() {
            parts.push(self.new_v4.clone());
        }
        if !self.new_v6.is_empty() {
            parts.push(self.new_v6.clone());
        }
        parts.join(" · ")
    }

    /// Text for the "before" side of a change: DHCP or the previous list.
    pub fn before_servers(&self) -> String {
        if !self.was_static_v4 && !self.was_static_v6 {
            return String::new();
        }
        let mut parts = Vec::new();
        if self.was_static_v4 && !self.orig_v4.is_empty() {
            parts.push(self.orig_v4.clone());
        }
        if self.was_static_v6 && !self.orig_v6.is_empty() {
            parts.push(self.orig_v6.clone());
        }
        parts.join(" · ")
    }
}

/// Folder with the action journal (honors `APPDATA` like other app data).
pub fn actions_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
}

pub fn actions_path() -> PathBuf {
    actions_dir().join(ACTIONS_FILE)
}

/// Unique id for a new action, based on local time plus a process-wide counter.
pub fn new_action_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{prefix}-{ms}-{n}")
}

pub fn load_actions() -> Vec<ActionRecord> {
    load_actions_at(&actions_path())
}

/// Inserts or replaces a record (matched by id) and persists the journal.
pub fn actions_upsert(rec: &ActionRecord) -> Result<(), String> {
    let path = actions_path();
    let mut records = load_actions_at(&path);
    match records.iter_mut().find(|r| r.id == rec.id) {
        Some(slot) => *slot = rec.clone(),
        None => {
            records.push(rec.clone());
            prune_records(&mut records);
        }
    }
    save_actions_at(&path, &records)
}

/// Applies `edit` to the record with `id`, if it exists, and saves the journal.
pub fn actions_update<F: FnOnce(&mut ActionRecord)>(id: &str, edit: F) -> Result<(), String> {
    let path = actions_path();
    let mut records = load_actions_at(&path);
    let Some(rec) = records.iter_mut().find(|r| r.id == id) else {
        return Err("record not found".to_string());
    };
    edit(rec);
    save_actions_at(&path, &records)
}

/// Active DNS changes, newest first.
pub fn active_dns_actions() -> Vec<ActionRecord> {
    let mut list: Vec<ActionRecord> = load_actions()
        .into_iter()
        .filter(|r| r.kind == ActionKind::DnsDoh && r.is_active())
        .collect();
    list.reverse();
    list
}

fn prune_records(records: &mut Vec<ActionRecord>) {
    if records.len() <= MAX_RECORDS {
        return;
    }
    // Drop the oldest inactive entries first; active changes are never pruned.
    let mut i = 0;
    while records.len() > MAX_RECORDS && i < records.len() {
        if records[i].is_active() {
            i += 1;
        } else {
            records.remove(i);
        }
    }
}

fn load_actions_at(path: &Path) -> Vec<ActionRecord> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line == ACTIONS_HEADER {
            continue;
        }
        if let Some(rec) = decode_record(line) {
            out.push(rec);
        }
    }
    out
}

fn save_actions_at(path: &Path, records: &[ActionRecord]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut text = String::new();
    text.push_str(ACTIONS_HEADER);
    text.push('\n');
    for rec in records {
        text.push_str(&encode_record(rec));
        text.push('\n');
    }
    write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
}

fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn dec(s: &str) -> Option<String> {
    if s.len() % 2 != 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
        i += 2;
    }
    String::from_utf8(out).ok()
}

fn encode_record(r: &ActionRecord) -> String {
    let fields: [(&str, String); 19] = [
        ("id", r.id.clone()),
        ("kind", r.kind.as_str().to_string()),
        ("status", r.status.as_str().to_string()),
        ("created", r.created_at.clone()),
        ("reverted", r.reverted_at.clone()),
        ("adapter", r.adapter_name.clone()),
        ("guid", r.adapter_guid.clone()),
        ("sv4", if r.was_static_v4 { "1" } else { "0" }.to_string()),
        ("ov4", r.orig_v4.clone()),
        ("sv6", if r.was_static_v6 { "1" } else { "0" }.to_string()),
        ("ov6", r.orig_v6.clone()),
        ("rid", r.resolver_id.clone()),
        ("rname", r.resolver_name.clone()),
        ("nv4", r.new_v4.clone()),
        ("nv6", r.new_v6.clone()),
        ("doh", r.doh_template.clone()),
        ("vb", r.verdict_before.clone()),
        ("va", r.verdict_after.clone()),
        ("err", r.last_error.clone()),
    ];
    let mut line = String::from("REC");
    for (key, val) in fields {
        line.push(' ');
        line.push_str(key);
        line.push('=');
        line.push_str(&enc(&val));
    }
    line
}

fn decode_record(line: &str) -> Option<ActionRecord> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "REC" {
        return None;
    }
    // Fields are hex-encoded and order-independent.
    let mut f: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for token in parts {
        let (k, v) = token.split_once('=')?;
        f.insert(k, dec(v)?);
    }
    let val = |k: &str| f.get(k).cloned().unwrap_or_default();
    let id = val("id");
    if id.is_empty() {
        return None;
    }
    let kind = ActionKind::parse(&val("kind"))?;
    let status = ActionStatus::parse(&val("status"))?;
    Some(ActionRecord {
        id,
        kind,
        status,
        created_at: val("created"),
        reverted_at: val("reverted"),
        adapter_name: val("adapter"),
        adapter_guid: val("guid"),
        was_static_v4: val("sv4") == "1",
        orig_v4: val("ov4"),
        was_static_v6: val("sv6") == "1",
        orig_v6: val("ov6"),
        resolver_id: val("rid"),
        resolver_name: val("rname"),
        new_v4: val("nv4"),
        new_v6: val("nv6"),
        doh_template: val("doh"),
        verdict_before: val("vb"),
        verdict_after: val("va"),
        last_error: val("err"),
    })
}

/// Timestamp text for a finished action; kept here so callers don't format it.
pub fn action_now() -> String {
    now_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ActionRecord {
        ActionRecord {
            id: "dns-1".into(),
            kind: ActionKind::DnsDoh,
            status: ActionStatus::Applied,
            created_at: "2027-01-01 10:00:00".into(),
            reverted_at: String::new(),
            adapter_name: "Ethernet".into(),
            adapter_guid: "{11111111-2222-3333-4444-555555555555}".into(),
            was_static_v4: false,
            orig_v4: String::new(),
            was_static_v6: false,
            orig_v6: String::new(),
            resolver_id: "cloudflare".into(),
            resolver_name: "Cloudflare".into(),
            new_v4: "1.1.1.1 1.0.0.1".into(),
            new_v6: "2606:4700:4700::1111".into(),
            doh_template: "https://cloudflare-dns.com/dns-query".into(),
            verdict_before: "blocked".into(),
            verdict_after: "ok".into(),
            last_error: String::new(),
        }
    }

    #[test]
    fn action_record_roundtrip_keeps_unicode_and_spaces() {
        let mut rec = sample();
        rec.adapter_name = "Беспроводная сеть «Дом»".into();
        let line = encode_record(&rec);
        assert!(line.starts_with("REC "));
        assert!(!line.contains('\n'));
        assert!(!line.contains('\r'));
        assert!(line.split_whitespace().skip(1).all(|t| t.contains('=')));
        let back = decode_record(&line).expect("decode");
        assert_eq!(back, rec);
    }

    #[test]
    fn action_journal_roundtrip_and_active_lookup() {
        let dir = std::env::temp_dir().join(format!(
            "zapret-actions-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join(ACTIONS_FILE);
        let mut a = sample();
        a.id = "a".into();
        a.status = ActionStatus::Applied;
        let mut b = sample();
        b.id = "b".into();
        b.status = ActionStatus::Reverted;
        b.reverted_at = "2027-01-01 10:05:00".into();
        save_actions_at(&path, &[a.clone(), b.clone()]).unwrap();
        let loaded = load_actions_at(&path);
        assert_eq!(loaded, vec![a.clone(), b]);
        let active: Vec<_> = loaded.iter().filter(|r| r.is_active()).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, "a");
        assert_eq!(active[0].before_servers(), "");
        assert_eq!(active[0].display_servers(), "1.1.1.1 1.0.0.1 · 2606:4700:4700::1111");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn action_journal_ignores_broken_lines_but_keeps_valid_ones() {
        let dir = std::env::temp_dir().join(format!(
            "zapret-actions-broken-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join(ACTIONS_FILE);
        let good = encode_record(&sample());
        let text = format!("{ACTIONS_HEADER}\nnot a record\nREC id=zz kind=bad status=applied\n{good}\n");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, text).unwrap();
        let loaded = load_actions_at(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "dns-1");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_action_ids_are_unique() {
        let a = new_action_id("dns");
        let b = new_action_id("dns");
        assert_ne!(a, b);
        assert!(a.starts_with("dns-"));
    }
}
