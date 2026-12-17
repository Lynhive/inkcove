//! 互动页面：在标签页内运行 AI 生成的轻量 HTML 演示。
//!
//! 页面需在 `<head>` 中声明 `<meta name="mochi-interactive">`；未声明的 HTML 仍交给系统浏览器。
//! 脚本运行在 QuickJS 中，DOM、Canvas 2D 与计时器由 `prelude.js` 提供；元素按墨池主题原生排版，
//! 画布内容以矢量指令回放。运行时在第一次绘制时创建，关闭标签即释放。
use crate::ui::interaction::ScrollState;
mod layout;
mod page;
mod paint;
mod runtime;
mod scene;
#[cfg(test)]
mod tests;
mod validate;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde::Deserialize;

pub use layout::Control;
use layout::{Item, PageLayout};
use page::PageNode;
pub use runtime::{ConsoleLine, Halt, Level};
use runtime::{HostFns, Runtime};
pub use scene::{Baseline, Cap, Join, LinearGradient, Op, Paint, Scene, Shadow, TextAlign};
pub use validate::Issue;

use super::draw::{DrawList, TextStyle};
use super::layout::Rect;
use super::theme::Palette;

/// 声明互动页面的 `<meta name>`。
pub const MARKER: &str = "mochi-interactive";
const TOOLBAR_H: f32 = 8.0 + 32.0 + 8.0 + 1.0;
const PAD_X: f32 = 24.0;
const PAD_TOP: f32 = 20.0;
const PAD_BOTTOM: f32 = 32.0;
const EMBED_PAD_X: f32 = 16.0;
const EMBED_PAD_TOP: f32 = 12.0;
const EMBED_PAD_BOTTOM: f32 = 12.0;
const WHEEL_STEP: f32 = 90.0;
const ERROR_LIMIT: usize = 20;
/// Bound parsing and script extraction before creating a QuickJS runtime.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    static EMBED_HEIGHT_CACHE: RefCell<HashMap<(u64, u32), f32>> = RefCell::new(HashMap::new());
}

fn hash_source(source: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in source.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn dynamic_slot_reserve(root: &PageNode) -> f32 {
    fn has_attr_identity(node: &PageNode) -> bool {
        if node.attr("id").is_some() || node.attr("class").is_some() {
            return true;
        }
        node.c.iter().any(has_attr_identity)
    }
    fn has_form_or_canvas(node: &PageNode) -> bool {
        if matches!(
            node.tag(),
            "canvas" | "button" | "input" | "select" | "progress" | "meter" | "hr"
        ) {
            return true;
        }
        node.c
            .iter()
            .filter(|c| !c.hidden())
            .any(has_form_or_canvas)
    }
    fn walk(node: &PageNode, out: &mut f32) {
        if node.hidden() {
            return;
        }
        let tag = node.tag();
        if !tag.is_empty() && layout::is_block(tag) {
            let has_block_child = node
                .c
                .iter()
                .any(|c| !c.hidden() && !c.tag().is_empty() && layout::is_block(c.tag()));
            if !has_block_child
                && node.text_content().is_empty()
                && !has_form_or_canvas(node)
                && has_attr_identity(node)
            {
                *out += if matches!(tag, "ol" | "ul" | "tbody") {
                    84.0
                } else {
                    30.0
                };
                return;
            }
        }
        for c in &node.c {
            walk(c, out);
        }
    }
    let mut reserve = 0.0;
    walk(root, &mut reserve);
    reserve.min(120.0)
}

/// 计算内嵌在文档或对话回复中的 `mochi-interactive` 卡片高度：
/// - 含弹性 `<canvas>`（如 `flex: 1` 或无固定 `height` 属性）时，按 `meta` 高度与最小所需高度铺满；
/// - 固定高度 `<canvas>` 或纯 DOM 组件时，按实际内容高度收敛，消除底部多余留白。
pub fn measure_embed_height(source: &str, card_width: f32) -> f32 {
    if source.len() > MAX_SOURCE_BYTES {
        return mochi_core::ai::rich_response::EMBED_MIN_HEIGHT;
    }
    let meta_h = mochi_core::ai::rich_response::embed_height(source);
    if !mochi_core::ai::rich_response::embed_complete(source) {
        return meta_h;
    }
    let width_key = card_width.max(120.0).round() as u32;
    let cache_key = (hash_source(source), width_key);
    if let Some(cached) = EMBED_HEIGHT_CACHE.with(|c| c.borrow().get(&cache_key).copied()) {
        return cached;
    }
    let parsed = page::parse(source);
    let inner_w = (card_width - EMBED_PAD_X * 2.0).clamp(1.0, layout::MAX_WIDTH);
    let lay = layout::layout_in_viewport(
        &parsed.body,
        inner_w,
        None,
        &parsed.canvas_sizing,
        &parsed.flex_gap_containers,
    );
    let reserve = dynamic_slot_reserve(&parsed.body);
    let has_flex_canvas = parsed
        .canvas_sizing
        .values()
        .any(page::CanvasSizing::wants_flex_height);
    let needed = lay.height + reserve + EMBED_PAD_TOP + EMBED_PAD_BOTTOM;
    let height = if has_flex_canvas || parsed.canvas_sizing.is_empty() {
        meta_h.max(needed).clamp(
            mochi_core::ai::rich_response::EMBED_MIN_HEIGHT,
            mochi_core::ai::rich_response::EMBED_MAX_HEIGHT,
        )
    } else {
        (needed + 6.0).clamp(
            mochi_core::ai::rich_response::EMBED_MIN_HEIGHT,
            mochi_core::ai::rich_response::EMBED_MAX_HEIGHT,
        )
    };
    EMBED_HEIGHT_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= 256 {
            map.clear();
        }
        map.insert(cache_key, height);
    });
    height
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Rerun,
    OpenExternal,
    Issues,
    Element(u32, Control),
}

/// 文件头部是否声明了互动页面标记。只读取前 64 KiB。
pub fn is_interactive_file(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::with_capacity(16 * 1024);
    if file.take(64 * 1024).read_to_end(&mut head).is_err() {
        return false;
    }
    is_interactive_source(&String::from_utf8_lossy(&head))
}

pub fn is_interactive_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<meta") {
        let tag = &rest[start..];
        let end = tag.find('>').unwrap_or(tag.len());
        if tag[..end].contains(MARKER) {
            return true;
        }
        rest = &tag[end.min(tag.len())..];
    }
    false
}

fn measure(text: &str, size: f32, bold: bool) -> f32 {
    let base = TextStyle::Body;
    let width = super::text::measure(text, base) * size / base.font_size().max(1.0);
    if bold {
        width * 1.06
    } else {
        width
    }
}

#[derive(Deserialize)]
struct FrameJson {
    dom: Option<PageNode>,
    canvas: Option<Vec<(u32, u8, Vec<serde_json::Value>, (f32, f32))>>,
    title: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    area: Rect,
    body: Rect,
    left: f32,
    width: f32,
}

#[derive(Debug, Clone, Copy)]
struct Capture {
    id: u32,
    control: Control,
    rect: Rect,
    last: (f32, f32),
}

struct Inner {
    path: PathBuf,
    /// 内嵌在 AI 回复里：没有工具栏，四周留出卡片边距。
    embedded: bool,
    title: String,
    page: page::Page,
    started: bool,
    runtime: Option<Runtime>,
    dom: PageNode,
    dom_rev: u64,
    scenes: HashMap<u32, Arc<Scene>>,
    issues: Vec<Issue>,
    errors: Vec<String>,
    logs: Vec<ConsoleLine>,
    show_issues: bool,
    layout: Rc<PageLayout>,
    layout_key: Option<(u64, u32, u32)>,
    geometry_rev: u64,
    geometry_key: Option<(u32, u32, u64)>,
    frame: Frame,
    scroll: f32,
    capture: Option<Capture>,
    hover_canvas: Option<u32>,
    pressed: Option<u32>,
}

/// 一个打开着的互动页面。克隆共享同一个运行时。
#[derive(Clone)]
pub struct State {
    inner: Rc<RefCell<Inner>>,
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.inner.borrow();
        f.debug_struct("interactive::State")
            .field("path", &inner.path)
            .field("started", &inner.started)
            .finish()
    }
}

impl State {
    pub fn load(path: &Path) -> State {
        let source = std::fs::File::open(path).and_then(|file| {
            let mut bytes = Vec::new();
            file.take((MAX_SOURCE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > MAX_SOURCE_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Interactive HTML exceeds the 4 MiB limit",
                ));
            }
            String::from_utf8(bytes)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        });
        match source {
            Ok(source) => State::from_source(path, &source),
            Err(error) => {
                let state = State::from_source(path, "");
                state.inner.borrow_mut().errors.push(error.to_string());
                state
            }
        }
    }

    pub fn from_source(path: &Path, source: &str) -> State {
        let oversized = source.len() > MAX_SOURCE_BYTES;
        let source = if oversized { "" } else { source };
        let page = page::parse(source);
        let issues = validate::check(&page);
        let title = page.title.clone();
        let dom = page.body.clone();
        State {
            inner: Rc::new(RefCell::new(Inner {
                path: path.to_path_buf(),
                embedded: false,
                title,
                page,
                started: false,
                runtime: None,
                dom,
                dom_rev: 0,
                scenes: HashMap::new(),
                issues,
                errors: if oversized {
                    vec!["Interactive HTML exceeds the 4 MiB limit".into()]
                } else {
                    Vec::new()
                },
                logs: Vec::new(),
                show_issues: false,
                layout: Rc::new(PageLayout::default()),
                layout_key: None,
                geometry_rev: 0,
                geometry_key: None,
                frame: Frame::default(),
                scroll: 0.0,
                capture: None,
                hover_canvas: None,
                pressed: None,
            })),
        }
    }

    /// AI 回复中的内嵌页面。运行时在第一次绘制时才创建。
    pub fn embedded(name: &str, source: &str) -> State {
        let state = State::from_source(Path::new(name), source);
        state.inner.borrow_mut().embedded = true;
        state
    }

    /// 最近一次排版使用的页面区域；还没有绘制过时为空。
    pub fn last_area(&self) -> Option<Rect> {
        let area = self.inner.borrow().frame.area;
        (area.width() > 0.0 && area.height() > 0.0).then_some(area)
    }

    /// 页面内容比可见区域高，滚轮应交给页面。
    pub fn scrollable(&self) -> bool {
        let inner = self.inner.borrow();
        inner.content_height() > inner.frame.body.height() + 0.5
    }

    /// 重新读取文件并从头运行。
    pub fn reload(&self) {
        let path = self.inner.borrow().path.clone();
        let fresh = State::load(&path);
        let fresh = Rc::try_unwrap(fresh.inner).ok().map(RefCell::into_inner);
        if let Some(fresh) = fresh {
            *self.inner.borrow_mut() = fresh;
        }
    }

    pub fn path(&self) -> PathBuf {
        self.inner.borrow().path.clone()
    }

    pub fn title(&self) -> String {
        self.inner.borrow().title.clone()
    }

    pub fn issues(&self) -> Vec<Issue> {
        self.inner.borrow().issues.clone()
    }

    pub fn errors(&self) -> Vec<String> {
        self.inner.borrow().errors.clone()
    }

    pub fn logs(&self) -> Vec<ConsoleLine> {
        self.inner.borrow().logs.clone()
    }

    pub fn halted(&self) -> Option<Halt> {
        self.inner
            .borrow()
            .runtime
            .as_ref()
            .and_then(Runtime::halted)
    }

    pub fn started(&self) -> bool {
        self.inner.borrow().started
    }

    /// 脚本堆占用（字节）；运行时尚未创建时为 0。
    pub fn script_memory(&self) -> i64 {
        self.inner
            .borrow()
            .runtime
            .as_ref()
            .map_or(0, Runtime::memory_used)
    }

    /// Collect cycles when a page leaves the set of visible tabs.
    pub fn run_gc(&self) {
        if let Some(runtime) = self.inner.borrow_mut().runtime.as_mut() {
            runtime.run_gc();
        }
    }

    pub fn scene(&self, id: u32) -> Option<Arc<Scene>> {
        self.inner.borrow().scenes.get(&id).cloned()
    }

    /// 当前页面节点树（测试与截图验收用）。
    pub fn dom(&self) -> PageNode {
        self.inner.borrow().dom.clone()
    }

    /// 按 `id` 属性查找元素的节点编号。
    pub fn element_by_id(&self, id: &str) -> Option<u32> {
        fn find(n: &PageNode, id: &str) -> Option<u32> {
            if n.attr("id") == Some(id) {
                return Some(n.i);
            }
            n.c.iter().find_map(|c| find(c, id))
        }
        find(&self.inner.borrow().dom, id)
    }

    /// 查看器排版：工具栏与页面中的可点击区域，以及正文区。
    pub fn layout_entries(&self, area: Rect) -> (Vec<(Rect, Hit)>, Rect, f32) {
        let mut inner = self.inner.borrow_mut();
        inner.prepare(area, None);
        let mut entries = if inner.embedded {
            Vec::new()
        } else {
            paint::toolbar_hits(area, inner.issues.len())
        };
        let body = inner.frame.body;
        let (left, top) = inner.origin();
        for (rect, id, control) in &inner.layout.hits {
            let r = Rect::new(
                rect.left + left,
                rect.top + top,
                rect.right + left,
                rect.bottom + top,
            );
            if r.bottom > body.top && r.top < body.bottom {
                entries.push((r.intersect(&body), Hit::Element(*id, *control)));
            }
        }
        if inner.show_issues {
            entries.push((
                paint::issues_panel_rect(area, inner.issues.len()),
                Hit::Issues,
            ));
        }
        (entries, body, inner.content_height())
    }

    /// C-009 #37：当前画面里可见的文字段及屏幕矩形，供独立互动页 ⌘F 定位。
    /// 顺序就是绘制顺序；滚动后只返回与 body 相交的可见段。
    pub fn text_runs(&self, area: Rect) -> Vec<(Rect, String)> {
        let mut inner = self.inner.borrow_mut();
        inner.prepare(area, None);
        let body = inner.frame.body;
        let (ox, oy) = inner.origin();
        let mut out = Vec::new();
        for item in &inner.layout.items {
            let (rect, text) = match item {
                Item::Run { rect, text, .. }
                | Item::Chip { rect, text, .. }
                | Item::Field { rect, text } => (*rect, text.clone()),
                Item::Button { rect, label, .. } => (*rect, label.clone()),
                Item::Select { rect, label, .. } => (*rect, label.clone()),
                Item::Placeholder { rect, label } => (*rect, label.clone()),
                _ => continue,
            };
            let screen = Rect::new(
                rect.left + ox,
                rect.top + oy,
                rect.right + ox,
                rect.bottom + oy,
            )
            .intersect(&body);
            if !screen.is_empty() && !text.is_empty() {
                out.push((screen, text));
            }
        }
        out
    }

    pub fn paint(&self, list: &mut DrawList, area: Rect, hover: Option<Hit>, p: &Palette) {
        let mut inner = self.inner.borrow_mut();
        inner.prepare(area, Some(super::theme::is_dark(p)));
        paint::paint(list, &inner.view(), hover, p);
    }

    /// 执行到期的计时器；页面有变化时返回真。
    pub fn tick(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        let Some(runtime) = inner.runtime.as_mut() else {
            return false;
        };
        if !runtime.task_due() {
            return false;
        }
        runtime.tick();
        inner.apply_frame()
    }

    /// 下一次需要调度的毫秒数。
    pub fn next_delay(&self) -> Option<u32> {
        let mut inner = self.inner.borrow_mut();
        let delay = inner.runtime.as_mut()?.next_delay()?;
        Some((delay.ceil() as u32).clamp(1, 60_000))
    }

    #[cfg(test)]
    pub(crate) fn script_vm_calls(&self) -> (usize, usize, usize) {
        self.inner
            .borrow()
            .runtime
            .as_ref()
            .map_or((0, 0, 0), Runtime::vm_calls)
    }

    pub fn scroll_by(&self, notches: f32) {
        let mut inner = self.inner.borrow_mut();
        let max = ScrollState::new(inner.content_height(), inner.frame.body.height()).max_offset();
        inner.scroll = ScrollState::from_max(max).clamp(inner.scroll - notches * WHEEL_STEP);
    }

    /// 当前页面内的滚动偏移（pt）。C-006：演示里滚轮是否真的滚了互动块。
    pub fn scroll_offset(&self) -> f32 {
        self.inner.borrow().scroll
    }

    /// 按下左键。返回是否需要重绘；`OpenExternal` 由调用方处理。
    pub fn press(&self, hit: Hit, x: f32, y: f32) -> bool {
        match hit {
            Hit::Rerun => {
                self.reload();
                true
            }
            Hit::Issues => {
                let mut inner = self.inner.borrow_mut();
                inner.show_issues = !inner.show_issues;
                true
            }
            Hit::OpenExternal => false,
            Hit::Element(id, control) => self.inner.borrow_mut().press_element(id, control, x, y),
        }
    }

    /// 拖动中的指针移动（滑块、画布）。
    pub fn drag_to(&self, x: f32, y: f32) -> bool {
        self.inner.borrow_mut().drag_to(x, y)
    }

    /// 松开左键；`at` 缺省时沿用最后一次拖动位置。
    pub fn release(&self, at: Option<(f32, f32)>) -> bool {
        self.inner.borrow_mut().release(at)
    }

    /// 未按键时的指针移动：向画布派发 `mousemove`。
    pub fn hover(&self, x: f32, y: f32) -> bool {
        self.inner.borrow_mut().hover(x, y)
    }

    /// 键盘按下。页面在监听 `keydown` 时返回真，表示按键已被页面使用。
    pub fn key_down(&self, vk: u16, shift: bool) -> bool {
        let Some((key, code)) = key_name(vk, shift) else {
            return false;
        };
        let mut inner = self.inner.borrow_mut();
        let json =
            serde_json::json!({ "type": "keydown", "key": key, "code": code, "shiftKey": shift })
                .to_string();
        let Some(runtime) = inner.runtime.as_mut() else {
            return false;
        };
        let listening = runtime.event(json);
        inner.apply_frame();
        listening
    }

    pub fn has_capture(&self) -> bool {
        self.inner.borrow().capture.is_some()
    }
}

impl Inner {
    fn pad_x(&self) -> f32 {
        if self.embedded {
            EMBED_PAD_X
        } else {
            PAD_X
        }
    }

    fn pad_top(&self) -> f32 {
        if self.embedded {
            EMBED_PAD_TOP
        } else {
            PAD_TOP
        }
    }

    fn pad_bottom(&self) -> f32 {
        if self.embedded {
            EMBED_PAD_BOTTOM
        } else {
            PAD_BOTTOM
        }
    }

    fn origin(&self) -> (f32, f32) {
        (
            self.frame.left,
            self.frame.body.top + self.pad_top() - self.scroll,
        )
    }

    fn content_height(&self) -> f32 {
        self.layout.height + self.pad_top() + self.pad_bottom()
    }

    fn to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let (left, top) = self.origin();
        (x - left, y - top)
    }

    fn view(&self) -> paint::View<'_> {
        paint::View {
            frame_area: self.frame.area,
            body: self.frame.body,
            origin: self.origin(),
            title: if self.title.is_empty() {
                self.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                self.title.clone()
            },
            embedded: self.embedded,
            layout: &self.layout,
            scenes: &self.scenes,
            backgrounds: &self.page.canvas_backgrounds,
            default_background: self.page.page_background,
            issues: &self.issues,
            show_issues: self.show_issues,
            error: self.errors.last().map(String::as_str),
            error_count: self.errors.len(),
            halted: self.runtime.as_ref().and_then(Runtime::halted),
            scroll: self.scroll,
            content_height: self.content_height(),
            pressed: self.pressed,
        }
    }

    fn compute_frame(&mut self, area: Rect) {
        let toolbar = if self.embedded { 0.0 } else { TOOLBAR_H };
        let body = Rect::new(area.left, area.top + toolbar, area.right, area.bottom);
        let width = (body.width() - self.pad_x() * 2.0).clamp(1.0, layout::MAX_WIDTH);
        let left = body.left + (body.width() - width) / 2.0;
        self.frame = Frame {
            area,
            body,
            left,
            width,
        };
    }

    fn relayout(&mut self) {
        let inner_h = (self.frame.body.height() - self.pad_top() - self.pad_bottom()).max(0.0);
        let key = (self.dom_rev, self.frame.width.to_bits(), inner_h.to_bits());
        if self.layout_key != Some(key) {
            let layout = layout::layout_in_viewport(
                &self.dom,
                self.frame.width,
                Some(inner_h),
                &self.page.canvas_sizing,
                &self.page.flex_gap_containers,
            );
            if self.layout.rects != layout.rects {
                self.geometry_rev = self.geometry_rev.wrapping_add(1);
            }
            self.layout = Rc::new(layout);
            self.layout_key = Some(key);
        }
    }

    fn rects_json(&self) -> serde_json::Map<String, serde_json::Value> {
        self.layout
            .rects
            .iter()
            .map(|(id, r)| (id.to_string(), serde_json::json!(r)))
            .collect()
    }

    fn prepare(&mut self, area: Rect, dark: Option<bool>) {
        self.compute_frame(area);
        self.relayout();
        if !self.started {
            let Some(dark) = dark else {
                return;
            };
            self.boot(dark);
        }
        if self.sync_geometry(true) {
            self.apply_frame();
            self.relayout();
            // Resize handlers may change the DOM. Publish the resulting geometry once,
            // without dispatching another resize during the same preparation pass.
            self.sync_geometry(false);
        }
        let max = ScrollState::new(self.content_height(), self.frame.body.height()).max_offset();
        self.scroll = ScrollState::from_max(max).clamp(self.scroll);
    }

    fn boot(&mut self, dark: bool) {
        self.started = true;
        let host = HostFns {
            measure,
            parse_html: page::fragment_json,
        };
        let mut runtime = match Runtime::new(host) {
            Ok(runtime) => runtime,
            Err(error) => {
                self.errors.push(error);
                return;
            }
        };
        let init = serde_json::json!({
            "body": self.page.body,
            "title": self.page.title,
            "hiddenClasses": self.page.hidden_classes,
            "dark": dark,
            "viewport": [self.frame.width, self.frame.body.height()],
            "rects": self.rects_json(),
        })
        .to_string();
        let scripts: Vec<String> = self
            .page
            .scripts
            .iter()
            .filter(|s| s.src.is_none())
            .map(|s| s.code.clone())
            .collect();
        runtime.boot(&init, &scripts);
        self.runtime = Some(runtime);
        self.geometry_key = Some(self.geometry_key());
        self.apply_frame();
        self.relayout();
    }

    fn geometry_key(&self) -> (u32, u32, u64) {
        (
            self.frame.width.to_bits(),
            self.frame.body.height().to_bits(),
            self.geometry_rev,
        )
    }

    fn sync_geometry(&mut self, notify: bool) -> bool {
        let key = self.geometry_key();
        if self.geometry_key == Some(key) {
            return false;
        }
        let notify = notify && self.geometry_key.is_some();
        self.geometry_key = Some(key);
        let json = serde_json::json!({
            "viewport": [self.frame.width, self.frame.body.height()],
            "rects": self.rects_json(),
            "notify": notify,
        })
        .to_string();
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.resize(json);
        }
        true
    }

    /// 合并脚本端的一帧输出；页面有可见变化时返回真。
    fn apply_frame(&mut self) -> bool {
        let Some(runtime) = self.runtime.as_mut() else {
            return false;
        };
        let mut changed = false;
        if let Some(json) = runtime.frame() {
            match serde_json::from_str::<FrameJson>(&json) {
                Ok(frame) => {
                    if let Some(dom) = frame.dom.filter(|dom| *dom != self.dom) {
                        self.dom = dom;
                        self.dom_rev += 1;
                        changed = true;
                    }
                    for (id, reset, ops, size) in frame.canvas.unwrap_or_default() {
                        let scene = self.scenes.entry(id).or_default();
                        changed |= Scene::submit_shared(scene, reset != 0, &ops, size);
                    }
                    if let Some(title) = frame.title.filter(|title| *title != self.title) {
                        self.title = title;
                        changed = true;
                    }
                }
                Err(error) => {
                    self.errors.push(error.to_string());
                    changed = true;
                }
            }
        }
        for line in runtime.take_console() {
            match line.level {
                Level::Error => {
                    self.errors.push(line.text.clone());
                    changed = true;
                }
                Level::Warn | Level::Log => {}
            }
            if self.logs.len() >= 100 {
                self.logs.remove(0);
            }
            self.logs.push(line);
        }
        if self.errors.len() > ERROR_LIMIT {
            let excess = self.errors.len() - ERROR_LIMIT;
            self.errors.drain(..excess);
        }
        if changed {
            let live = canvas_ids(&self.dom);
            self.scenes.retain(|id, _| live.contains(id));
        }
        changed
    }

    fn node(&self, id: u32) -> Option<&PageNode> {
        fn find(n: &PageNode, id: u32) -> Option<&PageNode> {
            if n.i == id && n.t.is_some() {
                return Some(n);
            }
            n.c.iter().find_map(|c| find(c, id))
        }
        find(&self.dom, id)
    }

    fn hit_rect(&self, id: u32) -> Option<Rect> {
        self.layout
            .hits
            .iter()
            .find(|(_, hid, _)| *hid == id)
            .map(|(r, _, _)| *r)
    }

    fn send(&mut self, event: serde_json::Value) -> bool {
        let Some(runtime) = self.runtime.as_mut() else {
            return false;
        };
        runtime.event(event.to_string());
        self.apply_frame()
    }

    fn pointer_event(
        &mut self,
        id: u32,
        rect: Rect,
        kind: &str,
        page: (f32, f32),
        last: (f32, f32),
    ) {
        let (cx, cy) = (page.0, page.1 - self.scroll);
        self.send(serde_json::json!({
            "id": id, "type": kind, "x": page.0 - rect.left, "y": page.1 - rect.top,
            "cx": cx, "cy": cy, "mx": page.0 - last.0, "my": page.1 - last.1,
            "button": 0, "buttons": if kind.ends_with("up") || kind == "click" { 0 } else { 1 },
        }));
    }

    fn press_element(&mut self, id: u32, control: Control, x: f32, y: f32) -> bool {
        let page = self.to_page(x, y);
        let Some(rect) = self.hit_rect(id) else {
            return false;
        };
        match control {
            Control::Button => {
                self.pressed = Some(id);
                self.send(serde_json::json!({ "id": id, "type": "click", "button": 0 }));
            }
            Control::Check | Control::Radio => {
                let checked = self.node(id).is_some_and(|n| n.attr("checked").is_some());
                let next = control == Control::Radio || !checked;
                self.send(serde_json::json!({ "id": id, "type": "click", "checked": next }));
                self.send(serde_json::json!({ "id": id, "type": "input" }));
                self.send(serde_json::json!({ "id": id, "type": "change" }));
            }
            Control::Select => {
                let (count, index) = self.node(id).map_or((0, 0), |n| {
                    let count = n
                        .attr("count")
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or(0);
                    let index = n
                        .attr("index")
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or(0);
                    (count, index)
                });
                if count > 0 {
                    let next = (index + 1).rem_euclid(count);
                    self.send(serde_json::json!({ "id": id, "type": "input", "select": next }));
                    self.send(serde_json::json!({ "id": id, "type": "change" }));
                }
            }
            Control::Range => {
                self.capture = Some(Capture {
                    id,
                    control,
                    rect,
                    last: page,
                });
                self.set_range(id, rect, page.0);
            }
            Control::Canvas => {
                self.capture = Some(Capture {
                    id,
                    control,
                    rect,
                    last: page,
                });
                self.pointer_event(id, rect, "pointerdown", page, page);
                self.pointer_event(id, rect, "mousedown", page, page);
            }
        }
        true
    }

    fn set_range(&mut self, id: u32, rect: Rect, page_x: f32) {
        let Some(node) = self.node(id) else {
            return;
        };
        let attr = |name: &str, fallback: f64| {
            node.attr(name)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        };
        let (min, max) = (attr("min", 0.0), attr("max", 100.0));
        let step = node
            .attr("step")
            .filter(|s| s.trim() != "any")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|s| *s > 0.0);
        let fraction = f64::from(
            ((page_x - rect.left - 7.0) / (rect.width() - 14.0).max(1.0)).clamp(0.0, 1.0),
        );
        let mut value = min + fraction * (max - min).max(0.0);
        let step_value = step.unwrap_or(1.0);
        value = min + ((value - min) / step_value).round() * step_value;
        value = value.clamp(min, max.max(min));
        let text = if (value - value.round()).abs() < 1e-9 {
            format!("{}", value.round() as i64)
        } else {
            format!("{}", (value * 1e6).round() / 1e6)
        };
        if node.attr("value") == Some(text.as_str()) {
            return;
        }
        self.send(serde_json::json!({ "id": id, "type": "input", "value": text }));
    }

    fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(capture) = self.capture else {
            return false;
        };
        let page = self.to_page(x, y);
        match capture.control {
            Control::Range => self.set_range(capture.id, capture.rect, page.0),
            Control::Canvas => {
                self.pointer_event(capture.id, capture.rect, "pointermove", page, capture.last);
                self.pointer_event(capture.id, capture.rect, "mousemove", page, capture.last);
            }
            _ => {}
        }
        if let Some(c) = self.capture.as_mut() {
            c.last = page;
        }
        true
    }

    fn release(&mut self, at: Option<(f32, f32)>) -> bool {
        let pressed = self.pressed.take().is_some();
        let Some(capture) = self.capture.take() else {
            return pressed;
        };
        let page = at.map_or(capture.last, |(x, y)| self.to_page(x, y));
        match capture.control {
            Control::Range => {
                self.send(serde_json::json!({ "id": capture.id, "type": "change" }));
            }
            Control::Canvas => {
                self.pointer_event(capture.id, capture.rect, "pointerup", page, capture.last);
                self.pointer_event(capture.id, capture.rect, "mouseup", page, capture.last);
                if capture.rect.contains(page.0, page.1) {
                    self.pointer_event(capture.id, capture.rect, "click", page, capture.last);
                }
            }
            _ => {}
        }
        true
    }

    fn hover(&mut self, x: f32, y: f32) -> bool {
        if self.runtime.is_none() || !self.frame.body.contains(x, y) {
            return self.leave_canvas();
        }
        let page = self.to_page(x, y);
        let over = self
            .layout
            .hits
            .iter()
            .rev()
            .find(|(r, _, c)| *c == Control::Canvas && r.contains(page.0, page.1))
            .map(|(r, id, _)| (*id, *r));
        let Some((id, rect)) = over else {
            return self.leave_canvas();
        };
        let mut changed = false;
        if self.hover_canvas != Some(id) {
            changed |= self.leave_canvas();
            self.hover_canvas = Some(id);
            self.pointer_event(id, rect, "mouseenter", page, page);
        }
        self.pointer_event(id, rect, "pointermove", page, page);
        self.pointer_event(id, rect, "mousemove", page, page);
        changed | true
    }

    fn leave_canvas(&mut self) -> bool {
        let Some(id) = self.hover_canvas.take() else {
            return false;
        };
        self.send(serde_json::json!({ "id": id, "type": "mouseleave" }));
        true
    }
}

fn canvas_ids(node: &PageNode) -> std::collections::HashSet<u32> {
    let mut out = std::collections::HashSet::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.tag() == "canvas" {
            out.insert(n.i);
        }
        stack.extend(n.c.iter());
    }
    out
}

/// Windows 虚拟键到 DOM `key` / `code`。
fn key_name(vk: u16, shift: bool) -> Option<(String, String)> {
    let named = |key: &str, code: &str| Some((key.to_owned(), code.to_owned()));
    match vk {
        0x08 => named("Backspace", "Backspace"),
        0x0D => named("Enter", "Enter"),
        0x1B => named("Escape", "Escape"),
        0x20 => named(" ", "Space"),
        0x21 => named("PageUp", "PageUp"),
        0x22 => named("PageDown", "PageDown"),
        0x23 => named("End", "End"),
        0x24 => named("Home", "Home"),
        0x25 => named("ArrowLeft", "ArrowLeft"),
        0x26 => named("ArrowUp", "ArrowUp"),
        0x27 => named("ArrowRight", "ArrowRight"),
        0x28 => named("ArrowDown", "ArrowDown"),
        0x2E => named("Delete", "Delete"),
        0x30..=0x39 => {
            let digit = char::from(vk as u8);
            Some((digit.to_string(), format!("Digit{digit}")))
        }
        0x41..=0x5A => {
            let upper = char::from(vk as u8);
            let key = if shift {
                upper
            } else {
                upper.to_ascii_lowercase()
            };
            Some((key.to_string(), format!("Key{upper}")))
        }
        0xBB => named(if shift { "+" } else { "=" }, "Equal"),
        0xBD => named(if shift { "_" } else { "-" }, "Minus"),
        _ => None,
    }
}
