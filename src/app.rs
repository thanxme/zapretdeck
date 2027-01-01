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
mod theme_bg;
mod theme_picker;
mod widgets;

// Pages and overlays.
mod changelog_ui;
mod dialogs;
mod dpi_page;
mod finder;
mod lists_page;
mod log_support;
mod logs_ui;
mod methods;
mod net_ui;
mod overview;
mod settings_page;
mod strategies;
mod tgproxy_page;
mod watchdog_ui;

// Navigation, update dialogs, DPI presentation and background workers.
mod background;
mod dpi_ui;
mod helpers;
mod navigation;
mod update_actions;
mod actions_handler;
mod message_handling;
mod render_helpers;
mod transfer_wizard;
mod watchdog_worker;
mod window_impl;
mod wizard;

// Re-export shared building blocks into the app module root so main code and
// child modules can use them without long paths.
use background::*;
use dpi_page::*;
use dpi_ui::*;
use helpers::*;
use log_support::*;
use render_helpers::*;
use transfer_wizard::TransferWizard;
use wizard::{wizard_update_state, WizardState};
use nav::*;
use net_ui::*;
use theme::*;
use theme_picker::*;
use watchdog_ui::*;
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
    Watchdog,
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

// Test-results log geometry. Logs use the same floating scrollbar as every
// other scroll area; the invisible wheel zone is the narrow strip at the right
// edge. The wheel scrolls the block only while the pointer is inside that strip.
const RESULTS_LOG_HEIGHT: f32 = 260.0;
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
    OpenChangelog,
    WizardInstallService,
    ClearHistory,
    RunAfterStopService(String),
    SwitchService(String),
    /// Pin the best strategy from the test result dialog to the current network.
    RememberNetwork(String),
    ApplyUpdate(String),
    ReinstallZapret,
    DownloadZapret,
    RollbackUpdate(PathBuf),
    DiagAnswer(bool),
    DownloadIpset,
    ClearResults,
    CloseToTray,
    ExitApp,
    ResetSettings,
    DeleteAppData,
    HideConfirmEnable,
    HideConfirmNew,
    CancelHideEnable,
    ExcludeIntegrityFile(String),
    ExcludeIntegrityFolder(String),
    DpiRemoveConfirm,
    DpiClearReportsConfirm,
    DpiShowModuleFile,
    DpiLaunchModule,
    TgProxyShowModuleFile,
    TgProxyLaunchModule,
    ManagerDownloadApply,
    ManagerApplyNow,
    ManagerRestore(PathBuf),
    TgProxyDownloadConfirm,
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
enum HostsDialogScreen {
    Update,
    UpToDate,
    Restore,
}

/// Custom hosts update dialog: shows the entries that will be added, the
/// automatic backup/rollback controls and the backup restore picker.
struct HostsDialog {
    content: String,
    new_lines: Vec<String>,
    stats: (usize, usize),
    backups: Vec<core::HostsBackup>,
    screen: HostsDialogScreen,
    restore_sel: usize,
    restore_back: HostsDialogScreen,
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


#[derive(Clone, Copy)]
enum DiagAskKind {
    Cache,
    Conflicts,
}

enum Msg {
    Log(String),
    WizardGithubCheck(bool),
    WizardUpdateCheck {
        local: String,
        remote: Result<String, core::NetError>,
    },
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
    /// Per-network strategy memory state pushed by the background poller.
    NetStatus {
        current: Option<core::NetIdentity>,
        enabled: bool,
        entries: Vec<(String, core::NetStrategyEntry)>,
    },
    /// A network-triggered strategy switch finished (or failed).
    NetSwitchDone {
        network: String,
        strategy: String,
        ok: bool,
        as_service: bool,
    },
    /// The strategy pinned for the new network is not installed anymore.
    NetSwitchMissing {
        network: String,
        strategy: String,
    },
    /// Watchdog state (phase, last check, pause, network) for the UI.
    WatchdogUpdate(core::WatchdogSnapshot),
    /// Watchdog transition worth logging / notifying (never routine checks).
    WatchdogEvent(core::WEvent),
    /// Result of the "check address" button in the add-target dialog.
    WatchdogTargetCheck(Result<u32, String>),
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
        ok: bool,
        error: String,
        warning: Option<String>,
    },
    TgProxyInstallDone {
        result: Result<tgproxy::InstallOutcome, String>,
    },
    TgProxyActionDone {
        action: TgProxyAction,
        result: Result<(), String>,
    },
    TgProxyRemoveDone(Result<(), String>),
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
    DpiInstallDone {
        result: Result<(String, Option<PathBuf>), String>,
    },
    DpiRemoveDone(Result<(), String>),
    /// One resolver preflight finished (preset id or `custom`).
    DpiResolverProbed {
        id: String,
        probe: crate::core::ResolverProbe,
        custom_sig: Option<String>,
    },
    DpiDnsApplied {
        outcome: crate::core::DnsApplyOutcome,
    },
    DpiDnsReverted {
        record_id: String,
        result: Result<(), String>,
    },
    DpiDnsReset {
        result: Result<String, String>,
    },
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
    OpenChangelog,
    StartWizard,
    OpenTransfer,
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
    TgProxyRemove,
    TgProxyRegenerateSecret,
    TgProxyImportConfig,
    TgProxyStopExternal,
    DpiRun,
    DpiStop,
    DpiOpenFolder,
    DpiInstallLatest,
    DpiRemove,
    DpiClearLog,
    DpiClearResults,
    DpiClearReports,
    DpiSelectHistory(String),
    DpiOpenLastReport,
    DpiOpenModule,
    TgProxyOpenModule,
    /// DPI diagnostics fixes (2.4): safe, reversible actions only.
    DpiApplyDoh(core::ActiveAdapter, core::DohResolver),
    DpiRevertDns(String),
    DpiOpenDnsSettings,
    DpiOpenNetworkSettings,
    DpiOpenHostsFile,
    DpiOpenHostsRestore,
    DpiOpenProcesses,
    DpiStartBypass,
    DpiPickStrategy,
    DpiRelaunchAdmin,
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
    /// Auto-selection mode: false = by schedule (auto_secs), true = by the
    /// watchdog monitoring trigger.
    auto_trigger: Arc<AtomicBool>,
    /// Unix time of the last automatic full strategy test (cooldown).
    auto_last_ts: Arc<AtomicU64>,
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
    // tg-ws-proxy module: in-flight operation guard.
    tgproxy_busy: Arc<AtomicBool>,
    // DPI Detector official module operation guard.
    dpi_op_busy: Arc<AtomicBool>,
    // True while a modal/overlay dialog is open in the UI thread; the network
    // poller defers automatic strategy switches while it is set.
    modal_open: Arc<AtomicBool>,
    // Connection watchdog (2.2): settings mirrors, manual probe request,
    // thread guard, user-stop intent, reselect handshake and monitoring data.
    watchdog_enabled: Arc<AtomicBool>,
    watchdog_interval: Arc<AtomicU64>,
    watchdog_restart: Arc<AtomicBool>,
    watchdog_reselect: Arc<AtomicBool>,
    watchdog_monitor: Arc<AtomicBool>,
    watchdog_probe_now: Arc<AtomicBool>,
    watchdog_busy: Arc<AtomicBool>,
    watchdog_user_stopped: Arc<AtomicBool>,
    watchdog_reselecting: Arc<AtomicBool>,
    watchdog_reselect_outcome: Arc<Mutex<Option<core::ReselectOutcome>>>,
    watchdog_snapshot: Arc<Mutex<core::WatchdogSnapshot>>,
    watchdog_history: Arc<Mutex<core::WatchdogHistory>>,
    watchdog_history_gen: Arc<AtomicU64>,
    /// Current check targets (built-in + custom), persisted to
    /// `watchdog-targets.json` and shared with the watchdog worker.
    watchdog_targets: Arc<Mutex<Vec<core::TargetDef>>>,
    /// Effective success rule (preset or custom), shared with the worker.
    watchdog_rule: Arc<Mutex<core::SuccessRule>>,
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
            auto_trigger: Arc::new(AtomicBool::new(settings.auto_select_mode == "trigger")),
            auto_last_ts: Arc::new(AtomicU64::new(settings.auto_select_last_ts)),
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
            dpi_op_busy: Arc::new(AtomicBool::new(false)),
            modal_open: Arc::new(AtomicBool::new(false)),
            watchdog_enabled: Arc::new(AtomicBool::new(settings.watchdog_enabled)),
            watchdog_interval: Arc::new(AtomicU64::new(settings.watchdog_interval as u64)),
            watchdog_restart: Arc::new(AtomicBool::new(settings.watchdog_restart)),
            watchdog_reselect: Arc::new(AtomicBool::new(settings.watchdog_reselect)),
            watchdog_monitor: Arc::new(AtomicBool::new(settings.watchdog_monitor)),
            watchdog_probe_now: Arc::new(AtomicBool::new(false)),
            watchdog_busy: Arc::new(AtomicBool::new(false)),
            watchdog_user_stopped: Arc::new(AtomicBool::new(false)),
            watchdog_reselecting: Arc::new(AtomicBool::new(false)),
            watchdog_reselect_outcome: Arc::new(Mutex::new(None)),
            watchdog_snapshot: Arc::new(Mutex::new(core::WatchdogSnapshot::default())),
            watchdog_history: Arc::new(Mutex::new(core::load_watchdog_history())),
            watchdog_history_gen: Arc::new(AtomicU64::new(0)),
            watchdog_targets: Arc::new(Mutex::new(core::load_watchdog_targets())),
            watchdog_rule: Arc::new(Mutex::new(settings.watchdog_success_rule())),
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
    /// A save happened and the bypass is restarted; the page-level banner
    /// offers "Restart bypass" until then.
    restart_pending: bool,
    /// Whether the list of validation notes under the editor is expanded.
    issues_expanded: bool,
    /// Whether the editor is expanded to the full text height (no inner
    /// scroll). Collapsed editors fill the available card height and scroll
    /// inside their own numbered viewport.
    field_expanded: bool,
    /// 1-based line to jump to (click on "Line N" in a validation note); the
    /// editor moves the caret there and scrolls the line into view.
    jump_line: Option<usize>,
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
                jump_line: None,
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
                jump_line: None,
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
                jump_line: None,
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
    is_admin: bool,
    maximized: bool,
    // Set once the user chose to close the app; lets the pending window close
    // request through instead of being turned into hide-to-tray.
    quitting: bool,
    hide_at: Option<Instant>,
    // Backups offered by the "Restore from backup" dialog (one row/button each).
    backup_dialog: Option<Vec<PathBuf>>,
    // Last saved integrity check result and its structured dialog.
    integrity: Option<core::FileCheck>,
    integrity_error: bool,
    integrity_dialog_open: bool,
    // True while a clean reinstall is being staged (for error wording).
    reinstall_prepping: bool,
    // Pending state of the "Hide WinDivert from anti-cheats" toggle while a
    // repository check or file/driver swap is running.
    hide_pending: Option<bool>,
    // windivert-hide files waiting for the user's confirmation (cached or
    // fetched from the repository).
    pending_hide_files: Option<core::HideFiles>,
    // Custom "Обновление файла hosts" dialog (preview/backup/restore).
    hosts_dialog: Option<HostsDialog>,
    // Incremented each time the hosts dialog is opened: each dialog (and each
    // of its screens) gets its own egui Area id, so a short screen opened after
    // a tall one never inherits the previous height.
    hosts_dialog_gen: u64,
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

    // Optional official tg-ws-proxy client: installed module state, process
    // status and settings form (only download / open / remove is supported).
    tg_present: bool,
    tg_installed: Option<tgproxy::InstalledInfo>,
    tg_status: tgproxy::ProcessStatus,
    tg_busy_label: Option<String>,
    tg_last_poll: Option<Instant>,
    tg_config_error: bool,
    // Inline validation errors for the Telegram proxy settings form.
    tg_basic_error: Option<String>,
    tg_advanced_error: Option<String>,
    tg_import_candidate: Option<PathBuf>,
    tg_advanced_open: bool,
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
    // Whether the full check-history list is expanded under the recent tiles.
    dpi_history_open: bool,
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
    // "What's new" modal with the version history. prev_open suppresses the
    // outside click that opened it on the first frame (like modal_prev_open).
    changelog_open: bool,
    changelog_prev_open: bool,
    // First-run setup wizard (overlay). See app/wizard.rs.
    wizard: Option<WizardState>,
    // True while the strategy test was started from the wizard: the next
    // TestDone fills the wizard result instead of opening the usual dialog.
    wizard_pending_test: bool,
    // "Setup and maintenance" wizard (2.5): profile export/import and the
    // support report. Opened from the setup wizard's first screen and from
    // Application settings.
    transfer: Option<TransferWizard>,
    window_focused: bool,
    window_rounded: bool,
    // Embedded background artworks for the two themed skins (decoded lazily
    // and reused by the theme preview cards).
    theme_bg: theme_bg::ThemeBg,

    // Per-network strategy memory (2.3): current network, global auto-switch
    // toggle, saved entries (newest first) and the "Saved networks" dialog.
    net_current: Option<core::NetIdentity>,
    net_enabled: bool,
    net_entries: Vec<(String, core::NetStrategyEntry)>,
    net_dialog: Option<NetDialogState>,

    // Connection watchdog (2.2): last state pushed by the worker, cached
    // monitoring history (reloaded when its generation changes) and the
    // detailed monitoring modal.
    wd_snapshot: core::WatchdogSnapshot,
    wd_history_cache: core::WatchdogHistory,
    wd_history_gen: u64,
    wd_detail: Option<WatchdogDetailState>,
    wd_target_dialog: Option<WatchdogTargetDialogState>,
    wd_rule_dialog: Option<WatchdogRuleDialogState>,
    wd_target_search: String,

    // DPI diagnostics with safe actions (2.4): recommendations, resolver
    // probes, DoH apply/revert, local action journal and the fix wizard.
    dpi_fix: DpiFixState,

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


#[cfg(test)]
mod tests;
