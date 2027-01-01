//! State for the DPI diagnostic recommendations, the fix wizard and the local
//! action journal (2.4). UI rendering lives in `fixes.rs` / `wizard.rs`.

use super::*;
use crate::core::{
    ActionRecord, DnsApplyOutcome, DohResolver, RecContext, RecId, Recommendation, ResolverProbe,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum DpiFixBusy {
    Apply,
    Revert,
    Reset,
}

pub(in crate::app) struct DpiFixState {
    /// Local action journal, newest changes included.
    pub records: Vec<ActionRecord>,
    /// System context collected for the current report; rebuilt when dirty.
    pub ctx: Option<RecContext>,
    pub ctx_dirty: bool,
    /// Recommendations dismissed for the current report ("Продолжить с ним").
    pub dismissed: HashSet<RecId>,
    /// Preflight results for preset resolver ids and `custom`.
    pub probes: HashMap<String, ResolverProbe>,
    pub custom_probe_sig: Option<String>,
    pub probing_presets: bool,
    pub custom_probing: bool,
    pub custom_v4: String,
    pub custom_v6: String,
    pub custom_doh: String,
    /// `auto`, a preset id, or `custom`.
    pub selected_resolver: String,
    /// DoH confirmation block expanded in the "Что делать" card.
    pub confirm_doh: bool,
    pub busy: Option<DpiFixBusy>,
    pub wizard: Option<DpiFixWizard>,
    pub log_open: bool,
    pub log_reset_confirm: bool,
    /// Wizard step that started the pending DoH operation, if any.
    pub pending_wizard_step: Option<usize>,
}

impl DpiFixState {
    pub(in crate::app) fn new() -> Self {
        Self {
            records: core::load_actions(),
            ctx: None,
            ctx_dirty: true,
            dismissed: HashSet::new(),
            probes: HashMap::new(),
            custom_probe_sig: None,
            probing_presets: false,
            custom_probing: false,
            custom_v4: String::new(),
            custom_v6: String::new(),
            custom_doh: String::new(),
            selected_resolver: core::RESOLVER_AUTO.to_string(),
            confirm_doh: false,
            busy: None,
            wizard: None,
            log_open: false,
            log_reset_confirm: false,
            pending_wizard_step: None,
        }
    }

    pub(in crate::app) fn reload_records(&mut self) {
        self.records = core::load_actions();
    }

    pub(in crate::app) fn active_dns(&self) -> Vec<&ActionRecord> {
        self.records
            .iter()
            .rev()
            .filter(|r| r.kind == core::ActionKind::DnsDoh && r.status.is_active())
            .collect()
    }

    pub(in crate::app) fn active_dns_count(&self) -> usize {
        self.active_dns().len()
    }

    pub(in crate::app) fn latest_active_dns(&self) -> Option<&ActionRecord> {
        self.active_dns().into_iter().next()
    }

    pub(in crate::app) fn probe(&self, id: &str) -> Option<ResolverProbe> {
        self.probes.get(id).copied()
    }

    pub(in crate::app) fn custom_sig(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.custom_v4.trim(),
            self.custom_v6.trim(),
            self.custom_doh.trim()
        )
    }

    pub(in crate::app) fn custom_resolver_now(&self) -> Option<DohResolver> {
        core::custom_resolver(&self.custom_v4, &self.custom_v6, &self.custom_doh)
    }

    pub(in crate::app) fn custom_probe_valid(&self) -> bool {
        self.custom_probe_sig.as_deref() == Some(self.custom_sig().as_str())
    }

    /// True when the DoH preflight that was started has all preset results.
    pub(in crate::app) fn presets_probes_done(&self) -> bool {
        core::preset_resolvers()
            .iter()
            .all(|r| self.probes.contains_key(&r.id))
    }

    /// Resolves the chosen picker value to a resolver whose DoH probe passed.
    /// `None` means applying is not allowed right now.
    pub(in crate::app) fn resolved_choice(&self) -> Option<DohResolver> {
        if self.active_dns_count() > 0 {
            return None;
        }
        if self.selected_resolver == core::RESOLVER_AUTO {
            for preset in core::preset_resolvers() {
                if self.probes.get(&preset.id).map(|p| p.doh_ok).unwrap_or(false) {
                    return Some(preset);
                }
            }
            return None;
        }
        if self.selected_resolver == core::RESOLVER_CUSTOM {
            if !self.custom_probe_valid() {
                return None;
            }
            if !self.probes.get(core::RESOLVER_CUSTOM).map(|p| p.doh_ok).unwrap_or(false) {
                return None;
            }
            return self.custom_resolver_now();
        }
        let preset = core::preset_resolver(&self.selected_resolver)?;
        if self.probes.get(&preset.id).map(|p| p.doh_ok).unwrap_or(false) {
            Some(preset)
        } else {
            None
        }
    }

    pub(in crate::app) fn selected_probe(&self) -> Option<ResolverProbe> {
        if self.selected_resolver == core::RESOLVER_CUSTOM {
            if self.custom_probe_valid() {
                self.probes.get(core::RESOLVER_CUSTOM).copied()
            } else {
                None
            }
        } else if self.selected_resolver == core::RESOLVER_AUTO {
            None
        } else {
            self.probes.get(&self.selected_resolver).copied()
        }
    }

    /// Applies an outcome of a finished DNS operation to local state and the
    /// wizard progress. Returns a log line for the DPI log.
    pub(in crate::app) fn finish_dns_apply(&mut self, outcome: &DnsApplyOutcome) -> String {
        self.reload_records();
        self.confirm_doh = false;
        self.busy = None;
        let pending_step = self.pending_wizard_step.take();
        match outcome {
            DnsApplyOutcome::Applied { record_id } => {
                let rec = self.records.iter().find(|r| &r.id == record_id);
                let detail = rec
                    .map(|r| format!("{} → {} ({})", r.adapter_name, r.display_servers(), r.resolver_name))
                    .unwrap_or_default();
                if let Some(idx) = pending_step {
                    if let Some(w) = self.wizard.as_mut() {
                        w.mark_applied_at(idx, record_id.clone());
                    }
                }
                self.ctx_dirty = true;
                format!("[FIX] DoH applied: {detail}")
            }
            DnsApplyOutcome::AutoReverted { record_id, error } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.clear_confirm();
                }
                self.ctx_dirty = true;
                format!("[FIX] DoH auto-reverted ({record_id}): {error}")
            }
            DnsApplyOutcome::Failed { error } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.clear_confirm();
                }
                format!("[FIX] DoH failed: {error}")
            }
        }
    }

    /// True when there is an applied record referenced by the wizard footer.
    pub(in crate::app) fn record_by_id(&self, id: &str) -> Option<&ActionRecord> {
        self.records.iter().find(|r| r.id == id)
    }
}

impl DpiFixWizard {
    pub(in crate::app) fn new(steps: Vec<Recommendation>) -> Self {
        Self {
            steps,
            current: 0,
            done: HashSet::new(),
            skipped: HashSet::new(),
            applied_records: Vec::new(),
            confirm_doh: false,
        }
    }

    pub(in crate::app) fn mark_applied_at(&mut self, idx: usize, record_id: String) {
        if idx < self.steps.len() {
            self.done.insert(idx);
            self.skipped.remove(&idx);
            self.confirm_doh = false;
        }
        if !self.applied_records.iter().any(|r| r == &record_id) {
            self.applied_records.push(record_id);
        }
    }

    pub(in crate::app) fn mark_done(&mut self, idx: usize) {
        self.done.insert(idx);
        self.skipped.remove(&idx);
    }

    pub(in crate::app) fn mark_skipped(&mut self, idx: usize) {
        if !self.done.contains(&idx) {
            self.skipped.insert(idx);
        }
    }

    pub(in crate::app) fn clear_confirm(&mut self) {
        self.confirm_doh = false;
    }

    pub(in crate::app) fn is_done(&self, idx: usize) -> bool {
        self.done.contains(&idx)
    }

    pub(in crate::app) fn is_skipped(&self, idx: usize) -> bool {
        self.skipped.contains(&idx)
    }
}
