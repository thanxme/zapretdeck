//! IPSet/hosts list freshness checks, downloads and hosts file updates.
//!
//! Network access goes through WinHTTP (`core::http`); failures are classified
//! into connection vs HTTP errors so the UI can explain what happened. Also
//! manages the auto-update flag.
use super::*;

// ===================== List freshness (IPSet / hosts) =====================
// Mirrors ZapretService.IpsetNeedsUpdate / HostsNeedsUpdate and the WPF
// StatusChecking / StatusUpToDate / StatusUpdateAvailable / StatusError labels.
pub(crate) const IPSET_LIST_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
pub(crate) const HOSTS_LIST_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/hosts";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListStatus {
    Unknown,
    Checking,
    UpToDate,
    UpdateAvailable,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListOutcome {
    Updated,
    AlreadyUpToDate,
    DownloadFailed,
    GithubUnavailable,
    SaveFailed,
}

pub fn hosts_file_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

/// Why a GitHub request failed. `GithubUnavailable` means the connection
/// itself failed (DNS, TCP, TLS, timeout), as opposed to an HTTP error such as
/// 404/403 returned by a reachable GitHub.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetError {
    GithubUnavailable,
    Failed,
}

pub(crate) fn download_text(url: &str) -> Result<String, NetError> {
    http_get_text(url, &[], None, 30).map_err(NetError::from)
}

pub(crate) fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").trim().to_string()
}

pub fn ipset_needs_update(env: &Env, content: &str) -> bool {
    match fs::read_to_string(env.lists().join("ipset-all.txt")) {
        Ok(current) => normalize_newlines(&current) != normalize_newlines(content),
        Err(_) => true,
    }
}

pub fn hosts_needs_update(content: &str) -> bool {
    let current = match fs::read_to_string(hosts_file_path()) {
        Ok(s) => s,
        Err(_) => return true,
    };
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return false;
    }
    let first = lines[0];
    let last = lines[lines.len() - 1];
    !current.contains(first) || !current.contains(last)
}

/// Number of active hosts entries pointing youtube.com / youtu.be (these can
/// interfere with the bypass). Comments and blank lines are ignored.
pub fn hosts_youtube_conflicts(content: &str) -> usize {
    content
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| {
            let lower = l.to_ascii_lowercase();
            lower.contains("youtube.com") || lower.contains("youtu.be")
        })
        .count()
}

pub fn list_needs_update(env: &Env, hosts: bool, content: &str) -> bool {
    if hosts {
        hosts_needs_update(content)
    } else {
        ipset_needs_update(env, content)
    }
}

pub(crate) fn download_list(hosts: bool) -> Result<String, NetError> {
    download_text(if hosts { HOSTS_LIST_URL } else { IPSET_LIST_URL })
}

/// Result of checking both lists. `github_unavailable` lets the UI raise one
/// "GitHub is unreachable" notice even though the per-list status is just Error.
pub struct ListsCheck {
    pub ipset: ListStatus,
    pub hosts: ListStatus,
    pub github_unavailable: bool,
}

/// Downloads both lists and reports whether each one is current. Runs on a
/// background thread (network access), never on the UI thread.
pub fn check_lists(env: &Env) -> ListsCheck {
    let profile = ZapretProfile::detect(env);
    let mut github_unavailable = false;
    let mut check_one = |hosts: bool| match download_list(hosts) {
        Ok(c) => {
            if list_needs_update(env, hosts, &c) {
                ListStatus::UpdateAvailable
            } else {
                ListStatus::UpToDate
            }
        }
        Err(e) => {
            if e == NetError::GithubUnavailable {
                github_unavailable = true;
            }
            ListStatus::Error
        }
    };
    let ipset = check_one(false);
    let hosts = if profile.has_hosts_update {
        check_one(true)
    } else {
        ListStatus::Unknown
    };
    ListsCheck {
        ipset,
        hosts,
        github_unavailable,
    }
}

/// Downloads and installs one list: IPSet is overwritten, hosts entries are
/// appended to the system hosts file through the same backed-up routine as
/// the explicit "Update hosts" action.
pub(crate) fn apply_downloaded_list(env: &Env, hosts: bool, content: String) -> ListOutcome {
    if !list_needs_update(env, hosts, &content) {
        return ListOutcome::AlreadyUpToDate;
    }
    if hosts {
        return match update_hosts_append(&content) {
            Ok(0) => ListOutcome::AlreadyUpToDate,
            Ok(_) => ListOutcome::Updated,
            Err(_) => ListOutcome::SaveFailed,
        };
    }
    let ok = fs::create_dir_all(env.lists()).is_ok()
        && write_atomic(&env.lists().join("ipset-all.txt"), content.as_bytes()).is_ok();
    if ok {
        ListOutcome::Updated
    } else {
        ListOutcome::SaveFailed
    }
}

/// Downloads a list to a temporary file so byte progress can be reported
/// (Some(fraction) with Content-Length, None when the size is unknown).
pub(crate) fn download_text_with_progress(
    url: &str,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<String, NetError> {
    let temp = unique_temp("zapret-list-download").with_extension("tmp");
    let result = download_file_with_progress(
        url,
        &temp,
        Path::new("."),
        None,
        30,
        0,
        on_progress,
        cancel,
    );
    match result {
        Ok(()) => {
            let text = fs::read_to_string(&temp)
                .map_err(|_| NetError::Failed);
            let _ = fs::remove_file(&temp);
            text
        }
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Progress-aware variant of `update_list` for explicit user actions.
pub fn update_list_with_progress(
    env: &Env,
    hosts: bool,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> ListOutcome {
    let url = if hosts { HOSTS_LIST_URL } else { IPSET_LIST_URL };
    let content = match download_text_with_progress(url, on_progress, cancel) {
        Ok(c) => c,
        Err(NetError::GithubUnavailable) => return ListOutcome::GithubUnavailable,
        Err(NetError::Failed) => return ListOutcome::DownloadFailed,
    };
    on_progress(Some(1.0));
    apply_downloaded_list(env, hosts, content)
}

/// Progress-aware hosts download for the explicit "Update hosts" action.
pub fn download_hosts_content_with_progress(
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<String, NetError> {
    download_text_with_progress(HOSTS_LIST_URL, on_progress, cancel)
}

// ===================== Hosts: preview, backup, write, restore =====================

/// How many hosts backups are kept in `%APPDATA%\ZapretDeck\backups\hosts`.
pub const HOSTS_BACKUPS_KEEP: usize = 10;

/// Folder with automatic backups of the system hosts file.
pub fn hosts_backup_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
        .join("backups")
        .join("hosts")
}

/// One saved copy of the hosts file.
#[derive(Clone)]
pub struct HostsBackup {
    pub path: PathBuf,
    /// Human-readable local time of the copy: `31.12.2026 14:05`.
    pub label: String,
    /// Why the copy was made: `add`, `replace` or `restore`.
    pub reason: String,
    pub lines: usize,
    pub bytes: u64,
}

/// One hosts entry line: not empty and not a comment.
fn hosts_entry(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        None
    } else {
        Some(line.to_string())
    }
}

/// Comparison key of a hosts entry: whitespace collapsed and case-insensitive.
fn hosts_entry_key(line: &str) -> String {
    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// A readable list of entries in `content` (non-empty, non-comment, unique).
pub fn hosts_entries(content: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in content.lines() {
        let Some(entry) = hosts_entry(line) else {
            continue;
        };
        if seen.insert(hosts_entry_key(&entry)) {
            out.push(entry);
        }
    }
    out
}

/// Entries from the downloaded list that are not present in the current hosts
/// file yet (the preview and the append operation use this list).
pub(super) fn hosts_new_lines_at(path: &Path, content: &str) -> Vec<String> {
    let current = fs::read_to_string(path).unwrap_or_default();
    let existing: HashSet<String> = current
        .lines()
        .filter_map(hosts_entry)
        .map(|e| hosts_entry_key(&e))
        .collect();
    hosts_entries(content)
        .into_iter()
        .filter(|e| !existing.contains(&hosts_entry_key(e)))
        .collect()
}

/// New entries from the downloaded list that are not in the system hosts yet.
pub fn hosts_new_lines(content: &str) -> Vec<String> {
    hosts_new_lines_at(&hosts_file_path(), content)
}

pub(super) fn hosts_stats_at(path: &Path) -> (usize, usize) {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines = text.lines().count();
    let entries = text.lines().filter(|l| hosts_entry(l).is_some()).count();
    (lines, entries)
}

/// `(lines, entries)` of the current system hosts file.
pub fn hosts_stats() -> (usize, usize) {
    hosts_stats_at(&hosts_file_path())
}

/// Writes the system hosts file atomically (temp file in the same folder and
/// replace). The caller must have administrator rights.
fn hosts_write_atomic_at(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic(path, bytes).map_err(|e| e.to_string())
}

/// Saves the current hosts file to a timestamped backup before a change.
/// Returns Err when the backup cannot be written: the caller must then cancel
/// the hosts change.
pub(super) fn backup_hosts_at(hosts_path: &Path, backup_dir: &Path, reason: &str) -> Result<PathBuf, String> {
    let current = fs::read(hosts_path).unwrap_or_default();
    fs::create_dir_all(backup_dir).map_err(|e| format!("backup dir: {e}"))?;
    let (year, month, day, hour, minute, second) = local_time_parts();
    let base = format!(
        "hosts-{:04}{:02}{:02}-{:02}{:02}{:02}-{}",
        year, month, day, hour, minute, second, reason
    );
    let mut path = backup_dir.join(format!("{base}.bak"));
    let mut n = 2;
    while path.exists() {
        path = backup_dir.join(format!("{base}-{n}.bak"));
        n += 1;
    }
    fs::write(&path, &current).map_err(|e| format!("backup write: {e}"))?;
    prune_hosts_backups_at(backup_dir);
    Ok(path)
}

fn prune_hosts_backups_at(backup_dir: &Path) {
    let backups = list_hosts_backups_at(backup_dir);
    for old in backups.into_iter().skip(HOSTS_BACKUPS_KEEP) {
        let _ = fs::remove_file(&old.path);
    }
}

/// Parses a backup file name into `(stamp, reason, seq)`:
/// `hosts-20261231-140512-add.bak`, optionally with a `-2` duplicate suffix.
fn parse_hosts_backup_name(name: &str) -> Option<(String, String, u32)> {
    let rest = name.strip_prefix("hosts-")?.strip_suffix(".bak")?;
    // 8 digits + '-' + 6 digits = 15 chars.
    let stamp = rest.get(..15)?.to_string();
    if !stamp.as_bytes()[..8].iter().all(u8::is_ascii_digit)
        || stamp.as_bytes()[8] != b'-'
        || !stamp.as_bytes()[9..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    if rest.as_bytes().get(15) != Some(&b'-') {
        return None;
    }
    let tail = rest.get(16..)?;
    if tail.is_empty() {
        return None;
    }
    let (reason, seq) = match tail.rsplit_once('-') {
        Some((r, n)) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => {
            (r.to_string(), n.parse::<u32>().unwrap_or(1))
        }
        _ => (tail.to_string(), 1),
    };
    Some((stamp, reason, seq))
}

/// Backup label from the file-name stamp `YYYYMMDD-HHMMSS` → `DD.MM.YYYY HH:MM`.
fn backup_label(stamp: &str) -> String {
    if stamp.len() != 15 || stamp.as_bytes()[8] != b'-' {
        return stamp.to_string();
    }
    format!(
        "{}.{}.{} {}:{}",
        &stamp[6..8],
        &stamp[4..6],
        &stamp[0..4],
        &stamp[9..11],
        &stamp[11..13]
    )
}

pub(super) fn list_hosts_backups_at(backup_dir: &Path) -> Vec<HostsBackup> {
    let Ok(rd) = fs::read_dir(backup_dir) else {
        return Vec::new();
    };
    // (stamp, duplicate seq, file mtime, backup): the name stamp has a
    // one-second resolution, so the mtime orders copies made in the same
    // second with different reasons.
    let mut found: Vec<(String, u32, u128, HostsBackup)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some((stamp, reason, seq)) = parse_hosts_backup_name(&name) else {
            continue;
        };
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        let meta = e.metadata().ok();
        let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        found.push((
            stamp.clone(),
            seq,
            mtime,
            HostsBackup {
                path,
                label: backup_label(&stamp),
                reason,
                lines: text.lines().count(),
                bytes,
            },
        ));
    }
    found.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            // The Windows clock ticks coarsely, so copies with different
            // reasons can share the same second and mtime; the file name
            // breaks such ties deterministically (restore > replace > add,
            // i.e. the usual newest-first order of a backup cycle).
            .then_with(|| b.3.path.cmp(&a.3.path))
    });
    found.into_iter().map(|(_, _, _, b)| b).collect()
}

/// All hosts backups, newest first.
pub fn list_hosts_backups() -> Vec<HostsBackup> {
    list_hosts_backups_at(&hosts_backup_dir())
}

/// Appends only the entries that are missing from hosts, keeping the existing
/// content intact. A backup is made before the write; if it fails, nothing is
/// changed. Returns the number of added entries (0 = already up to date).
pub(super) fn update_hosts_append_at(hosts_path: &Path, backup_dir: &Path, content: &str) -> Result<usize, String> {
    let new_lines = hosts_new_lines_at(hosts_path, content);
    if new_lines.is_empty() {
        return Ok(0);
    }
    backup_hosts_at(hosts_path, backup_dir, "add")?;
    let mut text = fs::read_to_string(hosts_path).unwrap_or_default();
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push_str("\r\n");
        }
        text.push_str("\r\n");
    }
    text.push_str(&new_lines.join("\r\n"));
    text.push_str("\r\n");
    hosts_write_atomic_at(hosts_path, text.as_bytes())?;
    Ok(new_lines.len())
}

/// Adds the missing entries from the downloaded list to the system hosts file
/// (with a backup). Returns the number of added entries.
pub fn update_hosts_append(content: &str) -> Result<usize, String> {
    update_hosts_append_at(&hosts_file_path(), &hosts_backup_dir(), content)
}

/// Fully replaces hosts with the downloaded list (CRLF, trailing newline),
/// creating a backup first. Returns the number of entries written.
pub(super) fn update_hosts_replace_at(hosts_path: &Path, backup_dir: &Path, content: &str) -> Result<usize, String> {
    let entries = hosts_entries(content);
    let normalized = content.replace("\r\n", "\n").replace('\n', "\r\n");
    let mut text = normalized.trim_end().to_string();
    if !text.is_empty() {
        text.push_str("\r\n");
    }
    backup_hosts_at(hosts_path, backup_dir, "replace")?;
    hosts_write_atomic_at(hosts_path, text.as_bytes())?;
    Ok(entries.len())
}

/// Replaces the system hosts file with the downloaded list completely.
pub fn update_hosts_replace(content: &str) -> Result<usize, String> {
    update_hosts_replace_at(&hosts_file_path(), &hosts_backup_dir(), content)
}

/// Restores hosts from a previously saved backup (byte for byte). The current
/// hosts file is saved as a `restore` backup first, so the restore itself can
/// be undone.
pub(super) fn restore_hosts_from_backup_at(
    hosts_path: &Path,
    backup_dir: &Path,
    backup_path: &Path,
) -> Result<(), String> {
    let bytes = fs::read(backup_path).map_err(|e| format!("backup read: {e}"))?;
    backup_hosts_at(hosts_path, backup_dir, "restore")?;
    hosts_write_atomic_at(hosts_path, &bytes)
}

/// Restores the system hosts file from one of the saved backups.
pub fn restore_hosts_from_backup(backup_path: &Path) -> Result<(), String> {
    restore_hosts_from_backup_at(&hosts_file_path(), &hosts_backup_dir(), backup_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_youtube_conflicts_counts_only_active_entries() {
        let text = "\
# youtube.com comment
127.0.0.1 localhost
142.250.0.1 youtube.com
142.250.0.2 www.youtube.com # inline
203.0.113.5 youtu.be
203.0.113.6 YOUTU.BE
";
        assert_eq!(hosts_youtube_conflicts(text), 4);
        assert_eq!(hosts_youtube_conflicts(""), 0);
        assert_eq!(hosts_youtube_conflicts("# youtube.com\n# youtu.be\n"), 0);
    }
}

