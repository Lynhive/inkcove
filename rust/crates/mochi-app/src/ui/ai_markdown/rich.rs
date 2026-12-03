//! AI 回复中的富内容：墨池对象卡片与分页列表、内联图片、互动 HTML 占位卡。
//!
//! 排版仍是 `(源码, 宽度, 开关)` 的纯函数，结果可以缓存；分页页码这类
//! 每条消息的视图状态放在 [`Offsets`] 里，绘制和命中时再按页过滤。
//! 互动 HTML 只在这里排出占位卡，真正的运行时由 `ui::ai_embeds` 按需创建。
use super::*;
use crate::ui::object_link::ObjectLink;
use mochi_core::{
    ai::rich_response::{self, ImageSource, RenderPrefs},
    mochi_url::{self, AppDestination, AppPage, ResourceKind},
};
use std::{collections::HashMap, path::PathBuf};

/// 回复内部控件的链接前缀。这类目标由宿主自己处理，绝不交给 `open_link` 或系统。
pub const UI_PREFIX: &str = "mochi-ai-ui:";
/// 对象列表每页显示的行数。
pub const PAGE_SIZE: usize = 5;
/// 页码存进 [`Offsets`] 时使用的 [`ScrollId::kind`]。
pub(super) const PAGE_KIND: u8 = 200;

const CARD_H: f32 = 56.0;
const CARD_MAX_W: f32 = 520.0;
const ROW_H: f32 = 40.0;
const PAGER_H: f32 = 30.0;
const IMAGE_MAX_W: f32 = 560.0;

/// 回复内部控件触发的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    /// 翻到对象列表的某一页。
    Page { anchor: usize, page: usize },
    /// 运行某个互动演示。
    RunEmbed { anchor: usize },
}

impl UiAction {
    pub fn parse(target: &str) -> Option<Self> {
        let rest = target.strip_prefix(UI_PREFIX)?;
        let mut parts = rest.split('/');
        let action = match (parts.next()?, parts.next(), parts.next()) {
            ("page", Some(anchor), Some(page)) => Self::Page {
                anchor: anchor.parse().ok()?,
                page: page.parse().ok()?,
            },
            ("run", Some(anchor), None) => Self::RunEmbed {
                anchor: anchor.parse().ok()?,
            },
            _ => return None,
        };
        parts.next().is_none().then_some(action)
    }

    pub fn target(self) -> String {
        match self {
            Self::Page { anchor, page } => format!("{UI_PREFIX}page/{anchor}/{page}"),
            Self::RunEmbed { anchor } => format!("{UI_PREFIX}run/{anchor}"),
        }
    }
}

/// 对象列表页码在 [`Offsets`] 中的键。
pub fn page_id(anchor: usize) -> ScrollId {
    ScrollId {
        anchor,
        kind: PAGE_KIND,
    }
}

/// 排版时需要、但不在 Markdown 源码里的上下文。变化时递增 `generation`，
/// 让依赖它的缓存排版失效。
#[derive(Default)]
struct Context {
    root: Option<PathBuf>,
    sizes: HashMap<String, (u32, u32)>,
    generation: u64,
}

thread_local! {static CONTEXT: RefCell<Context> = RefCell::new(Context::default());}

/// 工作区根目录：知识库图片只能从这里读取。
pub fn set_workspace_root(root: Option<PathBuf>) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        if c.root != root {
            c.root = root;
            c.generation += 1;
        }
    });
}

/// 网络图片下载完成后登记尺寸，让占位框换成按原比例显示。
pub fn set_image_size(url: &str, size: (u32, u32)) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        if c.sizes.get(url) != Some(&size) {
            // 只保留最近的尺寸；它们是几十字节的元数据，不是图片本身。
            if c.sizes.len() >= 512 {
                c.sizes.clear();
            }
            c.sizes.insert(url.to_owned(), size);
            c.generation += 1;
        }
    });
}

pub(super) fn generation() -> u64 {
    CONTEXT.with(|c| c.borrow().generation)
}

fn workspace_root() -> Option<PathBuf> {
    CONTEXT.with(|c| c.borrow().root.clone())
}

fn remote_size(url: &str) -> Option<(u32, u32)> {
    CONTEXT.with(|c| c.borrow().sizes.get(url).copied())
}

/// 图片以文字链接显示时的去向：工作区内的图片在墨池中打开，其余保持原地址。
pub(super) fn image_link_target(src: &str) -> String {
    match rich_response::resolve_image_source(src, workspace_root().as_deref()) {
        Some(ImageSource::Local(path)) => mochi_url::build_mochi_resource_url(
            &path,
            ResourceKind::File,
            workspace_root().as_deref(),
        ),
        _ => src.to_owned(),
    }
}

/// 当前的富内容开关。
pub fn prefs() -> RenderPrefs {
    RenderPrefs {
        html: crate::ui::settings_values::boolean(rich_response::HTML_SETTING, true),
        images: crate::ui::settings_values::boolean(rich_response::IMAGES_SETTING, true),
    }
}

/// 一组对象行的分页信息。
#[derive(Debug, Clone)]
pub(super) struct Pager {
    pub(super) anchor: usize,
    pub(super) pages: usize,
}

/// 回复中的一个互动演示。坐标是正文局部坐标。
#[derive(Debug, Clone)]
pub struct Embed {
    pub anchor: usize,
    pub rect: Rect,
    pub title: String,
    pub source: Rc<str>,
    /// 代码块已经完整，可以运行（流式输出时可能还在生成）。
    pub ready: bool,
}

/// 链接的展示信息：卡片和列表行共用。
struct Described {
    icon: Icon,
    label: String,
    detail: String,
}

fn file_icon(path: &str) -> Icon {
    let ext = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mcb" => Icon::TABLE,
        "mcanvas" => Icon::PALETTE,
        "mm" => Icon::NETWORK,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" => Icon::IMAGE,
        "html" | "htm" => Icon::PLAY,
        "md" | "markdown" | "mc" | "txt" => Icon::FILE_TEXT,
        _ => Icon::FILE,
    }
}

fn describe(label: &str, target: &str) -> Option<Described> {
    let link = ObjectLink::parse(target)?;
    let icon = if let Some(destination) = mochi_url::parse_app_destination(target) {
        match destination {
            AppDestination::Agenda { .. } => Icon::CALENDAR_DAYS,
            AppDestination::Page { page, .. } => match page {
                AppPage::Home => Icon::HOME,
                AppPage::Inbox => Icon::INBOX,
                AppPage::Templates => Icon::LAYOUT_GRID,
                AppPage::Schedule => Icon::CALENDAR,
                AppPage::Ai => Icon::SPARKLES,
                AppPage::Recent => Icon::HISTORY,
                AppPage::QuickNote => Icon::BOOK_OPEN,
                AppPage::Graph => Icon::WAYPOINTS,
                AppPage::Settings => Icon::SETTINGS,
                AppPage::Plugins => Icon::PUZZLE,
                AppPage::Marketplace => Icon::BLOCKS,
                AppPage::Automations => Icon::ZAP,
                AppPage::DesktopCards => Icon::MONITOR,
            },
        }
    } else if let Some(resource) = mochi_url::parse_mochi_resource_url(target) {
        match resource.kind {
            ResourceKind::Directory => Icon::FOLDER,
            ResourceKind::Task => Icon::CHECK_SQUARE,
            ResourceKind::Event => Icon::CALENDAR,
            ResourceKind::Project => Icon::FOLDER_KANBAN,
            ResourceKind::AiSession => Icon::MESSAGE_SQUARE,
            ResourceKind::File if resource.table_id.is_some() => Icon::TABLE,
            ResourceKind::File => file_icon(&resource.path),
        }
    } else if mochi_url::parse_mochi_block_url(target).is_some() {
        Icon::PILCROW
    } else {
        Icon::MESSAGE_SQUARE
    };
    let label = label.trim();
    let label = if label.is_empty() || label == target {
        link.label.clone()
    } else {
        label.to_owned()
    };
    let detail = if link.detail.is_empty() {
        link.kind.clone()
    } else {
        format!("{} · {}", link.kind, link.detail)
    };
    Some(Described {
        icon,
        label,
        detail,
    })
}

/// 节点只包含一个墨池对象链接（允许周围有空白）时返回 `(链接文字, 目标)`。
pub(super) fn lone_object_link(node: &Node) -> Option<(String, String)> {
    if !matches!(node.kind, Kind::Paragraph | Kind::Item) {
        return None;
    }
    if node.runs.iter().any(|r| !r.text.trim().is_empty()) {
        return None;
    }
    let mut found = None;
    for child in &node.children {
        match &child.kind {
            Kind::Inline if child.runs.iter().all(|r| r.text.trim().is_empty()) => {}
            Kind::Paragraph if node.children.len() == 1 => return lone_object_link(child),
            Kind::Link(target) if found.is_none() && child.children.is_empty() => {
                let text = child
                    .runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>();
                found = Some((text, target.clone()));
            }
            _ => return None,
        }
    }
    found.filter(|(_, target)| ObjectLink::parse(target).is_some())
}

/// 列表的每一项都只有一个墨池对象链接时，返回这些链接。
pub(super) fn object_entries(list: &Node) -> Option<Vec<(String, String)>> {
    if !matches!(list.kind, Kind::List) || list.children.is_empty() {
        return None;
    }
    list.children
        .iter()
        .map(|item| {
            if !matches!(item.kind, Kind::Item) {
                return None;
            }
            lone_object_link(item)
        })
        .collect()
}

/// 代码块是否是可以内嵌运行的互动页面或原生声明式交互图表。
pub(super) fn is_embed(language: &str, source: &str) -> bool {
    let language = language.trim();
    crate::ui::generative_ui::is_generative_fence(language, source)
        || language.eq_ignore_ascii_case("mochi-interactive")
        || (language.eq_ignore_ascii_case("html")
            && crate::ui::interactive::is_interactive_source(source))
}

fn page_title(source: &str) -> Option<String> {
    let lower = source.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open_end = start + lower[start..].find('>')? + 1;
    let close = open_end + lower[open_end..].find("</title")?;
    let title = source.get(open_end..close)?.trim();
    (!title.is_empty()).then(|| {
        title
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
    })
}

impl Builder {
    fn card_text(
        &mut self,
        rect: Rect,
        described: &Described,
        row: Option<bool>,
        page: Option<(usize, usize)>,
    ) {
        self.layout.items.push(Item::ObjectCard {
            rect,
            icon: described.icon,
            label: described.label.clone(),
            detail: described.detail.clone(),
            row,
            page,
        });
    }

    /// 单独一行的墨池对象链接：一张可点击的卡片。
    pub(super) fn object_card(
        &mut self,
        label: &str,
        target: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let Some(described) = describe(label, target) else {
            return 0.0;
        };
        let rect = Rect::new(x, y, x + width.min(CARD_MAX_W), y + CARD_H);
        self.card_text(rect, &described, None, None);
        self.layout.links.push(LinkTarget {
            scroll: None,
            hit: rect,
            target: target.to_owned(),
            page: None,
        });
        self.layout.tail = (rect.right, rect.top);
        CARD_H
    }

    /// 只由墨池对象链接组成的列表：紧凑的行，超过一页时分页。
    pub(super) fn object_list(
        &mut self,
        node: &Node,
        entries: &[(String, String)],
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let width = width.min(CARD_MAX_W);
        let described = entries
            .iter()
            .filter_map(|(label, target)| Some((describe(label, target)?, target.as_str())))
            .collect::<Vec<_>>();
        let pages = described.len().div_ceil(PAGE_SIZE).max(1);
        let pager = (pages > 1).then(|| {
            self.layout.pagers.push(Pager {
                anchor: node.anchor,
                pages,
            });
            self.layout.pagers.len() - 1
        });
        let rows = described.len().min(PAGE_SIZE);
        let body_h = rows as f32 * ROW_H;
        let frame = Rect::new(x, y, x + width, y + body_h);
        self.layout.items.push(Item::ListFrame(frame));
        for (index, (described, target)) in described.iter().enumerate() {
            let page = pager.map(|pager| (pager, index / PAGE_SIZE));
            let top = y + (index % PAGE_SIZE) as f32 * ROW_H;
            let rect = Rect::new(x, top, x + width, top + ROW_H);
            self.card_text(rect, described, Some(index % PAGE_SIZE != 0), page);
            self.layout.links.push(LinkTarget {
                scroll: None,
                hit: rect,
                target: (*target).to_owned(),
                page,
            });
        }
        let mut height = body_h;
        if let Some(pager) = pager {
            let top = y + body_h + 4.0;
            for page in 0..pages {
                let rect = Rect::new(x, top, x + width, top + PAGER_H);
                self.layout.items.push(Item::Pager {
                    rect,
                    pager,
                    page,
                    pages,
                });
                for (enabled, target_page, button) in [
                    (page > 0, page.saturating_sub(1), pager_button(rect, false)),
                    (page + 1 < pages, page + 1, pager_button(rect, true)),
                ] {
                    if enabled {
                        self.layout.links.push(LinkTarget {
                            scroll: None,
                            hit: button,
                            target: UiAction::Page {
                                anchor: node.anchor,
                                page: target_page,
                            }
                            .target(),
                            page: Some((pager, page)),
                        });
                    }
                }
            }
            height += 4.0 + PAGER_H;
        }
        self.layout.tail = (x + width, y + height);
        height
    }

    /// `![说明](地址)`：按原比例缩放到可用宽度，限制最大高度。
    pub(super) fn picture(&mut self, node: &Node, src: &str, x: f32, y: f32, width: f32) -> f32 {
        self.layout.uses_context = true;
        let alt = node
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<String>()
            .trim()
            .to_owned();
        let max_h = if self.standalone { 480.0 } else { 360.0 };
        let Some(source) = rich_response::resolve_image_source(src, workspace_root().as_deref())
        else {
            let label = mochi_i18n::message(
                "surfaces.markdown.image_unavailable",
                &[("alt", alt.clone())],
            );
            return self.inline(
                &[Run::plain(label)],
                x,
                y,
                width,
                self.style(0),
                Tone::Muted,
            );
        };
        let (draw_src, open_target, size) = match &source {
            ImageSource::Local(path) => {
                let root = workspace_root();
                let open =
                    mochi_url::build_mochi_resource_url(path, ResourceKind::File, root.as_deref());
                (
                    path.to_string_lossy().into_owned(),
                    open,
                    crate::ui::imginfo::dimensions(path),
                )
            }
            ImageSource::Remote(url) => (url.clone(), url.clone(), remote_size(url)),
        };
        let available = width.clamp(1.0, IMAGE_MAX_W);
        let (w, h) = match size.filter(|(w, h)| *w > 0 && *h > 0) {
            Some((iw, ih)) => {
                let (iw, ih) = (iw as f32, ih as f32);
                let mut w = iw.min(available);
                let mut h = w * ih / iw;
                if h > max_h {
                    h = max_h;
                    w = h * iw / ih;
                }
                (w.max(1.0), h.max(1.0))
            }
            // 尺寸未知（网络图片还没下载）：先占一个 16:9 的框，下载后重新排版。
            None => {
                let w = available.min(360.0);
                (w, w * 9.0 / 16.0)
            }
        };
        let rect = Rect::new(x, y, x + w, y + h);
        self.layout.items.push(Item::Picture {
            rect,
            src: draw_src,
            alt: alt.clone(),
        });
        self.layout.links.push(LinkTarget {
            scroll: None,
            hit: rect,
            target: open_target,
            page: None,
        });
        let mut height = h;
        if !alt.is_empty() {
            height += 4.0;
            height += self.inline(
                &[Run::plain(alt)],
                x,
                y + height,
                w.max(available.min(240.0)),
                self.style(6),
                Tone::Muted,
            );
        }
        self.layout.tail = (x + w, y + height);
        height
    }

    /// 互动 HTML 代码块或声明式交互图表：排出卡片矩形，完整后由 `ai_embeds` 自动激活渲染。
    pub(super) fn embed(
        &mut self,
        node: &Node,
        language: &str,
        closed: bool,
        source: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let is_gen = crate::ui::generative_ui::is_generative_fence(language, source);
        let (height, ready, title) = if is_gen {
            let ready = closed && !source.trim().is_empty();
            let height = if ready {
                crate::ui::generative_ui::measure_height(source, width).unwrap_or(108.0)
            } else {
                220.0
            };
            let title = crate::ui::generative_ui::extract_streaming_title(source)
                .unwrap_or_else(|| mochi_i18n::text("surfaces.gen_ui.default_title").to_owned());
            (height, ready, title)
        } else {
            let height = crate::ui::interactive::measure_embed_height(source, width);
            let ready = rich_response::embed_complete(source);
            let title = page_title(source)
                .unwrap_or_else(|| mochi_i18n::text("surfaces.markdown.embed_title").to_owned());
            (height, ready, title)
        };
        let rect = Rect::new(x, y, x + width, y + height);
        let index = self.layout.embeds.len();
        self.layout.embeds.push(Embed {
            anchor: node.anchor,
            rect,
            title,
            source: Rc::from(source),
            ready,
        });
        self.layout
            .items
            .push(Item::EmbedCard { rect, embed: index });
        if ready {
            self.layout.links.push(LinkTarget {
                scroll: None,
                hit: rect,
                target: UiAction::RunEmbed {
                    anchor: node.anchor,
                }
                .target(),
                page: None,
            });
        }
        // 复制源码按钮放在卡片右上角，和代码卡片一致。
        let button_w = text::measure(
            mochi_i18n::text("surfaces.markdown.copy_code"),
            TextStyle::Small,
        ) + 34.0;
        self.layout.actions.push(CopyTarget {
            scroll: None,
            area: rect,
            hit: Rect::from_size(
                (x + width - 8.0 - button_w).max(x),
                y + 8.0,
                button_w.min(width),
                22.0,
            ),
            payload: CopyPayload {
                kind: CopyKind::Code,
                text: source.to_owned(),
                html: None,
            },
        });
        self.layout.tail = (x + width, y + height);
        height
    }
}

/// 分页条上的“上一页 / 下一页”按钮。
pub(super) fn pager_button(bar: Rect, next: bool) -> Rect {
    let size = 26.0;
    let top = bar.top + (bar.height() - size) / 2.0;
    if next {
        Rect::new(bar.right - size, top, bar.right, top + size)
    } else {
        Rect::new(
            bar.right - size * 2.0 - 4.0,
            top,
            bar.right - size - 4.0,
            top + size,
        )
    }
}

impl Layout {
    /// 某个分页列表当前显示的页（从 0 开始）。
    pub(super) fn current_page(&self, pager: usize, offsets: Option<&Offsets>) -> usize {
        let Some(pager) = self.pagers.get(pager) else {
            return 0;
        };
        offsets
            .and_then(|o| o.get(&page_id(pager.anchor)))
            .filter(|v| v.is_finite())
            .map_or(0, |v| v.max(0.0) as usize)
            .min(pager.pages.saturating_sub(1))
    }

    pub(super) fn page_visible(
        &self,
        page: Option<(usize, usize)>,
        offsets: Option<&Offsets>,
    ) -> bool {
        page.is_none_or(|(pager, page)| self.current_page(pager, offsets) == page)
    }

    /// 回复中的互动演示（正文局部坐标）。
    pub fn embeds(&self) -> &SharedVec<Embed> {
        &self.embeds
    }

    pub fn embed(&self, anchor: usize) -> Option<&Embed> {
        self.embeds.iter().find(|e| e.anchor == anchor)
    }

    /// 当前可以点击的回复内部控件（正文局部坐标）。供自动化验收定位按钮。
    pub fn ui_actions(&self, offsets: Option<&Offsets>) -> Vec<(Rect, UiAction)> {
        self.links
            .iter()
            .filter(|link| self.page_visible(link.page, offsets))
            .filter_map(|link| Some((link.hit, UiAction::parse(&link.target)?)))
            .collect()
    }

    /// 分页列表的锚点与页数，用于在视图状态里保留合法页码。
    pub fn page_counts(&self) -> impl Iterator<Item = (ScrollId, usize)> + '_ {
        self.pagers.iter().map(|p| (page_id(p.anchor), p.pages))
    }
}

/// 绘制富内容条目。`moved` 把正文坐标换算成屏幕坐标。
pub(super) fn paint_item(
    layout: &Layout,
    list: &mut DrawList,
    item: &Item,
    moved: &dyn Fn(Rect) -> Rect,
    p: &Palette,
    offsets: Option<&Offsets>,
    embed_active: Option<&dyn Fn(usize) -> bool>,
) {
    match item {
        Item::ListFrame(rect) => {
            let r = moved(*rect);
            list.rounded_rect_alpha(r, theme::RADIUS_CONTROL, p.surface, 0.6);
            list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
        }
        Item::ObjectCard {
            rect,
            icon,
            label,
            detail,
            row,
            page,
        } => {
            if !layout.page_visible(*page, offsets) {
                return;
            }
            let r = moved(*rect);
            if !list.rect_visible(r) {
                return;
            }
            if let Some(separator) = row {
                let icon_box = Rect::new(r.left + 10.0, r.top, r.left + 30.0, r.bottom);
                list.icon_centered(icon_box, *icon, 15.0, p.accent_text());
                let text_left = icon_box.right + 8.0;
                let available = (r.right - 12.0 - text_left).max(0.0);
                let label_w = text::measure(label, TextStyle::Label).min(available * 0.62);
                list.text(
                    Rect::new(text_left, r.top, text_left + label_w, r.bottom),
                    text::ellipsize(label, TextStyle::Label, label_w),
                    TextStyle::Label,
                    p.foreground,
                );
                let detail_left = text_left + label_w + 10.0;
                let detail_w = (r.right - 12.0 - detail_left).max(0.0);
                if detail_w > 24.0 {
                    list.text(
                        Rect::new(detail_left, r.top, r.right - 12.0, r.bottom),
                        text::ellipsize(detail, TextStyle::Caption, detail_w),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                if *separator {
                    list.hline(r.left + 10.0, r.right - 10.0, r.top, p.border);
                }
            } else {
                list.rounded_rect_alpha(r, theme::RADIUS_CONTROL, p.surface, 0.6);
                list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
                let icon_box =
                    Rect::new(r.left + 10.0, r.top + 10.0, r.left + 46.0, r.bottom - 10.0);
                list.rounded_rect_alpha(icon_box, theme::RADIUS_CONTROL, p.accent, 0.12);
                list.icon_centered(icon_box, *icon, 18.0, p.accent_text());
                let text_left = icon_box.right + 12.0;
                let text_right = r.right - 32.0;
                let available = (text_right - text_left).max(0.0);
                list.text(
                    Rect::new(text_left, r.top + 9.0, text_right, r.top + 29.0),
                    text::ellipsize(label, TextStyle::Label, available),
                    TextStyle::Label,
                    p.foreground,
                );
                list.text(
                    Rect::new(text_left, r.top + 29.0, text_right, r.bottom - 7.0),
                    text::ellipsize(detail, TextStyle::Caption, available),
                    TextStyle::Caption,
                    p.muted,
                );
                list.icon_centered(
                    Rect::new(r.right - 28.0, r.top, r.right - 8.0, r.bottom),
                    Icon::CHEVRON_RIGHT,
                    14.0,
                    p.muted,
                );
            }
        }
        Item::Pager {
            rect,
            pager,
            page,
            pages,
        } => {
            if layout.current_page(*pager, offsets) != *page {
                return;
            }
            let r = moved(*rect);
            let label = mochi_i18n::message(
                "surfaces.markdown.page",
                &[
                    ("page", (page + 1).to_string()),
                    ("pages", pages.to_string()),
                ],
            );
            let prev = pager_button(r, false);
            list.text_aligned(
                Rect::new(r.left, r.top, prev.left - 8.0, r.bottom),
                label,
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            for (button, icon, enabled) in [
                (prev, Icon::CHEVRON_LEFT, *page > 0),
                (
                    pager_button(r, true),
                    Icon::CHEVRON_RIGHT,
                    page + 1 < *pages,
                ),
            ] {
                list.rounded_border(button, theme::RADIUS_SMALL, p.border);
                list.icon_centered(
                    button,
                    icon,
                    14.0,
                    if enabled { p.foreground } else { p.border },
                );
            }
        }
        Item::Picture { rect, src, alt } => {
            let r = moved(*rect);
            if list.rect_visible(r) {
                list.rect(r, p.surface_muted);
                list.image_thumbnail(r, src.clone(), alt.clone());
            }
        }
        Item::EmbedCard { rect, embed } => {
            let r = moved(*rect);
            if !list.rect_visible(r) {
                return;
            }
            let Some(embed) = layout.embeds.get(*embed) else {
                return;
            };
            if embed_active.is_some_and(|active| active(embed.anchor)) {
                return;
            }
            list.rounded_rect_alpha(r, theme::RADIUS_CONTROL, p.surface, 0.6);
            list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
            let cx = (r.left + r.right) / 2.0;
            let cy = (r.top + r.bottom) / 2.0;
            let circle = Rect::new(cx - 22.0, cy - 40.0, cx + 22.0, cy + 4.0);
            list.rect_alpha(circle, p.accent, if embed.ready { 0.16 } else { 0.06 });
            list.icon_centered(
                circle,
                if embed.ready {
                    Icon::PLAY
                } else {
                    Icon::LOADER2
                },
                20.0,
                if embed.ready {
                    p.accent_text()
                } else {
                    p.muted
                },
            );
            let width = (r.width() - 32.0).max(0.0);
            list.text_aligned(
                Rect::new(r.left + 16.0, cy + 10.0, r.right - 16.0, cy + 32.0),
                text::ellipsize(&embed.title, TextStyle::Label, width),
                TextStyle::Label,
                p.foreground,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(r.left + 16.0, cy + 32.0, r.right - 16.0, cy + 52.0),
                text::ellipsize(
                    mochi_i18n::text(if embed.ready {
                        "surfaces.markdown.embed_run"
                    } else {
                        "surfaces.markdown.embed_pending"
                    }),
                    TextStyle::Caption,
                    width,
                ),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
        _ => {}
    }
}
