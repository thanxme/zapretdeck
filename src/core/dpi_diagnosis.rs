//! Pure recommendation rules for the native DPI diagnostics page (2.4).
//!
//! The module converts a `NativeReport` plus the current system context into a
//! list of safe, explainable recommendations. No I/O, no UI: the app only
//! renders the result and maps `FixKind` to existing actions.

use super::dns_fix::DnsEnvSnapshot;
use crate::dpi_native::NativeReport;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecId {
    NoInternet,
    Doh,
    DohNoAdapter,
    DohProtected,
    DohStatic,
    DohUnsupported,
    BypassStart,
    BypassTune,
    Sni,
    Telegram,
    FakeIp,
    Conflicts,
    Hosts,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecSeverity {
    Action,
    Warning,
}

impl RecSeverity {
    pub fn tag_ru(self) -> &'static str {
        match self {
            RecSeverity::Action => "ДЕЙСТВИЕ",
            RecSeverity::Warning => "ПРЕДУПРЕЖДЕНИЕ",
        }
    }
    pub fn tag_en(self) -> &'static str {
        match self {
            RecSeverity::Action => "ACTION",
            RecSeverity::Warning => "WARNING",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixKind {
    EnableDoh,
    OpenDnsSettings,
    UpdateHosts,
    OpenHosts,
    RestoreHosts,
    OpenProcesses,
    Dismiss,
    StartBypass,
    PickStrategy,
    OpenStrategies,
    OpenTelegram,
    RelaunchAdmin,
    OpenNetworkSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecActionStyle {
    Primary,
    Normal,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecAction {
    pub kind: FixKind,
    pub style: RecActionStyle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recommendation {
    pub id: RecId,
    pub severity: RecSeverity,
    pub title_ru: String,
    pub title_en: String,
    pub why_ru: String,
    pub why_en: String,
    pub effect_ru: String,
    pub effect_en: String,
    pub actions: Vec<RecAction>,
    /// Whether this recommendation is a step in the fix wizard.
    pub wizard: bool,
}

impl Recommendation {
    pub fn title(&self, ru: bool) -> &str {
        if ru {
            &self.title_ru
        } else {
            &self.title_en
        }
    }
    pub fn why(&self, ru: bool) -> &str {
        if ru {
            &self.why_ru
        } else {
            &self.why_en
        }
    }
    pub fn effect(&self, ru: bool) -> &str {
        if ru {
            &self.effect_ru
        } else {
            &self.effect_en
        }
    }
    pub fn tag(&self, ru: bool) -> &'static str {
        if ru {
            self.severity.tag_ru()
        } else {
            self.severity.tag_en()
        }
    }
    pub fn primary(&self) -> Option<RecAction> {
        self.actions
            .iter()
            .copied()
            .find(|a| a.style == RecActionStyle::Primary)
            .or_else(|| {
                self.actions
                    .iter()
                    .copied()
                    .find(|a| a.style == RecActionStyle::Normal)
            })
    }
}

/// Local system context collected once per report (or after an action).
#[derive(Clone, Debug, Default)]
pub struct RecContext {
    pub bypass_running: bool,
    pub running_strategy: Option<String>,
    pub selected_strategy: Option<String>,
    pub is_admin: bool,
    pub hosts_outdated: bool,
    pub hosts_conflicts: usize,
    pub has_hosts_backups: bool,
    pub dns: DnsEnvSnapshot,
}

fn rec(
    id: RecId,
    severity: RecSeverity,
    title_ru: impl Into<String>,
    title_en: impl Into<String>,
    why_ru: impl Into<String>,
    why_en: impl Into<String>,
    effect_ru: impl Into<String>,
    effect_en: impl Into<String>,
    actions: Vec<RecAction>,
    wizard: bool,
) -> Recommendation {
    Recommendation {
        id,
        severity,
        title_ru: title_ru.into(),
        title_en: title_en.into(),
        why_ru: why_ru.into(),
        why_en: why_en.into(),
        effect_ru: effect_ru.into(),
        effect_en: effect_en.into(),
        actions,
        wizard,
    }
}

fn act(kind: FixKind, style: RecActionStyle) -> RecAction {
    RecAction { kind, style }
}

fn tg_status_ru(code: &str) -> &'static str {
    match code {
        "ok" => "ОК",
        "slow" => "медленно",
        "stalled" => "застой",
        "blocked" => "недоступно",
        "error" => "ошибка",
        _ => "нет данных",
    }
}

fn tg_status_en(code: &str) -> &'static str {
    match code {
        "ok" => "OK",
        "slow" => "slow",
        "stalled" => "stalled",
        "blocked" => "blocked",
        "error" => "error",
        _ => "no data",
    }
}

/// Builds the recommendation list in a fixed, readable order:
/// connectivity / DNS → bypass → SNI → Telegram → conflicts → hosts → admin.
pub fn build_recommendations(rep: &NativeReport, ctx: &RecContext) -> Vec<Recommendation> {
    let mut out: Vec<Recommendation> = Vec::new();
    let mut need_admin = false;

    // ---- No internet -----------------------------------------------------
    if let Some(net) = &rep.net {
        if net.no_public_ip || (net.ipv4.is_none() && net.ipv6.is_none()) {
            out.push(rec(
                RecId::NoInternet,
                RecSeverity::Warning,
                "Нет доступа в интернет",
                "No internet access",
                "Не удалось определить внешний IP-адрес (ни IPv4, ни IPv6). Проверьте подключение к сети.",
                "Could not determine the external IP address (neither IPv4 nor IPv6). Check the network connection.",
                "DNS и обход не меняем, пока сеть недоступна.",
                "DNS and bypass settings are left untouched while the network is down.",
                vec![act(FixKind::OpenNetworkSettings, RecActionStyle::Normal)],
                false,
            ));
        }
    }

    // ---- DNS hijack / UDP DNS failure -----------------------------------
    if let Some(dns) = &rep.dns {
        let udp_down = dns.udp_total > 0 && dns.udp_ok == 0;
        let hijacked = !dns.hijack.is_empty() || !dns.hijacked_brands.is_empty();
        let other_subst = dns.subst_sub.saturating_sub(dns.fakeip_sub);
        if dns.fakeip_sub > 0 {
            let why_ru = format!(
                "IP-адреса из диапазона Fake-IP (198.18.0.0/15) обнаружены у {} из {} проверенных UDP-резолверов. Так работают прокси и VPN с Fake-IP (xray/sing-box в режиме TUN, Happ и др.) или фильтрация провайдера. Источник — «Доступность DNS».",
                dns.fakeip_sub, dns.subst_total
            );
            let why_en = format!(
                "Fake-IP range addresses (198.18.0.0/15) were found on {} of {} tested UDP resolvers. This is how proxies and VPNs with Fake-IP work (xray/sing-box in TUN mode, Happ, etc.) or how an ISP filters DNS. Source — “DNS availability”.",
                dns.fakeip_sub, dns.subst_total
            );
            out.push(rec(
                RecId::FakeIp,
                RecSeverity::Warning,
                "DNS-ответы перехватывает Fake-IP",
                "DNS responses are intercepted by Fake-IP",
                why_ru,
                why_en,
                "Настройки DNS не меняем. Для точной диагностики DNS отключите прокси/Fake-IP на время проверки.",
                "DNS settings are left untouched. For accurate DNS diagnostics, disable the proxy/Fake-IP during the check.",
                vec![act(FixKind::Dismiss, RecActionStyle::Normal)],
                false,
            ));
        }
        if hijacked || udp_down || other_subst > 0 {
            let first_hijack = dns
                .hijack
                .first()
                .or_else(|| dns.hijacked_brands.first())
                .cloned()
                .unwrap_or_default();
            if ctx.dns.adapter.is_none() {
                out.push(rec(
                    RecId::DohNoAdapter,
                    RecSeverity::Warning,
                    "Не найден активный сетевой адаптер",
                    "No active network adapter found",
                    "Не удалось определить физический адаптер с выходом в интернет (Ethernet или Wi‑Fi).",
                    "Could not find a physical adapter with internet access (Ethernet or Wi‑Fi).",
                    "Проверьте подключение к сети; DNS менять не будем.",
                    "Check the network connection; DNS will not be changed.",
                    vec![act(FixKind::OpenNetworkSettings, RecActionStyle::Normal)],
                    false,
                ));
            } else if ctx.dns.domain_joined || ctx.dns.vpn_active {
                let why_ru = if ctx.dns.domain_joined {
                    "Компьютер входит в домен: DNS управляется организацией. Автоматическая замена сломает доступ к внутренним ресурсам."
                } else {
                    "Активен VPN или туннельный адаптер: он использует собственный DNS. Автоматически менять DNS нельзя — возможны утечка запросов или поломка внутренних ресурсов."
                };
                let why_en = if ctx.dns.domain_joined {
                    "This computer is joined to a domain: DNS is managed by the organization. Automatic replacement would break internal resources."
                } else {
                    "A VPN or tunnel adapter is active and uses its own DNS. Automatic DNS changes are not safe: queries may leak or internal resources may break."
                };
                out.push(rec(
                    RecId::DohProtected,
                    RecSeverity::Warning,
                    "DNS управляется организацией или VPN",
                    "DNS is managed by your organization or VPN",
                    why_ru,
                    why_en,
                    "Оставьте DNS как есть. При необходимости настройте его вручную в параметрах Windows.",
                    "Leave DNS as is. If needed, change it manually in Windows settings.",
                    vec![act(FixKind::OpenDnsSettings, RecActionStyle::Normal)],
                    false,
                ));
            } else if ctx.dns.static_dns {
                out.push(rec(
                    RecId::DohStatic,
                    RecSeverity::Warning,
                    "DNS уже настроен вручную",
                    "DNS is already configured manually",
                    "На адаптере заданы статические DNS-серверы (например, Pi‑hole, AdGuard Home или корпоративные). Автоматическая замена отключена, чтобы не нарушить вашу схему.",
                    "The adapter has static DNS servers configured (for example Pi‑hole, AdGuard Home or corporate DNS). Automatic replacement is disabled to keep your setup intact.",
                    "Оставьте как есть или измените DNS вручную в параметрах Windows.",
                    "Leave it as is or change DNS manually in Windows settings.",
                    vec![act(FixKind::OpenDnsSettings, RecActionStyle::Normal)],
                    false,
                ));
            } else if !ctx.dns.doh_supported {
                out.push(rec(
                    RecId::DohUnsupported,
                    RecSeverity::Warning,
                    "Для автоматического DoH нужна Windows 11",
                    "Automatic DoH requires Windows 11",
                    "Встроенный DNS-over-HTTPS недоступен в этой версии Windows (нужны Windows 11 или Server 2022).",
                    "Built-in DNS-over-HTTPS is not available in this Windows version (Windows 11 or Server 2022 is required).",
                    "Можно сменить DNS вручную в параметрах Windows или включить защищённый DNS в браузере; автоматически менять настройки не будем.",
                    "You can change DNS manually in Windows settings or enable secure DNS in your browser; settings will not be changed automatically.",
                    vec![act(FixKind::OpenDnsSettings, RecActionStyle::Normal)],
                    false,
                ));
            } else {
                let adapter_name = ctx
                    .dns
                    .adapter
                    .as_ref()
                    .map(|a| a.name.as_str())
                    .unwrap_or("");
                let (why_ru, why_en) = if hijacked && !first_hijack.is_empty() {
                    (
                        format!("DNS-ответы подменяются: {first_hijack}. Источник — «Доступность DNS»."),
                        format!("DNS responses are substituted: {first_hijack}. Source — “DNS availability”."),
                    )
                } else if other_subst > 0 {
                    (
                        format!(
                            "UDP-резолверы отдают подменённые ответы: {other_subst} из {} проверенных. Источник — «Доступность DNS».",
                            dns.subst_total
                        ),
                        format!(
                            "UDP resolvers return substituted answers: {other_subst} of {} tested. Source — “DNS availability”.",
                            dns.subst_total
                        ),
                    )
                } else {
                    (
                        format!(
                            "UDP DNS недоступен ({}/{}), при этом DoH отвечает. Источник — «Доступность DNS».",
                            dns.udp_ok, dns.udp_total
                        ),
                        format!(
                            "UDP DNS is unavailable ({}/{}), while DoH answers. Source — “DNS availability”.",
                            dns.udp_ok, dns.udp_total
                        ),
                    )
                };
                out.push(rec(
                    RecId::Doh,
                    RecSeverity::Action,
                    "Включить зашифрованный DNS (DoH)",
                    "Enable encrypted DNS (DoH)",
                    why_ru,
                    why_en,
                    format!(
                        "DNS для адаптера «{adapter_name}» будет заменён на выбранный резолвер, DoH включён. Прежние настройки сохраним в бэкап — можно вернуть одной кнопкой."
                    ),
                    format!(
                        "DNS for adapter “{adapter_name}” will be replaced with the selected resolver and DoH enabled. Previous settings are saved to a backup and can be restored with one button."
                    ),
                    vec![act(FixKind::EnableDoh, RecActionStyle::Primary)],
                    true,
                ));
                need_admin = true;
            }
        }
    }

    // ---- Domains / TCP 16–20 KB / SNI -----------------------------------
    let mut bad_domains: Vec<String> = Vec::new();
    if let Some(dom) = &rep.domains {
        for row in &dom.rows {
            let bad = |status: &str, kind: &str| -> bool {
                if !kind.is_empty() {
                    kind != "ok"
                } else {
                    !status.is_empty()
                        && !status.eq_ignore_ascii_case("OK")
                        && !status.eq_ignore_ascii_case("REDIR")
                }
            };
            if bad(&row.http, &row.http_kind)
                || bad(&row.tls12, &row.tls12_kind)
                || bad(&row.tls13, &row.tls13_kind)
            {
                bad_domains.push(row.domain.clone());
            }
        }
    }
    let dom_issue = rep
        .domains
        .as_ref()
        .map(|d| {
            d.blocked > 0
                || d.http_ok < d.total
                || d.tls12_ok < d.total
                || d.tls13_ok < d.total
                || !bad_domains.is_empty()
        })
        .unwrap_or(false);
    let tcp_issue = rep
        .tcp16
        .as_ref()
        .map(|t| t.blocked > 0 || t.mixed > 0 || (t.total > 0 && t.ok < t.total))
        .unwrap_or(false);
    let mut bypass_issue = false;
    if dom_issue || tcp_issue {
        bypass_issue = true;
        let mut why_ru = Vec::new();
        let mut why_en = Vec::new();
        let mut refs_ru: Vec<&str> = Vec::new();
        let mut refs_en: Vec<&str> = Vec::new();
        if dom_issue {
            refs_ru.push("Домены");
            refs_en.push("Domains");
            if bad_domains.is_empty() {
                why_ru.push("Домены доступны не полностью (HTTP/TLS).".to_string());
                why_en.push("Some domains are not fully available (HTTP/TLS).".to_string());
            } else {
                let shown: Vec<String> = bad_domains.iter().take(4).cloned().collect();
                let more = if bad_domains.len() > shown.len() {
                    format!(" (+{})", bad_domains.len() - shown.len())
                } else {
                    String::new()
                };
                why_ru.push(format!("Недоступны домены: {}{more}.", shown.join(", ")));
                why_en.push(format!("Unavailable domains: {}{more}.", shown.join(", ")));
            }
        }
        if let Some(tcp) = &rep.tcp16 {
            if tcp_issue {
                refs_ru.push("TCP 16–20 KB");
                refs_en.push("TCP 16–20 KB");
                let dropped = if tcp.blocked > 0 {
                    tcp.blocked
                } else {
                    tcp.mixed.max(tcp.total.saturating_sub(tcp.ok))
                };
                why_ru.push(format!(
                    "Обрывы TCP 16–20 KB: {} из {}.",
                    dropped, tcp.total
                ));
                why_en.push(format!(
                    "TCP 16–20 KB drops: {} of {}.",
                    dropped, tcp.total
                ));
            }
        }
        let refs_txt_ru = refs_ru.join(", ");
        let refs_txt_en = refs_en.join(", ");
        if !ctx.bypass_running {
            need_admin = true;
            let strategy = ctx
                .selected_strategy
                .clone()
                .unwrap_or_else(|| "—".to_string());
            why_ru.push("Обход сейчас не запущен.".to_string());
            why_en.push("The bypass is not running.".to_string());
            why_ru.push(format!("Источник: {refs_txt_ru}."));
            why_en.push(format!("Source: {refs_txt_en}."));
            out.push(rec(
                RecId::BypassStart,
                RecSeverity::Action,
                "Запустить обход и подобрать стратегию",
                "Start the bypass and pick a strategy",
                why_ru.join(" "),
                why_en.join(" "),
                format!(
                    "Обход запустится с выбранной стратегией {strategy}. Если домены останутся недоступны, запустите подбор стратегии (≈ 5 минут)."
                ),
                format!(
                    "The bypass will start with the selected strategy {strategy}. If domains remain unavailable, run the strategy finder (≈ 5 minutes)."
                ),
                vec![
                    act(FixKind::StartBypass, RecActionStyle::Primary),
                    act(FixKind::PickStrategy, RecActionStyle::Normal),
                ],
                true,
            ));
        } else {
            need_admin = true;
            let strategy = ctx
                .running_strategy
                .clone()
                .unwrap_or_else(|| "—".to_string());
            why_ru.push(format!("Обход уже запущен ({strategy}), но ограничения остаются."));
            why_en.push(format!("The bypass is already running ({strategy}), but restrictions remain."));
            why_ru.push(format!("Источник: {refs_txt_ru}."));
            why_en.push(format!("Source: {refs_txt_en}."));
            out.push(rec(
                RecId::BypassTune,
                RecSeverity::Action,
                "Подобрать стратегию заново",
                "Pick a strategy again",
                why_ru.join(" "),
                why_en.join(" "),
                "Подбор проверит стратегии и предложит лучшую для вашей сети; на время теста обход останавливается.",
                "The finder will test strategies and suggest the best one for your network; the bypass is stopped during the test.",
                vec![
                    act(FixKind::PickStrategy, RecActionStyle::Primary),
                    act(FixKind::OpenStrategies, RecActionStyle::Normal),
                ],
                true,
            ));
        }
    }
    if !bypass_issue {
        if let Some(sni) = &rep.sni {
            let found_groups: Vec<&crate::dpi_native::SniGroup> = sni
                .groups
                .iter()
                .filter(|g| !g.found.is_empty())
                .collect();
            if !found_groups.is_empty() {
                need_admin = true;
                let mut parts_ru = Vec::new();
                let mut parts_en = Vec::new();
                for g in found_groups.iter().take(3) {
                    let names = g.found.join(", ");
                    parts_ru.push(format!("{} ({}): {names}", g.asn, g.ip));
                    parts_en.push(format!("{} ({}): {names}", g.asn, g.ip));
                }
                let more = found_groups.len().saturating_sub(3);
                let tail_ru = if more > 0 {
                    format!(" и ещё {more}")
                } else {
                    String::new()
                };
                let tail_en = if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                };
                out.push(rec(
                    RecId::Sni,
                    RecSeverity::Action,
                    format!("Найдены рабочие SNI ({})", found_groups.len()),
                    format!("Working SNI values found ({})", found_groups.len()),
                    format!(
                        "Подобраны SNI для доступа к ограниченным провайдерам: {}{tail_ru}. Источник — «Белые SNI».",
                        parts_ru.join("; ")
                    ),
                    format!(
                        "SNI values were found for access to restricted providers: {}{tail_en}. Source — “Whitelist SNI”.",
                        parts_en.join("; ")
                    ),
                    "Эти SNI можно указать в стратегии обхода; подберите стратегию для вашей сети.",
                    "These SNI values can be used in a bypass strategy; pick a strategy for your network.",
                    vec![
                        act(FixKind::PickStrategy, RecActionStyle::Primary),
                        act(FixKind::OpenStrategies, RecActionStyle::Normal),
                    ],
                    true,
                ));
            }
        }
    }

    // ---- Telegram --------------------------------------------------------
    if let Some(tg) = &rep.telegram {
        let (sev, sec_action) = match tg.verdict.as_str() {
            "blocked" | "error" => (RecSeverity::Action, RecActionStyle::Primary),
            "slow" | "partial" => (RecSeverity::Warning, RecActionStyle::Normal),
            _ => (RecSeverity::Action, RecActionStyle::Primary),
        };
        if matches!(tg.verdict.as_str(), "blocked" | "error" | "slow" | "partial") {
            let (title_ru, title_en) = match tg.verdict.as_str() {
                "blocked" | "error" => (
                    "Telegram недоступен — включите Telegram‑прокси",
                    "Telegram is unavailable — use the Telegram proxy",
                ),
                _ => (
                    "Telegram работает нестабильно",
                    "Telegram is unstable",
                ),
            };
            let v_ru = match tg.verdict.as_str() {
                "blocked" => "НЕДОСТУПНО",
                "error" => "ОШИБКА",
                "slow" => "ЗАМЕДЛЕНИЕ",
                "partial" => "ЧАСТИЧНО",
                _ => "—",
            };
            let v_en = match tg.verdict.as_str() {
                "blocked" => "BLOCKED",
                "error" => "ERROR",
                "slow" => "SLOW",
                "partial" => "PARTIAL",
                _ => "—",
            };
            out.push(rec(
                RecId::Telegram,
                sev,
                title_ru,
                title_en,
                format!(
                    "Итог проверки Telegram: {v_ru}; скачивание — {}, загрузка — {}. Источник — «Telegram».",
                    tg_status_ru(&tg.download.status),
                    tg_status_ru(&tg.upload.status)
                ),
                format!(
                    "Telegram check result: {v_en}; download — {}, upload — {}. Source — “Telegram”.",
                    tg_status_en(&tg.download.status),
                    tg_status_en(&tg.upload.status)
                ),
                "Локальный Telegram‑прокси (tg-ws-proxy) помогает, когда Telegram работает нестабильно; запустите его в разделе «Telegram‑прокси».",
                "The local Telegram proxy (tg-ws-proxy) helps when Telegram is unstable; start it in the “Telegram proxy” section.",
                vec![act(FixKind::OpenTelegram, sec_action)],
                true,
            ));
        }
    }

    // ---- Conflicting software -------------------------------------------
    if let Some(net) = &rep.net {
        let conflicts: Vec<&str> = net
            .bypass
            .iter()
            .map(String::as_str)
            .filter(|t| *t != "zapret")
            .collect();
        if !conflicts.is_empty() {
            let names = conflicts.join(", ");
            out.push(rec(
                RecId::Conflicts,
                RecSeverity::Warning,
                format!("Закрыть конфликтующее ПО: {names}"),
                format!("Close conflicting software: {names}"),
                format!(
                    "Обнаружены запущенные VPN/прокси/другие обходы: {names}. Они могут перехватывать DNS и трафик и искажать проверки. Источник — «Сеть и система»."
                ),
                format!(
                    "Running VPN/proxy/other bypass tools detected: {names}. They may intercept DNS and traffic and distort checks. Source — “Network and system”."
                ),
                "ZapretDeck не закрывает чужие процессы сам — закройте их вручную или продолжите с ними.",
                "ZapretDeck does not close other processes on its own — close them manually or continue with them.",
                vec![
                    act(FixKind::OpenProcesses, RecActionStyle::Normal),
                    act(FixKind::Dismiss, RecActionStyle::Link),
                ],
                true,
            ));
        }
    }

    // ---- hosts -----------------------------------------------------------
    if ctx.hosts_outdated || ctx.hosts_conflicts > 0 {
        need_admin = true;
        let mut why_ru = Vec::new();
        let mut why_en = Vec::new();
        if ctx.hosts_outdated {
            why_ru.push("Файл hosts устарел: доступно обновление официального списка.".to_string());
            why_en.push("The hosts file is outdated: an official list update is available.".to_string());
        }
        if ctx.hosts_conflicts > 0 {
            why_ru.push(format!(
                "В hosts есть записи youtube.com / youtu.be ({}), они могут мешать обходу.",
                ctx.hosts_conflicts
            ));
            why_en.push(format!(
                "hosts contains youtube.com / youtu.be entries ({}), which may interfere with the bypass.",
                ctx.hosts_conflicts
            ));
        }
        let src_ru = if why_ru.is_empty() {
            String::new()
        } else {
            " Источник — «Сеть и система».".to_string()
        };
        let src_en = if why_en.is_empty() {
            String::new()
        } else {
            " Source — “Network and system”.".to_string()
        };
        let mut actions = vec![
            act(FixKind::UpdateHosts, RecActionStyle::Primary),
            act(FixKind::OpenHosts, RecActionStyle::Normal),
        ];
        if ctx.has_hosts_backups {
            actions.push(act(FixKind::RestoreHosts, RecActionStyle::Link));
        }
        out.push(rec(
            RecId::Hosts,
            RecSeverity::Action,
            "Обновить файл hosts",
            "Update the hosts file",
            format!("{}{src_ru}", why_ru.join(" ")),
            format!("{}{src_en}", why_en.join(" ")),
            "Будет добавлен официальный список zapret; текущий файл сохранится в резервной копии — его можно вернуть.",
            "The official zapret list will be added; the current file is saved to a backup and can be restored.",
            actions,
            true,
        ));
    }

    // ---- Administrator rights -------------------------------------------
    if !ctx.is_admin && need_admin {
        out.push(rec(
            RecId::Admin,
            RecSeverity::Warning,
            "Нет прав администратора",
            "Administrator rights are required",
            "Для запуска обхода, подбора стратегии и изменения системных настроек нужны права администратора.",
            "Administrator rights are required to start the bypass, run the strategy finder and change system settings.",
            "Приложение закроется и перезапустится с запросом UAC; текущие результаты проверки сохранятся в истории.",
            "The app will close and restart with a UAC prompt; current check results stay in history.",
            vec![act(FixKind::RelaunchAdmin, RecActionStyle::Primary)],
            false,
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dpi_native::{
        DnsSummary, DomainRow, DomainsSummary, NetInfo, SniGroup, SniSummary, Tcp16Summary,
        TelegramSummary, TgSpeed,
    };

    fn empty_ctx() -> RecContext {
        RecContext {
            bypass_running: false,
            running_strategy: None,
            selected_strategy: Some("general".into()),
            is_admin: true,
            hosts_outdated: false,
            hosts_conflicts: 0,
            has_hosts_backups: false,
            dns: DnsEnvSnapshot {
                adapter: None,
                domain_joined: false,
                vpn_active: false,
                static_dns: false,
                doh_supported: true,
            },
        }
    }

    fn adapter_ctx() -> RecContext {
        let mut c = empty_ctx();
        c.dns.adapter = Some(super::super::dns_fix::ActiveAdapter {
            guid: "{11111111-2222-3333-4444-555555555555}".into(),
            name: "Ethernet".into(),
            description: "Realtek".into(),
            is_wifi: false,
        });
        c
    }

    fn report_with_hijack() -> NativeReport {
        NativeReport {
            dns: Some(DnsSummary {
                udp_total: 4,
                udp_ok: 4,
                doh_total: 4,
                doh_ok: 4,
                dot_total: 4,
                dot_ok: 4,
                hijack: vec!["example.com → 10.10.34.1".into()],
                hijacked_brands: vec!["example.com".into()],
                resolvers_total: 4,
                subst_sub: 1,
                subst_total: 4,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn report_with_blocked_domains() -> NativeReport {
        NativeReport {
            domains: Some(DomainsSummary {
                total: 2,
                http_ok: 1,
                tls12_ok: 1,
                tls13_ok: 1,
                blocked: 1,
                rows: vec![
                    DomainRow {
                        domain: "youtube.com".into(),
                        ip: "142.250.0.1".into(),
                        http: "TIMEOUT".into(),
                        tls12: "TIMEOUT".into(),
                        tls13: "TIMEOUT".into(),
                        http_kind: "err".into(),
                        tls12_kind: "err".into(),
                        tls13_kind: "err".into(),
                        ..Default::default()
                    },
                    DomainRow {
                        domain: "example.com".into(),
                        ip: "93.184.216.34".into(),
                        http: "OK".into(),
                        tls12: "OK".into(),
                        tls13: "OK".into(),
                        http_kind: "ok".into(),
                        tls12_kind: "ok".into(),
                        tls13_kind: "ok".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn healthy_report_has_no_recommendations() {
        let rep = NativeReport {
            net: Some(NetInfo {
                ipv4: Some("203.0.113.5".into()),
                dns: vec!["1.1.1.1".into()],
                ..Default::default()
            }),
            dns: Some(DnsSummary {
                udp_total: 4,
                udp_ok: 4,
                doh_total: 4,
                doh_ok: 4,
                dot_total: 4,
                dot_ok: 4,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(build_recommendations(&rep, &adapter_ctx()).is_empty());
    }

    #[test]
    fn dns_hijack_offers_doh_only_when_environment_is_safe() {
        let rep = report_with_hijack();
        let recs = build_recommendations(&rep, &adapter_ctx());
        let doh = recs.iter().find(|r| r.id == RecId::Doh).expect("doh");
        assert_eq!(doh.severity, RecSeverity::Action);
        assert!(doh.wizard);
        assert_eq!(doh.actions[0].kind, FixKind::EnableDoh);
        assert!(doh.why_ru.contains("example.com"));
        assert!(doh.effect_ru.contains("Ethernet"));

        let mut ctx = adapter_ctx();
        ctx.dns.domain_joined = true;
        let recs = build_recommendations(&rep, &ctx);
        assert!(recs.iter().any(|r| r.id == RecId::DohProtected));
        assert!(!recs.iter().any(|r| r.id == RecId::Doh));
        assert_eq!(recs[0].severity, RecSeverity::Warning);
        assert_eq!(recs[0].actions[0].kind, FixKind::OpenDnsSettings);

        let mut ctx = adapter_ctx();
        ctx.dns.vpn_active = true;
        assert!(build_recommendations(&rep, &ctx)
            .iter()
            .any(|r| r.id == RecId::DohProtected));

        let mut ctx = adapter_ctx();
        ctx.dns.static_dns = true;
        assert!(build_recommendations(&rep, &ctx)
            .iter()
            .any(|r| r.id == RecId::DohStatic));

        let mut ctx = adapter_ctx();
        ctx.dns.doh_supported = false;
        assert!(build_recommendations(&rep, &ctx)
            .iter()
            .any(|r| r.id == RecId::DohUnsupported));

        let mut ctx = adapter_ctx();
        ctx.dns.adapter = None;
        assert!(build_recommendations(&rep, &ctx)
            .iter()
            .any(|r| r.id == RecId::DohNoAdapter));
    }

    #[test]
    fn udp_dns_down_without_hijack_also_offers_doh() {
        let rep = NativeReport {
            dns: Some(DnsSummary {
                udp_total: 4,
                udp_ok: 0,
                doh_total: 4,
                doh_ok: 4,
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        assert!(recs.iter().any(|r| r.id == RecId::Doh));
    }

    #[test]
    fn blocked_domains_offer_start_or_tune_depending_on_bypass_state() {
        let rep = report_with_blocked_domains();
        let recs = build_recommendations(&rep, &adapter_ctx());
        let start = recs
            .iter()
            .find(|r| r.id == RecId::BypassStart)
            .expect("start");
        assert_eq!(start.actions[0].kind, FixKind::StartBypass);
        assert_eq!(start.actions[1].kind, FixKind::PickStrategy);
        assert!(start.why_ru.contains("youtube.com"));
        assert!(start.why_ru.contains("не запущен"));

        let mut ctx = adapter_ctx();
        ctx.bypass_running = true;
        ctx.running_strategy = Some("general (BEST)".into());
        let recs = build_recommendations(&rep, &ctx);
        let tune = recs
            .iter()
            .find(|r| r.id == RecId::BypassTune)
            .expect("tune");
        assert_eq!(tune.actions[0].kind, FixKind::PickStrategy);
        assert!(tune.why_ru.contains("general (BEST)"));
        assert!(!recs.iter().any(|r| r.id == RecId::BypassStart));
    }

    #[test]
    fn tcp_drops_alone_trigger_bypass_recommendation() {
        let rep = NativeReport {
            tcp16: Some(Tcp16Summary {
                total: 5,
                ok: 2,
                blocked: 2,
                mixed: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        let start = recs
            .iter()
            .find(|r| r.id == RecId::BypassStart)
            .expect("start");
        assert!(start.why_ru.contains("TCP 16–20 KB"));
    }

    #[test]
    fn telegram_problem_opens_proxy_and_severity_matches_verdict() {
        let rep = NativeReport {
            telegram: Some(TelegramSummary {
                verdict: "blocked".into(),
                download: TgSpeed {
                    status: "blocked".into(),
                    ..Default::default()
                },
                upload: TgSpeed {
                    status: "error".into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        let tg = recs.iter().find(|r| r.id == RecId::Telegram).expect("tg");
        assert_eq!(tg.severity, RecSeverity::Action);
        assert_eq!(tg.actions[0].kind, FixKind::OpenTelegram);
        assert!(tg.why_ru.contains("НЕДОСТУПНО"));

        let mut slow = rep.clone();
        slow.telegram.as_mut().unwrap().verdict = "slow".into();
        let recs = build_recommendations(&slow, &adapter_ctx());
        assert_eq!(recs[0].severity, RecSeverity::Warning);
    }

    #[test]
    fn conflicts_exclude_own_zapret_and_provide_process_list() {
        let rep = NativeReport {
            net: Some(NetInfo {
                ipv4: Some("203.0.113.5".into()),
                bypass: vec!["zapret".into(), "WARP".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        let c = recs
            .iter()
            .find(|r| r.id == RecId::Conflicts)
            .expect("conflicts");
        assert!(c.title_ru.contains("WARP"));
        assert!(!c.title_ru.contains("zapret"));
        assert_eq!(c.actions[0].kind, FixKind::OpenProcesses);
        assert_eq!(c.actions[1].kind, FixKind::Dismiss);

        let mut only_own = rep;
        only_own.net.as_mut().unwrap().bypass = vec!["zapret".into()];
        assert!(!build_recommendations(&only_own, &adapter_ctx())
            .iter()
            .any(|r| r.id == RecId::Conflicts));
    }

    #[test]
    fn hosts_recommendation_uses_outdated_and_conflict_flags() {
        let mut ctx = adapter_ctx();
        ctx.hosts_outdated = true;
        ctx.hosts_conflicts = 3;
        ctx.has_hosts_backups = true;
        let recs = build_recommendations(&NativeReport::default(), &ctx);
        let h = recs.iter().find(|r| r.id == RecId::Hosts).expect("hosts");
        assert!(h.why_ru.contains("устарел"));
        assert!(h.why_ru.contains('3'));
        assert_eq!(h.actions[0].kind, FixKind::UpdateHosts);
        assert_eq!(h.actions[1].kind, FixKind::OpenHosts);
        assert_eq!(h.actions[2].kind, FixKind::RestoreHosts);
        assert!(h.wizard);

        let mut ctx = adapter_ctx();
        ctx.hosts_conflicts = 1;
        let recs = build_recommendations(&NativeReport::default(), &ctx);
        let h = recs.iter().find(|r| r.id == RecId::Hosts).expect("hosts");
        assert!(!h.actions.iter().any(|a| a.kind == FixKind::RestoreHosts));
    }

    #[test]
    fn admin_warning_appears_only_when_an_action_needs_elevation() {
        let rep = report_with_blocked_domains();
        let mut ctx = adapter_ctx();
        ctx.is_admin = false;
        let recs = build_recommendations(&rep, &ctx);
        let admin = recs.iter().find(|r| r.id == RecId::Admin).expect("admin");
        assert_eq!(admin.actions[0].kind, FixKind::RelaunchAdmin);
        assert!(!admin.wizard);

        ctx.is_admin = true;
        let recs = build_recommendations(&rep, &ctx);
        assert!(!recs.iter().any(|r| r.id == RecId::Admin));
    }

    #[test]
    fn sni_groups_offer_strategy_picker_when_no_bypass_issue() {
        let rep = NativeReport {
            sni: Some(SniSummary {
                groups: vec![
                    SniGroup {
                        asn: "AS12345".into(),
                        ip: "203.0.113.10".into(),
                        provider: "Example".into(),
                        found: vec!["example.org".into(), "example.net".into()],
                        status: "found".into(),
                        ..Default::default()
                    },
                    SniGroup {
                        asn: "AS54321".into(),
                        ip: "198.51.100.7".into(),
                        provider: "Other".into(),
                        status: "not_found".into(),
                        ..Default::default()
                    },
                ],
                checked: 2,
                detected_as: 2,
                found_as: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        let sni = recs.iter().find(|r| r.id == RecId::Sni).expect("sni");
        assert!(sni.title_ru.contains("AS12345") || sni.why_ru.contains("AS12345"));
        assert_eq!(sni.actions[0].kind, FixKind::PickStrategy);
        assert!(sni.title_ru.contains("1"));
        assert!(!sni.why_ru.contains("Other"));
    }

    #[test]
    fn fakeip_warns_without_offering_doh() {
        let rep = NativeReport {
            dns: Some(DnsSummary {
                udp_total: 4,
                udp_ok: 4,
                doh_total: 4,
                doh_ok: 4,
                subst_total: 3,
                subst_sub: 3,
                fakeip_sub: 3,
                fakeip_total: 3,
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        let f = recs.iter().find(|r| r.id == RecId::FakeIp).expect("fakeip");
        assert_eq!(f.severity, RecSeverity::Warning);
        assert!(!f.wizard);
        assert!(f.why_ru.contains("Fake-IP"));
        assert!(!recs.iter().any(|r| r.id == RecId::Doh));
    }

    #[test]
    fn no_internet_uses_public_ip_flag() {
        let rep = NativeReport {
            net: Some(NetInfo {
                no_public_ip: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let recs = build_recommendations(&rep, &adapter_ctx());
        assert!(recs.iter().any(|r| r.id == RecId::NoInternet));
    }
}
