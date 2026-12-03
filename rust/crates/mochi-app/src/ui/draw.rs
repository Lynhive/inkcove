//! 面板只提交 DrawList，不直接访问 D2D。

use super::icons::Icon;
use super::layout::Rect;
use super::text::Emphasis;

/// 文字的字重与字号档位。具体映射到哪个 `IDWriteTextFormat` 由回放层决定，
/// 指令层不直接依赖 DirectWrite。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyle {
    /// AI CSS 字体排版：正文、h1-h4、代码和表格；独立于笔记设置。
    Ai {
        kind: u8,
        standalone: bool,
    },
    Small,
    /// 标题栏、面板标题。
    Title,
    /// 正文、列表行。
    Body,
    /// 状态栏、次要说明。
    Caption,
    /// 链接上下文的 `text-[11px]` 文本样式。
    Tiny,
    /// 14px：文件树行、对话框正文、菜单项。
    Label,
    /// 18px 半粗：对话框标题。
    Large,
    /// 全局搜索输入框的 `text-[15px]`。
    Search,
    /// 番茄钟的 `font-mono text-6xl`（60px 等宽）。
    Clock,
    /// 16px / 24：日程控制台标题这类小标题。
    Body16,
    /// 页面大标题 `text-[28px] font-semibold`（收件箱 / 最近）。
    Display,
    /// 仪表盘里的大号数值（24px 半粗）：只给数字用，标签仍用小档位。
    Metric,
    /// 文档里的一到三级标题。
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Document,
    DocumentTitle,
    DocumentMono,
    Table,
    /// 代码块与行内代码。等宽字族由回放层挑。
    Mono,
}

impl TextStyle {
    /// 全部档位。回放层要为每一档预建格式对象。
    pub const ALL: [TextStyle; 37] = [
        TextStyle::Ai {
            kind: 0,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 1,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 2,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 3,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 4,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 5,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 6,
            standalone: false,
        },
        TextStyle::Ai {
            kind: 0,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 1,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 2,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 3,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 4,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 5,
            standalone: true,
        },
        TextStyle::Ai {
            kind: 6,
            standalone: true,
        },
        TextStyle::Small,
        TextStyle::Title,
        TextStyle::Body,
        TextStyle::Caption,
        TextStyle::Tiny,
        TextStyle::Label,
        TextStyle::Large,
        TextStyle::Search,
        TextStyle::Clock,
        TextStyle::Body16,
        TextStyle::Display,
        TextStyle::Metric,
        TextStyle::Heading1,
        TextStyle::Heading2,
        TextStyle::Heading3,
        TextStyle::Heading4,
        TextStyle::Heading5,
        TextStyle::Heading6,
        TextStyle::Document,
        TextStyle::DocumentMono,
        TextStyle::Table,
        TextStyle::DocumentTitle,
        TextStyle::Mono,
    ];

    /// 字号。与 `src/index.css` 的 `.ProseMirror` 规则对齐。
    pub fn font_size(self) -> f32 {
        match self {
            TextStyle::Ai { kind, standalone } => {
                (if standalone {
                    super::settings_values::number("assistant.standaloneFontSize", 15.0)
                } else {
                    super::settings_values::number("assistant.messageFontSize", 14.0)
                }) * match kind {
                    1 => 1.35,
                    2 => 1.2,
                    3 => 1.08,
                    5 => 0.9,
                    6 => 0.95,
                    _ => 1.0,
                }
            }
            TextStyle::Small => super::settings_values::number("appearance.smallFontSize", 12.0),
            TextStyle::Title => super::settings_values::number(
                "appearance.titleFontSize",
                super::theme::TITLE_FONT_SIZE,
            ),
            TextStyle::Body => super::settings_values::number(
                "appearance.uiFontSize",
                super::theme::BODY_FONT_SIZE,
            ),
            TextStyle::Caption => super::settings_values::number(
                "appearance.captionFontSize",
                super::theme::CAPTION_FONT_SIZE,
            ),
            TextStyle::Tiny => super::settings_values::number("appearance.tinyFontSize", 12.0),
            TextStyle::Label => super::settings_values::number("appearance.labelFontSize", 14.0),
            TextStyle::Large => {
                super::settings_values::number("appearance.dialogTitleFontSize", 16.0)
            }
            TextStyle::Search => super::settings_values::number("appearance.searchFontSize", 14.0),
            TextStyle::Clock => 60.0,
            TextStyle::Body16 => {
                super::settings_values::number("appearance.sectionTitleFontSize", 16.0)
            }
            TextStyle::Display => {
                super::settings_values::number("appearance.pageTitleFontSize", 28.0)
            }
            TextStyle::Metric => super::settings_values::number("appearance.metricFontSize", 24.0),
            TextStyle::Heading1 => super::editor_preferences::current().heading_size[0],
            TextStyle::Heading2 => super::editor_preferences::current().heading_size[1],
            TextStyle::Heading3 => super::editor_preferences::current().heading_size[2],
            TextStyle::Heading4 => super::editor_preferences::current().heading_size[3],
            TextStyle::Heading5 => super::editor_preferences::current().heading_size[4],
            TextStyle::Heading6 => super::editor_preferences::current().heading_size[5],
            TextStyle::Document => super::editor_preferences::current().font_size,
            TextStyle::DocumentTitle => {
                super::settings_values::number("editorLayout.titleFontSize", 36.0)
            }
            TextStyle::DocumentMono => super::editor_preferences::current().code_size,
            TextStyle::Table => super::editor_preferences::current().table_size,
            // editor.css `.ProseMirror pre`：13px / 1.7
            TextStyle::Mono => super::settings_values::number("appearance.monoFontSize", 13.0),
        }
    }

    /// 行高。正文 1.75 倍沿用旧版编辑器样式；
    /// Label 与 Large 分别是 20px / 28px。
    pub fn line_height(self) -> f32 {
        match self {
            TextStyle::Ai { kind: 1..=4, .. } => self.font_size() * 1.25,
            TextStyle::Ai { standalone, .. } => {
                self.font_size()
                    * if standalone {
                        super::settings_values::number("assistant.standaloneLineHeight", 1.75)
                    } else {
                        super::settings_values::number("assistant.lineHeight", 1.6)
                    }
            }
            TextStyle::Heading1 => self.font_size() * 1.3,
            TextStyle::Heading2 => self.font_size() * 1.4,
            TextStyle::Heading3 | TextStyle::Heading4 => self.font_size() * 1.5,
            TextStyle::Heading5 | TextStyle::Heading6 => self.font_size() * 1.6,
            TextStyle::Label => self.font_size() * (20.0 / 14.0),
            TextStyle::Large => self.font_size() * (28.0 / 18.0),
            TextStyle::Search => self.font_size() * (24.0 / 15.0),
            TextStyle::Clock => 60.0,
            TextStyle::Body16 => self.font_size() * 1.5,
            TextStyle::Display => self.font_size() * (36.0 / 28.0),
            TextStyle::Metric => (self.font_size() * 1.25).round(),
            TextStyle::Mono => (self.font_size() * 1.7).round(),
            TextStyle::Document => {
                (self.font_size() * super::editor_preferences::current().line_height).round()
            }
            TextStyle::DocumentTitle => self.font_size() * 1.25,
            TextStyle::DocumentMono => {
                (self.font_size() * super::editor_preferences::current().code_height).round()
            }
            TextStyle::Table => (self.font_size() * (20.0 / 14.0)).round(),
            _ => (self.font_size() * 1.75).round(),
        }
    }

    /// 一个字符大致占几个 em。
    ///
    /// 仅为无图形宿主/超限/成形失败时的估算回退。正常窗口的测量、断行与光标
    /// 使用 measurement 提供的 DirectWrite 字簇；绘制仍按这些视觉行关闭自动换行。
    pub fn advance_em(self, ch: char) -> f32 {
        if matches!(ch as u32,0x200c..=0x200d|0xfe00..=0xfe0f|0x0300..=0x036f|0x1f3fb..=0x1f3ff) {
            return 0.0;
        }
        if is_wide(ch) {
            1.0
        } else if matches!(
            self,
            TextStyle::Mono | TextStyle::DocumentMono | TextStyle::Clock
        ) {
            0.6
        } else {
            0.52
        }
    }
}

/// 全角字符（CJK、假名、全角标点）。宽度按一个 em 算。
pub fn is_wide(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFE10..=0xFE19 | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F000..=0x1FAFF | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD)
}

/// 浮层高度档位，决定投影的深浅与扩散。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// 页面内的卡片：只有一道贴边的细影。
    Card,
    Popover,
    Dialog,
}

/// 与 [`DrawList::hover_fill`] 相同，供以自由函数调用的面板使用。
pub fn hover_fill(list: &mut DrawList, rect: Rect, radius: f32, p: &super::theme::Palette) {
    list.hover_fill(rect, radius, p);
}

/// 文字在矩形内的水平对齐。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Leading,
    Center,
    Trailing,
}

/// 一条绘制指令。
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCmd {
    ScaledText {
        rect: Rect,
        text: String,
        style: TextStyle,
        color: u32,
        align: Align,
        scale: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    /// 单条无分配抗锯齿线段。
    Line {
        from: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    },
    /// 实心几何圆（如星图节点）。
    Circle {
        center: (f32, f32),
        radius: f32,
        color: u32,
    },
    /// 单段连续三次贝塞尔曲线，由原生路径几何描边。
    CubicBezier {
        from: (f32, f32),
        control1: (f32, f32),
        control2: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    },
    BeginOpacity {
        rect: Rect,
        opacity: f32,
    },
    EndOpacity,
    /// 语义光标：几何与 IME 共享；可见性从不影响布局。
    Caret {
        rect: Rect,
        color: u32,
        visible: bool,
    },
    /// 实心矩形。
    Rect {
        rect: Rect,
        color: u32,
    },
    /// 半透明矩形（遮罩层 `bg-black/40`），`alpha` 取值范围为 0..1。
    /// 独立为单独指令类型以使常规不透明矩形保持关闭抗锯齿并复用画刷缓存，同时精简 `Rect` 字段体积。
    RectAlpha {
        rect: Rect,
        color: u32,
        alpha: f32,
    },
    /// 一整条横线；回放时复用画刷画出线段，避免每个点各建一支半透明画刷。
    PatternedLine {
        rect: Rect,
        color: u32,
        alpha: f32,
        dash: f32,
        gap: f32,
    },
    /// 一段完整的原生公式：源码原样保留，布局独立于主题色，
    /// 像素感知 DPI，由渲染后端上传为设备位图。
    Math {
        rect: Rect,
        tex: String,
        font_size: f32,
        color: u32,
        wrap: Option<f32>,
    },
    /// 单行文本。`rect` 为排版框，超出部分由当前裁剪区裁切；
    /// 断行已在 `ui::text` 中预先完成，详见 `TextStyle::advance_em`。
    Text {
        rect: Rect,
        text: String,
        style: TextStyle,
        color: u32,
        align: Align,
        /// 行内粗/斜/码。回放层据此挑不同的 `IDWriteTextFormat`。
        emphasis: Emphasis,
    },
    /// 以指定系统字体族绘制的单行预览文本（字体选择器与设置控件实时字形预览）。
    FontText {
        rect: Rect,
        text: String,
        family: String,
        size: f32,
        color: u32,
        align: Align,
    },
    /// lucide 图标，描边绘制。`rect` 是图标盒，24 单位视图盒等比缩放到盒内居中。
    Icon {
        rect: Rect,
        icon: Icon,
        color: u32,
    },
    /// 圆角矩形（实心）。
    RoundedRect {
        rect: Rect,
        radius: f32,
        color: u32,
    },
    /// Primary action fill, kept opaque when wallpaper makes surfaces translucent.
    SolidButton {
        rect: Rect,
        radius: f32,
        color: u32,
    },
    /// Workspace material. The wallpaper pass adjusts its fill, never its text or content.
    Surface {
        rect: Rect,
        radius: f32,
        color: u32,
    },
    /// Material composited against the window wallpaper, independent of parent surface layers.
    WallpaperSurface {
        rect: Rect,
        radius: f32,
        color: u32,
        alpha: f32,
        src: String,
        image_rect: Rect,
    },
    RoundedRectAlpha {
        rect: Rect,
        radius: f32,
        color: u32,
        alpha: f32,
    },
    /// 圆角矩形描边（1px）。对应 `border` + `rounded`。
    RoundedBorder {
        rect: Rect,
        radius: f32,
        color: u32,
    },
    ShapeBorder {
        rect: Rect,
        ellipse: bool,
        width: f32,
        color: u32,
    },
    /// 品牌标志（章鱼图形）。带渐变与填充，指令层不拆开，回放层整体画。
    Logo {
        rect: Rect,
    },
    /// 位图：`src` 是已解析的本地路径或 URL，回放层按它解码并缓存；
    /// 解不出来就画占位框 + `alt`。`fill` 为假时图片在 `rect` 里按宽度等比缩放、顶部对齐（文档），
    /// 为真时填满 `rect`（查看器已算好尺寸）；`rotation` 是绕矩形中心顺时针旋转的角度（0/90/180/270）。
    Image {
        rect: Rect,
        src: String,
        alt: String,
        rotation: u16,
        fill: bool,
        thumbnail: bool,
    },
    /// 互动页面的画布：场景是画布像素坐标下的矢量指令，回放层缩放到 `rect`。
    /// `backdrop` 是页面样式给画布的底色；`clear` 是局部清除时使用的不透明色。
    Canvas {
        rect: Rect,
        size: (f32, f32),
        scene: std::sync::Arc<super::interactive::Scene>,
        backdrop: Option<(u32, f32)>,
        clear: u32,
    },
    /// 压入裁剪区。回放层对应 `PushAxisAlignedClip`。
    PushClip {
        rect: Rect,
    },
    /// 弹出裁剪区。
    PopClip,
}

/// 一帧的绘制指令。
#[derive(Debug, Default)]
pub struct DrawList {
    cmds: Vec<DrawCmd>,
    /// 裁剪栈。只存矩形，用于 `clip_rect()` 与 [`Self::finish`] 的配对检查。
    clips: Vec<Rect>,
}

impl DrawList {
    pub fn scale_text_since(&mut self, start: usize, scale: f32) {
        for command in self.cmds.iter_mut().skip(start) {
            if let DrawCmd::Text {
                rect,
                text,
                style,
                color,
                align,
                ..
            } = command
            {
                *command = DrawCmd::ScaledText {
                    rect: *rect,
                    text: text.clone(),
                    style: *style,
                    color: *color,
                    align: *align,
                    scale,
                };
            }
        }
    }
    /// 把整个浮层作为一个合成表面淡出，文字包括在内。
    /// 两者成对出现，调用方才不会在提前返回时留下一个没闭合的 D2D 层。
    pub fn fade_since(&mut self, start: usize, rect: Rect, opacity: f32) {
        if start >= self.cmds.len() || opacity >= 1.0 {
            return;
        }
        self.cmds.insert(
            start,
            DrawCmd::BeginOpacity {
                rect,
                opacity: opacity.clamp(0.0, 1.0),
            },
        );
        self.cmds.push(DrawCmd::EndOpacity);
    }
    /// 模态表面即使不含文字输入框，也要接收输入。
    pub fn clear_carets(&mut self) {
        self.cmds
            .retain(|cmd| !matches!(cmd, DrawCmd::Caret { .. }));
    }

    pub fn caret(&mut self, rect: Rect, color: u32) {
        let rect = self.clip_rect().map_or(rect, |clip| rect.intersect(&clip));
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::Caret {
                rect,
                color,
                visible: true,
            });
        }
    }

    /// 最后获得焦点的控件属于最上层绘制的输入表面。
    /// 即便在闪烁周期的隐藏半程，它的几何也要保留。
    pub fn caret_rect(&self) -> Option<Rect> {
        self.cmds.iter().rev().find_map(|cmd| match cmd {
            DrawCmd::Caret { rect, .. } => Some(*rect),
            _ => None,
        })
    }

    pub fn set_caret_visible(&mut self, show: bool) -> bool {
        let mut primary = true;
        let mut changed = false;
        for cmd in self.cmds.iter_mut().rev() {
            if let DrawCmd::Caret { visible, .. } = cmd {
                let next = primary && show;
                changed |= *visible != next;
                *visible = next;
                primary = false;
            }
        }
        changed
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn cmds(&self) -> &[DrawCmd] {
        &self.cmds
    }
    /// 资源准备必须遵循与实际绘制相同的嵌套裁剪。
    /// 索引保持绘制顺序；clip 指令本身绝不被移除。
    pub fn visible_resources(&self, viewport: Rect) -> Vec<usize> {
        let mut clips = vec![viewport];
        let mut visible = Vec::new();
        for (index, cmd) in self.cmds.iter().enumerate() {
            match cmd {
                DrawCmd::PushClip { rect } => clips.push(rect.intersect(clips.last().unwrap())),
                DrawCmd::PopClip if clips.len() > 1 => {
                    clips.pop();
                }
                DrawCmd::PopClip => {}
                DrawCmd::Math { rect, .. } | DrawCmd::WallpaperSurface { rect, .. }
                    if !rect.intersect(clips.last().unwrap()).is_empty() =>
                {
                    visible.push(index);
                }
                DrawCmd::Math { .. } | DrawCmd::WallpaperSurface { .. } => {}
                DrawCmd::Image { rect, rotation, .. } => {
                    let bounds = if *rotation == 0 {
                        *rect
                    } else {
                        let (s, c) = f32::from(*rotation).to_radians().sin_cos();
                        let w = rect.width() * c.abs() + rect.height() * s.abs();
                        let h = rect.width() * s.abs() + rect.height() * c.abs();
                        let cx = (rect.left + rect.right) / 2.0;
                        let cy = (rect.top + rect.bottom) / 2.0;
                        Rect::from_size(cx - w / 2.0, cy - h / 2.0, w, h)
                    };
                    if !bounds.intersect(clips.last().unwrap()).is_empty() {
                        visible.push(index);
                    }
                }
                _ => {}
            }
        }
        visible
    }
    pub fn rect_visible(&self, rect: Rect) -> bool {
        !rect.is_empty()
            && self
                .clip_rect()
                .is_none_or(|clip| !rect.intersect(&clip).is_empty())
    }
    pub(super) fn commands_mut(&mut self) -> &mut Vec<DrawCmd> {
        &mut self.cmds
    }
    pub fn rounded_rect_alpha(&mut self, rect: Rect, radius: f32, color: u32, alpha: f32) {
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::RoundedRectAlpha {
                rect,
                radius,
                color,
                alpha: alpha.clamp(0.0, 1.0),
            });
        }
    }

    pub fn glass_button(
        &mut self,
        rect: Rect,
        radius: f32,
        p: &super::theme::Palette,
        hovered: bool,
    ) {
        // Primary actions share a neutral, high-contrast surface across all themes.
        self.solid_button(rect, radius, p.button_background(hovered));
        self.rounded_border(rect, radius, p.border_strong());
    }

    pub fn solid_button(&mut self, rect: Rect, radius: f32, color: u32) {
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::SolidButton {
                rect,
                radius,
                color,
            });
        }
    }

    pub fn surface(&mut self, rect: Rect, color: u32) {
        self.rounded_surface(rect, 0.0, color);
    }

    pub fn rounded_surface(&mut self, rect: Rect, radius: f32, color: u32) {
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::Surface {
                rect,
                radius,
                color,
            });
        }
    }

    pub fn modal_overlay(&mut self, viewport: Rect, p: &super::theme::Palette) {
        let (color, alpha) = p.overlay();
        self.rect_alpha(viewport, color, alpha);
    }

    /// 浮层投影：近处一层收紧轮廓，远处几层给出高度。只画影子，不画底板。
    pub fn elevation(
        &mut self,
        rect: Rect,
        radius: f32,
        level: Elevation,
        p: &super::theme::Palette,
    ) {
        if rect.is_empty() {
            return;
        }
        let (near, far, spread, drop): (f32, f32, f32, f32) = match level {
            Elevation::Card => (0.035, 0.0, 0.0, 1.0),
            Elevation::Popover => (0.06, 0.05, 6.0, 4.0),
            Elevation::Dialog => (0.08, 0.08, 14.0, 10.0),
        };
        // 暗色底上同样的不透明度几乎看不见，按比例加深。
        let scale = if super::theme::is_dark(p) { 2.6 } else { 1.0 };
        if far > 0.0 {
            // 远影用三层递减近似模糊：指令层没有高斯模糊。
            for step in 1..=3 {
                let t = step as f32 / 3.0;
                let grow = spread * t;
                self.rounded_rect_alpha(
                    Rect::new(
                        rect.left - grow * 0.5,
                        rect.top - grow * 0.25 + drop * t,
                        rect.right + grow * 0.5,
                        rect.bottom + grow * 0.5 + drop * t,
                    ),
                    radius + grow * 0.5,
                    0x000000,
                    (far * scale / 3.0).min(0.3),
                );
            }
        }
        self.rounded_rect_alpha(
            Rect::new(
                rect.left,
                rect.top + 1.0,
                rect.right,
                rect.bottom + drop.min(2.0),
            ),
            radius,
            0x000000,
            (near * scale).min(0.3),
        );
    }

    /// 菜单、下拉、提示等贴近触发点的浮层底板。
    pub fn popover_surface(&mut self, rect: Rect, radius: f32, p: &super::theme::Palette) {
        self.elevation(rect, radius, Elevation::Popover, p);
        self.rounded_rect(rect, radius, p.surface_elevated);
        self.rounded_border(rect, radius, p.border);
    }

    /// 模态对话框底板，统一使用对话框圆角。
    pub fn dialog_surface(&mut self, rect: Rect, p: &super::theme::Palette) {
        let radius = super::theme::RADIUS_DIALOG;
        self.elevation(rect, radius, Elevation::Dialog, p);
        self.rounded_rect(rect, radius, p.surface_elevated);
        self.rounded_border(rect, radius, p.border);
    }

    /// 幽灵按钮、列表行的悬停底色。
    pub fn hover_fill(&mut self, rect: Rect, radius: f32, p: &super::theme::Palette) {
        self.rounded_rect(rect, radius, p.hover_background());
    }

    /// 布尔开关：轨道、滑块和描边在所有设置入口保持一致。
    pub fn toggle_switch(&mut self, rect: Rect, on: bool, p: &super::theme::Palette) {
        if rect.is_empty() {
            return;
        }
        let dark_accent = |t| super::theme::mix(0x000000, p.accent, t);
        let radius = rect.height() / 2.0;
        self.rounded_rect(rect, radius, p.switch_track(on));
        self.rounded_border(
            rect,
            radius,
            if on {
                dark_accent(0.16)
            } else {
                p.border_strong()
            },
        );
        let size = (rect.height() - 8.0).max(0.0);
        let left = if on {
            rect.right - 4.0 - size
        } else {
            rect.left + 4.0
        };
        let thumb = Rect::from_size(left, rect.top + 4.0, size, size);
        let thumb_fill = if on {
            crate::ui::surfaces::on_accent_color(p)
        } else {
            p.switch_thumb()
        };
        self.rounded_rect(thumb, size / 2.0, thumb_fill);
        self.rounded_border(
            thumb,
            size / 2.0,
            if on {
                dark_accent(0.22)
            } else {
                p.border_strong()
            },
        );
    }

    pub fn toggle_switch_enabled(
        &mut self,
        rect: Rect,
        on: bool,
        enabled: bool,
        p: &super::theme::Palette,
    ) {
        let start = self.cmds.len();
        self.toggle_switch(rect, on && enabled, p);
        if !enabled {
            self.fade_since(start, rect, 0.42);
        }
    }

    /// 任务勾选框：未勾选是描边方框，勾选后是强调色实底加对勾。
    pub fn checkbox(&mut self, rect: Rect, checked: bool, p: &super::theme::Palette) {
        let radius = super::theme::RADIUS_SMALL;
        if checked {
            self.rounded_rect(rect, radius, p.accent);
            self.icon_centered(
                rect,
                Icon::CHECK,
                (rect.width() * 0.8).min(12.0),
                p.accent_foreground,
            );
        } else {
            self.rounded_border(rect, radius, p.border_strong());
        }
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
        self.clips.clear();
    }

    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    /// 丢掉 `len` 之后画的命令（重画同一区域前用）。调用方负责裁剪栈已配平。
    pub fn truncate(&mut self, len: usize) {
        self.cmds.truncate(len);
    }

    /// 当前有效裁剪区；没压过就是 `None`（不裁剪）。
    /// 面板内部要按它决定「这一行画不画得下」，滚动列表搬过来时接上。
    #[allow(dead_code)]
    pub fn clip_rect(&self) -> Option<Rect> {
        self.clips.last().copied()
    }

    /// 空矩形直接丢弃，不产生指令。
    ///
    /// 面板折叠或窗口过窄时可能产生空矩形。跳过这些矩形，省去对应的绘制指令。
    pub fn rect(&mut self, rect: Rect, color: u32) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Rect { rect, color });
    }

    pub fn shape_border(&mut self, rect: Rect, ellipse: bool, width: f32, color: u32) {
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::ShapeBorder {
                rect,
                ellipse,
                width,
                color,
            });
        }
    }

    pub fn rect_alpha(&mut self, rect: Rect, color: u32, alpha: f32) {
        if rect.is_empty() || alpha <= 0.0 {
            return;
        }
        self.cmds.push(DrawCmd::RectAlpha {
            rect,
            color,
            alpha: alpha.min(1.0),
        });
    }

    /// 在可透视窗口上，不透明的悬停色或标签填充看起来像一块实心板；
    /// 把 `from` 的填充换成 `color` 的半透明叠加。
    pub fn translucent_fills(&mut self, from: u32, color: u32, alpha: f32) {
        for cmd in &mut self.cmds {
            *cmd = match std::mem::replace(cmd, DrawCmd::EndOpacity) {
                DrawCmd::Rect { rect, color: c } if c == from => {
                    DrawCmd::RectAlpha { rect, color, alpha }
                }
                DrawCmd::RoundedRect {
                    rect,
                    radius,
                    color: c,
                } if c == from => DrawCmd::RoundedRectAlpha {
                    rect,
                    radius,
                    color,
                    alpha,
                },
                other => other,
            };
        }
    }

    /// 磨砂暗色调纹理：由顶部向下渐淡的微弱白色高光及朝底部略深的阴影。
    /// 两者均采用中性色，在壁纸背景上呈现通透的阴影层次感。
    pub fn glass_sheen(&mut self, rect: Rect) {
        const BANDS: usize = 24;
        let glow = rect.height() * 0.4 / BANDS as f32;
        // 底部只留极轻的收边：太深会像卡片底部积了一层灰。
        let shade = rect.height() * 0.22 / BANDS as f32;
        for i in 0..BANDS {
            let t = 1.0 - i as f32 / BANDS as f32;
            let top = rect.top + i as f32 * glow;
            self.rect_alpha(
                Rect::new(rect.left, top, rect.right, top + glow),
                0xffffff,
                0.07 * t * t,
            );
            let bottom = rect.bottom - i as f32 * shade;
            self.rect_alpha(
                Rect::new(rect.left, bottom - shade, rect.right, bottom),
                0x000000,
                0.035 * t * t,
            );
        }
        self.rect_alpha(
            Rect::new(rect.left, rect.top, rect.right, rect.top + 1.0),
            0xffffff,
            0.18,
        );
    }

    /// 1px 分隔线（水平）。
    ///
    /// 使用 `FillRectangle` 绘制，避免 `DrawLine` 在非整数 DPI 缩放下将 1 像素线条抗锯齿成两像素灰边。
    pub fn hline(&mut self, left: f32, right: f32, y: f32, color: u32) {
        self.rect(Rect::new(left, y, right, y + 1.0), color);
    }
    pub fn patterned_line(&mut self, rect: Rect, color: u32, alpha: f32, dash: f32, gap: f32) {
        if rect.is_empty() || !rect.width().is_finite() || !dash.is_finite() || !gap.is_finite() {
            return;
        }
        self.cmds.push(DrawCmd::PatternedLine {
            rect,
            color,
            alpha: alpha.clamp(0.0, 1.0),
            dash: dash.max(1.0),
            gap: gap.max(0.0),
        });
    }
    pub fn polyline(&mut self, points: Vec<(f32, f32)>, color: u32, width: f32) {
        self.cmds.push(DrawCmd::Polyline {
            points,
            color,
            width,
        });
    }

    pub fn line_seg(&mut self, from: (f32, f32), to: (f32, f32), color: u32, width: f32) {
        if width > 0.0 {
            self.cmds.push(DrawCmd::Line {
                from,
                to,
                color,
                width,
            });
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32) {
        if radius > 0.0 && cx.is_finite() && cy.is_finite() && radius.is_finite() {
            self.cmds.push(DrawCmd::Circle {
                center: (cx, cy),
                radius,
                color,
            });
        }
    }

    /// 用原生路径几何描边连续的三次贝塞尔曲线。
    pub fn cubic_bezier(
        &mut self,
        from: (f32, f32),
        control1: (f32, f32),
        control2: (f32, f32),
        to: (f32, f32),
        color: u32,
        width: f32,
    ) {
        self.cmds.push(DrawCmd::CubicBezier {
            from,
            control1,
            control2,
            to,
            color,
            width,
        });
    }

    /// 1px 分隔线（垂直）。
    pub fn vline(&mut self, x: f32, top: f32, bottom: f32, color: u32) {
        self.rect(Rect::new(x, top, x + 1.0, bottom), color);
    }

    /// 沿矩形的某条边画 1px 描边。对应 CSS 的 `border-b` / `border-r` 之类。
    pub fn border_bottom(&mut self, rect: Rect, color: u32) {
        self.hline(rect.left, rect.right, rect.bottom - 1.0, color);
    }

    pub fn border_right(&mut self, rect: Rect, color: u32) {
        self.vline(rect.right - 1.0, rect.top, rect.bottom, color);
    }

    pub fn border_left(&mut self, rect: Rect, color: u32) {
        self.vline(rect.left, rect.top, rect.bottom, color);
    }

    /// 图标。`size` 是图标盒边长（lucide 的 `w-5 h-5` 就是 20），在 `rect` 内居中。
    pub fn icon_centered(&mut self, rect: Rect, icon: Icon, size: f32, color: u32) {
        if rect.is_empty() {
            return;
        }
        let cx = (rect.left + rect.right) / 2.0;
        let cy = (rect.top + rect.bottom) / 2.0;
        let half = size / 2.0;
        self.icon(
            Rect::new(cx - half, cy - half, cx + half, cy + half),
            icon,
            color,
        );
    }

    /// 图标，铺满给定盒子（盒子应当是正方形；不是的话取短边居中）。
    pub fn icon(&mut self, rect: Rect, icon: Icon, color: u32) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Icon { rect, icon, color });
    }

    /// 画一个八帧的小型加载动画，不依赖浏览器动画层。
    /// 帧序号属于绘制列表的一部分，原生定时器可以确定性地推进，
    /// 布局测试也能验证相邻两帧确实不同。
    pub fn spinner(&mut self, rect: Rect, phase: u8, color: u32) {
        if rect.is_empty() {
            return;
        }
        let cx = (rect.left + rect.right) / 2.0;
        let cy = (rect.top + rect.bottom) / 2.0;
        let radius = (rect.width().min(rect.height()) * 0.34).max(1.0);
        let dot = (rect.width().min(rect.height()) * 0.16).clamp(1.5, 3.0);
        let phase = phase as usize % 8;
        for i in 0..8 {
            let angle = std::f32::consts::TAU * i as f32 / 8.0;
            let x = cx + angle.cos() * radius - dot / 2.0;
            let y = cy + angle.sin() * radius - dot / 2.0;
            let distance = (i + 8 - phase) % 8;
            let alpha = 0.20 + (7 - distance) as f32 / 7.0 * 0.80;
            self.rounded_rect_alpha(Rect::from_size(x, y, dot, dot), dot / 2.0, color, alpha);
        }
    }

    pub fn rounded_rect(&mut self, rect: Rect, radius: f32, color: u32) {
        if rect.is_empty() {
            return;
        }
        if radius <= 0.0 {
            self.cmds.push(DrawCmd::Rect { rect, color });
        } else {
            self.cmds.push(DrawCmd::RoundedRect {
                rect,
                radius,
                color,
            });
        }
    }

    pub fn rounded_border(&mut self, rect: Rect, radius: f32, color: u32) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::RoundedBorder {
            rect,
            radius,
            color,
        });
    }

    pub fn image(&mut self, rect: Rect, src: impl Into<String>, alt: impl Into<String>) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Image {
            rect,
            src: src.into(),
            alt: alt.into(),
            rotation: 0,
            fill: false,
            thumbnail: false,
        });
    }

    /// 查看器用：填满 `rect` 并旋转。
    pub fn image_rotated(
        &mut self,
        rect: Rect,
        src: impl Into<String>,
        alt: impl Into<String>,
        rotation: u16,
    ) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Image {
            rect,
            src: src.into(),
            alt: alt.into(),
            rotation: rotation % 360,
            fill: true,
            thumbnail: false,
        });
    }
    pub fn image_thumbnail(&mut self, rect: Rect, src: impl Into<String>, alt: impl Into<String>) {
        if !rect.is_empty() {
            self.cmds.push(DrawCmd::Image {
                rect,
                src: src.into(),
                alt: alt.into(),
                rotation: 0,
                fill: true,
                thumbnail: true,
            });
        }
    }

    pub fn logo(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Logo { rect });
    }

    /// 空文本不生成指令（原因同 `rect()`，保持指令列表确定性）。
    pub fn text(&mut self, rect: Rect, text: impl Into<String>, style: TextStyle, color: u32) {
        self.text_aligned(rect, text, style, color, Align::Leading);
    }

    pub fn math(&mut self, rect: Rect, tex: &str, font_size: f32, color: u32) {
        if !rect.is_empty() && !tex.is_empty() {
            self.cmds.push(DrawCmd::Math {
                rect,
                tex: tex.into(),
                font_size,
                color,
                wrap: None,
            });
        }
    }
    pub fn math_wrapped(&mut self, rect: Rect, tex: &str, font_size: f32, color: u32, width: f32) {
        if !rect.is_empty() && !tex.is_empty() {
            self.cmds.push(DrawCmd::Math {
                rect,
                tex: tex.into(),
                font_size,
                color,
                wrap: Some(width),
            });
        }
    }

    pub fn text_aligned(
        &mut self,
        rect: Rect,
        text: impl Into<String>,
        style: TextStyle,
        color: u32,
        align: Align,
    ) {
        self.text_run(rect, text, style, color, align, Emphasis::None);
    }

    /// 以指定系统字体族绘制单行预览文本。空文本、空字体名或空矩形不产生指令。
    pub fn font_text(
        &mut self,
        rect: Rect,
        text: impl Into<String>,
        family: impl Into<String>,
        size: f32,
        color: u32,
        align: Align,
    ) {
        let text = text.into();
        let family = family.into();
        if text.is_empty() || family.trim().is_empty() || rect.is_empty() || size <= 0.0 {
            return;
        }
        self.cmds.push(DrawCmd::FontText {
            rect,
            text,
            family,
            size,
            color,
            align,
        });
    }

    pub fn text_run(
        &mut self,
        rect: Rect,
        text: impl Into<String>,
        style: TextStyle,
        color: u32,
        align: Align,
        emphasis: Emphasis,
    ) {
        let mut text = text.into();
        if text.is_empty() || rect.is_empty() {
            return;
        }
        if emphasis == Emphasis::Footnote {
            let height = TextStyle::Caption.line_height().min(rect.height());
            self.text_aligned(
                Rect::new(
                    rect.left + 2.0,
                    rect.top,
                    rect.right - 2.0,
                    rect.top + height,
                ),
                text,
                TextStyle::Caption,
                color,
                align,
            );
            return;
        }
        if emphasis.base() == Emphasis::Math {
            let font_size = style.font_size() * super::text::math_scale(style);
            if let Some((width, height)) = super::math_layout::size(&text, font_size) {
                let top = rect.top + (rect.height() - height) / 2.0;
                let foreground = match emphasis {
                    Emphasis::Styled { fg: Some(fg), .. } => fg,
                    _ => color,
                };
                if let Emphasis::Styled { bg: Some(bg), .. } = emphasis {
                    self.rect(rect, bg);
                }
                self.math(
                    Rect::new(rect.left, top, rect.left + width, top + height),
                    &text,
                    font_size,
                    foreground,
                );
                if let Emphasis::Styled { flags, .. } = emphasis {
                    if flags & 4 != 0 {
                        self.hline(rect.left, rect.right, rect.bottom - 4.0, foreground);
                    }
                    if flags & 8 != 0 {
                        self.hline(
                            rect.left,
                            rect.right,
                            (rect.top + rect.bottom) / 2.0,
                            foreground,
                        );
                    }
                }
                return;
            }
            text = super::mathtext::render(&text);
        }
        self.cmds.push(DrawCmd::Text {
            rect,
            text,
            style,
            color,
            align,
            emphasis,
        });
    }

    pub fn canvas(
        &mut self,
        rect: Rect,
        size: (f32, f32),
        scene: std::sync::Arc<super::interactive::Scene>,
        backdrop: Option<(u32, f32)>,
        clear: u32,
    ) {
        if rect.is_empty() {
            return;
        }
        self.cmds.push(DrawCmd::Canvas {
            rect,
            size,
            scene,
            backdrop,
            clear,
        });
    }

    /// 压入裁剪区并与父裁剪区求交，确保嵌套面板的裁剪约束逐层叠加，不被内层覆盖放开。
    pub fn push_clip(&mut self, rect: Rect) {
        let effective = match self.clips.last() {
            Some(parent) => rect.intersect(parent),
            None => rect,
        };
        self.clips.push(effective);
        self.cmds.push(DrawCmd::PushClip { rect: effective });
    }

    pub fn pop_clip(&mut self) {
        if self.clips.pop().is_some() {
            self.cmds.push(DrawCmd::PopClip);
        }
    }

    /// 收尾检查：裁剪栈必须是平的。
    ///
    /// 若压栈后未配对弹出，D2D 不会显式报错但会导致后续绘制被意外裁切且难以定位，
    /// 因此在此处显式校验并返回错误以暴露未闭合的裁剪栈。
    pub fn finish(&self) -> Result<(), UnbalancedClip> {
        if self.clips.is_empty() {
            Ok(())
        } else {
            Err(UnbalancedClip {
                depth: self.clips.len(),
            })
        }
    }
}

/// 裁剪栈没配平。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnbalancedClip {
    pub depth: usize,
}

impl std::fmt::Display for UnbalancedClip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "裁剪栈没配平：还剩 {} 层没弹出", self.depth)
    }
}

#[cfg(test)]
mod tests;
