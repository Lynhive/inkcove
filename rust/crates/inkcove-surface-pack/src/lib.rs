//! Inkcove 原生界面扩展参考示例（`cdylib` 动态库）。
//!
//! 演示如何基于 [`mochi_ui_kit`] 在独立动态库中自定义绘制界面（圆角卡片、三次贝塞尔曲线、
//! 文本排版）并响应鼠标点击与滚轮事件，编译后可由主程序按需动态加载。

use mochi_ui_kit::abi::{HostHandle, NativeSurfaceExtension};
use mochi_ui_kit::{
    export_native_surface_plugin, NativeSurfaceManifest, SurfaceAlign, SurfaceCursor, SurfaceEvent,
    SurfaceFrameOutput, SurfaceHostAction, SurfacePaintRequest, SurfaceRect, SurfaceSlotKind,
    SurfaceSlotSpec, SurfaceTextStyle,
};

pub struct OfficialCanvasSurface {
    counter: usize,
    scroll_y: f32,
}

impl NativeSurfaceExtension for OfficialCanvasSurface {
    fn create(_host: HostHandle) -> Self {
        Self {
            counter: 0,
            scroll_y: 0.0,
        }
    }

    fn manifest(&self) -> NativeSurfaceManifest {
        NativeSurfaceManifest {
            id: "official-surface-canvas".into(),
            name: "Official Custom Surface".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            slots: vec![SurfaceSlotSpec {
                slot_id: "canvas".into(),
                kind: SurfaceSlotKind::NavigationPage,
                title: "原生自绘画布".into(),
                icon: "Sparkles".into(),
            }],
        }
    }

    fn paint(
        &mut self,
        _slot_id: &str,
        req: &SurfacePaintRequest,
        host: &HostHandle,
    ) -> SurfaceFrameOutput {
        let mut out = SurfaceFrameOutput::default();
        let v = req.viewport;
        out.draw.rounded_rect(v, 10.0, req.palette.surface);
        let card = v.inset_xy(24.0, 20.0);
        out.draw
            .rounded_rect(card, 8.0, req.palette.surface_elevated);
        out.draw.rounded_border(card, 8.0, req.palette.border);

        let y_off = card.top + 48.0 - self.scroll_y;
        out.draw.cubic_bezier(
            (card.left + 24.0, y_off + 20.0),
            (card.left + 96.0, y_off + 20.0),
            (card.left + 96.0, y_off + 72.0),
            (card.left + 168.0, y_off + 72.0),
            req.palette.accent,
            2.5,
        );
        out.draw
            .circle(card.left + 24.0, y_off + 20.0, 5.0, req.palette.accent);
        out.draw
            .circle(card.left + 168.0, y_off + 72.0, 5.0, req.palette.accent);

        let label = format!("Native Surface Ready · interactions={}", self.counter);
        let text_w = host
            .measure_text(&label, SurfaceTextStyle::Title)
            .max(180.0);
        out.draw.text_aligned(
            SurfaceRect::from_size(card.left + 24.0, card.top + 14.0, text_w, 28.0),
            label,
            SurfaceTextStyle::Title,
            req.palette.foreground,
            SurfaceAlign::Leading,
        );
        out.cursor = SurfaceCursor::Hand;
        out.content_height = 360.0;
        out
    }

    fn on_event(
        &mut self,
        _slot_id: &str,
        event: &SurfaceEvent,
        _host: &HostHandle,
    ) -> Vec<SurfaceHostAction> {
        match event {
            SurfaceEvent::PointerDown { .. } => {
                self.counter += 1;
                vec![SurfaceHostAction::RequestRedraw]
            }
            SurfaceEvent::PointerWheel { delta_y, .. } => {
                self.scroll_y = (self.scroll_y - *delta_y).clamp(0.0, 200.0);
                vec![SurfaceHostAction::RequestRedraw]
            }
            _ => Vec::new(),
        }
    }
}

export_native_surface_plugin!(OfficialCanvasSurface);
