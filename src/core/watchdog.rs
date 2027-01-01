//! Connection watchdog (2.2): probes and the pure repair state machine.
//!
//! Probes are short HTTPS `generate_204` requests through WinHTTP (no
//! LOLBins) plus a cheap gateway check via IP Helper (`SendARP`). They run
//! only while the bypass is running. The decision logic lives in
//! [`WatchdogMachine`], which is completely independent from threads, the
//! network and the UI, so every rule (3 failures, 2 successes, backoff,
//! incident limit, pause, reselect guard) is covered by unit tests.
//!
//! Nothing is sent anywhere except the fixed HTTPS probe requests; no network
//! names, URLs or payloads are written into logs or history.

use super::*;
use std::time::Instant;

/// Timeout of one HTTPS probe request, seconds.
pub const WATCHDOG_PROBE_TIMEOUT_SECS: u32 = 4;

pub const WATCHDOG_FAIL_THRESHOLD: u32 = 3;
pub const WATCHDOG_OK_THRESHOLD: u32 = 2;
pub const WATCHDOG_MAX_RESTARTS: u8 = 3;
/// Allowed probe intervals in seconds; the first one is the default.
pub const WATCHDOG_INTERVALS: [u64; 4] = [30, 60, 120, 300];
/// Delay before the next step of an incident: after failed restart 1, 2 and
/// after the final restart (cooldown before reselect/pause).
pub const WATCHDOG_RESTART_BACKOFFS: [u64; 3] = [15, 60, 300];
pub const WATCHDOG_PAUSE_SECS: u64 = 30 * 60;
pub const WATCHDOG_RESELECT_PAUSE_SECS: u64 = 60 * 60;
pub const WATCHDOG_LIMIT_PAUSE_SECS: u64 = 60 * 60;
pub const WATCHDOG_MAX_INCIDENTS_PER_HOUR: usize = 3;
/// History slices are 5 minutes long.
pub const WATCHDOG_SLICE_SECS: u64 = 300;
pub const WATCHDOG_RETENTION_SECS: u64 = 7 * 24 * 3600;

/// Current Unix time in seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Result of one HTTPS probe target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetProbe {
    pub host: String,
    pub ok: bool,
    pub ms: Option<u32>,
    /// True when the request failed/timed out; false when it was skipped
    /// because the gateway was unreachable.
    pub timeout: bool,
}

/// One full watchdog probe: gateway + all HTTPS targets evaluated against the
/// configured success rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeReport {
    pub time: u64,
    pub gateway_ok: bool,
    pub gateway_ms: Option<u32>,
    /// Gateway IP the ARP check was made against (empty when unknown).
    pub gateway_ip: String,
    pub targets: Vec<TargetProbe>,
    pub avg_ms: Option<u32>,
    /// Main success of the rule (gateway, internet and required services;
    /// optional services only add the `degraded` warning).
    pub ok: bool,
    /// Rule success, but optional services missed their threshold.
    pub degraded: bool,
    /// Gateway or internet (base targets) unavailable.
    pub offline: bool,
    /// `true` when `offline` means "outside the bypass" (pause, no restart).
    pub offline_pauses: bool,
}

impl ProbeReport {
    pub fn outcome(&self) -> ProbeOutcome {
        if self.offline && self.offline_pauses {
            ProbeOutcome::GatewayDown
        } else if self.ok {
            ProbeOutcome::Ok
        } else {
            ProbeOutcome::Fail
        }
    }
}

/// Runs one probe for all enabled targets of the given configuration. Safe to
/// call from a background thread: requests run in parallel (4 s timeout each)
/// plus one ARP gateway check. Success is judged by the configurable
/// [`SuccessRule`] (strict preset by default: internet ≥ 1, YouTube and
/// Discord mandatory, optional services only warn).
pub fn probe_once(defs: &[TargetDef], rule: &SuccessRule) -> ProbeReport {
    let time = unix_now();
    let enabled: Vec<&TargetDef> = defs.iter().filter(|t| t.enabled).collect();
    let gateway = gateway_probe();
    let mut targets: Vec<TargetProbe> = Vec::with_capacity(enabled.len());
    if !gateway.ok {
        // No gateway: HTTPS would only wait for the timeout; mark as skipped.
        for t in &enabled {
            targets.push(TargetProbe {
                host: t.host(),
                ok: false,
                ms: None,
                timeout: false,
            });
        }
    } else {
        let handles: Vec<_> = enabled
            .iter()
            .map(|t| {
                let host = t.host();
                let url = t.url.clone();
                let host_thread = host.clone();
                let h = std::thread::spawn(move || {
                    let started = Instant::now();
                    let ok = http_probe(&url, WATCHDOG_PROBE_TIMEOUT_SECS).is_ok();
                    TargetProbe {
                        host: host_thread,
                        ok,
                        ms: if ok {
                            Some((started.elapsed().as_millis() as u32).max(1))
                        } else {
                            None
                        },
                        timeout: !ok,
                    }
                });
                (host, h)
            })
            .collect();
        for (host, h) in handles {
            match h.join() {
                Ok(t) => targets.push(t),
                Err(_) => targets.push(TargetProbe {
                    host,
                    ok: false,
                    ms: None,
                    timeout: true,
                }),
            }
        }
    }
    let bools: Vec<bool> = targets.iter().map(|t| t.ok).collect();
    let tally = evaluate_rule(defs, rule, Some(&bools));
    let mut sum = 0u64;
    let mut n = 0u64;
    for t in &targets {
        if let Some(ms) = t.ms {
            sum += ms as u64;
            n += 1;
        }
    }
    let avg_ms = if n > 0 {
        Some((sum / n) as u32)
    } else {
        None
    };
    let ok = gateway.ok && tally.ok;
    let offline = !gateway.ok || tally.internet_down;
    ProbeReport {
        time,
        gateway_ok: gateway.ok,
        gateway_ms: gateway.ms,
        gateway_ip: gateway.ip.clone(),
        targets,
        avg_ms,
        ok,
        degraded: ok && tally.degraded,
        offline,
        offline_pauses: rule.pauses_when_offline(),
    }
}

// ===================== state machine =====================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchdogPhase {
    Disabled,
    Idle,
    Monitoring,
    Restarting,
    Reselecting,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    NoRecovery,
    ReselectFailed,
    NetworkDown,
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    Ok,
    Fail,
    GatewayDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncidentKind {
    BypassStopped,
    ProbesFailed,
    GatewayDown,
}

impl IncidentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            IncidentKind::BypassStopped => "bypass_stopped",
            IncidentKind::ProbesFailed => "probes_failed",
            IncidentKind::GatewayDown => "gateway_down",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncidentResult {
    Recovered,
    Paused,
    OutOfScope,
    Cancelled,
}

impl IncidentResult {
    pub fn as_str(self) -> &'static str {
        match self {
            IncidentResult::Recovered => "recovered",
            IncidentResult::Paused => "paused",
            IncidentResult::OutOfScope => "out_of_scope",
            IncidentResult::Cancelled => "cancelled",
        }
    }
}

/// Inputs of a probe/decision step. Everything the rules depend on is passed
/// explicitly to keep the machine deterministic and testable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeCtx {
    pub now: u64,
    pub bypass_active: bool,
    pub as_service: bool,
    pub strategy: String,
    pub restart_enabled: bool,
    pub reselect_enabled: bool,
    pub tests_supported: bool,
    /// A strategy is pinned for the current network (2.3): never replace it
    /// automatically, only restart and notify the user.
    pub manual_pin: bool,
}

impl ProbeCtx {
    pub fn can_reselect(&self) -> bool {
        self.reselect_enabled && self.tests_supported && !self.manual_pin
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncidentState {
    pub started_at: u64,
    pub kind: IncidentKind,
    pub strategy: String,
    pub as_service: bool,
    pub restarts: u8,
    pub reselect: bool,
    pub final_strategy: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishedIncident {
    pub started_at: u64,
    pub ended_at: u64,
    pub kind: IncidentKind,
    pub strategy: String,
    pub as_service: bool,
    pub restarts: u8,
    pub reselect: bool,
    pub final_strategy: String,
    pub result: IncidentResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingKind {
    Restart { attempt: u8 },
    Escalate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAction {
    pub at: u64,
    pub kind: PendingKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchdogAction {
    None,
    Restart {
        attempt: u8,
        as_service: bool,
        strategy: String,
    },
    Reselect,
    Pause {
        reason: PauseReason,
        seconds: u64,
    },
}

/// Transitions worth reporting to the UI/log. Only state changes generate
/// events, never routine checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WEvent {
    Degraded {
        kind: IncidentKind,
    },
    Restarting {
        attempt: u8,
        total: u8,
        kind: IncidentKind,
        as_service: bool,
        strategy: String,
    },
    RestartFailed {
        attempt: u8,
        total: u8,
        kind: IncidentKind,
    },
    Recovered {
        after_restart: bool,
        strategy: String,
    },
    ReselectStarted,
    ReselectFailed,
    ReselectCompleted {
        strategy: String,
    },
    Paused {
        reason: PauseReason,
        seconds: u64,
    },
    PauseEnded,
    IncidentCancelled,
}

#[derive(Clone, Debug)]
pub struct WatchdogMachine {
    pub phase: WatchdogPhase,
    pub fail_streak: u32,
    pub ok_streak: u32,
    pub incident: Option<IncidentState>,
    /// Incidents finished since the worker last drained this list.
    pub finished: Vec<FinishedIncident>,
    pub paused_until: Option<u64>,
    pub pause_reason: Option<PauseReason>,
    pub pending: Option<PendingAction>,
    pub verifying: bool,
    pub last_outcome: Option<ProbeOutcome>,
    incident_starts: Vec<u64>,
}

impl WatchdogMachine {
    pub fn new() -> Self {
        Self {
            phase: WatchdogPhase::Disabled,
            fail_streak: 0,
            ok_streak: 0,
            incident: None,
            finished: Vec::new(),
            paused_until: None,
            pause_reason: None,
            pending: None,
            verifying: false,
            last_outcome: None,
            incident_starts: Vec::new(),
        }
    }

    fn reset_counters(&mut self) {
        self.fail_streak = 0;
        self.ok_streak = 0;
        self.verifying = false;
    }

    fn prune_incident_starts(&mut self, now: u64) {
        self.incident_starts
            .retain(|&t| now.saturating_sub(t) < 3600);
    }

    fn finish_incident(&mut self, now: u64, result: IncidentResult, final_strategy: String) {
        if let Some(mut inc) = self.incident.take() {
            if !final_strategy.is_empty() {
                inc.final_strategy = final_strategy;
            }
            self.finished.push(FinishedIncident {
                started_at: inc.started_at,
                ended_at: now.max(inc.started_at),
                kind: inc.kind,
                strategy: inc.strategy,
                as_service: inc.as_service,
                restarts: inc.restarts,
                reselect: inc.reselect,
                final_strategy: inc.final_strategy,
                result,
            });
        }
        self.pending = None;
        self.verifying = false;
    }

    /// Reacts to the master toggle. Turning the watchdog off cancels any open
    /// incident and resets transient counters; turning it on enters
    /// Monitoring when the bypass is running, otherwise Idle.
    pub fn on_enabled(&mut self, now: u64, enabled: bool, bypass_active: bool) -> Vec<WEvent> {
        let mut events = Vec::new();
        if !enabled {
            if self.phase != WatchdogPhase::Disabled {
                if self.incident.is_some() {
                    self.finish_incident(now, IncidentResult::Cancelled, String::new());
                    events.push(WEvent::IncidentCancelled);
                }
                self.phase = WatchdogPhase::Disabled;
                self.reset_counters();
                self.paused_until = None;
                self.pause_reason = None;
                self.pending = None;
            }
            return events;
        }
        if self.phase == WatchdogPhase::Disabled {
            self.phase = if bypass_active {
                WatchdogPhase::Monitoring
            } else {
                WatchdogPhase::Idle
            };
            self.reset_counters();
            self.paused_until = None;
            self.pause_reason = None;
            self.pending = None;
        }
        events
    }

    /// The bypass was stopped by the user (through ZapretDeck): the watchdog
    /// goes Idle, cancels an open incident and never starts the bypass again.
    pub fn on_user_stopped(&mut self, now: u64) -> Vec<WEvent> {
        let mut events = Vec::new();
        if self.incident.is_some() {
            self.finish_incident(now, IncidentResult::Cancelled, String::new());
            events.push(WEvent::IncidentCancelled);
        }
        self.phase = if self.phase == WatchdogPhase::Disabled {
            WatchdogPhase::Disabled
        } else {
            WatchdogPhase::Idle
        };
        self.reset_counters();
        self.pending = None;
        self.paused_until = None;
        self.pause_reason = None;
        events
    }

    /// Bypass became active (started by the user or restored after a test).
    pub fn on_bypass_started(&mut self) {
        if self.phase == WatchdogPhase::Idle {
            self.phase = WatchdogPhase::Monitoring;
            self.reset_counters();
            self.paused_until = None;
            self.pause_reason = None;
            self.pending = None;
        }
    }

    /// A different network was detected: pause, streak, incident counters and
    /// an open incident are reset. A running reselect test is left to finish.
    pub fn on_network_changed(&mut self, now: u64) -> Vec<WEvent> {
        if self.phase == WatchdogPhase::Reselecting {
            return Vec::new();
        }
        let mut events = Vec::new();
        let was_paused = self.phase == WatchdogPhase::Paused || self.paused_until.is_some();
        if self.incident.is_some() {
            self.finish_incident(now, IncidentResult::Cancelled, String::new());
            events.push(WEvent::IncidentCancelled);
        }
        let active = matches!(
            self.phase,
            WatchdogPhase::Monitoring | WatchdogPhase::Restarting | WatchdogPhase::Paused
        );
        self.reset_counters();
        self.pending = None;
        self.paused_until = None;
        self.pause_reason = None;
        self.incident_starts.clear();
        if active {
            self.phase = WatchdogPhase::Monitoring;
        }
        if was_paused {
            events.push(WEvent::PauseEnded);
        }
        events
    }

    /// The bypass process/service disappeared while the watchdog was
    /// monitoring (scenario A). Starts an incident immediately, without
    /// waiting for three failed probes.
    pub fn on_bypass_lost(
        &mut self,
        now: u64,
        as_service: bool,
        strategy: String,
        ctx: &ProbeCtx,
    ) -> (Vec<WEvent>, WatchdogAction) {
        if self.phase != WatchdogPhase::Monitoring || self.incident.is_some() {
            return (Vec::new(), WatchdogAction::None);
        }
        let mut events = Vec::new();
        self.ok_streak = 0;
        self.verifying = false;
        self.incident = Some(IncidentState {
            started_at: now,
            kind: IncidentKind::BypassStopped,
            strategy,
            as_service,
            restarts: 0,
            reselect: false,
            final_strategy: String::new(),
        });
        self.prune_incident_starts(now);
        self.incident_starts.push(now);
        events.push(WEvent::Degraded {
            kind: IncidentKind::BypassStopped,
        });
        let action = self.begin_repair(now, ctx, &mut events);
        (events, action)
    }

    fn begin_repair(
        &mut self,
        now: u64,
        ctx: &ProbeCtx,
        events: &mut Vec<WEvent>,
    ) -> WatchdogAction {
        let Some(inc) = self.incident.as_ref() else {
            return WatchdogAction::None;
        };
        let kind = inc.kind;
        let as_service = inc.as_service;
        let strategy = inc.strategy.clone();
        if ctx.restart_enabled && !strategy.trim().is_empty() {
            if let Some(inc) = self.incident.as_mut() {
                inc.restarts = 1;
            }
            self.phase = WatchdogPhase::Restarting;
            self.pending = None;
            self.verifying = false;
            events.push(WEvent::Restarting {
                attempt: 1,
                total: WATCHDOG_MAX_RESTARTS,
                kind,
                as_service,
                strategy: strategy.clone(),
            });
            return WatchdogAction::Restart {
                attempt: 1,
                as_service,
                strategy,
            };
        }
        if ctx.can_reselect() {
            if let Some(inc) = self.incident.as_mut() {
                inc.reselect = true;
            }
            self.phase = WatchdogPhase::Reselecting;
            self.pending = None;
            self.verifying = false;
            events.push(WEvent::ReselectStarted);
            return WatchdogAction::Reselect;
        }
        let secs = WATCHDOG_PAUSE_SECS;
        self.finish_incident(now, IncidentResult::Paused, String::new());
        self.phase = WatchdogPhase::Paused;
        self.paused_until = Some(now.saturating_add(secs));
        self.pause_reason = Some(PauseReason::NoRecovery);
        events.push(WEvent::Paused {
            reason: PauseReason::NoRecovery,
            seconds: secs,
        });
        WatchdogAction::Pause {
            reason: PauseReason::NoRecovery,
            seconds: secs,
        }
    }

    /// Processes one probe result. Routine successes/failures produce no
    /// events; only crossing a threshold or finishing an incident does.
    pub fn on_probe(
        &mut self,
        now: u64,
        outcome: ProbeOutcome,
        ctx: &ProbeCtx,
    ) -> (Vec<WEvent>, WatchdogAction) {
        if !matches!(
            self.phase,
            WatchdogPhase::Monitoring | WatchdogPhase::Restarting
        ) {
            return (Vec::new(), WatchdogAction::None);
        }
        let mut events = Vec::new();
        self.last_outcome = Some(outcome);
        if outcome == ProbeOutcome::Ok {
            self.fail_streak = 0;
            if self.incident.is_some() {
                self.ok_streak = self.ok_streak.saturating_add(1);
                if self.ok_streak >= WATCHDOG_OK_THRESHOLD {
                    let after_restart = self.incident.as_ref().map_or(false, |i| i.restarts > 0);
                    let strategy = if ctx.strategy.trim().is_empty() {
                        self.incident
                            .as_ref()
                            .map(|i| i.strategy.clone())
                            .unwrap_or_default()
                    } else {
                        ctx.strategy.clone()
                    };
                    self.finish_incident(now, IncidentResult::Recovered, strategy.clone());
                    self.phase = WatchdogPhase::Monitoring;
                    self.paused_until = None;
                    self.pause_reason = None;
                    self.reset_counters();
                    events.push(WEvent::Recovered {
                        after_restart,
                        strategy,
                    });
                }
                return (events, WatchdogAction::None);
            }
            self.ok_streak = self.ok_streak.saturating_add(1);
            return (events, WatchdogAction::None);
        }

        // Failure (probes failed or gateway unreachable).
        self.ok_streak = 0;
        if self.incident.is_some() {
            self.fail_streak = self.fail_streak.saturating_add(1);
            if self.verifying {
                self.verifying = false;
                let (ev, act) = self.handle_restart_failure(now, ctx);
                events.extend(ev);
                return (events, act);
            }
            // Waiting for the backoff timer / action in flight / escalation:
            // the timer decides the next step, not an extra probe.
            return (events, WatchdogAction::None);
        }

        self.fail_streak = self.fail_streak.saturating_add(1);
        if self.fail_streak < WATCHDOG_FAIL_THRESHOLD {
            return (events, WatchdogAction::None);
        }
        let gateway = outcome == ProbeOutcome::GatewayDown;

        if gateway {
            self.incident = Some(IncidentState {
                started_at: now,
                kind: IncidentKind::GatewayDown,
                strategy: ctx.strategy.clone(),
                as_service: ctx.as_service,
                restarts: 0,
                reselect: false,
                final_strategy: String::new(),
            });
            self.finish_incident(now, IncidentResult::OutOfScope, String::new());
            let secs = WATCHDOG_PAUSE_SECS;
            self.phase = WatchdogPhase::Paused;
            self.paused_until = Some(now.saturating_add(secs));
            self.pause_reason = Some(PauseReason::NetworkDown);
            events.push(WEvent::Degraded {
                kind: IncidentKind::GatewayDown,
            });
            events.push(WEvent::Paused {
                reason: PauseReason::NetworkDown,
                seconds: secs,
            });
            return (
                events,
                WatchdogAction::Pause {
                    reason: PauseReason::NetworkDown,
                    seconds: secs,
                },
            );
        }

        self.prune_incident_starts(now);
        if self.incident_starts.len() >= WATCHDOG_MAX_INCIDENTS_PER_HOUR {
            self.incident = Some(IncidentState {
                started_at: now,
                kind: IncidentKind::ProbesFailed,
                strategy: ctx.strategy.clone(),
                as_service: ctx.as_service,
                restarts: 0,
                reselect: false,
                final_strategy: String::new(),
            });
            self.finish_incident(now, IncidentResult::Paused, String::new());
            let secs = WATCHDOG_LIMIT_PAUSE_SECS;
            self.phase = WatchdogPhase::Paused;
            self.paused_until = Some(now.saturating_add(secs));
            self.pause_reason = Some(PauseReason::Limit);
            events.push(WEvent::Degraded {
                kind: IncidentKind::ProbesFailed,
            });
            events.push(WEvent::Paused {
                reason: PauseReason::Limit,
                seconds: secs,
            });
            return (
                events,
                WatchdogAction::Pause {
                    reason: PauseReason::Limit,
                    seconds: secs,
                },
            );
        }

        self.incident = Some(IncidentState {
            started_at: now,
            kind: IncidentKind::ProbesFailed,
            strategy: ctx.strategy.clone(),
            as_service: ctx.as_service,
            restarts: 0,
            reselect: false,
            final_strategy: String::new(),
        });
        self.incident_starts.push(now);
        events.push(WEvent::Degraded {
            kind: IncidentKind::ProbesFailed,
        });
        let action = self.begin_repair(now, ctx, &mut events);
        (events, action)
    }

    fn handle_restart_failure(&mut self, now: u64, ctx: &ProbeCtx) -> (Vec<WEvent>, WatchdogAction) {
        let mut events = Vec::new();
        let Some(inc) = self.incident.as_ref() else {
            return (events, WatchdogAction::None);
        };
        let attempts = inc.restarts;
        let kind = inc.kind;
        events.push(WEvent::RestartFailed {
            attempt: attempts,
            total: WATCHDOG_MAX_RESTARTS,
            kind,
        });
        if attempts < WATCHDOG_MAX_RESTARTS && ctx.restart_enabled {
            let idx = attempts.saturating_sub(1).min(2) as usize;
            let delay = WATCHDOG_RESTART_BACKOFFS[idx];
            self.pending = Some(PendingAction {
                at: now.saturating_add(delay),
                kind: PendingKind::Restart {
                    attempt: attempts + 1,
                },
            });
            self.phase = WatchdogPhase::Restarting;
            self.verifying = false;
            return (events, WatchdogAction::None);
        }
        // All restarts are used (or restarts were turned off mid-incident):
        // wait the final cooldown, then reselect or pause.
        let delay = WATCHDOG_RESTART_BACKOFFS[2];
        self.pending = Some(PendingAction {
            at: now.saturating_add(delay),
            kind: PendingKind::Escalate,
        });
        self.phase = WatchdogPhase::Restarting;
        self.verifying = false;
        (events, WatchdogAction::None)
    }

    /// Called by the worker when the restart command finished.
    pub fn on_restart_done(
        &mut self,
        now: u64,
        ok: bool,
        ctx: &ProbeCtx,
    ) -> (Vec<WEvent>, WatchdogAction) {
        if self.phase != WatchdogPhase::Restarting || self.incident.is_none() {
            return (Vec::new(), WatchdogAction::None);
        }
        if ok {
            self.verifying = true;
            self.pending = None;
            (Vec::new(), WatchdogAction::None)
        } else {
            self.verifying = false;
            self.handle_restart_failure(now, ctx)
        }
    }

    /// Timer step: pause expiry, delayed restart attempts and escalation.
    pub fn tick(&mut self, now: u64, ctx: &ProbeCtx) -> (Vec<WEvent>, WatchdogAction) {
        let mut events = Vec::new();
        if self.phase == WatchdogPhase::Paused {
            if let Some(until) = self.paused_until {
                if now >= until {
                    self.paused_until = None;
                    self.pause_reason = None;
                    self.reset_counters();
                    self.phase = if ctx.bypass_active {
                        WatchdogPhase::Monitoring
                    } else {
                        WatchdogPhase::Idle
                    };
                    events.push(WEvent::PauseEnded);
                }
            }
            return (events, WatchdogAction::None);
        }
        if self.phase != WatchdogPhase::Restarting {
            return (events, WatchdogAction::None);
        }
        let Some(pending) = self.pending.clone() else {
            return (events, WatchdogAction::None);
        };
        if now < pending.at {
            return (events, WatchdogAction::None);
        }
        self.pending = None;
        match pending.kind {
            PendingKind::Restart { attempt } => {
                let Some(inc) = self.incident.as_mut() else {
                    return (events, WatchdogAction::None);
                };
                inc.restarts = attempt;
                let kind = inc.kind;
                let as_service = inc.as_service;
                let strategy = inc.strategy.clone();
                self.verifying = false;
                events.push(WEvent::Restarting {
                    attempt,
                    total: WATCHDOG_MAX_RESTARTS,
                    kind,
                    as_service,
                    strategy: strategy.clone(),
                });
                (
                    events,
                    WatchdogAction::Restart {
                        attempt,
                        as_service,
                        strategy,
                    },
                )
            }
            PendingKind::Escalate => {
                if ctx.can_reselect() {
                    if let Some(inc) = self.incident.as_mut() {
                        inc.reselect = true;
                    }
                    self.phase = WatchdogPhase::Reselecting;
                    events.push(WEvent::ReselectStarted);
                    return (events, WatchdogAction::Reselect);
                }
                let secs = WATCHDOG_PAUSE_SECS;
                self.finish_incident(now, IncidentResult::Paused, String::new());
                self.phase = WatchdogPhase::Paused;
                self.paused_until = Some(now.saturating_add(secs));
                self.pause_reason = Some(PauseReason::NoRecovery);
                events.push(WEvent::Paused {
                    reason: PauseReason::NoRecovery,
                    seconds: secs,
                });
                (
                    events,
                    WatchdogAction::Pause {
                        reason: PauseReason::NoRecovery,
                        seconds: secs,
                    },
                )
            }
        }
    }

    /// Result of the automatic strategy reselect (scenario B).
    pub fn on_reselect_outcome(
        &mut self,
        now: u64,
        ok: bool,
        strategy: String,
    ) -> (Vec<WEvent>, WatchdogAction) {
        if self.phase != WatchdogPhase::Reselecting {
            return (Vec::new(), WatchdogAction::None);
        }
        let mut events = Vec::new();
        if ok && !strategy.trim().is_empty() {
            self.finish_incident(now, IncidentResult::Recovered, strategy.clone());
            self.phase = WatchdogPhase::Monitoring;
            self.paused_until = None;
            self.pause_reason = None;
            self.reset_counters();
            events.push(WEvent::ReselectCompleted { strategy });
        } else {
            self.finish_incident(now, IncidentResult::Paused, String::new());
            let secs = WATCHDOG_RESELECT_PAUSE_SECS;
            self.phase = WatchdogPhase::Paused;
            self.paused_until = Some(now.saturating_add(secs));
            self.pause_reason = Some(PauseReason::ReselectFailed);
            events.push(WEvent::ReselectFailed);
            events.push(WEvent::Paused {
                reason: PauseReason::ReselectFailed,
                seconds: secs,
            });
        }
        (events, WatchdogAction::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(now: u64) -> ProbeCtx {
        ProbeCtx {
            now,
            bypass_active: true,
            as_service: true,
            strategy: "general (ALT).bat".into(),
            restart_enabled: true,
            reselect_enabled: false,
            tests_supported: true,
            manual_pin: false,
        }
    }

    fn machine_monitoring() -> WatchdogMachine {
        let mut m = WatchdogMachine::new();
        m.on_enabled(1000, true, true);
        m
    }

    fn fail_n(m: &mut WatchdogMachine, now: &mut u64, n: u32, outcome: ProbeOutcome, c: &ProbeCtx) -> Vec<WEvent> {
        let mut all = Vec::new();
        for _ in 0..n {
            *now += 60;
            let mut c2 = c.clone();
            c2.now = *now;
            let (ev, _) = m.on_probe(*now, outcome, &c2);
            all.extend(ev);
        }
        all
    }

    #[test]
    fn disabled_watchdog_ignores_probes_and_enable_requires_bypass() {
        let mut m = WatchdogMachine::new();
        let mut c = ctx(2000);
        m.on_enabled(2000, true, false);
        assert_eq!(m.phase, WatchdogPhase::Idle);
        let (ev, act) = m.on_probe(2060, ProbeOutcome::Ok, &c);
        assert!(ev.is_empty() && act == WatchdogAction::None);
        c.now = 2100;
        m.on_enabled(2100, false, true);
        assert_eq!(m.phase, WatchdogPhase::Disabled);
        m.on_enabled(2200, true, true);
        assert_eq!(m.phase, WatchdogPhase::Monitoring);
    }

    #[test]
    fn three_failures_trigger_degrade_and_immediate_first_restart() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        let c = ctx(now);
        // First two failures do nothing.
        for _ in 0..2 {
            now += 60;
            let (ev, act) = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
            assert!(ev.is_empty());
            assert_eq!(act, WatchdogAction::None);
            assert_eq!(m.phase, WatchdogPhase::Monitoring);
        }
        now += 60;
        let (ev, act) = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        assert!(ev.iter().any(|e| matches!(e, WEvent::Degraded { kind: IncidentKind::ProbesFailed })));
        assert!(ev.iter().any(|e| matches!(e, WEvent::Restarting { attempt: 1, total: 3, .. })));
        assert_eq!(
            act,
            WatchdogAction::Restart {
                attempt: 1,
                as_service: true,
                strategy: "general (ALT).bat".into()
            }
        );
        assert_eq!(m.phase, WatchdogPhase::Restarting);
        assert_eq!(m.fail_streak, 3);
        assert_eq!(m.incident.as_ref().unwrap().restarts, 1);
        let _ = c;
    }

    #[test]
    fn two_successes_recover_and_reset_streaks() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        }
        let (ev, act) = m.on_restart_done(now + 1, true, &ctx(now + 1));
        assert!(ev.is_empty());
        assert_eq!(act, WatchdogAction::None);
        assert!(m.verifying);
        // One success is not enough.
        let (ev, _) = m.on_probe(now + 5, ProbeOutcome::Ok, &ctx(now + 6));
        assert!(ev.is_empty());
        assert_eq!(m.phase, WatchdogPhase::Restarting);
        assert_eq!(m.ok_streak, 1);
        // Second success recovers.
        let (ev, _) = m.on_probe(now + 9, ProbeOutcome::Ok, &ctx(now + 10));
        assert!(ev.iter().any(|e| matches!(e, WEvent::Recovered { after_restart: true, .. })));
        assert_eq!(m.phase, WatchdogPhase::Monitoring);
        assert_eq!(m.fail_streak, 0);
        assert_eq!(m.ok_streak, 0);
        assert!(m.incident.is_none());
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Recovered);
        assert_eq!(fin.restarts, 1);
    }

    #[test]
    fn backoff_sequence_is_15s_60s_300s_before_pause() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        }
        assert_eq!(m.phase, WatchdogPhase::Restarting);
        // Failed attempt 1 -> restart 2 after 15 s.
        let (ev, _) = m.on_restart_done(now + 1, true, &ctx(now + 1));
        assert!(ev.is_empty());
        let (ev, _) = m.on_probe(now + 5, ProbeOutcome::Fail, &ctx(now + 5));
        assert!(ev.iter().any(|e| matches!(e, WEvent::RestartFailed { attempt: 1, total: 3, .. })));
        assert_eq!(m.pending.as_ref().unwrap().at, now + 5 + 15);
        assert_eq!(m.pending.as_ref().unwrap().kind, PendingKind::Restart { attempt: 2 });
        let (ev, act) = m.tick(now + 19, &ctx(now + 19));
        assert!(ev.is_empty());
        assert_eq!(act, WatchdogAction::None);
        let (ev, act) = m.tick(now + 20, &ctx(now + 20));
        assert!(ev.iter().any(|e| matches!(e, WEvent::Restarting { attempt: 2, .. })));
        assert_eq!(act, WatchdogAction::Restart { attempt: 2, as_service: true, strategy: "general (ALT).bat".into() });
        // Failed attempt 2 -> restart 3 after 60 s.
        let t = now + 20;
        let _ = m.on_restart_done(t + 1, true, &ctx(t + 1));
        let (_, _) = m.on_probe(t + 5, ProbeOutcome::Fail, &ctx(t + 5));
        assert_eq!(m.pending.as_ref().unwrap().at, t + 5 + 60);
        assert_eq!(m.pending.as_ref().unwrap().kind, PendingKind::Restart { attempt: 3 });
        let t2 = t + 5 + 60;
        let (_, act) = m.tick(t2, &ctx(t2));
        assert_eq!(act, WatchdogAction::Restart { attempt: 3, as_service: true, strategy: "general (ALT).bat".into() });
        // Failed attempt 3 -> escalate after 300 s (no reselect enabled -> pause 30 min).
        let _ = m.on_restart_done(t2 + 1, true, &ctx(t2 + 1));
        let t3 = t2 + 5;
        let _ = m.on_probe(t3, ProbeOutcome::Fail, &ctx(t3));
        assert_eq!(m.pending.as_ref().unwrap().at, t3 + 300);
        assert_eq!(m.pending.as_ref().unwrap().kind, PendingKind::Escalate);
        let (_, act) = m.tick(t3 + 299, &ctx(t3 + 299));
        assert_eq!(act, WatchdogAction::None);
        let t4 = t3 + 300;
        let (ev, act) = m.tick(t4, &ctx(t4));
        assert_eq!(act, WatchdogAction::Pause { reason: PauseReason::NoRecovery, seconds: WATCHDOG_PAUSE_SECS });
        assert!(ev.iter().any(|e| matches!(e, WEvent::Paused { reason: PauseReason::NoRecovery, .. })));
        assert_eq!(m.phase, WatchdogPhase::Paused);
        assert_eq!(m.paused_until, Some(t4 + 1800));
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Paused);
        assert_eq!(fin.restarts, 3);
    }

    #[test]
    fn restart_command_failure_uses_same_backoff_without_verify_probe() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        let start = now;
        let _ = fail_n(&mut m, &mut now, 3, ProbeOutcome::Fail, &ctx(start));
        let t = now;
        let (ev, _) = m.on_restart_done(t, false, &ctx(t));
        assert!(ev.iter().any(|e| matches!(e, WEvent::RestartFailed { attempt: 1, .. })));
        assert!(!m.verifying);
        assert_eq!(m.pending.as_ref().unwrap().kind, PendingKind::Restart { attempt: 2 });
    }

    #[test]
    fn reselect_runs_only_when_enabled_unpinned_and_tests_supported() {
        // Enabled + tests + no pin: after 3 failed restarts -> reselect.
        let mut c = ctx(1000);
        c.reselect_enabled = true;
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        }
        // attempt 1 done/verified/failed
        for attempt in 1..=3 {
            let t = now + 1;
            let _ = m.on_restart_done(t, true, &ctx(t));
            now = t + 4;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
            if attempt < 3 {
                now = m.pending.as_ref().unwrap().at;
                let (_, act) = m.tick(now, &ctx(now));
                assert!(matches!(act, WatchdogAction::Restart { .. }));
            }
        }
        assert_eq!(m.pending.as_ref().unwrap().kind, PendingKind::Escalate);
        let t = m.pending.as_ref().unwrap().at;
        let mut c2 = c.clone();
        c2.now = t;
        let (ev, act) = m.tick(t, &c2);
        assert_eq!(act, WatchdogAction::Reselect);
        assert_eq!(m.phase, WatchdogPhase::Reselecting);
        assert!(ev.iter().any(|e| matches!(e, WEvent::ReselectStarted)));
        // Reselect success -> recovered, winner saved as final strategy.
        let (ev, _) = m.on_reselect_outcome(t + 600, true, "general (ALT14).bat".into());
        assert!(ev.iter().any(|e| matches!(e, WEvent::ReselectCompleted { strategy } if strategy == "general (ALT14).bat")));
        assert_eq!(m.phase, WatchdogPhase::Monitoring);
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Recovered);
        assert!(fin.reselect);
        assert_eq!(fin.final_strategy, "general (ALT14).bat");
    }

    #[test]
    fn manual_network_pin_blocks_reselect_and_pauses_after_cooldown() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        let mut c = ctx(now);
        c.reselect_enabled = true;
        c.manual_pin = true;
        for _ in 0..3 {
            now += 60;
            c.now = now;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &c);
        }
        // Simulate all three restarts failing quickly.
        for attempt in 1..=3 {
            let t = now + 1;
            let _ = m.on_restart_done(t, true, &c);
            now = t + 4;
            c.now = now;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &c);
            if attempt < 3 {
                now = m.pending.as_ref().unwrap().at;
                c.now = now;
                let _ = m.tick(now, &c);
            }
        }
        let t = m.pending.as_ref().unwrap().at;
        c.now = t;
        let (ev, act) = m.tick(t, &c);
        assert_ne!(act, WatchdogAction::Reselect);
        assert!(ev.iter().any(|e| matches!(e, WEvent::Paused { reason: PauseReason::NoRecovery, .. })));
        assert_eq!(m.phase, WatchdogPhase::Paused);
    }

    #[test]
    fn reselect_failure_pauses_for_60_minutes_then_resumes() {
        let mut c = ctx(1000);
        c.reselect_enabled = true;
        let mut m = machine_monitoring();
        m.phase = WatchdogPhase::Reselecting;
        m.incident = Some(IncidentState {
            started_at: 1000,
            kind: IncidentKind::ProbesFailed,
            strategy: "general (ALT).bat".into(),
            as_service: true,
            restarts: 3,
            reselect: true,
            final_strategy: String::new(),
        });
        let (ev, _) = m.on_reselect_outcome(2000, false, String::new());
        assert!(ev.iter().any(|e| matches!(e, WEvent::ReselectFailed)));
        assert_eq!(m.phase, WatchdogPhase::Paused);
        assert_eq!(m.pause_reason, Some(PauseReason::ReselectFailed));
        assert_eq!(m.paused_until, Some(2000 + 3600));
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Paused);
        // Pause expiry.
        c.now = 2000 + 3599;
        let (ev, _) = m.tick(c.now, &c);
        assert!(ev.is_empty());
        assert_eq!(m.phase, WatchdogPhase::Paused);
        c.now = 2000 + 3600;
        let (ev, _) = m.tick(c.now, &c);
        assert!(ev.iter().any(|e| matches!(e, WEvent::PauseEnded)));
        assert_eq!(m.phase, WatchdogPhase::Monitoring);
        assert!(m.paused_until.is_none());
    }

    #[test]
    fn gateway_down_after_three_failures_pauses_without_restart() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::GatewayDown, &ctx(now));
        }
        assert_eq!(m.phase, WatchdogPhase::Paused);
        assert_eq!(m.pause_reason, Some(PauseReason::NetworkDown));
        assert!(m.incident.is_none());
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.kind, IncidentKind::GatewayDown);
        assert_eq!(fin.result, IncidentResult::OutOfScope);
        assert_eq!(fin.restarts, 0);
    }

    #[test]
    fn bypass_lost_starts_repair_immediately_and_user_stop_cancels() {
        let mut m = machine_monitoring();
        let mut c = ctx(5000);
        c.bypass_active = false;
        let (ev, act) = m.on_bypass_lost(5000, true, "general (ALT).bat".into(), &c);
        assert!(ev.iter().any(|e| matches!(e, WEvent::Degraded { kind: IncidentKind::BypassStopped })));
        assert_eq!(act, WatchdogAction::Restart { attempt: 1, as_service: true, strategy: "general (ALT).bat".into() });
        assert_eq!(m.phase, WatchdogPhase::Restarting);
        // User stops the bypass while the incident is active.
        let ev = m.on_user_stopped(5020);
        assert!(ev.iter().any(|e| matches!(e, WEvent::IncidentCancelled)));
        assert_eq!(m.phase, WatchdogPhase::Idle);
        assert!(m.incident.is_none());
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Cancelled);
    }

    #[test]
    fn incident_limit_three_per_hour_pauses_instead_of_fourth_incident() {
        let mut m = machine_monitoring();
        let mut now = 10_000;
        for inc in 0..3 {
            // three failures -> restart 1; recover after 2 ok checks.
            for _ in 0..3 {
                now += 60;
                let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
            }
            let _ = m.on_restart_done(now + 1, true, &ctx(now + 1));
            let _ = m.on_probe(now + 5, ProbeOutcome::Ok, &ctx(now + 5));
            let (ev, _) = m.on_probe(now + 9, ProbeOutcome::Ok, &ctx(now + 9));
            assert!(ev.iter().any(|e| matches!(e, WEvent::Recovered { .. })), "incident {inc}");
            now += 10;
        }
        // Fourth incident within the hour: threshold reached, but paused.
        for _ in 0..3 {
            now += 60;
            let (ev, act) = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
            if m.phase == WatchdogPhase::Paused {
                assert!(ev.iter().any(|e| matches!(e, WEvent::Paused { reason: PauseReason::Limit, .. })));
                assert!(matches!(act, WatchdogAction::Pause { reason: PauseReason::Limit, .. }));
                break;
            }
        }
        assert_eq!(m.phase, WatchdogPhase::Paused);
        assert_eq!(m.pause_reason, Some(PauseReason::Limit));
    }

    #[test]
    fn network_change_resets_pause_and_counters() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::GatewayDown, &ctx(now));
        }
        assert_eq!(m.phase, WatchdogPhase::Paused);
        let ev = m.on_network_changed(now + 30);
        assert!(ev.iter().any(|e| matches!(e, WEvent::PauseEnded)));
        assert_eq!(m.phase, WatchdogPhase::Monitoring);
        assert!(m.paused_until.is_none());
        assert_eq!(m.fail_streak, 0);
        // A fresh incident is allowed immediately after the network change.
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        }
        assert_eq!(m.phase, WatchdogPhase::Restarting);
    }

    #[test]
    fn turning_watchdog_off_cancels_incident_and_is_quiet() {
        let mut m = machine_monitoring();
        let mut now = 1000;
        for _ in 0..3 {
            now += 60;
            let _ = m.on_probe(now, ProbeOutcome::Fail, &ctx(now));
        }
        let ev = m.on_enabled(now + 1, false, true);
        assert!(ev.iter().any(|e| matches!(e, WEvent::IncidentCancelled)));
        assert_eq!(m.phase, WatchdogPhase::Disabled);
        let fin = m.finished.pop().unwrap();
        assert_eq!(fin.result, IncidentResult::Cancelled);
    }

    #[test]
    fn probe_report_classification() {
        let ok = TargetProbe { host: "a".into(), ok: true, ms: Some(10), timeout: false };
        let bad = TargetProbe { host: "b".into(), ok: false, ms: None, timeout: true };
        let mk = |targets: Vec<TargetProbe>, gw: bool, ok: bool, offline: bool, pause: bool| {
            ProbeReport {
                time: 1,
                gateway_ok: gw,
                gateway_ms: if gw { Some(1) } else { None },
                gateway_ip: "192.168.0.1".into(),
                ok,
                degraded: false,
                offline,
                offline_pauses: pause,
                targets,
                avg_ms: None,
            }
        };
        assert_eq!(mk(vec![ok.clone(), ok.clone(), bad.clone()], true, true, false, true).outcome(), ProbeOutcome::Ok);
        assert_eq!(mk(vec![ok.clone(), bad.clone(), bad.clone()], true, false, false, true).outcome(), ProbeOutcome::Fail);
        // Gateway down with the default "pause" offline handling.
        assert_eq!(mk(vec![ok.clone(), ok.clone(), ok.clone()], false, false, true, true).outcome(), ProbeOutcome::GatewayDown);
        // Internet rule failed with "pause": outside the bypass.
        assert_eq!(mk(vec![bad.clone(), bad.clone(), ok.clone()], true, false, true, true).outcome(), ProbeOutcome::GatewayDown);
        // The same situation under the "failure" rule counts as a bypass failure.
        assert_eq!(mk(vec![bad.clone(), bad.clone(), ok.clone()], true, false, true, false).outcome(), ProbeOutcome::Fail);
        // Gateway down under the "failure" rule is a failure too.
        assert_eq!(mk(vec![ok.clone(), ok.clone(), ok.clone()], false, false, true, false).outcome(), ProbeOutcome::Fail);
    }
}
