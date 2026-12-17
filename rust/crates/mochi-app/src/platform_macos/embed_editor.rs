//! 「编辑内嵌 HTML 源码」对话框（#20）+ 最小原子写回（#21）。
//!
//! 口径照 Windows `app/document_embeds.rs`：
//! - `extract_embed_source` / `rewrap_embed_source` 的语义原样移植（Windows 源只读参照）；
//! - 多行输入用 AppKit 原生 `NSTextView`（放进 `NSScrollView`，作为 `NSAlert` 的 accessory）；
//! - 保存 = `rewrap_embed_source` → 内存 + 盘上全文乐观检查 → `mochi_core::fs_atomic::StagedFile`
//!   原子写（保留权限位）→ 更新内存文档 → 重分 slides / 作废 slide_docs → 保持页号。
//!
//! 这一切由「源码」按钮调用；对话框内的错误留在对话框里（下一次同一对话框显示），
//! 编辑文本不清空。

use std::ops::Range;
use std::path::PathBuf;
use std::cell::RefCell;

use objc2::runtime::AnyObject;
use objc2::{ClassType, MainThreadMarker};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAutoresizingMaskOptions, NSButton, NSEventModifierFlags,
    NSFont, NSScrollView, NSTextView,
};
use objc2_foundation::{NSString, NSPoint, NSRect, NSRange, NSSize};

use crate::platform_macos::{request_redraw, with_runtime};

/// 当前正开着的编辑器控件（C-006 证据驱动在 modal loop 里查看 / 操作它们）。
pub struct EditorHandles {
    pub alert: objc2::rc::Retained<NSAlert>,
    pub text_view: objc2::rc::Retained<NSTextView>,
    pub save_button: objc2::rc::Retained<NSButton>,
    pub cancel_button: objc2::rc::Retained<NSButton>,
}

impl Clone for EditorHandles {
    fn clone(&self) -> Self {
        Self {
            alert: self.alert.clone(),
            text_view: self.text_view.clone(),
            save_button: self.save_button.clone(),
            cancel_button: self.cancel_button.clone(),
        }
    }
}

thread_local! {
    static CURRENT_EDITOR: RefCell<Option<EditorHandles>> = const { RefCell::new(None) };
}

/// 主线程：当前 modal 中编辑器的句柄（没有在编辑时 None）。
pub fn current_editor_handles() -> Option<EditorHandles> {
    CURRENT_EDITOR.with(|slot| slot.borrow().clone())
}

/// 打开「编辑内嵌 HTML 源码」。`from_slide` 指明 `range` 属于当前 slide 的 source
/// （演示）还是整篇 `session.document.source`（文稿）。
pub fn open_embed_source_dialog(from_slide: bool, range: Range<usize>) -> bool {
    let session = match EmbedEditSession::capture(from_slide, range) {
        Ok(session) => session,
        Err(message) => {
            eprintln!("[inkcove] embed html editor: {message}");
            show_error_alert(&message);
            return false;
        }
    };
    let mut text = session.inner.clone();
    let mut error: Option<String> = None;
    loop {
        let Some(edited) = present_editor(&session, &text, error.as_deref()) else {
            eprintln!("[inkcove] embed html editor: cancelled");
            return false;
        };
        text = edited;
        match session.commit(&text) {
            Ok(()) => {
                eprintln!("[inkcove] embed html editor: saved");
                request_redraw();
                return true;
            }
            Err(message) => {
                eprintln!("[inkcove] embed html editor: save rejected: {message}");
                error = Some(message);
            }
        }
    }
}

/// 打开对话框时的快照（全文 / 块原文 / 盘上全文）。
/// `capture` / `commit` 发在公开面上是给 integration test 组装「打开 → 编辑 → 保存」用
/// （对话框本体只是套在它们外面的 NSAlert）。
pub struct EmbedEditSession {
    path: PathBuf,
    /// 块在 `session.document.source` 里的字节范围。
    range: Range<usize>,
    original_block: String,
    original_source: String,
    disk_snapshot: String,
    info: String,
    inner: String,
    use_crlf: bool,
}

impl EmbedEditSession {
    pub fn capture(from_slide: bool, range: Range<usize>) -> Result<Self, String> {
        with_runtime(|runtime| -> Result<Self, String> {
            let tab = runtime
                .active_tab()
                .ok_or_else(|| "没有打开的文档".to_owned())?;
            let doc = &tab.document;
            let path = doc.path.clone();
            let original_source = doc.source.clone();
            let full_range = if from_slide {
                let slide_index = tab.slide_index;
                let slide = tab
                    .slides
                    .get(slide_index)
                    .ok_or_else(|| "找不到当前页".to_owned())?;
                let slide_doc = tab
                    .slide_docs
                    .get(&slide_index)
                    .ok_or_else(|| "当前页还没有排版".to_owned())?;
                let block_text = slide_doc
                    .source
                    .get(range.clone())
                    .ok_or_else(|| "内嵌块原文已变化，请关闭后重新打开编辑".to_owned())?
                    .to_owned();
                // 同一个 slide 里重复出现同一段块原文时，用「第几个相同块」消歧。
                let ordinal = slide_doc
                    .parsed
                    .blocks
                    .iter()
                    .filter(|block| {
                        matches!(block.block, crate::ui::document::Block::Interactive(_))
                    })
                    .filter(|block| slide_doc.source.get(block.start..block.end) == Some(&block_text))
                    .position(|block| block.start == range.start && block.end == range.end)
                    .ok_or_else(|| "内嵌块原文已变化，请关闭后重新打开编辑".to_owned())?;
                let next_offset = tab
                    .slides
                    .get(slide_index + 1)
                    .map(|next| next.byte_offset);
                locate_slide_block(
                    &original_source,
                    slide.byte_offset,
                    next_offset,
                    &block_text,
                    ordinal,
                )?
            } else {
                let block = doc
                    .parsed
                    .blocks
                    .iter()
                    .find(|block| block.start == range.start && block.end == range.end)
                    .ok_or_else(|| "内嵌块原文已变化，请关闭后重新打开编辑".to_owned())?;
                if !matches!(block.block, crate::ui::document::Block::Interactive(_)) {
                    return Err("内嵌块原文已变化，请关闭后重新打开编辑".to_owned());
                }
                range.clone()
            };
            let original_block = original_source
                .get(full_range.clone())
                .ok_or_else(|| "内嵌块原文已变化，请关闭后重新打开编辑".to_owned())?
                .to_owned();
            let (info, inner) = extract_embed_source(&original_block);
            let info = info.to_owned();
            let disk_snapshot = std::fs::read_to_string(&path)
                .map_err(|error| format!("读取文件失败：{error}"))?;
            let use_crlf = original_source.contains("\r\n");
            Ok(Self {
                path,
                range: full_range,
                original_block,
                original_source,
                disk_snapshot,
                info,
                inner,
                use_crlf,
            })
        })
    }

    /// 保存：所有检查都在写之前；错误不丢编辑文本（调用方把它留在对话框里）。
    pub fn commit(&self, edited: &str) -> Result<(), String> {
        let wrapped = rewrap_embed_source(edited, &self.info, self.use_crlf)?;
        // 乐观检查 1：盘上全文仍是打开对话框那一刻的。
        let disk_now = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("读取文件失败：{error}"))?;
        if disk_now != self.disk_snapshot {
            return Err("文档已变化，请关闭后重新打开编辑".to_owned());
        }
        // 乐观检查 2：内存里的全文 + 块原文仍是打开对话框那一刻的。
        let new_source = with_runtime(|runtime| -> Result<String, String> {
            let doc = runtime
                .active_tab()
                .map(|tab| &tab.document)
                .ok_or_else(|| "文档已变化，请关闭后重新打开编辑".to_owned())?;
            if doc.path != self.path || doc.source != self.original_source {
                return Err("文档已变化，请关闭后重新打开编辑".to_owned());
            }
            if doc.source.get(self.range.clone()) != Some(self.original_block.as_str()) {
                return Err("内嵌块原文已变化，请关闭后重新打开编辑".to_owned());
            }
            let mut next = doc.source.clone();
            next.replace_range(self.range.clone(), &wrapped);
            Ok(next)
        })?;
        write_atomic_preserving_mode(&self.path, &new_source)?;
        self.refresh_memory(new_source);
        Ok(())
    }

    /// 原子写成功后：更新内存文档、重分 slides、作废 slide_docs、保持 slide_index /
    /// 尽量保持 slide_scroll、`dirty = true`。
    fn refresh_memory(&self, new_source: String) {
        with_runtime(|runtime| {
            let Some(index) = runtime.active else { return };
            let Some(tab) = runtime.tabs.get(index) else { return };
            let width = tab.document.layout_width;
            let viewport_height = tab.document.viewport_height_hint;
            let old_scroll = tab.document.scroll;
            let path = tab.path.clone();
            let backend = runtime.session.backend.clone();
            let mut doc = crate::platform_macos::state::Document::from_source(
                &backend,
                &path,
                new_source.clone(),
                width,
            );
            doc.viewport_height_hint = viewport_height;
            doc.scroll = old_scroll.min(doc.max_scroll(viewport_height));
            let tab = &mut runtime.tabs[index];
            tab.document = doc;
            // C-007：buffer 与 DocPane 也同步到写回后的全文（否则正文编辑会覆盖这次写回）。
            tab.buffer.reload_from_disk(&new_source);
            tab.disk_text = new_source.clone();
            tab.conflict = false;
            tab.pane.invalidate();
            let title = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "演示".to_owned());
            tab.slides =
                mochi_core::markdown_mindmap::split_markdown_slides(&title, &new_source);
            if tab.slide_index >= tab.slides.len() {
                tab.slide_index = tab.slides.len().saturating_sub(1);
            }
            tab.slide_docs.clear();
            tab.mindmap = None;
            tab.find.current = None;
            runtime.dirty = true;
            eprintln!(
                "[inkcove] embed html saved {} (slides {} index {})",
                path.display(),
                tab.slides.len(),
                tab.slide_index
            );
        });
    }
}

/// 同一目录 staging → 写入 → `sync_all`（`StagedFile::commit`）→ rename。
/// 复制原文件权限位（`metadata().permissions()` → staging）后再 commit。
fn write_atomic_preserving_mode(path: &PathBuf, text: &str) -> Result<(), String> {
    use std::io::Write;

    let permissions = std::fs::metadata(path)
        .map_err(|error| format!("无法读取文件权限：{error}"))?
        .permissions();
    let mut staged = mochi_core::fs_atomic::StagedFile::new(path)
        .map_err(|error| format!("创建临时文件失败：{error}"))?;
    staged
        .file_mut()
        .write_all(text.as_bytes())
        .map_err(|error| format!("写入临时文件失败：{error}"))?;
    std::fs::set_permissions(staged.path(), permissions)
        .map_err(|error| format!("设置文件权限失败：{error}"))?;
    staged
        .commit(path)
        .map_err(|error| format!("写入文件失败：{error}"))?;
    Ok(())
}

/// 用 AppKit 原生 NSAlert + NSTextView 展示可编辑对话框。
/// 返回 `Some(edited)` 表示点了「保存」/ ⌘Enter；`None` 表示取消 / Esc。
fn present_editor(
    session: &EmbedEditSession,
    text: &str,
    error: Option<&str>,
) -> Option<String> {
    let mtm = MainThreadMarker::new().expect("embed_editor: main thread required");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&mochi_i18n::text(
        "app.document_embeds.dialog_title",
    )));
    let description = mochi_i18n::text("app.document_embeds.dialog_desc");
    let informative = match error {
        Some(message) => format!("{description}\n{message}"),
        None => description.to_string(),
    };
    alert.setInformativeText(&NSString::from_str(&informative));

    let save_title = mochi_i18n::text("app.common.save");
    let cancel_title = mochi_i18n::text("app.common.cancel");
    let save_button = alert.addButtonWithTitle(&NSString::from_str(&save_title));
    let cancel_button = alert.addButtonWithTitle(&NSString::from_str(&cancel_title));
    // ⌘Enter 保存（Return 留给多行文本自身）；Esc 取消。
    save_button.setKeyEquivalent(&NSString::from_str("\r"));
    save_button.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
    cancel_button.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    cancel_button.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());

    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(560.0, 360.0));
    let scroll = NSScrollView::new(mtm);
    scroll.setFrame(frame);
    scroll.setHasVerticalScroller(true);

    let text_view = NSTextView::initWithFrame(mtm.alloc::<NSTextView>(), frame);
    text_view.setEditable(true);
    text_view.setRichText(false);
    text_view.setAllowsUndo(true);
    // HTML / JS 源码编辑：关掉 macOS 的智能替换。默认会把 `"` 换成 `“ ”`、
    // 把 `--` 换成 `—`，存的代码直接 SyntaxError（真键盘打字才暴露的 bug）。
    text_view.setAutomaticQuoteSubstitutionEnabled(false);
    text_view.setAutomaticDashSubstitutionEnabled(false);
    text_view.setAutomaticTextReplacementEnabled(false);
    text_view.setAutomaticSpellingCorrectionEnabled(false);
    text_view.setAutomaticLinkDetectionEnabled(false);
    text_view.setAutomaticDataDetectionEnabled(false);
    text_view.setContinuousSpellCheckingEnabled(false);
    text_view.setGrammarCheckingEnabled(false);
    text_view.setString(&NSString::from_str(text));
    if let Some(font) = NSFont::userFixedPitchFontOfSize(12.0) {
        text_view.setFont(Some(&font));
    }
    text_view.setVerticallyResizable(true);
    text_view.setHorizontallyResizable(false);
    text_view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    text_view.setMinSize(NSSize::new(0.0, frame.size.height));
    text_view.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
    if let Some(container) = unsafe { text_view.textContainer() } {
        container.setContainerSize(NSSize::new(frame.size.width, 1.0e7));
        container.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&text_view));
    alert.setAccessoryView(Some(&scroll));
    // 光标在开头（同 Windows 的 set_cursor(0)）。
    text_view.setSelectedRange(NSRange::new(0, 0));
    let _ = session;

    eprintln!("[inkcove] embed editor: configured, about to runModal");
    alert.layout();
    let window = alert.window();
    window.makeFirstResponder(Some(text_view.as_super().as_super()));
    window.setInitialFirstResponder(Some(text_view.as_super()));
    CURRENT_EDITOR.with(|slot| {
        *slot.borrow_mut() = Some(EditorHandles {
            alert: alert.clone(),
            text_view: text_view.clone(),
            save_button: save_button.clone(),
            cancel_button: cancel_button.clone(),
        });
    });
    let response = alert.runModal();
    eprintln!("[inkcove] embed editor: runModal returned {response}");
    CURRENT_EDITOR.with(|slot| *slot.borrow_mut() = None);
    if response == NSAlertFirstButtonReturn {
        let value = text_view.string().to_string();
        Some(value)
    } else {
        None
    }
}

/// 打开失败时的一次性错误提示（不改盘、不 panic）。
fn show_error_alert(message: &str) {
    let mtm = MainThreadMarker::new().expect("embed_editor: main thread required");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&mochi_i18n::text(
        "app.document_embeds.dialog_title",
    )));
    alert.setInformativeText(&NSString::from_str(message));
    alert.addButtonWithTitle(&NSString::from_str(&mochi_i18n::text("app.common.ok")));
    alert.runModal();
}

// ---------------------------------------------------------------------------
// Windows `app/document_embeds.rs:311` extract_embed_source 的移植（只读参照）。
// ---------------------------------------------------------------------------

pub fn extract_embed_source(raw: &str) -> (&str, String) {
    let Some(first_nl) = raw.find('\n') else {
        return ("mochi-interactive", raw.to_owned());
    };
    let open_line = raw[..first_nl].trim();
    let (marker, open_count, info) =
        crate::ui::document::fence_open(open_line).unwrap_or(('`', 3, "mochi-interactive"));
    let info = if info.is_empty() {
        "mochi-interactive"
    } else {
        info
    };
    let rest = &raw[first_nl + 1..];
    let body_slice = match rest.rfind('\n') {
        Some(rel_last) => {
            let tail = rest[rel_last + 1..].trim();
            let close_n = tail.chars().take_while(|&c| c == marker).count();
            if close_n >= open_count && tail[close_n * marker.len_utf8()..].trim().is_empty() {
                rest[..rel_last]
                    .strip_suffix('\r')
                    .unwrap_or(&rest[..rel_last])
            } else {
                let tail_trimmed = rest.trim_end();
                let close_all = tail_trimmed.chars().take_while(|&c| c == marker).count();
                if close_all >= open_count
                    && tail_trimmed[close_all * marker.len_utf8()..]
                        .trim()
                        .is_empty()
                {
                    ""
                } else {
                    rest
                }
            }
        }
        None => {
            let trimmed = rest.trim();
            let close_n = trimmed.chars().take_while(|&c| c == marker).count();
            if close_n >= open_count && trimmed[close_n * marker.len_utf8()..].trim().is_empty() {
                ""
            } else {
                rest
            }
        }
    };
    (info, body_slice.replace("\r\n", "\n"))
}

// ---------------------------------------------------------------------------
// Windows `app/document_embeds.rs:359` rewrap_embed_source 的移植（只读参照）。
// ---------------------------------------------------------------------------

pub fn rewrap_embed_source(
    edited: &str,
    original_info: &str,
    use_crlf: bool,
) -> Result<String, String> {
    let normalized = edited.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim_end_matches('\n');
    if trimmed.trim().is_empty() {
        return Err(mochi_i18n::text("app.document_embeds.empty_error").to_owned());
    }
    let (fence_info, final_body) = if crate::ui::generative_ui::is_generative_fence(
        original_info,
        trimmed,
    ) {
        if !crate::ui::generative_ui::is_spec_ready(trimmed) {
            return Err("互动图表 JSON 配置不完整或语法无效".to_owned());
        }
        (original_info.trim(), trimmed.to_owned())
    } else {
        let html = if mochi_core::ai::rich_response::embed_complete(trimmed) {
            trimmed.to_owned()
        } else {
            format!(
                "<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=200\"></head>\n<body>\n{}\n</body></html>",
                trimmed.trim()
            )
        };
        let lang = if original_info.trim().eq_ignore_ascii_case("html")
            && crate::ui::interactive::is_interactive_source(&html)
        {
            "html"
        } else {
            "mochi-interactive"
        };
        (lang, html)
    };
    let max_ticks = final_body
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(max_ticks.saturating_add(1).max(4));
    let newline = if use_crlf { "\r\n" } else { "\n" };
    let body_out = if use_crlf {
        final_body.replace('\n', "\r\n")
    } else {
        final_body
    };
    Ok(format!(
        "{fence}{fence_info}{newline}{body_out}{newline}{fence}"
    ))
}

// ---------------------------------------------------------------------------
// slide doc 的块范围 → 全文范围。不信 byte_offset + range：用块原文在
// slide 的字节区间里找，再让 parse_ranged 的 Interactive 块边界验证。
// ---------------------------------------------------------------------------

/// 把 CRLF 规范成 LF，并给出 normalized byte i → 原文字节偏移的边界表（len+1 项）。
fn normalize_crlf_with_map(source: &str) -> (String, Vec<usize>) {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut map = Vec::with_capacity(bytes.len() + 1);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            map.push(i);
            out.push(b'\n');
            i += 2;
        } else {
            map.push(i);
            out.push(bytes[i]);
            i += 1;
        }
    }
    map.push(bytes.len());
    (
        String::from_utf8(out).expect("CRLF 规范化不改变 UTF-8 边界"),
        map,
    )
}

/// 在 `source` 的 slide 字节区间（`split_markdown_slides` 的 normalized 坐标）里，
/// 按原文找一个 `Interactive` 块并返回全文里的真实字节范围。
/// `ordinal` 是同一 slide 内第几个相同的块原文（0 起）。
pub fn locate_slide_block(
    source: &str,
    slide_byte_offset: usize,
    next_slide_byte_offset: Option<usize>,
    block_text: &str,
    ordinal: usize,
) -> Result<Range<usize>, String> {
    if block_text.is_empty() {
        return Err("内嵌块原文已变化，请关闭后重新打开编辑".to_owned());
    }
    let (normalized, map) = normalize_crlf_with_map(source);
    let end = next_slide_byte_offset
        .filter(|end| *end <= normalized.len() && *end >= slide_byte_offset)
        .unwrap_or(normalized.len());
    if slide_byte_offset > normalized.len() || slide_byte_offset > end {
        return Err("内嵌块原文已变化，请关闭后重新打开编辑".to_owned());
    }
    let parsed = crate::ui::document::parse_ranged(source);
    let region = &normalized[slide_byte_offset..end];
    let mut matches: Vec<Range<usize>> = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = region[from..].find(block_text) {
        let normalized_start = slide_byte_offset + from + rel;
        let normalized_end = normalized_start + block_text.len();
        let original_start = map[normalized_start];
        let original_end = map[normalized_end];
        // 验证：全文 parse 出来的 Interactive 块边界正好就是它，且规范化后原文一致。
        let is_interactive_block = parsed.blocks.iter().any(|block| {
            block.start == original_start
                && block.end == original_end
                && matches!(block.block, crate::ui::document::Block::Interactive(_))
        });
        if is_interactive_block
            && normalized.get(normalized_start..normalized_end) == Some(block_text)
        {
            matches.push(original_start..original_end);
        }
        from += rel + block_text.len().max(1);
    }
    matches
        .get(ordinal)
        .cloned()
        .ok_or_else(|| "内嵌块原文已变化，请关闭后重新打开编辑".to_owned())
}

/// NSAlert 的 button 对象转给测试/自动化时用（本模块内部保留，不参与业务路径）。
#[allow(dead_code)]
fn _assert_object(_: &AnyObject) {}
