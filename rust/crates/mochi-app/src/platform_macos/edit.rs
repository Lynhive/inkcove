//! C-007 #22：正文编辑动作（键盘 → DocPane::handle_key、剪贴板、undo / redo / select-all）。

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::platform_macos::tabs::MainView;
use crate::platform_macos::{with_runtime, Runtime};
use crate::ui::doc_lens::DocLens;
use crate::view::vk::*;

/// 把 VK 交给当前 tab 的 `DocPane::handle_key`；处理了就把光标滚进视野并重画。
pub fn edit_key(vk: u16, shift: bool, ctrl: bool) -> bool {
    let handled = with_runtime(|rt| {
        if rt.main_view != MainView::Editor || rt.interactive_page.is_some() {
            return false;
        }
        let Some(index) = rt.active else { return false };
        let Some(tab) = rt.tabs.get(index) else { return false };
        if tab.lens != DocLens::Manuscript || tab.find.active {
            return false;
        }
        let outcome = {
            let tab = &mut rt.tabs[index];
            tab.pane
                .handle_key(&mut tab.buffer, vk, shift, ctrl)
        };
        if !outcome.handled {
            return false;
        }
        if outcome.text_changed && (vk == VK_RETURN || vk == VK_TAB) {
            rt.tabs[index].buffer.break_undo_group();
        }
        rt.scroll_caret_into_view();
        rt.dirty = true;
        true
    });
    handled
}

/// ⌘Z：undo（当前 tab）。
pub fn undo() -> bool {
    let mut changed = with_runtime(|rt| {
        let Some(tab) = rt.active_tab_mut() else { return false };
        if tab.lens != DocLens::Manuscript {
            return false;
        }
        let changed = tab.buffer.undo();
        if changed {
            tab.buffer.break_undo_group();
            rt.dirty = true;
        }
        changed
    });
    if !changed {
        changed = with_runtime(|rt| rt.undo_title_rename());
    }
    if changed {
        with_runtime(|rt| rt.scroll_caret_into_view());
    }
    changed
}

/// ⇧⌘Z：redo（当前 tab）。
pub fn redo() -> bool {
    let mut changed = with_runtime(|rt| {
        let Some(tab) = rt.active_tab_mut() else { return false };
        if tab.lens != DocLens::Manuscript {
            return false;
        }
        let changed = tab.buffer.redo();
        if changed {
            tab.buffer.break_undo_group();
            rt.dirty = true;
        }
        changed
    });
    if !changed {
        changed = with_runtime(|rt| rt.redo_title_rename());
    }
    if changed {
        with_runtime(|rt| rt.scroll_caret_into_view());
    }
    changed
}

/// ⌘A：全选当前 buffer。
pub fn select_all() -> bool {
    with_runtime(|rt| {
        let Some(tab) = rt.active_tab_mut() else { return false };
        if tab.lens != DocLens::Manuscript {
            return false;
        }
        tab.buffer.select_all();
        rt.dirty = true;
        true
    })
}

fn active_selection_text() -> Option<String> {
    with_runtime(|rt| {
        rt.active_tab().and_then(|tab| {
            if tab.lens != DocLens::Manuscript {
                return None;
            }
            let text = tab.buffer.selected_text().to_owned();
            (!text.is_empty()).then_some(text)
        })
    })
}

fn write_pasteboard(text: &str) {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

/// ⌘C：复制当前选区到 NSPasteboard。
pub fn copy_selection() -> bool {
    let Some(text) = active_selection_text() else {
        return false;
    };
    write_pasteboard(&text);
    eprintln!("[inkcove] copy {} bytes", text.len());
    true
}

/// ⌘X：剪切当前选区（复制 + 删除选区）。
pub fn cut_selection() -> bool {
    let Some(text) = active_selection_text() else {
        return false;
    };
    write_pasteboard(&text);
    let changed = with_runtime(|rt| {
        let Some(tab) = rt.active_tab_mut() else { return false };
        let (start, end) = tab.buffer.selection();
        if start == end {
            return false;
        }
        tab.buffer.replace_range(start..end, "");
        tab.buffer.break_undo_group();
        rt.dirty = true;
        true
    });
    if changed {
        with_runtime(|rt| rt.scroll_caret_into_view());
    }
    eprintln!("[inkcove] cut {} bytes", text.len());
    changed
}

/// ⌘V：把 NSPasteboard 的文本插到当前 tab 的光标 / 选区。
pub fn paste_clipboard() -> bool {
    let pasteboard = NSPasteboard::generalPasteboard();
    let Some(string) = pasteboard.stringForType(unsafe { NSPasteboardTypeString }) else {
        return false;
    };
    let text = string.to_string();
    if text.is_empty() {
        return false;
    }
    let changed = with_runtime(|rt| {
        let Some(tab) = rt.active_tab_mut() else { return false };
        if tab.lens != DocLens::Manuscript {
            return false;
        }
        tab.buffer.break_undo_group();
        tab.buffer.insert(&text);
        tab.buffer.break_undo_group();
        rt.dirty = true;
        true
    });
    if changed {
        with_runtime(|rt| rt.scroll_caret_into_view());
    }
    eprintln!("[inkcove] paste {} bytes", text.len());
    changed
}

/// 一个 `Runtime` 上的便捷封装（给 `DocView` 的菜单 selector 用）。
impl Runtime {
    pub fn save_active_tab(&mut self) -> bool {
        crate::platform_macos::save::save_active(self)
    }

    pub fn show_find_here(&mut self) {
        if self.main_view == crate::platform_macos::tabs::MainView::Editor
            && self.interactive_page.is_some()
        {
            self.interactive_find.active = true;
            self.interactive_find.marked.clear();
            self.dirty = true;
            return;
        }
        let _ = self.set_lens_from_shortcut(DocLens::Manuscript);
        if let Some(tab) = self.active_tab_mut() {
            tab.find.active = true;
            tab.find.marked.clear();
            tab.buffer.cancel_composition();
        }
        self.dirty = true;
    }

    pub fn set_lens_from_shortcut(&mut self, lens: DocLens) -> bool {
        self.set_lens(lens)
    }
}
