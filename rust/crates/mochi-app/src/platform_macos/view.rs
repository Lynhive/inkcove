//! 自绘文档视图：`NSView` 子类（isFlipped / wantsLayer / acceptsFirstResponder）。
//!
//! `drawRect:` → `Runtime::ensure_frame`（parse → layout → paint → DrawList → Skia）
//! → `CGImage` → CGContext；`keyDown:` → `NSTextInputContext.handleEvent:` 优先；
//! 没被输入法消费才做文档区自己的滚动/点选/键盘。
//! `NSTextInputClient` 的实现也在本文件的 `define_class!` 里（协议方法与类在同一宏）。

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSEvent, NSGraphicsContext, NSResponder, NSTextInputClient, NSView,
};
use objc2_core_graphics::CGContext;
use objc2_core_foundation::{CGRect, CGPoint, CGSize};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSObject, NSRange, NSRect, NSPoint,
    NSUInteger,
};

use crate::platform_macos::{request_redraw, with_runtime};
use crate::platform_macos::text_input;

pub struct DocViewIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "InkcoveDocView"]
    #[ivars = DocViewIvars]
    pub struct DocView;

    impl DocView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            paint_view(self);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            handle_key_down(self, event);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            handle_scroll(self, event);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            handle_mouse_down(self, event);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            handle_mouse_up(self, event);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            handle_right_mouse_down(self, event);
        }

        #[unsafe(method(contextRename:))]
        fn context_rename(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::rename_context_target();
        }

        #[unsafe(method(contextCopyPath:))]
        fn context_copy_path(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::copy_context_path();
        }

        #[unsafe(method(contextRevealPath:))]
        fn context_reveal_path(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::reveal_context_path();
        }

        #[unsafe(method(contextDuplicateFile:))]
        fn context_duplicate_file(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::duplicate_context_target();
        }

        #[unsafe(method(contextDeleteFile:))]
        fn context_delete_file(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::delete_context_target();
        }

        #[unsafe(method(contextAddToTabBar:))]
        fn context_add_to_tab_bar(&self, _sender: &AnyObject) {
            crate::platform_macos::file_actions::add_context_target_to_tab_bar();
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            handle_mouse_dragged(self, event);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let point = nsview(self).convertPoint_fromView(event.locationInWindow(), None);
            let changed = with_runtime(|runtime| {
                runtime.pointer_moved(point.x as f32, point.y as f32);
                runtime.dirty
            });
            let cursor = with_runtime(|runtime| runtime.cursor_kind);
            match cursor {
                crate::platform_macos::CursorKind::Pointing => {
                    objc2_app_kit::NSCursor::pointingHandCursor().set();
                }
                crate::platform_macos::CursorKind::ResizeHorizontal => {
                    objc2_app_kit::NSCursor::resizeLeftRightCursor().set();
                }
                crate::platform_macos::CursorKind::Arrow => {
                    objc2_app_kit::NSCursor::arrowCursor().set();
                }
            }
            if changed {
                request_redraw();
            }
        }

        // ---------- Edit 菜单（responder chain → DocView） ----------
        #[unsafe(method(undo:))]
        fn undo_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::undo() {
                text_input::refresh_coordinates(self);
                request_redraw();
            }
        }

        #[unsafe(method(redo:))]
        fn redo_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::redo() {
                text_input::refresh_coordinates(self);
                request_redraw();
            }
        }

        #[unsafe(method(cut:))]
        fn cut_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::cut_selection() {
                text_input::refresh_coordinates(self);
                request_redraw();
            }
        }

        #[unsafe(method(copy:))]
        fn copy_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::copy_selection() {
                request_redraw();
            }
        }

        #[unsafe(method(paste:))]
        fn paste_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::paste_clipboard() {
                text_input::refresh_coordinates(self);
                request_redraw();
            }
        }

        #[unsafe(method(selectAll:))]
        fn select_all_action(&self, _sender: Option<&AnyObject>) {
            if crate::platform_macos::edit::select_all() {
                text_input::refresh_coordinates(self);
                request_redraw();
            }
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            // 跨屏 dragging 时 backingScaleFactor 变了：强制重算一帧（Retina 清晰）。
            with_runtime(|runtime| runtime.dirty = true);
            request_redraw();
        }
    }

    unsafe impl NSObjectProtocol for DocView {}

    unsafe impl NSTextInputClient for DocView {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text(&self, string: &AnyObject, _replacement_range: NSRange) {
            text_input::insert_text(string);
            text_input::refresh_coordinates(self);
            request_redraw();
        }

        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command_by_selector(&self, selector: objc2::runtime::Sel) {
            text_input::do_command(self, selector);
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked_text(
            &self,
            string: &AnyObject,
            selected_range: NSRange,
            _replacement_range: NSRange,
        ) {
            text_input::set_marked(string, selected_range);
            text_input::refresh_coordinates(self);
            request_redraw();
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            text_input::unmark();
            text_input::refresh_coordinates(self);
            request_redraw();
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            text_input::selected_range()
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            text_input::marked_range()
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            text_input::has_marked()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributed_substring(
            &self,
            _range: NSRange,
            _actual_range: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(
            &self,
        ) -> Retained<NSArray<NSAttributedStringKey>> {
            text_input::empty_attributes()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect_for_character_range(
            &self,
            range: NSRange,
            actual_range: *mut NSRange,
        ) -> NSRect {
            if !actual_range.is_null() {
                *actual_range = range;
            }
            text_input::first_rect(self, range)
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, _point: NSPoint) -> NSUInteger {
            0
        }
    }
);

impl DocView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DocViewIvars);
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

fn nsview(view: &DocView) -> &NSView {
    view.as_super()
}

/// 一帧：从 Runtime 拿 CGImage，画进当前 NSGraphicsContext 的 CGContext。
fn paint_view(view: &DocView) {
    let view_ns = nsview(view);
    let bounds = view_ns.bounds();
    let width = bounds.size.width as f32;
    let height = bounds.size.height as f32;
    if width < 1.0 || height < 1.0 {
        return;
    }
    // 显示器缩放：必须在 Retina 上按 backingScaleFactor 出像素（不发糊）。
    let scale = view_ns
        .window()
        .map(|window| window.backingScaleFactor() as f32)
        .unwrap_or(1.0)
        .max(0.5);
    let ok = with_runtime(|runtime| runtime.ensure_frame(width, height, scale));
    if !ok {
        return;
    }
    let Some(graphics) = NSGraphicsContext::currentContext() else {
        eprintln!("[inkcove] drawRect: no NSGraphicsContext");
        return;
    };
    let context: Retained<CGContext> = graphics.CGContext();
    let ctx: &CGContext = &context;
    with_runtime(|runtime| {
        if let Some(frame) = &runtime.frame {
            // SAFETY: CGContext 是当前 drawRect 的上下文；view 是 flipped（y 向下），
            // 而 CGImage 原点在左下——翻一次 y 让位图上缘贴到视图上缘。
            unsafe {
                CGContext::save_g_state(Some(ctx));
                CGContext::translate_ctm(Some(ctx), 0.0, height as f64);
                CGContext::scale_ctm(Some(ctx), 1.0, -1.0);
                CGContext::draw_image(
                    Some(ctx),
                    CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64)),
                    Some(&*frame.image),
                );
                CGContext::restore_g_state(Some(ctx));
            }
        }
    });
}

fn handle_key_down(view: &DocView, event: &NSEvent) {
    eprintln!(
        "[key] keyDown code={} chars={:?} flags={:?}",
        event.keyCode(),
        event.characters().map(|s| s.to_string()),
        event.modifierFlags()
    );
    let flags = event.modifierFlags();
    let command = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let optional = flags.contains(objc2_app_kit::NSEventModifierFlags::Option)
        || flags.contains(objc2_app_kit::NSEventModifierFlags::Control);
    let code = event.keyCode();

    // C-016: document filename-title inline editor (source app/title.rs).
    // Returning false after a successful Cmd+S commit lets the normal save
    // shortcut below run against the just-renamed tab.
    if with_runtime(|runtime| runtime.title_edit.is_some())
        && handle_title_edit_key(view, event)
    {
        return;
    }

    // C-014: the file-tree rename field is drawn by the shared inline editor
    // (the same component the Windows source uses), not by a modal dialog.
    // Route its text input through the same NSTextInputContext so IME works.
    if with_runtime(|runtime| runtime.sidebar_edit.is_some()) {
        handle_sidebar_rename_key(view, event);
        return;
    }

    // 1) ⌘ 组合：App 级快捷键优先（菜单同款；菜单快捷键会被 NSMenu 先吃掉，这里兜底）。
    if command {
        let mut handled = match code {
            0 => crate::platform_macos::edit::select_all(),        // ⌘A
            1 => with_runtime(|runtime| runtime.save_active_tab()), // ⌘S
            3 => {
                with_runtime(|runtime| runtime.show_find_here());
                true
            } // ⌘F
            6 => {
                if shift {
                    crate::platform_macos::edit::redo() // ⇧⌘Z
                } else {
                    crate::platform_macos::edit::undo() // ⌘Z
                }
            }
            7 => crate::platform_macos::edit::cut_selection(),   // ⌘X
            8 => crate::platform_macos::edit::copy_selection(),  // ⌘C
            9 => crate::platform_macos::edit::paste_clipboard(), // ⌘V
            35 if shift => {
                // C-008：⇧⌘P 开 / 关命令面板。
                with_runtime(|runtime| {
                    if runtime.command.is_some() {
                        runtime.close_command_palette();
                    } else {
                        runtime.open_command_palette();
                    }
                });
                true
            }
            _ => false,
        };
        if !handled {
            if let Some(vk) = mac_key_to_vk(code) {
                handled = with_runtime(|runtime| runtime.mindmap_shortcut(vk, shift));
            }
        }
        if handled {
            request_redraw();
        }
        return;
    }

    // C-008：命令面板 overlay（Esc / ↑↓ / Enter / 输入）。
    if with_runtime(|runtime| runtime.command.is_some()) {
        handle_command_key(event);
        return;
    }
    // C-008：侧栏搜索框聚焦时，键先给搜索框。
    if with_runtime(|runtime| runtime.sidebar_search_focused) {
        handle_sidebar_search_key(event);
        return;
    }
    // C-008：独立页：Esc 返回；其它键不落到被盖住的正文。
    let on_page = with_runtime(|runtime| {
        matches!(
            runtime.main_view,
            crate::platform_macos::tabs::MainView::Page(_)
        )
    });
    if on_page {
        if code == 53 {
            with_runtime(|runtime| {
                runtime.close_page();
            });
            request_redraw();
        }
        return;
    }

    // 独立互动页：键盘直接派给页面（旧路）。
    let interactive = with_runtime(|runtime| runtime.interactive_page.is_some());
    let interactive_find = with_runtime(|runtime| runtime.find_is_active());
    if interactive && !interactive_find {
        handle_interactive_key(view, event);
        return;
    }
    // 三视图「演示」：按 Windows `presentation_key` 的键位换页/滚动，Esc 回文稿。
    let presentation = with_runtime(|runtime| {
        runtime.active_tab().is_some_and(|tab| {
            tab.lens == crate::ui::doc_lens::DocLens::Presentation
        })
    });
    if presentation && !interactive {
        handle_presentation_key(view, event);
        return;
    }

    // C-008 (#35)：文稿（Manuscript）里的互动块先吃普通键（在 IME context 之前，
    // 与 Windows `interactive_key` → edit key 的顺序一致）。带 ⌘/Ctrl/Option 的归 App。
    if !optional {
        if let Some(vk) = mac_key_to_vk(code) {
            if with_runtime(|runtime| runtime.manuscript_embed_key(vk, shift)) {
                request_redraw();
                return;
            }
        }
    }

    // 2) 输入法优先（组合串 / 上屏 / 命令）。
    if let Some(context) = nsview(view).inputContext() {
        if context.handleEvent(event) {
            request_redraw();
            return;
        }
    }

    // 3) 输入法没吃的键 → Windows VK → DocPane::handle_key。
    let shift_now = shift;
    let ctrl = flags.contains(objc2_app_kit::NSEventModifierFlags::Control);
    if let Some(vk) = mac_key_to_vk(code) {
        if crate::platform_macos::edit::edit_key(vk, shift_now, ctrl) {
            text_input::refresh_coordinates(view);
            request_redraw();
            return;
        }
    }

    // 4) 都没吃的：滚动 / 关闭查找 / 其它兜底。
    match code {
        // Escape：关闭查找条（清掉输入状态）；否则取消 IME 组合串。
        53 => {
            let was_active = with_runtime(|runtime| {
                let active = runtime.find_is_active();
                if let Some(find) = runtime.find_state_mut() {
                    find.clear();
                }
                if let Some(tab) = runtime.active_tab_mut() {
                    tab.buffer.cancel_composition();
                }
                runtime.dirty = true;
                active
            });
            if was_active {
                request_redraw();
            }
            return;
        }
        // PageUp / PageDown：页滚动（光标留在原处）。
        116 => {
            with_runtime(|runtime| runtime.scroll_pages(-1.0));
            request_redraw();
            return;
        }
        121 => {
            with_runtime(|runtime| runtime.scroll_pages(1.0));
            request_redraw();
            return;
        }
        // Up / Down：查找打开时跳命中，否则滚动。
        126 => {
            with_runtime(|runtime| {
                let find_active = runtime.find_is_active();
                if find_active {
                    let current = runtime.find_state().and_then(|find| find.current);
                    if current.is_some() {
                        runtime.find_prev();
                    } else {
                        runtime.scroll_lines(-1.2);
                    }
                } else if runtime.main_view == crate::platform_macos::tabs::MainView::Home {
                    runtime.scroll_lines(-1.2);
                }
            });
            request_redraw();
            return;
        }
        125 => {
            with_runtime(|runtime| {
                let find_active = runtime.find_is_active();
                if find_active {
                    let current = runtime.find_state().and_then(|find| find.current);
                    if current.is_some() {
                        runtime.find_next();
                    } else {
                        runtime.scroll_lines(1.2);
                    }
                } else if runtime.main_view == crate::platform_macos::tabs::MainView::Home {
                    runtime.scroll_lines(1.2);
                }
            });
            request_redraw();
            return;
        }
        // Space：Shift+Space = PageUp，否则 PageDown（Home 滚动；编辑里是插入空格，不拦截）。
        49 if !command && !optional => {
            let editing = with_runtime(|runtime| {
                runtime.main_view == crate::platform_macos::tabs::MainView::Editor
                    && runtime.interactive_page.is_none()
                    && runtime.active_tab().is_some_and(|tab| {
                        tab.lens == crate::ui::doc_lens::DocLens::Manuscript && !tab.find.active
                    })
            });
            if editing {
                text_input::insert_str(" ");
                request_redraw();
                return;
            }
            with_runtime(|runtime| runtime.scroll_pages(if shift { -1.0 } else { 1.0 }));
            request_redraw();
            return;
        }
        _ => {}
    }
    if command || optional {
        return;
    }
    if code == 51 {
        // Backspace（输入法没消费时）：退格。
        text_input::backspace(view);
        return;
    }
    // 输入法没消费的普通字符：直接当正文输入（没有组合串的 ASCII 路径）。
    if let Some(chars) = event.characters() {
        let text = chars.to_string();
        if !text.is_empty() && !text.chars().all(|c| c.is_control()) {
            text_input::insert_str(&text);
            text_input::refresh_coordinates(view);
            request_redraw();
        }
    }
}


/// macOS keyCode → Windows virtual-key（只映射 `ui::interactive::key_name` 认识的那些）。
fn mac_key_to_vk(code: u16) -> Option<u16> {
    Some(match code {
        0 => 0x41, 1 => 0x53, 2 => 0x44, 3 => 0x46, 4 => 0x48, 5 => 0x47, 6 => 0x5A, 7 => 0x58,
        8 => 0x43, 9 => 0x56, 11 => 0x42, 12 => 0x51, 13 => 0x57, 14 => 0x45, 15 => 0x52,
        16 => 0x59, 17 => 0x54, 18 => 0x31, 19 => 0x32, 20 => 0x33, 21 => 0x34, 22 => 0x36,
        23 => 0x35, 25 => 0x39, 26 => 0x37, 28 => 0x38, 29 => 0x30, 31 => 0x4F, 32 => 0x55,
        35 => 0x50, 37 => 0x4C, 38 => 0x4A, 40 => 0x4B, 45 => 0x4E, 46 => 0x4D,
        36 => 0x0D, 49 => 0x20, 51 => 0x08, 53 => 0x1B, 117 => 0x2E,
        115 => 0x24, 119 => 0x23, 116 => 0x21, 121 => 0x22,
        123 => 0x25, 124 => 0x27, 125 => 0x28, 126 => 0x26,
        24 => 0xBB, 27 => 0xBD,
        _ => return None,
    })
}

/// 演示模式键盘：→/PageDown/N/Space 下一页；←/PageUp/Backspace/P（+Shift+Space）上一页；
/// Home/End 第一页/最后一页；↑↓ 页内 ±72px；Esc 回文稿。与 Windows `presentation_key` 同键位。
fn handle_presentation_key(view: &DocView, event: &NSEvent) {
    let _ = view;
    let flags = event.modifierFlags();
    let command = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let optional = flags.contains(objc2_app_kit::NSEventModifierFlags::Option)
        || flags.contains(objc2_app_kit::NSEventModifierFlags::Control);
    if command || optional {
        return;
    }
    let Some(vk) = mac_key_to_vk(event.keyCode()) else {
        return;
    };
    let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let handled = with_runtime(|runtime| runtime.presentation_key(vk, shift));
    if handled {
        request_redraw();
        return;
    }
    // `presentation_key` 没吃（普通键）：才给当前 slide 的互动块（Windows key_routing
    // 先 presentation_key，再 interactive_key → embeds.key_down）。
    let handled = with_runtime(|runtime| runtime.slide_embed_key(vk, shift));
    if handled {
        request_redraw();
    }
}

fn handle_interactive_key(view: &DocView, event: &NSEvent) {
    let _ = view;
    let flags = event.modifierFlags();
    let command = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let optional = flags.contains(objc2_app_kit::NSEventModifierFlags::Option)
        || flags.contains(objc2_app_kit::NSEventModifierFlags::Control);
    if command || optional {
        return;
    }
    let Some(vk) = mac_key_to_vk(event.keyCode()) else {
        return;
    };
    let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let handled = with_runtime(|runtime| runtime.interactive_key(vk, shift));
    if handled {
        request_redraw();
        return;
    }
    // 页面没收这个键 → 翻页/滚动互动页内容（与文档区同款：PageUp/Down、Space、↑↓、Home/End）。
    let (_, height) = with_runtime(|runtime| runtime.viewport_size());
    let page = (height * 0.9).max(1.0);
    let changed = with_runtime(|runtime| match vk {
        0x21 => runtime.scroll_by(-page),
        0x22 => runtime.scroll_by(page),
        0x20 => runtime.scroll_by(if shift { -page } else { page }),
        0x26 => runtime.scroll_by(-48.0),
        0x28 => runtime.scroll_by(48.0),
        0x24 => runtime.scroll_by(-1_000_000.0),
        0x23 => runtime.scroll_by(1_000_000.0),
        _ => false,
    });
    if changed {
        request_redraw();
    }
}

fn handle_mouse_up(view: &DocView, event: &NSEvent) {
    let point = nsview(view).convertPoint_fromView(event.locationInWindow(), None);
    with_runtime(|runtime| runtime.pointer_up(point.x as f32, point.y as f32));
    request_redraw();
}


/// C-014: right click / trackpad secondary click on a file-tree row opens the
/// native context menu. The target path is resolved from the same sidebar
/// geometry as left clicks, so scrolled/filtered rows stay correct.
fn handle_right_mouse_down(view: &DocView, event: &NSEvent) {
    let point = nsview(view).convertPoint_fromView(event.locationInWindow(), None);
    let target = with_runtime(|runtime| {
        runtime.open_context_menu_at(point.x as f32, point.y as f32)
    });
    if target.is_some() {
        crate::platform_macos::file_actions::show_context_menu(nsview(view), event);
    }
}

fn handle_sidebar_rename_key(view: &DocView, event: &NSEvent) {
    let code = event.keyCode();
    let flags = event.modifierFlags();
    let command = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let composing = with_runtime(|runtime| {
        runtime
            .sidebar_edit
            .as_ref()
            .is_some_and(|edit| edit.field.buffer.composition().is_some())
    });
    if !composing && code == 53 {
        with_runtime(|runtime| runtime.cancel_sidebar_rename());
        request_redraw();
        return;
    }
    if !composing && code == 36 {
        with_runtime(|runtime| {
            runtime.commit_sidebar_rename();
        });
        request_redraw();
        return;
    }
    if !composing && command && code == 0 {
        with_runtime(|runtime| {
            if let Some(edit) = runtime.sidebar_edit.as_mut() {
                edit.field.select_all();
                edit.error.clear();
                runtime.dirty = true;
            }
        });
        request_redraw();
        return;
    }
    // Let the system input method own composition/candidate handling. Its
    // insertText/setMarkedText/unmark/doCommand callbacks below write into the
    // inline field while sidebar_edit is active.
    if let Some(context) = nsview(view).inputContext() {
        if context.handleEvent(event) {
            request_redraw();
            return;
        }
    }
    if shift || command {
        // Navigation with Shift is accepted below via key mapping; Cmd chords
        // other than select-all are not text-edit operations in this field.
        if command {
            request_redraw();
            return;
        }
    }
    if let Some(vk) = mac_key_to_vk(code) {
        let handled = with_runtime(|runtime| {
            let mut handled = false;
            if let Some(edit) = runtime.sidebar_edit.as_mut() {
                match edit.field.key(vk, shift, false) {
                    crate::ui::widgets::FieldKey::Edited => {
                        edit.error.clear();
                        runtime.dirty = true;
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Submit => {
                        runtime.commit_sidebar_rename();
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Cancel => {
                        runtime.cancel_sidebar_rename();
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Ignored => {}
                }
            }
            handled
        });
        if !handled {
            if let Some(chars) = event.characters() {
                let text = chars.to_string();
                if !text.chars().all(char::is_control) {
                    with_runtime(|runtime| {
                        if let Some(edit) = runtime.sidebar_edit.as_mut() {
                            for ch in text.chars() {
                                edit.field.char(ch);
                            }
                            edit.error.clear();
                            runtime.dirty = true;
                        }
                    });
                }
            }
        }
        request_redraw();
    }
}

fn handle_title_edit_key(view: &DocView, event: &NSEvent) -> bool {
    let code = event.keyCode();
    let flags = event.modifierFlags();
    let command = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let composing = with_runtime(|runtime| {
        runtime
            .title_edit
            .as_ref()
            .is_some_and(|edit| edit.field.buffer.composition().is_some())
    });
    if !composing && code == 53 {
        with_runtime(|runtime| runtime.cancel_title_edit());
        request_redraw();
        return true;
    }
    if !composing && code == 36 {
        with_runtime(|runtime| {
            runtime.commit_title_edit();
        });
        request_redraw();
        return true;
    }
    if command && !composing {
        match code {
            0 => {
                with_runtime(|runtime| {
                    if let Some(edit) = runtime.title_edit.as_mut() {
                        edit.field.select_all();
                        edit.error.clear();
                        runtime.dirty = true;
                    }
                });
                request_redraw();
                return true;
            }
            6 => {
                with_runtime(|runtime| {
                    if let Some(edit) = runtime.title_edit.as_mut() {
                        if shift {
                            edit.field.buffer.redo();
                        } else {
                            edit.field.buffer.undo();
                        }
                        edit.error.clear();
                        runtime.dirty = true;
                    }
                });
                request_redraw();
                return true;
            }
            _ => {
                // Cmd+S (and other commands): commit first. If the new name is
                // invalid, keep the title field open and swallow the shortcut.
                let committed = with_runtime(|runtime| runtime.commit_title_edit());
                if !committed {
                    request_redraw();
                    return true;
                }
                if code == 1 {
                    return false;
                }
                // Other chords continue through the normal command handler.
                return false;
            }
        }
    }
    if let Some(context) = nsview(view).inputContext() {
        if context.handleEvent(event) {
            request_redraw();
            return true;
        }
    }
    if command {
        request_redraw();
        return true;
    }
    if let Some(vk) = mac_key_to_vk(code) {
        let handled = with_runtime(|runtime| {
            let mut handled = false;
            if let Some(edit) = runtime.title_edit.as_mut() {
                match edit.field.key(vk, shift, false) {
                    crate::ui::widgets::FieldKey::Edited => {
                        edit.error.clear();
                        runtime.dirty = true;
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Submit => {
                        runtime.commit_title_edit();
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Cancel => {
                        runtime.cancel_title_edit();
                        handled = true;
                    }
                    crate::ui::widgets::FieldKey::Ignored => {}
                }
            }
            handled
        });
        if !handled {
            if let Some(chars) = event.characters() {
                let text = chars.to_string();
                if !text.chars().all(char::is_control) {
                    with_runtime(|runtime| {
                        if let Some(edit) = runtime.title_edit.as_mut() {
                            for ch in text.chars() {
                                edit.field.char(ch);
                            }
                            edit.error.clear();
                            runtime.dirty = true;
                        }
                    });
                }
            }
        }
        request_redraw();
        return true;
    }
    false
}

fn handle_mouse_dragged(view: &DocView, event: &NSEvent) {
    let point = nsview(view).convertPoint_fromView(event.locationInWindow(), None);
    with_runtime(|runtime| runtime.pointer_drag(point.x as f32, point.y as f32));
    request_redraw();
}


fn handle_scroll(view: &DocView, event: &NSEvent) {
    let delta_y = event.scrollingDeltaY() as f32;
    let delta = if event.hasPreciseScrollingDeltas() {
        delta_y
    } else {
        delta_y * 28.0
    };
    let point = nsview(view).convertPoint_fromView(event.locationInWindow(), None);
    if with_runtime(|runtime| runtime.graph_page_active()) {
        let changed = with_runtime(|runtime| {
            runtime.graph_wheel(point.x as f32, point.y as f32, delta_y)
        });
        if changed {
            request_redraw();
        }
        return;
    }
    let flags = event.modifierFlags();
    let mindmap_zoom = flags.contains(objc2_app_kit::NSEventModifierFlags::Control)
        || flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
    let in_mindmap = with_runtime(|runtime| {
        runtime.interactive_page.is_none()
            && runtime
                .active_tab()
                .is_some_and(|tab| tab.lens == crate::ui::doc_lens::DocLens::MindMap)
    });
    if in_mindmap && mindmap_zoom {
        let changed = with_runtime(|runtime| {
            runtime.mindmap_wheel(point.x as f32, point.y as f32, delta_y / 90.0)
        });
        if changed {
            request_redraw();
        }
        return;
    }
    let presentation = with_runtime(|runtime| {
        runtime.interactive_page.is_none()
            && runtime
                .active_tab()
                .is_some_and(|tab| tab.lens == crate::ui::doc_lens::DocLens::Presentation)
    });
    if presentation {
        // Windows `on_presentation_wheel`：先给当前 slide 的 embeds.wheel；吃了就不翻页。
        let wheel = with_runtime(|runtime| {
            runtime.slide_wheel(point.x as f32, point.y as f32, delta_y / 90.0)
        });
        if wheel {
            request_redraw();
            return;
        }
        let changed = with_runtime(|runtime| runtime.presentation_scroll(-delta));
        if changed {
            request_redraw();
        }
        return;
    }
    // 文稿：指针在互动块上且页面可滚 → 让页面自己滚（Pool::wheel；单位 notches）。
    let wheel = with_runtime(|runtime| {
        runtime.interactive_page.is_none()
            && runtime.active_tab().is_some_and(|tab| {
                tab.lens == crate::ui::doc_lens::DocLens::Manuscript
                    && tab.pane.embeds.wheel(
                        point.x as f32,
                        point.y as f32,
                        delta_y / 90.0,
                    )
            })
    });
    if wheel {
        request_redraw();
        return;
    }
    // AppKit scrollingDeltaY > 0 表示向上滚动内容；文档 offset 增大是向下。
    let changed = with_runtime(|runtime| runtime.scroll_by(-delta));
    if changed {
        request_redraw();
    }
}


fn handle_mouse_down(view: &DocView, event: &NSEvent) {
    let view_ns = nsview(view);
    if let Some(window) = view_ns.window() {
        window.makeFirstResponder(Some(view_ns.as_super()));
    }
    let point = view_ns.convertPoint_fromView(event.locationInWindow(), None);
    let shift = event
        .modifierFlags()
        .contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let followup = with_runtime(|runtime| {
        runtime.graph_shift_down = shift;
        runtime.pointer_down(point.x as f32, point.y as f32)
    });
    match followup {
        Some(crate::platform_macos::pointer::PointerFollowup::OpenEmbedSource {
            from_slide,
            range,
        }) => {
            crate::platform_macos::embed_editor::open_embed_source_dialog(from_slide, range);
        }
        Some(crate::platform_macos::pointer::PointerFollowup::CloseTab(index)) => {
            let _ = with_runtime(|runtime| runtime.close_tab(index));
        }
        Some(crate::platform_macos::pointer::PointerFollowup::ChooseFolder) => {
            // C-008：modal 必须在 `with_runtime` 闭包外（否则 display link 重入 → RefCell already borrowed）。
            if let Some(dir) = crate::platform_macos::app::choose_folder() {
                with_runtime(|runtime| runtime.open_workspace(&dir));
            }
        }
        Some(crate::platform_macos::pointer::PointerFollowup::ChooseFile) => {
            if let Some(path) = crate::platform_macos::app::choose_file() {
                with_runtime(|runtime| runtime.open_path(&path));
            }
        }
        None => {}
    }
    request_redraw();
}


/// 让 `Cell` 等未使用导入不报错（占位用，无运行时作用）。
const _: Option<Cell<u8>> = None;


// ----------------------------------------------------------------------
// C-008：命令面板 / 侧栏搜索的键盘
// ----------------------------------------------------------------------

fn handle_command_key(event: &NSEvent) {
    let code = event.keyCode();
    let shift = event
        .modifierFlags()
        .contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let ctrl = event
        .modifierFlags()
        .contains(objc2_app_kit::NSEventModifierFlags::Control);
    let chars = event.characters().map(|s| s.to_string());
    let changed = with_runtime(|rt| {
        if rt.command.is_none() {
            return false;
        }
        match code {
            53 => {
                rt.command = None;
                rt.dirty = true;
                true
            }
            126 => {
                rt.command_move(-1);
                true
            }
            125 => {
                rt.command_move(1);
                true
            }
            36 => {
                rt.command_run_selected();
                true
            }
            _ => {
                let mut edited = false;
                let mut submit = false;
                if let Some(state) = rt.command.as_mut() {
                    let mut consumed = false;
                    if let Some(vk) = mac_key_to_vk(code) {
                        match state.query.key(vk, shift, ctrl) {
                            crate::ui::widgets::FieldKey::Edited => {
                                edited = true;
                                consumed = true;
                            }
                            crate::ui::widgets::FieldKey::Submit => {
                                submit = true;
                                consumed = true;
                            }
                            crate::ui::widgets::FieldKey::Cancel => {
                                consumed = true;
                            }
                            crate::ui::widgets::FieldKey::Ignored => {}
                        }
                    }
                    if !consumed {
                        if let Some(text) = &chars {
                            for ch in text.chars() {
                                if !ch.is_control() && state.query.char(ch) {
                                    edited = true;
                                }
                            }
                        }
                    }
                    if edited {
                        state.query_changed();
                    }
                }
                if submit {
                    rt.command_run_selected();
                }
                if edited {
                    rt.dirty = true;
                }
                true
            }
        }
    });
    if changed {
        request_redraw();
    }
}

fn handle_sidebar_search_key(event: &NSEvent) {
    let code = event.keyCode();
    let shift = event
        .modifierFlags()
        .contains(objc2_app_kit::NSEventModifierFlags::Shift);
    let ctrl = event
        .modifierFlags()
        .contains(objc2_app_kit::NSEventModifierFlags::Control);
    let chars = event.characters().map(|s| s.to_string());
    with_runtime(|rt| {
        if !rt.sidebar_search_focused {
            return;
        }
        match code {
            53 => rt.sidebar_search_focused = false,
            36 => rt.sidebar_search_focused = false,
            _ => {
                let mut consumed = false;
                if let Some(vk) = mac_key_to_vk(code) {
                    let _ = rt.sidebar_search.key(vk, shift, ctrl);
                    consumed = true;
                }
                if !consumed {
                    if let Some(text) = &chars {
                        for ch in text.chars() {
                            if !ch.is_control() {
                                rt.sidebar_search.char(ch);
                            }
                        }
                    }
                }
            }
        }
        rt.dirty = true;
    });
    request_redraw();
}
