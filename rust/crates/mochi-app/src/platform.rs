//! Win32 窗口、DPI、IME 和系统对话框。

use std::path::PathBuf;
pub mod accessibility;
pub mod autostart;
mod clipboard;
mod clipboard_image;
pub mod crash_log;
pub mod deep_link;
pub mod desktop_files;
pub mod desktop_search;
pub mod notifications;
pub mod shell_integration;
pub mod store;
pub use clipboard::read_html as read_clipboard_html;
pub use clipboard::write as copy_payload;
pub use clipboard::write_image as copy_image;
pub use clipboard_image::read_png as read_clipboard_image;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow,
    ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, GCS_CURSORPOS,
    IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, IDC_SIZEWE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, WM_APP,
};

use crate::ui::editor;
use crate::ui::layout::{to_dips, Rect};
#[cfg(test)]
use crate::ui::theme;

/// 根据当前 Windows 用户界面语言检测首次启动的默认语言（中文系统返回 `zh-CN`，其余返回 `en`）。
pub fn detect_system_locale() -> &'static str {
    // SAFETY: `GetUserDefaultUILanguage` 是无副作用只读 Win32 查询，返回 LANGID。
    let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    // Primary language ID = low 10 bits; LANG_CHINESE = 0x04.
    if (lang_id & 0x03FF) == 0x04 {
        "zh-CN"
    } else {
        "en"
    }
}

/// 初始窗口尺寸（逻辑像素）。
pub const LOGICAL_WIDTH: i32 = 1200;
pub const LOGICAL_HEIGHT: i32 = 800;

/// 文件监听合并后的变更已到达，触发 UI 重绘。
pub const WM_APP_FILES_CHANGED: u32 = WM_APP + 1;
/// 后台线程已完成首页快照计算。
pub const WM_APP_HOME_READY: u32 = WM_APP + 2;
/// 后台线程已完成全局搜索。
pub const WM_APP_SEARCH_READY: u32 = WM_APP + 3;
/// AI 运行线程有新事件（流式片段、工具结果、结束）。
pub const WM_APP_AI_EVENT: u32 = WM_APP + 4;
/// PDF 工作线程有事件（文档加载完 / 某一页渲染好 / 失败）。
pub const WM_APP_PDF_EVENT: u32 = WM_APP + 5;
pub const WM_APP_LINKS_READY: u32 = WM_APP + 6;
pub const WM_APP_MCP_READY: u32 = WM_APP + 7;
pub const WM_APP_PROVIDER_READY: u32 = WM_APP + 8;
pub const WM_APP_FILE_READY: u32 = WM_APP + 9;
pub const WM_APP_EDITOR_AI_READY: u32 = WM_APP + 10;
pub const WM_APP_OBJECT_PICKER_READY: u32 = WM_APP + 11;
/// 设置页的提供方模型列表请求完成。
pub const WM_APP_PROVIDER_MODELS_READY: u32 = WM_APP + 12;
/// 更新清单检查线程已返回结果。
pub const WM_APP_UPDATE_READY: u32 = WM_APP + 13;
/// 原生安装包已下载并校验完毕，准备退出主程序并启动安装程序。
pub const WM_APP_UPDATE_DOWNLOAD_READY: u32 = WM_APP + 14;
/// 后台全量搜索索引有进度或完成结果，UI 取通道并重绘右上角任务提示。
pub const WM_APP_INDEX_READY: u32 = WM_APP + 15;
pub const WM_APP_NOTIFICATION_DELIVER: u32 = WM_APP + 16;
pub const WM_APP_NOTIFICATION_CLICK: u32 = WM_APP + 17;
pub const WM_APP_QUICK_OPEN_READY: u32 = WM_APP + 18;
/// 云同步工作线程的状态快照有更新。
pub const WM_APP_CLOUD_SYNC: u32 = WM_APP + 19;
/// 插件宿主有界面请求或贡献变化。
pub const WM_APP_PLUGINS: u32 = WM_APP + 20;
/// 外部 Agent 日志索引或会话正文在后台线程读取完成。
pub const WM_APP_EXTERNAL_AGENT_LOGS_READY: u32 = WM_APP + 21;
/// 伙伴对话或后台扫描任务的完成通知。
pub const WM_APP_PEER_READY: u32 = WM_APP + 22;
/// 工作流运行或持久化通知有新结果。
pub const WM_APP_WORKFLOWS_READY: u32 = WM_APP + 23;
pub const WM_APP_BASE_AUTOMATION_READY: u32 = WM_APP + 24;
pub const WM_APP_OPEN_NOTIFICATION_CENTER: u32 = WM_APP + 25;

/// 全局搜索的去抖计时器 id（`SetTimer` 的 `nIDEvent`）。
pub const TIMER_SEARCH: usize = 1;
pub const TIMER_AI_LOCATOR: usize = 6;
/// 番茄钟的刷新计时器，每 250 ms 一次。
pub const TIMER_POMODORO: usize = 2;
/// 自动保存的延时（编辑后停顿 `save.autoSaveDelay` 毫秒落盘）。
pub const TIMER_AUTOSAVE: usize = 3;
pub const TIMER_TOAST: usize = 5;
pub const TIMER_EDITOR_AI: usize = 4;
/// 资源占用采样和字数刷新计时器放在应用层。
pub const TIMER_RESOURCE: usize = 7;
pub const TIMER_WORD_COUNT: usize = 8;
/// 驱动流式输出动画并检测响应超时。
pub const TIMER_AI_ANIMATION: usize = 9;
pub const TIMER_VERSION_JOB: usize = 10;
pub const TIMER_DOCUMENT_LAYOUT: usize = 11;
pub const TIMER_BASE_AUTOMATION: usize = 12;
pub const TIMER_NOTIFICATIONS: usize = 13;
pub const TIMER_WORKFLOW_EDITOR: usize = 14;
pub const TIMER_BASE_EXPORT: usize = 15;
pub const TIMER_NAVIGATION_DRAG: usize = 16;
pub const TIMER_PROVIDER_INTERACTION: usize = 17;
pub const TIMER_WINDOW_MOTION: usize = 18;
pub const TIMER_TREE_LOAD: usize = 19;
pub const TIMER_SCHEDULE: usize = 20;
pub const TIMER_SIDEBAR_TREE_DRAG: usize = 21;
/// 录音/转写/本地模型下载的异步状态轮询。
pub const TIMER_AI_VOICE: usize = 22;
pub const TIMER_DOCUMENT_SCRIPT: usize = 23;
pub const TIMER_EDITOR_SELECTION: usize = 24;
pub const TIMER_RECOVERY: usize = 25;
pub const TIMER_MENU_HOVER: usize = 26;
pub const TIMER_LINK_PREVIEW: usize = 27;
pub const TIMER_TREE_VIEW_SAVE: usize = 33;
/// 互动页面的计时器与动画帧；只在活动标签是互动页面时申请。
pub const TIMER_INTERACTIVE: usize = 32;
/// Reclaims hidden HTML embeds without running page scripts or painting.
pub const TIMER_INTERACTIVE_RECLAIM: usize = 35;
/// 伙伴输入去抖、逐条消息投递、托盘闪烁和主动消息检查共用此定时器。
pub const TIMER_PEERS: usize = 34;
/// AI 流式文本增量 16ms 帧合并重绘定时器。
pub const TIMER_AI_STREAM_FRAME: usize = 36;

/// 控制任务栏图标闪烁：窗口失焦收到伙伴消息时点亮，重新激活时停止。
pub fn flash_window_taskbar(hwnd: HWND, active: bool) {
    if hwnd.is_invalid() {
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, FLASHWINFO, FLASHW_STOP, FLASHW_TIMERNOFG, FLASHW_TRAY,
    };
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: if active {
            FLASHW_TRAY | FLASHW_TIMERNOFG
        } else {
            FLASHW_STOP
        },
        uCount: if active { u32::MAX } else { 0 },
        dwTimeout: 0,
    };
    // SAFETY: `info` 为栈上完整初始化的 `FLASHWINFO`，仅在当前同步调用期间被系统读取。
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

/// 在本地内存中采样当前前台窗口状态（仅在用户开启「本地前台态势感知」时调用）：
/// 返回 `(是否处于全屏或编码专注状态, 命中的娱乐窗口标题关键词)`。
pub fn sample_foreground_activity(app_hwnd: HWND) -> (bool, Option<String>) {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    // SAFETY: 只读查询系统当前前台窗口句柄。
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || fg == app_hwnd {
        return (false, None);
    }
    let mut buf = [0u16; 256];
    // SAFETY: `buf` 为固定大小栈缓冲区，长度按元素个数传入 `GetWindowTextW`。
    let len = unsafe { GetWindowTextW(fg, &mut buf) } as usize;
    if len == 0 {
        return (false, None);
    }
    let title = String::from_utf16_lossy(&buf[..len.min(buf.len())]).to_lowercase();
    let deep_focus = [
        "code", "studio", "vim", "meeting", "会议", "文档", ".rs ", ".md ",
    ]
    .iter()
    .any(|kw| title.contains(kw));

    for ent in ["视频", "直播", "影视", "剧集", "游戏", "game", "video"] {
        if title.contains(ent) {
            return (false, Some(ent.to_owned()));
        }
    }
    (deep_focus, None)
}

pub fn client_area_animations_enabled() -> bool {
    if crate::ui::settings_values::boolean("appearance.reduceMotion", false) {
        return false;
    }
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: `enabled` 为栈上有效的 `BOOL` 输出槽，与 `SPI_GETCLIENTAREAANIMATION` 的 `pvParam` 约定一致。
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    enabled.as_bool()
}

/// 水平缩放光标，用于可拖动的分隔条。
pub const CURSOR_RESIZE_HORIZONTAL: PCWSTR = IDC_SIZEWE;

/// 在页签关闭后请求系统回收空闲工作集内存，避免内存占用统计虚高。
pub fn trim_process_working_set() {
    // SAFETY: `GetCurrentProcess` 返回当前进程伪句柄，全 `-1` 大小请求系统安全裁剪空闲物理页。
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// 返回窗口及其 Direct2D 渲染目标使用的 DPI；若创建阶段暂返回 0，则回退至 96 DPI 基线。
pub fn dpi_for_window(hwnd: HWND) -> u32 {
    // SAFETY: `GetDpiForWindow` 对无效或半初始化句柄安全返回 0，随后回退至 96 DPI。
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

/// 无边框窗口用于边缘调整大小的命中宽度（物理像素，按 DPI 缩放）。
pub fn frame_border(hwnd: HWND) -> i32 {
    let dpi = dpi_for_window(hwnd) as i32;
    // 匹配 Windows 默认可拖拽边框宽度（约 8 逻辑像素）
    8 * dpi / 96
}

/// 系统窗口控件（最小化/最大化/关闭）的三个按钮矩形，DIP。
///
/// 按钮宽度取自共享布局令牌（138 = 3 × 46），保持标题栏可用区域一致。
pub fn caption_buttons(viewport: Rect) -> [Rect; 3] {
    let l = crate::ui::chrome::configured_layout();
    let h = l.title_bar_height;
    let w = l.title_bar_controls_width / 3.0;
    let right = viewport.right;
    [
        Rect::new(right - w * 3.0, 0.0, right - w * 2.0, h),
        Rect::new(right - w * 2.0, 0.0, right - w, h),
        Rect::new(right - w, 0.0, right, h),
    ]
}

/// 按窗口所在显示器的 DPI 设置初始尺寸，并限制在显示器工作区内。
///
/// 需在首个 `WM_PAINT` 中调用，以确保初始 DPI 变更消息已处理完毕；
/// 若查询失败则保留现有尺寸。
pub fn scale_window_to_dpi(hwnd: HWND) {
    // SAFETY: `hwnd` 为有效窗口句柄，`MONITORINFO::cbSize` 已按结构大小初始化。
    unsafe {
        let dpi = dpi_for_window(hwnd);
        if dpi == 96 {
            return;
        }
        let mut want_w = LOGICAL_WIDTH * dpi as i32 / 96;
        let mut want_h = LOGICAL_HEIGHT * dpi as i32 / 96;

        // 限制在显示器工作区尺寸内（已排除任务栏区域）
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            want_w = want_w.min(work.right - work.left);
            want_h = want_h.min(work.bottom - work.top);
        }

        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            want_w,
            want_h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

// ---------- 坐标 ----------

pub fn lo_word_signed(lparam: LPARAM) -> f32 {
    (lparam.0 & 0xFFFF) as i16 as f32
}

pub fn hi_word_signed(lparam: LPARAM) -> f32 {
    ((lparam.0 >> 16) & 0xFFFF) as i16 as f32
}

/// 将鼠标消息中的物理像素坐标转换为布局使用的 DIP 坐标（详见 `ui::layout::to_dips`）。
pub fn mouse_dips(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let dpi = dpi_for_window(hwnd);
    (
        to_dips(lo_word_signed(lparam), dpi),
        to_dips(hi_word_signed(lparam), dpi),
    )
}

/// 将屏幕物理坐标转换为窗口客户区 DIP 坐标（供 `WM_MOUSEWHEEL` 与 `WM_NCHITTEST` 等传递屏幕坐标的消息使用）。
pub fn screen_to_client_dips(hwnd: HWND, screen_x: f32, screen_y: f32) -> (f32, f32) {
    let mut pt = POINT {
        x: screen_x as i32,
        y: screen_y as i32,
    };
    // SAFETY: `pt` 为有效的栈上 `POINT`，`ScreenToClient` 就地改写坐标。
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
        let dpi = dpi_for_window(hwnd);
        (to_dips(pt.x as f32, dpi), to_dips(pt.y as f32, dpi))
    }
}

/// 获取当前鼠标指针的客户区 DIP 坐标（用于未附带坐标的 `WM_SETCURSOR` 等消息）。
pub fn cursor_pos_dips(hwnd: HWND) -> (f32, f32) {
    let mut pt = POINT::default();
    // SAFETY: `pt` 为有效的栈上 `POINT` 输出缓冲区。
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    screen_to_client_dips(hwnd, pt.x as f32, pt.y as f32)
}

/// 返回窗口客户区尺寸（DIP），供 `WM_NCHITTEST` 边缘命中检测使用。
pub fn client_size_dips(hwnd: HWND) -> (f32, f32) {
    let mut rc = RECT::default();
    // SAFETY: `rc` 为有效的栈上 `RECT` 输出缓冲区；若 `hwnd` 无效则保持全 0 默认值。
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
        let dpi = dpi_for_window(hwnd);
        (
            to_dips(rc.right as f32, dpi),
            to_dips(rc.bottom as f32, dpi),
        )
    }
}

// ---------- 输入法 ----------

/// 获取光标闪烁间隔（毫秒）；若设置禁用闪烁或系统设为常亮，则返回 `None`。
pub fn caret_blink_period() -> Option<u32> {
    if !crate::ui::settings_values::boolean("appearance.caretBlink", true) {
        return None;
    }
    // SAFETY: 无参数查询系统光标闪烁毫秒数，无内存安全前置条件。
    match unsafe { windows::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime() } {
        u32::MAX => None,
        0 => Some(500),
        ms => Some(ms),
    }
}

thread_local! {
    static SYSTEM_CARET: std::cell::Cell<Option<(isize, i32, i32)>> = const { std::cell::Cell::new(None) };
}

pub fn clear_system_caret() {
    SYSTEM_CARET.with(|state| {
        if state.take().is_some() {
            // SAFETY: 销毁当前 UI 线程所属的系统插入符，无外部指针参数。
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyCaret();
            }
        }
    });
}

fn caret_pixels(caret: Rect, dpi: u32) -> RECT {
    let scale = dpi as f32 / 96.0;
    let left = (caret.left * scale).round() as i32;
    let top = (caret.top * scale).round() as i32;
    RECT {
        left,
        top,
        right: ((caret.right * scale).round() as i32).max(left + 1),
        bottom: ((caret.bottom * scale).round() as i32).max(top + 1),
    }
}

/// 同步系统插入符位置以兼容依赖 Win32 光标查询的输入法或辅助工具；
/// 光标实际渲染仍由 Direct2D 负责，因此不调用 `ShowCaret`。
pub fn sync_system_caret(hwnd: HWND, caret: Option<Rect>) {
    // SAFETY: 查询当前线程键盘焦点句柄。
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } != hwnd {
        return;
    }
    let Some(caret) = caret else {
        clear_system_caret();
        return;
    };
    let pixels = caret_pixels(caret, dpi_for_window(hwnd));
    let size = (
        hwnd.0 as isize,
        pixels.right - pixels.left,
        pixels.bottom - pixels.top,
    );
    // SAFETY: `hwnd` 当前拥有线程键盘焦点，在同一线程上创建并移动系统插入符。
    SYSTEM_CARET.with(|state| unsafe {
        if state.get() != Some(size) {
            clear_system_caret();
            if windows::Win32::UI::WindowsAndMessaging::CreateCaret(hwnd, None, size.1, size.2)
                .is_ok()
            {
                state.set(Some(size));
            }
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCaretPos(pixels.left, pixels.top);
    });
}

/// 读取输入法的组合串或结果串。
/// `ImmGetCompositionStringW` 返回值为字节长度，需除以 2 换算为 UTF-16 单元数后分配缓冲区。
pub fn ime_string(hwnd: HWND, kind: u32) -> Option<String> {
    // SAFETY: `ImmGetContext` 与 `ImmReleaseContext` 成对调用；`buf` 字节容量按 `div_ceil(2) * 2` 分配并传入实际容量上限。
    unsafe {
        let ctx = ImmGetContext(hwnd);
        if ctx.is_invalid() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(ctx, IME_COMPOSITION_STRING(kind), None, 0);
        if bytes <= 0 {
            let _ = ImmReleaseContext(hwnd, ctx);
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let buf_len = u32::try_from(buf.len().saturating_mul(2)).unwrap_or(u32::MAX);
        let written = ImmGetCompositionStringW(
            ctx,
            IME_COMPOSITION_STRING(kind),
            Some(buf.as_mut_ptr() as *mut _),
            buf_len,
        );
        let _ = ImmReleaseContext(hwnd, ctx);
        if written < 0 {
            return None;
        }
        let units = (written as usize / 2).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..units]))
    }
}

/// 将 IMM32 的 UTF-16 光标位置换成缓冲区使用的 UTF-8 字节偏移。
pub fn ime_cursor(hwnd: HWND, text: &str) -> usize {
    // SAFETY: `ImmGetContext` 获取的 `HIMC` 非空校验后仅查询光标偏移，并立即 `ImmReleaseContext`。
    let units = unsafe {
        let ctx = ImmGetContext(hwnd);
        if ctx.is_invalid() {
            return text.len();
        }
        let n = ImmGetCompositionStringW(ctx, GCS_CURSORPOS, None, 0);
        let _ = ImmReleaseContext(hwnd, ctx);
        n.max(0) as usize
    };
    // 复用 editor.rs 中的 UTF-16 偏移换算实现以保持与文本模型一致
    editor::byte_offset_from_utf16(text, units)
}

/// 将输入法组合窗与候选窗定位在当前光标矩形（客户区 DIP）附近，
/// 并通过 `CFS_EXCLUDE` 避免候选窗遮挡光标所在行。
pub fn position_ime(hwnd: HWND, caret: Rect) {
    // SAFETY: `ctx` 经有效性检查后传入栈上初始化的 `COMPOSITIONFORM` 与 `CANDIDATEFORM`，末尾成对释放 `HIMC`。
    unsafe {
        let pixels = caret_pixels(caret, dpi_for_window(hwnd));
        let x = pixels.left;
        let y = pixels.bottom;

        let ctx = ImmGetContext(hwnd);
        if ctx.is_invalid() {
            return;
        }
        let form = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT { x, y: pixels.top },
            rcArea: RECT::default(),
        };
        let _ = ImmSetCompositionWindow(ctx, &form);
        let cand = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT { x, y },
            rcArea: pixels,
        };
        let _ = ImmSetCandidateWindow(ctx, &cand);
        let _ = ImmReleaseContext(hwnd, ctx);
    }
}

// ---------- 对话框 ----------

/// 打开文件夹选择对话框；用户取消或调用失败时返回 `None`。
pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    // SAFETY: 主线程已初始化 STA COM 套间；`GetDisplayName` 分配的 `PWSTR` 先复制为 Rust `String` 再由 `CoTaskMemFree` 释放。
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_PICKFOLDERS).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = wide.to_string().ok()?;
        CoTaskMemFree(Some(wide.0 as *const _));
        Some(PathBuf::from(path))
    }
}

pub fn pick_file(owner: HWND) -> Option<PathBuf> {
    // SAFETY: 主线程已初始化 STA COM 套间；`GetDisplayName` 返回的缓冲区在读取后立即由 `CoTaskMemFree` 释放。
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = wide.to_string().ok();
        CoTaskMemFree(Some(wide.0 as *const _));
        text.map(PathBuf::from)
    }
}
pub fn pick_files(owner: HWND) -> Option<Vec<PathBuf>> {
    // SAFETY: 主线程 STA 套间已就绪；循环内每个 `IShellItem` 返回的 `PWSTR` 均在借用结束后调用 `CoTaskMemFree` 释放。
    unsafe {
        use windows::Win32::UI::Shell::{
            FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
        };
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()?
                    | FOS_ALLOWMULTISELECT
                    | FOS_FILEMUSTEXIST
                    | FOS_FORCEFILESYSTEM,
            )
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let items = dialog.GetResults().ok()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount().ok()? {
            let item = items.GetItemAt(i).ok()?;
            let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = wide.to_string().ok();
            CoTaskMemFree(Some(wide.0 as *const _));
            paths.push(PathBuf::from(text?));
        }
        Some(paths)
    }
}
pub fn save_file(owner: HWND, name: &str) -> Option<PathBuf> {
    save_file_kind(owner, name, false)
}
pub fn save_xlsx_file(owner: HWND, name: &str) -> Option<PathBuf> {
    save_file_kind(owner, name, true)
}
fn save_file_kind(owner: HWND, name: &str, xlsx: bool) -> Option<PathBuf> {
    // SAFETY: `label` 与 `pattern` 在 `SetFileTypes` 调用期间保持存活且以 NUL 结尾；结果 `PWSTR` 由 `CoTaskMemFree` 释放。
    unsafe {
        use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, FOS_OVERWRITEPROMPT};
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetFileName(&windows::core::HSTRING::from(name))
            .ok()?;
        if xlsx || name.to_ascii_lowercase().ends_with(".zip") {
            use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
            let label = windows::core::HSTRING::from(if xlsx {
                mochi_i18n::text("common.file.excel")
            } else {
                mochi_i18n::text("runtime.file.import_package")
            });
            let pattern = windows::core::HSTRING::from(if xlsx { "*.xlsx" } else { "*.zip" });
            dialog
                .SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: windows::core::PCWSTR(label.as_ptr()),
                    pszSpec: windows::core::PCWSTR(pattern.as_ptr()),
                }])
                .ok()?;
            dialog
                .SetDefaultExtension(&windows::core::HSTRING::from(if xlsx {
                    "xlsx"
                } else {
                    "zip"
                }))
                .ok()?;
        }
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_OVERWRITEPROMPT)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = wide.to_string().ok();
        CoTaskMemFree(Some(wide.0 as *const _));
        text.map(PathBuf::from)
    }
}

pub fn save_file_with_filter(
    owner: HWND,
    default_name: &str,
    initial_dir: Option<&std::path::Path>,
    filter_label: &str,
    filter_spec: &str,
    default_ext: &str,
) -> Option<PathBuf> {
    // SAFETY: 过滤器 `HSTRING` 生命周期覆盖 `SetFileTypes` 调用；`GetDisplayName` 返回的 COM 内存由 `CoTaskMemFree` 释放。
    unsafe {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{
            FileSaveDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
            FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
        };
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if !default_name.is_empty() {
            dialog.SetFileName(&HSTRING::from(default_name)).ok()?;
        }
        if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
            let shell_dir = desktop_files::normalized_shell_path(dir);
            let folder_item: windows::core::Result<IShellItem> = SHCreateItemFromParsingName(
                &HSTRING::from(shell_dir.to_string_lossy().as_ref()),
                None,
            );
            if let Ok(folder_item) = folder_item {
                let _ = dialog.SetDefaultFolder(&folder_item);
            }
        }
        let primary_name = HSTRING::from(filter_label);
        let primary_spec = HSTRING::from(filter_spec);
        let all_name = HSTRING::from(mochi_i18n::text("platform.dialog.filter.all_files"));
        let all_spec = HSTRING::from("*.*");
        dialog
            .SetFileTypes(&[
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(primary_name.as_ptr()),
                    pszSpec: PCWSTR(primary_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(all_name.as_ptr()),
                    pszSpec: PCWSTR(all_spec.as_ptr()),
                },
            ])
            .ok()?;
        let ext = default_ext.trim_start_matches('.');
        if !ext.is_empty() {
            dialog.SetDefaultExtension(&HSTRING::from(ext)).ok()?;
        }
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = wide.to_string().ok();
        CoTaskMemFree(Some(wide.0 as *const _));
        text.map(PathBuf::from)
    }
}

pub fn pick_import_files(owner: HWND) -> Option<Vec<PathBuf>> {
    // SAFETY: 所有过滤项 `HSTRING` 在 `SetFileTypes` 结束前保持有效；每项 `GetDisplayName` 分配的缓冲区均由 `CoTaskMemFree` 释放。
    unsafe {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{
            FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
        };
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let f0_name = HSTRING::from(mochi_i18n::text("platform.dialog.filter.supported_imports"));
        let f0_spec = HSTRING::from("*.zip;*.docx;*.md;*.markdown;*.mc;*.csv");
        let f1_name = HSTRING::from(mochi_i18n::text("platform.dialog.filter.notion_zip"));
        let f1_spec = HSTRING::from("*.zip");
        let f2_name = HSTRING::from(mochi_i18n::text("platform.dialog.filter.word_docx"));
        let f2_spec = HSTRING::from("*.docx");
        let f3_name = HSTRING::from(mochi_i18n::text("platform.dialog.filter.all_files"));
        let f3_spec = HSTRING::from("*.*");
        dialog
            .SetFileTypes(&[
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(f0_name.as_ptr()),
                    pszSpec: PCWSTR(f0_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(f1_name.as_ptr()),
                    pszSpec: PCWSTR(f1_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(f2_name.as_ptr()),
                    pszSpec: PCWSTR(f2_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(f3_name.as_ptr()),
                    pszSpec: PCWSTR(f3_spec.as_ptr()),
                },
            ])
            .ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()?
                    | FOS_ALLOWMULTISELECT
                    | FOS_FILEMUSTEXIST
                    | FOS_FORCEFILESYSTEM,
            )
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let items = dialog.GetResults().ok()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount().ok()? {
            let item = items.GetItemAt(i).ok()?;
            let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = wide.to_string().ok();
            CoTaskMemFree(Some(wide.0 as *const _));
            paths.push(PathBuf::from(text?));
        }
        (!paths.is_empty()).then_some(paths)
    }
}

// ---------- 外壳操作 ----------

/// 将文件移至回收站；在无法回收的场景下保留系统原生确认提示。
/// <https://learn.microsoft.com/zh-cn/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifileoperation-setoperationflags>
pub fn move_to_trash(owner: HWND, path: &std::path::Path) -> windows::core::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOFX_EARLYFAILURE,
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_WANTNUKEWARNING,
    };
    struct RestoreInput(HWND, bool);
    impl Drop for RestoreInput {
        fn drop(&mut self) {
            if self.1 {
                // SAFETY: `self.0` 在进入 `move_to_trash` 时经非空与 `IsWindowEnabled` 校验有效，异常退出时恢复窗口输入。
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(self.0, true);
                }
            }
        }
    }
    // SAFETY: 调用线程已初始化 STA COM 套间；`_input` 守卫保证模态 `IFileOperation` 结束后恢复宿主窗口可用状态。
    unsafe {
        let enabled = !owner.0.is_null()
            && windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(owner).as_bool();
        if enabled {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(owner, false);
        }
        let _input = RestoreInput(owner, enabled);
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOwnerWindow(owner)?;
        operation.SetOperationFlags(
            FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE,
        )?;
        let shell_path = desktop_files::normalized_shell_path(path);
        let item: IShellItem = SHCreateItemFromParsingName(
            &HSTRING::from(shell_path.to_string_lossy().as_ref()),
            None,
        )?;
        operation.DeleteItem(&item, None)?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_ABORT,
                mochi_i18n::text("runtime.file.delete_cancelled"),
            ));
        }
    }
    Ok(())
}

/// 在改变自绘控件焦点前请 IME 上屏。调用方必须尚未借用 App，以允许同步 IME 消息重入。
pub fn complete_ime(hwnd: HWND) {
    // SAFETY: `ImmGetContext` 与 `ImmReleaseContext` 成对调用；调用方遵守未持有 `&mut App` 的重入约定。
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.0.is_null() {
            return;
        }
        if ImmGetCompositionStringW(
            context,
            windows::Win32::UI::Input::Ime::GCS_COMPSTR,
            None,
            0,
        ) > 0
        {
            let _ = windows::Win32::UI::Input::Ime::ImmNotifyIME(
                context,
                windows::Win32::UI::Input::Ime::NI_COMPOSITIONSTR,
                windows::Win32::UI::Input::Ime::CPS_COMPLETE,
                0,
            );
        }
        let _ = ImmReleaseContext(hwnd, context);
    }
}

/// 解析 Explorer 定位目标：已有文件返回选中态，目录直接打开；
/// 若目标路径暂不存在，则回退至其存在的父目录。
fn explorer_target(path: &std::path::Path) -> Option<(PathBuf, bool)> {
    if let Ok(absolute) = path.canonicalize() {
        return Some((absolute.clone(), absolute.is_file()));
    }
    let parent = path.parent()?.canonicalize().ok()?;
    parent.is_dir().then_some((parent, false))
}

fn try_select_in_explorer_pidl(target: &std::path::Path, select: bool) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::{
        ILCloneFirst, ILCreateFromPathW, ILFindLastID, ILFree, ILRemoveLastID,
        SHOpenFolderAndSelectItems,
    };

    let shell_path = desktop_files::normalized_shell_path(target);
    let shell_path = HSTRING::from(shell_path.to_string_lossy().as_ref());
    // SAFETY: `ILCreateFromPathW` 分配的 `pidl` 与 `ILCloneFirst` 克隆的 `child` 均在各自非空分支末尾由 `ILFree` 释放；
    // 先克隆尾节点再调用 `ILRemoveLastID`，避免原 `pidl` 被就地截断后 `child` 指向已修改的内存。
    unsafe {
        let pidl = ILCreateFromPathW(&shell_path);
        if pidl.is_null() {
            false
        } else {
            let ok = if select {
                let last = ILFindLastID(pidl);
                let child = if last.is_null() {
                    std::ptr::null_mut()
                } else {
                    ILCloneFirst(last)
                };
                let selected = if child.is_null() || !ILRemoveLastID(Some(pidl)).as_bool() {
                    false
                } else {
                    let children = [child as *const _];
                    SHOpenFolderAndSelectItems(pidl, Some(&children), 0).is_ok()
                };
                if !child.is_null() {
                    ILFree(Some(child));
                }
                selected
            } else {
                SHOpenFolderAndSelectItems(pidl, None, 0).is_ok()
            };
            ILFree(Some(pidl));
            ok
        }
    }
}

fn explorer_select_raw_arg(path: &std::path::Path) -> Option<String> {
    let shell_path = desktop_files::normalized_shell_path(path);
    let native_path = mochi_core::paths::to_native_separators(&shell_path.to_string_lossy());
    let trimmed = native_path.trim();
    if trimmed.is_empty() || trimmed.contains('"') || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(format!("/select,\"{trimmed}\""))
}

fn build_explorer_select_command(path: &std::path::Path) -> Option<std::process::Command> {
    use std::os::windows::process::CommandExt;
    let raw = explorer_select_raw_arg(path)?;
    let mut cmd = std::process::Command::new("explorer.exe");
    cmd.raw_arg(raw);
    Some(cmd)
}

/// 在资源管理器里选中该文件。对应 `shell.showItemInFolder`。
pub fn show_in_explorer(path: &std::path::Path) {
    let Some((target, select)) = explorer_target(path) else {
        return;
    };
    // 优先通过 PIDL 接口定位，避免命令行参数转义解析问题。
    if !try_select_in_explorer_pidl(&target, select) {
        // PIDL 接口失败时，回退到原始参数 /select 或直接打开目标目录。
        if select {
            if let Some(mut cmd) = build_explorer_select_command(&target) {
                if cmd.spawn().is_ok() {
                    return;
                }
            }
        }
        let directory = if select {
            target.parent().unwrap_or(&target)
        } else {
            &target
        };
        let directory = desktop_files::normalized_shell_path(directory);
        let _ = std::process::Command::new("explorer.exe")
            .arg(directory)
            .spawn();
    }
}

/// 查询 Windows 应用深色模式设置（`AppsUseLightTheme == 0`）；读取失败时默认按浅色处理。
pub fn system_prefers_dark() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` 与 `size` 指向栈上 4 字节 `u32`，且受 `RRF_RT_REG_DWORD` 类型约束。
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// 交给系统默认程序打开（浏览器、邮件客户端）。对应 `shell.openExternal`。
pub fn open_external(url: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    // 仅规范化本地 Win32 路径前缀并保留 URL 原貌，避免阻塞 UI 线程检查远程目标。
    let target = desktop_files::normalized_shell_path(std::path::Path::new(url));
    let target = HSTRING::from(target.to_string_lossy().as_ref());
    // SAFETY: 动词常量与 `target` `HSTRING` 均以 NUL 结尾且在调用期间保持有效。
    let result = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("open"),
            &target,
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // 返回值 > 32 表示成功（这是 ShellExecute 的历史约定）
    result.0 as isize > 32
}

/// 在资源管理器中选中指定文件或目录，用于本地快捷方式定位。
/// 优先使用 Win32 `SHOpenFolderAndSelectItems` 接口；回退至 `explorer.exe` 时
/// 通过 `CommandExt::raw_arg("/select,\"...\"")` 跳过 MSVCRT 转义，确保含空格路径正确解析。
pub fn show_item_in_folder(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() {
        return false;
    }
    let candidate = mochi_core::paths::normalize_native_path(std::path::Path::new(path));
    if !candidate.exists() {
        return false;
    }
    if candidate.is_absolute() && try_select_in_explorer_pidl(&candidate, !candidate.is_dir()) {
        return true;
    }
    if let Some((target, select)) = explorer_target(&candidate) {
        if try_select_in_explorer_pidl(&target, select) {
            return true;
        }
    }
    build_explorer_select_command(&candidate)
        .and_then(|mut cmd| cmd.spawn().ok())
        .is_some()
}

/// 使用指定应用程序打开目标地址，并将目标和附加参数作为独立进程参数传入。
pub fn open_with_application(
    executable: &str,
    target: &str,
    arguments: &[String],
    working_directory: &str,
) -> bool {
    if executable.trim().is_empty() || target.trim().is_empty() {
        return false;
    }
    let mut command = std::process::Command::new(executable);
    command.arg(target).args(arguments);
    if !working_directory.trim().is_empty() {
        command.current_dir(working_directory);
    }
    command.spawn().is_ok()
}

/// 通过 Windows Shell 启动快捷方式，结构化参数按 Windows 规则转义后传入。
pub fn launch_shortcut(target: &str, arguments: &[String], working_directory: &str) -> bool {
    launch_shortcut_with_verb("open", target, arguments, working_directory)
}

/// 以管理员权限启动快捷方式（通过 `runas` 动词交由系统 UAC 处理提权）。
pub fn launch_shortcut_as_admin(
    target: &str,
    arguments: &[String],
    working_directory: &str,
) -> bool {
    launch_shortcut_with_verb("runas", target, arguments, working_directory)
}

fn launch_shortcut_with_verb(
    verb: &str,
    target: &str,
    arguments: &[String],
    working_directory: &str,
) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    if target.trim().is_empty() {
        return false;
    }
    let verb = HSTRING::from(verb);
    let target = target.trim();
    let target = if std::path::Path::new(target).exists() {
        desktop_files::normalized_shell_path(std::path::Path::new(target))
            .to_string_lossy()
            .into_owned()
    } else {
        target.to_owned()
    };
    let target = HSTRING::from(target.as_str());
    let parameters = HSTRING::from(
        arguments
            .iter()
            .map(|argument| quote_windows_argument(argument))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let working_directory = working_directory.trim();
    let working_directory = if std::path::Path::new(working_directory).is_dir() {
        desktop_files::normalized_shell_path(std::path::Path::new(working_directory))
            .to_string_lossy()
            .into_owned()
    } else {
        working_directory.to_owned()
    };
    let directory = HSTRING::from(working_directory.as_str());
    // SAFETY: `verb`、`target`、`parameters` 与 `directory` 均为存活至调用返回的 NUL 结尾 `HSTRING`。
    let result =
        unsafe { ShellExecuteW(None, &verb, &target, &parameters, &directory, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

fn quote_windows_argument(argument: &str) -> String {
    if argument.is_empty() {
        return "\"\"".into();
    }
    if !argument.chars().any(|ch| ch.is_whitespace() || ch == '\"') {
        return argument.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for ch in argument.chars() {
        if ch == '\\' {
            slashes += 1;
        } else if ch == '\"' {
            out.push_str(&"\\".repeat(slashes.saturating_mul(2) + 1));
            out.push(ch);
            slashes = 0;
        } else {
            out.push_str(&"\\".repeat(slashes));
            out.push(ch);
            slashes = 0;
        }
    }
    out.push_str(&"\\".repeat(slashes.saturating_mul(2)));
    out.push('\"');
    out
}

#[cfg(test)]
mod shortcut_tests {
    use super::quote_windows_argument;

    #[test]
    fn shortcut_arguments_keep_spaces_quotes_and_trailing_slashes_as_one_argument() {
        assert_eq!(quote_windows_argument("--profile"), "--profile");
        assert_eq!(quote_windows_argument("My Profile"), "\"My Profile\"");
        assert_eq!(
            quote_windows_argument("C:\\Work Folder\\"),
            "\"C:\\Work Folder\\\\\""
        );
        assert_eq!(quote_windows_argument("a\"b"), "\"a\\\"b\"");
    }
}

/// 通过 Windows 原生 SAPI 语音接口在独立 STA 线程中异步朗读文本，避免阻塞主线程。
pub fn speak_text(text: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPF_DEFAULT};

    let text = text.trim();
    if text.is_empty() {
        return Err(mochi_i18n::text("common.voice.empty").into());
    }
    let speech = text.to_owned();
    std::thread::Builder::new()
        .name("mochi-sapi".into())
        // SAFETY: 独立朗读线程在栈上初始化专属 STA 套间，同步播放完毕后 `ISpVoice` 在线程退出前自动析构。
        .spawn(move || unsafe {
            let _com = mochi_platform::com::ComGuard::sta().ok();
            let voice: windows::core::Result<ISpVoice> =
                CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER);
            if let Ok(voice) = voice {
                let phrase = HSTRING::from(speech);
                let _ = voice.Speak(&phrase, SPF_DEFAULT.0 as u32, None);
            }
        })
        .map_err(|error| {
            mochi_i18n::message(
                "common.voice.thread_failed",
                &[("error", error.to_string())],
            )
        })?;
    Ok(())
}

/// 写入系统剪贴板（Unicode 文本）。
pub fn copy_to_clipboard(text: &str) -> bool {
    // SAFETY: 查询当前线程活动窗口句柄，若无活动窗口则返回空 `HWND`，下游安全兼容。
    let owner = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
    clipboard::write(owner, text, None)
}

/// 读取系统剪贴板中的 Unicode 文本；无文本内容时返回 `None`，并将换行符统一规范为 `\n`。
pub fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: `OpenClipboard` 与 `CloseClipboard` 成对执行；锁定的 `HGLOBAL` 按 `GlobalSize / 2` 上限读取 UTF-16 并在关闭剪贴板前解锁与完成拷贝。
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let mem = HGLOBAL(handle.0);
            let ptr = GlobalLock(mem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let units = GlobalSize(mem) / 2;
            let slice = std::slice::from_raw_parts(ptr, units);
            let end = slice.iter().position(|&c| c == 0).unwrap_or(units);
            let text = String::from_utf16_lossy(&slice[..end]);
            let _ = GlobalUnlock(mem);
            Some(text.replace("\r\n", "\n").replace('\r', "\n"))
        })();
        let _ = CloseClipboard();
        result
    }
}

/// 打开 Windows 原生调色板对话框（完整 HSV 面板），返回用户选中的 24 位 RGB 颜色。
pub fn pick_color(hwnd: HWND, current: u32, custom_slots: &mut [u32; 16]) -> Option<u32> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    let swap = |rgb: u32| (rgb & 0x00FF00) | ((rgb >> 16) & 0xFF) | ((rgb & 0xFF) << 16);
    let mut colors = custom_slots.map(|rgb| COLORREF(swap(rgb)));
    let mut picker = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: COLORREF(swap(current)),
        lpCustColors: colors.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    // SAFETY: `picker.lStructSize` 精确匹配 `CHOOSECOLORW`，`colors` 为栈上 16 元素 `COLORREF` 数组且在模态调用结束前存活。
    let chosen = unsafe {
        ChooseColorW(&mut picker)
            .as_bool()
            .then(|| swap(picker.rgbResult.0))
    };
    for (dst, src) in custom_slots.iter_mut().zip(colors.iter()) {
        *dst = swap(src.0);
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_and_system_caret_share_client_pixel_geometry_at_fractional_dpi() {
        let caret = Rect::from_size(100.5, 60.25, 1.0, 20.0);
        for dpi in [96, 120, 144, 192] {
            let pixels = caret_pixels(caret, dpi);
            let scale = dpi as f32 / 96.0;
            assert_eq!(pixels.left, (caret.left * scale).round() as i32);
            assert_eq!(pixels.top, (caret.top * scale).round() as i32);
            assert_eq!(pixels.bottom, (caret.bottom * scale).round() as i32);
            assert!(pixels.right > pixels.left);
            assert!(pixels.bottom > pixels.top);
        }
    }

    #[test]
    fn the_three_caption_buttons_tile_the_control_area_flush_to_the_right_edge() {
        let viewport = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let b = caption_buttons(viewport);
        let l = theme::tokens().layout;

        assert_eq!(b[2].right, 1200.0, "最右一个必须贴住窗口右缘");
        assert_eq!(b[0].left, 1200.0 - l.title_bar_controls_width);
        // 三个按钮等宽且紧密排列，避免按钮之间出现不可点击的空隙
        assert_eq!(b[0].right, b[1].left);
        assert_eq!(b[1].right, b[2].left);
        assert_eq!(b[0].width(), l.title_bar_controls_width / 3.0);
        // 按钮高度与标题栏高度一致
        assert!(b
            .iter()
            .all(|r| r.top == 0.0 && r.bottom == l.title_bar_height));
    }

    #[test]
    fn caption_buttons_track_the_right_edge_when_the_window_narrows() {
        let wide = caption_buttons(Rect::new(0.0, 0.0, 1200.0, 800.0));
        let narrow = caption_buttons(Rect::new(0.0, 0.0, 600.0, 400.0));
        assert_eq!(narrow[2].right, 600.0);
        assert_eq!(
            wide[0].width(),
            narrow[0].width(),
            "宽度是固定令牌，不随窗口缩放"
        );
    }

    #[test]
    fn word_extraction_treats_coordinates_as_signed() {
        // 指针位于窗口左侧或上方时坐标为负值，需按有符号 16 位整数解析
        let lparam = LPARAM(((-3i16 as u16 as isize) << 16) | (-7i16 as u16 as isize & 0xFFFF));
        assert_eq!(lo_word_signed(lparam), -7.0);
        assert_eq!(hi_word_signed(lparam), -3.0);
    }

    #[test]
    fn explorer_target_selects_existing_file_and_opens_existing_parent_for_missing_file() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let file = root.join("带 空格 的文档.mc");
        std::fs::write(&file, "内容").unwrap();
        let (selected, select) = explorer_target(&file).unwrap();
        assert!(select);
        assert_eq!(selected, file.canonicalize().unwrap());
        let (parent, select) = explorer_target(&root.join("尚未保存.md")).unwrap();
        assert!(!select);
        assert_eq!(parent, root.canonicalize().unwrap());
    }

    #[test]
    fn explorer_select_raw_arg_preserves_spaces_and_strips_verbatim_without_msvcrt_backslashes() {
        let raw = explorer_select_raw_arg(std::path::Path::new(
            r"\\?\D:/My Workspace/Sub Folder\带 空格 Note.md",
        ))
        .unwrap();
        assert_eq!(
            raw,
            r#"/select,"D:\My Workspace\Sub Folder\带 空格 Note.md""#
        );
        assert!(!raw.contains(r#"\""#));

        let cmd = build_explorer_select_command(std::path::Path::new(
            r"D:\Program Files\Mochi App\Mochi.exe",
        ))
        .unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args.len(), 1);
        assert_eq!(
            args[0].to_string_lossy(),
            r#"/select,"D:\Program Files\Mochi App\Mochi.exe""#
        );

        assert!(explorer_select_raw_arg(std::path::Path::new("")).is_none());
        assert!(explorer_select_raw_arg(std::path::Path::new("C:\\bad\"quote\\a.txt")).is_none());
        assert!(!show_item_in_folder(""));
        assert!(!show_item_in_folder(
            r"D:\__mochi_nonexistent_dir_with_spaces__\missing file.md"
        ));
    }
}
