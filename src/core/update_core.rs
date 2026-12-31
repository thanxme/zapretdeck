//! zapret update lifecycle: version checks, download and atomic apply with backup.
//!
//! Downloads release archives with progress and replaces the zapret folder while
//! preserving user files according to the active profile.
use super::*;

// ===================== Updates / integrity =====================
pub(crate) const VERSION_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/main/.service/version.txt";

pub(crate) fn local_version_in(base: &Path) -> String {
    if let Ok(text) = fs::read_to_string(base.join("service.bat")) {
        if let Some(line) = text.lines().find(|l| l.contains("LOCAL_VERSION=")) {
            if let Some(v) = line.split("LOCAL_VERSION=").nth(1) {
                let v = v.trim().trim_matches('"').trim();
                return v.to_string();
            }
        }
    }
    "0.0.0".into()
}

pub fn local_version(env: &Env) -> String {
    local_version_in(&env.base)
}

pub fn remote_version() -> Result<String, NetError> {
    let out = http_get_text(VERSION_URL, &[], None, 20).map_err(NetError::from)?;
    let v = out.trim().to_string();
    if v.is_empty() {
        Err(NetError::Failed)
    } else {
        Ok(v)
    }
}

pub fn version_newer(local: &str, remote: &str) -> bool {
    let parse = |v: &str| -> Vec<i64> {
        v.split('.')
            .map(|p| p.trim().parse::<i64>().unwrap_or(0))
            .collect()
    };
    let a = parse(local);
    let b = parse(remote);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return y > x;
        }
    }
    false
}

pub fn release_url(version: &str) -> String {
    format!(
        "https://github.com/Flowseal/zapret-discord-youtube/releases/download/{v}/zapret-discord-youtube-{v}.zip",
        v = version
    )
}

pub(crate) fn copy_dir_with(
    src: &Path,
    dst: &Path,
    skip_app: bool,
    on_file: &mut dyn FnMut(),
) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_with(&from, &to, skip_app, &mut *on_file)?;
        } else {
            if skip_app && is_app_file(&from) {
                continue;
            }
            let _ = fs::copy(&from, &to);
            on_file();
        }
    }
    Ok(())
}

pub(crate) fn copy_dir(src: &Path, dst: &Path, skip_app: bool) -> std::io::Result<()> {
    let mut noop = || {};
    copy_dir_with(src, dst, skip_app, &mut noop)
}

pub(crate) fn is_app_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if name == "zapretdeck.exe" || name == "zapret-ui-rust.exe" {
        return true;
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(n) = cur.file_name().and_then(|n| n.to_str()) {
            if name == n.to_lowercase() {
                return true;
            }
        }
    }
    false
}

/// Phases of the update flow, used by the UI to label the progress bar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdatePhase {
    Starting,
    Stopping,
    Backup,
    Download,
    Extracting,
    Replacing,
    Restoring,
}

/// Why an update failed. Only the download step can be caused by GitHub being
/// unreachable; extraction/backup problems are local.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdateError {
    Download(NetError),
    Extract,
}

/// Public wrapper around the curl progress downloader, used by the staged
/// update flow (the download itself is never re-implemented in update.rs).
pub fn download_update_zip(
    url: &str,
    dest: &Path,
    cwd: &Path,
    on_progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    download_with_progress(url, dest, cwd, on_progress, cancel)
}

pub fn apply_update(
    env: &Env,
    url: &str,
    create_backup: bool,
    manual_strategy: Option<&str>,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, UpdatePhase),
    cancel: &AtomicBool,
) -> Result<(), UpdateError> {
    let st = read_status(env);
    let was_service = st.service == "running" || st.service == "stopped";
    let was_manual_running = st.winws && !was_service;
    let strategy = st.strategy.clone();

    on_progress(0.0, UpdatePhase::Starting);
    on_line("[INFO] Stopping zapret service and processes...");
    on_progress(0.02, UpdatePhase::Stopping);
    kill_winws(env);
    let _ = scm_stop_and_delete("zapret", 5000);
    unload_driver(env);

    if create_backup {
        let folder = env
            .base
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "zapret".into());
        let parent = env
            .base
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| env.base.clone());
        let backup = parent.join(format!("{folder} backup {}", now_string().replace(':', "-")));
        on_line(&format!("[INFO] Backing up current files to: {}", backup.display()));
        on_progress(0.04, UpdatePhase::Backup);
        {
            let total = count_copy_files(&env.base, true).max(1);
            let mut done = 0usize;
            let mut step = |frac: f32| {
                on_progress(0.04 + 0.08 * frac, UpdatePhase::Backup);
            };
            let mut on_file = || {
                done += 1;
                if done % 8 == 0 || done == total {
                    step(done as f32 / total as f32);
                }
            };
            let _ = copy_dir_with(&env.base, &backup, true, &mut on_file);
        }
        on_progress(0.12, UpdatePhase::Backup);
    } else {
        on_line("[INFO] Backup skipped.");
        on_progress(0.12, UpdatePhase::Backup);
    }

    let zip = unique_temp("zapret-update").with_extension("zip");
    on_line("[INFO] Downloading update...");
    on_progress(0.12, UpdatePhase::Download);
    let download = {
        let mut download_progress = |frac: f32| {
            on_progress(0.12 + 0.68 * frac, UpdatePhase::Download);
        };
        download_with_progress(url, &zip, &env.base, &mut download_progress, cancel)
    };
    if let Err(e) = download {
        on_line(match e {
            NetError::GithubUnavailable => "[ERROR] GitHub is unreachable",
            NetError::Failed => "[ERROR] download failed",
        });
        return Err(UpdateError::Download(e));
    }

    let extract = unique_temp("zapret-extract");
    let _ = fs::create_dir_all(&extract);
    on_progress(0.82, UpdatePhase::Extracting);
    if let Err(err) = extract_zip(&zip, &extract) {
        on_line(&format!("[ERROR] extraction failed: {err}"));
        let _ = fs::remove_file(&zip);
        let _ = fs::remove_dir_all(&extract);
        return Err(UpdateError::Extract);
    }

    // The archive usually contains a single top-level folder.
    let mut source = extract.clone();
    if let Ok(rd) = fs::read_dir(&extract) {
        let dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        if dirs.len() == 1 {
            source = dirs[0].clone();
        }
    }

    on_line("[INFO] Replacing files...");
    on_progress(0.86, UpdatePhase::Replacing);
    {
        let total = count_copy_files(&source, true).max(1);
        let mut done = 0usize;
        let mut step = |frac: f32| {
            on_progress(0.86 + 0.08 * frac, UpdatePhase::Replacing);
        };
        let mut on_file = || {
            done += 1;
            if done % 8 == 0 || done == total {
                step(done as f32 / total as f32);
            }
        };
        let _ = copy_dir_with(&source, &env.base, true, &mut on_file);
    }
    on_progress(0.94, UpdatePhase::Replacing);
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir_all(&extract);

    on_progress(0.96, UpdatePhase::Restoring);
    if was_service {
        if let Some(name) = strategy {
            if !name.is_empty() {
                on_line(&format!("[INFO] Reinstalling service: {name}"));
                install_service(env, &name, on_line, cancel);
            }
        }
    } else if was_manual_running {
        if let Some(name) = manual_strategy {
            if !name.is_empty() {
                on_line(&format!("[INFO] Restarting strategy: {name}"));
                let _ = run_strategy(env, name, on_line, cancel);
            }
        }
    }
    on_progress(1.0, UpdatePhase::Restoring);
    Ok(())
}

/// Downloads a file with WinHTTP and reports progress. `Some(fraction)` is sent
/// when the total size is known from `Content-Length`; `None` is sent when it
/// is unknown (the caller should show an indeterminate progress state).
/// Returns `NetError::Failed` if cancelled (callers check `cancel`).
pub fn download_file_with_progress(
    url: &str,
    dest: &Path,
    cwd: &Path,
    user_agent: Option<&str>,
    max_time_secs: u32,
    retries: u32,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    let _ = cwd;
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    http_download(
        url,
        dest,
        user_agent,
        &[],
        max_time_secs,
        retries,
        on_progress,
        cancel,
    )
    .map_err(NetError::from)
}

pub(crate) fn download_with_progress(
    url: &str,
    dest: &Path,
    cwd: &Path,
    on_progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<(), NetError> {
    let mut cb = |frac: Option<f32>| {
        if let Some(f) = frac {
            on_progress(f);
        }
    };
    download_file_with_progress(url, dest, cwd, None, 0, 0, &mut cb, cancel)
}