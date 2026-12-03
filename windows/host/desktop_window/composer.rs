//! D2D 负责绘制输入区；Win32 EDIT 仅提供 IME、编辑和剪贴板行为。
use super::*;
use crate::ui::{
    draw::{Align, TextStyle},
    layout::Rect,
    text,
};
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
pub fn rect(b: Rect) -> Rect {
    Rect::new(b.left, b.bottom - 80.0, b.right, b.bottom)
}
pub fn text_rect(b: Rect) -> Rect {
    Rect::new(
        b.left + 12.0,
        b.bottom - 72.0,
        b.right - 12.0,
        b.bottom - 34.0,
    )
}
pub fn send_rect(b: Rect) -> Rect {
    Rect::from_size(b.right - 40.0, b.bottom - 32.0, 28.0, 26.0)
}
/// # Safety
/// `edit` 必须是当前 UI 线程创建的子 `EDIT` 控件句柄。
pub unsafe fn install(edit: HWND) {
    // SAFETY: 在同一线程上为 `edit` 安装 Comctl32 子类化过程 `input_proc`。
    unsafe {
        let _ = SetWindowSubclass(edit, Some(input_proc), 1, 0);
    }
}

/// # Safety
/// `owner` 必须属于当前 UI 线程且当前调用栈未持有 `State` 借用。
unsafe fn current_mode(owner: HWND) -> InputMode {
    // SAFETY: 短暂只读借用 `state(owner)` 计算有效输入模式并立即释放。
    unsafe {
        state(owner)
            .map(|s| super::effective_input_mode(&s.spec, &s.view, s.active_input))
            .unwrap_or(InputMode::None)
    }
}

/// # Safety
/// `owner` 与 `edit` 必须属于当前 UI 线程且当前调用栈未持有 `State` 借用。
unsafe fn notify_text_changed(owner: HWND, edit: HWND) {
    // SAFETY: 先借用 `state(owner)` 同步搜索词并克隆载荷，结束借用后再调用 `emit`。
    let emit_search = unsafe {
        state(owner).and_then(|s| {
            let mode = super::effective_input_mode(&s.spec, &s.view, s.active_input);
            if mode != InputMode::Search {
                return None;
            }
            let raw = value(edit);
            let cleaned = raw.replace(['\r', '\n'], " ");
            if cleaned != raw {
                let _ = SetWindowTextW(edit, &windows::core::HSTRING::from(cleaned.as_str()));
                let end = cleaned.encode_utf16().count();
                SendMessageW(edit, 0x00b1, Some(WPARAM(end)), Some(LPARAM(end as isize)));
            }
            if s.view.search_query == cleaned {
                return None;
            }
            s.view.search_query = cleaned.clone();
            s.offset = 0;
            Some((s.view.page_id.clone(), cleaned))
        })
    };
    if let Some((page, query)) = emit_search {
        emit(owner, EventKind::SearchQuery { page, query });
    }
}

/// # Safety
/// 仅供 `SetWindowSubclass` 按 `SUBCLASSPROC` ABI 在 UI 线程回调。
unsafe extern "system" fn input_proc(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: 子类化回调运行在 UI 线程；`MochiComposing` 属性仅用非零哨兵值做布尔标记而不解引用，在 `WM_NCDESTROY` 移除。
    unsafe {
        let owner = GetParent(edit).unwrap_or_default();
        if msg == WM_IME_STARTCOMPOSITION {
            let _ = SetPropW(
                edit,
                w!("MochiComposing"),
                Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut())),
            );
        }
        if msg == WM_IME_ENDCOMPOSITION || msg == WM_NCDESTROY {
            let _ = RemovePropW(edit, w!("MochiComposing"));
        }
        if msg == WM_IME_SETCONTEXT {
            return DefSubclassProc(
                edit,
                msg,
                wp,
                LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)),
            );
        }
        if msg == WM_IME_STARTCOMPOSITION || msg == WM_IME_ENDCOMPOSITION {
            super::live::input_changed(owner);
            invalidate(owner);
            return LRESULT(0);
        }
        if msg == WM_IME_COMPOSITION {
            if lp.0 as u32 & GCS_RESULTSTR.0 != 0 {
                if let Some(committed) = platform::ime_string(edit, GCS_RESULTSTR.0) {
                    let text: Vec<u16> = mochi_platform::utf16::wide_null(&committed);
                    SendMessageW(
                        edit,
                        0x00c2,
                        Some(WPARAM(1)),
                        Some(LPARAM(text.as_ptr() as isize)),
                    );
                    notify_text_changed(owner, edit);
                }
            }
            super::live::input_changed(owner);
            invalidate(owner);
            return LRESULT(0);
        }
        let composing = !GetPropW(edit, w!("MochiComposing")).is_invalid();
        if msg == WM_PAINT {
            let _ = ValidateRect(Some(edit), None);
            return LRESULT(0);
        }
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        let mode = current_mode(owner);
        if msg == WM_KEYDOWN && wp.0 == 27 && !composing {
            match mode {
                InputMode::Search => {
                    if !value(edit).is_empty() {
                        let _ = SetWindowTextW(edit, w!(""));
                        notify_text_changed(owner, edit);
                        invalidate(owner);
                    } else {
                        super::exit_inline_input(owner, true);
                    }
                    return LRESULT(0);
                }
                InputMode::AddTask | InputMode::QuickNote => {
                    super::exit_inline_input(owner, true);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        if msg == WM_KEYDOWN && wp.0 == 13 && !composing {
            if mode == InputMode::AiChat {
                if GetKeyState(0x10) >= 0 {
                    super::widgets::send(owner);
                    return LRESULT(0);
                }
            } else if mode != InputMode::None {
                super::widgets::submit_inline(owner, mode);
                return LRESULT(0);
            }
        }
        if msg == WM_CHAR && (wp.0 == 13 || wp.0 == 27) && !composing {
            if mode == InputMode::AiChat {
                if wp.0 == 13 && GetKeyState(0x10) >= 0 {
                    return LRESULT(0);
                }
            } else if mode != InputMode::None {
                return LRESULT(0);
            }
        }
        if msg == WM_KEYDOWN && wp.0 == 65 && GetKeyState(0x11) < 0 {
            SendMessageW(edit, 0x00b1, Some(WPARAM(0)), Some(LPARAM(-1)));
            super::live::input_changed(owner);
            invalidate(owner);
            return LRESULT(0);
        }
        let result = DefSubclassProc(edit, msg, wp, lp);
        if matches!(
            msg,
            WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT | WM_SETTEXT
        ) {
            notify_text_changed(owner, edit);
        }
        if matches!(
            msg,
            WM_CHAR
                | WM_KEYDOWN
                | WM_KEYUP
                | WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_IME_COMPOSITION
                | WM_IME_ENDCOMPOSITION
                | WM_PASTE
                | WM_CUT
                | WM_SETTEXT
        ) {
            let _ = HideCaret(Some(edit));
            super::live::input_changed(owner);
            super::dock::tick(owner);
            invalidate(owner);
        }
        result
    }
}
pub(super) fn value(edit: HWND) -> String {
    // SAFETY: 16001 个 `u16` 的缓冲区覆盖 `EM_SETLIMITTEXT` 上限并保留末尾 NUL。
    unsafe {
        let mut buf = vec![0u16; 16001];
        let n = GetWindowTextW(edit, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}
struct Glyph {
    text: String,
    x: f32,
    line: usize,
    index: usize,
    end: usize,
    width: f32,
}
fn glyphs(value: &str, width: f32, size: f32) -> (Vec<Glyph>, usize) {
    let mut out = vec![];
    let mut x = 0.0;
    let mut line = 0;
    let mut index = 0;
    for c in value.chars() {
        let end = index + c.len_utf16();
        if c == '\r' {
            index = end;
            continue;
        }
        if c == '\n' {
            out.push(Glyph {
                text: String::new(),
                x,
                line,
                index,
                end,
                width: 0.0,
            });
            x = 0.0;
            line += 1;
            index = end;
            continue;
        }
        let text = c.to_string();
        let w = text::measure(&text, TextStyle::Body16) * size / 16.0;
        if x + w > width && x > 0.0 {
            line += 1;
            x = 0.0;
        }
        out.push(Glyph {
            text,
            x,
            line,
            index,
            end,
            width: w,
        });
        x += w;
        index = end;
    }
    (out, line)
}
fn caret_at(glyphs: &[Glyph], position: usize) -> (f32, usize) {
    if let Some(g) = glyphs.iter().find(|g| g.index >= position) {
        return (g.x, g.line);
    }
    glyphs
        .last()
        .map(|g| {
            if g.text.is_empty() {
                (0.0, g.line + 1)
            } else {
                (g.x + g.width, g.line)
            }
        })
        .unwrap_or_default()
}
fn selection(edit: HWND) -> (usize, usize) {
    // SAFETY: `EM_GETSEL`（`0x00b0`）同步向栈上 `a` 与 `b` 写入 UTF-16 起止偏移。
    unsafe {
        let mut a = 0u32;
        let mut b = 0u32;
        SendMessageW(
            edit,
            0x00b0,
            Some(WPARAM(&mut a as *mut _ as usize)),
            Some(LPARAM(&mut b as *mut _ as isize)),
        );
        (a as usize, b as usize)
    }
}
fn with_composition(
    value: &str,
    start: usize,
    end: usize,
    preedit: &str,
    cursor: usize,
) -> (String, std::ops::Range<usize>, usize) {
    let start_byte = crate::ui::editor::byte_offset_from_utf16(value, start);
    let end_byte = crate::ui::editor::byte_offset_from_utf16(value, end);
    let text = format!("{}{}{}", &value[..start_byte], preedit, &value[end_byte..]);
    let range = start..start + preedit.encode_utf16().count();
    (
        text,
        range,
        start + preedit[..cursor].encode_utf16().count(),
    )
}
fn target_rects(
    spec: &Spec,
    v: &View,
    a: Rect,
) -> Option<(InputMode, Option<Rect>, Rect, &'static str, f32)> {
    if !spec.appearance.capsule && widgets::has_chat(v) {
        let b = widgets::chat_body(spec, v, a);
        let size = (widgets::chat_spec(spec, v).appearance.font_size as f32).clamp(12.0, 24.0);
        return Some((
            InputMode::AiChat,
            Some(rect(b)),
            text_rect(b),
            mochi_i18n::text("app.desktop.chat.message_placeholder"),
            size,
        ));
    }
    let bar = super::utility_views::active_inline_box(spec, v, a, v.active_input)?;
    let has_clear =
        v.active_input == InputMode::Search && !v.search_query.is_empty() && bar.width() >= 64.0;
    let inner = super::utility_views::inline_text_inner(bar, v.active_input, has_clear);
    let placeholder = match v.active_input {
        InputMode::Search => mochi_i18n::text("ui.desktop_cards.console.search_placeholder"),
        InputMode::AddTask => {
            mochi_i18n::text("ui.desktop_cards.console.inline_add_task_placeholder")
        }
        InputMode::QuickNote => {
            mochi_i18n::text("ui.desktop_cards.console.inline_quick_note_placeholder")
        }
        _ => "",
    };
    Some((v.active_input, None, inner, placeholder, 13.0))
}

pub fn paint(
    edit: Option<HWND>,
    list: &mut DrawList,
    spec: &Spec,
    v: &View,
    a: Rect,
    caret_visible: bool,
) {
    let Some((mode, focus_shell, r, placeholder, size)) = target_rects(spec, v, a) else {
        return;
    };
    let palette_spec = if mode == InputMode::AiChat {
        widgets::chat_spec(spec, v)
    } else {
        spec.clone()
    };
    let (p, _) = painting::item_palette(&painting::palette(&palette_spec), v, "page");
    let lh = size + 6.0;
    let mut value = edit.map(value).unwrap_or_default();
    if mode != InputMode::AiChat {
        value = value.replace(['\r', '\n'], " ");
    }
    // SAFETY: 查询当前 UI 线程键盘焦点是否等于 `edit`。
    let focus = edit.is_some_and(|e| unsafe { GetFocus() == e });
    let (mut start, mut end) = edit.map(selection).unwrap_or_default();
    let mut composition = None;
    // SAFETY: 只读查询 `edit` 上的 `MochiComposing` 布尔标记属性，不解引用返回的伪句柄。
    if let Some(edit) = edit.filter(|e| unsafe { !GetPropW(*e, w!("MochiComposing")).is_invalid() })
    {
        if let Some(preedit) = platform::ime_string(edit, GCS_COMPSTR.0) {
            let cursor = platform::ime_cursor(edit, &preedit);
            let (display, range, caret) = with_composition(&value, start, end, &preedit, cursor);
            value = display;
            composition = Some(range);
            start = caret;
            end = caret;
        }
    }
    if value.is_empty() && !placeholder.is_empty() {
        if mode == InputMode::AiChat {
            list.text(r, placeholder, TextStyle::Label, p.muted);
        } else {
            painting::scaled(list, r, placeholder, size, p.muted, Align::Leading);
        }
    }
    let wrap_w = if mode == InputMode::AiChat {
        r.width()
    } else {
        100_000.0
    };
    let (glyphs, _) = glyphs(&value, wrap_w, size);
    let caret = caret_at(&glyphs, end);
    let scroll_y = if mode == InputMode::AiChat {
        ((caret.1 + 1) as f32 * lh - r.height()).max(0.0)
    } else {
        0.0
    };
    let scroll_x = if mode == InputMode::AiChat {
        0.0
    } else {
        (caret.0 + 6.0 - r.width()).max(0.0)
    };
    let base_y = if mode == InputMode::AiChat {
        r.top
    } else {
        r.top + ((r.height() - lh) * 0.5).max(0.0)
    };
    list.push_clip(r);
    for g in &glyphs {
        let gr = Rect::from_size(
            r.left + g.x - scroll_x,
            base_y + g.line as f32 * lh - scroll_y,
            g.width + 1.0,
            lh,
        );
        if g.index >= start && g.index < end {
            list.rect(gr, p.border);
        }
        if !gr.intersect(&r).is_empty() && !g.text.is_empty() {
            painting::scaled(list, gr, &g.text, size, p.foreground, Align::Leading);
        }
        if composition.as_ref().is_some_and(|r| r.contains(&g.index)) {
            list.hline(gr.left, gr.right, gr.bottom - 3.0, p.muted);
        }
    }
    if focus && caret_visible {
        let y = base_y + caret.1 as f32 * lh - scroll_y;
        list.rect(
            Rect::from_size(r.left + caret.0 - scroll_x, y + 2.5, 1.2, size + 1.0),
            p.foreground,
        );
    }
    list.pop_clip();
    if focus {
        if let Some(shell) = focus_shell {
            list.rounded_border(shell, 12.0, p.muted);
        }
        if let Some(edit) = edit {
            platform::position_ime(
                edit,
                Rect::from_size(
                    (caret.0 - scroll_x).max(0.0),
                    caret.1 as f32 * lh - scroll_y - 16.0,
                    1.0,
                    size + 2.0,
                ),
            );
        }
    }
}
pub fn pointer(hwnd: HWND, x: f32, y: f32, dragging: bool) -> bool {
    // SAFETY: 在调用 `activate_inline_input` 前先释放探测借用，随后对子 `EDIT` 执行同步光标选区定位并隐藏原生插入符。
    unsafe {
        let a = area(hwnd);
        if !dragging {
            let activate_search = state(hwnd).is_some_and(|s| {
                super::utility_views::has_search_bar(&s.spec, &s.view)
                    && s.active_input != InputMode::Search
                    && {
                        let bar = super::utility_views::search_bar_rect(&s.spec, &s.view, a);
                        let right = if !s.view.search_query.is_empty() && bar.width() >= 64.0 {
                            bar.right - 26.0
                        } else {
                            bar.right
                        };
                        Rect::new(bar.left, bar.top, right, bar.bottom).contains(x, y)
                    }
            });
            if activate_search {
                super::activate_inline_input(hwnd, InputMode::Search);
            }
        }
        let Some(s) = state(hwnd) else {
            return false;
        };
        let Some((mode, _, r, _, size)) = target_rects(&s.spec, &s.view, a) else {
            return false;
        };
        if !r.contains(x, y) && !dragging {
            return false;
        }
        let x = x.clamp(r.left, r.right);
        let y = y.clamp(r.top, r.bottom);
        let Some(edit) = s.composer else {
            return false;
        };
        let wrap_w = if mode == InputMode::AiChat {
            r.width()
        } else {
            100_000.0
        };
        let raw = value(edit);
        let text_val = if mode == InputMode::AiChat {
            raw
        } else {
            raw.replace(['\r', '\n'], " ")
        };
        let (glyphs, _) = glyphs(&text_val, wrap_w, size);
        let (_, end) = selection(edit);
        let caret = caret_at(&glyphs, end);
        let scroll_y = if mode == InputMode::AiChat {
            ((caret.1 + 1) as f32 * (size + 6.0) - r.height()).max(0.0)
        } else {
            0.0
        };
        let scroll_x = if mode == InputMode::AiChat {
            0.0
        } else {
            (caret.0 + 6.0 - r.width()).max(0.0)
        };
        let line = if mode == InputMode::AiChat {
            ((y - r.top + scroll_y) / (size + 6.0)).max(0.0) as usize
        } else {
            0
        };
        let local_x = x - r.left + scroll_x;
        let index = glyphs
            .iter()
            .filter(|g| g.line == line)
            .find(|g| local_x < g.x + g.width / 2.0)
            .map(|g| g.index)
            .or_else(|| glyphs.iter().rfind(|g| g.line == line).map(|g| g.end))
            .unwrap_or(end);
        if !dragging {
            s.input_anchor = if GetKeyState(0x10) < 0 {
                selection(edit).0
            } else {
                index
            };
        }
        let anchor = s.input_anchor;
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(edit));
        SendMessageW(
            edit,
            0x00b1,
            Some(WPARAM(anchor)),
            Some(LPARAM(index as isize)),
        );
        let _ = HideCaret(Some(edit));
        super::live::input_changed(hwnd);
        invalidate(hwnd);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_composer_preedit_replaces_utf16_selection_without_mutating_input() {
        let original = "A😀旧文字";
        let (display, range, caret) = with_composition(original, 3, 4, "你好", 3);
        assert_eq!(display, "A😀你好文字");
        assert_eq!(range, 3..5);
        assert_eq!(caret, 4);
        let (glyphs, _) = glyphs(&display, 500.0, 16.0);
        assert_eq!(glyphs.iter().find(|g| g.text == "😀").unwrap().end, 3);
        assert_eq!(original, "A😀旧文字");
        let (lines, _) = super::glyphs("你好\r\n", 500.0, 16.0);
        assert_eq!(caret_at(&lines, 4), (0.0, 1));
    }
}
