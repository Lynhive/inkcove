//! 捕获输入使用原生 EDIT 控件，外观由 D2D 绘制。
use crate::{
    gfx::Renderer,
    ui::{capture_view, draw::DrawList, layout::Rect},
};

// Win32 EDIT messages (winuser.h)，不引入整套 Common Controls。
mod hotkey;
pub use hotkey::{mark_hotkey_notice, register_hotkey, release_hotkey};
pub const OPEN_ITEM: u32 = WM_APP + 70;
#[derive(Clone)]
pub enum Action {
    File(PathBuf),
    Chat(String),
    Schedule(String),
    Page(usize),
    AskAi(String),
    Command(String),
    VoiceCapture,
}
pub struct Entry {
    pub title: String,
    pub detail: String,
    pub action: Action,
}

const EM_SETSEL: u32 = 0x00b1;
const EM_SETLIMITTEXT: u32 = 0x00c5;
use std::path::PathBuf;
use windows::core::{w, Result};
use windows::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT},
        WindowsAndMessaging::*,
    },
};
struct State {
    owner: HWND,
    root: Option<PathBuf>,
    dark: bool,
    error: String,
    edit: HWND,
    old_edit: isize,
    font: HFONT,
    brush: HBRUSH,
    composing: bool,
    renderer: Renderer,
    pages: [Vec<Entry>; 5],
    page: usize,
    selected: usize,
    pending: Option<Action>,
    drafts: std::collections::HashMap<Option<PathBuf>, String>,
}
impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: 仅在最后一个 `Rc<RefCell<State>>` 释放时于 UI 线程回收 GDI 字体与画刷句柄。
        unsafe {
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            if !self.brush.is_invalid() {
                let _ = DeleteObject(self.brush.into());
            }
        }
    }
}
type SharedState = std::rc::Rc<std::cell::RefCell<State>>;
struct CreateParams {
    state: Option<SharedState>,
}
pub struct Handle(HWND);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 若窗口尚未被父窗口提前销毁，则由唯一持有者 `Handle` 在 UI 线程上调用 `DestroyWindow`。
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}
impl Handle {
    pub fn refresh_theme(&self, dark: bool) {
        // SAFETY: `Handle` 仅在 UI 线程持有与调用；更新状态与发送 Win32 消息严格分段避免重入借用冲突。
        unsafe {
            let _ = SetWindowTextW(
                self.0,
                &windows::core::HSTRING::from(mochi_i18n::text("common.capture.title")),
            );
            let edit = with_state_mut(self.0, |s| {
                s.dark = dark;
                let _ = DeleteObject(s.brush.into());
                s.brush = CreateSolidBrush(COLORREF(if dark { 0x382e28 } else { 0xfbf7f4 }));
                let _ = s.renderer.refresh_text_formats();
                s.edit
            });
            if let Some(shared) = state_rc(self.0) {
                update_font(self.0, &shared);
            }
            if let Some(edit) = edit {
                let _ = InvalidateRect(Some(edit), None, false);
            }
            let _ = InvalidateRect(Some(self.0), None, false);
        }
    }

    pub fn refresh_fonts(&self) {
        // SAFETY: `Handle` 仅在 UI 线程持有与调用；更新字体前先释放 `RefMut<State>` 再发送 `WM_SETFONT`。
        unsafe {
            let edit = with_state_mut(self.0, |s| {
                let _ = s.renderer.refresh_text_formats();
                s.edit
            });
            if let Some(shared) = state_rc(self.0) {
                update_font(self.0, &shared);
            }
            if let Some(edit) = edit {
                let _ = InvalidateRect(Some(edit), None, false);
            }
            let _ = InvalidateRect(Some(self.0), None, false);
        }
    }

    pub fn new(owner: HWND) -> Result<Self> {
        // SAFETY: 注册窗口类并通过栈上 `CreateParams` 将 `Rc<RefCell<State>>` 移交给 `WM_NCCREATE`。
        // 若 `CreateWindowExW` 在 `WM_NCCREATE` 前失败，`CreateParams` 离开作用域自动回收 `State` 与 GDI 画刷，绝不泄漏。
        unsafe {
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.into(),
                lpszClassName: w!("MochiCaptureWindow"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
            let mut params = CreateParams {
                state: Some(std::rc::Rc::new(std::cell::RefCell::new(State {
                    owner,
                    root: None,
                    dark: false,
                    error: String::new(),
                    edit: HWND::default(),
                    old_edit: 0,
                    font: HFONT::default(),
                    brush: CreateSolidBrush(COLORREF(0xfbf7f4)),
                    composing: false,
                    renderer: Renderer::new()?,
                    pages: Default::default(),
                    page: 0,
                    selected: 0,
                    pending: None,
                    drafts: Default::default(),
                }))),
            };
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("MochiCaptureWindow"),
                &windows::core::HSTRING::from(mochi_i18n::text("common.capture.title")),
                // 不用 WS_BORDER：系统非客户区是方角灰线，会破坏自绘的悬浮卡片。
                WS_POPUP,
                0,
                0,
                800,
                520,
                Some(owner),
                None,
                Some(module.into()),
                Some((&mut params as *mut CreateParams).cast::<std::ffi::c_void>()),
            )?;
            Ok(Self(h))
        }
    }
    pub fn hide_if_visible(&self) -> bool {
        // SAFETY: `self.0` 在 `Handle` 生命周期内为有效的捕获窗口句柄。
        unsafe {
            if IsWindowVisible(self.0).as_bool() {
                let _ = ShowWindow(self.0, SW_HIDE);
                true
            } else {
                false
            }
        }
    }
    pub fn take_action(&self) -> Option<Action> {
        with_state_mut(self.0, |s| s.pending.take()).flatten()
    }
    pub fn show(&self, root: Option<PathBuf>, dark: bool, pages: [Vec<Entry>; 5]) {
        // SAFETY: 先借用并更新 `State` 后立即释放 `RefMut<State>`，再调用会同步重入 `WM_SIZE`/`WM_ACTIVATE`/`WM_PAINT` 的 Win32 API。
        unsafe {
            let Some((owner, edit, page, next_draft)) = with_state_mut(self.0, |s| {
                let mut next_draft = None;
                if s.root != root {
                    let current_text = edit_text(s.edit);
                    s.drafts.insert(s.root.clone(), current_text);
                    next_draft = Some(s.drafts.remove(&root).unwrap_or_default());
                    s.page = 0;
                }
                s.pages = pages;
                s.selected = s.selected.min(s.pages[s.page].len().saturating_sub(1));
                s.root = root;
                s.dark = dark;
                s.error.clear();
                let _ = DeleteObject(s.brush.into());
                // EDIT 只负责文字、IME 和剪贴板；它的底色与 capture_view 画出的输入框一致。
                s.brush = CreateSolidBrush(COLORREF(if dark { 0x382e28 } else { 0xfbf7f4 }));
                (s.owner, s.edit, s.page, next_draft)
            }) else {
                return;
            };
            if let Some(draft) = next_draft {
                let _ = SetWindowTextW(edit, &windows::core::HSTRING::from(draft));
            }
            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(owner).max(96) as i32;
            let mut point = Default::default();
            let _ = GetCursorPos(&mut point);
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let width = (800 * dpi / 96).min(info.rcWork.right - info.rcWork.left);
            let height = (520 * dpi / 96).min(info.rcWork.bottom - info.rcWork.top);
            let left = info.rcWork.left + (info.rcWork.right - info.rcWork.left - width) / 2;
            let top = info.rcWork.top + (info.rcWork.bottom - info.rcWork.top - height) / 2;
            let _ = SetWindowPos(
                self.0,
                Some(HWND_TOPMOST),
                left,
                top,
                width,
                height,
                SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(self.0, SW_SHOW);
            let _ = SetForegroundWindow(self.0);
            layout_edit_for(self.0, edit, page);
            let _ = SetFocus(Some(if page == 0 { edit } else { self.0 }));
            let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(usize::MAX)), Some(LPARAM(-1)));
            let _ = InvalidateRect(Some(self.0), None, false);
        }
    }
}
/// # Safety
/// 调用方必须运行在 `hwnd` 所属的 UI 线程上。
unsafe fn state_rc(hwnd: HWND) -> Option<SharedState> {
    // SAFETY: `GWLP_USERDATA` 仅存放在 `WM_NCCREATE` 中写入的 `Rc<RefCell<State>>` 指针或 0。
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<State>;
    if ptr.is_null() {
        None
    } else {
        unsafe {
            std::rc::Rc::increment_strong_count(ptr);
            Some(std::rc::Rc::from_raw(ptr))
        }
    }
}
fn with_state<R>(hwnd: HWND, f: impl FnOnce(&State) -> R) -> Option<R> {
    let rc = unsafe { state_rc(hwnd) }?;
    let borrow = rc.try_borrow().ok()?;
    Some(f(&borrow))
}
fn with_state_mut<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let rc = unsafe { state_rc(hwnd) }?;
    let mut borrow = rc.try_borrow_mut().ok()?;
    Some(f(&mut borrow))
}
fn layout_edit_for(hwnd: HWND, edit: HWND, page: usize) {
    if edit.is_invalid() {
        return;
    }
    let area = crate::platform::client_size_dips(hwnd);
    let l = capture_view::layout(Rect::new(0.0, 0.0, area.0, area.1));
    // SAFETY: `hwnd` 为有效的捕获窗口句柄。
    let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32 / 96.0;
    // SAFETY: `edit` 为 `WM_CREATE` 中创建的子 `EDIT` 控件句柄，调用前已释放所有 `State` 借用。
    unsafe {
        let _ = ShowWindow(edit, if page == 0 { SW_SHOW } else { SW_HIDE });
        let _ = MoveWindow(
            edit,
            ((l.input.left + 14.0) * scale) as i32,
            ((l.input.top + 46.0) * scale) as i32,
            ((l.input.width() - 28.0) * scale) as i32,
            ((l.input.height() - 60.0) * scale) as i32,
            true,
        );
    }
}
fn update_font(hwnd: HWND, shared: &SharedState) {
    // SAFETY: 新字体先通过无借用的 `SendMessageW(WM_SETFONT)` 绑定到子 `EDIT`，再替换并删除旧字体句柄。
    unsafe {
        let edit = match shared.try_borrow() {
            Ok(s) => s.edit,
            Err(_) => return,
        };
        if edit.is_invalid() {
            return;
        }
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
        let mut font = LOGFONTW {
            lfHeight: -(16 * dpi / 96),
            ..Default::default()
        };
        let family = crate::gfx::fonts::active_ui_font_family();
        let name = family
            .encode_utf16()
            .take(font.lfFaceName.len() - 1)
            .collect::<Vec<_>>();
        font.lfFaceName[..name.len()].copy_from_slice(&name);
        let next = CreateFontIndirectW(&font);
        if !next.is_invalid() {
            SendMessageW(
                edit,
                WM_SETFONT,
                Some(WPARAM(next.0 as usize)),
                Some(LPARAM(1)),
            );
            if let Ok(mut s) = shared.try_borrow_mut() {
                let old = s.font;
                s.font = next;
                drop(s);
                if !old.is_invalid() {
                    let _ = DeleteObject(old.into());
                }
            } else {
                let _ = DeleteObject(next.into());
            }
        }
    }
}
fn edit_text(edit: HWND) -> String {
    // SAFETY: 缓冲区按 `GetWindowTextLengthW + 1` 分配 UTF-16 单元，满足 `GetWindowTextW` 写入与 NUL 终止要求。
    unsafe {
        let mut text = vec![0u16; GetWindowTextLengthW(edit).max(0) as usize + 1];
        let n = GetWindowTextW(edit, &mut text);
        String::from_utf16_lossy(&text[..n.max(0) as usize])
    }
}
fn submit(hwnd: HWND, shared: &SharedState) {
    let (root, edit, owner) = {
        let Ok(s) = shared.try_borrow() else { return };
        if s.composing {
            return;
        }
        (s.root.clone(), s.edit, s.owner)
    };
    // SAFETY: 所有 `State` 借用已在调用 `SetWindowTextW`/`ShowWindow` 前释放。
    unsafe {
        let value = edit_text(edit);
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(q) = trimmed
            .strip_prefix('?')
            .or_else(|| trimmed.strip_prefix('？'))
        {
            let _ = SetWindowTextW(edit, w!(""));
            open_action(hwnd, shared, Action::AskAi(q.trim().to_string()));
            return;
        }
        if let Some(cmd) = trimmed.strip_prefix('>') {
            let _ = SetWindowTextW(edit, w!(""));
            open_action(hwnd, shared, Action::Command(cmd.trim().to_string()));
            return;
        }
        let Some(root) = root else { return };
        if let Some(todo) = trimmed
            .strip_prefix("todo ")
            .or_else(|| trimmed.strip_prefix("TODO "))
        {
            let title = todo.trim();
            if !title.is_empty() {
                let store = mochi_core::agenda::store::AgendaStore::new(&root);
                let today = mochi_core::agenda::time::now()
                    .date()
                    .format("%Y-%m-%d")
                    .to_string();
                match store.mutate(mochi_core::agenda::store::Source::User, |editor| {
                    editor.create_task(mochi_core::agenda::ops::TaskDraft {
                        title: title.to_string(),
                        note: String::new(),
                        goal_id: None,
                        project_id: None,
                        priority: None,
                        start: None,
                        due: None,
                        planned_for: Some(today.clone()),
                        estimate_minutes: None,
                        source: "capture".to_string(),
                        steps: Vec::new(),
                        tags: Vec::new(),
                    })
                }) {
                    Ok(_) => {
                        let _ = SetWindowTextW(edit, w!(""));
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        let _ = PostMessageW(
                            Some(owner),
                            crate::platform::WM_APP_FILES_CHANGED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    Err(e) => {
                        if let Ok(mut s) = shared.try_borrow_mut() {
                            s.error = e.to_string();
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                return;
            }
        }
        match mochi_core::capture::CaptureService::new(&root).add(&value, "quick-capture") {
            Ok(Some(_)) => {
                let _ = SetWindowTextW(edit, w!(""));
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = PostMessageW(
                    Some(owner),
                    crate::platform::WM_APP_FILES_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            Ok(None) => {}
            Err(e) => {
                if let Ok(mut s) = shared.try_borrow_mut() {
                    s.error = e.to_string();
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }
}
fn switch_page(hwnd: HWND, shared: &SharedState, page: usize) {
    let (edit, page) = {
        let Ok(mut s) = shared.try_borrow_mut() else {
            return;
        };
        s.page = page % capture_view::PAGES.len();
        s.selected = 0;
        s.error.clear();
        (s.edit, s.page)
    };
    layout_edit_for(hwnd, edit, page);
    // SAFETY: `hwnd` 与 `edit` 均为同一线程创建的有效窗口句柄，焦点切换前已释放 `State` 借用。
    unsafe {
        let _ = SetFocus(Some(if page == 0 { edit } else { hwnd }));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
fn move_selection(hwnd: HWND, shared: &SharedState, delta: isize) {
    if let Ok(mut s) = shared.try_borrow_mut() {
        s.selected = s
            .selected
            .saturating_add_signed(delta)
            .min(s.pages[s.page].len().saturating_sub(1));
    }
    // SAFETY: `hwnd` 为有效捕获窗口句柄。
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
fn open_action(hwnd: HWND, shared: &SharedState, action: Action) {
    let owner = {
        let Ok(mut s) = shared.try_borrow_mut() else {
            return;
        };
        s.pending = Some(action);
        s.owner
    };
    // SAFETY: 隐藏当前捕获窗口前已释放 `State` 借用，并异步投递 `OPEN_ITEM` 到 `owner`。
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = PostMessageW(Some(owner), OPEN_ITEM, WPARAM(0), LPARAM(0));
    }
}
fn handle_key(hwnd: HWND, shared: &SharedState, key: usize, editing: bool) -> bool {
    // SAFETY: 键盘状态查询、子 `EDIT` 文本读写及焦点切换均在 UI 线程上对有效句柄执行，且不在 Win32 调用期间持有 `RefMut<State>`。
    unsafe {
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let alt = GetKeyState(VK_MENU.0 as i32) < 0;
        // 即使全局快捷键被其他应用占用，本地操作仍可使用。
        if key == 32 && ctrl && shift && !alt {
            let _ = ShowWindow(hwnd, SW_HIDE);
            return true;
        }
        let (composing, page, edit, root) = {
            let Ok(s) = shared.try_borrow() else {
                return false;
            };
            (s.composing, s.page, s.edit, s.root.clone())
        };
        if composing {
            return false;
        }
        if key == 27 {
            let _ = ShowWindow(hwnd, SW_HIDE);
            return true;
        }
        if (key == 37 || key == 39) && (alt || !editing || GetWindowTextLengthW(edit) == 0) {
            switch_page(hwnd, shared, (page + if key == 37 { 4 } else { 1 }) % 5);
            return true;
        }
        if key == 9 {
            let _ = SetFocus(Some(if page == 0 && !editing { edit } else { hwnd }));
            return true;
        }
        if page == 0 && key == 0x77 {
            // F8: 语音闪念
            open_action(hwnd, shared, Action::VoiceCapture);
            return true;
        }
        if page == 0 && key == 0x56 && ctrl && !alt {
            if let (Some(root), Ok(Some(png))) = (&root, crate::platform::read_clipboard_image()) {
                let dir = root.join(".mochi").join("captures");
                if std::fs::create_dir_all(&dir).is_ok() {
                    let name = format!(
                        "capture-{}.png",
                        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
                    );
                    let target = dir.join(&name);
                    if std::fs::write(&target, png).is_ok() {
                        let mut text = edit_text(edit);
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&format!("![截图](.mochi/captures/{name})\n"));
                        let _ = SetWindowTextW(edit, &windows::core::HSTRING::from(text));
                        return true;
                    }
                }
            }
        }
        if page == 0
            && key == 13
            && (ctrl || {
                let txt = edit_text(edit);
                let t = txt.trim();
                t.starts_with('?')
                    || t.starts_with('？')
                    || t.starts_with('>')
                    || t.starts_with("todo ")
                    || t.starts_with("TODO ")
            })
        {
            submit(hwnd, shared);
            return true;
        }
        if page == 0 && key == 13 && !editing {
            let _ = SetFocus(Some(edit));
            return true;
        }
        if page != 0 {
            if key == 38 || key == 40 {
                move_selection(hwnd, shared, if key == 38 { -1 } else { 1 });
                return true;
            }
            if key == 33 || key == 34 {
                let (w, h) = crate::platform::client_size_dips(hwnd);
                let count = capture_view::capacity(Rect::new(0.0, 0.0, w, h)) as isize;
                move_selection(hwnd, shared, if key == 33 { -count } else { count });
                return true;
            }
            if key == 13 {
                let action = shared
                    .try_borrow()
                    .ok()
                    .and_then(|s| s.pages[s.page].get(s.selected).map(|e| e.action.clone()));
                if let Some(action) = action {
                    open_action(hwnd, shared, action);
                }
                return true;
            }
        }
    }
    false
}
extern "system" fn edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: Win32 子类化回调在 UI 线程调用；在调用 `CallWindowProcW` 前已释放 `State` 借用并保持 `SharedState` 存活。
    unsafe {
        let parent = GetParent(hwnd).unwrap_or_default();
        let Some(shared) = state_rc(parent) else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        if msg == WM_IME_STARTCOMPOSITION {
            if let Ok(mut s) = shared.try_borrow_mut() {
                s.composing = true;
            }
        }
        if msg == WM_IME_ENDCOMPOSITION {
            if let Ok(mut s) = shared.try_borrow_mut() {
                s.composing = false;
            }
        }
        if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN)
            && handle_key(parent, &shared, wparam.0, true)
        {
            return LRESULT(0);
        }
        if msg == WM_CHAR
            && (matches!(wparam.0, 9 | 10 | 27)
                || (wparam.0 == 32
                    && GetKeyState(VK_CONTROL.0 as i32) < 0
                    && GetKeyState(VK_SHIFT.0 as i32) < 0))
        {
            return LRESULT(0);
        }
        let old_edit = match shared.try_borrow() {
            Ok(s) => s.old_edit,
            Err(_) => 0,
        };
        if old_edit == 0 {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let old: WNDPROC = std::mem::transmute(old_edit);
        CallWindowProcW(old, hwnd, msg, wparam, lparam)
    }
}
extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: Win32 窗口过程在 UI 线程串行分发：`GWLP_USERDATA` 存放 `Rc<RefCell<State>>`，
    // 每次进入均通过 `state_rc` 持有一份栈上强引用且在跨 Win32 API 前释放借用，防止重入 UB 与销毁期 UAF。
    unsafe {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lparam.0 as *const CREATESTRUCTW);
                if !cs.lpCreateParams.is_null() {
                    let params = &mut *(cs.lpCreateParams as *mut CreateParams);
                    if let Some(shared) = params.state.take() {
                        SetWindowLongPtrW(
                            hwnd,
                            GWLP_USERDATA,
                            std::rc::Rc::into_raw(shared) as isize,
                        );
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CREATE => {
                if let Some(shared) = state_rc(hwnd) {
                    let style = WS_CHILD
                        | WS_VISIBLE
                        | WINDOW_STYLE(
                            ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32,
                        );
                    if let Ok(edit) = CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("EDIT"),
                        w!(""),
                        style,
                        0,
                        0,
                        100,
                        70,
                        Some(hwnd),
                        None,
                        None,
                        None,
                    ) {
                        let old_edit =
                            SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
                        let page = if let Ok(mut s) = shared.try_borrow_mut() {
                            s.edit = edit;
                            s.old_edit = old_edit;
                            s.page
                        } else {
                            0
                        };
                        update_font(hwnd, &shared);
                        SendMessageW(
                            edit,
                            EM_SETLIMITTEXT,
                            Some(WPARAM(mochi_core::capture::MAX_CONTENT_LENGTH)),
                            Some(LPARAM(0)),
                        );
                        layout_edit_for(hwnd, edit, page);
                    }
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                if let Some(shared) = state_rc(hwnd) {
                    update_font(hwnd, &shared);
                    let r = &*(lparam.0 as *const windows::Win32::Foundation::RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    if let Ok(s) = shared.try_borrow() {
                        let (edit, page) = (s.edit, s.page);
                        drop(s);
                        layout_edit_for(hwnd, edit, page);
                    }
                }
                LRESULT(0)
            }
            WM_SIZE => {
                if let Some((edit, page)) = with_state_mut(hwnd, |s| {
                    let size = crate::platform::client_size_dips(hwnd);
                    let scale = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0;
                    s.renderer
                        .resize((size.0 * scale) as u32, (size.1 * scale) as u32);
                    (s.edit, s.page)
                }) {
                    layout_edit_for(hwnd, edit, page);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let mut deferred_repaint = false;
                if let Some(shared) = state_rc(hwnd) {
                    if let Ok(mut s) = shared.try_borrow_mut() {
                        let (w, h) = crate::platform::client_size_dips(hwnd);
                        let mut list = DrawList::new();
                        let name = s
                            .root
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|p| p.to_string_lossy());
                        capture_view::paint(
                            &mut list,
                            Rect::new(0.0, 0.0, w, h),
                            name.as_deref(),
                            &s.error,
                            s.dark,
                            s.page,
                            &s.pages[s.page],
                            s.selected,
                        );
                        let bg = if s.dark { 0x20242b } else { 0xf4f7fb };
                        let _ = s.renderer.present(hwnd, bg, &list);
                    } else {
                        deferred_repaint = true;
                    }
                }
                let _ = EndPaint(hwnd, &ps);
                if deferred_repaint {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                if let Some((dark, brush)) = with_state(hwnd, |s| (s.dark, s.brush)) {
                    let dc = HDC(wparam.0 as *mut _);
                    SetTextColor(dc, COLORREF(if dark { 0xeeedec } else { 0x27221e }));
                    SetBkColor(dc, COLORREF(if dark { 0x382e28 } else { 0xfbf7f4 }));
                    return LRESULT(brush.0 as isize);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_LBUTTONUP => {
                if let Some(shared) = state_rc(hwnd) {
                    let (x, y) = crate::platform::mouse_dips(hwnd, lparam);
                    let (w, h) = crate::platform::client_size_dips(hwnd);
                    let area = Rect::new(0.0, 0.0, w, h);
                    let l = capture_view::layout(area);
                    if l.close.contains(x, y) {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else if let Some(page) = l.tabs.iter().position(|r| r.contains(x, y)) {
                        switch_page(hwnd, &shared, page);
                    } else if l.save.contains(x, y) {
                        let page = shared.try_borrow().ok().map(|s| s.page);
                        if page == Some(0) {
                            submit(hwnd, &shared);
                        } else if let Some(p) = page {
                            open_action(hwnd, &shared, Action::Page(p));
                        }
                    } else {
                        let clicked_action = shared.try_borrow().ok().and_then(|s| {
                            if s.page == 0 {
                                return None;
                            }
                            let count = capture_view::capacity(area);
                            let offset = s.selected / count * count;
                            for row in 0..count {
                                if capture_view::row_rect(area, row).contains(x, y) {
                                    return s.pages[s.page]
                                        .get(offset + row)
                                        .map(|entry| entry.action.clone());
                                }
                            }
                            None
                        });
                        if let Some(action) = clicked_action {
                            open_action(hwnd, &shared, action);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if let Some(shared) = state_rc(hwnd) {
                    if handle_key(hwnd, &shared, wparam.0, false) {
                        return LRESULT(0);
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MOUSEWHEEL => {
                if let Some(shared) = state_rc(hwnd) {
                    let active_list = shared.try_borrow().ok().is_some_and(|s| s.page != 0);
                    if active_list {
                        move_selection(
                            hwnd,
                            &shared,
                            if ((wparam.0 >> 16) as i16) > 0 { -1 } else { 1 },
                        );
                    }
                }
                LRESULT(0)
            }
            WM_ACTIVATE if wparam.0 & 0xffff == WA_INACTIVE as usize => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                let ptr =
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const std::cell::RefCell<State>;
                if !ptr.is_null() {
                    drop(std::rc::Rc::from_raw(ptr));
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_native_edit_preserves_unicode_draft_and_saves_once() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let handle = Handle::new(HWND::default()).unwrap();
        // SAFETY: `handle` 由当前测试线程独占持有，在 `drop(handle)` 前其 `State` 与 `edit` 均有效。
        unsafe {
            assert!(!IsWindowVisible(handle.0).as_bool());
            let shared = state_rc(handle.0).unwrap();
            let edit = {
                let mut s = shared.borrow_mut();
                s.root = Some(root.clone());
                s.edit
            };
            SetWindowTextW(edit, &windows::core::HSTRING::from("中文捕获 😀\r\n第二行")).unwrap();
            shared.borrow_mut().composing = true;
            submit(handle.0, &shared);
            assert!(mochi_core::capture::CaptureService::new(&root)
                .list_items("inbox")
                .is_empty());
            shared.borrow_mut().composing = false;
            submit(handle.0, &shared);
            let items = mochi_core::capture::CaptureService::new(&root).list_items("inbox");
            assert_eq!(items.len(), 1);
            assert!(items[0].content.contains("中文捕获 😀"));
            assert!(items[0].content.contains("第二行"));
            assert_eq!(items[0].source, "quick-capture");
            assert_eq!(GetWindowTextLengthW(edit), 0);
            submit(handle.0, &shared);
            assert_eq!(
                mochi_core::capture::CaptureService::new(&root)
                    .list_items("inbox")
                    .len(),
                1
            );
            assert!(!IsWindowVisible(handle.0).as_bool());
        }
        drop(handle);
    }
    #[test]
    fn pages_keep_draft_and_open_selected_item() {
        let handle = Handle::new(HWND::default()).unwrap();
        // SAFETY: `handle` 由当前测试线程创建并在末尾析构，期间测试其 `State` 与子 `EDIT` 句柄。
        unsafe {
            let shared = state_rc(handle.0).unwrap();
            let edit = shared.borrow().edit;
            SetWindowTextW(edit, &windows::core::HSTRING::from("保留草稿 😀")).unwrap();
            shared.borrow_mut().pages[1] = (0..18)
                .map(|i| Entry {
                    title: format!("文档 {i}"),
                    detail: String::new(),
                    action: Action::File(PathBuf::from(format!("{i}.md"))),
                })
                .collect();
            assert!(!handle_key(handle.0, &shared, 39, true));
            shared.borrow_mut().composing = true;
            assert!(!handle_key(handle.0, &shared, 39, false));
            shared.borrow_mut().composing = false;
            assert!(handle_key(handle.0, &shared, 39, false));
            assert_eq!(shared.borrow().page, 1);
            assert!(!IsWindowVisible(edit).as_bool());
            for _ in 0..30 {
                handle_key(handle.0, &shared, 40, false);
            }
            assert_eq!(shared.borrow().selected, 17);
            handle_key(handle.0, &shared, 13, false);
            assert!(matches!(
                &shared.borrow().pending,
                Some(Action::File(p)) if p == &PathBuf::from("17.md")
            ));
            switch_page(handle.0, &shared, 0);
            let mut text = [0u16; 64];
            let n = GetWindowTextW(edit, &mut text);
            assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "保留草稿 😀");
            handle_key(handle.0, &shared, 37, false);
            assert_eq!(shared.borrow().page, 4);
            handle_key(handle.0, &shared, 39, false);
            assert_eq!(shared.borrow().page, 0);
        }
    }
}
