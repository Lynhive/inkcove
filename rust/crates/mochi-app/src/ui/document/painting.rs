//! 绘制文档内容、导出内容，并解析图片资源路径。
use super::*;
#[cfg(test)]
use crate::ui::interaction::ScrollState;

/// 画文档。`scroll` 是已滚过的像素。
/// 没有图片基准目录的版本（测试用；产品代码走 [`paint_in`]）。
#[cfg(test)]
pub fn paint(list: &mut DrawList, area: Rect, doc: &Layout, scroll: f32, p: &Palette) {
    paint_with_padding(
        list,
        area,
        doc,
        scroll,
        padding_x(),
        None,
        p,
        false,
        None,
        None,
    );
}

/// 带图片基准目录的版本：相对路径的 `![](./a.png)` 按文档所在目录解析。
pub fn paint_in(
    list: &mut DrawList,
    area: Rect,
    doc: &Layout,
    scroll: f32,
    base_dir: Option<&std::path::Path>,
    p: &Palette,
) {
    paint_with_padding(
        list,
        area,
        doc,
        scroll,
        padding_x(),
        base_dir,
        p,
        false,
        None,
        None,
    );
}

/// 编辑器窗格会在布局旁保留这份小型背景索引，
/// 滚动时就不必遍历前面所有文本行来查找跨行卡片。
pub fn paint_in_indexed(
    list: &mut DrawList,
    area: Rect,
    doc: &Layout,
    scroll: f32,
    base_dir: Option<&std::path::Path>,
    p: &Palette,
    backgrounds: &[usize],
    progress_preview: Option<(usize, usize, u8)>,
) {
    paint_with_padding(
        list,
        area,
        doc,
        scroll,
        padding_x(),
        base_dir,
        p,
        false,
        Some(backgrounds),
        progress_preview,
    );
}

/// 静态打印视图。不要把编辑器控件放进图像或
/// 可搜索文本中；后续页面仍要绘制从可视区域外延续过来的代码卡片背景。
pub fn paint_export_in(
    list: &mut DrawList,
    area: Rect,
    doc: &Layout,
    scroll: f32,
    base_dir: Option<&std::path::Path>,
    p: &Palette,
) {
    paint_with_padding(
        list,
        area,
        doc,
        scroll,
        padding_x(),
        base_dir,
        p,
        true,
        None,
        None,
    );
}

/// 把 `![](src)` 的 src 变成 gfx 能打开的东西：URL 原样；相对路径拼到文档目录；`%20` 等还原。
pub fn resolve_image_src(src: &str, base_dir: Option<&std::path::Path>) -> String {
    let starts_with = |prefix: &str| {
        src.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    if starts_with("http://") || starts_with("https://") || starts_with("data:") {
        return src.to_owned();
    }
    if starts_with("file:") {
        if let Ok(path) = mochi_core::document_insert::local_file_path(src) {
            return mochi_core::paths::normalize_lexical_path(&path)
                .to_string_lossy()
                .into_owned();
        }
    }
    // Strip URI delimiters before decoding so %23 remains a literal filename character.
    let path = src.split(['?', '#']).next().unwrap_or_default();
    let decoded = mochi_core::mochi_url::percent_decode(path);
    let joined = base_dir
        .unwrap_or_else(|| std::path::Path::new(""))
        .join(decoded);
    mochi_core::paths::normalize_lexical_path(&joined)
        .to_string_lossy()
        .into_owned()
}

fn container_painted_height(doc: &Layout, line: &LaidOutLine, end: usize) -> f32 {
    let start = doc.block_line_range(line.block).start;
    let end = doc.lines.partition_point(|candidate| candidate.block < end);
    let extent = doc
        .lines
        .get(end.saturating_sub(1))
        .filter(|candidate| candidate.block >= line.block && end > start)
        .map(|candidate| (candidate.y + candidate.height - line.y).max(line.height))
        .unwrap_or(line.height);
    extent + 4.0
}

fn painted_height(doc: &Layout, line: &LaidOutLine) -> f32 {
    match line.decoration {
        Decoration::Container {
            end,
            collapsed: false,
            ..
        } => container_painted_height(doc, line, end),
        Decoration::CodeHeader {
            body_lines,
            collapsed: false,
        } => code_card_height(body_lines),
        _ => line.height,
    }
}

fn code_line_number_width_for_block(doc: &Layout, block: usize) -> f32 {
    let number_of_lines = doc
        .lines_for_block(block)
        .iter()
        .filter_map(|candidate| match candidate.decoration {
            Decoration::CodeBackground { line_number } => line_number,
            _ => None,
        })
        .max()
        .unwrap_or(1);
    code_line_number_width(number_of_lines)
}

fn cached_code_line_number_width(
    widths: &mut HashMap<usize, f32>,
    doc: &Layout,
    block: usize,
) -> f32 {
    if let Some(width) = widths.get(&block) {
        return *width;
    }
    let width = code_line_number_width_for_block(doc, block);
    widths.insert(block, width);
    width
}

fn paint_with_padding(
    list: &mut DrawList,
    area: Rect,
    doc: &Layout,
    scroll: f32,
    pad_x: f32,
    base_dir: Option<&std::path::Path>,
    p: &Palette,
    printing: bool,
    backgrounds: Option<&[usize]>,
    progress_preview: Option<(usize, usize, u8)>,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);

    let origin_x = area.left + pad_x;
    let top = area.top - scroll;

    // 普通行的底部位置单调递增，因此可用它查找视口
    // 范围，同时保留起点位于视口上方的背景绘制逻辑。
    // 当容器或代码块标题较大的绘制区域越过顶部边缘时，
    // 再把这些标题补回绘制结果中。
    let first_visible = doc
        .lines
        .partition_point(|line| top + line.y + line.height < area.top);
    let last_visible = doc
        .lines
        .partition_point(|line| top + line.y <= area.bottom);
    let mut spanning_headers = Vec::new();
    let mut inspect = |index: usize| {
        let line = &doc.lines[index];
        let height = painted_height(doc, line);
        let y = top + line.y;
        if y + height >= area.top && y <= area.bottom {
            spanning_headers.push(index);
        }
    };
    if let Some(backgrounds) = backgrounds {
        for &index in backgrounds
            .iter()
            .take_while(|&&index| index < first_visible)
        {
            inspect(index);
        }
    } else {
        for index in 0..first_visible {
            inspect(index);
        }
    }
    let mut code_number_widths = HashMap::new();
    let notebook_mode = crate::ui::editor_preferences::current().notebook_mode && !printing;
    let notebook_right = origin_x + content_width(area);
    let mut notebook_containers: Vec<(usize, f32, f32)> = Vec::new();
    for index in spanning_headers
        .into_iter()
        .chain(first_visible..last_visible)
    {
        let line = &doc.lines[index];
        let y = top + line.y;
        let painted_height = painted_height(doc, line);
        if y + painted_height < area.top || y > area.bottom {
            continue;
        }
        let x = origin_x + line.x;
        let mut rect = Rect::new(x, y, area.right - 16.0, y + line.height);
        while notebook_containers
            .last()
            .is_some_and(|(end, _, _)| line.block >= *end)
        {
            notebook_containers.pop();
        }

        match line.decoration {
            Decoration::Container {
                end,
                details,
                collapsed,
                background,
                border,
                ..
            } => {
                let right = origin_x + content_width(area) - line.x;
                let card = Rect::new(x, y, right, y + painted_height);
                if notebook_mode && !collapsed {
                    let inset = crate::ui::containers::INDENT;
                    notebook_containers.push((end, x + inset, right - inset));
                }
                let bg = if details {
                    p.surface
                } else if theme::is_dark(p) {
                    theme::mix(background, p.surface, 0.13)
                } else {
                    background
                };
                let border = if details {
                    p.border
                } else if theme::is_dark(p) {
                    theme::mix(border, p.surface, 0.4)
                } else {
                    border
                };
                list.rounded_rect(card, 7.0, bg);
                list.rounded_border(card, 7.0, border);
                let icon = if details {
                    if collapsed {
                        crate::ui::icons::Icon::CHEVRON_RIGHT
                    } else {
                        crate::ui::icons::Icon::CHEVRON_DOWN
                    }
                } else {
                    crate::ui::icons::Icon::PENCIL_LINE
                };
                list.icon_centered(
                    Rect::new(x + 8.0, y, x + 30.0, y + line.height),
                    icon,
                    15.0,
                    p.muted,
                );
                let title = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                list.text(
                    Rect::new(x + 36.0, y, right - 34.0, y + line.height),
                    text::ellipsize(title, TextStyle::Title, (right - x - 70.0).max(0.0)),
                    TextStyle::Title,
                    p.foreground,
                );
                if !printing {
                    list.icon_centered(
                        Rect::new(right - 30.0, y, right - 6.0, y + line.height),
                        crate::ui::icons::Icon::MORE_HORIZONTAL,
                        16.0,
                        p.muted,
                    );
                }
                continue;
            }
            Decoration::AiLocator => {
                let card = Rect::new(x, y, x + content_width(area), y + line.height);
                list.rounded_rect(card, 8.0, p.surface);
                list.rounded_border(card, 8.0, p.border);
                list.rect(
                    Rect::new(
                        card.left,
                        card.top + 7.0,
                        card.left + 3.0,
                        card.bottom - 7.0,
                    ),
                    p.accent,
                );
                let icon = Rect::from_size(
                    card.left + 17.0,
                    (card.top + card.bottom) / 2.0 - 8.0,
                    16.0,
                    16.0,
                );
                list.icon_centered(icon, crate::ui::icons::Icon::CROSSHAIR, 16.0, p.accent);
                let title = line
                    .runs
                    .first()
                    .map(|r| r.text.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| mochi_i18n::text("ui.document.paint.ai_session"));
                let locator_title = mochi_i18n::message(
                    "ui.document.paint.ai_locator",
                    &[("title", title.replace(['\r', '\n'], " "))],
                );
                let left = card.left + 43.0;
                let right = card.right - 15.0;
                list.push_clip(card);
                let label_bottom =
                    card.top + 11.0 + 13.0 * crate::ui::editor_preferences::current().line_height;
                list.text(
                    Rect::new(left, card.top + 11.0, right, label_bottom),
                    text::ellipsize(&locator_title, TextStyle::Title, (right - left).max(0.0)),
                    TextStyle::Title,
                    p.foreground,
                );
                if let Some(snippet) = line.runs.get(1).filter(|r| !r.text.is_empty()) {
                    list.text(
                        Rect::new(left, label_bottom + 2.0, right, card.bottom - 11.0),
                        text::ellipsize(
                            &snippet.text.replace(['\r', '\n'], " "),
                            TextStyle::Small,
                            (right - left).max(0.0),
                        ),
                        TextStyle::Small,
                        p.muted,
                    );
                }
                list.pop_clip();
                continue;
            }
            Decoration::ObjectReference { text_style } => {
                let width = if text_style {
                    (text::measure(&line.runs[0].text, TextStyle::Document) + 48.0)
                        .min(content_width(area))
                } else {
                    content_width(area)
                };
                let card = Rect::from_size(x, y, width, line.height);
                list.rounded_rect(
                    card,
                    if text_style { 5.0 } else { 9.0 },
                    theme::mix(p.accent, p.surface, 0.08),
                );
                list.rounded_border(
                    card,
                    if text_style { 5.0 } else { 9.0 },
                    theme::mix(p.accent, p.border, 0.35),
                );
                list.icon_centered(
                    Rect::from_size(x + 10.0, y + 9.0, 18.0, 18.0),
                    crate::ui::icons::Icon::LINK2,
                    16.0,
                    p.accent,
                );
                let right = card.right - 12.0;
                let label = &line.runs[0].text;
                list.push_clip(card);
                list.text(
                    Rect::new(
                        x + 36.0,
                        y + 4.0,
                        right,
                        y + 4.0 + TextStyle::Document.line_height(),
                    ),
                    text::ellipsize(label, TextStyle::Document, (right - x - 36.0).max(1.0)),
                    TextStyle::Document,
                    p.accent,
                );
                if !text_style {
                    let detail = format!("{} · {}", line.runs[1].text, line.runs[2].text);
                    let top = y + TextStyle::Document.line_height() + 10.0;
                    list.text(
                        Rect::new(x + 36.0, top, right, top + TextStyle::Small.line_height()),
                        text::ellipsize(&detail, TextStyle::Small, (right - x - 36.0).max(1.0)),
                        TextStyle::Small,
                        p.muted,
                    );
                }
                list.pop_clip();
                continue;
            }
            Decoration::Interactive | Decoration::LinkedBase => {
                let card = Rect::from_size(
                    x,
                    y,
                    (content_width(area) - line.x * 2.0).max(40.0),
                    line.height,
                );
                list.rounded_rect(card, 8.0, p.surface_muted);
                list.rounded_border(card, 8.0, p.border);
                if line.decoration == Decoration::Interactive {
                    list.text(
                        Rect::new(
                            card.left + 12.0,
                            card.top + 8.0,
                            card.right - 12.0,
                            card.top + 30.0,
                        ),
                        mochi_i18n::text("app.document.html_demo"),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                continue;
            }
            Decoration::Divider => {
                let w = (area.width() - pad_x * 2.0).min(max_line_width());
                list.hline(origin_x, origin_x + w, y, p.border);
                continue;
            }
            Decoration::QuoteBar { depth } => {
                let step = quote_bar() + quote_indent();
                let left = x - depth as f32 * step;
                for level in 0..depth {
                    let bx = left + level as f32 * step;
                    list.rect(
                        Rect::new(bx, y, bx + quote_bar(), y + line.height),
                        crate::ui::editor_preferences::current()
                            .quote_border_color
                            .unwrap_or(p.border),
                    );
                }
            }
            Decoration::Callout {
                kind,
                depth,
                quote_depth,
                header,
                fold,
                start,
                end,
            } => {
                let step = quote_bar() + quote_indent();
                let base = x
                    - quote_depth as f32 * step
                    - if header && fold.is_some() { 18.0 } else { 0.0 };
                let left = base + depth.saturating_sub(1) as f32 * step;
                let top = y - if start { 8.0 } else { 0.0 };
                let bottom = y + line.height + if end { 8.0 } else { 0.0 };
                list.rect(
                    Rect::new(
                        left,
                        top,
                        origin_x + content_width(area) - (base - origin_x),
                        bottom,
                    ),
                    kind.background(p),
                );
                for level in 0..quote_depth {
                    let bx = base + level as f32 * step;
                    list.rect(
                        Rect::new(bx, top, bx + quote_bar(), bottom),
                        if level + 1 == depth {
                            kind.accent(p)
                        } else {
                            p.border
                        },
                    );
                }
                if let Some(open) = fold.filter(|_| start) {
                    let bx = x - 18.0;
                    let cy = y + line.height * 0.5;
                    let points = if open {
                        vec![
                            (bx + 3.0, cy - 2.0),
                            (bx + 7.0, cy + 2.0),
                            (bx + 11.0, cy - 2.0),
                        ]
                    } else {
                        vec![(bx + 5.0, cy - 4.0), (bx + 9.0, cy), (bx + 5.0, cy + 4.0)]
                    };
                    list.polyline(points, kind.accent(p), 1.5);
                }
            }
            Decoration::HeadingUnderline => {
                let right = origin_x + content_width(area);
                list.hline(x, right, y + line.height - 1.0, p.border);
                rect.bottom -= 9.0;
            }
            Decoration::Math => {
                let tex = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                let font_size = line.style.font_size() * text::MATH_SCALE;
                if let Some((width, height)) = crate::ui::math_layout::size(tex, font_size) {
                    let scale = (content_width(area) / width.max(1.0)).min(1.0);
                    let top = y + (line.height - height * scale) / 2.0;
                    list.math(
                        Rect::new(x, top, x + width * scale, top + height * scale),
                        tex,
                        font_size * scale,
                        crate::ui::editor_preferences::current()
                            .document_text_color
                            .unwrap_or(p.foreground),
                    );
                } else {
                    list.text(
                        rect,
                        text::ellipsize(tex, line.style, content_width(area)),
                        line.style,
                        p.danger,
                    );
                }
                continue;
            }
            Decoration::Mermaid => {
                let src = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                let rect = Rect::new(origin_x, y, origin_x + card_width(area), y + line.height);
                crate::ui::mermaid::paint(list, rect, src, p);
                continue;
            }
            Decoration::CodeHeader {
                body_lines,
                collapsed,
            } => {
                // 整张卡片：底色、边框、头部底色与分隔线、语言名、复制按钮
                let w = card_width(area);
                let (bg, header_bg, border, _) = code_card_colors(p);
                let header_height = code_header_height();
                let card = Rect::new(
                    origin_x,
                    y,
                    origin_x + w,
                    y + if collapsed {
                        header_height
                    } else {
                        code_card_height(body_lines)
                    },
                );
                list.rounded_rect(card, code_radius(), bg);
                list.rounded_border(card, code_radius(), border);
                if let Some((track, thumb, _)) = code_scrollbar(doc, line.block, area, scroll) {
                    list.rounded_rect(track, 3.0, border);
                    list.rounded_rect(thumb, 3.0, p.muted);
                }
                if !code_show_title() {
                    let lang = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                    let label = if lang.is_empty() { "plaintext" } else { lang };
                    let lang_r = crate::ui::code_blocks::language_rect(card);
                    let copy_r = crate::ui::code_blocks::copy_rect(card);
                    list.icon_centered(copy_r, crate::ui::icons::Icon::COPY, 13.0, p.muted);
                    list.text_run(
                        lang_r,
                        label.to_owned(),
                        TextStyle::Caption,
                        p.muted,
                        crate::ui::draw::Align::Trailing,
                        Emphasis::Bold,
                    );
                    continue;
                }
                let header = Rect::new(
                    card.left + 1.0,
                    card.top + 1.0,
                    card.right - 1.0,
                    card.top + header_height,
                );
                let header_ext =
                    code_radius().max(crate::ui::theme::effective_radius(code_radius(), card));
                list.push_clip(header);
                list.rounded_rect(
                    Rect::new(
                        header.left,
                        header.top,
                        header.right,
                        header.bottom + header_ext,
                    ),
                    code_radius(),
                    header_bg,
                );
                list.pop_clip();
                list.hline(card.left, card.right, header.bottom, border);
                if printing {
                    let lang = line
                        .runs
                        .first()
                        .map(|r| r.text.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("code");
                    let title = line
                        .runs
                        .get(1)
                        .map(|r| r.text.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(lang);
                    list.text_run(
                        Rect::new(
                            header.left + 12.0,
                            header.top,
                            header.right - 12.0,
                            header.bottom,
                        ),
                        text::ellipsize(
                            title,
                            TextStyle::Caption,
                            (header.width() - 24.0).max(0.0),
                        ),
                        TextStyle::Caption,
                        p.muted,
                        crate::ui::draw::Align::Leading,
                        Emphasis::Bold,
                    );
                    continue;
                }
                list.icon_centered(
                    Rect::new(
                        header.left + 10.0,
                        header.top,
                        header.left + 32.0,
                        header.bottom,
                    ),
                    if collapsed {
                        crate::ui::icons::Icon::CHEVRON_RIGHT
                    } else {
                        crate::ui::icons::Icon::CHEVRON_DOWN
                    },
                    14.0,
                    p.muted,
                );
                let lang = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                let label = if lang.is_empty() {
                    "plaintext".to_owned()
                } else {
                    lang.to_owned()
                };
                let language_left = (header.right - 114.0).max(header.left + 40.0);
                let copy_left = language_left - 34.0;
                let title = line
                    .runs
                    .get(1)
                    .map(|r| r.text.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| mochi_i18n::text("ui.document.paint.code_block_name"));
                list.text(
                    Rect::new(
                        header.left + 40.0,
                        header.top,
                        copy_left - 4.0,
                        header.bottom,
                    ),
                    text::ellipsize(
                        title,
                        TextStyle::Caption,
                        (copy_left - header.left - 44.0).max(0.0),
                    ),
                    TextStyle::Caption,
                    p.muted,
                );
                list.text_run(
                    Rect::new(
                        language_left,
                        header.top,
                        header.right - 24.0,
                        header.bottom,
                    ),
                    text::ellipsize(
                        &label,
                        TextStyle::Caption,
                        (header.right - 24.0 - language_left).max(0.0),
                    ),
                    TextStyle::Caption,
                    p.muted,
                    crate::ui::draw::Align::Leading,
                    Emphasis::Bold,
                );
                list.icon_centered(
                    Rect::new(
                        header.right - 22.0,
                        header.top,
                        header.right - 8.0,
                        header.bottom,
                    ),
                    crate::ui::icons::Icon::CHEVRON_DOWN,
                    13.0,
                    p.muted,
                );
                list.icon_centered(
                    Rect::new(
                        copy_left,
                        header.top + 4.0,
                        copy_left + 28.0,
                        header.bottom - 4.0,
                    ),
                    crate::ui::icons::Icon::COPY,
                    14.0,
                    p.muted,
                );
                continue;
            }
            Decoration::CodeBackground { line_number } => {
                // 卡片已由头部画好；代码行按语法着色逐段画，不着色的段用代码前景色
                let rect_w = card_width(area);
                // 文字可移动，但裁剪区和行号栏始终贴在卡片内边距上，不能随滚动滑出卡片。
                let number_width =
                    cached_code_line_number_width(&mut code_number_widths, doc, line.block);
                let text_left = origin_x + code_pad_x() + number_width;
                let text_rect = Rect::new(
                    text_left,
                    y,
                    origin_x + rect_w - code_pad_x(),
                    y + line.height,
                );
                if let Some(number) = line_number {
                    list.text_run(
                        Rect::new(origin_x + code_pad_x(), y, text_left - 8.0, y + line.height),
                        number.to_string(),
                        TextStyle::DocumentMono,
                        p.muted,
                        crate::ui::draw::Align::Trailing,
                        Emphasis::Code,
                    );
                }
                let raw = line.runs.first().map(|r| r.text.as_str()).unwrap_or("");
                if !raw.is_empty() && !text_rect.is_empty() {
                    list.push_clip(text_rect);
                    let mut cx = x;
                    let mut pos = 0usize;
                    let mut segments: Vec<(usize, usize, Option<highlight::Token>)> = Vec::new();
                    for s in &line.tokens {
                        if s.start > pos {
                            segments.push((pos, s.start, None));
                        }
                        segments.push((s.start, s.end.min(raw.len()), Some(s.kind)));
                        pos = s.end.min(raw.len());
                    }
                    if pos < raw.len() {
                        segments.push((pos, raw.len(), None));
                    }
                    let (_, _, _, code_fg) = code_card_colors(p);
                    let dark = theme::luminance(code_card_colors(p).0) < 0.5;
                    for (a, b, kind) in segments {
                        let Some(piece) = raw.get(a..b) else { continue };
                        if piece.is_empty() {
                            continue;
                        }
                        let w = text::measure(piece, TextStyle::DocumentMono);
                        let color = kind.map(|k| highlight::color(k, dark)).unwrap_or(code_fg);
                        let emphasis = if kind.map(highlight::italic).unwrap_or(false) {
                            Emphasis::Italic
                        } else {
                            Emphasis::Code
                        };
                        list.text_run(
                            Rect::new(cx, y, text_rect.right, y + line.height),
                            piece.to_owned(),
                            TextStyle::DocumentMono,
                            color,
                            crate::ui::draw::Align::Leading,
                            emphasis,
                        );
                        cx += w;
                        if cx >= text_rect.right {
                            break;
                        }
                    }
                    list.pop_clip();
                }
                continue;
            }
            Decoration::TableRow {
                cols,
                header,
                first_row,
                last_row,
                borders,
            } => {
                list.push_clip(Rect::new(
                    origin_x,
                    y,
                    origin_x + content_width(area),
                    y + line.height,
                ));
                let origin_x = x;
                let prefs = crate::ui::editor_preferences::current();
                let border = prefs.table_border;
                let border_color = prefs.table_border_color.unwrap_or(p.border);
                let header_background = prefs
                    .table_header_background_color
                    .unwrap_or(p.surface_muted);
                let table_text_color = prefs.table_text_color.unwrap_or(p.foreground);
                let padding = prefs.table_padding;
                let draw_top = first_row && borders.top;
                let draw_bottom = if last_row {
                    borders.bottom || (header && borders.header)
                } else if header {
                    borders.header
                } else {
                    borders.inner_h
                };
                let mut cell_left = origin_x;
                for (ci, cell) in line.table_cells.iter().enumerate() {
                    let width = cell.width;
                    let cell_rect = Rect::new(cell_left, y, cell_left + width, y + line.height);
                    cell_left += width;
                    if header {
                        list.rect(cell_rect, header_background);
                    }
                    // 每条共享边由唯一一侧负责绘制，避免重复叠加导致半透明/加粗异常。
                    if draw_top {
                        list.rect(
                            Rect::new(
                                cell_rect.left,
                                cell_rect.top,
                                cell_rect.right,
                                cell_rect.top + border,
                            ),
                            border_color,
                        );
                    }
                    let draw_left = if ci == 0 {
                        borders.left
                    } else {
                        borders.inner_v
                    };
                    if draw_left {
                        list.rect(
                            Rect::new(
                                cell_rect.left,
                                cell_rect.top,
                                cell_rect.left + border,
                                cell_rect.bottom,
                            ),
                            border_color,
                        );
                    }
                    if ci + 1 == cols && borders.right {
                        list.rect(
                            Rect::new(
                                cell_rect.right - border,
                                cell_rect.top,
                                cell_rect.right,
                                cell_rect.bottom,
                            ),
                            border_color,
                        );
                    }
                    if draw_bottom {
                        list.rect(
                            Rect::new(
                                cell_rect.left,
                                cell_rect.bottom - border,
                                cell_rect.right,
                                cell_rect.bottom,
                            ),
                            border_color,
                        );
                    }
                    let text_rect = Rect::new(
                        cell_rect.left + padding + 4.0,
                        cell_rect.top + padding,
                        cell_rect.right - padding - 4.0,
                        cell_rect.bottom - padding - border,
                    );
                    if !text_rect.is_empty() {
                        list.push_clip(text_rect);
                        let mut row_y = text_rect.top;
                        for row in &cell.lines {
                            if let Some(img) = &row.image {
                                let image_x = match cell.align {
                                    crate::ui::draw::Align::Center => {
                                        text_rect.left
                                            + ((text_rect.width() - img.width) / 2.0).max(0.0)
                                    }
                                    crate::ui::draw::Align::Trailing => {
                                        (text_rect.right - img.width).max(text_rect.left)
                                    }
                                    crate::ui::draw::Align::Leading => text_rect.left,
                                };
                                let frame =
                                    Rect::from_size(image_x, row_y + 2.0, img.width, img.height);
                                list.image_rotated(
                                    frame,
                                    resolve_image_src(&img.src, base_dir),
                                    img.alt.clone(),
                                    0,
                                );
                            } else {
                                let row_width = row
                                    .runs
                                    .iter()
                                    .map(|run| text::run_width(run, TextStyle::Table))
                                    .sum::<f32>();
                                let row_start_x = match cell.align {
                                    crate::ui::draw::Align::Center => {
                                        text_rect.left
                                            + ((text_rect.width() - row_width) / 2.0).max(0.0)
                                    }
                                    crate::ui::draw::Align::Trailing => {
                                        (text_rect.right - row_width).max(text_rect.left)
                                    }
                                    crate::ui::draw::Align::Leading => text_rect.left,
                                };
                                let row_rect = Rect::new(
                                    row_start_x,
                                    row_y,
                                    text_rect.right,
                                    row_y + row.height,
                                );
                                let mut cx = row_start_x;
                                for (run_index, run) in row.runs.iter().enumerate() {
                                    if run.text.is_empty() {
                                        continue;
                                    }
                                    let w = text::run_width(run, TextStyle::Table);
                                    if matches!(run.emphasis, Emphasis::Image { .. }) {
                                        if let Some(desc) = row
                                            .inline_images
                                            .iter()
                                            .find(|item| item.run == run_index)
                                        {
                                            if let Some(frame) = inline_image_run_frame(
                                                &row.runs,
                                                TextStyle::Table,
                                                run_index,
                                                row_rect,
                                            ) {
                                                list.image_rotated(
                                                    frame,
                                                    resolve_image_src(&desc.image.src, base_dir),
                                                    desc.image.alt.clone(),
                                                    0,
                                                );
                                            }
                                        }
                                        cx += w;
                                        continue;
                                    }
                                    let color = if run.emphasis.is_link() {
                                        match run.emphasis {
                                            Emphasis::Styled { fg: Some(fg), .. } => fg,
                                            _ => p.accent,
                                        }
                                    } else {
                                        table_text_color
                                    };
                                    list.text_run(
                                        Rect::new(cx, row_y, text_rect.right, row_y + row.height),
                                        run.text.clone(),
                                        TextStyle::Table,
                                        color,
                                        crate::ui::draw::Align::Leading,
                                        run.emphasis,
                                    );
                                    cx += w;
                                }
                            }
                            row_y += row.height;
                        }
                        list.pop_clip();
                    }
                }
                list.pop_clip();
                continue;
            }
            Decoration::Image => {
                let frame = image_frame(line, area, scroll);
                let src = line.runs.get(1).map(|r| r.text.as_str()).unwrap_or("");
                let alt = line
                    .runs
                    .first()
                    .map(|r| r.text.clone())
                    .unwrap_or_default();
                // Layout already preserves the natural aspect ratio and only
                // enlarges an image when its stored width explicitly asks for it.
                list.image_rotated(frame, resolve_image_src(src, base_dir), alt, 0);
                continue;
            }
            Decoration::None | Decoration::FootnoteDefinition => {}
        }

        let preferences = crate::ui::editor_preferences::current();
        if notebook_mode && line.visible_start != usize::MAX && line.style != TextStyle::Table {
            // 横线属于整行写作区域，不跟随居中/右对齐文字或列表符号偏移。
            // 容器内仍限制在正文边界，滚动到容器中部时也复用上方补绘的标题。
            let (left, right) = notebook_containers
                .last()
                .map(|(_, left, right)| (*left, *right))
                .unwrap_or((origin_x, notebook_right));
            crate::ui::notebook::paint_rule_for_line(
                list,
                Rect::new(left, y, right, y + line.height),
                rect.left,
                &line.runs,
                line.style,
                line.decoration == Decoration::HeadingUnderline,
                preferences.notebook_line_style,
                p,
            );
        }
        let is_heading = matches!(
            line.style,
            TextStyle::Heading1
                | TextStyle::Heading2
                | TextStyle::Heading3
                | TextStyle::Heading4
                | TextStyle::Heading5
                | TextStyle::Heading6
        );
        let color = if line.decoration == Decoration::FootnoteDefinition {
            p.muted
        } else if matches!(line.decoration, Decoration::QuoteBar { .. }) {
            preferences.quote_text_color.unwrap_or(p.muted)
        } else if let Decoration::Callout {
            kind, header: true, ..
        } = line.decoration
        {
            kind.accent(p)
        } else if is_heading {
            preferences.heading_text_color.unwrap_or(p.foreground)
        } else {
            preferences.document_text_color.unwrap_or(p.foreground)
        };
        // 任务勾选框：画成真正的方框（TipTap 的 TaskItem 是 `<input type=checkbox>`），
        // 未勾选是灰边框，勾选是 accent 底 + 白勾
        if line.visible_start == usize::MAX
            && line.runs.len() == 1
            && matches!(line.runs[0].text.as_str(), "☐" | "☑")
        {
            let checked = line.runs[0].text == "☑";
            let size = CHECKBOX_SIZE.min(line.height);
            let box_rect = Rect::new(
                x,
                y + (line.height - size) / 2.0,
                x + size,
                y + (line.height + size) / 2.0,
            );
            list.checkbox(box_rect, checked, p);
            continue;
        }
        // 逐 run 绘制并按已画宽度推进 x 坐标，保证同行内粗体与正文的衔接连续
        let mut run_x = rect.left;
        for (run_index, run) in line.runs.iter().enumerate() {
            if run.text.is_empty() {
                continue;
            }
            let w = text::measure_runs(std::slice::from_ref(run), line.style);
            if matches!(run.emphasis, Emphasis::Image { .. }) {
                if let Some(desc) = line.inline_images.iter().find(|item| item.run == run_index) {
                    if let Some(frame) =
                        inline_image_run_frame(&line.runs, line.style, run_index, rect)
                    {
                        list.image_rotated(
                            frame,
                            resolve_image_src(&desc.image.src, base_dir),
                            desc.image.alt.clone(),
                            0,
                        );
                    }
                }
                run_x += w;
                continue;
            }
            if matches!(run.emphasis, Emphasis::Progress(_)) {
                let frame = Rect::new(run_x, rect.top, (run_x + w).min(area.right), rect.bottom);
                let preview = progress_preview
                    .filter(|&(row, column, _)| row == index && column == run_index)
                    .map(|(_, _, percent)| format!("{percent}%"));
                crate::ui::document_progress::paint(
                    list,
                    frame,
                    preview.as_deref().unwrap_or(&run.text),
                    p,
                );
                run_x += w;
                continue;
            }
            // 链接：`text-accent underline`
            let run_color = if run.emphasis == Emphasis::Footnote {
                p.accent
            } else if run.emphasis.is_link() {
                match run.emphasis {
                    Emphasis::Styled { fg: Some(fg), .. } => fg,
                    _ => p.accent,
                }
            } else if line.visible_start == usize::MAX
                && line.decoration != Decoration::FootnoteDefinition
            {
                preferences.list_marker_color.unwrap_or(color)
            } else {
                color
            };
            list.text_run(
                Rect::new(run_x, rect.top, (run_x + w).min(rect.right), rect.bottom),
                run.text.clone(),
                line.style,
                run_color,
                crate::ui::draw::Align::Leading,
                run.emphasis,
            );
            if run.emphasis.is_link() {
                let baseline = rect.top + (line.height + line.style.font_size()) / 2.0 + 2.0;
                list.hline(run_x, (run_x + w).min(rect.right), baseline, run_color);
            }
            run_x += w;
            if run_x >= rect.right {
                break;
            }
        }
    }

    list.pop_clip();
}

/// 块级卡片（代码块、表格、图片）的宽度：内容宽，且不超过限宽。
pub fn card_width(area: Rect) -> f32 {
    content_width(area).min(max_line_width())
}

/// 给一个未换行的代码块计算可横向滚动的最大距离。
pub fn code_horizontal_overflow(layout: &Layout, block: usize, width: f32) -> f32 {
    if crate::ui::editor_preferences::current().code_wrap {
        return 0.0;
    }
    let lines = layout
        .lines_for_block(block)
        .iter()
        .filter(|line| {
            line.block == block && matches!(line.decoration, Decoration::CodeBackground { .. })
        })
        .collect::<Vec<_>>();
    let number_of_lines = lines
        .iter()
        .filter_map(|line| match line.decoration {
            Decoration::CodeBackground { line_number } => line_number,
            _ => None,
        })
        .max()
        .unwrap_or(1);
    let visible = (width - code_pad_x() * 2.0 - code_line_number_width(number_of_lines)).max(1.0);
    let full = lines
        .iter()
        .map(|line| {
            line.runs
                .iter()
                .map(|run| text::measure(&run.text, line.style))
                .sum::<f32>()
        })
        .fold(0.0, f32::max);
    (full - visible).max(0.0)
}

/// 代码文字可见区，坐标相对画布。留出行号栏、卡片内边距和底部滚动条，
/// 供指针命中和选区、光标裁剪共用。
pub fn code_body_rect(layout: &Layout, block: usize, area: Rect, scroll: f32) -> Option<Rect> {
    if area.is_empty() {
        return None;
    }
    let header = layout
        .lines_for_block(block)
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeHeader { .. }))?;
    let Decoration::CodeHeader {
        body_lines,
        collapsed: false,
    } = header.decoration
    else {
        return None;
    };

    let card_left = area.left + padding_x();
    let card_width = card_width(area);
    let line_number_width = code_line_number_width_for_block(layout, block);
    let left = card_left + code_pad_x() + line_number_width;
    let right = card_left + card_width - code_pad_x();
    let top = area.top + header.y - scroll + code_header_height() + code_pad_y();
    let height = body_lines.max(1) as f32 * TextStyle::DocumentMono.line_height();
    let rect = Rect::new(left, top, right, top + height);
    (!rect.is_empty()).then_some(rect)
}

/// 未换行代码块的滚动条轨道、滑块和最大滚动距离。绘制与命中使用同一几何。
pub fn code_scrollbar(
    layout: &Layout,
    block: usize,
    area: Rect,
    scroll: f32,
) -> Option<(Rect, Rect, f32)> {
    if area.is_empty() || crate::ui::editor_preferences::current().code_wrap {
        return None;
    }
    let header = layout
        .lines_for_block(block)
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeHeader { .. }))?;
    let Decoration::CodeHeader {
        body_lines,
        collapsed: false,
    } = header.decoration
    else {
        return None;
    };

    let max = code_horizontal_overflow(layout, block, card_width(area));
    if max <= 0.0 {
        return None;
    }
    let line_number_width = code_line_number_width_for_block(layout, block);
    let visible = (card_width(area) - code_pad_x() * 2.0 - line_number_width).max(1.0);
    let full = visible + max;

    let block_lines = layout.lines_for_block(block);
    let normal_x = code_pad_x() + line_number_width;
    let offset = block_lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeBackground { .. }))
        .map(|line| (normal_x - line.x).max(0.0))
        .unwrap_or(0.0)
        .min(max);

    let card_left = area.left + padding_x();
    let card_right = card_left + card_width(area);
    let card_bottom = area.top + header.y - scroll + code_card_height(body_lines);
    let track = Rect::new(
        card_left + code_pad_x(),
        card_bottom - 11.0,
        card_right - code_pad_x(),
        card_bottom - 4.0,
    );
    if track.is_empty() {
        return None;
    }
    let thumb_width = (track.width() * visible / full)
        .max(24.0)
        .min(track.width());
    let thumb = Rect::from_size(
        track.left + offset / max * (track.width() - thumb_width),
        track.top,
        thumb_width,
        track.height(),
    );
    Some((track, thumb, max))
}

/// 内容区可用宽度（扣掉左右留白）。
pub fn content_width(area: Rect) -> f32 {
    let l = crate::ui::editor_preferences::current();
    (area.width() - l.padding_left - l.padding_right)
        .max(40.0)
        .min(max_line_width())
}

/// 滚动上界。滚过头会露出一片空白，夹住它。
#[cfg(test)]
pub fn max_scroll(doc: &Layout, area: Rect) -> f32 {
    ScrollState::new(doc.height, area.height()).max_offset()
}
