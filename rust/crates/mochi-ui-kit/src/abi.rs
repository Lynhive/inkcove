//! 跨动态库（`.dll` / `.dylib`）的稳定 `#[repr(C)]` 自绘插槽二进制接口。
//!
//! 关键安全保证：
//! 1. 所有可变长度字节缓冲均由分配方附带专属 `free_fn` 释放，绝不跨 DLL 混用堆分配器；
//! 2. 文字测宽、多语言文本和配置读写通过 `HostCallbacksV1` 调用宿主实现。
//! 3. 强校验 `NATIVE_SURFACE_ABI_VERSION` 与宿主引擎版本号。

use std::ffi::c_void;

use crate::{
    NativeSurfaceManifest, SurfaceEvent, SurfaceFrameOutput, SurfaceHostAction,
    SurfacePaintRequest, SurfaceTextStyle,
};

pub const NATIVE_SURFACE_ABI_VERSION: u32 = 1;
pub const NATIVE_SURFACE_ENTRY_SYMBOL: &[u8] = b"inkcove_native_surface_v1\0";

/// 只读 UTF-8 切片（仅在当前外部函数调用栈帧内有效）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Utf8Slice {
    pub ptr: *const u8,
    pub len: usize,
}

impl Utf8Slice {
    #[allow(clippy::should_implement_trait)]
    pub const fn from_str(text: &str) -> Self {
        Self {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }

    /// # Safety
    /// 调用方必须确保 `[ptr..ptr + len]` 在生命周期 `'a` 内有效且为合法 UTF-8。
    pub unsafe fn as_str<'a>(self) -> &'a str {
        if self.ptr.is_null() || self.len == 0 {
            return "";
        }
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr, self.len) };
        std::str::from_utf8(bytes).unwrap_or("")
    }
}

/// 字节缓冲区附带分配方提供的释放函数。
#[repr(C)]
pub struct OwnedBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
    pub free_fn: Option<extern "C" fn(*mut u8, usize, usize)>,
}

extern "C" fn free_vec_u8(ptr: *mut u8, len: usize, cap: usize) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !ptr.is_null() && cap > 0 {
            // SAFETY: 该缓冲由同一模块内的 `OwnedBuffer::from_vec` 从 `Vec<u8>` 转换而来。
            unsafe {
                drop(Vec::from_raw_parts(ptr, len, cap));
            }
        }
    }));
}

impl OwnedBuffer {
    pub fn empty() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
            free_fn: None,
        }
    }

    pub fn from_vec(mut bytes: Vec<u8>) -> Self {
        if bytes.capacity() == 0 {
            return Self::empty();
        }
        let ptr = bytes.as_mut_ptr();
        let len = bytes.len();
        let cap = bytes.capacity();
        std::mem::forget(bytes);
        Self {
            ptr,
            len,
            cap,
            free_fn: Some(free_vec_u8),
        }
    }

    pub fn from_string(text: String) -> Self {
        Self::from_vec(text.into_bytes())
    }

    pub fn into_string(mut self) -> String {
        let out = if self.ptr.is_null() || self.len == 0 {
            String::new()
        } else {
            // SAFETY: 只读取有效长度字节并复制到调用方自己的堆上，原缓冲由 Drop 调用其分配方 free_fn。
            let slice = unsafe { std::slice::from_raw_parts(self.ptr, self.len) };
            String::from_utf8_lossy(slice).into_owned()
        };
        self.clear();
        out
    }

    fn clear(&mut self) {
        if let Some(free) = self.free_fn.take() {
            if !self.ptr.is_null() && self.cap > 0 {
                free(self.ptr, self.len, self.cap);
            }
        }
        self.ptr = std::ptr::null_mut();
        self.len = 0;
        self.cap = 0;
    }
}

impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        self.clear();
    }
}

/// 宿主向原生扩展开放的回调表。
///
/// 该结构包含指向宿主回调上下文的裸指针，仅限宿主 UI 主线程在插件存活期间调用，
/// 不实现 `Send` / `Sync`，防止插件将其发送到后台线程造成释放后使用（UAF）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostCallbacksV1 {
    pub ctx: *const c_void,
    pub measure_text: extern "C" fn(ctx: *const c_void, text: Utf8Slice, style_code: u8) -> f32,
    pub translate: extern "C" fn(ctx: *const c_void, key: Utf8Slice) -> OwnedBuffer,
    pub get_setting: extern "C" fn(ctx: *const c_void, key: Utf8Slice) -> OwnedBuffer,
    pub set_setting: extern "C" fn(ctx: *const c_void, key: Utf8Slice, val: Utf8Slice) -> bool,
    pub workspace_root: extern "C" fn(ctx: *const c_void) -> OwnedBuffer,
}

/// 插件侧安全调用的宿主句柄封装（零 `unsafe` 暴露给插件业务代码）。
///
/// 不实现 `Copy` / `Clone` / `Send` / `Sync`，避免插件在回调结束后逃逸或跨线程持有悬垂上下文。
pub struct HostHandle {
    raw: HostCallbacksV1,
}

impl HostHandle {
    pub fn from_raw(raw: HostCallbacksV1) -> Self {
        Self { raw }
    }

    pub fn measure_text(&self, text: &str, style: SurfaceTextStyle) -> f32 {
        (self.raw.measure_text)(self.raw.ctx, Utf8Slice::from_str(text), style.to_code())
    }

    pub fn translate(&self, key: &str) -> String {
        (self.raw.translate)(self.raw.ctx, Utf8Slice::from_str(key)).into_string()
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let val = (self.raw.get_setting)(self.raw.ctx, Utf8Slice::from_str(key)).into_string();
        (!val.is_empty()).then_some(val)
    }

    pub fn set_setting(&self, key: &str, val: &str) -> bool {
        (self.raw.set_setting)(
            self.raw.ctx,
            Utf8Slice::from_str(key),
            Utf8Slice::from_str(val),
        )
    }

    pub fn workspace_root(&self) -> Option<String> {
        let root = (self.raw.workspace_root)(self.raw.ctx).into_string();
        (!root.is_empty()).then_some(root)
    }
}

/// 动态库入口函数返回的 `#[repr(C)]` 虚表。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeSurfacePluginV1 {
    pub abi_version: u32,
    pub engine_version: Utf8Slice,
    pub create: extern "C" fn(host: HostCallbacksV1) -> *mut c_void,
    pub destroy: extern "C" fn(state: *mut c_void),
    pub manifest_json: extern "C" fn(state: *mut c_void) -> OwnedBuffer,
    pub paint_json:
        extern "C" fn(state: *mut c_void, slot_id: Utf8Slice, req_json: Utf8Slice) -> OwnedBuffer,
    pub handle_event_json:
        extern "C" fn(state: *mut c_void, slot_id: Utf8Slice, event_json: Utf8Slice) -> OwnedBuffer,
    pub tick_json: extern "C" fn(state: *mut c_void, now_ms: i64) -> OwnedBuffer,
}

pub type NativeSurfaceEntryFn = unsafe extern "C" fn() -> NativeSurfacePluginV1;

/// 官方/原生自绘插件只需实现的安全 Rust Trait。
pub trait NativeSurfaceExtension: Send + 'static {
    fn create(host: HostHandle) -> Self
    where
        Self: Sized;

    fn manifest(&self) -> NativeSurfaceManifest;

    fn paint(
        &mut self,
        slot_id: &str,
        req: &SurfacePaintRequest,
        host: &HostHandle,
    ) -> SurfaceFrameOutput;

    fn on_event(
        &mut self,
        slot_id: &str,
        event: &SurfaceEvent,
        host: &HostHandle,
    ) -> Vec<SurfaceHostAction>;

    fn on_tick(&mut self, _now_ms: i64, _host: &HostHandle) -> Vec<SurfaceHostAction> {
        Vec::new()
    }
}

/// 包装器：供导出宏在动态库侧安全托管实例状态。
pub struct PluginInstanceBox<T: NativeSurfaceExtension> {
    pub host: HostHandle,
    pub inner: T,
}

pub fn bridge_create<T: NativeSurfaceExtension>(host: HostCallbacksV1) -> *mut c_void {
    let boxed = Box::new(PluginInstanceBox {
        host: HostHandle::from_raw(host),
        inner: T::create(HostHandle::from_raw(host)),
    });
    Box::into_raw(boxed) as *mut c_void
}

/// # Safety
/// `state` 必须由同一动态库的 [`bridge_create`] 创建且仅销毁一次。
pub unsafe fn bridge_destroy<T: NativeSurfaceExtension>(state: *mut c_void) {
    if !state.is_null() {
        unsafe {
            drop(Box::from_raw(state as *mut PluginInstanceBox<T>));
        }
    }
}

/// # Safety
/// `state` 必须指向有效的 [`PluginInstanceBox<T>`]。
pub unsafe fn bridge_manifest<T: NativeSurfaceExtension>(state: *mut c_void) -> OwnedBuffer {
    if state.is_null() {
        return OwnedBuffer::empty();
    }
    let inst = unsafe { &*(state as *const PluginInstanceBox<T>) };
    serde_json::to_vec(&inst.inner.manifest())
        .map(OwnedBuffer::from_vec)
        .unwrap_or_else(|_| OwnedBuffer::empty())
}

/// # Safety
/// `state` 与切片参数在本次调用内必须有效。
pub unsafe fn bridge_paint<T: NativeSurfaceExtension>(
    state: *mut c_void,
    slot_id: Utf8Slice,
    req_json: Utf8Slice,
) -> OwnedBuffer {
    if state.is_null() {
        return OwnedBuffer::empty();
    }
    let inst = unsafe { &mut *(state as *mut PluginInstanceBox<T>) };
    let slot = unsafe { slot_id.as_str() };
    let raw_req = unsafe { req_json.as_str() };
    let Ok(req) = serde_json::from_str::<SurfacePaintRequest>(raw_req) else {
        return OwnedBuffer::empty();
    };
    let out = inst.inner.paint(slot, &req, &inst.host);
    serde_json::to_vec(&out)
        .map(OwnedBuffer::from_vec)
        .unwrap_or_else(|_| OwnedBuffer::empty())
}

/// # Safety
/// `state` 与切片参数在本次调用内必须有效。
pub unsafe fn bridge_event<T: NativeSurfaceExtension>(
    state: *mut c_void,
    slot_id: Utf8Slice,
    event_json: Utf8Slice,
) -> OwnedBuffer {
    if state.is_null() {
        return OwnedBuffer::empty();
    }
    let inst = unsafe { &mut *(state as *mut PluginInstanceBox<T>) };
    let slot = unsafe { slot_id.as_str() };
    let raw_ev = unsafe { event_json.as_str() };
    let Ok(ev) = serde_json::from_str::<SurfaceEvent>(raw_ev) else {
        return OwnedBuffer::empty();
    };
    let actions = inst.inner.on_event(slot, &ev, &inst.host);
    serde_json::to_vec(&actions)
        .map(OwnedBuffer::from_vec)
        .unwrap_or_else(|_| OwnedBuffer::empty())
}

/// # Safety
/// `state` 在本次调用内必须有效。
pub unsafe fn bridge_tick<T: NativeSurfaceExtension>(
    state: *mut c_void,
    now_ms: i64,
) -> OwnedBuffer {
    if state.is_null() {
        return OwnedBuffer::empty();
    }
    let inst = unsafe { &mut *(state as *mut PluginInstanceBox<T>) };
    let actions = inst.inner.on_tick(now_ms, &inst.host);
    serde_json::to_vec(&actions)
        .map(OwnedBuffer::from_vec)
        .unwrap_or_else(|_| OwnedBuffer::empty())
}

/// 在 `cdylib` 插件包中零 `unsafe` 导出原生自绘扩展入口。
#[macro_export]
macro_rules! export_native_surface_plugin {
    ($ty:ty) => {
        #[no_mangle]
        pub extern "C" fn inkcove_native_surface_v1() -> $crate::abi::NativeSurfacePluginV1 {
            extern "C" fn create(host: $crate::abi::HostCallbacksV1) -> *mut ::std::ffi::c_void {
                ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
                    $crate::abi::bridge_create::<$ty>(host)
                }))
                .unwrap_or(::std::ptr::null_mut())
            }
            extern "C" fn destroy(state: *mut ::std::ffi::c_void) {
                let _ = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| unsafe {
                    $crate::abi::bridge_destroy::<$ty>(state)
                }));
            }
            extern "C" fn manifest_json(
                state: *mut ::std::ffi::c_void,
            ) -> $crate::abi::OwnedBuffer {
                ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| unsafe {
                    $crate::abi::bridge_manifest::<$ty>(state)
                }))
                .unwrap_or_else(|_| $crate::abi::OwnedBuffer::empty())
            }
            extern "C" fn paint_json(
                state: *mut ::std::ffi::c_void,
                slot_id: $crate::abi::Utf8Slice,
                req_json: $crate::abi::Utf8Slice,
            ) -> $crate::abi::OwnedBuffer {
                ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| unsafe {
                    $crate::abi::bridge_paint::<$ty>(state, slot_id, req_json)
                }))
                .unwrap_or_else(|_| $crate::abi::OwnedBuffer::empty())
            }
            extern "C" fn handle_event_json(
                state: *mut ::std::ffi::c_void,
                slot_id: $crate::abi::Utf8Slice,
                event_json: $crate::abi::Utf8Slice,
            ) -> $crate::abi::OwnedBuffer {
                ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| unsafe {
                    $crate::abi::bridge_event::<$ty>(state, slot_id, event_json)
                }))
                .unwrap_or_else(|_| $crate::abi::OwnedBuffer::empty())
            }
            extern "C" fn tick_json(
                state: *mut ::std::ffi::c_void,
                now_ms: i64,
            ) -> $crate::abi::OwnedBuffer {
                ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| unsafe {
                    $crate::abi::bridge_tick::<$ty>(state, now_ms)
                }))
                .unwrap_or_else(|_| $crate::abi::OwnedBuffer::empty())
            }

            $crate::abi::NativeSurfacePluginV1 {
                abi_version: $crate::abi::NATIVE_SURFACE_ABI_VERSION,
                engine_version: $crate::abi::Utf8Slice::from_str(env!("CARGO_PKG_VERSION")),
                create,
                destroy,
                manifest_json,
                paint_json,
                handle_event_json,
                tick_json,
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SurfaceCursor, SurfaceDrawCmd, SurfaceModifiers, SurfacePalette, SurfacePointerButton,
        SurfaceRect, SurfaceSlotKind, SurfaceSlotSpec,
    };

    struct DemoCanvasPlugin {
        clicks: usize,
    }

    impl NativeSurfaceExtension for DemoCanvasPlugin {
        fn create(_host: HostHandle) -> Self {
            Self { clicks: 0 }
        }

        fn manifest(&self) -> NativeSurfaceManifest {
            NativeSurfaceManifest {
                id: "demo-canvas".into(),
                name: "Demo Custom Canvas".into(),
                version: "1.5.0".into(),
                slots: vec![SurfaceSlotSpec {
                    slot_id: "main".into(),
                    kind: SurfaceSlotKind::NavigationPage,
                    title: "自绘画布".into(),
                    icon: "Waypoints".into(),
                }],
            }
        }

        fn paint(
            &mut self,
            _slot_id: &str,
            req: &SurfacePaintRequest,
            host: &HostHandle,
        ) -> SurfaceFrameOutput {
            let mut out = SurfaceFrameOutput::default();
            out.draw
                .rounded_rect(req.viewport, 8.0, req.palette.surface);
            out.draw.cubic_bezier(
                (10.0, 20.0),
                (40.0, 20.0),
                (40.0, 80.0),
                (90.0, 80.0),
                req.palette.accent,
                2.0,
            );
            let label = format!("clicks={}", self.clicks);
            let width = host.measure_text(&label, SurfaceTextStyle::Body);
            out.draw.text(
                SurfaceRect::from_size(16.0, 16.0, width.max(40.0), 24.0),
                label,
                SurfaceTextStyle::Body,
                req.palette.foreground,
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
            if matches!(event, SurfaceEvent::PointerDown { .. }) {
                self.clicks += 1;
                return vec![SurfaceHostAction::RequestRedraw];
            }
            Vec::new()
        }
    }

    extern "C" fn dummy_measure(_ctx: *const c_void, text: Utf8Slice, _style: u8) -> f32 {
        (unsafe { text.as_str() }.len() as f32) * 8.0
    }
    extern "C" fn dummy_translate(_ctx: *const c_void, key: Utf8Slice) -> OwnedBuffer {
        OwnedBuffer::from_string(unsafe { key.as_str() }.to_owned())
    }
    extern "C" fn dummy_get(_ctx: *const c_void, _key: Utf8Slice) -> OwnedBuffer {
        OwnedBuffer::empty()
    }
    extern "C" fn dummy_set(_ctx: *const c_void, _key: Utf8Slice, _val: Utf8Slice) -> bool {
        true
    }
    extern "C" fn dummy_root(_ctx: *const c_void) -> OwnedBuffer {
        OwnedBuffer::from_string("D:/workspace".into())
    }

    #[test]
    fn c_abi_bridge_roundtrips_custom_draw_commands_and_events_safely() {
        let callbacks = HostCallbacksV1 {
            ctx: std::ptr::null(),
            measure_text: dummy_measure,
            translate: dummy_translate,
            get_setting: dummy_get,
            set_setting: dummy_set,
            workspace_root: dummy_root,
        };
        let state = bridge_create::<DemoCanvasPlugin>(callbacks);
        let manifest_raw = unsafe { bridge_manifest::<DemoCanvasPlugin>(state) }.into_string();
        let manifest: NativeSurfaceManifest = serde_json::from_str(&manifest_raw).unwrap();
        assert_eq!(manifest.id, "demo-canvas");
        assert_eq!(manifest.slots.len(), 1);

        let ev_raw = serde_json::to_string(&SurfaceEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: SurfacePointerButton::Left,
            modifiers: SurfaceModifiers::default(),
        })
        .unwrap();
        let actions_raw = unsafe {
            bridge_event::<DemoCanvasPlugin>(
                state,
                Utf8Slice::from_str("main"),
                Utf8Slice::from_str(&ev_raw),
            )
        }
        .into_string();
        let actions: Vec<SurfaceHostAction> = serde_json::from_str(&actions_raw).unwrap();
        assert_eq!(actions, vec![SurfaceHostAction::RequestRedraw]);

        let req_raw = serde_json::to_string(&SurfacePaintRequest {
            viewport: SurfaceRect::new(0.0, 0.0, 400.0, 300.0),
            palette: SurfacePalette::default(),
            focused: true,
            now_ms: 1000,
        })
        .unwrap();
        let frame_raw = unsafe {
            bridge_paint::<DemoCanvasPlugin>(
                state,
                Utf8Slice::from_str("main"),
                Utf8Slice::from_str(&req_raw),
            )
        }
        .into_string();
        let frame: SurfaceFrameOutput = serde_json::from_str(&frame_raw).unwrap();
        assert_eq!(frame.cursor, SurfaceCursor::Hand);
        assert!(frame
            .draw
            .commands
            .iter()
            .any(|cmd| matches!(cmd, SurfaceDrawCmd::CubicBezier { .. })));
        assert!(frame
            .draw
            .commands
            .iter()
            .any(|cmd| matches!(cmd, SurfaceDrawCmd::Text { text, .. } if text == "clicks=1")));

        unsafe { bridge_destroy::<DemoCanvasPlugin>(state) };
    }
}
