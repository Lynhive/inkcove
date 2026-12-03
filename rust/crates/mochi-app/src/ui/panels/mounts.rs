use super::*;
use crate::ui::interaction::ScrollState;

#[derive(Default)]
pub struct State {
    pub source: Option<PathBuf>,
    pub mounts: Vec<AiDocumentMount>,
    pub scroll: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Open(usize),
    Delete(usize),
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    /// 分组标题的位置：(y, 标题)。
    pub headings: Vec<(f32, &'static str)>,
    pub list: Rect,
    pub content_height: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).last_at(x, y).map(|(_, h)| *h)
    }
    pub fn rect_of(&self, h: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&h)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list.height()).max_offset()
    }
}

const HEADER: f32 = 12.0 + 20.0 + 16.0 + 12.0 + 1.0;
const ITEM: f32 = 10.0 + 18.0 + 4.0 + 16.0 + 4.0 + 14.0 + 10.0;

/// 排序：会话级在前，消息级在后。返回 mounts 的下标序列与分组边界。
pub fn ordered(s: &State) -> (Vec<usize>, Vec<usize>) {
    let session: Vec<usize> = s
        .mounts
        .iter()
        .enumerate()
        .filter(|(_, m)| m.scope() == MountScope::Session)
        .map(|(i, _)| i)
        .collect();
    let message: Vec<usize> = s
        .mounts
        .iter()
        .enumerate()
        .filter(|(_, m)| m.scope() != MountScope::Session)
        .map(|(i, _)| i)
        .collect();
    (session, message)
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    let list = Rect::new(area.left, area.top + HEADER, area.right, area.bottom);
    out.list = list;
    let mut y = list.top + 12.0 - s.scroll;
    let (session, message) = ordered(s);
    for (title, group) in [
        (mochi_i18n::text("ui.panels.mounts.sessions"), &session),
        (mochi_i18n::text("ui.panels.mounts.messages"), &message),
    ] {
        if group.is_empty() {
            continue;
        }
        out.headings.push((y, title));
        y += 24.0;
        for &i in group {
            let r = Rect::new(list.left + 12.0, y, list.right - 12.0, y + ITEM);
            out.entries.push((r, Hit::Open(i)));
            out.entries.push((
                Rect::new(
                    r.right - 8.0 - 24.0,
                    r.top + 8.0,
                    r.right - 8.0,
                    r.top + 32.0,
                ),
                Hit::Delete(i),
            ));
            y += ITEM + 8.0;
        }
        y += 8.0;
    }
    out.content_height = (y + s.scroll - list.top).max(0.0);
    out.entries
        .retain(|(r, _)| r.bottom > list.top && r.top < list.bottom);
    out
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    let head = Rect::new(area.left, area.top, area.right, area.top + HEADER);
    list.text_run(
        Rect::new(
            head.left + 16.0,
            head.top + 12.0,
            head.right - 48.0,
            head.top + 32.0,
        ),
        mochi_i18n::text("ui.panels.mounts.title"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let sub = s
        .source
        .as_deref()
        .map(|p| basename(Some(p)))
        .unwrap_or_else(|| mochi_i18n::text("ui.panels.mounts.no_document").to_owned());
    list.text(
        Rect::new(
            head.left + 16.0,
            head.top + 32.0,
            head.right - 48.0,
            head.top + 48.0,
        ),
        sub,
        TextStyle::Caption,
        p.muted,
    );
    list.icon_centered(
        Rect::new(
            head.right - 32.0,
            head.top + 12.0,
            head.right - 16.0,
            head.top + 32.0,
        ),
        Icon::LINK2,
        16.0,
        p.muted,
    );
    list.border_bottom(head, p.border);
    let lr = lay.list;
    list.push_clip(lr);
    if s.source.is_none() {
        centered_hint(
            list,
            area,
            lr.top + 32.0,
            mochi_i18n::text("ui.panels.mounts.open_document_hint"),
            p,
        );
    } else if s.mounts.is_empty() {
        centered_hint(
            list,
            area,
            lr.top + 32.0,
            mochi_i18n::text("ui.panels.mounts.empty_hint"),
            p,
        );
    } else {
        for (y, title) in &lay.headings {
            list.text(
                Rect::new(lr.left + 12.0, *y, lr.right - 12.0, *y + 20.0),
                *title,
                TextStyle::Caption,
                p.muted,
            );
        }
        for (r, h) in &lay.entries {
            let Hit::Open(i) = h else { continue };
            let m = &s.mounts[*i];
            list.rounded_rect(*r, 8.0, p.surface);
            list.rounded_border(*r, 8.0, p.border);
            let is_session = m.scope() == MountScope::Session;
            list.icon_centered(
                Rect::new(r.left + 12.0, r.top + 10.0, r.left + 26.0, r.top + 28.0),
                if is_session {
                    Icon::MESSAGE_SQUARE
                } else {
                    Icon::EXTERNAL_LINK
                },
                14.0,
                p.foreground,
            );
            let title = if m.session_title().is_empty() {
                mochi_i18n::text("ui.panels.mounts.ai_session")
            } else {
                m.session_title()
            };
            list.text_run(
                Rect::new(r.left + 32.0, r.top + 10.0, r.right - 40.0, r.top + 28.0),
                text::ellipsize(title, TextStyle::Label, r.width() - 80.0),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            let snippet = if m.snippet().is_empty() {
                if is_session {
                    mochi_i18n::text("ui.panels.mounts.whole_session")
                } else {
                    mochi_i18n::text("ui.panels.mounts.untitled_answer")
                }
            } else {
                m.snippet()
            };
            list.text(
                Rect::new(r.left + 12.0, r.top + 32.0, r.right - 12.0, r.top + 48.0),
                text::ellipsize(snippet, TextStyle::Caption, r.width() - 24.0),
                TextStyle::Caption,
                p.muted,
            );
            let time = format_time(m.created_at());
            let time_width = text::measure(&time, TextStyle::Caption);
            list.text(
                Rect::new(r.left + 12.0, r.top + 52.0, r.right - 12.0, r.top + 66.0),
                time,
                TextStyle::Caption,
                p.muted,
            );
            // 自动挂载标出类型：AI 引用了内容，或修改了文档。
            if let Some(kind) = m.attachment_type() {
                let label = mochi_i18n::text(match kind {
                    mochi_core::ai::auto_attach::AttachmentType::Reference => {
                        "ui.panels.mounts.type_reference"
                    }
                    mochi_core::ai::auto_attach::AttachmentType::Modification => {
                        "ui.panels.mounts.type_modification"
                    }
                });
                let width = text::measure(label, TextStyle::Caption) + 12.0;
                let left = r.left + 12.0 + time_width + 8.0;
                let tag = Rect::new(left, r.top + 51.0, left + width, r.top + 67.0);
                list.rounded_rect(tag, 4.0, p.surface_muted);
                list.text_aligned(tag, label, TextStyle::Caption, p.muted, Align::Center);
            }
            if let Some(b) = lay.rect_of(Hit::Delete(*i)) {
                list.icon_centered(b, Icon::TRASH2, 14.0, p.muted);
            }
        }
    }
    list.pop_clip();
    list.pop_clip();
}
