//! 文档与 AI 消息共用轻量链接预览；悬停不读取文件、不发起网络请求。
use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    destination: String,
    anchor: Rect,
    document: bool,
}

#[derive(Default)]
pub(super) struct State {
    target: Option<Target>,
    started: Option<Instant>,
    visible: bool,
    popup: Option<Rect>,
    pub(super) timer: bool,
}

const MIN_POPUP_WIDTH: f32 = 180.0;
const MAX_POPUP_WIDTH: f32 = 380.0;

fn popup_rect(view: Rect, anchor: Rect, width: f32, height: f32) -> Rect {
    let width = width.min((view.width() - 16.0).max(1.0));
    let height = height.min((view.height() - 16.0).max(1.0));
    let x = anchor.left.clamp(
        view.left + 8.0,
        (view.right - width - 8.0).max(view.left + 8.0),
    );
    let below = anchor.bottom + 6.0;
    let y = if below + height <= view.bottom - 8.0 {
        below
    } else {
        anchor.top - height - 6.0
    }
    .clamp(
        view.top + 8.0,
        (view.bottom - height - 8.0).max(view.top + 8.0),
    );
    Rect::from_size(x, y, width, height)
}

fn display_text(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(2048)
        .collect()
}

impl App {
    #[cfg(debug_assertions)]
    pub(super) fn force_link_preview_for_verification(&mut self) {
        self.link_preview.started = Some(Instant::now() - Duration::from_millis(400));
        self.link_preview_tick();
    }
    fn link_preview_unobstructed(&self) -> bool {
        self.menu_overlay_unobstructed()
            && self.overlays.menu.is_none()
            && self.drag.is_none()
            && self.overlays.settings_overlay.is_none()
            && !self.base_detail_open()
    }

    pub(super) fn hovered_link(&self, x: f32, y: f32) -> Option<Target> {
        if !self.link_preview_unobstructed()
            || self.overlays.menu.is_some()
            || self.drag.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
            || self.overlays.settings_overlay.is_some()
            || self.overlays.image_preview.is_some()
            || self.base_detail_open()
            || self.notification_open()
        {
            return None;
        }
        if self.ai_scroll_enabled() {
            if self.ai.panel.embeds.target_at(x, y).is_some()
                || self
                    .ai
                    .layout
                    .content_at(self.ai.panel.scroll, x, y, false)
                    .is_some()
            {
                return None;
            }
            if let Some((index, destination)) = self.ai.layout.link_at(self.ai.panel.scroll, x, y) {
                if destination.starts_with(crate::ui::ai_markdown::UI_PREFIX) {
                    return None;
                }
                let origin = self.ai.layout.body_origin(index, self.ai.panel.scroll)?;
                let message = &self.ai.layout.messages[index];
                let (_, r) = message.body.link_region(
                    x - origin.0,
                    y - origin.1,
                    Some(&message.horizontal),
                )?;
                let view = self.ai.layout.messages_rect;
                return Some(Target {
                    destination,
                    document: false,
                    anchor: Rect::new(
                        (r.left + origin.0).max(view.left),
                        (r.top + origin.1).max(view.top),
                        (r.right + origin.0).min(view.right),
                        (r.bottom + origin.1).min(view.bottom),
                    ),
                });
            }
        }
        if self.state.view != WorkspaceView::Editor
            || self.content() != MainContent::Document
            || !self.editor_area.contains(x, y)
            || self.doc.embeds.target_at(x, y).is_some()
            || self.ai_surface_at(x, y).is_some()
            || self
                .ai_companion_float()
                .is_some_and(|float| float.rect().contains(x, y))
        {
            return None;
        }
        let source = self.shell.active().and_then(|tab| tab.buffer())?.text();
        let (destination, anchor) =
            self.doc
                .link_region(self.editor_area, source, self.shell.active_scroll(), x, y)?;
        Some(Target {
            destination,
            anchor,
            document: true,
        })
    }

    pub(super) fn clear_link_preview(&mut self) -> bool {
        let changed = self.link_preview.target.is_some();
        self.link_preview = State::default();
        changed
    }

    pub(super) fn update_link_preview(&mut self, x: f32, y: f32) -> bool {
        if !self.link_preview_unobstructed() {
            return self.clear_link_preview();
        }
        if self.link_preview.visible && self.link_preview.popup.is_some_and(|r| r.contains(x, y)) {
            return false;
        }
        let target = self.hovered_link(x, y);
        if target == self.link_preview.target {
            return false;
        }
        self.link_preview = State {
            started: target.as_ref().map(|_| Instant::now()),
            timer: target.is_some(),
            target,
            ..Default::default()
        };
        true
    }

    pub(super) fn link_preview_tick(&mut self) {
        if self
            .link_preview
            .started
            .is_some_and(|t| t.elapsed() < Duration::from_millis(330))
        {
            self.link_preview.timer = true;
            return;
        }
        self.link_preview.visible = self.link_preview.target.is_some();
    }

    pub(super) fn paint_link_preview(&mut self, p: &Palette) {
        let Some(target) = self.link_preview.target.clone() else {
            return;
        };
        let Some((x, y)) = self.window_motion.pointer_pos else {
            self.clear_link_preview();
            return;
        };
        let inside_popup =
            self.link_preview.visible && self.link_preview.popup.is_some_and(|r| r.contains(x, y));
        if !self.link_preview_unobstructed()
            || (!inside_popup && self.hovered_link(x, y).as_ref() != Some(&target))
            || self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.settings_overlay.is_some()
            || self.notification_open()
        {
            self.clear_link_preview();
            return;
        }
        if target.document
            && (target.anchor.height() > 30.0
                || self.doc.layout_lines().iter().any(|line| {
                    let top = self.editor_area.top + line.y - self.shell.active_scroll();
                    (top - target.anchor.top).abs() < 2.0
                        && matches!(
                            line.decoration,
                            crate::ui::document::Decoration::AiLocator
                                | crate::ui::document::Decoration::ObjectReference { .. }
                        )
                }))
        {
            // 对象引用本身已是胶囊样式，悬停只轻铺底色，不再描边加框。
            let radius = if target.anchor.height() > 40.0 {
                8.0
            } else {
                5.0
            };
            self.list
                .rounded_rect_alpha(target.anchor, radius, p.accent, 0.10);
        } else {
            self.list.rect_alpha(target.anchor, p.accent, 0.12);
            self.list.hline(
                target.anchor.left,
                target.anchor.right,
                target.anchor.bottom - 1.0,
                p.accent_text(),
            );
        }
        if !self.link_preview.visible {
            return;
        }
        let raw = target.destination.trim();
        let (label, destination) = if let Some(reference) = mochi_url::parse_mochi_resource_url(raw)
        {
            ("Inkcove 链接", reference.path)
        } else if raw.starts_with("http://") || raw.starts_with("https://") {
            ("网页链接", raw.to_owned())
        } else if target.document && !raw.contains(':') && !raw.starts_with('#') {
            (
                "文档链接",
                self.link_source()
                    .and_then(|p| p.parent().map(|d| d.join(raw)))
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| raw.to_owned()),
            )
        } else {
            ("链接目标", raw.to_owned())
        };
        let text = display_text(&destination);
        let viewport = self.renderer.viewport();
        // 紧凑浮卡：宽度贴合内容，圆角 + 投影，顶部一行小号图标与类别，下方是目标地址。
        const PAD_X: f32 = 12.0;
        const PAD_Y: f32 = 9.0;
        const ICON: f32 = 14.0;
        const MAX_LINES: usize = 4;
        let head_style = TextStyle::Tiny;
        let body_style = TextStyle::Caption;
        let head_h = head_style.line_height().min(18.0);
        let line_h = (body_style.font_size() * 1.5).round();
        let max_inner = (MAX_POPUP_WIDTH.min(viewport.width() - 16.0) - PAD_X * 2.0).max(1.0);
        let wrapped = crate::ui::text::wrap_source(&text, body_style, max_inner);
        let shown = wrapped.len().clamp(1, MAX_LINES);
        let content_w = wrapped
            .iter()
            .take(shown)
            .map(|runs| crate::ui::text::measure_runs(runs, body_style))
            .fold(
                ICON + 6.0 + crate::ui::text::measure(label, head_style),
                f32::max,
            );
        let width = (content_w + PAD_X * 2.0 + 2.0).clamp(MIN_POPUP_WIDTH, MAX_POPUP_WIDTH);
        let height = PAD_Y * 2.0 + head_h + 4.0 + shown as f32 * line_h;
        let rect = popup_rect(viewport, target.anchor, width, height);
        self.link_preview.popup = Some(rect);
        let radius = crate::ui::theme::RADIUS_DIALOG;
        self.list.popover_surface(rect, radius, p);
        self.list.push_clip(rect);
        let head_top = rect.top + PAD_Y;
        let icon = if label == "网页链接" {
            crate::ui::icons::Icon::EXTERNAL_LINK
        } else {
            crate::ui::icons::Icon::LINK
        };
        self.list.icon_centered(
            Rect::from_size(rect.left + PAD_X, head_top, ICON, head_h),
            icon,
            12.0,
            p.muted,
        );
        self.list.text(
            Rect::new(
                rect.left + PAD_X + ICON + 6.0,
                head_top,
                rect.right - PAD_X,
                head_top + head_h,
            ),
            label,
            head_style,
            p.muted,
        );
        let body_top = head_top + head_h + 4.0;
        for (i, runs) in wrapped.iter().take(shown).enumerate() {
            let mut line: String = runs.iter().map(|r| r.text.as_str()).collect();
            if i + 1 == shown && wrapped.len() > shown {
                line = crate::ui::text::ellipsize(&format!("{line}…"), body_style, max_inner);
            }
            let top = body_top + i as f32 * line_h;
            self.list.text(
                Rect::new(rect.left + PAD_X, top, rect.right - PAD_X, top + line_h),
                line,
                body_style,
                p.foreground,
            );
        }
        self.list.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_preview_stays_inside_narrow_viewport_and_strips_invisible_controls() {
        let view = Rect::from_size(0.0, 0.0, 320.0, 240.0);
        let popup = popup_rect(
            view,
            Rect::from_size(290.0, 220.0, 20.0, 15.0),
            MAX_POPUP_WIDTH,
            156.0,
        );
        assert!(
            popup.left >= 0.0
                && popup.right <= view.right
                && popup.top >= 0.0
                && popup.bottom <= view.bottom
        );
        assert_eq!(
            display_text("https://example.com/\u{202e}safe\n"),
            "https://example.com/safe"
        );
    }
    #[test]
    fn link_preview_ai_hover_uses_rendered_geometry_and_dismisses_on_scroll() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.ai.panel.active = Some(AiConversation {
            id: "preview".into(),
            messages: vec![AiStoredMessage::new(
                "assistant",
                "[Example](https://example.com/path)",
            )],
            ..Default::default()
        });
        app.ai.layout = assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 640.0, 640.0));
        let origin = app.ai.layout.body_origin(0, 0.0).unwrap();
        let point = (origin.0 + 3.0, origin.1 + 5.0);
        assert!(app.update_link_preview(point.0, point.1));
        assert_eq!(
            app.link_preview.target.as_ref().unwrap().destination,
            "https://example.com/path"
        );
        app.link_preview.started = Some(Instant::now() - Duration::from_millis(400));
        app.link_preview_tick();
        assert!(app.link_preview.visible);
        app.on_wheel(point.0, point.1, -120);
        assert!(app.link_preview.target.is_none());
    }

    #[test]
    fn retained_link_popup_dismisses_when_a_modal_obstructs_it() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.link_preview.target = Some(Target {
            destination: "https://example.com".into(),
            anchor: Rect::from_size(0.0, 0.0, 100.0, 20.0),
            document: false,
        });
        app.link_preview.visible = true;
        app.link_preview.popup = Some(Rect::from_size(0.0, 20.0, 200.0, 100.0));
        app.overlays.dialog = Some(Dialog {
            title: "Modal".into(),
            description: String::new(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        assert!(app.update_link_preview(30.0, 30.0));
        assert!(app.link_preview.target.is_none());
    }
}
