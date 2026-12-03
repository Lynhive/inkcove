use super::*;
use crate::ui::{document_progress, text};
use std::ops::Range;

pub(crate) struct ProgressHit {
    line: usize,
    run: usize,
    source: Range<usize>,
    track: Rect,
}

pub(crate) struct ProgressDrag {
    hit: ProgressHit,
    buffer: (u64, u64),
    percent: u8,
}

impl ProgressDrag {
    pub fn new(hit: ProgressHit, buffer: &TextBuffer, x: f32) -> Self {
        let mut drag = Self {
            hit,
            buffer: (buffer.identity(), buffer.revision()),
            percent: 0,
        };
        drag.update(x);
        drag
    }

    pub fn update(&mut self, x: f32) -> bool {
        let track = self.hit.track;
        let inset = 5.0_f32.min(track.width() / 4.0);
        let ratio = (x - track.left - inset) / (track.width() - 2.0 * inset);
        let value = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
        let changed = self.percent != value;
        self.percent = value;
        changed
    }

    pub fn preview(&self) -> (usize, usize, u8) {
        (self.hit.line, self.hit.run, self.percent)
    }

    pub fn apply(self, buffer: &mut TextBuffer) -> bool {
        if self.buffer != (buffer.identity(), buffer.revision()) {
            return false;
        }
        let range = self.hit.source;
        let Some((old, len)) = buffer
            .text()
            .get(range.clone())
            .and_then(document_progress::parse)
        else {
            return false;
        };
        if len != range.len() || old == self.percent {
            return false;
        }
        let markup = document_progress::markdown(self.percent);
        let (start, end) = buffer.selection();
        let cursor = buffer.cursor();
        let anchor = if cursor == start { end } else { start };
        let rebase = |offset: usize| {
            if offset <= range.start {
                offset
            } else if offset < range.end {
                range.start + markup.len()
            } else {
                offset - range.len() + markup.len()
            }
        };
        buffer.replace_range(range.clone(), &markup);
        buffer.set_cursor(rebase(anchor), false);
        buffer.set_cursor(rebase(cursor), true);
        true
    }
}

impl DocPane {
    pub(crate) fn progress_at(
        &self,
        area: Rect,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<ProgressHit> {
        if !area.contains(x, y) {
            return None;
        }
        let local_y = y - area.top + scroll;
        let line_index = self.live.line_at(local_y)?;
        let line = &self.live.layout.lines[line_index];
        if line.source.is_some()
            || line.visible_start == usize::MAX
            || local_y >= line.y + line.height
        {
            return None;
        }
        let top = area.top + line.y - scroll;
        let mut left = area.left + crate::ui::editor_preferences::current().padding_left + line.x;
        let mut visible = line.visible_start;
        for (run_index, run) in line.runs.iter().enumerate() {
            let width = text::run_width(run, line.style);
            if matches!(run.emphasis, text::Emphasis::Progress(_)) {
                let row = Rect::new(left, top, (left + width).min(area.right), top + line.height);
                let track = document_progress::track(row);
                if !track.is_empty() && track.contains(x, y) {
                    let start = self.live.mapping(line.block).source_at(visible);
                    let (_, len) = document_progress::parse(self.live.source().get(start..)?)?;
                    return Some(ProgressHit {
                        line: line_index,
                        run: run_index,
                        source: start..start + len,
                        track,
                    });
                }
            }
            left += width;
            visible += text::visible_len(run);
        }
        None
    }

    pub(crate) fn begin_progress_drag(
        &mut self,
        area: Rect,
        buffer: &TextBuffer,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(hit) = self.progress_at(area, scroll, x, y) else {
            return false;
        };
        self.progress_drag = Some(ProgressDrag::new(hit, buffer, x));
        true
    }
}
