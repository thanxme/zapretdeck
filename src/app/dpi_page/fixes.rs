//! UI and state helpers for DPI diagnostics with safe actions (2.4):
//! recommendations card (variant A), resolver picker, local action journal
//! overlay and all action triggers. The fix wizard lives in `wizard.rs`.

use super::*;
use crate::core::{
    ActionKind, ActionRecord, ActionStatus, FixKind, RecActionStyle, RecId, RecSeverity,
    Recommendation,
};

fn t(ru: bool, ru_s: &'static str, en_s: &'static str) -> &'static str {
    if ru {
        ru_s
    } else {
        en_s
    }
}

fn alpha_color(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// Opaque dialog background: blends the (possibly translucent) theme surface
/// over the window background so page text behind the overlay never shows
/// through the dialog.
fn opaque_over(bg: Color32, fg: Color32) -> Color32 {
    let a = fg.a() as u32;
    let inv = 255 - a;
    let mix = |f: u8, b: u8| -> u8 {
        ((f as u32) + (b as u32) * inv / 255).min(255) as u8
    };
    Color32::from_rgba_premultiplied(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
        255,
    )
}

fn rec_glyph(id: RecId) -> &'static str {
    match id {
        RecId::NoInternet | RecId::DohNoAdapter => "\u{E774}",
        RecId::Doh => "\u{E72E}",
        RecId::DohProtected | RecId::DohStatic | RecId::DohUnsupported => "\u{EA8F}",
        RecId::BypassStart | RecId::BypassTune | RecId::Sni => "\u{E768}",
        RecId::Telegram => "\u{E724}",
        RecId::Conflicts | RecId::Admin => "\u{E7BA}",
        RecId::Hosts => "\u{E70F}",
    }
}

fn fix_action_label(ru: bool, kind: FixKind) -> &'static str {
    match kind {
        FixKind::EnableDoh => t(ru, "Включить DoH", "Enable DoH"),
        FixKind::OpenDnsSettings => t(ru, "Открыть параметры DNS", "Open DNS settings"),
        FixKind::UpdateHosts => t(ru, "Обновить hosts", "Update hosts"),
        FixKind::OpenHosts => t(ru, "Открыть hosts", "Open hosts"),
        FixKind::RestoreHosts => t(ru, "Вернуть из бэкапа", "Restore from backup"),
        FixKind::OpenProcesses => t(ru, "Открыть список процессов", "Open process list"),
        FixKind::Dismiss => t(ru, "Продолжить с ним", "Continue with it"),
        FixKind::StartBypass => t(ru, "Запустить обход", "Start bypass"),
        FixKind::PickStrategy => t(ru, "Подобрать стратегию…", "Pick a strategy…"),
        FixKind::OpenStrategies => t(ru, "Другая стратегия", "Another strategy"),
        FixKind::OpenTelegram => t(ru, "Открыть Telegram‑прокси", "Open Telegram proxy"),
        FixKind::RelaunchAdmin => t(ru, "Перезапустить с правами", "Restart as administrator"),
        FixKind::OpenNetworkSettings => t(ru, "Открыть параметры сети", "Open network settings"),
    }
}

fn record_status_text(ru: bool, rec: &ActionRecord) -> &'static str {
    match rec.status {
        ActionStatus::Pending => t(ru, "не подтверждено", "unconfirmed"),
        ActionStatus::Applied => t(ru, "применено", "applied"),
        ActionStatus::Reverted => t(ru, "возвращено", "restored"),
        ActionStatus::AutoReverted => t(ru, "возвращено автоматически", "auto-restored"),
        ActionStatus::Failed => t(ru, "ошибка", "failed"),
    }
}

fn record_status_color(p: &Palette, status: ActionStatus) -> Color32 {
    match status {
        ActionStatus::Applied => p.success,
        ActionStatus::Pending => p.warning,
        ActionStatus::Reverted | ActionStatus::AutoReverted => p.text_secondary,
        ActionStatus::Failed => p.error,
    }
}

impl App {
    // ===================== helpers / state =====================

    pub(in crate::app) fn dpi_fix_error_text(&self, code: &str) -> String {
        let ru = self.settings.lang == "ru";
        if code == "doh_unavailable" {
            return t(ru, "DoH‑резолвер не отвечает", "the DoH resolver does not respond").to_string();
        }
        if code == "no_servers" {
            return t(ru, "не указаны серверы", "no servers specified").to_string();
        }
        if code == "no_active_adapter" {
            return t(ru, "не найден активный сетевой адаптер", "no active network adapter found").to_string();
        }
        if code == "record_not_found" {
            return t(ru, "запись журнала не найдена", "journal record not found").to_string();
        }
        if let Some(rest) = code.strip_prefix("apply_ipv4_code_") {
            return if ru {
                format!("Windows не приняла настройки DNS (код {rest})")
            } else {
                format!("Windows rejected the DNS settings (code {rest})")
            };
        }
        if let Some(rest) = code.strip_prefix("journal:") {
            return if ru {
                format!("не удалось сохранить резервную копию: {rest}")
            } else {
                format!("could not save the backup: {rest}")
            };
        }
        if let Some(rest) = code.strip_prefix("reset_dns_failed") {
            return if ru {
                format!("Windows не подтвердила сброс DNS к DHCP ({rest})")
            } else {
                format!("Windows did not confirm the DNS reset to DHCP ({rest})")
            };
        }
        if code == "connectivity_check_failed" {
            return t(
                ru,
                "проверка связи после смены DNS не прошла",
                "the connectivity check after the DNS change failed",
            )
            .to_string();
        }
        if let Some(rest) = code.strip_prefix("restore:") {
            return if ru {
                format!("не удалось вернуть прежние настройки ({rest})")
            } else {
                format!("could not restore previous settings ({rest})")
            };
        }
        if let Some(rest) = code.strip_prefix("ipv4:") {
            return if ru {
                format!("не удалось вернуть IPv4 DNS (код {rest})")
            } else {
                format!("could not restore IPv4 DNS (code {rest})")
            };
        }
        if let Some(rest) = code.strip_prefix("ipv6:") {
            return if ru {
                format!("не удалось вернуть IPv6 DNS (код {rest})")
            } else {
                format!("could not restore IPv6 DNS (code {rest})")
            };
        }
        code.to_string()
    }

    pub(in crate::app) fn dpi_fix_ensure_ctx(&mut self) {
        if !self.dpi_fix.ctx_dirty && self.dpi_fix.ctx.is_some() {
            return;
        }
        let status = core::read_status(&self.env);
        let dns = core::dns_environment();
        let hosts_content = std::fs::read_to_string(core::hosts_file_path()).unwrap_or_default();
        let hosts_conflicts = core::hosts_youtube_conflicts(&hosts_content);
        let hosts_outdated = self.hosts_list == core::ListStatus::UpdateAvailable;
        let has_hosts_backups = !core::list_hosts_backups().is_empty();
        let mut selected = self.selected.clone();
        if selected.as_deref().map_or(true, |s| s.is_empty()) {
            selected = self.strategies.first().cloned();
        }
        let bypass_running = status.winws || status.service == "running";
        let ctx = core::RecContext {
            bypass_running,
            running_strategy: status.strategy.clone(),
            selected_strategy: selected,
            is_admin: self.is_admin,
            hosts_outdated,
            hosts_conflicts,
            has_hosts_backups,
            dns,
        };
        self.dpi_fix.ctx = Some(ctx);
        self.dpi_fix.ctx_dirty = false;
    }

    pub(in crate::app) fn dpi_fix_all_recommendations(&mut self) -> Vec<Recommendation> {
        if self.settings.dpi_engine != "native" {
            return Vec::new();
        }
        self.dpi_fix_ensure_ctx();
        let (Some(ctx), Some(rep)) = (self.dpi_fix.ctx.as_ref(), self.dpi_report.as_ref()) else {
            return Vec::new();
        };
        core::build_recommendations(rep, ctx)
    }

    pub(in crate::app) fn dpi_fix_visible_recommendations(&mut self) -> Vec<Recommendation> {
        let dismissed = self.dpi_fix.dismissed.clone();
        self.dpi_fix_all_recommendations()
            .into_iter()
            .filter(|r| !dismissed.contains(&r.id))
            .collect()
    }

    /// Called when a fresh native report finishes: records the "after" verdict
    /// for active changes, resets dismissed recommendations and drops the
    /// wizard snapshot (the report changed).
    pub(in crate::app) fn dpi_fix_on_new_report(&mut self, verdict: &str) {
        let records = core::load_actions();
        for rec in &records {
            if rec.kind == ActionKind::DnsDoh && rec.is_active() {
                let _ = core::actions_update(&rec.id, |r| {
                    r.verdict_after = verdict.to_string();
                });
            }
        }
        self.dpi_fix.reload_records();
        self.dpi_fix.ctx_dirty = true;
        self.dpi_fix.dismissed.clear();
        self.dpi_fix.confirm_doh = false;
        self.dpi_fix.wizard = None;
        self.dpi_fix.pending_wizard_step = None;
    }

    pub(in crate::app) fn dpi_fix_start_probes_if_needed(&mut self) {
        if self.dpi_fix.probing_presets || self.dpi_fix.presets_probes_done() {
            return;
        }
        self.dpi_fix.probing_presets = true;
        let tx = self.tx.clone();
        let presets = core::preset_resolvers();
        std::thread::spawn(move || {
            let mut handles = Vec::new();
            for res in presets {
                let tx = tx.clone();
                handles.push(std::thread::spawn(move || {
                    let probe = core::probe_resolver(&res);
                    let _ = tx.send(Msg::DpiResolverProbed {
                        id: res.id.clone(),
                        probe,
                        custom_sig: None,
                    });
                }));
            }
            for h in handles {
                let _ = h.join();
            }
        });
    }

    pub(in crate::app) fn dpi_fix_probe_custom(&mut self) {
        if self.dpi_fix.custom_probing {
            return;
        }
        let Some(res) = self.dpi_fix.custom_resolver_now() else {
            let ru = self.settings.lang == "ru";
            self.notify(
                NoticeKind::Warning,
                t(
                    ru,
                    "Укажите IPv4 или IPv6 сервер и HTTPS‑адрес DoH.",
                    "Enter an IPv4 or IPv6 server and an HTTPS DoH URL.",
                )
                .to_string(),
            );
            return;
        };
        let sig = self.dpi_fix.custom_sig();
        self.dpi_fix.custom_probing = true;
        self.dpi_fix.custom_probe_sig = None;
        self.dpi_fix.probes.remove(core::RESOLVER_CUSTOM);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let probe = core::probe_resolver(&res);
            let _ = tx.send(Msg::DpiResolverProbed {
                id: res.id.clone(),
                probe,
                custom_sig: Some(sig),
            });
        });
    }

    pub(in crate::app) fn dpi_fix_open_wizard(&mut self) {
        let steps: Vec<Recommendation> = self
            .dpi_fix_visible_recommendations()
            .into_iter()
            .filter(|r| r.wizard)
            .collect();
        if steps.is_empty() {
            let ru = self.settings.lang == "ru";
            self.notify(
                NoticeKind::Info,
                t(
                    ru,
                    "Сейчас нет шагов для мастера исправлений.",
                    "There are no fix wizard steps right now.",
                )
                .to_string(),
            );
            return;
        }
        self.dpi_fix.confirm_doh = false;
        self.dpi_fix.wizard = Some(DpiFixWizard::new(steps));
    }

    pub(in crate::app) fn dpi_fix_apply_doh(&mut self, adapter: core::ActiveAdapter, resolver: core::DohResolver) {
        if self.dpi_fix.busy.is_some() {
            return;
        }
        if self.dpi_fix.active_dns_count() > 0 {
            self.dpi_fix.pending_wizard_step = None;
            return;
        }
        let ru = self.settings.lang == "ru";
        if !self.is_admin {
            self.dpi_fix.pending_wizard_step = None;
            self.notify(
                NoticeKind::Warning,
                t(
                    ru,
                    "Для изменения DNS нужны права администратора.",
                    "Administrator rights are required to change DNS.",
                )
                .to_string(),
            );
            return;
        }
        let verdict_before = self.dpi_current_verdict();
        self.dpi_fix.busy = Some(DpiFixBusy::Apply);
        self.dpi_fix.confirm_doh = false;
        if let Some(w) = self.dpi_fix.wizard.as_mut() {
            w.confirm_doh = false;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let outcome = core::apply_doh_change(&adapter, &resolver, &verdict_before);
            let _ = tx.send(Msg::DpiDnsApplied { outcome });
        });
    }

    pub(in crate::app) fn dpi_fix_revert(&mut self, id: String) {
        if self.dpi_fix.busy.is_some() {
            return;
        }
        self.dpi_fix.busy = Some(DpiFixBusy::Revert);
        self.dpi_fix.log_reset_confirm = false;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = core::revert_action_record(&id);
            let _ = tx.send(Msg::DpiDnsReverted {
                record_id: id,
                result,
            });
        });
    }

    pub(in crate::app) fn dpi_fix_reset_dhcp(&mut self) {
        if self.dpi_fix.busy.is_some() {
            return;
        }
        self.dpi_fix.busy = Some(DpiFixBusy::Reset);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = core::emergency_reset_dhcp();
            let _ = tx.send(Msg::DpiDnsReset { result });
        });
    }

    /// Maps a recommendation button to an existing action or a local state
    /// change. `EnableDoh` is handled by the resolver controls.
    pub(super) fn dpi_fix_trigger(
        &mut self,
        kind: FixKind,
        rec: &Recommendation,
        action: &mut Option<Action>,
        _from_wizard: bool,
    ) {
        match kind {
            FixKind::EnableDoh => {}
            FixKind::OpenDnsSettings => *action = Some(Action::DpiOpenDnsSettings),
            FixKind::UpdateHosts => *action = Some(Action::UpdateHosts),
            FixKind::OpenHosts => *action = Some(Action::DpiOpenHostsFile),
            FixKind::RestoreHosts => *action = Some(Action::DpiOpenHostsRestore),
            FixKind::OpenProcesses => *action = Some(Action::DpiOpenProcesses),
            FixKind::Dismiss => {
                self.dpi_fix.dismissed.insert(rec.id);
                self.dpi_fix.confirm_doh = false;
            }
            FixKind::StartBypass => *action = Some(Action::DpiStartBypass),
            FixKind::PickStrategy => *action = Some(Action::DpiPickStrategy),
            FixKind::OpenStrategies => *action = Some(Action::Navigate(Tab::Strategies)),
            FixKind::OpenTelegram => *action = Some(Action::Navigate(Tab::TgProxy)),
            FixKind::RelaunchAdmin => *action = Some(Action::DpiRelaunchAdmin),
            FixKind::OpenNetworkSettings => *action = Some(Action::DpiOpenNetworkSettings),
        }
    }

    // ===================== action implementations =====================

    pub(in crate::app) fn dpi_show_processes_modal(&mut self) {
        let ru = self.settings.lang == "ru";
        let tools: Vec<String> = self
            .dpi_report
            .as_ref()
            .and_then(|r| r.net.as_ref())
            .map(|n| n.bypass.clone())
            .unwrap_or_default();
        let procs = core::list_processes();
        let mut lines: Vec<String> = Vec::new();
        for tool in &tools {
            let patterns: &[&str] = dpi_native::BYPASS_TOOLS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(tool))
                .map(|(_, p)| *p)
                .unwrap_or(&[]);
            for p in &procs {
                let base = p.name.trim().to_lowercase();
                let base = base.strip_suffix(".exe").unwrap_or(&base);
                if patterns.iter().any(|pat| *pat == base) {
                    let path = core::process_image_path(p.pid)
                        .map(|path| path.display().to_string())
                        .unwrap_or_default();
                    let line = if path.is_empty() {
                        format!("{tool}: {} (PID {})", p.name, p.pid)
                    } else {
                        format!("{tool}: {} (PID {}) · {path}", p.name, p.pid)
                    };
                    lines.push(line);
                }
            }
        }
        lines.sort();
        lines.dedup();
        let header = t(
            ru,
            "Найденные процессы (только просмотр, ZapretDeck ничего не закрывает):",
            "Detected processes (view only, ZapretDeck closes nothing):",
        );
        let body = if lines.is_empty() {
            t(
                ru,
                "Процессы из отчёта уже не запущены. Обновите проверку, чтобы увидеть актуальную картину.",
                "The processes from the report are no longer running. Repeat the check to see the current state.",
            )
            .to_string()
        } else {
            format!(
                "{header}\n\n{}\n\n{}",
                lines.join("\n"),
                t(
                    ru,
                    "Закройте конфликтующее ПО вручную (например, через его значок в трее) и повторите проверку. Кнопка «Продолжить с ним» просто скрывает рекомендацию.",
                    "Close the conflicting software manually (for example from its tray icon) and repeat the check. “Continue with it” only hides the recommendation.",
                )
            )
        };
        self.modal = Some(Modal {
            title: t(
                ru,
                "Конфликтующее ПО",
                "Conflicting software",
            )
            .to_string(),
            body,
            cmds: vec![(
                self.lv("Закрыть", "Close").to_string(),
                ModalCmd::Close,
            )],
        });
    }

    pub(in crate::app) fn dpi_start_bypass_fix(&mut self) {
        let ru = self.settings.lang == "ru";
        if !self.is_admin {
            self.apply_action(Action::DpiRelaunchAdmin);
            return;
        }
        if self.busy || self.shared.testing.load(Ordering::SeqCst) {
            self.notify(
                NoticeKind::Warning,
                t(
                    ru,
                    "Идёт другая операция. Дождитесь её завершения.",
                    "Another operation is running. Wait for it to finish.",
                )
                .to_string(),
            );
            return;
        }
        if !self.env.valid() {
            self.show_missing_offer();
            return;
        }
        let st = core::read_status(&self.env);
        if st.winws || st.service == "running" {
            self.notify(
                NoticeKind::Info,
                t(ru, "Обход уже запущен.", "The bypass is already running.")
                    .to_string(),
            );
            return;
        }
        let name = self
            .selected
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| self.strategies.first().cloned());
        let Some(name) = name else {
            self.notify(
                NoticeKind::Warning,
                t(
                    ru,
                    "Сначала выберите стратегию в разделе «Стратегии».",
                    "Select a strategy in the “Strategies” section first.",
                )
                .to_string(),
            );
            self.navigate_to_tab(Tab::Strategies);
            return;
        };
        self.run_manual(name);
        self.dpi_fix.ctx_dirty = true;
    }

    pub(in crate::app) fn dpi_pick_strategy_fix(&mut self) {
        if !self.is_admin {
            self.apply_action(Action::DpiRelaunchAdmin);
            return;
        }
        self.navigate_to_tab(Tab::Finder);
        self.user_start_test(TestMode::All);
        self.dpi_fix.ctx_dirty = true;
    }

    pub(in crate::app) fn dpi_relaunch_admin_fix(&mut self) {
        let ru = self.settings.lang == "ru";
        match crate::app::wizard::spawn_elevate_helper() {
            Ok(()) => {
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
        }
        let _ = ru;
    }

    // ===================== UI: active changes banner =====================

    pub(in crate::app) fn dpi_active_banner_ui(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
    ) {
        let Some(rec) = self.dpi_fix.latest_active_dns().cloned() else {
            return;
        };
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let busy = self.dpi_fix.busy.is_some();
        let total = self.dpi_fix.active_dns_count();
        ui.add_space(12.0);
        let frame = egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, alpha_color(p.warning, 150)))
            .rounding(Rounding::same(12.0))
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 18.0), Sense::hover());
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "\u{E7BA}",
                        font_icon(13.0),
                        p.warning,
                    );
                    ui.label(
                        RichText::new(t(ru, "Есть изменения DNS", "Active DNS changes"))
                            .font(font_semi(TEXT_BODY))
                            .color(p.text),
                    );
                    let detail = format!(
                        "{} → {} ({}) · {}",
                        rec.adapter_name,
                        rec.display_servers(),
                        rec.resolver_name,
                        rec.created_at
                    );
                    ui.label(
                        RichText::new(detail)
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                    if total > 1 {
                        ui.label(
                            RichText::new(format!("+{}", total - 1))
                                .font(font_semi(TEXT_CAPTION))
                                .color(p.accent),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn(
                        ui,
                        &p,
                        t(ru, "Вернуть DNS", "Restore DNS"),
                        BtnKind::Normal,
                        !busy,
                    ) {
                        *action = Some(Action::DpiRevertDns(rec.id.clone()));
                    }
                    if draw_btn(
                        ui,
                        &p,
                        t(ru, "Журнал действий", "Action log"),
                        BtnKind::Normal,
                        true,
                    ) {
                        self.dpi_fix.log_open = true;
                    }
                    ui.label(
                        RichText::new(t(
                            ru,
                            "Изменение сохранено в бэкапе — его можно вернуть в любой момент.",
                            "The change is saved in a backup and can be restored at any time.",
                        ))
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                    );
                });
            });
        let _ = frame;
    }

    // ===================== UI: recommendations card (A) =====================

    pub(in crate::app) fn dpi_fixes_ui(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
    ) {
        let recs = self.dpi_fix_visible_recommendations();
        if recs.is_empty() {
            return;
        }
        if recs.iter().any(|r| r.id == RecId::Doh) {
            self.dpi_fix_start_probes_if_needed();
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let running = self.dpi_running;
        let busy_ui = self.dpi_fix.busy.is_some() || self.busy;
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            let count_txt = if ru {
                format!(
                    "{} {}",
                    recs.len(),
                    ru_plural(
                        recs.len(),
                        "рекомендация",
                        "рекомендации",
                        "рекомендаций"
                    )
                )
            } else {
                format!(
                    "{} {}",
                    recs.len(),
                    if recs.len() == 1 {
                        "recommendation"
                    } else {
                        "recommendations"
                    }
                )
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(t(ru, "Что делать", "What to do"))
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                egui::Frame::none()
                    .fill(p.accent_soft)
                    .stroke(Stroke::new(1.0_f32, alpha_color(p.accent, 90)))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(Margin::symmetric(7.0, 2.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(count_txt.as_str())
                                .font(font_semi(10.5))
                                .color(p.accent),
                        );
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(t(
                            ru,
                            "Порядок любой · каждое действие — только по кнопке",
                            "Any order · every action only by button",
                        ))
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                    );
                });
            });
            ui.add_space(8.0);
            for rec in &recs {
                self.dpi_fix_rec_card_ui(ui, &p, ru, rec, action, busy_ui);
                ui.add_space(6.0);
            }
            draw_separator(ui, &p, 6.0, 6.0);
            // Before/after comparison for the active or latest DNS change.
            if let Some(rec) = self.dpi_fix.latest_active_dns().cloned() {
                if !rec.verdict_before.is_empty() && !rec.verdict_after.is_empty() {
                    let before = self.dpi_verdict_text(&rec.verdict_before);
                    let after = self.dpi_verdict_text(&rec.verdict_after);
                    let better = rec.verdict_after == "ok" && rec.verdict_before != "ok";
                    let line = if ru {
                        format!("Проверка «до/после»: {before} → {after}")
                    } else {
                        format!("Check before/after: {before} → {after}")
                    };
                    ui.label(
                        RichText::new(line)
                            .font(font_semi(TEXT_CAPTION))
                            .color(if better { p.success } else { p.text_secondary }),
                    );
                    ui.add_space(5.0);
                }
            }
            let mut open_wizard = false;
            let mut open_log = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let repeat = t(ru, "Повторить проверку", "Repeat check");
                if draw_btn(ui, &p, repeat, BtnKind::Normal, !running && !busy_ui) {
                    *action = Some(Action::DpiRun);
                }
                let has_wizard = recs.iter().any(|r| r.wizard);
                if has_wizard {
                    let wiz = t(ru, "Провести по шагам…", "Walk through the steps…");
                    ui.add_enabled_ui(!busy_ui, |ui| {
                        if draw_link_label(ui, &p, wiz) {
                            open_wizard = true;
                        }
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let n = self.dpi_fix.records.len();
                    let log_label = if ru {
                        format!("Журнал действий · {n} →")
                    } else {
                        format!("Action log · {n} →")
                    };
                    if draw_link_label(ui, &p, &log_label) {
                        open_log = true;
                    }
                });
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(t(
                    ru,
                    "После исправлений повторите проверку — ZapretDeck сравнит результат «до/после».",
                    "After fixing, repeat the check — ZapretDeck will compare before and after.",
                ))
                .font(font_reg(TEXT_CAPTION))
                .color(p.text_secondary),
            );
            if open_wizard {
                self.dpi_fix_open_wizard();
            }
            if open_log {
                self.dpi_fix.log_open = true;
            }
        });
    }

    fn dpi_fix_rec_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        rec: &Recommendation,
        action: &mut Option<Action>,
        busy_ui: bool,
    ) {
        let warn = rec.severity == RecSeverity::Warning;
        let accent = if warn { p.warning } else { p.accent };
        let fill = p.surface_alt;
        let border = p.border;
        let frame = egui::Frame::none()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::symmetric(11.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    // Leading severity icon tile.
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::hover());
                    ui.painter().rect(
                        rect,
                        Rounding::same(7.0),
                        alpha_color(accent, 28),
                        Stroke::new(1.0_f32, alpha_color(accent, 90)),
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        rec_glyph(rec.id),
                        font_icon(12.5),
                        accent,
                    );
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            ui.label(
                                RichText::new(rec.title(ru))
                                    .font(font_semi(TEXT_BODY))
                                    .color(p.text),
                            );
                            egui::Frame::none()
                                .fill(alpha_color(accent, 28))
                                .stroke(Stroke::new(1.0_f32, alpha_color(accent, 90)))
                                .rounding(Rounding::same(4.0))
                                .inner_margin(Margin::symmetric(5.0, 1.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(rec.tag(ru))
                                            .font(font_semi(10.0))
                                            .color(accent),
                                    );
                                });
                        });
                        // "Почему:" + explanation.
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                RichText::new(t(ru, "Почему:", "Why:"))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(rec.why(ru))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                RichText::new(t(ru, "Что изменится:", "What changes:"))
                                    .font(font_reg(TEXT_CAPTION))
                                    .color(p.text_secondary),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(rec.effect(ru))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                        });
                        ui.add_space(4.0);
                        if rec.id == RecId::Doh {
                            self.dpi_doh_controls_ui(ui, p, ru, false, action);
                        } else {
                            self.dpi_fix_rec_actions_ui(ui, p, ru, rec, action, busy_ui, false);
                        }
                    });
                });
            });
        // Accent strip on the left edge of the card.
        let r = frame.response.rect;
        if r.height() > 18.0 {
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(r.left() + 0.5, r.top() + 9.0),
                    egui::pos2(r.left() + 3.0, r.bottom() - 9.0),
                ),
                Rounding::same(2.0),
                accent,
            );
        }
    }

    /// Action buttons for a recommendation (non-DoH) in a card or wizard.
    pub(super) fn dpi_fix_rec_actions_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        rec: &Recommendation,
        action: &mut Option<Action>,
        busy_ui: bool,
        in_wizard: bool,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for a in &rec.actions {
                let label = fix_action_label(ru, a.kind);
                let enabled = !busy_ui && a.kind != FixKind::EnableDoh;
                let clicked = match a.style {
                    RecActionStyle::Primary => {
                        draw_btn(ui, p, label, BtnKind::Primary, enabled)
                    }
                    RecActionStyle::Normal => draw_btn(ui, p, label, BtnKind::Normal, enabled),
                    RecActionStyle::Link => {
                        if enabled {
                            draw_link_label(ui, p, label)
                        } else {
                            false
                        }
                    }
                };
                if clicked {
                    self.dpi_fix_trigger(a.kind, rec, action, in_wizard);
                }
            }
        });
    }

    // ===================== UI: DoH resolver controls =====================

    /// Resolver picker, preflight statuses and confirmation block. Shared by
    /// the recommendation card (`in_wizard = false`) and wizard step.
    pub(super) fn dpi_doh_controls_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        in_wizard: bool,
        action: &mut Option<Action>,
    ) {
        let busy = self.dpi_fix.busy.is_some();

        // An active change blocks another apply until it is reverted.
        if let Some(rec) = self.dpi_fix.latest_active_dns().cloned() {
            egui::Frame::none()
                .fill(alpha_color(p.success, 18))
                .stroke(Stroke::new(1.0_f32, alpha_color(p.success, 110)))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(14.0, 16.0), Sense::hover());
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            "\u{E73E}",
                            font_icon(12.0),
                            p.success,
                        );
                        let detail = format!(
                            "{}: {} → {} ({}) · {}",
                            t(ru, "DNS изменён", "DNS changed"),
                            rec.adapter_name,
                            rec.display_servers(),
                            rec.resolver_name,
                            rec.created_at
                        );
                        ui.label(
                            RichText::new(detail)
                                .font(font_semi(TEXT_CAPTION))
                                .color(p.text),
                        );
                        if rec.status == ActionStatus::Pending {
                            ui.label(
                                RichText::new(t(
                                    ru,
                                    "· не подтверждено",
                                    "· unconfirmed",
                                ))
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.warning),
                            );
                        }
                    });
                    ui.add_space(5.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if draw_btn(
                            ui,
                            p,
                            t(ru, "Вернуть DNS", "Restore DNS"),
                            BtnKind::Normal,
                            !busy,
                        ) {
                            *action = Some(Action::DpiRevertDns(rec.id.clone()));
                        }
                        if draw_link_label(ui, p, t(ru, "Повторить проверку", "Repeat check")) {
                            *action = Some(Action::DpiRun);
                        }
                        ui.label(
                            RichText::new(t(
                                ru,
                                "Пока изменение активно, новое не применяется.",
                                "While this change is active, no new one is applied.",
                            ))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                        );
                    });
                });
            return;
        }

        self.dpi_fix_start_probes_if_needed();

        // ---- Picker row ---------------------------------------------------
        let selected_now = self.dpi_fix.selected_resolver.clone();
        let presets = core::preset_resolvers();
        let selected_text = if selected_now == core::RESOLVER_AUTO {
            t(ru, "Авто (доступный)", "Auto (available)").to_string()
        } else if selected_now == core::RESOLVER_CUSTOM {
            t(ru, "Свой сервер…", "Custom server…").to_string()
        } else {
            presets
                .iter()
                .find(|r| r.id == selected_now)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| selected_now.clone())
        };
        let mut selected_new = selected_now.clone();
        centered_row(ui, 32.0, |ui| {
            ui.label(
                RichText::new(t(ru, "Резолвер", "Resolver"))
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary),
            );
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt(("dpi_doh_resolver", in_wizard))
                .app_style(p)
                .width(230.0)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut selected_new,
                        core::RESOLVER_AUTO.to_string(),
                        t(ru, "Авто (доступный)", "Auto (available)"),
                    );
                    for preset in &presets {
                        ui.selectable_value(
                            &mut selected_new,
                            preset.id.clone(),
                            preset.name.as_str(),
                        );
                    }
                    ui.selectable_value(
                        &mut selected_new,
                        core::RESOLVER_CUSTOM.to_string(),
                        t(ru, "Свой сервер…", "Custom server…"),
                    );
                });
            ui.add_space(8.0);
            if let Some(choice) = self.dpi_fix.resolved_choice() {
                ui.label(
                    RichText::new(format!(
                        "→ {} · {}",
                        if choice.id == core::RESOLVER_CUSTOM {
                            t(ru, "свой сервер", "custom server")
                        } else {
                            choice.name.as_str()
                        },
                        choice.all_servers()
                    ))
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary),
                );
            }
        });
        if selected_new != selected_now {
            self.dpi_fix.selected_resolver = selected_new;
            if in_wizard {
                if let Some(w) = self.dpi_fix.wizard.as_mut() {
                    w.confirm_doh = false;
                }
            } else {
                self.dpi_fix.confirm_doh = false;
            }
        }

        // ---- Custom resolver fields --------------------------------------
        if self.dpi_fix.selected_resolver == core::RESOLVER_CUSTOM {
            let mut v4 = self.dpi_fix.custom_v4.clone();
            let mut v6 = self.dpi_fix.custom_v6.clone();
            let mut doh = self.dpi_fix.custom_doh.clone();
            let avail = ui.available_width();
            let input_w = (avail - 140.0).clamp(180.0, 430.0);
            let mut changed = false;
            centered_row(ui, 34.0, |ui| {
                ui.label(
                    RichText::new("IPv4")
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                );
                ui.add_space(8.0);
                let r = draw_input(
                    ui,
                    p,
                    &mut v4,
                    input_w,
                    t(ru, "1.1.1.1 1.0.0.1", "1.1.1.1 1.0.0.1"),
                );
                changed |= r.changed();
            });
            centered_row(ui, 34.0, |ui| {
                ui.label(
                    RichText::new("IPv6")
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                );
                ui.add_space(8.0);
                let r = draw_input(
                    ui,
                    p,
                    &mut v6,
                    input_w,
                    t(ru, "необязательно", "optional"),
                );
                changed |= r.changed();
            });
            centered_row(ui, 34.0, |ui| {
                ui.label(
                    RichText::new("DoH URL")
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                );
                ui.add_space(8.0);
                let r = draw_input(
                    ui,
                    p,
                    &mut doh,
                    input_w,
                    "https://example/dns-query",
                );
                changed |= r.changed();
            });
            if changed {
                self.dpi_fix.custom_v4 = v4;
                self.dpi_fix.custom_v6 = v6;
                self.dpi_fix.custom_doh = doh;
                self.dpi_fix.custom_probe_sig = None;
                self.dpi_fix.probes.remove(core::RESOLVER_CUSTOM);
                if in_wizard {
                    if let Some(w) = self.dpi_fix.wizard.as_mut() {
                        w.confirm_doh = false;
                    }
                } else {
                    self.dpi_fix.confirm_doh = false;
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draw_btn(
                    ui,
                    p,
                    t(ru, "Проверить", "Test"),
                    BtnKind::Normal,
                    !self.dpi_fix.custom_probing,
                ) {
                    self.dpi_fix_probe_custom();
                }
                if self.dpi_fix.custom_probing {
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                    ui.label(
                        RichText::new(t(ru, "Проверяем DoH…", "Testing DoH…"))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.accent),
                    );
                } else if self.dpi_fix.custom_probe_valid() {
                    if let Some(pr) = self.dpi_fix.probe(core::RESOLVER_CUSTOM) {
                        self.dpi_fix_probe_line_ui(ui, p, ru, pr, false);
                    }
                } else {
                    ui.label(
                        RichText::new(t(
                            ru,
                            "Сначала проверьте свой сервер.",
                            "Test your server first.",
                        ))
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.text_secondary),
                    );
                }
            });
        }

        // ---- Preset / auto status line -----------------------------------
        if self.dpi_fix.selected_resolver == core::RESOLVER_AUTO {
            if !self.dpi_fix.presets_probes_done() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                    ui.label(
                        RichText::new(t(
                            ru,
                            "Проверяем доступность резолверов…",
                            "Testing resolver availability…",
                        ))
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.accent),
                    );
                });
            } else {
                let mut parts = Vec::new();
                for preset in &presets {
                    let ok = self
                        .dpi_fix
                        .probe(&preset.id)
                        .map(|pr| pr.doh_ok)
                        .unwrap_or(false);
                    parts.push(format!(
                        "{} {}",
                        preset.name,
                        if ok {
                            t(ru, "✓", "✓")
                        } else {
                            t(ru, "—", "—")
                        }
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(t(ru, "Проверка:", "Tests:"))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                    ui.label(
                        RichText::new(parts.join(" · "))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                    );
                    if let Some(choice) = self.dpi_fix.resolved_choice() {
                        ui.label(
                            RichText::new(format!(
                                "· {}: {}",
                                t(ru, "выбран", "selected"),
                                choice.name
                            ))
                            .font(font_semi(TEXT_CAPTION))
                            .color(p.success),
                        );
                    }
                });
                if self.dpi_fix.resolved_choice().is_none() {
                    ui.label(
                        RichText::new(t(
                            ru,
                            "Ни один DoH‑резолвер не прошёл проверку — менять DNS не будем.",
                            "No DoH resolver passed the check — DNS will not be changed.",
                        ))
                        .font(font_reg(TEXT_CAPTION))
                        .color(p.warning),
                    );
                }
            }
        } else if self.dpi_fix.selected_resolver != core::RESOLVER_CUSTOM {
            if let Some(pr) = self.dpi_fix.selected_probe() {
                self.dpi_fix_probe_line_ui(ui, p, ru, pr, true);
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                    ui.label(
                        RichText::new(t(ru, "Проверяем DoH…", "Testing DoH…"))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.accent),
                    );
                });
            }
        }

        // ---- Apply button / confirmation ---------------------------------
        let Some(choice) = self.dpi_fix.resolved_choice() else {
            return;
        };
        let Some(adapter) = self.dpi_fix.ctx.as_ref().and_then(|c| c.dns.adapter.clone()) else {
            return;
        };
        let confirm_now = if in_wizard {
            self.dpi_fix
                .wizard
                .as_ref()
                .map(|w| w.confirm_doh)
                .unwrap_or(false)
        } else {
            self.dpi_fix.confirm_doh
        };
        let set_confirm = |this: &mut Self, v: bool| {
            if in_wizard {
                if let Some(w) = this.dpi_fix.wizard.as_mut() {
                    w.confirm_doh = v;
                }
            } else {
                this.dpi_fix.confirm_doh = v;
            }
        };

        if !confirm_now {
            let label = t(ru, "Включить DoH", "Enable DoH");
            if draw_btn(ui, p, label, BtnKind::Primary, !busy) {
                set_confirm(self, true);
            }
            ui.add_space(2.0);
            let note = t(
                ru,
                "Перед изменением сохраним текущие настройки в бэкап; после применения проверим связь.",
                "Current settings are saved to a backup before the change; connectivity is verified afterwards.",
            );
            ui.label(
                RichText::new(note)
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary),
            );
            return;
        }

        // Confirmation block: "before -> after" + warnings + Apply/Cancel.
        let before = self
            .dpi_report
            .as_ref()
            .and_then(|r| r.net.as_ref())
            .map(|n| n.dns.join(", "))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| t(ru, "автоматически (DHCP)", "automatic (DHCP)").to_string());
        let resolver_label = if choice.id == core::RESOLVER_CUSTOM {
            format!("{} ({})", t(ru, "свой сервер", "custom server"), choice.name)
        } else {
            choice.name.clone()
        };
        let mut apply = false;
        let mut cancel = false;
        egui::Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.primary_border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(9.0, 7.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(
                        RichText::new(t(ru, "Подтверждение:", "Confirmation:"))
                            .font(font_semi(TEXT_CAPTION))
                            .color(p.text),
                    );
                    let text = if ru {
                        format!(
                            "изменить DNS для «{}»: {before} → {} и включить DoH ({resolver_label})? Текущие значения сохранятся в бэкапе.",
                            adapter.name,
                            choice.all_servers()
                        )
                    } else {
                        format!(
                            "change DNS for “{}”: {before} → {} and enable DoH ({resolver_label})? Current values are saved to a backup.",
                            adapter.name,
                            choice.all_servers()
                        )
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(3.0);
                ui.label(
                    RichText::new(t(
                        ru,
                        "В рабочих сетях, VPN и гостевых Wi‑Fi смена DNS может сломать внутренние сайты или вход в сеть. Такие сети мы не меняем; после применения проверим связь и автоматически вернём всё, если интернет не заработает.",
                        "In corporate networks, VPNs and guest Wi‑Fi, changing DNS may break internal sites or network sign-in. Such networks are not changed; after applying we verify connectivity and restore everything automatically if the internet stops working.",
                    ))
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.warning),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn(
                        ui,
                        p,
                        t(ru, "Применить", "Apply"),
                        BtnKind::Primary,
                        !busy,
                    ) {
                        apply = true;
                    }
                    if draw_btn(ui, p, t(ru, "Отмена", "Cancel"), BtnKind::Normal, !busy) {
                        cancel = true;
                    }
                    ui.label(
                        RichText::new(t(
                            ru,
                            "изменение через WinAPI · запись в журнал действий",
                            "change via WinAPI · written to the action log",
                        ))
                        .font(font_reg(10.5))
                        .color(p.text_secondary),
                    );
                });
            });
        if cancel {
            set_confirm(self, false);
        }
        if apply {
            set_confirm(self, false);
            self.dpi_fix.pending_wizard_step = if in_wizard {
                self.dpi_fix.wizard.as_ref().map(|w| w.current)
            } else {
                None
            };
            *action = Some(Action::DpiApplyDoh(adapter, choice));
        }
    }

    fn dpi_fix_probe_line_ui(
        &self,
        ui: &mut egui::Ui,
        p: &Palette,
        ru: bool,
        probe: core::ResolverProbe,
        strict_doh: bool,
    ) {
        let _ = strict_doh;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (color, glyph, text) = if probe.doh_ok {
                (
                    p.success,
                    "\u{E73E}",
                    t(ru, "DoH доступен", "DoH is available"),
                )
            } else {
                (
                    p.error,
                    "\u{E711}",
                    t(
                        ru,
                        "DoH недоступен — выберите другой резолвер",
                        "DoH is unavailable — choose another resolver",
                    ),
                )
            };
            ui.label(RichText::new(glyph).font(font_icon(11.0)).color(color));
            ui.label(
                RichText::new(text)
                    .font(font_semi(TEXT_CAPTION))
                    .color(color),
            );
            let udp = if probe.udp_ok {
                t(ru, "UDP/53 отвечает", "UDP/53 answers")
            } else {
                t(ru, "UDP/53 не отвечает", "UDP/53 does not answer")
            };
            ui.label(
                RichText::new(format!("· {udp}"))
                    .font(font_reg(TEXT_CAPTION))
                    .color(p.text_secondary),
            );
        });
    }

    // ===================== UI: action journal overlay =====================

    pub(in crate::app) fn draw_dpi_action_log(&mut self, ctx: &egui::Context) {
        if !self.dpi_fix.log_open || self.modal.is_some() || self.dpi_fix.wizard.is_some() {
            return;
        }
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("dpi_action_log_dim"),
        ))
        .rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );
        let dialog_w = (screen.width() * 0.70).clamp(520.0, 860.0);
        let list_h = (screen.height() - 290.0).clamp(180.0, 430.0);
        let busy = self.dpi_fix.busy.is_some();
        let records: Vec<ActionRecord> = self.dpi_fix.records.iter().rev().cloned().collect();
        let mut close = false;
        let mut revert_id: Option<String> = None;
        let mut do_reset = false;
        let mut cancel_reset = false;
        let mut set_reset_confirm = false;
        let mut open_dns_settings = false;
        let mut dialog_rect = egui::Rect::NOTHING;

        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        egui::Area::new(egui::Id::new("dpi_action_log_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.interact(
                    screen,
                    ui.id().with("dpi_action_log_blocker"),
                    Sense {
                        click: true,
                        drag: false,
                        focusable: false,
                    },
                );
                ui.set_max_width(dialog_w + 40.0);
                let frame = egui::Frame::none()
                    .fill(opaque_over(p.bg, p.surface))
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(18.0))
                    .show(ui, |ui| {
                        ui.set_width(dialog_w);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(t(ru, "Журнал действий", "Action log"))
                                    .font(font_semi(TEXT_SECTION))
                                    .color(p.text),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if draw_btn(
                                        ui,
                                        &p,
                                        "✕",
                                        BtnKind::Normal,
                                        true,
                                    ) {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.label(
                            RichText::new(t(
                                ru,
                                "Локально · %APPDATA%\\ZapretDeck\\actions.log · изменения можно вернуть в любой момент",
                                "Local · %APPDATA%\\ZapretDeck\\actions.log · changes can be restored at any time",
                            ))
                            .font(font_reg(TEXT_CAPTION))
                            .color(p.text_secondary),
                        );
                        ui.add_space(8.0);
                        style_floating_scroll(ui, &p);
                        if records.is_empty() {
                            ui.label(
                                RichText::new(t(
                                    ru,
                                    "Действий пока не было. Здесь появятся исправления с кнопкой «Вернуть».",
                                    "No actions yet. Fixes with a “Restore” button will appear here.",
                                ))
                                .font(font_reg(TEXT_BODY))
                                .color(p.text_secondary),
                            );
                            ui.add_space(8.0);
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("dpi_action_log_scroll")
                                .max_height(list_h)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width() - SCROLL_CONTENT_GUTTER).max(200.0));
                                    for rec in &records {
                                        let status_color = record_status_color(&p, rec.status);
                                        let status_txt = record_status_text(ru, rec);
                                        let active = rec.is_active();
                                        let kind_txt = t(ru, "DNS и DoH", "DNS and DoH");
                                        let title = format!(
                                            "{kind_txt} · {} · {}",
                                            rec.adapter_name, rec.resolver_name
                                        );
                                        egui::Frame::none()
                                            .fill(p.surface_alt)
                                            .stroke(Stroke::new(1.0_f32, p.border))
                                            .rounding(Rounding::same(9.0))
                                            .inner_margin(Margin::symmetric(10.0, 8.0))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 7.0;
                                                    ui.label(
                                                        RichText::new(title.as_str())
                                                            .font(font_semi(TEXT_BODY))
                                                            .color(p.text),
                                                    );
                                                    egui::Frame::none()
                                                        .fill(alpha_color(status_color, 26))
                                                        .stroke(Stroke::new(1.0_f32, alpha_color(status_color, 100)))
                                                        .rounding(Rounding::same(5.0))
                                                        .inner_margin(Margin::symmetric(6.0, 1.0))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new(status_txt)
                                                                    .font(font_semi(10.5))
                                                                    .color(status_color),
                                                            );
                                                        });
                                                    ui.label(
                                                        RichText::new(rec.created_at.as_str())
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                    );
                                                });
                                                let before = if rec.before_servers().is_empty() {
                                                    t(ru, "автоматически (DHCP)", "automatic (DHCP)").to_string()
                                                } else {
                                                    rec.before_servers()
                                                };
                                                let line = if ru {
                                                    format!(
                                                        "Было: {before} → Стало: {} ({})",
                                                        rec.display_servers(),
                                                        rec.doh_template
                                                    )
                                                } else {
                                                    format!(
                                                        "Before: {before} → After: {} ({})",
                                                        rec.display_servers(),
                                                        rec.doh_template
                                                    )
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(line)
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                    )
                                                    .wrap(),
                                                );
                                                if !rec.verdict_before.is_empty() {
                                                    let before_v = self.dpi_verdict_text(&rec.verdict_before);
                                                    let after_v = if rec.verdict_after.is_empty() {
                                                        t(ru, "—", "—").to_string()
                                                    } else {
                                                        self.dpi_verdict_text(&rec.verdict_after)
                                                    };
                                                    let cmp = if ru {
                                                        format!("Проверка до: {before_v} → после: {after_v}")
                                                    } else {
                                                        format!("Check before: {before_v} → after: {after_v}")
                                                    };
                                                    ui.label(
                                                        RichText::new(cmp)
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                    );
                                                }
                                                if !rec.reverted_at.is_empty()
                                                    && matches!(
                                                        rec.status,
                                                        ActionStatus::Reverted | ActionStatus::AutoReverted
                                                    )
                                                {
                                                    let txt = if ru {
                                                        format!("Возвращено: {}", rec.reverted_at)
                                                    } else {
                                                        format!("Restored: {}", rec.reverted_at)
                                                    };
                                                    ui.label(
                                                        RichText::new(txt)
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                    );
                                                }
                                                if !rec.last_error.is_empty()
                                                    && !matches!(rec.status, ActionStatus::Pending | ActionStatus::Applied)
                                                {
                                                    let err = self.dpi_fix_error_text(&rec.last_error);
                                                    ui.label(
                                                        RichText::new(err)
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.warning),
                                                    );
                                                }
                                                if active {
                                                    ui.add_space(4.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 8.0;
                                                        if draw_btn(
                                                            ui,
                                                            &p,
                                                            t(ru, "Вернуть", "Restore"),
                                                            BtnKind::Normal,
                                                            !busy,
                                                        ) {
                                                            revert_id = Some(rec.id.clone());
                                                        }
                                                        ui.label(
                                                            RichText::new(t(
                                                                ru,
                                                                "прежние настройки DNS будут восстановлены",
                                                                "previous DNS settings will be restored",
                                                            ))
                                                            .font(font_reg(TEXT_CAPTION))
                                                            .color(p.text_secondary),
                                                        );
                                                    });
                                                }
                                            });
                                        ui.add_space(6.0);
                                    }
                                });
                        }
                        draw_separator(ui, &p, 8.0, 8.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(t(
                                    ru,
                                    "Вручную: Параметры Windows → Сеть и Интернет → ваш адаптер → Назначение DNS‑сервера → Изменить → Автоматически (DHCP). Кнопка ниже делает это через WinAPI для активного адаптера.",
                                    "Manually: Windows Settings → Network & Internet → your adapter → DNS server assignment → Edit → Automatic (DHCP). The button below does this via WinAPI for the active adapter.",
                                ))
                                .font(font_reg(TEXT_CAPTION))
                                .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        if self.dpi_fix.log_reset_confirm {
                            egui::Frame::none()
                                .fill(alpha_color(p.warning, 16))
                                .stroke(Stroke::new(1.0_f32, alpha_color(p.warning, 110)))
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::symmetric(9.0, 7.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(t(
                                            ru,
                                            "Сбросить DNS активного адаптера к автоматическим (DHCP)? Это вернёт интернет в обычной домашней сети, но не восстановит прежние статические серверы.",
                                            "Reset the active adapter's DNS to automatic (DHCP)? This restores the internet in a typical home network but does not restore previous static servers.",
                                        ))
                                        .font(font_reg(TEXT_CAPTION))
                                        .color(p.text),
                                    );
                                    ui.add_space(5.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if draw_btn(
                                            ui,
                                            &p,
                                            t(ru, "Сбросить DNS", "Reset DNS"),
                                            BtnKind::Danger,
                                            !busy,
                                        ) {
                                            do_reset = true;
                                        }
                                        if draw_btn(
                                            ui,
                                            &p,
                                            t(ru, "Отмена", "Cancel"),
                                            BtnKind::Normal,
                                            !busy,
                                        ) {
                                            cancel_reset = true;
                                        }
                                    });
                                });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if draw_btn(
                                    ui,
                                    &p,
                                    t(ru, "Сбросить DNS к DHCP…", "Reset DNS to DHCP…"),
                                    BtnKind::Normal,
                                    !busy,
                                ) {
                                    set_reset_confirm = true;
                                }
                                if draw_btn(
                                    ui,
                                    &p,
                                    t(ru, "Открыть параметры DNS", "Open DNS settings"),
                                    BtnKind::Normal,
                                    true,
                                ) {
                                    open_dns_settings = true;
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if draw_btn(
                                            ui,
                                            &p,
                                            t(ru, "Закрыть", "Close"),
                                            BtnKind::Normal,
                                            true,
                                        ) {
                                            close = true;
                                        }
                                    },
                                );
                            });
                        }
                    });
                dialog_rect = frame.response.rect;
            });
        let _ = dialog_rect;
        if let Some(id) = revert_id {
            self.dpi_fix_revert(id);
        }
        if set_reset_confirm {
            self.dpi_fix.log_reset_confirm = true;
        }
        if cancel_reset {
            self.dpi_fix.log_reset_confirm = false;
        }
        if do_reset {
            self.dpi_fix_reset_dhcp();
        }
        if open_dns_settings {
            if let Some(a) = self.dpi_fix.ctx.as_ref().and_then(|c| c.dns.adapter.clone()) {
                core::open_dns_settings(Some(&a));
            } else {
                core::open_dns_settings(None);
            }
        }
        if close || esc {
            self.dpi_fix.log_open = false;
            self.dpi_fix.log_reset_confirm = false;
        }
    }
}
