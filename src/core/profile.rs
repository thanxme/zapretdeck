//! Profile export/import (2.5): portable application settings, user lists,
//! the selected strategy and Telegram proxy settings in one JSON file.
//!
//! Format: `schema: 1` with sections `settings` (portable INI keys only),
//! `lists` (the three `*-user.txt` files), `strategy` (`name` + `mode`),
//! `tgproxy` (config values; the secret only when explicitly requested) and
//! informational `app_version` / `created_at` / `zapret_version`.
//! Machine-dependent fields (window geometry, onboarding state, history,
//! autostart registration, local integrity exclusions) are never exported and
//! are ignored if present in a file. Unknown fields are ignored on import.
use super::*;
use crate::lists::ListKind;
use crate::tgproxy::{json_to_string, parse_json, ConfigValues, Json};

pub const PROFILE_SCHEMA: u32 = 1;
pub const PROFILE_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const PROFILE_LIST_MAX_BYTES: usize = 1024 * 1024;
pub const PROFILE_BACKUPS_KEEP: usize = 5;

/// What to include in an exported profile.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub settings: bool,
    pub lists: bool,
    pub strategy: bool,
    pub tgproxy: bool,
    /// Include the Telegram proxy secret. Off by default: the secret is
    /// written to the JSON in clear text when enabled.
    pub tg_secret: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            settings: true,
            lists: true,
            strategy: true,
            tgproxy: true,
            tg_secret: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileLists {
    /// `(file name, editor text)` for each included user list.
    pub entries: Vec<(String, String)>,
}

impl ProfileLists {
    #[cfg(test)]
    pub fn get(&self, kind: ListKind) -> Option<&str> {
        self.entries
            .iter()
            .find(|(name, _)| name == kind.file_name())
            .map(|(_, text)| text.as_str())
    }

    pub fn kind_of(name: &str) -> Option<ListKind> {
        ListKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.file_name() == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileStrategy {
    /// Display name without the `.bat` extension, e.g. `general (BEST)`.
    pub name: String,
    /// `service` or `manual` (informational: import never changes the service).
    pub mode: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileTgProxy {
    pub host: String,
    pub port: u16,
    pub secret: Option<String>,
    pub dc_ip: Vec<String>,
    pub cfproxy: bool,
    pub h2: bool,
    pub cfproxy_user_domain_enabled: bool,
    pub cfproxy_user_domain: Vec<String>,
    pub cfproxy_worker_enabled: bool,
    pub cfproxy_worker_domain: Vec<String>,
    pub buf_kb: u32,
    pub pool_size: u32,
    pub log_max_mb: f64,
    pub force_test_dc: bool,
    pub no_secure: bool,
    pub verbose: bool,
}

impl ProfileTgProxy {
    pub fn from_values(v: &ConfigValues, include_secret: bool) -> ProfileTgProxy {
        ProfileTgProxy {
            host: v.host.clone(),
            port: v.port,
            secret: if include_secret && crate::tgproxy::is_valid_secret(&v.secret) {
                Some(v.secret.clone())
            } else {
                None
            },
            dc_ip: v.dc_ip.clone(),
            cfproxy: v.cfproxy,
            h2: v.h2,
            cfproxy_user_domain_enabled: v.cfproxy_user_domain_enabled,
            cfproxy_user_domain: v.cfproxy_user_domain.clone(),
            cfproxy_worker_enabled: v.cfproxy_worker_enabled,
            cfproxy_worker_domain: v.cfproxy_worker_domain.clone(),
            buf_kb: v.buf_kb,
            pool_size: v.pool_size,
            log_max_mb: v.log_max_mb,
            force_test_dc: v.force_test_dc,
            no_secure: v.no_secure,
            verbose: v.verbose,
        }
    }

    /// Overlays the profile values on `base` (the current config), keeping the
    /// current secret unless `apply_secret` is set and the profile carries a
    /// valid one. Values are validated and clamped for safety.
    pub fn to_values_overlay(
        &self,
        base: &ConfigValues,
        apply_secret: bool,
    ) -> Result<ConfigValues, String> {
        if self.host.trim().parse::<std::net::Ipv4Addr>().is_err() {
            return Err("invalid_tg_host".into());
        }
        if self.port == 0 {
            return Err("invalid_tg_port".into());
        }
        let dc_ip = crate::tgproxy::parse_dc_ip_lines(&self.dc_ip.join("\n"))
            .map_err(|_| "invalid_tg_dc_ip".to_string())?;
        let mut log_mb = self.log_max_mb;
        if !log_mb.is_finite() || log_mb < 0.0 {
            log_mb = 5.0;
        }
        log_mb = log_mb.min(1000.0);
        let mut out = base.clone();
        out.host = self.host.trim().to_string();
        out.port = self.port;
        if apply_secret {
            if let Some(secret) = &self.secret {
                let s = secret.trim().to_lowercase();
                if crate::tgproxy::is_valid_secret(&s) {
                    out.secret = s;
                }
            }
        }
        out.dc_ip = dc_ip;
        out.cfproxy = self.cfproxy;
        out.h2 = self.h2;
        out.cfproxy_user_domain_enabled = self.cfproxy_user_domain_enabled;
        out.cfproxy_user_domain = crate::tgproxy::coerce_domains(&self.cfproxy_user_domain.join(" "));
        out.cfproxy_worker_enabled = self.cfproxy_worker_enabled;
        out.cfproxy_worker_domain =
            crate::tgproxy::coerce_domains(&self.cfproxy_worker_domain.join(" "));
        out.buf_kb = self.buf_kb.clamp(1, 65536);
        out.pool_size = self.pool_size.clamp(1, 1024);
        out.log_max_mb = log_mb;
        out.force_test_dc = self.force_test_dc;
        out.no_secure = self.no_secure;
        out.verbose = self.verbose;
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub app_version: String,
    pub created_at: String,
    pub settings: Vec<(String, String)>,
    pub lists: ProfileLists,
    pub strategy: Option<ProfileStrategy>,
    pub tgproxy: Option<ProfileTgProxy>,
    pub zapret_version: String,
}

/// Strategy display name: `general (BEST).bat` -> `general (BEST)`.
pub fn strategy_display_name(name: &str) -> String {
    let s = name.trim();
    let s = s.strip_suffix(".bat").or_else(|| s.strip_suffix(".BAT")).unwrap_or(s);
    s.to_string()
}

/// Whether `name` (display name or file name) exists in the installed list.
pub fn strategy_installed(strategies: &[String], name: &str) -> bool {
    let display = strategy_display_name(name);
    strategies.iter().any(|s| {
        s.eq_ignore_ascii_case(&display)
            || s.eq_ignore_ascii_case(&format!("{display}.bat"))
            || strategy_display_name(s).eq_ignore_ascii_case(&display)
    })
}

pub fn settings_to_ini(settings: &[(String, String)]) -> String {
    let mut out = String::new();
    for (k, v) in settings {
        out.push_str(k);
        out.push('=');
        out.push_str(v);
        out.push('\n');
    }
    out
}

pub struct BuildInput<'a> {
    pub settings: &'a Settings,
    pub lists_dir: &'a Path,
    pub strategy: Option<&'a str>,
    pub strategy_mode: &'a str,
    pub tg: Option<&'a ConfigValues>,
    pub zapret_version: &'a str,
    pub now: &'a str,
}

/// Collects the selected sections into a profile.
pub fn build_profile(opts: &ExportOptions, input: &BuildInput) -> Profile {
    let mut settings = Vec::new();
    if opts.settings {
        for line in input.settings.to_portable_ini().lines() {
            if let Some((k, v)) = line.split_once('=') {
                settings.push((k.to_string(), v.to_string()));
            }
        }
    }
    let mut lists = ProfileLists::default();
    if opts.lists {
        for kind in ListKind::ALL {
            let path = crate::lists::file_path(input.lists_dir, kind);
            if let Ok(Some(text)) = crate::lists::read_for_edit(&path) {
                if !text.trim().is_empty() {
                    lists.entries.push((kind.file_name().to_string(), text));
                }
            }
        }
    }
    let strategy = if opts.strategy {
        input
            .strategy
            .map(strategy_display_name)
            .filter(|s| !s.is_empty())
            .map(|name| ProfileStrategy {
                name,
                mode: input.strategy_mode.to_string(),
            })
    } else {
        None
    };
    let tgproxy = if opts.tgproxy {
        input
            .tg
            .map(|v| ProfileTgProxy::from_values(v, opts.tg_secret))
    } else {
        None
    };
    Profile {
        app_version: APP_VERSION.to_string(),
        created_at: input.now.to_string(),
        settings,
        lists,
        strategy,
        tgproxy,
        zapret_version: input.zapret_version.to_string(),
    }
}

fn json_bool(v: bool) -> Json {
    Json::Bool(v)
}

fn json_num_u(v: u64) -> Json {
    Json::Num(v.to_string())
}

fn json_str_list(items: &[String]) -> Json {
    Json::Arr(items.iter().cloned().map(Json::Str).collect())
}

pub fn profile_to_json(p: &Profile) -> String {
    let mut root = Json::obj();
    root.set("schema", Json::Num(PROFILE_SCHEMA.to_string()));
    root.set("app", Json::Str("ZapretDeck".into()));
    root.set("app_version", Json::Str(p.app_version.clone()));
    root.set("created_at", Json::Str(p.created_at.clone()));
    root.set("zapret_version", Json::Str(p.zapret_version.clone()));
    let mut settings = Json::obj();
    for (k, v) in &p.settings {
        settings.set(k, Json::Str(v.clone()));
    }
    root.set("settings", settings);
    let mut lists = Json::obj();
    for (name, text) in &p.lists.entries {
        lists.set(name, Json::Str(text.clone()));
    }
    root.set("lists", lists);
    match &p.strategy {
        Some(st) => {
            let mut o = Json::obj();
            o.set("name", Json::Str(st.name.clone()));
            o.set("mode", Json::Str(st.mode.clone()));
            root.set("strategy", o);
        }
        None => root.set("strategy", Json::Null),
    }
    match &p.tgproxy {
        Some(t) => {
            let mut o = Json::obj();
            o.set("host", Json::Str(t.host.clone()));
            o.set("port", json_num_u(t.port as u64));
            if let Some(secret) = &t.secret {
                o.set("secret", Json::Str(secret.clone()));
            }
            o.set("dc_ip", json_str_list(&t.dc_ip));
            o.set("cfproxy", json_bool(t.cfproxy));
            o.set("h2", json_bool(t.h2));
            o.set(
                "cfproxy_user_domain_enabled",
                json_bool(t.cfproxy_user_domain_enabled),
            );
            o.set("cfproxy_user_domain", json_str_list(&t.cfproxy_user_domain));
            o.set(
                "cfproxy_worker_enabled",
                json_bool(t.cfproxy_worker_enabled),
            );
            o.set(
                "cfproxy_worker_domain",
                json_str_list(&t.cfproxy_worker_domain),
            );
            o.set("buf_kb", json_num_u(t.buf_kb as u64));
            o.set("pool_size", json_num_u(t.pool_size as u64));
            let log_s = if t.log_max_mb.is_finite() && t.log_max_mb >= 0.0 {
                format!("{}", t.log_max_mb)
            } else {
                "5".to_string()
            };
            o.set("log_max_mb", Json::Num(log_s));
            o.set("force_test_dc", json_bool(t.force_test_dc));
            o.set("no_secure", json_bool(t.no_secure));
            o.set("verbose", json_bool(t.verbose));
            root.set("tgproxy", o);
        }
        None => root.set("tgproxy", Json::Null),
    }
    let mut text = json_to_string(&root);
    text.push('\n');
    text
}

fn short_str(v: Option<&Json>, max: usize) -> String {
    let s = v.and_then(|x| x.as_str()).unwrap_or("");
    s.chars().filter(|c| *c != '\r' && *c != '\n').take(max).collect()
}

fn parse_tgproxy(o: &Json) -> Result<ProfileTgProxy, String> {
    let host = short_str(o.get("host"), 64).trim().to_string();
    if host.parse::<std::net::Ipv4Addr>().is_err() {
        return Err("invalid_tgproxy".into());
    }
    let port_n = o.get("port").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if !(1.0..=65535.0).contains(&port_n) {
        return Err("invalid_tgproxy".into());
    }
    let secret = o
        .get("secret")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| crate::tgproxy::is_valid_secret(s));
    let dc_raw = o
        .get("dc_ip")
        .and_then(|v| v.as_str_vec())
        .unwrap_or_default();
    let dc_ip = crate::tgproxy::parse_dc_ip_lines(&dc_raw.join("\n"))
        .map_err(|_| "invalid_tgproxy".to_string())?;
    let domains = |key: &str| -> Vec<String> {
        let raw = o.get(key).and_then(|v| v.as_str_vec()).unwrap_or_default();
        crate::tgproxy::coerce_domains(&raw.join(" "))
    };
    let flag = |key: &str, default: bool| -> bool {
        o.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
    };
    let buf_kb = o
        .get("buf_kb")
        .and_then(|v| v.as_f64())
        .filter(|n| *n >= 1.0)
        .map(|n| (n as u32).clamp(1, 65536))
        .unwrap_or(256);
    let pool_size = o
        .get("pool_size")
        .and_then(|v| v.as_f64())
        .filter(|n| *n >= 1.0)
        .map(|n| (n as u32).clamp(1, 1024))
        .unwrap_or(4);
    let log_max_mb = o
        .get("log_max_mb")
        .and_then(|v| v.as_f64())
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n.min(1000.0))
        .unwrap_or(5.0);
    Ok(ProfileTgProxy {
        host,
        port: port_n as u16,
        secret,
        dc_ip,
        cfproxy: flag("cfproxy", true),
        h2: flag("h2", true),
        cfproxy_user_domain_enabled: flag("cfproxy_user_domain_enabled", false),
        cfproxy_user_domain: domains("cfproxy_user_domain"),
        cfproxy_worker_enabled: flag("cfproxy_worker_enabled", false),
        cfproxy_worker_domain: domains("cfproxy_worker_domain"),
        buf_kb,
        pool_size,
        log_max_mb,
        force_test_dc: flag("force_test_dc", false),
        no_secure: flag("no_secure", false),
        verbose: flag("verbose", false),
    })
}

/// Parses and validates a profile JSON text. Returns a stable error code:
/// `too_large`, `invalid_json`, `invalid_format`, `unsupported_schema`,
/// `invalid_list:<file>`, `list_too_large:<file>`, `invalid_strategy`,
/// `invalid_tgproxy`.
pub fn parse_profile(text: &str) -> Result<Profile, String> {
    if text.len() > PROFILE_MAX_BYTES {
        return Err("too_large".into());
    }
    let root = parse_json(text).map_err(|_| "invalid_json".to_string())?;
    if !matches!(root, Json::Obj(_)) {
        return Err("invalid_format".into());
    }
    let schema = root.get("schema").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if schema != PROFILE_SCHEMA as f64 {
        return Err("unsupported_schema".into());
    }
    let app_version = short_str(root.get("app_version"), 64);
    let created_at = short_str(root.get("created_at"), 64);
    let zapret_version = short_str(root.get("zapret_version"), 64);

    let known = Settings::portable_keys();
    let mut settings = Vec::new();
    if let Some(Json::Obj(items)) = root.get("settings") {
        for (k, v) in items {
            if !known.iter().any(|x| x == k) {
                continue;
            }
            let Some(s) = v.as_str() else {
                continue;
            };
            let clean: String = s
                .chars()
                .filter(|c| *c != '\r' && *c != '\n')
                .take(4096)
                .collect();
            if !settings.iter().any(|(key, _): &(String, String)| key == k) {
                settings.push((k.clone(), clean));
            }
        }
    }

    let mut lists = ProfileLists::default();
    if let Some(Json::Obj(items)) = root.get("lists") {
        for (k, v) in items {
            let Some(kind) = ProfileLists::kind_of(k) else {
                continue;
            };
            let Some(s) = v.as_str() else {
                continue;
            };
            if s.len() > PROFILE_LIST_MAX_BYTES {
                return Err(format!("list_too_large:{k}"));
            }
            let clean = crate::lists::normalize_editor_text(s);
            if clean.trim().is_empty() {
                continue;
            }
            let validation = crate::lists::validate(kind, &clean);
            if !validation.can_save() {
                return Err(format!("invalid_list:{k}"));
            }
            lists.entries.push((k.clone(), clean));
        }
    }

    let strategy = match root.get("strategy") {
        Some(Json::Obj(_)) => {
            let o = root.get("strategy").unwrap();
            let name = o
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty()
                || name.len() > 260
                || name.contains(['/', '\\'])
                || name.contains("..")
                || name.chars().any(|c| c.is_control())
            {
                return Err("invalid_strategy".into());
            }
            let mode = match o.get("mode").and_then(|v| v.as_str()).unwrap_or("") {
                "service" => "service",
                "manual" => "manual",
                _ => "",
            };
            Some(ProfileStrategy {
                name,
                mode: mode.to_string(),
            })
        }
        _ => None,
    };

    let tgproxy = match root.get("tgproxy") {
        Some(Json::Obj(_)) => Some(parse_tgproxy(root.get("tgproxy").unwrap())?),
        _ => None,
    };

    Ok(Profile {
        app_version,
        created_at,
        settings,
        lists,
        strategy,
        tgproxy,
        zapret_version,
    })
}

// ===================== Import preview =====================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListChange {
    Same,
    Update,
    Create,
}

#[derive(Clone, Debug)]
pub struct ListPreview {
    pub name: String,
    pub old_entries: usize,
    pub new_entries: usize,
    pub change: ListChange,
}

#[derive(Clone, Debug)]
pub struct StrategyPreview {
    pub old: Option<String>,
    pub new: String,
    pub new_mode: String,
    pub installed: bool,
}

pub struct PreviewContext<'a> {
    pub settings: &'a Settings,
    pub lists_dir: &'a Path,
    pub strategies: &'a [String],
    pub selected_strategy: Option<&'a str>,
    pub tg: &'a ConfigValues,
    pub ru: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ImportPreview {
    pub app_version: String,
    pub created_at: String,
    pub settings_diff: Vec<(String, String, String)>,
    pub lists: Vec<ListPreview>,
    pub strategy: Option<StrategyPreview>,
    /// `(label, old, new)` for changed Telegram proxy fields.
    pub tgproxy_changes: Vec<(String, String, String)>,
    pub warnings: Vec<String>,
}

fn on_off(ru: bool, v: bool) -> String {
    if v {
        if ru { "вкл".into() } else { "on".into() }
    } else if ru {
        "выкл".into()
    } else {
        "off".into()
    }
}

/// Computes what an import of `p` would change relative to the current state
/// without modifying anything.
pub fn preview_import(p: &Profile, ctx: &PreviewContext) -> ImportPreview {
    let ru = ctx.ru;
    let mut out = ImportPreview {
        app_version: p.app_version.clone(),
        created_at: p.created_at.clone(),
        settings_diff: ctx.settings.portable_diff(&settings_to_ini(&p.settings)),
        ..ImportPreview::default()
    };
    for (name, text) in &p.lists.entries {
        let Some(kind) = ProfileLists::kind_of(name) else {
            continue;
        };
        let path = crate::lists::file_path(ctx.lists_dir, kind);
        let old = crate::lists::read_for_edit(&path).ok().flatten();
        let old_norm = old.as_deref().map(crate::lists::normalize_editor_text);
        let old_entries = old
            .as_deref()
            .map(|t| crate::lists::validate(kind, t).entries)
            .unwrap_or(0);
        let new_entries = crate::lists::validate(kind, text).entries;
        let change = if old_norm.as_deref() == Some(text.as_str()) {
            ListChange::Same
        } else if old.is_some() {
            ListChange::Update
        } else {
            ListChange::Create
        };
        out.lists.push(ListPreview {
            name: name.clone(),
            old_entries,
            new_entries,
            change,
        });
    }
    if let Some(st) = &p.strategy {
        let installed = strategy_installed(ctx.strategies, &st.name);
        out.strategy = Some(StrategyPreview {
            old: ctx.selected_strategy.map(strategy_display_name),
            new: st.name.clone(),
            new_mode: st.mode.clone(),
            installed,
        });
        if !installed {
            out.warnings.push(if ru {
                format!(
                    "Стратегия «{}» не найдена в этой папке zapret — выбор стратегии будет пропущен.",
                    st.name
                )
            } else {
                format!(
                    "Strategy “{}” is not installed in this zapret folder — the strategy selection will be skipped.",
                    st.name
                )
            });
        }
    }
    if let Some(t) = &p.tgproxy {
        match t.to_values_overlay(ctx.tg, false) {
            Ok(target) => {
                let mut push = |changed: bool, label: &str, old: String, new: String| {
                    if changed {
                        out.tgproxy_changes.push((label.to_string(), old, new));
                    }
                };
                push(
                    ctx.tg.host != target.host || ctx.tg.port != target.port,
                    if ru { "Адрес" } else { "Address" },
                    format!("{}:{}", ctx.tg.host, ctx.tg.port),
                    format!("{}:{}", target.host, target.port),
                );
                push(
                    ctx.tg.dc_ip != target.dc_ip,
                    "DC → IP",
                    format!("{}", ctx.tg.dc_ip.len()),
                    format!("{}", target.dc_ip.len()),
                );
                push(
                    ctx.tg.cfproxy != target.cfproxy,
                    "CF proxy",
                    on_off(ru, ctx.tg.cfproxy),
                    on_off(ru, target.cfproxy),
                );
                push(
                    ctx.tg.h2 != target.h2,
                    "HTTP/2",
                    on_off(ru, ctx.tg.h2),
                    on_off(ru, target.h2),
                );
                let old_domains = ctx.tg.cfproxy_user_domain.len()
                    + ctx.tg.cfproxy_worker_domain.len();
                let new_domains =
                    target.cfproxy_user_domain.len() + target.cfproxy_worker_domain.len();
                push(
                    old_domains != new_domains,
                    if ru { "Домены" } else { "Domains" },
                    format!("{old_domains}"),
                    format!("{new_domains}"),
                );
                push(
                    ctx.tg.buf_kb != target.buf_kb,
                    if ru { "Буфер, КБ" } else { "Buffer, KB" },
                    format!("{}", ctx.tg.buf_kb),
                    format!("{}", target.buf_kb),
                );
                push(
                    ctx.tg.pool_size != target.pool_size,
                    if ru { "Пул" } else { "Pool" },
                    format!("{}", ctx.tg.pool_size),
                    format!("{}", target.pool_size),
                );
                if t.secret.is_some() {
                    out.tgproxy_changes.push((
                        if ru { "Секрет" } else { "Secret" }.to_string(),
                        if ru { "текущий" } else { "current" }.to_string(),
                        if ru { "из профиля" } else { "from profile" }.to_string(),
                    ));
                } else {
                    out.warnings.push(if ru {
                        "Секрет Telegram-прокси не входит в профиль — останется текущим.".to_string()
                    } else {
                        "The Telegram proxy secret is not in the profile — the current one is kept."
                            .to_string()
                    });
                }
            }
            Err(_) => {
                out.warnings.push(if ru {
                    "Настройки Telegram-прокси в профиле некорректны — они будут пропущены."
                        .to_string()
                } else {
                    "The Telegram proxy settings in the profile are invalid — they will be skipped."
                        .to_string()
                });
            }
        }
    }
    out
}

// ===================== Backups =====================

/// `%APPDATA%\ZapretDeck\backups` - local backups of the current state before
/// a profile import.
pub fn profile_backups_root() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("backups")
}

fn backup_stamp(now: &str) -> String {
    // "2027-01-01 18:30:00" -> "20270101-183000"
    let digits: String = now.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 14 {
        format!("{}-{}", &digits[0..8], &digits[8..14])
    } else {
        digits
    }
}

fn tg_values_json(v: &ConfigValues) -> String {
    let mut o = Json::obj();
    o.set("host", Json::Str(v.host.clone()));
    o.set("port", json_num_u(v.port as u64));
    o.set("secret", Json::Str(v.secret.clone()));
    o.set("dc_ip", json_str_list(&v.dc_ip));
    o.set("cfproxy", json_bool(v.cfproxy));
    o.set("h2", json_bool(v.h2));
    o.set(
        "cfproxy_user_domain_enabled",
        json_bool(v.cfproxy_user_domain_enabled),
    );
    o.set("cfproxy_user_domain", json_str_list(&v.cfproxy_user_domain));
    o.set(
        "cfproxy_worker_enabled",
        json_bool(v.cfproxy_worker_enabled),
    );
    o.set(
        "cfproxy_worker_domain",
        json_str_list(&v.cfproxy_worker_domain),
    );
    o.set("buf_kb", json_num_u(v.buf_kb as u64));
    o.set("pool_size", json_num_u(v.pool_size as u64));
    o.set("log_max_mb", Json::Num(format!("{}", v.log_max_mb.max(0.0))));
    o.set("force_test_dc", json_bool(v.force_test_dc));
    o.set("no_secure", json_bool(v.no_secure));
    o.set("verbose", json_bool(v.verbose));
    json_to_string(&o)
}

/// Saves the current portable state before an import into
/// `root\profile-<date>-<time>\`: `meta.txt`, `settings.ini`, `lists\*` and
/// `tgproxy.json`. Returns the new backup folder.
pub fn backup_profile_in(
    root: &Path,
    settings_ini: &str,
    lists_dir: &Path,
    tg: Option<&ConfigValues>,
    meta: &str,
    now: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(root).map_err(|e| format!("backup_dir: {e}"))?;
    let base = format!("profile-{}", backup_stamp(now));
    let mut dir = root.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = root.join(format!("{base}-{n}"));
        n += 1;
    }
    fs::create_dir_all(dir.join("lists")).map_err(|e| format!("backup_dir: {e}"))?;
    let mut meta_text = format!("created: {now}\n{meta}\n");
    if !meta_text.ends_with('\n') {
        meta_text.push('\n');
    }
    crate::core::write_atomic(&dir.join("meta.txt"), meta_text.as_bytes())
        .map_err(|e| format!("backup_meta: {e}"))?;
    crate::core::write_atomic(&dir.join("settings.ini"), settings_ini.as_bytes())
        .map_err(|e| format!("backup_settings: {e}"))?;
    for kind in ListKind::ALL {
        let src = crate::lists::file_path(lists_dir, kind);
        if let Ok(bytes) = fs::read(&src) {
            let dst = dir.join("lists").join(kind.file_name());
            crate::core::write_atomic(&dst, &bytes)
                .map_err(|e| format!("backup_list: {e}"))?;
        }
    }
    if let Some(v) = tg {
        let text = tg_values_json(v);
        crate::core::write_atomic(&dir.join("tgproxy.json"), text.as_bytes())
            .map_err(|e| format!("backup_tg: {e}"))?;
    }
    Ok(dir)
}

/// Keeps only the newest `keep` `profile-*` folders under `root`.
pub fn prune_profile_backups_in(root: &Path, keep: usize) -> usize {
    let Ok(rd) = fs::read_dir(root) else {
        return 0;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .map(|n| n.to_string_lossy().starts_with("profile-"))
                    .unwrap_or(false)
        })
        .collect();
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    let mut removed = 0;
    for p in dirs.into_iter().skip(keep) {
        if fs::remove_dir_all(&p).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AOrd};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "zapret-profile-test-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, AOrd::SeqCst)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn sample_tg() -> ConfigValues {
        let mut v = ConfigValues::defaults("ru");
        v.secret = "0123456789abcdef0123456789abcdef".into();
        v.host = "127.0.0.1".into();
        v.port = 1443;
        v.buf_kb = 256;
        v.pool_size = 8;
        v
    }

    fn sample_profile() -> Profile {
        Profile {
            app_version: "1.1.1".into(),
            created_at: "2027-01-01 18:30:00".into(),
            settings: vec![
                ("theme".into(), "Moon".into()),
                ("lang".into(), "ru".into()),
                ("dpi_tests".into(), "013".into()),
            ],
            lists: ProfileLists {
                entries: vec![(
                    "list-general-user.txt".into(),
                    "example.com\nanother.org".into(),
                )],
            },
            strategy: Some(ProfileStrategy {
                name: "general (BEST)".into(),
                mode: "service".into(),
            }),
            tgproxy: Some(ProfileTgProxy::from_values(&sample_tg(), false)),
            zapret_version: "2.0.0".into(),
        }
    }

    #[test]
    fn portable_settings_exclude_machine_fields() {
        let mut s = Settings::default();
        s.theme = "Moon".into();
        s.window_w = 999.0;
        s.onboarding_done = true;
        s.onboarding_step = 3;
        s.last_seen_version = "1.1.1".into();
        s.history.push(HistoryEntry {
            ts: "t".into(),
            strategy: "s".into(),
            t1: "1".into(),
            t2: "2".into(),
            total: "3".into(),
        });
        s.integrity_excluded.push("bin/x.dll".into());
        s.start_with_windows = true;
        s.close_ask_done = true;
        let portable = s.to_portable_ini();
        assert!(portable.contains("theme=Moon"));
        for bad in [
            "window_w=",
            "onboarding_done=",
            "onboarding_step=",
            "last_seen_version=",
            "history=",
            "integrity_excluded=",
            "start_with_windows=",
            "close_ask_done=",
        ] {
            assert!(!portable.contains(bad), "portable leak: {bad}");
        }
        let keys = Settings::portable_keys();
        assert!(keys.iter().any(|k| k == "theme"));
        assert!(!keys.iter().any(|k| k == "window_w"));
    }

    #[test]
    fn apply_portable_ini_validates_and_ignores_non_portable() {
        let mut s = Settings::default();
        s.window_w = 1120.0;
        let n = s.apply_portable_ini(
            "theme=Moon\nlang=en\ndpi_concurrency=999\nwindow_w=50\nhistory=a|b|c|d|e\nunknown_key=1\n",
        );
        assert_eq!(s.theme, "Moon");
        assert_eq!(s.lang, "en");
        assert_eq!(s.dpi_concurrency, 100);
        assert_eq!(s.window_w, 1120.0);
        assert!(s.history.is_empty());
        assert!(n >= 3);
        // update_mode keeps the derived flags in sync.
        s.apply_portable_ini("update_mode=notify\n");
        assert_eq!(s.update_mode, "notify");
        assert!(!s.auto_update);
        assert!(s.update_check);
    }

    #[test]
    fn profile_roundtrip_without_and_with_secret() {
        let p = sample_profile();
        let json = profile_to_json(&p);
        let back = parse_profile(&json).unwrap();
        assert_eq!(back, p);
        assert!(back.tgproxy.as_ref().unwrap().secret.is_none());
        let mut with_secret = sample_profile();
        with_secret.tgproxy = Some(ProfileTgProxy::from_values(&sample_tg(), true));
        let json = profile_to_json(&with_secret);
        assert!(json.contains("0123456789abcdef0123456789abcdef"));
        let back = parse_profile(&json).unwrap();
        assert_eq!(
            back.tgproxy.unwrap().secret.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn profile_parse_rejects_bad_input() {
        assert_eq!(parse_profile("not json").unwrap_err(), "invalid_json");
        assert_eq!(parse_profile("[]").unwrap_err(), "invalid_format");
        assert_eq!(
            parse_profile("{\"schema\":2}").unwrap_err(),
            "unsupported_schema"
        );
        // A minimal schema-1 object is a valid empty profile.
        let minimal = parse_profile("{\"schema\":1}").unwrap();
        assert!(minimal.settings.is_empty());
        assert!(minimal.lists.entries.is_empty());
        assert!(minimal.strategy.is_none());
        assert!(minimal.tgproxy.is_none());
        // Non-portable settings and unknown sections are ignored on import.
        let text = "{\"schema\":1,\"settings\":{\"theme\":\"Moon\",\"window_w\":\"10\",\"integrity_excluded\":\"x\",\"future\":\"1\"},\"extra\":true}";
        let p = parse_profile(text).unwrap();
        assert_eq!(p.settings, vec![("theme".to_string(), "Moon".to_string())]);
    }

    #[test]
    fn profile_parse_validates_lists_strategy_and_tgproxy() {
        let mut p = sample_profile();
        p.lists.entries = vec![("list-general-user.txt".into(), "not a domain!".into())];
        let err = parse_profile(&profile_to_json(&p)).unwrap_err();
        assert_eq!(err, "invalid_list:list-general-user.txt");
        // Unknown list files are ignored, not imported.
        let mut p = sample_profile();
        p.lists.entries = vec![("list-other-user.txt".into(), "example.com".into())];
        assert!(parse_profile(&profile_to_json(&p)).unwrap().lists.entries.is_empty());
        // Path traversal / separators in a strategy name are rejected.
        let mut p = sample_profile();
        p.strategy = Some(ProfileStrategy {
            name: "../evil".into(),
            mode: "manual".into(),
        });
        assert_eq!(parse_profile(&profile_to_json(&p)).unwrap_err(), "invalid_strategy");
        // Bad host in tgproxy.
        let mut p = sample_profile();
        p.tgproxy.as_mut().unwrap().host = "evil.example".into();
        assert_eq!(parse_profile(&profile_to_json(&p)).unwrap_err(), "invalid_tgproxy");
    }

    #[test]
    fn build_profile_filters_sections_and_reads_lists() {
        let dir = tmp("build");
        let lists_dir = dir.join("lists");
        fs::create_dir_all(&lists_dir).unwrap();
        fs::write(
            lists_dir.join("list-general-user.txt"),
            "example.com\r\n",
        )
        .unwrap();
        let mut s = Settings::default();
        s.theme = "Ink".into();
        let tg = sample_tg();
        let opts = ExportOptions {
            tg_secret: true,
            ..ExportOptions::default()
        };
        let p = build_profile(
            &opts,
            &BuildInput {
                settings: &s,
                lists_dir: &lists_dir,
                strategy: Some("general (BEST).bat"),
                strategy_mode: "manual",
                tg: Some(&tg),
                zapret_version: "2.0.0",
                now: "2027-01-01 18:30:00",
            },
        );
        assert_eq!(p.app_version, APP_VERSION);
        assert!(p.settings.iter().any(|(k, v)| k == "theme" && v == "Ink"));
        assert!(!p.settings.iter().any(|(k, _)| k == "window_w"));
        assert_eq!(
            p.lists.get(ListKind::General),
            Some("example.com")
        );
        assert_eq!(p.strategy.as_ref().unwrap().name, "general (BEST)");
        assert_eq!(p.strategy.as_ref().unwrap().mode, "manual");
        assert!(p.tgproxy.as_ref().unwrap().secret.is_some());
        // Disabled sections are absent.
        let p2 = build_profile(
            &ExportOptions {
                settings: false,
                lists: false,
                strategy: false,
                tgproxy: false,
                tg_secret: false,
            },
            &BuildInput {
                settings: &s,
                lists_dir: &lists_dir,
                strategy: Some("general (BEST).bat"),
                strategy_mode: "manual",
                tg: Some(&tg),
                zapret_version: "2.0.0",
                now: "2027-01-01 18:30:00",
            },
        );
        assert!(p2.settings.is_empty());
        assert!(p2.lists.entries.is_empty());
        assert!(p2.strategy.is_none());
        assert!(p2.tgproxy.is_none());
    }

    #[test]
    fn preview_reports_changes_without_modifying_anything() {
        let dir = tmp("preview");
        let lists_dir = dir.join("lists");
        fs::create_dir_all(&lists_dir).unwrap();
        fs::write(
            lists_dir.join("list-general-user.txt"),
            "old.example.com\r\n",
        )
        .unwrap();
        let mut current = Settings::default();
        current.theme = "Light".into();
        let tg = sample_tg();
        let mut profile = sample_profile();
        profile.settings = vec![
            ("theme".into(), "Moon".into()),
            ("dpi_tests".into(), "0123".into()),
        ];
        profile.strategy = Some(ProfileStrategy {
            name: "general (BEST)".into(),
            mode: "service".into(),
        });
        profile.lists.entries = vec![
            ("list-general-user.txt".into(), "example.com\nanother.org".into()),
            ("ipset-exclude-user.txt".into(), "203.0.113.113".into()),
        ];
        let strategies = vec!["general (BEST).bat".to_string(), "general (ALT).bat".to_string()];
        let ctx = PreviewContext {
            settings: &current,
            lists_dir: &lists_dir,
            strategies: &strategies,
            selected_strategy: Some("general (ALT).bat"),
            tg: &tg,
            ru: true,
        };
        let pv = preview_import(&profile, &ctx);
        assert!(pv.settings_diff.iter().any(|(k, old, new)| {
            k == "theme" && old == "Light" && new == "Moon"
        }));
        // dpi_tests 0123 equals the default and is not a change.
        assert!(!pv.settings_diff.iter().any(|(k, _, _)| k == "dpi_tests"));
        let general = pv
            .lists
            .iter()
            .find(|l| l.name == "list-general-user.txt")
            .unwrap();
        assert_eq!(general.change, ListChange::Update);
        assert_eq!(general.old_entries, 1);
        assert_eq!(general.new_entries, 2);
        let ip = pv
            .lists
            .iter()
            .find(|l| l.name == "ipset-exclude-user.txt")
            .unwrap();
        assert_eq!(ip.change, ListChange::Create);
        let st = pv.strategy.as_ref().unwrap();
        assert!(st.installed);
        assert_eq!(st.old.as_deref(), Some("general (ALT)"));
        assert_eq!(st.new, "general (BEST)");
        // Nothing was modified on disk.
        assert_eq!(
            fs::read_to_string(lists_dir.join("list-general-user.txt")).unwrap(),
            "old.example.com\r\n"
        );
        assert!(pv.warnings.iter().any(|w| w.contains("Секрет")));
        // A strategy missing from the install produces a warning.
        let mut missing = profile.clone();
        missing.strategy = Some(ProfileStrategy {
            name: "absent (BEST)".into(),
            mode: "manual".into(),
        });
        let pv = preview_import(&missing, &ctx);
        assert!(!pv.strategy.as_ref().unwrap().installed);
        assert!(pv.warnings.iter().any(|w| w.contains("не найдена")));
    }

    #[test]
    fn tgproxy_overlay_keeps_secret_unless_requested_and_validates() {
        let base = sample_tg();
        let mut t = ProfileTgProxy::from_values(&base, false);
        t.pool_size = 16;
        t.cfproxy = false;
        let v = t.to_values_overlay(&base, false).unwrap();
        assert_eq!(v.pool_size, 16);
        assert!(!v.cfproxy);
        assert_eq!(v.secret, base.secret);
        let mut with_secret = t.clone();
        with_secret.secret = Some("fedcba9876543210fedcba9876543210".into());
        let v = with_secret.to_values_overlay(&base, true).unwrap();
        assert_eq!(v.secret, "fedcba9876543210fedcba9876543210");
        let v = with_secret.to_values_overlay(&base, false).unwrap();
        assert_eq!(v.secret, base.secret);
        let mut bad = t.clone();
        bad.host = "example.com".into();
        assert!(bad.to_values_overlay(&base, false).is_err());
        let mut bad = t.clone();
        bad.dc_ip = vec!["not-a-dc".into()];
        assert!(bad.to_values_overlay(&base, false).is_err());
        let mut clamped = t.clone();
        clamped.buf_kb = 0;
        clamped.pool_size = 99999;
        let v = clamped.to_values_overlay(&base, false).unwrap();
        assert_eq!(v.buf_kb, 1);
        assert_eq!(v.pool_size, 1024);
    }

    #[test]
    fn backup_creates_files_and_prunes_old_folders() {
        let root = tmp("backups");
        let lists_dir = tmp("backups-lists");
        fs::write(lists_dir.join("list-general-user.txt"), "example.com\r\n").unwrap();
        let tg = sample_tg();
        let mut last = PathBuf::new();
        for i in 1..=7 {
            let now = format!("2027-01-0{i} 10:00:00");
            last = backup_profile_in(&root, "theme=Dark\n", &lists_dir, Some(&tg), "source: test", &now)
                .unwrap();
        }
        assert!(last.join("meta.txt").is_file());
        assert!(last.join("settings.ini").is_file());
        assert!(last.join("lists").join("list-general-user.txt").is_file());
        assert!(last.join("tgproxy.json").is_file());
        let meta = fs::read_to_string(last.join("meta.txt")).unwrap();
        assert!(meta.contains("source: test"));
        assert_eq!(fs::read_to_string(last.join("settings.ini")).unwrap(), "theme=Dark\n");
        prune_profile_backups_in(&root, PROFILE_BACKUPS_KEEP);
        let remaining: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(remaining.len(), PROFILE_BACKUPS_KEEP);
        // The newest folders are kept.
        assert!(root.join("profile-20270107-100000").is_dir());
        assert!(root.join("profile-20270103-100000").is_dir());
        assert!(!root.join("profile-20270101-100000").exists());
    }

    #[test]
    fn strategy_helpers_strip_bat_and_match_installed() {
        assert_eq!(strategy_display_name("general (BEST).bat"), "general (BEST)");
        assert_eq!(strategy_display_name("general (BEST)"), "general (BEST)");
        let list = vec!["general (BEST).bat".to_string()];
        assert!(strategy_installed(&list, "general (BEST)"));
        assert!(strategy_installed(&list, "general (BEST).bat"));
        assert!(!strategy_installed(&list, "general (ALT)"));
    }
}
