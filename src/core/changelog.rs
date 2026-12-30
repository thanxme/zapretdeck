//! Release notes embedded at build time from `release-notes/vX.Y.Z.md`
//! (Russian) and optional `vX.Y.Z.en.md` (English).
//!
//! File format:
//!   # ZapretDeck X.Y.Z — YYYY-MM-DD
//!   <short subtitle paragraph>
//!   ## Section
//!   - item
include!(concat!(env!("OUT_DIR"), "/release_notes_gen.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseNote {
    pub version: &'static str,
    pub date: &'static str,
    pub ru: &'static str,
    pub en: Option<&'static str>,
}

impl ReleaseNote {
    /// Body without the leading `# ZapretDeck ...` header line.
    /// Falls back to Russian when no English file exists.
    pub fn body(&self, ru: bool) -> &'static str {
        let text = if ru { Some(self.ru) } else { self.en }.unwrap_or(self.ru);
        split_header(text).map(|(_, body)| body).unwrap_or(text)
    }

    /// Date for display: `DD.MM.YYYY` for ISO dates, otherwise as written.
    pub fn date_display(&self) -> String {
        format_note_date(self.date)
    }
}

fn split_header(text: &'static str) -> Option<(&'static str, &'static str)> {
    let (first, rest) = text.split_once('\n')?;
    if !first.trim_start().starts_with('#') {
        return None;
    }
    let date = find_date(first)?;
    let body = rest.trim_start_matches('\n').trim_end();
    Some((date, body))
}

fn find_date(s: &'static str) -> Option<&'static str> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 10 <= b.len() {
        let ok = b[i + 4] == b'-'
            && b[i + 7] == b'-'
            && b[i..i + 10]
                .iter()
                .enumerate()
                .all(|(k, c)| k == 4 || k == 7 || c.is_ascii_digit());
        if ok {
            return Some(&s[i..i + 10]);
        }
        i += 1;
    }
    None
}

fn format_note_date(iso: &str) -> String {
    let b = iso.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
    {
        format!("{}.{}.{}", &iso[8..10], &iso[5..7], &iso[0..4])
    } else {
        iso.to_string()
    }
}

fn version_key(v: &str) -> (u64, u64, u64) {
    let mut it = v.split('.');
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// All valid release notes, newest version first.
pub fn release_notes() -> Vec<ReleaseNote> {
    let mut out: Vec<ReleaseNote> = RELEASE_NOTES
        .iter()
        .filter_map(|&(version, ru, en)| {
            let date = split_header(ru)
                .map(|(d, _)| d)
                .or_else(|| en.and_then(|e| split_header(e).map(|(d, _)| d)))?;
            Some(ReleaseNote {
                version,
                date,
                ru,
                en,
            })
        })
        .collect();
    out.sort_by(|a, b| version_key(b.version).cmp(&version_key(a.version)));
    out
}

pub fn find_release_note(version: &str) -> Option<ReleaseNote> {
    release_notes().into_iter().find(|n| n.version == version)
}

/// Plain text for the one-time confirmation modal: markdown-lite markers
/// (`## `, `- `) are converted to readable text.
pub fn release_note_plain(note: &ReleaseNote, ru: bool) -> String {
    let mut out = String::new();
    for raw in note.body(ru).lines() {
        let line = raw.trim_end();
        if let Some(h) = line.strip_prefix("## ") {
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(h.trim());
            out.push('\n');
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push_str("• ");
            out.push_str(item.trim());
            out.push('\n');
        } else if line.trim().is_empty() {
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
        } else {
            out.push_str(line.trim());
            out.push('\n');
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::APP_VERSION;

    #[test]
    fn header_is_parsed_into_date_and_body() {
        let text = "# ZapretDeck 1.2.3 — 2026-12-30\n\nSubtitle.\n\n## Changes\n- Item\n";
        let (date, body) = split_header(text).unwrap();
        assert_eq!(date, "2026-12-30");
        assert!(body.starts_with("Subtitle."));
        assert!(!body.starts_with('#'));
    }

    #[test]
    fn date_display_converts_iso_dates() {
        assert_eq!(format_note_date("2026-12-30"), "30.12.2026");
        assert_eq!(format_note_date("2026-12-21"), "21.12.2026");
        assert_eq!(format_note_date("raw"), "raw");
    }

    #[test]
    fn release_notes_are_sorted_newest_first() {
        let notes = release_notes();
        assert!(!notes.is_empty(), "release-notes/ must contain notes");
        for w in notes.windows(2) {
            assert!(
                version_key(w[0].version) > version_key(w[1].version),
                "expected {} > {}",
                w[0].version,
                w[1].version
            );
        }
    }

    #[test]
    fn current_app_version_has_release_notes() {
        let note = find_release_note(APP_VERSION)
            .unwrap_or_else(|| panic!("release-notes/v{APP_VERSION}.md is missing"));
        assert!(!note.body(true).trim().is_empty());
        assert!(note.date_display().contains('.'));
    }

    #[test]
    fn english_body_falls_back_to_russian() {
        let ru = "# ZapretDeck 9.9.8 — 2026-01-02\n\nПривет\n- Пункт\n";
        let note = ReleaseNote {
            version: "9.9.8",
            date: "2026-01-02",
            ru,
            en: None,
        };
        assert_eq!(note.body(false), note.body(true));
        assert!(note.body(true).contains("Пункт"));
    }

    #[test]
    fn plain_text_strips_markdown_markers() {
        let ru = "# ZapretDeck 9.9.7 — 2026-01-01\n\nSubtitle line.\n\n## Fixed\n- One\n- Two\n";
        let note = ReleaseNote {
            version: "9.9.7",
            date: "2026-01-01",
            ru,
            en: None,
        };
        let plain = release_note_plain(&note, true);
        assert!(plain.starts_with("Subtitle line.\n\nFixed\n"));
        assert!(plain.contains("• One\n• Two"));
        assert!(!plain.contains("##"));
    }
}
