//! Background connection watchdog worker (2.2).
//!
//! Runs in its own thread next to the scheduler, completely outside the egui
//! loop, so repairs keep working while the window is hidden in the tray.
//! All decisions are delegated to the pure [`core::WatchdogMachine`]; this
//! module only polls network/bypass state, runs probes/restart actions in
//! short-lived worker threads, records history and publishes state to the UI.
//!
//! Nothing here sends data anywhere: only the fixed HTTPS probes from
//! `core::watchdog` and the local `watchdog-history.json` file.

use super::*;
use crate::core;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

enum WorkerMsg {
    Probe(core::ProbeReport),
    RestartDone { ok: bool },
}

#[derive(Clone)]
struct LastBypass {
    as_service: bool,
    strategy: String,
}

struct WatchdogWorker {
    env: core::Env,
    tx: UiSender,
    shared: Shared,
    machine: core::WatchdogMachine,
    wtx: Sender<WorkerMsg>,
    wrx: Receiver<WorkerMsg>,
    probe_in_flight: bool,
    action_in_flight: bool,
    next_probe_at: Instant,
    last_status_poll: Option<Instant>,
    last_net_poll: Option<Instant>,
    net_ready: bool,
    net: Option<core::NetIdentity>,
    net_id: String,
    net_name: String,
    active: bool,
    bypass_service: bool,
    strategy: String,
    last_active: Option<LastBypass>,
    last_snapshot: Option<core::WatchdogSnapshot>,
    last_check_ts: u64,
    last_ok: bool,
    last_avg_ms: Option<u32>,
    last_gateway_ok: bool,
    gateway_ip: String,
    history_dirty: bool,
    force_save: bool,
    last_save: Instant,
}

pub(super) fn start(env: core::Env, tx: UiSender, shared: Shared) {
    std::thread::spawn(move || WatchdogWorker::new(env, tx, shared).run());
}

impl WatchdogWorker {
    fn new(env: core::Env, tx: UiSender, shared: Shared) -> Self {
        let (wtx, wrx) = mpsc::channel();
        Self {
            env,
            tx,
            shared,
            machine: core::WatchdogMachine::new(),
            wtx,
            wrx,
            probe_in_flight: false,
            action_in_flight: false,
            next_probe_at: Instant::now() + Duration::from_secs(2),
            last_status_poll: None,
            last_net_poll: None,
            net_ready: false,
            net: None,
            net_id: String::new(),
            net_name: String::new(),
            active: false,
            bypass_service: false,
            strategy: String::new(),
            last_active: None,
            last_snapshot: None,
            last_check_ts: 0,
            last_ok: false,
            last_avg_ms: None,
            last_gateway_ok: false,
            gateway_ip: String::new(),
            history_dirty: false,
            force_save: false,
            last_save: Instant::now(),
        }
    }

    fn enabled(&self) -> bool {
        self.shared.watchdog_enabled.load(Ordering::Relaxed)
    }

    fn interval_secs(&self) -> u64 {
        let v = self.shared.watchdog_interval.load(Ordering::Relaxed);
        if core::WATCHDOG_INTERVALS.contains(&v) {
            v
        } else {
            60
        }
    }

    fn monitor_enabled(&self) -> bool {
        self.shared.watchdog_monitor.load(Ordering::Relaxed)
    }

    fn busy(&self) -> bool {
        self.shared.testing.load(Ordering::Relaxed)
            || self.shared.op_busy.load(Ordering::Relaxed)
            || self.shared.update_running.load(Ordering::Relaxed)
            || self.shared.lists_running.load(Ordering::Relaxed)
            || self.shared.tgproxy_busy.load(Ordering::Relaxed)
            || self.shared.dpi_op_busy.load(Ordering::Relaxed)
            || self.shared.unsaved_lists.load(Ordering::Relaxed)
            || self.shared.apply_claimed.load(Ordering::Relaxed)
            || self.shared.modal_open.load(Ordering::Relaxed)
    }

    fn probe_ctx(&self, now: u64) -> core::ProbeCtx {
        let manual_pin = self
            .net
            .as_ref()
            .map(|n| core::load_net_strategies().entry(&n.id).is_some())
            .unwrap_or(false);
        core::ProbeCtx {
            now,
            bypass_active: self.active,
            as_service: self.bypass_service,
            strategy: self.strategy.clone(),
            restart_enabled: self.shared.watchdog_restart.load(Ordering::Relaxed),
            reselect_enabled: self.shared.watchdog_reselect.load(Ordering::Relaxed),
            tests_supported: self.shared.tests_supported.load(Ordering::Relaxed),
            manual_pin,
        }
    }

    fn set_busy_flag(&self) {
        self.shared
            .watchdog_busy
            .store(self.probe_in_flight || self.action_in_flight, Ordering::Relaxed);
    }

    fn run(mut self) {
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let now = Instant::now();
            let ts = core::unix_now();
            self.drain_results(ts);
            self.poll_network(now, ts);
            self.poll_status(now, ts);
            let enabled = self.enabled();
            let mut events = self
                .machine
                .on_enabled(ts, enabled, self.active && !self.is_user_stopped());
            self.handle_events(events, ts, true);
            events = Vec::new();
            self.take_reselect_outcome(ts);
            let ctx = self.probe_ctx(ts);
            let (ev, act) = self.machine.tick(ts, &ctx);
            events.extend(ev);
            if !events.is_empty() {
                self.handle_events(events, ts, true);
            }
            self.handle_action(act, ts);

            if self.shared.watchdog_probe_now.swap(false, Ordering::SeqCst) {
                let paused = self.machine.phase == core::WatchdogPhase::Paused;
                if self.enabled()
                    && self.active
                    && !paused
                    && self.machine.phase != core::WatchdogPhase::Reselecting
                    && !self.busy()
                    && !self.action_in_flight
                {
                    self.next_probe_at = Instant::now();
                }
            }

            let phase_ok = matches!(
                self.machine.phase,
                core::WatchdogPhase::Monitoring | core::WatchdogPhase::Restarting
            );
            if self.enabled()
                && self.active
                && phase_ok
                && !self.busy()
                && !self.probe_in_flight
                && !self.action_in_flight
                && Instant::now() >= self.next_probe_at
            {
                self.start_probe();
            }

            self.publish();
            self.save_if_needed(false);
        }
    }

    fn is_user_stopped(&self) -> bool {
        self.shared.watchdog_user_stopped.load(Ordering::Relaxed)
    }

    fn drain_results(&mut self, ts: u64) {
        while let Ok(msg) = self.wrx.try_recv() {
            match msg {
                WorkerMsg::Probe(report) => {
                    self.probe_in_flight = false;
                    self.set_busy_flag();
                    self.handle_probe(report, ts);
                }
                WorkerMsg::RestartDone { ok } => {
                    self.action_in_flight = false;
                    self.set_busy_flag();
                    self.handle_restart_done(ok, ts);
                }
            }
        }
    }

    fn poll_network(&mut self, now: Instant, ts: u64) {
        if self
            .last_net_poll
            .map_or(false, |t| now.duration_since(t) < Duration::from_secs(10))
        {
            return;
        }
        self.last_net_poll = Some(now);
        let current = core::current_network();
        let changed = self.net_ready
            && match (&current, &self.net) {
                (Some(a), Some(b)) => a.id != b.id,
                (None, None) => false,
                _ => true,
            };
        self.net = current;
        if let Some(c) = &self.net {
            self.net_id = c.id.clone();
            self.net_name = c.name.clone();
        } else {
            self.net_id.clear();
            self.net_name.clear();
        }
        if changed {
            self.shared.watchdog_user_stopped.store(false, Ordering::Relaxed);
            let ev = self.machine.on_network_changed(ts);
            self.handle_events(ev, ts, true);
            if self.active {
                self.next_probe_at = now + Duration::from_secs(2);
            }
        }
        self.net_ready = true;
    }

    fn poll_status(&mut self, now: Instant, ts: u64) {
        if self
            .last_status_poll
            .map_or(false, |t| now.duration_since(t) < Duration::from_secs(2))
        {
            return;
        }
        self.last_status_poll = Some(now);
        if !self.env.valid() {
            return;
        }
        let st = core::read_status(&self.env);
        let is_active = st.service == "running" || st.winws;
        let was_active = self.active;
        let busy = self.busy();
        if is_active {
            self.active = true;
            self.bypass_service = st.service == "running"
                || ((st.service == "stopped" || st.service == "start_pending") && !st.winws);
            if let Some(s) = st.strategy.as_ref().filter(|s| !s.trim().is_empty()) {
                self.strategy = s.clone();
            } else if let Some(last) = self.last_active.as_ref() {
                if last.as_service == self.bypass_service {
                    self.strategy = last.strategy.clone();
                }
            }
            self.last_active = Some(LastBypass {
                as_service: self.bypass_service,
                strategy: self.strategy.clone(),
            });
            if !was_active {
                self.shared
                    .watchdog_user_stopped
                    .store(false, Ordering::Relaxed);
                self.machine.on_bypass_started();
                self.next_probe_at = now + Duration::from_secs(2);
            }
            return;
        }

        // Inactive: remember the installed service/strategy for a possible
        // restart without treating it as "running".
        self.active = false;
        if let Some(s) = st.strategy.as_ref().filter(|s| !s.trim().is_empty()) {
            self.strategy = s.clone();
        }
        if st.service != "not_installed" && st.service != "unknown" {
            self.bypass_service = true;
        }
        if !was_active {
            return;
        }
        if !self.enabled() {
            return;
        }
        if self.is_user_stopped() {
            let ev = self.machine.on_user_stopped(ts);
            self.handle_events(ev, ts, true);
            return;
        }
        if busy {
            // Tests/updates stop the bypass on purpose; not an incident.
            return;
        }
        if self.machine.phase != core::WatchdogPhase::Monitoring {
            return;
        }
        // Scenario A: the bypass disappeared without the user stopping it.
        let info = self.last_active.clone().unwrap_or(LastBypass {
            as_service: self.bypass_service,
            strategy: self.strategy.clone(),
        });
        let ctx = self.probe_ctx(ts);
        let (ev, act) = self
            .machine
            .on_bypass_lost(ts, info.as_service, info.strategy.clone(), &ctx);
        self.handle_events(ev, ts, true);
        self.handle_action(act, ts);
    }

    fn start_probe(&mut self) {
        if self.probe_in_flight || self.action_in_flight {
            return;
        }
        self.probe_in_flight = true;
        self.set_busy_flag();
        let wtx = self.wtx.clone();
        let targets = core::lock(&self.shared.watchdog_targets).clone();
        let rule = core::lock(&self.shared.watchdog_rule).clone();
        std::thread::spawn(move || {
            let report = core::probe_once(&targets, &rule);
            let _ = wtx.send(WorkerMsg::Probe(report));
        });
    }

    fn handle_probe(&mut self, report: core::ProbeReport, now_ts: u64) {
        if !self.enabled() || !self.active || self.action_in_flight {
            return;
        }
        if !matches!(
            self.machine.phase,
            core::WatchdogPhase::Monitoring | core::WatchdogPhase::Restarting
        ) {
            return;
        }
        let ts = now_ts.max(report.time);
        self.last_check_ts = report.time;
        self.last_ok = report.ok;
        self.last_avg_ms = report.avg_ms;
        self.last_gateway_ok = report.gateway_ok;
        self.gateway_ip = report.gateway_ip.clone();
        let ctx = self.probe_ctx(ts);
        let outcome = report.outcome();
        let (events, action) = self.machine.on_probe(ts, outcome, &ctx);

        let action_label = check_action_label(&events);
        let force = !events.is_empty() || !matches!(action, core::WatchdogAction::None);
        if self.monitor_enabled() {
            let rec = core::CheckRecord {
                time: report.time,
                ok: report.ok,
                degraded: report.degraded,
                avg_ms: report.avg_ms,
                gateway_ok: report.gateway_ok,
                gateway_ms: report.gateway_ms,
                bypass_mode: if self.bypass_service {
                    "service".to_string()
                } else {
                    "manual".to_string()
                },
                strategy: self.strategy.clone(),
                action: action_label,
                network_id: self.net_id.clone(),
                targets: report.targets.clone(),
            };
            {
                let mut h = core::lock(&self.shared.watchdog_history);
                h.add_check(rec);
                h.prune(ts);
            }
            self.shared
                .watchdog_history_gen
                .fetch_add(1, Ordering::SeqCst);
            self.history_dirty = true;
        }
        self.handle_events(events, ts, force);
        self.handle_action(action, ts);

        let interval = Duration::from_secs(self.interval_secs());
        if outcome == core::ProbeOutcome::Ok
            && self.machine.incident.is_some()
            && self.machine.ok_streak == 1
        {
            // Fast second confirmation so recovery does not wait a full
            // interval (2 successes are required by the state machine).
            self.next_probe_at = Instant::now() + Duration::from_secs(4);
        } else {
            self.next_probe_at = Instant::now() + interval;
        }
    }

    fn handle_restart_done(&mut self, ok: bool, ts: u64) {
        if !self.enabled() {
            return;
        }
        let ctx = self.probe_ctx(ts);
        let (events, action) = self.machine.on_restart_done(ts, ok, &ctx);
        self.handle_events(events, ts, true);
        self.handle_action(action, ts);
        if ok && self.machine.verifying {
            self.next_probe_at = Instant::now() + Duration::from_secs(3);
        }
    }

    fn take_reselect_outcome(&mut self, ts: u64) {
        let outcome = core::lock(&self.shared.watchdog_reselect_outcome).take();
        let Some(out) = outcome else {
            return;
        };
        self.shared
            .watchdog_reselecting
            .store(false, Ordering::SeqCst);
        if self.machine.phase != core::WatchdogPhase::Reselecting {
            return;
        }
        let success = out.ok && !out.cancelled && !out.strategy.trim().is_empty();
        let (events, action) = self
            .machine
            .on_reselect_outcome(ts, success, out.strategy);
        self.handle_events(events, ts, true);
        self.handle_action(action, ts);
        self.next_probe_at = Instant::now() + Duration::from_secs(8);
        self.force_save = true;
    }

    fn handle_action(&mut self, action: core::WatchdogAction, ts: u64) {
        match action {
            core::WatchdogAction::None => {}
            core::WatchdogAction::Pause { .. } => {
                // The machine already entered Paused and emitted the event.
                self.force_save = true;
            }
            core::WatchdogAction::Restart {
                as_service,
                strategy,
                ..
            } => {
                if self.action_in_flight {
                    return;
                }
                self.action_in_flight = true;
                self.set_busy_flag();
                let env = self.env.clone();
                let tx = self.tx.clone();
                let wtx = self.wtx.clone();
                std::thread::spawn(move || {
                    let cancel = AtomicBool::new(false);
                    let mut log = |s: &str| {
                        let _ = tx.send(Msg::Log(format!("[WATCHDOG] {s}")));
                    };
                    let ok = if as_service {
                        let state = core::service_state("zapret");
                        if state != "not_installed" && state != "unknown" {
                            // Running or stopped/pending service: restart/start
                            // it with the strategy already configured.
                            core::restart_bypass(&env, &mut log, &cancel) == 0
                        } else {
                            let file = strategy_file_name(&strategy);
                            core::install_service(&env, &file, &mut log, &cancel) == 0
                        }
                    } else {
                        let file = strategy_file_name(&strategy);
                        core::run_strategy(&env, &file, &mut log, &cancel) == 0
                    };
                    let _ = wtx.send(WorkerMsg::RestartDone { ok });
                });
                let _ = ts;
            }
            core::WatchdogAction::Reselect => {
                self.shared
                    .watchdog_reselecting
                    .store(true, Ordering::SeqCst);
                *core::lock(&self.shared.watchdog_reselect_outcome) = None;
                let spawned = super::background::spawn_test_job(
                    self.env.clone(),
                    self.tx.clone(),
                    Arc::new(AtomicBool::new(false)),
                    self.shared.clone(),
                    TestMode::All,
                    true,
                );
                if !spawned {
                    self.shared
                        .watchdog_reselecting
                        .store(false, Ordering::SeqCst);
                    let (events, _) = self
                        .machine
                        .on_reselect_outcome(ts, false, String::new());
                    self.handle_events(events, ts, true);
                    self.force_save = true;
                }
            }
        }
    }

    fn handle_events(&mut self, events: Vec<core::WEvent>, ts: u64, force_save: bool) {
        let finished = std::mem::take(&mut self.machine.finished);
        if !finished.is_empty() {
            let net_id = self.net_id.clone();
            {
                let mut h = core::lock(&self.shared.watchdog_history);
                for f in finished {
                    h.add_incident(core::WatchdogIncident {
                        started_at: f.started_at,
                        ended_at: f.ended_at,
                        kind: f.kind.as_str().to_string(),
                        result: f.result.as_str().to_string(),
                        strategy: f.strategy,
                        final_strategy: f.final_strategy,
                        restarts: f.restarts,
                        reselect: f.reselect,
                        as_service: f.as_service,
                        network_id: net_id.clone(),
                    });
                }
                h.prune(ts);
            }
            self.shared
                .watchdog_history_gen
                .fetch_add(1, Ordering::SeqCst);
            self.history_dirty = true;
            self.force_save = true;
        }
        for ev in &events {
            match ev {
                core::WEvent::Paused { .. } => {
                    if self.monitor_enabled() {
                        let mut h = core::lock(&self.shared.watchdog_history);
                        h.mark_paused(ts);
                        h.prune(ts);
                        drop(h);
                        self.shared
                            .watchdog_history_gen
                            .fetch_add(1, Ordering::SeqCst);
                        self.history_dirty = true;
                    }
                    self.force_save = true;
                }
                core::WEvent::Recovered { .. }
                | core::WEvent::ReselectCompleted { .. }
                | core::WEvent::ReselectFailed
                | core::WEvent::IncidentCancelled => {
                    self.force_save = true;
                }
                _ => {}
            }
        }
        if force_save && !events.is_empty() {
            self.force_save = true;
        }
        for ev in events {
            let _ = self.tx.send(Msg::WatchdogEvent(ev));
        }
    }

    fn publish(&mut self) {
        let next_probe_ts = core::unix_now()
            + self
                .next_probe_at
                .saturating_duration_since(Instant::now())
                .as_secs();
        let snap = core::WatchdogSnapshot {
            phase: self.machine.phase,
            fail_streak: self.machine.fail_streak,
            ok_streak: self.machine.ok_streak,
            last_check_ts: self.last_check_ts,
            last_ok: self.last_ok,
            last_avg_ms: self.last_avg_ms,
            last_gateway_ok: self.last_gateway_ok,
            gateway_ip: self.gateway_ip.clone(),
            paused_until: self.machine.paused_until,
            pause_reason: self.machine.pause_reason,
            restart_attempt: self
                .machine
                .incident
                .as_ref()
                .map(|i| i.restarts)
                .unwrap_or(0),
            incident_started: self
                .machine
                .incident
                .as_ref()
                .map(|i| i.started_at)
                .unwrap_or(0),
            bypass_active: self.active,
            bypass_service: self.bypass_service,
            strategy: self.strategy.clone(),
            next_probe_ts,
            network_id: self.net_id.clone(),
            network_name: self.net_name.clone(),
            reselect: self.machine.phase == core::WatchdogPhase::Reselecting,
        };
        if self.last_snapshot.as_ref() != Some(&snap) {
            self.last_snapshot = Some(snap.clone());
            *core::lock(&self.shared.watchdog_snapshot) = snap.clone();
            let _ = self.tx.send(Msg::WatchdogUpdate(snap));
        }
    }

    fn save_if_needed(&mut self, force: bool) {
        let due = force || self.force_save || self.last_save.elapsed() >= Duration::from_secs(300);
        if !self.history_dirty || !due {
            return;
        }
        let snapshot = core::lock(&self.shared.watchdog_history).clone();
        let _ = core::save_watchdog_history(&snapshot);
        self.history_dirty = false;
        self.force_save = false;
        self.last_save = Instant::now();
    }
}

/// Short action code stored with a check and shown by the monitoring UI.
fn check_action_label(events: &[core::WEvent]) -> String {
    for ev in events {
        match ev {
            core::WEvent::Recovered { .. } => return "recovered".to_string(),
            core::WEvent::Restarting { attempt, total, .. } => {
                return format!("restart {attempt}/{total}");
            }
            core::WEvent::ReselectStarted => return "reselect".to_string(),
            core::WEvent::Paused { reason, .. } => {
                return match reason {
                    core::PauseReason::NetworkDown => "gateway".to_string(),
                    core::PauseReason::Limit => "limit".to_string(),
                    _ => "pause".to_string(),
                };
            }
            _ => {}
        }
    }
    for ev in events {
        if let core::WEvent::Degraded { kind } = ev {
            return match kind {
                core::IncidentKind::GatewayDown => "gateway".to_string(),
                _ => "degraded".to_string(),
            };
        }
    }
    String::new()
}
