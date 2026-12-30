use super::*;

impl App {
    pub(in crate::app) fn dpi_verdict_text(&self, verdict: &str) -> String {
        match verdict {
            "ok" => self.lv("ОК", "OK"),
            "partial" => self.lv("ЧАСТИЧНО", "PARTIAL"),
            "blocked" => self.lv("ЕСТЬ БЛОКИРОВКИ", "BLOCKING DETECTED"),
            "cancelled" => self.lv("ПРОВЕРКА ОСТАНОВЛЕНА", "CHECK STOPPED"),
            "error" => self.lv("ОШИБКА", "ERROR"),
            _ => self.lv("НЕТ ДАННЫХ", "NO DATA"),
        }
        .to_string()
    }

    pub(in crate::app) fn dpi_history_label(&self, e: &dpi_report::HistoryEntry) -> String {
        let ru = self.settings.lang == "ru";
        let engine = if e.engine == "native" {
            if ru { "нативный" } else { "native" }
        } else if ru {
            "официальный модуль"
        } else {
            "official module"
        };
        let dur = if e.duration_s > 0.001 {
            format!("{:.1} s", e.duration_s)
        } else {
            "—".to_string()
        };
        format!(
            "{} · {} · {} · {}",
            e.started,
            engine,
            self.dpi_verdict_text(&e.verdict),
            dur
        )
    }

    pub(in crate::app) fn dpi_current_verdict(&self) -> String {
        if let Some(rep) = &self.dpi_report {
            return dpi_report::native_verdict(rep);
        }
        if let Some(off) = &self.dpi_official_report {
            if !off.verdict.is_empty() {
                return off.verdict.clone();
            }
        }
        if let Some(code) = self.dpi_official_code {
            return if code == -1 {
                "cancelled".into()
            } else if code == 0 {
                "unknown".into()
            } else {
                "error".into()
            };
        }
        String::new()
    }

    pub(in crate::app) fn dpi_result_blocks_ensure(
        &mut self,
        ui: &egui::Ui,
        p: &Palette,
        official: bool,
        width: f32,
    ) {
        let width = width.max(80.0);
        let width_q = (width * 4.0).round() as u32;
        let flags = ((self.settings.lang == "ru") as u32)
            | (((self.settings.theme == "Dark") as u32) << 1);
        let gen = self.dpi_result_gen;
        let changed = !self.dpi_results_cache.valid
            || self.dpi_results_cache.official != official
            || self.dpi_results_cache.gen != gen
            || self.dpi_results_cache.width_q != width_q
            || self.dpi_results_cache.flags != flags;
        if !changed {
            return;
        }
        let blocks = if official {
            self.dpi_official_result_blocks(p)
        } else {
            self.dpi_native_result_blocks(p)
        };
        let mut heights = Vec::with_capacity(blocks.len());
        for block in &blocks {
            heights.push(result_block_height(ui, p, block, width));
        }
        let mut offsets = Vec::with_capacity(blocks.len() + 1);
        offsets.push(0.0);
        let mut total = 0.0f32;
        for h in &heights {
            total += *h;
            offsets.push(total);
        }
        let cache = &mut self.dpi_results_cache;
        cache.valid = true;
        cache.official = official;
        cache.gen = gen;
        cache.width_q = width_q;
        cache.flags = flags;
        cache.blocks = blocks;
        cache.heights = heights;
        cache.offsets = offsets;
    }

    pub(in crate::app) fn dpi_result_blocks_ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        official: bool,
    ) {
        let width = ui.available_width().max(80.0);
        self.dpi_result_blocks_ensure(ui, p, official, width);
        let n = self.dpi_results_cache.blocks.len();
        if n == 0 {
            return;
        }
        let offsets = self.dpi_results_cache.offsets.clone();
        let heights = self.dpi_results_cache.heights.clone();
        let total_h = *offsets.last().unwrap_or(&0.0);
        let top = ui.cursor().top();
        let clip = ui.clip_rect();
        let rel_top = clip.top() - top;
        let rel_bottom = clip.bottom() - top;
        if rel_bottom <= 0.0 {
            ui.add_space(total_h);
            return;
        }
        let view_top = (rel_top - 160.0).max(0.0);
        let view_bottom = rel_bottom + 160.0;
        let first = offsets
            .partition_point(|&y| y <= view_top)
            .saturating_sub(1)
            .min(n);
        let last = offsets.partition_point(|&y| y < view_bottom).min(n);
        if first >= last {
            ui.add_space(total_h);
            return;
        }
        if first > 0 {
            ui.add_space(offsets[first]);
        }
        for i in first..last {
            let block = &self.dpi_results_cache.blocks[i];
            paint_result_block(ui, p, block, heights[i], width);
        }
        if last < n {
            ui.add_space((total_h - offsets[last]).max(0.0));
        }
    }

    pub(in crate::app) fn dpi_native_result_blocks(&self, p: &Palette) -> Vec<ResultBlockKind> {
        let mut blocks: Vec<ResultBlockKind> = Vec::new();
        let Some(rep) = &self.dpi_report else {
            return blocks;
        };
        if let Some(info) = &rep.net {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Сеть и система", "Network and system"),
            });
            blocks.push(result_row_block(
                self.lv("Внешний IPv4", "External IPv4"),
                Vec::new(),
                info.ipv4.as_deref().unwrap_or("—"),
            ));
            blocks.push(result_row_block(
                self.lv("Внешний IPv6", "External IPv6"),
                Vec::new(),
                info.ipv6.as_deref().unwrap_or("—"),
            ));
            let dns_txt = if info.dns.is_empty() {
                "—".to_string()
            } else {
                info.dns.join(", ")
            };
            blocks.push(result_row_block(
                self.lv("Системный DNS", "System DNS"),
                Vec::new(),
                dns_txt,
            ));
            if info.bypass.is_empty() {
                let st = self.lv("не обнаружены", "not detected");
                blocks.push(result_row_block(
                    self.lv("Обходы DPI / VPN", "DPI bypass / VPN"),
                    vec![(st, p.success)],
                    "",
                ));
            } else {
                let st = self.lv("обнаружены", "detected");
                let bypass = info.bypass.join(", ");
                blocks.push(result_row_block(
                    self.lv("Обходы DPI / VPN", "DPI bypass / VPN"),
                    vec![(st, p.warning)],
                    bypass,
                ));
            }
        }
        if let Some(dns) = &rep.dns {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Доступность DNS", "DNS availability"),
            });
            let udp = format!("UDP {}/{}", dns.udp_ok, dns.udp_total);
            let doh = format!("DoH {}/{}", dns.doh_ok, dns.doh_total);
            let dot = format!("DoT {}/{}", dns.dot_ok, dns.dot_total);
            let statuses = vec![
                (udp, dpi_ratio_color(p, dns.udp_ok, dns.udp_total)),
                (doh, dpi_ratio_color(p, dns.doh_ok, dns.doh_total)),
                (dot, dpi_ratio_color(p, dns.dot_ok, dns.dot_total)),
            ];
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                "",
            ));
            for h in &dns.hijack {
                let st = self.lv("ОБНАРУЖЕНА", "DETECTED");
                blocks.push(result_row_block(
                    self.lv("Подмена DNS", "DNS hijack"),
                    vec![(st, p.error)],
                    h.clone(),
                ));
            }
            for r in &dns.rows {
                let status = if r.ok { "OK" } else { "FAIL" };
                let color = if r.ok { p.success } else { p.error };
                let detail = if r.detail.is_empty() {
                    r.target.clone()
                } else {
                    format!("{} — {}", r.target, r.detail)
                };
                blocks.push(result_row_block(
                    format!("{} · {}", r.kind, r.name),
                    vec![(status.to_string(), color)],
                    detail,
                ));
            }
        }
        if let Some(dom) = &rep.domains {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Домены", "Domains"),
            });
            let http = format!("HTTP {}/{}", dom.http_ok, dom.total);
            let t12 = format!("TLS 1.2 {}/{}", dom.tls12_ok, dom.total);
            let t13 = format!("TLS 1.3 {}/{}", dom.tls13_ok, dom.total);
            let mut statuses = vec![
                (http, dpi_ratio_color(p, dom.http_ok, dom.total)),
                (t12, dpi_ratio_color(p, dom.tls12_ok, dom.total)),
                (t13, dpi_ratio_color(p, dom.tls13_ok, dom.total)),
            ];
            if dom.blocked > 0 {
                let blocked_txt = format!(
                    "{} {}",
                    self.lv("с блокировками", "blocked"),
                    dom.blocked
                );
                statuses.push((blocked_txt, p.error));
            }
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                "",
            ));
            for r in &dom.rows {
                let statuses = vec![
                    (
                        format!("HTTP {}", r.http),
                        dpi_status_color(p, &r.http),
                    ),
                    (
                        format!("TLS 1.2 {}", r.tls12),
                        dpi_status_color(p, &r.tls12),
                    ),
                    (
                        format!("TLS 1.3 {}", r.tls13),
                        dpi_status_color(p, &r.tls13),
                    ),
                ];
                blocks.push(result_row_block(r.domain.clone(), statuses, r.ip.clone()));
            }
        }
        if let Some(tcp) = &rep.tcp16 {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("TCP 16–20 KB", "TCP 16–20 KB"),
            });
            let ok = format!("OK {}/{}", tcp.ok, tcp.total);
            let drops = format!("{} {}", self.lv("обрывы", "drops"), tcp.blocked);
            let mixed = format!("{} {}", self.lv("смешанные", "mixed"), tcp.mixed);
            let mut statuses = vec![(ok, dpi_ratio_color(p, tcp.ok, tcp.total))];
            if tcp.blocked > 0 {
                statuses.push((drops, p.error));
            }
            if tcp.mixed > 0 {
                statuses.push((mixed, p.warning));
            }
            let elapsed_txt = format!("{:.1} s", tcp.elapsed_ms as f64 / 1000.0);
            blocks.push(result_row_block(
                self.lv("Сводка", "Summary"),
                statuses,
                elapsed_txt,
            ));
            for r in &tcp.rows {
                let (label, col) = if r.status.starts_with("OK") || r.detail.starts_with("OK") {
                    ("OK".to_string(), p.success)
                } else if r.detail.contains("DETECTED") {
                    ("DETECTED".to_string(), p.error)
                } else {
                    (r.status.clone(), p.warning)
                };
                let detail = format!("{}:{} — {}", r.ip, r.port, r.detail);
                blocks.push(result_row_block(
                    format!("{} · {} · {}", r.id, r.provider, r.asn),
                    vec![(label, col)],
                    detail,
                ));
            }
        }
        if let Some(sni) = &rep.sni {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Белые SNI", "Whitelist SNI"),
            });
            if sni.groups.is_empty() {
                blocks.push(result_muted_block(
                    self.lv(
                        "Рабочие SNI не найдены или блокируемые AS не обнаружены.",
                        "No working SNI found or no blocked AS detected.",
                    ),
                    p,
                ));
                blocks.push(ResultBlockKind::Gap(4.0));
            } else {
                let found = self.lv("Найдены", "Found");
                for g in &sni.groups {
                    let names = g.found.join(", ");
                    blocks.push(result_row_block(
                        format!("{} ({})", g.asn, g.ip),
                        vec![(found.clone(), p.success)],
                        names,
                    ));
                }
            }
        }
        if let Some(tg) = &rep.telegram {
            blocks.push(ResultBlockKind::SectionTitle {
                text: "Telegram".to_string(),
            });
            let verdict = match tg.verdict.as_str() {
                "ok" => self.lv("ОК", "OK"),
                "slow" => self.lv("ЗАМЕДЛЕНИЕ", "SLOW"),
                "partial" => self.lv("ЧАСТИЧНО", "PARTIAL"),
                "blocked" => self.lv("НЕДОСТУПНО", "BLOCKED"),
                _ => self.lv("ОШИБКА", "ERROR"),
            };
            let vcol = match tg.verdict.as_str() {
                "ok" => p.success,
                "blocked" => p.error,
                _ => p.warning,
            };
            blocks.push(result_row_block(
                self.lv("Итог", "Verdict"),
                vec![(verdict, vcol)],
                "",
            ));
            let dc_col = if tg.dc_ok == tg.dc_total {
                p.success
            } else if tg.dc_ok == 0 {
                p.error
            } else {
                p.warning
            };
            let dc_status = format!("{}/{}", tg.dc_ok, tg.dc_total);
            let dc_detail = tg
                .dc_rows
                .iter()
                .map(|d| {
                    if d.reachable {
                        format!("{} ({}): {} ms", d.name, d.ip, d.ms.unwrap_or(0))
                    } else {
                        format!("{} ({}): —", d.name, d.ip)
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            blocks.push(result_row_block(
                self.lv("Дата-центры", "Data centers"),
                vec![(dc_status, dc_col)],
                dc_detail,
            ));
            if tg.dc_ok < tg.dc_total {
                let note = if tg.dc_ok == 0 {
                    self.lv(
                        "Дата-центры не ответили на TCP-пинг. Это может быть особенностью сети или фильтрацией; итог по медиа-трафику указан отдельно.",
                        "Data centers did not answer TCP ping. This may be a network feature or filtering; the media traffic verdict is shown separately.",
                    )
                } else {
                    self.lv(
                        "Часть дата-центров не ответила на TCP-пинг — это не обязательно означает блокировку медиа-трафика.",
                        "Some data centers did not answer TCP ping — this does not necessarily mean media traffic is blocked.",
                    )
                };
                blocks.push(result_muted_block(note, p));
                blocks.push(ResultBlockKind::Gap(4.0));
            }
            let time_unit = "s";
            let dl_status = self.dpi_tg_status_text(&tg.download.status);
            let dl_drop = tg
                .download
                .drop_at_sec
                .map(|s| {
                    format!(" · {} {} {}", self.lv("обрыв на", "drop at"), s, time_unit)
                })
                .unwrap_or_default();
            let dl_detail = format!(
                "{} · {} · {:.1} {}{}",
                dpi_native::format_speed(tg.download.avg_bps),
                dpi_native::format_size(tg.download.bytes),
                tg.download.duration_s,
                time_unit,
                dl_drop
            );
            blocks.push(result_row_block(
                self.lv("Скачивание", "Download"),
                vec![(dl_status, dpi_status_color(p, &tg.download.status))],
                dl_detail,
            ));
            let ul_status = self.dpi_tg_status_text(&tg.upload.status);
            let ul_drop = tg
                .upload
                .drop_at_sec
                .map(|s| {
                    format!(" · {} {} {}", self.lv("обрыв на", "drop at"), s, time_unit)
                })
                .unwrap_or_default();
            let ul_detail = format!(
                "{} · {} · {:.1} {}{}",
                dpi_native::format_speed(tg.upload.avg_bps),
                dpi_native::format_size(tg.upload.bytes),
                tg.upload.duration_s,
                time_unit,
                ul_drop
            );
            blocks.push(result_row_block(
                self.lv("Загрузка", "Upload"),
                vec![(ul_status, dpi_status_color(p, &tg.upload.status))],
                ul_detail,
            ));
        }
        blocks
    }

    pub(in crate::app) fn dpi_official_result_blocks(&self, p: &Palette) -> Vec<ResultBlockKind> {
        let ru = self.settings.lang == "ru";
        let mut blocks: Vec<ResultBlockKind> = Vec::new();
        if let Some(code) = self.dpi_official_code {
            if code != 0 && code != -1 {
                let txt = self.lv(
                    &format!(
                        "Официальный модуль завершился с кодом {code}. Подробности — в журнале DPI."
                    ),
                    &format!(
                        "The official module exited with code {code}. See the DPI log for details."
                    ),
                );
                blocks.push(ResultBlockKind::Text {
                    text: txt,
                    font: font_reg(TEXT_BODY),
                    color: p.warning,
                    space_after: 6.0,
                });
            } else if code == -1 {
                let txt = self.lv(
                    "Проверка остановлена до завершения — показаны полученные результаты.",
                    "The check was stopped before completion — partial results are shown.",
                );
                blocks.push(ResultBlockKind::Text {
                    text: txt,
                    font: font_reg(TEXT_BODY),
                    color: p.warning,
                    space_after: 6.0,
                });
            }
        }
        let Some(rep) = &self.dpi_official_report else {
            let txt = self.lv(
                "Не удалось разобрать структурированный вывод модуля. Полный вывод доступен в журнале DPI (источник «Официальный модуль (подробно)»).",
                "Could not parse the module's structured output. The full output is available in the DPI log (source “Official module (detailed)”).",
            );
            blocks.push(result_muted_block(txt, p));
            return blocks;
        };
        let tg_media_ok = rep
            .sections
            .iter()
            .find(|s| s.key == "summary")
            .map(|s| {
                s.rows
                    .iter()
                    .filter(|r| {
                        (r.title == "TG Скачивание" || r.title == "TG Загрузка")
                            && r.statuses.iter().any(|x| x.kind == "ok")
                    })
                    .count()
                    >= 2
            })
            .unwrap_or(false);
        let tg_dc_zero = dpi_report::official_telegram_dc_zero(rep);
        let mut sections: Vec<&dpi_report::DpiSection> = rep.sections.iter().collect();
        sections.sort_by_key(|s| dpi_section_order(&s.key));
        for s in sections {
            let title = match s.key.as_str() {
                "summary" => self.lv("Итог официального модуля", "Official module summary"),
                "network" => self.lv("Сеть и система", "Network and system"),
                "dns" => self.lv("Доступность DNS", "DNS availability"),
                "domains" => self.lv("Домены", "Domains"),
                "tcp" => self.lv("TCP 16–20 KB", "TCP 16–20 KB"),
                "sni" => self.lv("Белые SNI", "Whitelist SNI"),
                "telegram" => "Telegram".to_string(),
                _ => s.title.clone(),
            };
            blocks.push(ResultBlockKind::SectionTitle { text: title });
            for row in &s.rows {
                let row_title = dpi_localize_official_text(&row.title, ru);
                let detail = dpi_localize_official_text(&row.detail, ru);
                let statuses: Vec<(String, Color32)> = row
                    .statuses
                    .iter()
                    .filter(|st| !st.text.is_empty())
                    .map(|st| {
                        (
                            dpi_localize_official_text(&st.text, ru),
                            dpi_tone_color(p, &st.kind),
                        )
                    })
                    .collect();
                blocks.push(result_row_block(row_title, statuses, detail));
                if s.key == "telegram"
                    && row.title == "TG Датацентры"
                    && tg_media_ok
                    && tg_dc_zero
                    && row.statuses.iter().any(|x| x.text.contains("0/"))
                {
                    let note = self.lv(
                        "Дата-центры не ответили на TCP-пинг. Это может быть особенностью сети или фильтрацией; итог по медиа-трафику — ОК.",
                        "Data centers did not answer TCP ping. This may be a network feature or filtering; the media traffic verdict is OK.",
                    );
                    blocks.push(result_muted_block(note, p));
                    blocks.push(ResultBlockKind::Gap(4.0));
                }
            }
        }
        blocks
    }

    pub(in crate::app) fn dpi_save_native_report(
        &mut self,
        report: &dpi_native::NativeReport,
        elapsed: f32,
    ) -> Option<PathBuf> {
        let text = dpi_native_report_text(
            report,
            &self.dpi_run_started_text,
            elapsed,
            &self.dpi_run_tests_text,
        );
        let stamp = core::now_string()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let dir = dpi::reports_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("native-report-{stamp}.txt"));
        if core::write_atomic(&path, text.as_bytes()).is_ok() {
            Some(path)
        } else {
            None
        }
    }
}
