use super::*;

mod planning;
mod task_entry;
use planning::*;
use task_entry::*;

const PAD: f32 = 18.0;
const LABEL_W: f32 = 60.0;
const ROW_H: f32 = 32.0;

/// 单行字段绘制和点击定位共用的左侧文字内边距。
pub fn field_padding(field: Field) -> f32 {
    if field == Field::Title {
        4.0
    } else {
        8.0
    }
}

struct Painter<'a> {
    list: &'a mut DrawList,
    lay: &'a mut Layout,
    clip: Rect,
    left: f32,
    right: f32,
    y: f32,
    p: &'a Palette,
    c: Colors,
}

impl Painter<'_> {
    fn push(&mut self, r: Rect, hit: Hit) {
        self.lay
            .push_clipped(r, self.clip, crate::ui::agenda::Hit::Panel(hit));
    }

    fn visible(&self, h: f32) -> bool {
        self.y + h >= self.clip.top && self.y <= self.clip.bottom
    }

    fn gap(&mut self, h: f32) {
        self.y += h;
    }

    fn control_state(&self, r: Rect, hit: &Hit) -> (Rect, bool, bool) {
        let hit = crate::ui::agenda::Hit::Panel(hit.clone());
        let hovered = self.lay.hovered.as_ref() == Some(&hit);
        let pressed = hovered && self.lay.pressed.as_ref() == Some(&hit);
        (
            crate::ui::agenda::control_rect(self.lay, r, &hit),
            hovered,
            pressed,
        )
    }

    fn section(&mut self, title: &str) {
        self.gap(10.0);
        self.list.text(
            Rect::new(self.left, self.y, self.right, self.y + 18.0),
            title.to_owned(),
            TextStyle::Caption,
            self.p.muted,
        );
        self.y += 22.0;
    }

    fn chip(&mut self, x: f32, label: &str, active: bool, color: u32, hit: Hit) -> f32 {
        let w = text::measure(label, TextStyle::Small) + 18.0;
        let r = Rect::new(x, self.y, x + w, self.y + 26.0);
        let (painted, hovered, pressed) = self.control_state(r, &hit);
        if active {
            let tint = if pressed {
                0.22
            } else if hovered {
                0.18
            } else {
                0.14
            };
            self.list
                .rounded_rect(painted, 13.0, theme::mix(color, self.p.background, tint));
            self.list.rounded_border(
                painted,
                13.0,
                theme::mix(color, self.p.background, if hovered { 0.56 } else { 0.42 }),
            );
        } else {
            if hovered {
                self.list.rounded_rect(
                    painted,
                    13.0,
                    theme::mix(
                        self.p.surface_muted,
                        self.p.background,
                        if pressed { 0.62 } else { 0.38 },
                    ),
                );
            }
            self.list.rounded_border(
                painted,
                13.0,
                if hovered {
                    self.p.border_strong()
                } else {
                    self.p.border
                },
            );
        }
        self.list.text_aligned(
            painted,
            label,
            TextStyle::Small,
            if active {
                color
            } else if hovered {
                self.p.foreground
            } else {
                self.p.muted
            },
            Align::Center,
        );
        self.push(r, hit);
        x + w + 6.0
    }

    /// 一行可换行的选择片。
    fn chips(&mut self, items: Vec<(String, bool, u32, Hit)>) {
        let mut x = self.left;
        for (label, active, color, hit) in items {
            let w = text::measure(&label, TextStyle::Small) + 18.0;
            if x + w > self.right && x > self.left {
                x = self.left;
                self.y += 32.0;
            }
            x = self.chip(x, &label, active, color, hit);
        }
        self.y += 34.0;
    }

    fn action(&mut self, x: f32, label: &str, icon: Option<Icon>, style: Btn, hit: Hit) -> f32 {
        let w = button_width(label, icon);
        let r = Rect::new(x, self.y, x + w, self.y + 28.0);
        if self.visible(28.0) {
            button(
                self.list,
                self.lay,
                r,
                label,
                icon,
                style,
                crate::ui::agenda::Hit::Panel(hit.clone()),
                self.p,
            );
            self.lay.entries.pop();
            self.push(r, hit);
        }
        x + w + 6.0
    }

    fn link_row(&mut self, icon: Icon, color: u32, title: &str, meta: &str, hit: Hit) {
        let h = if meta.is_empty() { 30.0 } else { 42.0 };
        let r = Rect::new(self.left, self.y, self.right, self.y + h - 4.0);
        if self.visible(h) {
            self.list.rounded_surface(r, 7.0, self.p.surface_muted);
            self.list.icon_centered(
                Rect::new(r.left + 6.0, r.top, r.left + 26.0, r.top + 26.0),
                icon,
                13.0,
                color,
            );
            self.list.text_aligned(
                Rect::new(r.left + 30.0, r.top + 3.0, r.right - 8.0, r.top + 23.0),
                text::ellipsize(title, TextStyle::Small, r.width() - 40.0),
                TextStyle::Small,
                self.p.foreground,
                Align::Leading,
            );
            if !meta.is_empty() {
                self.list.text_aligned(
                    Rect::new(r.left + 30.0, r.top + 20.0, r.right - 8.0, r.bottom - 2.0),
                    text::ellipsize(meta, TextStyle::Tiny, r.width() - 40.0),
                    TextStyle::Tiny,
                    self.p.muted,
                    Align::Leading,
                );
            }
            self.push(r, hit);
        }
        self.y += h;
    }

    fn note(&mut self, text: &str, color: u32) {
        let lines = wrap_plain(text, TextStyle::Tiny, self.right - self.left);
        for line in lines {
            self.list.text(
                Rect::new(self.left, self.y, self.right, self.y + 16.0),
                line,
                TextStyle::Tiny,
                color,
            );
            self.y += 16.0;
        }
        self.y += 4.0;
    }
}

fn paint_field(
    pt: &mut Painter<'_>,
    pn: &mut Panel,
    field: Field,
    focus: Option<Focused>,
    label: Option<&str>,
) {
    let focused = focus == Some(Focused::Field(field));
    let multiline = field.multiline();
    let hit = crate::ui::agenda::Hit::Panel(Hit::Field(field));
    let hovered = pt.lay.hovered.as_ref() == Some(&hit);
    let focus_color = crate::ui::agenda::control_focus_color(pt.p);
    let left = match label {
        Some(_) => pt.left + LABEL_W,
        None => pt.left,
    };
    let Some(tf) = pn.field_mut(field) else {
        return;
    };
    let h = if multiline {
        tf.multiline_height(pt.right - left).clamp(64.0, 220.0)
    } else if field == Field::Title {
        38.0
    } else {
        ROW_H
    };
    let r = Rect::new(left, pt.y, pt.right, pt.y + h);
    if let Some(label) = label {
        pt.list.text_aligned(
            Rect::new(pt.left, pt.y, left - 8.0, pt.y + ROW_H),
            mochi_i18n::text(label),
            TextStyle::Small,
            pt.p.muted,
            Align::Leading,
        );
    }
    if pt.visible(h) {
        if multiline {
            let look = FieldLook {
                radius: 6.0,
                background: Some(pt.p.surface_muted),
                border: Some(if focused {
                    focus_color
                } else if hovered {
                    pt.p.border_strong()
                } else {
                    pt.p.border
                }),
                focus_ring: Some(focus_color),
                padding_left: 10.0,
                padding_right: 10.0,
                leading_icon: None,
            };
            tf.paint_multiline_with_look(pt.list, r, focused, pt.p, look);
        } else {
            let idle_bg = if focused {
                pt.p.background
            } else {
                theme::mix(pt.p.surface_muted, pt.p.background, 0.42)
            };
            let field_bg = if hovered && !focused {
                theme::mix(pt.p.surface_muted, pt.p.background, 0.58)
            } else {
                idle_bg
            };
            let look = FieldLook {
                radius: 6.0,
                background: Some(if field == Field::Title {
                    pt.p.background
                } else {
                    field_bg
                }),
                border: Some(if focused {
                    focus_color
                } else if field == Field::Title {
                    if hovered {
                        pt.p.border_strong()
                    } else {
                        pt.p.background
                    }
                } else if hovered {
                    pt.p.border_strong()
                } else {
                    pt.p.border
                }),
                focus_ring: Some(focus_color),
                padding_left: field_padding(field),
                padding_right: 8.0,
                leading_icon: None,
            };
            tf.paint(pt.list, r, focused, pt.p, look);
        }
        let visible = r.intersect(&pt.clip);
        if !visible.is_empty() {
            pt.lay.fields.push((field, r));
            pt.lay
                .push(visible, crate::ui::agenda::Hit::Panel(Hit::Field(field)));
        }
    }
    pt.y += h + 6.0;
}

fn header(pt: &mut Painter<'_>, kind: Kind, title: &str, is_new: bool, docked: bool) {
    let color = visual::kind_color(&pt.c, kind);
    let r = Rect::new(pt.left, pt.y, pt.right, pt.y + 28.0);
    pt.list.rounded_rect(
        Rect::new(r.left, r.top + 2.0, r.left + 24.0, r.top + 26.0),
        6.0,
        theme::mix(color, pt.p.background, 0.16),
    );
    pt.list.icon_centered(
        Rect::new(r.left, r.top + 2.0, r.left + 24.0, r.top + 26.0),
        visual::kind_icon(kind),
        13.0,
        color,
    );
    pt.list.text_aligned(
        Rect::new(r.left + 32.0, r.top, r.right - 64.0, r.bottom),
        if is_new {
            mochi_i18n::message(
                "ui.agenda.new_header",
                &[("kind", kind_label(kind).to_owned())],
            )
        } else {
            title.to_owned()
        },
        TextStyle::Small,
        color,
        Align::Leading,
    );
    let dock = Rect::new(r.right - 54.0, r.top + 1.0, r.right - 28.0, r.bottom - 1.0);
    let dock_hit = Hit::ToggleDocked;
    let (painted, hovered, pressed) = pt.control_state(dock, &dock_hit);
    if docked {
        pt.list
            .rounded_rect(painted, 6.0, pt.p.selection_background_on(pt.p.background));
    } else if hovered {
        pt.list.rounded_rect(
            painted,
            6.0,
            theme::mix(
                pt.p.surface_muted,
                pt.p.background,
                if pressed { 0.62 } else { 0.38 },
            ),
        );
    }
    pt.list.icon_centered(
        painted,
        Icon::COLUMNS,
        13.0,
        if docked {
            pt.p.accent
        } else if hovered {
            pt.p.foreground
        } else {
            pt.p.muted
        },
    );
    pt.push(dock, dock_hit);
    let close = Rect::new(r.right - 26.0, r.top + 1.0, r.right, r.bottom - 1.0);
    let close_hit = Hit::Close;
    let (painted, hovered, pressed) = pt.control_state(close, &close_hit);
    if hovered {
        pt.list.rounded_rect(
            painted,
            6.0,
            theme::mix(
                pt.p.surface_muted,
                pt.p.background,
                if pressed { 0.62 } else { 0.38 },
            ),
        );
    }
    pt.list.icon_centered(
        painted,
        Icon::X,
        13.0,
        if hovered { pt.p.foreground } else { pt.p.muted },
    );
    pt.push(close, close_hit);
    pt.y += 36.0;
}

/// 「为了什么」：愿景 › 目标 › 任务，每一节都能点开。
fn chain(pt: &mut Painter<'_>, data: &AgendaData, id: &str) {
    let nodes = query::why_chain(data, id);
    if nodes.is_empty() {
        return;
    }
    let mut x = pt.left;
    pt.list.text_aligned(
        Rect::new(x, pt.y, x + 40.0, pt.y + 22.0),
        mochi_i18n::text("ui.agenda.why_prefix"),
        TextStyle::Tiny,
        pt.p.muted,
        Align::Leading,
    );
    x += 28.0;
    for (i, node) in nodes.iter().enumerate() {
        if i > 0 {
            pt.list.icon_centered(
                Rect::new(x, pt.y, x + 12.0, pt.y + 22.0),
                Icon::CHEVRON_RIGHT,
                10.0,
                pt.p.muted,
            );
            x += 14.0;
        }
        let color = visual::kind_color(&pt.c, node.kind);
        let label = text::ellipsize(
            &node.title,
            TextStyle::Tiny,
            ((pt.right - x) - 24.0).clamp(40.0, 150.0),
        );
        let w = text::measure(&label, TextStyle::Tiny) + 26.0;
        let r = Rect::new(x, pt.y + 1.0, x + w, pt.y + 21.0);
        pt.list
            .rounded_rect(r, 10.0, theme::mix(color, pt.p.background, 0.12));
        pt.list.icon_centered(
            Rect::new(r.left + 3.0, r.top, r.left + 17.0, r.bottom),
            visual::kind_icon(node.kind),
            10.0,
            color,
        );
        pt.list.text_aligned(
            Rect::new(r.left + 17.0, r.top, r.right - 4.0, r.bottom),
            label,
            TextStyle::Tiny,
            color,
            Align::Leading,
        );
        pt.push(r, Hit::Open(node.id.clone()));
        x += w + 2.0;
        if x > pt.right - 40.0 {
            break;
        }
    }
    pt.y += 28.0;
}

fn picker(
    pt: &mut Painter<'_>,
    label: &str,
    value: Option<(Kind, String)>,
    slot: PickSlot,
    empty: &str,
) {
    pt.list.text_aligned(
        Rect::new(pt.left, pt.y, pt.left + LABEL_W - 8.0, pt.y + ROW_H),
        mochi_i18n::text(label),
        TextStyle::Small,
        pt.p.muted,
        Align::Leading,
    );
    let r = Rect::new(pt.left + LABEL_W, pt.y, pt.right, pt.y + ROW_H);
    let has = value.is_some();
    let pick_hit = Hit::Pick(slot);
    let unlink_hit = Hit::Unlink(slot);
    let (pick_rect, pick_hovered, pick_pressed) = pt.control_state(r, &pick_hit);
    let unlink_hovered =
        has && pt.lay.hovered.as_ref() == Some(&crate::ui::agenda::Hit::Panel(unlink_hit.clone()));
    let hovered = pick_hovered || unlink_hovered;
    let bg = if pick_pressed {
        theme::mix(pt.p.surface_muted, pt.p.background, 0.62)
    } else if hovered {
        theme::mix(pt.p.surface_muted, pt.p.background, 0.38)
    } else {
        pt.p.background
    };
    pt.list.rounded_surface(pick_rect, 6.0, bg);
    pt.list.rounded_border(
        pick_rect,
        6.0,
        if hovered {
            pt.p.border_strong()
        } else {
            pt.p.border
        },
    );
    let mut x = pick_rect.left + 10.0;
    if let Some((kind, title)) = &value {
        let color = visual::kind_color(&pt.c, *kind);
        pt.list.icon_centered(
            Rect::new(x, pick_rect.top, x + 14.0, pick_rect.bottom),
            visual::kind_icon(*kind),
            12.0,
            color,
        );
        x += 20.0;
        pt.list.text_aligned(
            Rect::new(x, pick_rect.top, pick_rect.right - 30.0, pick_rect.bottom),
            text::ellipsize(title, TextStyle::Small, r.right - 36.0 - x),
            TextStyle::Small,
            pt.p.foreground,
            Align::Leading,
        );
    } else {
        pt.list.text_aligned(
            Rect::new(x, pick_rect.top, pick_rect.right - 30.0, pick_rect.bottom),
            mochi_i18n::text(empty),
            TextStyle::Small,
            pt.p.muted,
            Align::Leading,
        );
    }
    pt.push(r, pick_hit);
    if has {
        let x = Rect::new(r.right - 26.0, r.top + 4.0, r.right - 4.0, r.bottom - 4.0);
        let (painted, unlink_is_hovered, _) = pt.control_state(x, &unlink_hit);
        if unlink_is_hovered {
            pt.list.rounded_rect(
                painted,
                5.0,
                theme::mix(pt.p.surface_muted, pt.p.background, 0.58),
            );
        }
        pt.list.icon_centered(
            painted,
            Icon::X,
            11.0,
            if unlink_is_hovered {
                pt.p.foreground
            } else {
                pt.p.muted
            },
        );
        pt.push(x, unlink_hit);
    } else {
        pt.list.icon_centered(
            Rect::new(
                pick_rect.right - 24.0,
                pick_rect.top,
                pick_rect.right - 6.0,
                pick_rect.bottom,
            ),
            Icon::CHEVRON_DOWN,
            11.0,
            if pick_hovered {
                pt.p.foreground
            } else {
                pt.p.muted
            },
        );
    }
    pt.y += ROW_H + 6.0;
}

fn titled(data: &AgendaData, id: Option<&str>) -> Option<(Kind, String)> {
    let id = id?;
    let kind = Kind::of_id(id)?;
    let mut title = data.title_of(id)?;
    let deleted = match kind {
        Kind::Task => data.live_task(id).is_none(),
        Kind::Goal => data.live_goal(id).is_none(),
        Kind::Wish => data.live_wish(id).is_none(),
        Kind::Project => data.live_project(id).is_none(),
        Kind::Countdown => data.live_countdown(id).is_none(),
        _ => false,
    };
    if deleted {
        title = mochi_i18n::message("ui.agenda.deleted_title", &[("title", title)]);
    }
    Some((kind, title))
}

fn parent_label(kind: Kind) -> Option<(&'static str, &'static str)> {
    match kind {
        Kind::Task | Kind::Routine => {
            Some(("ui.agenda.kind.goal", "ui.agenda.parent.goal_optional"))
        }
        Kind::Goal => Some(("ui.agenda.kind.wish", "ui.agenda.parent.wish_optional")),
        Kind::Entry => Some(("ui.agenda.kind.task", "ui.agenda.parent.task_optional")),
        _ => None,
    }
}

fn swatches(pt: &mut Painter<'_>, current: Option<&str>) {
    pt.list.text_aligned(
        Rect::new(pt.left, pt.y, pt.left + LABEL_W - 8.0, pt.y + 32.0),
        mochi_i18n::text("ui.agenda.field.color"),
        TextStyle::Small,
        pt.p.muted,
        Align::Leading,
    );
    let rect = Rect::new(pt.left + LABEL_W, pt.y, pt.right, pt.y + 32.0);
    let hit = Hit::ColorMenu(current.map(str::to_owned));
    let (painted, hovered, _) = pt.control_state(rect, &hit);
    pt.list.rounded_rect(
        painted,
        6.0,
        if hovered {
            pt.p.surface_muted
        } else {
            pt.p.surface
        },
    );
    pt.list.rounded_border(painted, 6.0, pt.p.border);
    let swatch = Rect::from_size(rect.left + 10.0, rect.top + 8.0, 16.0, 16.0);
    if let Some(color) = current.and_then(visual::parse_color) {
        pt.list.rounded_rect(swatch, 4.0, color);
        pt.list
            .rounded_border(swatch, 4.0, theme::mix(color, pt.p.foreground, 0.2));
    } else {
        pt.list
            .icon_centered(swatch, Icon::PALETTE, 16.0, pt.p.muted);
    }
    pt.list.text_aligned(
        Rect::new(rect.left + 34.0, rect.top, rect.right - 26.0, rect.bottom),
        current.unwrap_or_else(|| mochi_i18n::text("app.tree.color.default")),
        TextStyle::Label,
        pt.p.foreground,
        Align::Leading,
    );
    pt.list.icon_centered(
        Rect::new(rect.right - 24.0, rect.top, rect.right - 8.0, rect.bottom),
        Icon::CHEVRON_DOWN,
        14.0,
        pt.p.muted,
    );
    pt.push(rect, hit);
    pt.y += 38.0;
}

fn steps(
    pt: &mut Painter<'_>,
    pn: &mut Panel,
    focus: Option<Focused>,
    items: &[core::Step],
    goal: bool,
) {
    pt.section(mochi_i18n::text(if goal {
        "ui.agenda.section.criteria"
    } else {
        "ui.agenda.section.steps"
    }));
    for step in items {
        let r = Rect::new(pt.left, pt.y, pt.right, pt.y + 26.0);
        if pt.visible(26.0) {
            let check = Rect::new(r.left, r.top, r.left + 20.0, r.bottom);
            visual::check_circle(
                pt.list,
                check,
                step.done,
                if step.done { pt.c.success } else { pt.p.muted },
                pt.p,
            );
            let shown = text::ellipsize(&step.title, TextStyle::Small, r.width() - 56.0);
            pt.list.text_aligned(
                Rect::new(r.left + 26.0, r.top, r.right - 26.0, r.bottom),
                shown.clone(),
                TextStyle::Small,
                if step.done {
                    pt.p.muted
                } else {
                    pt.p.foreground
                },
                Align::Leading,
            );
            if step.done {
                let w = text::measure(&shown, TextStyle::Small);
                pt.list
                    .hline(r.left + 26.0, r.left + 26.0 + w, r.top + 13.0, pt.p.muted);
            }
            pt.push(
                Rect::new(r.left, r.top, r.right - 28.0, r.bottom),
                Hit::Step(step.id.clone()),
            );
            let x = Rect::new(r.right - 22.0, r.top + 3.0, r.right, r.bottom - 3.0);
            pt.list.icon_centered(x, Icon::X, 10.0, pt.p.muted);
            pt.push(x, Hit::StepRemove(step.id.clone()));
        }
        pt.y += 28.0;
    }
    paint_field(pt, pn, Field::NewStep, focus, None);
    if goal && !items.is_empty() {
        pt.note(
            mochi_i18n::text("ui.agenda.goal.criteria_manual_completion"),
            pt.p.muted,
        );
    }
}

fn footer(pt: &mut Painter<'_>, archived: Option<bool>, deletable: bool) {
    pt.gap(14.0);
    pt.list.hline(pt.left, pt.right, pt.y, pt.p.border);
    pt.gap(12.0);
    let mut x = pt.left;
    if let Some(archived) = archived {
        let (label, icon) = if archived {
            ("ui.agenda.action.unarchive", Icon::ROTATE_CCW)
        } else {
            ("ui.agenda.action.archive", Icon::ARCHIVE)
        };
        x = pt.action(
            x,
            mochi_i18n::text(label),
            Some(icon),
            Btn::Ghost,
            Hit::Archive(!archived),
        );
    }
    if deletable {
        pt.action(
            x,
            mochi_i18n::text("ui.common.delete"),
            Some(Icon::TRASH2),
            Btn::Danger,
            Hit::Delete,
        );
    }
    pt.y += 36.0;
}

fn future_prompt(pt: &mut Painter<'_>, prompt: &FuturePrompt) {
    let h = 108.0;
    let r = Rect::new(pt.left - 6.0, pt.y, pt.right + 6.0, pt.y + h);
    pt.list
        .rounded_surface(r, 10.0, theme::mix(pt.c.warning, pt.p.background, 0.12));
    pt.list.rounded_border(r, 10.0, pt.c.warning);
    pt.list.text(
        Rect::new(r.left + 12.0, r.top + 10.0, r.right - 12.0, r.top + 30.0),
        prompt.reason.clone(),
        TextStyle::Small,
        pt.p.foreground,
    );
    pt.list.text(
        Rect::new(r.left + 12.0, r.top + 32.0, r.right - 12.0, r.top + 50.0),
        mochi_i18n::message(
            "ui.agenda.future_entries_notice",
            &[("count", prompt.entry_ids.len().to_string())],
        ),
        TextStyle::Tiny,
        pt.p.muted,
    );
    pt.y += 62.0;
    let x = pt.left + 6.0;
    let x = pt.action(
        x,
        mochi_i18n::text("ui.agenda.action.keep_future_entries"),
        None,
        Btn::Primary,
        Hit::KeepFuture,
    );
    pt.action(
        x,
        &mochi_i18n::message(
            "ui.agenda.action.cancel_future_entries",
            &[("count", prompt.entry_ids.len().to_string())],
        ),
        None,
        Btn::Ghost,
        Hit::CancelFuture,
    );
    pt.y = r.bottom + 12.0;
}

fn schedule_type_picker(pt: &mut Painter<'_>, pn: &Panel, linked_task: bool) {
    pt.section(mochi_i18n::text("ui.agenda.section.schedule_type"));
    pt.chips(vec![
        (
            mochi_i18n::text("ui.agenda.schedule_type.standard").to_owned(),
            pn.schedule_type == core::ScheduleType::Standard,
            pt.c.entry,
            Hit::ScheduleType(core::ScheduleType::Standard),
        ),
        (
            mochi_i18n::text("ui.agenda.schedule_type.daily_life").to_owned(),
            pn.schedule_type == core::ScheduleType::DailyLife,
            pt.c.routine,
            Hit::ScheduleType(core::ScheduleType::DailyLife),
        ),
    ]);
    let hint = if linked_task {
        "ui.agenda.schedule_type.daily_life_linked_hint"
    } else if pn.schedule_type == core::ScheduleType::DailyLife {
        "ui.agenda.schedule_type.daily_life_hint"
    } else {
        "ui.agenda.schedule_type.standard_hint"
    };
    pt.note(mochi_i18n::text(hint), pt.p.muted);
}

fn daily_life_presets(pt: &mut Painter<'_>, data: &AgendaData) {
    const DEFAULTS: [(&str, u32); 4] = [
        ("ui.agenda.preset.rest", 30),
        ("ui.agenda.preset.gaming", 60),
        ("ui.agenda.preset.sleep", 480),
        ("ui.agenda.preset.meal", 30),
    ];
    let mut presets: Vec<(String, u32)> = DEFAULTS
        .iter()
        .map(|(title, duration)| (mochi_i18n::text(title).to_owned(), *duration))
        .collect();
    let mut recent: Vec<(String, u32, String)> = Vec::new();
    for entry in data.entries.iter().filter(|entry| {
        entry.schedule_type == core::ScheduleType::DailyLife
            && entry.task_id.is_none()
            && entry.detached_task_title.is_none()
            && entry.routine_id.as_deref().is_none_or(|id| {
                data.routine(id).is_some_and(|routine| {
                    routine.deleted_at.is_none() && routine.archived_at.is_none()
                })
            })
    }) {
        let duration = query::entry_minutes(entry);
        let title = data.entry_title(entry).trim().to_owned();
        if duration > 0 && !title.is_empty() {
            recent.push((
                title,
                duration.min(u32::MAX as i64) as u32,
                entry.updated_at.clone(),
            ));
        }
    }
    for routine in data.routines.iter().filter(|routine| {
        routine.schedule_type == core::ScheduleType::DailyLife
            && routine.deleted_at.is_none()
            && routine.archived_at.is_none()
    }) {
        if !routine.title.trim().is_empty() && routine.duration_minutes > 0 {
            recent.push((
                routine.title.trim().to_owned(),
                routine.duration_minutes,
                routine.updated_at.clone(),
            ));
        }
    }
    recent.sort_by(|a, b| b.2.cmp(&a.2));
    let mut recent_count = 0;
    for (title, duration, _) in recent {
        if presets.iter().any(|(known_title, known_duration)| {
            known_title == &title && *known_duration == duration
        }) {
            continue;
        }
        presets.push((title, duration));
        recent_count += 1;
        if recent_count >= 5 {
            break;
        }
    }

    pt.section(mochi_i18n::text("ui.agenda.section.daily_life_presets"));
    let items = presets
        .into_iter()
        .map(|(title, duration_minutes)| {
            let label = format!(
                "{} · {}",
                text::ellipsize(&title, TextStyle::Small, 96.0),
                at::duration_label(i64::from(duration_minutes))
            );
            (
                label,
                false,
                pt.c.routine,
                Hit::DailyLifePreset {
                    title,
                    duration_minutes,
                },
            )
        })
        .collect();
    pt.chips(items);
    pt.note(
        mochi_i18n::text("ui.agenda.daily_life_presets_hint"),
        pt.p.muted,
    );
}

/// 画检查器。`r` 是整栏。
#[allow(clippy::too_many_arguments)]
pub fn paint(
    list: &mut DrawList,
    r: Rect,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    lay: &mut Layout,
    focus: Option<Focused>,
    p: &Palette,
) {
    list.surface(r, p.background);
    list.vline(r.left, r.top, r.bottom, p.border);
    lay.push(r, crate::ui::agenda::Hit::Blank);
    let clip = Rect::new(r.left + 1.0, r.top, r.right, r.bottom);
    lay.panel_rect = r;
    lay.panel_viewport = clip;
    list.push_clip(clip);
    let mut pt = Painter {
        list,
        lay,
        clip,
        left: r.left + PAD,
        right: r.right - PAD,
        y: r.top + 14.0 - pn.scroll,
        p,
        c: visual::colors(p),
    };
    let start = pt.y;
    let kind = pn.kind();
    match pn.target.clone() {
        Target::New(kind) => paint_new(&mut pt, st, pn, data, kind, focus),
        Target::Record(key) => {
            if key.contains('@') {
                paint_occurrence(&mut pt, st, data, &key);
            } else {
                match kind {
                    Kind::Task => paint_task(&mut pt, st, pn, data, &key, focus),
                    Kind::Entry => paint_entry(&mut pt, st, pn, data, &key, focus),
                    Kind::Goal => paint_goal(&mut pt, st, pn, data, &key, focus),
                    Kind::Wish => paint_wish(&mut pt, st, pn, data, &key, focus),
                    Kind::Routine => paint_routine(&mut pt, st, pn, data, &key, focus),
                    Kind::Project => paint_project(&mut pt, st, pn, data, &key, focus),
                    Kind::Countdown => paint_countdown(&mut pt, st, pn, data, &key, focus),
                }
            }
        }
    }
    if !pn.is_new() {
        pt.section(mochi_i18n::text("agenda_documents.documents"));
        let hover = match st.hovered.as_ref() {
            Some(crate::ui::agenda::Hit::Panel(Hit::Document(hit))) => Some(hit),
            _ => None,
        };
        let (height, hits) = crate::ui::agenda::document_chips::paint(
            pt.list,
            Rect::new(pt.left, pt.y, pt.right, pt.y + 25.0),
            &pn.documents,
            pt.p,
            hover,
        );
        for (rect, hit) in hits {
            pt.push(rect, Hit::Document(hit));
        }
        pt.y += height;
        pt.action(
            pt.left,
            mochi_i18n::text("agenda_documents.attach"),
            Some(Icon::PLUS),
            Btn::Ghost,
            Hit::AttachDocuments,
        );
        pt.y += 38.0;
        if pn.documents.is_empty() {
            pt.note(mochi_i18n::text("agenda_documents.empty"), pt.p.muted);
        }
    }
    if !pn.error.is_empty() {
        pt.gap(6.0);
        let color = pt.c.danger;
        let error = pn.error.clone();
        pt.note(&error, color);
    }
    let height = pt.y - start + 40.0;
    list.pop_clip();
    lay.panel_height = height;
}

fn missing(pt: &mut Painter<'_>) {
    pt.note(mochi_i18n::text("ui.agenda.record_missing"), pt.p.muted);
}

fn paint_new(
    pt: &mut Painter<'_>,
    st: &State,
    pn: &mut Panel,
    data: &AgendaData,
    kind: Kind,
    focus: Option<Focused>,
) {
    header(pt, kind, "", true, st.panel_docked);
    // 可以在这里换种类：用户必须能直接创建任何一种，不必从愿景开始。
    let kinds = [
        Kind::Task,
        Kind::Entry,
        Kind::Countdown,
        Kind::Goal,
        Kind::Wish,
        Kind::Routine,
        Kind::Project,
    ];
    let items = kinds
        .iter()
        .map(|k| {
            (
                kind_label(*k).to_owned(),
                *k == kind,
                visual::kind_color(&pt.c, *k),
                Hit::NewKind(*k),
            )
        })
        .collect();
    pt.chips(items);
    paint_field(pt, pn, Field::Title, focus, None);
    match kind {
        Kind::Task => {
            let items = Priority::ALL
                .iter()
                .map(|x| {
                    let color = visual::priority_color(&pt.c, *x).unwrap_or(pt.c.task);
                    (
                        mochi_i18n::message(
                            "ui.agenda.priority_option",
                            &[("priority", priority_label(*x).to_owned())],
                        ),
                        pn.picks.priority == *x,
                        color,
                        Hit::Priority(*x),
                    )
                })
                .collect();
            pt.chips(items);
            for f in [
                Field::TaskStart,
                Field::Due,
                Field::Planned,
                Field::Estimate,
                Field::Source,
                Field::Tags,
            ] {
                paint_field(pt, pn, f, focus, Some(f.label()));
            }
        }
        Kind::Entry => {
            schedule_type_picker(pt, pn, pn.picks.parent.is_some());
            if pn.schedule_type == core::ScheduleType::Standard {
                pt.chips(vec![
                    (
                        mochi_i18n::text("ui.agenda.all_day.timed").to_owned(),
                        !pn.picks.all_day,
                        pt.c.entry,
                        Hit::AllDay(false),
                    ),
                    (
                        mochi_i18n::text("ui.agenda.all_day.all_day").to_owned(),
                        pn.picks.all_day,
                        pt.c.entry,
                        Hit::AllDay(true),
                    ),
                ]);
            } else {
                daily_life_presets(pt, data);
            }
            for f in [Field::Start, Field::End, Field::Location] {
                paint_field(pt, pn, f, focus, Some(f.label()));
            }
            swatches(pt, pn.picks.color.as_deref());
        }
        Kind::Goal => {
            for field in [Field::StartDate, Field::TargetDate] {
                paint_field(pt, pn, field, focus, Some(field.label()));
            }
        }
        Kind::Routine => {
            schedule_type_picker(pt, pn, false);
            if pn.schedule_type == core::ScheduleType::DailyLife {
                daily_life_presets(pt, data);
            }
            rule_presets(pt, pn.text(Field::Rule));
            for f in [
                Field::Rule,
                Field::Time,
                Field::Duration,
                Field::StartDate,
                Field::Until,
            ] {
                paint_field(pt, pn, f, focus, Some(f.label()));
            }
            swatches(pt, pn.picks.color.as_deref());
        }
        Kind::Countdown => {
            paint_field(
                pt,
                pn,
                Field::TargetDate,
                focus,
                Some(Field::TargetDate.label()),
            );
            pt.section(mochi_i18n::text("ui.agenda.countdown.field.repeat"));
            let repeats = core::CountdownRepeat::ALL
                .iter()
                .map(|r| {
                    (
                        r.label().to_owned(),
                        pn.picks.repeat == *r,
                        pt.c.countdown,
                        Hit::CountdownRepeat(*r),
                    )
                })
                .collect();
            pt.chips(repeats);
            pt.action(
                pt.left,
                if pn.picks.pinned {
                    mochi_i18n::text("ui.agenda.countdown.unpin_action")
                } else {
                    mochi_i18n::text("ui.agenda.countdown.pin_action")
                },
                Some(Icon::PIN),
                Btn::Toggle(pn.picks.pinned),
                Hit::CountdownPinned(!pn.picks.pinned),
            );
            pt.y += 38.0;
            swatches(pt, pn.picks.color.as_deref());
            paint_field(pt, pn, Field::Tags, focus, Some(Field::Tags.label()));
        }
        Kind::Wish | Kind::Project => {}
    }
    if let Some((label, empty)) = parent_label(kind).filter(|_| {
        kind != Kind::Entry
            || pn.schedule_type == core::ScheduleType::Standard
            || pn.picks.parent.is_some()
    }) {
        picker(
            pt,
            label,
            titled(data, pn.picks.parent.as_deref()),
            PickSlot::Parent,
            empty,
        );
    }
    if kind != Kind::Project {
        picker(
            pt,
            "ui.agenda.kind.project",
            titled(data, pn.picks.project.as_deref()),
            PickSlot::Project,
            "ui.agenda.project.none",
        );
    }
    paint_field(pt, pn, Field::Note, focus, None);
    pt.gap(6.0);
    let create_label = if matches!(kind, Kind::Entry | Kind::Routine)
        && pn.schedule_type == core::ScheduleType::DailyLife
    {
        mochi_i18n::text("ui.agenda.action.create_daily_life").to_owned()
    } else {
        mochi_i18n::message(
            "ui.agenda.action.create_kind",
            &[("kind", kind_label(kind).to_owned())],
        )
    };
    let x = pt.action(
        pt.left,
        &create_label,
        Some(Icon::PLUS),
        Btn::Primary,
        Hit::Create,
    );
    pt.list.text_aligned(
        Rect::new(x + 4.0, pt.y, pt.right, pt.y + 28.0),
        mochi_i18n::text("ui.agenda.create_shortcuts"),
        TextStyle::Tiny,
        pt.p.muted,
        Align::Leading,
    );
    pt.y += 40.0;
    let hint = match kind {
        Kind::Entry if pn.schedule_type == core::ScheduleType::DailyLife => {
            "ui.agenda.create_hint.daily_life_entry"
        }
        Kind::Wish => "ui.agenda.create_hint.wish",
        Kind::Goal => "ui.agenda.create_hint.goal",
        Kind::Task => "ui.agenda.create_hint.task",
        Kind::Entry => "ui.agenda.create_hint.entry",
        Kind::Routine => "ui.agenda.create_hint.routine",
        Kind::Project => "ui.agenda.create_hint.project",
        Kind::Countdown => "ui.agenda.create_hint.countdown",
    };
    pt.note(mochi_i18n::text(hint), pt.p.muted);
    let _ = st;
}

fn rule_presets(pt: &mut Painter<'_>, current: &str) {
    let normalized = parse_rule(current);
    let items = core::recur::PRESETS
        .iter()
        .map(|(rule, _label)| {
            (
                recurrence_preset_label(rule).to_owned(),
                normalized.as_deref() == core::recur::normalize(rule).as_deref(),
                pt.c.routine,
                // The action carries the stable recurrence rule. The translated
                // preset label is presentation only and must never be dispatched.
                Hit::RulePreset(rule),
            )
        })
        .collect();
    pt.chips(items);
}
