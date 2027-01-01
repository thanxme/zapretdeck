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

    pub(in crate::app) fn dpi_current_verdict(&self) -> String {
        if let Some(rep) = &self.dpi_report {
            return dpi_report::native_verdict(rep);
        }
        String::new()
    }

    pub(in crate::app) fn dpi_result_blocks_ensure(
        &mut self,
        ui: &egui::Ui,
        p: &Palette,
        width: f32,
    ) {
        let width = width.max(80.0);
        let width_q = (width * 4.0).round() as u32;
        let flags = ((self.settings.lang == "ru") as u32)
            | (theme_index(&self.settings.theme) << 1);
        let gen = self.dpi_result_gen;
        let changed = !self.dpi_results_cache.valid
            || self.dpi_results_cache.gen != gen
            || self.dpi_results_cache.width_q != width_q
            || self.dpi_results_cache.flags != flags;
        if !changed {
            return;
        }
        let blocks = self.dpi_native_result_blocks(p);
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
    ) {
        let width = ui.available_width().max(80.0);
        self.dpi_result_blocks_ensure(ui, p, width);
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

    /// Formats a value/tone pair for DNS provider table cells.
    fn dns_cell_status(
        prefix: &str,
        c: &dpi_native::DnsCell,
        p: &Palette,
    ) -> Option<(String, Color32)> {
        if c.text.trim().is_empty() {
            return None;
        }
        Some((format!("{prefix} {}", c.text), dpi_tone_color(p, &c.kind)))
    }

    pub(in crate::app) fn dpi_native_result_blocks(&self, p: &Palette) -> Vec<ResultBlockKind> {
        let mut blocks: Vec<ResultBlockKind> = Vec::new();
        let Some(rep) = &self.dpi_report else {
            return blocks;
        };
        let ru = self.settings.lang == "ru";

        // ---- Test 0: network and system ----------------------------------
        if let Some(info) = &rep.net {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Сеть и система", "Network and system"),
            });
            let ip_txt = |v: &Option<String>| {
                v.clone().unwrap_or_else(|| {
                    self.lv("недоступен", "unavailable").to_string()
                })
            };
            let ttlb = |v: &Option<u32>| -> Option<(String, Color32)> {
                v.map(|ms| (format!("{ms} ms"), p.text_secondary))
            };
            // IPv4
            let mut v4_status = Vec::new();
            let mut v4_detail = String::new();
            if let Some(v4) = &info.v4 {
                if v4.timed_out {
                    v4_status.push((self.lv("timeout", "timeout").to_string(), p.error));
                }
                if let Some((s, col)) = ttlb(&v4.ttlb_ms) {
                    v4_status.push((format!("TTLB {s}"), col));
                }
                let mut parts: Vec<String> = Vec::new();
                if let Some(sn) = &v4.subnet {
                    parts.push(format!("{}: {sn}", self.lv("Подсеть", "Subnet")));
                }
                v4_detail = parts.join(" · ");
            }
            blocks.push(result_row_block(
                self.lv("Внешний IPv4", "External IPv4"),
                v4_status,
                if v4_detail.is_empty() {
                    ip_txt(&info.ipv4)
                } else {
                    format!("{} · {v4_detail}", ip_txt(&info.ipv4))
                },
            ));
            // IPv6
            let mut v6_status = Vec::new();
            let mut v6_detail = String::new();
            if let Some(v6) = &info.v6 {
                if v6.timed_out {
                    v6_status.push((self.lv("timeout", "timeout").to_string(), p.error));
                }
                if let Some((s, col)) = ttlb(&v6.ttlb_ms) {
                    v6_status.push((format!("TTLB {s}"), col));
                }
                if let Some(sn) = &v6.subnet {
                    v6_detail = format!("{}: {sn}", self.lv("Подсеть", "Subnet"));
                }
            }
            blocks.push(result_row_block(
                self.lv("Внешний IPv6", "External IPv6"),
                v6_status,
                if v6_detail.is_empty() {
                    ip_txt(&info.ipv6)
                } else {
                    format!("{} · {v6_detail}", ip_txt(&info.ipv6))
                },
            ));
            // Org / Location (from Team Cymru).
            let org_line = |v: &dpi_native::IpInfo| -> Option<String> {
                match (&v.org, &v.asn) {
                    (Some(o), Some(a)) if !o.is_empty() => Some(format!("{o} (AS{a})")),
                    (Some(o), _) if !o.is_empty() => Some(o.clone()),
                    (_, Some(a)) => Some(format!("AS{a}")),
                    _ => None,
                }
            };
            let v4_org = info.v4.as_ref().and_then(org_line);
            let v6_org = info.v6.as_ref().and_then(org_line);
            let org_txt = match (&v4_org, &v6_org) {
                (Some(a), Some(b)) if a != b => {
                    format!("{a} (v4) · {b} (v6)")
                }
                (Some(a), _) => a.clone(),
                (_, Some(b)) => b.clone(),
                _ => "—".to_string(),
            };
            blocks.push(result_row_block(
                self.lv("Провайдер (Org)", "Provider (Org)"),
                Vec::new(),
                org_txt,
            ));
            let cc_line = |v: &dpi_native::IpInfo| v.cc.clone().filter(|c| !c.is_empty());
            let v4_cc = info.v4.as_ref().and_then(cc_line);
            let v6_cc = info.v6.as_ref().and_then(cc_line);
            let cc_txt = match (&v4_cc, &v6_cc) {
                (Some(a), Some(b)) if a != b => format!("{a} (v4) · {b} (v6)"),
                (Some(a), _) => a.clone(),
                (_, Some(b)) => b.clone(),
                _ => "—".to_string(),
            };
            blocks.push(result_row_block(
                self.lv("Расположение", "Location"),
                Vec::new(),
                cc_txt,
            ));

            // System DNS.
            let sys = &info.system;
            if let Some(os) = &sys.os {
                blocks.push(result_row_block(
                    self.lv("ОС", "OS"),
                    Vec::new(),
                    os.clone(),
                ));
            }
            if !info.dns.is_empty() {
                let doh = &sys.doh;
                let mut marked: Vec<String> = info
                    .dns
                    .iter()
                    .map(|ip| {
                        if doh.iter().any(|d| d == ip) {
                            format!("{ip} (DoH)")
                        } else {
                            ip.clone()
                        }
                    })
                    .collect();
                if marked.is_empty() {
                    marked = info.dns.clone();
                }
                let mut tail = String::new();
                if let Some(name) = &sys.active_name {
                    tail = format!(" ({name})");
                }
                blocks.push(result_row_block(
                    self.lv("Системный DNS", "System DNS"),
                    Vec::new(),
                    format!("{}{tail}", marked.join(", ")),
                ));
            }
            if let (Some(name), Some(ip)) = (&sys.active_name, &sys.active_ip) {
                blocks.push(result_row_block(
                    self.lv("Активный интерфейс", "Active interface"),
                    Vec::new(),
                    format!("{ip} ({name})"),
                ));
            }
            if !sys.other_static.is_empty() {
                let mut order: Vec<String> = Vec::new();
                let mut by_name: std::collections::HashMap<String, Vec<String>> =
                    std::collections::HashMap::new();
                for (ip, name) in &sys.other_static {
                    if !by_name.contains_key(name) {
                        order.push(name.clone());
                    }
                    by_name.entry(name.clone()).or_default().push(ip.clone());
                }
                let doh = &sys.doh;
                for (k, name) in order.iter().enumerate() {
                    let ips: Vec<String> = by_name
                        .get(name)
                        .map(|v| {
                            v.iter()
                                .map(|ip| {
                                    if doh.iter().any(|d| d == ip) {
                                        format!("{ip} (DoH)")
                                    } else {
                                        ip.clone()
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let title = if k == 0 {
                        self.lv("Неактивные DNS", "Inactive DNS").to_string()
                    } else {
                        String::new()
                    };
                    blocks.push(result_row_block(
                        title,
                        Vec::new(),
                        format!("{} ({name})", ips.join(", ")),
                    ));
                }
            }
            if let Some(up) = &sys.upstream {
                let label = sys
                    .upstream_label
                    .clone()
                    .unwrap_or_else(|| self.lv("Резолвер роутера", "Router resolver").to_string());
                blocks.push(result_row_block(label, Vec::new(), up.clone()));
            }
            if info.bypass.is_empty() {
                let st = self.lv("не обнаружен", "not detected");
                blocks.push(result_row_block(
                    self.lv("Локальный обход DPI / VPN", "Local DPI bypass / VPN"),
                    vec![(st.to_string(), p.success)],
                    "",
                ));
            } else {
                let st = self.lv("обнаружен", "detected");
                blocks.push(result_row_block(
                    self.lv("Локальный обход DPI / VPN", "Local DPI bypass / VPN"),
                    vec![(st.to_string(), p.warning)],
                    info.bypass.join(", "),
                ));
            }
            if info.no_public_ip {
                let txt = self.lv(
                    "Не удалось определить внешний IP-адрес (ни IPv4, ни IPv6). Проверьте подключение к сети.",
                    "Could not determine the external IP address (neither IPv4 nor IPv6). Check the network connection.",
                );
                blocks.push(result_muted_block(txt, p));
                blocks.push(ResultBlockKind::Gap(4.0));
            }
        }

        // ---- Test 1: DNS availability ------------------------------------
        if let Some(dns) = &rep.dns {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Доступность DNS", "DNS availability"),
            });
            let udp = format!("{}/{} UDP", dns.udp_ok, dns.udp_total);
            let doh = format!("{}/{} DoH", dns.doh_ok, dns.doh_total);
            let dot = format!("{}/{} DoT", dns.dot_ok, dns.dot_total);
            let mut statuses = vec![(doh, dpi_ratio_color(p, dns.doh_ok, dns.doh_total))];
            if dns.dot_total > 0 {
                statuses.push((dot, dpi_ratio_color(p, dns.dot_ok, dns.dot_total)));
            }
            statuses.push((udp, dpi_ratio_color(p, dns.udp_ok, dns.udp_total)));
            blocks.push(result_row_block(
                self.lv("DNS доступность", "DNS availability"),
                statuses,
                "",
            ));
            // Resolver hijack.
            let hijack_status: Vec<(String, Color32)> = if dns.hijacked_brands.is_empty() {
                vec![("—".to_string(), p.text_secondary)]
            } else if dns.resolvers_total > 0 && dns.hijacked_brands.len() >= dns.resolvers_total {
                vec![(self.lv("Все", "All").to_string(), p.error)]
            } else {
                vec![(dns.hijacked_brands.join(", "), p.error)]
            };
            blocks.push(result_row_block(
                self.lv("Подмена резолвера", "Resolver substitution"),
                hijack_status,
                "",
            ));
            // Answer substitution.
            if dns.subst_total > 0 {
                if dns.fakeip_sub > 0 {
                    let txt = if ru {
                        format!("у {}/{} UDP", dns.fakeip_sub, dns.subst_total)
                    } else {
                        format!("{}/{} UDP", dns.fakeip_sub, dns.subst_total)
                    };
                    blocks.push(result_row_block(
                        self.lv("FakeIP ответов", "FakeIP responses"),
                        vec![(txt, p.warning)],
                        "",
                    ));
                }
                let rest = dns.subst_sub.saturating_sub(dns.fakeip_sub);
                if rest > 0 {
                    let txt = if ru {
                        format!("у {}/{} UDP", rest, dns.subst_total)
                    } else {
                        format!("{}/{} UDP", rest, dns.subst_total)
                    };
                    let col = if rest == dns.subst_total { p.error } else { p.warning };
                    blocks.push(result_row_block(
                        self.lv("Подмена ответов", "Answer substitution"),
                        vec![(txt, col)],
                        "",
                    ));
                } else if dns.fakeip_sub == 0 {
                    let txt = format!("0/{} UDP", dns.subst_total);
                    blocks.push(result_row_block(
                        self.lv("Подмена ответов", "Answer substitution"),
                        vec![(txt, p.success)],
                        "",
                    ));
                }
            }
            if dns.subst_sub > 0 {
                let (title, body) = if dns.top_stub_fakeip {
                    (
                        self.lv(
                            "DNS-ответы содержат FakeIP",
                            "DNS responses contain FakeIP",
                        )
                        .to_string(),
                        self.lv(
                            "Для честной оценки DNS отключите прокси/FakeIP на время проверки.",
                            "Disable the proxy/FakeIP during the check for an honest DNS assessment.",
                        )
                        .to_string(),
                    )
                } else {
                    let stub_txt = match &dns.top_stub {
                        Some(ip) => {
                            if ru {
                                format!(" IP-адрес заглушки провайдера — {ip}.")
                            } else {
                                format!(" Provider stub IP address — {ip}.")
                            }
                        }
                        None => String::new(),
                    };
                    if ru {
                        (
                            "Ваш интернет-провайдер перехватывает DNS-запросы".to_string(),
                            format!(
                                "Провайдер подменяет ответы UDP DNS на заглушки или ложные NXDOMAIN/EMPTY/TIMEOUT.{stub_txt} Рекомендация: настройте DoH на устройстве/роутере, если еще не сделали этого."
                            ),
                        )
                    } else {
                        (
                            "Your ISP intercepts DNS queries".to_string(),
                            format!(
                                "The provider substitutes UDP DNS responses with stubs or fake NXDOMAIN/EMPTY/TIMEOUT.{stub_txt} Recommendation: configure DoH on your device/router if you haven't already."
                            ),
                        )
                    }
                };
                blocks.push(result_row_block(
                    title,
                    Vec::new(),
                    body,
                ));
            }
            // Provider table.
            for prov in &dns.providers {
                let mut st: Vec<(String, Color32)> = Vec::new();
                for c in &prov.doh {
                    if let Some(x) = Self::dns_cell_status("DoH", c, p) {
                        st.push(x);
                    }
                }
                for c in &prov.dot {
                    if let Some(x) = Self::dns_cell_status("DoT", c, p) {
                        st.push(x);
                    }
                }
                for c in &prov.udp {
                    if let Some(x) = Self::dns_cell_status("UDP", c, p) {
                        st.push(x);
                    }
                }
                let subst_prefix = self.lv("подмена", "subst");
                for c in &prov.subst {
                    if let Some(x) = Self::dns_cell_status(&subst_prefix, c, p) {
                        st.push(x);
                    }
                }
                if st.is_empty() {
                    st.push(("—".to_string(), p.text_secondary));
                }
                let egress: Vec<String> = prov
                    .egress
                    .iter()
                    .map(|c| c.text.clone())
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                let detail = if egress.is_empty() {
                    String::new()
                } else {
                    if ru {
                        format!("Реальный UDP резолвер: {}", egress.join(" · "))
                    } else {
                        format!("Real UDP resolver: {}", egress.join(" · "))
                    }
                };
                blocks.push(result_row_block(prov.name.clone(), st, detail));
            }
        }

        // ---- Test 2: domains ----------------------------------------------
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
                        dpi_tone_color(p, &r.http_kind),
                    ),
                    (
                        format!("TLS 1.2 {}", r.tls12),
                        dpi_tone_color(p, &r.tls12_kind),
                    ),
                    (
                        format!("TLS 1.3 {}", r.tls13),
                        dpi_tone_color(p, &r.tls13_kind),
                    ),
                ];
                let detail = if r.detail.trim().is_empty() {
                    r.ip.clone()
                } else {
                    format!("{} · {}", r.ip, r.detail.replace('\n', " · "))
                };
                blocks.push(result_row_block(r.domain.clone(), statuses, detail));
            }
            // DNS resolver notes (mirrors upstream "ИНФОРМАЦИЯ О DNS РЕЗОЛВЕ").
            let stub_total: usize = dom.isp_stubs.iter().map(|(_, n)| *n).sum();
            let local_total: usize = dom.local_stubs.iter().map(|(_, n)| *n).sum();
            if dom.fakeip_stub_count > 0
                || stub_total > 0
                || local_total > 0
                || dom.real_dns_fail > 0
            {
                blocks.push(result_row_block(
                    self.lv("DNS-резолвер", "DNS resolver"),
                    Vec::new(),
                    "",
                ));
                if dom.fakeip_stub_count > 0 {
                    let detail = if ru {
                        format!(
                            "Трафик перехватывается Fake-IP: у {} доменов",
                            dom.fakeip_stub_count
                        )
                    } else {
                        format!(
                            "Traffic is intercepted by Fake-IP: {} domains",
                            dom.fakeip_stub_count
                        )
                    };
                    blocks.push(result_row_block(
                        self.lv("Fake-IP", "Fake-IP"),
                        vec![(self.lv("Обнаружено", "Detected").to_string(), p.warning)],
                        detail,
                    ));
                }
                if stub_total > 0 {
                    let ips: Vec<&str> = dom.isp_stubs.iter().map(|(ip, _)| ip.as_str()).collect();
                    let detail = if ips.len() <= 3 {
                        if ru {
                            format!(
                                "DNS вернул IP заглушки провайдера ({}): у {stub_total} доменов",
                                ips.join(", ")
                            )
                        } else {
                            format!(
                                "DNS returned provider stub IPs ({}): {stub_total} domains",
                                ips.join(", ")
                            )
                        }
                    } else if ru {
                        format!("DNS вернул IP заглушки провайдера: у {stub_total} доменов")
                    } else {
                        format!("DNS returned provider stub IPs: {stub_total} domains")
                    };
                    blocks.push(result_row_block(
                        self.lv("Заглушка провайдера", "ISP stub"),
                        vec![(self.lv("DNS FAKE", "DNS FAKE").to_string(), p.error)],
                        detail,
                    ));
                }
                if local_total > 0 {
                    let ips: Vec<&str> = dom.local_stubs.iter().map(|(ip, _)| ip.as_str()).collect();
                    let detail = if ips.len() <= 3 {
                        if ru {
                            format!(
                                "DNS вернул локальные IP (AdGuard/hosts/Pi-hole?): ({}): у {local_total} доменов",
                                ips.join(", ")
                            )
                        } else {
                            format!(
                                "DNS returned local IPs (AdGuard/hosts/Pi-hole?): ({}): {local_total} domains",
                                ips.join(", ")
                            )
                        }
                    } else if ru {
                        format!(
                            "DNS вернул локальные IP (AdGuard/hosts/Pi-hole?): у {local_total} доменов"
                        )
                    } else {
                        format!(
                            "DNS returned local IPs (AdGuard/hosts/Pi-hole?): {local_total} domains"
                        )
                    };
                    blocks.push(result_row_block(
                        self.lv("Локальный IP", "Local IP"),
                        vec![(self.lv("LOCAL IP", "LOCAL IP").to_string(), p.warning)],
                        detail,
                    ));
                }
                if dom.real_dns_fail > 0 {
                    let detail = if ru {
                        if dom.real_dns_fail == 1 {
                            "У 1 сайта обнаружен DNS FAIL".to_string()
                        } else {
                            format!("У {} сайтов обнаружен DNS FAIL", dom.real_dns_fail)
                        }
                    } else if dom.real_dns_fail == 1 {
                        "DNS FAIL detected on 1 site".to_string()
                    } else {
                        format!("DNS FAIL detected on {} sites", dom.real_dns_fail)
                    };
                    blocks.push(result_row_block(
                        self.lv("DNS FAIL", "DNS FAIL"),
                        vec![(self.lv("Не разрешились", "Unresolved").to_string(), p.error)],
                        detail,
                    ));
                }
                if stub_total > 0 || dom.real_dns_fail > 0 {
                    let txt = self.lv(
                        "Рекомендация: настройте DoH на вашем устройстве и роутере. После настройки сбросьте кеш DNS: ipconfig /flushdns.",
                        "Recommendation: configure DoH on your device and router. After that, flush the DNS cache: ipconfig /flushdns.",
                    );
                    blocks.push(result_muted_block(txt, p));
                    blocks.push(ResultBlockKind::Gap(4.0));
                }
            }
        }

        // ---- Test 3: TCP 16–20 KB ----------------------------------------
        if let Some(tcp) = &rep.tcp16 {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("TCP 16–20 KB", "TCP 16–20 KB"),
            });
            let ok = format!("OK {}/{}", tcp.ok, tcp.total);
            let drops = format!("{} {}", self.lv("блок.", "blocked"), tcp.blocked);
            let mixed = format!("{} {}", self.lv("смеш.", "mixed"), tcp.mixed);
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
                let col = dpi_tone_color(p, &r.kind);
                let detail = format!("{}:{} — {}", r.ip, r.port, r.detail);
                blocks.push(result_row_block(
                    format!("{} · {} · {}", r.id, r.provider, r.asn),
                    vec![(r.status.clone(), col)],
                    detail,
                ));
            }
        }

        // ---- Test 4: whitelist SNI ---------------------------------------
        if let Some(sni) = &rep.sni {
            blocks.push(ResultBlockKind::SectionTitle {
                text: self.lv("Белые SNI", "Whitelist SNI"),
            });
            // Older history entries did not store the counters; fall back to
            // the groups themselves so that they still render sensibly.
            let detected_as = if sni.detected_as > 0 {
                sni.detected_as
            } else {
                sni.groups.len()
            };
            let found_as = if sni.found_as > 0 {
                sni.found_as
            } else {
                sni.groups.iter().filter(|g| !g.found.is_empty()).count()
            };
            if sni.no_blocked_as && detected_as == 0 {
                blocks.push(result_muted_block(
                    self.lv(
                        "Ни одна AS не заблокирована — перебор SNI не нужен.",
                        "No AS is blocked — no need to search for SNI.",
                    ),
                    p,
                ));
                blocks.push(ResultBlockKind::Gap(4.0));
            } else if detected_as == 0 {
                blocks.push(result_muted_block(
                    self.lv(
                        "Нет целей с портом 443 для теста белых SNI.",
                        "No targets on port 443 for the whitelist SNI test.",
                    ),
                    p,
                ));
                blocks.push(ResultBlockKind::Gap(4.0));
            } else {
                if found_as > 0 {
                    let txt = if ru {
                        format!(
                            "Найдено белых SNI: у {} из {} заблокированных AS",
                            found_as, detected_as
                        )
                    } else {
                        format!(
                            "Whitelist SNI found: {} of {} blocked AS",
                            found_as, detected_as
                        )
                    };
                    blocks.push(result_row_block(
                        self.lv("Итог", "Verdict"),
                        vec![(txt, p.success)],
                        "",
                    ));
                } else {
                    let txt = if ru {
                        format!(
                            "Белые SNI не найдены ни для одной из {} заблокированных AS",
                            detected_as
                        )
                    } else {
                        format!(
                            "No whitelist SNI found for any of {} blocked AS",
                            detected_as
                        )
                    };
                    blocks.push(result_row_block(
                        self.lv("Итог", "Verdict"),
                        vec![(txt, p.warning)],
                        "",
                    ));
                }
                let found_lbl = self.lv("Найден", "Found");
                let ban_lbl = self.lv("Бан/рейт-лимит", "Ban/rate limit");
                let none_lbl = self.lv("Не найден", "Not found");
                for g in &sni.groups {
                    let title = format!("{} · {} ({})", g.provider, g.asn, g.ip);
                    match g.status.as_str() {
                        "found" => {
                            let mut pieces: Vec<String> = Vec::new();
                            for (i, name) in g.found.iter().enumerate() {
                                let note = g
                                    .found_notes
                                    .get(i)
                                    .map(|s| s.trim())
                                    .filter(|s| !s.is_empty());
                                match note {
                                    Some(n) => pieces.push(format!("{name} {n}")),
                                    None => pieces.push(name.clone()),
                                }
                            }
                            let mut detail = pieces.join(", ");
                            if g.ban_after {
                                detail.push_str(&format!(
                                    " · {}",
                                    self.lv("бан после", "ban after")
                                ));
                            }
                            blocks.push(result_row_block(
                                title,
                                vec![(found_lbl.to_string(), p.success)],
                                detail,
                            ));
                        }
                        "ban" => {
                            let detail = if g.ban_detail.trim().is_empty() {
                                self.lv("все заблокированы", "all blocked").to_string()
                            } else {
                                format!("({})", g.ban_detail)
                            };
                            blocks.push(result_row_block(
                                title,
                                vec![(ban_lbl.to_string(), p.warning)],
                                detail,
                            ));
                        }
                        _ => {
                            blocks.push(result_row_block(
                                title,
                                vec![(none_lbl.to_string(), p.error)],
                                self.lv("все заблокированы", "all blocked").to_string(),
                            ));
                        }
                    }
                }
            }
        }

        // ---- Test 5: Telegram --------------------------------------------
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
                vec![(verdict.to_string(), vcol)],
                "",
            ));
            let dc_col = if tg.dc_ok == tg.dc_total {
                p.success
            } else if tg.dc_ok == 0 {
                p.error
            } else {
                p.warning
            };
            let dc_status = format!("ОК {}/{}", tg.dc_ok, tg.dc_total);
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
            if tg.dc_ok < tg.dc_total && tg.verdict != "ok" {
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
                "{} · {} {} {} · {} · {:.1} {}{}",
                self.lv("ср.", "avg"),
                dpi_native::format_speed(tg.download.avg_bps),
                self.lv("пик", "peak"),
                dpi_native::format_speed(tg.download.peak_bps),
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
                "{} · {} {} {} · {} · {:.1} {}{}",
                self.lv("ср.", "avg"),
                dpi_native::format_speed(tg.upload.avg_bps),
                self.lv("пик", "peak"),
                dpi_native::format_speed(tg.upload.peak_bps),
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
