//! 只读获取桌面目录位置与各显示器工作区信息，用于桌面卡片精确定位。
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn layout_context() -> Value {
    let displays = displays();
    json!({
        "available": !displays.is_empty(),
        "displays": displays,
        "desktopPath": desktop_path(),
        "geometryUnits": {"x": "physical px", "y": "physical px", "width": "DIP", "height": "DIP"},
        "placement": mochi_i18n::text("desktop.display.placement")
    })
}

#[cfg(not(windows))]
pub fn desktop_path() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
fn displays() -> Vec<Value> {
    Vec::new()
}

#[cfg(windows)]
pub fn desktop_path() -> Option<PathBuf> {
    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath},
    };
    // SAFETY: `SHGetKnownFolderPath` 成功时将 CoTaskMem 分配的以 NUL 结尾宽字符串写入 `path`；
    // 这里在 32768 上界内扫描终止符并复制切片，随后始终调用 `CoTaskMemFree` 释放内存。
    unsafe {
        let mut path = std::ptr::null_mut();
        let result = SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut path);
        if result < 0 || path.is_null() {
            if !path.is_null() {
                CoTaskMemFree(path.cast());
            }
            return None;
        }
        let mut len = 0;
        while len < 32768 && *path.add(len) != 0 {
            len += 1;
        }
        let result = (len > 0 && len < 32768).then(|| {
            use std::os::windows::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                path, len,
            )))
        });
        CoTaskMemFree(path.cast());
        result
    }
}

#[cfg(windows)]
fn displays() -> Vec<Value> {
    use windows_sys::Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::MONITORINFOF_PRIMARY,
        },
    };
    fn rect(r: RECT) -> Value {
        json!({"x": r.left, "y": r.top, "width": r.right.saturating_sub(r.left), "height": r.bottom.saturating_sub(r.top)})
    }
    // SAFETY: 仅作为 `EnumDisplayMonitors` 的同步回调使用，`data` 由下方传入局部 `&mut Vec<Value>` 指针且在枚举期间独占有效。
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        // SAFETY: `EnumDisplayMonitors` 在当前线程同步串行回调，`data` 指向下方栈上的 `out: Vec<Value>`，期间无其他别名访问。
        let out = unsafe { &mut *(data as *mut Vec<Value>) };
        if out.len() >= 32 {
            return 1;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `monitor` 为枚举回调传入的有效句柄，`info.monitorInfo.cbSize` 已按 `MONITORINFOEXW` 实际大小初始化。
        let ok = unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) };
        if ok == 0 {
            return 1;
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let mut dpi_x = 0;
        let mut dpi_y = 0;
        // SAFETY: `monitor` 为有效显示器句柄，`dpi_x` 与 `dpi_y` 为栈上有效可写 `u32` 引用。
        let hr = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let dpi = (hr >= 0 && dpi_x > 0).then_some(dpi_x);
        out.push(json!({
            "id": String::from_utf16_lossy(&info.szDevice[..len]),
            "primary": info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            "boundsPx": rect(info.monitorInfo.rcMonitor),
            "workAreaPx": rect(info.monitorInfo.rcWork),
            "dpi": dpi,
            "scale": dpi.map(|value| value as f64 / 96.0)
        }));
        1
    }
    let mut out = Vec::new();
    // SAFETY: `collect` 签名匹配 `MONITORENUMPROC`，`&mut out` 在 `EnumDisplayMonitors` 同步执行返回前始终有效且无并发访问。
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut out as *mut Vec<Value> as isize,
        );
    }
    out
}
