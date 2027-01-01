//! Watchdog check targets: built-in base/services targets and user-defined
//! targets (up to 50 HTTPS targets in total, at most 45 custom ones).
//!
//! Stored locally in `%APPDATA%\ZapretDeck\watchdog-targets.json` (schema 1).
//! Built-in targets can only be enabled/disabled; custom targets can be added,
//! edited and removed. Addresses must be `https://` URLs; full URLs stay in
//! this local file and are never written to the application log or history
//! (history stores only the target host name).

use super::*;
use crate::tgproxy::{parse_json, Json};

pub const WD_MAX_TARGETS: usize = 50;
pub const WD_MAX_CUSTOM_TARGETS: usize = 45;
pub const WD_MAX_NAME_CHARS: usize = 48;
pub const WD_MAX_URL_CHARS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetGroup {
    Base,
    Service,
}

impl TargetGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetGroup::Base => "base",
            TargetGroup::Service => "service",
        }
    }
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "base" => Some(TargetGroup::Base),
            "service" | "svc" => Some(TargetGroup::Service),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetDef {
    pub id: String,
    pub name: String,
    pub url: String,
    pub group: TargetGroup,
    pub builtin: bool,
    pub enabled: bool,
}

impl TargetDef {
    pub fn host(&self) -> String {
        host_from_url(&self.url)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetInputError {
    EmptyName,
    NameTooLong,
    EmptyUrl,
    NotHttps,
    BadHost,
    UrlTooLong,
    DuplicateUrl,
    LimitReached,
}

impl TargetInputError {
    pub fn code(self) -> &'static str {
        match self {
            TargetInputError::EmptyName => "empty_name",
            TargetInputError::NameTooLong => "name_too_long",
            TargetInputError::EmptyUrl => "empty_url",
            TargetInputError::NotHttps => "not_https",
            TargetInputError::BadHost => "bad_host",
            TargetInputError::UrlTooLong => "url_too_long",
            TargetInputError::DuplicateUrl => "duplicate_url",
            TargetInputError::LimitReached => "limit_reached",
        }
    }
}

/// Built-in targets. IDs are stable and used in the JSON file; built-in URLs
/// and groups are fixed, only `enabled` can be changed by the user.
pub fn builtin_targets() -> Vec<TargetDef> {
    vec![
        TargetDef {
            id: "cf".into(),
            name: "Cloudflare".into(),
            url: "https://cp.cloudflare.com/generate_204".into(),
            group: TargetGroup::Base,
            builtin: true,
            enabled: true,
        },
        TargetDef {
            id: "go".into(),
            name: "Google".into(),
            url: "https://www.gstatic.com/generate_204".into(),
            group: TargetGroup::Base,
            builtin: true,
            enabled: true,
        },
        TargetDef {
            id: "yt".into(),
            name: "YouTube".into(),
            url: "https://www.youtube.com/".into(),
            group: TargetGroup::Service,
            builtin: true,
            enabled: true,
        },
        TargetDef {
            id: "dc".into(),
            name: "Discord".into(),
            url: "https://discord.com/".into(),
            group: TargetGroup::Service,
            builtin: true,
            enabled: true,
        },
        TargetDef {
            id: "tg".into(),
            name: "Telegram".into(),
            url: "https://web.telegram.org/".into(),
            group: TargetGroup::Service,
            builtin: true,
            enabled: true,
        },
    ]
}

pub fn is_builtin_id(id: &str) -> bool {
    matches!(id, "cf" | "go" | "yt" | "dc" | "tg")
}

/// Host name (authority without scheme/path/port) used as the history key.
pub fn host_from_url(url: &str) -> String {
    let s = url.trim();
    let rest = if let Some(r) = s.strip_prefix("https://") {
        r
    } else if let Some(r) = s.strip_prefix("http://") {
        r
    } else {
        s
    };
    let auth = rest
        .split(|c| c == '/' || c == '?' || c == '#')
        .next()
        .unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    if auth.starts_with('[') {
        return auth.to_string();
    }
    auth.split(':').next().unwrap_or("").to_string()
}

/// Normalizes and validates a user-entered target URL.
/// Only `https://` is accepted; a bare host gets `https://` prepended.
pub fn normalize_target_url(input: &str) -> Result<String, TargetInputError> {
    let mut s = input.trim().to_string();
    if s.is_empty() {
        return Err(TargetInputError::EmptyUrl);
    }
    if s.chars().count() > WD_MAX_URL_CHARS + 16 {
        return Err(TargetInputError::UrlTooLong);
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") {
        return Err(TargetInputError::NotHttps);
    }
    if lower.starts_with("https://") {
        // keep user's case in path/query, scheme is normalized below
        s = s[8..].to_string();
    } else if s.contains("://") {
        return Err(TargetInputError::NotHttps);
    } else {
        // bare host or host/path
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(TargetInputError::BadHost);
    }
    if let Some(i) = s.find('#') {
        s.truncate(i);
    }
    let (auth, rest) = match s.find(|c| c == '/' || c == '?') {
        Some(i) => (&s[..i], &s[i..]),
        None => (s.as_str(), ""),
    };
    if auth.is_empty() || auth.contains('@') {
        return Err(TargetInputError::BadHost);
    }
    let host = if auth.starts_with('[') {
        auth.to_string()
    } else {
        auth.split(':').next().unwrap_or("").to_string()
    };
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        && !auth.starts_with('[')
    {
        return Err(TargetInputError::BadHost);
    }
    if host.len() > 255 {
        return Err(TargetInputError::BadHost);
    }
    let path = if rest.is_empty() {
        "/".to_string()
    } else if rest.starts_with('?') {
        format!("/{rest}")
    } else {
        rest.to_string()
    };
    let out = format!("https://{auth}{path}");
    if out.chars().count() > WD_MAX_URL_CHARS {
        return Err(TargetInputError::UrlTooLong);
    }
    Ok(out)
}

pub fn normalize_target_name(input: &str) -> Result<String, TargetInputError> {
    let name = input.trim();
    if name.is_empty() {
        return Err(TargetInputError::EmptyName);
    }
    if name.chars().count() > WD_MAX_NAME_CHARS {
        return Err(TargetInputError::NameTooLong);
    }
    Ok(name.to_string())
}

pub fn custom_count(targets: &[TargetDef]) -> usize {
    targets.iter().filter(|t| !t.builtin).count()
}

pub fn can_add_custom(targets: &[TargetDef]) -> bool {
    targets.len() < WD_MAX_TARGETS && custom_count(targets) < WD_MAX_CUSTOM_TARGETS
}

/// Validates user input for a new or edited target. `editing_id` is the ID of
/// the target being edited (or `None` when adding).
pub fn validate_target_input(
    name: &str,
    url: &str,
    existing: &[TargetDef],
    editing_id: Option<&str>,
) -> Result<(String, String), TargetInputError> {
    let name = normalize_target_name(name)?;
    let url = normalize_target_url(url)?;
    let lower = url.to_ascii_lowercase();
    let duplicate = existing.iter().any(|t| {
        Some(t.id.as_str()) != editing_id && t.url.to_ascii_lowercase() == lower
    });
    if duplicate {
        return Err(TargetInputError::DuplicateUrl);
    }
    if editing_id.is_none() && !can_add_custom(existing) {
        return Err(TargetInputError::LimitReached);
    }
    Ok((name, url))
}

pub fn new_custom_target_id(url: &str, existing: &[TargetDef]) -> String {
    let hash = sha256_hex(url.to_ascii_lowercase().as_bytes());
    let base: String = hash.chars().take(10).collect();
    let mut id = format!("u-{base}");
    let mut n = 2;
    while existing.iter().any(|t| t.id == id) {
        id = format!("u-{base}-{n}");
        n += 1;
    }
    id
}

pub fn add_custom_target(
    targets: &mut Vec<TargetDef>,
    name: &str,
    url: &str,
    group: TargetGroup,
) -> Result<TargetDef, TargetInputError> {
    let (name, url) = validate_target_input(name, url, targets, None)?;
    let def = TargetDef {
        id: new_custom_target_id(&url, targets),
        name,
        url,
        group,
        builtin: false,
        enabled: true,
    };
    targets.push(def.clone());
    Ok(def)
}

pub fn update_custom_target(
    targets: &mut [TargetDef],
    id: &str,
    name: &str,
    url: &str,
    group: TargetGroup,
) -> Result<(), TargetInputError> {
    let Some(pos) = targets.iter().position(|t| t.id == id && !t.builtin) else {
        return Err(TargetInputError::EmptyName);
    };
    let (name, url) = validate_target_input(name, url, targets, Some(id))?;
    let t = &mut targets[pos];
    t.name = name;
    t.url = url;
    t.group = group;
    Ok(())
}

pub fn remove_custom_target(targets: &mut Vec<TargetDef>, id: &str) -> bool {
    let before = targets.len();
    targets.retain(|t| !(t.id == id && !t.builtin));
    targets.len() != before
}

/// Re-enables all built-ins and restores their default name/URL/group. Custom
/// targets are kept as they are.
pub fn reset_builtin_targets(targets: &mut Vec<TargetDef>) {
    let defaults = builtin_targets();
    for def in defaults {
        if let Some(t) = targets.iter_mut().find(|t| t.id == def.id) {
            *t = def;
        }
    }
}

// ===================== storage =====================

pub fn watchdog_targets_path() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("watchdog-targets.json")
}

pub fn default_targets() -> Vec<TargetDef> {
    builtin_targets()
}

pub fn load_watchdog_targets() -> Vec<TargetDef> {
    load_watchdog_targets_from(&watchdog_targets_path())
}

pub fn load_watchdog_targets_from(path: &Path) -> Vec<TargetDef> {
    match fs::read_to_string(path) {
        Ok(text) => parse_watchdog_targets(&text),
        Err(_) => default_targets(),
    }
}

pub fn save_watchdog_targets(targets: &[TargetDef]) -> Result<(), String> {
    save_watchdog_targets_to(&watchdog_targets_path(), targets)
}

pub fn save_watchdog_targets_to(path: &Path, targets: &[TargetDef]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("watchdog targets dir: {e}"))?;
    }
    write_atomic(path, serialize_watchdog_targets(targets).as_bytes())
        .map_err(|e| format!("save watchdog targets: {e}"))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn serialize_watchdog_targets(targets: &[TargetDef]) -> String {
    let mut out = String::from("{\n  \"schema\": 1,\n  \"targets\": [");
    for (i, t) in targets.iter().enumerate() {
        out.push_str(if i == 0 { "\n    " } else { ",\n    " });
        out.push_str(&format!(
            "{{\"id\": {}, \"name\": {}, \"url\": {}, \"group\": {}, \"builtin\": {}, \"enabled\": {}}}",
            json_escape(&t.id),
            json_escape(&t.name),
            json_escape(&t.url),
            json_escape(t.group.as_str()),
            if t.builtin { "true" } else { "false" },
            if t.enabled { "true" } else { "false" }
        ));
    }
    if !targets.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("]\n}\n");
    out
}

fn field<'a>(obj: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn text_of(obj: &[(String, Json)], key: &str) -> String {
    match field(obj, key) {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn bool_of(v: Option<&Json>, default: bool) -> bool {
    match v {
        Some(Json::Bool(b)) => *b,
        _ => default,
    }
}

/// Tolerant parser: corrupt/unknown files fall back to the default targets.
/// Built-in entries restore their fixed name/URL/group and only take `enabled`
/// from the file; custom entries are validated, de-duplicated and limited.
pub fn parse_watchdog_targets(text: &str) -> Vec<TargetDef> {
    let mut out = builtin_targets();
    let Ok(Json::Obj(top)) = parse_json(text) else {
        return out;
    };
    let Some(Json::Arr(items)) = field(&top, "targets") else {
        return out;
    };
    let defaults = builtin_targets();
    let mut custom: Vec<TargetDef> = Vec::new();
    let mut custom_urls: Vec<String> = defaults.iter().map(|t| t.url.to_ascii_lowercase()).collect();
    for item in items {
        let Json::Obj(o) = item else { continue };
        let id = text_of(o, "id");
        let enabled = bool_of(field(o, "enabled"), true);
        if is_builtin_id(&id) {
            if let Some(t) = out.iter_mut().find(|t| t.id == id) {
                t.enabled = enabled;
            }
            continue;
        }
        if custom.len() >= WD_MAX_CUSTOM_TARGETS || out.len() + custom.len() >= WD_MAX_TARGETS {
            continue;
        }
        if bool_of(field(o, "builtin"), false) {
            continue;
        }
        let raw_url = text_of(o, "url");
        let Ok(url) = normalize_target_url(&raw_url) else {
            continue;
        };
        let lower = url.to_ascii_lowercase();
        if custom_urls.contains(&lower) {
            continue;
        }
        let name = match normalize_target_name(&text_of(o, "name")) {
            Ok(n) => n,
            Err(_) => host_from_url(&url),
        };
        let group = TargetGroup::from_str(&text_of(o, "group")).unwrap_or(TargetGroup::Service);
        let mut cid = id.trim().to_string();
        if cid.is_empty() || is_builtin_id(&cid) || out.iter().any(|t| t.id == cid) || custom.iter().any(|t| t.id == cid) {
            let mut taken: Vec<TargetDef> = out.clone();
            taken.extend(custom.iter().cloned());
            cid = new_custom_target_id(&url, &taken);
        }
        custom_urls.push(lower);
        custom.push(TargetDef {
            id: cid,
            name,
            url,
            group,
            builtin: false,
            enabled,
        });
    }
    out.extend(custom);
    out.truncate(WD_MAX_TARGETS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_two_base_three_service_targets() {
        let d = builtin_targets();
        assert_eq!(d.len(), 5);
        assert_eq!(d.iter().filter(|t| t.group == TargetGroup::Base).count(), 2);
        assert_eq!(d.iter().filter(|t| t.group == TargetGroup::Service).count(), 3);
        assert!(d.iter().all(|t| t.builtin && t.enabled));
        assert!(d.iter().all(|t| t.url.starts_with("https://")));
    }

    #[test]
    fn normalizes_urls_and_rejects_http() {
        assert_eq!(
            normalize_target_url("example.com").unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            normalize_target_url(" https://api.example.com/health#x ").unwrap(),
            "https://api.example.com/health"
        );
        assert_eq!(
            normalize_target_url("https://example.com?x=1").unwrap(),
            "https://example.com/?x=1"
        );
        assert_eq!(normalize_target_url("http://example.com"), Err(TargetInputError::NotHttps));
        assert_eq!(normalize_target_url("ftp://example.com"), Err(TargetInputError::NotHttps));
        assert_eq!(normalize_target_url(""), Err(TargetInputError::EmptyUrl));
        assert_eq!(normalize_target_url("https://"), Err(TargetInputError::BadHost));
        assert_eq!(normalize_target_url("https://user:pass@example.com"), Err(TargetInputError::BadHost));
        assert_eq!(normalize_target_url("https://exa mple.com"), Err(TargetInputError::BadHost));
        assert_eq!(normalize_target_url("https://example.com/"), Ok("https://example.com/".into()));
    }

    #[test]
    fn validate_duplicates_and_limits() {
        let mut t = builtin_targets();
        // Duplicate of built-in URL.
        assert_eq!(
            validate_target_input("X", "https://cp.cloudflare.com/generate_204", &t, None),
            Err(TargetInputError::DuplicateUrl)
        );
        // Empty/long names.
        assert_eq!(validate_target_input("  ", "example.com", &t, None), Err(TargetInputError::EmptyName));
        assert_eq!(
            validate_target_input(&"x".repeat(WD_MAX_NAME_CHARS + 1), "example.com", &t, None),
            Err(TargetInputError::NameTooLong)
        );
        // Add three custom targets (not a limit any more).
        add_custom_target(&mut t, "Instagram", "instagram.com", TargetGroup::Service).unwrap();
        add_custom_target(&mut t, "Twitch", "https://www.twitch.tv/", TargetGroup::Service).unwrap();
        add_custom_target(&mut t, "API", "https://api.example.com/health", TargetGroup::Service).unwrap();
        assert_eq!(custom_count(&t), 3);
        assert_eq!(t.len(), 8);
        assert!(can_add_custom(&t));
        // Fill up to the custom limit (45 custom + 5 built-in = 50).
        assert_eq!(WD_MAX_TARGETS, 50);
        assert_eq!(WD_MAX_CUSTOM_TARGETS, 45);
        for i in 3..WD_MAX_CUSTOM_TARGETS {
            add_custom_target(
                &mut t,
                &format!("Site {i}"),
                &format!("https://s{i}.example.com/"),
                TargetGroup::Service,
            )
            .unwrap();
        }
        assert_eq!(custom_count(&t), WD_MAX_CUSTOM_TARGETS);
        assert_eq!(t.len(), WD_MAX_TARGETS);
        assert!(!can_add_custom(&t));
        assert_eq!(
            validate_target_input("Overflow", "https://overflow.example.com/", &t, None),
            Err(TargetInputError::LimitReached)
        );
        // Editing an existing target does not count as adding and allows keeping its URL.
        let id = t
            .iter()
            .find(|x| x.url == "https://api.example.com/health")
            .unwrap()
            .id
            .clone();
        validate_target_input("API 2", "https://api.example.com/health", &t, Some(&id)).unwrap();
        // Duplicate URL against another target rejected.
        assert_eq!(
            validate_target_input("Other", "https://instagram.com", &t, Some(&id)),
            Err(TargetInputError::DuplicateUrl)
        );
    }

    #[test]
    fn serialize_parse_roundtrip_and_tolerance() {
        let mut t = builtin_targets();
        t[0].enabled = false; // disabled Cloudflare
        add_custom_target(&mut t, "Instagram", "https://www.instagram.com/", TargetGroup::Service).unwrap();
        add_custom_target(&mut t, "Мой API", "https://api.example.com/health", TargetGroup::Service).unwrap();
        let text = serialize_watchdog_targets(&t);
        assert!(text.contains("\"schema\": 1"));
        assert_eq!(parse_watchdog_targets(&text), t);
        // Corrupt / empty file -> defaults.
        assert_eq!(parse_watchdog_targets("not json"), builtin_targets());
        assert_eq!(parse_watchdog_targets("{}"), builtin_targets());
        // Built-in URL/name cannot be overridden; enabled flag is applied.
        let text = r#"{"schema":1,"targets":[{"id":"cf","name":"Evil","url":"http://evil/","group":"service","builtin":true,"enabled":false},{"id":"x","name":"My","url":"http://bad/","group":"service","enabled":true},{"id":"x2","name":"My2","url":"my.site/path","group":"base","enabled":false}]}"#;
        let p = parse_watchdog_targets(text);
        let cf = p.iter().find(|t| t.id == "cf").unwrap();
        assert!(!cf.enabled);
        assert_eq!(cf.url, "https://cp.cloudflare.com/generate_204");
        assert_eq!(cf.name, "Cloudflare");
        assert_eq!(custom_count(&p), 1);
        let c = p.iter().find(|t| !t.builtin).unwrap();
        assert_eq!(c.url, "https://my.site/path");
        assert_eq!(c.group, TargetGroup::Base);
        assert!(!c.enabled);
    }

    #[test]
    fn update_remove_and_reset_builtins() {
        let mut t = builtin_targets();
        t[0].enabled = false;
        let def = add_custom_target(&mut t, "Site", "https://site.example/", TargetGroup::Base).unwrap();
        update_custom_target(&mut t, &def.id, "Site 2", "https://site.example/health", TargetGroup::Service).unwrap();
        let c = t.iter().find(|x| x.id == def.id).unwrap();
        assert_eq!((c.name.as_str(), c.url.as_str(), c.group), ("Site 2", "https://site.example/health", TargetGroup::Service));
        assert!(remove_custom_target(&mut t, &def.id));
        assert!(!remove_custom_target(&mut t, &def.id));
        // Built-ins cannot be removed/updated as custom.
        assert!(!remove_custom_target(&mut t, "cf"));
        reset_builtin_targets(&mut t);
        assert!(t.iter().filter(|x| x.builtin).all(|x| x.enabled));
        assert_eq!(t.iter().filter(|x| x.builtin).count(), 5);
    }

    #[test]
    fn host_from_url_extracts_host() {
        assert_eq!(host_from_url("https://cp.cloudflare.com/generate_204"), "cp.cloudflare.com");
        assert_eq!(host_from_url("https://www.youtube.com"), "www.youtube.com");
        assert_eq!(host_from_url("https://example.com:8443/path?x=1"), "example.com");
        assert_eq!(host_from_url("https://user@example.com/"), "example.com");
    }
}
