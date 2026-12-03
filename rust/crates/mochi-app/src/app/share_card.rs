//! 墨池分享长图 / 知识卡片（基于 `pulldown-cmark` AST、ISO/IEC 18004 真二维码与离屏 Direct2D 渲染器）。

use std::path::Path;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::gfx::Renderer;
use crate::ui::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    qr::{self, QrMatrix},
    text,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareCardTheme {
    RicePaper,
    Inkstone,
    FrostedGlass,
    PineMist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareCardPalette {
    pub outer_bg: u32,
    pub card_bg: u32,
    pub card_border: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub quote_bg: u32,
}

impl ShareCardTheme {
    pub const ALL: [Self; 4] = [
        Self::RicePaper,
        Self::Inkstone,
        Self::FrostedGlass,
        Self::PineMist,
    ];

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::RicePaper)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::RicePaper => "宣纸白",
            Self::Inkstone => "砚池黑",
            Self::FrostedGlass => "磨砂玻璃",
            Self::PineMist => "松烟青",
        }
    }

    pub fn palette(self) -> ShareCardPalette {
        match self {
            Self::RicePaper => ShareCardPalette {
                outer_bg: 0xEFEAE0,
                card_bg: 0xFAF7F0,
                card_border: 0xDDD4C4,
                fg: 0x1F1D1A,
                muted: 0x7A7267,
                accent: 0x9C4A2F,
                quote_bg: 0xF1ECE1,
            },
            Self::Inkstone => ShareCardPalette {
                outer_bg: 0x111215,
                card_bg: 0x1A1C21,
                card_border: 0x2D313B,
                fg: 0xEAECEF,
                muted: 0x9299A6,
                accent: 0xD9A76A,
                quote_bg: 0x22252C,
            },
            Self::FrostedGlass => ShareCardPalette {
                outer_bg: 0xDCE5EE,
                card_bg: 0xF5F8FB,
                card_border: 0xC5D4E2,
                fg: 0x1A2430,
                muted: 0x627384,
                accent: 0x3A6EA5,
                quote_bg: 0xEAF0F6,
            },
            Self::PineMist => ShareCardPalette {
                outer_bg: 0xE2EAE6,
                card_bg: 0xF6FAF7,
                card_border: 0xC7D7CE,
                fg: 0x1A2B24,
                muted: 0x5E756B,
                accent: 0x2D6A4F,
                quote_bg: 0xEBF3EE,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CardBlock {
    Heading(String),
    Paragraph(String),
    ListItem(String),
    Code(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardContent {
    pub(crate) quote: Option<String>,
    pub(crate) blocks: Vec<CardBlock>,
}

/// 基于 `pulldown-cmark` AST 提取知识卡片结构，过滤 YAML Frontmatter 并正确解包链接、代码与任务列表。
pub(crate) fn extract_card_content(markdown: &str) -> CardContent {
    let opts = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;

    let mut quote: Option<String> = None;
    let mut blocks: Vec<CardBlock> = Vec::new();
    let mut in_metadata = false;
    let mut in_blockquote = 0usize;
    let mut in_heading = false;
    let mut in_code_block = false;
    let mut in_item = false;
    let mut quote_buf = String::new();
    let mut buf = String::new();

    let push_clean = |target: &mut String, piece: &str| {
        if piece.is_empty() {
            return;
        }
        target.push_str(piece);
    };

    for event in Parser::new_ext(markdown, opts) {
        if blocks.len() >= 12 {
            break;
        }
        match event {
            Event::Start(Tag::MetadataBlock(_)) => {
                in_metadata = true;
            }
            Event::End(TagEnd::MetadataBlock(_)) => {
                in_metadata = false;
            }
            _ if in_metadata => {}
            Event::Start(Tag::BlockQuote(_)) => {
                in_blockquote += 1;
                if in_blockquote == 1 {
                    quote_buf.clear();
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if in_blockquote == 1 {
                    let clean = collapse_inline_whitespace(&quote_buf);
                    if !clean.is_empty() {
                        if quote.is_none() {
                            quote = Some(clean);
                        } else {
                            blocks.push(CardBlock::Paragraph(format!("“{clean}”")));
                        }
                    }
                    quote_buf.clear();
                }
                in_blockquote = in_blockquote.saturating_sub(1);
            }
            Event::Start(Tag::Heading { level, .. }) if in_blockquote == 0 => {
                let _ = level == HeadingLevel::H1;
                in_heading = true;
                buf.clear();
            }
            Event::End(TagEnd::Heading(_)) if in_blockquote == 0 => {
                in_heading = false;
                let clean = collapse_inline_whitespace(&buf);
                if !clean.is_empty() {
                    blocks.push(CardBlock::Heading(clean));
                }
                buf.clear();
            }
            Event::Start(Tag::CodeBlock(_)) if in_blockquote == 0 => {
                in_code_block = true;
                buf.clear();
            }
            Event::End(TagEnd::CodeBlock) if in_blockquote == 0 => {
                in_code_block = false;
                let trimmed = buf
                    .lines()
                    .take(6)
                    .map(str::trim_end)
                    .collect::<Vec<_>>()
                    .join("\n");
                let trimmed = trimmed.trim().to_owned();
                if !trimmed.is_empty() {
                    blocks.push(CardBlock::Code(trimmed));
                }
                buf.clear();
            }
            Event::Start(Tag::Item) if in_blockquote == 0 => {
                in_item = true;
                buf.clear();
            }
            Event::End(TagEnd::Item) if in_blockquote == 0 => {
                in_item = false;
                let clean = collapse_inline_whitespace(&buf);
                if !clean.is_empty() {
                    blocks.push(CardBlock::ListItem(clean));
                }
                buf.clear();
            }
            Event::Start(Tag::Paragraph) if in_blockquote == 0 && !in_item => {
                buf.clear();
            }
            Event::End(TagEnd::Paragraph) if in_blockquote == 0 && !in_item => {
                let clean = collapse_inline_whitespace(&buf);
                if !clean.is_empty() && !clean.starts_with(":::") {
                    blocks.push(CardBlock::Paragraph(clean));
                }
                buf.clear();
            }
            Event::End(TagEnd::Paragraph) if in_blockquote > 0 => {
                if !quote_buf.is_empty() {
                    quote_buf.push(' ');
                }
            }
            Event::TaskListMarker(checked) => {
                let target = if in_blockquote > 0 {
                    &mut quote_buf
                } else {
                    &mut buf
                };
                push_clean(target, if checked { "☑ " } else { "☐ " });
            }
            Event::Text(t) => {
                let target = if in_blockquote > 0 {
                    &mut quote_buf
                } else {
                    &mut buf
                };
                push_clean(target, &t);
            }
            Event::Code(c) => {
                let target = if in_blockquote > 0 {
                    &mut quote_buf
                } else {
                    &mut buf
                };
                push_clean(target, &c);
            }
            Event::SoftBreak | Event::HardBreak => {
                let target = if in_blockquote > 0 {
                    &mut quote_buf
                } else {
                    &mut buf
                };
                if in_code_block {
                    target.push('\n');
                } else {
                    target.push(' ');
                }
            }
            _ => {
                let _ = in_heading;
            }
        }
    }

    if blocks.is_empty() && quote.is_none() {
        blocks.push(CardBlock::Paragraph("（暂无正文内容）".to_owned()));
    }
    CardContent { quote, blocks }
}

fn collapse_inline_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

/// 编码分享深链二维码（遵循 ISO/IEC 18004 标准，可由手机相机与扫码器直接识别）。
pub fn encode_share_qr(deep_link: &str) -> Option<QrMatrix> {
    if deep_link.trim().is_empty() {
        return None;
    }
    qr::encode(deep_link).or_else(|| {
        // 分享链接无法编码时，尝试为 `inkcove://open` 生成二维码。
        qr::encode("inkcove://open")
    })
}

/// 在导出任务内持有离屏渲染器，所有 COM 接口在任务返回前释放。
pub fn render_share_card_png(
    title: &str,
    markdown: &str,
    theme: ShareCardTheme,
    deep_link: &str,
    output_path: &Path,
) -> anyhow::Result<Vec<u8>> {
    let mut renderer = Renderer::new()?;
    render_share_card_with_renderer(
        &mut renderer,
        title,
        markdown,
        theme,
        deep_link,
        output_path,
    )
}

pub fn render_share_card_with_renderer(
    renderer: &mut Renderer,
    title: &str,
    markdown: &str,
    theme: ShareCardTheme,
    deep_link: &str,
    output_path: &Path,
) -> anyhow::Result<Vec<u8>> {
    let p = theme.palette();
    let content = extract_card_content(markdown);
    let card_w = 720.0_f32;
    let outer_pad = 32.0_f32;
    let inner_pad = 36.0_f32;
    let text_w = card_w - (outer_pad + inner_pad) * 2.0;

    let mut quote_lines: Vec<String> = Vec::new();
    if let Some(q) = &content.quote {
        for wrapped in text::wrap_source(q, TextStyle::Document, text_w - 28.0) {
            let line: String = wrapped.into_iter().map(|r| r.text).collect();
            if !line.trim().is_empty() {
                quote_lines.push(line);
            }
        }
        quote_lines.truncate(4);
    }

    struct LayoutBlock {
        style: TextStyle,
        color: u32,
        code_box: bool,
        lines: Vec<String>,
    }

    let mut rendered_blocks: Vec<LayoutBlock> = Vec::new();
    let mut total_lines = 0usize;
    for block in &content.blocks {
        if total_lines >= 28 {
            break;
        }
        let (raw, style, color, code_box, prefix) = match block {
            CardBlock::Heading(t) => (t.as_str(), TextStyle::Label, p.accent, false, ""),
            CardBlock::Paragraph(t) => (t.as_str(), TextStyle::Document, p.fg, false, ""),
            CardBlock::ListItem(t) => (t.as_str(), TextStyle::Document, p.fg, false, "• "),
            CardBlock::Code(t) => (t.as_str(), TextStyle::Mono, p.fg, true, ""),
        };
        let composed = if prefix.is_empty() {
            raw.to_owned()
        } else {
            format!("{prefix}{raw}")
        };
        let wrap_w = if code_box { text_w - 24.0 } else { text_w };
        let mut lines = Vec::new();
        for src_line in composed.lines() {
            for wrapped in text::wrap_source(src_line, style, wrap_w) {
                let line: String = wrapped.into_iter().map(|r| r.text).collect();
                if !line.trim().is_empty() {
                    lines.push(line);
                    total_lines += 1;
                    if total_lines >= 28 {
                        break;
                    }
                }
            }
            if total_lines >= 28 {
                break;
            }
        }
        if !lines.is_empty() {
            rendered_blocks.push(LayoutBlock {
                style,
                color,
                code_box,
                lines,
            });
        }
    }

    let doc_line_h = TextStyle::Document.line_height().clamp(24.0, 44.0);
    let code_line_h = TextStyle::Mono.line_height().clamp(20.0, 34.0);
    let quote_h = if quote_lines.is_empty() {
        0.0
    } else {
        quote_lines.len() as f32 * doc_line_h + 28.0
    };
    let body_h: f32 = rendered_blocks
        .iter()
        .map(|b| {
            let lh = if b.code_box { code_line_h } else { doc_line_h };
            b.lines.len() as f32 * lh + if b.code_box { 24.0 } else { 12.0 }
        })
        .sum();
    let heading_h = TextStyle::Heading1.line_height().clamp(34.0, 64.0);
    let header_h = 60.0 + heading_h;

    let qr = encode_share_qr(deep_link);
    // 二维码四周留出四个模块宽的静区，每个模块按整数像素绘制。
    let qr_outer_box = qr
        .as_ref()
        .map(|m| {
            let total_modules = (m.size() + 8) as f32;
            let cell = (112.0 / total_modules).floor().max(2.0);
            total_modules * cell
        })
        .unwrap_or(0.0);
    let footer_content_h = qr_outer_box.max(72.0);
    let footer_h = footer_content_h + 36.0;

    let card_h = (inner_pad * 2.0 + header_h + quote_h + body_h + footer_h).clamp(520.0, 2200.0);
    let total_h = card_h + outer_pad * 2.0;

    let mut list = DrawList::default();
    let card_rect = Rect::from_size(outer_pad, outer_pad, card_w - outer_pad * 2.0, card_h);
    list.rounded_rect(card_rect, 16.0, p.card_bg);
    list.rounded_border(card_rect, 16.0, p.card_border);

    let x = card_rect.left + inner_pad;
    let mut y = card_rect.top + inner_pad;

    list.text(
        Rect::from_size(x, y, text_w, 20.0),
        format!("Inkcove · 知识卡片 · {}", theme.label()),
        TextStyle::Caption,
        p.accent,
    );
    y += 28.0;
    list.text(
        Rect::from_size(x, y, text_w, heading_h),
        title,
        TextStyle::Heading1,
        p.fg,
    );
    y += heading_h + 10.0;
    list.rect(Rect::from_size(x, y, 48.0, 3.0), p.accent);
    y += 22.0;

    let body_limit_y = card_rect.bottom - inner_pad - footer_content_h - 24.0;

    if !quote_lines.is_empty() {
        let q_rect = Rect::from_size(x, y, text_w, quote_h - 10.0);
        list.rounded_rect(q_rect, 8.0, p.quote_bg);
        list.rect(
            Rect::from_size(
                q_rect.left + 10.0,
                q_rect.top + 10.0,
                3.0,
                q_rect.height() - 20.0,
            ),
            p.accent,
        );
        let mut qy = q_rect.top + 10.0;
        for line in &quote_lines {
            list.text(
                Rect::from_size(q_rect.left + 22.0, qy, text_w - 30.0, doc_line_h),
                line,
                TextStyle::Document,
                p.fg,
            );
            qy += doc_line_h;
        }
        y += quote_h + 6.0;
    }

    for block in &rendered_blocks {
        let lh = if block.code_box {
            code_line_h
        } else {
            doc_line_h
        };
        if block.code_box {
            let box_h = block.lines.len() as f32 * lh + 16.0;
            if y + box_h > body_limit_y {
                break;
            }
            let rect = Rect::from_size(x, y, text_w, box_h);
            list.rounded_rect(rect, 6.0, p.quote_bg);
            let mut cy = rect.top + 8.0;
            for line in &block.lines {
                list.text(
                    Rect::from_size(rect.left + 12.0, cy, text_w - 24.0, lh),
                    line,
                    block.style,
                    block.color,
                );
                cy += lh;
            }
            y += box_h + 10.0;
        } else {
            for line in &block.lines {
                if y + lh > body_limit_y {
                    break;
                }
                list.text(
                    Rect::from_size(x, y, text_w, lh),
                    line,
                    block.style,
                    block.color,
                );
                y += lh;
            }
            y += 10.0;
        }
    }

    let footer_y = card_rect.bottom - inner_pad - footer_content_h;
    list.rect(
        Rect::from_size(x, footer_y - 14.0, text_w, 1.0),
        p.card_border,
    );
    let footer_text_w = if qr_outer_box > 0.0 {
        (text_w - qr_outer_box - 20.0).max(120.0)
    } else {
        text_w
    };
    let text_base_y = footer_y + ((footer_content_h - 48.0) * 0.5).max(0.0);
    list.text(
        Rect::from_size(x, text_base_y, footer_text_w, 22.0),
        "扫码或通过 inkcove:// 回到原文",
        TextStyle::Label,
        p.fg,
    );
    list.text(
        Rect::from_size(x, text_base_y + 26.0, footer_text_w, 20.0),
        deep_link,
        TextStyle::Caption,
        p.muted,
    );

    if let Some(qr) = &qr {
        let total_modules = (qr.size() + 8) as f32;
        let cell = (qr_outer_box / total_modules).floor().max(2.0);
        let box_px = total_modules * cell;
        let qr_box_x = (card_rect.right - inner_pad - box_px).floor();
        let qr_box_y = footer_y.floor();
        // 纯白静区底板（四周完整 4 模块静区）
        list.rounded_rect(
            Rect::from_size(qr_box_x, qr_box_y, box_px, box_px),
            4.0,
            0xFFFFFF,
        );
        let modules_x = qr_box_x + 4.0 * cell;
        let modules_y = qr_box_y + 4.0 * cell;
        for ry in 0..qr.size() {
            for rx in 0..qr.size() {
                if qr.get(rx, ry) {
                    list.rect(
                        Rect::from_size(
                            modules_x + rx as f32 * cell,
                            modules_y + ry as f32 * cell,
                            cell,
                            cell,
                        ),
                        0x000000,
                    );
                }
            }
        }
    }

    let snapshot = renderer.prepare_snapshot(card_w as u32, total_h.ceil() as u32, 96.0)?;
    renderer.render_snapshot(p.outer_bg, &list)?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    renderer.save_snapshot(&snapshot, output_path)?;
    Ok(std::fs::read(output_path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_card_ast_markdown_and_iso_qr_matrix() {
        for (idx, theme) in ShareCardTheme::ALL.iter().enumerate() {
            assert_eq!(ShareCardTheme::from_index(idx), *theme);
            let p = theme.palette();
            assert_ne!(p.outer_bg, p.fg);
            assert_ne!(p.card_bg, p.fg);
        }

        let md = "---\ntitle: secret\ntags: [a, b]\n---\n# 章节标题\n\n> 墨池金句摘录\n\n欢迎访问 [墨池官网](https://inkcove.com) 并运行 `cargo test`。\n\n- [x] 已完成真二维码\n- [ ] 待办事项\n";
        let content = extract_card_content(md);
        assert_eq!(content.quote.as_deref(), Some("墨池金句摘录"));
        assert_eq!(
            content.blocks,
            vec![
                CardBlock::Heading("章节标题".into()),
                CardBlock::Paragraph("欢迎访问 墨池官网 并运行 cargo test。".into()),
                CardBlock::ListItem("☑ 已完成真二维码".into()),
                CardBlock::ListItem("☐ 待办事项".into()),
            ]
        );

        let qr = encode_share_qr("inkcove://open?path=notes/hello.md").expect("valid QR");
        assert!(qr.size() >= 29);
        assert!(qr.get(0, 0));
        assert!(qr.get(3, 3));
        assert!(!qr.get(1, 1));
    }
}
