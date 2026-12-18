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

// Re-export shared building blocks into the app module root so main code and
// child modules can use them without long paths.
use background::*;
use dpi_ui::*;
use helpers::*;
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

// Test-results log geometry. The scroll zone is a wide right-hand band: long
// log lines may wrap into its left part, while the narrow right column holds
// the scrollbar and test-run marks. The wheel scrolls the log only while the
// pointer is inside the band.
const RESULTS_LOG_HEIGHT: f32 = 260.0;
/// Collapsed height of a user-list editor, matching the results-log panel.
const LIST_VIEW_H: f32 = 260.0;
/// Progress bar appears only after this delay to avoid flicker on quick actions.
const PROGRESS_DELAY: Duration = Duration::from_millis(450);
const RESULTS_SCROLL_ZONE_W: f32 = 44.0;
const RESULTS_SCROLL_BAR_W: f32 = 10.0;
const RESULTS_SCROLL_PAD: f32 = 3.0;
// Rightmost column of the band reserved for the scrollbar and marks.
const RESULTS_SCROLL_COL_W: f32 = RESULTS_SCROLL_BAR_W + RESULTS_SCROLL_PAD * 2.0;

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
        let dpi_connect_timeout_edit = format!("{:.1}", settings.dpi_connect_timeout);
        let dpi_read_timeout_edit = format!("{:.1}", settings.dpi_read_timeout);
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
        self.modal = Some(Modal {
            title,
            body,
            cmds: vec![
                (to_tray, ModalCmd::CloseToTray),
                (exit, ModalCmd::ExitApp),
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

    // ===================== message handling =====================
    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Log(l) => self.push_zapret_log(&l),
            Msg::Progress { value, stage } => {
                // Progress messages are only meaningful while the operation is
                // still running; a late message must not resurrect the bar.
                if self.busy {
                    self.progress = Some(value.clamp(0.0, 1.0));
                    self.progress_stage = Some(stage);
                    self.progress_indeterminate = false;
                }
            }
            Msg::ProgressIndeterminate(stage) => {
                if self.busy {
                    self.progress = Some(0.0);
                    self.progress_view = 0.0;
                    self.progress_stage = Some(stage);
                    self.progress_indeterminate = true;
                    // Cancellation is safe only while downloading bytes; once
                    // the local verify/install stage starts, hide the button.
                    if matches!(
                        stage,
                        ProgressStage::TgClient(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Restart
                                | ModulePhase::Rollback
                                | ModulePhase::Remove
                                | ModulePhase::Integrity
                        ) | ProgressStage::DpiModule(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Rollback
                                | ModulePhase::Remove
                                | ModulePhase::Integrity
                        ) | ProgressStage::ManagerUpdate(
                            ModulePhase::Verify
                                | ModulePhase::Install
                                | ModulePhase::Rollback
                                | ModulePhase::Integrity
                        )
                    ) {
                        self.progress_cancel = None;
                    }
                }
            }
            Msg::GithubOffline => {
                self.github_offline_pending = true;
                self.note_github_unavailable();
            }
            Msg::DiagRaw(raw) => self.diag_raw = Some(raw),
            Msg::DiagAsk { kind, raw, reply } => {
                self.diag_reply = Some(reply);
                let title = self.lv("Диагностика", "Diagnostics");
                let body = match kind {
                    DiagAskKind::Cache => self.lv(
                        "Очистить кэш Discord (Stable, PTB, Canary, Development)?\n\nЗапущенные клиенты Discord будут закрыты, папки Cache, Code Cache и GPUCache удалены.",
                        "Clear the Discord cache (Stable, PTB, Canary, Development)?\n\nRunning Discord clients will be closed; the Cache, Code Cache and GPUCache folders will be deleted.",
                    ),
                    DiagAskKind::Conflicts => {
                        let found = raw
                            .lines()
                            .find(|l| {
                                l.to_lowercase()
                                    .contains("conflicting bypass services found")
                            })
                            .map(|l| l.trim().trim_start_matches("[X]").trim())
                            .unwrap_or("Найдены конфликтующие службы обхода.");
                        if self.settings.lang == "ru" {
                            format!(
                                "{found}\n\nУдалить конфликтующие службы? Они будут остановлены и удалены, после чего скрипт также попытается удалить службы WinDivert и WinDivert14."
                            )
                        } else {
                            format!(
                                "{found}\n\nRemove these conflicting services? They will be stopped and deleted; the script will also try to remove the WinDivert and WinDivert14 services."
                            )
                        }
                    }
                };
                let no = self.lv("Нет", "No");
                let yes = self.lv("Да", "Yes");
                self.modal = Some(Modal {
                    title,
                    body,
                    cmds: vec![
                        (yes, ModalCmd::DiagAnswer(true)),
                        (no, ModalCmd::DiagAnswer(false)),
                    ],
                });
            }
            Msg::Status(st) => {
                self.status = st;
                self.refresh_profile();
                // If a list file changed on disk (in-app update, service.bat or
                // any external tool), re-check the list statuses right away.
                let sig = self.list_signature();
                if self.list_sig.map_or(false, |prev| prev != sig) {
                    *self.shared.next_lists.lock().unwrap() = Instant::now();
                }
                self.list_sig = Some(sig);
                self.refresh_tray_tip();
            }
            Msg::ListsStatus {
                ipset,
                hosts,
                github_offline,
            } => {
                self.ipset_list = ipset;
                self.hosts_list = hosts;
                if github_offline {
                    self.note_github_unavailable();
                } else {
                    self.note_github_ok();
                }
            }
            Msg::Strategies(list) => {
                // Strategy files may be added/removed externally (drag & drop
                // into the zapret folder). Pick the change up without a restart,
                // like the .NET app does.
                if list != self.strategies {
                    self.strategies = list;
                    self.trigger_auto_integrity();
                    let selected_ok = self.selected.as_ref().map_or(false, |s| {
                        self.strategies.iter().any(|x| x.eq_ignore_ascii_case(s))
                    });
                    if !selected_ok {
                        // Like the .NET app: keep the selection if the file is
                        // still there, otherwise clear it.
                        self.selected = None;
                    }
                }
            }
            Msg::ListDone { hosts, outcome } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                self.status = core::read_status(&self.env);
                // Updating the IPSet list writes it into ipset-all.txt, which
                // flips a "none"/"any" filter to "loaded" (same as item 9 in
                // service.bat). Detect that so the UI and the running bypass
                // pick the new mode up instead of keeping the old one.
                let old_ipset = self.ipset_mode.clone();
                let mode_changed = self.status.ipset != old_ipset;
                self.ipset_mode = self.status.ipset.clone();
                // Switching to "loaded" asked for a download because there was
                // no saved list: restart the bypass once the list lands.
                let pending = self.pending_ipset_restart;
                self.pending_ipset_restart = false;
                if !hosts
                    && outcome == core::ListOutcome::Updated
                    && (pending || mode_changed || self.ipset_mode == "loaded")
                {
                    self.restart_after_filter_change();
                }
                // Non-blocking notification instead of a modal: no Close/OK
                // button to press, the result is also kept in the history.
                if outcome == core::ListOutcome::GithubUnavailable {
                    // A single "GitHub is unreachable" toast is already shown
                    // by note_github_unavailable; skip the generic failure.
                    self.note_github_unavailable();
                } else {
                    self.note_github_ok();
                    let (kind, text) =
                        list_result(self.settings.lang == "ru", hosts, outcome);
                    self.notify(kind, text);
                }
                if !hosts && mode_changed {
                    self.notify(
                        NoticeKind::Success,
                        format!(
                            "{}: {} → {}",
                            self.l("Фильтр IPSet", "IPSet filter"),
                            old_ipset,
                            self.ipset_mode
                        ),
                    );
                }
                if outcome == core::ListOutcome::Updated {
                    self.trigger_auto_integrity();
                }
            }
            Msg::HostsFetched { content } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match content {
                    Err(core::NetError::GithubUnavailable) => {
                        self.hosts_list = core::ListStatus::Error;
                        self.note_github_unavailable();
                    }
                    Err(core::NetError::Failed) => {
                        // GitHub answered (e.g. HTTP 404), so the outage, if
                        // there was one, is over; keep the usual modal.
                        self.note_github_ok();
                        self.hosts_list = core::ListStatus::Error;
                        self.notify(
                            NoticeKind::Error,
                            self.lv(
                                "Не удалось скачать hosts. Проверьте подключение к интернету.",
                                "Could not download the hosts file. Check the internet connection.",
                            ),
                        );
                    }
                    Ok(content) => {
                        self.note_github_ok();
                        if core::hosts_needs_update(&content) {
                            self.hosts_list = core::ListStatus::UpdateAvailable;
                            let body = self.lv(
                                "Доступно обновление файла hosts.\n\nАвтоматически — файл hosts будет полностью перезаписан скачанными записями.\nДобавить записи в hosts — дописать новые записи в конец файла, не изменяя существующие.\nВручную — открыть скачанные записи в Блокноте, а файл hosts — в Проводнике.",
                                "A hosts file update is available.\n\nAutomatically — the hosts file will be fully replaced with the downloaded entries.\nAppend hosts entries — add the new entries to the end of the file without changing existing ones.\nManually — open the downloaded entries in Notepad and the hosts file in Explorer.",
                            );
                            let manual = self.lv("Вручную", "Manually");
                            let append = self.lv("Добавить записи в hosts", "Append hosts entries");
                            let auto = self.lv("Автоматически", "Automatically");
                            let cancel = self.lv("Отмена", "Cancel");
                            self.modal = Some(Modal {
                                title: self.lv("Обновление hosts", "Hosts update"),
                                body,
                                cmds: vec![
                                    (manual, ModalCmd::ManualHosts(content.clone())),
                                    (append, ModalCmd::AppendHosts(content.clone())),
                                    (auto, ModalCmd::ApplyHosts(content)),
                                    (cancel, ModalCmd::Close),
                                ],
                            });
                        } else {
                            self.hosts_list = core::ListStatus::UpToDate;
                            self.notify(
                                NoticeKind::Info,
                                self.lv(
                                    "Файл hosts уже актуальный.",
                                    "The hosts file is already up to date.",
                                ),
                            );
                        }
                    }
                }
            }
            Msg::OpDone { label, code, kind } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                let github_offline = std::mem::take(&mut self.github_offline_pending);
                self.push_zapret_log(&format!("[DONE] {label} (exit {code})"));
                self.status = core::read_status(&self.env);
                self.strategies = self.env.strategies();
                self.zapret_ver = core::local_version(&self.env);
                self.game_mode = self.status.game_mode;
                self.gf_tcp = self.status.gf_tcp.clone();
                self.gf_udp = self.status.gf_udp.clone();
                self.ipset_mode = self.status.ipset.clone();
                self.youtube_ws = self.status.youtube_ws.clone();
                self.refresh_profile();
                if let Some(run) =
                    match_running_strategy(&self.strategies, self.status.strategy.as_deref())
                {
                    self.selected = Some(run);
                } else if self.selected.is_none() {
                    self.selected = self.strategies.first().cloned();
                }
                // An update/download replaced the zapret files; the WPF app
                // marks the badge as up to date and hides the header button.
                if kind == OpKind::Update {
                    if code == 0 && self.env.valid() {
                        self.remote_new = None;
                        self.update_state = UpdateState::UpToDate;
                        self.note_github_ok();
                    } else if self.env.valid() {
                        self.update_state = UpdateState::Error;
                    }
                    // The archive may have wiped the utils flag: restore it
                    // from the user setting so the toggle does not revert.
                    if self.env.valid() {
                        core::set_auto_update(&self.env, self.auto_update);
                        if self.profile.has_active_fakes {
                            core::ensure_fake_defaults(&self.env);
                            self.sync_fakes_selection();
                        }
                        // zapret files now exist: the list statuses were unknown
                        // before, so schedule an immediate fresh check.
                        self.ipset_list = core::ListStatus::Checking;
                        self.hosts_list = core::ListStatus::Checking;
                        *self.shared.next_lists.lock().unwrap() = Instant::now();
                    }
                }
                if kind == OpKind::Update && code != 0 && github_offline {
                    // The "GitHub is unreachable" toast was already shown; do
                    // not pile a generic install dialog on top of it.
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Install {
                    // Result as a non-blocking notification (bad cases point to
                    // the Log tab instead of dumping log lines into a modal).
                    let name = self.last_install.clone().unwrap_or_default();
                    let (nkind, text) = install_result(
                        self.settings.lang == "ru",
                        &name,
                        code,
                        &self.status.service,
                    );
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Manual {
                    let name = self.last_manual.clone().unwrap_or_default();
                    let (nkind, text) =
                        manual_result(self.settings.lang == "ru", &name, code);
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::StopBypass {
                    // Result as a non-blocking notification; no popup to close.
                    let stopped = !self.status.winws && self.status.service == "not_installed";
                    let (nkind, text) = stop_bypass_result(
                        self.settings.lang == "ru",
                        code,
                        stopped,
                        self.stop_bypass_had_service,
                    );
                    self.notify(nkind, text);
                    self.refresh_status_soon();
                    self.refresh_tray_tip();
                    return;
                }
                if kind == OpKind::Diagnostics {
                    let raw = self.diag_raw.take().unwrap_or_default();
                    self.diag_reply = None;
                    let mut body = self.diagnostics_body(&raw, code);
                    body.push_str("\n\n");
                    body.push_str(&self.diagnostics_extra_body());
                    let title = self.lv("Диагностика", "Diagnostics");
                    let close = self.lv("Закрыть", "Close");
                    self.modal = Some(Modal {
                        title,
                        body,
                        cmds: vec![(close, ModalCmd::Close)],
                    });
                    self.refresh_tray_tip();
                    return;
                }
                let (title, mut body) = self.result_text(kind);
                if code != 0 {
                    body.push_str(&format!(
                        "\n\n{}{}.",
                        self.l("Код завершения: ", "Exit code: "),
                        code
                    ));
                }
                let mut cmds = vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)];
                if kind == OpKind::Update {
                    if let Some(remote) = self.remote_new.clone() {
                        cmds.insert(
                            0,
                            (
                                self.lv("Скачать и установить", "Download and install"),
                                ModalCmd::ApplyUpdate(remote),
                            ),
                        );
                    }
                }
                self.modal = Some(Modal {
                    title,
                    body,
                    cmds,
                });
                self.refresh_tray_tip();
            }
            Msg::HideFilesChecked { result } => {
                self.handle_hide_files_checked(result);
            }
            Msg::HideToggleDone {
                enable,
                source,
                ok,
                error,
                warning,
            } => {
                self.handle_hide_toggle_done(enable, source, ok, error, warning);
            }
            Msg::TgProxyInstallDone { result, auto } => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(o) => {
                        self.note_github_ok();
                        self.tg_remote_error = None;
                        self.tg_notified_version = None;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy {}: version={}, sha256={}, backup={}, was_running={}, restarted={}, rolled_back={}",
                            if auto { "auto-updated" } else { "installed" },
                            o.version,
                            o.sha256,
                            o.backup_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into()),
                            o.was_running,
                            o.restarted,
                            o.rolled_back
                        ));
                        self.tgproxy_reload_all();
                        if o.rolled_back {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Новая версия tg-ws-proxy не запустилась; автоматически восстановлена предыдущая версия {}.",
                                    o.version
                                )
                            } else {
                                format!(
                                    "The new tg-ws-proxy version failed to start; the previous version {} was restored automatically.",
                                    o.version
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else if o.was_running && !o.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "tg-ws-proxy обновлён до версии {}, но не запустился автоматически. Запустите его вручную или верните предыдущую версию в разделе «Официальный клиент».",
                                    o.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy was updated to {}, but did not start automatically. Start it manually or restore the previous version in “Official client”.",
                                    o.version
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let reinstalled = !o.rolled_back
                                && o.previous_version.as_deref() == Some(o.version.as_str());
                            let text = if auto {
                                if self.settings.lang == "ru" {
                                    format!("tg-ws-proxy обновлён до версии {}.", o.version)
                                } else {
                                    format!("tg-ws-proxy updated to {}.", o.version)
                                }
                            } else if reinstalled {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy переустановлен. Версия {}.",
                                        o.version
                                    )
                                } else {
                                    format!("tg-ws-proxy reinstalled. Version {}.", o.version)
                                }
                            } else if o.backup_path.is_some() {
                                if self.settings.lang == "ru" {
                                    format!(
                                        "tg-ws-proxy обновлён до версии {}. Предыдущая версия сохранена в резервных.",
                                        o.version
                                    )
                                } else {
                                    format!(
                                        "tg-ws-proxy updated to {}. The previous version was saved as a backup.",
                                        o.version
                                    )
                                }
                            } else if self.settings.lang == "ru" {
                                format!("tg-ws-proxy установлен. Версия {}.", o.version)
                            } else {
                                format!("tg-ws-proxy installed. Version {}.", o.version)
                            };
                            if auto {
                                self.notify_background(NoticeKind::Success, text);
                            } else {
                                self.notify(NoticeKind::Success, text);
                            }
                        }
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_tg_log(&format!(
                            "[{}] tg-ws-proxy install {}: {e}",
                            if cancelled { "INFO" } else { "ERROR" },
                            if cancelled { "cancelled" } else { "failed" }
                        ));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(
                            if cancelled {
                                NoticeKind::Info
                            } else {
                                NoticeKind::Error
                            },
                            msg,
                        );
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyChecked { result, manual } => {
                if manual {
                    self.tgproxy_finish_busy();
                }
                match result {
                Ok(release) => {
                    self.note_github_ok();
                    self.tg_remote_error = None;
                    let has_update = self
                        .tg_installed
                        .as_ref()
                        .map(|i| tgproxy::is_newer(&i.version, &release.version))
                        .unwrap_or(false);
                    self.tg_remote = Some(release.clone());
                    self.push_tg_log(&format!(
                        "[INFO] tg-ws-proxy update check: latest={}, installed={}, update={}",
                        release.version,
                        self.tg_installed
                            .as_ref()
                            .map(|i| i.version.as_str())
                            .unwrap_or("-"),
                        has_update
                    ));
                    if manual {
                        if has_update {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Доступно обновление tg-ws-proxy: {}.",
                                    release.version
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy update available: {}.",
                                    release.version
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Обновлений tg-ws-proxy нет: установлена актуальная версия.",
                                    "No tg-ws-proxy updates: the latest version is installed.",
                                ),
                            );
                        }
                    } else if has_update
                        && self.settings.tgproxy_update_mode != "auto"
                        && self.tg_notified_version.as_deref() != Some(release.version.as_str())
                    {
                        self.tg_notified_version = Some(release.version.clone());
                        let text = if self.settings.lang == "ru" {
                            format!(
                                "Доступно обновление tg-ws-proxy: {}.",
                                release.version
                            )
                        } else {
                            format!(
                                "tg-ws-proxy update available: {}.",
                                release.version
                            )
                        };
                        self.notify(NoticeKind::Info, text);
                    }
                }
                Err(e) => {
                    if e == "github_unreachable" {
                        self.note_github_unavailable();
                    } else if manual {
                        self.note_github_ok();
                    }
                    self.tg_remote_error = Some(e.clone());
                    self.push_tg_log(&format!("[ERROR] tg-ws-proxy update check failed: {e}"));
                    if manual {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
                }
            }
            Msg::TgProxyActionDone { action, result } => {
                self.tgproxy_finish_busy();
                self.tgproxy_refresh_state();
                match result {
                    Ok(()) => {
                        let (ru_txt, en_txt) = match action {
                            TgProxyAction::Start => {
                                ("tg-ws-proxy запущен.", "tg-ws-proxy started.")
                            }
                            TgProxyAction::Stop => {
                                ("tg-ws-proxy остановлен.", "tg-ws-proxy stopped.")
                            }
                            TgProxyAction::Restart => (
                                "tg-ws-proxy перезапущен.",
                                "tg-ws-proxy restarted.",
                            ),
                            TgProxyAction::StopExternal => (
                                "Другой экземпляр TgWsProxy остановлен.",
                                "The other TgWsProxy instance was stopped.",
                            ),
                        };
                        self.push_tg_log(&format!("[INFO] {ru_txt}"));
                        self.notify(
                            NoticeKind::Success,
                            if self.settings.lang == "ru" {
                                ru_txt.to_string()
                            } else {
                                en_txt.to_string()
                            },
                        );
                    }
                    Err(e) => {
                        let msg = if e == "port_busy" {
                            self.tgproxy_port_busy_text()
                        } else {
                            self.tgproxy_error_text(&e)
                        };
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy action failed: {e}"));
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::TgProxyRollbackDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(outcome) => {
                        let version = outcome.version;
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy rolled back to version {version} (was_running={}, restarted={}).",
                            outcome.was_running, outcome.restarted
                        ));
                        self.tgproxy_reload_all();
                        self.tg_remote_error = None;
                        if outcome.was_running && !outcome.restarted {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Версия tg-ws-proxy возвращена: {version}, но клиент не запустился автоматически. Запустите его вручную."
                                )
                            } else {
                                format!(
                                    "tg-ws-proxy version {version} was restored, but the client did not start automatically. Start it manually."
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Версия tg-ws-proxy возвращена: {version}.")
                            } else {
                                format!("tg-ws-proxy version restored: {version}.")
                            };
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy rollback failed: {e}"));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyRemoveDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(()) => {
                        self.push_tg_log("[INFO] tg-ws-proxy module removed.");
                        self.tg_remote = None;
                        self.tg_remote_error = None;
                        self.tg_integrity = None;
                        self.tg_notified_version = None;
                        self.tgproxy_reload_all();
                        let text = self.lv(
                            "Официальный клиент tg-ws-proxy удалён вместе с резервными версиями, журналом и отчётом целостности. Общие настройки Telegram-прокси сохранены.",
                            "The official tg-ws-proxy client was removed together with backups, log and integrity report. Shared Telegram proxy settings are kept.",
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_tg_log(&format!("[ERROR] tg-ws-proxy removal failed: {e}"));
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                        self.tgproxy_refresh_state();
                    }
                }
            }
            Msg::TgProxyIntegrityDone(result) => {
                self.tgproxy_finish_busy();
                match result {
                    Ok(r) => {
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy integrity check: status={}, version={}, expected={}, actual={}",
                            r.status, r.version, r.expected_sha256, r.actual_sha256
                        ));
                        self.tg_integrity = Some(r.clone());
                        if r.has_issues() {
                            let text = if self.settings.lang == "ru" {
                                format!(
                                    "Проверка целостности: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            } else {
                                format!(
                                    "Integrity check: {}.",
                                    self.tgproxy_integrity_issue_text(&r)
                                )
                            };
                            self.notify(NoticeKind::Warning, text);
                        } else {
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности tg-ws-proxy: без отличий.",
                                    "tg-ws-proxy integrity check: no differences.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_tg_log(&format!(
                            "[ERROR] tg-ws-proxy integrity check failed: {e}"
                        ));
                        self.notify(
                            NoticeKind::Error,
                            self.lv(
                                "Не удалось проверить целостность tg-ws-proxy.",
                                "Could not check tg-ws-proxy integrity.",
                            ),
                        );
                    }
                }
            }
            Msg::TgProxyAutoIntegrity(r) => {
                self.push_tg_log(&format!(
                    "[INFO] Background tg-ws-proxy integrity check: status={}, version={}",
                    r.status, r.version
                ));
                self.tg_integrity = Some(r.clone());
                if r.has_issues() {
                    let text = if self.settings.lang == "ru" {
                        format!(
                            "Проверка целостности: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    } else {
                        format!(
                            "Integrity check: {}.",
                            self.tgproxy_integrity_issue_text(&r)
                        )
                    };
                    self.notify(NoticeKind::Warning, text);
                }
            }
            Msg::TgProxyLogLine(line) => {
                let bad_handshake = is_native_bad_handshake_line(&line);
                if let Some(entry) = LogEntry::from_plain(&line) {
                    self.tg_log_push(entry, false);
                } else {
                    self.tg_log_push(LogEntry::from_proxy_line(&line), false);
                }
                if bad_handshake {
                    self.note_tg_bad_handshake();
                }
            }
            Msg::TgProxySwitchDone {
                target,
                was_running,
                result,
            } => {
                self.tgproxy_finish_busy();
                self.tgproxy_refresh_state();
                match result {
                    Ok(()) => {
                        if target == "native" && was_running {
                            match self.tgproxy_native_start() {
                                Ok(()) => {
                                    self.push_tg_log(
                                        "[INFO] Switched to the native Telegram proxy engine and started it.",
                                    );
                                    self.notify(
                                        NoticeKind::Success,
                                        self.lv(
                                            "Движок переключён на нативный, прокси запущен.",
                                            "Switched to the native engine and started the proxy.",
                                        ),
                                    );
                                }
                                Err(e) => {
                                    let msg = self.tgproxy_error_text(&e);
                                    self.notify(NoticeKind::Error, msg);
                                }
                            }
                        } else if target == "official" && was_running {
                            if self.tg_present {
                                let lang = self.settings.lang.clone();
                                let _ = tgproxy::ensure_official_config(&lang);
                                self.tgproxy_spawn_action(TgProxyAction::Start);
                            } else {
                                self.notify(
                                    NoticeKind::Warning,
                                    self.lv(
                                        "Официальный клиент tg-ws-proxy не установлен. Скачайте его, чтобы запустить.",
                                        "The official tg-ws-proxy client is not installed. Download it to start it.",
                                    ),
                                );
                            }
                        } else {
                            let text = if self.settings.lang == "ru" {
                                format!("Движок Telegram-прокси переключён: {target}.")
                            } else {
                                format!("Telegram proxy engine switched: {target}.")
                            };
                            self.notify(NoticeKind::Info, text);
                        }
                    }
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.push_tg_log(&format!(
                            "[ERROR] Telegram proxy engine switch failed: {e}"
                        ));
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiStage(code) => {
                let stage = native_stage_text(&code, self.settings.lang == "ru");
                self.dpi_stage = stage.clone();
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    let t = code.test_id();
                    if self.dpi_run_tests.contains(&t) && self.dpi_current_test != Some(t) {
                        if let Some(prev) = self.dpi_current_test {
                            if prev != t {
                                self.dpi_completed_weight += Self::dpi_weight(prev);
                            }
                        }
                        self.dpi_current_test = Some(t);
                        self.dpi_local_frac = 0.0;
                    }
                    self.dpi_refresh_progress();
                } else if self.dpi_running {
                    self.busy_label = stage;
                }
            }
            Msg::DpiProgress {
                test,
                done,
                total,
                label,
            } => {
                self.dpi_progress = Some((done, total, label.clone()));
                if self.dpi_running && self.settings.dpi_engine == "native" {
                    if self.dpi_run_tests.contains(&test) {
                        if self.dpi_current_test != Some(test) {
                            if let Some(prev) = self.dpi_current_test {
                                if prev != test {
                                    self.dpi_completed_weight += Self::dpi_weight(prev);
                                }
                            }
                            self.dpi_current_test = Some(test);
                            self.dpi_local_frac = 0.0;
                        }
                        if test == 5 {
                            let frac = if total > 0 {
                                (done as f32 / total as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let lower = label.to_lowercase();
                            if lower.contains("upload") || lower.contains("загруз") {
                                if frac > self.dpi_tg_ul_frac {
                                    self.dpi_tg_ul_frac = frac;
                                }
                            } else if frac > self.dpi_tg_dl_frac {
                                self.dpi_tg_dl_frac = frac;
                            }
                            self.dpi_local_frac =
                                ((self.dpi_tg_dl_frac + self.dpi_tg_ul_frac) * 0.5)
                                    .clamp(0.0, 1.0);
                        } else {
                            let frac = Self::dpi_phase_frac(test, &label, done, total);
                            if frac > self.dpi_local_frac {
                                self.dpi_local_frac = frac;
                            }
                        }
                        self.dpi_refresh_progress();
                    }
                }
            }
            Msg::DpiLine { line, official } => {
                if official {
                    self.dpi_official_log_push(line);
                } else {
                    self.dpi_log_push(line);
                }
            }
            Msg::DpiNativeLine(event) => {
                let line = native_event_text(&event, self.settings.lang == "ru");
                self.dpi_log_push(line);
            }
            Msg::DpiDone(result) => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                match result {
                    Ok(report) => {
                        let cancelled = report.cancelled;
                        let report_path = self.dpi_save_native_report(&report, elapsed);
                        let started = self.dpi_run_started_text.clone();
                        let tests = self.dpi_run_tests_text.clone();
                        let verdict = dpi_report::native_verdict(&report);
                        let entry = dpi_report::HistoryEntry {
                            id: Self::dpi_new_history_id("native"),
                            started: started.clone(),
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests: tests.clone(),
                            verdict,
                            report_path: report_path
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string()),
                            exit_code: None,
                            native: Some(report.clone()),
                            official: None,
                        };
                        self.dpi_report_header = Some(DpiReportHeader {
                            started,
                            duration_s: elapsed,
                            engine: "native".into(),
                            tests,
                            report_path: report_path.clone(),
                        });
                        self.dpi_report = Some(report);
                        self.dpi_official_report = None;
                        self.dpi_official_code = None;
                        self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                        self.dpi_store_history(entry);
                        if cancelled {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка остановлена", "check stopped"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check cancelled.");
                            self.notify(
                                NoticeKind::Info,
                                self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                            );
                        } else {
                            self.dpi_log_push(format!(
                                "── {} · {} ({:.1} {}) ──",
                                core::now_string(),
                                self.lv("проверка завершена", "check finished"),
                                elapsed,
                                unit
                            ));
                            self.push_dpi_log("[DPI] Native DPI check finished.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка DPI завершена.",
                                    "DPI check finished.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.dpi_log_push(format!(
                            "── {} · {} ──",
                            core::now_string(),
                            self.lv("ошибка проверки", "check error")
                        ));
                        self.push_dpi_log(&format!("[ERROR] DPI native check failed: {e}"));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiOfficialDone { code, error } => {
                self.dpi_running = false;
                self.dpi_cancel.store(false, Ordering::SeqCst);
                self.dpi_child_pid.store(0, Ordering::SeqCst);
                self.dpi_stage.clear();
                self.dpi_progress = None;
                self.dpi_finish_busy();
                self.dpi_official_code = Some(code);
                let elapsed = self
                    .dpi_started_at
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.0);
                let unit = "s";
                let had_error = error.is_some();
                if let Some(e) = error {
                    self.dpi_log_push(format!(
                        "── {} · {} ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!("[ERROR] DPI official module failed: {e}"));
                    let msg = self.dpi_error_text(&e);
                    self.notify(NoticeKind::Error, msg);
                } else if code == -1 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка остановлена", "check stopped"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module run cancelled.");
                    self.notify(
                        NoticeKind::Info,
                        self.lv("Проверка DPI остановлена.", "DPI check stopped."),
                    );
                } else if code == 0 {
                    self.dpi_log_push(format!(
                        "── {} · {} ({:.1} {}) ──",
                        core::now_string(),
                        self.lv("проверка завершена", "check finished"),
                        elapsed,
                        unit
                    ));
                    self.push_dpi_log("[DPI] Official DPI module finished (exit 0).");
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Проверка DPI официальным модулем завершена.",
                            "DPI check by the official module finished.",
                        ),
                    );
                    if self.tab == Tab::Dpi {
                        self.dpi_log_expanded = true;
                        self.request_nav_scroll("dpi_log");
                    }
                } else {
                    self.dpi_log_push(format!(
                        "── {} · {} (код {code}) ──",
                        core::now_string(),
                        self.lv("ошибка официального модуля", "official module error")
                    ));
                    self.push_dpi_log(&format!(
                        "[WARN] Official DPI module exited with code {code}."
                    ));
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            &format!("Официальный модуль DPI завершился с кодом {code}."),
                            &format!("The official DPI module exited with code {code}."),
                        ),
                    );
                }
                let footer_state = if had_error {
                    self.lv("ошибка официального модуля", "official module error")
                } else if code == -1 {
                    self.lv("проверка остановлена", "check stopped")
                } else if code == 0 {
                    self.lv("проверка завершена", "check finished")
                } else {
                    self.lv(
                        &format!("ошибка официального модуля (код {code})"),
                        &format!("official module error (code {code})"),
                    )
                };
                self.dpi_official_log_push(format!(
                    "── {} · {} ({:.1} {}) ──",
                    core::now_string(),
                    footer_state,
                    elapsed,
                    unit
                ));
                let report_file_text = self
                    .dpi_run_report_path
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p).ok());
                let report_exists = self
                    .dpi_run_report_path
                    .as_ref()
                    .map(|p| p.is_file())
                    .unwrap_or(false);
                let source_text = match &report_file_text {
                    Some(text) => text.clone(),
                    None => self.dpi_official_log.join("\n"),
                };
                let parsed = dpi_report::parse_official_report(&source_text);
                let mut parsed_ui = parsed.clone();
                if code == -1 {
                    parsed_ui.verdict = "cancelled".into();
                }
                self.dpi_official_report = if parsed_ui.sections.is_empty() {
                    None
                } else {
                    Some(parsed_ui)
                };
                self.dpi_report = None;
                self.dpi_result_gen = self.dpi_result_gen.wrapping_add(1);
                self.dpi_report_header = Some(DpiReportHeader {
                    started: self.dpi_run_started_text.clone(),
                    duration_s: elapsed,
                    engine: "official".into(),
                    tests: self.dpi_run_tests_text.clone(),
                    report_path: self.dpi_run_report_path.clone(),
                });
                if !had_error && (code == 0 || code == -1 || report_exists || !parsed.sections.is_empty())
                {
                    let verdict = if code == -1 {
                        "cancelled".to_string()
                    } else if parsed.verdict.is_empty() {
                        if code == 0 {
                            "unknown".to_string()
                        } else {
                            "error".to_string()
                        }
                    } else {
                        parsed.verdict.clone()
                    };
                    let entry = dpi_report::HistoryEntry {
                        id: Self::dpi_new_history_id("official"),
                        started: self.dpi_run_started_text.clone(),
                        duration_s: elapsed,
                        engine: "official".into(),
                        tests: self.dpi_run_tests_text.clone(),
                        verdict,
                        report_path: self
                            .dpi_run_report_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().to_string()),
                        exit_code: Some(code),
                        native: None,
                        official: Some(parsed),
                    };
                    self.dpi_store_history(entry);
                } else {
                    self.dpi_autoclean_storage();
                }
            }
            Msg::DpiAutoUpdate(active) => {
                if active {
                    if !self.busy && !self.dpi_running && !self.dpi_busy {
                        self.busy = true;
                        self.busy_kind = BusyKind::Op;
                        self.busy_label = self.lv(
                            "Автообновление официального модуля DPI-детектора…",
                            "Auto-updating the official DPI detector module…",
                        );
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                        self.dpi_auto_ui_busy = true;
                    }
                } else if self.dpi_auto_ui_busy {
                    self.dpi_auto_ui_busy = false;
                    if !self.dpi_running
                        && !self.dpi_busy
                        && self.busy_kind == BusyKind::Op
                        && self.progress_stage.is_none()
                    {
                        self.busy = false;
                        self.busy_kind = BusyKind::Idle;
                        self.busy_label.clear();
                        self.progress = None;
                        self.progress_view = 0.0;
                        self.progress_stage = None;
                    }
                }
            }
            Msg::DpiCheckDone { result, manual } => {
                if manual {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok(rel) => {
                        self.note_github_ok();
                        let has_update = self
                            .dpi_installed
                            .as_ref()
                            .map(|i| dpi::is_newer(&i.version, &rel.version))
                            .unwrap_or(false);
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector update check: latest={}, installed={}, update={}, manual={manual}",
                            rel.version,
                            self.dpi_installed
                                .as_ref()
                                .map(|i| i.version.as_str())
                                .unwrap_or("-"),
                            has_update
                        ));
                        self.dpi_remote = Some(rel.clone());
                        self.dpi_remote_error = None;
                        if manual {
                            let text = if has_update {
                                self.lv(
                                    &format!("Доступна новая версия DPI Detector: {}.", rel.version),
                                    &format!("New DPI Detector version available: {}.", rel.version),
                                )
                            } else {
                                self.lv(
                                    &format!("Установлена актуальная версия DPI Detector: {}.", rel.version),
                                    &format!("DPI Detector is up to date: {}.", rel.version),
                                )
                            };
                            self.notify(NoticeKind::Info, text);
                        } else if has_update
                            && self.settings.dpi_update_mode != "auto"
                            && self.dpi_notified_version.as_deref()
                                != Some(rel.version.as_str())
                        {
                            self.dpi_notified_version = Some(rel.version.clone());
                            let text = self.lv(
                                &format!("Доступно обновление DPI Detector: {}.", rel.version),
                                &format!("DPI Detector update available: {}.", rel.version),
                            );
                            self.notify(NoticeKind::Info, text);
                        }
                    }
                    Err(e) => {
                        if e == "github_unreachable" {
                            self.note_github_unavailable();
                        } else if manual {
                            self.note_github_ok();
                        }
                        self.dpi_remote_error = Some(e.clone());
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector update check failed: {e} (manual={manual})"
                        ));
                        if manual {
                            let msg = self.dpi_error_text(&e);
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                }
            }
            Msg::DpiInstallDone { result, auto } => {
                if !auto {
                    self.dpi_finish_busy();
                }
                match result {
                    Ok((version, backup)) => {
                        self.dpi_present = true;
                        self.dpi_remote_error = None;
                        self.dpi_integrity = None;
                        self.dpi_notified_version = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector official module installed: version={version}, backup={}, auto={auto}",
                            backup
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|| "-".into())
                        ));
                        let text = if auto {
                            self.lv(
                                &format!(
                                    "Официальный модуль DPI Detector обновлён автоматически: {version}."
                                ),
                                &format!(
                                    "Official DPI Detector module updated automatically: {version}."
                                ),
                            )
                        } else {
                            self.lv(
                                &format!("Официальный модуль DPI Detector установлен: {version}."),
                                &format!("Official DPI Detector module installed: {version}."),
                            )
                        };
                        if auto {
                            self.notify_background(NoticeKind::Success, text);
                        } else {
                            self.notify(NoticeKind::Success, text);
                        }
                    }
                    Err(e) => {
                        let cancelled = e == "cancelled";
                        self.push_dpi_log(&format!(
                            "[{}] DPI Detector install {}: {e} (auto={auto})",
                            if cancelled { "INFO" } else { "ERROR" },
                            if cancelled { "cancelled" } else { "failed" }
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(
                            if cancelled {
                                NoticeKind::Info
                            } else {
                                NoticeKind::Error
                            },
                            msg,
                        );
                    }
                }
            }
            Msg::DpiRollbackDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(version) => {
                        self.dpi_integrity = None;
                        self.dpi_reload_all();
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector module rolled back to {version}."
                        ));
                        let text = self.lv(
                            &format!("Версия официального модуля DPI Detector восстановлена: {version}."),
                            &format!("Official DPI Detector module restored: {version}."),
                        );
                        self.notify(NoticeKind::Success, text);
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector rollback failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiRemoveDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok(()) => {
                        self.dpi_present = false;
                        self.dpi_installed = None;
                        self.dpi_backups.clear();
                        self.dpi_integrity = None;
                        self.dpi_remote = None;
                        self.dpi_remote_error = None;
                        self.dpi_present = dpi::is_installed();
                        self.push_dpi_log("[INFO] Official DPI Detector module removed.");
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Официальный модуль DPI Detector удалён.",
                                "Official DPI Detector module removed.",
                            ),
                        );
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector removal failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::DpiIntegrityDone(result) => {
                self.dpi_finish_busy();
                match result {
                    Ok((ok, expected, actual)) => {
                        self.dpi_integrity = dpi::load_integrity().or(Some(
                            dpi::IntegrityInfo {
                                ok,
                                expected: expected.clone(),
                                actual: actual.clone(),
                                checked_at: core::now_string(),
                            },
                        ));
                        if ok {
                            self.push_dpi_log("[INFO] DPI Detector module integrity check: OK.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Проверка целостности официального модуля DPI Detector: без отличий.",
                                    "Official DPI Detector module integrity check: no differences.",
                                ),
                            );
                        } else {
                            self.push_dpi_log(&format!(
                                "[ERROR] DPI Detector module integrity mismatch: expected={expected}, actual={actual}"
                            ));
                            self.notify(
                                NoticeKind::Warning,
                                self.lv(
                                    "Целостность официального модуля DPI Detector нарушена. Установите его заново.",
                                    "Official DPI Detector module integrity mismatch. Reinstall it.",
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        self.push_dpi_log(&format!(
                            "[ERROR] DPI Detector integrity check failed: {e}"
                        ));
                        let msg = self.dpi_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            Msg::TestBegin { mode, auto } => {
                self.busy = true;
                self.busy_kind = BusyKind::Test;
                self.busy_label = self.lv("Идёт тест стратегий", "Running strategy tests");
                self.progress = Some(0.0);
                self.progress_view = 0.0;
                self.progress_stage = Some(ProgressStage::PreparingTest);
                self.results.clear();
                self.best = None;
                let dir = self.results_dir();
                self.test_files_before = core::list_result_files(&dir)
                    .into_iter()
                    .map(|f| f.name)
                    .collect();
                self.log.clear();
        self.log_gen = self.log_gen.wrapping_add(1);
                self.push_zapret_log(&format!(
                    "[TEST] {} ({})",
                    self.l("ТЕСТ СТРАТЕГИЙ", "STRATEGY TEST"),
                    test_mode_label(mode)
                ));
                if auto {
                    let msg = self.lv(
                        "[AUTO] Автоподбор стратегий: служба и запущенная стратегия будут остановлены.",
                        "[AUTO] Strategy auto-selection: the service and any running strategy will be stopped.",
                    );
                    self.push_zapret_log(&msg);
                }
            }
            Msg::TestDone {
                mode,
                auto,
                auto_as_service,
                cancelled,
                scores,
                restored,
            } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.results = scores;
                self.best = self.results.first().map(|s| s.name.clone());
                self.status = core::read_status(&self.env);
                self.record_test_run(mode);
                self.refresh_results();
                self.push_zapret_log(&format!(
                    "[TEST] {}: {} ({} {})",
                    self.l("завершён", "finished"),
                    if cancelled {
                        self.l("остановлен", "stopped")
                    } else {
                        self.l("успешно", "ok")
                    },
                    self.results.len(),
                    self.l("стратегий", "strategies")
                ));
                if cancelled {
                    let text = self.lv("Тест остановлен", "Test stopped");
                    if auto {
                        self.notify_quiet(NoticeKind::Info, text);
                    } else {
                        self.toast(text);
                    }
                    return;
                }
                let title = match mode {
                    TestMode::All => self.lv("Общий тест", "Full test"),
                    TestMode::Standard => self.lv("HTTP-тест", "HTTP test"),
                    TestMode::Dpi => self.lv("DPI-тест", "DPI test"),
                };
                if self.results.is_empty() {
                    let text = format!(
                        "{}: {}",
                        title,
                        self.l(
                            "не удалось получить результаты теста",
                            "could not get test results"
                        )
                    );
                    if auto {
                        self.notify_quiet(NoticeKind::Warning, text);
                    } else {
                        // The dialog explains the failure; avoid a duplicate toast.
                        self.notify_quiet(NoticeKind::Warning, text);
                        self.modal = Some(Modal {
                            title: self.lv("Тест стратегий", "Strategy test"),
                            body: self.lv(
                                "Не удалось получить результаты теста. Проверьте лог, подключение к интернету и файлы zapret.",
                                "Could not get test results. Check the log, your network connection and the zapret files.",
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                    return;
                }
                let best = self.results.first().cloned().unwrap();
                let score_txt = |has: bool, v: f64| score_text(has, v);
                if auto {
                    self.notify_best_selection(&best.name, auto_as_service, true);
                }
                let result_text = format!(
                    "{}: {} — {} (HTTP: {}, DPI: {}, {}: {})",
                    title,
                    self.l("лучшая стратегия", "best strategy"),
                    best.name,
                    score_txt(best.has_t1, best.t1),
                    score_txt(best.has_t2, best.t2),
                    self.l("итог", "total"),
                    score_txt(true, best.total)
                );
                if auto {
                    self.notify_quiet(NoticeKind::Success, result_text);
                } else {
                    self.notify(NoticeKind::Success, result_text);
                }
                let entry = core::HistoryEntry {
                    ts: core::now_string(),
                    strategy: best.name.clone(),
                    t1: score_txt(best.has_t1, best.t1),
                    t2: score_txt(best.has_t2, best.t2),
                    total: format!("{:.0}%", best.total),
                };
                self.settings.history.insert(0, entry);
                if self.settings.history.len() > 100 {
                    self.settings.history.truncate(100);
                }
                self.save_settings();

                // The scheduled auto-select is silent: the result is stored in
                // the notification history and no modal is shown.
                if auto {
                    return;
                }

                let mut sb = format!(
                    "{}: {}\n\n",
                    self.l("Лучшая стратегия", "Best strategy"),
                    best.name
                );
                for s in &self.results {
                    sb.push_str(&format!(
                        "{}  |  {}  |  {}  |  {:.0}%\n",
                        s.name,
                        score_txt(s.has_t1, s.t1),
                        score_txt(s.has_t2, s.t2),
                        s.total
                    ));
                }
                sb.push('\n');
                sb.push_str(self.l(
                    "Тест завершён. Лучшая стратегия — с наибольшим суммарным результатом; она показана первой. В общем тесте, если стратегия не запустилась в одном из наборов, доля этого набора учитывается как 0%.",
                    "The test is complete. The best strategy is the one with the highest combined score; it is shown first. In a full test, if a strategy failed to run in one of the suites, that suite's share counts as 0%.",
                ));
                if restored {
                    sb.push_str("\n\n");
                    sb.push_str(self.l(
                        "Состояние обхода, которое было до теста, восстановлено. Чтобы переключиться на лучшую стратегию, нажмите «Службой» или «Включить стратегию»; «Закрыть» оставит как было.",
                        "The bypass state from before the test has been restored. To switch to the best strategy, use «As service» or «Enable strategy»; «Close» leaves it as it was.",
                    ));
                }
                // Offer to apply the best strategy straight from the result.
                let mut cmds = vec![
                    (
                        self.lv("Службой", "As service"),
                        ModalCmd::SwitchService(best.name.clone()),
                    ),
                    (
                        self.lv("Включить стратегию", "Enable strategy"),
                        ModalCmd::RunAfterStopService(best.name.clone()),
                    ),
                ];
                cmds.push((self.lv("Закрыть", "Close"), ModalCmd::Close));
                self.modal = Some(Modal {
                    title,
                    body: sb,
                    cmds,
                });
            }
            Msg::UpdateCheck {
                local,
                remote,
                interactive,
                github_offline,
            } => {
                if interactive {
                    self.clear_progress();
                    self.busy = false;
                    self.busy_kind = BusyKind::Idle;
                    self.shared.op_busy.store(false, Ordering::SeqCst);
                }
                if !self.env.valid() {
                    self.update_state = UpdateState::Disabled;
                    self.remote_new = None;
                    return;
                }
                if github_offline {
                    self.update_state = UpdateState::Error;
                    self.remote_new = None;
                    self.note_github_unavailable();
                    return;
                }
                let remote = match remote {
                    Some(r) => r,
                    None => {
                        // GitHub answered but the version could not be read
                        // (HTTP error, empty body): not a connectivity outage.
                        self.note_github_ok();
                        self.update_state = UpdateState::Error;
                        if interactive {
                            self.modal = Some(Modal {
                                title: self.lv("Проверка обновлений", "Check for updates"),
                                body: self.lv(
                                    "Не удалось проверить обновления: GitHub вернул некорректный ответ.",
                                    "Could not check for updates: GitHub returned an invalid response.",
                                ),
                                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                            });
                        }
                        return;
                    }
                };
                self.note_github_ok();
                if core::version_newer(&local, &remote) {
                    self.remote_new = Some(remote.clone());
                    self.update_state = UpdateState::Available;
                    if !interactive {
                        match self.settings.update_mode.as_str() {
                            "auto" => {
                                // The background update worker stages and
                                // installs this release on its own; the UI only
                                // reflects the state it reports.
                                if update::hold_version().as_deref() == Some(remote.as_str()) {
                                    self.push_zapret_log(&format!(
                                        "[AUTO] {} ({remote})",
                                        self.l(
                                            "Автообновление приостановлено после возврата версии.",
                                            "Auto-update is paused after a version rollback."
                                        )
                                    ));
                                }
                                return;
                            }
                            "notify" => {
                                if self.notified_remote.as_deref() != Some(remote.as_str()) {
                                    self.notified_remote = Some(remote.clone());
                                    let text = format!(
                                        "{}{}. {}",
                                        self.l("Доступно обновление ", "Update available "),
                                        remote,
                                        self.l(
                                            "Откройте «Настройки zapret → Обновления и бэкапы», чтобы установить.",
                                            "Open “zapret settings → Updates and backups” to install it."
                                        )
                                    );
                                    self.notify(NoticeKind::Info, text);
                                }
                                return;
                            }
                            _ => {}
                        }
                    }
                    if interactive {
                        self.modal = Some(Modal {
                            title: self.lv("Обновление", "Update"),
                            body: format!(
                                "{}{}\n{}{}\n\n{}",
                                self.l("Доступна версия: ", "New version available: "),
                                remote,
                                self.l("Установлена: ", "Installed: "),
                                local,
                                self.l(
                                    "Нажмите «Обновить», чтобы скачать и установить.",
                                    "Click «Update» to download and install it."
                                )
                            ),
                            cmds: vec![
                                (self.lv("Закрыть", "Close"), ModalCmd::Close),
                                (
                                    self.lv("Обновить", "Update"),
                                    ModalCmd::ApplyUpdate(remote.clone()),
                                ),
                            ],
                        });
                    }
                } else {
                    self.remote_new = None;
                    self.update_state = UpdateState::UpToDate;
                    if interactive {
                        self.modal = Some(Modal {
                            title: self.lv("Проверка обновлений", "Check for updates"),
                            body: format!(
                                "{}{}\n{}{}\n\n{}",
                                self.l("Установленная версия: ", "Installed version: "),
                                local,
                                self.l("Последняя версия: ", "Latest version: "),
                                remote,
                                self.l("Обновлений нет.", "You are up to date.")
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                }
            }
            Msg::UpdateProgress { value, stage, auto } => {
                if auto {
                    self.auto_progress = Some(value);
                    self.update_state = UpdateState::Downloading;
                    self.progress_stage = Some(ProgressStage::Update(stage));
                } else {
                    self.progress = Some(value);
                    self.progress_stage = Some(ProgressStage::Update(stage));
                }
            }
            Msg::UpdatePrepared { plan, auto } => {
                let reinstall = plan.reinstall;
                self.update_prepping = false;
                self.reinstall_prepping = false;
                self.auto_progress = None;
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                if reinstall {
                    // A reinstall is not an update: do not mark an update as
                    // ready, do not touch the update badge or the version hold.
                    let keep_lists = plan.preserve_user_lists;
                    self.pending_plan = Some(plan);
                    self.pending_auto = false;
                    self.push_zapret_log(if keep_lists {
                        "[INFO] Reinstall staged (user lists kept); closing to apply it."
                    } else {
                        "[INFO] Reinstall staged (user lists removed); closing to apply it."
                    });
                } else {
                    self.remote_new = Some(plan.new_version.clone());
                    self.update_state = if auto {
                        UpdateState::Waiting
                    } else {
                        UpdateState::Ready
                    };
                    self.pending_plan = Some(plan);
                    self.pending_auto = auto;
                    tray::set_pending_update(true);
                    // The user (or the auto flow) accepted this release.
                    update::clear_hold();
                    self.push_zapret_log(if auto {
                        "[AUTO] Update staged; waiting for a safe moment."
                    } else {
                        "[INFO] Update staged; closing to apply it."
                    });
                }
            }
            Msg::UpdatePrepareFailed { error, auto } => {
                let was_reinstall = self.reinstall_prepping;
                self.update_prepping = false;
                self.reinstall_prepping = false;
                self.auto_progress = None;
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                let ru = self.settings.lang == "ru";
                if was_reinstall {
                    let text = reinstall_error_text(&error, ru);
                    self.push_zapret_log(&format!("[ERROR] reinstall prepare failed: {error}"));
                    if error != "github" {
                        self.notify(NoticeKind::Error, text);
                    }
                } else {
                    self.update_state = UpdateState::Error;
                    let text = update_error_text(&error, ru);
                    self.push_zapret_log(&format!("[ERROR] update prepare failed: {error}"));
                    // A GitHub outage is already reported once by note_github_unavailable.
                    if error != "github" && (!auto || self.settings.update_mode == "auto") {
                        self.notify(NoticeKind::Error, text);
                    }
                }
            }
            Msg::AutoUpdateStaged { version } => {
                self.auto_progress = None;
                self.push_zapret_log(&format!(
                    "[AUTO] {} {version}. {}",
                    self.l("Обновление подготовлено:", "Update staged:"),
                    self.l(
                        "Установится, когда приложение не используется.",
                        "It will install when the app is not in use."
                    )
                ));
                if !self.update_prepping && self.pending_plan.is_none() {
                    self.update_state = UpdateState::Waiting;
                    self.remote_new = Some(version);
                }
            }
            Msg::AutoUpdateCancelled => {
                self.auto_progress = None;
                self.shared.auto_staged.store(false, Ordering::SeqCst);
                self.push_zapret_log("[AUTO] Staged update cancelled.");
                // A manual update may have superseded the automatic one; do
                // not overwrite the state of that in-flight manual install.
                if !self.update_prepping && self.pending_plan.is_none() {
                    tray::set_pending_update(false);
                    if self.remote_new.is_some() {
                        self.update_state = UpdateState::Available;
                    } else if self.settings.update_check {
                        self.update_state = UpdateState::UpToDate;
                    }
                }
            }
            Msg::ManagerChecked { result, manual } => {
                self.manager_last_check = Some(core::now_string());
                match result {
                    Ok(rel) => {
                        if update::manager_version_newer(core::APP_VERSION, &rel.version) {
                            let changed = self
                                .manager_remote
                                .as_ref()
                                .map(|r| r.version != rel.version)
                                .unwrap_or(true);
                            self.manager_remote = Some(rel.clone());
                            self.manager_error = None;
                            self.manager_update_state = ManagerUpdateState::Available;
                            if changed {
                                self.push_app_log(&format!(
                                    "[UPDATE] ZapretDeck update available: v{} -> v{}",
                                    core::APP_VERSION, rel.version
                                ));
                            }
                            if manual && self.settings.manager_update_mode == "auto" {
                                self.start_manager_download(rel, true, false);
                            } else if (manual
                                || self.settings.manager_update_mode == "notify")
                                && self.manager_notified_version.as_deref()
                                    != Some(rel.version.as_str())
                            {
                                self.manager_notified_version = Some(rel.version.clone());
                                let text = self.lv(
                                    &format!(
                                        "Доступно обновление ZapretDeck v{}.",
                                        rel.version
                                    ),
                                    &format!(
                                        "ZapretDeck update v{} is available.",
                                        rel.version
                                    ),
                                );
                                self.notify(NoticeKind::Info, text);
                            }
                        } else {
                            // A successful manual check is useful feedback even
                            // when automatic checks are switched off. Switching
                            // the mode off later resets the state to Disabled.
                            self.manager_update_state = ManagerUpdateState::UpToDate;
                            self.manager_error = None;
                            if manual {
                                self.notify_quiet(
                                    NoticeKind::Success,
                                    self.lv(
                                        &format!(
                                            "Установлена последняя версия ZapretDeck (v{}).",
                                            core::APP_VERSION
                                        ),
                                        &format!(
                                            "The latest ZapretDeck version is installed (v{}).",
                                            core::APP_VERSION
                                        ),
                                    ),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        self.manager_update_state = ManagerUpdateState::Error;
                        self.manager_error = Some(e.clone());
                        self.push_app_log(&format!(
                            "[ERROR] Could not check ZapretDeck updates: {e}"
                        ));
                        if manual {
                            let text = self.manager_update_error_text(&e);
                            self.notify(NoticeKind::Warning, text);
                        }
                    }
                }
            }
            Msg::ManagerProgress(frac) => {
                if self.manager_update_state == ManagerUpdateState::Downloading {
                    self.progress_stage = Some(ProgressStage::ManagerUpdate(ModulePhase::Download));
                    match frac {
                        Some(f) => {
                            let v = f.clamp(0.0, 0.999);
                            self.progress = Some(v);
                            self.progress_indeterminate = false;
                        }
                        None => {
                            self.progress = Some(0.0);
                            self.progress_view = 0.0;
                            self.progress_indeterminate = true;
                        }
                    }
                }
            }
            Msg::ManagerDownloaded { result } => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.busy_label.clear();
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match result {
                    Ok(rel) => {
                        self.manager_remote = Some(rel.clone());
                        self.manager_update_state = ManagerUpdateState::Ready;
                        self.manager_error = None;
                        self.push_app_log(&format!(
                            "[UPDATE] ZapretDeck v{} downloaded and verified.",
                            rel.version
                        ));
                        if self.manager_install_after_download {
                            self.manager_install_after_download = false;
                            let auto = self.manager_auto;
                            self.begin_manager_apply(auto);
                        }
                    }
                    Err(e) => {
                        if e == "cancelled" {
                            self.manager_update_state = ManagerUpdateState::Available;
                            self.push_app_log("[UPDATE] ZapretDeck update download cancelled.");
                            self.notify_quiet(
                                NoticeKind::Info,
                                self.lv(
                                    "Загрузка обновления ZapretDeck отменена.",
                                    "ZapretDeck update download cancelled.",
                                ),
                            );
                        } else {
                            self.manager_update_state = ManagerUpdateState::Error;
                            self.manager_error = Some(e.clone());
                            self.push_app_log(&format!(
                                "[ERROR] Could not download ZapretDeck update: {e}"
                            ));
                            let text = self.manager_update_error_text(&e);
                            if self.manager_auto {
                                self.notify_quiet(NoticeKind::Warning, text);
                            } else {
                                self.notify(NoticeKind::Error, text);
                            }
                        }
                    }
                }
            }            Msg::FileCheck(res) => {
                self.clear_progress();
                self.busy = false;
                self.busy_kind = BusyKind::Idle;
                self.shared.op_busy.store(false, Ordering::SeqCst);
                match res {
                    Ok(r) => {
                        self.note_github_ok();
                        self.push_zapret_log(&format!(
                            "[INFO] File check {}: missing={} modified={} extra={} foreign={} hide_active={} hide_mismatch={}",
                            r.version,
                            r.missing.len(),
                            r.modified.len(),
                            r.extra.len(),
                            r.foreign.len(),
                            r.hide_active,
                            r.hide_mismatch
                        ));
                        r.save();
                        self.integrity_error = false;
                        self.integrity = Some(r);
                        self.integrity_dialog_open = true;
                    }
                    Err(core::NetError::GithubUnavailable) => {
                        // Toast only: GitHub being unreachable is reported by
                        // note_github_unavailable (once per outage).
                        self.integrity = None;
                        self.integrity_error = true;
                        self.integrity_dialog_open = false;
                        core::clear_saved_integrity();
                        self.note_github_unavailable();
                    }
                    Err(core::NetError::Failed) => {
                        self.note_github_ok();
                        self.integrity = None;
                        self.integrity_error = true;
                        self.integrity_dialog_open = false;
                        core::clear_saved_integrity();
                        self.modal = Some(Modal {
                            title: self.lv("Проверка файлов", "File check"),
                            body: self.lv(
                                "Не удалось проверить файлы (архив версии недоступен или повреждён).",
                                "Could not check files (the version archive is unavailable or damaged).",
                            ),
                            cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                        });
                    }
                }
            }
            Msg::AutoFileCheck(res) => match res {
                Ok(r) => {
                    self.note_github_ok();
                    self.push_zapret_log(&format!(
                        "[INFO] Background file check {}: missing={} modified={} extra={} foreign={} hide_active={} hide_mismatch={}",
                        r.version,
                        r.missing.len(),
                        r.modified.len(),
                        r.extra.len(),
                        r.foreign.len(),
                        r.hide_active,
                        r.hide_mismatch
                    ));
                    r.save();
                    self.integrity_error = false;
                    let has_issues = r.has_issues();
                    self.integrity = Some(r);
                    if has_issues {
                        if let Some(report) = &self.integrity {
                            let ru = self.settings.lang == "ru";
                            let parts = integrity_issue_parts(report, ru);
                            if !parts.is_empty() {
                                let text = if ru {
                                    format!(
                                        "Проверка целостности: {}.",
                                        parts.join("; ")
                                    )
                                } else {
                                    format!(
                                        "File integrity check: {}.",
                                        parts.join("; ")
                                    )
                                };
                                self.notify(NoticeKind::Warning, text);
                            }
                        }
                    }
                }
                Err(core::NetError::GithubUnavailable) => {
                    self.push_zapret_log(
                        "[WARN] Background file integrity check skipped: GitHub is unreachable.",
                    );
                }
                Err(core::NetError::Failed) => {
                    self.push_zapret_log("[WARN] Background file integrity check failed.");
                }
            },
        }
    }

    /// Requests a background integrity check if the automatic check is on.
    /// The scheduler picks the due timer up within a couple of seconds.
    fn trigger_auto_integrity(&mut self) {
        if self.settings.integrity_auto {
            *self.shared.next_integrity.lock().unwrap() = Instant::now();
        }
    }

    fn result_text(&self, kind: OpKind) -> (String, String) {
        let (title, body) = match kind {
            OpKind::Manual => (
                self.lv("Запуск стратегии", "Run strategy"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия запущена вручную. Процесс обхода (winws.exe или winws2.exe) должен работать.",
                        "The strategy was started manually. The bypass process (winws.exe or winws2.exe) should now be running."
                    ),
                    self.l(
                        "Как проверить: диспетчер задач → вкладка «Подробности» → процесс winws.exe или winws2.exe.",
                        "To verify: Task Manager → Details tab → look for winws.exe or winws2.exe."
                    )
                ),
            ),
            OpKind::Install => (
                self.lv("Установка службы", "Install service"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Стратегия установлена как служба Windows и запущена. Обход будет стартовать автоматически.",
                        "The strategy was installed as a Windows service and started. It will now run automatically."
                    ),
                    self.l(
                        "Как проверить: Win+R → services.msc → служба «zapret» в состоянии «Выполняется».",
                        "To verify: Win+R → services.msc → the «zapret» service is Running."
                    )
                ),
            ),
            OpKind::StopBypass => (
                self.lv("Остановка обхода", "Stop bypass"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Обход остановлен. Если он работал как служба Windows, служба «zapret» остановлена и удалена; драйвер WinDivert выгружен.",
                        "The bypass was stopped. If it ran as a Windows service, the «zapret» service was stopped and removed; the WinDivert driver was unloaded."
                    ),
                    self.l(
                        "Как проверить: в диспетчере задач нет процесса winws.exe или winws2.exe, а в services.msc нет запущенной службы «zapret».",
                        "To verify: Task Manager shows no winws.exe or winws2.exe process and services.msc shows no running «zapret» service."
                    )
                ),
            ),
            OpKind::Diagnostics => (
                self.lv("Диагностика", "Diagnostics"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Диагностика завершена. Полный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "Diagnostics finished. The full output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: убедитесь, что нет конфликтующих служб и процесс winws.exe или winws2.exe запускается.",
                        "To verify: ensure there are no conflicting services and winws.exe or winws2.exe can start."
                    )
                ),
            ),
            OpKind::Update => (
                self.lv("Установка zapret", "zapret install"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Файлы zapret установлены или обновлены. Активная стратегия/служба перезапущена автоматически.",
                        "The zapret files were installed or updated. The active strategy/service was restarted automatically."
                    ),
                    self.l(
                        "Как проверить: закройте это окно — версия в заголовке и статус обновятся, а файлы появятся в папке zapret.",
                        "To verify: close this window — the version in the title bar and the status refresh, and the files appear in the zapret folder."
                    )
                ),
            ),
            OpKind::Menu => (
                self.lv("Операция", "Operation"),
                format!(
                    "{}\n\n{}",
                    self.l(
                        "Операция выполнена. Подробный вывод находится в разделе «Настройки zapret → Журнал zapret».",
                        "The operation finished. The detailed output is in “zapret settings → zapret log”."
                    ),
                    self.l(
                        "Как проверить: откройте вкладку «Главное» — статус обновится автоматически.",
                        "To verify: open the Overview tab — the status refreshes automatically."
                    )
                ),
            ),
        };
        (title, body)
    }

    /// Human-readable diagnostics result: the detected problems with concrete
    /// remediation steps plus only the check results reported by `service.bat`
    /// (no raw log dump).
    fn diagnostics_body(&self, raw: &str, code: i32) -> String {
        const CHECKS: [(&str, &str, &str); 19] = [
            (
                "Base Filtering Engine is not running",
                "Запустите службу «Base Filtering Engine»: Win+R → services.msc → найдите «Base Filtering Engine» → Запустить.",
                "Start the \"Base Filtering Engine\" service: Win+R → services.msc → find \"Base Filtering Engine\" → Start.",
            ),
            (
                "System proxy is enabled",
                "Отключите системный прокси: Параметры → Сеть и Интернет → Прокси → Выкл.",
                "Disable the system proxy: Settings → Network & Internet → Proxy → Off.",
            ),
            (
                "Failed to enable TCP timestamps",
                "Включите TCP timestamps вручную: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
                "Enable TCP timestamps manually: Win+R → cmd → netsh interface tcp set global timestamps=enabled.",
            ),
            (
                "Adguard process found",
                "Закройте или удалите Adguard — он может мешать Discord.",
                "Close or uninstall Adguard — it can interfere with Discord.",
            ),
            (
                "Killer services found",
                "Отключите или удалите службы Killer.",
                "Disable or uninstall the Killer services.",
            ),
            (
                "Intel Connectivity Network Service found",
                "Отключите службу «Intel Connectivity Network Service».",
                "Disable the \"Intel Connectivity Network Service\".",
            ),
            (
                "Check Point services found",
                "Удалите Check Point.",
                "Uninstall Check Point.",
            ),
            (
                "SmartByte services found",
                "Отключите SmartByte: Win+R → services.msc → SmartByte → Отключить.",
                "Disable SmartByte: Win+R → services.msc → SmartByte → Disable.",
            ),
            (
                "Cyrillic characters",
                "Переместите zapret в папку без кириллицы, например C:\\zapret.",
                "Move zapret to a folder without Cyrillic characters, e.g. C:\\zapret.",
            ),
            (
                "OneDrive folder",
                "Переместите zapret из папки OneDrive.",
                "Move zapret out of the OneDrive folder.",
            ),
            (
                "WinDivert64.sys file NOT found",
                "Файл WinDivert64.sys отсутствует в папке bin — переустановите zapret.",
                "The WinDivert64.sys file is missing from the bin folder — reinstall zapret.",
            ),
            (
                "VPN services found",
                "Отключите все VPN.",
                "Disable all VPNs.",
            ),
            (
                "configured secure DNS",
                "Настройте безопасный DNS в браузере или в настройках Windows.",
                "Configure secure DNS in your browser or in Windows settings.",
            ),
            (
                "hosts file contains entries",
                "Удалите записи youtube.com / youtu.be из файла hosts.",
                "Remove youtube.com / youtu.be entries from the hosts file.",
            ),
            (
                "Failed to delete WinDivert",
                "Удалите службу WinDivert вручную: Win+R → cmd → sc delete WinDivert.",
                "Remove the WinDivert service manually: Win+R → cmd → sc delete WinDivert.",
            ),
            (
                "Conflicting bypass services",
                "Удалите конфликтующие службы обхода.",
                "Remove the conflicting bypass services.",
            ),
            (
                "Unable to close ",
                "Закройте Discord вручную и повторите очистку кэша.",
                "Close Discord manually and repeat the cache cleanup.",
            ),
            (
                "Failed to remove service",
                "Не удалось удалить конфликтующую службу вручную: Win+R → cmd → sc delete <имя службы>.",
                "Could not remove the conflicting service manually: Win+R → cmd → sc delete <service name>.",
            ),
            (
                "Discord installations were not found",
                "Discord не обнаружен — очистка кэша не требуется.",
                "Discord was not found — no cache cleanup is needed.",
            ),
        ];

        let ru = self.settings.lang == "ru";
        let lower = raw.to_lowercase();
        let mut fixes: Vec<String> = Vec::new();
        let push_fix = |fixes: &mut Vec<String>, text: &str| {
            if !fixes.iter().any(|x| x == text) {
                fixes.push(text.to_string());
            }
        };
        for (kw, r, e) in CHECKS.iter() {
            let key = kw.to_lowercase();
            if !lower.contains(&key) {
                continue;
            }
            // The script may report an issue and then resolve it later (for
            // example, WinDivert is removed after conflicting services or the
            // conflicting services are removed by the user's "Yes" answer).
            if key == "failed to delete windivert" && lower.contains("windivert successfully") {
                continue;
            }
            if key == "conflicting bypass services"
                && lower.contains("successfully removed service")
                && !lower.contains("failed to remove service")
            {
                continue;
            }
            push_fix(&mut fixes, if ru { r } else { e });
        }
        // Cache deletion uses variable paths, so match it separately from the
        // WinDivert-specific "Failed to delete WinDivert" check above.
        if lower
            .lines()
            .any(|l| l.contains("failed to delete") && !l.contains("windivert"))
        {
            push_fix(
                &mut fixes,
                if ru {
                    "Не удалось удалить файлы кэша Discord. Закройте Discord вручную и повторите."
                } else {
                    "Could not delete the Discord cache files. Close Discord manually and repeat."
                },
            );
        }

        let mut body = String::new();
        if code != 0 {
            body.push_str(self.l(
                "Проверку не удалось завершить. Подробности — в разделе «Настройки zapret → Журнал zapret».",
                "The check could not be completed. See “zapret settings → zapret log” for details.",
            ));
        }
        if !fixes.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(self.l(
                "Замечания и рекомендации:",
                "Notes and recommendations:",
            ));
            for fix in fixes {
                body.push_str("\n\n• ");
                body.push_str(&fix);
            }
        } else if code == 0 {
            body.push_str(self.l(
                "Проблем не обнаружено. Все проверки пройдены.",
                "No problems found. All checks passed.",
            ));
        }
        body
    }

    /// Extra diagnostics built into ZapretDeck (beyond service.bat):
    /// bypass/service/driver state, WinDivert hiding, driver files, saved
    /// integrity result and administrator rights.
    fn diagnostics_extra_body(&self) -> String {
        let ru = self.settings.lang == "ru";
        let st = &self.status;
        let hidden_active = self.settings.hide_windivert
            && self.env.valid()
            && core::hide_state(&self.env) == core::HideState::Hidden;
        let bypass = if st.service == "running" {
            self.l("работает (служба «zapret»)", "running (service «zapret»)")
                .to_string()
        } else if st.winws {
            self.l("работает (вручную)", "running (manually)").to_string()
        } else {
            self.l("остановлен", "stopped").to_string()
        };
        let strategy = match st.strategy.as_ref().filter(|s| !s.trim().is_empty()) {
            Some(name) if st.service == "running" || st.winws => {
                if ru {
                    format!("запущена: {name}")
                } else {
                    format!("running: {name}")
                }
            }
            Some(name) => {
                if ru {
                    format!("последняя: {name}")
                } else {
                    format!("last: {name}")
                }
            }
            None => self.l("не выбрана", "not selected").to_string(),
        };
        let service = state_label(ru, &st.service);
        let driver = driver_label(ru, &st.driver, hidden_active);
        let hide_state = if !self.env.valid() {
            self.l("файлы zapret не найдены", "zapret files not found")
                .to_string()
        } else {
            match (self.settings.hide_windivert, core::hide_state(&self.env)) {
                (false, core::HideState::Normal) => {
                    self.l("выключено", "disabled").to_string()
                }
                (true, core::HideState::Hidden) => self
                    .l(
                        "включено, скрытые файлы на месте",
                        "enabled, hidden files are in place",
                    )
                    .to_string(),
                (false, core::HideState::Hidden) => self
                    .l(
                        "выключено, но обнаружены скрытые файлы",
                        "disabled, but hidden files were found",
                    )
                    .to_string(),
                (true, core::HideState::Normal) => self
                    .l(
                        "включено, но используются официальные файлы",
                        "enabled, but official files are in use",
                    )
                    .to_string(),
                (false, core::HideState::Unknown) => self
                    .l(
                        "выключено (файлы WinDivert не найдены или неполные)",
                        "disabled (WinDivert files are missing or incomplete)",
                    )
                    .to_string(),
                (true, core::HideState::Unknown) => self
                    .l(
                        "включено (состояние файлов WinDivert не определено)",
                        "enabled (WinDivert file state is unknown)",
                    )
                    .to_string(),
            }
        };
        let has_win_sys = self.env.bin().join("WinDivert64.sys").is_file();
        let has_monkey = self.env.bin().join("Monkey64.sys").is_file();
        let driver_files = if ru {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "есть" } else { "нет" },
                if has_monkey { "есть" } else { "нет" }
            )
        } else {
            format!(
                "WinDivert64.sys — {}, Monkey64.sys — {}",
                if has_win_sys { "present" } else { "missing" },
                if has_monkey { "present" } else { "missing" }
            )
        };
        let integrity = if let Some(report) = &self.integrity {
            if report.has_issues() {
                if ru {
                    format!(
                        "отличия: {} (проверено {})",
                        report.critical_count(),
                        report.checked_at
                    )
                } else {
                    format!(
                        "differences: {} (checked {})",
                        report.critical_count(),
                        report.checked_at
                    )
                }
            } else {
                self.l("без отличий", "no differences").to_string()
                    + &format!(" ({})", report.checked_at)
            }
        } else if self.integrity_error {
            self.l("ошибка проверки", "check failed").to_string()
        } else {
            self.l("не проверялась", "not checked").to_string()
        };
        let admin = if self.is_admin {
            self.l("да", "yes")
        } else {
            self.l("нет", "no")
        };
        let lines = [
            format!("{}: {}", self.lv("Обход", "Bypass"), bypass),
            format!("{}: {}", self.lv("Стратегия", "Strategy"), strategy),
            format!(
                "{}: {}",
                self.lv("Служба «zapret»", "Service «zapret»"),
                service
            ),
            format!(
                "{}: {}",
                self.lv("Драйвер «WinDivert»", "Driver «WinDivert»"),
                driver
            ),
            format!(
                "{}: {}",
                self.lv("Скрытие WinDivert", "WinDivert hiding"),
                hide_state
            ),
            format!("{}: {}", self.lv("Файлы драйвера", "Driver files"), driver_files),
            format!("{}: {}", self.lv("Целостность файлов", "File integrity"), integrity),
            format!("{}: {}", self.lv("Права администратора", "Administrator rights"), admin),
        ];
        let mut out = self
            .lv(
                "Дополнительная диагностика ZapretDeck:",
                "Additional ZapretDeck diagnostics:",
            )
            .to_string();
        for line in lines {
            out.push_str("\n\n• ");
            out.push_str(&line);
        }
        out
    }

    fn tick_timers(&mut self, ctx: &egui::Context) {
        if self
            .toast
            .as_ref()
            .map_or(false, |(_, t)| t.elapsed() > Duration::from_secs(6))
        {
            self.pop_toast_queue();
        }
        if (self.toast.is_some() || !self.toast_queue.is_empty())
            && tray::main_window_visible()
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        if let Some(at) = self.hide_at {
            let now = Instant::now();
            if now >= at {
                self.hide_at = None;
                tray::hide_main_window();
            } else if tray::main_window_visible() {
                ctx.request_repaint_after(at - now);
            }
        }

        // Remember when the current busy operation started so the progress
        // bar can wait a moment before appearing (no flicker on quick actions).
        if self.busy {
            if self.busy_started.is_none() {
                self.busy_started = Some(Instant::now());
            }
        } else {
            self.busy_started = None;
            self.progress_indeterminate = false;
        }
        // Smoothly chase the real progress value so the bar does not jump on
        // every config/file boundary, and keep repainting for the pulse.
        if let Some(target) = self.progress {
            if self.progress_indeterminate {
                self.progress_view = 0.0;
            } else {
                let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
                let k = 1.0 - (-14.0 * dt).exp();
                self.progress_view += (target - self.progress_view) * k;
                if (target - self.progress_view).abs() < 0.001 {
                    self.progress_view = target;
                }
            }
            if tray::main_window_visible() {
                ctx.request_repaint();
            }
        } else {
            self.progress_view = 0.0;
        }
        if self.busy && tray::main_window_visible() {
            ctx.request_repaint();
        }

        // Manual/UI check in auto mode downloaded a verified update: install
        // it when the user is idle or the window is hidden in the tray.
        if self.manager_update_state == ManagerUpdateState::Ready
            && self.manager_auto
            && self.settings.manager_update_mode == "auto"
            && !self.quitting
        {
            let hidden = !tray::main_window_visible();
            let idle = self.last_user_input.elapsed().as_secs() >= 180;
            if (hidden || idle) && self.manager_update_can_apply() {
                self.begin_manager_apply(true);
            }
        }

        // Persist window size changes (never the maximized size).
        if !self.maximized {
            let size = ctx.screen_rect().size();
            if (size.x - self.settings.window_w).abs() > 1.0
                || (size.y - self.settings.window_h).abs() > 1.0
            {
                self.settings.window_w = size.x;
                self.settings.window_h = size.y;
                self.save_settings();
            }
        }
    }

    // ===================== actions =====================
    fn apply_action(&mut self, action: Action) {
        match action {
            Action::Diagnostics => {
                self.spawn(
                    self.lv("Диагностика", "Diagnostics"),
                    OpKind::Diagnostics,
                    |env, tx, cancel| {
                        let mut raw = String::new();
                        let ask_conflicts =
                            make_diag_ask(tx.clone(), cancel.clone(), DiagAskKind::Conflicts);
                        let ask_cache =
                            make_diag_ask(tx.clone(), cancel.clone(), DiagAskKind::Cache);
                        let code = {
                            let mut log = |s: &str| {
                                raw.push_str(s);
                                raw.push('\n');
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            core::diagnostics(
                                &env,
                                &mut log,
                                &cancel,
                                ask_conflicts,
                                ask_cache,
                            )
                        };
                        let _ = tx.send(Msg::DiagRaw(raw));
                        let _ = tx.send(Msg::OpDone {
                            label: "Diagnostics".into(),
                            code,
                            kind: OpKind::Diagnostics,
                        });
                    },
                );
            }
            Action::StopBypass => {
                let st = core::read_status(&self.env);
                if !(st.winws || st.service != "not_installed") {
                    self.notify(
                        NoticeKind::Info,
                        self.lv(
                            "Обход не запущен: ни вручную, ни службой. Останавливать нечего.",
                            "The bypass is not running, either manually or as a service. There is nothing to stop.",
                        ),
                    );
                    return;
                }
                let ru = self.settings.lang == "ru";
                let had_service = st.service != "not_installed";
                self.stop_bypass_had_service = had_service;
                self.spawn(
                    self.lv("Остановка обхода", "Stopping bypass"),
                    OpKind::StopBypass,
                    move |env, tx, cancel| {
                        let code = {
                            let mut log = |s: &str| {
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            core::stop_bypass(&env, &mut log, &cancel)
                        };
                        let st = core::read_status(&env);
                        let stopped = !st.winws && st.service == "not_installed";
                        let _ = tx.send(Msg::OpDone {
                            label: "Stop bypass".into(),
                            code,
                            kind: OpKind::StopBypass,
                        });
                        // While the window is hidden the UI update loop is
                        // paused, so raise the Windows notification here.
                        let (_, text) = stop_bypass_result(ru, code, stopped, had_service);
                        tray::balloon_if_hidden("ZapretDeck", &text);
                    },
                );
            }
            Action::CheckUpdates => {
                if self.busy || self.shared.testing.load(Ordering::SeqCst) {
                    return;
                }
                if !self.env.valid() {
                    self.show_missing_offer();
                    return;
                }
                self.update_state = UpdateState::Checking;
                self.spawn(
                    self.lv("Проверка обновлений", "Checking updates"),
                    OpKind::Menu,
                    |env, tx, _cancel| {
                        let local = core::local_version(&env);
                        let remote = core::remote_version();
                        let github_offline =
                            matches!(&remote, Err(core::NetError::GithubUnavailable));
                        let _ = tx.send(Msg::UpdateCheck {
                            local,
                            remote: remote.ok(),
                            interactive: true,
                            github_offline,
                        });
                    },
                );
            }
            Action::UpdateIpset => self.update_list_action(false),
            Action::UpdateHosts => self.hosts_update_action(),
            Action::FileCheck => {
                self.integrity_dialog_open = false;
                if self.busy || self.shared.testing.load(Ordering::SeqCst) {
                    return;
                }
                self.progress = Some(0.0);
                self.progress_view = 0.0;
                self.progress_stage = Some(ProgressStage::Integrity(ModulePhase::CheckUpdate));
                self.progress_indeterminate = true;
                self.busy_started = Some(Instant::now());
                self.spawn(
                    self.lv("Проверка файлов", "Checking files"),
                    OpKind::Menu,
                    |env, tx, cancel| {
                        let res = {
                            let mut log = |s: &str| {
                                let _ = tx.send(Msg::Log(s.to_string()));
                            };
                            let mut progress = |token: &'static str, frac: Option<f32>| {
                                send_integrity_progress(&tx, token, frac);
                            };
                            core::check_files_with_progress(
                                &env,
                                &mut log,
                                &cancel,
                                &mut progress,
                            )
                        };
                        let _ = tx.send(Msg::FileCheck(res));
                    },
                );
            }
            Action::RunManual(name) => self.run_manual(name),
            Action::Install(name) => self.install_service(name),
            Action::TestAll => self.user_start_test(TestMode::All),
            Action::TestStandard => self.user_start_test(TestMode::Standard),
            Action::TestDpi => self.user_start_test(TestMode::Dpi),
            Action::StopTest => self.stop_test(),
            Action::OpenResultsFolder => {
                let dir = self.results_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
                self.refresh_results();
            }
            Action::ClearResults => self.open_clear_results(),
            Action::UpdateHistory => self.open_update_history(),
            Action::ManagerCheck => self.start_manager_check(true),
            Action::ManagerInstall => {
                let state = self.manager_update_state;
                if let Some(rel) = self.manager_remote.clone() {
                    let notes = rel.notes.trim();
                    let notes_block = if notes.is_empty() {
                        String::new()
                    } else {
                        format!("\n\n{}", notes)
                    };
                    let (title, body, cmd_label, cmd) =
                        if state == ManagerUpdateState::Ready {
                            (
                                self.lv(
                                    &format!(
                                        "Установить ZapretDeck v{}?",
                                        rel.version
                                    ),
                                    &format!("Install ZapretDeck v{}?", rel.version),
                                ),
                                self.lv(
                                    &format!(
                                        "Приложение закроется, заменит ZapretDeck.exe на версию v{} и автоматически запустится снова. Текущая версия будет сохранена в резервных копиях, если включено резервное копирование.{notes_block}",
                                        rel.version
                                    ),
                                    &format!(
                                        "The app will close, replace ZapretDeck.exe with v{} and start again automatically. The current version will be saved as a backup when backup creation is enabled.{notes_block}",
                                        rel.version
                                    ),
                                ),
                                self.lv("Установить и перезапустить", "Install and restart"),
                                ModalCmd::ManagerApplyNow,
                            )
                        } else if state == ManagerUpdateState::Available {
                            (
                                self.lv(
                                    &format!(
                                        "Скачать и установить ZapretDeck v{}?",
                                        rel.version
                                    ),
                                    &format!(
                                        "Download and install ZapretDeck v{}?",
                                        rel.version
                                    ),
                                ),
                                self.lv(
                                    &format!(
                                        "Обновление будет скачано с GitHub, проверено по SHA-256, установлено с резервной копией; приложение автоматически закроется и запустится снова в версии v{}.{notes_block}",
                                        rel.version
                                    ),
                                    &format!(
                                        "The update will be downloaded from GitHub, verified by SHA-256 and installed with a backup; the app will close and start again automatically as v{}.{notes_block}",
                                        rel.version
                                    ),
                                ),
                                self.lv("Скачать и установить", "Download and install"),
                                ModalCmd::ManagerDownloadApply,
                            )
                        } else {
                            (String::new(), String::new(), String::new(), ModalCmd::Close)
                        };
                    if !title.is_empty() {
                        self.modal = Some(Modal {
                            title,
                            body,
                            cmds: vec![
                                (cmd_label, cmd),
                                (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                            ],
                        });
                    }
                } else if !matches!(
                    state,
                    ManagerUpdateState::Checking | ManagerUpdateState::Downloading
                ) {
                    self.start_manager_check(true);
                }
            }
            Action::ManagerRestoreBackup => self.open_manager_restore_dialog(),
            Action::ManagerHistory => self.open_manager_history(),
            Action::OpenLogsFolder => {
                let dir = core::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
            }
            Action::OpenZapretFolder => {
                if self.env.base.is_dir() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&self.env.base)
                        .spawn();
                }
            }
            Action::ClearLog => {
                self.log.clear();
                self.log_gen = self.log_gen.wrapping_add(1);
                core::clear_app_logs();
            }
            Action::ClearZapretLog => {
                self.zapret_log.clear();
                self.zapret_log_gen = self.zapret_log_gen.wrapping_add(1);
                core::clear_zapret_logs();
            }
            Action::OpenTgProxyLogFolder => {
                if self.settings.tgproxy_engine == "official" {
                    let dir = tgproxy::official_log_dir();
                    if dir.is_dir() {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(&dir)
                            .spawn();
                    } else {
                        self.notify(
                            NoticeKind::Info,
                            self.lv(
                                "Журнал официального клиента ещё не создан.",
                                "The official client log has not been created yet.",
                            ),
                        );
                    }
                } else {
                    let dir = core::logs_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&dir)
                        .spawn();
                }
            }
            Action::ClearTgProxyLog => {
                if self.settings.tgproxy_engine == "official" {
                    match tgproxy::clear_official_log() {
                        Ok(()) => {
                            self.tg_official_log.clear();
                            self.notify_quiet(
                                NoticeKind::Success,
                                self.lv(
                                    "Журнал официального клиента очищен.",
                                    "The official client log was cleared.",
                                ),
                            );
                        }
                        Err(_) => {
                            self.notify(
                                NoticeKind::Warning,
                                self.lv(
                                    "Не удалось очистить журнал официального клиента. Возможно, он запущен — остановите его и повторите.",
                                    "Could not clear the official client log. It may be running — stop it and try again.",
                                ),
                            );
                        }
                    }
                } else {
                    self.tg_log.clear();
                    self.tg_log_gen = self.tg_log_gen.wrapping_add(1);
                    core::clear_tgproxy_logs();
                    self.notify_quiet(
                        NoticeKind::Success,
                        self.lv(
                            "Журнал Telegram-прокси очищен.",
                            "Telegram proxy log cleared.",
                        ),
                    );
                }
            }
            Action::ReinstallZapret => self.open_reinstall_confirm(),
            Action::ResetIntegrityExclusions => {
                let count = self.settings.integrity_excluded.len();
                if count > 0 {
                    self.settings.integrity_excluded.clear();
                    self.save_settings();
                    self.push_zapret_log(&format!(
                        "[INFO] Cleared {count} integrity exclusion(s)."
                    ));
                    self.notify_quiet(
                        NoticeKind::Success,
                        self.lv(
                            "Исключения проверки целостности сброшены.",
                            "Integrity check exclusions cleared.",
                        )
                        .to_string(),
                    );
                    self.trigger_auto_integrity();
                }
            }
            Action::ResetSettings => {
                self.modal_check = None;
                self.modal_check_warn = false;
                self.modal = Some(Modal {
                    title: self.lv("Сбросить настройки?", "Reset settings?"),
                    body: self
                        .lv(
                            "Будут удалены настройки, уведомления, история обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов на диске, временные файлы и папки подготовки обновлений, созданные приложением. Сохранение журнала на диск снова будет выключено. Автозапуск будет отключён. Бэкапы и ярлык на рабочем столе не удаляются. Файлы zapret не затрагиваются.\n\nПосле сброса приложение перезапустится со значениями по умолчанию.",
                            "The app settings, notifications, update history, test journal, the zapret and application logs together with their log files on disk, temporary files and update staging folders created by the application will be deleted. Saving the log to disk will be turned off again. Autostart will be disabled. Backups and the desktop shortcut are not removed. The zapret files are not touched.\n\nAfter the reset the application restarts with the default settings.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Сбросить и перезапустить", "Reset and restart")
                                .to_string(),
                            ModalCmd::ResetSettings,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DeleteAppData => {
                self.modal_check = Some((
                    self.lv(
                        "Удалить также бэкапы и ярлык с рабочего стола",
                        "Also delete backups and the desktop shortcut",
                    )
                    .to_string(),
                    false,
                ));
                self.modal_check_warn = false;
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить данные приложения?", "Delete application data?")
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены настройки, уведомления, история обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов на диске, временные файлы и папки подготовки обновлений, созданные приложением. Автозапуск будет отключён. Файлы zapret не затрагиваются.\n\nПриложение закроется и больше не будет сохранять настройки. Чтобы полностью удалить приложение, удалите папку zapret вручную.",
                            "The app settings, notifications, update history, test journal, the zapret and application logs together with their log files on disk, temporary files and update staging folders created by the application will be deleted. Autostart will be disabled. The zapret files are not touched.\n\nThe application will close and will not save settings again. To remove the application completely, delete the zapret folder manually.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить и закрыть", "Delete and close").to_string(),
                            ModalCmd::DeleteAppData,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::Navigate(t) => self.navigate_to_tab(t),
            Action::CreateShortcut => {
                if core::create_desktop_shortcut() {
                    self.modal = Some(Modal {
                        title: self.lv("Ярлык на рабочем столе", "Desktop shortcut"),
                        body: self.lv(
                            "Ярлык создан.\n\nКак проверить: сверните окно — на рабочем столе появится «ZapretDeck».",
                            "Shortcut created.\n\nTo verify: minimize the window — «ZapretDeck» now appears on the desktop.",
                        ),
                        cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                    });
                } else {
                    self.modal = Some(Modal {
                        title: self.lv("Ярлык на рабочем столе", "Desktop shortcut"),
                        body: self.lv(
                            "Не удалось создать ярлык.",
                            "Could not create the shortcut.",
                        ),
                        cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                    });
                }
            }
            Action::RestoreBackup => {
                self.modal_check = None;
                self.modal_check_warn = false;
                self.backup_dialog = Some(core::list_backups(&self.env));
            }
            Action::DpiRun => self.dpi_start_run(),
            Action::DpiStop => self.dpi_stop_run(),
            Action::DpiOpenRepo => {
                if !dpi::open_url(dpi::REPO_URL) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку GitHub.",
                            "Could not open the GitHub link.",
                        ),
                    );
                }
            }
            Action::DpiOpenFolder => {
                let dir = dpi::reports_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&dir)
                    .spawn();
            }
            Action::DpiCheckUpdate => self.dpi_spawn_check_update(),
            Action::DpiInstallLatest => self.dpi_spawn_install(),
            Action::DpiRemove => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить официальный модуль?", "Remove the official module?")
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены официальный модуль Runnin4ik/dpi-detector, его резервные версии и сведения об установке из %APPDATA%\\ZapretDeck\\dpidetector. Отчёты в папке reports сохранятся. Нативный движок продолжит работать; файлы zapret и настройки Telegram-прокси не затрагиваются.",
                            "The official Runnin4ik/dpi-detector module, its backups and installation metadata in %APPDATA%\\ZapretDeck\\dpidetector will be removed. Reports in the reports folder are kept. The native engine will keep working; zapret files and Telegram proxy settings are not touched.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить модуль", "Remove module").to_string(),
                            ModalCmd::DpiRemoveConfirm,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiClearLog => {
                self.dpi_log.clear();
                self.dpi_log_gen = self.dpi_log_gen.wrapping_add(1);
                self.dpi_official_log.clear();
                self.dpi_official_log_gen = self.dpi_official_log_gen.wrapping_add(1);
                core::clear_dpi_logs();
                self.dpi_stage.clear();
                self.dpi_progress = None;
            }
            Action::DpiClearResults => {
                self.dpi_clear_current_result();
            }
            Action::DpiClearReports => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Очистить отчёты и историю?",
                            "Clear reports and history?",
                        )
                        .to_string(),
                    body: self
                        .lv(
                            "Будут удалены все сохранённые отчёты DPI-детектора в %APPDATA%\\ZapretDeck\\dpidetector\\reports и история проверок в папке history. Текущие результаты на экране тоже будут очищены. Файлы zapret, официальный модуль и его резервные копии не затрагиваются.",
                            "All saved DPI detector reports in %APPDATA%\\ZapretDeck\\dpidetector\\reports and the check history in the history folder will be deleted. The current results on screen will also be cleared. zapret files, the official module and its backups are not affected.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Очистить отчёты", "Clear reports").to_string(),
                            ModalCmd::DpiClearReportsConfirm,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiSelectHistory(id) => {
                self.dpi_history_filter.clear();
                self.dpi_select_history(&id);
            }
            Action::DpiOpenLastReport => {
                self.dpi_open_last_report();
            }
            Action::DpiOpenModule => {
                self.open_dpi_module_modal();
            }
            Action::DpiCheckIntegrity => self.dpi_spawn_integrity(),
            Action::DpiDeleteBackup(path) => {
                if self.dpi_busy || self.dpi_running || self.busy {
                    return;
                }
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить резервную копию?", "Delete backup copy?")
                        .to_string(),
                    body: self
                        .lv(
                            &format!(
                                "Резервная копия {name} будет удалена. Текущая версия официального модуля не изменится."
                            ),
                            &format!(
                                "Backup copy {name} will be deleted. The current official module version will not change."
                            ),
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить", "Delete").to_string(),
                            ModalCmd::DpiDeleteBackupConfirm(path),
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::DpiRollback(path) => {
                self.dpi_spawn_rollback(path);
            }
            Action::TgProxyDownload => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Установка tg-ws-proxy", "Install tg-ws-proxy")
                        .to_string(),
                    body: self
                        .lv(
                            "Будет скачан компонент tg-ws-proxy (github.com/Flowseal/tg-ws-proxy, лицензия MIT) — последний релиз TgWsProxy_windows.exe для Windows 10+ x64.\n\nФайл сохраняется в %APPDATA%\\ZapretDeck\\tgws, проверяется SHA-256 из релиза GitHub и может быть удалён в любой момент.\n\nПредупреждение: это сторонний компонент, и его обновление может привести к несовместимости или поломке. Перед каждым обновлением сохраняется предыдущая версия, которую можно вернуть в разделе «Официальный клиент».",
                            "The tg-ws-proxy component (github.com/Flowseal/tg-ws-proxy, MIT license) will be downloaded — the latest TgWsProxy_windows.exe release for Windows 10+ x64.\n\nThe file is stored in %APPDATA%\\ZapretDeck\\tgws, verified against the GitHub release SHA-256 and can be removed at any time.\n\nWarning: this is a third-party component and its update may cause incompatibility or breakage. The previous version is saved before every update and can be restored in “Official client”.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Скачать и установить", "Download and install"),
                            ModalCmd::TgProxyDownloadConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyStart => {
                if !self.tgproxy_save_form(false) {
                    return;
                }
                if self.settings.tgproxy_engine == "native" {
                    match self.tgproxy_native_start() {
                        Ok(()) => {
                            self.push_tg_log("[INFO] Native Telegram proxy started.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Нативный движок Telegram-прокси запущен.",
                                    "The native Telegram proxy engine is running.",
                                ),
                            );
                        }
                        Err(e) => {
                            let msg = self.tgproxy_native_error_text(&e);
                            self.push_tg_log(&format!("[ERROR] Native Telegram proxy start failed: {e}"));
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                } else {
                    if !self.tg_present {
                        return;
                    }
                    self.tgproxy_spawn_action(TgProxyAction::Start);
                }
            }
            Action::TgProxyStop => {
                if self.settings.tgproxy_engine == "native" {
                    let was = self.tgproxy_stop_native();
                    self.tgproxy_refresh_state();
                    if was {
                        self.push_tg_log("[INFO] Native Telegram proxy stopped.");
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Нативный движок Telegram-прокси остановлен.",
                                "The native Telegram proxy engine is stopped.",
                            ),
                        );
                    }
                } else {
                    self.tgproxy_spawn_action(TgProxyAction::Stop);
                }
            }
            Action::TgProxyRestart => {
                if !self.tgproxy_save_form(false) {
                    return;
                }
                if self.settings.tgproxy_engine == "native" {
                    self.tgproxy_stop_native();
                    match self.tgproxy_native_start() {
                        Ok(()) => {
                            self.push_tg_log("[INFO] Native Telegram proxy restarted.");
                            self.notify(
                                NoticeKind::Success,
                                self.lv(
                                    "Нативный движок Telegram-прокси перезапущен.",
                                    "The native Telegram proxy engine was restarted.",
                                ),
                            );
                        }
                        Err(e) => {
                            let msg = self.tgproxy_native_error_text(&e);
                            self.push_tg_log(&format!(
                                "[ERROR] Native Telegram proxy restart failed: {e}"
                            ));
                            self.notify(NoticeKind::Error, msg);
                        }
                    }
                } else {
                    if !self.tg_present {
                        return;
                    }
                    self.tgproxy_spawn_action(TgProxyAction::Restart);
                }
            }
            Action::TgProxySave => {
                self.tgproxy_apply_basic_form();
            }
            Action::TgProxyApplyAdvanced => {
                self.tgproxy_apply_advanced_form();
            }
            Action::TgProxyOpenModule => {
                self.open_tgproxy_module_modal();
            }
            Action::TgProxyOpenLink => {
                let link = self.tgproxy_current_link();
                if !tgproxy::open_url(&link) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку Telegram. Скопируйте её вручную.",
                            "Could not open the Telegram link. Copy it manually.",
                        ),
                    );
                } else {
                    // The user has been sent the current link; allow a fresh
                    // warning if handshake failures continue afterwards.
                    self.tg_handshake_warned = false;
                }
            }
            Action::TgProxyCopyLink => {
                let link = self.tgproxy_current_link();
                if tgproxy::copy_to_clipboard(&link) {
                    self.tg_handshake_warned = false;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Ссылка tg://proxy скопирована в буфер обмена.",
                            "The tg://proxy link was copied to the clipboard.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось скопировать ссылку в буфер обмена.",
                            "Could not copy the link to the clipboard.",
                        ),
                    );
                }
            }
            Action::TgProxyOpenReleases => {
                if !tgproxy::open_url(tgproxy::RELEASES_URL) {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось открыть ссылку в браузере.",
                            "Could not open the link in the browser.",
                        ),
                    );
                }
            }
            Action::TgProxyCheckUpdate => {
                if !self.tg_present {
                    return;
                }
                let label = self.lv(
                    "Проверка обновлений tg-ws-proxy…",
                    "Checking tg-ws-proxy updates…",
                );
                if !self.tgproxy_begin_busy(&label) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let result = tgproxy::fetch_latest();
                    let _ = tx.send(Msg::TgProxyChecked {
                        result,
                        manual: true,
                    });
                });
            }
            Action::TgProxyUpdate => {
                let Some(release) = self.tg_remote.clone() else {
                    return;
                };
                let installed = self
                    .tg_installed
                    .as_ref()
                    .map(|i| i.version.clone())
                    .unwrap_or_default();
                if !tgproxy::is_newer(&installed, &release.version) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Обновление tg-ws-proxy", "Update tg-ws-proxy")
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Установить версию tg-ws-proxy {}?\n\nПеред обновлением текущая версия {} сохраняется в резервные. Скачанный файл будет проверен по SHA-256 из релиза GitHub. Если новая версия не запустится или не устроит, можно вернуть предыдущую версию в разделе «Официальный клиент».\n\nПредупреждение: обновление стороннего компонента может привести к несовместимости или поломке.",
                            release.version,
                            if installed.is_empty() { "?" } else { &installed }
                        )
                    } else {
                        format!(
                            "Install tg-ws-proxy {}?\n\nThe current version {} is saved as a backup first. The downloaded file is verified against the GitHub release SHA-256. If the new version fails to start or does not suit you, restore the previous version in “Official client”.\n\nWarning: updating the third-party component may cause incompatibility or breakage.",
                            release.version,
                            if installed.is_empty() { "?" } else { &installed }
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Обновить", "Update"),
                            ModalCmd::TgProxyUpdateConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyCheckIntegrity => {
                if !self.tg_present {
                    return;
                }
                let label = self.lv(
                    "Проверка целостности tg-ws-proxy…",
                    "Checking tg-ws-proxy integrity…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Integrity),
                ) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result = tgproxy::check_integrity_with_progress(&mut progress);
                    let _ = tx.send(Msg::TgProxyIntegrityDone(result));
                });
            }
            Action::TgProxyRestore(path) => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let label = self.lv(
                    "Восстановление версии tg-ws-proxy…",
                    "Restoring tg-ws-proxy version…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Rollback),
                ) {
                    return;
                }
                let lang = self.settings.lang.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result =
                        tgproxy::rollback_to_backup_with_progress(&path, &lang, &mut progress);
                    let _ = tx.send(Msg::TgProxyRollbackDone(result));
                });
            }
            Action::TgProxyDeleteBackup(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.modal = Some(Modal {
                    title: self
                        .lv("Удалить резервную копию?", "Delete backup copy?")
                        .to_string(),
                    body: self
                        .lv(
                            &format!(
                                "Резервная копия {name} будет удалена. Текущая версия официального клиента не изменится."
                            ),
                            &format!(
                                "Backup copy {name} will be deleted. The current official client version will not change."
                            ),
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить", "Delete").to_string(),
                            ModalCmd::TgProxyDeleteBackupConfirm(path),
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRemove => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv("Удаление официального клиента", "Remove official client")
                        .to_string(),
                    body: self
                        .lv(
                            "Удалить официальный клиент tg-ws-proxy вместе с резервными версиями, журналом и отчётом целостности из %APPDATA%\\ZapretDeck\\tgws?\n\nЕсли запущен управляемый официальный клиент, он будет остановлен. Общие настройки Telegram-прокси сохраняются, нативный движок продолжает работать. Файлы zapret и настройки ZapretDeck не затрагиваются. Официальный клиент можно будет скачать заново.",
                            "Remove the official tg-ws-proxy client together with backup versions, log and integrity report from %APPDATA%\\ZapretDeck\\tgws?\n\nIf the managed official client is running, it will be stopped. Shared Telegram proxy settings are kept and the native engine keeps running. zapret files and ZapretDeck settings are not affected. The official client can be downloaded again later.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Удалить официальный клиент", "Remove official client"),
                            ModalCmd::TgProxyRemoveConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRegenerateSecret => {
                self.tg_secret = tgproxy::gen_secret();
                self.notify_quiet(
                    NoticeKind::Info,
                    self.lv(
                        "Сгенерирован новый секрет. Нажмите «Сохранить», чтобы применить его — запущенный прокси перезапустится автоматически.",
                        "A new secret was generated. Press “Save” to apply it — the running proxy will restart automatically.",
                    ),
                );
            }
            Action::TgProxyImportConfig => {
                let Some(path) = self.tg_import_candidate.clone() else {
                    return;
                };
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Импорт настроек tg-ws-proxy",
                            "Import tg-ws-proxy settings",
                        )
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Найдены настройки другого tg-ws-proxy:\n{}\n\nИмпортировать из него хост, порт, секрет, DC → IP и остальные общие настройки? Текущие настройки Telegram-прокси в ZapretDeck будут заменены. Исходный файл не изменяется.\n\nЕсли прокси запущен, он будет перезапущен автоматически.",
                            path.display()
                        )
                    } else {
                        format!(
                            "Settings of another tg-ws-proxy were found:\n{}\n\nImport host, port, secret, DC → IP and other shared settings from it? The current Telegram proxy settings in ZapretDeck will be replaced. The source file is not modified.\n\nIf the proxy is running, it will be restarted automatically.",
                            path.display()
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Импортировать", "Import"),
                            ModalCmd::TgProxyImportConfig(path),
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyStopExternal => {
                let info = tgproxy::external_processes();
                if info.is_empty() {
                    return;
                }
                let mut list = String::new();
                for (pid, path) in &info {
                    if path.is_empty() {
                        list.push_str(&format!("PID {pid}\n"));
                    } else {
                        list.push_str(&format!("PID {pid}: {path}\n"));
                    }
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Остановка другого TgWsProxy",
                            "Stop another TgWsProxy",
                        )
                        .to_string(),
                    body: if self.settings.lang == "ru" {
                        format!(
                            "Обнаружены запущенные процессы tg-ws-proxy вне папки ZapretDeck ({}):\n{}\nОстановить все эти процессы, чтобы освободить порт для выбранного движка? Незавершённые соединения Telegram будут разорваны.",
                            info.len(),
                            list
                        )
                    } else {
                        format!(
                            "Running tg-ws-proxy processes outside the ZapretDeck folder were found ({}):\n{}\nStop all of them to free the port for the selected engine? Open Telegram connections will be interrupted.",
                            info.len(),
                            list
                        )
                    },
                    cmds: vec![
                        (
                            self.lv("Остановить", "Stop"),
                            ModalCmd::TgProxyStopExternalConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
            Action::TgProxyRepair => {
                if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                    return;
                }
                self.modal = Some(Modal {
                    title: self
                        .lv(
                            "Переустановка официального клиента",
                            "Reinstall official client",
                        )
                        .to_string(),
                    body: self
                        .lv(
                            "Скачать последний релиз TgWsProxy_windows.exe с GitHub и заменить файлы официального клиента? Файл будет проверен по SHA-256 из релиза GitHub, а целостность — пересчитана. Повреждённый или неизвестный файл не сохраняется в резервные версии.\n\nЕсли клиент запущен, он будет остановлен и перезапущен после установки.",
                            "Download the latest TgWsProxy_windows.exe release from GitHub and replace the official client files? The file is verified against the GitHub release SHA-256 and integrity is recalculated. A damaged or unknown file is not saved as a backup version.\n\nIf the client is running, it will be stopped and restarted after installation.",
                        )
                        .to_string(),
                    cmds: vec![
                        (
                            self.lv("Переустановить", "Reinstall"),
                            ModalCmd::TgProxyReinstallConfirm,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            }
        }
    }




    /// Delayed status refresh after an action that starts/stops/reconfigures
    /// the bypass or driver: service and process states can change with a
    /// delay, so read the status three times with backoff (~0.7s, 1.5s, 3s).
    /// This is not a background poller — it only runs per action.
    fn refresh_status_soon(&mut self) {
        self.last_status_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let env = self.env.clone();
        std::thread::spawn(move || {
            for delay_ms in [700u64, 800, 1500] {
                std::thread::sleep(Duration::from_millis(delay_ms));
                let _ = tx.send(Msg::Status(core::read_status(&env)));
            }
        });
    }

    /// Re-detects the installed zapret profile after files may have changed
    /// (update, rollback, restore, external replacement). Keeps the UI out of
    /// a hidden tab when the installed version has no test script.
    fn refresh_profile(&mut self) {
        self.profile = core::ZapretProfile::detect(&self.env);
        self.shared
            .tests_supported
            .store(self.profile.has_tests, Ordering::SeqCst);
        if !self.profile.has_tests && self.tab == Tab::Finder {
            self.tab = Tab::Overview;
            self.nav_active = nav_default_key(Tab::Overview);
            self.nav_skip_spy = false;
            self.nav_anchors.clear();
            self.nav_pending_offset = None;
            self.nav_scroll_pending_key = None;
            self.nav_pinned_key = None;
            self.nav_scrollable = false;
            self.nav_page_offset = 0.0;
            self.nav_view_top = 0.0;
        }
    }

    // ===================== tg-ws-proxy module helpers =====================






























    /// One immediate background status refresh, throttled so focus changes and
    /// tab switches do not spawn redundant process queries.
    fn refresh_status_async(&mut self) {
        if self
            .last_status_refresh
            .map_or(false, |t| t.elapsed() < Duration::from_millis(1200))
        {
            return;
        }
        self.last_status_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let env = self.env.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Status(core::read_status(&env)));
        });
    }

    /// Silent restart after a filter/port change, keeping the same launch type
    /// (Windows service vs standalone strategy). No popup, like requested.
    fn restart_after_filter_change(&mut self) {
        if self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "running" && !st.winws {
            return;
        }
        let env = self.env.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut log = |s: &str| {
                let _ = tx.send(Msg::Log(s.to_string()));
            };
            let cancel = AtomicBool::new(false);
            core::restart_bypass(&env, &mut log, &cancel);
            let _ = tx.send(Msg::Status(core::read_status(&env)));
        });
    }

    fn run_manual(&mut self, name: String) {
        if self.shared.testing.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Идёт тест стратегий. Дождитесь завершения или остановите тест.",
                    "A strategy test is running. Wait for it to finish or stop the test first.",
                ),
            );
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "not_installed" {
            // No question popup: like the WPF primary action, pressing "Run
            // manually" with an installed (stopped) service removes it and
            // starts the selected strategy; the result is a notification.
            self.last_manual = Some(name.clone());
            let label = format!("{}: {name}", self.l("Запуск", "Run"));
            let ru = self.settings.lang == "ru";
            self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
                let code = {
                    let mut log = |s: &str| {
                        let _ = tx.send(Msg::Log(s.to_string()));
                    };
                    core::remove_services(&env, &mut log, &cancel);
                    core::run_strategy(&env, &name, &mut log, &cancel)
                };
                let _ = tx.send(Msg::OpDone {
                    label: format!("Run {name}"),
                    code,
                    kind: OpKind::Manual,
                });
                let (_, text) = manual_result(ru, &name, code);
                tray::balloon_if_hidden("ZapretDeck", &text);
            });
            return;
        }
        self.last_manual = Some(name.clone());
        let label = format!("{}: {name}", self.l("Запуск", "Run"));
        let ru = self.settings.lang == "ru";
        self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
            let code = {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                core::run_strategy(&env, &name, &mut log, &cancel)
            };
            let _ = tx.send(Msg::OpDone {
                label: format!("Run {name}"),
                code,
                kind: OpKind::Manual,
            });
            let (_, text) = manual_result(ru, &name, code);
            tray::balloon_if_hidden("ZapretDeck", &text);
        });
    }

    fn install_service(&mut self, name: String) {
        if self.shared.testing.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Идёт тест стратегий. Дождитесь завершения или остановите тест.",
                    "A strategy test is running. Wait for it to finish or stop the test first.",
                ),
            );
            return;
        }
        let st = core::read_status(&self.env);
        if st.service != "not_installed" {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Служба zapret уже установлена. Сначала остановите обход («Остановить обход»).",
                    "The zapret service is already installed. Stop the bypass first («Stop bypass»).",
                ),
            );
            return;
        }
        if st.winws {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Сейчас запущена стратегия вручную. Сначала остановите обход («Остановить обход»).",
                    "A strategy is currently running manually. Stop the bypass first («Stop bypass»).",
                ),
            );
            return;
        }
        self.spawn_install(name, false);
    }

    /// Installs a strategy as a service. `stop_first` is used when switching
    /// from a test result: the bypass restored after the test is still running
    /// and has to be stopped before the new service can be created.
    fn spawn_install(&mut self, name: String, stop_first: bool) {
        let label = format!("{}: {name}", self.l("Установка службы", "Install service"));
        self.last_install = Some(name.clone());
        let ru = self.settings.lang == "ru";
        self.spawn(label, OpKind::Install, move |env, tx, cancel| {
            let code = {
                let mut log = |s: &str| {
                    let _ = tx.send(Msg::Log(s.to_string()));
                };
                if stop_first {
                    core::stop_bypass(&env, &mut log, &cancel);
                }
                core::install_service(&env, &name, &mut log, &cancel)
            };
            let _ = tx.send(Msg::OpDone {
                label: format!("Install service {name}"),
                code,
                kind: OpKind::Install,
            });
            let st = core::read_status(&env);
            let (_, text) = install_result(ru, &name, code, &st.service);
            tray::balloon_if_hidden("ZapretDeck", &text);
        });
    }

    fn switch_to_service(&mut self, name: String) {
        // Called from the test result: the previous bypass was already
        // restored, so stop it silently and install the chosen strategy.
        self.notify_best_selection(&name, true, false);
        self.spawn_install(name, true);
    }


























    fn run_modal_cmd(&mut self, cmd: ModalCmd) {
        match cmd {
            ModalCmd::Close => {}
            ModalCmd::LeaveLists(tab) => {
                // The user confirmed leaving without saving: drop local edits
                // so returning to the tab shows the saved files again.
                self.discard_list_edits();
                self.tab = tab;
            }
            ModalCmd::DiscardListEdits(idx) => self.reload_list_from_disk(idx),
            ModalCmd::ExitDiscardLists => {
                if self.pending_plan.is_some() {
                    // The staged update closes the app and restarts it.
                    self.force_apply_requested = true;
                } else {
                    self.quitting = true;
                    self.save_settings();
                }
            }
            ModalCmd::CloseToTray => {
                self.settings.close_to_tray = true;
                self.settings.close_ask_done = true;
                self.save_settings();
                self.hide_to_tray();
            }
            ModalCmd::ExitApp => {
                self.settings.close_to_tray = false;
                self.settings.close_ask_done = true;
                self.save_settings();
                if self.has_unsaved_lists() {
                    self.open_exit_discard_confirm();
                } else if self.pending_plan.is_some() {
                    // The update is applied on exit and the app comes back.
                    self.force_apply_requested = true;
                } else {
                    self.quitting = true;
                }
            }
            ModalCmd::ReinstallZapret => {
                let preserve_user_lists =
                    self.modal_check.take().map(|(_, v)| v).unwrap_or(true);
                self.modal_check_warn = false;
                self.start_reinstall(preserve_user_lists);
            }
            ModalCmd::ExcludeIntegrityFile(path) => self.exclude_integrity_pattern(path),
            ModalCmd::ExcludeIntegrityFolder(folder) => {
                self.exclude_integrity_pattern(folder)
            }
            ModalCmd::DpiRemoveConfirm => self.dpi_spawn_remove(),
            ModalCmd::DpiClearReportsConfirm => self.dpi_clear_reports_and_history(),
            ModalCmd::DpiDeleteBackupConfirm(path) => {
                match dpi::delete_backup(&path) {
                    Ok(()) => {
                        self.dpi_backups = dpi::list_backups();
                        if self.dpi_restore_selected.as_ref() == Some(&path) {
                            self.dpi_restore_selected = None;
                        }
                        self.push_dpi_log(&format!(
                            "[INFO] DPI Detector backup deleted: {}",
                            path.display()
                        ));
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Резервная копия официального модуля удалена.",
                                "Official module backup copy deleted.",
                            ),
                        );
                    }
                    Err(e) => {
                        self.notify(NoticeKind::Error, self.dpi_error_text(&e));
                    }
                }
            }
            ModalCmd::DpiShowModuleFile => {
                let exe = dpi::exe_path();
                if exe.is_file() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg("/select,")
                        .arg(&exe)
                        .spawn();
                } else {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Файл официального модуля не найден.",
                            "The official module file was not found.",
                        ),
                    );
                }
            }
            ModalCmd::DpiLaunchModule => self.launch_dpi_official_module(),
            ModalCmd::ResetSettings => self.reset_settings_and_restart(),
            ModalCmd::DeleteAppData => {
                let delete_extras = self.modal_check.take().map(|(_, v)| v).unwrap_or(false);
                self.modal_check_warn = false;
                self.delete_app_data(delete_extras);
            }
            ModalCmd::HideEnableEmbedded => {
                self.pending_hide_repo = None;
                self.start_hide_toggle(true, "exe", core::hide_embedded_files(), None);
            }
            ModalCmd::HideEnableRepo => {
                if let Some(files) = self.pending_hide_repo.take() {
                    self.start_hide_toggle(true, "repo", files, None);
                } else {
                    self.hide_pending = None;
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Не удалось получить файлы скрытия из репозитория.",
                            "Could not get the hide files from the repository.",
                        ),
                    );
                }
            }
            ModalCmd::CancelHideEnable => {
                self.pending_hide_repo = None;
                self.hide_pending = None;
            }
            ModalCmd::ClearResults => self.clear_results(),
            ModalCmd::DiagAnswer(choice) => {
                if let Some(tx) = self.diag_reply.take() {
                    let _ = tx.send(choice);
                }
            }
            ModalCmd::ClearHistory => {
                self.settings.history.clear();
                self.save_settings();
                self.open_history();
            }
            ModalCmd::ApplyHosts(content) => {
                if core::rewrite_hosts(&content) {
                    self.hosts_list = core::ListStatus::UpToDate;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Файл hosts полностью обновлён.",
                            "The hosts file was fully updated.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось записать файл hosts. Запустите приложение от администратора.",
                            "Could not write the hosts file. Run the app as administrator.",
                        ),
                    );
                }
            }
            ModalCmd::ManualHosts(content) => self.open_hosts_manual(content),
            ModalCmd::DownloadIpset => {
                // Switching to "loaded" found no saved list: download and
                // install it, then restart the bypass so the new mode applies.
                self.pending_ipset_restart = true;
                self.update_list_action(false);
            }
            ModalCmd::AppendHosts(content) => {
                if core::append_hosts(&content) {
                    self.hosts_list = core::ListStatus::UpToDate;
                    self.notify(
                        NoticeKind::Success,
                        self.lv(
                            "Новые записи добавлены в конец файла hosts.",
                            "The new entries were appended to the hosts file.",
                        ),
                    );
                } else {
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Не удалось записать файл hosts. Запустите приложение от администратора.",
                            "Could not write the hosts file. Run the app as administrator.",
                        ),
                    );
                }
            }
            ModalCmd::RunAfterStopService(name) => {
                self.notify_best_selection(&name, false, false);
                self.last_manual = Some(name.clone());
                let label = format!("{}: {name}", self.l("Запуск", "Run"));
                let ru = self.settings.lang == "ru";
                self.spawn(label, OpKind::Manual, move |env, tx, cancel| {
                    let code = {
                        let mut log = |s: &str| {
                            let _ = tx.send(Msg::Log(s.to_string()));
                        };
                        core::remove_services(&env, &mut log, &cancel);
                        core::run_strategy(&env, &name, &mut log, &cancel)
                    };
                    let _ = tx.send(Msg::OpDone {
                        label: format!("Run {name}"),
                        code,
                        kind: OpKind::Manual,
                    });
                    let (_, text) = manual_result(ru, &name, code);
                    tray::balloon_if_hidden("ZapretDeck", &text);
                });
            }
            ModalCmd::SwitchService(name) => self.switch_to_service(name),
            ModalCmd::ApplyUpdate(remote) => self.start_update(remote),
            ModalCmd::ManagerDownloadApply => {
                if let Some(rel) = self.manager_remote.clone() {
                    self.start_manager_download(rel, false, true);
                }
            }
            ModalCmd::ManagerApplyNow => {
                self.begin_manager_apply(false);
            }
            ModalCmd::ManagerRestore(path) => {
                self.begin_manager_restore(path);
            }
            ModalCmd::RollbackUpdate(path) => self.start_rollback(path),
            ModalCmd::DownloadZapret => self.download_zapret(),
            ModalCmd::TgProxyDownloadConfirm => self.tgproxy_spawn_install_latest(false, false),
            ModalCmd::TgProxyReinstallConfirm => self.tgproxy_spawn_install_latest(false, true),
            ModalCmd::TgProxyUpdateConfirm => {
                if let Some(release) = self.tg_remote.clone() {
                    self.tgproxy_spawn_install_release(release, false);
                }
            }
            ModalCmd::TgProxyRemoveConfirm => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let label = self.lv(
                    "Удаление официального клиента tg-ws-proxy…",
                    "Removing the official tg-ws-proxy client…",
                );
                if !self.tgproxy_begin_module_op(
                    &label,
                    ProgressStage::TgClient(ModulePhase::Remove),
                ) {
                    return;
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut progress =
                        |token: &'static str, frac: Option<f32>| {
                            send_tg_progress(&tx, token, frac);
                        };
                    let result = tgproxy::remove_module_with_progress(&mut progress);
                    let _ = tx.send(Msg::TgProxyRemoveDone(result));
                });
            }
            ModalCmd::TgProxyImportConfig(path) => {
                if self.tgproxy_wait_if_busy() {
                    return;
                }
                let lang = self.settings.lang.clone();
                match tgproxy::load_config_file(&path, &lang) {
                    Ok(values) => match tgproxy::save_config_values(&values, &lang) {
                        Ok(()) => {
                            self.tg_import_candidate = None;
                            self.tg_config_error = false;
                            self.tgproxy_load_config_form();
                            self.push_tg_log(&format!(
                                "[INFO] Imported Telegram proxy config from {}",
                                path.display()
                            ));
                            if !self.tgproxy_after_config_saved(true) {
                                self.notify(
                                    NoticeKind::Success,
                                    self.lv(
                                        "Настройки tg-ws-proxy импортированы.",
                                        "tg-ws-proxy settings imported.",
                                    ),
                                );
                            }
                        }
                        Err(e) => {
                            self.notify(
                                NoticeKind::Error,
                                format!(
                                    "{}: {e}",
                                    self.lv(
                                        "Не удалось сохранить импортированные настройки",
                                        "Could not save the imported settings"
                                    )
                                ),
                            );
                        }
                    },
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            ModalCmd::TgProxyStopExternalConfirm => {
                self.tgproxy_spawn_action(TgProxyAction::StopExternal);
            }
            ModalCmd::TgProxyDeleteBackupConfirm(path) => {
                match tgproxy::delete_backup(&path) {
                    Ok(()) => {
                        self.tg_backups = tgproxy::list_backups();
                        if self.tg_restore_selected.as_ref() == Some(&path) {
                            self.tg_restore_selected = None;
                        }
                        self.push_tg_log(&format!(
                            "[INFO] tg-ws-proxy backup deleted: {}",
                            path.display()
                        ));
                        self.notify(
                            NoticeKind::Success,
                            self.lv(
                                "Резервная копия официального клиента удалена.",
                                "Official client backup copy deleted.",
                            ),
                        );
                    }
                    Err(e) => {
                        let msg = self.tgproxy_error_text(&e);
                        self.notify(NoticeKind::Error, msg);
                    }
                }
            }
            ModalCmd::TgProxyShowModuleFile => {
                let exe = tgproxy::exe_path();
                if exe.is_file() {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg("/select,")
                        .arg(&exe)
                        .spawn();
                } else {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Файл официального клиента не найден.",
                            "The official client file was not found.",
                        ),
                    );
                }
            }
            ModalCmd::TgProxyLaunchModule => self.launch_tgproxy_official_module(),
        }
    }
}

// ===================== rendering =====================

fn make_diag_ask(
    tx: UiSender,
    cancel: Arc<AtomicBool>,
    kind: DiagAskKind,
) -> Box<dyn FnMut(&str) -> String + Send> {
    Box::new(move |snapshot: &str| {
        let (reply_tx, reply_rx) = mpsc::channel::<bool>();
        if tx
            .send(Msg::DiagAsk {
                kind,
                raw: snapshot.to_string(),
                reply: reply_tx,
            })
            .is_err()
        {
            return "N".to_string();
        }
        loop {
            match reply_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) => return if v { "Y".to_string() } else { "N".to_string() },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if cancel.load(Ordering::Relaxed) {
                        return "N".to_string();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return "N".to_string()
                }
            }
        }
    })
}

fn state_label(ru: bool, state: &str) -> String {
    match state {
        "running" => {
            if ru {
                "работает".into()
            } else {
                "running".into()
            }
        }
        "stopped" => {
            if ru {
                "остановлена".into()
            } else {
                "stopped".into()
            }
        }
        "start_pending" => {
            if ru {
                "запускается".into()
            } else {
                "starting".into()
            }
        }
        "stop_pending" => {
            if ru {
                "останавливается".into()
            } else {
                "stopping".into()
            }
        }
        "pause_pending" => {
            if ru {
                "приостанавливается".into()
            } else {
                "pausing".into()
            }
        }
        "continue_pending" => {
            if ru {
                "возобновляется".into()
            } else {
                "resuming".into()
            }
        }
        "paused" => {
            if ru {
                "приостановлена".into()
            } else {
                "paused".into()
            }
        }
        "not_installed" => {
            if ru {
                "не установлена".into()
            } else {
                "not installed".into()
            }
        }
        "unknown" => {
            if ru {
                "неизвестно".into()
            } else {
                "unknown".into()
            }
        }
        other => other.to_string(),
    }
}

fn driver_label(ru: bool, state: &str, hidden_active: bool) -> String {
    let base = match state {
        "running" => {
            if ru {
                "загружен".to_string()
            } else {
                "loaded".to_string()
            }
        }
        "stopped" => {
            if ru {
                "не загружен".to_string()
            } else {
                "not loaded".to_string()
            }
        }
        "not_installed" => {
            if ru {
                "не установлен".to_string()
            } else {
                "not installed".to_string()
            }
        }
        "start_pending" => {
            if ru {
                "загружается".to_string()
            } else {
                "loading".to_string()
            }
        }
        "stop_pending" => {
            if ru {
                "выгружается".to_string()
            } else {
                "unloading".to_string()
            }
        }
        _ => state_label(ru, state),
    };
    if hidden_active {
        if ru {
            format!("{base} (скрыт: Monkey)")
        } else {
            format!("{base} (hidden: Monkey)")
        }
    } else {
        base
    }
}

fn state_color(p: &Palette, state: &str) -> Color32 {
    match state {
        "running" => p.success,
        "start_pending" | "stop_pending" | "pause_pending" | "continue_pending" | "paused" => {
            p.warning
        }
        "stopped" | "not_installed" => p.text_secondary,
        "unknown" => p.error,
        _ => p.text_secondary,
    }
}

fn test_mode_label(mode: TestMode) -> &'static str {
    match mode {
        TestMode::All => "HTTP + DPI",
        TestMode::Standard => "HTTP",
        TestMode::Dpi => "DPI",
    }
}

/// Parses the "[3/14] general (ALT).bat" line printed by `test zapret.ps1`.
fn parse_test_counter(line: &str) -> Option<(u32, u32)> {
    let start = line.find('[')? + 1;
    let rest = &line[start..];
    let end = rest.find(']')?;
    let (n, m) = rest[..end].split_once('/')?;
    let n: u32 = n.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if n == 0 || m == 0 {
        None
    } else {
        Some((n, m))
    }
}

fn score_text(has: bool, value: f64) -> String {
    if has {
        format!("{:.0}%", value)
    } else {
        "—".to_string()
    }
}

fn game_label(ru: bool, mode: u8) -> String {
    match mode {
        1 => "TCP".into(),
        2 => "UDP".into(),
        3 => "TCP + UDP".into(),
        _ => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
    }
}

fn ipset_label(ru: bool, mode: &str) -> String {
    match mode {
        "loaded" => {
            if ru {
                "По списку".into()
            } else {
                "From list".into()
            }
        }
        "any" => {
            if ru {
                "Все адреса".into()
            } else {
                "All addresses".into()
            }
        }
        _ => {
            if ru {
                "Выключен".into()
            } else {
                "Disabled".into()
            }
        }
    }
}

fn ipset_value_label(ru: bool, mode: &str) -> String {
    match mode {
        "loaded" => {
            if ru {
                "по списку".into()
            } else {
                "from list".into()
            }
        }
        "any" => {
            if ru {
                "все адреса".into()
            } else {
                "all addresses".into()
            }
        }
        _ => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
    }
}

fn youtube_ws_label(ru: bool, mode: &str) -> String {
    match mode {
        "disabled" | "" => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
        "ws-fake" => "WS Fake".into(),
        "ws-disorder" => "WS Disorder".into(),
        "ws-disorder2" => "WS Disorder 2".into(),
        other => other.to_string(),
    }
}

fn decode_icon() -> Option<(usize, usize, Vec<u8>)> {
    let bytes = include_bytes!("../app.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Some((
            info.width as usize,
            info.height as usize,
            data.to_vec(),
        )),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(info.width as usize * info.height as usize * 4);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Some((info.width as usize, info.height as usize, out))
        }
        _ => None,
    }
}

impl App {




















    fn remote_error_text(&self) -> Option<String> {
        self.tg_remote_error
            .as_ref()
            .map(|e| self.tgproxy_error_text(e))
    }

    // ===================== user lists editor (Lists tab) =====================

























    fn handle_resize(&mut self, ctx: &egui::Context) {
        if self.maximized {
            return;
        }
        // Do not start resizing the window from under an open modal dialog.
        if self.modal.is_some() || self.backup_dialog.is_some() {
            return;
        }
        let screen = ctx.screen_rect();
        let pos = match ctx.input(|i| i.pointer.hover_pos()) {
            Some(p) => p,
            None => return,
        };
        let m = 6.0;
        let left = pos.x <= screen.left() + m;
        let right = pos.x >= screen.right() - m;
        let top = pos.y <= screen.top() + m;
        let bottom = pos.y >= screen.bottom() - m;
        let dir = match (left, right, top, bottom) {
            (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
            (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
            (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
            (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
            (true, _, _, _) => Some(egui::ResizeDirection::West),
            (_, true, _, _) => Some(egui::ResizeDirection::East),
            (_, _, true, _) => Some(egui::ResizeDirection::North),
            (_, _, _, true) => Some(egui::ResizeDirection::South),
            _ => None,
        };
        if let Some(dir) = dir {
            ctx.set_cursor_icon(match dir {
                egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
                    egui::CursorIcon::ResizeNwSe
                }
                egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
                    egui::CursorIcon::ResizeNeSw
                }
                egui::ResizeDirection::North | egui::ResizeDirection::South => {
                    egui::CursorIcon::ResizeVertical
                }
                _ => egui::CursorIcon::ResizeHorizontal,
            });
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }
}

impl App {























































}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Ok(mut guard) = self.ctx_holder.lock() {
            if guard.is_none() {
                *guard = Some(ctx.clone());
            }
        }
        self.ensure_icon(ctx);
        if !self.window_rounded {
            self.window_rounded = true;
            #[cfg(target_os = "windows")]
            {
                apply_rounded_window_corners(frame);
                apply_window_icon(frame);
            }
        }

        let manual_nav_input = ctx.input(|i| {
            i.raw_scroll_delta.x != 0.0
                || i.raw_scroll_delta.y != 0.0
                || i.pointer.any_pressed()
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::PageUp
                                | egui::Key::PageDown
                                | egui::Key::Home
                                | egui::Key::End
                                | egui::Key::ArrowUp
                                | egui::Key::ArrowDown,
                            pressed: true,
                            ..
                        }
                    )
                })
        });
        if manual_nav_input {
            self.nav_pinned_key = None;
        }

        let viewport = ctx.input(|i| i.viewport().clone());
        self.maximized = viewport.maximized.unwrap_or(false);
        // Used to decide whether a Windows notification is needed in addition
        // to the in-app toast (only when the window is not in the foreground).
        let focused_now = viewport.focused.unwrap_or(true);
        let focus_gained = focused_now && !self.window_focused;
        self.window_focused = focused_now;
        if viewport.close_requested() && !self.quitting {
            if self.request_close(ctx) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        while let Ok(msg) = self.rx.try_recv() {
            self.handle(msg);
        }
        // F1 toggles the built-in help window; Esc closes it. Modal dialogs
        // keep priority for Esc while they are open.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1))
            && self.modal.is_none()
        {
            self.help_open = !self.help_open;
            if self.help_open {
                self.notif_open = false;
            }
        }
        if self.help_open
            && self.modal.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.help_open = false;
        }
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_user_input = Instant::now();
            *self.shared.last_input.lock().unwrap() = self.last_user_input;
        }
        // Unsaved list edits count as user activity and block automatic
        // updates (both the UI path and the background worker path).
        let unsaved_lists = self.has_unsaved_lists();
        self.shared
            .unsaved_lists
            .store(unsaved_lists, Ordering::SeqCst);
        if unsaved_lists {
            self.last_user_input = Instant::now();
            *self.shared.last_input.lock().unwrap() = self.last_user_input;
        }
        self.tick_timers(ctx);
        if self.force_apply_requested {
            self.force_apply_requested = false;
            self.try_apply_pending(ctx, true);
        }
        self.try_apply_pending(ctx, false);
        self.handle_resize(ctx);

        let bg = Palette::for_theme(&self.settings.theme).bg;
        let tab = self.tab;
        if tab != self.last_tab {
            self.last_tab = tab;
            let pending_nav = self.nav_scroll_pending_key;
            if pending_nav.is_none() {
                self.nav_pinned_key = None;
            }
            self.nav_active = pending_nav.unwrap_or_else(|| nav_default_key(tab));
            self.nav_skip_spy = pending_nav.is_some();
            self.nav_anchors.clear();
            self.nav_pending_offset = None;
            self.nav_scrollable = false;
            self.nav_page_offset = 0.0;
            self.nav_view_top = 0.0;
            if tab == Tab::Overview {
                self.refresh_status_async();
            }
            if tab == Tab::Strategies {
                if let Some(run) =
                    match_running_strategy(&self.strategies, self.status.strategy.as_deref())
                {
                    self.selected = Some(run);
                }
                self.scroll_strategy_to_selected = true;
            }
            if tab == Tab::Finder && self.busy_kind != BusyKind::Test {
                self.refresh_results();
            }
            if tab == Tab::TgProxy {
                self.tgproxy_reload_all();
            }
            if tab == Tab::Dpi {
                self.status = core::read_status(&self.env);
                self.dpi_reload_all();
            }
            if tab == Tab::Lists {
                self.last_lists_poll = None;
            }
        }
        if tab == Tab::Dpi {
            let due = self
                .dpi_last_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1500));
            if due {
                self.dpi_present = dpi::is_installed();
                self.dpi_installed = dpi::installed_info();
                self.dpi_last_poll = Some(Instant::now());
            }
        }
        if tab == Tab::TgProxy {
            let due = self
                .tg_last_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1500));
            if due {
                self.tg_present = tgproxy::is_installed();
                self.tg_installed = tgproxy::installed_info();
                self.tg_status = tgproxy::status();
                self.tg_import_candidate =
                    tgproxy::discover_external_config(&self.settings.lang).map(|(p, _)| p);
                self.tg_failed_version = tgproxy::failed_update_version();
                self.tg_last_poll = Some(Instant::now());
            }
        }
        if tab == Tab::Lists {
            let due = self
                .last_lists_poll
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(1000));
            if due {
                self.last_lists_poll = Some(Instant::now());
                self.poll_list_files();
            }
        } else {
            self.last_lists_poll = None;
        }
        if focus_gained && tab == Tab::Overview {
            self.refresh_status_async();
        }
        // Periodic status polling runs only while the Overview tab is visible
        // and the window is shown (not minimized / hidden in the tray).
        self.shared.status_poll_active.store(
            tab == Tab::Overview && !self.quitting && tray::main_window_visible(),
            Ordering::Relaxed,
        );

        egui::TopBottomPanel::top("topbar")
            .exact_height(52.0)
            .frame(egui::Frame::none().fill(bg))
            .show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(30.0)
            .frame(egui::Frame::none().fill(bg))
            .show(ctx, |ui| self.status_bar(ui));
        if self.settings.sidebar_collapsed {
            egui::SidePanel::left("nav")
                .resizable(false)
                .exact_width(56.0)
                .frame(egui::Frame::none().fill(bg))
                .show(ctx, |ui| self.side_rail(ui));
        } else {
            egui::SidePanel::left("nav")
                .resizable(false)
                .exact_width(240.0)
                .frame(egui::Frame::none().fill(bg))
                .show(ctx, |ui| self.side(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(bg))
            .show(ctx, |ui| match tab {
                Tab::Overview
                | Tab::Lists
                | Tab::ZapretSettings
                | Tab::AppSettings
                | Tab::TgProxy
                | Tab::Dpi => {
                    if matches!(
                        tab,
                        Tab::Overview
                            | Tab::Lists
                            | Tab::ZapretSettings
                            | Tab::AppSettings
                            | Tab::TgProxy
                            | Tab::Dpi
                    ) {
                        let title = match tab {
                            Tab::Overview => self.lv("Главное", "Overview"),
                            Tab::Lists => self.lv("Списки", "Lists"),
                            Tab::ZapretSettings => {
                                self.lv("Настройки zapret", "zapret settings")
                            }
                            Tab::AppSettings => {
                                self.lv("Настройки приложения", "App settings")
                            }
                            Tab::TgProxy => self.lv("Telegram-прокси", "Telegram proxy"),
                            Tab::Dpi => self.lv("DPI-детектор", "DPI detector"),
                            _ => String::new(),
                        };
                        egui::Frame::none()
                            .inner_margin(Margin {
                                left: 24.0,
                                right: 24.0,
                                top: 12.0,
                                bottom: 8.0,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.page_header(ui, tab, &title);
                            });
                    }
                    // The scroll bar lives at the very edge of the window; the
                    // page margin sits inside the scroll area so all tabs share
                    // the same bar position.
                    let mut page_area = egui::ScrollArea::vertical()
                    .drag_to_scroll(self.settings.drag_scroll_by_mouse)
                        .id_salt(("page_scroll", tab as u8))
                        .auto_shrink([false, false]);
                    if let Some(offset) = self.nav_pending_offset.take() {
                        page_area = page_area.vertical_scroll_offset(offset);
                    }
                    let page_scroll = page_area.show(ui, |ui| {
                            egui::Frame::none()
                                .inner_margin(Margin::same(24.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if tab == Tab::Overview {
                                        self.overview(ui);
                                    } else if tab == Tab::Lists {
                                        self.lists_tab(ui);
                                    } else if tab == Tab::ZapretSettings {
                                        self.settings_tab(ui, SettingsPart::Zapret);
                                    } else if tab == Tab::AppSettings {
                                        self.settings_tab(ui, SettingsPart::App);
                                    } else if tab == Tab::Dpi {
                                        self.dpi_tab(ui);
                                    } else {
                                        self.tgproxy_tab(ui);
                                    }
                                });
                        });
                    let scrollable =
                        page_scroll.content_size.y > page_scroll.inner_rect.height() + 1.0;
                    let max_offset = (page_scroll.content_size.y
                        - page_scroll.inner_rect.height())
                    .max(0.0);
                    let at_bottom =
                        scrollable && page_scroll.state.offset.y >= max_offset - 2.0;
                    // A sidebar click on a section of another tab (or a
                    // settings chip) lands here: anchors are known only after
                    // that page has been laid out.
                    let mut nav_jump_pending = false;
                    if let Some(key) = self.nav_scroll_pending_key.take() {
                        if let Some((_, y)) =
                            self.nav_anchors.iter().find(|(k, _)| *k == key)
                        {
                            let target = (page_scroll.state.offset.y
                                + (*y - (page_scroll.inner_rect.top() + 14.0)))
                                .clamp(0.0, max_offset);
                            self.nav_pending_offset = Some(target);
                            self.nav_active = key;
                            self.nav_pinned_key = Some(key);
                            nav_jump_pending = true;
                            if tray::main_window_visible() {
                                ui.ctx().request_repaint();
                            }
                        }
                    }
                    self.finish_nav_spy(
                        page_scroll.state.offset.y,
                        page_scroll.inner_rect.top(),
                        at_bottom,
                        scrollable,
                    );
                    if nav_jump_pending {
                        // The offset is applied on the next frame; suppress the
                        // scroll-spy for that frame so the clicked item stays lit.
                        self.nav_skip_spy = true;
                    }
                }
                Tab::Strategies => {
                    egui::Frame::none()
                        .inner_margin(Margin::same(24.0))
                        .show(ui, |ui| self.strategies_tab(ui));
                }
                Tab::Finder => {
                    self.finder_panel(ui);
                }
            });

        self.draw_notifications(ctx);
        self.draw_help_window(ctx);
        self.draw_integrity_dialog(ctx);
        self.draw_backup_dialog(ctx);
        self.draw_modal(ctx);
        self.draw_toast(ctx);
        let active = self.busy
            || self.dpi_running
            || self.progress.is_some()
            || self.shared.testing.load(Ordering::Relaxed)
            || self.shared.dpi_op_busy.load(Ordering::Relaxed)
            || self.shared.tgproxy_busy.load(Ordering::Relaxed)
            || self.shared.update_running.load(Ordering::Relaxed)
            || self.shared.lists_running.load(Ordering::Relaxed);
        // Background workers wake the UI through UiSender, so idle pages such
        // as Overview / Telegram connection do not need a polling repaint at
        // all. Keep a 1 s cadence only for pages that display live polling
        // data (lists file checks, DPI status, settings countdowns, logs).
        // While the window is hidden in the tray, do not schedule repaints:
        // eframe/winit would otherwise spin in ControlFlow::Poll because a
        // hidden window never delivers RedrawRequested (100% CPU on one core).
        if tray::main_window_visible() {
            if active {
                ctx.request_repaint_after(Duration::from_millis(150));
            } else {
                let periodic = matches!(self.tab, Tab::Lists | Tab::Dpi | Tab::AppSettings)
                    || (self.tab == Tab::TgProxy && self.nav_active == "tgproxy_log");
                if periodic {
                    ctx.request_repaint_after(Duration::from_millis(1000));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.no_save_on_exit {
            self.save_settings();
        }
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
