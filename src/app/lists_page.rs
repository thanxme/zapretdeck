//! Lists page: user domain/IP lists editor, unsaved-edit guards and saving.
use super::*;
use crate::lists;
use eframe::egui;
use egui::{RichText, Rounding, Stroke};

impl App {
    pub(super) fn has_unsaved_lists(&self) -> bool {
        self.list_edits.iter().any(|s| s.is_dirty())
    }

    /// Drops unsaved local list edits in favour of the last loaded/saved text.
    pub(super) fn discard_list_edits(&mut self) {
        for st in &mut self.list_edits {
            st.text = st.saved_text.clone();
            st.conflict = false;
            if !st.read_failed {
                st.error = None;
            }
        }
    }

    pub(super) fn open_leave_lists_confirm(&mut self, target: Tab) {
        self.modal_check = None;
        self.modal_check_warn = false;
        self.modal = Some(Modal {
            title: self
                .lv("Несохранённые изменения", "Unsaved changes")
                .to_string(),
            body: self
                .lv(
                    "В списках есть несохранённые изменения. Если покинуть раздел, они будут потеряны.",
                    "There are unsaved list changes. If you leave the tab, they will be lost.",
                )
                .to_string(),
            cmds: vec![
                (
                    self.lv("Покинуть без сохранения", "Leave without saving")
                        .to_string(),
                    ModalCmd::LeaveLists(target),
                ),
                (self.lv("Остаться", "Stay").to_string(), ModalCmd::Close),
            ],
        });
    }

    pub(super) fn open_exit_discard_confirm(&mut self) {
        self.modal_check = None;
        self.modal_check_warn = false;
        self.modal = Some(Modal {
            title: self
                .lv("Несохранённые изменения", "Unsaved changes")
                .to_string(),
            body: self
                .lv(
                    "В списках есть несохранённые изменения. Если закрыть приложение, они будут потеряны.",
                    "There are unsaved list changes. If you close the app, they will be lost.",
                )
                .to_string(),
            cmds: vec![
                (
                    self.lv("Закрыть без сохранения", "Close without saving")
                        .to_string(),
                    ModalCmd::ExitDiscardLists,
                ),
                (self.lv("Остаться", "Stay").to_string(), ModalCmd::Close),
            ],
        });
    }

    pub(super) fn open_revert_list_confirm(&mut self, idx: usize) {
        let Some(st) = self.list_edits.get(idx) else {
            return;
        };
        if !st.is_dirty() {
            self.reload_list_from_disk(idx);
            return;
        }
        let name = st.kind.file_name();
        let ru = self.settings.lang == "ru";
        self.modal_check = None;
        self.modal_check_warn = false;
        self.modal = Some(Modal {
            title: self
                .lv("Отменить правки?", "Discard changes?")
                .to_string(),
            body: if ru {
                format!("Несохранённые изменения в {name} будут потеряны. Вернуть версию файла с диска?")
            } else {
                format!("Unsaved changes in {name} will be lost. Load the file version from disk?")
            },
            cmds: vec![
                (
                    self.lv("Отменить правки", "Discard changes").to_string(),
                    ModalCmd::DiscardListEdits(idx),
                ),
                (self.lv("Остаться", "Stay").to_string(), ModalCmd::Close),
            ],
        });
    }

    pub(super) fn navigate_to_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            return;
        }
        if self.tab == Tab::Lists && self.has_unsaved_lists() {
            self.open_leave_lists_confirm(tab);
        } else {
            self.tab = tab;
        }
    }

    /// Polls the three user list files while the Lists tab is visible. Clean
    /// editors reload automatically; dirty editors show a conflict banner
    /// instead of silently overwriting either side.
    pub(super) fn poll_list_files(&mut self) {
        if !self.env.base.is_dir() {
            return;
        }
        let dir = self.env.lists();
        let mut reloaded: Vec<&'static str> = Vec::new();
        for st in &mut self.list_edits {
            let path = lists::file_path(&dir, st.kind);
            let sig = lists::disk_fingerprint(&path);
            if sig == st.disk_sig {
                continue;
            }
            if st.is_dirty() {
                st.conflict = true;
                continue;
            }
            match lists::read_for_edit(&path) {
                Ok(Some(text)) => {
                    let changed = !st.existed || text != st.saved_text;
                    st.text = text.clone();
                    st.saved_text = text;
                    st.existed = true;
                    st.disk_sig = sig;
                    st.conflict = false;
                    st.read_failed = false;
                    st.error = None;
                    if changed {
                        reloaded.push(st.kind.file_name());
                    }
                }
                Ok(None) => {
                    let changed = st.existed;
                    st.text.clear();
                    st.saved_text.clear();
                    st.existed = false;
                    st.disk_sig = sig;
                    st.conflict = false;
                    st.read_failed = false;
                    st.error = None;
                    if changed {
                        reloaded.push(st.kind.file_name());
                    }
                }
                Err(e) => {
                    st.disk_sig = sig;
                    st.read_failed = true;
                    st.conflict = false;
                    st.error = Some(e);
                }
            }
        }
        if !reloaded.is_empty() {
            let names = reloaded.join(", ");
            let text = if self.settings.lang == "ru" {
                format!("Файлы списков изменены вне приложения и перезагружены: {names}.")
            } else {
                format!("List files changed outside the app and were reloaded: {names}.")
            };
            self.notify(NoticeKind::Info, text);
        }
    }

    pub(super) fn reload_list_from_disk(&mut self, idx: usize) {
        let Some(st) = self.list_edits.get(idx) else {
            return;
        };
        let kind = st.kind;
        let path = lists::file_path(&self.env.lists(), kind);
        let sig = lists::disk_fingerprint(&path);
        let read = lists::read_for_edit(&path);
        let Some(st) = self.list_edits.get_mut(idx) else {
            return;
        };
        match read {
            Ok(Some(text)) => {
                st.text = text.clone();
                st.saved_text = text;
                st.existed = true;
                st.disk_sig = sig;
                st.conflict = false;
                st.read_failed = false;
                st.error = None;
            }
            Ok(None) => {
                st.text.clear();
                st.saved_text.clear();
                st.existed = false;
                st.disk_sig = sig;
                st.conflict = false;
                st.read_failed = false;
                st.error = None;
            }
            Err(e) => {
                st.disk_sig = sig;
                st.read_failed = true;
                st.conflict = false;
                st.error = Some(e);
            }
        }
    }

    /// Resolves a conflict in favour of the local text; the next save may
    /// overwrite the version currently on disk.
    pub(super) fn keep_local_list_changes(&mut self, idx: usize) {
        let Some(st) = self.list_edits.get(idx) else {
            return;
        };
        if !st.is_dirty() {
            // Nothing local left to keep (the user reverted the text): show
            // the version currently on disk instead of an outdated baseline.
            self.reload_list_from_disk(idx);
            return;
        }
        let path = lists::file_path(&self.env.lists(), st.kind);
        let sig = lists::disk_fingerprint(&path);
        if let Some(st) = self.list_edits.get_mut(idx) {
            st.disk_sig = sig;
            st.conflict = false;
            st.read_failed = false;
            st.error = None;
        }
    }

    pub(super) fn save_list_at(&mut self, idx: usize, quiet: bool) -> bool {
        if self.busy || self.update_prepping || self.shared.testing.load(Ordering::SeqCst) {
            return false;
        }
        let ru = self.settings.lang == "ru";
        if !self.env.base.is_dir() {
            if !quiet {
                self.notify(
                    NoticeKind::Error,
                    self.lv(
                        "Папка zapret не найдена — сохранить списки нельзя.",
                        "The zapret folder was not found — the lists cannot be saved.",
                    )
                    .to_string(),
                );
            }
            return false;
        }
        let Some(st) = self.list_edits.get(idx) else {
            return false;
        };
        let kind = st.kind;
        let text = st.text.clone();
        let dirty = st.is_dirty();
        let conflict = st.conflict;
        let read_failed = st.read_failed;
        let disk_sig = st.disk_sig;
        if !dirty || conflict || read_failed {
            return false;
        }
        let validation = lists::validate(kind, &text);
        if !validation.can_save() {
            return false;
        }
        let dir = self.env.lists();
        let path = lists::file_path(&dir, kind);
        let current_sig = lists::disk_fingerprint(&path);
        if current_sig != disk_sig {
            if let Some(st) = self.list_edits.get_mut(idx) {
                st.conflict = true;
            }
            if !quiet {
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Файл списка изменён вне приложения. Загрузите его с диска или оставьте свои изменения.",
                        "The list file was changed outside the app. Load it from disk or keep your changes.",
                    )
                    .to_string(),
                );
            }
            return false;
        }
        let backup_root = lists::backup_root();
        match lists::save(&dir, kind, &text, &backup_root) {
            Ok(outcome) => {
                if let Some(st) = self.list_edits.get_mut(idx) {
                    st.text = outcome.editor_text.clone();
                    st.saved_text = outcome.editor_text;
                    st.existed = true;
                    st.disk_sig = outcome.fingerprint;
                    st.conflict = false;
                    st.read_failed = false;
                    st.error = None;
                    st.restart_pending = true;
                }
                self.lists_restart_needed = true;
                let backup_note = outcome
                    .backup
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "-".to_string());
                self.push_app_log(&format!(
                    "[INFO] User list saved: lists\\{} ({} bytes, backup: {})",
                    kind.file_name(),
                    outcome.bytes,
                    backup_note
                ));
                if !quiet {
                    let msg = if ru {
                        format!("Список сохранён: {}.", kind.file_name())
                    } else {
                        format!("List saved: {}.", kind.file_name())
                    };
                    // The card status and restart banner already confirm the
                    // save; keep only a quiet history entry.
                    self.notify_quiet(NoticeKind::Success, msg);
                }
                true
            }
            Err(e) => {
                self.push_app_log(&format!(
                    "[ERROR] Could not save user list {}: {e}",
                    kind.file_name()
                ));
                let msg = if ru {
                    format!("Не удалось сохранить {}: {e}", kind.file_name())
                } else {
                    format!("Could not save {}: {e}", kind.file_name())
                };
                if let Some(st) = self.list_edits.get_mut(idx) {
                    st.error = Some(msg.clone());
                }
                if !quiet {
                    self.notify(NoticeKind::Error, msg);
                }
                false
            }
        }
    }

    pub(super) fn save_all_dirty_lists(&mut self) {
        if self.busy || self.update_prepping || self.shared.testing.load(Ordering::SeqCst) {
            return;
        }
        let total_dirty = self
            .list_edits
            .iter()
            .filter(|s| s.is_dirty())
            .count();
        if total_dirty == 0 {
            return;
        }
        let ready: Vec<usize> = self
            .list_edits
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.is_dirty()
                    && !s.conflict
                    && !s.read_failed
                    && lists::validate(s.kind, &s.text).can_save()
            })
            .map(|(i, _)| i)
            .collect();
        let mut saved = 0usize;
        for idx in ready {
            if self.save_list_at(idx, true) {
                saved += 1;
            }
        }
        let ru = self.settings.lang == "ru";
        if saved == total_dirty {
            let msg = if ru {
                format!("Сохранено списков: {saved}.")
            } else {
                format!("Lists saved: {saved}.")
            };
            self.notify(NoticeKind::Success, msg);
        } else if saved > 0 {
            let failed = total_dirty - saved;
            let msg = if ru {
                format!(
                    "Сохранено списков: {saved}. Не сохранено из-за ошибок или конфликтов: {failed}."
                )
            } else {
                format!(
                    "Lists saved: {saved}. Not saved due to errors or conflicts: {failed}."
                )
            };
            self.notify(NoticeKind::Warning, msg);
        } else {
            let msg = if ru {
                "Списки не сохранены: исправьте ошибки или разрешите конфликт файлов."
            } else {
                "Lists were not saved: fix the errors or resolve the file conflicts."
            };
            self.notify(NoticeKind::Warning, msg.to_string());
        }
    }

    pub(super) fn lists_tab(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let ru = self.settings.lang == "ru";
        let busy = self.busy
            || self.update_prepping
            || self.shared.testing.load(Ordering::SeqCst);
        let env_ok = self.env.base.is_dir();
        let bypass_running = self.status.winws || self.status.service == "running";
        let drag_scroll = self.settings.drag_scroll_by_mouse;

        // Ctrl+S saves every changed list. The shortcut is only handled while
        // this tab is active and no modal dialog is on top.
        if self.modal.is_none()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::S))
        {
            self.save_all_dirty_lists();
        }

        let mut edits = std::mem::take(&mut self.list_edits);
        let mut save_req: Option<usize> = None;
        let mut revert_req: Option<usize> = None;
        let mut reload_req: Option<usize> = None;
        let mut keep_req: Option<usize> = None;
        let mut save_all_clicked = false;
        let mut restart_clicked = false;
        let mut dismiss_banner = false;
        let mut open_folder = false;

        let intro = self.lv(
            "Пользовательские списки дополняют официальные списки zapret и редактируются прямо в полях ниже, как в Блокноте; официальные списки здесь не редактируются. Изменения сохраняются в папку lists и вступают в силу после перезапуска обхода.",
            "User lists extend the official zapret lists and are edited directly in the fields below, as in Notepad; official lists are not edited here. Changes are saved to the lists folder and take effect after the bypass is restarted.",
        );
        let shortcut_note = self.lv(
            "Ctrl+S — сохранить все изменённые списки.",
            "Ctrl+S saves all changed lists.",
        );
        let b_open_folder = self.lv("Открыть папку списков", "Open lists folder");
        let b_save = self.lv("Сохранить", "Save");
        let b_save_all = self.lv("Сохранить все", "Save all");
        let b_revert = self.lv("Отменить правки", "Discard changes");
        let b_reload = self.lv("Загрузить с диска", "Load from disk");
        let b_keep = self.lv("Оставить мои изменения", "Keep my changes");
        let b_restart = self.lv("Перезапустить обход", "Restart bypass");
        let b_expand = self.lv("Развернуть", "Expand");
        let b_collapse = self.lv("Свернуть", "Collapse");
        let b_dismiss = self.lv("Скрыть", "Dismiss");
        let b_retry_load = self.lv("Загрузить с диска", "Load from disk");
        let restart_disabled_tip = self.lv(
            "Дождитесь завершения текущей операции.",
            "Wait for the current operation to finish.",
        );
        let edited_badge = self.lv("изменён", "unsaved");
        let saved_title = self.lv("Списки сохранены", "Lists saved");
        let saved_restart_text = self.lv(
            "Чтобы изменения вступили в силу, перезапустите обход.",
            "Restart the bypass for the changes to take effect.",
        );
        let saved_next_text = self.lv(
            "Изменения вступят в силу при следующем запуске обхода.",
            "The changes will take effect the next time the bypass starts.",
        );
        let conflict_text = self.lv(
            "Файл изменён вне приложения. Ваши правки не сохранены — загрузите версию с диска или оставьте свои изменения.",
            "The file was changed outside the app. Your edits are not saved — load the version from disk or keep your changes.",
        );
        let read_prefix = self.lv("Не удалось прочитать файл: ", "Could not read the file: ");
        let missing_note = self.lv(
            "Файл ещё не создан — он появится после первого сохранения.",
            "The file has not been created yet — it will appear after the first save.",
        );
        let saved_status = self.lv("Сохранено", "Saved");
        let dirty_status = self.lv("Есть несохранённые изменения.", "Unsaved changes.");
        let invalid_status = self.lv(
            "Исправьте ошибки, чтобы сохранить список.",
            "Fix the errors to save the list.",
        );
        let errors_status = self.lv("В файле есть ошибки.", "The file contains errors.");
        let conflict_status = self.lv(
            "Файл изменён вне приложения.",
            "The file was changed outside the app.",
        );
        let read_failed_status = self.lv("Файл не прочитан.", "The file could not be read.");

        self.nav_anchors.clear();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw_btn(ui, &p, &b_open_folder, BtnKind::Normal, env_ok) {
                    open_folder = true;
                }
            });
        });
        ui.add_space(10.0);
        draw_muted(ui, &p, &intro);
        ui.add_space(8.0);
        let dirty_count = edits.iter().filter(|s| s.is_dirty()).count();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(shortcut_note.as_str())
                    .font(font_reg(TEXT_MUTED))
                    .color(p.text_secondary),
            );
            if dirty_count > 0 {
                ui.add_space(8.0);
                let save_all_label = format!("{b_save_all} ({dirty_count})");
                if draw_btn(
                    ui,
                    &p,
                    &save_all_label,
                    BtnKind::Primary,
                    env_ok && !busy,
                ) {
                    save_all_clicked = true;
                }
            }
        });

        if self.lists_restart_needed {
            ui.add_space(12.0);
            let banner_color = if bypass_running { p.warning } else { p.accent };
            let restart_enabled = env_ok && !busy;
            egui::Frame::none()
                .fill(p.surface)
                .stroke(Stroke::new(1.2_f32, banner_color))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::same(16.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(saved_title.as_str())
                            .font(font_semi(TEXT_CARD))
                            .color(banner_color),
                    );
                    ui.add_space(4.0);
                    draw_muted(
                        ui,
                        &p,
                        if bypass_running {
                            saved_restart_text.as_str()
                        } else {
                            saved_next_text.as_str()
                        },
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if bypass_running {
                            let resp = draw_button(
                                ui,
                                &p,
                                &b_restart,
                                BtnKind::Primary,
                                None,
                                restart_enabled,
                                BtnAlign::Center,
                            );
                            if resp.clicked() {
                                restart_clicked = true;
                            } else if !restart_enabled {
                                let _ = resp.on_hover_text(restart_disabled_tip.as_str());
                            }
                            ui.add_space(8.0);
                        }
                        if draw_btn(ui, &p, &b_dismiss, BtnKind::Normal, true) {
                            dismiss_banner = true;
                        }
                    });
                });
        }

        for (i, st) in edits.iter_mut().enumerate() {
            let (anchor, title, desc, editor_hint) = match st.kind {
                lists::ListKind::General => (
                    "lists_general",
                    self.lv("Домены для обхода", "Domains to bypass"),
                    self.lv(
                        "Домены, которые нужно добавить к обходу. Поддомены учитываются автоматически. Один домен в строке; строки, начинающиеся с #, — комментарии.",
                        "Domains to add to the bypass. Subdomains are included automatically. One domain per line; lines starting with # are comments.",
                    ),
                    "example.com".to_string(),
                ),
                lists::ListKind::Exclude => (
                    "lists_exclude",
                    self.lv("Исключения из обхода", "Bypass exclusions"),
                    self.lv(
                        "Домены, которые не нужно обрабатывать обходом (например, банки, госуслуги, игры). Один домен в строке; строки, начинающиеся с #, — комментарии.",
                        "Domains that should not be processed by the bypass (for example, banks, government services, games). One domain per line; lines starting with # are comments.",
                    ),
                    "example.org".to_string(),
                ),
                lists::ListKind::IpExclude => (
                    "lists_ip_exclude",
                    self.lv("Исключения IP", "IP exclusions"),
                    self.lv(
                        "IP-адреса и подсети, которые не нужно обрабатывать обходом. Формат: IP или IP/маска, например 203.0.113.0/24. Одна запись в строке; строки, начинающиеся с #, — комментарии.",
                        "IP addresses and subnets that should not be processed by the bypass. Format: IP or IP/prefix, for example 203.0.113.0/24. One entry per line; lines starting with # are comments.",
                    ),
                    self.lv(
                        "203.0.113.10 или 203.0.113.0/24",
                        "203.0.113.10 or 203.0.113.0/24",
                    ),
                ),
            };
            let validation = lists::validate(st.kind, &st.text);
            let dirty = st.is_dirty();
            let errors = validation.errors();
            let warnings = validation.warnings();
            let can_save = dirty
                && validation.can_save()
                && !st.conflict
                && !st.read_failed
                && !busy
                && env_ok;
            let can_revert = dirty
                && !st.conflict
                && !st.read_failed
                && !busy
                && env_ok;
            let file_rel = format!("lists\\{}", st.kind.file_name());
            let mut counts_note = if ru {
                format!("Записей: {}", validation.entries)
            } else {
                format!("Entries: {}", validation.entries)
            };
            if errors > 0 {
                counts_note.push_str(&if ru {
                    format!(" · ошибок: {errors}")
                } else {
                    format!(" · errors: {errors}")
                });
            }
            if warnings > 0 {
                counts_note.push_str(&if ru {
                    format!(" · предупреждений: {warnings}")
                } else {
                    format!(" · warnings: {warnings}")
                });
            }
            let (status_text, status_color) = if st.read_failed {
                (read_failed_status.as_str(), p.error)
            } else if st.conflict {
                (conflict_status.as_str(), p.warning)
            } else if errors > 0 {
                (
                    if dirty {
                        invalid_status.as_str()
                    } else {
                        errors_status.as_str()
                    },
                    p.error,
                )
            } else if dirty {
                (dirty_status.as_str(), p.warning)
            } else if !st.existed {
                (missing_note.as_str(), p.text_secondary)
            } else {
                (saved_status.as_str(), p.success)
            };
            let card_kind = st.kind;

            self.nav_anchor(ui, anchor);
            ui.add_space(14.0);
            draw_card(ui, &p, |ui| {
                let mut title_id = egui::Id::NULL;
                ui.horizontal(|ui| {
                    title_id = ui
                        .label(
                            RichText::new(title.as_str())
                                .font(font_semi(TEXT_CARD))
                                .color(p.text),
                        )
                        .id;
                    if dirty {
                        ui.add_space(6.0);
                        egui::Frame::none()
                            .fill(p.surface_alt)
                            .rounding(Rounding::same(9.0))
                            .inner_margin(Margin::symmetric(7.0, 2.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(edited_badge.as_str())
                                        .font(font_semi(TEXT_CAPTION))
                                        .color(p.warning),
                                );
                            });
                    }
                });
                ui.add_space(4.0);
                egui::Frame::none()
                    .fill(p.surface_alt)
                    .rounding(Rounding::same(5.0))
                    .inner_margin(Margin::symmetric(6.0, 2.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(file_rel.as_str())
                                .font(font_mono(TEXT_MONO_SMALL))
                                .color(p.text_secondary),
                        );
                    });
                ui.add_space(8.0);
                draw_muted(ui, &p, &desc);
                ui.add_space(12.0);

                let field_expanded = st.field_expanded;
                let editor_resp = draw_list_editor(
                    ui,
                    &p,
                    card_kind.key(),
                    &mut st.text,
                    editor_hint.as_str(),
                    field_expanded,
                    drag_scroll,
                );
                let _ = editor_resp.labelled_by(title_id);
                ui.add_space(8.0);
                let toggle_label = if field_expanded {
                    b_collapse.as_str()
                } else {
                    b_expand.as_str()
                };
                if draw_log_toggle_button(ui, &p, toggle_label) {
                    st.field_expanded = !field_expanded;
                }
                ui.add_space(8.0);

                if !validation.issues.is_empty() {
                    let mut issues: Vec<&lists::Issue> = validation.issues.iter().collect();
                    // Blocking errors first so they are never hidden behind
                    // duplicate/placeholder notes when the list is long.
                    issues.sort_by_key(|issue| !issue.is_error());
                    let total_issues = issues.len();
                    let expanded = st.issues_expanded;
                    let shown = if expanded {
                        total_issues
                    } else {
                        total_issues.min(3)
                    };
                    let has_errors = errors > 0;
                    let has_duplicates = warnings > 0;
                    let stripe_color = if has_errors {
                        p.error
                    } else if has_duplicates {
                        p.warning
                    } else {
                        p.text_secondary
                    };
                    let mut toggle_issues = false;
                    let callout = egui::Frame::none()
                        .fill(p.surface_alt)
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for issue in &issues[..shown] {
                                let color = if issue.is_error() {
                                    p.error
                                } else if issue.kind == lists::IssueKind::Placeholder {
                                    p.text_secondary
                                } else {
                                    p.warning
                                };
                                let text = format!("• {}", list_issue_text(ru, card_kind, issue));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text)
                                            .font(font_reg(TEXT_MUTED))
                                            .color(color),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(3.0);
                            }
                            if total_issues > 3 {
                                let link_text = if expanded {
                                    if ru {
                                        format!("Свернуть ({total_issues})")
                                    } else {
                                        format!("Show less ({total_issues})")
                                    }
                                } else if ru {
                                    format!("Показать ещё: {}", total_issues - 3)
                                } else {
                                    format!("Show more: {}", total_issues - 3)
                                };
                                let link = ui.link(
                                    RichText::new(link_text)
                                        .font(font_semi(TEXT_MUTED))
                                        .color(p.accent),
                                );
                                if link.clicked() {
                                    toggle_issues = true;
                                }
                            }
                        });
                    let rect = callout.response.rect;
                    let stripe = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 5.0, rect.top() + 7.0),
                        egui::pos2(rect.left() + 8.0, rect.bottom() - 7.0),
                    );
                    ui.painter()
                        .rect_filled(stripe, Rounding::same(2.0), stripe_color);
                    if toggle_issues {
                        st.issues_expanded = !expanded;
                    }
                    ui.add_space(6.0);
                }

                if st.conflict {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(conflict_text.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if draw_btn(ui, &p, &b_reload, BtnKind::Normal, !busy) {
                            reload_req = Some(i);
                        }
                        ui.add_space(8.0);
                        if draw_btn(ui, &p, &b_keep, BtnKind::Normal, !busy) {
                            keep_req = Some(i);
                        }
                    });
                }

                if st.read_failed {
                    let detail = st.error.clone().unwrap_or_default();
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{read_prefix}{detail}"))
                                .font(font_reg(TEXT_MUTED))
                                .color(p.error),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    if draw_btn(ui, &p, &b_retry_load, BtnKind::Normal, !busy) {
                        reload_req = Some(i);
                    }
                } else if let Some(err) = st.error.as_ref() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .font(font_reg(TEXT_MUTED))
                                .color(p.error),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(8.0);
                let footer_w = ui.available_width();
                if footer_w >= 560.0 {
                    let left_w = (footer_w - 280.0).max(180.0);
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(status_text)
                                            .font(font_reg(TEXT_MUTED))
                                            .color(status_color),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0);
                                draw_muted(ui, &p, &counts_note);
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if draw_btn(ui, &p, &b_save, BtnKind::Primary, can_save) {
                                save_req = Some(i);
                            }
                            ui.add_space(8.0);
                            if draw_btn(ui, &p, &b_revert, BtnKind::Normal, can_revert) {
                                revert_req = Some(i);
                            }
                        });
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(status_text)
                                    .font(font_reg(TEXT_MUTED))
                                    .color(status_color),
                            )
                            .wrap(),
                        );
                        ui.add_space(2.0);
                        draw_muted(ui, &p, &counts_note);
                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if draw_btn(ui, &p, &b_save, BtnKind::Primary, can_save) {
                                save_req = Some(i);
                            }
                            ui.add_space(8.0);
                            if draw_btn(ui, &p, &b_revert, BtnKind::Normal, can_revert) {
                                revert_req = Some(i);
                            }
                        });
                    });
                }

                // After saving a card, put the restart prompt right here so it
                // is visible even when the card is far below the page banner.
                if st.restart_pending && bypass_running {
                    ui.add_space(10.0);
                    let restart_enabled = env_ok && !busy;
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.warning))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(saved_restart_text.as_str())
                                        .font(font_reg(TEXT_MUTED))
                                        .color(p.text_secondary),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            let resp = draw_button(
                                ui,
                                &p,
                                &b_restart,
                                BtnKind::Primary,
                                None,
                                restart_enabled,
                                BtnAlign::Center,
                            );
                            if resp.clicked() {
                                restart_clicked = true;
                            } else if !restart_enabled {
                                let _ = resp.on_hover_text(restart_disabled_tip.as_str());
                            }
                        });
                }
            });
        }

        self.list_edits = edits;
        if save_all_clicked {
            self.save_all_dirty_lists();
        }
        if let Some(i) = reload_req {
            self.reload_list_from_disk(i);
        }
        if let Some(i) = keep_req {
            self.keep_local_list_changes(i);
        }
        if let Some(i) = save_req {
            self.save_list_at(i, false);
        }
        if let Some(i) = revert_req {
            self.open_revert_list_confirm(i);
        }
        if restart_clicked {
            self.lists_restart_needed = false;
            for st in &mut self.list_edits {
                st.restart_pending = false;
            }
            self.restart_after_filter_change();
            let msg = self.lv(
                "Обход перезапускается для применения списков.",
                "Restarting the bypass to apply the lists.",
            );
            self.notify(NoticeKind::Info, msg.to_string());
        }
        if dismiss_banner {
            self.lists_restart_needed = false;
            for st in &mut self.list_edits {
                st.restart_pending = false;
            }
        }
        if open_folder {
            let dir = self.env.lists();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
        }
    }

}
