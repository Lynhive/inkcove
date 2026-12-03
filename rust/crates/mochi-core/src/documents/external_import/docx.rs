//! 原生 `.docx`（OOXML）转 Markdown 及内嵌图片提取器（纯 Rust `zip` + `quick-xml` 实现）。

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use sha2::{Digest, Sha256};

use super::{
    available_path_for_name,
    notion::{sanitize_segment, strip_notion_uuid_stem},
    write_new, Report,
};

const MAX_DOCX_COMPRESSED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_DOCX_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DOCX_ENTRIES: usize = 10_000;

#[derive(Debug, Clone)]
struct RelEntry {
    target: String,
    is_external: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParagraphSemantic {
    Normal,
    Heading(u8),
    Quote,
    CodeBlock,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RunFormat {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InlinePiece {
    Text {
        text: String,
        fmt: RunFormat,
        link_url: Option<String>,
    },
    Image {
        rel_id: String,
    },
}

#[derive(Debug, Clone, Default)]
struct ParsedParagraph {
    style_id: Option<String>,
    outline_lvl: Option<u8>,
    list_info: Option<(String, u32)>,
    pieces: Vec<InlinePiece>,
}

struct RenderCtx<'a> {
    rels: &'a HashMap<String, RelEntry>,
    para_styles: &'a HashMap<String, ParagraphSemantic>,
    char_code_styles: &'a HashMap<String, bool>,
    numbering: &'a HashMap<(String, u32), bool>,
    archive_entries: &'a HashMap<String, Vec<u8>>,
    dest_dir: &'a Path,
    extracted_images: HashMap<String, String>,
    report: &'a mut Report,
}

#[derive(Default)]
struct WalkState {
    in_paragraph: bool,
    cur_para: ParsedParagraph,
    in_ppr: bool,
    in_num_pr: bool,
    pending_num_id: Option<String>,
    pending_ilvl: Option<u32>,
    in_run: bool,
    in_rpr: bool,
    cur_run_fmt: RunFormat,
    cur_run_text: String,
    in_wt: bool,
    hyperlink_stack: Vec<Option<String>>,
}

/// 将单个 `.docx` 文件转换为 `<clean_stem>.md`，并将内嵌图片提取至 `<target_dir>/assets/`。
pub(super) fn import_docx_file(
    source: &Path,
    target_dir: &Path,
    report: &mut Report,
) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(source)
        .with_context(|| format!("无法读取 DOCX 文件 {}", source.display()))?;
    ensure!(
        meta.len() <= MAX_DOCX_COMPRESSED_BYTES,
        "DOCX 超过 128 MiB 上限"
    );
    let raw_bytes = fs::read(source)?;

    let raw_stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "文档".to_owned());
    let clean_stem = sanitize_segment(&strip_notion_uuid_stem(&raw_stem, false).0);
    let dest_md = available_path_for_name(target_dir, &format!("{clean_stem}.md"), false)?;

    let markdown = convert_docx_bytes_to_markdown(&raw_bytes, target_dir, report)?;
    write_new(&dest_md, markdown.as_bytes())?;
    if crate::script_security::file_contains_script(&dest_md) {
        report.script_documents.push(dest_md.clone());
    }
    Ok(dest_md)
}

/// 将内存中的 `.docx` 字节流解析为干净的 GFM Markdown，并把媒体资源落盘至 `dest_dir/assets/`。
pub(super) fn convert_docx_bytes_to_markdown(
    bytes: &[u8],
    dest_dir: &Path,
    report: &mut Report,
) -> Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("无效的 DOCX 压缩包")?;
    ensure!(archive.len() <= MAX_DOCX_ENTRIES, "DOCX 内部文件数量超限");

    let mut total_uncompressed = 0u64;
    let mut entries: HashMap<String, Vec<u8>> = HashMap::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).context("读取 DOCX 条目失败")?;
        ensure!(!entry.is_symlink(), "拒绝含符号链接的 DOCX");
        if entry.is_dir() {
            continue;
        }
        let norm_name = normalize_docx_entry_name(entry.name())?;
        if norm_name.is_empty() {
            continue;
        }
        let remaining = MAX_DOCX_UNCOMPRESSED_BYTES
            .checked_sub(total_uncompressed)
            .filter(|&rem| entry.size() <= rem)
            .context("DOCX 解压总大小超过 256 MiB 上限")?;
        let mut buf = Vec::new();
        entry.take(remaining + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() as u64 <= remaining, "DOCX 解压大小超限");
        total_uncompressed += buf.len() as u64;
        entries.insert(norm_name, buf);
    }

    let document_xml = std::str::from_utf8(
        entries
            .get("word/document.xml")
            .context("DOCX 缺少 word/document.xml")?,
    )
    .context("word/document.xml 不是有效 UTF-8")?;

    let rels = entries
        .get("word/_rels/document.xml.rels")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_relationships)
        .unwrap_or_default();
    let (para_styles, char_code_styles) = entries
        .get("word/styles.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_styles)
        .unwrap_or_default();
    let numbering = entries
        .get("word/numbering.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_numbering)
        .unwrap_or_default();

    let mut ctx = RenderCtx {
        rels: &rels,
        para_styles: &para_styles,
        char_code_styles: &char_code_styles,
        numbering: &numbering,
        archive_entries: &entries,
        dest_dir,
        extracted_images: HashMap::new(),
        report,
    };
    render_document_xml(document_xml, &mut ctx)
}

fn normalize_docx_entry_name(raw: &str) -> Result<String> {
    let normalized = crate::paths::to_forward_slashes(raw);
    let mut parts = Vec::new();
    for seg in normalized.trim_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => bail!("拒绝路径穿越 DOCX 条目：{raw}"),
            other => parts.push(other),
        }
    }
    Ok(parts.join("/"))
}

fn parse_relationships(xml: &str) -> HashMap<String, RelEntry> {
    let mut map = HashMap::new();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e)
                if local_name(e.name().as_ref()).eq_ignore_ascii_case(b"Relationship") =>
            {
                if let (Some(id), Some(target)) = (attr_value(&e, b"Id"), attr_value(&e, b"Target"))
                {
                    let is_external = attr_value(&e, b"TargetMode")
                        .is_some_and(|m| m.eq_ignore_ascii_case("External"));
                    map.insert(
                        id,
                        RelEntry {
                            target,
                            is_external,
                        },
                    );
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

fn parse_styles(xml: &str) -> (HashMap<String, ParagraphSemantic>, HashMap<String, bool>) {
    let (mut para_styles, mut char_code_styles) = (HashMap::new(), HashMap::new());
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let (mut cur_id, mut cur_type, mut cur_name, mut cur_outline, mut cur_mono) =
        (None, None, None, None, false);

    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) if local_name(e.name().as_ref()) == b"style" => {
                cur_id = attr_value(&e, b"styleId");
                cur_type = attr_value(&e, b"type");
                cur_name = None;
                cur_outline = None;
                cur_mono = false;
            }
            Event::Start(e) | Event::Empty(e) if cur_id.is_some() => {
                match local_name(e.name().as_ref()) {
                    b"name" => cur_name = attr_value(&e, b"val"),
                    b"outlineLvl" => {
                        cur_outline = attr_value(&e, b"val")
                            .and_then(|v| v.parse::<u8>().ok())
                            .map(|l| l.saturating_add(1).clamp(1, 6));
                    }
                    b"rFonts" => {
                        cur_mono |= [b"ascii".as_slice(), b"hAnsi".as_slice()]
                            .iter()
                            .filter_map(|k| attr_value(&e, k))
                            .any(|f| is_monospace_font(&f));
                    }
                    _ => {}
                }
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"style" => {
                if let Some(sid) = cur_id.take() {
                    let stype = cur_type.take().unwrap_or_default();
                    let sname = cur_name.take().unwrap_or_default();
                    if stype.eq_ignore_ascii_case("character") {
                        if cur_mono || is_code_style_label(&sid, &sname) {
                            char_code_styles.insert(sid, true);
                        }
                    } else {
                        let sem =
                            classify_paragraph_style(&sid, &sname, cur_outline.take(), cur_mono);
                        if sem != ParagraphSemantic::Normal {
                            para_styles.insert(sid, sem);
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    (para_styles, char_code_styles)
}

fn classify_paragraph_style(
    style_id: &str,
    style_name: &str,
    outline_lvl: Option<u8>,
    mono_font: bool,
) -> ParagraphSemantic {
    for candidate in [style_name, style_id] {
        if let Some(h) = match_heading_label(candidate) {
            return ParagraphSemantic::Heading(h);
        }
    }
    if let Some(lvl) = outline_lvl {
        return ParagraphSemantic::Heading(lvl.clamp(1, 6));
    }
    for candidate in [style_name, style_id] {
        let lower = candidate.trim().to_lowercase();
        if matches!(
            lower.as_str(),
            "quote" | "intense quote" | "intensequote" | "blockquote"
        ) || lower.contains("引用")
        {
            return ParagraphSemantic::Quote;
        }
    }
    if mono_font || is_code_style_label(style_id, style_name) {
        return ParagraphSemantic::CodeBlock;
    }
    ParagraphSemantic::Normal
}

fn match_heading_label(label: &str) -> Option<u8> {
    let t = label.trim();
    let lower = t.to_lowercase();
    if lower == "title" || t == "标题" {
        return Some(1);
    }
    if lower == "subtitle" || t == "副标题" {
        return Some(2);
    }
    for prefix in ["heading ", "heading", "标题 ", "标题"] {
        if let Some(n) = lower
            .strip_prefix(prefix)
            .and_then(|r| r.trim().parse::<u8>().ok())
            .filter(|n| (1..=6).contains(n))
        {
            return Some(n);
        }
    }
    None
}

fn is_code_style_label(style_id: &str, style_name: &str) -> bool {
    [style_id, style_name].iter().any(|s| {
        let lower = s.trim().to_lowercase();
        matches!(
            lower.as_str(),
            "code" | "source code" | "sourcecode" | "html code" | "verbatim"
        ) || lower.contains("代码")
    })
}

fn is_monospace_font(font: &str) -> bool {
    matches!(
        font.trim().to_lowercase().as_str(),
        "consolas"
            | "courier new"
            | "courier"
            | "fira code"
            | "jetbrains mono"
            | "menlo"
            | "monaco"
            | "source code pro"
            | "cascadia code"
            | "cascadia mono"
    )
}

fn parse_numbering(xml: &str) -> HashMap<(String, u32), bool> {
    let mut abstract_levels: HashMap<(String, u32), bool> = HashMap::new();
    let mut num_to_abstract: HashMap<String, String> = HashMap::new();
    let mut overrides: HashMap<(String, u32), bool> = HashMap::new();

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let (mut cur_abs, mut cur_num, mut cur_lvl) = (None, None, None);

    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => match local_name(e.name().as_ref()) {
                b"abstractNum" => cur_abs = attr_value(&e, b"abstractNumId"),
                b"num" => cur_num = attr_value(&e, b"numId"),
                b"lvl" | b"lvlOverride" => {
                    cur_lvl = attr_value(&e, b"ilvl").and_then(|v| v.parse().ok())
                }
                _ => inspect_num_leaf(
                    &e,
                    cur_abs.as_deref(),
                    cur_num.as_deref(),
                    cur_lvl,
                    &mut abstract_levels,
                    &mut num_to_abstract,
                    &mut overrides,
                ),
            },
            Event::Empty(e) => inspect_num_leaf(
                &e,
                cur_abs.as_deref(),
                cur_num.as_deref(),
                cur_lvl,
                &mut abstract_levels,
                &mut num_to_abstract,
                &mut overrides,
            ),
            Event::End(e) => match local_name(e.name().as_ref()) {
                b"abstractNum" => cur_abs = None,
                b"num" => cur_num = None,
                b"lvl" | b"lvlOverride" => cur_lvl = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    let mut resolved = HashMap::new();
    for (num_id, abs_id) in &num_to_abstract {
        for lvl in 0..=9u32 {
            if let Some(&ord) = abstract_levels.get(&(abs_id.clone(), lvl)) {
                resolved.insert((num_id.clone(), lvl), ord);
            }
        }
    }
    resolved.extend(overrides);
    resolved
}

fn inspect_num_leaf(
    e: &BytesStart<'_>,
    cur_abs: Option<&str>,
    cur_num: Option<&str>,
    cur_lvl: Option<u32>,
    abstract_levels: &mut HashMap<(String, u32), bool>,
    num_to_abstract: &mut HashMap<String, String>,
    overrides: &mut HashMap<(String, u32), bool>,
) {
    match local_name(e.name().as_ref()) {
        b"abstractNumId" => {
            if let (Some(nid), Some(aid)) = (cur_num, attr_value(e, b"val")) {
                num_to_abstract.insert(nid.to_owned(), aid);
            }
        }
        b"numFmt" => {
            if let Some(fmt) = attr_value(e, b"val") {
                let ordered =
                    !matches!(fmt.trim().to_ascii_lowercase().as_str(), "bullet" | "none");
                if let (Some(aid), Some(lvl)) = (cur_abs, cur_lvl) {
                    abstract_levels.insert((aid.to_owned(), lvl), ordered);
                } else if let (Some(nid), Some(lvl)) = (cur_num, cur_lvl) {
                    overrides.insert((nid.to_owned(), lvl), ordered);
                }
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct ActiveTable {
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell_paras: Vec<String>,
    in_cell: bool,
}

fn render_document_xml(xml: &str, ctx: &mut RenderCtx<'_>) -> Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks: Vec<String> = Vec::new();
    let mut pending_code: Vec<String> = Vec::new();
    let mut ordered_counters: HashMap<(String, u32), usize> = HashMap::new();
    let mut table_depth = 0usize;
    let mut active_table: Option<ActiveTable> = None;
    let mut st = WalkState::default();

    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => match local_name(e.name().as_ref()) {
                b"tbl" => {
                    flush_code_block(&mut pending_code, &mut blocks);
                    table_depth += 1;
                    if table_depth == 1 {
                        active_table = Some(ActiveTable::default());
                    }
                }
                b"tr" if table_depth == 1 => {
                    if let Some(t) = &mut active_table {
                        t.current_row.clear();
                    }
                }
                b"tc" if table_depth == 1 => {
                    if let Some(t) = &mut active_table {
                        t.current_cell_paras.clear();
                        t.in_cell = true;
                    }
                }
                b"p" => {
                    st.in_paragraph = true;
                    st.cur_para = ParsedParagraph::default();
                    st.pending_num_id = None;
                    st.pending_ilvl = None;
                }
                b"pPr" if st.in_paragraph => st.in_ppr = true,
                b"numPr" if st.in_ppr => st.in_num_pr = true,
                b"hyperlink" if st.in_paragraph => {
                    let url = attr_value(&e, b"id")
                        .and_then(|rid| ctx.rels.get(&rid))
                        .map(|r| r.target.clone());
                    st.hyperlink_stack.push(url);
                }
                b"r" if st.in_paragraph => {
                    st.in_run = true;
                    st.cur_run_fmt = RunFormat::default();
                    st.cur_run_text.clear();
                }
                b"rPr" if st.in_run => st.in_rpr = true,
                b"t" if st.in_run => st.in_wt = true,
                _ => apply_leaf_tag(&e, ctx.char_code_styles, &mut st),
            },
            Event::Empty(e) => apply_leaf_tag(&e, ctx.char_code_styles, &mut st),
            Event::Text(e) if st.in_wt => {
                if let Ok(decoded) = e.xml10_content() {
                    st.cur_run_text.push_str(&decoded);
                }
            }
            Event::CData(e) if st.in_wt => {
                if let Ok(s) = std::str::from_utf8(e.as_ref()) {
                    st.cur_run_text.push_str(s);
                }
            }
            Event::GeneralRef(e) if st.in_wt => {
                if let Ok(Some(ch)) = e.resolve_char_ref() {
                    st.cur_run_text.push(ch);
                } else if let Ok(name) = e.decode() {
                    match name.as_ref() {
                        "amp" => st.cur_run_text.push('&'),
                        "lt" => st.cur_run_text.push('<'),
                        "gt" => st.cur_run_text.push('>'),
                        "quot" => st.cur_run_text.push('"'),
                        "apos" => st.cur_run_text.push('\''),
                        _ => {}
                    }
                }
            }
            Event::End(e) => match local_name(e.name().as_ref()) {
                b"t" => st.in_wt = false,
                b"rPr" => st.in_rpr = false,
                b"r" if st.in_run => {
                    if !st.cur_run_text.is_empty() {
                        let text = std::mem::take(&mut st.cur_run_text);
                        let link = st.hyperlink_stack.last().and_then(Option::clone);
                        push_merged_text_piece(&mut st.cur_para.pieces, text, st.cur_run_fmt, link);
                    }
                    st.in_run = false;
                }
                b"hyperlink" if st.in_paragraph => {
                    let _ = st.hyperlink_stack.pop();
                }
                b"numPr" => {
                    if let Some(nid) = st.pending_num_id.take().filter(|n| n != "0") {
                        st.cur_para.list_info = Some((nid, st.pending_ilvl.take().unwrap_or(0)));
                    }
                    st.in_num_pr = false;
                }
                b"pPr" => st.in_ppr = false,
                b"p" if st.in_paragraph => {
                    st.in_paragraph = false;
                    st.hyperlink_stack.clear();
                    if table_depth > 0 {
                        if let Some(t) = active_table.as_mut().filter(|t| t.in_cell) {
                            let line = format_paragraph_for_table_cell(&st.cur_para, ctx)?;
                            if !line.is_empty() {
                                t.current_cell_paras.push(line);
                            }
                        }
                    } else {
                        emit_body_paragraph(
                            &st.cur_para,
                            ctx,
                            &mut ordered_counters,
                            &mut pending_code,
                            &mut blocks,
                        )?;
                    }
                }
                b"tc" if table_depth == 1 => {
                    if let Some(t) = &mut active_table {
                        t.current_row.push(t.current_cell_paras.join("<br>"));
                        t.current_cell_paras.clear();
                        t.in_cell = false;
                    }
                }
                b"tr" if table_depth == 1 => {
                    if let Some(t) = &mut active_table {
                        if !t.current_row.is_empty() {
                            t.rows.push(std::mem::take(&mut t.current_row));
                        }
                    }
                }
                b"tbl" if table_depth > 0 => {
                    table_depth -= 1;
                    if table_depth == 0 {
                        if let Some(md) =
                            active_table.take().and_then(|t| render_gfm_table(&t.rows))
                        {
                            blocks.push(md);
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    flush_code_block(&mut pending_code, &mut blocks);
    Ok(if blocks.is_empty() {
        String::new()
    } else {
        format!("{}\n", blocks.join("\n\n"))
    })
}

fn apply_leaf_tag(
    e: &BytesStart<'_>,
    char_code_styles: &HashMap<String, bool>,
    st: &mut WalkState,
) {
    match local_name(e.name().as_ref()) {
        b"pStyle" if st.in_ppr => st.cur_para.style_id = attr_value(e, b"val"),
        b"outlineLvl" if st.in_ppr => {
            st.cur_para.outline_lvl = attr_value(e, b"val")
                .and_then(|v| v.parse::<u8>().ok())
                .map(|l| l.saturating_add(1).clamp(1, 6));
        }
        b"numId" if st.in_num_pr => st.pending_num_id = attr_value(e, b"val"),
        b"ilvl" if st.in_num_pr => {
            st.pending_ilvl = attr_value(e, b"val").and_then(|v| v.parse().ok())
        }
        b"b" | b"bCs" if st.in_rpr && ooxml_toggle_on(e) => st.cur_run_fmt.bold = true,
        b"i" | b"iCs" if st.in_rpr && ooxml_toggle_on(e) => st.cur_run_fmt.italic = true,
        b"u" if st.in_rpr => {
            let on = attr_value(e, b"val").is_none_or(|v| {
                !matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "none" | "0" | "false" | "off"
                )
            });
            if on {
                st.cur_run_fmt.underline = true;
            }
        }
        b"strike" | b"dstrike" if st.in_rpr && ooxml_toggle_on(e) => st.cur_run_fmt.strike = true,
        b"rStyle" if st.in_rpr => {
            if let Some(sid) = attr_value(e, b"val") {
                if char_code_styles.contains_key(&sid) || is_code_style_label(&sid, "") {
                    st.cur_run_fmt.code = true;
                }
            }
        }
        b"rFonts" if st.in_rpr => {
            if [b"ascii".as_slice(), b"hAnsi".as_slice()]
                .iter()
                .filter_map(|k| attr_value(e, k))
                .any(|f| is_monospace_font(&f))
            {
                st.cur_run_fmt.code = true;
            }
        }
        b"tab" if st.in_run => st.cur_run_text.push_str("    "),
        b"br" | b"cr" if st.in_run => st.cur_run_text.push('\n'),
        b"blip" if st.in_paragraph => {
            if let Some(rid) = attr_value(e, b"embed").or_else(|| attr_value(e, b"link")) {
                flush_inline_before_image(st);
                st.cur_para.pieces.push(InlinePiece::Image { rel_id: rid });
            }
        }
        b"imagedata" if st.in_paragraph => {
            if let Some(rid) = attr_value(e, b"id") {
                flush_inline_before_image(st);
                st.cur_para.pieces.push(InlinePiece::Image { rel_id: rid });
            }
        }
        _ => {}
    }
}

fn flush_inline_before_image(st: &mut WalkState) {
    if st.in_run && !st.cur_run_text.is_empty() {
        let text = std::mem::take(&mut st.cur_run_text);
        let link = st.hyperlink_stack.last().and_then(Option::clone);
        push_merged_text_piece(&mut st.cur_para.pieces, text, st.cur_run_fmt, link);
    }
}

fn push_merged_text_piece(
    pieces: &mut Vec<InlinePiece>,
    text: String,
    fmt: RunFormat,
    link_url: Option<String>,
) {
    if let Some(InlinePiece::Text {
        text: prev_text,
        fmt: prev_fmt,
        link_url: prev_link,
    }) = pieces.last_mut()
    {
        if *prev_fmt == fmt && *prev_link == link_url {
            prev_text.push_str(&text);
            return;
        }
    }
    pieces.push(InlinePiece::Text {
        text,
        fmt,
        link_url,
    });
}

fn emit_body_paragraph(
    para: &ParsedParagraph,
    ctx: &mut RenderCtx<'_>,
    ordered_counters: &mut HashMap<(String, u32), usize>,
    pending_code: &mut Vec<String>,
    blocks: &mut Vec<String>,
) -> Result<()> {
    let semantic = para
        .style_id
        .as_ref()
        .and_then(|sid| {
            ctx.para_styles
                .get(sid)
                .copied()
                .or_else(|| Some(classify_paragraph_style(sid, "", para.outline_lvl, false)))
        })
        .or_else(|| para.outline_lvl.map(ParagraphSemantic::Heading))
        .unwrap_or(ParagraphSemantic::Normal);

    if semantic == ParagraphSemantic::CodeBlock {
        let raw: String = para
            .pieces
            .iter()
            .filter_map(|p| match p {
                InlinePiece::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        pending_code.push(raw);
        return Ok(());
    }

    flush_code_block(pending_code, blocks);
    if para.list_info.is_none() {
        ordered_counters.clear();
    }

    let mut inline_buf = String::new();
    let mut standalone_images = Vec::new();
    let in_heading = matches!(semantic, ParagraphSemantic::Heading(_));
    for piece in &para.pieces {
        match piece {
            InlinePiece::Text {
                text,
                fmt,
                link_url,
            } => inline_buf.push_str(&format_inline_run(
                text,
                *fmt,
                link_url.as_deref(),
                in_heading,
            )),
            InlinePiece::Image { rel_id } => {
                if let Some(md) = extract_and_format_image(rel_id, ctx)? {
                    standalone_images.push(md);
                }
            }
        }
    }

    let trimmed = inline_buf.trim();
    if !trimmed.is_empty() {
        let block = if let Some((num_id, ilvl)) = &para.list_info {
            let indent = "  ".repeat((*ilvl as usize).min(6));
            let is_ordered = ctx
                .numbering
                .get(&(num_id.clone(), *ilvl))
                .copied()
                .unwrap_or(false);
            let item = trimmed.replace('\n', &format!("\n{indent}  "));
            if is_ordered {
                let idx = ordered_counters
                    .entry((num_id.clone(), *ilvl))
                    .and_modify(|c| *c += 1)
                    .or_insert(1);
                format!("{indent}{idx}. {item}")
            } else {
                format!("{indent}- {item}")
            }
        } else {
            match semantic {
                ParagraphSemantic::Heading(lvl) => {
                    format!(
                        "{} {}",
                        "#".repeat(lvl.clamp(1, 6) as usize),
                        trimmed.replace('\n', " ")
                    )
                }
                ParagraphSemantic::Quote => trimmed
                    .lines()
                    .map(|l| format!("> {}", l.trim_end()))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => trimmed.to_owned(),
            }
        };
        blocks.push(block);
    }
    blocks.extend(standalone_images);
    Ok(())
}

fn format_paragraph_for_table_cell(
    para: &ParsedParagraph,
    ctx: &mut RenderCtx<'_>,
) -> Result<String> {
    let mut parts = String::new();
    for piece in &para.pieces {
        match piece {
            InlinePiece::Text {
                text,
                fmt,
                link_url,
            } => parts.push_str(&format_inline_run(text, *fmt, link_url.as_deref(), false)),
            InlinePiece::Image { rel_id } => {
                if let Some(img_md) = extract_and_format_image(rel_id, ctx)? {
                    if !parts.is_empty() && !parts.ends_with(' ') {
                        parts.push(' ');
                    }
                    parts.push_str(&img_md);
                }
            }
        }
    }
    Ok(parts.trim().replace('\n', "<br>").replace('|', "\\|"))
}

fn format_inline_run(
    raw: &str,
    fmt: RunFormat,
    link_url: Option<&str>,
    in_heading: bool,
) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let lead_len = raw.len() - raw.trim_start_matches([' ', '\t']).len();
    let (leading, rest) = raw.split_at(lead_len);
    if rest.is_empty() {
        return raw.to_owned();
    }
    let core_len = rest.trim_end_matches([' ', '\t']).len();
    let (core, trailing) = rest.split_at(core_len);

    let mut styled = if fmt.code {
        format!("`{}`", core.replace('`', "\\`"))
    } else {
        let mut s = core.to_owned();
        if fmt.strike {
            s = format!("~~{s}~~");
        }
        if fmt.underline {
            s = format!("<u>{s}</u>");
        }
        if fmt.italic {
            s = format!("*{s}*");
        }
        if fmt.bold && !in_heading {
            s = format!("**{s}**");
        }
        s
    };

    if let Some(url) = link_url.map(str::trim).filter(|u| !u.is_empty()) {
        styled = if url
            .chars()
            .any(|c| c.is_ascii_whitespace() || matches!(c, '(' | ')'))
        {
            format!("[{styled}](<{url}>)")
        } else {
            format!("[{styled}]({url})")
        };
    }
    format!("{leading}{styled}{trailing}")
}

fn extract_and_format_image(rel_id: &str, ctx: &mut RenderCtx<'_>) -> Result<Option<String>> {
    if let Some(existing) = ctx.extracted_images.get(rel_id) {
        return Ok(Some(existing.clone()));
    }
    let Some(rel) = ctx.rels.get(rel_id) else {
        return Ok(None);
    };
    if rel.is_external {
        if rel.target.starts_with("http://") || rel.target.starts_with("https://") {
            let md = format!("![image](<{}>)", rel.target);
            ctx.extracted_images.insert(rel_id.to_owned(), md.clone());
            return Ok(Some(md));
        }
        return Ok(None);
    }

    let zip_key = resolve_word_rel_target(&rel.target)?;
    let Some(img_bytes) = ctx.archive_entries.get(&zip_key) else {
        ctx.report
            .warnings
            .push(format!("DOCX 内嵌图片缺失：{zip_key}"));
        return Ok(None);
    };

    let ext = Path::new(&zip_key)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "png".to_owned());

    let digest_hex: String = Sha256::digest(img_bytes)
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let assets_dir = ctx.dest_dir.join("assets");
    fs::create_dir_all(&assets_dir)?;

    let file_name = format!("docx-{digest_hex}.{ext}");
    let asset_path = assets_dir.join(&file_name);
    let final_name = if asset_path.exists() {
        if fs::read(&asset_path).ok().as_deref() == Some(img_bytes.as_slice()) {
            file_name
        } else {
            let alt = format!("docx-{digest_hex}-{}.{ext}", crate::paths::random_base36(4));
            write_new(&assets_dir.join(&alt), img_bytes)?;
            ctx.report.resources += 1;
            alt
        }
    } else {
        write_new(&asset_path, img_bytes)?;
        ctx.report.resources += 1;
        file_name
    };

    let md = format!("![image](<./assets/{final_name}>)");
    ctx.extracted_images.insert(rel_id.to_owned(), md.clone());
    Ok(Some(md))
}

fn resolve_word_rel_target(target: &str) -> Result<String> {
    let clean = crate::paths::to_forward_slashes(target);
    if let Some(abs) = clean.strip_prefix('/') {
        return normalize_docx_entry_name(abs);
    }
    let mut stack = vec!["word"];
    for seg in clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = stack.pop();
            }
            other => stack.push(other),
        }
    }
    Ok(stack.join("/"))
}

fn render_gfm_table(rows: &[Vec<String>]) -> Option<String> {
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.is_empty() || col_count == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(rows.len() + 1);
    for (idx, row) in rows.iter().enumerate() {
        let cells: Vec<&str> = (0..col_count)
            .map(|c| row.get(c).map_or("", String::as_str))
            .collect();
        out.push(format!("| {} |", cells.join(" | ")));
        if idx == 0 {
            out.push(format!("| {} |", vec!["---"; col_count].join(" | ")));
        }
    }
    Some(out.join("\n"))
}

fn flush_code_block(pending_code: &mut Vec<String>, blocks: &mut Vec<String>) {
    if !pending_code.is_empty() {
        blocks.push(format!(
            "```\n{}\n```",
            std::mem::take(pending_code).join("\n")
        ));
    }
}

fn local_name(raw: &[u8]) -> &[u8] {
    raw.rsplit(|&b| b == b':').next().unwrap_or(raw)
}

fn attr_value(e: &BytesStart<'_>, wanted_local: &[u8]) -> Option<String> {
    for attr in e.attributes().with_checks(false).flatten() {
        let key = attr.key.as_ref();
        if key == wanted_local || local_name(key) == wanted_local {
            let raw_str = std::str::from_utf8(&attr.value).ok()?;
            return Some(
                quick_xml::escape::unescape(raw_str)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw_str.to_owned()),
            );
        }
    }
    None
}

fn ooxml_toggle_on(e: &BytesStart<'_>) -> bool {
    attr_value(e, b"val").is_none_or(|v| {
        !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "none"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn synthetic_docx_converts_headings_runs_lists_table_hyperlink_and_embedded_png() {
        let root = crate::test_support::TempWorkspace::new("mochi-docx-test-");
        let (src_dir, dst_dir) = (root.join("src"), root.join("dst"));
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let docx_path = src_dir.join("Quarterly Report.docx");
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
</w:styles>"#;
        let numbering_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
  <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
  <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
  <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>"#;
        let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdLink1" Type="hyperlink" Target="https://mochi.example.com/docs" TargetMode="External"/>
  <Relationship Id="rIdImg1" Type="image" Target="media/image1.png"/>
</Relationships>"#;
        let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Q4 Overview</w:t></w:r></w:p>
    <w:p>
      <w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r>
      <w:r><w:t xml:space="preserve"> and </w:t></w:r>
      <w:r><w:rPr><w:i/></w:rPr><w:t>italic</w:t></w:r>
      <w:r><w:t xml:space="preserve"> </w:t></w:r>
      <w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>underlined</w:t></w:r>
      <w:r><w:t xml:space="preserve"> </w:t></w:r>
      <w:r><w:rPr><w:strike/></w:rPr><w:t>old</w:t></w:r>
      <w:r><w:t xml:space="preserve"> see </w:t></w:r>
      <w:hyperlink r:id="rIdLink1"><w:r><w:t>Portal</w:t></w:r></w:hyperlink>
    </w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First bullet</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>Step one</w:t></w:r></w:p>
    <w:p><w:r><w:drawing><a:blip r:embed="rIdImg1"/></w:drawing></w:r></w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>Metric</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>Latency | p99</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12ms</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&docx_path).unwrap());
            for (name, data) in [
                ("word/styles.xml", styles_xml.as_bytes()),
                ("word/numbering.xml", numbering_xml.as_bytes()),
                ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
                ("word/document.xml", document_xml.as_bytes()),
                ("word/media/image1.png", b"\x89PNG\r\n\x1a\nmockpng"),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }

        let report = super::super::copy_paths(&[docx_path], &dst_dir);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.imported.len(), 1);
        assert_eq!(report.resources, 1);

        let md = fs::read_to_string(&report.imported[0]).unwrap();
        assert!(md.contains("# Q4 Overview"), "{md}");
        assert!(md.contains("**Bold** and *italic* <u>underlined</u> ~~old~~ see [Portal](https://mochi.example.com/docs)"), "{md}");
        assert!(md.contains("- First bullet"), "{md}");
        assert!(md.contains("1. Step one"), "{md}");
        assert!(md.contains("![image](<./assets/docx-"), "{md}");
        assert!(
            md.contains("| Metric | Value |\n| --- | --- |\n| Latency \\| p99 | 12ms |"),
            "{md}"
        );
    }

    #[test]
    fn outline_lvl_255_saturates_to_heading_6_without_overflow() {
        let styles_xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:styleId="Deep"><w:name w:val="Deep"/><w:pPr><w:outlineLvl w:val="255"/></w:pPr></w:style>
        </w:styles>"#;
        let (para_styles, _) = parse_styles(styles_xml);
        assert_eq!(
            para_styles.get("Deep"),
            Some(&ParagraphSemantic::Heading(6))
        );
    }
}
