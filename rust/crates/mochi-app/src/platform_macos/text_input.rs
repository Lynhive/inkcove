//! `NSTextInputClient` 的状态与语义（组合串 / 上屏 / 候选窗锚点）。
//!
//! C-007：正常编辑时写当前 tab 的 `TextBuffer`（#22 正文 IME）；
//! 查找条打开时仍写当前 tab 的 `FindState`。
//! `DocView` 的协议方法（在 view.rs 的 `define_class!` 里）都委托到这里。
//! UTF-16（`NSString`/`NSRange`）↔ UTF-8（业务 `String`）的换算只在本文件。

use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEventModifierFlags};
use objc2_foundation::{NSAttributedString, NSNotFound, NSRange, NSRect, NSSize, NSPoint, NSString};

use crate::platform_macos::tabs::MainView;
use crate::platform_macos::view::DocView;
use crate::platform_macos::with_runtime;
use crate::ui::doc_lens::DocLens;
use crate::view::vk::*;

/// 查找条的输入状态（每 tab 一份，存在 `TabState.find`）。
#[derive(Default)]
pub struct FindState {
    pub active: bool,
    pub query: String,
    /// IME 组合串（尚未上屏）；显示为带下划线的 marked text。
    pub marked: String,
    /// 当前命中在 `find_matches` 列表中的下标（`find_next` 轮转用；query 变化时清空）。
    pub current: Option<usize>,
}

impl FindState {
    pub fn clear(&mut self) {
        self.active = false;
        self.query.clear();
        self.marked.clear();
        self.current = None;
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn string_value(value: &AnyObject) -> Option<String> {
    if let Some(string) = value.downcast_ref::<NSString>() {
        return Some(string.to_string());
    }
    if let Some(attributed) = value.downcast_ref::<NSAttributedString>() {
        return Some(attributed.string().to_string());
    }
    None
}

/// 让系统输入法重新读 `firstRectForCharacterRange:`（文本/光标变化后）。
pub fn refresh_coordinates(view: &DocView) {
    if let Some(context) = view.inputContext() {
        context.invalidateCharacterCoordinates();
    }
}

fn find_active() -> bool {
    with_runtime(|rt| rt.find_is_active())
}

fn is_manuscript() -> bool {
    with_runtime(|rt| {
        rt.main_view == MainView::Editor
            && rt.interactive_page.is_none()
            && rt.active_tab().is_some_and(|tab| tab.lens == DocLens::Manuscript)
    })
}

/// `insertText:` 上屏：查找条开着时写 query；否则插进当前 tab 的 buffer。
pub fn insert_text(value: &AnyObject) {
    let Some(text) = string_value(value) else {
        return;
    };
    eprintln!("[ime] insertText: {text:?}");
    if text.is_empty() {
        return;
    }
    if with_runtime(|rt| rt.title_edit.is_some()) {
        with_runtime(|rt| {
            if let Some(edit) = rt.title_edit.as_mut() {
                if edit.field.buffer.composition().is_some() {
                    edit.field.buffer.commit_composition(&text);
                } else {
                    edit.field.buffer.insert(&text);
                }
                edit.error.clear();
                rt.dirty = true;
            }
        });
        return;
    }
    if with_runtime(|rt| rt.sidebar_edit.is_some()) {
        with_runtime(|rt| {
            if let Some(edit) = rt.sidebar_edit.as_mut() {
                if edit.field.buffer.composition().is_some() {
                    edit.field.buffer.commit_composition(&text);
                } else {
                    edit.field.buffer.insert(&text);
                }
                edit.error.clear();
                rt.dirty = true;
            }
        });
        return;
    }
    if find_active() {
        with_runtime(|rt| {
            if let Some(find) = rt.find_state_mut() {
                find.marked.clear();
                find.query.push_str(&text);
                find.current = None;
                rt.dirty = true;
            }
        });
    } else if is_manuscript() {
        with_runtime(|rt| {
            if let Some(tab) = rt.active_tab_mut() {
                if tab.buffer.composition().is_some() {
                    // IME 上屏：用 insertText 的文本替换组合串（不重复插入）。
                    tab.buffer.commit_composition(&text);
                } else {
                    tab.buffer.insert(&text);
                }
                // 连续输入要在同一个 undo 组里（TextBuffer 自己做 Typing 合并）——
                // 这里不能 break_undo_group；Enter / 粘贴 / 切换 tab 才断组。
                rt.dirty = true;
            }
            rt.scroll_caret_into_view();
        });
    } else {
        // 演示 / 导图 / 互动页只读：只把文本当作查找输入（老路），不碰正文。
        insert_str(&text);
    }
}

/// 没有组合串的普通文本（keyDown 兜底路径 / 直接上屏）。
pub fn insert_str(text: &str) {
    if text.is_empty() {
        return;
    }
    if find_active() {
        with_runtime(|rt| {
            if let Some(find) = rt.find_state_mut() {
                find.marked.clear();
                find.query.push_str(text);
                find.current = None;
                rt.dirty = true;
            }
        });
        return;
    }
    if is_manuscript() {
        with_runtime(|rt| {
            if let Some(tab) = rt.active_tab_mut() {
                tab.buffer.insert(text);
                rt.dirty = true;
            }
            rt.scroll_caret_into_view();
        });
        return;
    }
    // 只读视图：退回查找条（打开 It）。
    with_runtime(|rt| {
        if let Some(find) = rt.find_state_mut() {
            if !find.active {
                find.active = true;
            }
            find.marked.clear();
            find.query.push_str(text);
            find.current = None;
            rt.dirty = true;
        }
    });
}

/// Backspace：查找条里先取消组合串再删 query；编辑时交给 `DocPane::handle_key(VK_BACK)`
/// （`ui::rich::delete(buffer, true, parsed)` 合并段）。
pub fn backspace(view: &DocView) {
    if find_active() {
        let changed = with_runtime(|rt| {
            let Some(find) = rt.find_state_mut() else { return false };
            if !find.marked.is_empty() {
                find.marked.clear();
            } else if find.query.pop().is_some() {
                find.current = None;
            } else {
                return false;
            }
            rt.dirty = true;
            true
        });
        if changed {
            refresh_coordinates(view);
            crate::platform_macos::request_redraw();
        }
        return;
    }
    if crate::platform_macos::edit::edit_key(VK_BACK, false, false) {
        refresh_coordinates(view);
        crate::platform_macos::request_redraw();
    }
}

/// `setMarkedText:selectedRange:replacementRange:`：正常编辑写组合串，
/// 查找条开着时写 `find.marked`。
pub fn set_marked(value: &AnyObject, selected_range: NSRange) {
    let text = string_value(value).unwrap_or_default();
    eprintln!(
        "[ime] setMarkedText: {text:?} selected={}..{}",
        selected_range.location,
        selected_range.location + selected_range.length
    );
    if with_runtime(|rt| rt.title_edit.is_some()) {
        let cursor = crate::ui::editor::byte_offset_from_utf16(
            &text,
            selected_range.location.min(utf16_len(&text)),
        );
        with_runtime(|rt| {
            if let Some(edit) = rt.title_edit.as_mut() {
                edit.field.buffer.set_composition(&text, cursor);
                edit.error.clear();
                rt.dirty = true;
            }
        });
        return;
    }
    if with_runtime(|rt| rt.sidebar_edit.is_some()) {
        let cursor = crate::ui::editor::byte_offset_from_utf16(
            &text,
            selected_range.location.min(utf16_len(&text)),
        );
        with_runtime(|rt| {
            if let Some(edit) = rt.sidebar_edit.as_mut() {
                edit.field.buffer.set_composition(&text, cursor);
                edit.error.clear();
                rt.dirty = true;
            }
        });
        return;
    }
    if find_active() {
        with_runtime(|rt| {
            if let Some(find) = rt.find_state_mut() {
                find.marked = text.clone();
                rt.dirty = true;
            }
        });
        return;
    }
    if !is_manuscript() {
        return;
    }
    // selectedRange 是相对 marked text 的 UTF-16 位移 → TextBuffer::set_composition 的字节光标。
    let cursor = crate::ui::editor::byte_offset_from_utf16(
        &text,
        selected_range.location.min(utf16_len(&text)),
    );
    with_runtime(|rt| {
        if let Some(tab) = rt.active_tab_mut() {
            tab.buffer.set_composition(&text, cursor);
            rt.dirty = true;
        }
    });
}

/// `unmarkText`：取消组合串（不提交）。
pub fn unmark() {
    if with_runtime(|rt| rt.title_edit.is_some()) {
        with_runtime(|rt| {
            if let Some(edit) = rt.title_edit.as_mut() {
                edit.field.buffer.cancel_composition();
                rt.dirty = true;
            }
        });
        return;
    }
    if with_runtime(|rt| rt.sidebar_edit.is_some()) {
        with_runtime(|rt| {
            if let Some(edit) = rt.sidebar_edit.as_mut() {
                edit.field.buffer.cancel_composition();
                rt.dirty = true;
            }
        });
        return;
    }
    if find_active() {
        with_runtime(|rt| {
            if let Some(find) = rt.find_state_mut() {
                if !find.marked.is_empty() {
                    find.marked.clear();
                    rt.dirty = true;
                }
            }
        });
        return;
    }
    with_runtime(|rt| {
        if let Some(tab) = rt.active_tab_mut() {
            if tab.buffer.composition().is_some() {
                tab.buffer.cancel_composition();
                rt.dirty = true;
            }
        }
    });
}

pub fn has_marked() -> bool {
    with_runtime(|rt| {
        if let Some(edit) = rt.title_edit.as_ref() {
            return edit.field.buffer.composition().is_some();
        }
        if let Some(edit) = rt.sidebar_edit.as_ref() {
            return edit.field.buffer.composition().is_some();
        }
        if let Some(find) = rt.find_state() {
            if find.active {
                return !find.marked.is_empty();
            }
        }
        rt.active_tab()
            .is_some_and(|tab| tab.buffer.composition().is_some())
    })
}

/// 以 UTF-16 计的 selectedRange（编辑时 = buffer 选区；查找时 = query 末尾）。
pub fn selected_range() -> NSRange {
    with_runtime(|rt| {
        if let Some(edit) = rt.title_edit.as_ref() {
            let (start, end) = edit.field.buffer.selection();
            let location = edit.field.buffer.utf16_offset(start);
            let length = edit.field.buffer.utf16_offset(end) - location;
            return NSRange::new(location, length);
        }
        if let Some(edit) = rt.sidebar_edit.as_ref() {
            let (start, end) = edit.field.buffer.selection();
            let location = edit.field.buffer.utf16_offset(start);
            let length = edit.field.buffer.utf16_offset(end) - location;
            return NSRange::new(location, length);
        }
        if let Some(find) = rt.find_state() {
            if find.active {
                return NSRange::new(utf16_len(&find.query), 0);
            }
        }
        let Some(tab) = rt.active_tab() else {
            return NSRange::new(0, 0);
        };
        let (start, end) = tab.buffer.selection();
        let location = tab.buffer.utf16_offset(start);
        let length = tab.buffer.utf16_offset(end) - location;
        NSRange::new(location, length)
    })
}

/// 组合串范围。没有组合串时返回 {NSNotFound, 0}（Cocoa 约定）。
pub fn marked_range() -> NSRange {
    with_runtime(|rt| {
        if let Some(edit) = rt.title_edit.as_ref() {
            return if let Some(composition) = edit.field.buffer.composition() {
                let start = edit.field.buffer.utf16_offset(composition.start);
                NSRange::new(start, utf16_len(&composition.text))
            } else {
                NSRange::new(NSNotFound as usize, 0)
            };
        }
        if let Some(edit) = rt.sidebar_edit.as_ref() {
            return if let Some(composition) = edit.field.buffer.composition() {
                let start = edit.field.buffer.utf16_offset(composition.start);
                NSRange::new(start, utf16_len(&composition.text))
            } else {
                NSRange::new(NSNotFound as usize, 0)
            };
        }
        if let Some(find) = rt.find_state() {
            if find.active {
                let start = utf16_len(&find.query);
                return if find.marked.is_empty() {
                    NSRange::new(NSNotFound as usize, 0)
                } else {
                    NSRange::new(start, utf16_len(&find.marked))
                };
            }
        }
        let Some(tab) = rt.active_tab() else {
            return NSRange::new(NSNotFound as usize, 0);
        };
        if let Some(composition) = tab.buffer.composition() {
            let start = tab.buffer.utf16_offset(composition.start);
            NSRange::new(start, utf16_len(&composition.text))
        } else {
            NSRange::new(NSNotFound as usize, 0)
        }
    })
}

fn current_shift() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.currentEvent().is_some_and(|event| {
        event
            .modifierFlags()
            .contains(NSEventModifierFlags::Shift)
    })
}

fn edit_key_here(vk: u16, shift: bool) -> bool {
    crate::platform_macos::edit::edit_key(vk, shift, false)
}

/// `doCommandBySelector:`：系统输入法把命令交回客户端（方向键 / 回车 / 删除等）。
pub fn do_command(view: &DocView, selector: Sel) {
    let name = selector.name().to_string_lossy();
    let name = name.as_ref();
    eprintln!("[ime] doCommandBySelector: {name}");
    let shift = current_shift();
    if with_runtime(|rt| rt.title_edit.is_some()) {
        match name {
            "insertNewline:" | "insertNewlineIgnoringFieldEditor:" => {
                with_runtime(|rt| {
                    rt.commit_title_edit();
                });
            }
            "cancelOperation:" | "complete:" => {
                with_runtime(|rt| rt.cancel_title_edit());
            }
            "deleteBackward:" => {
                with_runtime(|rt| {
                    if let Some(edit) = rt.title_edit.as_mut() {
                        edit.field.key(VK_BACK, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            "deleteForward:" => {
                with_runtime(|rt| {
                    if let Some(edit) = rt.title_edit.as_mut() {
                        edit.field.key(VK_DELETE, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            "moveLeft:" | "moveRight:" | "moveUp:" | "moveDown:" | "moveToBeginningOfDocument:"
            | "moveToEndOfDocument:" => {
                let vk = match name {
                    "moveLeft:" => VK_LEFT,
                    "moveRight:" => VK_RIGHT,
                    "moveUp:" => VK_UP,
                    "moveDown:" => VK_DOWN,
                    "moveToBeginningOfDocument:" => VK_HOME,
                    _ => VK_END,
                };
                with_runtime(|rt| {
                    if let Some(edit) = rt.title_edit.as_mut() {
                        edit.field.key(vk, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            _ => {}
        }
        crate::platform_macos::request_redraw();
        return;
    }
    if with_runtime(|rt| rt.sidebar_edit.is_some()) {
        match name {
            "insertNewline:" | "insertNewlineIgnoringFieldEditor:" => {
                with_runtime(|rt| {
                    rt.commit_sidebar_rename();
                });
            }
            "cancelOperation:" | "complete:" => {
                with_runtime(|rt| rt.cancel_sidebar_rename());
            }
            "deleteBackward:" => {
                with_runtime(|rt| {
                    if let Some(edit) = rt.sidebar_edit.as_mut() {
                        edit.field.key(VK_BACK, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            "deleteForward:" => {
                with_runtime(|rt| {
                    if let Some(edit) = rt.sidebar_edit.as_mut() {
                        edit.field.key(VK_DELETE, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            "moveLeft:" | "moveRight:" | "moveUp:" | "moveDown:" | "moveToBeginningOfDocument:"
            | "moveToEndOfDocument:" => {
                let vk = match name {
                    "moveLeft:" => VK_LEFT,
                    "moveRight:" => VK_RIGHT,
                    "moveUp:" => VK_UP,
                    "moveDown:" => VK_DOWN,
                    "moveToBeginningOfDocument:" => VK_HOME,
                    _ => VK_END,
                };
                with_runtime(|rt| {
                    if let Some(edit) = rt.sidebar_edit.as_mut() {
                        edit.field.key(vk, shift, false);
                        edit.error.clear();
                        rt.dirty = true;
                    }
                });
            }
            _ => {}
        }
        crate::platform_macos::request_redraw();
        return;
    }
    if find_active() {
        match name {
            "insertNewline:" | "insertNewlineIgnoringFieldEditor:" => {
                with_runtime(|rt| {
                    if let Some(find) = rt.find_state_mut() {
                        find.marked.clear();
                        rt.dirty = true;
                    }
                });
                let found = with_runtime(|rt| rt.find_next());
                if found {
                    crate::platform_macos::request_redraw();
                }
            }
            "cancelOperation:" | "complete:" => {
                with_runtime(|rt| {
                    if let Some(find) = rt.find_state_mut() {
                        find.clear();
                        rt.dirty = true;
                    }
                });
                crate::platform_macos::request_redraw();
            }
            "deleteBackward:" => {
                backspace(view);
            }
            "moveUp:" => {
                let changed = with_runtime(|rt| {
                    let current = rt.find_state().and_then(|find| find.current);
                    if current.is_some() {
                        rt.find_prev()
                    } else {
                        rt.scroll_lines(-2.0)
                    }
                });
                if changed {
                    crate::platform_macos::request_redraw();
                }
            }
            "moveDown:" => {
                let changed = with_runtime(|rt| {
                    let current = rt.find_state().and_then(|find| find.current);
                    if current.is_some() {
                        rt.find_next()
                    } else {
                        rt.scroll_lines(2.0)
                    }
                });
                if changed {
                    crate::platform_macos::request_redraw();
                }
            }
            "moveToBeginningOfDocument:" => {
                with_runtime(|rt| {
                    rt.scroll_by(-1_000_000.0);
                });
                crate::platform_macos::request_redraw();
            }
            "moveToEndOfDocument:" => {
                with_runtime(|rt| {
                    rt.scroll_by(1_000_000.0);
                });
                crate::platform_macos::request_redraw();
            }
            _ => {}
        }
        return;
    }
    // 正常正文编辑：把 Cocoa 的选择器映射回 Windows VK，走同一条 DocPane::handle_key。
    let mapped: Option<(u16, bool)> = match name {
        "insertNewline:" | "insertNewlineIgnoringFieldEditor:" | "insertParagraphSeparator:" => {
            Some((VK_RETURN, shift))
        }
        "insertTab:" => Some((VK_TAB, shift)),
        "deleteBackward:" => Some((VK_BACK, shift)),
        "deleteForward:" => Some((VK_DELETE, shift)),
        "moveLeft:" => Some((VK_LEFT, shift)),
        "moveRight:" => Some((VK_RIGHT, shift)),
        "moveUp:" => Some((VK_UP, shift)),
        "moveDown:" => Some((VK_DOWN, shift)),
        "moveLeftAndModifySelection:" => Some((VK_LEFT, true)),
        "moveRightAndModifySelection:" => Some((VK_RIGHT, true)),
        "moveUpAndModifySelection:" => Some((VK_UP, true)),
        "moveDownAndModifySelection:" => Some((VK_DOWN, true)),
        "moveToBeginningOfLine:" => Some((VK_HOME, shift)),
        "moveToEndOfLine:" => Some((VK_END, shift)),
        "moveToBeginningOfDocument:" => Some((VK_HOME, true)),
        "moveToEndOfDocument:" => Some((VK_END, true)),
        "moveToBeginningOfParagraph:" => Some((VK_HOME, shift)),
        "moveToEndOfParagraph:" => Some((VK_END, shift)),
        "selectAll:" => {
            crate::platform_macos::edit::select_all();
            crate::platform_macos::request_redraw();
            return;
        }
        "cancelOperation:" => Some((VK_ESCAPE, false)),
        "pageUp:" | "scrollPageUp:" => Some((0x21, false)),
        "pageDown:" | "scrollPageDown:" => Some((0x22, false)),
        "moveWordLeft:" => Some((VK_LEFT, shift)),
        "moveWordRight:" => Some((VK_RIGHT, shift)),
        _ => None,
    };
    let Some((vk, shift)) = mapped else {
        return;
    };
    // Ctrl+方向 / Ctrl+Home 等：Cocoa 上对应的通常是 Option 词移动；使用 ctrl=false 以匹配
    // 普通 VK 语义（moveToBeginningOfDocument 已用 ctrl=true 的 Home）。
    let ctrl = false;
    if crate::platform_macos::edit::edit_key(vk, shift, ctrl) {
        refresh_coordinates(view);
        crate::platform_macos::request_redraw();
    }
}

/// 候选窗锚点：光标附近的屏幕矩形（`firstRectForCharacterRange:`）。
pub fn first_rect(view: &DocView, range: NSRange) -> NSRect {
    let rect_in_view = with_runtime(|rt| {
        let (width, height) = rt.viewport_size();
        let editor = rt.editor_area(width, height);
        if rt.find_state().is_some_and(|find| find.active) {
            let find = rt.find_state()?;
            use crate::ui::measurement::Backend as _;
            let backend = rt.session.backend.clone();
            let style = crate::ui::draw::TextStyle::Search;
            let shape = |text: &str| {
                backend
                    .shape(text, style, crate::ui::text::Emphasis::None)
                    .map(|shape| shape.width)
                    .unwrap_or(0.0)
            };
            let prefix = format!("Find: {}", find.query);
            let x = editor.left + 14.0 + shape(&prefix) + shape(&find.marked);
            return Some(NSRect::new(
                NSPoint::new(x as f64, editor.top as f64 + 6.0),
                NSSize::new(2.0, 20.0),
            ));
        }
        let Some(tab) = rt.active_tab() else {
            return None;
        };
        let caret = tab
            .pane
            .caret_rect(editor, &tab.buffer, tab.scroll)?;
        Some(NSRect::new(
            NSPoint::new(caret.left as f64, caret.top as f64),
            NSSize::new(
                caret.width().max(2.0) as f64,
                caret.height().max(1.0) as f64,
            ),
        ))
    });
    let Some(rect_in_view) = rect_in_view else {
        let _ = range;
        return NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
    };
    let Ok(window) = view.window().ok_or(()) else {
        let _ = range;
        return NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
    };
    let rect_in_window = view.convertRect_toView(rect_in_view, None);
    let rect = window.convertRectToScreen(rect_in_window);
    eprintln!(
        "[ime] firstRect -> screen ({:.1},{:.1}) {:.1}x{:.1} (len {})",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height, range.length
    );
    rect
}

/// 空 `validAttributesForMarkedText`。
pub fn empty_attributes(
) -> objc2::rc::Retained<objc2_foundation::NSArray<objc2_foundation::NSAttributedStringKey>> {
    let _mtm = MainThreadMarker::new();
    objc2_foundation::NSArray::new()
}
