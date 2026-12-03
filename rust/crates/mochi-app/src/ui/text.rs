//! 布局层完成断行，DirectWrite 禁止二次换行，否则块高会与绘制不一致。
//! 无测量宿主或成形失败时才使用有界字宽估算。

use super::draw::TextStyle;
use std::collections::HashMap;
use std::ops::Range;

mod delimiters;
pub(in crate::ui) mod footnotes;
mod images;
mod inline;
mod links;
mod references;
pub use references::ReferenceContext;

pub(super) use inline::{parse_inline_document, parse_inline_document_with_references};

/// 行内标记。Markdown 的 `**粗**` / `*斜*` / `` `码` ``。
///
/// 嵌套标记在保留叶子源码区间的同时叠加样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Emphasis {
    None,
    Bold,
    BoldItalic,
    Italic,
    Code,
    /// 超链接的显示文字（`[文字](url)`、`[[维基链接]]`、裸 URL）。目标地址不存于 run 中，
    /// 点击时按源码偏移回查 [`link_at`]，这样断行把一条链接拆成两个 run 也不会对不上。
    Link,
    /// 公式原子：Run.text 保留 TeX 原文，宽度和墨迹由原生排版给出。
    Math,
    /// 行内进度条的布局宽度，含百分比读数。
    Progress(u16),
    /// A compact footnote label; its full Markdown spelling is one edit unit.
    Footnote,
    /// One source-preserving image atom; layout supplies its resolved size.
    Image {
        width: u16,
        height: u16,
    },
    Styled {
        fg: Option<u32>,
        bg: Option<u32>,
        flags: u8,
    },
}
impl Emphasis {
    pub fn is_link(self) -> bool {
        self == Self::Link || matches!(self, Self::Styled { flags, .. } if flags & 32 != 0)
    }

    pub fn is_inline_atom(self) -> bool {
        matches!(
            self.base(),
            Self::Math | Self::Progress(_) | Self::Footnote | Self::Image { .. }
        )
    }

    /// Keep weight and slant when a code family and other inline styles coincide.
    pub fn font_emphasis(self) -> Self {
        if let Self::Styled { flags, .. } = self {
            if flags & 16 != 0 && flags & 3 != 0 && flags & 64 == 0 {
                return Self::Styled {
                    fg: None,
                    bg: None,
                    flags: flags & 19,
                };
            }
        }
        self.base()
    }

    pub fn base(self) -> Self {
        match self {
            Self::Styled { flags, .. } => {
                if flags & 64 != 0 {
                    Self::Math
                } else if flags & 16 != 0 {
                    Self::Code
                } else if flags & 3 == 3 {
                    Self::BoldItalic
                } else if flags & 1 != 0 {
                    Self::Bold
                } else if flags & 2 != 0 {
                    Self::Italic
                } else if flags & 32 != 0 {
                    Self::Link
                } else {
                    Self::None
                }
            }
            _ => self,
        }
    }
}

/// 带源码范围的 run：`start..end` 是这段在行里的字节范围（含被吃掉的标记符）。
#[derive(Debug, Clone, PartialEq)]
pub struct SpannedRun {
    pub run: Run,
    /// Exact UTF-8 bytes for the visible leaf. Escapes, entities, explicit breaks and
    /// inline objects each own their entire spelling, including their delimiters.
    pub source: Range<usize>,
    pub start: usize,
    pub end: usize,
}

/// An image's untouched usage span and resolved rendering attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineImage {
    pub source: Range<usize>,
    pub alt: String,
    pub src: String,
    pub width: Option<String>,
    pub height: Option<String>,
    pub target: Option<String>,
}

impl InlineImage {
    /// The image spelling occupies its complete physical source line.
    pub fn is_alone_on_line(&self, source: &str) -> bool {
        let Some(before) = source.get(..self.source.start) else {
            return false;
        };
        let Some(after) = source.get(self.source.end..) else {
            return false;
        };
        before
            .rsplit_once('\n')
            .map_or(before, |(_, row)| row)
            .trim()
            .is_empty()
            && after
                .split_once('\n')
                .map_or(after, |(row, _)| row)
                .trim()
                .is_empty()
    }
}

#[allow(unused_imports)]
pub(in crate::ui) use images::html as html_image;

pub(in crate::ui) fn standalone_image_with_references(
    line: &str,
    references: &ReferenceContext,
) -> Option<InlineImage> {
    let mut parsed = parse_inline_document_with_references(line, references);
    if parsed.images.len() != 1 {
        return None;
    }
    let image = parsed.images.pop()?;
    (image.target.is_none()
        && line[..image.source.start].trim().is_empty()
        && line[image.source.end..].trim().is_empty())
    .then_some(image)
}

pub fn inline_images_with_references(
    line: &str,
    references: &ReferenceContext,
) -> Vec<InlineImage> {
    parse_inline_document_with_references(line, references).images
}

pub fn inline_images(line: &str) -> Vec<InlineImage> {
    parse_inline_document(line).images
}

/// `$…$` 行内公式的边界规则照 TipTap 的输入规则 `/\$(?![ \t$])([^\n$]*?[^ \t\n$])\$/`：
/// 开头 `$` 后不能是空白或 `$`，结尾 `$` 前不能是空白。返回结束字节偏移（含闭合 `$`）。
fn match_math_at(line: &str, i: usize) -> Option<usize> {
    let rest = line.get(i..)?;
    let inner = rest.strip_prefix('$')?;
    let first = inner.chars().next()?;
    if first == ' ' || first == '\t' || first == '$' {
        return None;
    }
    let mut backslashes = 0;
    let close = inner.char_indices().find_map(|(at, ch)| {
        let closing = ch == '$' && backslashes % 2 == 0;
        backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
        closing.then_some(at)
    })?;
    let body = &inner[..close];
    if body.is_empty() || body.ends_with(' ') || body.ends_with('\t') || body.contains('\n') {
        return None;
    }
    Some(i + 1 + close + 1)
}

/// 源码里的一条链接：`(显示文字的字节范围, 整段的字节范围, 目标)`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpan {
    pub start: usize,
    pub end: usize,
    pub target: String,
}

#[derive(Debug, Clone, Copy)]
struct BacktickRun {
    start: usize,
    end: usize,
}

/// 一个源码切片内所有行内代码分隔符候选的统一索引。
///
/// 只有等长的完整 run 可以闭合代码。按长度分组后，在有序候选中二分
/// 查找下一条，不会为了排除较长的 run 反复扫描源码后缀。
/// 索引只存源码范围和 run 序号，不复制正文。
#[derive(Debug, Default)]
pub(super) struct CodeClosings {
    runs: Vec<BacktickRun>,
    by_length: HashMap<usize, Vec<usize>>,
}

impl CodeClosings {
    pub(super) fn new(source: &str, origin: usize) -> Self {
        let bytes = source.as_bytes();
        let mut runs = Vec::new();
        let mut by_length = HashMap::<usize, Vec<usize>>::new();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] != b'`' {
                at += 1;
                continue;
            }
            let start = at;
            while at < bytes.len() && bytes[at] == b'`' {
                at += 1;
            }
            by_length.entry(at - start).or_default().push(runs.len());
            runs.push(BacktickRun {
                start: origin + start,
                end: origin + at,
            });
        }
        Self { runs, by_length }
    }

    fn run_index_at(&self, start: usize) -> Option<usize> {
        let index = self.runs.partition_point(|run| run.end <= start);
        self.runs
            .get(index)
            .filter(|run| run.start <= start)
            .map(|_| index)
    }

    /// `start` 所在 run 里剩余的反引号数量，截到 `limit` 为止。
    /// 解析器递归检查内部切片时需要这个截断。
    pub(super) fn delimiter_at_before(&self, start: usize, limit: usize) -> Option<usize> {
        let index = self.run_index_at(start)?;
        let run = self.runs.get(index)?;
        if start >= limit {
            return None;
        }
        let end = run.end.min(limit);
        (end > start).then_some(end - start)
    }

    /// 找到第一个能闭合 `start` 处分隔符的后续 run。
    pub(super) fn closing_start_before(
        &self,
        start: usize,
        limit: usize,
        needed: usize,
    ) -> Option<usize> {
        let current = self.run_index_at(start)?;
        if let Some(candidates) = self.by_length.get(&needed) {
            let next = candidates.partition_point(|index| *index <= current);
            if let Some(&index) = candidates.get(next) {
                let run = &self.runs[index];
                if run.end <= limit {
                    return Some(run.start);
                }
            }
        }
        // 递归切片可在 run 中间结束；只有最后一个 run 可能被截短。
        let last = self
            .runs
            .partition_point(|run| run.start < limit)
            .checked_sub(1)?;
        let run = &self.runs[last];
        (last > current && run.end > limit && limit - run.start == needed).then_some(run.start)
    }
}

/// Links recognized by the renderer, with byte offsets into the untouched source.
pub fn scan_links(line: &str) -> Vec<LinkSpan> {
    parse_inline_document(line).links
}

/// 源码偏移 `offset` 落在哪条链接上（含链接整段：文字、括号、URL 都算）。
pub fn link_at_with_references(
    line: &str,
    offset: usize,
    references: &ReferenceContext,
) -> Option<LinkSpan> {
    parse_inline_document_with_references(line, references)
        .links
        .into_iter()
        .find(|link| link.start <= offset && offset < link.end)
}

pub fn link_at(line: &str, offset: usize) -> Option<LinkSpan> {
    scan_links(line)
        .into_iter()
        .find(|l| l.start <= offset && offset < l.end)
}

/// 一段同样式的连续文字。
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub emphasis: Emphasis,
}

impl Run {
    pub fn plain(text: impl Into<String>) -> Self {
        Run {
            text: text.into(),
            emphasis: Emphasis::None,
        }
    }
}

/// 把一行文字切成带样式的 run，并剥离行内标记符（如 `**`）以免按源码形式直接渲染。
///
/// 没有配对的标记符按普通文字处理：`a * b` 里的星号是乘号，不是斜体开头。
pub fn parse_inline_with_references(line: &str, references: &ReferenceContext) -> Vec<Run> {
    parse_inline_document_with_references(line, references)
        .spans
        .into_iter()
        .map(|span| span.run)
        .collect()
}

pub fn parse_inline(line: &str) -> Vec<Run> {
    parse_inline_spans(line)
        .into_iter()
        .map(|s| s.run)
        .collect()
}

/// 提取标题在「大纲」中的纯文本展示标题：剥离反斜杠转义（如 `1\. `）、内联 HTML 标签
///（如 `<strong>`、`<code>`）、Markdown 强调/链接/注释标记与尾随 `#`，保留行内代码字面内容。
pub fn plain_heading(line: &str) -> String {
    plain_heading_with_references(line, &ReferenceContext::default())
}

pub fn plain_heading_with_references(line: &str, references: &ReferenceContext) -> String {
    let stripped = mochi_core::markdown_mindmap::strip_trailing_atx_hashes(line);
    let parsed = parse_inline_document_with_references(stripped, references);
    let mut out = String::with_capacity(stripped.len());
    let mut skip_until = 0;
    for span in parsed.spans {
        if span.source.end <= skip_until {
            continue;
        }
        let raw = &stripped[span.source.clone()];
        if matches!(span.run.emphasis, Emphasis::Image { .. }) {
            if let Some(image) = parsed
                .images
                .iter()
                .find(|image| image.source == span.source)
            {
                out.push_str(&image.alt);
            }
            continue;
        }
        if span.run.text == "\n" && super::styles::html_br_length(raw) == Some(raw.len()) {
            out.push(' ');
            continue;
        }
        if span.run.emphasis.base() == Emphasis::Code
            || span.run.emphasis.is_inline_atom()
            || raw != span.run.text
        {
            out.push_str(&span.run.text);
            continue;
        }
        // Outline-only syntax is removed from source leaves. Projected escapes,
        // entities and code remain literal, and spaces between runs stay intact.
        let mut at = span.source.start.max(skip_until);
        while at < span.source.end {
            let rest = &stripped[at..];
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    skip_until = at + end + 3;
                    at = skip_until;
                    continue;
                }
            }
            if rest.starts_with('<') {
                if let Some((length, is_break)) =
                    mochi_core::markdown_mindmap::match_inline_html_tag(rest)
                {
                    if is_break {
                        out.push(' ');
                    }
                    skip_until = at + length;
                    at = skip_until;
                    continue;
                }
            }
            let ch = rest.chars().next().unwrap();
            if ch == '!'
                && at + 1 == span.source.end
                && stripped
                    .get(span.source.end..)
                    .is_some_and(|tail| tail.starts_with("[["))
                && parsed
                    .links
                    .iter()
                    .any(|link| link.start == span.source.end)
            {
                at += 1;
                continue;
            }
            out.push(ch);
            at += ch.len_utf8();
        }
    }
    out.trim().to_owned()
}

/// 与 [`parse_inline`] 同一套规则，但每个 run 带着它在源码里的字节范围。
/// 编辑器把点击位置映射回源码要用：公式、链接这类「显示文字不是源码子序列」的 run，
/// 只能按范围整段定位。
pub fn parse_inline_spans(line: &str) -> Vec<SpannedRun> {
    parse_inline_document(line).spans
}

/// 行内代码由等长的反引号 run 包住。空的 ` `` ` 还不是输入完成态，必须等
/// Enter 的自动补全变成 ` ```` `；后者视为一对双反引号的空代码，光标可以
/// 安全地落在中间继续输入。
fn inline_code_close(
    closings: &CodeClosings,
    line: &str,
    base: usize,
    start: usize,
) -> Option<(usize, usize)> {
    let global_start = base + start;
    let limit = base + line.len();
    let delimiter = closings.delimiter_at_before(global_start, limit)?;
    if let Some(global_end) = closings.closing_start_before(global_start, limit, delimiter) {
        return Some((delimiter, global_end - base));
    }
    // 这是 ` `` + Enter ` 的自动补全形态，按编辑约定解释为两侧各两个。
    // 未闭合的 run 由调用方整体跳过，较长 run 的最后四个不会走到这里。
    (delimiter == 4).then_some((2, start + 2))
}

/// Skip Markdown literals while indexing the brackets and HTML tags around them.
pub(super) fn literal_end(code: &CodeClosings, line: &str, at: usize) -> Option<usize> {
    match line.as_bytes()[at] {
        b'\\'
            if line
                .as_bytes()
                .get(at + 1)
                .is_some_and(u8::is_ascii_punctuation) =>
        {
            Some(at + 2)
        }
        b'`' => inline_code_close(code, line, 0, at)
            .map(|(width, close)| close + width)
            .or_else(|| {
                code.delimiter_at_before(at, line.len())
                    .map(|width| at + width)
            }),
        b'$' => match_math_at(line, at),
        _ => None,
    }
}

/// 把带样式的 run 按宽度断成若干视觉行，每行仍是一串 run。
///
/// 按文本断行规则跨 run 累计宽度；
/// 一行里的粗体和正文共享同一个"还剩多少宽度"。
pub fn wrap_runs(runs: &[Run], style: TextStyle, max_width: f32) -> Vec<Vec<Run>> {
    if super::measurement::available()
        || matches!(style, TextStyle::Ai { .. })
        || runs.iter().any(|r| r.emphasis.is_inline_atom())
        || runs.iter().any(|r| r.text.contains('\n'))
    {
        return super::math_runs::wrap(runs, style, max_width);
    }
    wrap_runs_impl(runs, style, max_width, false)
}

/// 源码编辑器绝不在软换行处裁剪空白：区间、光标、选区和保存
/// 都指向原始的 UTF-8 字节。
pub fn wrap_source(source: &str, style: TextStyle, max_width: f32) -> Vec<Vec<Run>> {
    if super::measurement::available() || source.contains('\n') {
        return super::math_runs::wrap_source(source, style, max_width);
    }
    wrap_runs_impl(&[Run::plain(source)], style, max_width, true)
}

fn wrap_runs_impl(
    runs: &[Run],
    style: TextStyle,
    max_width: f32,
    preserve_spaces: bool,
) -> Vec<Vec<Run>> {
    // 先摊平成 (字符, 样式)，断完再按样式重新聚合。
    // 直接在 run 上断行要同时处理"run 内断"和"run 间断"两种情况，
    // 摊平后只剩一种，短得多也不容易错。
    let flat: Vec<(char, Emphasis)> = runs
        .iter()
        .flat_map(|r| r.text.chars().map(move |c| (c, r.emphasis)))
        .collect();
    if flat.is_empty() {
        return vec![vec![Run::plain("")]];
    }

    let em = style.font_size();
    let mut lines: Vec<Vec<(char, Emphasis)>> = Vec::new();
    let mut line: Vec<(char, Emphasis)> = Vec::new();
    let mut width = 0.0f32;
    // 最近一个可断点：(在 line 里的位置, 是否由空格产生)。
    // 空格断点要吃掉那个空格，CJK 断点不能吃掉任何字。
    let mut break_at: Option<(usize, bool)> = None;

    for (ch, emph) in flat {
        let advance = advance_for(ch, style, emph) * em;
        if width + advance > max_width && !line.is_empty() && max_width > em {
            match break_at {
                Some((at, is_space)) if at > 0 => {
                    let mut rest: Vec<(char, Emphasis)> = line[at..].to_vec();
                    line.truncate(at);
                    if is_space && !preserve_spaces {
                        // 断在空格处：行尾那个空格和续行开头的空格都不要
                        while line.last().map(|(c, _)| *c == ' ').unwrap_or(false) {
                            line.pop();
                        }
                        while rest.first().map(|(c, _)| *c == ' ').unwrap_or(false) {
                            rest.remove(0);
                        }
                    }
                    lines.push(std::mem::take(&mut line));
                    width = rest
                        .iter()
                        .map(|(c, e)| advance_for(*c, style, *e) * em)
                        .sum();
                    line = rest;
                }
                _ => {
                    lines.push(std::mem::take(&mut line));
                    width = 0.0;
                }
            }
            break_at = None;
        }
        line.push((ch, emph));
        width += advance;

        // 断点在字符之后登记：拉丁文在空格处断行，CJK 在全角字符之后逐字可断。
        // 若仅登记空格，长段中文溢出时会回退到较远的空格处，导致当前行留白过多。
        if ch == ' ' {
            break_at = Some((line.len(), true));
        } else if super::draw::is_wide(ch) {
            break_at = Some((line.len(), false));
        }
    }
    lines.push(line);

    // CJK 禁则：行首不得出现收尾类标点，将其挪回上一行末尾（允许上一行略微超出）。
    fix_line_start_punctuation(&mut lines);

    lines.into_iter().map(regroup).collect()
}

/// 收尾类标点不该出现在行首。
pub(super) const CLOSING_PUNCTUATION: &str = "。，、；：？！）】》」』”’%·…—";

/// 一次最多往上一行挤几个字。真实的中文禁则处理也只悬挂一两个标点；
/// 不设上限的话，一段纯标点会被一路挤回第一行，collapse 成超长的一行。
const MAX_HANGING: usize = 2;

fn fix_line_start_punctuation(lines: &mut Vec<Vec<(char, Emphasis)>>) {
    let mut i = 1;
    while i < lines.len() {
        let mut moved = 0;
        while moved < MAX_HANGING
            && lines[i]
                .first()
                .map(|(c, _)| CLOSING_PUNCTUATION.contains(*c))
                .unwrap_or(false)
        {
            if lines[i - 1].is_empty() {
                break; // 上一行已空，无处可挪
            }
            let ch = lines[i].remove(0);
            lines[i - 1].push(ch);
            moved += 1;
        }
        if lines[i].is_empty() {
            // 整行字符均被挪走时移除该空行，避免渲染空白行
            lines.remove(i);
        } else {
            i += 1;
        }
    }
}

/// KaTeX 的公式字号是正文的 1.21em；测量与字体格式都按它放大。
pub const MATH_SCALE: f32 = 1.21;
pub fn math_scale(style: TextStyle) -> f32 {
    if matches!(style, TextStyle::Ai { .. }) {
        1.08
    } else {
        MATH_SCALE
    }
}

/// 行内代码使用等宽字体，字宽与正文不同，需按各自字号档位分别测量。
pub(super) fn advance_for(ch: char, style: TextStyle, emphasis: Emphasis) -> f32 {
    match emphasis.base() {
        Emphasis::Code => {
            TextStyle::Mono.advance_em(ch)
                * if matches!(style, TextStyle::Ai { .. }) {
                    0.9
                } else {
                    1.0
                }
        }
        // 组合字符（根号上划线、帽子）不占宽
        Emphasis::Math if ('\u{0300}'..='\u{036F}').contains(&ch) || ch == '\u{20D7}' => 0.0,
        Emphasis::Math => style.advance_em(ch) * math_scale(style),
        _ => style.advance_em(ch),
    }
}

fn regroup(chars: Vec<(char, Emphasis)>) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (ch, emph) in chars {
        match runs.last_mut() {
            Some(last) if last.emphasis == emph => last.text.push(ch),
            _ => runs.push(Run {
                text: ch.to_string(),
                emphasis: emph,
            }),
        }
    }
    if runs.is_empty() {
        runs.push(Run::plain(""));
    }
    runs
}

/// 一串 run 的宽度，字体成形结果优先。
pub fn measure_runs(runs: &[Run], style: TextStyle) -> f32 {
    runs.iter().map(|r| run_width(r, style)).sum()
}

pub fn run_width(run: &Run, style: TextStyle) -> f32 {
    if let Emphasis::Image { width, .. } = run.emphasis {
        return f32::from(width);
    }
    if run.emphasis == Emphasis::Footnote {
        return measure(&run.text, TextStyle::Caption) + 4.0;
    }
    if let Emphasis::Progress(width) = run.emphasis {
        return f32::from(width);
    }
    if run.emphasis.base() == Emphasis::Math {
        return super::math_layout::size(&run.text, style.font_size() * math_scale(style))
            .map(|(w, _)| w)
            .unwrap_or_else(|| {
                measure(&super::mathtext::render(&run.text), style) * math_scale(style)
            });
    }
    let padding = inline_code_padding(style, run.emphasis) * 2.0;
    if let Some(shape) = super::measurement::shape(&run.text, style, run.emphasis) {
        return shape.width + padding;
    }
    run.text
        .chars()
        .map(|c| advance_for(c, style, run.emphasis) * style.font_size())
        .sum::<f32>()
        + padding
}
/// AI 行内代码在其 .9em 字号下有 .4em 的水平内边距。
pub fn inline_code_padding(style: TextStyle, emphasis: Emphasis) -> f32 {
    if matches!(style, TextStyle::Ai { .. }) && emphasis.base() == Emphasis::Code {
        style.font_size() * 0.9 * 0.4
    } else {
        0.0
    }
}
pub fn runs_height(runs: &[Run], style: TextStyle) -> f32 {
    runs.iter().fold(style.line_height(), |height, run| {
        let atom_height = match run.emphasis {
            Emphasis::Image { height, .. } => f32::from(height),
            emphasis if emphasis.base() == Emphasis::Math => {
                super::math_layout::size(&run.text, style.font_size() * math_scale(style))
                    .map(|(_, height)| height + 4.0)
                    .unwrap_or(0.0)
            }
            _ => 0.0,
        };
        height.max(atom_height)
    })
}

/// 源码映射用的稳定「虚拟字符」计数。公式作为一个整体盒子做命中测试；
/// 这个可读标签维持原有的偏移契约。
pub fn visible_len(run: &Run) -> usize {
    if matches!(
        run.emphasis,
        Emphasis::Progress(_) | Emphasis::Footnote | Emphasis::Image { .. }
    ) {
        1
    } else if run.emphasis.base() == Emphasis::Math {
        super::mathtext::render(&run.text).chars().count().max(1)
    } else {
        run.text.chars().count()
    }
}

/// 一行文字的实际宽度（DIP）；没有可用宿主时使用保守估算。
pub fn measure(text: &str, style: TextStyle) -> f32 {
    if let Some(shape) = super::measurement::shape(text, style, Emphasis::None) {
        return shape.width;
    }
    let em = style.font_size();
    text.chars().map(|c| style.advance_em(c) * em).sum::<f32>()
}

/// 源码光标必须在完整的成形行里测量，而不能只成形一个孤立前缀
///（那样会改变字距或拆散组合序列）。
pub fn caret_x(value: &str, byte: usize, style: TextStyle) -> f32 {
    if let Some(shape) = super::measurement::shape(value, style, Emphasis::None) {
        return shape.caret(byte);
    }
    let mut end = byte.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    measure(&value[..end], style)
}

/// 已渲染 run 内的光标位置。AI markdown 布局保留了 run 的强调信息，
/// 计算选区时需采用与绘制一致的成形及等宽规则进行测量。
pub fn caret_x_with_emphasis(
    value: &str,
    byte: usize,
    style: TextStyle,
    emphasis: Emphasis,
) -> f32 {
    let mut end = byte.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let padding = inline_code_padding(style, emphasis);
    if emphasis.is_inline_atom() {
        // 渲染出来的公式是一个可选取的原子。光标保持在两端之一，
        // 拖过它时复制的才是原始 TeX 内容。
        return padding
            + if end == 0 {
                0.0
            } else {
                run_width(
                    &Run {
                        text: value.to_owned(),
                        emphasis,
                    },
                    style,
                ) - padding * 2.0
            };
    }
    let inner = if let Some(shape) = super::measurement::shape(value, style, emphasis) {
        shape.caret(end)
    } else {
        value[..end]
            .chars()
            .map(|ch| advance_for(ch, style, emphasis) * style.font_size())
            .sum()
    };
    padding + inner
}

/// 把已渲染 run 内的指针位置映射到最近的 UTF-8 边界。
/// `x` 相对 run 的布局矩形，含行内代码内边距。
/// 返回的字节偏移可安全用于切割原始字符串。
pub fn offset_at_x_with_emphasis(
    value: &str,
    style: TextStyle,
    emphasis: Emphasis,
    x: f32,
) -> usize {
    if value.is_empty() {
        return 0;
    }
    let total = caret_x_with_emphasis(value, value.len(), style, emphasis);
    let x = x.clamp(0.0, total.max(0.0));
    if emphasis.is_inline_atom() {
        return if x < total / 2.0 { 0 } else { value.len() };
    }
    if let Some(shape) = super::measurement::shape(value, style, emphasis) {
        let inner_x = (x - inline_code_padding(style, emphasis)).max(0.0);
        return shape.hit(inner_x).min(value.len());
    }
    let padding = inline_code_padding(style, emphasis);
    let mut acc = padding;
    for (index, ch) in value.char_indices() {
        let width = advance_for(ch, style, emphasis) * style.font_size();
        if x < acc + width / 2.0 {
            return index;
        }
        acc += width;
    }
    value.len()
}

/// 按宽度截断并加省略号。标签页标题、文件名过长时用。
pub fn ellipsize(text: &str, style: TextStyle, max_width: f32) -> String {
    if measure(text, style) <= max_width {
        return text.to_owned();
    }
    let ellipsis = "…";
    let budget = max_width - measure(ellipsis, style);
    if budget <= 0.0 {
        return ellipsis.to_owned();
    }
    if let Some(shape) = super::measurement::shape(text, style, Emphasis::None) {
        // 仅在成形边界处截断，并在追加省略号后重新验证总宽度（省略号可能改变截断处的字距）。
        let mut count = 0;
        let mut width = 0.0;
        for cluster in &shape.clusters {
            width += cluster.advance;
            if width > budget {
                break;
            }
            count += 1;
        }
        while count > 0 {
            let raw = &text[..shape.clusters[count - 1].end];
            let trimmed = raw.trim_end_matches(['.', ' ']);
            let prefix = if trimmed.is_empty() { raw } else { trimmed };
            let candidate = format!("{prefix}…");
            if measure(&candidate, style) <= max_width {
                return candidate;
            }
            count -= 1;
        }
        return ellipsis.to_owned();
    }
    let mut out = String::new();
    let mut w = 0.0;
    for ch in text.chars() {
        let a = style.advance_em(ch) * style.font_size();
        if w + a > budget {
            break;
        }
        out.push(ch);
        w += a;
    }
    let trimmed = out.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        format!("{out}…")
    } else {
        format!("{trimmed}…")
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "text_footnote_tests.rs"]
mod footnote_tests;
