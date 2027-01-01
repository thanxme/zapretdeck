//! Overview (main) page: status cards, current settings and quick actions.
//! Also includes the active fake-packet controls shown on the main page.
use super::*;
use crate::core;
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};

impl App {
    pub(super) fn list_status_text(&self, st: core::ListStatus) -> String {
        match st {
            core::ListStatus::Unknown => "-".into(),
            core::ListStatus::Checking => self.l("Проверка…", "Checking…").to_string(),
            core::ListStatus::UpToDate => self.l("Актуально", "Up to date").to_string(),
            core::ListStatus::UpdateAvailable => {
                self.l("Доступно обновление", "Update available").to_string()
            }
            core::ListStatus::Error => self.l("Ошибка проверки", "Check error").to_string(),
        }
    }

    pub(super) fn list_status_color(&self, p: &Palette, st: core::ListStatus) -> Color32 {
        match st {
            core::ListStatus::UpToDate => p.success,
            core::ListStatus::UpdateAvailable => p.warning,
            core::ListStatus::Error => p.error,
            _ => p.text_secondary,
        }
    }

    /// Cheap signature of the two list files (mtime + size). Detects external
    /// updates so the displayed freshness status refreshes within seconds.
    pub(super) fn list_signature(&self) -> (u64, u64) {
        let ipset = self.env.lists().join("ipset-all.txt");
        let hosts = core::hosts_file_path();
        (file_sig(&ipset), file_sig(&hosts))
    }

    /// Re-reads the active fake files into the inline selection state.
    pub(super) fn sync_fakes_selection(&mut self) {
        if self.env.valid() {
            self.fakes_discord = core::fake_source_for(&self.env, "discord");
            self.fakes_game = core::fake_source_for(&self.env, "game");
        } else {
            self.fakes_discord = None;
            self.fakes_game = None;
        }
    }

    /// Handles the inline "Active fakes" buttons.
    pub(super) fn handle_fakes_action(
        &mut self,
        undo: bool,
        reset: bool,
        apply: bool,
        sel_d: &Option<String>,
        sel_g: &Option<String>,
    ) {
        let ru = self.settings.lang == "ru";
        let game_udp_name = if ru { "Игровой UDP" } else { "Game UDP" };
        if undo {
            let old_d = self.fake_state_label("discord");
            let old_g = self.fake_state_label("game");
            if core::restore_active_fakes_backup(&self.env) {
                self.sync_fakes_selection();
                let new_d = self.fake_state_label("discord");
                let new_g = self.fake_state_label("game");
                let mut parts = Vec::new();
                if old_d != new_d {
                    parts.push(format!("Discord: {old_d} → {new_d}"));
                }
                if old_g != new_g {
                    parts.push(format!("{game_udp_name}: {old_g} → {new_g}"));
                }
                let base = if parts.is_empty() {
                    if ru {
                        "Активные фейки возвращены к предыдущим (без изменений).".to_string()
                    } else {
                        "Active fakes restored to the previous ones (no changes).".to_string()
                    }
                } else if ru {
                    format!("Активные фейки возвращены к предыдущим: {}.", parts.join("; "))
                } else {
                    format!("Active fakes restored to previous: {}.", parts.join("; "))
                };
                self.notify_fakes_changed(NoticeKind::Success, base);
            } else {
                self.modal = Some(Modal {
                    title: self.lv("Активные фейки", "Active fakes"),
                    body: self.lv(
                        "Не удалось вернуть предыдущие фейки. Проверьте папку bin.",
                        "Could not restore the previous fakes. Check the bin folder.",
                    ),
                    cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                });
            }
            return;
        }
        if reset {
            let old_d = self.fake_state_label("discord");
            let old_g = self.fake_state_label("game");
            let _ = core::backup_active_fakes(&self.env);
            if core::reset_active_fakes_to_default(&self.env) {
                core::commit_fake_backup();
                self.sync_fakes_selection();
                let new_d = self.fake_state_label("discord");
                let new_g = self.fake_state_label("game");
                let mut parts = Vec::new();
                if old_d != new_d {
                    parts.push(format!("Discord: {old_d} → {new_d}"));
                }
                if old_g != new_g {
                    parts.push(format!("{game_udp_name}: {old_g} → {new_g}"));
                }
                let base = if parts.is_empty() {
                    if ru {
                        "Активные фейки уже стандартные (без изменений).".to_string()
                    } else {
                        "Active fakes are already standard (no changes).".to_string()
                    }
                } else if ru {
                    format!("Активные фейки сброшены к стандартным: {}.", parts.join("; "))
                } else {
                    format!("Active fakes reset to defaults: {}.", parts.join("; "))
                };
                self.notify_fakes_changed(NoticeKind::Success, base);
            } else {
                core::discard_fake_backup_pending();
                self.modal = Some(Modal {
                    title: self.lv("Активные фейки", "Active fakes"),
                    body: self.lv(
                        "Не удалось сбросить фейки к стандартным. Проверьте папку bin.",
                        "Could not reset the fakes to defaults. Check the bin folder.",
                    ),
                    cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                });
            }
            return;
        }
        if apply {
            let mut changed = false;
            let mut selected_any = false;
            let mut attempted = false;
            let mut backed_up = false;
            let mut ok_parts: Vec<String> = Vec::new();
            let mut fail_parts: Vec<String> = Vec::new();
            let old_labels = [
                self.fake_state_label("discord"),
                self.fake_state_label("game"),
            ];
            let items = [
                ("discord", sel_d.clone(), "Discord", "Discord", &old_labels[0]),
                ("game", sel_g.clone(), "Игровой UDP", "Game UDP", &old_labels[1]),
            ];
            for (kind, src, label_ru, label_en, old_label) in items {
                let Some(src) = src else { continue };
                selected_any = true;
                let target_name = match kind {
                    "discord" => "ACTIVE_DISCORD_UDP.bin",
                    _ => "ACTIVE_GAME_UDP.bin",
                };
                let target_bytes = std::fs::read(self.env.bin().join(target_name)).ok();
                let source_bytes = std::fs::read(self.env.bin().join(&src)).ok();
                if target_bytes.is_some() && target_bytes == source_bytes {
                    continue;
                }
                attempted = true;
                if !backed_up {
                    backed_up = core::backup_active_fakes(&self.env);
                }
                let label = if ru { label_ru } else { label_en };
                if core::replace_fake(&self.env, kind, &src) {
                    changed = true;
                    let new_label = fake_title_for_source(&self.env, &src);
                    ok_parts.push(format!("{label}: {old_label} → {new_label}"));
                } else {
                    fail_parts.push(label.to_string());
                }
            }
            if changed {
                core::commit_fake_backup();
                self.sync_fakes_selection();
                let ok_txt = ok_parts.join("; ");
                if fail_parts.is_empty() {
                    let base = if ru {
                        format!("Фейки заменены: {ok_txt}.")
                    } else {
                        format!("Fakes replaced: {ok_txt}.")
                    };
                    self.notify_fakes_changed(NoticeKind::Success, base);
                } else {
                    let fail_txt = fail_parts.join(", ");
                    let base = if ru {
                        format!(
                            "Фейки заменены не полностью: {ok_txt}. Не удалось: {fail_txt}. Проверьте папку bin."
                        )
                    } else {
                        format!(
                            "Fakes were only partially replaced: {ok_txt}. Failed: {fail_txt}. Check the bin folder."
                        )
                    };
                    self.notify_fakes_changed(NoticeKind::Warning, base);
                }
            } else if attempted {
                core::discard_fake_backup_pending();
                self.push_zapret_log("[ERROR] Could not replace active fakes.");
                self.modal = Some(Modal {
                    title: self.lv("Активные фейки", "Active fakes"),
                    body: self.lv(
                        "Не удалось заменить фейки. Проверьте папку bin.",
                        "Could not replace the fakes. Check the bin folder.",
                    ),
                    cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
                });
            } else if selected_any {
                self.push_zapret_log("[INFO] Active fakes unchanged.");
            }
        }
    }

    /// Inline "Активные фейки" block inside the "Настройки фильтров" card
    /// (variant Б: nested card with its own background/border, buttons in one
    /// row, human-readable file "passport" instead of the hex preview).
    pub(super) fn active_fakes_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ru = self.settings.lang == "ru";
        let game_udp_name = self.l("Игровой UDP", "Game UDP");
        let l_fakes = self.lv("Активные фейки", "Active fakes");
        let fakes_desc = self.lv(
            "Заменить активный фейковый пакет для Discord / игрового UDP.",
            "Replace the active fake packet for Discord / Game UDP.",
        );
        let fakes_hint = self.lv(
            "Фейковые пакеты для обмана DPI. Можно менять активный фейковый пакет для Discord и игрового UDP. Запущенный обход перезапустится автоматически.",
            "Fake packet payloads used to fool DPI. You can switch the active fake packet for Discord and game UDP. The running bypass restarts automatically.",
        );
        let empty_note = self.lv(
            "В папке bin не найдены файлы фейков (*.bin).",
            "No fake files (*.bin) were found in the bin folder.",
        );
        let current_summary = if self.env.valid() {
            self.active_fakes_summary()
        } else {
            String::new()
        };
        let entries = if self.env.valid() {
            fake_entries(&self.env)
        } else {
            Vec::new()
        };
        let bin_dir = self.env.bin();
        let mut sel_d = self.fakes_discord.clone();
        let mut sel_g = self.fakes_game.clone();
        let none_txt = self.lv("Не менять", "Keep current");
        let title_for = |key: &str| -> String {
            entries
                .iter()
                .find(|e| e.key == key || e.files.iter().any(|f| f == key))
                .map(|e| e.title.clone())
                .unwrap_or_else(|| fake_display_name(key))
        };
        let b_apply = self.lv("Применить", "Apply");
        let b_undo = self.lv("Вернуть предыдущие", "Restore previous");
        let b_default = self.lv("Сбросить к стандартным", "Reset to defaults");
        let can_apply = !self.busy
            && !self.shared.testing.load(Ordering::SeqCst)
            && !self.update_prepping
            && !self.shared.apply_claimed.load(Ordering::SeqCst);
        let has_backup = core::has_fake_backup();
        let has_default = core::has_fake_defaults();
        let mut groups: Vec<(&'static str, Vec<usize>)> = Vec::new();
        for g in ["QUIC", "STUN", "TLS", "Other"] {
            let list: Vec<usize> = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.group == g)
                .map(|(i, _)| i)
                .collect();
            if !list.is_empty() {
                groups.push((g, list));
            }
        }
        let mut hint_clicked = false;
        let mut undo = false;
        let mut reset = false;
        let mut apply = false;

        (|ui: &mut egui::Ui| {
            ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(l_fakes.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.text),
                    );
                    ui.add_space(6.0);
                    if draw_hint(ui, p, &fakes_hint) {
                        hint_clicked = true;
                    }
                });
                ui.add_space(8.0);
                draw_muted(ui, p, &fakes_desc);
                if !current_summary.is_empty() {
                    ui.add_space(4.0);
                    draw_muted(ui, p, &current_summary);
                }
                if entries.is_empty() {
                    ui.add_space(8.0);
                    draw_muted(ui, p, &empty_note);
                    return;
                }
                ui.add_space(12.0);
                let combo_w = 430.0;
                let label_w = 90.0;
                ui.horizontal(|ui| {
                    let row_left = ui.cursor().min.x;
                    ui.add_space(label_w);
                    let resp = egui::ComboBox::from_id_salt("fake_discord").app_style(&p)
                        .width(combo_w)
                        .height(340.0)
                        .selected_text(
                            sel_d
                                .as_deref()
                                .map(&title_for)
                                .unwrap_or_else(|| none_txt.clone()),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut sel_d, None, none_txt.clone());
                            for (group, list) in &groups {
                                ui.separator();
                                ui.label(
                                    RichText::new(*group)
                                        .size(TEXT_CAPTION)
                                        .color(p.text_secondary),
                                );
                                for &idx in list {
                                    let entry = &entries[idx];
                                    let job = fake_option_job(entry, p, combo_w - 40.0);
                                    ui.selectable_value(
                                        &mut sel_d,
                                        Some(entry.key.clone()),
                                        job,
                                    );
                                }
                            }
                        });
                    let center_y = resp.response.rect.center().y;
                    ui.painter().text(
                        egui::pos2(row_left, center_y),
                        egui::Align2::LEFT_CENTER,
                        "Discord",
                        font_reg(TEXT_BODY),
                        p.text_secondary,
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let row_left = ui.cursor().min.x;
                    ui.add_space(label_w);
                    let resp = egui::ComboBox::from_id_salt("fake_game").app_style(&p)
                        .width(combo_w)
                        .height(340.0)
                        .selected_text(
                            sel_g
                                .as_deref()
                                .map(&title_for)
                                .unwrap_or_else(|| none_txt.clone()),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut sel_g, None, none_txt.clone());
                            for (group, list) in &groups {
                                ui.separator();
                                ui.label(
                                    RichText::new(*group)
                                        .size(TEXT_CAPTION)
                                        .color(p.text_secondary),
                                );
                                for &idx in list {
                                    let entry = &entries[idx];
                                    let job = fake_option_job(entry, p, combo_w - 40.0);
                                    ui.selectable_value(
                                        &mut sel_g,
                                        Some(entry.key.clone()),
                                        job,
                                    );
                                }
                            }
                        });
                    let center_y = resp.response.rect.center().y;
                    ui.painter().text(
                        egui::pos2(row_left, center_y),
                        egui::Align2::LEFT_CENTER,
                        game_udp_name,
                        font_reg(TEXT_BODY),
                        p.text_secondary,
                    );
                });
                ui.add_space(10.0);
                for (label, src) in [("Discord", &sel_d), (game_udp_name, &sel_g)] {
                    let Some(key) = src.as_deref() else { continue };
                    let entry = entries
                        .iter()
                        .find(|e| e.key == key || e.files.iter().any(|f| f == key));
                    let title = entry
                        .map(|e| e.title.clone())
                        .unwrap_or_else(|| fake_display_name(key));
                    let files = entry
                        .map(|e| e.files.clone())
                        .unwrap_or_else(|| vec![key.to_string()]);
                    let path = bin_dir.join(key);
                    let meta = std::fs::metadata(&path).ok();
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.label(
                                    RichText::new(label)
                                        .font(font_semi(TEXT_BODY))
                                        .color(p.accent),
                                );
                                ui.add_space(6.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&title)
                                            .font(font_semi(TEXT_BODY))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.add_space(6.0);
                            let file_label = if files.len() > 1 {
                                if ru { "Файлы" } else { "Files" }
                            } else if ru {
                                "Файл"
                            } else {
                                "File"
                            };
                            draw_fake_field(ui, p, file_label, &files.join("\n"), true);
                            if let Some(m) = &meta {
                                draw_fake_field(
                                    ui,
                                    p,
                                    if ru { "Размер" } else { "Size" },
                                    &format_file_size(m.len(), ru),
                                    false,
                                );
                                if let Ok(t) = m.modified() {
                                    draw_fake_field(
                                        ui,
                                        p,
                                        if ru { "Изменён" } else { "Modified" },
                                        &format_system_time(t),
                                        false,
                                    );
                                }
                            }
                            draw_fake_field(
                                ui,
                                p,
                                if ru { "Тип" } else { "Type" },
                                &fake_kind_description(key, ru),
                                false,
                            );
                            if let Ok(bytes) = std::fs::read(&path) {
                                let hash = sha256_hex(&bytes);
                                draw_fake_field(ui, p, "SHA-256", &hash, true);
                            }
                        });
                    ui.add_space(6.0);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if draw_btn(ui, p, &b_undo, BtnKind::Normal, can_apply && has_backup) {
                        undo = true;
                    }
                    ui.add_space(8.0);
                    if draw_btn(
                        ui,
                        p,
                        &b_default,
                        BtnKind::Normal,
                        can_apply && has_default,
                    ) {
                        reset = true;
                    }
                    ui.add_space(8.0);
                    if draw_btn(ui, p, &b_apply, BtnKind::Primary, can_apply) {
                        apply = true;
                    }
                });
        })(ui);

        if hint_clicked {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body: fakes_hint.clone(),
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }
        if !entries.is_empty() {
            self.fakes_discord = sel_d.clone();
            self.fakes_game = sel_g.clone();
            self.handle_fakes_action(undo, reset, apply, &sel_d, &sel_g);
        }
    }

    pub(super) fn overview(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let mut action: Option<Action> = None;

        let running_as_service = self.status.service == "running";
        let bypass_running = running_as_service || self.status.winws;
        let (bypass_txt, bypass_dot) = if running_as_service {
            (
                self.l(
                    "работает (служба «zapret»)",
                    "running (service «zapret»)",
                )
                .to_string(),
                p.success,
            )
        } else if self.status.winws {
            (
                self.l("работает (вручную)", "running (manually)").to_string(),
                p.success,
            )
        } else {
            (
                self.l("остановлен", "stopped").to_string(),
                p.text_secondary,
            )
        };
        let strategy_name = self
            .status
            .strategy
            .clone()
            .filter(|s| !s.trim().is_empty());
        let (strategy, strategy_color) = match strategy_name {
            Some(name) => {
                if bypass_running {
                    (
                        if ru {
                            format!("запущена: {name}")
                        } else {
                            format!("running: {name}")
                        },
                        None,
                    )
                } else {
                    (
                        if ru {
                            format!("последняя: {name}")
                        } else {
                            format!("last: {name}")
                        },
                        Some(p.text_secondary),
                    )
                }
            }
            None => {
                if bypass_running {
                    (
                        self.l("не определена", "unknown").to_string(),
                        Some(p.text_secondary),
                    )
                } else {
                    (
                        self.l("не выбрана", "not selected").to_string(),
                        Some(p.text_secondary),
                    )
                }
            }
        };
        let (process_txt, process_dot) = match &self.status.winws_exe {
            Some(name) => (name.clone(), p.success),
            None => (
                self.l("не найден", "not found").to_string(),
                p.text_secondary,
            ),
        };
        let service_txt = state_label(ru, &self.status.service);
        let service_dot = state_color(&p, &self.status.service);
        let hidden_driver_active = self.settings.hide_windivert
            && self.env.valid()
            && core::hide_state(&self.env) == core::HideState::Hidden;
        let driver_txt = driver_label(ru, &self.status.driver, hidden_driver_active);
        let driver_dot = state_color(&p, &self.status.driver);
        let (integrity_txt, integrity_dot, integrity_color) = if let Some(report) = &self.integrity {
            if report.has_issues() {
                (
                    if ru {
                        format!("отличия: {}", report.critical_count())
                    } else {
                        format!("differences: {}", report.critical_count())
                    },
                    p.error,
                    Some(p.error),
                )
            } else {
                (
                    self.l("без отличий", "no differences").to_string(),
                    p.success,
                    Some(p.text),
                )
            }
        } else if self.integrity_error {
            (
                self.l("ошибка проверки", "check failed").to_string(),
                p.warning,
                Some(p.warning),
            )
        } else if self.env.valid() {
            (
                self.l("не проверялась", "not checked").to_string(),
                p.text_secondary,
                Some(p.text),
            )
        } else {
            (
                self.l("файлы отсутствуют", "files are missing").to_string(),
                p.error,
                Some(p.error),
            )
        };
        let integrity_needs_attention = !self.env.valid()
            || self
                .integrity
                .as_ref()
                .map_or(false, |r| r.has_issues());
        let integrity_warn_text = if integrity_needs_attention {
            let mut parts: Vec<String> = Vec::new();
            if let Some(report) = &self.integrity {
                if !report.missing.is_empty() {
                    parts.push(if ru {
                        format!("Отсутствуют файлы: {}", report.missing.len())
                    } else {
                        format!("Missing files: {}", report.missing.len())
                    });
                }
                if !report.modified.is_empty() {
                    parts.push(if ru {
                        format!("Изменены файлы: {}", report.modified.len())
                    } else {
                        format!("Modified files: {}", report.modified.len())
                    });
                }
                if report.hide_mismatch {
                    parts.push(if ru {
                        "Скрытие WinDivert включено, но файлы не соответствуют скрытым"
                            .to_string()
                    } else {
                        "WinDivert hiding is enabled, but the files do not match the hidden set"
                            .to_string()
                    });
                }
            }
            if !self.env.valid() {
                parts.push(if ru {
                    "Обязательные файлы zapret не найдены".to_string()
                } else {
                    "Required zapret files were not found".to_string()
                });
            }
            format!("{}.", parts.join("; "))
        } else {
            String::new()
        };
        let game = if self.profile.game_filter == core::GameFilterKind::BinFlag {
            if self.status.game_mode != 0 {
                self.l("включён", "enabled").to_string()
            } else {
                self.l("выключен", "disabled").to_string()
            }
        } else {
            game_label(ru, self.status.game_mode)
        };
        let ipset_now = ipset_value_label(ru, &self.status.ipset);
        let youtube_now = youtube_ws_label(ru, &self.status.youtube_ws);
        let on_off = |b: bool| -> String {
            if b {
                self.l("включено", "enabled").to_string()
            } else {
                self.l("выключено", "disabled").to_string()
            }
        };
        let (check_now, auto_mode_on) = match self.settings.update_mode.as_str() {
            "auto" => (self.l("включена", "enabled").to_string(), true),
            "notify" => (
                self.l("уведомляет", "notifies").to_string(),
                false,
            ),
            _ => (self.l("выключена", "disabled").to_string(), false),
        };
        let auto_update_now = on_off(auto_mode_on);
        let auto_select_now = if !self.profile.has_tests {
            self.l("недоступен", "unavailable").to_string()
        } else if self.settings.auto_select {
            self.l("включён", "enabled").to_string()
        } else {
            self.l("выключен", "disabled").to_string()
        };

        let t_status = self.lv("Статус", "Status");
        let t_settings = self.lv("Текущие настройки", "Current settings");
        let t_quick = self.lv("Основные действия", "Main actions");
        let t_filters = self.lv("Настройки фильтров", "Filter settings");
        let l_bypass = self.lv("Обход", "Bypass");
        let l_strategy = self.lv("Стратегия", "Strategy");
        let l_process = self.lv("Процесс обхода", "Bypass process");
        let l_service = self.lv("Служба «zapret»", "Service «zapret»");
        let l_driver = self.lv("Драйвер «WinDivert»", "Driver «WinDivert»");
        let l_integrity = self.lv("Целостность", "Integrity");
        let l_watchdog = self.lv("Сторож соединения", "Connection watchdog");
        self.sync_watchdog_history();
        let (wd_txt, wd_dot) = self.watchdog_status_short(core::unix_now(), &p);
        let l_game = self.lv("Игровой фильтр", "Game Filter");
        let l_ipset = self.lv("Фильтр IPSet", "IPSet Filter");
        let l_youtube = self.lv("YouTube WS", "YouTube WS");
        let l_update_check = self.lv("Проверка обновлений", "Update check");
        let l_auto_update = self.lv("Автообновление", "Auto-update");
        let l_auto_select = self.lv("Автоподбор стратегий", "Strategy auto-selection");
        let l_network = self.lv("Сеть", "Network");
        let net_summary = self.net_overview_text();
        let b_view = self.lv("Просмотр стратегий", "View strategies");
        let b_stop_bypass = self.lv("Остановить обход", "Stop bypass");
        let b_diag = self.lv("Диагностика", "Diagnostics");
        let b_check_short = self.lv("Проверить", "Check");
        let b_check_files = self.lv("Проверить файлы", "Check files");
        let b_reinstall = self.lv("Переустановить zapret", "Reinstall zapret");
        let b_restore_backup = self.lv("Восстановить", "Restore");
        let t_integrity_warn = self.lv("Целостность файлов", "File integrity");
        let b_ipset = self.lv("Обновить список IPSet", "Update IPSet list");
        let b_hosts = self.lv("Обновить hosts", "Update hosts file");
        let game_desc = match self.profile.game_filter {
            core::GameFilterKind::BinFlag => self.lv(
                "Обход для игр и приложений с портами выше 1023. Запущенный обход перезапустится автоматически.",
                "Bypass for games and apps using ports above 1023. The running bypass restarts automatically.",
            ),
            core::GameFilterKind::SingleLine => self.lv(
                "Обход для игр и приложений с TCP/UDP портами выше 1023. Запущенный обход перезапустится автоматически.",
                "Bypass for games and apps using TCP/UDP ports above 1023. The running bypass restarts automatically.",
            ),
            core::GameFilterKind::KeyValue => self.lv(
                "Обход для игр и приложений с TCP/UDP портами выше 1023. Запущенный обход перезапустится автоматически.",
                "Bypass for games and apps using TCP/UDP ports above 1023. The running bypass restarts automatically.",
            ),
        };
        let game_hint = match self.profile.game_filter {
            core::GameFilterKind::BinFlag => self.lv(
                "Включает обход для игр и других приложений, использующих порты выше 1023. В этой версии zapret игровой фильтр работает как общий переключатель без выбора TCP/UDP и диапазона портов. После смены режима запущенный обход перезапустится автоматически.",
                "Enables bypass for games and other apps that use ports above 1023. In this zapret version the game filter is a single switch without TCP/UDP selection or port ranges. After a mode change the running bypass restarts automatically.",
            ),
            core::GameFilterKind::SingleLine => self.lv(
                "Включает обход для игр и других приложений, использующих TCP/UDP порты выше 1023. В этой версии zapret доступны режимы «Выключен», «TCP + UDP», «TCP» и «UDP» с фиксированным диапазоном портов 1024–65535. После смены режима запущенный обход перезапустится автоматически.",
                "Enables bypass for games and other apps that use TCP/UDP ports above 1023. This zapret version offers Disabled, TCP + UDP, TCP and UDP with the fixed port range 1024–65535. After a mode change the running bypass restarts automatically.",
            ),
            core::GameFilterKind::KeyValue => self.lv(
                "Включает обход для игр и других приложений, использующих TCP/UDP порты выше 1023. После смены режима запущенный обход перезапустится автоматически.",
                "Enables bypass for games and other apps that use TCP/UDP ports above 1023. After a mode change the running bypass restarts automatically.",
            ),
        };
        let game_mode_note = match self.profile.game_filter {
            core::GameFilterKind::BinFlag => Some(self.lv(
                "Доступно только включение и выключение игрового фильтра.",
                "Only turning the game filter on and off is available.",
            )),
            core::GameFilterKind::SingleLine => Some(self.lv(
                "Диапазон портов фиксированный: 1024–65535.",
                "The port range is fixed: 1024–65535.",
            )),
            core::GameFilterKind::KeyValue => None,
        };
        let ipset_desc = self.lv(
            "Режим обхода сервисов из ipset-all.txt.",
            "Bypass mode for services from ipset-all.txt.",
        );
        let ipset_hint = if self.profile.ipset == core::IpSetKind::LegacyTwoState {
            self.lv(
                "Определяет, какие IP-адреса из ipset-all.txt попадают под обход: none (Выключен) — никакие, loaded (По списку) — только из списка. Если выбран режим none (Выключен), список ipset-all.txt не используется. Запущенный обход перезапустится автоматически.",
                "Controls which IP addresses from ipset-all.txt are affected by the bypass: none (Disabled) — no addresses, loaded (From list) — only addresses from the list. With none (Disabled), the ipset-all.txt list is not used. The running bypass restarts automatically.",
            )
        } else {
            self.lv(
                "Определяет, какие IP-адреса из ipset-all.txt попадают под обход: none (Выключен) — никакие, loaded (По списку) — только из списка, any (Все адреса) — все адреса. Если выбран режим, отличный от loaded (По списку), список ipset-all.txt не используется. Запущенный обход перезапустится автоматически.",
                "Controls which IP addresses from ipset-all.txt are affected by the bypass: none (Disabled) — no addresses, loaded (From list) — only addresses from the list, any (All addresses) — all addresses. With any mode other than loaded (From list), the ipset-all.txt list is not used. The running bypass restarts automatically.",
            )
        };
        let youtube_desc = self.lv(
            "Обход блокировки WebSocket на YouTube (googlevideo.com). Запущенный обход перезапустится автоматически.",
            "Bypass for YouTube WebSocket (googlevideo.com). The running bypass restarts automatically.",
        );
        let youtube_hint = self.lv(
            "Режим обхода WebSocket YouTube: WS Fake (ws-fake) — подмена первого пакета, WS Disorder (ws-disorder) — перемешивание пакетов, WS Disorder 2 (ws-disorder2) — усиленное перемешивание. «Выключен» (disabled) отключает обход WebSocket. Запущенный обход перезапустится автоматически.",
            "YouTube WebSocket bypass mode: WS Fake (ws-fake) — fake first packet, WS Disorder (ws-disorder) — packet disorder, WS Disorder 2 (ws-disorder2) — stronger disorder. “Disabled” turns the WebSocket bypass off. The running bypass restarts automatically.",
        );
        let mut driver_hint = self.lv(
            "WinDivert — это драйвер, который перехватывает сетевой трафик, чтобы обходить блокировки. Он обязателен для работы zapret. Если антивирус ругается на него — это ложное срабатывание, можно не обращать внимания.",
            "WinDivert is the driver that intercepts and filters network traffic to bypass blocks. It is required for zapret to work. If your antivirus flags it, that is a false positive and can be ignored.",
        );
        if hidden_driver_active {
            driver_hint.push_str("\n\n");
            driver_hint.push_str(&self.lv(
                "Скрытие WinDivert включено: используется скрытая пара WinDivert.dll и Monkey64.sys.",
                "WinDivert hiding is enabled: the hidden WinDivert.dll and Monkey64.sys pair is used.",
            ));
        }
        let g_off = self.lv("Выключен", "Disabled");
        let g_on = self.lv("Включён", "Enabled");
        let g_tcp = "TCP".to_string();
        let g_udp = "UDP".to_string();
        let g_all = "TCP + UDP".to_string();
        let b_ports = self.lv("Применить порты", "Apply ports");
        let ph_min = self.lv("мин 1024", "min 1024");
        let ph_max = self.lv("макс 65535", "max 65535");
        let ipset_none = ipset_label(ru, "none");
        let ipset_loaded = ipset_label(ru, "loaded");
        let ipset_any = ipset_label(ru, "any");
        let yt_off = g_off.clone();
        let yt_fake = youtube_ws_label(ru, "ws-fake");
        let yt_disorder = youtube_ws_label(ru, "ws-disorder");
        let yt_disorder2 = youtube_ws_label(ru, "ws-disorder2");

        let busy = self.busy;
        let mut game_mode = self.game_mode;
        let mut ipset = self.ipset_mode.clone();
        let mut youtube_ws = self.youtube_ws.clone();
        let mut apply_ports = false;
        let mut hint_popup: Option<String> = None;

        self.nav_anchors.clear();
        self.nav_anchor(ui, "overview_status");

        let status_label_col = kv_column_width(
            ui,
            &p,
            &[
                (l_bypass.as_str(), None),
                (l_strategy.as_str(), None),
                (l_process.as_str(), None),
                (l_service.as_str(), None),
                (l_driver.as_str(), Some(driver_hint.as_str())),
                (l_integrity.as_str(), None),
                (l_watchdog.as_str(), None),
            ],
        );
        let has_youtube_ws = self.profile.has_youtube_ws;
        let mut settings_labels: Vec<(&str, Option<&str>)> = vec![
            (l_game.as_str(), None),
            (l_ipset.as_str(), None),
            (l_auto_select.as_str(), None),
            (l_update_check.as_str(), None),
            (l_auto_update.as_str(), None),
        ];
        if has_youtube_ws {
            settings_labels.push((l_youtube.as_str(), None));
        }
        let settings_label_col = kv_column_width(ui, &p, &settings_labels);
        let mut draw_status = |ui: &mut egui::Ui| -> f32 {
            let (_r, status_h) = draw_card_tall(ui, &p, 0.0, |ui| {
                draw_card_title(ui, &p, &t_status);
                draw_kv_col(
                    ui,
                    &p,
                    &l_bypass,
                    &bypass_txt,
                    status_label_col,
                    true,
                    Some(bypass_dot),
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_strategy,
                    &strategy,
                    status_label_col,
                    true,
                    None,
                    strategy_color,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_process,
                    &process_txt,
                    status_label_col,
                    true,
                    Some(process_dot),
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_service,
                    &service_txt,
                    status_label_col,
                    true,
                    Some(service_dot),
                    None,
                    None,
                );
                ui.add_space(6.0);
                if draw_kv_col(
                    ui,
                    &p,
                    &l_driver,
                    &driver_txt,
                    status_label_col,
                    true,
                    Some(driver_dot),
                    None,
                    Some(&driver_hint),
                ) {
                    hint_popup = Some(driver_hint.clone());
                }
                ui.add_space(6.0);
                if draw_kv_action_col(
                    ui,
                    &p,
                    &l_integrity,
                    &integrity_txt,
                    status_label_col,
                    true,
                    Some(integrity_dot),
                    integrity_color,
                    &b_check_short,
                ) {
                    action = Some(Action::FileCheck);
                }
                ui.add_space(6.0);
                let _ = draw_kv_col(
                    ui,
                    &p,
                    &l_watchdog,
                    &wd_txt,
                    status_label_col,
                    true,
                    Some(wd_dot),
                    None,
                    None,
                );
            });
            status_h
        };
        let draw_settings = |ui: &mut egui::Ui, height: f32| {
            draw_card_tall(ui, &p, height, |ui| {
                draw_card_title(ui, &p, &t_settings);
                draw_kv_col(
                    ui,
                    &p,
                    &l_network,
                    &net_summary,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_game,
                    &game,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_ipset,
                    &ipset_now,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                if has_youtube_ws {
                    draw_kv_col(
                        ui,
                        &p,
                        &l_youtube,
                        &youtube_now,
                        settings_label_col,
                        false,
                        None,
                        None,
                        None,
                    );
                    ui.add_space(6.0);
                }
                draw_kv_col(
                    ui,
                    &p,
                    &l_auto_select,
                    &auto_select_now,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_update_check,
                    &check_now,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &l_auto_update,
                    &auto_update_now,
                    settings_label_col,
                    false,
                    None,
                    None,
                    None,
                );
            });
        };
        if ui.available_width() >= 760.0 {
            ui.columns(2, |cols| {
                let status_h = draw_status(&mut cols[0]);
                draw_settings(&mut cols[1], status_h);
            });
        } else {
            draw_status(ui);
            ui.add_space(12.0);
            draw_settings(ui, 0.0);
        }

        if integrity_needs_attention {
            ui.add_space(12.0);
            egui::Frame::none()
                .fill(p.surface)
                .stroke(Stroke::new(1.2_f32, p.warning))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::same(16.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(t_integrity_warn.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(p.warning),
                    );
                    ui.add_space(6.0);
                    draw_muted(ui, &p, &integrity_warn_text);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if draw_btn(ui, &p, &b_check_files, BtnKind::Normal, !busy) {
                            action = Some(Action::FileCheck);
                        }
                        ui.add_space(8.0);
                        if draw_btn(
                            ui,
                            &p,
                            &b_reinstall,
                            BtnKind::Danger,
                            !busy && self.env.base.is_dir(),
                        ) {
                            action = Some(Action::ReinstallZapret);
                        }
                        if !core::list_backups(&self.env).is_empty() {
                            ui.add_space(8.0);
                            if draw_btn(ui, &p, &b_restore_backup, BtnKind::Normal, !busy) {
                                action = Some(Action::RestoreBackup);
                            }
                        }
                    });
                });
        }

        self.nav_anchor(ui, "overview_actions");
        ui.add_space(12.0);
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &t_quick);
            let w = ((ui.available_width() - 16.0) / 3.0).max(80.0);
            ui.horizontal(|ui| {
                if draw_btn_w(ui, &p, &b_view, BtnKind::Primary, w, true) {
                    action = Some(Action::Navigate(Tab::Strategies));
                }
                ui.add_space(8.0);
                if draw_btn_w(ui, &p, &b_stop_bypass, BtnKind::Danger, w, !busy
                    && (self.status.winws || self.status.service == "running"))
                {
                    action = Some(Action::StopBypass);
                }
                ui.add_space(8.0);
                if draw_btn_w(ui, &p, &b_diag, BtnKind::Normal, w, !busy) {
                    action = Some(Action::Diagnostics);
                }
            });
            draw_separator(ui, &p, 12.0, 12.0);
            if self.profile.has_hosts_update {
                let w2 = ((ui.available_width() - 8.0) / 2.0).max(120.0);
                ui.horizontal(|ui| {
                    if draw_btn_w(ui, &p, &b_ipset, BtnKind::Normal, w2, !busy) {
                        action = Some(Action::UpdateIpset);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(ui, &p, &b_hosts, BtnKind::Normal, w2, !busy) {
                        action = Some(Action::UpdateHosts);
                    }
                });
            } else if draw_btn_w(ui, &p, &b_ipset, BtnKind::Normal, ui.available_width(), !busy)
            {
                action = Some(Action::UpdateIpset);
            }
            ui.add_space(10.0);
            // The IPSet list is only used in "loaded" mode; in any other mode
            // its freshness is irrelevant, so show a dash instead.
            let ipset_used = self.status.ipset == "loaded";
            let ipset_status_txt = if ipset_used {
                self.list_status_text(self.ipset_list)
            } else {
                "—".to_string()
            };
            let ipset_status_color = if ipset_used {
                self.list_status_color(&p, self.ipset_list)
            } else {
                p.text_secondary
            };
            let avail = ui.available_width();
            if self.profile.has_hosts_update {
                let hosts_status_txt = self.list_status_text(self.hosts_list);
                let hosts_status_color = self.list_status_color(&p, self.hosts_list);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        let gal1 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                "IPSet:".to_owned(),
                                font_reg(TEXT_BODY),
                                p.text_secondary,
                            )
                        });
                        let gal2 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                ipset_status_txt.clone(),
                                font_semi(TEXT_BODY),
                                ipset_status_color,
                            )
                        });
                        let gal3 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                "Hosts:".to_owned(),
                                font_reg(TEXT_BODY),
                                p.text_secondary,
                            )
                        });
                        let gal4 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                hosts_status_txt.clone(),
                                font_semi(TEXT_BODY),
                                hosts_status_color,
                            )
                        });
                        let total = gal1.size().x
                            + 8.0
                            + gal2.size().x
                            + 24.0
                            + gal3.size().x
                            + 8.0
                            + gal4.size().x;
                        ui.add_space(((avail - total) * 0.5).max(0.0));
                        ui.label(RichText::new("IPSet:").size(TEXT_BODY).color(p.text_secondary));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(ipset_status_txt.clone())
                                .font(font_semi(TEXT_BODY))
                                .color(ipset_status_color),
                        );
                        ui.add_space(24.0);
                        ui.label(RichText::new("Hosts:").size(TEXT_BODY).color(p.text_secondary));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(hosts_status_txt.clone())
                                .font(font_semi(TEXT_BODY))
                                .color(hosts_status_color),
                        );
                    });
                });
            } else {
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        let gal1 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                "IPSet:".to_owned(),
                                font_reg(TEXT_BODY),
                                p.text_secondary,
                            )
                        });
                        let gal2 = ui.fonts(|f| {
                            f.layout_no_wrap(
                                ipset_status_txt.clone(),
                                font_semi(TEXT_BODY),
                                ipset_status_color,
                            )
                        });
                        let total = gal1.size().x + 8.0 + gal2.size().x;
                        ui.add_space(((avail - total) * 0.5).max(0.0));
                        ui.label(RichText::new("IPSet:").size(TEXT_BODY).color(p.text_secondary));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(ipset_status_txt.clone())
                                .font(font_semi(TEXT_BODY))
                                .color(ipset_status_color),
                        );
                    });
                });
            }
        });

        self.nav_anchor(ui, "overview_filters");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_filters);
        draw_card(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(l_game.as_str()).font(font_semi(TEXT_CARD)).color(p.text));
                ui.add_space(6.0);
                if draw_hint(ui, &p, &game_hint) {
                    hint_popup = Some(game_hint.clone());
                }
            });
            ui.add_space(10.0);
            draw_muted(ui, &p, &game_desc);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if self.profile.game_filter == core::GameFilterKind::BinFlag {
                    if draw_radio(ui, &p, game_mode == 0, &g_off) {
                        game_mode = 0;
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, game_mode != 0, &g_on) {
                        game_mode = 3;
                    }
                } else {
                    if draw_radio(ui, &p, game_mode == 0, &g_off) {
                        game_mode = 0;
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, game_mode == 1, &g_tcp) {
                        game_mode = 1;
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, game_mode == 2, &g_udp) {
                        game_mode = 2;
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, game_mode == 3, &g_all) {
                        game_mode = 3;
                    }
                }
            });
            if let Some(note) = &game_mode_note {
                ui.add_space(8.0);
                draw_muted(ui, &p, note);
            }
            if self.profile.game_filter == core::GameFilterKind::KeyValue {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    // Two fixed-layout rows: the labels get the same width, so the
                    // min/max fields and the dash line up in both rows exactly.
                    let left = ui.allocate_ui_with_layout(
                        egui::vec2(334.0, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            centered_row(ui, 34.0, |ui| {
                                port_label(ui, &p, "TCP");
                                draw_input(ui, &p, &mut self.gf_tcp_min, 88.0, &ph_min);
                                ui.add_space(8.0);
                                port_dash(ui, &p);
                                ui.add_space(8.0);
                                draw_input(ui, &p, &mut self.gf_tcp_max, 88.0, &ph_max);
                            });
                            ui.add_space(6.0);
                            centered_row(ui, 34.0, |ui| {
                                port_label(ui, &p, "UDP");
                                draw_input(ui, &p, &mut self.gf_udp_min, 88.0, &ph_min);
                                ui.add_space(8.0);
                                port_dash(ui, &p);
                                ui.add_space(8.0);
                                draw_input(ui, &p, &mut self.gf_udp_max, 88.0, &ph_max);
                            });
                        },
                    );
                    ui.add_space(16.0);
                    // The button is centred against both port rows (like the WPF
                    // button that spans the two grid rows).
                    let h = left.response.rect.height();
                    ui.allocate_ui_with_layout(
                        egui::vec2(150.0, h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            if draw_btn(ui, &p, &b_ports, BtnKind::Normal, !busy) {
                                apply_ports = true;
                            }
                        },
                    );
                });
            }

            draw_separator(ui, &p, 16.0, 16.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new(l_ipset.as_str()).font(font_semi(TEXT_CARD)).color(p.text));
                ui.add_space(6.0);
                if draw_hint(ui, &p, &ipset_hint) {
                    hint_popup = Some(ipset_hint.clone());
                }
            });
            ui.add_space(10.0);
            draw_muted(ui, &p, &ipset_desc);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if draw_radio(ui, &p, ipset == "none", &ipset_none) {
                    ipset = "none".into();
                }
                ui.add_space(16.0);
                if draw_radio(ui, &p, ipset == "loaded", &ipset_loaded) {
                    ipset = "loaded".into();
                }
                if self.profile.ipset == core::IpSetKind::Modern {
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, ipset == "any", &ipset_any) {
                        ipset = "any".into();
                    }
                }
            });

            if self.profile.has_youtube_ws {
                draw_separator(ui, &p, 16.0, 16.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new(l_youtube.as_str()).font(font_semi(TEXT_CARD)).color(p.text));
                    ui.add_space(6.0);
                    if draw_hint(ui, &p, &youtube_hint) {
                        hint_popup = Some(youtube_hint.clone());
                    }
                });
                ui.add_space(10.0);
                draw_muted(ui, &p, &youtube_desc);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if draw_radio(ui, &p, youtube_ws == "disabled", &yt_off) {
                        youtube_ws = "disabled".into();
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, youtube_ws == "ws-fake", &yt_fake) {
                        youtube_ws = "ws-fake".into();
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, youtube_ws == "ws-disorder", &yt_disorder) {
                        youtube_ws = "ws-disorder".into();
                    }
                    ui.add_space(16.0);
                    if draw_radio(ui, &p, youtube_ws == "ws-disorder2", &yt_disorder2) {
                        youtube_ws = "ws-disorder2".into();
                    }
                });
            }

            if self.profile.has_active_fakes {
                draw_separator(ui, &p, 16.0, 16.0);
                self.active_fakes_section(ui, &p);
            }
        });

        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }

        let mut filter_changed = false;
        // Port ranges before this frame's changes, used in the notification.
        let old_gf_tcp = self.gf_tcp.clone();
        let old_gf_udp = self.gf_udp.clone();

        if game_mode != self.game_mode {
            let old_mode = self.game_mode;
            // Like the WPF app: changing the mode applies the ranges currently
            // typed in the port fields (falling back to the saved ones when a
            // field is not a valid range yet). 1.8/1.9/1.10 have a fixed range.
            if self.profile.game_filter == core::GameFilterKind::KeyValue {
                if let (Some(tcp), Some(udp)) = (
                    port_range(&self.gf_tcp_min, &self.gf_tcp_max),
                    port_range(&self.gf_udp_min, &self.gf_udp_max),
                ) {
                    self.gf_tcp = tcp;
                    self.gf_udp = udp;
                    self.settings.gf_tcp = self.gf_tcp.clone();
                    self.settings.gf_udp = self.gf_udp.clone();
                }
            }
            self.game_mode = game_mode;
            self.settings.game_mode = game_mode;
            core::set_game_filter(&self.env, game_mode, &self.gf_tcp, &self.gf_udp);
            self.save_settings();
            self.status = core::read_status(&self.env);
            let old_label = if self.profile.game_filter == core::GameFilterKind::BinFlag {
                if old_mode != 0 {
                    self.lv("включён", "enabled")
                } else {
                    self.lv("выключен", "disabled")
                }
            } else {
                game_label(ru, old_mode)
            };
            let new_label = if self.profile.game_filter == core::GameFilterKind::BinFlag {
                if game_mode != 0 {
                    self.lv("включён", "enabled")
                } else {
                    self.lv("выключен", "disabled")
                }
            } else {
                game_label(ru, game_mode)
            };
            self.notify(
                NoticeKind::Success,
                format!(
                    "{}: {} → {}",
                    self.l("Игровой фильтр", "Game filter"),
                    old_label,
                    new_label
                ),
            );
            filter_changed = true;
        }
        if ipset != self.ipset_mode {
            let old_ipset = self.ipset_mode.clone();
            // loaded -> any would overwrite the loaded list without keeping a
            // backup. Pass through "none" first (which backs the list up), then
            // switch to "any" — invisibly for the user.
            if self.profile.ipset == core::IpSetKind::Modern
                && self.ipset_mode == "loaded"
                && ipset == "any"
            {
                core::set_ipsets(&self.env, "none");
            }
            self.ipset_mode = ipset.clone();
            let applied = core::set_ipsets(&self.env, &ipset);
            self.save_settings();
            self.status = core::read_status(&self.env);
            if ipset == "loaded" {
                // The list is used again: re-check its freshness right away
                // instead of waiting for the hourly scheduler tick.
                self.ipset_list = core::ListStatus::Checking;
                *core::lock(&self.shared.next_lists) = Instant::now();
            }
            if !applied && ipset == "loaded" {
                // Nothing to restore: there is no ipset-all.txt.backup. The
                // official service.bat asks to update the list first; offer
                // that here instead of silently staying in the old mode.
                self.ipset_mode = self.status.ipset.clone();
                self.save_settings();
                self.modal = Some(Modal {
                    title: self.lv("Режим «По списку» (loaded)", "From-list mode (loaded)"),
                    body: self.lv(
                        "Нет сохранённого списка IPSet, который можно загрузить. Скачать актуальный список IPSet и включить режим «По списку» (loaded)?",
                        "There is no saved IPSet list to load. Download the current IPSet list and enable from-list mode (loaded)?",
                    ),
                    cmds: vec![
                        (
                            self.lv("Скачать и включить", "Download and enable"),
                            ModalCmd::DownloadIpset,
                        ),
                        (self.lv("Отмена", "Cancel"), ModalCmd::Close),
                    ],
                });
            } else {
                self.notify(
                    NoticeKind::Success,
                    format!(
                        "{}: {} → {}",
                        self.l("Фильтр IPSet", "IPSet filter"),
                        ipset_value_label(ru, &old_ipset),
                        ipset_value_label(ru, &ipset)
                    ),
                );
                filter_changed = true;
            }
        }
        if self.profile.has_youtube_ws && youtube_ws != self.youtube_ws {
            let old_ws = self.youtube_ws.clone();
            self.youtube_ws = youtube_ws.clone();
            core::set_youtube_ws(&self.env, &youtube_ws);
            self.status = core::read_status(&self.env);
            self.notify(
                NoticeKind::Success,
                format!(
                    "YouTube WS: {} → {}",
                    youtube_ws_label(ru, &old_ws),
                    youtube_ws_label(ru, &youtube_ws)
                ),
            );
            filter_changed = true;
        }
        if apply_ports && self.profile.game_filter == core::GameFilterKind::KeyValue {
            let tcp = port_range(&self.gf_tcp_min, &self.gf_tcp_max);
            let udp = port_range(&self.gf_udp_min, &self.gf_udp_max);
            match (tcp, udp) {
                (Some(tcp), Some(udp)) => {
                    let (tmin, tmax) = split_range(&tcp);
                    let (umin, umax) = split_range(&udp);
                    self.gf_tcp_min = tmin;
                    self.gf_tcp_max = tmax;
                    self.gf_udp_min = umin;
                    self.gf_udp_max = umax;
                    self.gf_tcp = tcp.clone();
                    self.gf_udp = udp.clone();
                    self.settings.gf_tcp = tcp.clone();
                    self.settings.gf_udp = udp.clone();
                    core::set_game_filter(&self.env, self.game_mode, &self.gf_tcp, &self.gf_udp);
                    self.save_settings();
                    self.status = core::read_status(&self.env);
                    self.notify(
                        NoticeKind::Success,
                        format!(
                            "{} TCP {old_gf_tcp} → {tcp}, UDP {old_gf_udp} → {udp}",
                            self.l("Порты:", "Ports:")
                        ),
                    );
                    filter_changed = true;
                }
                _ => {
                    // No modal: the validation result is a notification.
                    self.notify(
                        NoticeKind::Error,
                        self.lv(
                            "Некорректный диапазон портов. Минимум не ниже 1024, максимум не выше 65535, минимум меньше максимума.",
                            "Invalid port range. Min must be at least 1024, max at most 65535, and min less than max.",
                        ),
                    );
                }
            }
        }

        if filter_changed {
            self.restart_after_filter_change();
        }

        if let Some(a) = action {
            self.apply_action(a);
        }
    }

}
