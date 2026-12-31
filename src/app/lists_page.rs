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
                    self.lv("Сохранить и перейти", "Save and continue").to_string(),
                    ModalCmd::SaveListsAndLeave(target),
                ),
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
                    self.lv("Сохранить и выйти", "Save and exit").to_string(),
                    ModalCmd::SaveListsAndExit,
                ),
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

    pub(super) fn lists_page(&mut self, ui: &mut egui::Ui) {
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

        // A section request coming from elsewhere selects the matching tab.
        if let Some(key) = self.nav_scroll_pending_key.take() {
            if let Some(idx) = LISTS_TAB_KEYS.iter().position(|k| *k == key) {
                self.nav_active = LISTS_TAB_KEYS[idx];
            }
        }
        self.nav_anchors.clear();

        let mut edits = std::mem::take(&mut self.list_edits);
        if edits.is_empty() {
            self.list_edits = edits;
            return;
        }

        let labs = ListsLabels::new(self);
        let stats: Vec<(bool, usize)> = edits
            .iter()
            .map(|st| {
                let v = lists::validate(st.kind, &st.text);
                (st.is_dirty(), v.errors())
            })
            .collect();
        let dirty_count = stats.iter().filter(|s| s.0).count();
        let mut selected = lists_tab_index(self.nav_active).min(edits.len() - 1);

        // ---- Pinned header: title + list tabs --------------------------------
        let mut new_tab: Option<usize> = None;
        egui::Frame::none()
            .inner_margin(Margin {
                left: 24.0,
                right: 24.0,
                top: 12.0,
                bottom: 6.0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(labs.title.as_str())
                        .font(font_semi(TEXT_TITLE))
                        .color(p.text),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    for (i, label) in labs.tab_labels.iter().enumerate() {
                        let (dirty, errors) = stats.get(i).copied().unwrap_or((false, 0));
                        if draw_lists_tab(ui, &p, label, i == selected, dirty, errors) {
                            new_tab = Some(i);
                        }
                    }
                });
            });
        if let Some(i) = new_tab {
            selected = i;
            self.nav_active = LISTS_TAB_KEYS[i];
            self.nav_pinned_key = Some(LISTS_TAB_KEYS[i]);
            self.nav_skip_spy = true;
        }

        // ---- Pinned action row -------------------------------------------------
        let mut open_folder = false;
        let mut save_all_clicked = false;
        egui::Frame::none()
            .inner_margin(Margin {
                left: 24.0,
                right: 24.0,
                top: 0.0,
                bottom: 6.0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if draw_btn(ui, &p, &labs.open_folder, BtnKind::Normal, env_ok) {
                        open_folder = true;
                    }
                    if dirty_count > 0 {
                        let save_all_label = format!("{} ({dirty_count})", labs.save_all);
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
                    let hint_w = ui.fonts(|f| {
                        f.layout_no_wrap(
                            labs.shortcut_note.clone(),
                            font_reg(TEXT_MUTED),
                            p.text_secondary,
                        )
                        .size()
                        .x
                    });
                    if ui.available_width() >= hint_w + 12.0 {
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(labs.shortcut_note.as_str())
                                        .font(font_reg(TEXT_MUTED))
                                        .color(p.text_secondary),
                                );
                            },
                        );
                    }
                });
            });

        // ---- Pinned restart banner ---------------------------------------------
        let restart_pending_any = edits.iter().any(|s| s.restart_pending);
        let mut restart_clicked = false;
        if bypass_running && restart_pending_any {
            egui::Frame::none()
                .inner_margin(Margin {
                    left: 24.0,
                    right: 24.0,
                    top: 0.0,
                    bottom: 6.0,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.warning))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::symmetric(12.0, 9.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (icon_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(20.0, 20.0),
                                    Sense::hover(),
                                );
                                let ic = icon_rect.center();
                                ui.painter().circle_filled(ic, 9.0, p.warning);
                                ui.painter().text(
                                    ic - egui::vec2(0.0, 0.5),
                                    egui::Align2::CENTER_CENTER,
                                    "!",
                                    font_semi(12.0),
                                    Color32::from_rgb(0x1e, 0x1f, 0x24),
                                );
                                ui.add_space(6.0);
                                let btn_w = ui
                                    .fonts(|f| {
                                        f.layout_no_wrap(
                                            labs.restart.clone(),
                                            font_semi(TEXT_BODY),
                                            p.text_on_accent,
                                        )
                                        .size()
                                        .x
                                    })
                                    + 28.0;
                                let left_w = (ui.available_width() - btn_w - 8.0).max(100.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(left_w, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    labs.saved_restart_text.as_str(),
                                                )
                                                .font(font_reg(TEXT_MUTED))
                                                .color(p.text_secondary),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let restart_enabled = env_ok && !busy;
                                        let resp = draw_button(
                                            ui,
                                            &p,
                                            &labs.restart,
                                            BtnKind::Primary,
                                            None,
                                            restart_enabled,
                                            BtnAlign::Center,
                                        );
                                        if resp.clicked() {
                                            restart_clicked = true;
                                        } else if !restart_enabled {
                                            let _ = resp.on_hover_text(
                                                labs.restart_disabled_tip.as_str(),
                                            );
                                        }
                                    },
                                );
                            });
                        });
                });
        }

        // ---- Selected list card in the page scroll area ------------------------
        // The editor fills the viewport when the card fits; the page only
        // scrolls when the editor is expanded or the window is too small.
        let card_inner_w = (ui.available_width() - 48.0 - 36.0).max(200.0);
        let st_sel = &edits[selected];
        let k = list_kind_index(st_sel.kind);
        let est_validation = lists::validate(st_sel.kind, &st_sel.text);
        let desc_h = wrapped_text_height(
            ui,
            &labs.descs[k],
            font_reg(TEXT_MUTED),
            card_inner_w - 4.0,
        );
        let issues_h = estimate_issues_height(
            ui,
            ru,
            st_sel.kind,
            &est_validation,
            card_inner_w,
            st_sel.issues_expanded,
        );
        let footer_h = if card_inner_w >= 560.0 { 38.0 } else { 84.0 };
        let non_editor = 22.0 + 6.0 + desc_h + 10.0 + 8.0 + 20.0 + issues_h + 8.0 + footer_h;
        let view_h = ui.available_height();
        let editor_h = (view_h - 26.0 - 36.0 - non_editor - 2.0).clamp(150.0, 720.0);

        let mut acts = ListCardAction::default();
        egui::ScrollArea::vertical()
            .drag_to_scroll(drag_scroll)
            .id_salt("lists_page_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::none()
                    .inner_margin(Margin {
                        left: 24.0,
                        right: 24.0,
                        top: 10.0,
                        bottom: 16.0,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let st = &mut edits[selected];
                        acts = draw_card(ui, &p, |ui| {
                            draw_list_card_body(
                                ui,
                                &p,
                                ru,
                                st,
                                env_ok,
                                busy,
                                drag_scroll,
                                editor_h,
                                &labs,
                            )
                        });
                    });
            });

        self.list_edits = edits;
        if save_all_clicked {
            self.save_all_dirty_lists();
        }
        if acts.reload {
            self.reload_list_from_disk(selected);
        }
        if acts.keep {
            self.keep_local_list_changes(selected);
        }
        if acts.save {
            self.save_list_at(selected, false);
        }
        if acts.revert {
            self.open_revert_list_confirm(selected);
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
        if open_folder {
            let dir = self.env.lists();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
        }
    }
}

const LISTS_TAB_KEYS: [&str; 3] = ["lists_general", "lists_exclude", "lists_ip_exclude"];

fn lists_tab_index(key: &str) -> usize {
    LISTS_TAB_KEYS.iter().position(|k| *k == key).unwrap_or(0)
}

fn list_kind_index(kind: lists::ListKind) -> usize {
    match kind {
        lists::ListKind::General => 0,
        lists::ListKind::Exclude => 1,
        lists::ListKind::IpExclude => 2,
    }
}

#[derive(Default)]
struct ListCardAction {
    save: bool,
    revert: bool,
    reload: bool,
    keep: bool,
}

struct ListsLabels {
    title: String,
    shortcut_note: String,
    open_folder: String,
    save: String,
    save_all: String,
    revert: String,
    reload: String,
    keep: String,
    restart: String,
    expand: String,
    collapse: String,
    retry_load: String,
    restart_disabled_tip: String,
    saved_restart_text: String,
    wheel_hint: String,
    edited_badge: String,
    conflict_text: String,
    read_prefix: String,
    missing_note: String,
    saved_status: String,
    dirty_status: String,
    invalid_status: String,
    errors_status: String,
    conflict_status: String,
    read_failed_status: String,
    tab_labels: [String; 3],
    titles: [String; 3],
    descs: [String; 3],
    hints: [String; 3],
}

impl ListsLabels {
    fn new(app: &App) -> ListsLabels {
        let tab_labels = [
            app.lv("Домены для обхода", "Domains to bypass"),
            app.lv("Исключения из обхода", "Bypass exclusions"),
            app.lv("Исключения IP", "IP exclusions"),
        ];
        let titles = tab_labels.clone();
        let descs = [
            app.lv(
                "Домены, которые нужно добавить к обходу. Поддомены учитываются автоматически. Один домен в строке; строки, начинающиеся с #, — комментарии.",
                "Domains to add to the bypass. Subdomains are included automatically. One domain per line; lines starting with # are comments.",
            ),
            app.lv(
                "Домены, которые не нужно обрабатывать обходом (например, банки, госуслуги, игры). Один домен в строке; строки, начинающиеся с #, — комментарии.",
                "Domains that should not be processed by the bypass (for example, banks, government services, games). One domain per line; lines starting with # are comments.",
            ),
            app.lv(
                "IP-адреса и подсети, которые не нужно обрабатывать обходом. Формат: IP или IP/маска, например 203.0.113.0/24. Одна запись в строке; строки, начинающиеся с #, — комментарии.",
                "IP addresses and subnets that should not be processed by the bypass. Format: IP or IP/prefix, for example 203.0.113.0/24. One entry per line; lines starting with # are comments.",
            ),
        ];
        let hints = [
            "example.com".to_string(),
            "example.org".to_string(),
            app.lv(
                "203.0.113.10 или 203.0.113.0/24",
                "203.0.113.10 or 203.0.113.0/24",
            ),
        ];
        ListsLabels {
            title: app.lv("Списки", "Lists"),
            shortcut_note: app.lv(
                "Ctrl+S — сохранить все изменённые списки.",
                "Ctrl+S saves all changed lists.",
            ),
            open_folder: app.lv("Открыть папку списков", "Open lists folder"),
            save: app.lv("Сохранить", "Save"),
            save_all: app.lv("Сохранить все", "Save all"),
            revert: app.lv("Отменить правки", "Discard changes"),
            reload: app.lv("Загрузить с диска", "Load from disk"),
            keep: app.lv("Оставить мои изменения", "Keep my changes"),
            restart: app.lv("Перезапустить обход", "Restart bypass"),
            expand: app.lv("Развернуть", "Expand"),
            collapse: app.lv("Свернуть", "Collapse"),
            retry_load: app.lv("Загрузить с диска", "Load from disk"),
            restart_disabled_tip: app.lv(
                "Дождитесь завершения текущей операции.",
                "Wait for the current operation to finish.",
            ),
            saved_restart_text: app.lv(
                "Чтобы изменения вступили в силу, перезапустите обход.",
                "Restart the bypass for the changes to take effect.",
            ),
            wheel_hint: app.lv(
                "Колесо мыши прокручивает список",
                "Mouse wheel scrolls the list",
            ),
            edited_badge: app.lv("изменён", "unsaved"),
            conflict_text: app.lv(
                "Файл изменён вне приложения. Ваши правки не сохранены — загрузите версию с диска или оставьте свои изменения.",
                "The file was changed outside the app. Your edits are not saved — load the version from disk or keep your changes.",
            ),
            read_prefix: app.lv("Не удалось прочитать файл: ", "Could not read the file: "),
            missing_note: app.lv(
                "Файл ещё не создан — он появится после первого сохранения.",
                "The file has not been created yet — it will appear after the first save.",
            ),
            saved_status: app.lv("Сохранено", "Saved"),
            dirty_status: app.lv("Есть несохранённые изменения.", "Unsaved changes."),
            invalid_status: app.lv(
                "Исправьте ошибки, чтобы сохранить список.",
                "Fix the errors to save the list.",
            ),
            errors_status: app.lv("В файле есть ошибки.", "The file contains errors."),
            conflict_status: app.lv(
                "Файл изменён вне приложения.",
                "The file was changed outside the app.",
            ),
            read_failed_status: app.lv("Файл не прочитан.", "The file could not be read."),
            tab_labels,
            titles,
            descs,
            hints,
        }
    }
}

/// Tab chip for one user list: label, optional unsaved dot and red error
/// counter. Mirrors the section chips of the other pages but switches the
/// active list instead of scrolling.
fn draw_lists_tab(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    active: bool,
    dirty: bool,
    errors: usize,
) -> bool {
    let font = if active {
        font_semi(TEXT_BODY)
    } else {
        font_reg(TEXT_BODY)
    };
    let text_color = if active { p.text_on_accent } else { p.text };
    let gal = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font, text_color));
    let text_w = gal.size().x;
    let h = (gal.size().y + 16.0).max(34.0);
    let mut w = 14.0 + text_w + 14.0;
    if dirty {
        w += 15.0;
    }
    if errors > 0 {
        w += 24.0;
    }
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
    });
    let fill = if active {
        if resp.hovered() {
            p.accent_solid_hover
        } else {
            p.accent_solid
        }
    } else if resp.hovered() {
        p.surface_alt
    } else {
        p.surface
    };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    if !active {
        ui.painter()
            .rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, p.border));
    }
    if active && resp.has_focus() {
        paint_focus_ring(ui, p, rect, 8.0);
    }
    let text_pos = egui::pos2(
        rect.left() + 14.0,
        rect.center().y - gal.size().y * 0.5,
    );
    ui.painter().galley(text_pos, gal, text_color);
    let mut cx = rect.left() + 14.0 + text_w;
    if dirty {
        cx += 8.0;
        ui.painter()
            .circle_filled(egui::pos2(cx + 3.5, rect.center().y), 3.5, p.warning);
        cx += 7.0;
    }
    if errors > 0 {
        cx += 8.0;
        let center = egui::pos2(cx + 8.0, rect.center().y);
        ui.painter().circle_filled(center, 8.0, p.error);
        ui.painter().text(
            center - egui::vec2(0.0, 0.5),
            egui::Align2::CENTER_CENTER,
            errors.to_string(),
            font_semi(10.5),
            Color32::WHITE,
        );
    }
    resp.clicked()
}

fn wrapped_text_height(ui: &egui::Ui, text: &str, font: egui::FontId, max_w: f32) -> f32 {
    ui.fonts(|f| {
        f.layout(text.to_owned(), font, Color32::WHITE, max_w.max(40.0))
            .size()
            .y
    })
}

/// Rough height of the validation callout below the editor, used to size the
/// editor so the card fills the viewport without a page scroll.
fn estimate_issues_height(
    ui: &egui::Ui,
    ru: bool,
    kind: lists::ListKind,
    validation: &lists::Validation,
    inner_w: f32,
    expanded: bool,
) -> f32 {
    if validation.issues.is_empty() {
        return 0.0;
    }
    let mut issues: Vec<&lists::Issue> = validation.issues.iter().collect();
    issues.sort_by_key(|issue| !issue.is_error());
    let total = issues.len();
    let shown = if expanded { total } else { total.min(3) };
    let text_w = (inner_w - 28.0 - 8.0).max(80.0);
    let mut h = 20.0;
    for issue in &issues[..shown] {
        let t = format!("• {}", list_issue_text(ru, kind, issue));
        h += wrapped_text_height(ui, &t, font_reg(TEXT_MUTED), text_w) + 3.0;
    }
    if total > 3 {
        h += 20.0;
    }
    8.0 + h + 6.0
}

/// One user-list card: title + badge + file chip, description, numbered
/// editor, expand toggle with line/scroll info, validation notes (with
/// clickable line links) and the status/actions footer.
#[allow(clippy::too_many_arguments)]
fn draw_list_card_body(
    ui: &mut egui::Ui,
    p: &Palette,
    ru: bool,
    st: &mut ListEditState,
    env_ok: bool,
    busy: bool,
    drag_scroll: bool,
    editor_h: f32,
    labs: &ListsLabels,
) -> ListCardAction {
    let mut act = ListCardAction::default();
    let kind = st.kind;
    let k = list_kind_index(kind);
    let validation = lists::validate(kind, &st.text);
    let dirty = st.is_dirty();
    let errors = validation.errors();
    let warnings = validation.warnings();
    let can_save = dirty
        && validation.can_save()
        && !st.conflict
        && !st.read_failed
        && !busy
        && env_ok;
    let can_revert = dirty && !st.conflict && !st.read_failed && !busy && env_ok;
    let file_rel = format!("lists\\{}", kind.file_name());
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
        (labs.read_failed_status.as_str(), p.error)
    } else if st.conflict {
        (labs.conflict_status.as_str(), p.warning)
    } else if errors > 0 {
        (
            if dirty {
                labs.invalid_status.as_str()
            } else {
                labs.errors_status.as_str()
            },
            p.error,
        )
    } else if dirty {
        (labs.dirty_status.as_str(), p.warning)
    } else if !st.existed {
        (labs.missing_note.as_str(), p.text_secondary)
    } else {
        (labs.saved_status.as_str(), p.success)
    };

    // ---- Title row: title, unsaved badge, file chip on the right -----------
    let title = labs.titles[k].as_str();
    let desc = labs.descs[k].as_str();
    let hint = labs.hints[k].as_str();
    let mut title_id = egui::Id::NULL;
    ui.horizontal(|ui| {
        title_id = ui
            .label(
                RichText::new(title)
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
                        RichText::new(labs.edited_badge.as_str())
                            .font(font_semi(TEXT_CAPTION))
                            .color(p.warning),
                    );
                });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
        });
    });
    ui.add_space(6.0);
    draw_muted(ui, p, desc);
    ui.add_space(10.0);

    // ---- Numbered editor ----------------------------------------------------
    let err_lines: Vec<usize> = validation
        .issues
        .iter()
        .filter(|i| i.is_error() && i.line > 0)
        .map(|i| i.line)
        .collect();
    let warn_lines: Vec<usize> = validation
        .issues
        .iter()
        .filter(|i| !i.is_error() && i.line > 0)
        .map(|i| i.line)
        .collect();
    let view = draw_list_editor(
        ui,
        p,
        kind.key(),
        &mut st.text,
        hint,
        st.field_expanded,
        drag_scroll,
        editor_h,
        &err_lines,
        &warn_lines,
        &mut st.jump_line,
    );
    let _ = view.response.labelled_by(title_id);
    ui.add_space(8.0);

    // ---- Expand toggle + line/scroll info -----------------------------------
    let mut toggle = false;
    let total = view.total_lines;
    let scrollable = !st.field_expanded && (view.visible_from > 1 || view.visible_to < total);
    let lines_total = if ru {
        format!("Строк: {total}")
    } else {
        format!("Lines: {total}")
    };
    let lines_shown = if ru {
        format!(
            "Строк: {total} · показаны {}–{}",
            view.visible_from, view.visible_to
        )
    } else {
        format!(
            "Lines: {total} · showing {}–{}",
            view.visible_from, view.visible_to
        )
    };
    ui.horizontal(|ui| {
        let toggle_label = if st.field_expanded {
            labs.collapse.as_str()
        } else {
            labs.expand.as_str()
        };
        if ui
            .link(
                RichText::new(toggle_label)
                    .font(font_semi(TEXT_MUTED))
                    .color(p.accent),
            )
            .clicked()
        {
            toggle = true;
        }
        let avail = ui.available_width();
        let mut info = if st.field_expanded {
            lines_total.clone()
        } else if scrollable {
            format!("{} · {}", labs.wheel_hint, lines_shown)
        } else {
            lines_total.clone()
        };
        let fits = |s: &str, ui: &egui::Ui| {
            ui.fonts(|f| {
                f.layout_no_wrap(s.to_owned(), font_reg(TEXT_MUTED), p.text_secondary)
                    .size()
                    .x
            }) <= (avail - 6.0).max(0.0)
        };
        if !fits(&info, ui) {
            info = lines_shown.clone();
        }
        if !fits(&info, ui) {
            info = lines_total.clone();
        }
        if fits(&info, ui) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(info.as_str())
                        .font(font_reg(TEXT_MUTED))
                        .color(p.text_secondary),
                );
            });
        }
    });
    if toggle {
        st.field_expanded = !st.field_expanded;
    }

    // ---- Validation notes (clickable line numbers) -------------------------
    if !validation.issues.is_empty() {
        ui.add_space(8.0);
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
        let mut jump_req: Option<usize> = None;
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
                    let full = list_issue_text(ru, kind, issue);
                    let prefix = if issue.line > 0 {
                        Some(if ru {
                            format!("Строка {}", issue.line)
                        } else {
                            format!("Line {}", issue.line)
                        })
                    } else {
                        None
                    };
                    let mut linked: Option<String> = None;
                    let mut rest = full.clone();
                    if let Some(pref) = prefix {
                        if let Some(after) = full.strip_prefix(&pref) {
                            linked = Some(pref);
                            rest = after.to_string();
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
                        match &linked {
                            Some(pref) => {
                                let link = ui.link(
                                    RichText::new(format!("• {pref}"))
                                        .font(font_semi(TEXT_MUTED))
                                        .color(p.accent),
                                );
                                let link = link.on_hover_text(if ru {
                                    "Перейти к строке"
                                } else {
                                    "Jump to the line"
                                });
                                if link.clicked() {
                                    jump_req = Some(issue.line);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(rest.as_str())
                                            .font(font_reg(TEXT_MUTED))
                                            .color(color),
                                    )
                                    .wrap(),
                                );
                            }
                            None => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("• {rest}"))
                                            .font(font_reg(TEXT_MUTED))
                                            .color(color),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    });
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
        if let Some(line) = jump_req {
            st.jump_line = Some(line);
        }
        ui.add_space(6.0);
    }

    // ---- Conflict / read errors ----------------------------------------------
    if st.conflict {
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(labs.conflict_text.as_str())
                    .font(font_reg(TEXT_MUTED))
                    .color(p.warning),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if draw_btn(ui, p, &labs.reload, BtnKind::Normal, !busy) {
                act.reload = true;
            }
            ui.add_space(8.0);
            if draw_btn(ui, p, &labs.keep, BtnKind::Normal, !busy) {
                act.keep = true;
            }
        });
    }

    if st.read_failed {
        let detail = st.error.clone().unwrap_or_default();
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!("{}{detail}", labs.read_prefix))
                    .font(font_reg(TEXT_MUTED))
                    .color(p.error),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        if draw_btn(ui, p, &labs.retry_load, BtnKind::Normal, !busy) {
            act.reload = true;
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

    // ---- Footer: status + counts on the left, actions on the right ----------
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
                    draw_muted(ui, p, &counts_note);
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw_btn(ui, p, &labs.save, BtnKind::Primary, can_save) {
                    act.save = true;
                }
                ui.add_space(8.0);
                if draw_btn(ui, p, &labs.revert, BtnKind::Normal, can_revert) {
                    act.revert = true;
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
            draw_muted(ui, p, &counts_note);
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw_btn(ui, p, &labs.save, BtnKind::Primary, can_save) {
                    act.save = true;
                }
                ui.add_space(8.0);
                if draw_btn(ui, p, &labs.revert, BtnKind::Normal, can_revert) {
                    act.revert = true;
                }
            });
        });
    }

    act
}
