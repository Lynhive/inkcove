//! 通过官方 Everything 本地 IPC 协议执行可选文件名检索。
//!
//! 要求系统中已运行 Everything；本模块既不扫描文件系统，也不安装、拉起或持久化第二份索引。
//! 请在后台工作线程调用 [`search`]。

use anyhow::{bail, Context, Result};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
}

/// 传给 Everything 的查询串最大长度（UTF-16 码元）。
const MAX_QUERY_UNITS: usize = 1024;
/// 限制单次请求的结果数上限，避免拉取无界结果集。
pub const MAX_RESULTS: usize = 128;
/// 单次从 Everything IPC 拷贝的最大响应字节数上限。
const MAX_RESPONSE_BYTES: usize = 9 * 1024 * 1024;
const SEND_TIMEOUT_MS: u32 = 1_500;
const REPLY_TIMEOUT_MS: u64 = 2_500;

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
        PeekMessageW, RegisterClassW, SendMessageTimeoutW, HWND_MESSAGE, MSG, PM_REMOVE,
        SEND_MESSAGE_TIMEOUT_FLAGS, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
        WNDCLASSW,
    };

    const EVERYTHING_WINDOW_CLASS: PCWSTR = w!("EVERYTHING_TASKBAR_NOTIFICATION");
    const REPLY_WINDOW_CLASS: PCWSTR = w!("MochiEverythingIpcReplyWindow");
    const COPYDATA_QUERY2W: usize = 18;
    const QUERY2_HEADER_BYTES: usize = 7 * std::mem::size_of::<u32>();
    const QUERY2_REQUEST_FULL_PATH_AND_NAME: u32 = 0x0000_0004;
    const IPC_FOLDER: u32 = 0x0000_0001;

    static QUERY_GATE: Mutex<()> = Mutex::new(());
    static ACTIVE_REPLY_ID: AtomicU32 = AtomicU32::new(0);
    static REPLY: Mutex<Option<std::result::Result<Vec<u8>, String>>> = Mutex::new(None);
    static NEXT_REPLY_ID: AtomicU32 = AtomicU32::new(0x4d4f_0000);

    struct ReplyWindow(HWND);

    impl Drop for ReplyWindow {
        fn drop(&mut self) {
            ACTIVE_REPLY_ID.store(0, Ordering::Release);
            let mut reply = REPLY
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *reply = None;
            // SAFETY: `self.0` 由当前线程 `create_reply_window` 创建并在同一查询线程析构销毁。
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    pub(super) fn search(query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }

        let query = query.trim();
        if query.contains('\0') {
            bail!(mochi_i18n::text("platform.desktop_search.query_nul"));
        }
        let search_units = query.encode_utf16().collect::<Vec<_>>();
        if search_units.len() > MAX_QUERY_UNITS {
            bail!(
                "{}",
                mochi_i18n::message(
                    "platform.desktop_search.query_too_long",
                    &[("limit", MAX_QUERY_UNITS.to_string())]
                )
            );
        }
        let result_limit = limit.min(MAX_RESULTS);

        let _guard = QUERY_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // SAFETY: `EVERYTHING_WINDOW_CLASS` 为编译期 NUL 结尾宽字符串常量。
        let everything = unsafe { FindWindowW(EVERYTHING_WINDOW_CLASS, PCWSTR::null()) }
            .context(mochi_i18n::text("platform.desktop_search.not_running"))?;
        let reply = create_reply_window()?;
        let reply_id = next_reply_id();
        ACTIVE_REPLY_ID.store(reply_id, Ordering::Release);
        *REPLY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;

        let mut request = build_query_request(reply.0, reply_id, &search_units, result_limit)?;
        send_query(everything, reply.0, &mut request)?;
        let bytes = wait_for_reply(reply.0)?;
        parse_query_reply(&bytes, result_limit)
    }

    fn next_reply_id() -> u32 {
        let id = NEXT_REPLY_ID.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            1
        } else {
            id
        }
    }

    fn create_reply_window() -> Result<ReplyWindow> {
        // SAFETY: 查询当前进程模块基址，无外部指针参数。
        let instance = unsafe { GetModuleHandleW(None) }.context(mochi_i18n::text(
            "platform.desktop_search.module_unavailable",
        ))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(reply_window_proc),
            hInstance: instance.into(),
            lpszClassName: REPLY_WINDOW_CLASS,
            ..Default::default()
        };
        // SAFETY: `class` 引用的窗口过程与编译期类名常量均有效。
        if unsafe { RegisterClassW(&class) } == 0 {
            // SAFETY: 读取当前线程紧随 `RegisterClassW` 失败后的 Win32 错误码。
            let error = unsafe { GetLastError() };
            if error != ERROR_CLASS_ALREADY_EXISTS {
                bail!(
                    "{}",
                    mochi_i18n::message(
                        "platform.desktop_search.register_window_failed",
                        &[("code", error.0.to_string())]
                    )
                );
            }
        }
        // SAFETY: 在当前线程创建仅收发消息的 `HWND_MESSAGE` 隐藏窗口，生命周期由 `ReplyWindow` 管理。
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                REPLY_WINDOW_CLASS,
                w!("Inkcove Everything IPC reply"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
        }
        .context(mochi_i18n::text(
            "platform.desktop_search.create_window_failed",
        ))?;
        Ok(ReplyWindow(hwnd))
    }

    pub(super) fn build_query_request(
        reply_window: HWND,
        reply_id: u32,
        search_units: &[u16],
        result_limit: usize,
    ) -> Result<Vec<u8>> {
        // Everything defines reply_hwnd as a 32-bit field, including on x64.
        let hwnd = reply_window.0 as usize as u32;
        if hwnd == 0 {
            bail!(mochi_i18n::text(
                "platform.desktop_search.invalid_window_handle"
            ));
        }
        let result_limit = u32::try_from(result_limit).context(mochi_i18n::text(
            "platform.desktop_search.invalid_result_limit",
        ))?;
        let capacity = QUERY2_HEADER_BYTES
            .checked_add(
                search_units
                    .len()
                    .checked_add(1)
                    .and_then(|units| units.checked_mul(2))
                    .context(mochi_i18n::text(
                        "platform.desktop_search.query_length_overflow",
                    ))?,
            )
            .context(mochi_i18n::text("platform.desktop_search.request_too_long"))?;
        let mut request = Vec::with_capacity(capacity);
        for field in [
            hwnd,
            reply_id,
            0, // case-insensitive; preserve Everything's search syntax.
            0, // offset
            result_limit,
            QUERY2_REQUEST_FULL_PATH_AND_NAME,
            1, // EVERYTHING_IPC_SORT_NAME_ASCENDING.
        ] {
            request.extend_from_slice(&field.to_le_bytes());
        }
        for unit in search_units.iter().copied().chain(std::iter::once(0)) {
            request.extend_from_slice(&unit.to_le_bytes());
        }
        Ok(request)
    }

    fn send_query(everything: HWND, reply_window: HWND, request: &mut [u8]) -> Result<()> {
        let cb_data = u32::try_from(request.len()).context(mochi_i18n::text(
            "platform.desktop_search.request_over_ipc_limit",
        ))?;
        let data = COPYDATASTRUCT {
            dwData: COPYDATA_QUERY2W,
            cbData: cb_data,
            lpData: request.as_mut_ptr().cast(),
        };
        let mut accepted = 0usize;
        // SAFETY: `data` 与底层 `request` 缓冲区以及 `accepted` 输出槽在同步 `SendMessageTimeoutW` 返回前均有效。
        let sent = unsafe {
            SendMessageTimeoutW(
                everything,
                WM_COPYDATA,
                WPARAM(reply_window.0 as usize),
                LPARAM((&data as *const COPYDATASTRUCT) as isize),
                SEND_MESSAGE_TIMEOUT_FLAGS(SMTO_ABORTIFHUNG.0),
                SEND_TIMEOUT_MS,
                Some(&mut accepted),
            )
        };
        if sent.0 == 0 {
            bail!(
                "{}",
                mochi_i18n::message(
                    "platform.desktop_search.send_timeout",
                    &[("timeout", SEND_TIMEOUT_MS.to_string())]
                )
            );
        }
        if accepted == 0 {
            bail!(mochi_i18n::text("platform.desktop_search.request_rejected"));
        }
        Ok(())
    }

    fn wait_for_reply(reply_window: HWND) -> Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_millis(REPLY_TIMEOUT_MS);
        loop {
            if let Some(reply) = REPLY
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                return reply.map_err(anyhow::Error::msg);
            }

            let mut message = MSG::default();
            // SAFETY: 仅拉取当前线程专属 `reply_window` 的队列消息写入栈上 `message`。
            while unsafe { PeekMessageW(&mut message, Some(reply_window), 0, 0, PM_REMOVE) }
                .as_bool()
            {
                // SAFETY: `message` 由 `PeekMessageW` 刚刚填充，分发至同一线程上的 `reply_window_proc`。
                unsafe {
                    let _ = DispatchMessageW(&message);
                }
            }

            if let Some(reply) = REPLY
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                return reply.map_err(anyhow::Error::msg);
            }
            if Instant::now() >= deadline {
                bail!(
                    "{}",
                    mochi_i18n::message(
                        "platform.desktop_search.reply_timeout",
                        &[("timeout", REPLY_TIMEOUT_MS.to_string())]
                    )
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// # Safety
    /// 仅供 Win32 消息分发器按 `WNDPROC` ABI 调用；当 `message == WM_COPYDATA` 时，`lparam` 由内核映射有效结构。
    unsafe extern "system" fn reply_window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_COPYDATA && lparam.0 != 0 {
            // SAFETY: 内核在 `WM_COPYDATA` 同步回调期间映射只读 `COPYDATASTRUCT`。
            let copy_data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            let expected = ACTIVE_REPLY_ID.load(Ordering::Acquire) as usize;
            if expected != 0 && copy_data.dwData == expected {
                let result = if copy_data.cbData as usize > MAX_RESPONSE_BYTES {
                    Err(mochi_i18n::message(
                        "platform.desktop_search.reply_over_limit",
                        &[("limit", MAX_RESPONSE_BYTES.to_string())],
                    ))
                } else if copy_data.cbData < 20 || copy_data.lpData.is_null() {
                    Err(mochi_i18n::text("platform.desktop_search.incomplete_reply").into())
                } else {
                    // SAFETY: `lpData` 非空且字节长度 `cbData` 已受上限校验，在回调返回前立即拷贝为自有 `Vec<u8>`。
                    let data = unsafe {
                        std::slice::from_raw_parts(
                            copy_data.lpData.cast::<u8>(),
                            copy_data.cbData as usize,
                        )
                    };
                    Ok(data.to_vec())
                };
                *REPLY
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result);
                return LRESULT(1);
            }
        }
        // SAFETY: 未消费消息交由系统默认窗口过程处理。
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    pub(super) fn parse_query_reply(
        bytes: &[u8],
        result_limit: usize,
    ) -> Result<Vec<SearchResult>> {
        const LIST_HEADER_BYTES: usize = 5 * std::mem::size_of::<u32>();
        const ITEM_BYTES: usize = 2 * std::mem::size_of::<u32>();
        if bytes.len() < LIST_HEADER_BYTES {
            bail!(mochi_i18n::text(
                "platform.desktop_search.short_reply_header"
            ));
        }
        let count = read_u32(bytes, 4)? as usize;
        let request_flags = read_u32(bytes, 12)?;
        if request_flags & QUERY2_REQUEST_FULL_PATH_AND_NAME == 0 {
            bail!(mochi_i18n::text(
                "platform.desktop_search.missing_full_path"
            ));
        }
        if count > result_limit || count > MAX_RESULTS {
            bail!(mochi_i18n::text(
                "platform.desktop_search.result_count_over_limit"
            ));
        }
        let items_bytes = count
            .checked_mul(ITEM_BYTES)
            .and_then(|value| value.checked_add(LIST_HEADER_BYTES))
            .context(mochi_i18n::text(
                "platform.desktop_search.item_table_overflow",
            ))?;
        if items_bytes > bytes.len() {
            bail!(mochi_i18n::text(
                "platform.desktop_search.item_table_out_of_bounds"
            ));
        }

        let mut results = Vec::with_capacity(count);
        for index in 0..count {
            let item_offset = LIST_HEADER_BYTES + index * ITEM_BYTES;
            let flags = read_u32(bytes, item_offset)?;
            let data_offset = read_u32(bytes, item_offset + 4)? as usize;
            if data_offset < items_bytes {
                bail!(mochi_i18n::text(
                    "platform.desktop_search.item_overlaps_index"
                ));
            }
            let unit_count = read_u32(bytes, data_offset)? as usize;
            if unit_count == 0 || unit_count > 32_767 {
                bail!(mochi_i18n::text(
                    "platform.desktop_search.invalid_path_length"
                ));
            }
            let text_start = data_offset
                .checked_add(std::mem::size_of::<u32>())
                .context(mochi_i18n::text(
                    "platform.desktop_search.path_offset_overflow",
                ))?;
            let text_bytes = unit_count
                .checked_add(1)
                .and_then(|units| units.checked_mul(std::mem::size_of::<u16>()))
                .context(mochi_i18n::text(
                    "platform.desktop_search.path_length_overflow",
                ))?;
            let text_end = text_start
                .checked_add(text_bytes)
                .context(mochi_i18n::text(
                    "platform.desktop_search.path_end_overflow",
                ))?;
            let path_end = text_start
                .checked_add(unit_count * std::mem::size_of::<u16>())
                .context(mochi_i18n::text(
                    "platform.desktop_search.path_end_overflow",
                ))?;
            if text_end > bytes.len() || read_u16(bytes, path_end)? != 0 {
                bail!(mochi_i18n::text(
                    "platform.desktop_search.path_out_of_bounds"
                ));
            }
            let units = bytes[text_start..path_end]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            if units.contains(&0) {
                bail!(mochi_i18n::text(
                    "platform.desktop_search.path_contains_nul"
                ));
            }
            #[cfg(windows)]
            let path = {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(OsString::from_wide(&units))
            };
            #[cfg(not(windows))]
            let path = PathBuf::from(String::from_utf16_lossy(&units));
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy())
                .filter(|name| !name.is_empty())
                .map(|name| name.into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            results.push(SearchResult {
                path,
                name,
                directory: flags & IPC_FOLDER != 0,
            });
        }
        Ok(results)
    }

    fn read_u32(bytes: &[u8], offset: usize) -> Result<u32> {
        let data = bytes
            .get(
                offset
                    ..offset.checked_add(4).context(mochi_i18n::text(
                        "platform.desktop_search.field_offset_overflow",
                    ))?,
            )
            .context(mochi_i18n::text(
                "platform.desktop_search.field_out_of_bounds",
            ))?;
        Ok(u32::from_le_bytes(
            data.try_into().expect("four-byte range"),
        ))
    }

    fn read_u16(bytes: &[u8], offset: usize) -> Result<u16> {
        let data = bytes
            .get(
                offset
                    ..offset.checked_add(2).context(mochi_i18n::text(
                        "platform.desktop_search.field_offset_overflow",
                    ))?,
            )
            .context(mochi_i18n::text(
                "platform.desktop_search.field_out_of_bounds",
            ))?;
        Ok(u16::from_le_bytes(data.try_into().expect("two-byte range")))
    }
}

/// 查询本地 Everything 索引，不触发文件系统扫描，也不建立并行索引。
/// 返回结果数上限为 [`MAX_RESULTS`]。此调用为同步阻塞，应从后台搜索工作线程而非窗口线程调用。
pub fn search(query: &str, limit: usize) -> Result<Vec<SearchResult>> {
    #[cfg(windows)]
    {
        win32::search(query, limit)
    }
    #[cfg(not(windows))]
    {
        let _ = (query, limit);
        bail!(mochi_i18n::text("platform.desktop_search.windows_only"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn encode_full_path_item(path: &str, flags: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [1u32, 1, 0, 4, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let data_offset = (20 + 8) as u32;
        bytes.extend_from_slice(&flags.to_le_bytes());
        bytes.extend_from_slice(&data_offset.to_le_bytes());
        let utf16 = path.encode_utf16().collect::<Vec<_>>();
        bytes.extend_from_slice(&(utf16.len() as u32).to_le_bytes());
        for unit in utf16.into_iter().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[cfg(windows)]
    #[test]
    fn ipc_reply_parser_checks_byte_boundaries_and_extracts_file_and_folder_results() {
        let file = encode_full_path_item(r"C:\Notes\中文.md", 0);
        let parsed = win32::parse_query_reply(&file, 1).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "中文.md");
        assert_eq!(parsed[0].path, PathBuf::from(r"C:\Notes\中文.md"));
        assert!(!parsed[0].directory);

        let folder = encode_full_path_item(r"C:\Notes\Archive", 1);
        assert!(win32::parse_query_reply(&folder, 1).unwrap()[0].directory);
        assert!(win32::parse_query_reply(&file[..file.len() - 2], 1).is_err());
        let mut oversized_count = file;
        oversized_count[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert!(win32::parse_query_reply(&oversized_count, 1).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn ipc_request_encoding_is_bounded_and_null_terminated_utf16() {
        use windows::Win32::Foundation::HWND;
        let units = "墨池 search".encode_utf16().collect::<Vec<_>>();
        let request =
            win32::build_query_request(HWND(std::ptr::dangling_mut()), 7, &units, 12).unwrap();
        assert_eq!(request.len(), 28 + (units.len() + 1) * 2);
        assert_eq!(&request[16..20], &12u32.to_le_bytes());
        assert_eq!(&request[20..24], &4u32.to_le_bytes());
        assert_eq!(&request[24..28], &1u32.to_le_bytes());
        assert_eq!(&request[request.len() - 2..], &[0, 0]);
    }
}
