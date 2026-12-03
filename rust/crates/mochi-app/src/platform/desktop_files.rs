//! 桌面文件夹卡片的原生 Windows Shell 支持。
//!
//! 所有 Shell 传输调用均逐项执行。调用方应在后台 STA 工作线程运行可能阻塞的
//! `IFileOperation` 操作，并仅在返回结果与核心清单校验均成功后才标记该项完成。

use anyhow::{anyhow, bail, ensure, Context, Result};
use std::ffi::OsString;
use std::mem::ManuallyDrop;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::core::{implement, w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GlobalFree, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    E_ABORT, HANDLE, HGLOBAL, HWND, S_OK,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleFlushClipboard, OleGetClipboard, OleSetClipboard,
    ReleaseStgMedium, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    DragQueryFileW, FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
    SHCreateDataObject, SHCreateItemFromParsingName, FOFX_EARLYFAILURE, HDROP,
};

const CF_HDROP: u16 = 15;
const MAX_PATHS: usize = 2048;
const MAX_PATH_UNITS: usize = 32_767;
const MAX_TOTAL_PATH_UNITS: usize = 1_000_000;
const MOCHI_CLIPBOARD_MARKER: u32 = 0x4D43_4849;

/// 与 Shell 文件剪贴板关联的期望操作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardEffect {
    Copy,
    Move,
}

/// 当前剪贴板声明的文件列表及其期望操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub paths: Vec<PathBuf>,
    pub effect: ClipboardEffect,
    /// 仅当当前数据对象带有 Mochi 私有剪贴板标记时为真。
    pub owned_by_mochi: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragEffect {
    Copy,
    Move,
    Link,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragOutcome {
    Dropped(DragEffect),
    Cancelled,
}

fn ole_sta() -> Result<mochi_platform::com::ComGuard> {
    mochi_platform::com::ComGuard::ole_sta().map_err(|error| {
        anyhow!(error).context(mochi_i18n::text(
            "platform.desktop_files.initialize_ole_sta_failed",
        ))
    })
}

struct GlobalBlock(Option<HGLOBAL>);

impl GlobalBlock {
    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(
            !bytes.is_empty(),
            mochi_i18n::text("platform.desktop_files.empty_global_memory")
        );
        // SAFETY: `bytes` 非空，分配精确 `bytes.len()` 字节可移动全局内存块。
        let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.context(
            mochi_i18n::text("platform.desktop_files.allocate_global_memory_failed"),
        )?;
        let block = Self(Some(memory));
        // SAFETY: `memory` 刚由 `GlobalAlloc` 分配且由 `block` 保底释放，返回值随后判空。
        let pointer = unsafe { GlobalLock(memory) };
        if pointer.is_null() {
            bail!(mochi_i18n::text(
                "platform.desktop_files.lock_global_memory_failed"
            ));
        }
        // SAFETY: 目标缓冲至少 `bytes.len()` 字节且与栈/堆源切片不重叠，拷贝完毕后立即配对解锁。
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
            let _ = GlobalUnlock(memory);
        }
        Ok(block)
    }

    fn handle(&self) -> Result<HGLOBAL> {
        self.0.ok_or_else(|| {
            anyhow!(mochi_i18n::text(
                "platform.desktop_files.global_memory_transferred"
            ))
        })
    }

    fn transfer_to_shell(&mut self) {
        self.0.take();
    }
}

impl Drop for GlobalBlock {
    fn drop(&mut self) {
        if let Some(memory) = self.0.take() {
            // SAFETY: 仅当所有权尚未移交 Shell `IDataObject` 时释放一次 `HGLOBAL`。
            unsafe {
                let _ = GlobalFree(Some(memory));
            }
        }
    }
}

struct MediumGuard(STGMEDIUM);

impl Drop for MediumGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` 由 `IDataObject::GetData` 成功填充，按 COM 规则调用一次 `ReleaseStgMedium`。
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

struct Pidl(*mut windows::Win32::UI::Shell::Common::ITEMIDLIST);

impl Drop for Pidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由 `ILCreateFromPathW` 分配且非空，由 `Pidl` 唯一释放一次。
            unsafe {
                windows::Win32::UI::Shell::ILFree(Some(self.0));
            }
        }
    }
}

/// 仅将 Win32 扩展盘符与扩展 UNC 写法转换为普通 Shell 路径，保留其他扩展命名空间不变。
///
/// 盘符路径统一使用反斜杠分隔符（Shell 解析器会以 `E_INVALIDARG` 拒绝 `C:/...` 混写）；
/// URL 等其他命名空间不会命中盘符规则。
pub(super) fn normalized_shell_path(path: &Path) -> OsString {
    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    let slash = b'/' as u16;
    let backslash = b'\\' as u16;
    let drive_at = |start: usize, wide: &[u16]| {
        wide.len() >= start + 3
            && (b'A' as u16..=b'Z' as u16).contains(&(wide[start] & !0x20))
            && wide[start + 1] == b':' as u16
            && (wide[start + 2] == backslash || wide[start + 2] == slash)
    };
    if drive_at(0, &wide)
        || (wide.starts_with(&[backslash, backslash, b'?' as u16, backslash]) && drive_at(4, &wide))
    {
        for unit in &mut wide {
            if *unit == slash {
                *unit = backslash;
            }
        }
    }
    let extended_prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if wide.starts_with(&extended_prefix)
        && wide.len() >= 8
        && wide[4..8]
            .iter()
            .zip([b'U', b'N', b'C', b'\\'])
            .all(|(actual, expected)| {
                let actual = if (b'a' as u16..=b'z' as u16).contains(actual) {
                    *actual - 32
                } else {
                    *actual
                };
                actual == expected.to_ascii_uppercase() as u16
            })
    {
        let mut ordinary = vec![b'\\' as u16, b'\\' as u16];
        ordinary.extend_from_slice(&wide[8..]);
        return OsString::from_wide(&ordinary);
    }
    if wide.starts_with(&extended_prefix)
        && wide.len() >= 7
        && ((b'A' as u16..=b'Z' as u16).contains(&wide[4])
            || (b'a' as u16..=b'z' as u16).contains(&wide[4]))
        && wide[5] == b':' as u16
        && (wide[6] == b'\\' as u16 || wide[6] == b'/' as u16)
    {
        return OsString::from_wide(&wide[4..]);
    }
    OsString::from_wide(&wide)
}

fn nul_terminated(path: &Path) -> Vec<u16> {
    mochi_platform::utf16::os_wide_null(normalized_shell_path(path))
}

fn checked_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    ensure!(
        !paths.is_empty(),
        mochi_i18n::text("platform.desktop_files.no_selected_paths")
    );
    ensure!(
        paths.len() <= MAX_PATHS,
        mochi_i18n::text("platform.desktop_files.too_many_paths")
    );
    let mut total_units = 0usize;
    let mut checked = Vec::with_capacity(paths.len());
    for path in paths {
        let canonical = path.canonicalize().with_context(|| {
            mochi_i18n::message(
                "platform.desktop_files.path_unavailable",
                &[("path", path.display().to_string())],
            )
        })?;
        let metadata = std::fs::metadata(&canonical).with_context(|| {
            mochi_i18n::message(
                "platform.desktop_files.read_metadata_failed",
                &[("path", canonical.display().to_string())],
            )
        })?;
        ensure!(
            metadata.is_file() || metadata.is_dir(),
            mochi_i18n::text("platform.desktop_files.unsupported_path_type")
        );
        let units = canonical.as_os_str().encode_wide().count();
        ensure!(
            units > 0 && units < MAX_PATH_UNITS,
            mochi_i18n::text("platform.desktop_files.path_over_limit")
        );
        total_units = total_units.saturating_add(units + 1);
        ensure!(
            total_units <= MAX_TOTAL_PATH_UNITS,
            mochi_i18n::text("platform.desktop_files.path_data_over_limit")
        );
        checked.push(canonical);
    }
    Ok(checked)
}

fn shell_data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    let paths = checked_paths(paths)?;
    let mut pidls = Vec::with_capacity(paths.len());
    for path in paths {
        let wide = nul_terminated(&path);
        // SAFETY: `wide` 由 `nul_terminated` 保证末尾以 NUL 结尾，返回的 PIDL 交由 `Pidl` 守卫释放。
        let pidl = unsafe { windows::Win32::UI::Shell::ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
        if pidl.is_null() {
            bail!(
                "{}",
                mochi_i18n::message(
                    "platform.desktop_files.create_pidl_failed",
                    &[("path", path.display().to_string())]
                )
            );
        }
        pidls.push(Pidl(pidl));
    }
    let absolute_pidls = pidls
        .iter()
        .map(|pidl| pidl.0 as *const windows::Win32::UI::Shell::Common::ITEMIDLIST)
        .collect::<Vec<_>>();
    // 父 PIDL 传空时 Shell 接收绝对 PIDL 数组，从而支持跨不同目录的混合多选。
    // SAFETY: `absolute_pidls` 中所有指针均来自存活至调用结束的 `pidls` 向量。
    unsafe {
        SHCreateDataObject(None, Some(&absolute_pidls), None::<&IDataObject>).context(
            mochi_i18n::text("platform.desktop_files.create_data_object_failed"),
        )
    }
}

fn preferred_drop_effect_format() -> Result<u16> {
    // SAFETY: `w!("Preferred DropEffect")` 为编译期 NUL 结尾宽字符串常量。
    let format = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    ensure!(
        format != 0,
        mochi_i18n::text("platform.desktop_files.register_drop_effect_failed")
    );
    Ok(format as u16)
}

fn set_global_format(data: &IDataObject, format: u16, bytes: &[u8]) -> Result<()> {
    let mut memory = GlobalBlock::from_bytes(bytes)?;
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 {
            hGlobal: memory.handle()?,
        },
        pUnkForRelease: ManuallyDrop::new(None),
    };
    let format = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `fRelease == true` 将 `medium.u.hGlobal` 所有权移交 `data`，成功后 `memory.transfer_to_shell()` 放弃本地释放。
    unsafe { data.SetData(&format, &medium, true) }.context(mochi_i18n::text(
        "platform.desktop_files.write_drop_effect_failed",
    ))?;
    memory.transfer_to_shell();
    Ok(())
}

fn set_preferred_effect(data: &IDataObject, effect: ClipboardEffect) -> Result<()> {
    let value: u32 = match effect {
        ClipboardEffect::Copy => DROPEFFECT_COPY.0,
        ClipboardEffect::Move => DROPEFFECT_MOVE.0,
    };
    set_global_format(data, preferred_drop_effect_format()?, &value.to_le_bytes())
}

fn mochi_clipboard_format() -> Result<u16> {
    // SAFETY: 编译期 NUL 结尾宽字符串常量注册自定义剪贴板格式。
    let format = unsafe { RegisterClipboardFormatW(w!("Mochi.DesktopFiles.OwnerV1")) };
    ensure!(
        format != 0,
        mochi_i18n::text("platform.desktop_files.register_clipboard_marker_failed")
    );
    Ok(format as u16)
}

fn set_mochi_clipboard_marker(data: &IDataObject) -> Result<()> {
    set_global_format(
        data,
        mochi_clipboard_format()?,
        &MOCHI_CLIPBOARD_MARKER.to_le_bytes(),
    )
}

/// 将真实文件系统条目以原生 Shell 格式写入 OLE 剪贴板。
pub fn set_file_clipboard(paths: &[PathBuf], effect: ClipboardEffect) -> Result<()> {
    let _apartment = ole_sta()?;
    let data = shell_data_object(paths)?;
    set_preferred_effect(&data, effect)?;
    set_mochi_clipboard_marker(&data)?;
    // SAFETY: `_apartment` 已初始化 OLE STA，`data` 为有效 COM `IDataObject`。
    unsafe { OleSetClipboard(&data) }.context(mochi_i18n::text(
        "platform.desktop_files.write_file_clipboard_failed",
    ))?;
    // SAFETY: 在释放本地 OLE 守卫 前调用 `OleFlushClipboard` 将剪贴板数据物化到进程外。
    unsafe { OleFlushClipboard() }.context(mochi_i18n::text(
        "platform.desktop_files.persist_file_clipboard_failed",
    ))
}

fn get_hdrop(data: &IDataObject) -> Result<Option<MediumGuard>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `format` 为栈上有效 `FORMATETC`，探测是否包含 `CF_HDROP`。
    if unsafe { data.QueryGetData(&format) }.is_err() {
        return Ok(None);
    }
    // SAFETY: 成功后返回的 `STGMEDIUM` 交由 `MediumGuard` 托管 `ReleaseStgMedium`。
    let medium = unsafe { data.GetData(&format) }.context(mochi_i18n::text(
        "platform.desktop_files.read_file_clipboard_failed",
    ))?;
    ensure!(
        medium.tymed == TYMED_HGLOBAL.0 as u32,
        mochi_i18n::text("platform.desktop_files.clipboard_not_global_memory")
    );
    Ok(Some(MediumGuard(medium)))
}

fn read_preferred_effect(data: &IDataObject) -> ClipboardEffect {
    let Ok(format_id) = preferred_drop_effect_format() else {
        return ClipboardEffect::Copy;
    };
    let format = FORMATETC {
        cfFormat: format_id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `format` 有效，返回的 `STGMEDIUM` 立即封装入 `MediumGuard`。
    let Ok(medium) = (unsafe { data.GetData(&format) }) else {
        return ClipboardEffect::Copy;
    };
    let medium = MediumGuard(medium);
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return ClipboardEffect::Copy;
    }
    // SAFETY: 上方已确认 `medium.0.tymed == TYMED_HGLOBAL`，故联合体字段 `u.hGlobal` 为活动变体。
    let memory = unsafe { medium.0.u.hGlobal };
    // SAFETY: `memory` 非空校验后查询其全局块字节长度是否足以容纳一个 `u32`。
    if memory.is_invalid() || unsafe { GlobalSize(memory) } < std::mem::size_of::<u32>() {
        return ClipboardEffect::Copy;
    }
    // SAFETY: `memory` 至少 4 字节，锁定指针做非空校验。
    let pointer = unsafe { GlobalLock(memory) }.cast::<u32>();
    if pointer.is_null() {
        return ClipboardEffect::Copy;
    }
    // SAFETY: `pointer` 非空且至少 4 字节可读，使用 `read_unaligned` 规避外部块对齐不确定性。
    let value = unsafe { std::ptr::read_unaligned(pointer) };
    // SAFETY: 与上方 `GlobalLock` 配对解锁一次。
    unsafe {
        let _ = GlobalUnlock(memory);
    }
    if value & DROPEFFECT_MOVE.0 != 0 {
        ClipboardEffect::Move
    } else {
        ClipboardEffect::Copy
    }
}

fn has_mochi_clipboard_marker(data: &IDataObject) -> bool {
    let Ok(format_id) = mochi_clipboard_format() else {
        return false;
    };
    let format = FORMATETC {
        cfFormat: format_id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `format` 有效，返回的 `STGMEDIUM` 由 `MediumGuard` 释放。
    let Ok(medium) = (unsafe { data.GetData(&format) }) else {
        return false;
    };
    let medium = MediumGuard(medium);
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return false;
    }
    // SAFETY: 上方已校验 `tymed == TYMED_HGLOBAL`，读取联合体 `u.hGlobal` 字段安全。
    let memory = unsafe { medium.0.u.hGlobal };
    // SAFETY: 非空校验后检查全局内存块字节数是否满足 `u32` 标记大小。
    if memory.is_invalid() || unsafe { GlobalSize(memory) } < std::mem::size_of::<u32>() {
        return false;
    }
    // SAFETY: `memory` 至少 4 字节，锁定并在下方判空。
    let pointer = unsafe { GlobalLock(memory) }.cast::<u32>();
    if pointer.is_null() {
        return false;
    }
    // SAFETY: `pointer` 非空且容量已验证，按非对齐方式读取 4 字节标记。
    let marker = unsafe { std::ptr::read_unaligned(pointer) };
    // SAFETY: 与上方 `GlobalLock` 配对解锁。
    unsafe {
        let _ = GlobalUnlock(memory);
    }
    marker == MOCHI_CLIPBOARD_MARKER
}

/// 读取剪贴板中的 `CF_HDROP` 与 `Preferred DropEffect`；非文件剪贴板内容返回 `None`。
pub fn read_file_clipboard() -> Result<Option<FileClipboard>> {
    let _apartment = ole_sta()?;
    // SAFETY: `_apartment` 已在当前线程建立 OLE STA 套间。
    let data = match unsafe { OleGetClipboard() } {
        Ok(data) => data,
        Err(_) => return Ok(None),
    };
    let Some(medium) = get_hdrop(&data)? else {
        return Ok(None);
    };
    // SAFETY: `get_hdrop` 已确保 `medium.0.tymed == TYMED_HGLOBAL`。
    let memory = unsafe { medium.0.u.hGlobal };
    ensure!(
        !memory.is_invalid(),
        mochi_i18n::text("platform.desktop_files.clipboard_empty")
    );
    // SAFETY: `memory` 非空且在 `medium` 守卫存活期间保持有效。
    let byte_len = unsafe { GlobalSize(memory) };
    ensure!(
        (20..=MAX_TOTAL_PATH_UNITS * 2 + 64).contains(&byte_len),
        mochi_i18n::text("platform.desktop_files.clipboard_size_invalid")
    );
    let hdrop = HDROP(memory.0);
    // SAFETY: `hdrop` 指向经过最小头长度校验的 `CF_HDROP` 内存块，查询文件总数。
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) } as usize;
    ensure!(
        count > 0 && count <= MAX_PATHS,
        mochi_i18n::text("platform.desktop_files.clipboard_item_count_invalid")
    );
    let mut paths = Vec::with_capacity(count);
    let mut total_units = 0usize;
    for index in 0..count {
        // SAFETY: `index < count`，传入 `None` 仅查询第 `index` 条路径的 UTF-16 字符数（不含 NUL）。
        let length = unsafe { DragQueryFileW(hdrop, index as u32, None) } as usize;
        ensure!(
            length > 0 && length < MAX_PATH_UNITS,
            mochi_i18n::text("platform.desktop_files.clipboard_path_length_invalid")
        );
        total_units = total_units.saturating_add(length + 1);
        ensure!(
            total_units <= MAX_TOTAL_PATH_UNITS,
            mochi_i18n::text("platform.desktop_files.clipboard_paths_over_limit")
        );
        let mut wide = vec![0u16; length + 1];
        // SAFETY: `wide` 具有 `length + 1` 个 `u16` 容量，足够容纳路径与结尾 NUL。
        let written = unsafe { DragQueryFileW(hdrop, index as u32, Some(&mut wide)) } as usize;
        ensure!(
            written == length,
            mochi_i18n::text("platform.desktop_files.clipboard_path_read_incomplete")
        );
        paths.push(PathBuf::from(OsString::from_wide(&wide[..written])));
    }
    let effect = read_preferred_effect(&data);
    let owned_by_mochi = has_mochi_clipboard_marker(&data);
    Ok(Some(FileClipboard {
        paths,
        effect,
        owned_by_mochi,
    }))
}

/// 仅当剪贴板仍保持由本进程发起的同一次剪切载荷时将其清空。
/// 调用方应仅在所有剪切项均已安全发布后调用。
pub fn clear_file_clipboard_if_matches(expected: &FileClipboard) -> Result<bool> {
    if expected.effect != ClipboardEffect::Move || !expected.owned_by_mochi {
        return Ok(false);
    }
    let Some(current) = read_file_clipboard()? else {
        return Ok(false);
    };
    if &current != expected {
        return Ok(false);
    }
    let _apartment = ole_sta()?;
    // SAFETY: 在已初始化的 OLE STA 线程传入 `None` 清空当前 OLE 剪贴板对象。
    unsafe { OleSetClipboard(None::<&IDataObject>) }.context(mochi_i18n::text(
        "platform.desktop_files.clear_file_clipboard_failed",
    ))?;
    Ok(true)
}

#[implement(IDropSource)]
struct FileDropSource;

impl IDropSource_Impl for FileDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        escape_pressed: windows::core::BOOL,
        key_state: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if escape_pressed.as_bool() {
            DRAGDROP_S_CANCEL
        } else if key_state.0 & 0x0001 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// 发起文件系统路径的 OLE 拖拽；必须在 UI STA 线程调用，最终效果由 Shell 放置目标决定。
pub fn start_drag(_owner: HWND, paths: &[PathBuf]) -> Result<DragOutcome> {
    let _apartment = ole_sta()?;
    let data = shell_data_object(paths)?;
    set_preferred_effect(&data, ClipboardEffect::Copy)?;
    set_mochi_clipboard_marker(&data)?;
    let source: IDropSource = FileDropSource.into();
    let mut effect = DROPEFFECT(0);
    // SAFETY: 在 UI STA 线程传入有效 COM `IDataObject`、`IDropSource` 与栈上输出槽 `effect`。
    let hr = unsafe {
        DoDragDrop(
            &data,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        )
    };
    if hr == DRAGDROP_S_CANCEL {
        return Ok(DragOutcome::Cancelled);
    }
    if hr.is_err() {
        return Err(anyhow!(windows::core::Error::from_hresult(hr))
            .context(mochi_i18n::text("platform.desktop_files.shell_drag_failed")));
    }
    let effect = if effect.0 & DROPEFFECT_MOVE.0 != 0 {
        DragEffect::Move
    } else if effect.0 & DROPEFFECT_COPY.0 != 0 {
        DragEffect::Copy
    } else if effect.0 & DROPEFFECT_LINK.0 != 0 {
        DragEffect::Link
    } else {
        DragEffect::None
    };
    Ok(DragOutcome::Dropped(effect))
}

/// 将单个源条目通过 Shell 复制到核心传输计划分配的独占暂存路径。
/// 调用方须在调用前校验计划，并在发布暂存项前校验复制后的清单；未完成的暂存残余交由暂存根清理流程回收。
pub fn copy_to_staging(owner: HWND, source: &Path, staged_target: &Path) -> Result<()> {
    let source = source.canonicalize().with_context(|| {
        mochi_i18n::message(
            "platform.desktop_files.transfer_source_missing",
            &[("path", source.display().to_string())],
        )
    })?;
    let parent = staged_target
        .parent()
        .ok_or_else(|| {
            anyhow!(mochi_i18n::text(
                "platform.desktop_files.staging_parent_missing"
            ))
        })?
        .canonicalize()
        .with_context(|| {
            mochi_i18n::message(
                "platform.desktop_files.staging_folder_missing",
                &[("path", staged_target.display().to_string())],
            )
        })?;
    let name = staged_target.file_name().ok_or_else(|| {
        anyhow!(mochi_i18n::text(
            "platform.desktop_files.invalid_staging_name"
        ))
    })?;
    let name_wide = mochi_platform::utf16::os_wide_null(name);
    let target = parent.join(name);
    ensure!(
        target != source,
        mochi_i18n::text("platform.desktop_files.same_source_and_target")
    );
    ensure!(
        !target.exists(),
        "{}",
        mochi_i18n::message(
            "platform.desktop_files.staging_target_exists",
            &[("path", target.display().to_string())]
        )
    );

    let _apartment = ole_sta()?;
    let shell_source = normalized_shell_path(&source);
    let shell_parent = normalized_shell_path(&parent);
    // SAFETY: STA 套间已就绪，`HSTRING` 源路径以 NUL 结尾。
    let _source_item: IShellItem =
        unsafe {
            SHCreateItemFromParsingName::<
                _,
                Option<&windows::Win32::System::Com::IBindCtx>,
                IShellItem,
            >(
                &windows::core::HSTRING::from(shell_source.to_string_lossy().as_ref()),
                None,
            )
        }
        .with_context(|| {
            mochi_i18n::message(
                "platform.desktop_files.open_transfer_source_failed",
                &[("path", source.display().to_string())],
            )
        })?;
    // SAFETY: STA 套间已就绪，`HSTRING` 目标父目录路径以 NUL 结尾。
    let destination: IShellItem =
        unsafe {
            SHCreateItemFromParsingName::<
                _,
                Option<&windows::Win32::System::Com::IBindCtx>,
                IShellItem,
            >(
                &windows::core::HSTRING::from(shell_parent.to_string_lossy().as_ref()),
                None,
            )
        }
        .with_context(|| {
            mochi_i18n::message(
                "platform.desktop_files.open_staging_folder_failed",
                &[("path", parent.display().to_string())],
            )
        })?;
    // SAFETY: 在当前 STA 套间实例化进程内 `FileOperation` COM 组件。
    let operation: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }.context(
            mochi_i18n::text("platform.desktop_files.create_file_operation_failed"),
        )?;
    // SAFETY: `name_wide` 以 NUL 结尾且存活至 `PerformOperations` 同步返回之后。
    unsafe {
        operation.SetOwnerWindow(owner)?;
        operation.SetOperationFlags(FOFX_EARLYFAILURE)?;
        operation.CopyItem(
            &_source_item,
            &destination,
            PCWSTR(name_wide.as_ptr()),
            None::<&IFileOperationProgressSink>,
        )?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(anyhow!(windows::core::Error::new(
                E_ABORT,
                "Shell 复制已取消"
            )));
        }
    }
    ensure!(
        target.exists(),
        "{}",
        mochi_i18n::message(
            "platform.desktop_files.staging_item_missing",
            &[("path", target.display().to_string())]
        )
    );
    let source_is_dir = std::fs::metadata(&source)?.is_dir();
    let target_is_dir = std::fs::metadata(&target)?.is_dir();
    ensure!(
        source_is_dir == target_is_dir,
        mochi_i18n::text("platform.desktop_files.staging_type_mismatch")
    );
    Ok(())
}

/// 通过受保护的 `IFileOperation` 将路径移入回收站，不会降级为永久删除。
pub fn move_to_trash(owner: HWND, path: &Path) -> Result<()> {
    ensure!(
        path.exists(),
        "{}",
        mochi_i18n::message(
            "platform.desktop_files.recycle_item_missing",
            &[("path", path.display().to_string())]
        )
    );
    crate::platform::move_to_trash(owner, path).context(mochi_i18n::text(
        "platform.desktop_files.move_to_recycle_bin_failed",
    ))
}

/// 逐项执行已校验的文件夹传输计划：复制与移动均先暂存并校验完整目录树再原子发布；
/// 移动操作仅在重新校验源清单一致后才将原文件移入回收站。
pub fn execute_transfer(
    owner: HWND,
    config: &mochi_core::desktop_cards::folder::FolderConfig,
    plan: &mochi_core::desktop_cards::folder_operations::TransferPlan,
) -> Vec<mochi_core::desktop_cards::folder_operations::OperationResult> {
    use mochi_core::desktop_cards::folder_operations as files;

    let mut results = plan.failures.clone();
    if let Err(error) = files::prepare_transfer_staging(config, plan) {
        results.extend(plan.items.iter().map(|item| files::OperationResult {
            source: item.source.clone(),
            target: Some(item.target.clone()),
            succeeded: false,
            error: Some(mochi_i18n::message(
                "platform.desktop_files.prepare_staging_failed",
                &[("error", format!("{error:#}"))],
            )),
        }));
        return results;
    }

    for (index, item) in plan.items.iter().enumerate() {
        let attempt = (|| -> Result<()> {
            files::validate_transfer_item(config, plan, index)?;
            copy_to_staging(owner, &item.source, &item.staged_target)?;
            let published = files::publish_staged_item(config, plan, index)?;
            if plan.kind == files::TransferKind::Move {
                files::validate_source_manifest(config, plan, index).context(mochi_i18n::text(
                    "platform.desktop_files.source_changed_original_kept",
                ))?;
                move_to_trash(owner, &item.source).context(mochi_i18n::text(
                    "platform.desktop_files.published_recycle_failed",
                ))?;
                ensure!(
                    !item.source.exists(),
                    mochi_i18n::text("platform.desktop_files.published_original_still_exists")
                );
            }
            debug_assert_eq!(published, item.target);
            Ok(())
        })();
        match attempt {
            Ok(()) => results.push(files::OperationResult {
                source: item.source.clone(),
                target: Some(item.target.clone()),
                succeeded: true,
                error: None,
            }),
            Err(error) => {
                let cancelled = is_shell_cancelled(&error);
                results.push(files::OperationResult {
                    source: item.source.clone(),
                    target: Some(item.target.clone()),
                    succeeded: false,
                    error: Some(format!("{error:#}")),
                });
                if cancelled {
                    results.extend(plan.items.iter().skip(index + 1).map(|pending| {
                        files::OperationResult {
                            source: pending.source.clone(),
                            target: Some(pending.target.clone()),
                            succeeded: false,
                            error: Some(
                                mochi_i18n::text("platform.desktop_files.cancelled_before_item")
                                    .into(),
                            ),
                        }
                    }));
                    break;
                }
            }
        }
    }

    if let Err(error) = files::cleanup_transfer_staging(config, plan) {
        results.push(files::OperationResult {
            source: plan.staging_root.clone(),
            target: Some(plan.staging_root.clone()),
            succeeded: false,
            error: Some(mochi_i18n::message(
                "platform.desktop_files.staging_cleanup_incomplete",
                &[("error", format!("{error:#}"))],
            )),
        });
    }
    results
}

pub fn is_shell_cancelled(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<windows::core::Error>()
            .is_some_and(|error| error.code() == E_ABORT || error.code().0 == 0x8007_04C7u32 as i32)
    })
}

/// 使用基于 PIDL 的资源管理器接口选中本地条目。
pub fn reveal(path: &Path) {
    crate::platform::show_in_explorer(path);
}

/// 可选的 QuickLook 预览集成：仅在第三方进程已运行时调用，不会自动安装或拉起守护进程。
pub fn preview_if_quicklook_running(path: &Path) -> Result<bool> {
    let Some(executable) = running_quicklook_executable()? else {
        return Ok(false);
    };
    let path = path.canonicalize().with_context(|| {
        mochi_i18n::message(
            "platform.desktop_files.preview_target_unavailable",
            &[("path", path.display().to_string())],
        )
    })?;
    std::process::Command::new(executable)
        .arg(path)
        .spawn()
        .context(mochi_i18n::text(
            "platform.desktop_files.quicklook_preview_failed",
        ))?;
    Ok(true)
}

fn running_quicklook_executable() -> Result<Option<PathBuf>> {
    struct Snapshot(HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            // SAFETY: `self.0` 由 `CreateToolhelp32Snapshot` 成功返回，析构时关闭一次。
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    let snapshot = Snapshot(
        // SAFETY: 创建系统当前进程列表只读快照，返回句柄由 `Snapshot` 托管释放。
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.context(mochi_i18n::text(
            "platform.desktop_files.enumerate_quicklook_failed",
        ))?,
    );
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry.dwSize` 已按 `PROCESSENTRY32W` 结构大小初始化，`snapshot.0` 有效。
    if unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_err() {
        return Ok(None);
    }
    loop {
        let end = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        if name.eq_ignore_ascii_case("QuickLook.exe") {
            // SAFETY: 以最小只读权限 `PROCESS_QUERY_LIMITED_INFORMATION` 打开匹配 PID 句柄。
            let process = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                )
            };
            if let Ok(process) = process {
                struct Process(HANDLE);
                impl Drop for Process {
                    fn drop(&mut self) {
                        // SAFETY: `self.0` 由 `OpenProcess` 成功返回，离开作用域时关闭一次。
                        unsafe {
                            let _ = CloseHandle(self.0);
                        }
                    }
                }
                let process = Process(process);
                let mut buffer = vec![0u16; 32_768];
                let mut length = buffer.len() as u32;
                // SAFETY: `buffer` 容量等于 `length`（32768 个 `u16`），成功后 `length` 更新为实际写入字符数。
                if unsafe {
                    QueryFullProcessImageNameW(
                        process.0,
                        PROCESS_NAME_WIN32,
                        windows::core::PWSTR(buffer.as_mut_ptr()),
                        &mut length,
                    )
                }
                .is_ok()
                {
                    buffer.truncate(length as usize);
                    let executable = PathBuf::from(OsString::from_wide(&buffer));
                    if executable.is_file() {
                        return Ok(Some(executable));
                    }
                }
            }
        }
        // SAFETY: `snapshot.0` 有效，`entry.dwSize` 保持不变。
        if unsafe { Process32NextW(snapshot.0, &mut entry) }.is_err() {
            break;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::desktop_cards::{
        folder::FolderConfig,
        folder_operations::{self, TransferKind, TransferLimits},
    };

    struct TemporaryDirectory {
        path: PathBuf,
        _directory: tempfile::TempDir,
    }

    impl TemporaryDirectory {
        fn create() -> Self {
            let path_dir = tempfile::tempdir().unwrap();
            let path = path_dir.path().to_path_buf();
            Self {
                path,
                _directory: path_dir,
            }
        }
    }

    #[test]
    fn path_limits_count_utf16_units_and_preserve_unicode_paths() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let file = root.join("会议记录 😀.txt");
        std::fs::write(&file, "temporary test data").unwrap();
        let paths = checked_paths(std::slice::from_ref(&file)).unwrap();
        assert_eq!(paths[0], file.canonicalize().unwrap());
        assert!(checked_paths(&[]).is_err());
    }

    #[test]
    fn preferred_effect_mapping_uses_shell_copy_and_move_bits() {
        assert_eq!(DROPEFFECT_COPY.0, 1);
        assert_eq!(DROPEFFECT_MOVE.0, 2);
        assert_eq!(DROPEFFECT_LINK.0, 4);
        assert_ne!(DRAGDROP_S_CANCEL, DRAGDROP_S_DROP);
    }

    #[test]
    fn shell_path_normalization_handles_drive_and_unc_without_rewriting_other_namespaces() {
        for (input, expected) in [
            (r"\\?\C:\会议\资料.txt", r"C:\会议\资料.txt"),
            (r"\\?\unc\server\share\资料", r"\\server\share\资料"),
            (
                r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\资料",
                r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\资料",
            ),
            (r"C:\普通路径", r"C:\普通路径"),
            (r"C:/知识库\笔记.md", r"C:\知识库\笔记.md"),
            (r"\\?\d:/a/b", r"d:\a\b"),
            ("https://example.com/a/b", "https://example.com/a/b"),
        ] {
            assert_eq!(
                normalized_shell_path(Path::new(input)),
                OsString::from(expected),
                "input={input}"
            );
        }
    }

    #[test]
    #[ignore = "runs real Shell copy and recycle operations on temporary test files"]
    fn i_file_operation_copy_then_move_smoke_uses_only_temporary_items() {
        let _apartment = mochi_platform::com::ComGuard::sta().expect("initialize the test STA");

        let temporary = TemporaryDirectory::create();
        let destination = temporary.path.join("destination");
        std::fs::create_dir(&destination).unwrap();
        let config = FolderConfig {
            path: destination.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let owner = HWND::default();

        let copy_source = temporary.path.join("copy source 😀.txt");
        let copy_bytes = b"copy smoke payload";
        std::fs::write(&copy_source, copy_bytes).unwrap();
        let copy_plan = folder_operations::plan_transfer(
            &config,
            std::slice::from_ref(&copy_source),
            TransferKind::Copy,
            TransferLimits::default(),
        )
        .unwrap();
        let copied = execute_transfer(owner, &config, &copy_plan);
        assert_eq!(copied.len(), 1, "{copied:?}");
        assert!(copied[0].succeeded, "{copied:?}");
        assert!(copy_source.exists(), "copy must preserve its source");
        assert_eq!(
            std::fs::read(destination.join(copy_source.file_name().unwrap())).unwrap(),
            copy_bytes
        );

        let move_source = temporary.path.join("move source.txt");
        let move_bytes = b"move smoke payload";
        std::fs::write(&move_source, move_bytes).unwrap();
        let move_plan = folder_operations::plan_transfer(
            &config,
            std::slice::from_ref(&move_source),
            TransferKind::Move,
            TransferLimits::default(),
        )
        .unwrap();
        let moved = execute_transfer(owner, &config, &move_plan);
        assert_eq!(moved.len(), 1, "{moved:?}");
        assert!(moved[0].succeeded, "{moved:?}");
        assert!(
            !move_source.exists(),
            "move must recycle the temporary source"
        );
        assert_eq!(
            std::fs::read(destination.join(move_source.file_name().unwrap())).unwrap(),
            move_bytes
        );
    }
}
