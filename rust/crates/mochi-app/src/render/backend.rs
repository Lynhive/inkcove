//! L05 的 Linux 实现门面：把 L02 的测量接口与 Skia 回放接起来。
//!
//! 三层职责：
//! - `impl ui::measurement::Backend`：排版期 `shape()` 的唯一入口（rustybuzz，见 `01-文字排版后端.md`）；
//! - `image_dimensions()`：布局期查图片尺寸（相对路径按文档目录解析，见 `02-显示列表渲染后端.md`）；
//! - `replay_to_png()`：把 `DrawList` 回放成 PNG（Skia CPU 光栅）。
//!
//! 与 Windows 版的分层对应：
//! - 基线 `gfx/text_metrics.rs:135` 的 `impl Backend for Metrics` ↔ 本文件的 `impl measurement::Backend for Backend`；
//! - 基线 `gfx.rs:587 present(hwnd, background, list)` ↔ `Backend::replay_to_png(list, w, h, dpi, dark)`：
//!   `HWND`/`ID2D1RenderTarget` 全部消失，目标尺寸与 DPI 直接来自 CLI。

use crate::render::skia_replay::SkiaReplay;
use crate::ui::draw::{DrawList, TextStyle};
use crate::ui::measurement::{self, Shape};
use crate::ui::text::Emphasis;
use anyhow::Result;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// Linux 渲染后端。
///
/// `SkiaReplay` 的成形缓存与回放都需要 `&mut self`，而 `measurement::Backend::shape`
/// 是 `&self`（线程本地注册表按 `Rc<dyn Backend>` 持有），因此用 `RefCell` 包一层。
/// 单 UI 线程、无重入：绘制期不会反向调用测量（`ui/text` 只在布局期要宽度）。
pub struct Backend {
    replay: RefCell<SkiaReplay>,
}

impl Backend {
    /// 初始化字体库并打印实际字体链（缺失字体在 `SkiaReplay::new` 里报错）。
    pub fn new() -> Result<Self> {
        Ok(Self {
            replay: RefCell::new(SkiaReplay::new()?),
        })
    }

    /// 布局期的图片尺寸查询。`src` 可以是相对文档目录的路径、`file:`、`http(s):` 或 `data:`。
    /// 只服务 L03 的 `ImageSizer`（`ui/document/geometry.rs:419`），不进入绘制缓存。
    pub fn image_dimensions(&self, src: &str, base_dir: Option<&Path>) -> Option<(u32, u32)> {
        let resolved = crate::ui::document::resolve_image_src(src, base_dir);
        self.replay.borrow_mut().image_dimensions(&resolved)
    }

    /// 指令层裁剪栈是否配平（`ui/draw.rs:1268 finish`）。
    pub fn list_is_balanced(&self, list: &DrawList) -> bool {
        list.finish().is_ok()
    }

    /// 把一帧指令回放成 PNG 字节。
    ///
    /// `width_px`/`height_px` 是**设备像素**尺寸（= `round(逻辑尺寸 × dpi)`）；
    /// 回放层内部先 `canvas.scale(dpi)`，所以指令坐标仍是逻辑像素。
    pub fn replay_to_png(
        &self,
        list: &DrawList,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        dark: bool,
    ) -> Result<Vec<u8>> {
        let background = SkiaReplay::page_background(dark);
        self.replay
            .borrow_mut()
            .replay_to_png(list, width_px, height_px, dpi, background)
    }

    /// 把一帧指令回放成 BGRA premultiplied 原始像素（AppKit 上屏：CGImage 用）。
    pub fn replay_to_rgba(
        &self,
        list: &DrawList,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        dark: bool,
    ) -> Result<Vec<u8>> {
        let background = SkiaReplay::page_background(dark);
        self.replay
            .borrow_mut()
            .replay_to_rgba(list, width_px, height_px, dpi, background)
    }

    /// 实际加载到的字体链（sans 链后接 mono 链），供 CLI/诊断打印。
    pub fn font_chain(&self) -> Vec<String> {
        self.replay.borrow().font_chain()
    }
}

impl measurement::Backend for Backend {
    fn shape(&self, text: &str, style: TextStyle, emphasis: Emphasis) -> Option<Rc<Shape>> {
        self.replay.borrow_mut().shape(text, style, emphasis)
    }
}
