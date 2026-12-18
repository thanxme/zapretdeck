// Update pipeline: staged download, folder swap / in-place install, helper
// process, history and result hand-off between the old and the new instance.
//
// The zapret logic itself is never re-implemented: the helper only moves files
// and then calls the original service.bat / strategy .bat through core.

use crate::core;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const FOLDER_PREFIX: &str = "zapret-discord-youtube-";

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
    fn CloseHandle(handle: Handle) -> i32;
}

const SYNCHRONIZE: u32 = 0x0010_0000;
const WAIT_OBJECT_0: u32 = 0;

fn wait_pid(pid: u32, timeout_ms: u32) -> bool {
    if pid == 0 {
        return true;
    }
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true;
        }
        let mut waited = 0u32;
        let mut exited = false;
        while waited < timeout_ms {
            let r = WaitForSingleObject(h, 500);
            waited += 500;
            if r == WAIT_OBJECT_0 {
                exited = true;
                break;
            }
        }
        CloseHandle(h);
        exited
    }
}

fn hidden_command(exe: &str) -> Command {
    let mut c = Command::new(exe);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn run_quiet(exe: &str, args: &[&str], dir: &Path) {
    let _ = hidden_command(exe)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

// ===================== paths / persistence =====================

pub fn appdata_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("ZapretDeck")
}

pub fn history_path() -> PathBuf {
    appdata_dir().join("update-history-rust.txt")
}

pub fn result_path() -> PathBuf {
    appdata_dir().join("update-result-rust.txt")
}

pub fn log_path() -> PathBuf {
    appdata_dir().join("update-log.txt")
}

fn hold_path() -> PathBuf {
    appdata_dir().join("update-hold.txt")
}

/// Remembers the version the user rolled back away from, so an automatic
/// check does not immediately install it again. Cleared by the next staged
/// update (auto or manual).
pub fn set_hold(version: &str) {
    let path = hold_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, clean(version));
}

pub fn hold_version() -> Option<String> {
    fs::read_to_string(hold_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn clear_hold() {
    let _ = fs::remove_file(hold_path());
}

/// Deletes a staged update that will not be applied (the user changed the
/// update mode or the release was rejected). Only folders created by
/// `unique_stage` are touched.
pub fn discard(plan: &Plan) {
    let ok = plan
        .stage
        .file_name()
        .map(|n| n.to_string_lossy().starts_with(".zapret-update-"))
        .unwrap_or(false);
    if ok {
        remove_dir_retry(&plan.stage);
    }
}

fn clean(s: &str) -> String {
    s.replace('\t', " ").replace('\n', " ").replace('\r', " ")
}

fn write_kv(path: &Path, pairs: &[(&str, String)]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let mut out = String::new();
    for (k, v) in pairs {
        out.push_str(k);
        out.push('=');
        out.push_str(&clean(v));
        out.push('\n');
    }
    fs::write(path, out)
}

fn read_kv(path: &Path) -> Option<HashMap<String, String>> {
    let text = fs::read_to_string(path).ok()?;
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.to_string());
        }
    }
    Some(map)
}

#[derive(Clone, Default)]
pub struct HistoryEntry {
    pub ts: String,
    pub from: String,
    pub to: String,
    pub mode: String,   // auto | manual | rollback
    pub result: String, // ok | failed | rolled_back
    pub backup: String,
    pub strategy: String,
    pub launch: String,
    pub preserved: String,
    pub error: String,
}

impl HistoryEntry {
    fn to_line(&self) -> String {
        [
            clean(&self.ts),
            clean(&self.from),
            clean(&self.to),
            clean(&self.mode),
            clean(&self.result),
            clean(&self.backup),
            clean(&self.strategy),
            clean(&self.launch),
            clean(&self.preserved),
            clean(&self.error),
        ]
        .join("\t")
    }

    fn from_line(line: &str) -> Option<HistoryEntry> {
        let p: Vec<&str> = line.split('\t').collect();
        if p.len() < 5 {
            return None;
        }
        Some(HistoryEntry {
            ts: p.first().unwrap_or(&"").to_string(),
            from: p.get(1).unwrap_or(&"").to_string(),
            to: p.get(2).unwrap_or(&"").to_string(),
            mode: p.get(3).unwrap_or(&"").to_string(),
            result: p.get(4).unwrap_or(&"").to_string(),
            backup: p.get(5).unwrap_or(&"").to_string(),
            strategy: p.get(6).unwrap_or(&"").to_string(),
            launch: p.get(7).unwrap_or(&"").to_string(),
            preserved: p.get(8).unwrap_or(&"").to_string(),
            error: p.get(9).unwrap_or(&"").to_string(),
        })
    }
}

/// Newest first.
pub fn load_history() -> Vec<HistoryEntry> {
    let text = fs::read_to_string(history_path()).unwrap_or_default();
    let mut out: Vec<HistoryEntry> = text
        .lines()
        .filter_map(HistoryEntry::from_line)
        .collect();
    out.reverse();
    out
}

pub fn append_history(entry: &HistoryEntry) {
    let path = history_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let line = format!("{}\n", entry.to_line());
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

#[derive(Clone, Default)]
pub struct UpdateResult {
    pub status: String, // ok | failed | rolled_back
    pub from: String,
    pub to: String,
    pub mode: String,
    pub backup: String,
    pub strategy: String,
    pub launch: String,
    pub bypass_restored: String,
    pub preserved: String,
    pub error: String,
    pub recorded: String,
}

pub fn write_result(r: &UpdateResult) {
    let pairs = vec![
        ("status", r.status.clone()),
        ("from", r.from.clone()),
        ("to", r.to.clone()),
        ("mode", r.mode.clone()),
        ("backup", r.backup.clone()),
        ("strategy", r.strategy.clone()),
        ("launch", r.launch.clone()),
        ("bypass_restored", r.bypass_restored.clone()),
        ("preserved", r.preserved.clone()),
        ("error", r.error.clone()),
        ("recorded", r.recorded.clone()),
    ];
    let _ = write_kv(&result_path(), &pairs);
}

/// Reads the result left by the helper and removes it, so it is shown once.
pub fn take_result() -> Option<UpdateResult> {
    let path = result_path();
    let map = read_kv(&path)?;
    let _ = fs::remove_file(&path);
    let get = |k: &str| map.get(k).cloned().unwrap_or_default();
    Some(UpdateResult {
        status: get("status"),
        from: get("from"),
        to: get("to"),
        mode: get("mode"),
        backup: get("backup"),
        strategy: get("strategy"),
        launch: get("launch"),
        bypass_restored: get("bypass_restored"),
        preserved: get("preserved"),
        error: get("error"),
        recorded: get("recorded"),
    })
}

/// Removes staging folders abandoned by an interrupted update. Only very old
/// ones are touched, so a staged update waiting for the user is never lost.
pub fn cleanup_stages(env: &core::Env) {
    let parent = env
        .base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| env.base.clone());
    let Ok(rd) = fs::read_dir(&parent) else {
        return;
    };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with(".zapret-update-") {
            continue;
        }
        let path = e.path();
        let old = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 24 * 3600)
            .unwrap_or(false);
        if old {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

// ===================== helpers =====================

pub fn strategy_file_name(name: &str) -> String {
    if name.to_lowercase().ends_with(".bat") {
        name.to_string()
    } else {
        format!("{name}.bat")
    }
}

pub fn is_canonical_folder_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix(FOLDER_PREFIX) else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
        && rest.chars().any(|c| c.is_ascii_digit())
}

fn sanitize_version(v: &str) -> String {
    let out: String = v
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if out.is_empty() {
        "0.0.0".into()
    } else {
        out
    }
}

fn unique_stage(parent: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut n = 0;
    loop {
        let name = if n == 0 {
            format!(".zapret-update-{}-{}", std::process::id(), nanos)
        } else {
            format!(".zapret-update-{}-{}-{n}", std::process::id(), nanos)
        };
        let p = parent.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

fn is_app_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if name == "zapretdeck.exe" || name == "zapretmanager.exe" || name == "zapret-ui-rust.exe" {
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

fn copy_tree(
    src: &Path,
    dst: &Path,
    overwrite: bool,
    skip_app: bool,
    cancel: &AtomicBool,
    on_file: &mut dyn FnMut(),
) -> std::io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&from, &to, overwrite, skip_app, cancel, on_file)?;
        } else {
            if skip_app && is_app_file(&from) {
                continue;
            }
            if !overwrite && to.exists() {
                continue;
            }
            fs::copy(&from, &to)?;
            on_file();
        }
    }
    Ok(())
}

/// Deletes files and folders in `dst_root` that do not exist in `src_root`.
/// Used after an in-place update so only the files of the new release and the
/// explicitly preserved user files remain. `keep_app_files` protects manager
/// executables when restoring from a backup copy that intentionally skipped
/// them.
fn remove_extras(
    src_root: &Path,
    dst_root: &Path,
    keep_app_files: bool,
    cancel: &AtomicBool,
) -> std::io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }
    if !dst_root.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dst_root)? {
        let entry = entry?;
        let dst_path = entry.path();
        let src_path = src_root.join(entry.file_name());
        let is_dir = entry.file_type()?.is_dir();
        if !src_path.exists() {
            if is_dir {
                remove_dir_retry(&dst_path);
            } else if !(keep_app_files && is_app_file(&dst_path)) {
                let _ = fs::remove_file(&dst_path);
            }
        } else if is_dir && src_path.is_dir() {
            remove_extras(&src_path, &dst_path, keep_app_files, cancel)?;
        }
    }
    Ok(())
}

fn copy_missing(
    src_root: &Path,
    dst_root: &Path,
    cancel: &AtomicBool,
    on_file: &mut dyn FnMut(),
) -> std::io::Result<usize> {
    fn walk_dir(
        src: &Path,
        dst: &Path,
        cancel: &AtomicBool,
        out: &mut usize,
        on_file: &mut dyn FnMut(),
    ) -> std::io::Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let from = entry.path();
            let to = dst.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                walk_dir(&from, &to, cancel, out, on_file)?;
            } else if !to.exists() {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                fs::copy(&from, &to)?;
                *out += 1;
                on_file();
            }
        }
        Ok(())
    }
    let mut out = 0usize;
    walk_dir(src_root, dst_root, cancel, &mut out, on_file)?;
    Ok(out)
}

fn count_files(root: &Path) -> usize {
    let mut n = 0usize;
    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                n += count_files(&e.path());
            } else {
                n += 1;
            }
        }
    }
    n
}

fn copy_file_over(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(dir) = dst.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::copy(src, dst)?;
    Ok(())
}

/// Copies only the user-editable `*-user.txt` lists, overwriting any
/// placeholders shipped in the new archive. Other list files, backups and
/// custom strategies are intentionally left out (clean reinstall).
fn copy_user_lists(src_lists: &Path, dst_lists: &Path) -> Result<usize, String> {
    if !src_lists.is_dir() {
        return Ok(0);
    }
    let rd = fs::read_dir(src_lists).map_err(|e| format!("read folder: {e}"))?;
    let mut files: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() {
                return None;
            }
            let name = e.file_name().to_string_lossy().to_string();
            Some((name, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    let mut copied = 0usize;
    for (name, path) in files {
        if !name.to_lowercase().ends_with("-user.txt") {
            continue;
        }
        copy_file_over(&path, &dst_lists.join(&name))
            .map_err(|e| format!("{name}: {e}"))?;
        copied += 1;
    }
    Ok(copied)
}

fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..80 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "rename failed")))
}

fn remove_dir_retry(path: &Path) {
    for _ in 0..20 {
        if fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

// ===================== preparation =====================

#[derive(Clone)]
pub struct Plan {
    pub stage: PathBuf,
    pub new_dir: PathBuf,
    pub old_dir: PathBuf,
    pub target_dir: PathBuf,
    pub backup_dir: Option<PathBuf>,
    pub old_version: String,
    pub new_version: String,
    pub swap: bool,
    pub rollback: bool,
    // Clean reinstall of the installed version: the folder is replaced in place
    // (same folder name). Only the `*-user.txt` lists are kept, and only when
    // the user asked for it in the reinstall dialog.
    pub reinstall: bool,
    pub preserve_user_lists: bool,
    pub preserved: usize,
    pub keep_backups: u32,
}

fn old_version(env: &core::Env) -> String {
    let v = core::local_version(env);
    if v != "0.0.0" {
        return v;
    }
    let name = env
        .base
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix(FOLDER_PREFIX) {
        let version = sanitize_version(rest);
        if version != "0.0.0" {
            return version;
        }
    }
    "0.0.0".into()
}

fn build_stage(
    env: &core::Env,
    source: &Path,
    stage: &Path,
    new_version: &str,
    keep_backups: u32,
    backup_enabled: bool,
    rollback: bool,
    reinstall: bool,
    preserve_user_lists: bool,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, core::UpdatePhase),
) -> Result<Plan, String> {
    let old_dir = env.base.clone();
    let old_name = old_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "zapret".into());
    let parent = old_dir
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| old_dir.clone());
    // A reinstall keeps the same version and folder name, so the swap path
    // (which renames into a version-named folder) is never used for it.
    let swap = !reinstall && is_canonical_folder_name(&old_name);
    let version = sanitize_version(new_version);
    let target_dir = if swap {
        parent.join(format!("{FOLDER_PREFIX}{version}"))
    } else {
        old_dir.clone()
    };

    if swap && target_dir != old_dir && target_dir.exists() {
        return Err("target_exists".into());
    }

    let new_dir = stage.join("new");
    let _ = fs::remove_dir_all(&new_dir);
    let total = count_files(source).max(1);
    let mut done = 0usize;
    let mut on_file = || {
        done += 1;
        if done % 16 == 0 || done == total {
            on_progress(0.10 + 0.50 * (done as f32 / total as f32), core::UpdatePhase::Replacing);
        }
    };
    copy_tree(source, &new_dir, true, false, cancel, &mut on_file)
        .map_err(|e| format!("copy: {e}"))?;

    // The app itself is not shipped in the zapret archive: carry the running
    // executable over, otherwise the new folder would have no manager.
    if let Ok(cur) = std::env::current_exe() {
        if let Some(name) = cur.file_name() {
            let _ = copy_file_over(&cur, &new_dir.join(name));
        }
    }

    // Preserve user files that the repository does not contain (lists, custom
    // strategies, Lua scripts) and mirror the active filter settings. A clean
    // reinstall starts from the official archive and keeps only the
    // `*-user.txt` lists, if the user left the dialog checkbox enabled.
    let keep_user_lists = !reinstall || preserve_user_lists;
    let mut preserved = 0usize;
    let target_profile = core::ZapretProfile::detect_dir(&new_dir);
    if !reinstall {
    if env.lists().is_dir() {
        let mut bump = || {};
        preserved += copy_missing(&env.lists(), &new_dir.join("lists"), cancel, &mut bump)
            .map_err(|e| format!("preserve lists: {e}"))?;
        // Files ending in "-user.txt" and list backups are user data even when
        // the repository ships an empty placeholder with the same name.
        if let Ok(rd) = fs::read_dir(env.lists()) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_file() {
                    continue;
                }
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if !(name.contains("-user") || name.ends_with(".backup")) {
                    continue;
                }
                if copy_file_over(&p, &new_dir.join("lists").join(e.file_name())).is_ok() {
                    preserved += 1;
                }
            }
        }
        // Carry the active IPSet mode and list across generations. The stub
        // differs: 1.8 uses 0.0.0.0/32 for disabled, 1.9+ uses
        // 203.0.113.113/32 for none and an empty file for any.
        let old_ipset_mode = core::read_ipset_at(&old_dir);
        let old_active = fs::read(env.lists().join("ipset-all.txt")).ok();
        let dst_active = new_dir.join("lists").join("ipset-all.txt");
        let _ = fs::create_dir_all(new_dir.join("lists"));
        match target_profile.ipset {
            core::IpSetKind::LegacyTwoState => match old_ipset_mode.as_str() {
                "none" => {
                    if fs::write(&dst_active, "0.0.0.0/32\r\n").is_ok() {
                        preserved += 1;
                    }
                }
                "loaded" => {
                    if let Some(bytes) = &old_active {
                        if fs::write(&dst_active, bytes).is_ok() {
                            preserved += 1;
                        }
                    }
                }
                // 1.8 has no "any" mode; keep the archive's loaded list.
                _ => {}
            },
            core::IpSetKind::Modern => match old_ipset_mode.as_str() {
                "none" => {
                    if fs::write(&dst_active, "203.0.113.113/32\r\n").is_ok() {
                        preserved += 1;
                    }
                }
                "any" => {
                    if fs::write(&dst_active, b"").is_ok() {
                        preserved += 1;
                    }
                }
                "loaded" => {
                    if let Some(bytes) = &old_active {
                        if fs::write(&dst_active, bytes).is_ok() {
                            preserved += 1;
                        }
                    }
                }
                _ => {}
            },
        }
    }
    // Migrate the game filter flag between generations: 1.8/1.9 keep it in
    // bin (file existence), 1.10 uses a single line, 2.0 uses key=value lines.
    // Always clear the archive's default flag first so a disabled filter does
    // not become enabled after crossing versions.
    let old_gf = core::read_game_filter_at(&old_dir);
    let _ = fs::remove_file(new_dir.join("utils").join("game_filter.enabled"));
    let _ = fs::remove_file(new_dir.join("bin").join("game_filter.enabled"));
    if old_gf.mode != 0
        && core::write_game_filter_at(&new_dir, old_gf.mode, &old_gf.tcp, &old_gf.udp)
    {
        preserved += 1;
    }
    if target_profile.has_youtube_ws && env.utils().join("youtube_ws.enabled").is_file() {
        if copy_file_over(
            &env.utils().join("youtube_ws.enabled"),
            &new_dir.join("utils").join("youtube_ws.enabled"),
        )
        .is_ok()
        {
            preserved += 1;
        }
    }
    let old_results = env.utils().join("test results");
    if target_profile.has_tests && old_results.is_dir() {
        let mut bump = || {};
        let _ = copy_tree(
            &old_results,
            &new_dir.join("utils").join("test results"),
            true,
            false,
            cancel,
            &mut bump,
        );
    }
    // Custom top-level strategies and Lua files absent from the new release.
    if let Ok(rd) = fs::read_dir(&old_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.to_ascii_lowercase())
                .unwrap_or_default();
            if ext != "bat" && ext != "lua" {
                continue;
            }
            if let Some(name) = p.file_name() {
                let dst = new_dir.join(name);
                if !dst.exists() && copy_file_over(&p, &dst).is_ok() {
                    preserved += 1;
                }
            }
        }
    }
    if old_dir.join("lua").is_dir() {
        let mut bump = || {};
        preserved += copy_missing(&old_dir.join("lua"), &new_dir.join("lua"), cancel, &mut bump)
            .unwrap_or(0);
    }
    } else if preserve_user_lists {
        preserved += copy_user_lists(&env.lists(), &new_dir.join("lists"))
            .map_err(|e| format!("preserve lists: {e}"))?;
    }

    let ts = core::now_string()
        .replace(':', "-")
        .replace(' ', "_");
    let backup_dir = if backup_enabled {
        Some(parent.join(format!("{old_name} backup {ts}")))
    } else {
        None
    };

    on_line(&format!(
        "[INFO] Staged {} ({} preserved file(s), mode={}, user_lists={})",
        version,
        preserved,
        if reinstall {
            "reinstall"
        } else if swap {
            "swap"
        } else {
            "in-place"
        },
        if keep_user_lists { "kept" } else { "dropped" }
    ));
    on_progress(0.85, core::UpdatePhase::Replacing);

    Ok(Plan {
        stage: stage.to_path_buf(),
        new_dir,
        old_dir,
        target_dir,
        backup_dir,
        old_version: old_version(env),
        new_version: version,
        swap,
        rollback,
        reinstall,
        preserve_user_lists: keep_user_lists,
        preserved,
        keep_backups: keep_backups.clamp(1, 10),
    })
}

fn find_source(extract: &Path) -> PathBuf {
    if let Ok(rd) = fs::read_dir(extract) {
        let dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        if dirs.len() == 1 {
            return dirs[0].clone();
        }
    }
    extract.to_path_buf()
}

fn validate_source(source: &Path) -> bool {
    source.join("service.bat").is_file() && source.join("bin").is_dir()
}

pub fn prepare_download(
    env: &core::Env,
    version: &str,
    keep_backups: u32,
    backup_enabled: bool,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, core::UpdatePhase),
) -> Result<Plan, String> {
    prepare_download_mode(
        env,
        version,
        keep_backups,
        backup_enabled,
        false,
        false,
        cancel,
        on_line,
        on_progress,
    )
}

fn prepare_download_mode(
    env: &core::Env,
    version: &str,
    keep_backups: u32,
    backup_enabled: bool,
    reinstall: bool,
    preserve_user_lists: bool,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, core::UpdatePhase),
) -> Result<Plan, String> {
    let parent = env
        .base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| env.base.clone());
    let stage = unique_stage(&parent);
    fs::create_dir_all(&stage).map_err(|e| format!("stage: {e}"))?;
    on_progress(0.02, core::UpdatePhase::Starting);
    on_line(&format!(
        "[INFO] Staging {} in {}",
        if reinstall { "reinstall" } else { "update" },
        stage.display()
    ));

    let zip = stage.join("update.zip");
    let url = core::release_url(version);
    on_line(if reinstall {
        "[INFO] Downloading official zapret archive..."
    } else {
        "[INFO] Downloading update..."
    });
    on_progress(0.05, core::UpdatePhase::Download);
    let mut download_progress = |frac: f32| {
        on_progress(0.05 + 0.60 * frac, core::UpdatePhase::Download);
    };
    core::download_update_zip(&url, &zip, &env.base, &mut download_progress, cancel).map_err(
        |e| match e {
            core::NetError::GithubUnavailable => "github".to_string(),
            core::NetError::Failed => "download".to_string(),
        },
    )?;

    on_progress(0.70, core::UpdatePhase::Extracting);
    on_line("[INFO] Extracting archive...");
    let extract = stage.join("extract");
    let _ = fs::create_dir_all(&extract);
    let zip_s = zip.to_string_lossy().to_string();
    let ext_s = extract.to_string_lossy().to_string();
    let status = hidden_command("tar.exe")
        .args(["-xf", &zip_s, "-C", &ext_s])
        .current_dir(&env.base)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        let _ = fs::remove_file(&zip);
        let _ = fs::remove_dir_all(&extract);
        return Err("extract".into());
    }
    let source = find_source(&extract);
    if !validate_source(&source) {
        let _ = fs::remove_file(&zip);
        let _ = fs::remove_dir_all(&extract);
        return Err("invalid_source".into());
    }

    on_progress(0.78, core::UpdatePhase::Replacing);
    let plan = build_stage(
        env,
        &source,
        &stage,
        version,
        keep_backups,
        backup_enabled,
        false,
        reinstall,
        preserve_user_lists,
        cancel,
        on_line,
        on_progress,
    )?;
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir_all(&extract);
    on_progress(1.0, core::UpdatePhase::Replacing);
    Ok(plan)
}

/// Downloads the official archive of the installed version and stages a clean
/// reinstall: the folder keeps its name. Only the `*-user.txt` lists are kept,
/// and only when `preserve_user_lists` is true; all other user files are
/// replaced by the official archive.
pub fn prepare_reinstall(
    env: &core::Env,
    keep_backups: u32,
    backup_enabled: bool,
    preserve_user_lists: bool,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, core::UpdatePhase),
) -> Result<Plan, String> {
    let version = core::resolve_reference_version(env).map_err(|e| match e {
        core::NetError::GithubUnavailable => "github".to_string(),
        core::NetError::Failed => "download".to_string(),
    })?;
    on_line(&format!(
        "[INFO] Reinstalling zapret {version} from the official archive."
    ));
    prepare_download_mode(
        env,
        &version,
        keep_backups,
        backup_enabled,
        true,
        preserve_user_lists,
        cancel,
        on_line,
        on_progress,
    )
}

/// Stages an existing folder (a backup) for a rollback. The source folder is
/// copied, never moved, so the backup stays available if the rollback fails.
pub fn prepare_from_dir(
    env: &core::Env,
    source: &Path,
    keep_backups: u32,
    backup_enabled: bool,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
    on_progress: &mut dyn FnMut(f32, core::UpdatePhase),
) -> Result<Plan, String> {
    if !validate_source(source) {
        return Err("invalid_source".into());
    }
    let parent = env
        .base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| env.base.clone());
    let stage = unique_stage(&parent);
    fs::create_dir_all(&stage).map_err(|e| format!("stage: {e}"))?;
    on_progress(0.04, core::UpdatePhase::Starting);
    let version = {
        let v = core::local_version(&core::Env {
            base: source.to_path_buf(),
        });
        if v == "0.0.0" {
            source
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        } else {
            v
        }
    };
    let plan = build_stage(
        env,
        source,
        &stage,
        &version,
        keep_backups,
        backup_enabled,
        true,
        false,
        false,
        cancel,
        on_line,
        on_progress,
    )?;
    on_progress(1.0, core::UpdatePhase::Replacing);
    Ok(plan)
}

// ===================== journal / helper =====================

#[derive(Clone, Default)]
pub struct BypassState {
    pub kind: String, // service | manual | none
    pub strategy: String,
    pub was_running: bool,
}

impl BypassState {
    pub fn capture(env: &core::Env, last_manual: Option<&str>) -> BypassState {
        let st = core::read_status(env);
        let name = st
            .strategy
            .clone()
            .or_else(|| last_manual.map(|s| s.to_string()));
        if st.service == "running" {
            BypassState {
                kind: "service".into(),
                strategy: name.map(|s| strategy_file_name(&s)).unwrap_or_default(),
                was_running: true,
            }
        } else if st.winws {
            BypassState {
                kind: "manual".into(),
                strategy: name.map(|s| strategy_file_name(&s)).unwrap_or_default(),
                was_running: true,
            }
        } else if st.service != "not_installed" {
            BypassState {
                kind: "service".into(),
                strategy: name.map(|s| strategy_file_name(&s)).unwrap_or_default(),
                was_running: false,
            }
        } else {
            BypassState {
                kind: "none".into(),
                strategy: String::new(),
                was_running: false,
            }
        }
    }
}

pub fn stop_bypass(env: &core::Env) {
    for image in ["winws.exe", "winws2.exe"] {
        run_quiet("taskkill.exe", &["/IM", image, "/F"], &env.base);
    }
    run_quiet("net.exe", &["stop", "zapret"], &env.base);
    run_quiet("sc.exe", &["delete", "zapret"], &env.base);
    run_quiet("net.exe", &["stop", "WinDivert"], &env.base);
    run_quiet("sc.exe", &["delete", "WinDivert"], &env.base);
    run_quiet("net.exe", &["stop", "monkey"], &env.base);
    run_quiet("sc.exe", &["delete", "monkey"], &env.base);
    run_quiet("net.exe", &["stop", "WinDivert14"], &env.base);
    run_quiet("sc.exe", &["delete", "WinDivert14"], &env.base);
    std::thread::sleep(Duration::from_millis(600));
}

pub fn restore_bypass(env: &core::Env, state: &BypassState, on_line: &mut dyn FnMut(&str)) -> bool {
    if state.kind == "none" {
        return true;
    }
    // The bypass was running (or installed) but the strategy is unknown: do
    // not pretend it was restored, the UI must warn the user.
    if state.strategy.is_empty() {
        return false;
    }
    let cancel = AtomicBool::new(false);
    let mut log = |s: &str| on_line(s);
    if state.kind == "service" {
        let code = core::install_service(env, &state.strategy, &mut log, &cancel);
        if code != 0 {
            return false;
        }
        if !state.was_running {
            core::stop_service(env);
        }
        true
    } else if state.kind == "manual" {
        core::run_strategy(env, &state.strategy, &mut log, &cancel) == 0
    } else {
        true
    }
}

/// Data needed to apply a staged update from a background thread (the egui
/// loop is paused while the window is hidden, so auto updates cannot rely on
/// it).
#[derive(Clone)]
pub struct ApplyJob {
    pub plan: Plan,
    pub auto: bool,
    pub auto_select: bool,
    pub start_with_windows: bool,
    pub noelevate: bool,
    pub last_manual: Option<String>,
}

/// Stops the bypass and starts the detached helper. Must be followed by
/// process exit; the helper waits for this process and restarts the app.
pub fn apply_from_background(job: &ApplyJob) -> Result<(), String> {
    let env = core::Env {
        base: job.plan.old_dir.clone(),
    };
    let state = BypassState::capture(&env, job.last_manual.as_deref());
    append_log(&log_path(), "[UPDATE] Stopping the bypass before the folder switch...");
    stop_bypass(&env);
    append_log(
        &log_path(),
        &format!(
            "[UPDATE] Bypass stopped ({}: {})",
            state.kind,
            if state.strategy.is_empty() {
                "-"
            } else {
                &state.strategy
            }
        ),
    );
    start_helper(
        &job.plan,
        &state,
        job.auto,
        !job.auto,
        job.auto_select,
        job.start_with_windows,
        job.noelevate,
    )
}

fn journal_pairs(
    plan: &Plan,
    state: &BypassState,
    auto: bool,
    was_visible: bool,
    auto_select: bool,
    start_with_windows: bool,
    parent_pid: u32,
    noelevate: bool,
) -> Vec<(&'static str, String)> {
    let app_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "ZapretDeck.exe".into());
    vec![
        ("mode", if plan.swap { "swap" } else { "inplace" }.into()),
        ("old", plan.old_dir.to_string_lossy().to_string()),
        ("new", plan.new_dir.to_string_lossy().to_string()),
        ("target", plan.target_dir.to_string_lossy().to_string()),
        (
            "backup",
            plan.backup_dir
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
        ),
        ("stage", plan.stage.to_string_lossy().to_string()),
        ("app_exe", app_exe),
        ("old_version", plan.old_version.clone()),
        ("new_version", plan.new_version.clone()),
        ("rollback", if plan.rollback { "1" } else { "0" }.into()),
        ("reinstall", if plan.reinstall { "1" } else { "0" }.into()),
        ("auto", if auto { "1" } else { "0" }.into()),
        ("background", if auto || !was_visible { "1" } else { "0" }.into()),
        ("was_visible", if was_visible { "1" } else { "0" }.into()),
        ("auto_select", if auto_select { "1" } else { "0" }.into()),
        (
            "start_with_windows",
            if start_with_windows { "1" } else { "0" }.into(),
        ),
        ("bypass_kind", state.kind.clone()),
        ("strategy", state.strategy.clone()),
        ("was_running", if state.was_running { "1" } else { "0" }.into()),
        ("preserved", plan.preserved.to_string()),
        ("keep", plan.keep_backups.to_string()),
        ("parent_pid", parent_pid.to_string()),
        ("noelevate", if noelevate { "1" } else { "0" }.into()),
        ("log", log_path().to_string_lossy().to_string()),
        ("result", result_path().to_string_lossy().to_string()),
    ]
}

/// Writes the journal, copies the helper executable and starts it detached.
/// The caller must close the app right after this returns `Ok`.
pub fn start_helper(
    plan: &Plan,
    state: &BypassState,
    auto: bool,
    was_visible: bool,
    auto_select: bool,
    start_with_windows: bool,
    noelevate: bool,
) -> Result<(), String> {
    let journal = plan.stage.join("journal.txt");
    let pairs = journal_pairs(
        plan,
        state,
        auto,
        was_visible,
        auto_select,
        start_with_windows,
        std::process::id(),
        noelevate,
    );
    write_kv(&journal, &pairs).map_err(|e| format!("journal: {e}"))?;

    let cur = std::env::current_exe().map_err(|e| format!("exe: {e}"))?;
    let helper = plan.stage.join("helper.exe");
    copy_file_over(&cur, &helper).map_err(|e| format!("helper copy: {e}"))?;

    let mut cmd = Command::new(&helper);
    cmd.arg("--apply-update")
        .arg(&journal)
        .current_dir(&plan.stage)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.spawn().map_err(|e| format!("helper spawn: {e}"))?;
    Ok(())
}

fn append_log(path: &Path, line: &str) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| writeln!(f, "[{}] {}", core::now_string(), line));
}

/// Removes the staging folder right after the helper has finished. The helper
/// executable itself is still running from that folder, so it removes
/// everything else immediately and lets a detached `cmd` delete the rest once
/// this process has exited. Only folders created by `unique_stage` are touched.
/// Starts a detached hidden `cmd` that removes `dir` in a couple of seconds,
/// after the current process has exited. Only used for our own folders.
pub fn schedule_dir_removal(dir: &Path) {
    let dir_s = dir.to_string_lossy().to_string();
    let inner = format!("ping -n 2 127.0.0.1 >nul & rmdir /s /q \"{dir_s}\"");
    let _ = hidden_command("cmd.exe")
        .raw_arg(format!("/d /s /c \"{inner}\""))
        .current_dir(dir.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn();
}

fn cleanup_stage_after_exit(stage: &Path) {
    let Some(name) = stage.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return;
    };
    if !name.starts_with(".zapret-update-") {
        return;
    }
    if let Ok(rd) = fs::read_dir(stage) {
        for e in rd.flatten() {
            let lower = e.file_name().to_string_lossy().to_lowercase();
            if lower == "helper.exe" {
                continue;
            }
            let p = e.path();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                remove_dir_retry(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    }
    let _ = fs::remove_dir(stage);
    schedule_dir_removal(stage);
}

/// Removes every leftover staging folder next to the zapret directory.
pub fn clear_all_stages(env: &core::Env) {
    let parent = env
        .base
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| env.base.clone());
    let Ok(rd) = fs::read_dir(&parent) else {
        return;
    };
    for e in rd.flatten() {
        if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        if e.file_name().to_string_lossy().starts_with(".zapret-update-") {
            remove_dir_retry(&e.path());
        }
    }
}

/// Removes every backup folder created by the app for the current zapret
/// directory. Returns the number of folders that are gone.
pub fn clear_backups(env: &core::Env) -> usize {
    let mut n = 0;
    for p in core::list_backups(env) {
        remove_dir_retry(&p);
        if !p.exists() {
            n += 1;
        }
    }
    n
}

/// Removes files and subfolders of a component directory, keeping its
/// `backups` folder intact. The component folder itself is removed only when
/// nothing (no backups) remains.
fn clear_component_except_backups(dir: &Path) -> usize {
    let mut n = 0;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if name == "backups" {
            continue;
        }
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            remove_dir_retry(&p);
            if !p.exists() {
                n += 1;
            }
        } else if fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    if fs::remove_dir(dir).is_ok() {
        n += 1;
    }
    n
}

/// Deletes app settings, logs, notifications, reports, temporary files and
/// staging folders inside `dir`, preserving backup folders (`backups`,
/// `tgws\backups`, `dpidetector\backups`). Returns the number of removed
/// entries.
fn clear_app_data_in(dir: &Path) -> usize {
    let mut n = 0;
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if name == "backups" {
                    continue;
                }
                if name == "tgws" || name == "dpidetector" {
                    n += clear_component_except_backups(&p);
                    continue;
                }
                remove_dir_retry(&p);
                if !p.exists() {
                    n += 1;
                }
            } else if fs::remove_file(&p).is_ok() {
                n += 1;
            }
        }
    }
    let _ = fs::remove_dir(dir);
    n
}

/// Deletes app data in `%APPDATA%\ZapretDeck` while keeping backups.
pub fn clear_app_data() -> usize {
    clear_app_data_in(&appdata_dir())
}

fn clear_appdata_backups_in(dir: &Path) -> usize {
    let mut n = 0;
    for rel in [
        vec!["backups"],
        vec!["tgws", "backups"],
        vec!["dpidetector", "backups"],
    ] {
        let mut p = dir.to_path_buf();
        for part in rel {
            p.push(part);
        }
        if p.is_dir() {
            remove_dir_retry(&p);
            if !p.exists() {
                n += 1;
            }
        }
    }
    let _ = fs::remove_dir(dir.join("tgws"));
    let _ = fs::remove_dir(dir.join("dpidetector"));
    let _ = fs::remove_dir(dir);
    n
}

/// Removes all backup folders stored under `%APPDATA%\ZapretDeck`:
/// self-update backups and backups of the official Telegram/DPI components.
/// Used only by "Delete app data" with the "also delete backups" option.
pub fn clear_appdata_backups() -> usize {
    clear_appdata_backups_in(&appdata_dir())
}

fn launch_app(target: &Path, app_exe: &str, background: bool, noelevate: bool) -> bool {
    let exe = target.join(app_exe);
    if !exe.is_file() {
        return false;
    }
    let mut args: Vec<&str> = Vec::new();
    if background {
        args.push("--background");
    }
    if noelevate {
        args.push("--noelevate");
    }
    let mut cmd = Command::new(&exe);
    cmd.args(&args)
        .current_dir(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn().is_ok()
}

/// Timestamp part of a backup folder name (`<name> backup YYYY-MM-DD_HH-MM-SS`).
fn backup_stamp(name: &str) -> &str {
    name.rsplit_once(" backup ").map(|(_, s)| s).unwrap_or(name)
}

fn prune_backups(parent: &Path, prefix: &str, keep: u32) {
    let Ok(rd) = fs::read_dir(parent) else {
        return;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(prefix) && n.contains(" backup "))
        .collect();
    // Newest first by the timestamp, not by the whole name: for canonical
    // names the version prefix would otherwise outrank the date.
    names.sort_by(|a, b| backup_stamp(b).cmp(backup_stamp(a)).then_with(|| b.cmp(a)));
    for name in names.into_iter().skip(keep.max(1) as usize) {
        remove_dir_retry(&parent.join(name));
    }
}

fn verify_target(target: &Path, app_exe: &str) -> bool {
    target.join("service.bat").is_file()
        && target.join("bin").is_dir()
        && target.join(app_exe).is_file()
}

struct Journal {
    map: HashMap<String, String>,
}

impl Journal {
    fn load(path: &Path) -> Option<Journal> {
        Some(Journal {
            map: read_kv(path)?,
        })
    }
    fn get(&self, k: &str) -> &str {
        self.map.get(k).map(|s| s.as_str()).unwrap_or("")
    }
    fn path(&self, k: &str) -> PathBuf {
        PathBuf::from(self.get(k))
    }
    fn u32(&self, k: &str) -> u32 {
        self.get(k).parse().unwrap_or(0)
    }
}

struct SwapOutcome {
    status: String,
    bypass_restored: bool,
    error: String,
}

pub fn run_helper(journal_path: &str) -> i32 {
    let Some(j) = Journal::load(Path::new(journal_path)) else {
        return 1;
    };
    let log = j.path("log");
    append_log(&log, "helper started");
    let app_exe = j.get("app_exe").to_string();
    let auto = j.get("auto") == "1";
    let background = j.get("background") == "1";
    let noelevate = j.get("noelevate") == "1";
    let old = j.path("old");
    let target = j.path("target");
    let mode = j.get("mode").to_string();
    let rollback = j.get("rollback") == "1";
    let reinstall = j.get("reinstall") == "1";
    let keep = j.u32("keep");
    let helper_mode = if rollback {
        "rollback"
    } else if reinstall {
        "reinstall"
    } else if auto {
        "auto"
    } else {
        "manual"
    };

    if !wait_pid(j.u32("parent_pid"), 300_000) {
        append_log(&log, "parent did not exit; aborting");
        let r = UpdateResult {
            status: "failed".into(),
            from: j.get("old_version").into(),
            to: j.get("new_version").into(),
            mode: helper_mode.into(),
            backup: j.get("backup").into(),
            strategy: j.get("strategy").into(),
            launch: j.get("bypass_kind").into(),
            bypass_restored: "0".into(),
            preserved: j.get("preserved").into(),
            error: "parent_timeout".into(),
            recorded: "1".into(),
        };
        append_history(&HistoryEntry {
            ts: core::now_string(),
            from: r.from.clone(),
            to: r.to.clone(),
            mode: r.mode.clone(),
            result: r.status.clone(),
            backup: r.backup.clone(),
            strategy: r.strategy.clone(),
            launch: r.launch.clone(),
            preserved: r.preserved.clone(),
            error: r.error.clone(),
        });
        write_result(&r);
        let _ = launch_app(&old, &app_exe, background, noelevate);
        cleanup_stage_after_exit(&j.path("stage"));
        return 1;
    }

    let mut outcome = if mode == "swap" {
        apply_swap(&j, &log)
    } else {
        apply_inplace(&j, &log)
    };

    if outcome.status == "ok" {
        // Zapret files were replaced by the helper: a previously saved
        // integrity report describes the old folder and is no longer valid.
        core::clear_saved_integrity();
        let env_new = core::Env {
            base: target.clone(),
        };
        // Keep the "Hide WinDivert from anti-cheats" setting in effect after
        // an update/rollback. A compatible hide is re-applied silently; an
        // incompatible one leaves the bypass on official files, turns the
        // toggle off and leaves a warning notification for the new instance.
        let settings = core::Settings::load();
        if settings.hide_windivert {
            core::unload_driver(&env_new);
            match core::reapply_hide_after_update(&env_new, &settings.hide_windivert_source) {
                Ok(()) => append_log(&log, "hide re-applied after update"),
                Err(err) => {
                    append_log(&log, &format!("hide reapply failed: {err}"));
                    let mut s = core::Settings::load();
                    s.hide_windivert = false;
                    s.save();
                    let text = if settings.lang == "ru" {
                        "Скрытие WinDivert от античитов не восстановлено после обновления zapret: файлы скрытия несовместимы или недоступны. Тумблер скрытия выключен, обход оставлен на официальных файлах."
                    } else {
                        "WinDivert hiding was not restored after the zapret update: the hide files are incompatible or unavailable. The hiding toggle was turned off and the bypass was left on the official files."
                    };
                    core::set_pending_notice(text);
                }
            }
        }
        let state = BypassState {
            kind: j.get("bypass_kind").to_string(),
            strategy: j.get("strategy").to_string(),
            was_running: j.get("was_running") == "1",
        };
        let mut log_fn = |s: &str| append_log(&log, s);
        let restored = restore_bypass(&env_new, &state, &mut log_fn);
        outcome.bypass_restored = restored;
        if !restored && state.kind != "none" {
            outcome.error = "bypass_restore_failed".into();
        }
        if mode == "swap" {
            prune_backups(
                target.parent().unwrap_or(Path::new(".")),
                FOLDER_PREFIX,
                keep,
            );
        } else {
            let old_name = old
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            prune_backups(
                old.parent().unwrap_or(Path::new(".")),
                &old_name,
                keep,
            );
        }
    }

    let result = UpdateResult {
        status: outcome.status.clone(),
        from: j.get("old_version").to_string(),
        to: j.get("new_version").to_string(),
        mode: helper_mode.into(),
        backup: j.get("backup").to_string(),
        strategy: j.get("strategy").to_string(),
        launch: j.get("bypass_kind").to_string(),
        bypass_restored: if outcome.bypass_restored { "1" } else { "0" }.into(),
        preserved: j.get("preserved").to_string(),
        error: outcome.error.clone(),
        recorded: "1".into(),
    };
    append_history(&HistoryEntry {
        ts: core::now_string(),
        from: result.from.clone(),
        to: result.to.clone(),
        mode: result.mode.clone(),
        result: result.status.clone(),
        backup: result.backup.clone(),
        strategy: result.strategy.clone(),
        launch: result.launch.clone(),
        preserved: result.preserved.clone(),
        error: result.error.clone(),
    });
    write_result(&result);
    append_log(
        &log,
        &format!(
            "finished: status={} restored={} error={}",
            result.status, result.bypass_restored, result.error
        ),
    );

    if outcome.status == "ok" {
        let _ = launch_app(&target, &app_exe, background, noelevate);
        cleanup_stage_after_exit(&j.path("stage"));
        0
    } else {
        // Rollback should have restored the old folder; start it so the user
        // sees the failure notification.
        let _ = launch_app(&old, &app_exe, background, noelevate);
        cleanup_stage_after_exit(&j.path("stage"));
        1
    }
}

fn apply_swap(j: &Journal, log: &Path) -> SwapOutcome {
    let old = j.path("old");
    let new = j.path("new");
    let target = j.path("target");
    let backup = j.path("backup");
    let temp_old = j.path("stage").join("old");
    let app_exe = j.get("app_exe");

    if target.exists() {
        append_log(log, "target already exists; aborting");
        return SwapOutcome {
            status: "failed".into(),
            bypass_restored: false,
            error: "target_exists".into(),
        };
    }

    let old_store = if backup.as_os_str().is_empty() {
        temp_old
    } else {
        backup
    };
    if old_store.exists() {
        append_log(log, "backup target already exists; aborting");
        return SwapOutcome {
            status: "failed".into(),
            bypass_restored: false,
            error: "backup_exists".into(),
        };
    }

    if let Err(e) = rename_retry(&old, &old_store) {
        append_log(log, &format!("rename old failed: {e}"));
        return SwapOutcome {
            status: "failed".into(),
            bypass_restored: false,
            error: format!("rename_old: {e}"),
        };
    }

    if let Err(e) = rename_retry(&new, &target) {
        append_log(log, &format!("rename new failed: {e}"));
        let _ = rename_retry(&old_store, &old);
        return SwapOutcome {
            status: "rolled_back".into(),
            bypass_restored: false,
            error: format!("rename_new: {e}"),
        };
    }

    if !verify_target(&target, app_exe) {
        append_log(log, "target verification failed; rolling back");
        let _ = rename_retry(&target, &new);
        let _ = rename_retry(&old_store, &old);
        return SwapOutcome {
            status: "rolled_back".into(),
            bypass_restored: false,
            error: "verify".into(),
        };
    }

    if j.get("backup").is_empty() && old_store.exists() {
        remove_dir_retry(&old_store);
    }
    append_log(log, "folder swap complete");
    SwapOutcome {
        status: "ok".into(),
        bypass_restored: false,
        error: String::new(),
    }
}

fn apply_inplace(j: &Journal, log: &Path) -> SwapOutcome {
    let old = j.path("old");
    let new = j.path("new");
    let backup = j.path("backup");
    let stage_old = j.path("stage").join("old");
    let cancel = AtomicBool::new(false);
    let mut noop = || {};

    let restore_src = if backup.as_os_str().is_empty() {
        if let Err(e) = copy_tree(&old, &stage_old, true, true, &cancel, &mut noop) {
            append_log(log, &format!("temporary backup failed: {e}"));
            return SwapOutcome {
                status: "failed".into(),
                bypass_restored: false,
                error: format!("backup: {e}"),
            };
        }
        stage_old.clone()
    } else {
        if let Err(e) = copy_tree(&old, &backup, true, true, &cancel, &mut noop) {
            append_log(log, &format!("backup failed: {e}"));
            return SwapOutcome {
                status: "failed".into(),
                bypass_restored: false,
                error: format!("backup: {e}"),
            };
        }
        backup
    };

    if let Err(e) = copy_tree(&new, &old, true, false, &cancel, &mut noop) {
        append_log(log, &format!("in-place copy failed: {e}; restoring"));
        let _ = remove_extras(&restore_src, &old, true, &cancel);
        let _ = copy_tree(&restore_src, &old, true, false, &cancel, &mut noop);
        return SwapOutcome {
            status: "rolled_back".into(),
            bypass_restored: false,
            error: format!("copy: {e}"),
        };
    }
    if let Err(e) = remove_extras(&new, &old, false, &cancel) {
        append_log(log, &format!("in-place cleanup failed: {e}; restoring"));
        let _ = remove_extras(&restore_src, &old, true, &cancel);
        let _ = copy_tree(&restore_src, &old, true, false, &cancel, &mut noop);
        return SwapOutcome {
            status: "rolled_back".into(),
            bypass_restored: false,
            error: format!("cleanup: {e}"),
        };
    }

    if j.get("backup").is_empty() {
        remove_dir_retry(&stage_old);
    }
    append_log(log, "in-place update complete");
    SwapOutcome {
        status: "ok".into(),
        bypass_restored: false,
        error: String::new(),
    }
}

// ===================== ZapretDeck self-update =====================

pub const MANAGER_LATEST_URL: &str =
    "https://github.com/thanxme/zapretdeck/releases/latest/download/latest.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagerRelease {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub notes: String,
}

#[derive(Clone, Debug)]
pub struct ManagerHistoryEntry {
    pub ts: String,
    pub from: String,
    pub to: String,
    pub result: String,
    pub error: String,
}

#[derive(Clone, Debug)]
pub struct ManagerBackup {
    pub path: PathBuf,
    pub version: String,
    pub modified: u64,
}

#[derive(Clone, Debug)]
pub struct ManagerUpdateJob {
    pub target: PathBuf,
    pub new_exe: PathBuf,
    pub old_version: String,
    pub new_version: String,
    pub background: bool,
    pub noelevate: bool,
    pub create_backup: bool,
    pub keep_backups: u32,
    pub restore: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManagerStartNotice {
    Updated { from: String },
    RolledBack { failed: String },
    Restored { from: String },
}

pub fn manager_updates_dir() -> PathBuf {
    appdata_dir().join("updates")
}

pub fn manager_backups_dir() -> PathBuf {
    appdata_dir().join("backups").join("manager")
}

pub fn manager_history_path() -> PathBuf {
    appdata_dir().join("manager-update-history.txt")
}

pub fn manager_log_path() -> PathBuf {
    manager_updates_dir().join("manager-update.log")
}

pub fn manager_journal_path() -> PathBuf {
    manager_updates_dir().join("manager-journal.txt")
}

pub fn manager_start_marker_path() -> PathBuf {
    manager_updates_dir().join("manager-start-ok.txt")
}

pub fn manager_helper_path() -> PathBuf {
    manager_updates_dir().join("helper-manager.exe")
}

pub fn manager_download_path(version: &str) -> PathBuf {
    manager_updates_dir().join(format!("ZapretDeck-{}.exe", sanitize_version(version)))
}

fn manager_hold_path() -> PathBuf {
    appdata_dir().join("manager-update-hold.txt")
}

pub fn manager_hold_version() -> Option<String> {
    fs::read_to_string(manager_hold_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn set_manager_hold(version: &str) {
    let p = manager_hold_path();
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(p, clean(version));
}

pub fn clear_manager_hold() {
    let _ = fs::remove_file(manager_hold_path());
}

pub fn parse_manager_version(v: &str) -> Option<(u64, u64, u64)> {
    let s = v.trim().trim_start_matches('v');
    let numeric = s.split(['-', '+']).next()?.trim();
    if numeric.is_empty() {
        return None;
    }
    let mut it = numeric.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().unwrap_or("0").parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn manager_version_newer(local: &str, remote: &str) -> bool {
    match (parse_manager_version(local), parse_manager_version(remote)) {
        (Some(l), Some(r)) => r > l,
        _ => false,
    }
}

fn json_skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\r' | b'\t') {
        i += 1;
    }
    i
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let bytes = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(&needle) {
        let start = from + rel + needle.len();
        let mut i = json_skip_ws(bytes, start);
        if i < bytes.len() && bytes[i] == b':' {
            i = json_skip_ws(bytes, i + 1);
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
                let mut out = String::new();
                while i < bytes.len() {
                    let ch = text[i..].chars().next()?;
                    i += ch.len_utf8();
                    if ch == '"' {
                        return Some(out);
                    }
                    if ch == '\\' {
                        if i >= bytes.len() {
                            return None;
                        }
                        let esc = text[i..].chars().next()?;
                        i += esc.len_utf8();
                        match esc {
                            '"' => out.push('"'),
                            '\\' => out.push('\\'),
                            '/' => out.push('/'),
                            'b' => out.push('\u{0008}'),
                            'f' => out.push('\u{000c}'),
                            'n' => out.push('\n'),
                            'r' => out.push('\r'),
                            't' => out.push('\t'),
                            'u' => {
                                if i + 4 <= bytes.len() {
                                    if let Ok(cp) = u32::from_str_radix(&text[i..i + 4], 16) {
                                        if let Some(c) = char::from_u32(cp) {
                                            out.push(c);
                                        }
                                    }
                                    i += 4;
                                }
                            }
                            other => out.push(other),
                        }
                    } else {
                        out.push(ch);
                    }
                }
                return None;
            }
        }
        from = start;
    }
    None
}

fn json_u64_field(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let bytes = text.as_bytes();
    let pos = text.find(&needle)?;
    let mut i = json_skip_ws(bytes, pos + needle.len());
    if i >= bytes.len() || bytes[i] != b':' {
        return None;
    }
    i = json_skip_ws(bytes, i + 1);
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    text[start..i].parse().ok()
}

pub fn parse_manager_manifest(text: &str) -> Result<ManagerRelease, String> {
    let version = json_string_field(text, "version")
        .ok_or_else(|| "manifest".to_string())?
        .trim()
        .trim_start_matches('v')
        .to_string();
    if parse_manager_version(&version).is_none() {
        return Err("manifest".into());
    }
    let url = json_string_field(text, "url").ok_or_else(|| "manifest".to_string())?;
    let test_override = option_env!("ZAPRETDECK_TEST_MANIFEST_URL")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    // The legacy repository URL is accepted for the transition release so
    // both old and new builds can use the same manifest (GitHub redirects the
    // old repository paths to the renamed one).
    let allowed = url.starts_with("https://github.com/thanxme/zapretdeck/releases/")
        || url.starts_with("https://github.com/thanxme/zapret-manager/releases/")
        || (test_override
            && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")));
    if !allowed {
        return Err("manifest".into());
    }
    let sha256 = json_string_field(text, "sha256")
        .ok_or_else(|| "manifest".to_string())?
        .trim()
        .to_lowercase();
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("manifest".into());
    }
    let size = json_u64_field(text, "size").unwrap_or(0);
    let notes = json_string_field(text, "notes").unwrap_or_default();
    Ok(ManagerRelease {
        version,
        url,
        sha256,
        size,
        notes,
    })
}

fn curl_text(url: &str, cwd: &Path) -> Result<String, String> {
    let ua = concat!("ZapretDeck/", env!("CARGO_PKG_VERSION"));
    let out = hidden_command("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "25",
            "-A",
            ua,
            url,
        ])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "github".to_string())?;
    if !out.status.success() {
        // curl exit code 22 = HTTP error (404 when no release/manifest yet).
        return if out.status.code() == Some(22) {
            Err("http".into())
        } else {
            Err("github".into())
        };
    }
    String::from_utf8(out.stdout).map_err(|_| "manifest".to_string())
}

/// Update manifest URL. A test build may override it at compile time with
/// `ZAPRETDECK_TEST_MANIFEST_URL` (e.g. a local HTTP server for U-A checks);
/// release builds always use the public GitHub URL above.
pub fn manager_latest_url() -> &'static str {
    if let Some(url) = option_env!("ZAPRETDECK_TEST_MANIFEST_URL") {
        let url = url.trim();
        if !url.is_empty() {
            return url;
        }
    }
    MANAGER_LATEST_URL
}

pub fn fetch_manager_release(cwd: &Path) -> Result<ManagerRelease, String> {
    let text = curl_text(manager_latest_url(), cwd)?;
    parse_manager_manifest(&text)
}

pub fn download_manager_update(
    release: &ManagerRelease,
    dest: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Option<f32>),
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|_| "download".to_string())?;
    }
    let _ = fs::remove_file(dest);
    let cwd = dest
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    let ua = concat!("ZapretDeck/", env!("CARGO_PKG_VERSION"));
    core::download_file_with_progress(
        &release.url,
        dest,
        &cwd,
        Some(ua),
        180,
        2,
        on_progress,
        cancel,
    )
    .map_err(|_| {
        if cancel.load(Ordering::Relaxed) {
            "cancelled".to_string()
        } else {
            "download".to_string()
        }
    })?;
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(dest);
        return Err("cancelled".into());
    }
    let size = fs::metadata(dest).map_err(|_| "download".to_string())?.len();
    if release.size > 0 && size != release.size {
        let _ = fs::remove_file(dest);
        return Err("size".into());
    }
    let bytes = fs::read(dest).map_err(|_| "download".to_string())?;
    if bytes.len() < 2 || &bytes[0..2] != b"MZ" {
        let _ = fs::remove_file(dest);
        return Err("pe".into());
    }
    let hash = core::sha256_hex(&bytes).to_lowercase();
    if hash != release.sha256.to_lowercase() {
        let _ = fs::remove_file(dest);
        return Err("sha256".into());
    }
    Ok(())
}

fn manager_backup_version(name: &str) -> String {
    let lower = name.to_lowercase();
    for prefix in ["zapretdeck-v", "zapretmanager-v"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return rest.trim_end_matches(".exe").to_string();
        }
    }
    String::new()
}

fn manager_modified_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn list_manager_backups() -> Vec<ManagerBackup> {
    let dir = manager_backups_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<ManagerBackup> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|x| x.eq_ignore_ascii_case("exe"))
                    .unwrap_or(false)
        })
        .map(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let version = manager_backup_version(&name);
            let modified = manager_modified_secs(&path);
            ManagerBackup {
                path,
                version,
                modified,
            }
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.version.cmp(&a.version)));
    out
}

pub fn prune_manager_backups(keep: u32) {
    let list = list_manager_backups();
    for item in list.into_iter().skip(keep.max(1) as usize) {
        let _ = fs::remove_file(&item.path);
    }
}

fn clean_history_field(s: &str) -> String {
    clean(s).replace('|', "/")
}

pub fn append_manager_history(entry: &ManagerHistoryEntry) {
    let path = manager_history_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| {
            writeln!(
                f,
                "{}|{}|{}|{}|{}",
                clean_history_field(&entry.ts),
                clean_history_field(&entry.from),
                clean_history_field(&entry.to),
                clean_history_field(&entry.result),
                clean_history_field(&entry.error)
            )
        });
}

pub fn load_manager_history() -> Vec<ManagerHistoryEntry> {
    let Ok(text) = fs::read_to_string(manager_history_path()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.splitn(5, '|').collect();
        if parts.len() < 4 {
            continue;
        }
        out.push(ManagerHistoryEntry {
            ts: parts[0].to_string(),
            from: parts[1].to_string(),
            to: parts[2].to_string(),
            result: parts[3].to_string(),
            error: parts.get(4).unwrap_or(&"").to_string(),
        });
    }
    out
}

pub fn start_manager_helper(job: &ManagerUpdateJob) -> Result<(), String> {
    let dir = manager_updates_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("updates dir: {e}"))?;
    let journal = manager_journal_path();
    let pairs: Vec<(&str, String)> = vec![
        ("target", job.target.to_string_lossy().to_string()),
        ("new", job.new_exe.to_string_lossy().to_string()),
        ("old_version", job.old_version.clone()),
        ("new_version", job.new_version.clone()),
        ("background", if job.background { "1" } else { "0" }.into()),
        ("noelevate", if job.noelevate { "1" } else { "0" }.into()),
        ("create_backup", if job.create_backup { "1" } else { "0" }.into()),
        ("keep_backups", job.keep_backups.max(1).to_string()),
        ("restore", if job.restore { "1" } else { "0" }.into()),
        ("pid", std::process::id().to_string()),
        ("log", manager_log_path().to_string_lossy().to_string()),
        ("marker", manager_start_marker_path().to_string_lossy().to_string()),
    ];
    write_kv(&journal, &pairs).map_err(|e| format!("journal: {e}"))?;

    let cur = std::env::current_exe().map_err(|e| format!("exe: {e}"))?;
    let helper = manager_helper_path();
    let _ = fs::remove_file(&helper);
    copy_file_over(&cur, &helper).map_err(|e| format!("helper copy: {e}"))?;

    let mut cmd = Command::new(&helper);
    cmd.arg("--apply-manager-update")
        .arg(&journal)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.spawn().map_err(|e| format!("helper spawn: {e}"))?;
    Ok(())
}

/// Writes the startup marker into the legacy ZapretManager folder when the
/// old update helper is still waiting for it (one-time transition from 0.9.0).
pub fn write_legacy_start_marker_if_needed() {
    let legacy_updates = core::legacy_appdata_dir().join("updates");
    if legacy_updates.is_dir() {
        let _ = fs::write(
            legacy_updates.join("manager-start-ok.txt"),
            format!("{} {}", core::APP_VERSION, core::now_string()),
        );
    }
}

/// Called by the new instance on startup so the helper can confirm it is alive.
pub fn write_manager_start_marker() {
    let path = manager_start_marker_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(
        &path,
        format!("{} {}", core::APP_VERSION, core::now_string()),
    );
    // Transition from the old ZapretManager updater: its helper checks the
    // marker in the legacy folder.
    write_legacy_start_marker_if_needed();
}

/// Removes stale helper artifacts from an earlier self-update.
pub fn cleanup_manager_staging() {
    let dir = manager_updates_dir();
    let helper = manager_helper_path();
    let _ = fs::remove_file(&helper);
    if helper.exists() {
        // The helper is still finishing the previous self-update. Retry in
        // the background so helper-manager.exe does not stay in AppData until
        // the next launch.
        std::thread::spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(250));
                if fs::remove_file(&helper).is_ok() || !helper.exists() {
                    break;
                }
            }
        });
    }
    let _ = fs::remove_file(manager_journal_path());
    let _ = fs::remove_file(manager_start_marker_path());
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if (name.starts_with("zapretdeck-") || name.starts_with("zapretmanager-"))
                && name.ends_with(".exe")
            {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

pub fn manager_start_notice() -> Option<ManagerStartNotice> {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 0usize;
    while i < args.len() {
        let key = args[i].to_ascii_lowercase();
        let next = args.get(i + 1).cloned().unwrap_or_default();
        match key.as_str() {
            "--updated-from" => return Some(ManagerStartNotice::Updated { from: next }),
            "--rollback-from" => return Some(ManagerStartNotice::RolledBack { failed: next }),
            "--restored-from" => return Some(ManagerStartNotice::Restored { from: next }),
            _ => {}
        }
        i += 1;
    }
    None
}

fn launch_manager_exe(
    exe: &Path,
    background: bool,
    noelevate: bool,
    notice: Option<(&str, &str)>,
) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new(exe);
    if background {
        cmd.arg("--background");
    }
    if noelevate {
        cmd.arg("--noelevate");
    }
    if let Some((flag, value)) = notice {
        cmd.arg(flag).arg(value);
    }
    cmd.current_dir(exe.parent().unwrap_or_else(|| Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn backup_manager_exe(target: &Path, old_version: &str, keep: u32, log: &Path) -> Result<PathBuf, String> {
    let dir = manager_backups_dir();
    fs::create_dir_all(&dir).map_err(|_| "backup".to_string())?;
    let version = if old_version.trim().is_empty() {
        "unknown".to_string()
    } else {
        sanitize_version(old_version)
    };
    let path = dir.join(format!("ZapretDeck-v{version}.exe"));
    fs::copy(target, &path).map_err(|e| {
        append_log(log, &format!("backup copy failed: {e}"));
        "backup".to_string()
    })?;
    prune_manager_backups(keep);
    append_log(log, &format!("backup created: {}", path.display()));
    Ok(path)
}

/// Helper mode (`--apply-manager-update <journal>`). Replaces the manager exe,
/// creates a backup, launches the new version and rolls back + relaunches the
/// old one when the new executable fails its startup handshake.
pub fn run_manager_helper(journal_path: &str) -> i32 {
    let Some(j) = Journal::load(Path::new(journal_path)) else {
        return 1;
    };
    let log = j.path("log");
    append_log(&log, "manager helper started");
    let target = j.path("target");
    let new_exe = j.path("new");
    let marker = j.path("marker");
    let pid = j.u32("pid");
    let background = j.get("background") == "1";
    let noelevate = j.get("noelevate") == "1";
    let old_version = j.get("old_version").to_string();
    let new_version = j.get("new_version").to_string();
    let create_backup = j.get("create_backup") != "0";
    let keep_backups = j.u32("keep_backups").max(1);
    let restore = j.get("restore") == "1";
    let ts = core::now_string();

    if target.as_os_str().is_empty() || !target.is_file() || !new_exe.is_file() {
        append_log(&log, "target or new exe is missing");
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "failed".into(),
            error: "missing_file".into(),
        });
        return 1;
    }

    append_log(&log, &format!("waiting for pid {pid}"));
    if !wait_pid(pid, 20_000) {
        append_log(&log, "old process did not exit");
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "failed".into(),
            error: "old_process_running".into(),
        });
        return 1;
    }
    std::thread::sleep(Duration::from_millis(300));

    let dir = target
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let temp_new = dir.join("ZapretDeck.exe.new");
    let old_exe = dir.join("ZapretDeck.exe.old");
    let _ = fs::remove_file(&temp_new);
    let _ = fs::remove_file(&old_exe);

    let launch_old = |log: &Path, reason: &str| -> bool {
        append_log(log, &format!("launching previous version ({reason})"));
        launch_manager_exe(
            &target,
            background,
            noelevate,
            Some(("--rollback-from", new_version.as_str())),
        )
        .is_ok()
    };

    if let Err(e) = copy_file_over(&new_exe, &temp_new) {
        append_log(&log, &format!("copy new exe failed: {e}"));
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "failed".into(),
            error: "copy".into(),
        });
        launch_old(&log, "copy failed");
        return 1;
    }

    if create_backup {
        if let Err(e) = backup_manager_exe(&target, &old_version, keep_backups, &log) {
            append_log(&log, &format!("backup failed: {e}"));
            let _ = fs::remove_file(&temp_new);
            append_manager_history(&ManagerHistoryEntry {
                ts,
                from: old_version,
                to: new_version.clone(),
                result: "failed".into(),
                error: "backup".into(),
            });
            launch_old(&log, "backup failed");
            return 1;
        }
    } else {
        prune_manager_backups(keep_backups);
    }

    if let Err(e) = rename_retry(&target, &old_exe) {
        append_log(&log, &format!("rename current exe failed: {e}"));
        let _ = fs::remove_file(&temp_new);
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "failed".into(),
            error: "swap".into(),
        });
        launch_old(&log, "rename old failed");
        return 1;
    }
    if let Err(e) = rename_retry(&temp_new, &target) {
        append_log(&log, &format!("move new exe failed: {e}"));
        let _ = rename_retry(&old_exe, &target);
        let _ = fs::remove_file(&temp_new);
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "rolled_back".into(),
            error: "swap".into(),
        });
        launch_old(&log, "move new failed");
        return 1;
    }

    let hash_ok = match (fs::read(&target), fs::read(&new_exe)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && core::sha256_hex(&a) == core::sha256_hex(&b),
        _ => false,
    };
    if !hash_ok {
        append_log(&log, "new exe verification failed; rolling back");
        let _ = fs::remove_file(&target);
        let _ = rename_retry(&old_exe, &target);
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "rolled_back".into(),
            error: "verify".into(),
        });
        launch_old(&log, "verify failed");
        return 1;
    }

    let _ = fs::remove_file(&marker);
    let launch_flag = if restore {
        "--restored-from"
    } else {
        "--updated-from"
    };
    let mut child = match launch_manager_exe(
        &target,
        background,
        noelevate,
        Some((launch_flag, old_version.as_str())),
    ) {
        Ok(c) => c,
        Err(e) => {
            append_log(&log, &format!("launch new exe failed: {e}"));
            let _ = fs::remove_file(&target);
            let restored = rename_retry(&old_exe, &target).is_ok();
            let old_launched = restored && launch_old(&log, "launch new failed");
            append_manager_history(&ManagerHistoryEntry {
                ts,
                from: old_version,
                to: new_version.clone(),
                result: "rolled_back".into(),
                error: if old_launched {
                    "launch_failed".into()
                } else {
                    "rollback_launch_failed".into()
                },
            });
            if !restore {
                let _ = fs::remove_file(&new_exe);
            }
            return 1;
        }
    };

    let mut started = false;
    for _ in 0..80 {
        if fs::metadata(&marker).map(|m| m.len() > 0).unwrap_or(false) {
            started = true;
            break;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    if started {
        append_log(&log, "new version launched successfully");
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: if restore { "restored".into() } else { "ok".into() },
            error: String::new(),
        });
        clear_manager_hold();
        let _ = fs::remove_file(&old_exe);
        let _ = fs::remove_file(&marker);
        if !restore {
            let _ = fs::remove_file(&new_exe);
        }
        0
    } else {
        append_log(&log, "new version failed startup check; rolling back");
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(&target);
        let restored = rename_retry(&old_exe, &target).is_ok();
        let old_launched = restored && launch_old(&log, "new version startup failed");
        append_log(
            &log,
            &format!(
                "rollback: restored={restored} launched_old={old_launched}"
            ),
        );
        append_manager_history(&ManagerHistoryEntry {
            ts,
            from: old_version,
            to: new_version.clone(),
            result: "rolled_back".into(),
            error: if !restored {
                "restore_failed".into()
            } else if !old_launched {
                "rollback_launch_failed".into()
            } else {
                "launch_failed".into()
            },
        });
        set_manager_hold(&new_version);
        let _ = fs::remove_file(&marker);
        if !restore {
            let _ = fs::remove_file(&new_exe);
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};

    static TMP_ID: AtomicUsize = AtomicUsize::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "zapret-update-test-{tag}-{}-{}",
            std::process::id(),
            TMP_ID.fetch_add(1, AOrdering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn minimal_zapret(dir: &Path, version: &str, marker: &str) {
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(
            dir.join("service.bat"),
            format!("set \"LOCAL_VERSION={version}\"\r\n{marker}"),
        )
        .unwrap();
    }

    fn run_build(env: &core::Env, source: &Path, stage: &Path) -> Plan {
        run_build_mode(env, source, stage, false, false)
    }

    fn run_build_mode(
        env: &core::Env,
        source: &Path,
        stage: &Path,
        reinstall: bool,
        preserve_user_lists: bool,
    ) -> Plan {
        let cancel = AtomicBool::new(false);
        let mut line = |_s: &str| {};
        let mut progress = |_f: f32, _p: core::UpdatePhase| {};
        build_stage(
            env,
            source,
            stage,
            "2.0.0",
            3,
            false,
            false,
            reinstall,
            preserve_user_lists,
            &cancel,
            &mut line,
            &mut progress,
        )
        .unwrap()
    }

    #[test]
    fn update_migrates_110_game_filter_to_20() {
        let root = temp_root("mig110");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(
            &old,
            "1.10.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        fs::create_dir_all(old.join("utils")).unwrap();
        fs::write(old.join("utils").join("game_filter.enabled"), "udp\r\n").unwrap();
        minimal_zapret(
            &source,
            "2.0.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n",
        );
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);
        let text =
            fs::read_to_string(plan.new_dir.join("utils").join("game_filter.enabled")).unwrap();
        assert!(text.contains("mode=udp"), "{text}");
        assert!(text.contains("tcp=1024-65535"), "{text}");
        assert!(text.contains("udp=1024-65535"), "{text}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_preserves_ipset_mode_across_18_and_20() {
        // 1.8 loaded list -> 2.0 keeps the active list.
        let root = temp_root("ip18to20");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(
            &old,
            "1.8.0",
            "set \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        fs::create_dir_all(old.join("lists")).unwrap();
        fs::write(old.join("lists").join("ipset-all.txt"), "1.2.3.0/24\r\n").unwrap();
        minimal_zapret(
            &source,
            "2.0.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\nfindstr /C:\"203.0.113.113/32\"\r\n",
        );
        fs::create_dir_all(source.join("lists")).unwrap();
        fs::write(
            source.join("lists").join("ipset-all.txt"),
            "203.0.113.113/32\r\n",
        )
        .unwrap();
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);
        assert_eq!(
            fs::read_to_string(plan.new_dir.join("lists").join("ipset-all.txt")).unwrap(),
            "1.2.3.0/24\r\n"
        );
        assert_eq!(core::read_ipset_at(&plan.new_dir), "loaded");
        let _ = fs::remove_dir_all(root);

        // 2.0 disabled (none) -> 1.8 gets the legacy 0.0.0.0/32 stub.
        let root = temp_root("ip20to18");
        let old = root.join("zapret-new");
        let source = root.join("source-old");
        minimal_zapret(
            &old,
            "2.0.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\nfindstr /C:\"203.0.113.113/32\"\r\n",
        );
        fs::create_dir_all(old.join("lists")).unwrap();
        fs::write(
            old.join("lists").join("ipset-all.txt"),
            "203.0.113.113/32\r\n",
        )
        .unwrap();
        minimal_zapret(
            &source,
            "1.8.0",
            "set \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        fs::create_dir_all(source.join("lists")).unwrap();
        fs::write(source.join("lists").join("ipset-all.txt"), "9.9.9.0/24\r\n").unwrap();
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);
        assert!(fs::read_to_string(plan.new_dir.join("lists").join("ipset-all.txt"))
            .unwrap()
            .contains("0.0.0.0/32"));
        assert_eq!(core::read_ipset_at(&plan.new_dir), "none");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn update_migrates_18_bin_flag_and_back_to_110() {
        let root = temp_root("mig18");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(
            &old,
            "1.8.0",
            "set \"gameFlagFile=%~dp0bin\\game_filter.enabled\"\r\nfindstr /R \"^0\\.0\\.0\\.0/32$\"\r\n",
        );
        fs::write(old.join("bin").join("game_filter.enabled"), "ENABLED\r\n").unwrap();
        minimal_zapret(
            &source,
            "2.0.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n",
        );
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);
        let text =
            fs::read_to_string(plan.new_dir.join("utils").join("game_filter.enabled")).unwrap();
        assert!(text.contains("mode=all"), "{text}");
        assert!(!plan.new_dir.join("bin").join("game_filter.enabled").exists());
        let _ = fs::remove_dir_all(root);

        // Reverse direction: 2.0 key=value -> 1.10 single line.
        let root = temp_root("migrev");
        let old = root.join("zapret-new");
        let source = root.join("source-old");
        minimal_zapret(
            &old,
            "2.0.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\nset \"GameFilterTCPRange=1024-65535\"\r\n",
        );
        fs::create_dir_all(old.join("utils")).unwrap();
        fs::write(
            old.join("utils").join("game_filter.enabled"),
            "mode=tcp\ntcp=2000-3000\nudp=4000-5000\n",
        )
        .unwrap();
        minimal_zapret(
            &source,
            "1.10.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);
        let text =
            fs::read_to_string(plan.new_dir.join("utils").join("game_filter.enabled")).unwrap();
        assert_eq!(text, "tcp\r\n");
        let _ = fs::remove_dir_all(root);
    }

    fn write_list(dir: &Path, name: &str, body: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn update_keeps_user_lists_over_archive_placeholders() {
        let root = temp_root("userlists-update");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(
            &old,
            "1.10.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        minimal_zapret(&source, "2.0.0", "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n");
        write_list(
            &old.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\nexample.org\r\n",
        );
        write_list(
            &old.join("lists"),
            "list-exclude-user.txt",
            "bank.example\r\n",
        );
        write_list(
            &old.join("lists"),
            "ipset-exclude-user.txt",
            "203.0.113.10/32\r\n",
        );
        write_list(&old.join("lists"), "my-custom.txt", "custom.example\r\n");
        write_list(
            &source.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\ndomain.example.abc\r\n",
        );
        write_list(&source.join("lists"), "list-exclude-user.txt", "domain.example.abc\r\n");
        write_list(&source.join("lists"), "ipset-exclude-user.txt", "203.0.113.113/32\r\n");
        write_list(&source.join("lists"), "list-general.txt", "official.example\r\n");
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build(&env, &source, &stage);

        assert!(!plan.reinstall);
        assert!(plan.preserve_user_lists);
        let lists = plan.new_dir.join("lists");
        assert_eq!(
            fs::read_to_string(lists.join("list-general-user.txt")).unwrap(),
            "# Never leave this file empty\r\nexample.org\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("list-exclude-user.txt")).unwrap(),
            "bank.example\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("ipset-exclude-user.txt")).unwrap(),
            "203.0.113.10/32\r\n"
        );
        // Files missing from the archive are still carried over on update.
        assert_eq!(
            fs::read_to_string(lists.join("my-custom.txt")).unwrap(),
            "custom.example\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("list-general.txt")).unwrap(),
            "official.example\r\n"
        );
        assert!(plan.preserved >= 4);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reinstall_keeps_only_user_lists_when_requested() {
        let root = temp_root("userlists-reinstall-keep");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(
            &old,
            "1.10.0",
            "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n",
        );
        minimal_zapret(&source, "2.0.0", "set \"gameFlagFile=%~dp0utils\\game_filter.enabled\"\r\n");
        fs::create_dir_all(old.join("utils")).unwrap();
        fs::write(old.join("utils").join("game_filter.enabled"), "udp\r\n").unwrap();
        write_list(
            &old.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\nexample.org\r\n",
        );
        write_list(&old.join("lists"), "list-exclude-user.txt", "bank.example\r\n");
        write_list(
            &old.join("lists"),
            "ipset-exclude-user.txt",
            "203.0.113.10/32\r\n",
        );
        write_list(&old.join("lists"), "ipset-all.txt.backup", "old backup\r\n");
        write_list(&old.join("lists"), "list-general.txt", "old modified official\r\n");
        write_list(&old.join("lists"), "my-custom.txt", "custom.example\r\n");
        fs::write(old.join("custom.bat"), "rem custom\r\n").unwrap();
        write_list(
            &source.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\ndomain.example.abc\r\n",
        );
        write_list(&source.join("lists"), "list-exclude-user.txt", "domain.example.abc\r\n");
        write_list(&source.join("lists"), "ipset-exclude-user.txt", "203.0.113.113/32\r\n");
        write_list(&source.join("lists"), "list-general.txt", "official-new\r\n");
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build_mode(&env, &source, &stage, true, true);

        assert!(plan.reinstall);
        assert!(plan.preserve_user_lists);
        assert!(!plan.swap);
        let lists = plan.new_dir.join("lists");
        assert_eq!(
            fs::read_to_string(lists.join("list-general-user.txt")).unwrap(),
            "# Never leave this file empty\r\nexample.org\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("list-exclude-user.txt")).unwrap(),
            "bank.example\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("ipset-exclude-user.txt")).unwrap(),
            "203.0.113.10/32\r\n"
        );
        // Everything else comes from the official archive.
        assert_eq!(
            fs::read_to_string(lists.join("list-general.txt")).unwrap(),
            "official-new\r\n"
        );
        assert!(!lists.join("ipset-all.txt.backup").exists());
        assert!(!lists.join("my-custom.txt").exists());
        assert!(!plan.new_dir.join("custom.bat").exists());
        let game = fs::read_to_string(plan.new_dir.join("utils").join("game_filter.enabled"))
            .unwrap_or_default();
        assert!(!game.contains("udp"), "{game}");
        assert_eq!(plan.preserved, 3);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reinstall_drops_user_lists_when_checkbox_is_off() {
        let root = temp_root("userlists-reinstall-drop");
        let old = root.join("zapret-old");
        let source = root.join("source");
        minimal_zapret(&old, "1.10.0", "");
        minimal_zapret(&source, "2.0.0", "");
        write_list(
            &old.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\nexample.org\r\n",
        );
        write_list(&old.join("lists"), "list-exclude-user.txt", "bank.example\r\n");
        write_list(
            &old.join("lists"),
            "ipset-exclude-user.txt",
            "203.0.113.10/32\r\n",
        );
        write_list(
            &source.join("lists"),
            "list-general-user.txt",
            "# Never leave this file empty\r\ndomain.example.abc\r\n",
        );
        write_list(&source.join("lists"), "list-exclude-user.txt", "domain.example.abc\r\n");
        write_list(&source.join("lists"), "ipset-exclude-user.txt", "203.0.113.113/32\r\n");
        let env = core::Env { base: old };
        let stage = root.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let plan = run_build_mode(&env, &source, &stage, true, false);

        assert!(plan.reinstall);
        assert!(!plan.preserve_user_lists);
        let lists = plan.new_dir.join("lists");
        assert_eq!(
            fs::read_to_string(lists.join("list-general-user.txt")).unwrap(),
            "# Never leave this file empty\r\ndomain.example.abc\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("list-exclude-user.txt")).unwrap(),
            "domain.example.abc\r\n"
        );
        assert_eq!(
            fs::read_to_string(lists.join("ipset-exclude-user.txt")).unwrap(),
            "203.0.113.113/32\r\n"
        );
        assert_eq!(plan.preserved, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn manager_manifest_parsing_and_version_comparison() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let json = format!(
            r#"{{
              "schema": 1,
              "version": "0.9.1",
              "url": "https://github.com/thanxme/zapretdeck/releases/download/v0.9.1/ZapretDeck.exe",
              "sha256": "{sha}",
              "size": 5162496,
              "notes": "Line 1\nLine 2"
            }}"#
        );
        let rel = parse_manager_manifest(&json).expect("valid manifest");
        assert_eq!(rel.version, "0.9.1");
        assert_eq!(rel.size, 5162496);
        assert_eq!(rel.sha256, sha);
        assert!(rel.notes.contains("Line 1"));
        assert!(rel.url.ends_with("/ZapretDeck.exe"));

        // The legacy repository URL and compatibility asset are accepted for
        // the transition release so old 0.9.0 builds can update too.
        let legacy_json = json.replace(
            "https://github.com/thanxme/zapretdeck/releases/download/v0.9.1/ZapretDeck.exe",
            "https://github.com/thanxme/zapret-manager/releases/download/v0.9.1/ZapretManager.exe",
        );
        let legacy_rel = parse_manager_manifest(&legacy_json).expect("legacy manifest");
        assert!(legacy_rel.url.ends_with("/ZapretManager.exe"));

        // Wrong host and invalid hash must be rejected.
        let bad_url = json.replace(
            "https://github.com/thanxme/zapretdeck/releases/",
            "https://example.com/",
        );
        assert!(parse_manager_manifest(&bad_url).is_err());
        let bad_sha = json.replace(sha, "xyz");
        assert!(parse_manager_manifest(&bad_sha).is_err());

        assert_eq!(parse_manager_version("v0.9.1"), Some((0, 9, 1)));
        assert_eq!(parse_manager_version("0.9.1-beta.1"), Some((0, 9, 1)));
        assert!(manager_version_newer("0.9.0", "0.9.1"));
        assert!(manager_version_newer("0.9.9", "1.0.0"));
        assert!(manager_version_newer("0.9.0", "v0.9.1"));
        assert!(!manager_version_newer("0.9.1", "0.9.1"));
        assert!(!manager_version_newer("1.0.0", "0.9.9"));
        assert!(!manager_version_newer("bad", "0.9.1"));

        // Backup names from both the old and the new brand are listed.
        assert_eq!(manager_backup_version("ZapretManager-v0.9.0.exe"), "0.9.0");
        assert_eq!(manager_backup_version("ZapretDeck-v0.9.1.exe"), "0.9.1");
    }

    #[test]
    fn clear_app_data_keeps_backups_until_requested() {
        let root = std::env::temp_dir().join(format!(
            "zapretdeck-clear-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("backups").join("manager")).unwrap();
        fs::write(root.join("backups").join("manager").join("old.exe"), b"MZ").unwrap();
        fs::create_dir_all(root.join("tgws").join("backups")).unwrap();
        fs::write(root.join("tgws").join("backups").join("old.exe"), b"MZ").unwrap();
        fs::write(root.join("tgws").join("component.exe"), b"MZ").unwrap();
        fs::create_dir_all(root.join("dpidetector").join("backups")).unwrap();
        fs::write(root.join("dpidetector").join("backups").join("old.exe"), b"MZ").unwrap();
        fs::create_dir_all(root.join("dpidetector").join("reports")).unwrap();
        fs::write(root.join("dpidetector").join("reports").join("r.txt"), b"x").unwrap();
        fs::write(root.join("settings-rust.ini"), b"lang=ru").unwrap();

        clear_app_data_in(&root);
        assert!(!root.join("settings-rust.ini").exists());
        assert!(!root.join("tgws").join("component.exe").exists());
        assert!(!root.join("dpidetector").join("reports").exists());
        assert!(root.join("backups").join("manager").join("old.exe").is_file());
        assert!(root.join("tgws").join("backups").join("old.exe").is_file());
        assert!(root.join("dpidetector").join("backups").join("old.exe").is_file());

        clear_appdata_backups_in(&root);
        assert!(!root.exists());
    }
}
