//! Small rendering helpers shared by pages and dialogs.
//!
//! State/driver labels, colors, score formatting, test counter parsing, game/ipset/
//! youtube labels and the embedded window icon decoder.
use super::*;
use eframe::egui;
use egui::Color32;

pub(super) fn make_diag_ask(
    tx: UiSender,
    cancel: Arc<AtomicBool>,
    kind: DiagAskKind,
) -> Box<dyn FnMut(&str) -> String + Send> {
    Box::new(move |snapshot: &str| {
        let (reply_tx, reply_rx) = mpsc::channel::<bool>();
        if tx
            .send(Msg::DiagAsk {
                kind,
                raw: snapshot.to_string(),
                reply: reply_tx,
            })
            .is_err()
        {
            return "N".to_string();
        }
        loop {
            match reply_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) => return if v { "Y".to_string() } else { "N".to_string() },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if cancel.load(Ordering::Relaxed) {
                        return "N".to_string();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return "N".to_string()
                }
            }
        }
    })
}

pub(super) fn state_label(ru: bool, state: &str) -> String {
    match state {
        "running" => {
            if ru {
                "работает".into()
            } else {
                "running".into()
            }
        }
        "stopped" => {
            if ru {
                "остановлена".into()
            } else {
                "stopped".into()
            }
        }
        "start_pending" => {
            if ru {
                "запускается".into()
            } else {
                "starting".into()
            }
        }
        "stop_pending" => {
            if ru {
                "останавливается".into()
            } else {
                "stopping".into()
            }
        }
        "pause_pending" => {
            if ru {
                "приостанавливается".into()
            } else {
                "pausing".into()
            }
        }
        "continue_pending" => {
            if ru {
                "возобновляется".into()
            } else {
                "resuming".into()
            }
        }
        "paused" => {
            if ru {
                "приостановлена".into()
            } else {
                "paused".into()
            }
        }
        "not_installed" => {
            if ru {
                "не установлена".into()
            } else {
                "not installed".into()
            }
        }
        "unknown" => {
            if ru {
                "неизвестно".into()
            } else {
                "unknown".into()
            }
        }
        other => other.to_string(),
    }
}

pub(super) fn driver_label(ru: bool, state: &str, hidden_active: bool) -> String {
    let base = match state {
        "running" => {
            if ru {
                "загружен".to_string()
            } else {
                "loaded".to_string()
            }
        }
        "stopped" => {
            if ru {
                "не загружен".to_string()
            } else {
                "not loaded".to_string()
            }
        }
        "not_installed" => {
            if ru {
                "не установлен".to_string()
            } else {
                "not installed".to_string()
            }
        }
        "start_pending" => {
            if ru {
                "загружается".to_string()
            } else {
                "loading".to_string()
            }
        }
        "stop_pending" => {
            if ru {
                "выгружается".to_string()
            } else {
                "unloading".to_string()
            }
        }
        _ => state_label(ru, state),
    };
    if hidden_active {
        if ru {
            format!("{base} (скрыт: Monkey)")
        } else {
            format!("{base} (hidden: Monkey)")
        }
    } else {
        base
    }
}

pub(super) fn state_color(p: &Palette, state: &str) -> Color32 {
    match state {
        "running" => p.success,
        "start_pending" | "stop_pending" | "pause_pending" | "continue_pending" | "paused" => {
            p.warning
        }
        "stopped" | "not_installed" => p.text_secondary,
        "unknown" => p.error,
        _ => p.text_secondary,
    }
}

pub(super) fn test_mode_label(mode: TestMode) -> &'static str {
    match mode {
        TestMode::All => "HTTP + DPI",
        TestMode::Standard => "HTTP",
        TestMode::Dpi => "DPI",
    }
}

/// Parses the "[3/14] general (ALT).bat" line printed by `test zapret.ps1`.
pub(super) fn parse_test_counter(line: &str) -> Option<(u32, u32)> {
    let start = line.find('[')? + 1;
    let rest = &line[start..];
    let end = rest.find(']')?;
    let (n, m) = rest[..end].split_once('/')?;
    let n: u32 = n.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if n == 0 || m == 0 {
        None
    } else {
        Some((n, m))
    }
}

pub(super) fn score_text(has: bool, value: f64) -> String {
    if has {
        format!("{:.0}%", value)
    } else {
        "—".to_string()
    }
}

pub(super) fn game_label(ru: bool, mode: u8) -> String {
    match mode {
        1 => "TCP".into(),
        2 => "UDP".into(),
        3 => "TCP + UDP".into(),
        _ => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
    }
}

pub(super) fn ipset_label(ru: bool, mode: &str) -> String {
    match mode {
        "loaded" => {
            if ru {
                "По списку".into()
            } else {
                "From list".into()
            }
        }
        "any" => {
            if ru {
                "Все адреса".into()
            } else {
                "All addresses".into()
            }
        }
        _ => {
            if ru {
                "Выключен".into()
            } else {
                "Disabled".into()
            }
        }
    }
}

pub(super) fn ipset_value_label(ru: bool, mode: &str) -> String {
    match mode {
        "loaded" => {
            if ru {
                "по списку".into()
            } else {
                "from list".into()
            }
        }
        "any" => {
            if ru {
                "все адреса".into()
            } else {
                "all addresses".into()
            }
        }
        _ => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
    }
}

pub(super) fn youtube_ws_label(ru: bool, mode: &str) -> String {
    match mode {
        "disabled" | "" => {
            if ru {
                "выключен".into()
            } else {
                "disabled".into()
            }
        }
        "ws-fake" => "WS Fake".into(),
        "ws-disorder" => "WS Disorder".into(),
        "ws-disorder2" => "WS Disorder 2".into(),
        other => other.to_string(),
    }
}

pub(super) fn decode_icon() -> Option<(usize, usize, Vec<u8>)> {
    let bytes = include_bytes!("../../app.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Some((
            info.width as usize,
            info.height as usize,
            data.to_vec(),
        )),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(info.width as usize * info.height as usize * 4);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Some((info.width as usize, info.height as usize, out))
        }
        _ => None,
    }
}
