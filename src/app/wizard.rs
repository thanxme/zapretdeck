//! First-run setup wizard (variant A): a step-by-step modal overlay.
//!
//! Steps: folder → environment check → strategy → enable bypass →
//! Telegram proxy (optional) → autostart and finish. Long operations reuse the
//! regular background jobs (`download_zapret`, strategy tests, service/manual
//! run, native proxy) and only run after an explicit button click.
use super::*;
use crate::core;
use eframe::egui;
use egui::{Color32, Margin, RichText, Rounding, Sense, Stroke};
use std::os::windows::process::CommandExt;
use std::process::Stdio;

pub(super) const WIZARD_STEPS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum WizardStep {
    Folder,
    Env,
    Strategy,
    Enable,
    TgProxy,
    Finish,
}

impl WizardStep {
    pub(super) fn index(self) -> usize {
        match self {
            WizardStep::Folder => 0,
            WizardStep::Env => 1,
            WizardStep::Strategy => 2,
            WizardStep::Enable => 3,
            WizardStep::TgProxy => 4,
            WizardStep::Finish => 5,
        }
    }

    pub(super) fn from_index(index: usize) -> WizardStep {
        match index {
            0 => WizardStep::Folder,
            1 => WizardStep::Env,
            2 => WizardStep::Strategy,
            3 => WizardStep::Enable,
            4 => WizardStep::TgProxy,
            _ => WizardStep::Finish,
        }
    }

    pub(super) fn next(self) -> WizardStep {
        WizardStep::from_index((self.index() + 1).min(WIZARD_STEPS - 1))
    }

    pub(super) fn prev(self) -> WizardStep {
        WizardStep::from_index(self.index().saturating_sub(1))
    }
}

/// State of the automatic zapret update check on the first wizard screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WizardUpdate {
    Idle,
    Checking,
    UpToDate(String),
    Available { local: String, remote: String },
    Failed,
}

/// Interprets the result of `core::remote_version()` for the wizard's first
/// screen (kept free-standing so the logic is unit-testable).
pub(super) fn wizard_update_state(
    local: &str,
    remote: Result<String, core::NetError>,
) -> WizardUpdate {
    match remote {
        Ok(r) if core::version_newer(local, &r) => WizardUpdate::Available {
            local: local.to_string(),
            remote: r,
        },
        Ok(_) => WizardUpdate::UpToDate(local.to_string()),
        Err(_) => WizardUpdate::Failed,
    }
}

pub(super) struct WizardState {
    pub(super) step: WizardStep,
    pub(super) strategy: Option<String>,
    pub(super) github: Option<bool>,
    pub(super) github_started: bool,
    pub(super) test_pending: bool,
    pub(super) test_done: bool,
    pub(super) test_cancelled: bool,
    pub(super) proxy_result: Option<Result<(), String>>,
    /// Automatic zapret update check shown on the first screen.
    pub(super) update_check: WizardUpdate,
}

impl WizardState {
    pub(super) fn new() -> WizardState {
        WizardState::at_step(WizardStep::Folder)
    }

    /// Starts the wizard directly on `step` (used to resume on the environment
    /// check after an elevated relaunch from that step).
    pub(super) fn at_step(step: WizardStep) -> WizardState {
        WizardState {
            step,
            strategy: None,
            github: None,
            github_started: false,
            test_pending: false,
            test_done: false,
            test_cancelled: false,
            proxy_result: None,
            update_check: WizardUpdate::Idle,
        }
    }
}

enum WizardCmd {
    Next,
    Back,
    Skip,
    Finish,
    DownloadZapret,
    RefreshEnv,
    RetryChecks,
    RunAutoTest,
    StopTest,
    ConfirmInstallService,
    RunManual,
    StartNativeProxy,
    OpenTgLink,
    CopyTgLink,
    RelaunchAdmin,
    ReinstallZapret,
    OpenBinFolder,
    GoFolder,
    CreateShortcut,
    /// Opens the "Setup and maintenance" wizard (profile / support report).
    OpenTransfer,
    /// Re-checks the zapret update on the first screen.
    CheckZapretUpdate,
    /// Runs the regular interactive zapret update check (shown in a modal).
    OpenUpdateCheck,
}

/// Environment check result that allows leaving the "Check" step: admin
/// rights, a valid zapret folder and a usable WinDivert driver pair. A hidden
/// driver (WinDivert.dll + Monkey64.sys) is a valid working state.
pub(super) fn wizard_env_ready(admin: bool, env_valid: bool, hide: core::HideState) -> bool {
    admin
        && env_valid
        && matches!(hide, core::HideState::Normal | core::HideState::Hidden)
}

/// Whether the "Next"/"Done" button is enabled for the current step.
pub(super) fn wizard_can_next(
    step: WizardStep,
    env_valid: bool,
    env_ready: bool,
    strategy_set: bool,
    busy: bool,
    testing: bool,
) -> bool {
    match step {
        WizardStep::Folder => env_valid && !busy,
        WizardStep::Env => env_ready && !busy,
        WizardStep::Strategy => strategy_set && !busy && !testing,
        WizardStep::Enable => !busy && !testing,
        WizardStep::TgProxy => !busy && !testing,
        WizardStep::Finish => !busy,
    }
}

impl App {
    pub(super) fn start_wizard(&mut self) {
        self.modal = None;
        self.wizard_pending_test = false;
        // Resume on the saved step only after an elevated relaunch (the
        // environment check); normal starts and restarts begin at step 1.
        let step = WizardStep::from_index(self.settings.onboarding_step as usize);
        self.wizard = Some(if step == WizardStep::Folder {
            WizardState::new()
        } else {
            WizardState::at_step(step)
        });
    }

    fn finish_wizard(&mut self, completed: bool) {
        self.settings.onboarding_done = true;
        self.settings.onboarding_step = 0;
        self.save_settings();
        self.wizard = None;
        self.wizard_pending_test = false;
        if completed {
            self.tab = Tab::Overview;
            self.nav_skip_spy = false;
            self.notify(
                NoticeKind::Success,
                self.lv("Мастер настройки завершён.", "Setup wizard completed."),
            );
        }
    }

    /// Drops the "resume on the environment check" marker once the user leaves
    /// that step after an elevated relaunch.
    fn clear_wizard_resume_step(&mut self) {
        if self.settings.onboarding_step != 0 {
            self.settings.onboarding_step = 0;
            self.save_settings();
        }
    }

    fn start_wizard_test(&mut self) {
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        self.user_start_test(TestMode::All);
        if self.shared.testing.load(Ordering::SeqCst) {
            self.wizard_pending_test = true;
            if let Some(w) = self.wizard.as_mut() {
                w.test_pending = true;
                w.test_done = false;
                w.test_cancelled = false;
                w.proxy_result = None;
            }
        }
    }

    /// Checks the latest zapret version in the background for the first
    /// wizard screen (the result arrives as `Msg::WizardUpdateCheck`).
    fn start_wizard_update_check(&self, local: String) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let remote = core::remote_version();
            let _ = tx.send(Msg::WizardUpdateCheck { local, remote });
        });
    }

    fn start_github_check(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let ok = core::http_get_text(
                "https://api.github.com/zen",
                &[],
                Some("ZapretDeck"),
                8,
            )
            .is_ok();
            let _ = tx.send(Msg::WizardGithubCheck(ok));
        });
    }

    /// Draws the wizard overlay. Must be called before `draw_modal` so a
    /// confirmation dialog (for example, service installation) stays on top.
    pub(super) fn draw_wizard(&mut self, ctx: &egui::Context) {
        let Some(mut wiz) = self.wizard.take() else {
            self.wizard_pending_test = false;
            return;
        };
        if wiz.step == WizardStep::Env && wiz.github.is_none() && !wiz.github_started {
            wiz.github_started = true;
            self.start_github_check();
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        let testing = self.shared.testing.load(Ordering::SeqCst);
        let busy = self.busy || testing;
        let env_valid = self.env.valid();
        let env_hide = if env_valid {
            core::hide_state(&self.env)
        } else {
            core::HideState::Unknown
        };
        let env_ready = wizard_env_ready(core::is_admin(), env_valid, env_hide);
        let mut cmd: Option<WizardCmd> = None;
        let mut lang_pick: Option<&'static str> = None;

        // The first screen checks for a newer zapret release once zapret is
        // present (fresh installs start the check after the download finishes).
        if wiz.step == WizardStep::Folder
            && env_valid
            && !busy
            && matches!(wiz.update_check, WizardUpdate::Idle)
        {
            wiz.update_check = WizardUpdate::Checking;
            self.start_wizard_update_check(core::local_version(&self.env));
        }

        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("wizard_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 150),
        );

        let content_w = (screen.width() * 0.74 - 40.0).clamp(560.0, 860.0);
        egui::Area::new(egui::Id::new("wizard_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("wizard_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(content_w + 40.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(content_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(self.lv("Мастер настройки", "Setup wizard"))
                                    .font(font_semi(TEXT_SECTION))
                                    .color(p.text),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let step_txt = format!(
                                        "{} {} {} {}",
                                        self.l("Шаг", "Step"),
                                        wiz.step.index() + 1,
                                        self.l("из", "of"),
                                        WIZARD_STEPS
                                    );
                                    ui.label(
                                        RichText::new(step_txt)
                                            .font(font_reg(TEXT_MUTED))
                                            .color(p.text_secondary),
                                    );
                                    ui.add_space(12.0);
                                    if let Some(lang) =
                                        draw_wizard_lang_switch(ui, &p, &self.settings.lang)
                                    {
                                        lang_pick = Some(lang);
                                    }
                                },
                            );
                        });
                        ui.add_space(12.0);
                        draw_wizard_stepper(ui, &p, ru, wiz.step);
                        ui.add_space(8.0);
                        draw_separator(ui, &p, 4.0, 10.0);
                        // The wizard card is intentionally not scrollable: each
                        // step is sized for the minimum window (1024x800) and
                        // only the strategy list has its own scroll area.
                        match wiz.step {
                            WizardStep::Folder => {
                                self.wizard_step_folder(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                            WizardStep::Env => {
                                self.wizard_step_env(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                            WizardStep::Strategy => {
                                self.wizard_step_strategy(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                            WizardStep::Enable => {
                                self.wizard_step_enable(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                            WizardStep::TgProxy => {
                                self.wizard_step_tgproxy(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                            WizardStep::Finish => {
                                self.wizard_step_finish(ui, &p, ru, &mut wiz, &mut cmd)
                            }
                        }
                        ui.add_space(8.0);
                        draw_separator(ui, &p, 4.0, 10.0);
                        ui.horizontal(|ui| {
                            if draw_btn(
                                ui,
                                &p,
                                &self.lv("Пропустить мастер", "Skip wizard"),
                                BtnKind::Normal,
                                !busy,
                            ) {
                                cmd = Some(WizardCmd::Skip);
                            }
                            if wiz.step == WizardStep::Env {
                                ui.add_space(8.0);
                                if draw_btn(
                                    ui,
                                    &p,
                                    &self.lv("Повторить проверку", "Run checks again"),
                                    BtnKind::Normal,
                                    !busy,
                                ) {
                                    cmd = Some(WizardCmd::RetryChecks);
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let last = wiz.step == WizardStep::Finish;
                                    let next_label = if last {
                                        self.lv("Готово", "Done")
                                    } else {
                                        self.lv("Далее", "Next")
                                    };
                                    let can_next = wizard_can_next(
                                        wiz.step,
                                        env_valid,
                                        env_ready,
                                        wiz.strategy.is_some(),
                                        busy,
                                        testing,
                                    );
                                    if draw_btn(ui, &p, &next_label, BtnKind::Primary, can_next) {
                                        cmd = Some(if last {
                                            WizardCmd::Finish
                                        } else {
                                            WizardCmd::Next
                                        });
                                    }
                                    ui.add_space(8.0);
                                    let can_back =
                                        wiz.step != WizardStep::Folder && !busy;
                                    if draw_btn(
                                        ui,
                                        &p,
                                        &self.lv("Назад", "Back"),
                                        BtnKind::Normal,
                                        can_back,
                                    ) {
                                        cmd = Some(WizardCmd::Back);
                                    }
                                },
                            );
                        });
                    });
            });
        self.wizard = Some(wiz);

        // Apply a language switch from the header after the frame, so the
        // whole wizard is redrawn in the new language at once.
        if let Some(lang) = lang_pick {
            self.settings.lang = lang.to_string();
            self.save_settings();
            self.refresh_tray_tip();
            tray::set_lang(self.settings.lang == "ru");
        }
        if let Some(c) = cmd {
            self.run_wizard_cmd(c);
        }
        // Relaunching as administrator closes this instance; the detached
        // `--elevate-wait` helper starts the elevated copy afterwards.
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn run_wizard_cmd(&mut self, cmd: WizardCmd) {
        match cmd {
            WizardCmd::Next => {
                if let Some(w) = self.wizard.as_mut() {
                    w.step = w.step.next();
                    if w.step == WizardStep::Env {
                        w.github = None;
                        w.github_started = false;
                    }
                }
                self.clear_wizard_resume_step();
            }
            WizardCmd::Back => {
                if let Some(w) = self.wizard.as_mut() {
                    w.step = w.step.prev();
                }
                self.clear_wizard_resume_step();
            }
            WizardCmd::GoFolder => {
                if let Some(w) = self.wizard.as_mut() {
                    w.step = WizardStep::Folder;
                }
                self.clear_wizard_resume_step();
            }
            WizardCmd::ReinstallZapret => self.apply_action(Action::ReinstallZapret),
            WizardCmd::OpenBinFolder => {
                let bin = self.env.bin();
                if bin.is_dir() {
                    let _ = std::process::Command::new("explorer.exe").arg(&bin).spawn();
                }
            }
            WizardCmd::RelaunchAdmin => match spawn_elevate_helper() {
                Ok(()) => {
                    // Come back to the environment check in the elevated copy.
                    self.settings.onboarding_step = WizardStep::Env.index() as u8;
                    self.save_settings();
                    self.quitting = true;
                }
                Err(e) => {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            &format!(
                                "Не удалось перезапустить приложение: {e}. Закройте ZapretDeck и запустите снова от имени администратора."
                            ),
                            &format!(
                                "Could not relaunch the app: {e}. Close ZapretDeck and start it again as administrator."
                            ),
                        ),
                    );
                }
            },
            WizardCmd::Skip => self.finish_wizard(false),
            WizardCmd::Finish => self.finish_wizard(true),
            WizardCmd::DownloadZapret => {
                self.download_zapret();
            }
            WizardCmd::RefreshEnv => {
                self.status = core::read_status(&self.env);
                self.zapret_ver = core::local_version(&self.env);
                self.strategies = self.env.strategies();
                self.refresh_profile();
            }
            WizardCmd::RetryChecks => {
                if let Some(w) = self.wizard.as_mut() {
                    w.github = None;
                    w.github_started = false;
                    w.proxy_result = None;
                }
            }
            WizardCmd::RunAutoTest => self.start_wizard_test(),
            WizardCmd::StopTest => self.stop_test(),
            WizardCmd::ConfirmInstallService => {
                let Some(name) = self.wizard.as_ref().and_then(|w| w.strategy.clone()) else {
                    return;
                };
                let body = self.lv(
                    &format!(
                        "Будет создана и запущена служба Windows «zapret» со стратегией «{name}». Установка изменит систему; остановить или сменить обход можно в разделе «Стратегии».",
                    ),
                    &format!(
                        "The Windows service “zapret” will be created and started with the strategy “{name}”. This changes the system; you can stop or change the bypass in the Strategies section.",
                    ),
                );
                self.modal = Some(Modal {
                    title: self
                        .lv("Установка службы zapret", "Install zapret service")
                        .to_string(),
                    body,
                    cmds: vec![
                        (
                            self.lv("Установить", "Install").to_string(),
                            ModalCmd::WizardInstallService,
                        ),
                        (self.lv("Отмена", "Cancel").to_string(), ModalCmd::Close),
                    ],
                });
            }
            WizardCmd::RunManual => {
                if let Some(name) = self.wizard.as_ref().and_then(|w| w.strategy.clone()) {
                    self.run_manual(name);
                }
            }
            WizardCmd::StartNativeProxy => {
                // Keep the engine setting in sync with what the wizard starts:
                // the default is "official", so without this the Telegram proxy
                // page would still show the official client after enabling the
                // built-in proxy here.
                if self.settings.tgproxy_engine != "native" {
                    self.settings.tgproxy_engine = "native".to_string();
                    self.save_settings();
                }
                let res = self.tgproxy_native_start();
                if let Some(w) = self.wizard.as_mut() {
                    w.proxy_result = Some(res);
                }
            }
            WizardCmd::OpenTgLink => self.apply_action(Action::TgProxyOpenLink),
            WizardCmd::CopyTgLink => self.apply_action(Action::TgProxyCopyLink),
            WizardCmd::CreateShortcut => {
                if core::create_desktop_shortcut() {
                    self.notify(
                        NoticeKind::Success,
                        self.lv("Ярлык на рабочем столе создан.", "Desktop shortcut created."),
                    );
                } else {
                    self.notify(
                        NoticeKind::Warning,
                        self.lv(
                            "Не удалось создать ярлык на рабочем столе.",
                            "Could not create the desktop shortcut.",
                        ),
                    );
                }
            }
            WizardCmd::OpenTransfer => self.open_transfer_wizard(),
            WizardCmd::CheckZapretUpdate => {
                if let Some(w) = self.wizard.as_mut() {
                    w.update_check = WizardUpdate::Idle;
                }
            }
            WizardCmd::OpenUpdateCheck => self.apply_action(Action::CheckUpdates),
        }
    }

    // ===================== step bodies =====================

    fn wizard_step_folder(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Папка zapret", "zapret folder"))
                .font(font_semi(18.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "ZapretDeck работает с папкой zapret, в которой лежит сам: рядом должны быть service.bat и папка bin. Если zapret ещё нет, его можно скачать и установить прямо сейчас.",
                "ZapretDeck works with the zapret folder it is placed in: service.bat and the bin folder must be next to it. If zapret is missing, you can download and install it right now.",
            ),
        );
        ui.add_space(12.0);
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(self.env.base.display().to_string())
                        .font(font_mono(TEXT_BODY))
                        .color(p.text),
                );
            });
        ui.add_space(14.0);
        if self.env.valid() {
            ui.horizontal(|ui| {
                wizard_check_badge(ui, p);
                ui.label(
                    RichText::new(self.lv("zapret найден", "zapret found"))
                        .font(font_semi(TEXT_BODY))
                        .color(p.success),
                );
            });
            ui.add_space(2.0);
            let ver = core::local_version(&self.env);
            let detail = if ver.is_empty() {
                self.lv("Версия не определена", "Version not detected").to_string()
            } else {
                format!("{} {}", self.lv("Версия zapret:", "zapret version:"), ver)
            };
            draw_muted(ui, p, detail);
            ui.add_space(10.0);
            match &wiz.update_check {
                WizardUpdate::Idle | WizardUpdate::Checking => {
                    ui.label(
                        RichText::new(self.lv(
                            "Проверка обновлений zapret…",
                            "Checking zapret updates…",
                        ))
                        .font(font_reg(TEXT_BODY))
                        .color(p.text_secondary),
                    );
                }
                WizardUpdate::UpToDate(v) => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        wizard_check_badge(ui, p);
                        ui.label(
                            RichText::new(self.lv(
                                &format!("Установлена последняя версия zapret ({v})."),
                                &format!("The latest zapret version is installed ({v})."),
                            ))
                            .font(font_semi(TEXT_BODY))
                            .color(p.success),
                        );
                    });
                    if draw_link_label(ui, p, &self.lv("Проверить снова", "Check again")) {
                        *cmd = Some(WizardCmd::CheckZapretUpdate);
                    }
                }
                WizardUpdate::Available { local, remote } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        wizard_warn_badge(ui, p);
                        ui.label(
                            RichText::new(self.lv(
                                &format!(
                                    "Доступно обновление zapret {remote} (установлена {local})."
                                ),
                                &format!(
                                    "zapret update available: {remote} (installed {local})."
                                ),
                            ))
                            .font(font_semi(TEXT_BODY))
                            .color(p.warning),
                        );
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Обновить…", "Update…"),
                            BtnKind::Normal,
                            !self.busy,
                        ) {
                            *cmd = Some(WizardCmd::OpenUpdateCheck);
                        }
                    });
                }
                WizardUpdate::Failed => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            RichText::new(self.lv(
                                "Не удалось проверить обновление zapret: GitHub недоступен.",
                                "Could not check for a zapret update: GitHub is unreachable.",
                            ))
                            .font(font_reg(TEXT_BODY))
                            .color(p.warning),
                        );
                        if draw_link_label(ui, p, &self.lv("Повторить", "Retry")) {
                            *cmd = Some(WizardCmd::CheckZapretUpdate);
                        }
                    });
                }
            }
        } else {
            ui.horizontal(|ui| {
                wizard_warn_badge(ui, p);
                ui.label(
                    RichText::new(self.lv("Файлы zapret не найдены", "zapret files not found"))
                        .font(font_semi(TEXT_BODY))
                        .color(p.warning),
                );
            });
            ui.add_space(2.0);
            draw_muted(
                ui,
                p,
                self.lv(
                    "В этой папке нет service.bat и/или папки bin. Скачайте zapret или положите ZapretDeck.exe в готовую папку zapret.",
                    "service.bat and/or the bin folder are missing here. Download zapret or place ZapretDeck.exe into an existing zapret folder.",
                ),
            );
            ui.add_space(12.0);
            if self.busy {
                draw_labeled_progress(
                    ui,
                    p,
                    self.busy_label.as_str(),
                    self.progress.unwrap_or(0.0),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if draw_btn(
                        ui,
                        p,
                        &self.lv(
                            "Скачать и установить zapret",
                            "Download and install zapret",
                        ),
                        BtnKind::Primary,
                        true,
                    ) {
                        *cmd = Some(WizardCmd::DownloadZapret);
                    }
                    if draw_btn(
                        ui,
                        p,
                        &self.lv("Проверить снова", "Check again"),
                        BtnKind::Normal,
                        true,
                    ) {
                        *cmd = Some(WizardCmd::RefreshEnv);
                    }
                });
            }
        }
        ui.add_space(12.0);
        draw_separator(ui, p, 0.0, 8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if draw_btn(
                ui,
                p,
                &self.lv("Профиль и отчёт для поддержки…", "Profile and support report…"),
                BtnKind::Normal,
                !self.busy,
            ) {
                *cmd = Some(WizardCmd::OpenTransfer);
            }
            ui.label(
                RichText::new(self.lv(
                    "перенос настроек и отчёт — локально, без отправки",
                    "transfer settings and a report — local, nothing is sent",
                ))
                .font(font_reg(TEXT_MUTED))
                .color(p.text_secondary),
            );
        });
        let _ = ru;
    }

    fn wizard_step_env(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        _ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Проверка окружения", "Environment check"))
                .font(font_semi(18.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Проверим, всё ли готово для установки и работы обхода.",
                "Let's check whether everything is ready for the bypass.",
            ),
        );
        ui.add_space(10.0);
        if self.busy {
            draw_labeled_progress(
                ui,
                p,
                self.busy_label.as_str(),
                self.progress.unwrap_or(0.0),
            );
            ui.add_space(10.0);
        }

        let admin = core::is_admin();
        let valid = self.env.valid();
        let ver = core::local_version(&self.env);
        let mut rows: Vec<EnvCheckRow> = Vec::new();

        // 1. Administrator rights.
        if admin {
            rows.push(EnvCheckRow::ok(
                self.lv("Права администратора", "Administrator rights"),
                self.lv(
                    "Приложение запущено с правами администратора",
                    "Running as administrator",
                ),
            ));
        } else {
            rows.push(
                EnvCheckRow::warn(
                    self.lv("Права администратора", "Administrator rights"),
                    self.lv(
                        "Приложение запущено без прав администратора.",
                        "Running without administrator rights.",
                    ),
                )
                .advice(self.lv(
                    "Без прав администратора не получится подобрать стратегию и включить обход. Приложение закроется и откроется снова с запросом UAC.",
                    "Administrator rights are required to test strategies and enable the bypass. The app will close and reopen with a UAC prompt.",
                ))
                .action(
                    self.lv(
                        "Перезапустить от имени администратора",
                        "Relaunch as administrator",
                    ),
                    EnvAction::RelaunchAdmin,
                    BtnKind::Primary,
                ),
            );
        }

        // 2. zapret folder.
        if valid {
            rows.push(EnvCheckRow::ok(
                self.lv("Папка zapret", "zapret folder"),
                format!(
                    "{} · {} {}",
                    self.env.base.display(),
                    self.lv("версия", "version"),
                    if ver.is_empty() { "—".to_string() } else { ver.clone() }
                ),
            ));
        } else {
            rows.push(
                EnvCheckRow::warn(
                    self.lv("Папка zapret", "zapret folder"),
                    self.lv(
                        "service.bat или папка bin не найдены рядом с приложением.",
                        "service.bat or the bin folder was not found next to the app.",
                    ),
                )
                .advice(self.lv(
                    "ZapretDeck работает с папкой, в которой лежит сам: положите ZapretDeck.exe рядом с service.bat или скачайте zapret на шаге «Папка».",
                    "ZapretDeck uses the folder it is placed in: put ZapretDeck.exe next to service.bat or download zapret on the Folder step.",
                ))
                .action(
                    self.lv("Перейти к шагу «Папка»", "Go to the Folder step"),
                    EnvAction::GoFolder,
                    BtnKind::Primary,
                ),
            );
        }

        // 3. WinDivert driver. Must be hide-aware: with "Hide WinDivert" the
        // WinDivert64.sys file is replaced by Monkey64.sys, which is a normal
        // working state and not a missing driver.
        let (wd_status, wd_detail, wd_advice, wd_actions): (
            u8,
            String,
            Option<String>,
            Vec<(String, EnvAction, BtnKind)>,
        ) = if !valid {
            (
                1,
                self.lv(
                    "Проверка драйвера возможна после установки zapret.",
                    "The driver can be checked after zapret is installed.",
                )
                .to_string(),
                None,
                Vec::new(),
            )
        } else {
            let reinstall = (
                self.lv("Переустановить zapret…", "Reinstall zapret…").to_string(),
                EnvAction::ReinstallZapret,
                BtnKind::Primary,
            );
            match (core::hide_state(&self.env), self.settings.hide_windivert) {
                (core::HideState::Normal, false) => (
                    0,
                    self.lv(
                        "WinDivert.dll и WinDivert64.sys найдены",
                        "WinDivert.dll and WinDivert64.sys found",
                    )
                    .to_string(),
                    None,
                    Vec::new(),
                ),
                (core::HideState::Hidden, true) => (
                    0,
                    self.lv(
                        "Скрытие включено: WinDivert.dll + Monkey64.sys",
                        "Hiding is on: WinDivert.dll + Monkey64.sys",
                    )
                    .to_string(),
                    None,
                    Vec::new(),
                ),
                (core::HideState::Normal, true) => (
                    1,
                    self.lv(
                        "Скрытие WinDivert включено, но используются обычные файлы WinDivert.",
                        "WinDivert hiding is on, but the regular WinDivert files are in use.",
                    )
                    .to_string(),
                    Some(
                        self.lv(
                            "Переустановите zapret — после переустановки скрытие применится автоматически.",
                            "Reinstall zapret — hiding is re-applied automatically after the reinstall.",
                        )
                        .to_string(),
                    ),
                    vec![reinstall],
                ),
                (core::HideState::Hidden, false) => (
                    1,
                    self.lv(
                        "Найдены скрытые файлы WinDivert (WinDivert.dll + Monkey64.sys), но скрытие выключено.",
                        "Hidden WinDivert files were found (WinDivert.dll + Monkey64.sys), but hiding is off.",
                    )
                    .to_string(),
                    Some(
                        self.lv(
                            "Перезапустите ZapretDeck — при старте приложение вернёт обычные файлы WinDivert, либо переустановите zapret.",
                            "Restart ZapretDeck — on startup it restores the regular WinDivert files, or reinstall zapret.",
                        )
                        .to_string(),
                    ),
                    vec![(
                        reinstall.0,
                        reinstall.1,
                        BtnKind::Normal,
                    )],
                ),
                (core::HideState::Unknown, _) => (
                    1,
                    self.lv(
                        "WinDivert.dll или WinDivert64.sys отсутствуют в папке bin.",
                        "WinDivert.dll or WinDivert64.sys is missing from the bin folder.",
                    )
                    .to_string(),
                    Some(
                        self.lv(
                            "WinDivert входит в архив zapret. Переустановите zapret или положите WinDivert.dll и WinDivert64.sys в папку bin вручную.",
                            "WinDivert ships with the zapret archive. Reinstall zapret or put WinDivert.dll and WinDivert64.sys into the bin folder manually.",
                        )
                        .to_string(),
                    ),
                    vec![
                        reinstall,
                        (
                            self.lv("Открыть папку bin", "Open bin folder").to_string(),
                            EnvAction::OpenBinFolder,
                            BtnKind::Normal,
                        ),
                    ],
                ),
            }
        };
        rows.push(EnvCheckRow {
            status: wd_status,
            title: self.lv("Драйвер WinDivert", "WinDivert driver").to_string(),
            detail: wd_detail,
            advice: wd_advice,
            actions: wd_actions,
        });

        // 4. GitHub (informational: the bypass works without it).
        let (gh_status, gh_detail, gh_advice): (u8, String, Option<String>) = match wiz.github {
            Some(true) => (
                0,
                self.lv(
                    "Доступен — списки и обновления будут работать",
                    "Available — lists and updates will work",
                )
                .to_string(),
                None,
            ),
            Some(false) => (
                1,
                self.lv(
                    "Недоступен — списки и обновления могут не работать.",
                    "Unavailable — lists and updates may fail.",
                )
                .to_string(),
                Some(
                    self.lv(
                        "Не критично для обхода. Проверьте интернет, VPN или прокси и нажмите «Повторить проверку».",
                        "Not critical for the bypass. Check the internet connection, VPN or proxy and press “Run checks again”.",
                    )
                    .to_string(),
                ),
            ),
            None => (2, self.lv("Проверка…", "Checking…").to_string(), None),
        };
        rows.push(EnvCheckRow {
            status: gh_status,
            title: "GitHub".to_string(),
            detail: gh_detail,
            advice: gh_advice,
            actions: Vec::new(),
        });

        // 5. Windows.
        rows.push(EnvCheckRow::ok(
            "Windows",
            self.lv("64-битная Windows 10/11 (UCRT)", "64-bit Windows 10/11 (UCRT)"),
        ));

        for row in &rows {
            if let Some(action) = draw_env_row(ui, p, row, !self.busy) {
                *cmd = Some(match action {
                    EnvAction::RelaunchAdmin => WizardCmd::RelaunchAdmin,
                    EnvAction::ReinstallZapret => WizardCmd::ReinstallZapret,
                    EnvAction::OpenBinFolder => WizardCmd::OpenBinFolder,
                    EnvAction::GoFolder => WizardCmd::GoFolder,
                });
            }
            ui.add_space(8.0);
        }
    }

    fn wizard_step_strategy(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Выбор стратегии", "Choose a strategy"))
                .font(font_semi(18.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Можно подобрать автоматически или выбрать готовую из списка.",
                "You can pick automatically or choose an existing strategy from the list.",
            ),
        );
        ui.add_space(10.0);
        if !self.env.valid() {
            ui.label(
                RichText::new(self.lv(
                    "Сначала установите zapret на шаге «Папка».",
                    "Install zapret on the Folder step first.",
                ))
                .font(font_reg(TEXT_BODY))
                .color(p.warning),
            );
            return;
        }
        let testing = self.shared.testing.load(Ordering::SeqCst) || wiz.test_pending;
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, if testing { p.accent } else { p.border }))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(self.lv("Подобрать автоматически", "Pick automatically"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                draw_muted(
                    ui,
                    p,
                    self.lv(
                        "Запустит тесты стратегий (utils\\test zapret.ps1) и выберет лучшую для вашего провайдера.",
                        "Runs the strategy tests (utils\\test zapret.ps1) and picks the best one for your provider.",
                    ),
                );
                ui.add_space(8.0);
                if testing {
                    let frac = self.progress.unwrap_or(0.0);
                    let pct = (frac.clamp(0.0, 1.0) * 100.0).round() as i32;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(self.lv("Проверка стратегий…", "Testing strategies…"))
                                .font(font_reg(TEXT_BODY))
                                .color(p.text),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(format!("{pct}%"))
                                        .font(font_semi(16.0))
                                        .color(p.accent),
                                );
                            },
                        );
                    });
                    let stage_txt = match self.progress_stage {
                        Some(st) => self.progress_stage_text(st),
                        None => self.lv("Подготовка теста", "Preparing tests"),
                    };
                    ui.label(
                        RichText::new(stage_txt)
                            .font(font_reg(TEXT_MUTED))
                            .color(p.text_secondary),
                    );
                    ui.add_space(6.0);
                    draw_wizard_progress(ui, p, frac);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Отмена", "Cancel"),
                            BtnKind::Normal,
                            true,
                        ) {
                            *cmd = Some(WizardCmd::StopTest);
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if draw_btn(
                            ui,
                            p,
                            &self.lv("Подобрать автоматически", "Pick automatically"),
                            BtnKind::Primary,
                            !self.busy,
                        ) {
                            *cmd = Some(WizardCmd::RunAutoTest);
                        }
                        if wiz.test_done {
                            let (txt, col) = if wiz.test_cancelled {
                                (self.lv("Тест остановлен", "Test stopped"), p.text_secondary)
                            } else if let Some(best) = &wiz.strategy {
                                (
                                    self.lv(
                                        &format!("Лучшая: {}", strategy_display(best)),
                                        &format!("Best: {}", strategy_display(best)),
                                    ),
                                    p.success,
                                )
                            } else {
                                (
                                    self.lv(
                                        "Не удалось получить результаты",
                                        "Could not get results",
                                    ),
                                    p.warning,
                                )
                            };
                            ui.label(RichText::new(txt).font(font_reg(TEXT_MUTED)).color(col));
                        }
                    });
                }
            });
        ui.add_space(10.0);
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(self.lv("Выбрать вручную", "Choose manually"))
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let (txt, selected) = match wiz.strategy.as_deref() {
                                Some(sel) => (
                                    self.lv(
                                        &format!("Выбрано: {}", strategy_display(sel)),
                                        &format!("Selected: {}", strategy_display(sel)),
                                    ),
                                    true,
                                ),
                                None => (self.lv("Не выбрано", "Not selected"), false),
                            };
                            egui::Frame::none()
                                .fill(if selected { p.accent_soft } else { p.surface })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if selected { p.accent } else { p.border },
                                ))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(Margin::symmetric(9.0, 3.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(txt)
                                            .font(font_reg(11.5))
                                            .color(if selected {
                                                p.accent
                                            } else {
                                                p.text_secondary
                                            }),
                                    );
                                });
                        },
                    );
                });
                ui.add_space(4.0);
                draw_muted(
                    ui,
                    p,
                    self.lv(
                        "Готовая стратегия из папки zapret",
                        "An existing strategy from the zapret folder",
                    ),
                );
                ui.add_space(6.0);
                let list = self.env.strategies();
                if list.is_empty() {
                    draw_muted(
                        ui,
                        p,
                        self.lv("Стратегии не найдены в папке zapret.", "No strategies found in the zapret folder."),
                    );
                } else {
                    egui::Frame::none()
                        .fill(p.surface)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("wizard_strategies")
                                .max_height(158.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    // Reserve a 16 px gutter on the right so the
                                    // floating scrollbar never covers the labels.
                                    let content_w = (ui.available_width()
                                        - SCROLL_CONTENT_GUTTER)
                                        .max(120.0);
                                    ui.set_width(content_w);
                                    for name in &list {
                                        let selected =
                                            wiz.strategy.as_deref() == Some(name.as_str());
                                        if draw_radio(ui, p, selected, strategy_display(name)) {
                                            wiz.strategy = Some(name.clone());
                                        }
                                    }
                                });
                        });
                }
            });
        let _ = ru;
    }

    fn wizard_step_enable(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        _ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Включение обхода", "Enable the bypass"))
                .font(font_semi(18.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        let have_strategy = wiz.strategy.is_some();
        let strategy_txt = match wiz.strategy.as_deref() {
            Some(s) => strategy_display(s).to_string(),
            None => self.lv("не выбрана", "not selected").to_string(),
        };
        draw_muted(
            ui,
            p,
            self.lv(
                &format!("Стратегия: {strategy_txt}. Установите её службой Windows или запустите вручную."),
                &format!("Strategy: {strategy_txt}. Install it as a Windows service or run it manually."),
            ),
        );
        ui.add_space(10.0);
        if !have_strategy {
            ui.label(
                RichText::new(self.lv(
                    "Стратегия не выбрана — вернитесь на шаг «Стратегия».",
                    "No strategy selected — go back to the Strategy step.",
                ))
                .font(font_reg(TEXT_BODY))
                .color(p.warning),
            );
            ui.add_space(8.0);
        }
        let running = self.status.winws;
        let st = &self.status;
        let svc = match st.service.as_str() {
            "running" => self.lv("запущена", "running"),
            "stopped" => self.lv("остановлена", "stopped"),
            "not_installed" => self.lv("не установлена", "not installed"),
            _ => self.lv("неизвестно", "unknown"),
        };
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if running {
                        wizard_check_badge(ui, p);
                    } else {
                        ui.label(
                            RichText::new("•")
                                .font(font_semi(16.0))
                                .color(p.text_secondary),
                        );
                    }
                    ui.vertical(|ui| {
                        let title = if running {
                            match &self.status.strategy {
                                Some(s) => self.lv(&format!("Обход запущен: {s}"), &format!("Bypass is running: {s}")),
                                None => self.lv("Обход запущен", "Bypass is running").to_string(),
                            }
                        } else {
                            self.lv("Обход сейчас не запущен", "Bypass is not running").to_string()
                        };
                        ui.label(RichText::new(title).font(font_semi(TEXT_BODY)).color(p.text));
                        ui.label(
                            RichText::new(self.lv(
                                &format!("Служба Windows «zapret»: {svc}"),
                                &format!("Windows service “zapret”: {svc}"),
                            ))
                            .font(font_reg(TEXT_MUTED))
                            .color(p.text_secondary),
                        );
                    });
                });
            });
        if self.busy {
            ui.add_space(10.0);
            draw_labeled_progress(
                ui,
                p,
                self.busy_label.as_str(),
                self.progress.unwrap_or(0.0),
            );
        }
        ui.add_space(12.0);
        let testing = self.shared.testing.load(Ordering::SeqCst) || wiz.test_pending;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if draw_btn(
                ui,
                p,
                &self.lv("Установить службой Windows", "Install as Windows service"),
                BtnKind::Primary,
                have_strategy && !self.busy && !testing,
            ) {
                *cmd = Some(WizardCmd::ConfirmInstallService);
            }
            if draw_btn(
                ui,
                p,
                &self.lv("Запустить вручную", "Run manually"),
                BtnKind::Normal,
                have_strategy && !self.busy && !testing,
            ) {
                *cmd = Some(WizardCmd::RunManual);
            }
        });
        ui.add_space(10.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Служба Windows запускает обход автоматически и перезапускает его при изменении настроек; ручной запуск действует до остановки или перезапуска.",
                "The Windows service starts the bypass automatically and restarts it when settings change; a manual run lasts until stopped or restarted.",
            ),
        );
    }

    fn wizard_step_tgproxy(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        _ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv(
                "Telegram-прокси (необязательно)",
                "Telegram proxy (optional)",
            ))
            .font(font_semi(18.0))
            .color(p.text),
        );
        ui.add_space(4.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Локальный MTProto-прокси для Telegram Desktop. Шаг можно пропустить и настроить позже во вкладке «Telegram-прокси».",
                "A local MTProto proxy for Telegram Desktop. You can skip this step and configure it later on the Telegram proxy tab.",
            ),
        );
        ui.add_space(12.0);
        let native_running = self.tgproxy_native_is_running() || self.native_proxy.is_some();
        if native_running {
            ui.horizontal(|ui| {
                wizard_check_badge(ui, p);
                ui.label(
                    RichText::new(self.lv(
                        "Встроенный Telegram-прокси запущен",
                        "Built-in Telegram proxy is running",
                    ))
                    .font(font_semi(TEXT_BODY))
                    .color(p.success),
                );
            });
        } else {
            draw_muted(
                ui,
                p,
                self.lv(
                    "Telegram-прокси сейчас не запущен.",
                    "The Telegram proxy is not running.",
                ),
            );
        }
        ui.add_space(12.0);
        if native_running {
            // Once the proxy is running the step is complete without leaving
            // the wizard: connect Telegram right here. The official client
            // stays a separate, optional choice on the Telegram proxy tab.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if draw_btn(
                    ui,
                    p,
                    &self.lv("Открыть в Telegram", "Open in Telegram"),
                    BtnKind::Primary,
                    !self.busy,
                ) {
                    *cmd = Some(WizardCmd::OpenTgLink);
                }
                if draw_btn(
                    ui,
                    p,
                    &self.lv("Скопировать ссылку", "Copy link"),
                    BtnKind::Normal,
                    !self.busy,
                ) {
                    *cmd = Some(WizardCmd::CopyTgLink);
                }
            });
        } else if draw_btn(
            ui,
            p,
            &self.lv("Включить встроенный прокси", "Enable built-in proxy"),
            BtnKind::Primary,
            !self.busy,
        ) {
            *cmd = Some(WizardCmd::StartNativeProxy);
        }
        if let Some(res) = &wiz.proxy_result {
            if let Err(e) = res {
                ui.add_space(10.0);
                let msg = self.tgproxy_native_error_text(e);
                ui.label(
                    RichText::new(self.lv(
                        &format!("Не удалось запустить прокси: {msg}"),
                        &format!("Could not start the proxy: {msg}"),
                    ))
                    .font(font_reg(TEXT_BODY))
                    .color(p.warning),
                );
            }
        }
        ui.add_space(10.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Официальный клиент tg-ws-proxy можно установить позже в разделе «Telegram-прокси» — ничего не скачивается без вашего нажатия.",
                "The official tg-ws-proxy client can be installed later on the Telegram proxy tab — nothing is downloaded without your click.",
            ),
        );
    }

    fn wizard_step_finish(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        wiz: &mut WizardState,
        cmd: &mut Option<WizardCmd>,
    ) {
        ui.label(
            RichText::new(self.lv("Интерфейс и запуск", "Appearance and startup"))
                .font(font_semi(18.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Всё необязательно — можно изменить позже в настройках приложения.",
                "Everything is optional — you can change it later in the application settings.",
            ),
        );
        ui.add_space(10.0);
        // Theme: the same four preview cards (2×2) as in "Application settings".
        let mut theme = self.settings.theme.clone();
        ui.label(
            RichText::new(self.lv("Тема", "Theme"))
                .font(font_semi(TEXT_CARD))
                .color(p.text),
        );
        ui.add_space(6.0);
        {
            let bg = &mut self.theme_bg;
            let _ = theme_cards(ui, p, &mut theme, bg, ru, true);
        }
        if theme != self.settings.theme {
            self.settings.theme = theme;
            self.save_settings();
            apply_theme(ui.ctx(), &self.settings.theme);
        }
        ui.add_space(8.0);
        let mut start = self.settings.start_with_windows;
        if draw_toggle(
            ui,
            p,
            &mut start,
            &self.lv("Запускать вместе с Windows", "Start with Windows"),
        ) {
            if core::set_start_with_windows(start, self.settings.silent_elevation) {
                self.settings.start_with_windows = start;
                if start {
                    // Autostart launches the app hidden in the tray, so closing
                    // the window must keep it there too (same as in settings).
                    self.settings.close_to_tray = true;
                    self.settings.close_ask_done = true;
                }
                self.save_settings();
            }
        }
        ui.add_space(8.0);
        if draw_btn(
            ui,
            p,
            &self.lv("Создать ярлык на рабочем столе", "Create desktop shortcut"),
            BtnKind::Normal,
            true,
        ) {
            *cmd = Some(WizardCmd::CreateShortcut);
        }
        ui.add_space(14.0);
        let ver = core::local_version(&self.env);
        let running = self.status.winws;
        let native_running = self.tgproxy_native_is_running() || self.native_proxy.is_some();
        let mut lines: Vec<(String, String)> = Vec::new();
        lines.push((
            self.lv("Папка zapret", "zapret folder").to_string(),
            format!(
                "{}{}",
                self.env.base.display(),
                if ver.is_empty() { String::new() } else { format!(" · {ver}") }
            ),
        ));
        lines.push((
            self.lv("Стратегия", "Strategy").to_string(),
            match wiz.strategy.as_deref() {
                Some(s) => strategy_display(s).to_string(),
                None => self.lv("не выбрана", "not selected").to_string(),
            },
        ));
        lines.push((
            self.lv("Обход", "Bypass").to_string(),
            if running {
                match &self.status.strategy {
                    Some(s) => self.lv(&format!("запущен: {s}"), &format!("running: {s}")).to_string(),
                    None => self.lv("запущен", "running").to_string(),
                }
            } else {
                self.lv("не запущен", "not running").to_string()
            },
        ));
        lines.push((
            self.lv("Telegram-прокси", "Telegram proxy").to_string(),
            if native_running {
                self.lv("включён (встроенный)", "enabled (built-in)").to_string()
            } else {
                self.lv("не настроен", "not configured").to_string()
            },
        ));
        lines.push((
            self.lv("Тема", "Theme").to_string(),
            theme_name(&self.settings.theme, ru).to_string(),
        ));
        lines.push((
            self.lv("Автозапуск", "Autostart").to_string(),
            if self.settings.start_with_windows {
                if self.settings.silent_elevation {
                    self.lv("включён (без запроса UAC)", "enabled (no UAC prompt)")
                        .to_string()
                } else {
                    self.lv("включён", "enabled").to_string()
                }
            } else {
                self.lv("выключен", "disabled").to_string()
            },
        ));
        egui::Frame::none()
            .fill(p.surface_alt)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(self.lv("Итог настройки", "Summary")).font(font_semi(TEXT_CARD)).color(p.text),
                );
                ui.add_space(6.0);
                for (k, v) in &lines {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{k}:"))
                                .font(font_reg(TEXT_BODY))
                                .color(p.text_secondary),
                        );
                        ui.add(egui::Label::new(
                            RichText::new(v.as_str())
                                .font(font_reg(TEXT_BODY))
                                .color(p.text),
                        ).wrap());
                    });
                }
            });
        ui.add_space(10.0);
        draw_muted(
            ui,
            p,
            self.lv(
                "Нажмите «Готово», чтобы перейти на «Главное». Мастер можно запустить заново в «Настройки приложения → Настройка и обслуживание → Мастер настройки».",
                "Press Done to go to Overview. You can re-run the wizard from Application settings → Setup and maintenance → Setup wizard.",
            ),
        );
    }
}

// ===================== drawing helpers =====================

/// Compact `RU | EN` switch shown in the wizard header on every step.
/// Returns the new language code when the user clicks the other language.
fn draw_wizard_lang_switch(ui: &mut egui::Ui, p: &Palette, current: &str) -> Option<&'static str> {
    let mut chosen = None;
    egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(7.0))
        .inner_margin(Margin::symmetric(2.0, 2.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (code, label) in [("ru", "RU"), ("en", "EN")] {
                    let active = current == code;
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(32.0, 20.0), Sense::click());
                    let hovered = resp.hovered();
                    let fill = if active {
                        p.accent_solid
                    } else if hovered {
                        p.surface
                    } else {
                        Color32::TRANSPARENT
                    };
                    if fill != Color32::TRANSPARENT {
                        ui.painter().rect_filled(rect, Rounding::same(5.0), fill);
                    }
                    let fg = if active {
                        Color32::WHITE
                    } else if hovered {
                        p.text
                    } else {
                        p.text_secondary
                    };
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        font_semi(11.5),
                        fg,
                    );
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() && !active {
                        chosen = Some(if code == "ru" { "ru" } else { "en" });
                    }
                }
            });
        });
    chosen
}

fn draw_wizard_stepper(ui: &mut egui::Ui, p: &Palette, ru: bool, current: WizardStep) {
    let labels: [&str; WIZARD_STEPS] = if ru {
        ["Папка", "Проверка", "Стратегия", "Обход", "Прокси", "Запуск"]
    } else {
        ["Folder", "Check", "Strategy", "Bypass", "Proxy", "Startup"]
    };
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 46.0), Sense::hover());
    let painter = ui.painter();
    let seg = width / WIZARD_STEPS as f32;
    let cur = current.index();
    for i in 0..WIZARD_STEPS {
        let cx = rect.left() + seg * (i as f32 + 0.5);
        let cy = rect.top() + 11.0;
        if i > 0 {
            let lx1 = rect.left() + seg * ((i - 1) as f32 + 0.5) + 16.0;
            let lx2 = cx - 16.0;
            let col = if i <= cur { p.success } else { p.border };
            painter.line_segment(
                [egui::pos2(lx1, cy), egui::pos2(lx2, cy)],
                Stroke::new(1.5_f32, col),
            );
        }
        if i < cur {
            paint_check_badge(painter, egui::pos2(cx, cy), 11.0, p.success);
        } else {
            let (fill, text, fg) = if i == cur {
                (p.accent_solid, (i + 1).to_string(), Color32::WHITE)
            } else {
                (p.surface_alt, (i + 1).to_string(), p.text_secondary)
            };
            painter.circle_filled(egui::pos2(cx, cy), 11.0, fill);
            let f = font_semi(12.0);
            painter.text(
                egui::pos2(cx, cy - 1.0),
                egui::Align2::CENTER_CENTER,
                text,
                f,
                fg,
            );
        }
        let active = i == cur;
        let lc = if active {
            p.text
        } else if i < cur {
            p.text_secondary
        } else {
            p.text_secondary.gamma_multiply(0.7)
        };
        let lf = if active { font_semi(11.5) } else { font_reg(11.5) };
        painter.text(
            egui::pos2(cx, rect.top() + 36.0),
            egui::Align2::CENTER_CENTER,
            labels[i],
            lf,
            lc,
        );
    }
}

/// Strategy file name for display: `general (alt 2).bat` -> `general (alt 2)`.
fn strategy_display(name: &str) -> &str {
    name.strip_suffix(".bat")
        .or_else(|| name.strip_suffix(".BAT"))
        .unwrap_or(name)
}

/// Paints a vector check badge (circle + white checkmark polyline). Drawn
/// with primitives instead of the "✓" text glyph, which is missing from the
/// Segoe UI / Segoe UI Semibold fonts and rendered as a tofu box.
fn paint_check_badge(painter: &egui::Painter, center: egui::Pos2, radius: f32, fill: Color32) {
    painter.circle_filled(center, radius, fill);
    let stroke = Stroke::new(radius * 0.19, Color32::WHITE);
    let p1 = egui::pos2(center.x - radius * 0.42, center.y + radius * 0.02);
    let p2 = egui::pos2(center.x - radius * 0.08, center.y + radius * 0.36);
    let p3 = egui::pos2(center.x + radius * 0.48, center.y - radius * 0.34);
    painter.line_segment([p1, p2], stroke);
    painter.line_segment([p2, p3], stroke);
}

fn wizard_check_badge(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
    paint_check_badge(ui.painter(), rect.center(), 9.0, p.success);
}

fn wizard_warn_badge(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
    let c = rect.center();
    ui.painter().circle_filled(c, 9.0, p.warning);
    ui.painter().text(
        egui::pos2(c.x, c.y - 0.5),
        egui::Align2::CENTER_CENTER,
        "!",
        font_semi(12.0),
        Color32::from_rgb(0x1e, 0x1f, 0x24),
    );
}

/// Progress row: label on the left, bold percentage on the right, progress
/// bar below. Used by the download, strategy test and bypass steps.
fn draw_labeled_progress(ui: &mut egui::Ui, p: &Palette, label: &str, frac: f32) {
    let pct = (frac.clamp(0.0, 1.0) * 100.0).round() as i32;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(font_reg(TEXT_BODY))
                .color(p.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{pct}%"))
                    .font(font_semi(15.0))
                    .color(p.accent),
            );
        });
    });
    ui.add_space(6.0);
    draw_wizard_progress(ui, p, frac);
}

fn draw_wizard_progress(ui: &mut egui::Ui, p: &Palette, frac: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), Sense::hover());
    let painter = ui.painter();
    let r = rect.shrink2(egui::vec2(0.0, 1.0));
    painter.rect_filled(r, Rounding::same(3.0), p.border);
    let fw = (r.width() * frac.clamp(0.0, 1.0)).max(0.0);
    if fw > 1.0 {
        let fill = egui::Rect::from_min_size(r.min, egui::vec2(fw, r.height()));
        painter.rect_filled(fill, Rounding::same(3.0), p.accent_solid);
    }
}

/// Action a problematic environment-check row can run in place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EnvAction {
    RelaunchAdmin,
    ReinstallZapret,
    OpenBinFolder,
    GoFolder,
}

/// One row of the "Environment check" step: status (0 ok, 1 warning,
/// 2 checking), title, detail, an optional "what to do" advice and buttons.
struct EnvCheckRow {
    status: u8,
    title: String,
    detail: String,
    advice: Option<String>,
    actions: Vec<(String, EnvAction, BtnKind)>,
}

impl EnvCheckRow {
    fn ok(title: impl Into<String>, detail: impl Into<String>) -> EnvCheckRow {
        EnvCheckRow {
            status: 0,
            title: title.into(),
            detail: detail.into(),
            advice: None,
            actions: Vec::new(),
        }
    }

    fn warn(title: impl Into<String>, detail: impl Into<String>) -> EnvCheckRow {
        EnvCheckRow {
            status: 1,
            title: title.into(),
            detail: detail.into(),
            advice: None,
            actions: Vec::new(),
        }
    }

    fn advice(mut self, text: impl Into<String>) -> EnvCheckRow {
        self.advice = Some(text.into());
        self
    }

    fn action(
        mut self,
        label: impl Into<String>,
        action: EnvAction,
        kind: BtnKind,
    ) -> EnvCheckRow {
        self.actions.push((label.into(), action, kind));
        self
    }
}

/// Draws one environment-check row. Healthy rows stay compact; warning rows
/// get a warning-tinted border, a "what to do" line and action buttons.
fn draw_env_row(
    ui: &mut egui::Ui,
    p: &Palette,
    row: &EnvCheckRow,
    enabled: bool,
) -> Option<EnvAction> {
    let mut clicked = None;
    let warn = row.status == 1;
    let border = if warn {
        p.warning.gamma_multiply(0.55)
    } else {
        p.border
    };
    egui::Frame::none()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                match row.status {
                    0 => wizard_check_badge(ui, p),
                    1 => wizard_warn_badge(ui, p),
                    _ => {
                        ui.label(
                            RichText::new("…")
                                .font(font_semi(14.0))
                                .color(p.text_secondary),
                        );
                    }
                }
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(row.title.as_str())
                            .font(font_semi(TEXT_BODY))
                            .color(p.text),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(row.detail.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                    if let Some(advice) = &row.advice {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(advice.as_str())
                                    .font(font_reg(TEXT_MUTED))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    }
                    if !row.actions.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            for (label, action, kind) in &row.actions {
                                if draw_btn(ui, p, label.as_str(), *kind, enabled) {
                                    clicked = Some(*action);
                                }
                            }
                        });
                    }
                });
            });
        });
    clicked
}

/// Starts a detached copy of the app that waits for this process to exit and
/// then asks UAC to relaunch ZapretDeck elevated (`--elevate-wait <pid>`).
/// Waiting for the exit avoids clashing with the single-instance mutex.
pub(super) fn spawn_elevate_helper() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--elevate-wait")
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000 | 0x0000_0008 | 0x0000_0200);
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wizard_steps_navigate_and_clamp() {
        let steps = [
            WizardStep::Folder,
            WizardStep::Env,
            WizardStep::Strategy,
            WizardStep::Enable,
            WizardStep::TgProxy,
            WizardStep::Finish,
        ];
        assert_eq!(steps.len(), WIZARD_STEPS);
        for (i, s) in steps.iter().enumerate() {
            assert_eq!(s.index(), i);
            assert_eq!(WizardStep::from_index(i), *s);
        }
        assert_eq!(WizardStep::Folder.prev(), WizardStep::Folder);
        assert_eq!(WizardStep::Finish.next(), WizardStep::Finish);
        assert_eq!(WizardStep::Folder.next(), WizardStep::Env);
        assert_eq!(WizardStep::Finish.prev(), WizardStep::TgProxy);
        assert_eq!(WizardStep::from_index(99), WizardStep::Finish);
    }

    #[test]
    fn next_button_requirements_per_step() {
        // Folder needs an installed zapret.
        assert!(!wizard_can_next(WizardStep::Folder, false, false, false, false, false));
        assert!(wizard_can_next(WizardStep::Folder, true, false, false, false, false));
        // Env (environment check) needs a ready environment: admin rights,
        // a valid zapret folder and a usable WinDivert pair.
        assert!(!wizard_can_next(WizardStep::Env, true, false, false, false, false));
        assert!(wizard_can_next(WizardStep::Env, true, true, false, false, false));
        // Strategy needs a selected strategy and no running test.
        assert!(!wizard_can_next(WizardStep::Strategy, true, true, false, false, false));
        assert!(!wizard_can_next(WizardStep::Strategy, true, true, true, false, true));
        assert!(wizard_can_next(WizardStep::Strategy, true, true, true, false, false));
        // Busy blocks navigation everywhere.
        for s in [
            WizardStep::Folder,
            WizardStep::Env,
            WizardStep::Strategy,
            WizardStep::Enable,
            WizardStep::TgProxy,
            WizardStep::Finish,
        ] {
            assert!(!wizard_can_next(s, true, true, true, true, false));
        }
        // Optional steps never require a selected strategy.
        assert!(wizard_can_next(WizardStep::TgProxy, false, false, false, false, false));
        assert!(wizard_can_next(WizardStep::Finish, false, false, false, false, false));
    }

    #[test]
    fn env_ready_accepts_hidden_driver_and_blocks_unknown() {
        // Hidden WinDivert (WinDivert.dll + Monkey64.sys) is a normal state.
        assert!(wizard_env_ready(true, true, core::HideState::Normal));
        assert!(wizard_env_ready(true, true, core::HideState::Hidden));
        // Missing/incomplete driver files block the step.
        assert!(!wizard_env_ready(true, true, core::HideState::Unknown));
        // No admin rights or no zapret folder block it as well.
        assert!(!wizard_env_ready(false, true, core::HideState::Normal));
        assert!(!wizard_env_ready(false, true, core::HideState::Hidden));
        assert!(!wizard_env_ready(true, false, core::HideState::Normal));
        assert!(!wizard_env_ready(true, false, core::HideState::Hidden));
    }

    #[test]
    fn wizard_state_can_resume_on_env_step() {
        let wiz = WizardState::at_step(WizardStep::Env);
        assert_eq!(wiz.step, WizardStep::Env);
        assert!(wiz.strategy.is_none());
        assert!(wiz.github.is_none());
        assert!(!wiz.test_pending);
        assert_eq!(WizardState::new().step, WizardStep::Folder);
        assert_eq!(WizardState::new().update_check, WizardUpdate::Idle);
    }

    #[test]
    fn wizard_update_state_maps_remote_version() {
        assert_eq!(
            wizard_update_state("2.0.0", Ok("2.0.0".into())),
            WizardUpdate::UpToDate("2.0.0".into())
        );
        assert_eq!(
            wizard_update_state("1.9.9", Ok("2.0.0".into())),
            WizardUpdate::Available {
                local: "1.9.9".into(),
                remote: "2.0.0".into()
            }
        );
        // A local build newer than the remote one is not an available update.
        assert_eq!(
            wizard_update_state("2.1.0", Ok("2.0.0".into())),
            WizardUpdate::UpToDate("2.1.0".into())
        );
        assert_eq!(
            wizard_update_state("2.0.0", Err(core::NetError::GithubUnavailable)),
            WizardUpdate::Failed
        );
        assert_eq!(
            wizard_update_state("2.0.0", Err(core::NetError::Failed)),
            WizardUpdate::Failed
        );
    }
}
