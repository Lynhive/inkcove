//! AI 回复的富内容契约：模型可以使用哪些格式，以及宿主如何校验图片地址。
//!
//! 桌面端和 Android 共用这里的规则。渲染本身由各端原生实现；这里只决定
//! “允许什么”，让两个平台对同一条回复给出一致的结果。

use std::path::{Component, Path, PathBuf};

/// 用户在 AI 设置中选择的富内容开关。两项互相独立。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderPrefs {
    /// 允许在回复中运行互动 HTML。
    pub html: bool,
    /// 允许在回复中显示图片。
    pub images: bool,
}

impl Default for RenderPrefs {
    fn default() -> Self {
        Self {
            html: true,
            images: true,
        }
    }
}

/// 设置项键名。
pub const HTML_SETTING: &str = "ai.renderHtml";
pub const IMAGES_SETTING: &str = "ai.renderImages";

/// 随应用版本提供，补充旧工作区的互动演示 Skill，不覆盖用户保存的正文。
pub const INLINE_DEMO_GUIDANCE: &str = "# 当前版本的对话内嵌演示与互动图表\n\
- Inkcove AI 原生支持在对话中直接渲染两类互动内容（受「回复中的互动内容」开关控制；关闭时只用文字与表格说明，不输出内嵌演示）：\n\
  1. **原生声明式交互图表与参数模拟器（首选，`mochi-widget` / `mochi-chart`）**：原生 Direct2D 矢量绘制与 60fps 公式联动。当问题涉及**复利/通胀/房贷/投资收益推演、敏感性分析、函数参数探索、多方案数值走势对比、数据趋势或占比分布**时，主动在文字解释旁内嵌一张互动模拟器或图表，无需等用户显式说出“画图”。\n\
  2. **自定义画布动画与算法逐步演示（`html` / `mochi-interactive`）**：当用户想看算法单步执行（DFS、排序、滑动窗口）、物理/几何动画或要求「在对话中显示 HTML」时，输出完整 ```html 代码块（含 `<meta name=\"mochi-interactive\" content=\"height=360\">`、`<title>` 与闭合 `</html>`；`height` 按内容实际高度紧凑设定，不要多留底部空白）。\n\
- **参数模拟器写法（```` ```mochi-widget ````，单对象合法 JSON，禁止尾逗号与注释）**：\n\
  - 字段：`title`、`metrics`（顶部 KPI 栏：`[{\"label\":\"均值投资期末购买力\",\"formula\":\"principal * pow(1 + invest_rate/100, years) / pow(1 + inflation/100, years)\",\"prefix\":\"¥\",\"decimals\":0,\"tone\":\"positive\"}]`，`tone` 可选 `default|positive|warning|danger|accent`）、`chart`（`type`: `area|line|bar|horizontal_bar|donut|pie`；`xLabel`、`yLabel`、`prefix`、`suffix`；动态横轴 `\"xRange\":{\"from\":0,\"to\":\"years\",\"step\":1}` 或静态 `\"x\":[\"现在\",\"5年\",\"10年\"]`；`series`: `[{\"name\":\"均值投资\",\"formula\":\"...\",\"color\":\"#7dd3fc\",\"area\":true}]`，公式可用控件 `id` 与横轴变量 `x`，支持 `+ - * / ^ ? :` 及 `pow/sqrt/abs/min/max/round/ln/log10/exp/sin/cos/pmt/fv/pv`）、`controlsTitle`、`presets`（可选情景胶囊 `[{\"label\":\"高通胀\",\"values\":{\"inflation\":6}}]`）、`controls`（双列胶囊滑块 `[{\"id\":\"principal\",\"label\":\"初始本金\",\"min\":10000,\"max\":500000,\"step\":10000,\"default\":100000,\"prefix\":\"¥\"}]`，或 `\"type\":\"toggle\"` / `\"type\":\"segment\"`）、`footnote`（底部说明）。\n\
- **极简内联图表写法（```` ```mochi-chart ````，无边框融入正文流）**：\n\
  - 仅需展示清晰趋势或对比而无需滑块时使用：`{\"type\":\"line\",\"variant\":\"minimal\",\"suffix\":\"万元\",\"x\":[\"现在\",\"5年\",\"10年\",\"15年\",\"20年\"],\"series\":[{\"name\":\"实际购买力\",\"values\":[100,88.6,78.4,69.4,61.4],\"color\":\"#a78bfa\",\"dots\":true}],\"footnote\":\"仅为数学情景，并非通胀预测。\"}`（饼/环图可用 `\"type\":\"donut\",\"slices\":[{\"label\":\"指数基金\",\"value\":60}]`）。\n\
- 不要只口头答应后输出 ASCII/emoji 图代替互动图表或 HTML。只有用户要求保存、创建文件或修改现有文件时才调用写入工具；一条回复最多内嵌 1 个互动组件，前后配简短结论。";

/// 文档内的演示采用普通围栏持久化，沿用现有范围编辑与备份流程。
pub const DOCUMENT_DEMO_GUIDANCE: &str = "# 文档内的互动图表与 HTML 演示\n\
- .mc 文档同样支持内嵌渲染 `mochi-widget`、`mochi-chart` 与 `mochi-interactive` 围栏块。用户要求「插入文档」「在这里加演示/互动图表」时，先用 current_document_get 或 file_read 读取目标段落及上下文；沿用正文中的变量、数据、术语、示例和主题，一次演示只解释当前段落的一个关键机制。\n\
- 数据趋势与参数联动优先插入 `mochi-widget` / `mochi-chart` JSON 围栏块；算法步进与自由画布动画插入 `mochi-interactive` 完整 HTML 围栏块（包含 `<meta name=\"mochi-interactive\" content=\"height=360\">`、`<title>` 和 `</html>`）。围栏前后留空行，使用当前读取的行范围和 oldText/originalHash，保留原正文。已有演示只更新那个块，不重写整篇文档。\n\
- 演示尽量少废话：标题简短，保留核心图形、必要控件和当前状态；不重复上下文、不加欢迎语或无关装饰，初始画面直接展示文中的例子。\n\
- HTML 引擎图形用 Canvas 2D（含线性渐变），画布写明 `width`/`height` 属性或用 `style=\"width:100%;flex:1\"` 铺满，`<meta>` 中的 `height` 紧凑贴合实际内容高度、不额外多留底部空白，相邻行内标签间保留空格；交互用按钮、滑块、复选框或下拉框；不用外部资源、网络、iframe、svg、img 或复杂多列 CSS 布局。文档中的完整演示进入视口后自动呈现。\n\
- 回复渲染开关只决定聊天展示，不禁止用户明确要求的文档编辑。实际修改仍遵循当前工具权限和审批状态；成功后只简短报告插入位置，pending 时说明待批准，不再重复输出整份源码。";

/// 回复中内嵌的互动 HTML 允许的高度范围（逻辑像素）。
pub const EMBED_MIN_HEIGHT: f32 = 160.0;
pub const EMBED_MAX_HEIGHT: f32 = 720.0;
pub const EMBED_DEFAULT_HEIGHT: f32 = 360.0;

/// 能在回复中显示的图片扩展名：都由系统图像组件解码。不含 SVG。
const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// 校验通过的图片来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// 工作区内存在的图片文件（绝对路径）。
    Local(PathBuf),
    /// `http(s)` 图片，按需下载。
    Remote(String),
}

fn has_image_extension(path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// 把模型写的图片地址解析成可以安全显示的来源。
///
/// - `http://`、`https://` 原样保留（远程地址的扩展名不可靠，不做检查）。
/// - `inkcove://open?path=…`、工作区相对路径、工作区内的绝对路径和 `file://`
///   都解析到工作区内真实存在的图片文件；符号链接解析后仍须在工作区内。
/// - 其他协议（`data:`、`javascript:` 等）、工作区外路径和非图片文件一律拒绝。
pub fn resolve_image_source(src: &str, workspace: Option<&Path>) -> Option<ImageSource> {
    let src = src.trim();
    if src.is_empty() || src.len() > 4096 {
        return None;
    }
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return url::Url::parse(src)
            .ok()
            .filter(|u| u.host_str().is_some_and(|h| !h.is_empty()))
            .map(|_| ImageSource::Remote(src.to_owned()));
    }
    let workspace = workspace?;
    let relative = if let Some(resource) = crate::mochi_url::parse_mochi_resource_url(src) {
        if resource.kind != crate::mochi_url::ResourceKind::File {
            return None;
        }
        resource.path
    } else if lower.starts_with("file:///") {
        crate::mochi_url::form_decode(&src["file:///".len()..])
    } else if lower.contains("://")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
    {
        return None;
    } else {
        crate::mochi_url::form_decode(src)
    };
    if !has_image_extension(&relative) {
        return None;
    }
    let candidate = Path::new(&relative);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        if candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
        {
            return None;
        }
        workspace.join(candidate)
    };
    let root = workspace.canonicalize().ok()?;
    let real = joined.canonicalize().ok()?;
    // 规范化路径只用于边界检查：它在 Windows 上带 `\\?\` 前缀。
    (real.is_file() && crate::paths::path_is_within(&root, &real))
        .then_some(ImageSource::Local(joined))
}

/// 读取互动 HTML 中 `<meta name="mochi-interactive" content="height=360">` 的高度。
pub fn embed_height(source: &str) -> f32 {
    let lower = source.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<meta") {
        let tag = &rest[start..];
        let end = tag.find('>').unwrap_or(tag.len());
        let head = &tag[..end];
        if head.contains("mochi-interactive") {
            if let Some(at) = head.find("height") {
                let digits: String = head[at + "height".len()..]
                    .chars()
                    .skip_while(|c| !c.is_ascii_digit())
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(value) = digits.parse::<f32>() {
                    return value.clamp(EMBED_MIN_HEIGHT, EMBED_MAX_HEIGHT);
                }
            }
            break;
        }
        rest = &tag[end.min(tag.len())..];
    }
    EMBED_DEFAULT_HEIGHT
}

/// 互动 HTML 是否已经完整（流式输出时代码块可能还没写完）。
pub fn embed_complete(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.contains("</html>") || lower.contains("</body>")
}

/// 文档内表格扩展样式与插图契约（与 `mochi_core::table_style` 保持一致）。
pub const DOCUMENT_TABLE_GUIDANCE: &str = "# .mc 文档表格样式与单元格插图\n\
- 表格本体始终使用标准 GFM 管道表格，不破坏分隔行兼容性；额外样式通过紧邻表格上一行的 HTML 注释设定：`<!-- mochi-table v=\"1\" borders=\"<值>\" -->`（亦支持 `<!-- mochi-ext target=\"table\" v=\"1\" borders=\"<值>\" -->`）。\n\
- `borders` 预设：`all`（默认，可省注释）、`three-line`（三线表：上/表头/下）、`horizontal`（仅横线）、`vertical`（仅竖线）、`outer`（仅外框）、`header-only`（仅表头线）、`none`（无框线）；或用逗号自由组合 `top,bottom,left,right,header,inner-h,inner-v`。\n\
- 编辑含扩展注释的表格时，保留已有未知属性与其他 `<!-- mochi-* ... -->` / `<!-- mochi-meta ... -->` 未来扩展注释，确保新旧版本双向兼容。\n\
- 表格单元格支持直接渲染图片（`![说明](./assets/xxx.png)` 或 `<img src=\"...\" width=\"160\">`），可与文字同行或通过 `<br>` 分行混排。";

/// 写进系统提示词的富内容规则。随用户开关变化，关闭的格式不会出现在说明里。
pub fn guidance(prefs: RenderPrefs) -> String {
    let mut out = String::from(
        "# 富内容回复\n\
默认用简洁的 Markdown 回答。只有当卡片、图片或互动内容明显比文字更清楚、更便于跳转时才使用；简单事实问题、闲聊和普通操作结果直接用文字。一条回复中的对象卡片、图片和互动演示合计一般不超过 3 个。\n\
\n\
## Inkcove对象链接\n\
- 单独一行只写一个Inkcove链接 `[标题](inkcove://...)` 会显示为可点击的对象卡片；写在句子中间则是普通链接。创建或修改了文档、表格、日程后，用一张卡片指向结果。\n\
- 多个对象写成列表，每项只放一个Inkcove链接，会显示为紧凑的对象列表，超过 5 项自动分页；不要把一组对象写成多段卡片。\n\
- 只链接已用工具确认存在的对象，不要编造路径或 ID。路径是相对工作区根目录的 POSIX 路径，查询参数按 URL 编码；可加 `&label=<编码后的标题>`。\n\
- 链接格式：\n\
  - 文档、笔记、画布、模板等文件：`inkcove://open?path=<路径>`\n\
  - 文件夹：`inkcove://open?path=<路径>&kind=directory`\n\
  - 多维表格中的子表、记录、字段：`inkcove://open?path=<.mcb 路径>&table=<表 ID>&record=<记录 ID>&field=<字段 ID>`（record、field 可省略）\n\
  - 文档中的块：`inkcove://block?path=<路径>&id=<块 ID>`\n\
  - 任务、日程、项目：`inkcove://open?path=agenda&kind=task|event|project&item=<ID>`\n\
  - 某天的日程或日程视图：`inkcove://agenda?date=YYYY-MM-DD&mode=day|week|month|todos|goals|projects`\n\
  - 收件箱、模板、首页、日程、AI、最近：`inkcove://page?name=inbox|templates|home|schedule|ai|recent`\n\
  - AI 会话：`inkcove://ai-session?session=<ID>`\n",
    );
    out.push_str("\n## 图片\n");
    if prefs.images {
        out.push_str(
            "- 只有图片能直接帮助回答时才插入，写成单独一段 `![简短说明](地址)`，并在下一行给出来源链接。\n\
- 用户要求「找个图解释」「在对话里显示图片」时，应查找并在本条回复中展示已核实的相关图片，不要只给网页链接或改写当前文档。没有找到可用图片地址时如实说明，不能把修改演示文件说成已找到图片。\n\
- 知识库图片写相对工作区根目录的路径（文档里的相对图片路径要先换算），只支持 png、jpg、gif、webp、bmp。来源写成指向原文档的Inkcove链接。\n\
- 网络图片只使用 web_search 或 http_request 结果中实际出现的 https 图片地址，来源写网页链接。不要猜测或编造图片地址。\n",
        );
    } else {
        out.push_str(
            "用户关闭了回复中的图片。不要使用图片语法；需要时用文字描述，或给出指向原图或来源的链接。\n",
        );
    }
    out.push_str("\n## 互动演示\n");
    if prefs.html {
        out.push_str(INLINE_DEMO_GUIDANCE);
        out.push('\n');
        out.push_str(
            "- 选型准则：数值推演/敏感性假设用 ```mochi-widget（带 KPI 与滑块），纯趋势/对比/占比可视化用 ```mochi-chart（极简无框图表），算法步进/物理模拟用 ```html（完整页面含 `<meta name=\"mochi-interactive\" content=\"height=360\">` 和 `<title>`，单列原生排版 + Canvas 2D，不支持网络、外部资源、img、svg、iframe）。\n\
- 完整图表与演示进入视口后会自动呈现；前后用简短文字点明关键结论，让关闭互动内容的用户也能读懂。\n",
        );
    } else {
        out.push_str(
            "用户关闭了 HTML 渲染。不要在聊天回复中输出 HTML 页面或互动演示代码块；用 Markdown 表格、列表、公式和分步说明代替。\n",
        );
    }
    out.push_str("\n\n");
    out.push_str(DOCUMENT_DEMO_GUIDANCE);
    out.push_str("\n\n");
    out.push_str(DOCUMENT_TABLE_GUIDANCE);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(crate::test_support::TempWorkspace);

    impl TempDir {
        fn new() -> Self {
            Self(crate::test_support::TempWorkspace::new(
                "mochi-rich-response-",
            ))
        }
    }

    #[test]
    fn image_sources_stay_inside_the_workspace() {
        let ws = TempDir::new();
        let outside = TempDir::new();
        std::fs::create_dir_all(ws.0.join("知识库/图片")).unwrap();
        std::fs::write(ws.0.join("知识库/图片/图 1.png"), b"png").unwrap();
        std::fs::write(ws.0.join("知识库/笔记.md"), b"# x").unwrap();
        std::fs::write(outside.0.join("secret.png"), b"png").unwrap();
        let root = Some(ws.0.as_path());

        let expected = ImageSource::Local(ws.0.join("知识库/图片/图 1.png"));
        assert_eq!(
            resolve_image_source("知识库/图片/图 1.png", root),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_image_source("知识库/图片/图%201.png", root),
            Some(expected.clone())
        );
        assert_eq!(
            resolve_image_source(
                "inkcove://open?path=%E7%9F%A5%E8%AF%86%E5%BA%93%2F%E5%9B%BE%E7%89%87%2F%E5%9B%BE+1.png",
                root
            ),
            Some(expected)
        );
        let absolute = ws.0.join("知识库/图片/图 1.png");
        assert!(matches!(
            resolve_image_source(&absolute.to_string_lossy(), root),
            Some(ImageSource::Local(_))
        ));

        for rejected in [
            "知识库/笔记.md".to_owned(),
            "知识库/../../secret.png".to_owned(),
            outside.0.join("secret.png").to_string_lossy().into_owned(),
            "知识库/missing.png".to_owned(),
            "data:image/png;base64,AAAA".to_owned(),
            "javascript:alert(1)".to_owned(),
            "ftp://example.com/a.png".to_owned(),
            "inkcove://open?path=agenda&kind=task&item=t1".to_owned(),
        ] {
            assert_eq!(resolve_image_source(&rejected, root), None, "{rejected}");
        }
        assert_eq!(resolve_image_source("知识库/图片/图 1.png", None), None);
        assert_eq!(
            resolve_image_source("https://example.com/a?x=1", None),
            Some(ImageSource::Remote("https://example.com/a?x=1".into()))
        );
        assert_eq!(resolve_image_source("https://", None), None);
    }

    #[test]
    fn embed_height_reads_the_marker_and_clamps() {
        let page = |meta: &str| format!("<html><head>{meta}</head><body></body></html>");
        assert_eq!(
            embed_height(&page(
                r#"<meta name="mochi-interactive" content="height=420">"#
            )),
            420.0
        );
        assert_eq!(
            embed_height(&page(
                r#"<meta name="mochi-interactive" content="height: 9000">"#
            )),
            EMBED_MAX_HEIGHT
        );
        assert_eq!(
            embed_height(&page(r#"<meta name="mochi-interactive" content="1">"#)),
            EMBED_DEFAULT_HEIGHT
        );
        assert_eq!(
            embed_height(&page(r#"<meta name="viewport" content="height=10">"#)),
            EMBED_DEFAULT_HEIGHT
        );
        assert!(embed_complete("<html><body></BODY>"));
        assert!(!embed_complete("<html><body><script>let a = 1;"));
    }

    #[test]
    fn guidance_only_describes_enabled_formats() {
        let all = guidance(RenderPrefs::default());
        assert!(all.contains("mochi-interactive"));
        assert!(all.contains("mochi-widget"));
        assert!(all.contains("mochi-chart"));
        assert!(all.contains("![简短说明](地址)"));
        assert!(all.contains("inkcove://agenda?date=YYYY-MM-DD"));
        assert!(all.contains(INLINE_DEMO_GUIDANCE));
        assert!(all.contains("找个图解释"));
        let none = guidance(RenderPrefs {
            html: false,
            images: false,
        });
        assert!(!none.contains(INLINE_DEMO_GUIDANCE));
        assert!(none.contains(DOCUMENT_DEMO_GUIDANCE));
        assert!(!none.contains("![简短说明](地址)"));
        assert!(none.contains("关闭了 HTML 渲染"));
        assert!(none.contains("关闭了回复中的图片"));
        // 对象链接与开关无关，始终可用。
        assert!(none.contains("inkcove://open?path=<路径>"));
        let html_only = guidance(RenderPrefs {
            html: true,
            images: false,
        });
        assert!(html_only.contains(INLINE_DEMO_GUIDANCE));
        assert!(!html_only.contains("![简短说明](地址)"));
        let images_only = guidance(RenderPrefs {
            html: false,
            images: true,
        });
        assert!(!images_only.contains(INLINE_DEMO_GUIDANCE));
        assert!(images_only.contains("找个图解释"));
    }
}
