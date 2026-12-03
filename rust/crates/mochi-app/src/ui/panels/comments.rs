use super::*;
use crate::ui::interaction::ScrollState;

pub struct Pending {
    pub parent_id: Option<String>,
    pub anchor: Option<mochi_core::sidecars::CommentAnchor>,
    pub quote: String,
    pub field: TextField,
}

pub struct State {
    pub source: Option<PathBuf>,
    pub comments: Vec<DocumentComment>,
    pub author: String,
    pub pending: Option<Pending>,
    pub scroll: f32,
}

impl Default for State {
    fn default() -> Self {
        State {
            source: None,
            comments: Vec::new(),
            author: mochi_i18n::text("ui.panels.comments.me").into(),
            pending: None,
            scroll: 0.0,
        }
    }
}

impl State {
    pub fn scroll_to(&mut self, id: &str) {
        let mut flat = Vec::new();
        for root in self.roots() {
            if let Some(index) = self.comments.iter().position(|c| c.id == root.id) {
                flat.push((index, 0));
            }
            flatten(self, &root.id, 1, &mut flat);
        }
        if let Some(index) = flat.iter().position(|(i, _)| self.comments[*i].id == id) {
            self.scroll = index as f32 * CARD;
        }
    }
    pub fn roots(&self) -> Vec<&DocumentComment> {
        self.comments
            .iter()
            .filter(|c| c.parent_id.is_none())
            .collect()
    }
    pub fn children(&self, id: &str) -> Vec<&DocumentComment> {
        self.comments
            .iter()
            .filter(|c| c.parent_id.as_deref() == Some(id))
            .collect()
    }
    pub fn start_compose(&mut self, parent_id: Option<String>, quote: String) {
        let mut field = TextField::localized("ui.panels.comments.compose_placeholder");
        field.style = TextStyle::Label;
        self.pending = Some(Pending {
            parent_id,
            quote,
            field,
            anchor: None,
        });
    }
    /// 删除一条及其全部回复（`deleteCommentThread`）。
    pub fn delete_thread(&mut self, id: &str) {
        let mut doomed: HashSet<String> = [id.to_owned()].into_iter().collect();
        loop {
            let before = doomed.len();
            for c in &self.comments {
                if let Some(pid) = &c.parent_id {
                    if doomed.contains(pid) {
                        doomed.insert(c.id.clone());
                    }
                }
            }
            if doomed.len() == before {
                break;
            }
        }
        self.comments.retain(|c| !doomed.contains(&c.id));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// 「全文评论」按钮。
    Compose,
    /// 第 i 条（按扁平顺序）的「回复」。
    Reply(usize),
    Delete(usize),
    ComposeField,
    Send,
    Cancel,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    /// 扁平化的评论：(下标进 `comments`, 层级)
    pub rows: Vec<(usize, usize, Rect)>,
    pub compose: Option<Rect>,
    pub content_height: f32,
    pub list: Rect,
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

/// 每张卡片在列表中占用的高度（含间距）。
const CARD: f32 = 116.0;
const COMPOSE_H: f32 = 12.0 + 16.0 + 8.0 + 80.0 + 32.0 + 12.0;

fn flatten(s: &State, id: &str, depth: usize, out: &mut Vec<(usize, usize)>) {
    for c in s.children(id) {
        let idx = s.comments.iter().position(|x| x.id == c.id).unwrap_or(0);
        out.push((idx, depth));
        flatten(s, &c.id, depth + 1, out);
    }
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout::default();
    if area.is_empty() || s.source.is_none() {
        return out;
    }
    let compose_h = if s.pending.is_some() {
        COMPOSE_H + 12.0
    } else {
        0.0
    };
    let list = Rect::new(area.left, area.top, area.right, area.bottom - compose_h);
    out.list = list;
    // 头部 p-3：一行 20 + mb-3
    let y0 = list.top + 12.0;
    let max_author_text_w = (list.width() - 188.0).clamp(24.0, 64.0);
    let author_w = 13.0 + 4.0 + max_author_text_w;
    let raw_compose_w = text::measure(
        mochi_i18n::text("ui.panels.comments.full_document"),
        TextStyle::Caption,
    ) + 16.0;
    let compose_right = (list.right - 12.0 - author_w - 8.0).max(list.left + 84.0);
    let compose_w = raw_compose_w.min((compose_right - (list.left + 80.0)).max(44.0));
    out.entries.push((
        Rect::new(
            (compose_right - compose_w).max(list.left + 68.0),
            y0,
            compose_right,
            y0 + 20.0,
        ),
        Hit::Compose,
    ));
    let mut y = y0 + 20.0 + 12.0 - s.scroll;
    let mut flat: Vec<(usize, usize)> = Vec::new();
    for root in s.roots() {
        let idx = s.comments.iter().position(|x| x.id == root.id).unwrap_or(0);
        flat.push((idx, 0));
        flatten(s, &root.id, 1, &mut flat);
    }
    let indent_step = if list.width() < 280.0 { 20.0 } else { 28.0 };
    for (i, (idx, depth)) in flat.iter().enumerate() {
        let indent = (*depth).min(3) as f32 * indent_step;
        let r = Rect::new(
            (list.left + 12.0 + indent).min((list.right - 108.0).max(list.left + 12.0)),
            y,
            list.right - 12.0,
            y + CARD - 12.0,
        );
        out.rows.push((*idx, *depth, r));
        out.entries.push((
            Rect::new(
                r.right - 8.0 - 24.0 - 4.0 - 24.0,
                r.top + 8.0,
                r.right - 8.0 - 24.0 - 4.0,
                r.top + 32.0,
            ),
            Hit::Reply(i),
        ));
        out.entries.push((
            Rect::new(
                r.right - 8.0 - 24.0,
                r.top + 8.0,
                r.right - 8.0,
                r.top + 32.0,
            ),
            Hit::Delete(i),
        ));
        y += CARD;
    }
    out.content_height = (y + s.scroll - list.top).max(0.0) + 12.0;
    out.entries.retain(|(r, h)| match h {
        Hit::Reply(_) | Hit::Delete(_) => r.bottom > list.top + 44.0 && r.top < list.bottom,
        _ => true,
    });
    out.rows
        .retain(|(_, _, r)| r.bottom > list.top && r.top < list.bottom);
    if s.pending.is_some() {
        let c = Rect::new(
            area.left + 12.0,
            area.bottom - compose_h,
            area.right - 12.0,
            area.bottom - 12.0,
        );
        out.compose = Some(c);
        out.entries.push((
            Rect::new(
                c.left + 12.0,
                c.top + 12.0 + 16.0 + 8.0,
                c.right - 12.0,
                c.top + 12.0 + 16.0 + 8.0 + 80.0,
            ),
            Hit::ComposeField,
        ));
        let send_w = 13.0
            + 4.0
            + text::measure(
                mochi_i18n::text("ui.panels.comments.send"),
                TextStyle::Caption,
            )
            + 20.0;
        out.entries.push((
            Rect::new(
                c.right - 12.0 - send_w,
                c.bottom - 12.0 - 28.0,
                c.right - 12.0,
                c.bottom - 12.0,
            ),
            Hit::Send,
        ));
        let cancel_w = text::measure(
            mochi_i18n::text("ui.panels.comments.cancel"),
            TextStyle::Caption,
        ) + 16.0;
        out.entries.push((
            Rect::new(
                c.right - 12.0 - send_w - 8.0 - cancel_w,
                c.bottom - 12.0 - 28.0,
                c.right - 12.0 - send_w - 8.0,
                c.bottom - 12.0,
            ),
            Hit::Cancel,
        ));
    }
    out
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, focused: bool, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    if s.source.is_none() {
        list.text(
            Rect::new(
                area.left + 20.0,
                area.top + 20.0,
                area.right - 20.0,
                area.top + 40.0,
            ),
            mochi_i18n::text("ui.panels.comments.open_document_hint"),
            TextStyle::Label,
            p.muted,
        );
        list.pop_clip();
        return;
    }
    let lr = lay.list;
    let y0 = lr.top + 12.0;
    list.icon_centered(
        Rect::new(lr.left + 12.0, y0, lr.left + 28.0, y0 + 20.0),
        Icon::MESSAGE_SQUARE,
        16.0,
        p.foreground,
    );
    let compose_left = lay
        .rect_of(Hit::Compose)
        .map_or(lr.right - 12.0, |r| r.left - 6.0);
    let title_label = mochi_i18n::text("ui.panels.comments.title");
    let count_str = s.roots().len().to_string();
    let count_w = text::measure(&count_str, TextStyle::Caption) + 6.0;
    let title_right = (compose_left - count_w).max(lr.left + 36.0);
    let title_str = text::ellipsize(
        title_label,
        TextStyle::Label,
        (title_right - (lr.left + 36.0)).max(0.0),
    );
    let drawn_title_w = text::measure(&title_str, TextStyle::Label);
    list.text_run(
        Rect::new(lr.left + 36.0, y0, title_right, y0 + 20.0),
        &title_str,
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let count_left = (lr.left + 36.0 + drawn_title_w + 6.0).min(compose_left);
    if compose_left > count_left + 4.0 {
        list.text(
            Rect::new(count_left, y0, compose_left, y0 + 20.0),
            text::ellipsize(&count_str, TextStyle::Caption, compose_left - count_left),
            TextStyle::Caption,
            p.muted,
        );
    }
    if let Some(r) = lay.rect_of(Hit::Compose) {
        list.text_aligned(
            r,
            text::ellipsize(
                mochi_i18n::text("ui.panels.comments.full_document"),
                TextStyle::Caption,
                (r.width() - 4.0).max(0.0),
            ),
            TextStyle::Caption,
            p.accent,
            Align::Center,
        );
        list.icon_centered(
            Rect::new(r.right + 8.0, r.top, r.right + 21.0, r.bottom),
            Icon::USER_ROUND,
            13.0,
            p.muted,
        );
        let author_rect = Rect::new(r.right + 25.0, r.top, lr.right - 12.0, r.bottom);
        if !author_rect.is_empty() {
            list.text(
                author_rect,
                text::ellipsize(&s.author, TextStyle::Caption, author_rect.width()),
                TextStyle::Caption,
                p.muted,
            );
        }
    }
    list.push_clip(Rect::new(lr.left, lr.top + 44.0, lr.right, lr.bottom));
    if s.roots().is_empty() {
        let r = Rect::new(
            lr.left + 12.0,
            lr.top + 44.0,
            lr.right - 12.0,
            lr.top + 44.0 + 68.0,
        );
        list.rounded_border(r, 8.0, p.border);
        list.text_aligned(
            Rect::new(r.left + 24.0, r.top + 24.0, r.right - 24.0, r.top + 44.0),
            mochi_i18n::text("ui.panels.comments.empty_hint"),
            TextStyle::Label,
            p.muted,
            Align::Center,
        );
    }
    for (i, (idx, depth, r)) in lay.rows.iter().enumerate() {
        let c = &s.comments[*idx];
        if *depth > 0 {
            list.rect(
                Rect::new(r.left - 8.0, r.top, r.left - 7.0, r.bottom),
                p.border,
            );
        }
        list.rounded_rect(*r, 8.0, p.surface);
        list.rounded_border(*r, 8.0, p.border);
        let mut when = c
            .created_at
            .get(5..16)
            .unwrap_or(&c.created_at)
            .replace('T', " ");
        if c.resolved {
            when.push_str(mochi_i18n::text("ui.panels.comments.resolved_suffix"));
        }
        let meta_right = (r.right - 64.0).max(r.left + 16.0);
        let avail_meta = (meta_right - (r.left + 12.0)).max(0.0);
        let author_max = (avail_meta * 0.45).clamp(24.0, 100.0).min(avail_meta);
        let author_str = text::ellipsize(&c.author, TextStyle::Caption, author_max);
        let author_draw_w = text::measure(&author_str, TextStyle::Caption).min(avail_meta);
        list.text_run(
            Rect::new(
                r.left + 12.0,
                r.top + 8.0,
                (r.left + 12.0 + author_draw_w + 2.0).min(meta_right),
                r.top + 26.0,
            ),
            &author_str,
            TextStyle::Caption,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        let when_left = (r.left + 12.0 + author_draw_w + 6.0).min(meta_right);
        if meta_right > when_left + 8.0 {
            list.text(
                Rect::new(when_left, r.top + 8.0, meta_right, r.top + 26.0),
                text::ellipsize(&when, TextStyle::Caption, meta_right - when_left),
                TextStyle::Caption,
                p.muted,
            );
        }
        if let Some(anchor) = &c.anchor {
            if !anchor.selected_text.is_empty() {
                list.rect(
                    Rect::new(r.left + 12.0, r.top + 30.0, r.left + 14.0, r.top + 46.0),
                    p.accent,
                );
                list.text(
                    Rect::new(r.left + 20.0, r.top + 30.0, r.right - 12.0, r.top + 46.0),
                    text::ellipsize(&anchor.selected_text, TextStyle::Caption, r.width() - 32.0),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        list.text(
            Rect::new(r.left + 12.0, r.top + 52.0, r.right - 12.0, r.top + 72.0),
            text::ellipsize(&c.content, TextStyle::Label, r.width() - 24.0),
            TextStyle::Label,
            p.foreground,
        );
        if let Some(b) = lay.rect_of(Hit::Reply(i)) {
            list.icon_centered(b, Icon::REPLY, 14.0, p.muted);
        }
        if let Some(b) = lay.rect_of(Hit::Delete(i)) {
            list.icon_centered(b, Icon::TRASH2, 14.0, p.muted);
        }
    }
    list.pop_clip();
    if let (Some(pending), Some(c)) = (&s.pending, lay.compose) {
        list.rounded_rect(c, 8.0, p.surface);
        list.rounded_border(c, 8.0, theme::mix(p.accent, p.surface, 0.4));
        list.rect(
            Rect::new(c.left + 12.0, c.top + 12.0, c.left + 14.0, c.top + 28.0),
            p.accent,
        );
        let quote = if pending.parent_id.is_some() {
            mochi_i18n::text("ui.panels.comments.reply").to_owned()
        } else if pending.quote.is_empty() {
            mochi_i18n::text("ui.panels.comments.full_document").to_owned()
        } else {
            pending.quote.clone()
        };
        list.text(
            Rect::new(c.left + 20.0, c.top + 12.0, c.right - 12.0, c.top + 28.0),
            text::ellipsize(&quote, TextStyle::Caption, c.width() - 32.0),
            TextStyle::Caption,
            p.muted,
        );
        if let Some(f) = lay.rect_of(Hit::ComposeField) {
            let mut field = pending.field.clone();
            field.paint_multiline_with_look(list, f, focused, p, FieldLook::bare());
        }
        if let Some(b) = lay.rect_of(Hit::Cancel) {
            list.text_aligned(
                b,
                mochi_i18n::text("ui.panels.comments.cancel"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
        if let Some(b) = lay.rect_of(Hit::Send) {
            let enabled = !pending.field.text().trim().is_empty();
            let start = list.cmds().len();
            list.glass_button(b, 4.0, p, false);
            list.icon_centered(
                Rect::new(b.left + 10.0, b.top, b.left + 23.0, b.bottom),
                Icon::SEND,
                13.0,
                p.button_foreground(),
            );
            list.text(
                Rect::new(b.left + 27.0, b.top, b.right, b.bottom),
                mochi_i18n::text("ui.panels.comments.send"),
                TextStyle::Caption,
                p.button_foreground(),
            );
            if !enabled {
                list.fade_since(start, b, 0.45);
            }
        }
    }
    list.pop_clip();
}
