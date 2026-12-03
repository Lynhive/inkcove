//! 系统级 `inkcove://` URL 协议注册、Windows 任务栏 Jump List 与单实例深链唤醒。
use std::path::Path;
use windows::core::{w, Interface, BOOL, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, PROPERTYKEY, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, FindWindowW, GetAncestor, GetClassNameW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, SendMessageTimeoutW, SendMessageW, SetForegroundWindow, ShowWindow,
    WindowFromPoint, GA_ROOT, SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOW, WM_COPYDATA,
};

pub const DEEP_LINK_MAGIC: usize = 0x4D4F_4348;
pub const OPEN_FILES_MAGIC: usize = 0x4D4F_464C;
pub const TRANSFER_TAB_MAGIC: usize = 0x4D4F_5442;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct WindowTabTransfer {
    pub path: Option<std::path::PathBuf>,
    pub ai: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MochiWindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub label: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyDataPayload {
    DeepLink(String),
    OpenFiles(Vec<std::path::PathBuf>),
    TransferTab(WindowTabTransfer),
}
pub const MOCHI_PROTOCOL_KEY: &str = r"Software\Classes\inkcove";
pub const MOCHI_PROTOCOL_COMMAND_KEY: &str = r"Software\Classes\inkcove\shell\open\command";

pub const JUMP_LIST_TASKS: [(&str, &str); 3] = [
    (
        "platform.jump_list.quick_note",
        "inkcove://page?name=quick_note",
    ),
    ("platform.jump_list.agenda", "inkcove://agenda"),
    ("platform.jump_list.graph", "inkcove://page?name=graph"),
];

pub fn localized_jump_list_tasks() -> [(&'static str, &'static str); 3] {
    JUMP_LIST_TASKS.map(|(title_key, url)| (mochi_i18n::text(title_key), url))
}

fn is_supported_scheme_url(value: &str) -> bool {
    mochi_core::mochi_url::strip_app_scheme(value).is_some()
}

pub fn extract_deep_link_from_args() -> Option<String> {
    std::env::args().skip(1).find_map(|arg| {
        let trimmed = arg.trim().trim_matches('"');
        is_supported_scheme_url(trimmed).then(|| trimmed.to_owned())
    })
}

/// 唤醒窗口并保留最大化状态：仅在窗口真正最小化（`IsIconic`）时才调用 `SW_RESTORE`，
/// 若隐藏到托盘则调用 `SW_SHOW`，若已可见（普通或最大化）则保持当前尺寸直接置前。
pub fn restore_window_preserving_maximized(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    // SAFETY: `hwnd` 已过滤空句柄，状态查询与显示切换均通过标准窗口句柄 API 完成。
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn forward_deep_link_to_existing_instance(url: &str) -> bool {
    // SAFETY: `cds` 与底层 `bytes` 在同步 `SendMessageW(WM_COPYDATA)` 返回前保持在栈上有效。
    unsafe {
        let hwnd = FindWindowW(w!("MochiNativeWindow"), None)
            .ok()
            .filter(|h| !h.is_invalid())
            .or_else(|| {
                FindWindowW(w!("MochiStoreWindow"), None)
                    .ok()
                    .filter(|h| !h.is_invalid())
            });
        let Some(hwnd) = hwnd else {
            return false;
        };
        let bytes = url.as_bytes();
        let cds = COPYDATASTRUCT {
            dwData: DEEP_LINK_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        restore_window_preserving_maximized(hwnd);
        let res = SendMessageW(
            hwnd,
            WM_COPYDATA,
            Some(WPARAM(0)),
            Some(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
        );
        res.0 != 0
    }
}

pub fn forward_open_files_to_existing_instance(paths: &[std::path::PathBuf]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let payload: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return false;
    };
    // SAFETY: `cds` 与 `bytes` 在同步 `SendMessageW(WM_COPYDATA)` 返回前保持有效。
    unsafe {
        let hwnd = FindWindowW(w!("MochiNativeWindow"), None)
            .ok()
            .filter(|h| !h.is_invalid())
            .or_else(|| {
                FindWindowW(w!("MochiStoreWindow"), None)
                    .ok()
                    .filter(|h| !h.is_invalid())
            });
        let Some(hwnd) = hwnd else {
            return false;
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let cds = COPYDATASTRUCT {
            dwData: OPEN_FILES_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        restore_window_preserving_maximized(hwnd);
        let res = SendMessageW(
            hwnd,
            WM_COPYDATA,
            Some(WPARAM(0)),
            Some(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
        );
        res.0 != 0
    }
}

pub fn decode_copydata_payload(lparam: LPARAM) -> Option<CopyDataPayload> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: 调用方仅在 `WM_COPYDATA` 分支传入 `lparam`，内核保证其指向跨进程映射的只读 `COPYDATASTRUCT`。
    let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    if cds.lpData.is_null() || cds.cbData == 0 {
        return None;
    }
    // SAFETY: `cds.lpData` 非空且由系统按 `cds.cbData` 字节映射在当前 `WM_COPYDATA` 调用栈帧内有效。
    let slice = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
    match cds.dwData {
        DEEP_LINK_MAGIC => std::str::from_utf8(slice)
            .ok()
            .map(str::trim)
            .filter(|s| is_supported_scheme_url(s))
            .map(|s| CopyDataPayload::DeepLink(s.to_string())),
        OPEN_FILES_MAGIC => {
            let list: Vec<String> = serde_json::from_slice(slice).ok()?;
            let files: Vec<std::path::PathBuf> = list
                .into_iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
                .collect();
            (!files.is_empty()).then_some(CopyDataPayload::OpenFiles(files))
        }
        TRANSFER_TAB_MAGIC => {
            let transfer: WindowTabTransfer = serde_json::from_slice(slice).ok()?;
            if transfer.path.is_none() && !transfer.ai {
                return None;
            }
            Some(CopyDataPayload::TransferTab(transfer))
        }
        _ => None,
    }
}

fn is_mochi_window_class(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut buf = [0u16; 32];
    // SAFETY: `buf` 在栈上具备固定 32 个 `u16` 容量，按返回长度切片读取类名。
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..len as usize]);
    matches!(name.as_str(), "MochiNativeWindow" | "MochiStoreWindow")
}

fn read_window_title(hwnd: HWND) -> String {
    // SAFETY: `GetWindowTextLengthW` / `GetWindowTextW` 仅访问目标窗口标题文本并写入栈上受界缓冲区。
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn strip_app_title_suffix(title: &str) -> String {
    let trimmed = title.trim();
    for suffix in [" · 墨池", " · Inkcove", " - 墨池", " - Inkcove"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let cleaned = prefix.trim();
            if !cleaned.is_empty() {
                return cleaned.to_owned();
            }
        }
    }
    trimmed.to_owned()
}

/// 枚举当前桌面所有可见的墨池主窗体与独立辅窗体（按当前系统 Z 序返回）。
pub fn enumerate_mochi_windows(current_hwnd: isize) -> Vec<MochiWindowInfo> {
    if cfg!(test) {
        return Vec::new();
    }
    struct EnumCtx {
        current_hwnd: isize,
        out: Vec<MochiWindowInfo>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if IsWindowVisible(hwnd).as_bool() && is_mochi_window_class(hwnd) {
            let raw = hwnd.0 as isize;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let title = read_window_title(hwnd);
            let stripped = strip_app_title_suffix(&title);
            let index = ctx.out.len() + 1;
            let app_name = mochi_i18n::text("common.app.name");
            let label = if stripped.is_empty()
                || stripped == app_name
                || stripped == "Inkcove"
                || stripped == "墨池"
            {
                mochi_i18n::message(
                    "app.window.untitled_window",
                    &[("index", index.to_string())],
                )
            } else {
                stripped
            };
            ctx.out.push(MochiWindowInfo {
                hwnd: raw,
                pid,
                title,
                label,
                is_current: raw == ctx.current_hwnd,
            });
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        current_hwnd,
        out: Vec::new(),
    };
    // SAFETY: `EnumWindows` 在当前调用栈帧内同步回调 `callback`，`ctx` 借用在此期间独占有效。
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.out
}

/// 激活并置前指定的墨池窗体（保留最大化状态）。
pub fn activate_mochi_window(target_hwnd: isize) -> bool {
    if target_hwnd == 0 {
        return false;
    }
    let hwnd = HWND(target_hwnd as *mut _);
    // SAFETY: 先校验 `IsWindow` 与窗口类名，再授权并恢复置前。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !is_mochi_window_class(hwnd) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        restore_window_preserving_maximized(hwnd);
        true
    }
}

/// 将文件或 AI 标签页跨进程发送至指定的墨池窗体并置前该窗体。
pub fn send_tab_to_window(target_hwnd: isize, transfer: &WindowTabTransfer) -> bool {
    if target_hwnd == 0 || (transfer.path.is_none() && !transfer.ai) {
        return false;
    }
    let Ok(bytes) = serde_json::to_vec(transfer) else {
        return false;
    };
    let hwnd = HWND(target_hwnd as *mut _);
    // SAFETY: `cds` 与 `bytes` 在同步带超时的 `SendMessageTimeoutW` 返回前保持在栈上有效。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !is_mochi_window_class(hwnd) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let cds = COPYDATASTRUCT {
            dwData: TRANSFER_TAB_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        restore_window_preserving_maximized(hwnd);
        let mut result = 0usize;
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut result),
        );
        ok.0 != 0 && result != 0
    }
}

/// 查询屏幕物理坐标下最顶层可见的另一个墨池窗体句柄（排除 `exclude_hwnd`）。
pub fn find_other_mochi_window_at_point(
    screen_x: i32,
    screen_y: i32,
    exclude_hwnd: isize,
) -> Option<isize> {
    // SAFETY: `WindowFromPoint` 与 `GetAncestor(..., GA_ROOT)` 只读查询该屏幕点最顶层可见根窗口。
    unsafe {
        let hit = WindowFromPoint(POINT {
            x: screen_x,
            y: screen_y,
        });
        if hit.is_invalid() {
            return None;
        }
        let root = GetAncestor(hit, GA_ROOT);
        let candidate = if root.is_invalid() { hit } else { root };
        let raw = candidate.0 as isize;
        if raw == 0 || raw == exclude_hwnd {
            return None;
        }
        (IsWindowVisible(candidate).as_bool()
            && !IsIconic(candidate).as_bool()
            && is_mochi_window_class(candidate))
        .then_some(raw)
    }
}

/// 将当前窗口客户区 DIP 坐标转换为屏幕物理像素坐标，并返回偏离当前窗口外框的最大像素距离（在窗内为 `0`）。
pub fn client_dips_to_screen_and_outside_px(
    hwnd_raw: isize,
    x_dip: f32,
    y_dip: f32,
) -> Option<((i32, i32), i32)> {
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    // SAFETY: 先验证窗口句柄有效，再转换客户区坐标并读取窗口外框矩形。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let dpi = super::dpi_for_window(hwnd);
        let scale = (dpi as f32 / 96.0).max(0.5);
        let mut pt = POINT {
            x: (x_dip * scale).round() as i32,
            y: (y_dip * scale).round() as i32,
        };
        if !ClientToScreen(hwnd, &mut pt).as_bool() {
            return None;
        }
        let mut win_rect = RECT::default();
        if GetWindowRect(hwnd, &mut win_rect).is_err() {
            return Some(((pt.x, pt.y), 0));
        }
        let dx = (win_rect.left - pt.x).max(pt.x - win_rect.right).max(0);
        let dy = (win_rect.top - pt.y).max(pt.y - win_rect.bottom).max(0);
        Some(((pt.x, pt.y), dx.max(dy)))
    }
}

/// 返回在当前窗口右下方轻微错开的新窗口初始物理坐标（若无有效窗口则返回 `None`）。
pub fn cascaded_window_origin(hwnd_raw: isize) -> Option<(i32, i32)> {
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    // SAFETY: 验证窗口有效且未最小化时读取外框并向右下偏移 32px。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some(clamp_window_origin(rect.left + 32, rect.top + 32))
    }
}

/// 将给定屏幕坐标钳制在最近显示器的工作区之内，防止拖拽脱离的新窗体落到屏幕外。
pub fn clamp_window_origin(x: i32, y: i32) -> (i32, i32) {
    // SAFETY: `MONITORINFO::cbSize` 已按结构大小初始化，只读查询最近显示器工作区边界。
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            let max_x = (work.right - 320).max(work.left);
            let max_y = (work.bottom - 220).max(work.top);
            return (x.clamp(work.left, max_x), y.clamp(work.top, max_y));
        }
        (x, y)
    }
}

pub fn decode_copydata(lparam: LPARAM) -> Option<String> {
    match decode_copydata_payload(lparam) {
        Some(CopyDataPayload::DeepLink(url)) => Some(url),
        _ => None,
    }
}

pub fn protocol_command_line_for(executable: &Path) -> String {
    format!(
        "{} \"%1\"",
        super::autostart::quote_windows_argument(executable)
    )
}

pub fn register_mochi_url_protocol() {
    if cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let cmd = protocol_command_line_for(&exe);
    // 已保存的旧版链接仍需指向本次安装的可执行文件。
    for (protocol_key, command_key) in [
        (MOCHI_PROTOCOL_KEY, MOCHI_PROTOCOL_COMMAND_KEY),
        (
            r"Software\Classes\mochi",
            r"Software\Classes\mochi\shell\open\command",
        ),
    ] {
        let _ =
            super::autostart::write_hkcu_sz_if_changed(protocol_key, None, "URL:Inkcove Protocol");
        let _ = super::autostart::write_hkcu_sz_if_changed(protocol_key, Some("URL Protocol"), "");
        let _ = super::autostart::write_hkcu_sz_if_changed(command_key, None, &cmd);
    }
}

pub fn register_windows_jump_list() {
    if cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy().into_owned();
    // SAFETY: 当前线程初始化 STA COM 套间并在所有 Shell Jump List COM 接口释放后配对调用 `CoUninitialize`。
    unsafe {
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let _ = register_windows_jump_list_inner(&exe_str);
    }
}

/// # Safety
/// 调用线程必须已初始化 STA COM 套间。
unsafe fn register_windows_jump_list_inner(exe_str: &str) -> windows::core::Result<()> {
    let list: ICustomDestinationList =
        CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
    let mut max_slots = 0u32;
    let _removed: IObjectArray = list.BeginList(&mut max_slots)?;
    let collection: IObjectCollection =
        CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
    for (title, arg) in localized_jump_list_tasks() {
        if let Ok(link) = build_jump_link(exe_str, arg, title) {
            let _ = collection.AddObject(&link);
        }
    }
    if let Ok(array) = collection.cast::<IObjectArray>() {
        let _ = list.AddUserTasks(&array);
    }
    let _ = list.CommitList();
    Ok(())
}

/// # Safety
/// 调用线程必须已初始化 STA COM 套间。
unsafe fn build_jump_link(exe: &str, arg: &str, title: &str) -> windows::core::Result<IShellLinkW> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    link.SetPath(&HSTRING::from(exe))?;
    link.SetArguments(&HSTRING::from(arg))?;
    link.SetIconLocation(&HSTRING::from(exe), 0)?;
    if let Ok(store) = link.cast::<IPropertyStore>() {
        // PKEY_Title = {F29F85E0-4FF9-1068-AB91-08002B27B3D9}, 2
        let pkey = PROPERTYKEY {
            fmtid: windows::core::GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9),
            pid: 2,
        };
        let pv = PROPVARIANT::from(title);
        let _ = store.SetValue(&pkey, &pv);
        let _ = store.Commit();
    }
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SW_MAXIMIZE, SW_MINIMIZE, WINDOW_EX_STYLE,
        WS_OVERLAPPEDWINDOW,
    };

    #[test]
    fn every_jump_list_task_parses_to_valid_app_destination_and_localizes_titles() {
        assert_eq!(MOCHI_PROTOCOL_KEY, r"Software\Classes\inkcove");
        assert!(is_supported_scheme_url("inkcove://agenda"));
        assert!(!is_supported_scheme_url("mochi://agenda"));
        assert!(!is_supported_scheme_url("https://example.com"));
        for (title_key, url) in JUMP_LIST_TASKS {
            assert!(
                url.starts_with("inkcove://"),
                "Jump List entry '{title_key}' ({url}) must use inkcove:// scheme"
            );
            assert!(
                mochi_core::mochi_url::parse_app_destination(url).is_some(),
                "Jump List entry '{title_key}' ({url}) must resolve via mochi_url::parse_app_destination"
            );
        }
        mochi_i18n::with_locale("zh-CN", || {
            let tasks = localized_jump_list_tasks();
            assert_eq!(tasks[0].0, "新建闪念小记");
            assert_eq!(tasks[1].0, "今日日程待办");
            assert_eq!(tasks[2].0, "全局知识图谱");
        });
        mochi_i18n::with_locale("en", || {
            let tasks = localized_jump_list_tasks();
            assert_eq!(tasks[0].0, "New Quick Note");
            assert_eq!(tasks[1].0, "Today's Schedule");
            assert_eq!(tasks[2].0, "Knowledge Graph");
        });
    }

    #[test]
    fn protocol_command_line_quotes_executable_and_placeholder() {
        assert_eq!(
            protocol_command_line_for(Path::new(r"C:\Program Files\Mochi\Mochi.exe")),
            r#""C:\Program Files\Mochi\Mochi.exe" "%1""#
        );
    }

    #[test]
    fn in_process_registry_writer_sets_default_and_named_values_idempotently() {
        let base = format!(
            r"Software\MochiProtocolTest_{}",
            mochi_core::paths::random_base36(10)
        );
        struct Guard(String);
        impl Drop for Guard {
            fn drop(&mut self) {
                let wide: Vec<u16> = mochi_platform::utf16::wide_null(&self.0);
                // SAFETY: `wide` 为以 NUL 结尾的隔离测试子键名，仅清理本次测试创建的 HKCU 临时键树。
                unsafe {
                    let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()));
                }
            }
        }
        let _guard = Guard(base.clone());
        let cmd_key = format!(r"{base}\shell\open\command");

        assert!(super::super::autostart::write_hkcu_sz_if_changed(
            &base,
            None,
            "URL:Mochi Protocol"
        )
        .unwrap());
        assert!(
            !super::super::autostart::write_hkcu_sz_if_changed(&base, None, "URL:Mochi Protocol")
                .unwrap(),
            "second identical write must be a zero-write no-op"
        );
        assert!(
            super::super::autostart::write_hkcu_sz_if_changed(&base, Some("URL Protocol"), "")
                .unwrap()
        );
        assert!(!super::super::autostart::write_hkcu_sz_if_changed(
            &base,
            Some("URL Protocol"),
            ""
        )
        .unwrap());
        assert!(super::super::autostart::write_hkcu_sz_if_changed(
            &cmd_key,
            None,
            r#""D:\Mochi\mochi-app.exe" "%1""#
        )
        .unwrap());
    }

    #[test]
    fn restore_window_preserving_maximized_does_not_shrink_zoomed_window() {
        // SAFETY: 创建屏幕外临时测试窗口并在断言结束后由 `DestroyWindow` 销毁。
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("MochiZoomTest"),
                WS_OVERLAPPEDWINDOW,
                -32000,
                -32000,
                800,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            assert!(IsZoomed(hwnd).as_bool(), "window must start maximized");

            // 通过 inkcove:// 唤醒已最大化的窗口时不得将其还原为普通尺寸。
            restore_window_preserving_maximized(hwnd);
            assert!(
                IsZoomed(hwnd).as_bool(),
                "restore_window_preserving_maximized must keep maximized state intact"
            );

            // 从最大化状态最小化后再唤醒，应恢复回最大化状态。
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            assert!(IsIconic(hwnd).as_bool());
            restore_window_preserving_maximized(hwnd);
            assert!(!IsIconic(hwnd).as_bool());
            assert!(
                IsZoomed(hwnd).as_bool(),
                "restoring a minimized-from-maximized window must return to maximized"
            );

            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn copydata_open_files_payload_roundtrips_multiple_unicode_paths() {
        let raw_paths = vec![
            r"D:\桌面\任意文件 1.exe".to_owned(),
            r"C:\Users\Test\笔记.md".to_owned(),
        ];
        let bytes = serde_json::to_vec(&raw_paths).unwrap();
        let cds = COPYDATASTRUCT {
            dwData: OPEN_FILES_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let decoded = decode_copydata_payload(LPARAM(&cds as *const COPYDATASTRUCT as isize));
        assert_eq!(
            decoded,
            Some(CopyDataPayload::OpenFiles(vec![
                std::path::PathBuf::from(r"D:\桌面\任意文件 1.exe"),
                std::path::PathBuf::from(r"C:\Users\Test\笔记.md"),
            ]))
        );
    }

    #[test]
    fn copydata_transfer_tab_payload_roundtrips_file_and_ai_targets() {
        let file_req = WindowTabTransfer {
            path: Some(std::path::PathBuf::from(r"D:\工作区\长难句.mc")),
            ai: false,
        };
        let bytes = serde_json::to_vec(&file_req).unwrap();
        let cds = COPYDATASTRUCT {
            dwData: TRANSFER_TAB_MAGIC,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        assert_eq!(
            decode_copydata_payload(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
            Some(CopyDataPayload::TransferTab(file_req))
        );

        let empty_req = WindowTabTransfer {
            path: None,
            ai: false,
        };
        let empty_bytes = serde_json::to_vec(&empty_req).unwrap();
        let empty_cds = COPYDATASTRUCT {
            dwData: TRANSFER_TAB_MAGIC,
            cbData: empty_bytes.len() as u32,
            lpData: empty_bytes.as_ptr() as *mut _,
        };
        assert_eq!(
            decode_copydata_payload(LPARAM(&empty_cds as *const COPYDATASTRUCT as isize)),
            None
        );
    }
}
