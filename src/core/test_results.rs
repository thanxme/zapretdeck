//! Strategy test execution, report parsing and test-run history.
//!
//! Parses official test output and JSON reports, builds scores, groups reports into
//! runs, and clears old result files (optionally via the recycle bin).
use super::*;

// ===================== Tests =====================
/// Resolves `utils\test zapret.ps1` and makes sure the real file (after
/// canonicalization, so symlinks/junctions cannot escape) stays inside the
/// `utils` folder of this zapret installation.
pub(crate) fn validated_test_script(env: &Env) -> Result<PathBuf, &'static str> {
    let ps1 = env.utils().join("test zapret.ps1");
    if !ps1.is_file() {
        return Err("not_found");
    }
    let utils = env.utils().canonicalize().map_err(|_| "not_found")?;
    let resolved = ps1.canonicalize().map_err(|_| "not_accessible")?;
    if !resolved.starts_with(&utils) {
        return Err("outside_utils");
    }
    // Return the normal path, not Rust's canonicalize() verbatim path
    // (\\\\?\\C:\\...): Windows PowerShell 5 cannot derive $PSScriptRoot from a
    // verbatim path, which breaks the official test script (it fails at startup
    // with a null $ipsetFlagFile). The canonical path above is used only for
    // the containment check.
    Ok(ps1)
}

pub fn run_test_script(
    env: &Env,
    kind: &str,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let ps1 = match validated_test_script(env) {
        Ok(p) => p,
        Err("outside_utils") => {
            on_line("[ERROR] 'utils\\test zapret.ps1' resolves outside the utils folder");
            return -1;
        }
        Err("not_accessible") => {
            on_line("[ERROR] 'utils\\test zapret.ps1' is not accessible");
            return -1;
        }
        Err(_) => {
            on_line("[ERROR] 'utils\\test zapret.ps1' not found");
            return -1;
        }
    };
    on_line(&format!(
        "[INFO] Running: powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{}\"",
        ps1.display()
    ));
    let type_arg = if kind == "dpi" { "2" } else { "1" };
    let mut responder = MenuResponder::new(
        vec![
            ("Select test type:".into(), type_arg.into()),
            ("Select test run mode:".into(), "1".into()),
        ],
        vec![("Press any key".into(), "".into())],
    );
    run_stream(
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            ps1.to_string_lossy().to_string(),
        ],
        &env.base,
        Some(&mut responder),
        on_line,
        cancel,
    )
}

#[derive(Clone, Default)]
pub struct Score {
    pub name: String,
    pub t1: f64,
    pub t2: f64,
    pub total: f64,
    pub has_t1: bool,
    pub has_t2: bool,
}

pub(crate) fn parse_std_line(line: &str) -> Option<(String, [f64; 5])> {
    if !line.contains("HTTP OK") {
        return None;
    }
    let (name, rest) = line.rsplit_once(" : ")?;
    let mut vals = [0.0f64; 5];
    for part in rest.split(',') {
        let (k, v) = match part.split_once(':') {
            Some(x) => x,
            None => continue,
        };
        let num: f64 = v.trim().parse().ok()?;
        match k.trim() {
            "HTTP OK" => vals[0] = num,
            "ERR" => vals[1] = num,
            "UNSUP" => vals[2] = num,
            "Ping OK" => vals[3] = num,
            "Fail" => vals[4] = num,
            _ => {}
        }
    }
    Some((name.trim().to_string(), vals))
}

pub(crate) fn parse_dpi_line(line: &str) -> Option<(String, [f64; 4])> {
    if !line.contains("BLOCKED") || !line.contains("FAIL") {
        return None;
    }
    let (name, rest) = line.rsplit_once(" : ")?;
    let mut vals = [0.0f64; 4];
    for part in rest.split(',') {
        let (k, v) = match part.split_once(':') {
            Some(x) => x,
            None => continue,
        };
        let num: f64 = v.trim().parse().ok()?;
        match k.trim() {
            "OK" => vals[0] = num,
            "FAIL" => vals[1] = num,
            "UNSUP" => vals[2] = num,
            "BLOCKED" => vals[3] = num,
            _ => {}
        }
    }
    Some((name.trim().to_string(), vals))
}

/// Builds the ranked score list from already parsed report files. Used after a
/// test finishes so the notification and auto-select use the same numbers as
/// the history block (the report files are the source of truth).
pub fn scores_from_reports(std: Option<&TestReport>, dpi: Option<&TestReport>) -> Vec<Score> {
    let mut map: HashMap<String, (f64, f64, bool, bool)> = HashMap::new();
    if let Some(r) = std {
        for s in &r.strategies {
            let e = map.entry(s.name.clone()).or_insert((0.0, 0.0, false, false));
            e.0 = s.frac;
            e.2 = true;
        }
    }
    if let Some(r) = dpi {
        for s in &r.strategies {
            let e = map.entry(s.name.clone()).or_insert((0.0, 0.0, false, false));
            e.1 = s.frac;
            e.3 = true;
        }
    }
    // In a full test both suites are present. A strategy that failed to run in
    // one of them still takes part in the ranking, but the missing suite counts
    // as 0% so an incomplete strategy cannot outrank a fully tested one.
    let combined = std.is_some() && dpi.is_some();
    let mut out: Vec<Score> = map
        .into_iter()
        .map(|(name, (std, dpi_v, has_std, has_dpi))| Score {
            name,
            t1: std * 100.0,
            t2: dpi_v * 100.0,
            total: if combined {
                (std + dpi_v) / 2.0 * 100.0
            } else {
                (std + dpi_v) * 100.0
            },
            has_t1: has_std,
            has_t2: has_dpi,
        })
        .collect();
    out.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    // A single-suite run keeps the best strategy named in its own report, the
    // same way the history block orders the run. Without this the notification
    // could name a different strategy than the results list when several
    // configs share the top score (the official script breaks such ties itself).
    if std.is_none() || dpi.is_none() {
        if let Some(report) = std.or(dpi) {
            if let Some(best) = &report.best {
                if let Some(pos) = out.iter().position(|s| &s.name == best) {
                    if pos > 0 {
                        let s = out.remove(pos);
                        out.insert(0, s);
                    }
                }
            }
        }
    }
    out
}

// ===================== Test results history =====================
//
// The strategy finder stores every finished run as an official
// `utils\test results\test_results_*.txt` report (one file per suite). These
// helpers read those files back so the history block survives restarts.
// A small journal written by the app records which files belong to one run;
// reports produced outside the app fall back to a time-based pairing.

#[derive(Clone)]
pub struct ReportStrategy {
    pub name: String,
    pub frac: f64,
    pub detail: String,
}

#[derive(Clone)]
pub struct TestReport {
    pub file: String,
    pub started: String,
    pub epoch: i64,
    pub kind: String,
    pub tested: u32,
    pub total: u32,
    pub strategies: Vec<ReportStrategy>,
    pub complete: bool,
    pub best: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    All,
    Standard,
    Dpi,
}

#[derive(Clone, Default)]
pub struct RunStrategy {
    pub name: String,
    pub t1: f64,
    pub t2: f64,
    pub total: f64,
    pub has_t1: bool,
    pub has_t2: bool,
    pub std_detail: Option<String>,
    pub dpi_detail: Option<String>,
}

#[derive(Clone)]
pub struct TestRun {
    pub started: String,
    pub epoch: i64,
    pub kind: RunKind,
    pub merged_by_time: bool,
    pub strategies: Vec<RunStrategy>,
    pub tested: u32,
    pub total: u32,
    pub http_counts: Option<(u32, u32)>,
    pub dpi_counts: Option<(u32, u32)>,
}

#[derive(Clone)]
pub struct ResultFile {
    pub name: String,
    pub len: u64,
    pub mtime: u64,
}

#[derive(Clone)]
pub struct RunJournal {
    pub mode: String,
    pub files: Vec<String>,
}

pub(crate) fn started_epoch(started: &str) -> i64 {
    let mut it = started.split_whitespace();
    let (date, time) = match (it.next(), it.next()) {
        (Some(d), Some(t)) => (d, t),
        _ => return 0,
    };
    let mut dp = date.split('-');
    let y: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let m: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let d: i64 = dp.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut tp = time.split(':');
    let hh: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mm: i64 = tp.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let ss: i64 = tp
        .next()
        .and_then(|v| v.split('.').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // Howard Hinnant's days_from_civil; only differences matter here.
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + hh * 3600 + mm * 60 + ss
}

pub(crate) fn report_detail(line: &str) -> String {
    line.rsplit_once(" : ")
        .map(|(_, rest)| rest.trim().to_string())
        .unwrap_or_else(|| line.trim().to_string())
}

/// Parses one official `test_results_*.txt` report. Incomplete (still being
/// written) files are returned with `complete == false` and are not rendered.
pub fn parse_test_report(path: &Path) -> Option<TestReport> {
    let file = path.file_name()?.to_string_lossy().to_string();
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');

    let mut started_raw = String::new();
    let mut kind = String::new();
    let mut tested = 0u32;
    let mut total = 0u32;
    let mut in_analytics = false;
    let mut have_best = false;
    let mut best_name: Option<String> = None;
    let mut strategies: Vec<ReportStrategy> = Vec::new();

    for line in text.lines() {
        let t = line.trim();
        if let Some((key, value)) = t.split_once(':') {
            match key.trim() {
                "Started" => started_raw = value.trim().to_string(),
                "Test type" => kind = value.trim().to_lowercase(),
                "Configs" => {
                    let nums: Vec<u32> = value
                        .split_whitespace()
                        .filter_map(|p| p.parse().ok())
                        .collect();
                    tested = nums.first().copied().unwrap_or(0);
                    total = nums.get(1).copied().unwrap_or(tested);
                }
                _ => {}
            }
        }
        if t.starts_with("=== ANALYTICS") {
            in_analytics = true;
            continue;
        }
        if !in_analytics {
            continue;
        }
        if t.starts_with("Best strategy:") {
            have_best = true;
            best_name = t
                .split_once(':')
                .map(|(_, v)| v.trim().to_string())
                .filter(|v| !v.is_empty());
            continue;
        }
        let std_score = |v: [f64; 5]| {
            let good = v[0] + v[3];
            let bad = v[1] + v[4];
            if good + bad > 0.0 {
                good / (good + bad)
            } else {
                0.0
            }
        };
        let dpi_score = |v: [f64; 4]| {
            let good = v[0];
            let bad = v[1] + v[3];
            if good + bad > 0.0 {
                good / (good + bad)
            } else {
                0.0
            }
        };
        let parsed = if kind == "dpi" {
            parse_dpi_line(t).map(|(name, v)| (name, dpi_score(v)))
        } else if kind == "standard" {
            parse_std_line(t).map(|(name, v)| (name, std_score(v)))
        } else if let Some((name, v)) = parse_std_line(t) {
            // zapret 1.10 reports have no Test type header; infer it from the
            // analytics lines so both generations produce the same scores.
            kind = "standard".into();
            Some((name, std_score(v)))
        } else if let Some((name, v)) = parse_dpi_line(t) {
            kind = "dpi".into();
            Some((name, dpi_score(v)))
        } else {
            None
        };
        if let Some((name, frac)) = parsed {
            strategies.push(ReportStrategy {
                name,
                frac,
                detail: report_detail(t),
            });
        }
    }
    if tested == 0 && total == 0 && !strategies.is_empty() {
        tested = strategies.len() as u32;
        total = tested;
    }

    if started_raw.is_empty() {
        let stem = file
            .trim_start_matches("test_results_")
            .trim_end_matches(".txt");
        if let Some((d, t)) = stem.split_once('_') {
            started_raw = format!("{} {}", d, t.replacen('-', ":", 2));
        }
    }
    let started = if started_raw.split_whitespace().count() >= 2 {
        started_raw
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        started_raw.clone()
    };
    let epoch = started_epoch(&started_raw);
    let complete = have_best && !strategies.is_empty();
    Some(TestReport {
        file,
        started,
        epoch,
        kind,
        tested,
        total,
        strategies,
        complete,
        best: best_name,
    })
}

/// Lists report files with the metadata used by the UI cache.
pub fn list_result_files(dir: &Path) -> Vec<ResultFile> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("test_results_") || !name.ends_with(".txt") {
                continue;
            }
            let meta = entry.metadata().ok();
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            out.push(ResultFile { name, len, mtime });
        }
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

pub fn runs_journal_path() -> PathBuf {
    let dir = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    dir.join("ZapretDeck").join("test-runs-rust.txt")
}

/// Reads the run journal written by the app after each finished test.
pub fn load_test_runs() -> Vec<RunJournal> {
    let text = match fs::read_to_string(runs_journal_path()) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('|');
        let _ts = parts.next();
        let mode = match parts.next() {
            Some(m) => m.trim().to_string(),
            None => continue,
        };
        let files: Vec<String> = parts
            .next()
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if files.is_empty() || !matches!(mode.as_str(), "all" | "standard" | "dpi") {
            continue;
        }
        out.push(RunJournal { mode, files });
    }
    out
}

/// Records which report files were produced by one test started in the app.
pub fn append_test_run(mode: &str, files: &[String]) {
    if files.is_empty() {
        return;
    }
    let path = runs_journal_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}|{}|{}", now_string(), mode, files.join(";"));
    }
}

pub(crate) fn reports_overlap(a: &TestReport, b: &TestReport) -> f64 {
    if a.strategies.is_empty() || b.strategies.is_empty() {
        return 0.0;
    }
    let names: HashSet<&str> = b.strategies.iter().map(|s| s.name.as_str()).collect();
    let inter = a
        .strategies
        .iter()
        .filter(|s| names.contains(s.name.as_str()))
        .count();
    inter as f64 / a.strategies.len().max(b.strategies.len()) as f64
}

pub(crate) fn make_run(
    kind: RunKind,
    std_i: Option<usize>,
    dpi_i: Option<usize>,
    merged_by_time: bool,
    reports: &[TestReport],
) -> TestRun {
    let std = std_i.map(|i| reports[i].clone());
    let dpi = dpi_i.map(|i| reports[i].clone());
    let (started, epoch) = match (&std, &dpi) {
        (Some(a), Some(b)) if b.epoch < a.epoch => (b.started.clone(), b.epoch),
        (Some(a), _) => (a.started.clone(), a.epoch),
        (None, Some(b)) => (b.started.clone(), b.epoch),
        (None, None) => (String::new(), 0),
    };

    let mut map: HashMap<String, RunStrategy> = HashMap::new();
    if let Some(r) = &std {
        for st in &r.strategies {
            let e = map
                .entry(st.name.clone())
                .or_insert_with(|| RunStrategy {
                    name: st.name.clone(),
                    ..Default::default()
                });
            e.t1 = st.frac * 100.0;
            e.has_t1 = true;
            e.std_detail = Some(st.detail.clone());
        }
    }
    if let Some(r) = &dpi {
        for st in &r.strategies {
            let e = map
                .entry(st.name.clone())
                .or_insert_with(|| RunStrategy {
                    name: st.name.clone(),
                    ..Default::default()
                });
            e.t2 = st.frac * 100.0;
            e.has_t2 = true;
            e.dpi_detail = Some(st.detail.clone());
        }
    }
    let mut strategies: Vec<RunStrategy> = map.into_values().collect();
    // A combined run averages both suites; a strategy missing from one report
    // counts the missing suite as 0%, matching scores_from_reports().
    let combined = std.is_some() && dpi.is_some();
    for s in &mut strategies {
        s.total = if combined {
            (s.t1 + s.t2) / 2.0
        } else if s.has_t1 {
            s.t1
        } else {
            s.t2
        };
    }
    strategies.sort_by(|a, b| {
        b.total
            .partial_cmp(&a.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    // A single-suite run keeps the best strategy named in its own report: the
    // official script can break ties differently from the combined ranking.
    if std.is_none() || dpi.is_none() {
        if let Some(report) = std.as_ref().or(dpi.as_ref()) {
            if let Some(best) = &report.best {
                if let Some(pos) = strategies.iter().position(|s| &s.name == best) {
                    if pos > 0 {
                        let s = strategies.remove(pos);
                        strategies.insert(0, s);
                    }
                }
            }
        }
    }
    // For a full run report how many strategies completed both suites instead
    // of hiding a failed suite behind the larger count from the other one.
    let tested = if let (Some(a), Some(b)) = (&std, &dpi) {
        let dpi_names: HashSet<&str> = b.strategies.iter().map(|s| s.name.as_str()).collect();
        a.strategies
            .iter()
            .filter(|s| dpi_names.contains(s.name.as_str()))
            .count() as u32
    } else {
        std.as_ref()
            .map(|r| r.tested)
            .unwrap_or(0)
            .max(dpi.as_ref().map(|r| r.tested).unwrap_or(0))
    };
    let total = std
        .as_ref()
        .map(|r| r.total)
        .unwrap_or(0)
        .max(dpi.as_ref().map(|r| r.total).unwrap_or(0));
    let http_counts = std.as_ref().map(|r| (r.tested, r.total));
    let dpi_counts = dpi.as_ref().map(|r| (r.tested, r.total));

    TestRun {
        started,
        epoch,
        kind,
        merged_by_time,
        strategies,
        tested,
        total,
        http_counts,
        dpi_counts,
    }
}

/// Groups parsed reports into runs. Journal entries are authoritative; the
/// remaining reports are paired by close start time and a matching strategy
/// set (marked `merged_by_time` so the UI can explain the assumption).
pub fn group_test_runs(reports: &[TestReport], journals: &[RunJournal]) -> Vec<TestRun> {
    let mut used = vec![false; reports.len()];
    let mut runs = Vec::new();

    for journal in journals.iter().rev() {
        let mut std_i = None;
        let mut dpi_i = None;
        for name in &journal.files {
            for (i, r) in reports.iter().enumerate() {
                if used[i] || !r.complete || &r.file != name {
                    continue;
                }
                match r.kind.as_str() {
                    "dpi" if dpi_i.is_none() => dpi_i = Some(i),
                    "standard" if std_i.is_none() => std_i = Some(i),
                    _ => {}
                }
            }
        }
        let kind = match journal.mode.as_str() {
            "all" => RunKind::All,
            "dpi" => RunKind::Dpi,
            _ => RunKind::Standard,
        };
        if kind == RunKind::Standard {
            dpi_i = None;
        }
        if kind == RunKind::Dpi {
            std_i = None;
        }
        if std_i.is_none() && dpi_i.is_none() {
            continue;
        }
        if let Some(i) = std_i {
            used[i] = true;
        }
        if let Some(i) = dpi_i {
            used[i] = true;
        }
        runs.push(make_run(kind, std_i, dpi_i, false, reports));
    }

    let mut stds: Vec<usize> = (0..reports.len())
        .filter(|i| !used[*i] && reports[*i].complete && reports[*i].kind == "standard")
        .collect();
    let mut dpis: Vec<usize> = (0..reports.len())
        .filter(|i| !used[*i] && reports[*i].complete && reports[*i].kind == "dpi")
        .collect();
    stds.sort_by_key(|i| reports[*i].epoch);
    dpis.sort_by_key(|i| reports[*i].epoch);

    for si in stds {
        if used[si] {
            continue;
        }
        let mut pair: Option<(usize, i64)> = None;
        for di in &dpis {
            if used[*di] {
                continue;
            }
            let diff = (reports[*di].epoch - reports[si].epoch).abs();
            if diff > 900 {
                continue;
            }
            if reports_overlap(&reports[si], &reports[*di]) < 0.75 {
                continue;
            }
            if pair.map(|(_, best)| diff < best).unwrap_or(true) {
                pair = Some((*di, diff));
            }
        }
        used[si] = true;
        if let Some((di, _)) = pair {
            used[di] = true;
            runs.push(make_run(RunKind::All, Some(si), Some(di), true, reports));
        } else {
            runs.push(make_run(RunKind::Standard, Some(si), None, false, reports));
        }
    }
    for di in dpis {
        if !used[di] {
            used[di] = true;
            runs.push(make_run(RunKind::Dpi, None, Some(di), false, reports));
        }
    }

    runs.sort_by(|a, b| b.epoch.cmp(&a.epoch));
    runs
}

pub(crate) fn recycle_files(files: &[PathBuf]) -> Result<(), String> {
    const FO_DELETE: u32 = 3;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOERRORUI: u16 = 0x0400;

    let mut from: Vec<u16> = Vec::new();
    for f in files {
        for unit in f.as_os_str().encode_wide() {
            from.push(unit);
        }
        from.push(0);
    }
    from.push(0);

    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(format!("recycle failed (code {rc})"));
    }
    if op.f_any_operations_aborted != 0 {
        return Err("recycle was cancelled".into());
    }
    Ok(())
}

/// Deletes only `test_results_*.txt` and the run journal; other files in the
/// folder are left untouched. Returns the number of removed reports.
pub fn clear_test_results(dir: &Path, recycle: bool) -> Result<usize, String> {
    let files = list_result_files(dir);
    if files.is_empty() {
        let _ = fs::remove_file(runs_journal_path());
        return Ok(0);
    }
    let paths: Vec<PathBuf> = files.iter().map(|f| dir.join(&f.name)).collect();
    if recycle {
        recycle_files(&paths)?;
    } else {
        let mut failed = 0usize;
        for p in &paths {
            if fs::remove_file(p).is_err() {
                failed += 1;
            }
        }
        if failed > 0 {
            return Err(format!("{failed} file(s) could not be deleted"));
        }
    }
    let _ = fs::remove_file(runs_journal_path());
    Ok(files.len())
}

