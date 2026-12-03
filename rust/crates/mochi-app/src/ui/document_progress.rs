use super::{
    draw::{Align, DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
};

const PREFIX: &str = "<progress value=\"";
const SUFFIX: &str = "\" max=\"100\"></progress>";
pub const MIN_WIDTH: u16 = 112;

pub fn markdown(percent: u8) -> String {
    format!("{PREFIX}{percent}{SUFFIX}")
}

pub fn parse(source: &str) -> Option<(u8, usize)> {
    let value = source.strip_prefix(PREFIX)?;
    let end = value.bytes().take(4).take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&end) || !value[end..].starts_with(SUFFIX) {
        return None;
    }
    let percent: u8 = value[..end].parse().ok()?;
    (percent <= 100).then_some((percent, PREFIX.len() + end + SUFFIX.len()))
}

pub fn track(row: Rect) -> Rect {
    let label_width = text::measure("100%", TextStyle::Caption) + 10.0;
    Rect::new(
        row.left,
        row.top,
        (row.right - label_width).max(row.left),
        row.bottom,
    )
}

pub fn paint(list: &mut DrawList, row: Rect, label: &str, p: &Palette) {
    let track = track(row);
    let percent = label.trim_end_matches('%').parse::<f32>().unwrap_or(0.0);
    let y = (row.top + row.bottom) / 2.0;
    if !track.is_empty() {
        let radius = 5.0_f32.min(track.width() / 2.0);
        let start = track.left + radius;
        let end = track.right - radius;
        let fill = start + (end - start) * percent / 100.0;
        list.rounded_rect(
            Rect::new(track.left, y - 3.0, track.right, y + 3.0),
            3.0,
            p.border,
        );
        if percent > 0.0 {
            list.rounded_rect(Rect::new(track.left, y - 3.0, fill, y + 3.0), 3.0, p.accent);
        }
        list.rounded_rect(
            Rect::new(fill - radius, y - radius, fill + radius, y + radius),
            radius,
            p.accent,
        );
    }
    list.text_aligned(
        row,
        label,
        TextStyle::Caption,
        p.foreground,
        Align::Trailing,
    );
}
