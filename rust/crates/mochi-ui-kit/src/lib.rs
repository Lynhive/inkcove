//! 纯数据自绘界面指令集与原生扩展插槽协议。
//!
//! 原生扩展生成 [`SurfaceDrawList`]、响应 [`SurfaceEvent`]，由宿主通过 Direct2D 回放绘制指令。第三方轻量插件使用声明式 JSON 视图。

pub mod abi;

use serde::{Deserialize, Serialize};

/// 表面矩形（DIP 逻辑像素）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl SurfaceRect {
    pub const ZERO: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn from_size(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + width.max(0.0),
            bottom: y + height.max(0.0),
        }
    }

    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn is_empty(self) -> bool {
        !(self.right > self.left && self.bottom > self.top)
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn inset_xy(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: (self.right - dx).max(self.left + dx),
            bottom: (self.bottom - dy).max(self.top + dy),
        }
    }

    pub fn intersect(self, other: Self) -> Self {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);
        if right > left && bottom > top {
            Self {
                left,
                top,
                right,
                bottom,
            }
        } else {
            Self::ZERO
        }
    }
}

/// 宿主当前主题色板快照（0xRRGGBB）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfacePalette {
    pub dark: bool,
    pub background: u32,
    pub foreground: u32,
    pub muted: u32,
    pub surface: u32,
    pub surface_elevated: u32,
    pub surface_muted: u32,
    pub border: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_foreground: u32,
    pub danger: u32,
    pub warning: u32,
}

impl Default for SurfacePalette {
    fn default() -> Self {
        Self {
            dark: false,
            background: 0xFFFFFF,
            foreground: 0x18181B,
            muted: 0x71717A,
            surface: 0xFAFAFA,
            surface_elevated: 0xFFFFFF,
            surface_muted: 0xF4F4F5,
            border: 0xE4E4E7,
            accent: 0x2563EB,
            accent_hover: 0x1D4ED8,
            accent_foreground: 0xFFFFFF,
            danger: 0xDC2626,
            warning: 0xD97706,
        }
    }
}

/// 文本水平对齐方式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceAlign {
    #[default]
    Leading,
    Center,
    Trailing,
}

/// 语义字号与字重档位，由宿主映射到 DirectWrite 文本格式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceTextStyle {
    Tiny,
    Small,
    Caption,
    #[default]
    Body,
    Label,
    Body16,
    Title,
    Large,
    Display,
    Metric,
    Mono,
    Clock,
    Heading1,
    Heading2,
    Heading3,
}

impl SurfaceTextStyle {
    pub fn to_code(self) -> u8 {
        match self {
            Self::Tiny => 0,
            Self::Small => 1,
            Self::Caption => 2,
            Self::Body => 3,
            Self::Label => 4,
            Self::Body16 => 5,
            Self::Title => 6,
            Self::Large => 7,
            Self::Display => 8,
            Self::Metric => 9,
            Self::Mono => 10,
            Self::Clock => 11,
            Self::Heading1 => 12,
            Self::Heading2 => 13,
            Self::Heading3 => 14,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Tiny,
            1 => Self::Small,
            2 => Self::Caption,
            4 => Self::Label,
            5 => Self::Body16,
            6 => Self::Title,
            7 => Self::Large,
            8 => Self::Display,
            9 => Self::Metric,
            10 => Self::Mono,
            11 => Self::Clock,
            12 => Self::Heading1,
            13 => Self::Heading2,
            14 => Self::Heading3,
            _ => Self::Body,
        }
    }
}

/// 鼠标指针形态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceCursor {
    #[default]
    Arrow,
    Hand,
    IBeam,
    SizeHorizontal,
    SizeVertical,
    Crosshair,
}

/// 单条原生自绘指令。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SurfaceDrawCmd {
    Rect {
        rect: SurfaceRect,
        color: u32,
    },
    RectAlpha {
        rect: SurfaceRect,
        color: u32,
        alpha: f32,
    },
    RoundedRect {
        rect: SurfaceRect,
        radius: f32,
        color: u32,
    },
    RoundedRectAlpha {
        rect: SurfaceRect,
        radius: f32,
        color: u32,
        alpha: f32,
    },
    RoundedBorder {
        rect: SurfaceRect,
        radius: f32,
        color: u32,
    },
    Line {
        from: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    },
    PatternedLine {
        rect: SurfaceRect,
        color: u32,
        alpha: f32,
        dash: f32,
        gap: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Circle {
        center: (f32, f32),
        radius: f32,
        color: u32,
    },
    CubicBezier {
        from: (f32, f32),
        control1: (f32, f32),
        control2: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    },
    Text {
        rect: SurfaceRect,
        text: String,
        style: SurfaceTextStyle,
        color: u32,
        align: SurfaceAlign,
    },
    Icon {
        rect: SurfaceRect,
        name: String,
        size: f32,
        color: u32,
    },
    Caret {
        rect: SurfaceRect,
        color: u32,
    },
    PushClip {
        rect: SurfaceRect,
    },
    PopClip,
    BeginOpacity {
        rect: SurfaceRect,
        opacity: f32,
    },
    EndOpacity,
}

/// 自绘指令录制器，供插件在 `paint` 中以零 D2D 依赖构建画面。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceDrawList {
    pub commands: Vec<SurfaceDrawCmd>,
}

impl SurfaceDrawList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rect(&mut self, rect: SurfaceRect, color: u32) {
        if !rect.is_empty() {
            self.commands.push(SurfaceDrawCmd::Rect { rect, color });
        }
    }

    pub fn rect_alpha(&mut self, rect: SurfaceRect, color: u32, alpha: f32) {
        if !rect.is_empty() && alpha > 0.0 {
            self.commands.push(SurfaceDrawCmd::RectAlpha {
                rect,
                color,
                alpha: alpha.clamp(0.0, 1.0),
            });
        }
    }

    pub fn rounded_rect(&mut self, rect: SurfaceRect, radius: f32, color: u32) {
        if !rect.is_empty() {
            self.commands.push(SurfaceDrawCmd::RoundedRect {
                rect,
                radius: radius.max(0.0),
                color,
            });
        }
    }

    pub fn rounded_rect_alpha(&mut self, rect: SurfaceRect, radius: f32, color: u32, alpha: f32) {
        if !rect.is_empty() && alpha > 0.0 {
            self.commands.push(SurfaceDrawCmd::RoundedRectAlpha {
                rect,
                radius: radius.max(0.0),
                color,
                alpha: alpha.clamp(0.0, 1.0),
            });
        }
    }

    pub fn rounded_border(&mut self, rect: SurfaceRect, radius: f32, color: u32) {
        if !rect.is_empty() {
            self.commands.push(SurfaceDrawCmd::RoundedBorder {
                rect,
                radius: radius.max(0.0),
                color,
            });
        }
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), color: u32, width: f32) {
        if width > 0.0 {
            self.commands.push(SurfaceDrawCmd::Line {
                from,
                to,
                color,
                width,
            });
        }
    }

    pub fn cubic_bezier(
        &mut self,
        from: (f32, f32),
        control1: (f32, f32),
        control2: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    ) {
        if width > 0.0 {
            self.commands.push(SurfaceDrawCmd::CubicBezier {
                from,
                control1,
                control2,
                to,
                color,
                width,
            });
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32) {
        if radius > 0.0 {
            self.commands.push(SurfaceDrawCmd::Circle {
                center: (cx, cy),
                radius,
                color,
            });
        }
    }

    pub fn text(
        &mut self,
        rect: SurfaceRect,
        text: impl Into<String>,
        style: SurfaceTextStyle,
        color: u32,
    ) {
        self.text_aligned(rect, text, style, color, SurfaceAlign::Leading);
    }

    pub fn text_aligned(
        &mut self,
        rect: SurfaceRect,
        text: impl Into<String>,
        style: SurfaceTextStyle,
        color: u32,
        align: SurfaceAlign,
    ) {
        let text = text.into();
        if !rect.is_empty() && !text.is_empty() {
            self.commands.push(SurfaceDrawCmd::Text {
                rect,
                text,
                style,
                color,
                align,
            });
        }
    }

    pub fn icon(&mut self, rect: SurfaceRect, name: impl Into<String>, size: f32, color: u32) {
        let name = name.into();
        if !rect.is_empty() && !name.is_empty() {
            self.commands.push(SurfaceDrawCmd::Icon {
                rect,
                name,
                size,
                color,
            });
        }
    }

    pub fn caret(&mut self, rect: SurfaceRect, color: u32) {
        if !rect.is_empty() {
            self.commands.push(SurfaceDrawCmd::Caret { rect, color });
        }
    }

    pub fn push_clip(&mut self, rect: SurfaceRect) {
        self.commands.push(SurfaceDrawCmd::PushClip { rect });
    }

    pub fn pop_clip(&mut self) {
        self.commands.push(SurfaceDrawCmd::PopClip);
    }
}

/// 原生自绘扩展可挂载的宿主插槽类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfaceSlotKind {
    /// 左侧导航栏入口 + 独立主区全屏画布。
    NavigationPage,
    /// 右侧边栏专属自绘面板。
    RightPanel,
    /// 首页仪表盘内嵌卡片位。
    HomeCard,
    /// 文档编辑器顶部或行间扩展层。
    EditorOverlay,
}

/// 插槽声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceSlotSpec {
    pub slot_id: String,
    pub kind: SurfaceSlotKind,
    pub title: String,
    pub icon: String,
}

/// 原生扩展元信息清单。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSurfaceManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub slots: Vec<SurfaceSlotSpec>,
}

/// 每次绘制请求传入的帧环境。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfacePaintRequest {
    pub viewport: SurfaceRect,
    pub palette: SurfacePalette,
    pub focused: bool,
    pub now_ms: i64,
}

/// 插件单帧绘制输出。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceFrameOutput {
    pub draw: SurfaceDrawList,
    pub cursor: SurfaceCursor,
    pub ime_rect: Option<SurfaceRect>,
    pub content_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SurfacePointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// 转发给自绘表面的交互事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SurfaceEvent {
    PointerDown {
        x: f32,
        y: f32,
        button: SurfacePointerButton,
        modifiers: SurfaceModifiers,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: SurfacePointerButton,
        modifiers: SurfaceModifiers,
    },
    PointerMove {
        x: f32,
        y: f32,
        modifiers: SurfaceModifiers,
    },
    PointerLeave,
    PointerWheel {
        x: f32,
        y: f32,
        delta_y: f32,
        modifiers: SurfaceModifiers,
    },
    CharInput {
        ch: char,
    },
    KeyDown {
        vk: u16,
        modifiers: SurfaceModifiers,
    },
    ImeComposition {
        preedit: String,
    },
    ImeCommit {
        text: String,
    },
    WorkspaceChanged {
        root: Option<String>,
    },
}

/// 插件请求宿主执行的动作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SurfaceHostAction {
    RequestRedraw,
    FocusSurface,
    BlurSurface,
    SetCursor { cursor: SurfaceCursor },
    SetImeRect { rect: SurfaceRect },
    OpenWorkspacePath { path: String },
    OpenExternalUrl { url: String },
    Notify { message: String },
    ExecuteCommand { id: String },
}
