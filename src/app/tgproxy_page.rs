//! Telegram proxy page and its handlers.
//!
//! Covers the native Rust MTProto proxy and the official tg-ws-proxy client:
//! engine choice, connection/link, settings, logs, official client management,
//! engine switching, handshake diagnostics and error texts. The section
//! methods live in child modules (handlers, 	ab, modals).

use super::*;
use crate::{nativeproxy, tgproxy};
use eframe::egui;
use egui::{RichText, Rounding, Stroke};

mod handlers;
mod modals;
mod tab;
