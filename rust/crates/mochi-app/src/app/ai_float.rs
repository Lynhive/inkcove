//! 把右侧栏里的 AI 助手收成墨池窗口内的悬浮窗。
//!
//! 绘制、点击、滚动都走原来的 `assistant` 面板，这里只负责一块不同大小的区域，
//! 以及拖动标题栏移动、拖动右下角改大小。
use super::*;

const FLOAT_W: f32 = 440.0;
const FLOAT_H: f32 = 640.0;

impl App {
    /// 侧栏里的「悬浮窗」：收起右侧栏，在窗口里打开一块较小的同一面板。
    /// 悬浮窗上再点一次，回到右侧栏。
    pub(super) fn toggle_ai_float(&mut self) {
        self.ai_focus_surface(ai_surfaces::Surface::Companion);
        if self.ai.float.take().is_some() {
            self.state.ai_panel_open = true;
            self.set_right_panel(RightPanel::Assistant);
            self.focus = Focus::AiInput;
            self.invalidate_main();
            return;
        }
        let view = self.renderer.viewport();
        let mut float = AiFloat {
            x: view.right - FLOAT_W - 28.0,
            y: view.top + 64.0,
            w: FLOAT_W.min(view.width() - 32.0),
            h: FLOAT_H.min(view.height() - 80.0),
            drag: None,
        };
        float.clamp_into(view);
        self.ai.float = Some(float);
        self.state.ai_panel_open = false;
        self.focus = Focus::AiInput;
        self.invalidate_main();
    }

    pub(super) fn paint_ai_float(&mut self, p: &Palette) {
        let previous = self.ai_current_surface();
        self.ai_activate_surface(ai_surfaces::Surface::Companion);
        self.paint_ai_float_current(p);
        self.ai_activate_surface(previous);
    }

    fn paint_ai_float_current(&mut self, p: &Palette) {
        let Some(mut float) = self.ai.float else {
            return;
        };
        let view = self.renderer.viewport();
        float.clamp_into(view);
        self.ai.float = Some(float);
        let rect = float.rect();
        self.list
            .elevation(rect, 12.0, crate::ui::draw::Elevation::Dialog, p);
        self.list.rounded_rect(rect, 12.0, p.background);
        self.list.rounded_border(rect, 12.0, p.border);
        self.paint_assistant_surface(rect, p);
        // 右下角的缩放提示，不挡输入框时才画。
        if self
            .ai
            .layout
            .hit(rect.right - 8.0, rect.bottom - 8.0)
            .is_none()
        {
            self.list.icon_centered(
                Rect::new(
                    rect.right - 18.0,
                    rect.bottom - 18.0,
                    rect.right - 2.0,
                    rect.bottom - 2.0,
                ),
                Icon::MAXIMIZE2,
                11.0,
                p.muted,
            );
        }
    }

    /// 右侧栏和悬浮窗共用这一次排版和绘制。
    pub(super) fn paint_assistant_surface(&mut self, body: Rect, p: &Palette) {
        self.paint_ai_surface(ai_surfaces::Surface::Companion, body, p);
    }

    /// 点在悬浮窗里就由 AI 面板处理，不再落到下面的页面。
    pub(super) fn ai_float_click(&mut self, x: f32, y: f32) -> bool {
        let Some(float) = self.ai.float else {
            return false;
        };
        let rect = float.rect();
        if !rect.contains(x, y) {
            return false;
        }
        let hit = self.ai.layout.hit(x, y);
        let corner = rect.right - x <= 16.0 && rect.bottom - y <= 16.0 && hit.is_none();
        if corner {
            if let Some(float) = self.ai.float.as_mut() {
                float.drag = Some(AiFloatDrag::Resize {
                    right: float.x + float.w - x,
                    bottom: float.y + float.h - y,
                });
            }
            return true;
        }
        if matches!(
            hit,
            Some(assistant::Hit::Header | assistant::Hit::SessionTitle)
        ) {
            if let Some(float) = self.ai.float.as_mut() {
                float.drag = Some(AiFloatDrag::Move {
                    dx: x - float.x,
                    dy: y - float.y,
                });
            }
            return true;
        }
        self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y);
        true
    }

    pub(super) fn ai_float_drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.ai.float.as_ref().and_then(|float| float.drag) else {
            return false;
        };
        let view = self.renderer.viewport();
        let Some(float) = self.ai.float.as_mut() else {
            return false;
        };
        match drag {
            AiFloatDrag::Move { dx, dy } => {
                float.x = x - dx;
                float.y = y - dy;
            }
            AiFloatDrag::Resize { right, bottom } => {
                float.w = x + right - float.x;
                float.h = y + bottom - float.y;
            }
        }
        float.clamp_into(view);
        true
    }

    pub(super) fn ai_float_end_drag(&mut self) {
        if let Some(float) = self.ai.float.as_mut() {
            float.drag = None;
        }
    }

    pub(super) fn ai_float_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        let float = self.ai.float?;
        let rect = float.rect();
        if float.drag.is_none() && !rect.contains(x, y) {
            return None;
        }
        let messaging = windows::Win32::UI::WindowsAndMessaging::IDC_ARROW;
        Some(match float.drag {
            Some(AiFloatDrag::Move { .. }) => windows::Win32::UI::WindowsAndMessaging::IDC_SIZEALL,
            Some(AiFloatDrag::Resize { .. }) => {
                windows::Win32::UI::WindowsAndMessaging::IDC_SIZENWSE
            }
            None if rect.right - x <= 16.0
                && rect.bottom - y <= 16.0
                && self.ai.layout.hit(x, y).is_none() =>
            {
                windows::Win32::UI::WindowsAndMessaging::IDC_SIZENWSE
            }
            None if matches!(
                self.ai.layout.hit(x, y),
                Some(assistant::Hit::Header | assistant::Hit::SessionTitle)
            ) =>
            {
                windows::Win32::UI::WindowsAndMessaging::IDC_SIZEALL
            }
            None if matches!(
                self.ai.layout.hit(x, y),
                Some(
                    assistant::Hit::Input
                        | assistant::Hit::SearchInput
                        | assistant::Hit::MemoryEditInput
                )
            ) =>
            {
                windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM
            }
            None if self.ai.layout.hit(x, y) == Some(assistant::Hit::Messages) => {
                if let Some(hand) = self.ai.panel.embeds.cursor_interactive(x, y) {
                    if hand {
                        windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                    } else {
                        messaging
                    }
                } else if self
                    .ai
                    .layout
                    .content_at(self.ai.panel.scroll, x, y, false)
                    .is_some()
                    || self.ai.layout.link_at(self.ai.panel.scroll, x, y).is_some()
                {
                    windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                } else {
                    messaging
                }
            }
            None if self.ai.layout.hit(x, y).is_some_and(|hit| {
                !matches!(
                    hit,
                    assistant::Hit::Messages
                        | assistant::Hit::Header
                        | assistant::Hit::PopoverInside
                )
            }) =>
            {
                windows::Win32::UI::WindowsAndMessaging::IDC_HAND
            }
            _ => messaging,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_session_title_moves_ai_float_and_settings_overlay_paints_above_ai_float() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        app.renderer.prepare_snapshot(1280, 820, 96.0).unwrap();
        app.toggle_ai_float();
        app.paint(HWND::default()).unwrap();

        let title_rect = app
            .ai
            .layout
            .rect_of(assistant::Hit::SessionTitle)
            .expect("AiFloat must have SessionTitle hit rect");
        let start_x = app.ai.float.unwrap().x;
        let cx = (title_rect.left + title_rect.right) * 0.5;
        let cy = (title_rect.top + title_rect.bottom) * 0.5;
        assert!(app.ai_float_click(cx, cy));
        assert!(matches!(
            app.ai.float.unwrap().drag,
            Some(AiFloatDrag::Move { .. })
        ));
        assert!(app.ai_float_drag_to(cx - 120.0, cy + 40.0));
        assert!(app.ai.float.unwrap().x < start_x - 50.0);
        app.ai_float_end_drag();

        // Modal settings overlay must paint AFTER AiFloat so its close button / backdrop is on top.
        app.open_settings("general");
        app.paint(HWND::default()).unwrap();
        let settings_title = mochi_i18n::text("settings.tabs.general");
        let float_rect = app.ai.float.unwrap().rect();
        let cmds = app.list.cmds();
        let last_float_idx = cmds
            .iter()
            .rposition(|c| {
                matches!(c, crate::ui::draw::DrawCmd::RoundedRect { rect, .. } if *rect == float_rect)
            })
            .expect("AiFloat frame should be drawn");
        let last_settings_idx = cmds
            .iter()
            .rposition(|c| matches!(c, crate::ui::draw::DrawCmd::Text { text, .. } if text.contains(settings_title)))
            .expect("settings tab label should be drawn");
        assert!(last_settings_idx > last_float_idx);
    }
}
