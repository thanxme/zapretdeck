//! Subprocess helpers: capture output, stream lines, interactive menu responder.
//!
//! All console windows are suppressed (`CREATE_NO_WINDOW`); the responder feeds
//! answers to the original `service.bat` prompts without reimplementing bypass logic.
use super::*;

// ===================== Process helpers =====================
pub fn capture(program: &str, args: &[&str], cwd: &Path) -> (i32, String) {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    match cmd.output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(-1), s)
        }
        Err(e) => (-1, format!("[ERROR] {e}")),
    }
}

pub(crate) fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

pub struct MenuResponder {
    steps: Vec<(String, String)>,
    optionals: Vec<(String, String, bool)>,
    manual: Vec<(String, bool, Box<dyn FnMut() -> String + Send>)>,
    buf: String,
    idx: usize,
}

impl MenuResponder {
    pub fn new(steps: Vec<(String, String)>, optionals: Vec<(String, String)>) -> MenuResponder {
        MenuResponder {
            steps,
            optionals: optionals.into_iter().map(|(a, b)| (a, b, false)).collect(),
            manual: Vec::new(),
            buf: String::new(),
            idx: 0,
        }
    }

    /// Registers a prompt that is answered by a callback instead of a fixed
    /// value. The callback may block (for example to ask the user) and returns
    /// the text to write to the process. Multiple prompts are matched in the
    /// order they are registered.
    pub fn on_prompt(
        mut self,
        trigger: &str,
        cb: Box<dyn FnMut() -> String + Send>,
    ) -> MenuResponder {
        self.manual.push((trigger.to_string(), false, cb));
        self
    }

    pub(crate) fn feed(&mut self, text: &str) -> Option<String> {
        self.buf.push_str(text);
        if self.buf.len() > 8192 {
            let mut cut = self.buf.len() - 4096;
            while cut < self.buf.len() && !self.buf.is_char_boundary(cut) {
                cut += 1;
            }
            self.buf.drain(..cut);
        }
        // ASCII lowercasing keeps byte offsets stable, so the consumed part can
        // be drained safely even when the output contains non-ASCII text.
        let lower = self.buf.to_ascii_lowercase();

        for i in 0..self.manual.len() {
            if !self.manual[i].1 {
                let trigger = self.manual[i].0.to_ascii_lowercase();
                if lower.contains(&trigger) {
                    self.manual[i].1 = true;
                    self.buf.clear();
                    return Some((self.manual[i].2)());
                }
            }
        }

        for i in 0..self.optionals.len() {
            if !self.optionals[i].2 {
                let trigger = self.optionals[i].0.to_ascii_lowercase();
                if lower.contains(&trigger) {
                    self.optionals[i].2 = true;
                    self.buf.clear();
                    return Some(self.optionals[i].1.clone());
                }
            }
        }
        if self.idx < self.steps.len() {
            let trigger = self.steps[self.idx].0.to_ascii_lowercase();
            if lower.contains(&trigger) {
                let answer = self.steps[self.idx].1.clone();
                self.buf.clear();
                self.idx += 1;
                return Some(answer);
            }
        }
        None
    }
}

pub(crate) enum StreamMsg {
    Out(String),
    Err(String),
}

pub(crate) fn pump_stream(mut r: impl Read, tx: mpsc::Sender<StreamMsg>, is_err: bool) {
    let mut buf = [0u8; 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let msg = if is_err {
                    StreamMsg::Err(text)
                } else {
                    StreamMsg::Out(text)
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

pub(crate) fn emit_lines(text: &str, pending: &mut String, on_line: &mut dyn FnMut(&str)) {
    pending.push_str(text);
    while let Some(i) = pending.find('\n') {
        let line: String = pending.drain(..=i).collect();
        let line = line.trim_end_matches(['\r', '\n']);
        if !line.trim().is_empty() {
            on_line(line);
        }
    }
}

pub(crate) fn respond(
    responder: &mut Option<&mut MenuResponder>,
    stdin: &mut Option<std::process::ChildStdin>,
    chunk: &str,
) {
    if let Some(resp) = responder.as_deref_mut() {
        // Exactly like the .NET BatRunner: one prompt answer per output chunk.
        // The answer and its line break must go to the pipe in a single write
        // (as .NET's StreamWriter.WriteLine does): cmd's `set /p` can drop the
        // value when the digits and the newline arrive as separate writes.
        let answer = resp.feed(chunk);
        if let Some(answer) = answer {
            if let Some(si) = stdin.as_mut() {
                if answer.is_empty() {
                    // `pause` reads a single key; sending CRLF here would leave
                    // the LF in the pipe and desync the next `set /p` prompt
                    // (for example, returning to the service.bat menu).
                    let _ = si.write_all(b"\r");
                } else {
                    let mut line = answer;
                    line.push_str("\r\n");
                    let _ = si.write_all(line.as_bytes());
                }
                let _ = si.flush();
            }
        }
    }
}

/// Runs an already-configured process, streaming output to `on_line` and
/// answering interactive prompts. Returns the exit code. The output pumps run
/// on detached threads, so a child (winws.exe) inheriting the pipes can never
/// block the UI.
pub(crate) fn run_stream_cmd(
    mut cmd: Command,
    cwd: &Path,
    mut responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    cmd.current_dir(cwd)
        .env("NO_UPDATE_CHECK", "1")
        .stdin(if responder.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let program = cmd.get_program().to_string_lossy().to_string();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            on_line(&format!("[ERROR] cannot start {program}: {e}"));
            return -1;
        }
    };
    let pid = child.id();

    let (tx, rx) = mpsc::channel::<StreamMsg>();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || pump_stream(out, tx, false));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        std::thread::spawn(move || pump_stream(err, tx, true));
    }
    drop(tx);

    let mut stdin = child.stdin.take();
    let mut pending = String::new();
    let mut kill_sent = false;
    let mut exit_code: Option<i32> = None;

    loop {
        loop {
            match rx.try_recv() {
                Ok(StreamMsg::Out(chunk)) => {
                    emit_lines(&chunk, &mut pending, on_line);
                    respond(&mut responder, &mut stdin, &chunk);
                }
                Ok(StreamMsg::Err(chunk)) => {
                    emit_lines(&chunk, &mut pending, on_line);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }

        if exit_code.is_none() {
            match child.try_wait() {
                Ok(Some(st)) => exit_code = Some(st.code().unwrap_or(-1)),
                Ok(None) => {}
                Err(_) => exit_code = Some(-1),
            }
        }

        if exit_code.is_none() && cancel.load(Ordering::Relaxed) && !kill_sent {
            kill_sent = true;
            kill_tree(pid);
        }

        if exit_code.is_some() {
            break;
        }

        std::thread::sleep(Duration::from_millis(15));
    }

    // Drain whatever is already buffered; a strategy .bat starts winws.exe which
    // may keep the inherited pipe handles open, so never wait for EOF forever.
    let deadline = Instant::now() + Duration::from_millis(700);
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(StreamMsg::Out(chunk)) => emit_lines(&chunk, &mut pending, on_line),
            Ok(StreamMsg::Err(chunk)) => emit_lines(&chunk, &mut pending, on_line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !pending.trim().is_empty() {
        on_line(pending.trim_end());
    }
    if let Some(si) = stdin.as_mut() {
        let _ = si.flush();
    }
    exit_code.unwrap_or(-1)
}

/// Runs a process, streaming stdout/stderr to `on_line`, optionally driving
/// interactive prompts. Returns the exit code.
pub fn run_stream(
    program: &str,
    args: &[String],
    cwd: &Path,
    responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let mut cmd = Command::new(program);
    cmd.args(args);
    run_stream_cmd(cmd, cwd, responder, on_line, cancel)
}

/// Runs a .bat through cmd.exe exactly like the WPF app: cmd /d /s /c ""bat" args".
pub fn run_batch(
    bat: &Path,
    extra: &str,
    cwd: &Path,
    responder: Option<&mut MenuResponder>,
    on_line: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> i32 {
    let command = if extra.is_empty() {
        format!("\"{}\"", bat.to_string_lossy())
    } else {
        format!("\"{}\" {}", bat.to_string_lossy(), extra)
    };
    let mut cmd = Command::new("cmd.exe");
    cmd.raw_arg(format!("/d /s /c \"{command}\""));
    run_stream_cmd(cmd, cwd, responder, on_line, cancel)
}

