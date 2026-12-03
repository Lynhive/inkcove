use super::*;
use crate::ui::interaction::ScrollState;
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    pub entries: Vec<InboxEntry>,
    pub scroll: f32,
    pub loading: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Refresh,
    ApproveAll,
    RejectAll,
    Open(usize),
    Approve(usize),
    Reject(usize),
}

/// 审批收件箱里的一行紧凑条目。文件内容提案按完整路径分组；
/// 语义不同的命令、导出和文件系统动作刻意各占一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub key: String,
    pub path: String,
    pub name: String,
    pub indices: Vec<usize>,
}

impl Group {
    pub fn len(&self) -> usize {
        self.indices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

fn normalized_path(path: &str) -> String {
    let normalized = mochi_core::paths::to_forward_slashes(path);
    let normalized = normalized.trim_end_matches('/');
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized.to_owned()
    }
}

fn path_name(path: &str) -> String {
    let normalized = mochi_core::paths::to_forward_slashes(path);
    normalized
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_owned()
}

fn groupable_kind(kind: &str) -> bool {
    matches!(kind, "write" | "overwrite" | "block-edit")
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "write" | "overwrite" | "block-edit" => mochi_i18n::text("ui.panels.inbox.type.document"),
        "native-shell-command" => mochi_i18n::text("ui.panels.inbox.type.command"),
        "native-document-export" => mochi_i18n::text("ui.panels.inbox.type.export"),
        "delete-file" | "delete-folder" | "rename" | "move" | "mkdir" => {
            mochi_i18n::text("ui.panels.inbox.type.file")
        }
        _ => mochi_i18n::text("ui.panels.inbox.type.file"),
    }
}

fn group_type_label(s: &State, group: &Group) -> &'static str {
    let kind = group
        .indices
        .first()
        .and_then(|index| s.entries.get(*index))
        .map(InboxEntry::kind)
        .unwrap_or_default();
    match kind {
        "native-document-export" => mochi_i18n::text("ui.panels.inbox.type.export"),
        "write" | "overwrite" | "block-edit" => kind_label(kind),
        _ => mochi_i18n::text("ui.panels.inbox.type.file"),
    }
}

/// 按「首次出现」稳定分组。返回的下标始终指回 `State::entries`，
/// 命令处理因此能保留每个审批真实的收件箱身份，
/// 对原始条目执行应用/拒绝。
pub fn groups(s: &State) -> Vec<Group> {
    let mut result: Vec<Group> = Vec::new();
    let mut positions = HashMap::<String, usize>::new();

    for (index, entry) in s.entries.iter().enumerate() {
        let independent = !groupable_kind(entry.kind());
        let path = entry.path().to_owned();
        let key = if independent || path.trim().is_empty() {
            format!("{}:{}", entry.kind(), entry.id())
        } else {
            format!("file:{}", normalized_path(&path))
        };
        if let Some(position) = positions.get(&key).copied() {
            result[position].indices.push(index);
            continue;
        }

        let name = if independent {
            if entry.title().is_empty() {
                kind_label(entry.kind()).to_owned()
            } else {
                entry.title().to_owned()
            }
        } else {
            let file = path_name(&path);
            if file.is_empty() {
                if entry.title().is_empty() {
                    kind_label(entry.kind()).to_owned()
                } else {
                    entry.title().to_owned()
                }
            } else {
                file
            }
        };
        positions.insert(key.clone(), result.len());
        result.push(Group {
            key,
            path,
            name,
            indices: vec![index],
        });
    }
    result
}

/// 把这些行描述为「分组投影」的调用方用的别名。
pub fn grouped(s: &State) -> Vec<Group> {
    groups(s)
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    /// 可见行，形式为 `(分组下标, 行矩形)`。
    pub cards: Vec<(usize, Rect)>,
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
/// 一行紧凑审批条目：48 DIP，含上下呼吸空间。
pub const ROW: f32 = 48.0;

fn header_buttons(area: Rect) -> (Rect, Rect, Rect) {
    let refresh = Rect::new(
        area.right - 16.0 - 24.0,
        area.top + 12.0,
        area.right - 16.0,
        area.top + 36.0,
    );
    let raw_approve_w = text::measure(
        mochi_i18n::text("ui.panels.inbox.approve_all"),
        TextStyle::Caption,
    ) + 16.0;
    let raw_reject_w = text::measure(
        mochi_i18n::text("ui.panels.inbox.reject_all"),
        TextStyle::Caption,
    ) + 16.0;
    let max_pair_w = ((refresh.left - 8.0) - (area.left + 88.0) - 4.0).max(76.0);
    let (approve_w, reject_w) = if raw_approve_w + raw_reject_w <= max_pair_w {
        (raw_approve_w, raw_reject_w)
    } else {
        let scale = max_pair_w / (raw_approve_w + raw_reject_w).max(1.0);
        (
            (raw_approve_w * scale).max(38.0),
            (raw_reject_w * scale).max(38.0),
        )
    };
    let approve = Rect::new(
        refresh.left - 8.0 - approve_w,
        area.top + 10.0,
        refresh.left - 8.0,
        area.top + 38.0,
    );
    let reject = Rect::new(
        approve.left - 4.0 - reject_w,
        area.top + 10.0,
        approve.left - 4.0,
        area.top + 38.0,
    );
    (reject, approve, refresh)
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    let (reject_all, approve_all, refresh) = header_buttons(area);
    out.entries.push((reject_all, Hit::RejectAll));
    out.entries.push((approve_all, Hit::ApproveAll));
    out.entries.push((refresh, Hit::Refresh));
    let list = Rect::new(area.left, area.top + HEADER, area.right, area.bottom);
    out.list = list;
    let mut y = list.top - s.scroll;
    for (group_index, _group) in groups(s).iter().enumerate() {
        let r = Rect::new(list.left, y, list.right, y + ROW);
        out.cards.push((group_index, r));
        let reject = Rect::new(
            r.right - 12.0 - 28.0,
            r.top + 10.0,
            r.right - 12.0,
            r.top + 38.0,
        );
        let approve = Rect::new(
            reject.left - 4.0 - 28.0,
            r.top + 10.0,
            reject.left - 4.0,
            r.top + 38.0,
        );
        let open = Rect::new(
            r.left + 8.0,
            r.top + 4.0,
            approve.left - 8.0,
            r.bottom - 4.0,
        );
        out.entries.push((open, Hit::Open(group_index)));
        out.entries.push((approve, Hit::Approve(group_index)));
        out.entries.push((reject, Hit::Reject(group_index)));
        y += ROW;
    }
    out.content_height = (y + s.scroll - list.top).max(0.0);
    out.entries.retain(|(r, h)| match h {
        Hit::Refresh | Hit::ApproveAll | Hit::RejectAll => true,
        _ => r.bottom > list.top && r.top < list.bottom,
    });
    out.cards
        .retain(|(_, r)| r.bottom > list.top && r.top < list.bottom);
    out
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    let head = Rect::new(area.left, area.top, area.right, area.top + HEADER);
    let (reject_all, approve_all, _refresh) = header_buttons(area);
    list.icon_centered(
        Rect::new(
            head.left + 16.0,
            head.top + 12.0,
            head.left + 32.0,
            head.top + 32.0,
        ),
        Icon::INBOX,
        16.0,
        p.foreground,
    );
    let title_right = (reject_all.left - 6.0).max(head.left + 40.0);
    if title_right > head.left + 40.0 {
        list.text_run(
            Rect::new(
                head.left + 40.0,
                head.top + 12.0,
                title_right,
                head.top + 32.0,
            ),
            text::ellipsize(
                mochi_i18n::text("ui.panels.inbox.title"),
                TextStyle::Label,
                title_right - (head.left + 40.0),
            ),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
    }
    let sub_right = (reject_all.left - 6.0).max(head.left + 16.0);
    if sub_right > head.left + 16.0 {
        let pending_msg = mochi_i18n::message(
            "ui.panels.inbox.pending_count",
            &[
                ("items", s.entries.len().to_string()),
                ("groups", groups(s).len().to_string()),
            ],
        );
        list.text(
            Rect::new(
                head.left + 16.0,
                head.top + 32.0,
                sub_right,
                head.top + 48.0,
            ),
            text::ellipsize(
                &pending_msg,
                TextStyle::Caption,
                sub_right - (head.left + 16.0),
            ),
            TextStyle::Caption,
            p.muted,
        );
    }
    list.rounded_border(reject_all, 4.0, p.border);
    list.text_aligned(
        reject_all,
        text::ellipsize(
            mochi_i18n::text("ui.panels.inbox.reject_all"),
            TextStyle::Caption,
            (reject_all.width() - 6.0).max(0.0),
        ),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
    list.glass_button(approve_all, 4.0, p, false);
    list.text_aligned(
        approve_all,
        text::ellipsize(
            mochi_i18n::text("ui.panels.inbox.approve_all"),
            TextStyle::Caption,
            (approve_all.width() - 6.0).max(0.0),
        ),
        TextStyle::Caption,
        p.button_foreground(),
        Align::Center,
    );
    if let Some(r) = lay.rect_of(Hit::Refresh) {
        list.icon_centered(r, Icon::REFRESH_CW, 14.0, p.muted);
    }
    list.border_bottom(head, p.border);
    let lr = lay.list;
    list.push_clip(lr);
    if s.loading {
        centered_hint(
            list,
            area,
            lr.top + 32.0,
            mochi_i18n::text("ui.panels.inbox.loading"),
            p,
        );
    } else if s.entries.is_empty() {
        centered_hint(
            list,
            area,
            lr.top + 32.0,
            mochi_i18n::text("ui.panels.inbox.empty"),
            p,
        );
    }
    let grouped = groups(s);
    for (group_index, r) in &lay.cards {
        let Some(group) = grouped.get(*group_index) else {
            continue;
        };
        list.hline(r.left, r.right, r.bottom - 1.0, p.border);
        list.icon_centered(
            Rect::new(r.left + 12.0, r.top + 14.0, r.left + 28.0, r.top + 34.0),
            Icon::FILE_TEXT,
            16.0,
            p.muted,
        );
        let label = if group.len() > 1 {
            mochi_i18n::message(
                "ui.panels.inbox.group_count",
                &[
                    ("name", group.name.clone()),
                    ("count", group.len().to_string()),
                ],
            )
        } else {
            group.name.clone()
        };
        let approve_left = lay
            .rect_of(Hit::Approve(*group_index))
            .map_or(r.right - 80.0, |b| b.left - 8.0);
        let type_label = group_type_label(s, group);
        let max_type_w = (approve_left - (r.left + 36.0) - 44.0).max(24.0);
        let type_width = (text::measure(type_label, TextStyle::Caption) + 4.0).min(max_type_w);
        let type_rect = Rect::new(
            r.left + 36.0,
            r.top + 4.0,
            r.left + 36.0 + type_width,
            r.bottom - 4.0,
        );
        list.text_aligned(
            type_rect,
            text::ellipsize(type_label, TextStyle::Caption, type_rect.width()),
            TextStyle::Caption,
            p.muted,
            Align::Leading,
        );
        let name_rect = Rect::new(
            (type_rect.right + 8.0).min(approve_left),
            r.top + 4.0,
            approve_left,
            r.bottom - 4.0,
        );
        if !name_rect.is_empty() {
            list.text_run(
                name_rect,
                text::ellipsize(&label, TextStyle::Label, name_rect.width()),
                TextStyle::Label,
                p.accent,
                Align::Leading,
                Emphasis::Bold,
            );
        }
        if let Some(b) = lay.rect_of(Hit::Approve(*group_index)) {
            list.rounded_rect(b, 4.0, theme::mix(p.accent, p.surface, 0.10));
            list.icon_centered(b, Icon::CHECK, 15.0, p.accent);
        }
        if let Some(b) = lay.rect_of(Hit::Reject(*group_index)) {
            list.rounded_rect(b, 4.0, theme::mix(p.danger, p.surface, 0.10));
            list.icon_centered(b, Icon::X, 15.0, p.danger);
        }
    }
    list.pop_clip();
    list.pop_clip();
}
