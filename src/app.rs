//! ZapretDeck application shell and UI state.
//!
//! This file owns the `App` struct (all UI state), startup (`App::new`/`run`),
//! and the small notification/hide/close helpers that tie pages together.
//! Feature pages, overlays, navigation, background jobs and rendering helpers
//! live in the child modules under `src/app/`; shared widgets and theme helpers
//! are re-exported below so every module can use them through `super::*`.

use crate::core;
use crate::dpi;
use crate::dpi_native;
use crate::dpi_report;
use crate::help;
use crate::lists;
use crate::nativeproxy;
use crate::tgproxy;
use crate::tray;
use crate::update;
use eframe::egui;
use egui::{Color32, FontId, Margin, Rounding, Sense};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ===================== Modular UI and feature modules (src/app/) =====================
// Shared UI building blocks.
mod nav;
mod theme;
mod widgets;

// Pages and overlays.
mod dialogs;
mod dpi_page;
mod finder;
mod lists_page;
mod logs_ui;
mod overview;
mod settings_page;
mod strategies;
mod tgproxy_page;

// Navigation, update dialogs, DPI presentation and background workers.
mod background;
mod dpi_ui;
mod helpers;
mod navigation;
mod update_actions;
mod actions_handler;
mod message_handling;
mod render_helpers;
mod window_impl;

// Re-export shared building blocks into the app module root so main code and
// child modules can use them without long paths.
use background::*;
use dpi_ui::*;
use helpers::*;
use render_helpers::*;
use nav::*;
use theme::*;
use widgets::*;

// ===================== Application shell state =====================

/// Message sender that wakes the egui event loop when a background worker
/// posts an update. Without this the UI would have to poll the channel on a
/// timer even when nothing changes, keeping the CPU busy while idle.
#[derive(Clone)]
struct UiSender {
    tx: mpsc::Sender<Msg>,
    ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl UiSender {
    fn new(tx: mpsc::Sender<Msg>, ctx: Arc<Mutex<Option<egui::Context>>>) -> Self {
        Self { tx, ctx }
    }

    fn send(&self, msg: Msg) -> Result<(), mpsc::SendError<Msg>> {
        let res = self.tx.send(msg);
        if res.is_ok() && tray::main_window_visible() {
            if let Ok(guard) = self.ctx.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.request_repaint();
                }
            }
        }
        res
    }
}

// Unified typographic scale. Keep all text on these steps; technical text
// (console log, hashes, file names) uses the monospace pair.
const TEXT_TITLE: f32 = 24.0;
const TEXT_SECTION: f32 = 17.0;
const TEXT_CARD: f32 = 15.0;
const TEXT_BODY: f32 = 14.0;
const TEXT_MUTED: f32 = 13.0;
const TEXT_CAPTION: f32 = 12.0;
const TEXT_MONO: f32 = 13.0;
const TEXT_MONO_SMALL: f32 = 12.0;

// Dedicated sidebar scale: sections, nested subsections and group captions
// are visually distinct regardless of the page body size.
const MENU_GROUP: f32 = 12.0;
const MENU_SECTION: f32 = 15.0;
const MENU_SUB: f32 = 13.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Strategies,
    Finder,
    Lists,
    ZapretSettings,
    TgProxy,
    Dpi,
    AppSettings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TgProxyAction {
    Start,
    Stop,
    Restart,
    StopExternal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BusyKind {
    Idle,
    Op,
    Test,
}

/// Why the results block has nothing to show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultsScan {
    Missing,
    Empty,
    NoReports,
    Ok,
}

// Test-results log geometry. Logs and the list editor use the same floating
// scrollbar as every other scroll area; the invisible wheel zone is the narrow
// strip at the right edge. The wheel scrolls the block only while the pointer
// is inside that strip.
const RESULTS_LOG_HEIGHT: f32 = 260.0;
/// Collapsed height of a user-list editor, matching the results-log panel.
const LIST_VIEW_H: f32 = 260.0;
/// Progress bar appears only after this delay to avoid flicker on quick actions.
const PROGRESS_DELAY: Duration = Duration::from_millis(450);
const RESULTS_SCROLL_ZONE_W: f32 = 24.0;
const RESULTS_SCROLL_BAR_W: f32 = 7.0;
const RESULTS_SCROLL_PAD: f32 = 2.0;
// Right edge strip kept clear so text never runs under the floating bar.
const RESULTS_SCROLL_COL_W: f32 = 12.0;

/// One test-run mark on a scroll bar, with the tooltip shown on hover.
struct FinderMark {
    y: f32,
    tip: String,
}

/// Cached vertical layout of a virtualized log view. `offsets` has one entry
/// per rendered row plus the final total height; only rows intersecting the
/// viewport are laid out/painted each frame.
#[derive(Default)]
struct LogLayoutCache {
    valid: bool,
    kind: u8,
    gen: u64,
    width_q: u32,
    flags: u32,
    limit: u32,
    offsets: Vec<f32>,
    row_entries: Vec<u32>,
    day_marks: Vec<(f32, String)>,
    total_h: f32,
}

impl LogLayoutCache {
    /// Returns true when the cached layout must be rebuilt for this key.
    fn key_changed(
        &mut self,
        kind: u8,
        gen: u64,
        width: f32,
        flags: u32,
        limit: u32,
    ) -> bool {
        let width_q = (width.max(1.0) * 4.0).round() as u32;
        let changed = !self.valid
            || self.kind != kind
            || self.gen != gen
            || self.width_q != width_q
            || self.flags != flags
            || self.limit != limit;
        if changed {
            self.valid = true;
            self.kind = kind;
            self.gen = gen;
            self.width_q = width_q;
            self.flags = flags;
            self.limit = limit;
            self.reset_rows();
        }
        changed
    }

    fn reset_rows(&mut self) {
        self.offsets.clear();
        self.offsets.push(0.0);
        self.row_entries.clear();
        self.day_marks.clear();
        self.total_h = 0.0;
    }

    fn push_row(&mut self, entry_idx: u32, height: f32) {
        self.row_entries.push(entry_idx);
        self.total_h += height;
        self.offsets.push(self.total_h);
    }

    fn row_count(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }
}

fn virtual_log_range(offsets: &[f32], view_top: f32, view_bottom: f32) -> (usize, usize) {
    let n = offsets.len().saturating_sub(1);
    if n == 0 || view_bottom <= 0.0 {
        return (0, 0);
    }
    // A small overscan keeps scrolling smooth without laying out the whole log.
    let top = (view_top - 120.0).max(0.0);
    let bottom = view_bottom + 120.0;
    let first = offsets
        .partition_point(|&y| y <= top)
        .saturating_sub(1)
        .min(n);
    let last = offsets.partition_point(|&y| y < bottom).min(n);
    if first >= last {
        (0, 0)
    } else {
        (first, last)
    }
}

fn simple_log_job(text: &str, color: Color32, max_width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width.max(120.0);
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font_mono(TEXT_MONO_SMALL),
            color,
            ..Default::default()
        },
    );
    job
}

fn paint_log_row(
    ui: &mut egui::Ui,
    job: egui::text::LayoutJob,
    fallback_color: Color32,
) {
    let galley = ui.fonts(|f| f.layout_job(job));
    let height = galley.size().y + 2.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        Sense::hover(),
    );
    ui.painter().galley(rect.left_top(), galley, fallback_color);
}

fn measured_log_height(ui: &egui::Ui, job: egui::text::LayoutJob) -> f32 {
    ui.fonts(|f| f.layout_job(job)).size().y + 2.0
}

fn fast_text_hash(text: &str) -> u64 {
    let mut h = 1469598103934665603u64;
    for &b in text.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

/// One virtualized block of the DPI results view. Blocks are rebuilt only
/// when the report, language, theme or width changes; painting only touches
/// blocks intersecting the visible clip rect.
enum ResultBlockKind {
    SectionTitle { text: String },
    Row {
        title: String,
        statuses: Vec<(String, Color32)>,
        detail: String,
    },
    Text {
        text: String,
        font: egui::FontId,
        color: Color32,
        space_after: f32,
    },
    Gap(f32),
}

#[derive(Default)]
struct ResultBlocksCache {
    valid: bool,
    official: bool,
    gen: u64,
    width_q: u32,
    flags: u32,
    blocks: Vec<ResultBlockKind>,
    heights: Vec<f32>,
    offsets: Vec<f32>,
}

fn simple_wrapped_job(
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width.max(80.0);
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job
}

fn result_row_top_job(
    title: &str,
    statuses: &[(String, Color32)],
    width: f32,
    p: &Palette,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width.max(80.0);
    job.append(
        title,
        0.0,
        egui::TextFormat {
            font_id: font_reg(TEXT_BODY),
            color: p.text,
            ..Default::default()
        },
    );
    for (s, col) in statuses {
        if s.is_empty() {
            continue;
        }
        // Keep each status token together, but allow wrapping between statuses.
        let spaced = format!("   {}", s.replace(' ', "\u{00A0}"));
        job.append(
            &spaced,
            0.0,
            egui::TextFormat {
                font_id: font_semi(TEXT_MUTED),
                color: *col,
                ..Default::default()
            },
        );
    }
    job
}

fn result_row_block(
    title: impl Into<String>,
    statuses: Vec<(String, Color32)>,
    detail: impl Into<String>,
) -> ResultBlockKind {
    ResultBlockKind::Row {
        title: title.into(),
        statuses,
        detail: detail.into(),
    }
}

fn result_muted_block(text: String, p: &Palette) -> ResultBlockKind {
    ResultBlockKind::Text {
        text,
        font: font_reg(TEXT_MUTED),
        color: p.text_secondary,
        space_after: 0.0,
    }
}

fn result_block_height(
    ui: &egui::Ui,
    p: &Palette,
    block: &ResultBlockKind,
    width: f32,
) -> f32 {
    match block {
        ResultBlockKind::SectionTitle { text } => {
            let job = simple_wrapped_job(text, font_semi(TEXT_CARD), p.text, width);
            let h = ui.fonts(|f| f.layout_job(job)).size().y;
            4.0 + h + 6.0
        }
        ResultBlockKind::Row {
            title,
            statuses,
            detail,
        } => {
            let top = result_row_top_job(title, statuses, width, p);
            let top_h = ui.fonts(|f| f.layout_job(top)).size().y;
            let detail_h = if detail.is_empty() {
                0.0
            } else {
                let job =
                    simple_wrapped_job(detail, font_reg(TEXT_MUTED), p.text_secondary, width);
                ui.fonts(|f| f.layout_job(job)).size().y
            };
            top_h
                + if detail.is_empty() {
                    0.0
                } else {
                    2.0 + detail_h
                }
                + 4.0
                + 1.0
                + 6.0
        }
        ResultBlockKind::Text {
            text,
            font,
            color,
            space_after,
        } => {
            let job = simple_wrapped_job(text, font.clone(), *color, width);
            let h = ui.fonts(|f| f.layout_job(job)).size().y;
            h + *space_after
        }
        ResultBlockKind::Gap(h) => *h,
    }
}

fn paint_result_block(
    ui: &mut egui::Ui,
    p: &Palette,
    block: &ResultBlockKind,
    height: f32,
    width: f32,
) {
    let width = width.max(80.0);
    match block {
        ResultBlockKind::Gap(h) => {
            ui.add_space(*h);
        }
        ResultBlockKind::SectionTitle { text } => {
            let job = simple_wrapped_job(text, font_semi(TEXT_CARD), p.text, width);
            let galley = ui.fonts(|f| f.layout_job(job));
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, height),
                Sense::hover(),
            );
            ui.painter().galley(
                egui::pos2(rect.left(), rect.top() + 4.0),
                galley,
                p.text,
            );
        }
        ResultBlockKind::Text {
            text,
            font,
            color,
            ..
        } => {
            let job = simple_wrapped_job(text, font.clone(), *color, width);
            let galley = ui.fonts(|f| f.layout_job(job));
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, height),
                Sense::hover(),
            );
            ui.painter().galley(rect.left_top(), galley, *color);
        }
        ResultBlockKind::Row {
            title,
            statuses,
            detail,
        } => {
            let top_job = result_row_top_job(title, statuses, width, p);
            let top_galley = ui.fonts(|f| f.layout_job(top_job));
            let detail_galley = if detail.is_empty() {
                None
            } else {
                let job = simple_wrapped_job(
                    detail,
                    font_reg(TEXT_MUTED),
                    p.text_secondary,
                    width,
                );
                Some(ui.fonts(|f| f.layout_job(job)))
            };
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, height),
                Sense::hover(),
            );
            let mut y = rect.top();
            let top_h = top_galley.size().y;
            ui.painter()
                .galley(egui::pos2(rect.left(), y), top_galley, p.text);
            y += top_h;
            if let Some(galley) = detail_galley {
                y += 2.0;
                let detail_h = galley.size().y;
                ui.painter().galley(
                    egui::pos2(rect.left(), y),
                    galley,
                    p.text_secondary,
                );
                y += detail_h;
            }
            y += 4.0;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(rect.left(), y),
                    egui::vec2(width, 1.0),
                ),
                Rounding::ZERO,
                p.border,
            );
        }
    }
}

/// Which zapret test(s) to run: both in sequence or one of them alone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TestMode {
    All,
    Standard,
    Dpi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TestSuite {
    Http,
    Dpi,
}

/// Phase of a module/integrity/list operation shown in the bottom bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ModulePhase {
    CheckUpdate,
    Download,
    Verify,
    Install,
    Restart,
    Rollback,
    Remove,
    Integrity,
    Extract,
    HashFiles,
}

/// What the bottom progress bar is currently doing. The value itself is kept
/// in `App::progress`; the stage only supplies the human-readable label.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProgressStage {
    PreparingTest,
    Test {
        suite: TestSuite,
        done: u32,
        total: u32,
    },
    Update(core::UpdatePhase),
    Dpi,
    TgClient(ModulePhase),
    DpiModule(ModulePhase),
    Integrity(ModulePhase),
    ListUpdate {
        hosts: bool,
        phase: ModulePhase,
    },
    ManagerUpdate(ModulePhase),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpKind {
    Manual,
    Install,
    StopBypass,
    Diagnostics,
    Update,
    Menu,
}

#[derive(Clone)]
enum ModalCmd {
    Close,
    ClearHistory,
    RunAfterStopService(String),
    SwitchService(String),
    ApplyUpdate(String),
    ReinstallZapret,
    DownloadZapret,
    RollbackUpdate(PathBuf),
    DiagAnswer(bool),
    ApplyHosts(String),
    AppendHosts(String),
    ManualHosts(String),
    DownloadIpset,
    ClearResults,
    CloseToTray,
    ExitApp,
    ResetSettings,
    DeleteAppData,
    HideEnableEmbedded,
    HideEnableRepo,
    CancelHideEnable,
    ExcludeIntegrityFile(String),
    ExcludeIntegrityFolder(String),
    DpiRemoveConfirm,
    DpiClearReportsConfirm,
    DpiDeleteBackupConfirm(PathBuf),
    TgProxyDeleteBackupConfirm(PathBuf),
    DpiShowModuleFile,
    DpiLaunchModule,
    TgProxyShowModuleFile,
    TgProxyLaunchModule,
    ManagerDownloadApply,
    ManagerApplyNow,
    ManagerRestore(PathBuf),
    TgProxyDownloadConfirm,
    TgProxyReinstallConfirm,
    TgProxyUpdateConfirm,
    TgProxyRemoveConfirm,
    TgProxyImportConfig(PathBuf),
    TgProxyStopExternalConfirm,
    /// Save all edited lists, then switch to the target tab.
    SaveListsAndLeave(Tab),
    /// Save all edited lists, then close the app.
    SaveListsAndExit,
    /// Confirmed leaving the Lists tab without saving; carries the target tab.
    LeaveLists(Tab),
    /// Confirmed closing the app without saving unsaved list edits.
    ExitDiscardLists,
    /// Confirmed discarding unsaved edits of one list card.
    DiscardListEdits(usize),
}

/// Mirrors the WPF update badge state machine (`SetUpdateBadge`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum UpdateState {
    Disabled,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Waiting,
    Error,
}

struct Modal {
    title: String,
    body: String,
    cmds: Vec<(String, ModalCmd)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ManagerUpdateState {
    Disabled,
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Error,
    Installing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Success,
    Warning,
    Error,
}

/// One entry of the notification history (top-left bell). Persisted so the
/// history survives restarts and is only cleared by the user.
struct Notice {
    time: String,
    text: String,
    kind: NoticeKind,
    unread: bool,
}

#[derive(Clone)]
struct ToastItem {
    kind: NoticeKind,
    text: String,
}

fn notice_priority(kind: NoticeKind) -> u8 {
    match kind {
        NoticeKind::Error => 3,
        NoticeKind::Warning => 2,
        NoticeKind::Success | NoticeKind::Info => 1,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogKind {
    App,
    Raw,
    Test,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogTarget {
    App,
    Zapret,
    Tg,
    Dpi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogDest {
    App,
    Zapret,
    Tg,
    Dpi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogLegendKind {
    App,
    Zapret,
    TgProxy,
    Dpi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogCardKind {
    App,
    Zapret,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPart {
    Zapret,
    App,
}

#[derive(Clone)]
struct DpiReportHeader {
    started: String,
    duration_s: f32,
    engine: String,
    tests: String,
    report_path: Option<PathBuf>,
}

#[derive(Clone)]
struct LogEntry {
    ts: String,
    tag: String,
    kind: LogKind,
    text: String,
}

impl LogEntry {
    fn plain_line(&self) -> String {
        format!("{} [{}] {}", self.ts, self.tag, self.text)
    }

    fn from_plain(line: &str) -> Option<Self> {
        let line = line.trim_start_matches('\u{feff}');
        if line.len() < 22 {
            return None;
        }
        let ts = line.get(..19)?.to_string();
        let rest = line.get(20..)?;
        let rest = rest.strip_prefix('[')?;
        let (tag, text) = rest.split_once("] ")?;
        let tag = tag.trim().to_string();
        if tag.is_empty() {
            return None;
        }
        let kind = match tag.as_str() {
            "BAT" => LogKind::Raw,
            "PS" => LogKind::Test,
            _ => LogKind::App,
        };
        Some(LogEntry {
            ts,
            tag,
            kind,
            text: text.to_string(),
        })
    }

    /// Parses a line of the official Flowseal client log
    /// (`YYYY-MM-DD HH:MM:SS  LEVEL  logger  message`). Unrecognized lines
    /// become raw entries shown only in the "All output" mode.
    fn from_proxy_line(line: &str) -> LogEntry {
        let clean = sanitize_log_line(line);
        let trimmed = clean.trim_start_matches('\u{feff}');
        if trimmed.len() >= 21 {
            if let (Some(ts), Some(rest)) = (trimmed.get(..19), trimmed.get(20..)) {
                let rest = rest.trim_start();
                if let Some(pos) = rest.find(char::is_whitespace) {
                    let level = rest[..pos].to_ascii_uppercase();
                    let remainder = rest[pos..].trim_start();
                    let tag = match level.as_str() {
                        "INFO" => Some("INFO"),
                        "WARN" | "WARNING" => Some("WARN"),
                        "ERROR" | "CRITICAL" => Some("ERROR"),
                        "DEBUG" => Some("DEBUG"),
                        _ => None,
                    };
                    if let Some(tag) = tag {
                        return LogEntry {
                            ts: ts.to_string(),
                            tag: tag.to_string(),
                            kind: LogKind::App,
                            text: remainder.to_string(),
                        };
                    }
                }
            }
        }
        LogEntry {
            ts: String::new(),
            tag: "proxy".into(),
            kind: LogKind::Raw,
            text: clean,
        }
    }
}

fn is_tgproxy_log_line(line: &str) -> bool {
    line.contains("tg-ws-proxy")
        || line.contains("TgWsProxy")
        || line.contains("Telegram proxy")
        || line.contains("Telegram-прокси")
        || line.contains("Native Telegram proxy")
}

/// Native engine line emitted when a client fails the obfuscated2 handshake.
/// This usually means Telegram still uses an old secret or port.
fn is_native_bad_handshake_line(line: &str) -> bool {
    line.contains("[native]") && line.contains("bad client handshake")
}

fn is_dpi_log_line(line: &str) -> bool {
    line.starts_with("[DPI]")
        || line.contains("DPI Detector")
        || line.contains("DPI detector")
        || line.contains("DPI-детектор")
}

fn is_zapret_info_line(text: &str) -> bool {
    [
        "File check",
        "Background file check",
        "Background file integrity",
        "integrity exclusion",
        "Excluded from integrity",
        "Could not replace active fakes",
        "Active fakes unchanged",
        "Reinstall staged",
        "Update staged",
        "reinstall prepare failed",
        "update prepare failed",
        "Could not start the update helper",
        "Stopping the bypass before the folder switch",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Legacy app.log used to mix app, zapret, Telegram and DPI events. On startup
/// only entries that clearly belong to the application journal are restored,
/// so the split journals stay strict after upgrading.
fn plain_app_entry_allowed(entry: &LogEntry) -> bool {
    if entry.kind != LogKind::App {
        return false;
    }
    if !matches!(entry.tag.as_str(), "INFO" | "ERROR" | "WARN" | "UI") {
        return false;
    }
    let line = format!("[{}] {}", entry.tag, entry.text);
    if line.starts_with("[TG]")
        || line.starts_with("[DPI]")
        || is_tgproxy_log_line(&line)
        || is_dpi_log_line(&line)
        || is_zapret_info_line(&entry.text)
    {
        return false;
    }
    true
}

fn sanitize_log_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' {
            continue;
        }
        if c == '\t' {
            out.push_str("    ");
            continue;
        }
        if c.is_control() {
            continue;
        }
        out.push(c);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_log_separator(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 6 && t.chars().all(|c| matches!(c, '=' | '-' | '_' | '*' | '#'))
}

fn log_app_tag(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (tag, msg) = rest.split_once("] ")?;
    let normalized = match tag {
        "INFO" | "ERROR" | "WARN" | "WARNING" | "UI" | "TEST" | "AUTO" | "UPDATE"
        | "HIDE" | "DONE" => Some(match tag {
            "WARNING" => "WARN",
            other => other,
        }),
        _ => None,
    }?;
    Some((normalized, msg.trim_start()))
}

fn test_progress_line(line: &str) -> Option<(u32, u32, String)> {
    let rest = line.trim().strip_prefix('[')?;
    let (inside, after) = rest.split_once("] ")?;
    let (n, m) = inside.split_once('/')?;
    let n: u32 = n.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    Some((n, m, after.trim().to_string()))
}

fn classify_log_line(line: &str, testing: bool) -> (LogKind, String, String) {
    if let Some((tag, msg)) = log_app_tag(line) {
        return (LogKind::App, tag.to_string(), msg.to_string());
    }
    let test_raw = testing
        || line.starts_with("ZAPRET CONFIG TESTS")
        || line.starts_with("=== ")
        || line.starts_with("Available configs")
        || test_progress_line(line).is_some()
        || line.contains(" : HTTP OK:")
        || line.contains(" : OK:")
        || line.starts_with("Best strategy:");
    if test_raw {
        (LogKind::Test, "PS".to_string(), line.to_string())
    } else {
        (LogKind::Raw, "BAT".to_string(), line.to_string())
    }
}

fn log_line_is_error(s: &str) -> bool {
    s.contains("[ERROR]")
        || s.contains("ERROR")
        || s.contains("FAIL")
        || s.contains("LIKELY_BLOCKED")
        || s.contains("Traceback")
}

fn log_line_is_warning(s: &str) -> bool {
    s.contains("[WARN") || s.contains("WARNING") || s.contains("WARN")
}

fn notices_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("notifications-rust.txt")
}

fn notice_kind_code(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Info => "i",
        NoticeKind::Success => "s",
        NoticeKind::Warning => "w",
        NoticeKind::Error => "e",
    }
}

fn notice_kind_from_code(code: &str) -> NoticeKind {
    match code {
        "s" => NoticeKind::Success,
        "w" => NoticeKind::Warning,
        "e" => NoticeKind::Error,
        _ => NoticeKind::Info,
    }
}

fn escape_notice(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\r', "")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn unescape_notice(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn load_notices() -> Vec<Notice> {
    let text = std::fs::read_to_string(notices_path()).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let time = parts.next().unwrap_or("").to_string();
        let kind = notice_kind_from_code(parts.next().unwrap_or("i"));
        let body = unescape_notice(parts.next().unwrap_or(""));
        if time.is_empty() && body.is_empty() {
            continue;
        }
        out.push(Notice {
            time,
            text: body,
            kind,
            unread: false,
        });
        if out.len() >= 300 {
            break;
        }
    }
    out
}

#[derive(Clone, Copy)]
enum DiagAskKind {
    Cache,
    Conflicts,
}

enum Msg {
    Log(String),
    Progress {
        value: f32,
        stage: ProgressStage,
    },
    ProgressIndeterminate(ProgressStage),
    DiagRaw(String),
    DiagAsk {
        kind: DiagAskKind,
        raw: String,
        reply: Sender<bool>,
    },
    Status(core::Status),
    OpDone {
        label: String,
        code: i32,
        kind: OpKind,
    },
    TestBegin {
        mode: TestMode,
        auto: bool,
    },
    TestDone {
        mode: TestMode,
        auto: bool,
        auto_as_service: bool,
        cancelled: bool,
        scores: Vec<core::Score>,
        restored: bool,
    },
    UpdateCheck {
        local: String,
        remote: Option<String>,
        interactive: bool,
        github_offline: bool,
    },
    UpdateProgress {
        value: f32,
        stage: core::UpdatePhase,
        auto: bool,
    },
    UpdatePrepared {
        plan: update::Plan,
        auto: bool,
    },
    UpdatePrepareFailed {
        error: String,
        auto: bool,
    },
    AutoUpdateStaged {
        version: String,
    },
    AutoUpdateCancelled,
    ManagerChecked {
        result: Result<update::ManagerRelease, String>,
        manual: bool,
    },
    ManagerProgress(Option<f32>),
    ManagerDownloaded {
        result: Result<update::ManagerRelease, String>,
    },
    GithubOffline,
    ListsStatus {
        ipset: core::ListStatus,
        hosts: core::ListStatus,
        github_offline: bool,
    },
    ListDone {
        hosts: bool,
        outcome: core::ListOutcome,
    },
    HostsFetched {
        content: Result<String, core::NetError>,
    },
    FileCheck(Result<core::FileCheck, core::NetError>),
    AutoFileCheck(Result<core::FileCheck, core::NetError>),
    Strategies(Vec<String>),
    HideFilesChecked {
        result: Result<core::HideFiles, String>,
    },
    HideToggleDone {
        enable: bool,
        source: String,
        ok: bool,
        error: String,
        warning: Option<String>,
    },
    TgProxyInstallDone {
        result: Result<tgproxy::InstallOutcome, String>,
        auto: bool,
    },
    TgProxyChecked {
        result: Result<tgproxy::ReleaseInfo, String>,
        manual: bool,
    },
    TgProxyActionDone {
        action: TgProxyAction,
        result: Result<(), String>,
    },
    TgProxyRollbackDone(Result<tgproxy::RollbackOutcome, String>),
    TgProxyRemoveDone(Result<(), String>),
    TgProxyIntegrityDone(Result<tgproxy::IntegrityReport, String>),
    TgProxyAutoIntegrity(tgproxy::IntegrityReport),
    TgProxyLogLine(String),
    TgProxySwitchDone {
        target: String,
        was_running: bool,
        result: Result<(), String>,
    },
    DpiStage(dpi_native::StageCode),
    DpiProgress {
        test: u8,
        done: usize,
        total: usize,
        label: String,
    },
    DpiLine {
        line: String,
        official: bool,
    },
    DpiNativeLine(dpi_native::NativeEvent),
    DpiDone(Result<dpi_native::NativeReport, String>),
    DpiOfficialDone {
        code: i32,
        error: Option<String>,
    },
    DpiAutoUpdate(bool),
    DpiCheckDone {
        result: Result<dpi::ReleaseInfo, String>,
        manual: bool,
    },
    DpiInstallDone {
        result: Result<(String, Option<PathBuf>), String>,
        auto: bool,
    },
    DpiRollbackDone(Result<String, String>),
    DpiRemoveDone(Result<(), String>),
    DpiIntegrityDone(Result<(bool, String, String), String>),
}

enum Action {
    Diagnostics,
    StopBypass,
    CheckUpdates,
    UpdateIpset,
    UpdateHosts,
    FileCheck,
    RunManual(String),
    Install(String),
    TestAll,
    TestStandard,
    TestDpi,
    StopTest,
    OpenResultsFolder,
    OpenLogsFolder,
    OpenZapretFolder,
    ClearResults,
    UpdateHistory,
    ClearLog,
    ClearZapretLog,
    OpenTgProxyLogFolder,
    ClearTgProxyLog,
    ReinstallZapret,
    ResetIntegrityExclusions,
    ResetSettings,
    DeleteAppData,
    CreateShortcut,
    RestoreBackup,
    Navigate(Tab),
    TgProxyDownload,
    TgProxyStart,
    TgProxyStop,
    TgProxyRestart,
    TgProxySave,
    TgProxyApplyAdvanced,
    TgProxyOpenLink,
    TgProxyCopyLink,
    TgProxyOpenReleases,
    TgProxyCheckUpdate,
    TgProxyUpdate,
    TgProxyCheckIntegrity,
    TgProxyRemove,
    TgProxyRegenerateSecret,
    TgProxyImportConfig,
    TgProxyStopExternal,
    TgProxyRepair,
    TgProxyRestore(PathBuf),
    DpiRun,
    DpiStop,
    DpiOpenRepo,
    DpiOpenFolder,
    DpiCheckUpdate,
    DpiInstallLatest,
    DpiRemove,
    DpiClearLog,
    DpiClearResults,
    DpiClearReports,
    DpiSelectHistory(String),
    DpiOpenLastReport,
    DpiOpenModule,
    DpiCheckIntegrity,
    DpiRollback(PathBuf),
    DpiDeleteBackup(PathBuf),
    TgProxyOpenModule,
    TgProxyDeleteBackup(PathBuf),
    ManagerCheck,
    ManagerInstall,
    ManagerRestoreBackup,
    ManagerHistory,
}

#[derive(Clone)]
struct Shared {
    testing: Arc<AtomicBool>,
    cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    op_busy: Arc<AtomicBool>,
    auto_enabled: Arc<AtomicBool>,
    auto_secs: Arc<AtomicU64>,
    next_run: Arc<Mutex<Instant>>,
    auto_update: Arc<AtomicBool>,
    update_check: Arc<AtomicBool>,
    update_secs: Arc<AtomicU64>,
    next_update: Arc<Mutex<Instant>>,
    update_running: Arc<AtomicBool>,
    // ZapretDeck self-update: schedule and in-flight guard.
    manager_update_check: Arc<AtomicBool>,
    manager_update_secs: Arc<AtomicU64>,
    next_manager_update: Arc<Mutex<Instant>>,
    manager_update_running: Arc<AtomicBool>,
    lists_running: Arc<AtomicBool>,
    next_lists: Arc<Mutex<Instant>>,
    // Time of the last user input, published by the UI loop. The auto update
    // worker needs it while deciding whether the user is idle.
    last_input: Arc<Mutex<Instant>>,
    // True while the Lists tab has unsaved edits, so an automatic update never
    // restarts the app and discards them.
    unsaved_lists: Arc<AtomicBool>,
    // Set when a manual update/rollback supersedes a staged auto update.
    auto_cancel: Arc<AtomicBool>,
    // Guards against the UI and the background worker applying at the same
    // moment.
    apply_claimed: Arc<AtomicBool>,
    // True while the background worker holds a ready auto update.
    auto_staged: Arc<AtomicBool>,
    // Background file-integrity check: setting, in-flight guard and timer.
    integrity_auto: Arc<AtomicBool>,
    integrity_running: Arc<AtomicBool>,
    integrity_secs: Arc<AtomicU64>,
    next_integrity: Arc<Mutex<Instant>>,
    // True while the Overview tab is visible and the window is not minimized/
    // hidden in the tray: enables the cheap periodic status poll.
    status_poll_active: Arc<AtomicBool>,
    // Whether the installed zapret has the official test script (`utils\test
    // zapret.ps1`). Auto-selection only runs when tests are available.
    tests_supported: Arc<AtomicBool>,
    // tg-ws-proxy module: in-flight guard and its own update check timer.
    tgproxy_busy: Arc<AtomicBool>,
    tgproxy_check_running: Arc<AtomicBool>,
    tgproxy_update_check: Arc<AtomicBool>,
    tgproxy_update_secs: Arc<AtomicU64>,
    next_tgproxy_check: Arc<Mutex<Instant>>,
    // DPI Detector official module: independent update schedule and guards.
    dpi_update_check: Arc<AtomicBool>,
    dpi_update_secs: Arc<AtomicU64>,
    next_dpi_check: Arc<Mutex<Instant>>,
    dpi_update_running: Arc<AtomicBool>,
    dpi_op_busy: Arc<AtomicBool>,
}

impl Shared {
    fn new(settings: &core::Settings, tests_supported: bool) -> Shared {
        let hours = settings.auto_select_hours.max(1) as u64;
        let update_hours = settings.update_check_hours.max(1) as u64;
        let auto_secs = hours * 3600;
        let now = Instant::now();
        let update_start_secs = if settings.update_check_on_startup {
            30
        } else {
            update_hours * 3600
        };
        let next_update_at = now + Duration::from_secs(update_start_secs);
        let manager_hours = settings.manager_update_hours.max(1) as u64;
        let manager_updates_enabled = settings.manager_update_mode != "off";
        let next_manager_at = if manager_updates_enabled {
            now + Duration::from_secs(if settings.manager_update_on_startup {
                75
            } else {
                manager_hours * 3600
            })
        } else {
            now + Duration::from_secs(365 * 24 * 3600)
        };
        let tg_hours = settings.tgproxy_update_hours.max(1) as u64;
        let tg_updates_enabled = settings.tgproxy_update_mode != "off";
        let next_tgproxy_at = if tg_updates_enabled {
            now + Duration::from_secs(if settings.tgproxy_update_on_startup {
                45
            } else {
                tg_hours * 3600
            })
        } else {
            now + Duration::from_secs(365 * 24 * 3600)
        };
        let dpi_hours = settings.dpi_update_hours.max(1) as u64;
        let dpi_updates_enabled = settings.dpi_update_mode != "off";
        let next_dpi_at = if dpi_updates_enabled {
            now + Duration::from_secs(if settings.dpi_update_on_startup {
                60
            } else {
                dpi_hours * 3600
            })
        } else {
            now + Duration::from_secs(365 * 24 * 3600)
        };
        let integrity_secs = match settings.integrity_schedule.as_str() {
            "weekly" | "startup_weekly" => 7 * 86_400,
            _ => 86_400,
        };
        let next_integrity_at = if settings.integrity_auto {
            let wait_secs = if settings.integrity_schedule == "startup_weekly" {
                6
            } else {
                match core::integrity_report_age_secs() {
                    Some(age) if age < integrity_secs => integrity_secs - age,
                    _ => 6,
                }
            };
            now + Duration::from_secs(wait_secs)
        } else {
            now + Duration::from_secs(integrity_secs)
        };
        Shared {
            testing: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(Mutex::new(None)),
            op_busy: Arc::new(AtomicBool::new(false)),
            auto_enabled: Arc::new(AtomicBool::new(settings.auto_select)),
            auto_secs: Arc::new(AtomicU64::new(auto_secs)),
            next_run: Arc::new(Mutex::new(Instant::now() + Duration::from_secs(auto_secs))),
            auto_update: Arc::new(AtomicBool::new(settings.auto_update)),
            update_check: Arc::new(AtomicBool::new(settings.update_check)),
            update_secs: Arc::new(AtomicU64::new(update_hours * 3600)),
            next_update: Arc::new(Mutex::new(next_update_at)),
            update_running: Arc::new(AtomicBool::new(false)),
            manager_update_check: Arc::new(AtomicBool::new(manager_updates_enabled)),
            manager_update_secs: Arc::new(AtomicU64::new(manager_hours * 3600)),
            next_manager_update: Arc::new(Mutex::new(next_manager_at)),
            manager_update_running: Arc::new(AtomicBool::new(false)),
            lists_running: Arc::new(AtomicBool::new(false)),
            // Check the lists shortly after startup, then every hour.
            next_lists: Arc::new(Mutex::new(Instant::now())),
            last_input: Arc::new(Mutex::new(Instant::now())),
            unsaved_lists: Arc::new(AtomicBool::new(false)),
            auto_cancel: Arc::new(AtomicBool::new(false)),
            apply_claimed: Arc::new(AtomicBool::new(false)),
            auto_staged: Arc::new(AtomicBool::new(false)),
            integrity_auto: Arc::new(AtomicBool::new(settings.integrity_auto)),
            integrity_running: Arc::new(AtomicBool::new(false)),
            integrity_secs: Arc::new(AtomicU64::new(integrity_secs)),
            next_integrity: Arc::new(Mutex::new(next_integrity_at)),
            status_poll_active: Arc::new(AtomicBool::new(false)),
            tests_supported: Arc::new(AtomicBool::new(tests_supported)),
            tgproxy_busy: Arc::new(AtomicBool::new(false)),
            tgproxy_check_running: Arc::new(AtomicBool::new(false)),
            tgproxy_update_check: Arc::new(AtomicBool::new(tg_updates_enabled)),
            tgproxy_update_secs: Arc::new(AtomicU64::new(tg_hours * 3600)),
            next_tgproxy_check: Arc::new(Mutex::new(next_tgproxy_at)),
            dpi_update_check: Arc::new(AtomicBool::new(dpi_updates_enabled)),
            dpi_update_secs: Arc::new(AtomicU64::new(dpi_hours * 3600)),
            next_dpi_check: Arc::new(Mutex::new(next_dpi_at)),
            dpi_update_running: Arc::new(AtomicBool::new(false)),
            dpi_op_busy: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn send_tg_progress(tx: &UiSender, token: &'static str, frac: Option<f32>) {
    let msg = match token {
        "check" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::CheckUpdate)),
        "download" => match frac {
            Some(f) => Msg::Progress {
                value: 0.05 + 0.75 * f.clamp(0.0, 1.0),
                stage: ProgressStage::TgClient(ModulePhase::Download),
            },
            None => {
                Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Download))
            }
        },
        "verify" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Verify)),
        "install" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Install)),
        "restart" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Restart)),
        "rollback" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Rollback)),
        "remove" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Remove)),
        "integrity" => Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Integrity)),
        _ => return,
    };
    let _ = tx.send(msg);
}

fn send_dpi_progress(tx: &UiSender, token: &'static str, frac: Option<f32>) {
    let msg = match token {
        "check" => {
            Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::CheckUpdate))
        }
        "download" => match frac {
            Some(f) => Msg::Progress {
                value: 0.05 + 0.80 * f.clamp(0.0, 1.0),
                stage: ProgressStage::DpiModule(ModulePhase::Download),
            },
            None => {
                Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Download))
            }
        },
        "verify" => Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Verify)),
        "install" => Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Install)),
        "rollback" => {
            Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Rollback))
        }
        "remove" => Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Remove)),
        "integrity" => {
            Msg::ProgressIndeterminate(ProgressStage::DpiModule(ModulePhase::Integrity))
        }
        _ => return,
    };
    let _ = tx.send(msg);
}

fn send_integrity_progress(tx: &UiSender, token: &'static str, frac: Option<f32>) {
    let msg = match token {
        "download" => match frac {
            Some(f) => Msg::Progress {
                value: 0.05 + 0.50 * f.clamp(0.0, 1.0),
                stage: ProgressStage::Integrity(ModulePhase::Download),
            },
            None => Msg::ProgressIndeterminate(ProgressStage::Integrity(ModulePhase::Download)),
        },
        "extract" => Msg::ProgressIndeterminate(ProgressStage::Integrity(ModulePhase::Extract)),
        "hash" => match frac {
            Some(f) => Msg::Progress {
                value: 0.60 + 0.35 * f.clamp(0.0, 1.0),
                stage: ProgressStage::Integrity(ModulePhase::HashFiles),
            },
            None => {
                Msg::ProgressIndeterminate(ProgressStage::Integrity(ModulePhase::HashFiles))
            }
        },
        _ => return,
    };
    let _ = tx.send(msg);
}

fn send_list_progress(tx: &UiSender, hosts: bool, frac: Option<f32>) {
    let stage = ProgressStage::ListUpdate {
        hosts,
        phase: ModulePhase::Download,
    };
    let msg = match frac {
        Some(f) => Msg::Progress {
            value: 0.05 + 0.90 * f.clamp(0.0, 1.0),
            stage,
        },
        None => Msg::ProgressIndeterminate(stage),
    };
    let _ = tx.send(msg);
}

fn status_same(a: &core::Status, b: &core::Status) -> bool {
    a.strategy == b.strategy
        && a.winws == b.winws
        && a.winws_exe == b.winws_exe
        && a.service == b.service
        && a.driver == b.driver
        && a.ipset == b.ipset
        && a.game_mode == b.game_mode
        && a.gf_tcp == b.gf_tcp
        && a.gf_udp == b.gf_udp
        && a.youtube_ws == b.youtube_ws
}

/// State of one user-list editor card on the Lists tab.
#[derive(Clone)]
struct ListEditState {
    kind: lists::ListKind,
    text: String,
    /// Text as last loaded from or saved to disk; `text != saved_text` means
    /// there are unsaved edits.
    saved_text: String,
    /// Content fingerprint of the file on disk at the last load/save.
    disk_sig: u64,
    existed: bool,
    /// The file changed on disk while local edits were unsaved.
    conflict: bool,
    /// The file exists but could not be read; saving is blocked until reload.
    read_failed: bool,
    error: Option<String>,
    /// Shows the restart-bypass prompt right in this card after a save.
    restart_pending: bool,
    /// Whether the list of validation notes under the editor is expanded.
    issues_expanded: bool,
    /// Whether the editor is expanded to the full text height (no inner
    /// scroll). Collapsed editors have a fixed height with the journal-style
    /// scroll band.
    field_expanded: bool,
}

impl ListEditState {
    fn load(lists_dir: &std::path::Path, kind: lists::ListKind) -> ListEditState {
        let path = lists::file_path(lists_dir, kind);
        let disk_sig = lists::disk_fingerprint(&path);
        match lists::read_for_edit(&path) {
            Ok(Some(text)) => ListEditState {
                kind,
                saved_text: text.clone(),
                text,
                disk_sig,
                existed: true,
                conflict: false,
                read_failed: false,
                error: None,
                restart_pending: false,
                issues_expanded: false,
                field_expanded: false,
            },
            Ok(None) => ListEditState {
                kind,
                text: String::new(),
                saved_text: String::new(),
                disk_sig,
                existed: false,
                conflict: false,
                read_failed: false,
                error: None,
                restart_pending: false,
                issues_expanded: false,
                field_expanded: false,
            },
            Err(e) => ListEditState {
                kind,
                text: String::new(),
                saved_text: String::new(),
                disk_sig,
                existed: path.is_file(),
                conflict: false,
                read_failed: true,
                error: Some(e),
                restart_pending: false,
                issues_expanded: false,
                field_expanded: false,
            },
        }
    }

    fn is_dirty(&self) -> bool {
        self.text != self.saved_text
    }
}

pub struct App {
    env: core::Env,
    settings: core::Settings,
    status: core::Status,
    strategies: Vec<String>,
    selected: Option<String>,
    search: String,
    // Set when the Strategies tab is opened so the list scrolls to the
    // selected/running row once; cleared after the list is laid out.
    scroll_strategy_to_selected: bool,
    tab: Tab,

    log: Vec<LogEntry>,
    log_show_raw: bool,
    log_expanded: bool,
    log_legend_open: bool,
    log_gen: u64,
    log_vcache: LogLayoutCache,
    // Separate zapret journal (strategy/service/test/update/file integrity).
    zapret_log: Vec<LogEntry>,
    zapret_log_show_raw: bool,
    zapret_log_expanded: bool,
    zapret_log_legend_open: bool,
    zapret_log_gen: u64,
    zapret_log_vcache: LogLayoutCache,
    // Telegram-proxy manager log (native engine + proxy service events)
    // and the read-only detailed log of the official Flowseal client.
    tg_log: Vec<LogEntry>,
    tg_log_show_raw: bool,
    tg_log_expanded: bool,
    tg_log_legend_open: bool,
    tg_log_gen: u64,
    tg_log_vcache: LogLayoutCache,
    tg_official_log: Vec<LogEntry>,
    tg_official_log_refresh_at: f64,
    tg_official_log_gen: u64,
    tx: UiSender,
    rx: Receiver<Msg>,
    ctx_holder: Arc<Mutex<Option<egui::Context>>>,
    shared: Shared,
    busy: bool,
    busy_kind: BusyKind,
    busy_label: String,
    // Long-running operation progress (tests, updates) for the status bar.
    progress: Option<f32>,
    progress_view: f32,
    progress_stage: Option<ProgressStage>,
    // True while the current stage has no measurable fraction (animated bar).
    progress_indeterminate: bool,
    // When the current busy operation started; the bar appears after a short
    // delay so quick actions do not flicker.
    busy_started: Option<Instant>,
    // Cancellation flag for a cancellable download shown as a bar button.
    progress_cancel: Option<Arc<AtomicBool>>,

    results: Vec<core::Score>,
    best: Option<String>,
    // Parsed reports from `utils\test results`, cached by file metadata.
    results_cache: HashMap<String, (u64, u64, core::TestReport)>,
    test_runs: Vec<core::TestRun>,
    results_scan: ResultsScan,
    // Whether the test log in the strategy finder is expanded (no inner scroll).
    results_expanded: bool,
    // Test-run marks (expanded log) drawn on the outer page scrollbar.
    finder_marks: Vec<FinderMark>,
    results_gen: u64,
    test_files_before: Vec<String>,
    last_tab: Tab,
    // Contextual sidebar navigation: active subsection, pending scroll target,
    // one-frame spy suppression after a programmatic jump, and recorded
    // section anchor positions for the current tab.
    nav_active: &'static str,
    nav_skip_spy: bool,
    nav_anchors: Vec<(&'static str, f32)>,
    // Last rendered page scroll metrics for the active scrollable tab.
    nav_page_offset: f32,
    nav_view_top: f32,
    nav_scrollable: bool,
    nav_pending_offset: Option<f32>,
    // Target section selected in another tab; applied once its anchors are recorded.
    nav_scroll_pending_key: Option<&'static str>,
    // Keeps a just-clicked section highlighted even when the scroll area
    // clamps at its bottom; cleared on manual scroll/click.
    nav_pinned_key: Option<&'static str>,
    // Last opened subsection of each module, restored when returning to it.
    last_tg_section: &'static str,
    last_dpi_section: &'static str,
    // Optional checkbox shown by the generic modal (used by "Clear results"
    // and "Delete app data").
    modal_check: Option<(String, bool)>,
    // Whether the "files will be deleted permanently" warning is shown when
    // that checkbox is unchecked (only meaningful for the recycle dialog).
    modal_check_warn: bool,
    // Set when the app must exit without saving settings (data cleanup).
    no_save_on_exit: bool,
    diag_raw: Option<String>,
    diag_reply: Option<Sender<bool>>,
    last_manual: Option<String>,
    last_install: Option<String>,
    // Whether a Windows service was installed before the current Stop bypass
    // operation (used to word the result notification accurately).
    stop_bypass_had_service: bool,

    modal: Option<Modal>,
    modal_prev_open: bool,
    modal_gen: u64,
    // Content fingerprint of the shown dialog; a different dialog opened while
    // this one is still visible gets a fresh area/scroll state.
    modal_key: u64,
    toast: Option<(String, Instant)>,
    toast_kind: Option<NoticeKind>,
    // Pending toasts ordered by priority (errors > warnings > info/success).
    toast_queue: Vec<ToastItem>,
    remote_new: Option<String>,
    update_state: UpdateState,
    // Staged update waiting for a safe moment (auto) or for the user's
    // confirmed manual install.
    update_prepping: bool,
    pending_plan: Option<update::Plan>,
    pending_auto: bool,
    force_apply_requested: bool,
    auto_progress: Option<f32>,
    // ZapretDeck self-update state (separate from the zapret update flow).
    manager_update_state: ManagerUpdateState,
    manager_remote: Option<update::ManagerRelease>,
    manager_error: Option<String>,
    manager_last_check: Option<String>,
    manager_auto: bool,
    manager_install_after_download: bool,
    manager_notified_version: Option<String>,
    // Last user interaction; auto-update only closes the app when the user is
    // not actively working in it.
    last_user_input: Instant,
    // Throttles on-demand status refreshes (focus/tab switch).
    last_status_refresh: Option<Instant>,
    // One "available" notification per version in a session.
    notified_remote: Option<String>,
    // One "GitHub is unreachable" toast per outage episode: set when the toast
    // is shown, cleared by the next successful GitHub request.
    github_notified: bool,
    // Set by Msg::GithubOffline; lets the following OpDone skip its generic
    // failure dialog because the toast already explained the problem.
    github_offline_pending: bool,

    game_mode: u8,
    gf_tcp: String,
    gf_udp: String,
    ipset_mode: String,
    youtube_ws: String,
    // Capabilities and file/prompt formats of the installed zapret version.
    profile: core::ZapretProfile,
    auto_update: bool,
    start_with_windows: bool,
    is_admin: bool,
    maximized: bool,
    // Set once the user chose to close the app; lets the pending window close
    // request through instead of being turned into hide-to-tray.
    quitting: bool,
    hide_at: Option<Instant>,
    // Backups offered by the "Restore from backup" dialog (one row/button each).
    backup_dialog: Option<Vec<PathBuf>>,
    dpi_restore_selected: Option<PathBuf>,
    tg_restore_selected: Option<PathBuf>,
    // Last saved integrity check result and its structured dialog.
    integrity: Option<core::FileCheck>,
    integrity_error: bool,
    integrity_dialog_open: bool,
    // True while a clean reinstall is being staged (for error wording).
    reinstall_prepping: bool,
    // Pending state of the "Hide WinDivert from anti-cheats" toggle while a
    // repository check or file/driver swap is running.
    hide_pending: Option<bool>,
    // Repository windivert-hide files fetched during a hash mismatch check.
    pending_hide_repo: Option<core::HideFiles>,
    // Inline "Active fakes" controls in the overview tab.
    fakes_discord: Option<String>,
    fakes_game: Option<String>,
    icon_tex: Option<egui::TextureHandle>,
    ipset_list: core::ListStatus,
    hosts_list: core::ListStatus,
    list_sig: Option<(u64, u64)>,
    // Set when a download was started because "loaded" had no saved list;
    // the running bypass is restarted once the list lands.
    pending_ipset_restart: bool,
    zapret_ver: String,
    // User lists editor (Lists tab): unsaved edits, external-change state,
    // and whether the restart banner should be shown after a save.
    list_edits: Vec<ListEditState>,
    lists_restart_needed: bool,
    last_lists_poll: Option<Instant>,

    // Optional tg-ws-proxy client (Flowseal): installed module state, process
    // status, integrity, backups, update info and settings form.
    tg_present: bool,
    tg_installed: Option<tgproxy::InstalledInfo>,
    tg_status: tgproxy::ProcessStatus,
    tg_integrity: Option<tgproxy::IntegrityReport>,
    tg_remote: Option<tgproxy::ReleaseInfo>,
    tg_remote_error: Option<String>,
    tg_backups: Vec<tgproxy::BackupInfo>,
    tg_busy_label: Option<String>,
    tg_last_poll: Option<Instant>,
    tg_notified_version: Option<String>,
    tg_config_error: bool,
    // Inline validation errors for the Telegram proxy settings form.
    tg_basic_error: Option<String>,
    tg_advanced_error: Option<String>,
    tg_import_candidate: Option<PathBuf>,
    tg_failed_version: Option<String>,
    tg_advanced_open: bool,
    tg_official_open: bool,
    native_proxy: Option<nativeproxy::NativeProxy>,
    // True while the current native proxy episode has reported a bad client
    // handshake (Telegram uses a different secret/port) and the warning has
    // been shown. Cleared when the link is reopened/copied or the proxy restarts.
    tg_handshake_warned: bool,
    tg_host: String,
    tg_port: String,
    tg_secret: String,
    tg_dc_ip: String,
    tg_cfproxy: bool,
    tg_h2: bool,
    tg_user_enabled: bool,
    tg_user_domains: String,
    tg_worker_enabled: bool,
    tg_worker_domains: String,
    tg_buf_kb: String,
    tg_pool_size: String,
    tg_log_max_mb: String,
    tg_force_test_dc: bool,
    tg_no_secure: bool,
    tg_verbose: bool,

    // DPI Detector (Runnin4ik/dpi-detector): native engine and official module.
    dpi_present: bool,
    dpi_installed: Option<dpi::InstalledInfo>,
    dpi_remote: Option<dpi::ReleaseInfo>,
    dpi_remote_error: Option<String>,
    dpi_backups: Vec<dpi::BackupInfo>,
    dpi_integrity: Option<dpi::IntegrityInfo>,
    dpi_busy: bool,
    dpi_busy_label: Option<String>,
    dpi_last_poll: Option<Instant>,
    dpi_running: bool,
    dpi_cancel: Arc<AtomicBool>,
    dpi_child_pid: Arc<AtomicU32>,
    dpi_log: Vec<String>,
    dpi_log_gen: u64,
    dpi_official_log_gen: u64,
    dpi_log_vcache: LogLayoutCache,
    dpi_report: Option<dpi_native::NativeReport>,
    dpi_result_gen: u64,
    dpi_results_cache: ResultBlocksCache,
    dpi_stage: String,
    dpi_progress: Option<(usize, usize, String)>,
    dpi_official_code: Option<i32>,
    dpi_connect_timeout_edit: String,
    dpi_read_timeout_edit: String,
    dpi_proxy_edit: String,
    dpi_settings_error: Option<String>,
    dpi_run_tests: Vec<u8>,
    dpi_total_weight: f32,
    dpi_completed_weight: f32,
    dpi_current_test: Option<u8>,
    dpi_local_frac: f32,
    dpi_started_at: Option<Instant>,
    dpi_tg_dl_frac: f32,
    dpi_tg_ul_frac: f32,
    dpi_auto_ui_busy: bool,
    dpi_domains_open: bool,
    dpi_notified_version: Option<String>,
    dpi_official_open: bool,
    dpi_advanced_open: bool,
    dpi_concurrency_edit: u32,
    dpi_official_log: Vec<String>,
    dpi_log_expanded: bool,
    dpi_log_legend_open: bool,
    dpi_official_report: Option<dpi_report::OfficialReport>,
    dpi_history: Vec<dpi_report::HistoryEntry>,
    dpi_selected_history: Option<String>,
    dpi_selected_native_history: Option<String>,
    dpi_selected_official_history: Option<String>,
    dpi_history_filter: String,
    dpi_legend_open: bool,
    dpi_results_expanded: bool,
    dpi_reports_count: usize,
    dpi_reports_bytes: u64,
    dpi_report_header: Option<DpiReportHeader>,
    dpi_run_started_text: String,
    dpi_run_tests_text: String,
    dpi_run_report_path: Option<PathBuf>,

    // Persisted notification history (top-left bell).
    notices: Vec<Notice>,
    notif_open: bool,
    // Built-in offline help window (top bar "?" or F1).
    help_open: bool,
    help_query: String,
    help_selected: usize,
    // Theme/lang key of the last DWM title-bar styling applied to the native
    // help viewport (None while the help window is closed).
    help_chrome_key: Option<String>,
    window_focused: bool,
    window_rounded: bool,

    // Port fields are kept as editable strings so typing is not wiped by the
    // per-frame redraw (like the WPF TextBoxes, which are loaded once).
    gf_tcp_min: String,
    gf_tcp_max: String,
    gf_udp_min: String,
    gf_udp_max: String,
}

pub fn run(env: core::Env, settings: core::Settings, background: bool) -> eframe::Result<()> {
    const MIN_W: f32 = 1024.0;
    const MIN_H: f32 = 800.0;
    let size = [settings.window_w.max(MIN_W), settings.window_h.max(MIN_H)];
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size([MIN_W, MIN_H])
        .with_decorations(false)
        .with_resizable(true)
        .with_title(core::WINDOW_TITLE);
    if let Some((w, h, rgba)) = decode_icon() {
        viewport = viewport.with_icon(egui::viewport::IconData {
            rgba,
            width: w as u32,
            height: h as u32,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        core::WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            setup_fonts(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx, &settings.theme);
            cc.egui_ctx
                .set_zoom_factor(settings.ui_scale.clamp(100, 150) as f32 / 100.0);
            Ok(Box::new(App::new(env, settings, background)))
        }),
    )
}

/// Builds the tray tooltip from a status snapshot. Kept free-standing so the
/// background status poller can refresh it even while the eframe window is
/// hidden and its update loop is paused.
fn tray_tip(valid: bool, st: &core::Status, ru: bool, fallback: Option<&str>) -> String {
    let l = |ru_s: &'static str, en: &'static str| if ru { ru_s } else { en };
    if !valid {
        return format!(
            "ZapretDeck\n{}",
            l("Файлы zapret не найдены", "zapret files not found")
        );
    }
    let (mode, strategy) = if st.service == "running" {
        (
            l("служба Windows", "Windows service"),
            st.strategy.clone().or_else(|| fallback.map(str::to_string)),
        )
    } else if st.winws {
        (
            l("отдельная стратегия", "standalone strategy"),
            st.strategy.clone().or_else(|| fallback.map(str::to_string)),
        )
    } else {
        (l("остановлен", "stopped"), None)
    };
    let mut s = format!("ZapretDeck\n{}: {}", l("Обход", "Bypass"), mode);
    if let Some(name) = strategy {
        s.push_str(&format!("\n{}: {}", l("Стратегия", "Strategy"), name));
    }
    s
}

impl App {
    fn new(env: core::Env, settings: core::Settings, background: bool) -> App {
        let (raw_tx, rx) = mpsc::channel::<Msg>();
        let ctx_holder = Arc::new(Mutex::new(None::<egui::Context>));
        let tx = UiSender::new(raw_tx, ctx_holder.clone());
        // If a previous run was interrupted during a strategy test, restore
        // the user's YouTube WS mode before reading the status.
        core::recover_test_youtube_ws(&env);
        let mut settings = settings;
        tray::set_notifications(settings.tray_notifications);
        let mut hide_state_changed = false;
        if env.valid() {
            match core::hide_state(&env) {
                core::HideState::Hidden if !settings.hide_windivert => {
                    // An interrupted enable/disable: the setting is off, so
                    // put the original WinDivert files back.
                    hide_state_changed = true;
                    if core::disable_hidden_driver(&env).is_ok() {
                        core::clear_hide_backup(&env);
                    } else {
                        settings.hide_windivert = true;
                        settings.save();
                    }
                }
                core::HideState::Normal if settings.hide_windivert => {
                    // The toggle is on but the files are official (for example
                    // after an external zapret replacement). Re-apply silently;
                    // if that is impossible, turn the toggle off and warn.
                    hide_state_changed = true;
                    if core::reapply_hide_after_update(&env, &settings.hide_windivert_source).is_err() {
                        settings.hide_windivert = false;
                        settings.save();
                        let text = if settings.lang == "ru" {
                            "Скрытие WinDivert от античитов не восстановлено: файлы скрытия несовместимы или недоступны. Тумблер скрытия выключен, обход оставлен на официальных файлах."
                        } else {
                            "WinDivert hiding was not restored: the hide files are incompatible or unavailable. The hiding toggle was turned off and the bypass was left on the official files."
                        };
                        core::set_pending_notice(text);
                    }
                }
                _ => {}
            }
        }
        let saved_integrity = if hide_state_changed {
            core::clear_saved_integrity();
            None
        } else {
            core::FileCheck::load()
        };
        let status = core::read_status(&env);
        let strategies = env.strategies();
        let zapret_ver = core::local_version(&env);
        let profile = core::ZapretProfile::detect(&env);
        let shared = Shared::new(&settings, profile.has_tests);
        // App-level settings are the source of truth for the toggles; the
        // zapret utils flag is only a mirror kept in sync below.
        let auto_update_setting = settings.auto_update;
        let manager_updates_off = settings.manager_update_mode == "off";
        let env_valid_at_startup = env.valid();
        let (gf_tcp_min, gf_tcp_max) = split_range(&status.gf_tcp);
        let (gf_udp_min, gf_udp_max) = split_range(&status.gf_udp);
        let fmt_timeout = |v: f32| {
            let s = format!("{:.1}", v);
            if settings.lang == "ru" {
                s.replace('.', ",")
            } else {
                s
            }
        };
        let dpi_connect_timeout_edit = fmt_timeout(settings.dpi_connect_timeout);
        let dpi_read_timeout_edit = fmt_timeout(settings.dpi_read_timeout);
        let dpi_proxy_edit = settings.dpi_proxy.clone();
        let dpi_domains_open = !settings.dpi_domains.trim().is_empty();
        let dpi_concurrency_edit = settings.dpi_concurrency.clamp(1, 100);
        let list_edits = lists::ListKind::ALL
            .iter()
            .map(|&kind| ListEditState::load(&env.lists(), kind))
            .collect();
        // Prefer the strategy that is actually running (manual or service) over
        // the first file in the list, so the Strategies page matches Overview.
        let initial_selected = match_running_strategy(&strategies, status.strategy.as_deref())
            .or_else(|| strategies.first().cloned());

        let mut app = App {
            game_mode: status.game_mode,
            gf_tcp: status.gf_tcp.clone(),
            gf_udp: status.gf_udp.clone(),
            ipset_mode: status.ipset.clone(),
            youtube_ws: status.youtube_ws.clone(),
            profile,
            auto_update: auto_update_setting,
            start_with_windows: core::is_start_with_windows(),
            is_admin: core::is_admin(),
            selected: initial_selected,
            scroll_strategy_to_selected: false,
            env,
            settings,
            status,
            strategies,
            search: String::new(),
            tab: Tab::Overview,
            log: Vec::new(),
            log_show_raw: false,
            log_expanded: false,
            log_legend_open: false,
            log_gen: 0,
            log_vcache: LogLayoutCache::default(),
            zapret_log: Vec::new(),
            zapret_log_show_raw: false,
            zapret_log_expanded: false,
            zapret_log_legend_open: false,
            zapret_log_gen: 0,
            zapret_log_vcache: LogLayoutCache::default(),
            tg_log_show_raw: false,
            tg_log_expanded: false,
            tg_log_legend_open: false,
            tg_log_gen: 0,
            tg_log_vcache: LogLayoutCache::default(),
            tg_log: Vec::new(),
            tg_official_log: Vec::new(),
            tg_official_log_refresh_at: 0.0,
            tg_official_log_gen: 0,
            tx: tx.clone(),
            rx,
            ctx_holder: ctx_holder.clone(),
            shared,
            busy: false,
            busy_kind: BusyKind::Idle,
            busy_label: String::new(),
            progress: None,
            progress_view: 0.0,
            progress_stage: None,
            progress_indeterminate: false,
            busy_started: None,
            progress_cancel: None,
            results: Vec::new(),
            best: None,
            results_cache: HashMap::new(),
            test_runs: Vec::new(),
            results_scan: ResultsScan::Missing,
            results_expanded: false,
            finder_marks: Vec::new(),
            results_gen: 0,
            test_files_before: Vec::new(),
            last_tab: Tab::Overview,
            nav_active: "overview_status",
            nav_skip_spy: false,
            nav_anchors: Vec::new(),
            nav_page_offset: 0.0,
            nav_view_top: 0.0,
            nav_scrollable: false,
            nav_pending_offset: None,
            nav_scroll_pending_key: None,
            nav_pinned_key: None,
            last_tg_section: "tgproxy_connection",
            last_dpi_section: "dpi_run",
            modal_check: None,
            modal_check_warn: false,
            no_save_on_exit: false,
            diag_raw: None,
            diag_reply: None,
            last_manual: None,
            last_install: None,
            stop_bypass_had_service: false,
            modal: None,
            modal_prev_open: false,
            modal_gen: 0,
            modal_key: 0,
            toast: None,
            toast_kind: None,
            toast_queue: Vec::new(),
            remote_new: None,
            update_state: UpdateState::Disabled,
            update_prepping: false,
            pending_plan: None,
            pending_auto: false,
            force_apply_requested: false,
            auto_progress: None,
            manager_update_state: if manager_updates_off {
                ManagerUpdateState::Disabled
            } else {
                ManagerUpdateState::Idle
            },
            manager_remote: None,
            manager_error: None,
            manager_last_check: None,
            manager_auto: false,
            manager_install_after_download: false,
            manager_notified_version: None,
            last_user_input: Instant::now(),
            last_status_refresh: None,
            notified_remote: None,
            github_notified: false,
            github_offline_pending: false,
            maximized: false,
            quitting: false,
            hide_at: if background {
                Some(Instant::now() + Duration::from_millis(1200))
            } else {
                None
            },
            fakes_discord: None,
            fakes_game: None,
            backup_dialog: None,
            dpi_restore_selected: None,
            tg_restore_selected: None,
            integrity: saved_integrity,
            integrity_error: false,
            integrity_dialog_open: false,
            reinstall_prepping: false,
            hide_pending: None,
            pending_hide_repo: None,
            icon_tex: None,
            ipset_list: if env_valid_at_startup {
                core::ListStatus::Checking
            } else {
                core::ListStatus::Unknown
            },
            hosts_list: if env_valid_at_startup {
                core::ListStatus::Checking
            } else {
                core::ListStatus::Unknown
            },
            list_sig: None,
            pending_ipset_restart: false,
            zapret_ver,
            list_edits,
            lists_restart_needed: false,
            last_lists_poll: None,
            tg_present: false,
            tg_installed: None,
            tg_status: tgproxy::ProcessStatus::Stopped,
            tg_integrity: None,
            tg_remote: None,
            tg_remote_error: None,
            tg_backups: Vec::new(),
            tg_busy_label: None,
            tg_last_poll: None,
            tg_notified_version: None,
            tg_config_error: false,
            tg_basic_error: None,
            tg_advanced_error: None,
            tg_import_candidate: None,
            tg_failed_version: None,
            tg_advanced_open: false,
            tg_official_open: false,
            native_proxy: None,
            tg_handshake_warned: false,
            tg_host: String::new(),
            tg_port: String::new(),
            tg_secret: String::new(),
            tg_dc_ip: String::new(),
            tg_cfproxy: true,
            tg_h2: true,
            tg_user_enabled: false,
            tg_user_domains: String::new(),
            tg_worker_enabled: false,
            tg_worker_domains: String::new(),
            tg_buf_kb: String::new(),
            tg_pool_size: String::new(),
            tg_log_max_mb: String::new(),
            tg_force_test_dc: false,
            tg_no_secure: false,
            tg_verbose: false,
            dpi_present: false,
            dpi_installed: None,
            dpi_remote: None,
            dpi_remote_error: None,
            dpi_backups: Vec::new(),
            dpi_integrity: None,
            dpi_busy: false,
            dpi_busy_label: None,
            dpi_last_poll: None,
            dpi_running: false,
            dpi_cancel: Arc::new(AtomicBool::new(false)),
            dpi_child_pid: Arc::new(AtomicU32::new(0)),
            dpi_log: Vec::new(),
            dpi_log_gen: 0,
            dpi_official_log_gen: 0,
            dpi_log_vcache: LogLayoutCache::default(),
            dpi_report: None,
            dpi_result_gen: 0,
            dpi_results_cache: ResultBlocksCache::default(),
            dpi_stage: String::new(),
            dpi_progress: None,
            dpi_official_code: None,
            dpi_connect_timeout_edit,
            dpi_read_timeout_edit,
            dpi_proxy_edit,
            dpi_settings_error: None,
            dpi_run_tests: Vec::new(),
            dpi_total_weight: 1.0,
            dpi_completed_weight: 0.0,
            dpi_current_test: None,
            dpi_local_frac: 0.0,
            dpi_started_at: None,
            dpi_tg_dl_frac: 0.0,
            dpi_tg_ul_frac: 0.0,
            dpi_auto_ui_busy: false,
            dpi_domains_open,
            dpi_notified_version: None,
            dpi_official_open: false,
            dpi_advanced_open: false,
            dpi_concurrency_edit,
            dpi_official_log: Vec::new(),
            dpi_log_expanded: false,
            dpi_log_legend_open: false,
            dpi_official_report: None,
            dpi_history: Vec::new(),
            dpi_selected_history: None,
            dpi_selected_native_history: None,
            dpi_selected_official_history: None,
            dpi_history_filter: String::new(),
            dpi_legend_open: false,
            dpi_results_expanded: false,
            dpi_reports_count: 0,
            dpi_reports_bytes: 0,
            dpi_report_header: None,
            dpi_run_started_text: String::new(),
            dpi_run_tests_text: String::new(),
            dpi_run_report_path: None,
            notices: load_notices(),
            notif_open: false,
            help_open: false,
            help_query: String::new(),
            help_selected: 0,
            help_chrome_key: None,
            window_focused: !background,
            window_rounded: false,
            gf_tcp_min,
            gf_tcp_max,
            gf_udp_min,
            gf_udp_max,
        };

        app.tgproxy_reload_all();
        app.dpi_reload_all();
        app.dpi_autoclean_storage();
        app.dpi_select_latest_history();
        let dpi_log_limit = app.settings.dpi_log_display_lines.clamp(100, 4000) as usize;
        app.dpi_log = core::read_dpi_log_tail(dpi_log_limit);
        app.dpi_official_log = core::read_dpi_official_log_tail(dpi_log_limit);
        app.dpi_log_gen = app.dpi_log_gen.wrapping_add(1);
        app.dpi_official_log_gen = app.dpi_official_log_gen.wrapping_add(1);

        // Status is read once here (startup) and again only after actions that
        // can change it (starting a strategy manually/as a service, stopping,
        // list updates). No background polling: it burned CPU in the tray.

        // A completed helper leaves a result file: show it once, record the
        // update in the history and, for auto-updates, start auto-selection.
        if let Some(res) = update::take_result() {
            app.handle_update_result(res);
        }
        tray::set_pending_update(false);
        update::cleanup_stages(&app.env);
        // Self-update handshake: clean stale helper files, signal the helper
        // that this instance started, then report the update/rollback once.
        update::cleanup_manager_staging();
        update::write_manager_start_marker();
        match update::manager_start_notice() {
            Some(update::ManagerStartNotice::Updated { from }) => {
                let text = app.lv(
                    &format!(
                        "ZapretDeck обновлён до версии v{} (ранее v{}).",
                        core::APP_VERSION, from
                    ),
                    &format!(
                        "ZapretDeck was updated to v{} (previously v{}).",
                        core::APP_VERSION, from
                    ),
                );
                app.push_app_log(&format!("[UPDATE] {text}"));
                app.notify(NoticeKind::Success, text);
            }
            Some(update::ManagerStartNotice::RolledBack { failed }) => {
                let text = app.lv(
                    &format!(
                        "Не удалось запустить версию v{failed}; восстановлена версия v{}.",
                        core::APP_VERSION
                    ),
                    &format!(
                        "Could not start v{failed}; restored version v{}.",
                        core::APP_VERSION
                    ),
                );
                app.push_app_log(&format!("[ERROR] {text}"));
                app.notify(NoticeKind::Warning, text);
            }
            Some(update::ManagerStartNotice::Restored { from }) => {
                let text = app.lv(
                    &format!(
                        "Восстановлена версия ZapretDeck v{} (ранее была v{from}).",
                        core::APP_VERSION
                    ),
                    &format!(
                        "Restored ZapretDeck v{} (previously v{from}).",
                        core::APP_VERSION
                    ),
                );
                app.push_app_log(&format!("[UPDATE] {text}"));
                app.notify(NoticeKind::Success, text);
            }
            None => {}
        }
        if app.env.valid() && app.profile.has_active_fakes {
            core::ensure_fake_defaults(&app.env);
            app.sync_fakes_selection();
        }
        // The folder may have a new name after the swap; refresh autostart.
        // A legacy "ZapretManager" Run value is treated as enabled and moved
        // to the new "ZapretDeck" value (the old value is removed).
        if app.start_with_windows && !app.settings.start_with_windows {
            app.settings.start_with_windows = true;
            app.save_settings();
        }
        if app.settings.start_with_windows {
            core::set_start_with_windows(true);
        }

        // The scheduler performs the startup check and the periodic ones; it
        // also stages/installs auto updates, which must keep working while the
        // window is hidden in the tray and the egui loop is paused.
        if app.env.valid() {
            core::set_auto_update(&app.env, app.auto_update);
            if app.settings.update_check {
                app.update_state = UpdateState::Checking;
                *app.shared.next_update.lock().unwrap() = Instant::now();
            } else {
                app.update_state = UpdateState::Disabled;
            }
        } else {
            app.show_missing_offer();
        }
        app.refresh_tray_tip();
        app.refresh_results();
        app.log = core::read_app_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .filter(plain_app_entry_allowed)
            .collect();
        app.zapret_log = core::read_zapret_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .collect();
        app.tg_log = core::read_tgproxy_log_tail(1500)
            .into_iter()
            .filter_map(|line| LogEntry::from_plain(&line))
            .collect();
        app.log_gen = app.log_gen.wrapping_add(1);
        app.zapret_log_gen = app.zapret_log_gen.wrapping_add(1);
        app.tg_log_gen = app.tg_log_gen.wrapping_add(1);
        nativeproxy::set_file_logging(app.settings.tgproxy_log_to_file);
        let (tg_line_tx, tg_line_rx) = mpsc::channel::<String>();
        let fwd_tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(line) = tg_line_rx.recv() {
                if fwd_tx.send(Msg::TgProxyLogLine(line)).is_err() {
                    break;
                }
            }
        });
        nativeproxy::set_log_sink(tg_line_tx);
        if let Some(text) = core::take_pending_notice() {
            app.notify(NoticeKind::Warning, text);
        }
        // Restore the native Telegram proxy when it was running before the
        // application was closed. An explicit Stop removes the marker, so a
        // stopped proxy stays stopped.
        if tgproxy::native_was_running() {
            if app.settings.tgproxy_engine == "native" {
                match app.tgproxy_native_start() {
                    Ok(()) => {
                        app.push_tg_log(
                            "[INFO] Native Telegram proxy started automatically after restart.",
                        );
                        let text = app.lv(
                            "Нативный движок Telegram-прокси запущен автоматически.",
                            "The native Telegram proxy engine was started automatically.",
                        );
                        app.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        let msg = app.tgproxy_native_error_text(&e);
                        app.push_tg_log(&format!(
                            "[ERROR] Native Telegram proxy autostart failed: {e}"
                        ));
                        app.notify(NoticeKind::Error, msg);
                    }
                }
            } else {
                tgproxy::mark_native_running(false);
            }
        }

        // Background scheduler: auto strategy selection + update checks. It runs
        // independently of the UI so it keeps working while hidden in the tray.
        start_scheduler(app.env.clone(), tx.clone(), app.shared.clone());

        app
    }

    fn show_missing_offer(&mut self) {
        self.update_state = UpdateState::Disabled;
        self.remote_new = None;
        self.modal = Some(Modal {
            title: self.lv("Файлы zapret не найдены", "zapret files not found"),
            body: self.lv(
                "zapret не найден в этом каталоге. Скачать и установить последнюю версию?",
                "zapret was not found in this folder. Download and install the latest version?",
            ),
            cmds: vec![
                (self.lv("Скачать", "Download"), ModalCmd::DownloadZapret),
                (self.lv("Позже", "Later"), ModalCmd::Close),
            ],
        });
    }

    fn l<'a>(&'a self, ru: &'a str, en: &'a str) -> &'a str {
        if self.settings.lang == "ru" {
            ru
        } else {
            en
        }
    }

    fn lv(&self, ru: &str, en: &str) -> String {
        self.l(ru, en).to_string()
    }

    fn push_app_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::App);
    }

    fn push_zapret_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Zapret);
    }

    fn push_tg_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Tg);
    }

    fn push_dpi_log(&mut self, line: &str) {
        self.push_log_inner(line, LogTarget::Dpi);
    }

    fn push_log_inner(&mut self, line: &str, target: LogTarget) {
        // After a reset/delete cleanup the app is exiting and must not
        // recreate the log files it has just removed.
        if self.quitting || self.no_save_on_exit {
            return;
        }
        let ts = core::now_string();
        let testing = self.shared.testing.load(Ordering::Relaxed);
        for raw in line.lines() {
            let clean = sanitize_log_line(raw);
            if clean.is_empty() || is_log_separator(&clean) {
                continue;
            }
            let (kind, tag, text) = classify_log_line(&clean, testing);
            let entry = LogEntry {
                ts: ts.clone(),
                tag,
                kind,
                text,
            };
            let dest = match target {
                LogTarget::App => LogDest::App,
                LogTarget::Zapret => LogDest::Zapret,
                LogTarget::Tg => LogDest::Tg,
                LogTarget::Dpi => LogDest::Dpi,
            };
            match dest {
                LogDest::Tg => self.tg_log_push(entry, true),
                LogDest::Dpi => {
                    self.dpi_log_push(format!("{} {}", entry.ts, clean));
                }
                LogDest::Zapret => {
                    if self.settings.zapret_log_to_file {
                        core::append_zapret_log(&entry.plain_line());
                    }
                    self.zapret_log.push(entry);
                    if self.zapret_log.len() > 3000 {
                        let drain = self.zapret_log.len() - 3000;
                        self.zapret_log.drain(0..drain);
                    }
                    self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
                }
                LogDest::App => {
                    if self.settings.log_to_file {
                        core::append_app_log(&entry.plain_line());
                    }
                    self.log.push(entry);
                    if self.log.len() > 3000 {
                        let drain = self.log.len() - 3000;
                        self.log.drain(0..drain);
                    }
                    self.log_gen = self.log_gen.wrapping_add(1);
                }
            }
        }
    }

    fn tg_log_push(&mut self, entry: LogEntry, write_disk: bool) {
        if self.quitting || self.no_save_on_exit {
            return;
        }
        if write_disk && self.settings.tgproxy_log_to_file {
            core::append_tgproxy_log(&entry.plain_line());
        }
        self.tg_log.push(entry);
        if self.tg_log.len() > 3000 {
            let drain = self.tg_log.len() - 3000;
            self.tg_log.drain(0..drain);
        }
        self.tg_log_gen = self.tg_log_gen.wrapping_add(1);
    }

    /// True while a test, update or another operation is running and the app
    /// data cleanup must not start.
    fn cleanup_blocked(&self) -> bool {
        self.busy
            || self.update_prepping
            || self.shared.testing.load(Ordering::SeqCst)
            || self.shared.apply_claimed.load(Ordering::SeqCst)
            || (self.shared.update_running.load(Ordering::SeqCst)
                && !self.shared.auto_staged.load(Ordering::SeqCst))
    }

    /// Stops background activity and deletes everything created by the
    /// application (never the zapret files, backups or the shortcut).
    fn cleanup_app_data(&mut self) -> bool {
        if self.cleanup_blocked() {
            return false;
        }
        if self.settings.hide_windivert
            || (self.env.valid() && core::hide_state(&self.env) != core::HideState::Normal)
        {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сначала выключите «Скрывать WinDivert от античитов», затем повторите сброс или удаление данных.",
                    "Turn off “Hide WinDivert from anti-cheats” first, then repeat the reset or data removal.",
                ),
            );
            return false;
        }
        if self.shared.apply_claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.shared.op_busy.store(true, Ordering::SeqCst);
        // Cancel a staged automatic update and stop the scheduler.
        self.shared.auto_cancel.store(true, Ordering::SeqCst);
        self.shared.auto_staged.store(false, Ordering::SeqCst);
        self.shared.update_check.store(false, Ordering::SeqCst);
        self.shared.auto_enabled.store(false, Ordering::SeqCst);
        self.shared.integrity_auto.store(false, Ordering::SeqCst);
        self.shared.tgproxy_check_running.store(false, Ordering::SeqCst);
        self.tgproxy_stop_native();
        tgproxy::stop_managed_process();
        tray::set_pending_update(false);
        if let Some(plan) = self.pending_plan.take() {
            update::discard(&plan);
        }
        self.pending_auto = false;
        self.pending_plan = None;
        // Remove our Windows integration and files, including persisted logs.
        // Stop any running DPI check and refuse new log lines so nothing is
        // written after cleanup.
        if self.dpi_running {
            self.dpi_cancel.store(true, Ordering::SeqCst);
            let pid = self.dpi_child_pid.load(Ordering::SeqCst);
            if pid != 0 {
                let mut kill = std::process::Command::new("taskkill.exe");
                kill.args(["/PID", &pid.to_string(), "/T", "/F"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let _ = kill.creation_flags(0x0800_0000);
                let _ = kill.status();
            }
        }
        self.no_save_on_exit = true;
        core::set_start_with_windows(false);
        clear_temp_files();
        update::clear_all_stages(&self.env);
        self.log.clear();
        self.log_gen = self.log_gen.wrapping_add(1);
        core::clear_app_logs();
        self.zapret_log.clear();
        self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
        core::clear_zapret_logs();
        self.integrity = None;
        self.integrity_error = false;
        self.integrity_dialog_open = false;
        core::clear_saved_integrity();
        update::clear_app_data();
        true
    }

    /// "Сбросить настройки": delete app data, skip saving on exit and start a
    /// fresh instance with default settings after this process closes.
    fn reset_settings_and_restart(&mut self) {
        if !self.cleanup_app_data() {
            return;
        }
        self.no_save_on_exit = true;
        self.quitting = true;
        schedule_app_restart();
        tray::shutdown();
    }

    /// "Удалить данные приложения": delete app data, optionally backups and
    /// the desktop shortcut, then close without saving settings.
    fn delete_app_data(&mut self, delete_extras: bool) {
        if !self.cleanup_app_data() {
            return;
        }
        if delete_extras {
            let _ = update::clear_backups(&self.env);
            let _ = update::clear_appdata_backups();
            let _ = core::remove_desktop_shortcut();
        }
        self.no_save_on_exit = true;
        self.quitting = true;
        tray::shutdown();
        if delete_extras {
            // Remove leftover empty folders after this process exits. When
            // backups are kept, the folder must stay for them.
            update::schedule_dir_removal(&update::appdata_dir());
        }
    }

    /// Shows a transient notification (in-app toast, no buttons), records it in
    /// the persisted history and, when the window is not focused, raises a
    /// Windows tray notification as well.
    fn notify(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text, false);
    }

    /// Records the notification in the history without showing a toast or a
    /// tray balloon. Used by the scheduled auto-select so it stays unobtrusive.
    fn notify_quiet(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text, true);
    }

    /// Friendly label of the fake packet that is active right now for `kind`.
    fn fake_state_label(&self, kind: &str) -> String {
        let ru = self.settings.lang == "ru";
        match core::fake_source_for(&self.env, kind) {
            Some(n) => fake_title_for_source(&self.env, &n),
            None => {
                if ru {
                    "текущий файл (не из списка)".to_string()
                } else {
                    "current file (not in list)".to_string()
                }
            }
        }
    }

    /// Human-readable summary of the currently active fake packets, shown on
    /// the overview card and in the fakes dialog.
    fn active_fakes_summary(&self) -> String {
        let ru = self.settings.lang == "ru";
        let (d, g) = (self.fake_state_label("discord"), self.fake_state_label("game"));
        if ru {
            format!("Сейчас: Discord — {d}; Игровой UDP — {g}.")
        } else {
            format!("Now: Discord — {d}; Game UDP — {g}.")
        }
    }

    /// Shows the result of a fake-packet change (replace/undo/reset), logs it
    /// and restarts a running bypass the same way it was started. If the
    /// bypass is not running, changes simply apply on the next start.
    fn notify_fakes_changed(&mut self, kind: NoticeKind, base: String) {
        let st = core::read_status(&self.env);
        let running = st.service == "running" || st.winws;
        let note = if running {
            self.l(
                "Запущенный обход перезапускается.",
                "The running bypass is restarting.",
            )
        } else {
            self.l(
                "Обход не запущен — изменения применятся при следующем запуске.",
                "The bypass is not running — changes will apply on the next start.",
            )
        };
        let text = format!("{base} {note}");
        self.push_zapret_log(&format!("[INFO] {text}"));
        self.notify(kind, text);
        if running {
            self.restart_after_filter_change();
        }
    }

    /// Announces that a settings toggle was switched and to which state.
    fn notify_toggle(&mut self, label: &str, on: bool) {
        let text = if self.settings.lang == "ru" {
            format!(
                "Тумблер «{}» переключён: {}.",
                label,
                if on { "включён" } else { "выключен" }
            )
        } else {
            format!(
                "Toggle “{}” switched {}.",
                label,
                if on { "on" } else { "off" }
            )
        };
        self.push_app_log(&format!("[UI] {text}"));
        self.notify_quiet(NoticeKind::Info, text);
    }

    fn hide_error_text(&self, err: &str) -> String {
        match err {
            "unknown_strategy" => self.lv(
                "не удалось определить запущенную стратегию",
                "could not detect the running strategy",
            ),
            "missing_backup" => self.lv(
                "не найден бэкап оригинальных файлов WinDivert",
                "the backup of the original WinDivert files was not found",
            ),
            "unknown_state" => self.lv(
                "файлы WinDivert находятся в неизвестном состоянии",
                "the WinDivert files are in an unknown state",
            ),
            "already_hidden" => self.lv(
                "скрытие уже применено вне приложения",
                "hiding was already applied outside the app",
            ),
            "restore_failed" => self.lv(
                "не удалось вернуть обход в исходное состояние",
                "could not restore the bypass to its previous state",
            ),
            "incompatible" => self.lv(
                "файлы скрытия несовместимы с установленной версией WinDivert",
                "the hide files are incompatible with the installed WinDivert version",
            ),
            other => other.to_string(),
        }
    }

    fn begin_hide_enable(&mut self) {
        if self.hide_pending.is_some()
            || self.busy
            || self.shared.testing.load(Ordering::SeqCst)
            || self.update_prepping
        {
            return;
        }
        if !self.env.valid() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Файлы zapret не найдены.",
                    "The zapret files were not found.",
                ),
            );
            return;
        }
        if !self.is_admin {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Для изменения драйвера нужны права администратора. Перезапустите программу без --noelevate.",
                    "Administrator rights are required to change the driver. Restart the program without --noelevate.",
                ),
            );
            return;
        }
        if !self.settings.hide_windivert_check_repo {
            self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
            return;
        }
        self.hide_pending = Some(true);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = self.lv("Проверка файлов скрытия", "Checking hide files");
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = core::fetch_hide_repo_files();
            let _ = tx.send(Msg::HideFilesChecked { result });
        });
    }

    fn begin_hide_disable(&mut self) {
        if self.hide_pending.is_some()
            || self.busy
            || self.shared.testing.load(Ordering::SeqCst)
            || self.update_prepping
        {
            return;
        }
        if !self.env.valid() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Файлы zapret не найдены.",
                    "The zapret files were not found.",
                ),
            );
            return;
        }
        if !self.is_admin {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Для изменения драйвера нужны права администратора. Перезапустите программу без --noelevate.",
                    "Administrator rights are required to change the driver. Restart the program without --noelevate.",
                ),
            );
            return;
        }
        let source = self.settings.hide_windivert_source.clone();
        self.start_hide_toggle(
            false,
            &source,
            core::HideFiles {
                dll: Vec::new(),
                sys: Vec::new(),
            },
            None,
        );
    }

    fn start_hide_toggle(
        &mut self,
        enable: bool,
        source: &str,
        files: core::HideFiles,
        warning: Option<String>,
    ) {
        if !self.env.valid() || !self.is_admin {
            self.hide_pending = None;
            self.pending_hide_repo = None;
            return;
        }
        self.pending_hide_repo = None;
        self.hide_pending = Some(enable);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = if enable {
            self.lv("Включение скрытия WinDivert", "Enabling WinDivert hiding")
        } else {
            self.lv("Отключение скрытия WinDivert", "Disabling WinDivert hiding")
        };
        self.shared.op_busy.store(true, Ordering::SeqCst);
        let env = self.env.clone();
        let tx = self.tx.clone();
        let last_manual = self.last_manual.clone();
        let source_owned = source.to_string();
        std::thread::spawn(move || {
            let state = update::BypassState::capture(&env, last_manual.as_deref());
            if state.kind != "none" && state.strategy.is_empty() {
                let _ = tx.send(Msg::HideToggleDone {
                    enable,
                    source: source_owned,
                    ok: false,
                    error: "unknown_strategy".into(),
                    warning,
                });
                return;
            }
            let disable_rollback_files = if !enable {
                let bin = env.bin();
                match (
                    std::fs::read(bin.join("WinDivert.dll")).ok(),
                    std::fs::read(bin.join("Monkey64.sys")).ok(),
                ) {
                    (Some(dll), Some(sys)) => Some(core::HideFiles { dll, sys }),
                    _ => None,
                }
            } else {
                None
            };
            let _ = tx.send(Msg::Log(if enable {
                "[HIDE] Stopping bypass and switching to hidden WinDivert files...".to_string()
            } else {
                "[HIDE] Stopping bypass and restoring original WinDivert files...".to_string()
            }));
            update::stop_bypass(&env);
            let mut result = if enable {
                core::enable_hidden_driver(&env, &files, &source_owned)
            } else {
                core::disable_hidden_driver(&env)
            };
            if result.is_ok() {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                let restored = update::restore_bypass(&env, &state, &mut log);
                if !restored {
                    update::stop_bypass(&env);
                    let rb = if enable {
                        core::disable_hidden_driver(&env)
                    } else if let Some(rf) = &disable_rollback_files {
                        core::enable_hidden_driver(&env, rf, &source_owned)
                    } else {
                        Err("unknown_state".into())
                    };
                    let _ = tx.send(Msg::Log(format!(
                        "[HIDE] Bypass restore failed; rollback files: {}",
                        if rb.is_ok() { "ok" } else { "failed" }
                    )));
                    let _ = update::restore_bypass(&env, &state, &mut log);
                    result = Err("restore_failed".into());
                } else if !enable {
                    core::clear_hide_backup(&env);
                }
            } else {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                let _ = update::restore_bypass(&env, &state, &mut log);
            }
            let _ = tx.send(Msg::HideToggleDone {
                enable,
                source: source_owned,
                ok: result.is_ok(),
                error: result.err().unwrap_or_default(),
                warning,
            });
        });
    }

    fn handle_hide_files_checked(&mut self, result: Result<core::HideFiles, String>) {
        self.busy = false;
        self.busy_kind = BusyKind::Idle;
        self.shared.op_busy.store(false, Ordering::SeqCst);
        match result {
            Ok(files) => {
                let (ed, es) = core::hide_embedded_hashes();
                let (rd, rs) = files.hashes();
                if rd == ed && rs == es {
                    self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
                } else {
                    self.pending_hide_repo = Some(files);
                    let body = if self.settings.lang == "ru" {
                        format!(
                            "Встроенные файлы скрытия и файлы в репозитории отличаются.\n\nВ exe:\nWinDivert.dll: {ed}\nMonkey64.sys: {es}\n\nВ репозитории:\nWinDivert.dll: {rd}\nMonkey64.sys: {rs}\n\nОткуда установить файлы?"
                        )
                    } else {
                        format!(
                            "The embedded hide files and the repository files differ.\n\nIn exe:\nWinDivert.dll: {ed}\nMonkey64.sys: {es}\n\nIn repository:\nWinDivert.dll: {rd}\nMonkey64.sys: {rs}\n\nWhich source should be installed?"
                        )
                    };
                    self.modal = Some(Modal {
                        title: self.lv("Файлы скрытия отличаются", "Hide files differ"),
                        body,
                        cmds: vec![
                            (
                                self.lv("Взять из приложения", "Use embedded"),
                                ModalCmd::HideEnableEmbedded,
                            ),
                            (
                                self.lv("Скачать из репозитория", "Use repository"),
                                ModalCmd::HideEnableRepo,
                            ),
                            (
                                self.lv("Отмена", "Cancel"),
                                ModalCmd::CancelHideEnable,
                            ),
                        ],
                    });
                }
            }
            Err(err) => {
                self.push_zapret_log(&format!("[HIDE] repository check failed: {err}"));
                let warning = self.lv(
                    "Не удалось сверить файлы скрытия с репозиторием — использованы вшитые файлы.",
                    "Could not verify the hide files against the repository — embedded files were used.",
                );
                self.start_hide_toggle(true, "exe", core::hide_embedded_files(), Some(warning));
            }
        }
    }

    fn handle_hide_toggle_done(
        &mut self,
        enable: bool,
        source: String,
        ok: bool,
        error: String,
        warning: Option<String>,
    ) {
        self.busy = false;
        self.busy_kind = BusyKind::Idle;
        self.shared.op_busy.store(false, Ordering::SeqCst);
        self.hide_pending = None;
        self.pending_hide_repo = None;
        self.status = core::read_status(&self.env);
        self.strategies = self.env.strategies();
        self.refresh_tray_tip();
        if ok {
            if enable {
                self.settings.hide_windivert = true;
                self.settings.hide_windivert_source = if source == "repo" {
                    "repo".into()
                } else {
                    "exe".into()
                };
            } else {
                self.settings.hide_windivert = false;
            }
            self.save_settings();
            // Hidden WinDivert files are an intentional modification of the
            // official set, so the previous integrity report is now stale.
            core::clear_saved_integrity();
            self.integrity = None;
            self.integrity_error = false;
            self.integrity_dialog_open = false;
            self.trigger_auto_integrity();
            let base = if enable {
                self.lv("Скрытие WinDivert включено.", "WinDivert hiding enabled.")
            } else {
                self.lv("Скрытие WinDivert отключено.", "WinDivert hiding disabled.")
            };
            if let Some(w) = warning {
                let text = format!("{base} {w}");
                self.push_zapret_log(&format!("[HIDE] {text}"));
                self.notify(NoticeKind::Warning, text);
            } else {
                self.push_zapret_log(&format!("[HIDE] {base}"));
                self.notify(NoticeKind::Success, base);
            }
        } else {
            let prefix = if enable {
                self.lv("Не удалось включить скрытие WinDivert", "Could not enable WinDivert hiding")
            } else {
                self.lv("Не удалось отключить скрытие WinDivert", "Could not disable WinDivert hiding")
            };
            let text = format!("{prefix}: {}.", self.hide_error_text(&error));
            self.push_zapret_log(&format!("[HIDE] failed: {error}"));
            self.notify(NoticeKind::Warning, text);
        }
        self.refresh_status_soon();
    }

    /// Shows a toast through the priority queue. Errors preempt warnings and
    /// info/success; equal priorities keep FIFO order. Duplicate texts are
    /// coalesced both in the queue and on screen.
    fn push_toast(&mut self, kind: NoticeKind, text: String) {
        if self.toast.as_ref().map_or(false, |(t, _)| t == &text) {
            return;
        }
        if self.toast_queue.iter().any(|item| item.text == text) {
            return;
        }
        let new_prio = notice_priority(kind);
        let current_prio = self.toast_kind.map(notice_priority).unwrap_or(0);
        if self.toast.is_some() && new_prio > current_prio {
            if let Some((old_text, _)) = self.toast.take() {
                if !self.toast_queue.iter().any(|item| item.text == old_text) {
                    self.toast_queue.push(ToastItem {
                        kind: self.toast_kind.unwrap_or(NoticeKind::Info),
                        text: old_text,
                    });
                }
            }
            self.toast = Some((text, Instant::now()));
            self.toast_kind = Some(kind);
        } else if self.toast.is_none() {
            self.toast = Some((text, Instant::now()));
            self.toast_kind = Some(kind);
        } else {
            self.toast_queue.push(ToastItem { kind, text });
        }
        self.toast_queue
            .sort_by_key(|item| std::cmp::Reverse(notice_priority(item.kind)));
        // Keep the queue short; lower-priority items are dropped first.
        while self.toast_queue.len() > 8 {
            self.toast_queue.pop();
        }
    }

    fn pop_toast_queue(&mut self) {
        if self.toast_queue.is_empty() {
            self.toast = None;
            self.toast_kind = None;
            return;
        }
        let next = self.toast_queue.remove(0);
        self.toast = Some((next.text, Instant::now()));
        self.toast_kind = Some(next.kind);
    }

    fn push_notice(&mut self, kind: NoticeKind, text: String, quiet: bool) {
        self.notices.insert(
            0,
            Notice {
                time: core::now_string(),
                text: text.clone(),
                kind,
                unread: !self.notif_open,
            },
        );
        if self.notices.len() > 300 {
            self.notices.truncate(300);
        }
        self.save_notices();
        if quiet {
            return;
        }
        self.push_toast(kind, text.clone());
        if !self.window_focused {
            tray::balloon("ZapretDeck", &text);
        }
    }

    /// Background success: keep the history entry and raise a tray balloon
    /// only when the window is not focused, never an in-app toast.
    fn notify_background(&mut self, kind: NoticeKind, text: String) {
        self.push_notice(kind, text.clone(), true);
        if !self.window_focused {
            tray::balloon("ZapretDeck", &text);
        }
    }

    /// Shows the single "GitHub is unreachable" notice for the current outage.
    /// Repeated failures (hourly scheduler, several buttons) stay silent until
    /// a GitHub request succeeds again and resets the episode.
    fn note_github_unavailable(&mut self) {
        if self.github_notified {
            return;
        }
        self.github_notified = true;
        self.notify(
            NoticeKind::Error,
            self.lv(
                "GitHub недоступен. Проверьте подключение к интернету.",
                "GitHub is unreachable. Check your internet connection.",
            ),
        );
    }

    fn note_github_ok(&mut self) {
        self.github_notified = false;
    }

    /// Separate notification for switching to the best strategy found by a
    /// finished test (both from the result dialog and from auto-select).
    fn notify_best_selection(&mut self, name: &str, as_service: bool, quiet: bool) {
        let details = self
            .results
            .iter()
            .find(|s| s.name == name)
            .map(|s| {
                format!(
                    " (HTTP: {}, DPI: {}, {}: {})",
                    score_text(s.has_t1, s.t1),
                    score_text(s.has_t2, s.t2),
                    self.l("итог", "total"),
                    score_text(true, s.total)
                )
            })
            .unwrap_or_default();
        let action = if as_service {
            self.l("установка службой", "install as service")
        } else {
            self.l("запуск", "launch")
        };
        let text = format!(
            "{}: {}{} — {}.",
            self.l(
                "По результатам теста выбрана лучшая стратегия",
                "Best strategy selected from the test results"
            ),
            name,
            details,
            action
        );
        if quiet {
            self.notify_quiet(NoticeKind::Info, text);
        } else {
            self.notify(NoticeKind::Info, text);
        }
    }

    fn save_notices(&self) {
        let path = notices_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut out = String::new();
        for n in &self.notices {
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                n.time,
                notice_kind_code(n.kind),
                escape_notice(&n.text)
            ));
        }
        let _ = std::fs::write(path, out);
    }

    fn toast(&mut self, text: String) {
        self.notify(NoticeKind::Info, text);
    }

    fn save_settings(&mut self) {
        self.settings.save();
    }

    /// Tray hover tooltip: current strategy and how the bypass is running.
    fn refresh_tray_tip(&self) {
        let ru = self.settings.lang == "ru";
        let fallback = self.last_manual.clone().or_else(|| self.selected.clone());
        let tip = tray_tip(
            self.env.valid(),
            &self.status,
            ru,
            fallback.as_deref(),
        );
        tray::set_tooltip(&tip);
    }

    fn hide_to_tray(&mut self) {
        self.help_open = false;
        self.save_settings();
        tray::hide_main_window();
    }

    /// Asks once what the window close button should do. The answer is stored
    /// in the settings, so the question never appears again.
    fn show_close_choice(&mut self) {
        let title = self.lv("Закрытие окна", "Close window");
        let body = self.lv(
            "Свернуть приложение в системный трей или закрыть его?\n\nВыбор запомнится, и вопрос больше не появится. Изменить его можно в разделе «Настройки приложения → Запуск и окно».",
            "Minimize the app to the system tray or close it?\n\nThe choice will be remembered and this question will not appear again. You can change it in “App settings → Launch and window”.",
        );
        let to_tray = self.lv("Свернуть в трей", "Minimize to tray");
        let exit = self.lv("Закрыть приложение", "Close app");
        self.modal_check = None;
        let cancel = self.lv("Отмена", "Cancel");
        self.modal = Some(Modal {
            title,
            body,
            cmds: vec![
                (to_tray, ModalCmd::CloseToTray),
                (exit, ModalCmd::ExitApp),
                (cancel, ModalCmd::Close),
            ],
        });
    }

    /// Handles the close button (custom title bar or the OS close request).
    /// Returns `true` when the window should stay open.
    fn request_close(&mut self, ctx: &egui::Context) -> bool {
        let force_exit = tray::take_exit_request();
        // A staged update is applied on exit; the helper restarts the app.
        if self.pending_plan.is_some() && !self.quitting {
            // A plain X with "minimize to tray" keeps the app running; the
            // update applies once the window loses focus. An explicit Exit
            // applies it immediately.
            if !force_exit && self.pending_auto && self.settings.close_to_tray {
                self.hide_to_tray();
                return true;
            }
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.try_apply_pending(ctx, true);
            return self.pending_plan.is_some();
        }
        // The background worker may hold a ready auto update. Ask it to apply
        // now and stay in the tray until the helper takes over, so the
        // update is not lost when the window closes.
        if self.shared.auto_staged.load(Ordering::SeqCst) && !self.quitting {
            tray::force_apply();
            self.hide_to_tray();
            return true;
        }
        if force_exit {
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.quitting = true;
            self.save_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        }
        if !self.settings.close_ask_done {
            self.show_close_choice();
            return true;
        }
        if self.settings.close_to_tray {
            self.hide_to_tray();
            true
        } else {
            if self.has_unsaved_lists() {
                self.open_exit_discard_confirm();
                return true;
            }
            self.quitting = true;
            self.save_settings();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            false
        }
    }

    fn clear_progress(&mut self) {
        self.progress = None;
        self.progress_view = 0.0;
        self.progress_stage = None;
        self.progress_indeterminate = false;
        self.busy_started = None;
        self.progress_cancel = None;
    }

    fn spawn<F>(&mut self, label: String, kind: OpKind, f: F)
    where
        F: FnOnce(core::Env, UiSender, Arc<AtomicBool>) + Send + 'static,
    {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *self.shared.cancel.lock().unwrap() = Some(cancel.clone());
        self.shared.op_busy.store(true, Ordering::SeqCst);
        self.busy = true;
        self.busy_kind = BusyKind::Op;
        self.busy_label = label.clone();
        let env = self.env.clone();
        let tx = self.tx.clone();
        let op_kind = kind;
        std::thread::spawn(move || {
            f(env, tx.clone(), cancel);
            let _ = op_kind;
        });
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_text_localization_covers_warnings_and_statuses() {
        let ru = false;
        assert_eq!(
            dpi_localize_official_text("недоступен", ru),
            "unavailable"
        );
        assert_eq!(
            dpi_localize_official_text("НЕДОСТУПНЫ 0/5", ru),
            "BLOCKED 0/5"
        );
        assert_eq!(
            dpi_localize_official_text("ЗАМЕДЛЕНИЕ + ОБРЫВ", ru),
            "SLOW + DROP"
        );
        assert_eq!(
            dpi_localize_official_text(
                "Провайдер подменяет ответы UDP DNS на заглушки или ложные NXDOMAIN/EMPTY/TIMEOUT",
                ru
            ),
            "Your ISP substitutes UDP DNS responses with stubs or fake NXDOMAIN/EMPTY/TIMEOUT"
        );
        assert_eq!(
            dpi_localize_official_text("У 3 сайтов обнаружен DNS FAIL", ru),
            "DNS FAIL detected on 3 sites"
        );
        assert_eq!(
            dpi_localize_official_text("DNS: 194.0.5.3: выход н/д", ru),
            "DNS: 194.0.5.3: exit n/a"
        );
        assert_eq!(
            dpi_localize_official_text("НЕДОСТУПНО", true),
            "НЕДОСТУПНО"
        );
    }

    #[test]
    fn running_strategy_match_and_stop_bypass_wording() {
        let list = vec![
            "general (ALT).bat".to_string(),
            "general (ALT14).bat".to_string(),
        ];
        assert_eq!(
            match_running_strategy(&list, Some("general (ALT14)")),
            Some("general (ALT14).bat".to_string())
        );
        assert_eq!(
            match_running_strategy(&list, Some("GENERAL (ALT14).BAT")),
            Some("general (ALT14).bat".to_string())
        );
        assert_eq!(match_running_strategy(&list, Some("unknown")), None);
        assert_eq!(match_running_strategy(&list, None), None);

        let (kind, text) = stop_bypass_result(true, 0, true, false);
        assert!(matches!(kind, NoticeKind::Success));
        assert!(text.contains("Обход остановлен"));
        assert!(!text.contains("Служба удалена"));
        let (_, text_service) = stop_bypass_result(true, 0, true, true);
        assert!(text_service.contains("Служба удалена"));
        let (_, text_en) = stop_bypass_result(false, 0, true, false);
        assert_eq!(text_en, "Bypass stopped. The driver was unloaded.");
    }

    #[test]
    fn native_stage_and_journal_events_are_localized() {
        use dpi_native::{NativeEvent, StageCode};
        assert_eq!(
            native_stage_text(&StageCode::DnsUdp, false),
            "DNS: checking UDP servers"
        );
        assert_eq!(
            native_stage_text(
                &StageCode::Sni {
                    asn: "AS1".into(),
                    ip: "1.2.3.4".into()
                },
                true
            ),
            "Белые SNI: AS1 (1.2.3.4)"
        );
        assert_eq!(
            native_event_text(
                &NativeEvent::TelegramDc { ok: 2, total: 5 },
                false
            ),
            "Telegram DC: 2/5 available"
        );
        assert_eq!(
            native_event_text(
                &NativeEvent::DnsHijack("rutor.info".into()),
                true
            ),
            "DNS подмена: rutor.info"
        );
    }

    #[test]
    fn official_proxy_log_line_is_parsed() {
        let entry = LogEntry::from_proxy_line(
            "2026-12-16 23:00:00  INFO   tg_mtproto_proxy  proxy started",
        );
        assert_eq!(entry.ts, "2026-12-16 23:00:00");
        assert_eq!(entry.tag, "INFO");
        assert!(entry.kind == LogKind::App);
        assert!(entry.text.contains("proxy started"));
    }

    #[test]
    fn official_proxy_log_warning_and_error_levels() {
        let warn = LogEntry::from_proxy_line(
            "2026-12-16 23:00:01  WARNING  root  retry later",
        );
        assert_eq!(warn.tag, "WARN");
        assert!(warn.kind == LogKind::App);
        let err = LogEntry::from_proxy_line(
            "2026-12-16 23:00:02  ERROR  tg_ws_proxy  failed",
        );
        assert_eq!(err.tag, "ERROR");
        assert!(err.kind == LogKind::App);
    }

    #[test]
    fn official_proxy_log_unrecognized_line_is_raw() {
        let entry = LogEntry::from_proxy_line("Traceback (most recent call last):");
        assert!(entry.kind == LogKind::Raw);
        assert_eq!(entry.tag, "proxy");
    }

    #[test]
    fn native_manager_log_line_is_parsed() {
        let entry = LogEntry::from_plain(
            "2026-12-16 23:00:00 [native] direct WS connected",
        )
        .expect("native line");
        assert_eq!(entry.ts, "2026-12-16 23:00:00");
        assert_eq!(entry.tag, "native");
        assert_eq!(entry.text, "direct WS connected");
    }

    #[test]
    fn proxy_manager_event_filter() {
        assert!(is_tgproxy_log_line(
            "[INFO] Native Telegram proxy started."
        ));
        assert!(is_tgproxy_log_line(
            "[INFO] tg-ws-proxy config saved (changed=true)."
        ));
        assert!(!is_tgproxy_log_line(
            "[INFO] Strategy service started."
        ));
    }

    #[test]
    fn native_bad_handshake_line_detection() {
        assert!(is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] bad client handshake (wrong secret or protocol)"
        ));
        assert!(!is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] direct WS connected"
        ));
        assert!(!is_native_bad_handshake_line(
            "2026-12-18 20:00:00 [native] stopped"
        ));
        // The UI's own warning line must never re-trigger the detector.
        assert!(!is_native_bad_handshake_line(
            "[WARN] Native Telegram proxy: bad client handshake (wrong secret or port)."
        ));
    }

    #[test]
    fn legacy_app_log_filter_keeps_only_app_events() {
        let app = LogEntry {
            ts: "2026-12-17 12:00:00".into(),
            tag: "UI".into(),
            kind: LogKind::App,
            text: "Toggle “Interface scale” switched.".into(),
        };
        assert!(plain_app_entry_allowed(&app));
        let user_list = LogEntry {
            ts: "2026-12-17 12:00:01".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "User list saved: lists\\list-general-user.txt".into(),
        };
        assert!(plain_app_entry_allowed(&user_list));
        let zapret = LogEntry {
            ts: "2026-12-17 12:00:02".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "File check 1.10.0: missing=0 modified=0".into(),
        };
        assert!(!plain_app_entry_allowed(&zapret));
        let raw = LogEntry {
            ts: "2026-12-17 12:00:03".into(),
            tag: "BAT".into(),
            kind: LogKind::Raw,
            text: "service.bat install".into(),
        };
        assert!(!plain_app_entry_allowed(&raw));
        let tg = LogEntry {
            ts: "2026-12-17 12:00:04".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "tg-ws-proxy started.".into(),
        };
        assert!(!plain_app_entry_allowed(&tg));
        let dpi = LogEntry {
            ts: "2026-12-17 12:00:05".into(),
            tag: "INFO".into(),
            kind: LogKind::App,
            text: "DPI Detector official module installed.".into(),
        };
        assert!(!plain_app_entry_allowed(&dpi));
    }

    #[test]
    fn modal_ignores_the_click_that_opened_it() {
        // A dialog that just opened (or replaced another one) is on its first
        // frame: an outside click must not dismiss it immediately.
        assert!(!super::dialogs::modal_allows_outside_click(false, 0, 0));
        assert!(!super::dialogs::modal_allows_outside_click(true, 1, 2));
        // The dialog was already open on the previous frame: outside click closes.
        assert!(super::dialogs::modal_allows_outside_click(true, 1, 1));
    }

    #[test]
    fn dpi_controls_follow_engine_and_module_presence() {
        assert!(super::dpi_page::dpi_controls_available("native", false));
        assert!(super::dpi_page::dpi_controls_available("native", true));
        assert!(!super::dpi_page::dpi_controls_available("official", false));
        assert!(super::dpi_page::dpi_controls_available("official", true));
    }

    #[test]
    fn cleanup_buttons_require_idle_and_no_hide() {
        assert!(super::settings_page::cleanup_actions_available(false, false));
        assert!(!super::settings_page::cleanup_actions_available(true, false));
        assert!(!super::settings_page::cleanup_actions_available(false, true));
        assert!(!super::settings_page::cleanup_actions_available(true, true));
    }

    #[test]
    fn module_progress_never_reports_false_100_percent() {
        let (raw_tx, rx) = mpsc::channel::<Msg>();
        let tx = UiSender::new(raw_tx, Arc::new(Mutex::new(None)));
        send_tg_progress(&tx, "download", Some(1.0));
        send_dpi_progress(&tx, "download", Some(1.0));
        send_integrity_progress(&tx, "download", Some(1.0));
        send_integrity_progress(&tx, "hash", Some(1.0));
        send_list_progress(&tx, false, Some(1.0));
        let mut determinate = 0;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Progress { value, .. } => {
                    determinate += 1;
                    assert!(value > 0.0 && value < 1.0, "value={value}");
                }
                Msg::ProgressIndeterminate(_) => {}
                _ => panic!("unexpected message"),
            }
        }
        assert_eq!(determinate, 5);

        send_tg_progress(&tx, "download", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Download)) => {}
            _ => panic!("download without total must be indeterminate"),
        }
        send_tg_progress(&tx, "verify", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::TgClient(ModulePhase::Verify)) => {}
            _ => panic!("verify stage must be indeterminate"),
        }
        send_integrity_progress(&tx, "extract", None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::Integrity(ModulePhase::Extract)) => {}
            _ => panic!("extract stage must be indeterminate"),
        }
        send_list_progress(&tx, true, None);
        match rx.recv().unwrap() {
            Msg::ProgressIndeterminate(ProgressStage::ListUpdate {
                hosts: true,
                phase: ModulePhase::Download,
            }) => {}
            _ => panic!("list stage without total must be indeterminate"),
        }
    }
}
