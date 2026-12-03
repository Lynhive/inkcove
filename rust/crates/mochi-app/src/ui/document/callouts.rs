use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Abstract,
    Info,
    Todo,
    Tip,
    Important,
    Success,
    Question,
    Warning,
    Caution,
    Failure,
    Danger,
    Bug,
    Example,
    Quote,
}

impl CalloutKind {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "note" => Self::Note,
            "abstract" | "summary" | "tldr" => Self::Abstract,
            "info" => Self::Info,
            "todo" => Self::Todo,
            "tip" | "hint" => Self::Tip,
            "important" => Self::Important,
            "success" | "check" | "done" => Self::Success,
            "question" | "help" | "faq" => Self::Question,
            "warning" | "attention" => Self::Warning,
            "caution" => Self::Caution,
            "failure" | "fail" | "missing" => Self::Failure,
            "danger" | "error" => Self::Danger,
            "bug" => Self::Bug,
            "example" => Self::Example,
            "quote" | "cite" => Self::Quote,
            _ => return None,
        })
    }

    pub fn accent(self, p: &Palette) -> u32 {
        match self {
            Self::Note | Self::Info | Self::Todo => {
                if theme::is_dark(p) {
                    0x79b8ff
                } else {
                    0x2168b5
                }
            }
            Self::Abstract | Self::Tip => {
                if theme::is_dark(p) {
                    0x56d4c5
                } else {
                    0x087f82
                }
            }
            Self::Important | Self::Example => {
                if theme::is_dark(p) {
                    0xc4a0ff
                } else {
                    0x8250b5
                }
            }
            Self::Success => {
                if theme::is_dark(p) {
                    0x75d69a
                } else {
                    0x218345
                }
            }
            Self::Question | Self::Warning => {
                if theme::is_dark(p) {
                    0xe9b75a
                } else {
                    0x996500
                }
            }
            Self::Caution | Self::Failure | Self::Danger | Self::Bug => p.danger,
            Self::Quote => p.muted,
        }
    }

    pub fn background(self, p: &Palette) -> u32 {
        theme::mix(
            self.accent(p),
            p.background,
            if theme::is_dark(p) { 0.14 } else { 0.07 },
        )
    }
}

/// The byte count includes all quote markers and their optional following space.
/// It deliberately leaves body whitespace intact for exact source editing.
pub fn quote_prefix(raw: &str) -> (usize, usize) {
    let mut pos = raw.len() - raw.trim_start_matches([' ', '\t']).len();
    let mut depth = 0;
    while raw.as_bytes().get(pos) == Some(&b'>') {
        depth += 1;
        pos += 1;
        if matches!(raw.as_bytes().get(pos), Some(b' ' | b'\t')) {
            pos += 1;
        }
        let spaces = raw[pos..].bytes().take_while(|c| *c == b' ').count();
        if spaces <= 2 && raw.as_bytes().get(pos + spaces) == Some(&b'>') {
            pos += spaces;
        }
    }
    if depth == 0 {
        (0, 0)
    } else {
        (depth, pos)
    }
}

pub(super) fn callout_header(body: &str) -> Option<(CalloutKind, String, Option<bool>, String)> {
    let rest = body.strip_prefix("[!")?;
    let close = rest.find(']')?;
    let name = &rest[..close];
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return None;
    }
    let suffix = &rest[close + 1..];
    let (fold, title) = match suffix.as_bytes().first() {
        Some(b'+') => (Some(true), &suffix[1..]),
        Some(b'-') => (Some(false), &suffix[1..]),
        _ => (None, suffix),
    };
    if !title.is_empty() && !title.starts_with(char::is_whitespace) {
        return None;
    }
    let label = name.to_owned();
    Some((
        CalloutKind::from_name(name)?,
        title.trim().to_owned(),
        fold,
        label,
    ))
}

/// Relative source ranges for the visible type token and its complete syntax.
pub fn callout_label_ranges(raw: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (_, start) = quote_prefix(raw);
    let body = raw.get(start..)?.strip_prefix("[!")?;
    let close = body.find(']')?;
    let label = start + 2..start + 2 + close;
    let mut end = label.end + 1;
    if matches!(raw.as_bytes().get(end), Some(b'+' | b'-')) {
        end += 1;
    }
    Some((label, start..end))
}

pub fn callout_body_start(raw: &str, header: bool) -> usize {
    let (_, mut pos) = quote_prefix(raw);
    if header && raw[pos..].starts_with("[!") {
        if let Some(close) = raw[pos..].find(']') {
            pos += close + 1;
            if matches!(raw.as_bytes().get(pos), Some(b'+' | b'-')) {
                pos += 1;
            }
            pos += raw[pos..].len() - raw[pos..].trim_start().len();
        }
    }
    pos
}
