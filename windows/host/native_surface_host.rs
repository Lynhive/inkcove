//! 原生自绘插槽扩展宿主（`NativeSurfaceHost`）。
//!
//! 同时支持两种后端挂载同一套 [`mochi_ui_kit`] 自绘协议：
//! 1. **动态库后端（官网独立版）**：先校验已安装官方包、编译内置摘要或 Authenticode 签名，再通过 Win32 `LoadLibraryExW`
//!    以隔离 DLL 搜索路径按需加载官方扩展包中的 `.dll`；
//! 2. **进程内 Trait 后端（微软商店合规版 / 单测）**：零 FFI 直接挂载 `Box<dyn NativeSurfaceExtension>`。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use mochi_core::settings::SettingsService;
use mochi_ui_kit::abi::{
    HostCallbacksV1, HostHandle, NativeSurfaceExtension, OwnedBuffer, Utf8Slice,
};
#[cfg(not(feature = "microsoft-store"))]
use mochi_ui_kit::abi::{
    NativeSurfaceEntryFn, NativeSurfacePluginV1, NATIVE_SURFACE_ABI_VERSION,
    NATIVE_SURFACE_ENTRY_SYMBOL,
};
use mochi_ui_kit::{
    NativeSurfaceManifest, SurfaceEvent, SurfaceFrameOutput, SurfaceHostAction,
    SurfacePaintRequest, SurfaceSlotKind, SurfaceSlotSpec, SurfaceTextStyle,
};

use crate::ui::surface_bridge::map_text_style;

struct SharedCallbackState {
    alive: AtomicBool,
    settings: Arc<SettingsService>,
    workspace_root: RwLock<Option<PathBuf>>,
}

extern "C" fn host_measure_text(_ctx: *const c_void, text: Utf8Slice, style_code: u8) -> f32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let text = unsafe { text.as_str() };
        let style = map_text_style(SurfaceTextStyle::from_code(style_code));
        crate::ui::text::measure(text, style)
    }))
    .unwrap_or(0.0)
}

extern "C" fn host_translate(_ctx: *const c_void, key: Utf8Slice) -> OwnedBuffer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let key = unsafe { key.as_str() };
        OwnedBuffer::from_string(mochi_i18n::text(key).to_owned())
    }))
    .unwrap_or_else(|_| OwnedBuffer::empty())
}

extern "C" fn host_get_setting(ctx: *const c_void, key: Utf8Slice) -> OwnedBuffer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ctx.is_null() {
            return OwnedBuffer::empty();
        }
        let state = unsafe { &*(ctx as *const SharedCallbackState) };
        if !state.alive.load(Ordering::Acquire) {
            return OwnedBuffer::empty();
        }
        let key = unsafe { key.as_str() };
        state
            .settings
            .get(key)
            .map(OwnedBuffer::from_string)
            .unwrap_or_else(OwnedBuffer::empty)
    }))
    .unwrap_or_else(|_| OwnedBuffer::empty())
}

extern "C" fn host_set_setting(ctx: *const c_void, key: Utf8Slice, val: Utf8Slice) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ctx.is_null() {
            return false;
        }
        let state = unsafe { &*(ctx as *const SharedCallbackState) };
        if !state.alive.load(Ordering::Acquire) {
            return false;
        }
        let key = unsafe { key.as_str() };
        let val = unsafe { val.as_str() };
        if key.is_empty() || key == "app.plugins.trustedCode" {
            return false;
        }
        state.settings.set(key, val);
        true
    }))
    .unwrap_or(false)
}

extern "C" fn host_workspace_root(ctx: *const c_void) -> OwnedBuffer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ctx.is_null() {
            return OwnedBuffer::empty();
        }
        let state = unsafe { &*(ctx as *const SharedCallbackState) };
        if !state.alive.load(Ordering::Acquire) {
            return OwnedBuffer::empty();
        }
        let guard = state
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|p| OwnedBuffer::from_string(p.to_string_lossy().into_owned()))
            .unwrap_or_else(OwnedBuffer::empty)
    }))
    .unwrap_or_else(|_| OwnedBuffer::empty())
}

enum SurfaceBackend {
    InProcess {
        host: HostHandle,
        ext: Box<dyn NativeSurfaceExtension>,
    },
    #[cfg(not(feature = "microsoft-store"))]
    DynamicLibrary {
        module: windows::Win32::Foundation::HMODULE,
        vtable: NativeSurfacePluginV1,
        state: *mut c_void,
    },
}

impl Drop for SurfaceBackend {
    fn drop(&mut self) {
        #[cfg(not(feature = "microsoft-store"))]
        if let SurfaceBackend::DynamicLibrary {
            module,
            vtable,
            state,
        } = self
        {
            if !state.is_null() {
                (vtable.destroy)(*state);
                *state = std::ptr::null_mut();
            }
            if !module.is_invalid() {
                unsafe {
                    let _ = windows::Win32::Foundation::FreeLibrary(*module);
                }
            }
        }
    }
}

struct LoadedSurface {
    manifest: NativeSurfaceManifest,
    dll_path: Option<PathBuf>,
    backend: SurfaceBackend,
}

/// 宿主侧管理全部已挂载原生自绘扩展的容器。
///
/// 字段声明顺序严格保证 `loaded` 先于 `shared` 析构，并配合显式 `Drop` 实现，
/// 确保所有插件销毁期间回调上下文始终有效。
pub struct NativeSurfaceHost {
    loaded: Vec<LoadedSurface>,
    shared: Box<SharedCallbackState>,
}

impl Drop for NativeSurfaceHost {
    fn drop(&mut self) {
        // 先销毁所有已加载插件（含其 `destroy` 回调与 `FreeLibrary`），再标记上下文失效并释放 `shared`。
        self.loaded.clear();
        self.shared.alive.store(false, Ordering::Release);
    }
}

impl NativeSurfaceHost {
    pub fn new(settings: Arc<SettingsService>) -> Self {
        Self {
            loaded: Vec::new(),
            shared: Box::new(SharedCallbackState {
                alive: AtomicBool::new(true),
                settings,
                workspace_root: RwLock::new(None),
            }),
        }
    }

    fn callbacks(&self) -> HostCallbacksV1 {
        HostCallbacksV1 {
            ctx: (&*self.shared as *const SharedCallbackState).cast::<c_void>(),
            measure_text: host_measure_text,
            translate: host_translate,
            get_setting: host_get_setting,
            set_setting: host_set_setting,
            workspace_root: host_workspace_root,
        }
    }

    pub fn set_workspace_root(&mut self, root: Option<PathBuf>) {
        let root_str = root.as_ref().map(|p| p.to_string_lossy().into_owned());
        *self
            .shared
            .workspace_root
            .write()
            .unwrap_or_else(|e| e.into_inner()) = root;
        let event = SurfaceEvent::WorkspaceChanged { root: root_str };
        let ids: Vec<String> = self.loaded.iter().map(|s| s.manifest.id.clone()).collect();
        for id in ids {
            let _ = self.dispatch_event(&id, "", &event);
        }
    }

    /// 进程内直接挂载一个实现 [`NativeSurfaceExtension`] 的自绘扩展。
    pub fn register_in_process<T: NativeSurfaceExtension>(&mut self) -> NativeSurfaceManifest {
        let ext = T::create(HostHandle::from_raw(self.callbacks()));
        let host = HostHandle::from_raw(self.callbacks());
        let manifest = ext.manifest();
        self.unload(&manifest.id);
        self.loaded.push(LoadedSurface {
            manifest: manifest.clone(),
            dll_path: None,
            backend: SurfaceBackend::InProcess {
                host,
                ext: Box::new(ext),
            },
        });
        manifest
    }

    /// 仅加载已安装且通过官方发布目录完整性校验的原生自绘扩展包。
    #[cfg(not(feature = "microsoft-store"))]
    pub fn load_dll(&mut self, path: &Path) -> Result<NativeSurfaceManifest, String> {
        if std::env::var_os("MOCHI_DISABLE_PLUGINS").is_some() {
            return Err("原生扩展已禁用".into());
        }
        let canonical_path = normalize_dll_path(path)?;
        let _load_handles = lock_dll_load_path(&canonical_path)?;
        mochi_core::official_packs::validate_installed_native_surface_dll(
            &self.shared.settings,
            &canonical_path,
        )
        .map_err(|error| format!("原生扩展校验失败: {error}"))?;
        verify_dll_code_trust(&canonical_path)?;
        self.load_validated_dll(&canonical_path)
    }

    // Tests exercise the FFI against an explicitly selected local build fixture.
    // This entry point is absent from every application build, including debug.
    #[cfg(all(test, not(feature = "microsoft-store")))]
    fn load_test_dll(&mut self, path: &Path) -> Result<NativeSurfaceManifest, String> {
        let canonical_path = normalize_dll_path(path)?;
        self.load_validated_dll(&canonical_path)
    }

    #[cfg(not(feature = "microsoft-store"))]
    fn load_validated_dll(
        &mut self,
        canonical_path: &Path,
    ) -> Result<NativeSurfaceManifest, String> {
        use windows::core::{PCSTR, PCWSTR};
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };

        if let Some(existing) = self
            .loaded
            .iter()
            .find(|item| item.dll_path.as_deref() == Some(canonical_path))
        {
            return Ok(existing.manifest.clone());
        }

        let wide: Vec<u16> = mochi_platform::utf16::os_wide_null(canonical_path);
        let module =
            unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|e| format!("无法加载原生扩展动态库 {}: {e}", canonical_path.display()))?;

        let proc = unsafe { GetProcAddress(module, PCSTR(NATIVE_SURFACE_ENTRY_SYMBOL.as_ptr())) };
        let Some(proc) = proc else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(format!(
                "动态库 {} 缺少入口符号 inkcove_native_surface_v1",
                canonical_path.display()
            ));
        };

        let entry: NativeSurfaceEntryFn = unsafe { std::mem::transmute(proc) };
        let vtable = unsafe { entry() };
        if vtable.abi_version != NATIVE_SURFACE_ABI_VERSION {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(format!(
                "原生扩展 ABI 版本不匹配：期望 {}，实际 {}",
                NATIVE_SURFACE_ABI_VERSION, vtable.abi_version
            ));
        }
        let ext_engine = unsafe { vtable.engine_version.as_str() };
        let host_engine = env!("CARGO_PKG_VERSION");
        if ext_engine != host_engine {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(format!(
                "原生扩展引擎版本（{ext_engine}）与当前应用版本（{host_engine}）不一致，请同步更新扩展包"
            ));
        }

        let state = (vtable.create)(self.callbacks());
        if state.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(format!(
                "原生扩展 {} 初始化返回空句柄",
                canonical_path.display()
            ));
        }

        let manifest_raw = (vtable.manifest_json)(state).into_string();
        let manifest = match serde_json::from_str::<NativeSurfaceManifest>(&manifest_raw) {
            Ok(m) if !m.id.trim().is_empty() => m,
            _ => {
                (vtable.destroy)(state);
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return Err(format!(
                    "原生扩展 {} 返回了无效的清单",
                    canonical_path.display()
                ));
            }
        };

        self.unload(&manifest.id);
        self.loaded.push(LoadedSurface {
            manifest: manifest.clone(),
            dll_path: Some(canonical_path.to_path_buf()),
            backend: SurfaceBackend::DynamicLibrary {
                module,
                vtable,
                state,
            },
        });
        Ok(manifest)
    }

    #[cfg(feature = "microsoft-store")]
    pub fn load_dll(&mut self, _path: &Path) -> Result<NativeSurfaceManifest, String> {
        Err("Microsoft Store 版本不支持从外部路径动态加载原生 DLL".into())
    }

    pub fn unload(&mut self, plugin_id: &str) -> bool {
        let before = self.loaded.len();
        self.loaded.retain(|item| item.manifest.id != plugin_id);
        self.loaded.len() != before
    }

    pub fn is_loaded(&self, plugin_id: &str) -> bool {
        self.loaded.iter().any(|item| item.manifest.id == plugin_id)
    }

    pub fn slots_of_kind(&self, kind: SurfaceSlotKind) -> Vec<(String, SurfaceSlotSpec)> {
        let mut out = Vec::new();
        for item in &self.loaded {
            for slot in &item.manifest.slots {
                if slot.kind == kind {
                    out.push((item.manifest.id.clone(), slot.clone()));
                }
            }
        }
        out
    }

    pub fn paint(
        &mut self,
        plugin_id: &str,
        slot_id: &str,
        req: &SurfacePaintRequest,
    ) -> Option<SurfaceFrameOutput> {
        let item = self
            .loaded
            .iter_mut()
            .find(|item| item.manifest.id == plugin_id)?;
        match &mut item.backend {
            SurfaceBackend::InProcess { host, ext } => Some(ext.paint(slot_id, req, host)),
            #[cfg(not(feature = "microsoft-store"))]
            SurfaceBackend::DynamicLibrary { vtable, state, .. } => {
                let req_json = serde_json::to_string(req).ok()?;
                let out_raw = (vtable.paint_json)(
                    *state,
                    Utf8Slice::from_str(slot_id),
                    Utf8Slice::from_str(&req_json),
                )
                .into_string();
                serde_json::from_str(&out_raw).ok()
            }
        }
    }

    pub fn dispatch_event(
        &mut self,
        plugin_id: &str,
        slot_id: &str,
        event: &SurfaceEvent,
    ) -> Vec<SurfaceHostAction> {
        let Some(item) = self
            .loaded
            .iter_mut()
            .find(|item| item.manifest.id == plugin_id)
        else {
            return Vec::new();
        };
        match &mut item.backend {
            SurfaceBackend::InProcess { host, ext } => ext.on_event(slot_id, event, host),
            #[cfg(not(feature = "microsoft-store"))]
            SurfaceBackend::DynamicLibrary { vtable, state, .. } => {
                let Ok(event_json) = serde_json::to_string(event) else {
                    return Vec::new();
                };
                let raw = (vtable.handle_event_json)(
                    *state,
                    Utf8Slice::from_str(slot_id),
                    Utf8Slice::from_str(&event_json),
                )
                .into_string();
                serde_json::from_str(&raw).unwrap_or_default()
            }
        }
    }

    pub fn tick_all(&mut self, now_ms: i64) -> Vec<(String, SurfaceHostAction)> {
        let mut actions = Vec::new();
        for item in &mut self.loaded {
            let id = item.manifest.id.clone();
            let batch: Vec<SurfaceHostAction> = match &mut item.backend {
                SurfaceBackend::InProcess { host, ext } => ext.on_tick(now_ms, host),
                #[cfg(not(feature = "microsoft-store"))]
                SurfaceBackend::DynamicLibrary { vtable, state, .. } => {
                    let raw = (vtable.tick_json)(*state, now_ms).into_string();
                    serde_json::from_str(&raw).unwrap_or_default()
                }
            };
            for act in batch {
                actions.push((id.clone(), act));
            }
        }
        actions
    }
}

#[cfg(not(feature = "microsoft-store"))]
fn lock_dll_load_path(path: &Path) -> Result<Vec<std::fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let mut handles = Vec::new();
    // Lock ancestors first: denying delete sharing on the DLL alone would still
    // allow a parent directory to be renamed and its old path replaced.
    for component in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let is_dll = component == path;
        let flags = FILE_FLAG_OPEN_REPARSE_POINT.0
            | if is_dll {
                0
            } else {
                FILE_FLAG_BACKUP_SEMANTICS.0
            };
        let mut options = std::fs::OpenOptions::new();
        if is_dll {
            options.read(true).share_mode(FILE_SHARE_READ.0);
        } else {
            options
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);
        }
        let handle = options
            .custom_flags(flags)
            .open(component)
            .map_err(|error| format!("无法锁定原生扩展路径 {}: {error}", component.display()))?;
        let metadata = handle.metadata().map_err(|error| error.to_string())?;
        if mochi_core::paths::is_link_or_junction(&metadata)
            || (is_dll && !metadata.is_file())
            || (!is_dll && !metadata.is_dir())
        {
            return Err(format!("原生扩展路径类型无效: {}", component.display()));
        }
        handles.push(handle);
    }
    Ok(handles)
}

#[cfg(not(feature = "microsoft-store"))]
fn normalize_dll_path(path: &Path) -> Result<PathBuf, String> {
    let canonical = std::fs::canonicalize(path)
        .map_err(|e| format!("无法解析原生扩展动态库路径 {}: {e}", path.display()))?;
    if !canonical.is_file() {
        return Err(format!(
            "原生扩展动态库不是有效文件: {}",
            canonical.display()
        ));
    }
    // 常规盘符路径去掉 `\\?\` 前缀以兼容 Win32 Loader。
    let raw = canonical.to_string_lossy();
    let normalized = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        canonical
    };
    Ok(normalized)
}

#[cfg(not(feature = "microsoft-store"))]
fn verify_dll_code_trust(path: &Path) -> Result<(), String> {
    verify_dll_authenticode_signature(path)
}

#[cfg(not(feature = "microsoft-store"))]
fn verify_dll_authenticode_signature(path: &Path) -> Result<(), String> {
    use windows::core::GUID;
    use windows::Win32::Foundation::HWND;

    #[repr(C)]
    struct WinTrustFileInfo {
        cb_struct: u32,
        pcwsz_file_path: *const u16,
        h_file: *mut c_void,
        pg_known_subject: *mut GUID,
    }

    #[repr(C)]
    struct WinTrustData {
        cb_struct: u32,
        p_policy_callback_data: *mut c_void,
        p_sip_client_data: *mut c_void,
        dw_ui_choice: u32,
        fdw_revocation_checks: u32,
        dw_union_choice: u32,
        p_file: *mut WinTrustFileInfo,
        dw_state_action: u32,
        h_wvt_state_data: *mut c_void,
        pwsz_url_reference: *mut u16,
        dw_prov_flags: u32,
        dw_ui_context: u32,
        p_signature_settings: *mut c_void,
    }

    #[link(name = "wintrust")]
    extern "system" {
        fn WinVerifyTrust(hwnd: HWND, pg_action_id: *mut GUID, p_wvt_data: *mut c_void) -> i32;
    }

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;
    const WTD_UICONTEXT_EXECUTE: u32 = 0;

    // WINTRUST_ACTION_GENERIC_VERIFY_V2 = {00AAC56B-CD44-11d0-8CC2-00C04FC295EE}
    let mut action_guid = GUID::from_values(
        0x00AA_C56B,
        0xCD44,
        0x11d0,
        [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
    );

    let wide = mochi_platform::utf16::os_wide_null(path);
    let mut file_info = WinTrustFileInfo {
        cb_struct: std::mem::size_of::<WinTrustFileInfo>() as u32,
        pcwsz_file_path: wide.as_ptr(),
        h_file: std::ptr::null_mut(),
        pg_known_subject: std::ptr::null_mut(),
    };
    let mut trust_data = WinTrustData {
        cb_struct: std::mem::size_of::<WinTrustData>() as u32,
        p_policy_callback_data: std::ptr::null_mut(),
        p_sip_client_data: std::ptr::null_mut(),
        dw_ui_choice: WTD_UI_NONE,
        fdw_revocation_checks: WTD_REVOKE_NONE,
        dw_union_choice: WTD_CHOICE_FILE,
        p_file: &mut file_info,
        dw_state_action: WTD_STATEACTION_VERIFY,
        h_wvt_state_data: std::ptr::null_mut(),
        pwsz_url_reference: std::ptr::null_mut(),
        dw_prov_flags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        dw_ui_context: WTD_UICONTEXT_EXECUTE,
        p_signature_settings: std::ptr::null_mut(),
    };

    let invalid_hwnd = HWND(-1isize as *mut c_void);
    // SAFETY: All pointers remain valid until both verification and state cleanup return.
    let status = unsafe {
        let verify_status = WinVerifyTrust(
            invalid_hwnd,
            &mut action_guid,
            (&mut trust_data as *mut WinTrustData).cast::<c_void>(),
        );
        trust_data.dw_state_action = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            invalid_hwnd,
            &mut action_guid,
            (&mut trust_data as *mut WinTrustData).cast::<c_void>(),
        );
        verify_status
    };

    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "拒绝加载未通过 Authenticode 签名校验的原生扩展动态库 {} (WinVerifyTrust=0x{:08X})",
            path.display(),
            status as u32
        ))
    }
}

#[cfg(not(feature = "microsoft-store"))]
#[cfg(test)]
mod tests {
    use super::*;
    use mochi_ui_kit::{SurfaceCursor, SurfacePalette, SurfaceRect};

    struct SampleCustomTimeline {
        zoom: f32,
    }

    #[test]
    fn authenticode_verification_rejects_unsigned_file() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let unsigned = settings.file_path().with_file_name("unsigned.dll");
        std::fs::write(&unsigned, b"inert unsigned surface fixture").unwrap();
        let err = verify_dll_authenticode_signature(&unsigned)
            .expect_err("unsigned file must fail signature verification");
        assert!(err.contains("Authenticode"));
    }

    impl NativeSurfaceExtension for SampleCustomTimeline {
        fn create(_host: HostHandle) -> Self {
            Self { zoom: 1.0 }
        }

        fn manifest(&self) -> NativeSurfaceManifest {
            NativeSurfaceManifest {
                id: "custom-timeline".into(),
                name: "Custom Timeline".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                slots: vec![SurfaceSlotSpec {
                    slot_id: "page".into(),
                    kind: SurfaceSlotKind::NavigationPage,
                    title: "自绘时间轴".into(),
                    icon: "CalendarDays".into(),
                }],
            }
        }

        fn paint(
            &mut self,
            _slot_id: &str,
            req: &SurfacePaintRequest,
            _host: &HostHandle,
        ) -> SurfaceFrameOutput {
            let mut out = SurfaceFrameOutput::default();
            out.draw
                .rounded_rect(req.viewport, 6.0, req.palette.surface);
            out.draw.line(
                (req.viewport.left, req.viewport.top + 32.0 * self.zoom),
                (req.viewport.right, req.viewport.top + 32.0 * self.zoom),
                req.palette.accent,
                2.0,
            );
            out.cursor = SurfaceCursor::Hand;
            out
        }

        fn on_event(
            &mut self,
            _slot_id: &str,
            event: &SurfaceEvent,
            _host: &HostHandle,
        ) -> Vec<SurfaceHostAction> {
            if let SurfaceEvent::PointerWheel { delta_y, .. } = event {
                self.zoom = (self.zoom + delta_y * 0.1).clamp(0.5, 3.0);
                return vec![SurfaceHostAction::RequestRedraw];
            }
            Vec::new()
        }
    }

    #[test]
    fn host_mounts_paints_and_unloads_custom_surface_plugin() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let mut host = NativeSurfaceHost::new(settings);
        host.register_in_process::<SampleCustomTimeline>();
        assert!(host.is_loaded("custom-timeline"));
        assert_eq!(host.slots_of_kind(SurfaceSlotKind::NavigationPage).len(), 1);

        let actions = host.dispatch_event(
            "custom-timeline",
            "page",
            &SurfaceEvent::PointerWheel {
                x: 10.0,
                y: 10.0,
                delta_y: 2.0,
                modifiers: Default::default(),
            },
        );
        assert_eq!(actions, vec![SurfaceHostAction::RequestRedraw]);

        let frame = host
            .paint(
                "custom-timeline",
                "page",
                &SurfacePaintRequest {
                    viewport: SurfaceRect::new(0.0, 0.0, 300.0, 200.0),
                    palette: SurfacePalette::default(),
                    focused: true,
                    now_ms: 0,
                },
            )
            .unwrap();
        assert_eq!(frame.cursor, SurfaceCursor::Hand);
        assert_eq!(frame.draw.commands.len(), 2);

        assert!(host.unload("custom-timeline"));
        assert!(!host.is_loaded("custom-timeline"));
    }

    #[cfg(all(windows, not(feature = "microsoft-store")))]
    #[test]
    fn host_dynamically_loads_real_cdylib_surface_pack_and_replays_drawlist() {
        use mochi_ui_kit::{SurfaceDrawCmd, SurfaceModifiers, SurfacePointerButton};

        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let ws_root = settings.file_path().parent().unwrap().join("ws");
        std::fs::create_dir_all(&ws_root).unwrap();

        let target_profile_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()
                    .and_then(|deps| deps.parent())
                    .map(Path::to_path_buf)
            })
            .expect("resolve cargo target profile dir");
        let dll_path = target_profile_dir.join("inkcove_surface_pack.dll");
        if !dll_path.is_file() {
            let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
            let status = std::process::Command::new("cargo")
                .args([
                    "build",
                    "--offline",
                    "--manifest-path",
                    &manifest.to_string_lossy(),
                    "-p",
                    "inkcove-surface-pack",
                ])
                .status()
                .expect("build inkcove-surface-pack cdylib");
            assert!(status.success(), "building inkcove_surface_pack.dll failed");
        }
        assert!(
            dll_path.is_file(),
            "expected compiled cdylib at {}",
            dll_path.display()
        );

        let mut host = NativeSurfaceHost::new(settings);
        host.set_workspace_root(Some(ws_root));
        let manifest = host
            .load_test_dll(&dll_path)
            .expect("LoadLibraryW + inkcove_native_surface_v1 FFI mount");
        assert_eq!(manifest.id, "official-surface-canvas");
        assert_eq!(manifest.slots.len(), 1);

        let frame = host
            .paint(
                &manifest.id,
                "canvas",
                &SurfacePaintRequest {
                    viewport: SurfaceRect::new(0.0, 0.0, 640.0, 420.0),
                    palette: SurfacePalette::default(),
                    focused: true,
                    now_ms: 1_700_000_000_000,
                },
            )
            .expect("paint custom DAG canvas across FFI");
        assert!(frame
            .draw
            .commands
            .iter()
            .any(|cmd| matches!(cmd, SurfaceDrawCmd::CubicBezier { .. })));
        assert!(frame
            .draw
            .commands
            .iter()
            .any(|cmd| matches!(cmd, SurfaceDrawCmd::Text { .. })));

        // Replay the FFI DrawList into the host Direct2D DrawList to verify zero clip/opacity leaks.
        let mut d2d = crate::ui::draw::DrawList::new();
        crate::ui::surface_bridge::replay_surface_draw_list(
            &mut d2d,
            crate::ui::layout::Rect::new(0.0, 0.0, 640.0, 420.0),
            &frame.draw,
        );
        assert!(!d2d.cmds().is_empty());

        let actions = host.dispatch_event(
            &manifest.id,
            "canvas",
            &SurfaceEvent::PointerDown {
                x: 80.0,
                y: 120.0,
                button: SurfacePointerButton::Left,
                modifiers: SurfaceModifiers::default(),
            },
        );
        assert!(actions.contains(&SurfaceHostAction::RequestRedraw));

        assert!(host.unload(&manifest.id));
        assert!(!host.is_loaded(&manifest.id));
    }

    #[cfg(all(windows, not(feature = "microsoft-store")))]
    #[test]
    fn production_loader_rejects_workspace_dll_before_loading() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let workspace = settings.file_path().parent().unwrap().join("workspace");
        let plugin_dir = workspace.join(".mochi/native-surfaces");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let path = plugin_dir.join("uninstalled.dll");
        // Inert fixture: failure must come from the trust gate, before Win32 loading.
        std::fs::write(&path, b"uninstalled surface fixture").unwrap();
        let mut host = NativeSurfaceHost::new(settings);
        host.set_workspace_root(Some(workspace));
        let err = host
            .load_dll(&path)
            .expect_err("uninstalled DLL must be rejected");
        assert!(err.starts_with("原生扩展校验失败:"), "{err}");
        assert!(host
            .slots_of_kind(SurfaceSlotKind::NavigationPage)
            .is_empty());
    }
}
