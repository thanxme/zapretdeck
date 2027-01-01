//! Watchdog monitoring history (2.2): 5-minute slices for 7 days, the last
//! 300 checks and the last 50 incidents.
//!
//! Stored locally in `%APPDATA%\ZapretDeck\watchdog-history.json` with atomic
//! writes. Tolerant parser: a missing or corrupt file yields an empty history
//! and never blocks the app. No network names or URLs are written here: only
//! an opaque network id, strategy names, timings and results.

use super::*;
use crate::tgproxy::{parse_json, Json};

pub const WD_MAX_CHECKS: usize = 300;
pub const WD_MAX_INCIDENTS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Hour,
    Day,
    Week,
}

impl Period {
    pub fn secs(self) -> u64 {
        match self {
            Period::Hour => 3600,
            Period::Day => 86_400,
            Period::Week => 7 * 86_400,
        }
    }
}

impl Default for Period {
    fn default() -> Self {
        Period::Day
    }
}

/// One recorded watchdog check (newest first in [`WatchdogHistory::checks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRecord {
    pub time: u64,
    pub ok: bool,
    /// Main success with a warning: optional services missed their threshold.
    pub degraded: bool,
    pub avg_ms: Option<u32>,
    pub gateway_ok: bool,
    pub gateway_ms: Option<u32>,
    /// `"service"` or `"manual"`; empty when the bypass was not active.
    pub bypass_mode: String,
    pub strategy: String,
    /// UI action code: `""`, `"degraded"`, `"restart 1/3"`, `"reselect"`,
    /// `"recovered"`, `"pause"`, `"gateway"`.
    pub action: String,
    pub network_id: String,
    pub targets: Vec<TargetProbe>,
}

/// 5-minute aggregate of checks for one target host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetSlice {
    pub host: String,
    pub ok: u32,
    pub failed: u32,
    pub sum_ms: u64,
    pub max_ms: u32,
}

impl TargetSlice {
    pub fn avg_ms(&self) -> Option<u32> {
        if self.ok > 0 {
            Some((self.sum_ms / self.ok as u64) as u32)
        } else {
            None
        }
    }
}

/// 5-minute aggregate of checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySlice {
    pub start: u64,
    pub total: u32,
    pub ok: u32,
    pub failed: u32,
    pub sum_ms: u64,
    pub max_ms: u32,
    pub restarts: u8,
    pub reselects: u8,
    pub paused: bool,
    /// Per-target aggregates (including the gateway under host `"gateway"`).
    pub targets: Vec<TargetSlice>,
}

impl HistorySlice {
    fn new(start: u64) -> Self {
        Self {
            start,
            total: 0,
            ok: 0,
            failed: 0,
            sum_ms: 0,
            max_ms: 0,
            restarts: 0,
            reselects: 0,
            paused: false,
            targets: Vec::new(),
        }
    }
    pub fn target(&self, host: &str) -> Option<&TargetSlice> {
        self.targets.iter().find(|t| t.host == host)
    }
}

/// Key used for the gateway aggregate inside `HistorySlice::targets`.
pub const WD_GATEWAY_KEY: &str = "gateway";

fn update_target_slice(
    list: &mut Vec<TargetSlice>,
    host: &str,
    ok: bool,
    ms: Option<u32>,
) {
    let idx = match list.iter().position(|t| t.host == host) {
        Some(i) => i,
        None => {
            list.push(TargetSlice {
                host: host.to_string(),
                ..Default::default()
            });
            list.len() - 1
        }
    };
    let t = &mut list[idx];
    if ok {
        t.ok = t.ok.saturating_add(1);
        let ms = ms.unwrap_or(0);
        t.sum_ms = t.sum_ms.saturating_add(ms as u64);
        t.max_ms = t.max_ms.max(ms);
    } else {
        t.failed = t.failed.saturating_add(1);
    }
}

/// One finished incident.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchdogIncident {
    pub started_at: u64,
    pub ended_at: u64,
    pub kind: String,
    pub result: String,
    pub strategy: String,
    pub final_strategy: String,
    pub restarts: u8,
    pub reselect: bool,
    pub as_service: bool,
    pub network_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchdogHistory {
    /// Ascending by `start`.
    pub slices: Vec<HistorySlice>,
    /// Newest first.
    pub checks: Vec<CheckRecord>,
    /// Newest first.
    pub incidents: Vec<WatchdogIncident>,
}

impl WatchdogHistory {
    fn slice_mut(&mut self, time: u64) -> &mut HistorySlice {
        let start = time - time % WATCHDOG_SLICE_SECS;
        let idx = match self
            .slices
            .binary_search_by_key(&start, |s| s.start)
        {
            Ok(i) => i,
            Err(i) => {
                self.slices.insert(i, HistorySlice::new(start));
                i
            }
        };
        &mut self.slices[idx]
    }

    pub fn add_check(&mut self, rec: CheckRecord) {
        let time = rec.time;
        let ok = rec.ok;
        let avg = rec.avg_ms;
        let action_restart = action_restart_attempt(&rec.action);
        let action_reselect = rec.action == "reselect";
        let s = self.slice_mut(time);
        s.total = s.total.saturating_add(1);
        if ok {
            s.ok = s.ok.saturating_add(1);
            let ms = avg.unwrap_or(0);
            s.sum_ms = s.sum_ms.saturating_add(ms as u64);
            s.max_ms = s.max_ms.max(ms);
        } else {
            s.failed = s.failed.saturating_add(1);
        }
        if let Some(attempt) = action_restart {
            s.restarts = s.restarts.max(attempt);
        }
        if action_reselect {
            s.reselects = s.reselects.max(1);
        }
        // Per-target aggregates (the gateway is stored under its own key).
        for t in &rec.targets {
            update_target_slice(&mut s.targets, &t.host, t.ok, t.ms);
        }
        update_target_slice(
            &mut s.targets,
            WD_GATEWAY_KEY,
            rec.gateway_ok,
            rec.gateway_ms,
        );
        self.checks.insert(0, rec);
        if self.checks.len() > WD_MAX_CHECKS {
            self.checks.truncate(WD_MAX_CHECKS);
        }
    }

    pub fn add_incident(&mut self, inc: WatchdogIncident) {
        let start = inc.started_at;
        let restarts = inc.restarts;
        let reselect = inc.reselect;
        self.incidents.insert(0, inc);
        if self.incidents.len() > WD_MAX_INCIDENTS {
            self.incidents.truncate(WD_MAX_INCIDENTS);
        }
        let s = self.slice_mut(start);
        s.restarts = s.restarts.max(restarts);
        if reselect {
            s.reselects = s.reselects.max(1);
        }
    }

    pub fn mark_paused(&mut self, now: u64) {
        self.slice_mut(now).paused = true;
    }

    pub fn prune(&mut self, now: u64) {
        let cutoff = now.saturating_sub(WATCHDOG_RETENTION_SECS);
        self.slices.retain(|s| s.start >= cutoff);
        self.checks.retain(|c| c.time >= cutoff);
        self.incidents.retain(|i| i.started_at >= cutoff);
    }

}

fn action_restart_attempt(action: &str) -> Option<u8> {
    let rest = action.strip_prefix("restart ")?;
    let (n, _) = rest.split_once('/')?;
    n.trim().parse::<u8>().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetStat {
    pub host: String,
    pub checks: u32,
    pub ok: u32,
    pub fails: u32,
    pub avg_ms: Option<u32>,
    pub worst_ms: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryStats {
    pub checks: u32,
    pub ok: u32,
    pub failed: u32,
    pub incidents: u32,
    pub restarts: u32,
    pub reselects: u32,
    pub avg_ms: Option<u32>,
    pub p95_ms: Option<u32>,
    pub worst_ms: Option<u32>,
    /// 0..100; 0 when there were no checks.
    pub availability: f32,
}

pub fn stats_for(hist: &WatchdogHistory, period: Period, now: u64) -> HistoryStats {
    let cutoff = now.saturating_sub(period.secs());
    let mut st = HistoryStats::default();
    let mut sum_ms = 0u64;
    let mut worst = 0u32;
    for s in &hist.slices {
        if s.start < cutoff || s.start > now {
            continue;
        }
        st.checks = st.checks.saturating_add(s.total);
        st.ok = st.ok.saturating_add(s.ok);
        st.failed = st.failed.saturating_add(s.failed);
        st.restarts = st.restarts.saturating_add(s.restarts as u32);
        st.reselects = st.reselects.saturating_add(s.reselects as u32);
        sum_ms = sum_ms.saturating_add(s.sum_ms);
        worst = worst.max(s.max_ms);
    }
    st.incidents = hist
        .incidents
        .iter()
        .filter(|i| i.started_at >= cutoff && i.started_at <= now)
        .count() as u32;
    if st.ok > 0 {
        st.avg_ms = Some((sum_ms / st.ok as u64) as u32);
        st.worst_ms = Some(worst);
        st.availability = (st.ok as f32 / st.checks.max(1) as f32 * 100.0).clamp(0.0, 100.0);
    }
    let mut vals: Vec<u32> = hist
        .checks
        .iter()
        .filter(|c| c.time >= cutoff && c.time <= now && c.ok)
        .filter_map(|c| c.avg_ms)
        .collect();
    if !vals.is_empty() {
        vals.sort_unstable();
        let idx = ((vals.len() as f32 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(vals.len() - 1);
        st.p95_ms = Some(vals[idx]);
    }
    st
}

/// Statistics per configured target and the gateway, computed from the
/// 5-minute slice aggregates inside the period. Targets without any checks in
/// the period (for example disabled ones) are returned with zero checks.
/// The gateway row is always the last element (host = `"gateway"`).
pub fn target_stats(
    hist: &WatchdogHistory,
    targets: &[TargetDef],
    period: Period,
    now: u64,
) -> Vec<TargetStat> {
    let cutoff = now.saturating_sub(period.secs());
    let mut hosts: Vec<String> = targets.iter().map(|t| t.host()).collect();
    hosts.push(WD_GATEWAY_KEY.to_string());
    let mut out: Vec<TargetStat> = hosts
        .into_iter()
        .map(|host| TargetStat {
            host,
            checks: 0,
            ok: 0,
            fails: 0,
            avg_ms: None,
            worst_ms: None,
        })
        .collect();
    let mut sums = vec![0u64; out.len()];
    for s in hist.slices.iter().filter(|s| s.start >= cutoff && s.start <= now) {
        for ts in &s.targets {
            let Some(i) = out.iter().position(|t| t.host == ts.host) else {
                continue;
            };
            let t = &mut out[i];
            t.checks = t.checks.saturating_add(ts.ok.saturating_add(ts.failed));
            t.ok = t.ok.saturating_add(ts.ok);
            t.fails = t.fails.saturating_add(ts.failed);
            sums[i] = sums[i].saturating_add(ts.sum_ms);
            if ts.ok > 0 {
                let w = ts.max_ms;
                t.worst_ms = Some(t.worst_ms.unwrap_or(0).max(w));
            }
        }
    }
    for (i, t) in out.iter_mut().enumerate() {
        if t.ok > 0 {
            t.avg_ms = Some((sums[i] / t.ok as u64) as u32);
        }
    }
    out
}

/// Average latency per target host for one 5-minute slice (for charts).
pub fn slice_target_avg(slice: &HistorySlice, host: &str) -> Option<u32> {
    slice.target(host).and_then(|t| t.avg_ms())
}

// ===================== monitoring-based auto-selection trigger =====================

/// Minimum number of watchdog checks in the last 24 hours before the
/// monitoring trigger is allowed to fire (30 checks ≈ 30 minutes at the
/// default 60 s interval, or 2.5 hours at the 300 s interval).
pub const AUTO_TRIGGER_MIN_CHECKS: u32 = 30;
/// Availability (percent, last 24 hours) below which the connection counts as
/// degraded for the auto-selection trigger.
pub const AUTO_TRIGGER_AVAILABILITY_PCT: f32 = 99.0;
/// Absolute number of failed checks in 24 hours that also fires the trigger
/// (even when availability is still at or above 99%, e.g. at 30 s intervals).
pub const AUTO_TRIGGER_MIN_FAILED: u32 = 3;
/// Auto-selection (scheduled or triggered) runs at most once per this period.
pub const AUTO_TRIGGER_COOLDOWN_SECS: u64 = 12 * 3600;
/// The latest check must be this recent; stale history (bypass stopped,
/// watchdog off, pause without checks) never triggers.
pub const AUTO_TRIGGER_FRESH_SECS: u64 = 30 * 60;

/// State of the monitoring-based trigger for strategy auto-selection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutoTriggerStatus {
    pub checks: u32,
    pub failed: u32,
    pub availability: f32,
    /// Time of the most recent watchdog check within the 24-hour window
    /// (0 when there are no checks in the window).
    pub last_check_ts: u64,
    pub enough_data: bool,
    pub fresh: bool,
    /// Enough data and either availability < 99% or failed >= 3.
    pub unhealthy: bool,
    /// Seconds until another auto-selection is allowed (0 = allowed now).
    pub cooldown_left: u64,
    /// The trigger would start auto-selection now.
    pub due: bool,
}

/// Evaluates the last 24 hours of watchdog history for the auto-selection
/// trigger. Pure function: the scheduler additionally requires a running
/// bypass and the watchdog in its normal monitoring phase, and the UI shows
/// the same numbers on the "Strategy finder" page.
pub fn auto_trigger_status(
    hist: &WatchdogHistory,
    now: u64,
    last_auto_ts: u64,
) -> AutoTriggerStatus {
    let st = stats_for(hist, Period::Day, now);
    let cutoff = now.saturating_sub(Period::Day.secs());
    let last_check_ts = hist
        .checks
        .iter()
        .filter(|c| c.time >= cutoff && c.time <= now)
        .map(|c| c.time)
        .max()
        .unwrap_or(0);
    let enough_data = st.checks >= AUTO_TRIGGER_MIN_CHECKS;
    let unhealthy = enough_data
        && (st.failed >= AUTO_TRIGGER_MIN_FAILED
            || (st.checks > 0 && st.availability < AUTO_TRIGGER_AVAILABILITY_PCT));
    let fresh =
        last_check_ts > 0 && now.saturating_sub(last_check_ts) <= AUTO_TRIGGER_FRESH_SECS;
    let cooldown_left = if last_auto_ts == 0 {
        0
    } else {
        last_auto_ts
            .saturating_add(AUTO_TRIGGER_COOLDOWN_SECS)
            .saturating_sub(now)
            .min(AUTO_TRIGGER_COOLDOWN_SECS)
    };
    let due = unhealthy && fresh && cooldown_left == 0;
    AutoTriggerStatus {
        checks: st.checks,
        failed: st.failed,
        availability: st.availability,
        last_check_ts,
        enough_data,
        fresh,
        unhealthy,
        cooldown_left,
        due,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    Off,
    Ok,
    Warn,
    Err,
}

fn slice_slot_state(s: &HistorySlice) -> SlotState {
    if s.paused {
        SlotState::Err
    } else if s.total == 0 && s.restarts == 0 && s.reselects == 0 {
        SlotState::Off
    } else if s.failed > 0 || s.restarts > 0 || s.reselects > 0 {
        SlotState::Warn
    } else {
        SlotState::Ok
    }
}

fn worse(a: SlotState, b: SlotState) -> SlotState {
    fn rank(s: SlotState) -> u8 {
        match s {
            SlotState::Off => 0,
            SlotState::Ok => 1,
            SlotState::Warn => 2,
            SlotState::Err => 3,
        }
    }
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// 48 half-hour activity slots from oldest to newest (00:00 .. now), used by
/// the compact monitoring card.
pub fn half_hour_slots(hist: &WatchdogHistory, now: u64) -> Vec<SlotState> {
    const SLOT: u64 = 1800;
    const COUNT: usize = 48;
    let current = now - now % SLOT;
    let first = current.saturating_sub((COUNT as u64 - 1) * SLOT);
    let mut out = vec![SlotState::Off; COUNT];
    for s in &hist.slices {
        if s.start + WATCHDOG_SLICE_SECS <= first || s.start >= current + SLOT {
            continue;
        }
        let idx = ((s.start - first) / SLOT) as usize;
        if idx < COUNT {
            out[idx] = worse(out[idx], slice_slot_state(s));
        }
    }
    out
}

/// Classifies a 5-minute slice for the detailed chart.
pub fn slice_state(s: &HistorySlice) -> SlotState {
    slice_slot_state(s)
}

/// Watchdog state published to the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchdogSnapshot {
    pub phase: WatchdogPhase,
    pub fail_streak: u32,
    pub ok_streak: u32,
    pub last_check_ts: u64,
    pub last_ok: bool,
    pub last_avg_ms: Option<u32>,
    pub last_gateway_ok: bool,
    /// Gateway IP used by the latest ARP check (for display only).
    pub gateway_ip: String,
    pub paused_until: Option<u64>,
    pub pause_reason: Option<PauseReason>,
    pub restart_attempt: u8,
    pub incident_started: u64,
    pub bypass_active: bool,
    pub bypass_service: bool,
    pub strategy: String,
    pub next_probe_ts: u64,
    pub network_id: String,
    pub network_name: String,
    pub reselect: bool,
}

impl Default for WatchdogSnapshot {
    fn default() -> Self {
        Self {
            phase: WatchdogPhase::Disabled,
            fail_streak: 0,
            ok_streak: 0,
            last_check_ts: 0,
            last_ok: false,
            last_avg_ms: None,
            last_gateway_ok: false,
            gateway_ip: String::new(),
            paused_until: None,
            pause_reason: None,
            restart_attempt: 0,
            incident_started: 0,
            bypass_active: false,
            bypass_service: false,
            strategy: String::new(),
            next_probe_ts: 0,
            network_id: String::new(),
            network_name: String::new(),
            reselect: false,
        }
    }
}

/// Result of the automatic reselect (filled by the UI when the test ends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReselectOutcome {
    pub ok: bool,
    pub cancelled: bool,
    pub strategy: String,
}

// ===================== storage =====================

pub fn watchdog_history_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("watchdog-history.json")
}

pub fn load_watchdog_history() -> WatchdogHistory {
    load_watchdog_history_from(&watchdog_history_path())
}

pub fn load_watchdog_history_from(path: &Path) -> WatchdogHistory {
    match fs::read_to_string(path) {
        Ok(text) => parse_watchdog_history(&text),
        Err(_) => WatchdogHistory::default(),
    }
}

pub fn save_watchdog_history(hist: &WatchdogHistory) -> Result<(), String> {
    save_watchdog_history_to(&watchdog_history_path(), hist)
}

pub fn save_watchdog_history_to(path: &Path, hist: &WatchdogHistory) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("watchdog history dir: {e}"))?;
    }
    write_atomic(path, serialize_watchdog_history(hist).as_bytes())
        .map_err(|e| format!("save watchdog history: {e}"))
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

fn opt_num(v: Option<u32>) -> String {
    match v {
        Some(n) => n.to_string(),
        None => "null".to_string(),
    }
}

pub fn serialize_watchdog_history(hist: &WatchdogHistory) -> String {
    let mut out = String::new();
    out.push_str("{\n  \"schema\": 1,\n  \"slices\": [");
    for (i, s) in hist.slices.iter().enumerate() {
        out.push_str(if i == 0 { "\n    " } else { ",\n    " });
        out.push_str(&format!(
            "{{\"start\": {}, \"total\": {}, \"ok\": {}, \"failed\": {}, \"sum_ms\": {}, \"max_ms\": {}, \"restarts\": {}, \"reselects\": {}, \"paused\": {}, \"targets\": [{}]}}",
            s.start, s.total, s.ok, s.failed, s.sum_ms, s.max_ms, s.restarts, s.reselects,
            if s.paused { "true" } else { "false" },
            s.targets
                .iter()
                .map(|t| format!(
                    "{{\"host\": {}, \"ok\": {}, \"failed\": {}, \"sum_ms\": {}, \"max_ms\": {}}}",
                    json_escape(&t.host),
                    t.ok,
                    t.failed,
                    t.sum_ms,
                    t.max_ms
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !hist.slices.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n  \"checks\": [");
    for (i, c) in hist.checks.iter().enumerate() {
        out.push_str(if i == 0 { "\n    " } else { ",\n    " });
        out.push_str(&format!(
            "{{\"time\": {}, \"ok\": {}, \"degraded\": {}, \"avg_ms\": {}, \"gw_ok\": {}, \"gw_ms\": {}, \"mode\": {}, \"strategy\": {}, \"action\": {}, \"net\": {}, \"targets\": [",
            c.time,
            if c.ok { "true" } else { "false" },
            if c.degraded { "true" } else { "false" },
            opt_num(c.avg_ms),
            if c.gateway_ok { "true" } else { "false" },
            opt_num(c.gateway_ms),
            json_escape(&c.bypass_mode),
            json_escape(&c.strategy),
            json_escape(&c.action),
            json_escape(&c.network_id)
        ));
        for (j, t) in c.targets.iter().enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!(
                "{{\"host\": {}, \"ok\": {}, \"ms\": {}, \"timeout\": {}}}",
                json_escape(&t.host),
                if t.ok { "true" } else { "false" },
                opt_num(t.ms),
                if t.timeout { "true" } else { "false" }
            ));
        }
        out.push_str("]}");
    }
    if !hist.checks.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n  \"incidents\": [");
    for (i, inc) in hist.incidents.iter().enumerate() {
        out.push_str(if i == 0 { "\n    " } else { ",\n    " });
        out.push_str(&format!(
            "{{\"start\": {}, \"end\": {}, \"kind\": {}, \"result\": {}, \"strategy\": {}, \"final\": {}, \"restarts\": {}, \"reselect\": {}, \"as_service\": {}, \"net\": {}}}",
            inc.started_at,
            inc.ended_at,
            json_escape(&inc.kind),
            json_escape(&inc.result),
            json_escape(&inc.strategy),
            json_escape(&inc.final_strategy),
            inc.restarts,
            if inc.reselect { "true" } else { "false" },
            if inc.as_service { "true" } else { "false" },
            json_escape(&inc.network_id)
        ));
    }
    if !hist.incidents.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("]\n}\n");
    out
}

fn field<'a>(obj: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn text_of(obj: &[(String, Json)], key: &str) -> String {
    match field(obj, key) {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn num_u64(v: Option<&Json>) -> Option<u64> {
    match v {
        Some(Json::Num(s)) => s.parse::<u64>().ok(),
        Some(Json::Str(s)) => s.parse::<u64>().ok(),
        _ => None,
    }
}

fn num_u32(v: Option<&Json>) -> Option<u32> {
    num_u64(v).and_then(|n| u32::try_from(n).ok())
}

fn bool_of(v: Option<&Json>) -> Option<bool> {
    match v {
        Some(Json::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// Tolerant parser: corrupt file or unknown fields yield an empty/partial
/// history instead of failing the app.
pub fn parse_watchdog_history(text: &str) -> WatchdogHistory {
    let mut hist = WatchdogHistory::default();
    let Ok(Json::Obj(top)) = parse_json(text) else {
        return hist;
    };
    if let Some(Json::Arr(items)) = field(&top, "slices") {
        for item in items {
            let Json::Obj(o) = item else { continue };
            let Some(start) = num_u64(field(o, "start")) else {
                continue;
            };
            let mut targets = Vec::new();
            if let Some(Json::Arr(ts)) = field(o, "targets") {
                for t in ts {
                    let Json::Obj(to) = t else { continue };
                    let host = text_of(to, "host");
                    if host.is_empty() {
                        continue;
                    }
                    targets.push(TargetSlice {
                        host,
                        ok: num_u32(field(to, "ok")).unwrap_or(0),
                        failed: num_u32(field(to, "failed")).unwrap_or(0),
                        sum_ms: num_u64(field(to, "sum_ms")).unwrap_or(0),
                        max_ms: num_u32(field(to, "max_ms")).unwrap_or(0),
                    });
                }
            }
            hist.slices.push(HistorySlice {
                start: start - start % WATCHDOG_SLICE_SECS,
                total: num_u32(field(o, "total")).unwrap_or(0),
                ok: num_u32(field(o, "ok")).unwrap_or(0),
                failed: num_u32(field(o, "failed")).unwrap_or(0),
                sum_ms: num_u64(field(o, "sum_ms")).unwrap_or(0),
                max_ms: num_u32(field(o, "max_ms")).unwrap_or(0),
                restarts: num_u32(field(o, "restarts")).unwrap_or(0).min(255) as u8,
                reselects: num_u32(field(o, "reselects")).unwrap_or(0).min(255) as u8,
                paused: bool_of(field(o, "paused")).unwrap_or(false),
                targets,
            });
        }
        hist.slices.sort_by_key(|s| s.start);
        hist.slices.dedup_by_key(|s| s.start);
    }
    if let Some(Json::Arr(items)) = field(&top, "checks") {
        for item in items {
            let Json::Obj(o) = item else { continue };
            let Some(time) = num_u64(field(o, "time")) else {
                continue;
            };
            let mut targets = Vec::new();
            if let Some(Json::Arr(ts)) = field(o, "targets") {
                for t in ts {
                    let Json::Obj(to) = t else { continue };
                    let host = text_of(to, "host");
                    if host.is_empty() {
                        continue;
                    }
                    targets.push(TargetProbe {
                        host,
                        ok: bool_of(field(to, "ok")).unwrap_or(false),
                        ms: num_u32(field(to, "ms")),
                        timeout: bool_of(field(to, "timeout")).unwrap_or(false),
                    });
                }
            }
            hist.checks.push(CheckRecord {
                time,
                ok: bool_of(field(o, "ok")).unwrap_or(false),
                degraded: bool_of(field(o, "degraded")).unwrap_or(false),
                avg_ms: num_u32(field(o, "avg_ms")),
                gateway_ok: bool_of(field(o, "gw_ok")).unwrap_or(false),
                gateway_ms: num_u32(field(o, "gw_ms")),
                bypass_mode: text_of(o, "mode"),
                strategy: text_of(o, "strategy"),
                action: text_of(o, "action"),
                network_id: text_of(o, "net"),
                targets,
            });
        }
        hist.checks.sort_by(|a, b| b.time.cmp(&a.time));
        hist.checks.truncate(WD_MAX_CHECKS);
    }
    if let Some(Json::Arr(items)) = field(&top, "incidents") {
        for item in items {
            let Json::Obj(o) = item else { continue };
            let Some(start) = num_u64(field(o, "start")) else {
                continue;
            };
            let kind = text_of(o, "kind");
            if !matches!(
                kind.as_str(),
                "bypass_stopped" | "probes_failed" | "gateway_down"
            ) {
                continue;
            }
            hist.incidents.push(WatchdogIncident {
                started_at: start,
                ended_at: num_u64(field(o, "end")).unwrap_or(start),
                kind,
                result: text_of(o, "result"),
                strategy: text_of(o, "strategy"),
                final_strategy: text_of(o, "final"),
                restarts: num_u32(field(o, "restarts")).unwrap_or(0).min(255) as u8,
                reselect: bool_of(field(o, "reselect")).unwrap_or(false),
                as_service: bool_of(field(o, "as_service")).unwrap_or(true),
                network_id: text_of(o, "net"),
            });
        }
        hist.incidents.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        hist.incidents.truncate(WD_MAX_INCIDENTS);
    }
    hist
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(host: &str, ok: bool, ms: Option<u32>) -> TargetProbe {
        TargetProbe {
            host: host.to_string(),
            ok,
            ms,
            timeout: !ok,
        }
    }

    fn check(time: u64, ok: bool, avg: Option<u32>, action: &str) -> CheckRecord {
        CheckRecord {
            time,
            ok,
            degraded: false,
            avg_ms: avg,
            gateway_ok: true,
            gateway_ms: Some(2),
            bypass_mode: "service".into(),
            strategy: "general (ALT).bat".into(),
            action: action.into(),
            network_id: "1a9350fa7d79de47".into(),
            targets: vec![
                target("cp.cloudflare.com", ok, if ok { Some(avg.unwrap_or(40)) } else { None }),
                target("www.gstatic.com", ok, if ok { Some(avg.unwrap_or(40)) } else { None }),
                target("www.youtube.com", ok, if ok { Some(avg.unwrap_or(50)) } else { None }),
            ],
        }
    }

    #[test]
    fn slices_aggregate_checks_and_keep_last_300() {
        let mut h = WatchdogHistory::default();
        let base = 1_700_000_100u64 - (1_700_000_100 % WATCHDOG_SLICE_SECS);
        h.add_check(check(base + 5, true, Some(40), ""));
        h.add_check(check(base + 10, true, Some(60), ""));
        h.add_check(check(base + 20, false, None, ""));
        assert_eq!(h.slices.len(), 1);
        let s = &h.slices[0];
        assert_eq!((s.total, s.ok, s.failed), (3, 2, 1));
        assert_eq!(s.sum_ms / s.ok as u64, 50);
        assert_eq!(s.max_ms, 60);
        // Newest first.
        assert_eq!(h.checks[0].time, base + 20);
        // Slice boundary creates a new sorted slice.
        h.add_check(check(base + WATCHDOG_SLICE_SECS + 1, true, Some(30), "restart 1/3"));
        assert_eq!(h.slices.len(), 2);
        assert!(h.slices[0].start < h.slices[1].start);
        assert_eq!(h.slices[1].restarts, 1);
        // Ring buffer of 300 checks.
        for i in 0..350u64 {
            h.add_check(check(base + WATCHDOG_SLICE_SECS + 10 + i, true, Some(20), ""));
        }
        assert_eq!(h.checks.len(), WD_MAX_CHECKS);
        assert!(h.checks.windows(2).all(|w| w[0].time >= w[1].time));
    }

    #[test]
    fn history_roundtrip_preserves_data() {
        let mut h = WatchdogHistory::default();
        let base = 1_700_000_100u64 - (1_700_000_100 % WATCHDOG_SLICE_SECS);
        h.add_check(check(base + 5, true, Some(41), ""));
        h.add_check(check(base + 65, false, None, "restart 1/3"));
        h.mark_paused(base + 70);
        h.add_incident(WatchdogIncident {
            started_at: base + 60,
            ended_at: base + 90,
            kind: "probes_failed".into(),
            result: "recovered".into(),
            strategy: "general (ALT).bat".into(),
            final_strategy: "general (ALT14).bat".into(),
            restarts: 1,
            reselect: false,
            as_service: true,
            network_id: "1a9350fa7d79de47".into(),
        });
        let text = serialize_watchdog_history(&h);
        assert!(text.contains("\"schema\": 1"));
        let back = parse_watchdog_history(&text);
        assert_eq!(back, h);
    }

    #[test]
    fn corrupt_or_unknown_history_is_empty_or_partial() {
        assert_eq!(parse_watchdog_history("not json"), WatchdogHistory::default());
        assert_eq!(parse_watchdog_history("{}"), WatchdogHistory::default());
        let text = r#"{"schema":1,"slices":[{"start":300,"total":2,"ok":2,"failed":0,"sum_ms":90,"max_ms":50,"restarts":0,"reselects":0,"paused":false},{"bogus":1}],"checks":[{"time":310,"ok":true,"avg_ms":45,"gw_ok":true,"gw_ms":2,"mode":"service","strategy":"x.bat","action":"","net":"id","targets":[{"host":"a","ok":true,"ms":40,"timeout":false}]}],"incidents":[{"start":300,"end":0,"kind":"weird"},{"start":300,"end":400,"kind":"probes_failed","result":"recovered","strategy":"x.bat","final":"","restarts":2,"reselect":false,"as_service":true,"net":"id"}]}"#;
        let h = parse_watchdog_history(text);
        assert_eq!(h.slices.len(), 1);
        assert_eq!(h.checks.len(), 1);
        assert_eq!(h.incidents.len(), 1);
        assert_eq!(h.incidents[0].restarts, 2);
    }

    #[test]
    fn stats_availability_avg_p95_and_incidents() {
        let mut h = WatchdogHistory::default();
        let now = 1_700_100_000u64 - (1_700_100_000 % WATCHDOG_SLICE_SECS);
        let base = now - now % WATCHDOG_SLICE_SECS;
        for i in 0..9u64 {
            h.add_check(check(base + 10 + i, true, Some(40 + i as u32 * 10), ""));
        }
        h.add_check(check(base + 100, false, None, "restart 1/3"));
        h.add_incident(WatchdogIncident {
            started_at: base + 100,
            ended_at: base + 130,
            kind: "probes_failed".into(),
            result: "recovered".into(),
            strategy: "general (ALT).bat".into(),
            final_strategy: String::new(),
            restarts: 1,
            reselect: false,
            as_service: true,
            network_id: String::new(),
        });
        // An old check outside the hour must be ignored for the hour period.
        h.add_check(check(base - 7200, false, None, ""));
        let st = stats_for(&h, Period::Hour, base + 200);
        assert_eq!(st.checks, 10);
        assert_eq!(st.ok, 9);
        assert_eq!(st.failed, 1);
        assert_eq!(st.incidents, 1);
        assert_eq!(st.restarts, 1);
        assert!((st.availability - 90.0).abs() < 0.01);
        assert_eq!(st.avg_ms, Some(80));
        // p95 over 9 stored checks: sorted 40..120; ceil(9*0.95)=9 -> 120.
        assert_eq!(st.p95_ms, Some(120));
        assert_eq!(st.worst_ms, Some(120));
        let day = stats_for(&h, Period::Day, base + 200);
        assert_eq!(day.checks, 11);
        assert_eq!(day.failed, 2);
    }

    #[test]
    fn half_hour_slots_classify_off_ok_warn_err() {
        let now = 1_700_000_000u64;
        let current = now - now % 1800;
        let first = current - 47 * 1800;
        let mut h = WatchdogHistory::default();
        h.add_check(check(first + 10, true, Some(40), ""));
        h.add_check(check(first + 1800 + 10, true, Some(40), ""));
        h.add_check(check(first + 2 * 1800 + 10, false, None, ""));
        // Four half-hours after first: paused slice -> Err.
        let t4 = first + 4 * 1800 + 5;
        h.add_check(check(t4, true, Some(40), ""));
        h.mark_paused(t4 + 20);
        // Last slot after an incident with restart -> Warn.
        h.add_check(check(current + 10, true, Some(40), "restart 1/3"));
        let slots = half_hour_slots(&h, current + 100);
        assert_eq!(slots.len(), 48);
        assert_eq!(slots[0], SlotState::Ok);
        assert_eq!(slots[1], SlotState::Ok);
        assert_eq!(slots[2], SlotState::Warn);
        assert_eq!(slots[3], SlotState::Off);
        assert_eq!(slots[4], SlotState::Err);
        assert_eq!(slots[47], SlotState::Warn);
    }

    #[test]
    fn prune_removes_data_older_than_seven_days() {
        let now = 1_700_000_000u64;
        let mut h = WatchdogHistory::default();
        h.add_check(check(now - WATCHDOG_RETENTION_SECS - 600, false, None, ""));
        h.add_check(check(now - 600, true, Some(30), ""));
        h.incidents.push(WatchdogIncident {
            started_at: now - WATCHDOG_RETENTION_SECS - 100,
            ended_at: now - WATCHDOG_RETENTION_SECS,
            kind: "probes_failed".into(),
            result: "paused".into(),
            strategy: String::new(),
            final_strategy: String::new(),
            restarts: 0,
            reselect: false,
            as_service: true,
            network_id: String::new(),
        });
        h.prune(now);
        assert_eq!(h.checks.len(), 1);
        assert!(h.slices.iter().all(|s| s.start >= now - WATCHDOG_RETENTION_SECS));
    }

    #[test]
    fn target_stats_count_gateway_and_targets() {
        let now = 1_700_100_000u64 - (1_700_100_000 % WATCHDOG_SLICE_SECS);
        let mut h = WatchdogHistory::default();
        h.add_check(check(now - 100, true, Some(45), ""));
        let mut bad = check(now - 50, false, None, "");
        bad.gateway_ok = false;
        bad.gateway_ms = None;
        h.add_check(bad);
        let stats = target_stats(&h, &builtin_targets(), Period::Hour, now);
        assert_eq!(stats.len(), 6);
        assert_eq!(stats[0].host, "cp.cloudflare.com");
        assert_eq!(stats[0].checks, 2);
        assert_eq!(stats[0].ok, 1);
        assert_eq!(stats[0].fails, 1);
        assert_eq!(stats[0].avg_ms, Some(45));
        // A built-in target that was not checked in the test has no checks.
        assert_eq!(stats[1].host, "www.gstatic.com");
        assert_eq!(stats[1].checks, 2);
        assert_eq!(stats[4].host, "web.telegram.org");
        assert_eq!(stats[4].checks, 0);
        assert_eq!(stats[5].host, WD_GATEWAY_KEY);
        assert_eq!(stats[5].checks, 2);
        assert_eq!(stats[5].ok, 1);
        assert_eq!(stats[5].fails, 1);
        assert_eq!(stats[5].avg_ms, Some(2));
    }

    fn trigger_history(now: u64, count: u32, failed: u32, step: u64) -> WatchdogHistory {
        let mut h = WatchdogHistory::default();
        for i in 0..count {
            let age = (count - 1 - i) as u64 * step + 30;
            let ok = i >= failed;
            h.add_check(check(now - age, ok, if ok { Some(40) } else { None }, ""));
        }
        h
    }

    #[test]
    fn auto_trigger_requires_data_health_freshness_and_cooldown() {
        let now = 1_700_200_000u64;
        // No history at all.
        let empty = WatchdogHistory::default();
        let s = auto_trigger_status(&empty, now, 0);
        assert_eq!((s.checks, s.enough_data, s.fresh, s.unhealthy, s.due), (0, false, false, false, false));
        assert_eq!(s.cooldown_left, 0);

        // 30 healthy checks (every 60 s, latest 30 s ago): no trigger.
        let h = trigger_history(now, 30, 0, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert_eq!((s.checks, s.failed), (30, 0));
        assert!(s.enough_data && s.fresh && !s.unhealthy && !s.due);
        assert_eq!(s.availability, 100.0);
        assert_eq!(s.last_check_ts, now - 30);

        // Too little data, even with failures: no trigger.
        let h = trigger_history(now, 12, 1, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert!(s.checks >= 12 && !s.enough_data && !s.unhealthy && !s.due);

        // 30 checks with 1 failure -> availability 96.7% < 99% -> trigger.
        let h = trigger_history(now, 30, 1, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert!(s.enough_data && s.unhealthy && s.fresh && s.due);
        assert_eq!((s.checks, s.failed), (30, 1));
        assert!(s.availability < 99.0);

        // Cooldown: a recent auto-selection blocks the trigger for 12 h.
        let s = auto_trigger_status(&h, now, now - 3600);
        assert!(s.unhealthy && s.due == false);
        assert_eq!(s.cooldown_left, AUTO_TRIGGER_COOLDOWN_SECS - 3600);
        let s = auto_trigger_status(&h, now, now - AUTO_TRIGGER_COOLDOWN_SECS);
        assert!(s.due);
        assert_eq!(s.cooldown_left, 0);

        // Stale data (latest check older than 30 min) never triggers.
        let h = trigger_history(now - 3600, 30, 1, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert!(s.unhealthy && !s.fresh && !s.due);

        // 3 failed checks out of 400 (availability 99.25% >= 99%): the
        // absolute failure count still fires the trigger.
        let h = trigger_history(now, 400, 3, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert_eq!((s.checks, s.failed), (400, 3));
        assert!(s.availability >= 99.0);
        assert!(s.unhealthy && s.due);
        // 2 failures out of 400 stay healthy: availability and count are fine.
        let h = trigger_history(now, 400, 2, 60);
        let s = auto_trigger_status(&h, now, 0);
        assert!(s.availability >= 99.0 && !s.unhealthy && !s.due);
    }
}
