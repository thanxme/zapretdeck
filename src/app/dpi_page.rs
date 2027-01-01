//! DPI detector page: state helpers, actions, tab UI and result rendering.
//!
//! The tab is assembled from section methods in child modules; each section
//! keeps its own copies of the few per-frame locals it needs, and the
//! orchestrator below owns the shared action/hint slots and modals.

use super::*;
use crate::{core, dpi, dpi_native, dpi_report};
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};
use std::sync::atomic::Ordering;
use std::time::Instant;

mod actions;
mod fix_state;
mod fixes;
mod header;
mod ops;
mod reports;
mod results;
mod settings;
mod wizard;

pub(in crate::app) use fix_state::*;
pub(in crate::app) use wizard::*;

/// Controls and settings are available only for the built-in native engine or
/// when the official module is installed (same rule as the Telegram proxy).
pub(super) fn dpi_controls_available(engine: &str, present: bool) -> bool {
    engine == "native" || present
}

impl App {
    pub(super) fn dpi_tab(&mut self, ui: &mut egui::Ui) {
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;
        self.dpi_tab_header(ui, &mut action, &mut hint_popup);
        if self.settings.dpi_engine == "native" {
            self.dpi_active_banner_ui(ui, &mut action);
            self.dpi_tab_results(ui, &mut action);
            self.dpi_tab_settings(ui, &mut hint_popup);
            self.dpi_tab_log(ui, &mut action, &mut hint_popup);
            self.dpi_tab_reports(ui, &mut action);
        }

        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }
        if let Some(a) = action {
            self.apply_action(a);
        }
    }
}