//! User-editable zapret lists: validation, safe loading and atomic saving.
//!
//! Only the three `*-user.txt` files are handled here. Official lists are
//! shipped with zapret and are never edited by the manager.

use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Comment used by zapret to keep an otherwise unused list non-empty.
pub const EMPTY_PLACEHOLDER: &str = "# Never leave this file empty";
/// Example domain shipped in the official user lists.
pub const PLACEHOLDER_DOMAIN: &str = "domain.example.abc";
/// Example IP exclusion shipped in the official user list.
const PLACEHOLDER_IP: &str = "203.0.113.113";

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ListKind {
    General,
    Exclude,
    IpExclude,
}

impl ListKind {
    pub const ALL: [ListKind; 3] = [
        ListKind::General,
        ListKind::Exclude,
        ListKind::IpExclude,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            ListKind::General => "list-general-user.txt",
            ListKind::Exclude => "list-exclude-user.txt",
            ListKind::IpExclude => "ipset-exclude-user.txt",
        }
    }

    pub fn is_ip(self) -> bool {
        matches!(self, ListKind::IpExclude)
    }

    /// Short stable key used for widget ids.
    pub fn key(self) -> &'static str {
        match self {
            ListKind::General => "general",
            ListKind::Exclude => "exclude",
            ListKind::IpExclude => "ip_exclude",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IssueKind {
    Empty,
    InvalidDomain,
    InvalidIp,
    Duplicate,
    Placeholder,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Issue {
    /// 1-based source line; 0 for a whole-file issue.
    pub line: usize,
    pub kind: IssueKind,
    /// The offending line (trimmed); empty for a whole-file issue.
    pub value: String,
    /// First occurrence line for duplicates, 0 otherwise.
    pub first_line: usize,
}

impl Issue {
    pub fn is_error(&self) -> bool {
        matches!(
            self.kind,
            IssueKind::Empty | IssueKind::InvalidDomain | IssueKind::InvalidIp
        )
    }
}

#[derive(Clone, Debug)]
pub struct Validation {
    pub entries: usize,
    pub issues: Vec<Issue>,
}

impl Validation {
    pub fn errors(&self) -> usize {
        self.issues.iter().filter(|i| i.is_error()).count()
    }

    pub fn warnings(&self) -> usize {
        // Example placeholders are informational notes, not warnings.
        self.issues
            .iter()
            .filter(|i| i.kind == IssueKind::Duplicate)
            .count()
    }

    pub fn can_save(&self) -> bool {
        self.errors() == 0
    }
}

struct ParsedEntry {
    key: String,
    placeholder: bool,
}

fn parse_prefix(prefix: &str, max: u8) -> Option<u8> {
    if prefix.is_empty()
        || prefix.len() > 3
        || !prefix.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value: u32 = prefix.parse().ok()?;
    if value <= max as u32 {
        Some(value as u8)
    } else {
        None
    }
}

fn parse_domain_entry(line: &str) -> Option<ParsedEntry> {
    // A single leading `^` disables subdomain matching in zapret's hostlist
    // syntax, so `^example.com` and `example.com` are distinct entries.
    let anchored = line.starts_with('^');
    let body = line.strip_prefix('^').unwrap_or(line);
    if body.is_empty() || body.len() > 253 {
        return None;
    }
    if body.starts_with('.') || body.ends_with('.') || body.contains("..") {
        return None;
    }
    // Domain names only: this rejects spaces, http://, slashes, @, ports,
    // wildcards and non-ASCII text in one place.
    if !body
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.' || ch == '_')
    {
        return None;
    }
    for label in body.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
        {
            return None;
        }
    }
    let lower = body.to_ascii_lowercase();
    let placeholder = lower == PLACEHOLDER_DOMAIN;
    let key = if anchored {
        format!("^{lower}")
    } else {
        lower
    };
    Some(ParsedEntry { key, placeholder })
}

fn parse_ip_entry(line: &str) -> Option<ParsedEntry> {
    if line.chars().any(|ch| ch.is_whitespace()) {
        return None;
    }
    let (addr, prefix) = match line.split_once('/') {
        Some((addr, prefix)) => {
            if prefix.is_empty() || prefix.contains('/') {
                return None;
            }
            (addr, Some(prefix))
        }
        None => (line, None),
    };
    if addr.is_empty() {
        return None;
    }
    if let Ok(v4) = addr.parse::<Ipv4Addr>() {
        let max = 32u8;
        let prefix = match prefix {
            Some(p) => parse_prefix(p, max)?,
            None => max,
        };
        return Some(ParsedEntry {
            key: format!("{v4}/{prefix}"),
            placeholder: format!("{v4}") == PLACEHOLDER_IP,
        });
    }
    if let Ok(v6) = addr.parse::<Ipv6Addr>() {
        let max = 128u8;
        let prefix = match prefix {
            Some(p) => parse_prefix(p, max)?,
            None => max,
        };
        return Some(ParsedEntry {
            key: format!("{v6}/{prefix}"),
            placeholder: false,
        });
    }
    None
}

fn parse_entry(kind: ListKind, line: &str) -> Option<ParsedEntry> {
    if kind.is_ip() {
        parse_ip_entry(line)
    } else {
        parse_domain_entry(line)
    }
}

/// Validates the editor text. Errors block saving; warnings do not.
pub fn validate(kind: ListKind, text: &str) -> Validation {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut issues = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut entries = 0usize;
    let mut non_blank = false;

    for (idx, raw) in text.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        non_blank = true;
        if line.starts_with('#') {
            continue;
        }
        entries += 1;
        match parse_entry(kind, line) {
            None => issues.push(Issue {
                line: line_no,
                kind: if kind.is_ip() {
                    IssueKind::InvalidIp
                } else {
                    IssueKind::InvalidDomain
                },
                value: line.to_string(),
                first_line: 0,
            }),
            Some(parsed) => {
                if let Some(first) = seen.get(&parsed.key) {
                    issues.push(Issue {
                        line: line_no,
                        kind: IssueKind::Duplicate,
                        value: line.to_string(),
                        first_line: *first,
                    });
                } else {
                    seen.insert(parsed.key, line_no);
                }
                if parsed.placeholder {
                    issues.push(Issue {
                        line: line_no,
                        kind: IssueKind::Placeholder,
                        value: line.to_string(),
                        first_line: 0,
                    });
                }
            }
        }
    }

    if !non_blank {
        issues.insert(
            0,
            Issue {
                line: 0,
                kind: IssueKind::Empty,
                value: String::new(),
                first_line: 0,
            },
        );
    }

    Validation { entries, issues }
}

/// Converts any UTF-8 text with CRLF/CR/LF newlines to the LF-separated form
/// used by egui, dropping a UTF-8 BOM and trailing empty lines.
pub fn normalize_editor_text(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out.trim_matches('\n').to_string()
}

/// Canonical on-disk form: UTF-8 without BOM, CRLF line endings, every line
/// trimmed and terminated by CRLF.
pub fn normalize_for_save(text: &str) -> String {
    let editor = normalize_editor_text(text);
    if editor.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(editor.len() + 16);
    for line in editor.split('\n') {
        out.push_str(line.trim());
        out.push_str("\r\n");
    }
    out
}

pub fn file_path(lists_dir: &Path, kind: ListKind) -> PathBuf {
    lists_dir.join(kind.file_name())
}

/// Reads a user list into editor form. Missing files are not an error and
/// return `Ok(None)`.
pub fn read_for_edit(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes)
                .map_err(|_| "the file is not valid UTF-8".to_string())?;
            Ok(Some(normalize_editor_text(&text)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn hash_bytes(present: bool, bytes: Option<&[u8]>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    present.hash(&mut hasher);
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Content-based fingerprint of the file on disk (or of its absence).
pub fn disk_fingerprint(path: &Path) -> u64 {
    match fs::read(path) {
        Ok(bytes) => hash_bytes(true, Some(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => hash_bytes(false, None),
        Err(_) => {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            2u8.hash(&mut hasher);
            hasher.finish()
        }
    }
}

/// Folder for previous versions of the user lists. Kept in app data, never in
/// the zapret folder.
pub fn backup_root() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretManager")
        .join("list-backups")
}

fn write_backup(root: &Path, kind: ListKind, bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(root).map_err(|e| format!("backup folder: {e}"))?;
    let stamp = crate::core::now_string()
        .replace(':', "-")
        .replace(' ', "_");
    let mut path = root.join(format!("{stamp}-{}", kind.file_name()));
    let mut n = 2u32;
    while path.exists() {
        path = root.join(format!("{stamp}-{n}-{}", kind.file_name()));
        n += 1;
    }
    fs::write(&path, bytes).map_err(|e| format!("backup write: {e}"))?;
    Ok(path)
}

#[derive(Debug)]
pub struct SaveOutcome {
    pub backup: Option<PathBuf>,
    pub bytes: usize,
    pub fingerprint: u64,
    /// Editor text after normalization, to keep the UI in sync with disk.
    pub editor_text: String,
}

/// Atomically saves one user list. The previous file is backed up under
/// `backup_root` before the new version is written. Returns an error for empty
/// or invalid content; callers should normally validate first.
pub fn save(
    lists_dir: &Path,
    kind: ListKind,
    text: &str,
    backup_root: &Path,
) -> Result<SaveOutcome, String> {
    let validation = validate(kind, text);
    if !validation.can_save() {
        return Err(match validation.issues.first().map(|i| i.kind) {
            Some(IssueKind::Empty) => "empty".to_string(),
            _ => "invalid content".to_string(),
        });
    }

    let editor_text = normalize_editor_text(text);
    let content = normalize_for_save(&editor_text);
    if content.is_empty() {
        return Err("empty".to_string());
    }

    let path = file_path(lists_dir, kind);
    let mut backup = None;
    if path.is_file() {
        let previous = fs::read(&path).map_err(|e| format!("backup read: {e}"))?;
        backup = Some(write_backup(backup_root, kind, &previous)?);
    }

    fs::create_dir_all(lists_dir).map_err(|e| format!("create lists folder: {e}"))?;
    let mut last_err: Option<std::io::Error> = None;
    let mut saved = false;
    for _ in 0..16 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = lists_dir.join(format!(
            ".{}.{}.{}.tmp",
            kind.file_name(),
            std::process::id(),
            seq
        ));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        };
        let write_result = file
            .write_all(content.as_bytes())
            .and_then(|_| file.sync_all());
        drop(file);
        if let Err(e) = write_result {
            let _ = fs::remove_file(&tmp);
            last_err = Some(e);
            break;
        }
        match fs::rename(&tmp, &path) {
            Ok(()) => {
                saved = true;
                break;
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                last_err = Some(e);
                break;
            }
        }
    }
    if !saved {
        return Err(format!(
            "write: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "could not create a temporary file".to_string())
        ));
    }

    let fingerprint = hash_bytes(true, Some(content.as_bytes()));
    Ok(SaveOutcome {
        backup,
        bytes: content.len(),
        fingerprint,
        editor_text: normalize_editor_text(&content),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "zapret-lists-test-{tag}-{}-{}",
            std::process::id(),
            TEST_SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn kinds(validation: &Validation) -> Vec<IssueKind> {
        validation.issues.iter().map(|i| i.kind).collect()
    }

    #[test]
    fn domain_validation_rules() {
        let ok = validate(
            ListKind::General,
            "# comment\n\nexample.com\n^dns.google\nsub.example.co.uk\nanother-domain.net\n",
        );
        assert!(ok.can_save(), "{:?}", ok.issues);
        assert_eq!(ok.entries, 4);
        assert!(ok.issues.is_empty());

        for bad in [
            "exa mple.com",
            "http://example.com",
            "https://example.com/path",
            "example.com/path",
            "user@example.com",
            "example.com:443",
            "*.example.com",
            "^",
            "^^example.com",
            "example..com",
            "-example.com",
            "example-.com",
            "пример.рф",
        ] {
            let v = validate(ListKind::General, bad);
            assert!(!v.can_save(), "should reject {bad:?}");
            assert_eq!(kinds(&v), vec![IssueKind::InvalidDomain], "{bad:?}");
            assert_eq!(v.issues[0].line, 1);
        }

        let v = validate(ListKind::Exclude, "good.com\nbad domain\n");
        assert_eq!(v.issues.len(), 1);
        assert_eq!(v.issues[0].kind, IssueKind::InvalidDomain);
        assert_eq!(v.issues[0].line, 2);
    }

    #[test]
    fn duplicate_and_placeholder_warnings() {
        let v = validate(
            ListKind::General,
            "domain.example.abc\nExample.COM\nexample.com\n^example.com\n",
        );
        assert!(v.can_save());
        assert_eq!(v.entries, 4);
        let dups: Vec<_> = v
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::Duplicate)
            .collect();
        // `^example.com` is not a duplicate: `^` disables subdomain matching.
        assert_eq!(dups.len(), 1);
        assert_eq!((dups[0].line, dups[0].first_line), (3, 2));
        let placeholders: Vec<_> = v
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::Placeholder)
            .collect();
        assert_eq!(placeholders.len(), 1);
        assert_eq!(placeholders[0].line, 1);
        // Only the duplicate counts as a warning; the placeholder is a note.
        assert_eq!(v.warnings(), 1);
    }

    #[test]
    fn ip_validation_rules() {
        let ok = validate(
            ListKind::IpExclude,
            "# comment\n203.0.113.10\n192.168.0.0/16\n2001:db8::1\n2001:db8::/32\n::1\n",
        );
        assert!(ok.can_save(), "{:?}", ok.issues);
        assert_eq!(ok.entries, 5);

        for bad in [
            "999.1.1.1",
            "203.0.113.10/33",
            "203.0.113.10/-1",
            "203.0.113.10/",
            "203.0.113.10/24/1",
            "2001:db8::/129",
            "2001:db8::g",
            "http://203.0.113.10",
            "203.0.113.10 203.0.113.11",
            "not-an-ip",
        ] {
            let v = validate(ListKind::IpExclude, bad);
            assert!(!v.can_save(), "should reject {bad:?}");
            assert_eq!(kinds(&v), vec![IssueKind::InvalidIp], "{bad:?}");
        }

        let v = validate(
            ListKind::IpExclude,
            "203.0.113.113/32\n203.0.113.10\n203.0.113.10/32\n2001:0db8::1\n2001:db8::1/128\n",
        );
        assert!(v.can_save());
        let dups: Vec<_> = v
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::Duplicate)
            .collect();
        assert_eq!(dups.len(), 2);
        assert_eq!((dups[0].line, dups[0].first_line), (3, 2));
        assert_eq!((dups[1].line, dups[1].first_line), (5, 4));
        assert!(v
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::Placeholder && i.line == 1));
    }

    #[test]
    fn empty_file_is_blocked_but_comment_placeholder_is_allowed() {
        for empty in ["", "   \n\t\r\n", "\n\n"] {
            let v = validate(ListKind::General, empty);
            assert!(!v.can_save());
            assert_eq!(v.issues[0].kind, IssueKind::Empty);
        }
        for comments_only in [
            EMPTY_PLACEHOLDER,
            "# Never leave this file empty\n# second comment\n",
        ] {
            let v = validate(ListKind::Exclude, comments_only);
            assert!(v.can_save(), "{:?}", v.issues);
            assert_eq!(v.entries, 0);
        }
        let root = temp_root("empty");
        let dir = root.join("lists");
        let backups = root.join("backups");
        let err = save(&dir, ListKind::General, "  \n", &backups).unwrap_err();
        assert_eq!(err, "empty");
        assert!(!dir.join("list-general-user.txt").exists());
        let err = save(&dir, ListKind::General, "http://example.com\n", &backups).unwrap_err();
        assert_eq!(err, "invalid content");
        assert!(!dir.join("list-general-user.txt").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn save_normalizes_atomically_and_backs_up_previous_version() {
        let root = temp_root("save");
        let dir = root.join("zapret").join("lists");
        let backups = root.join("appdata").join("list-backups");
        fs::create_dir_all(&dir).unwrap();
        let path = file_path(&dir, ListKind::General);
        // Previous version with a BOM and LF-only line endings.
        let old_bytes = b"\xEF\xBB\xBF# old\r\nexample.org\n";
        fs::write(&path, old_bytes).unwrap();

        let outcome = save(
            &dir,
            ListKind::General,
            "\u{feff}  example.com  \r\n^dns.google\r\n# note\r\n\r\n",
            &backups,
        )
        .unwrap();
        let new_bytes = fs::read(&path).unwrap();
        assert_eq!(new_bytes, b"example.com\r\n^dns.google\r\n# note\r\n");
        assert!(!new_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(new_bytes.ends_with(b"\r\n"));
        // No bare LF inside the file.
        for (i, b) in new_bytes.iter().enumerate() {
            if *b == b'\n' {
                assert!(i > 0 && new_bytes[i - 1] == b'\r');
            }
        }
        assert_eq!(outcome.editor_text, "example.com\n^dns.google\n# note");
        assert_eq!(outcome.bytes, new_bytes.len());
        assert_eq!(outcome.fingerprint, disk_fingerprint(&path));
        let backup = outcome.backup.expect("backup path");
        assert!(backup.starts_with(&backups));
        assert!(!backup.starts_with(&dir));
        assert_eq!(fs::read(&backup).unwrap(), old_bytes);

        // No temporary files are left in the lists folder.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        // Saving the same content twice creates distinct backup names.
        let second = save(&dir, ListKind::General, "example.com\n", &backups).unwrap();
        let backup2 = second.backup.expect("second backup");
        assert_ne!(backup, backup2);
        assert_eq!(fs::read(&backup2).unwrap(), new_bytes);

        // A missing list is created without a backup.
        let ip_path = file_path(&dir, ListKind::IpExclude);
        assert!(!ip_path.exists());
        let created = save(&dir, ListKind::IpExclude, "203.0.113.10\n", &backups).unwrap();
        assert!(created.backup.is_none());
        assert_eq!(fs::read(&ip_path).unwrap(), b"203.0.113.10\r\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn load_handles_bom_crlf_and_missing_files() {
        let root = temp_root("load");
        let dir = root.join("lists");
        fs::create_dir_all(&dir).unwrap();
        let path = file_path(&dir, ListKind::General);
        assert_eq!(read_for_edit(&path).unwrap(), None);

        fs::write(&path, b"\xEF\xBB\xBFexample.com\r\nexample.org\r\n").unwrap();
        assert_eq!(
            read_for_edit(&path).unwrap().as_deref(),
            Some("example.com\nexample.org")
        );
        fs::write(&path, b"\xFF\xFEbad").unwrap();
        assert!(read_for_edit(&path).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn disk_fingerprint_tracks_content_and_absence() {
        let root = temp_root("fp");
        let path = root.join("list-exclude-user.txt");
        let missing = disk_fingerprint(&path);
        fs::write(&path, "example.com\r\n").unwrap();
        let a = disk_fingerprint(&path);
        assert_ne!(missing, a);
        // Same length, different content.
        fs::write(&path, "example.org\r\n").unwrap();
        let b = disk_fingerprint(&path);
        assert_ne!(a, b);
        fs::remove_file(&path).unwrap();
        assert_eq!(disk_fingerprint(&path), missing);
        let _ = fs::remove_dir_all(root);
    }
}
