//! IPSet/hosts list freshness checks, downloads and hosts file updates.
//!
//! Network access goes through curl; failures are classified into connection vs
//! HTTP errors so the UI can explain what happened. Also manages the auto-update flag.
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
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    GithubUnavailable,
    Failed,
}

/// Curl exit codes that mean the host could not be reached at all.
pub(crate) fn is_connection_error(code: i32) -> bool {
    matches!(code, 5 | 6 | 7 | 16 | 18 | 28 | 35 | 52 | 55 | 56 | 60)
}

pub(crate) fn classify_curl(code: i32) -> NetError {
    if is_connection_error(code) {
        NetError::GithubUnavailable
    } else {
        NetError::Failed
    }
}

pub(crate) fn download_text(url: &str) -> Result<String, NetError> {
    let out = Command::new("curl.exe")
        .args(["-s", "-f", "-L", "--max-time", "30", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| NetError::Failed)?;
    if !out.status.success() {
        return Err(classify_curl(out.status.code().unwrap_or(-1)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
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

/// Downloads and installs one list, exactly like the WPF auto-install path:
/// IPSet is overwritten, hosts entries are appended to the system hosts file.
pub(crate) fn apply_downloaded_list(env: &Env, hosts: bool, content: String) -> ListOutcome {
    if !list_needs_update(env, hosts, &content) {
        return ListOutcome::AlreadyUpToDate;
    }
    let ok = if hosts {
        append_hosts(&content)
    } else {
        fs::create_dir_all(env.lists()).is_ok()
            && fs::write(env.lists().join("ipset-all.txt"), content.as_bytes()).is_ok()
    };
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
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = std::env::temp_dir().join(format!(
        "zapret-list-download-{}-{stamp}.tmp",
        std::process::id()
    ));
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

/// Appends only the downloaded entries to the hosts file, keeping everything
/// that is already there (the "add entries" offer in the hosts update dialog).
pub fn append_hosts(content: &str) -> bool {
    let text = format!("\r\n{}", content.trim_end());
    fs::OpenOptions::new()
        .append(true)
        .open(hosts_file_path())
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .is_ok()
}

/// Fully replaces the system hosts file with the downloaded content (unlike
/// [`update_list`], which appends only the missing entries).
pub fn rewrite_hosts(content: &str) -> bool {
    let normalized = content.replace("\r\n", "\n").replace('\n', "\r\n");
    fs::write(hosts_file_path(), normalized.as_bytes()).is_ok()
}

