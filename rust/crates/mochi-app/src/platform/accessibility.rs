//! Windows UI Automation（UIA）无障碍桥接层。
//!
//! 墨池采用自绘 Direct2D 界面，若不实现 `WM_GETOBJECT` 与 UIA 提供程序，
//! Windows 讲述人、NVDA、语音访问与放大镜都无法读取界面语义与焦点状态。
//! 本模块为窗口和主要界面区域提供 UIA 节点。仅在已有根提供程序或存在监听客户端时构建快照并发送事件。

#![allow(non_upper_case_globals)]

use std::sync::{Arc, Mutex};
use windows::core::{implement, Error, IUnknown, Interface, Result, BOOL, BSTR, PCWSTR};
use windows::Win32::Foundation::{E_NOTIMPL, E_OUTOFMEMORY, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, IValueProvider, IValueProvider_Impl,
    NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
    NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling,
    ProviderOptions, ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    StructureChangeType_ChildrenInvalidated, UIA_AutomationFocusChangedEventId,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_LiveRegionChangedEventId, UIA_LiveSettingPropertyId,
    UIA_LocalizedControlTypePropertyId, UIA_NamePropertyId, UIA_ValuePatternId,
    UIA_ValueValuePropertyId, UIA_WindowControlTypeId, UiaAppendRuntimeId, UiaClientsAreListening,
    UiaDisconnectProvider, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaRaiseAutomationPropertyChangedEvent, UiaRaiseStructureChangedEvent, UiaRect,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// 主窗口暴露给 UI Automation 的语义区域标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum RegionKind {
    Navigation = 1,
    Sidebar = 2,
    Main = 3,
    Assistant = 4,
    StatusBar = 5,
    Dialog = 6,
}

impl RegionKind {
    pub const fn runtime_id(self) -> i32 {
        self as i32
    }
}

/// 单个语义区域的屏幕坐标与无障碍属性快照。
#[derive(Debug, Clone, PartialEq)]
pub struct RegionSnapshot {
    pub kind: RegionKind,
    pub automation_id: &'static str,
    pub name: String,
    pub localized_control_type: String,
    pub control_type: i32,
    /// 物理屏幕像素坐标 `[left, top, width, height]`。
    pub bounds: [f64; 4],
    pub value: Option<String>,
    pub read_only: bool,
    pub focusable: bool,
    /// `0` = Off，`1` = Polite，`2` = Assertive。
    pub live_setting: i32,
}

/// 主窗口当前的无障碍树快照。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccessibilitySnapshot {
    pub window_name: String,
    /// 物理屏幕像素坐标 `[left, top, width, height]`。
    pub window_bounds: [f64; 4],
    pub focused: Option<RegionKind>,
    pub regions: Vec<RegionSnapshot>,
}

impl AccessibilitySnapshot {
    fn region(&self, kind: RegionKind) -> Option<&RegionSnapshot> {
        self.regions.iter().find(|region| region.kind == kind)
    }

    fn region_index(&self, kind: RegionKind) -> Option<usize> {
        self.regions.iter().position(|region| region.kind == kind)
    }

    fn region_at_point(&self, x: f64, y: f64) -> Option<RegionKind> {
        // 后排区域（如模态对话框）优先级更高，逆序命中测试。
        self.regions
            .iter()
            .rev()
            .find(|region| rect_contains(region.bounds, x, y))
            .map(|region| region.kind)
    }
}

fn rect_contains(bounds: [f64; 4], x: f64, y: f64) -> bool {
    bounds[2] > 0.0
        && bounds[3] > 0.0
        && x >= bounds[0]
        && x <= bounds[0] + bounds[2]
        && y >= bounds[1]
        && y <= bounds[1] + bounds[3]
}

fn to_uia_rect(bounds: [f64; 4]) -> UiaRect {
    UiaRect {
        left: bounds[0],
        top: bounds[1],
        width: bounds[2].max(0.0),
        height: bounds[3].max(0.0),
    }
}

fn provider_options() -> ProviderOptions {
    ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0)
}

fn runtime_id_safearray(region_id: i32) -> Result<*mut SAFEARRAY> {
    let ids = [UiaAppendRuntimeId as i32, region_id];
    // SAFETY: 创建 2 元素 `VT_I4` 一维 SAFEARRAY 并写入栈上整型；若中途失败立即释放，成功时交由调用方释放。
    unsafe {
        let psa = SafeArrayCreateVector(VT_I4, 0, ids.len() as u32);
        if psa.is_null() {
            return Err(Error::from_hresult(E_OUTOFMEMORY));
        }
        for (idx, val) in ids.iter().enumerate() {
            let index = idx as i32;
            if let Err(err) = SafeArrayPutElement(psa, &index, (val as *const i32).cast()) {
                let _ = SafeArrayDestroy(psa);
                return Err(err);
            }
        }
        Ok(psa)
    }
}

fn window_rect_screen(hwnd_raw: isize, fallback: [f64; 4]) -> UiaRect {
    if hwnd_raw != 0 {
        let mut rect = RECT::default();
        // SAFETY: `hwnd_raw` 指向当前存活的主窗口句柄，`rect` 为栈上有效内存。
        if unsafe { GetWindowRect(HWND(hwnd_raw as *mut _), &mut rect) }.is_ok() {
            return UiaRect {
                left: rect.left as f64,
                top: rect.top as f64,
                width: (rect.right - rect.left).max(0) as f64,
                height: (rect.bottom - rect.top).max(0) as f64,
            };
        }
    }
    to_uia_rect(fallback)
}

/// 持有并同步窗口的 UIA 根提供程序与状态快照。
#[derive(Default)]
pub struct AccessibilityBridge {
    shared: Arc<Mutex<AccessibilitySnapshot>>,
    root_provider: Option<IRawElementProviderSimple>,
    hwnd_raw: isize,
}

impl AccessibilityBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// 仅在有辅助技术客户端监听或已对外暴露提供程序时才构建快照，避免日常开销。
    pub fn is_active(&self) -> bool {
        // SAFETY: `UiaClientsAreListening` 是无状态线程安全的只读查询。
        self.root_provider.is_some() || unsafe { UiaClientsAreListening().as_bool() }
    }

    /// 处理 `WM_GETOBJECT`：当 `lparam == UiaRootObjectId` 时返回主窗口的 UIA 根提供程序。
    pub fn handle_wm_getobject(
        &mut self,
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
        initial_snapshot: impl FnOnce() -> AccessibilitySnapshot,
    ) -> Option<LRESULT> {
        if (lparam.0 as i32) != UiaRootObjectId {
            return None;
        }
        self.hwnd_raw = hwnd.0 as isize;
        {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if guard.regions.is_empty() {
                *guard = initial_snapshot();
            }
        }
        let root = self.ensure_root_provider(hwnd.0 as isize);
        // SAFETY: `hwnd`、`wparam`、`lparam` 来自当前 `WM_GETOBJECT` 消息，`root` 为有效 COM 提供程序。
        Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
    }

    /// 在绘制或焦点变化后同步最新快照，并按需触发 UIA 结构/焦点/属性/实时区域事件。
    pub fn update(&mut self, hwnd: HWND, build_snapshot: impl FnOnce() -> AccessibilitySnapshot) {
        if !self.is_active() {
            return;
        }
        self.hwnd_raw = hwnd.0 as isize;
        let next = build_snapshot();
        let previous = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if *guard == next {
                return;
            }
            std::mem::replace(&mut *guard, next.clone())
        };
        if !hwnd.is_invalid() && unsafe { UiaClientsAreListening().as_bool() } {
            self.raise_diff_events(hwnd.0 as isize, &previous, &next);
        }
    }

    /// 窗口销毁时主动断开 UIA 提供程序，释放外部客户端引用。
    pub fn disconnect(&mut self) {
        if let Some(root) = self.root_provider.take() {
            // SAFETY: 窗口正在销毁，向 UIA 运行时注销先前返回的根提供程序。
            let _ = unsafe { UiaDisconnectProvider(&root) };
        }
        self.hwnd_raw = 0;
    }

    fn ensure_root_provider(&mut self, hwnd_raw: isize) -> IRawElementProviderSimple {
        if let Some(existing) = &self.root_provider {
            return existing.clone();
        }
        let provider: IRawElementProviderSimple = WindowRootProvider {
            hwnd_raw,
            shared: Arc::clone(&self.shared),
        }
        .into();
        self.root_provider = Some(provider.clone());
        provider
    }

    fn raise_diff_events(
        &mut self,
        hwnd_raw: isize,
        previous: &AccessibilitySnapshot,
        next: &AccessibilitySnapshot,
    ) {
        let root = self.ensure_root_provider(hwnd_raw);
        let prev_kinds: Vec<RegionKind> = previous.regions.iter().map(|r| r.kind).collect();
        let next_kinds: Vec<RegionKind> = next.regions.iter().map(|r| r.kind).collect();
        if prev_kinds != next_kinds {
            // SAFETY: 通知 UIA 客户端子节点集合已变更（如弹窗/侧栏/AI 面板开关）。
            let _ = unsafe {
                UiaRaiseStructureChangedEvent(
                    &root,
                    StructureChangeType_ChildrenInvalidated,
                    std::ptr::null_mut(),
                    0,
                )
            };
        }
        if previous.window_name != next.window_name {
            let old_val = VARIANT::from(previous.window_name.as_str());
            let new_val = VARIANT::from(next.window_name.as_str());
            // SAFETY: `root` 与两个栈上 `VARIANT` 在调用期间存活。
            let _ = unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    &root,
                    UIA_NamePropertyId,
                    &old_val,
                    &new_val,
                )
            };
        }
        if previous.focused != next.focused {
            if let Some(kind) = next.focused {
                let child: IRawElementProviderSimple = RegionProvider {
                    hwnd_raw,
                    kind,
                    shared: Arc::clone(&self.shared),
                }
                .into();
                // SAFETY: `child` 为有效 COM 提供程序，向读屏/放大镜广播当前焦点区域。
                let _ =
                    unsafe { UiaRaiseAutomationEvent(&child, UIA_AutomationFocusChangedEventId) };
            }
        }
        for region in &next.regions {
            let prev = previous.region(region.kind);
            let name_changed = prev.is_some_and(|p| p.name != region.name);
            let value_changed = prev.is_some_and(|p| p.value != region.value);
            if !name_changed && !value_changed {
                continue;
            }
            let child: IRawElementProviderSimple = RegionProvider {
                hwnd_raw,
                kind: region.kind,
                shared: Arc::clone(&self.shared),
            }
            .into();
            if let Some(prev) = prev {
                if name_changed {
                    let old_val = VARIANT::from(prev.name.as_str());
                    let new_val = VARIANT::from(region.name.as_str());
                    let _ = unsafe {
                        UiaRaiseAutomationPropertyChangedEvent(
                            &child,
                            UIA_NamePropertyId,
                            &old_val,
                            &new_val,
                        )
                    };
                }
                if value_changed {
                    let old_val = VARIANT::from(prev.value.as_deref().unwrap_or(""));
                    let new_val = VARIANT::from(region.value.as_deref().unwrap_or(""));
                    let _ = unsafe {
                        UiaRaiseAutomationPropertyChangedEvent(
                            &child,
                            UIA_ValueValuePropertyId,
                            &old_val,
                            &new_val,
                        )
                    };
                }
            }
            if region.live_setting > 0 {
                let _ = unsafe { UiaRaiseAutomationEvent(&child, UIA_LiveRegionChangedEventId) };
            }
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragmentRoot,
    IRawElementProviderFragment
)]
struct WindowRootProvider {
    hwnd_raw: isize,
    shared: Arc<Mutex<AccessibilitySnapshot>>,
}

impl WindowRootProvider {
    fn child_fragment(&self, kind: RegionKind) -> IRawElementProviderFragment {
        RegionProvider {
            hwnd_raw: self.hwnd_raw,
            kind,
            shared: Arc::clone(&self.shared),
        }
        .into()
    }
}

impl IRawElementProviderSimple_Impl for WindowRootProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(provider_options())
    }

    fn GetPatternProvider(&self, _patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        match propertyid {
            UIA_ControlTypePropertyId => Ok(VARIANT::from(UIA_WindowControlTypeId.0)),
            UIA_NamePropertyId => Ok(VARIANT::from(snap.window_name.as_str())),
            UIA_AutomationIdPropertyId => Ok(VARIANT::from("inkcove.mainWindow")),
            UIA_IsContentElementPropertyId | UIA_IsControlElementPropertyId => {
                Ok(VARIANT::from(true))
            }
            UIA_IsKeyboardFocusablePropertyId => Ok(VARIANT::from(true)),
            _ => Ok(VARIANT::default()),
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        if self.hwnd_raw == 0 {
            return Err(Error::empty());
        }
        // SAFETY: `self.hwnd_raw` 是当前主窗口的 HWND，交由系统提供默认宿主窗口属性。
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd_raw as *mut _)) }
    }
}

impl IRawElementProviderFragmentRoot_Impl for WindowRootProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let kind = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .region_at_point(x, y);
        match kind {
            Some(kind) => Ok(self.child_fragment(kind)),
            None => Err(Error::empty()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focused = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .focused;
        match focused {
            Some(kind) => Ok(self.child_fragment(kind)),
            None => Err(Error::empty()),
        }
    }
}

impl IRawElementProviderFragment_Impl for WindowRootProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let target = match direction {
            NavigateDirection_FirstChild => snap.regions.first().map(|r| r.kind),
            NavigateDirection_LastChild => snap.regions.last().map(|r| r.kind),
            _ => None,
        };
        drop(snap);
        match target {
            Some(kind) => Ok(self.child_fragment(kind)),
            None => Err(Error::empty()),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // 根节点依托 `HostRawElementProvider` 自动提供 HWND 级 RuntimeId。
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let fallback = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .window_bounds;
        Ok(window_rect_screen(self.hwnd_raw, fallback))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(WindowRootProvider {
            hwnd_raw: self.hwnd_raw,
            shared: Arc::clone(&self.shared),
        }
        .into())
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IValueProvider)]
struct RegionProvider {
    hwnd_raw: isize,
    kind: RegionKind,
    shared: Arc<Mutex<AccessibilitySnapshot>>,
}

impl RegionProvider {
    fn sibling(&self, kind: RegionKind) -> IRawElementProviderFragment {
        RegionProvider {
            hwnd_raw: self.hwnd_raw,
            kind,
            shared: Arc::clone(&self.shared),
        }
        .into()
    }

    fn root_fragment(&self) -> IRawElementProviderFragment {
        WindowRootProvider {
            hwnd_raw: self.hwnd_raw,
            shared: Arc::clone(&self.shared),
        }
        .into()
    }
}

impl IRawElementProviderSimple_Impl for RegionProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(provider_options())
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
        if patternid == UIA_ValuePatternId {
            let has_value = self
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .region(self.kind)
                .is_some_and(|r| r.value.is_some());
            if has_value {
                let value: IValueProvider = RegionProvider {
                    hwnd_raw: self.hwnd_raw,
                    kind: self.kind,
                    shared: Arc::clone(&self.shared),
                }
                .into();
                return value.cast();
            }
        }
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let Some(region) = snap.region(self.kind) else {
            return Ok(VARIANT::default());
        };
        match propertyid {
            UIA_ControlTypePropertyId => Ok(VARIANT::from(region.control_type)),
            UIA_NamePropertyId => Ok(VARIANT::from(region.name.as_str())),
            UIA_LocalizedControlTypePropertyId => {
                Ok(VARIANT::from(region.localized_control_type.as_str()))
            }
            UIA_AutomationIdPropertyId => Ok(VARIANT::from(region.automation_id)),
            UIA_IsContentElementPropertyId | UIA_IsControlElementPropertyId => {
                Ok(VARIANT::from(true))
            }
            UIA_IsKeyboardFocusablePropertyId => Ok(VARIANT::from(region.focusable)),
            UIA_HasKeyboardFocusPropertyId => Ok(VARIANT::from(snap.focused == Some(self.kind))),
            UIA_LiveSettingPropertyId if region.live_setting > 0 => {
                Ok(VARIANT::from(region.live_setting))
            }
            _ => Ok(VARIANT::default()),
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for RegionProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        match direction {
            NavigateDirection_Parent => {
                drop(snap);
                Ok(self.root_fragment())
            }
            NavigateDirection_NextSibling => {
                let next = snap
                    .region_index(self.kind)
                    .and_then(|idx| snap.regions.get(idx + 1))
                    .map(|r| r.kind);
                drop(snap);
                next.map(|k| self.sibling(k)).ok_or_else(Error::empty)
            }
            NavigateDirection_PreviousSibling => {
                let prev = snap
                    .region_index(self.kind)
                    .and_then(|idx| idx.checked_sub(1))
                    .and_then(|idx| snap.regions.get(idx))
                    .map(|r| r.kind);
                drop(snap);
                prev.map(|k| self.sibling(k)).ok_or_else(Error::empty)
            }
            _ => Err(Error::empty()),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        runtime_id_safearray(self.kind.runtime_id())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let bounds = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .region(self.kind)
            .map(|r| r.bounds)
            .unwrap_or([0.0; 4]);
        Ok(to_uia_rect(bounds))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(WindowRootProvider {
            hwnd_raw: self.hwnd_raw,
            shared: Arc::clone(&self.shared),
        }
        .into())
    }
}

impl IValueProvider_Impl for RegionProvider_Impl {
    fn SetValue(&self, _val: &PCWSTR) -> Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn Value(&self) -> Result<BSTR> {
        let text = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .region(self.kind)
            .and_then(|r| r.value.clone())
            .unwrap_or_default();
        Ok(BSTR::from(text))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let read_only = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .region(self.kind)
            .is_none_or(|r| r.read_only);
        Ok(BOOL::from(read_only))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Accessibility::{
        UIA_DocumentControlTypeId, UIA_PaneControlTypeId, UIA_StatusBarControlTypeId,
    };

    fn sample_snapshot() -> AccessibilitySnapshot {
        AccessibilitySnapshot {
            window_name: "Inkcove - Demo".into(),
            window_bounds: [100.0, 100.0, 1200.0, 800.0],
            focused: Some(RegionKind::Main),
            regions: vec![
                RegionSnapshot {
                    kind: RegionKind::Navigation,
                    automation_id: "inkcove.navigation",
                    name: "Navigation".into(),
                    localized_control_type: "navigation".into(),
                    control_type: UIA_PaneControlTypeId.0,
                    bounds: [100.0, 140.0, 200.0, 720.0],
                    value: None,
                    read_only: true,
                    focusable: true,
                    live_setting: 0,
                },
                RegionSnapshot {
                    kind: RegionKind::Main,
                    automation_id: "inkcove.main",
                    name: "Welcome.md".into(),
                    localized_control_type: "document".into(),
                    control_type: UIA_DocumentControlTypeId.0,
                    bounds: [300.0, 140.0, 900.0, 720.0],
                    value: Some("# Hello Inkcove".into()),
                    read_only: false,
                    focusable: true,
                    live_setting: 0,
                },
                RegionSnapshot {
                    kind: RegionKind::StatusBar,
                    automation_id: "inkcove.statusBar",
                    name: "Status".into(),
                    localized_control_type: "status bar".into(),
                    control_type: UIA_StatusBarControlTypeId.0,
                    bounds: [100.0, 860.0, 1200.0, 40.0],
                    value: Some("Ready".into()),
                    read_only: true,
                    focusable: false,
                    live_setting: 1,
                },
            ],
        }
    }

    #[test]
    fn root_and_child_providers_expose_properties_navigation_focus_and_value() {
        let shared = Arc::new(Mutex::new(sample_snapshot()));
        let root_simple: IRawElementProviderSimple = WindowRootProvider {
            hwnd_raw: 0,
            shared: Arc::clone(&shared),
        }
        .into();
        let root_frag: IRawElementProviderFragment = root_simple.cast().unwrap();
        let root_root: IRawElementProviderFragmentRoot = root_simple.cast().unwrap();

        // SAFETY: 所有 COM 方法均针对本测试内构建的 Rust 实现对象直接调用。
        unsafe {
            assert_eq!(
                BSTR::try_from(&root_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap(),
                "Inkcove - Demo"
            );
            assert_eq!(
                i32::try_from(
                    &root_simple
                        .GetPropertyValue(UIA_ControlTypePropertyId)
                        .unwrap()
                )
                .unwrap(),
                UIA_WindowControlTypeId.0
            );

            // 遍历子节点：Navigation -> Main -> StatusBar
            let first = root_frag.Navigate(NavigateDirection_FirstChild).unwrap();
            let first_simple: IRawElementProviderSimple = first.cast().unwrap();
            assert_eq!(
                BSTR::try_from(
                    &first_simple
                        .GetPropertyValue(UIA_AutomationIdPropertyId)
                        .unwrap()
                )
                .unwrap(),
                "inkcove.navigation"
            );

            let second = first.Navigate(NavigateDirection_NextSibling).unwrap();
            let second_simple: IRawElementProviderSimple = second.cast().unwrap();
            assert_eq!(
                BSTR::try_from(&second_simple.GetPropertyValue(UIA_NamePropertyId).unwrap())
                    .unwrap(),
                "Welcome.md"
            );
            assert!(bool::try_from(
                &second_simple
                    .GetPropertyValue(UIA_HasKeyboardFocusPropertyId)
                    .unwrap()
            )
            .unwrap());

            // IValueProvider 返回文档内容
            let value_pattern: IValueProvider = second_simple
                .GetPatternProvider(UIA_ValuePatternId)
                .unwrap()
                .cast()
                .unwrap();
            assert_eq!(value_pattern.Value().unwrap(), "# Hello Inkcove");
            assert!(!value_pattern.IsReadOnly().unwrap().as_bool());

            // RuntimeId 生成有效 SAFEARRAY
            let rid = second.GetRuntimeId().unwrap();
            assert!(!rid.is_null());
            SafeArrayDestroy(rid).unwrap();

            // 命中测试与焦点查询
            let hit = root_root.ElementProviderFromPoint(500.0, 300.0).unwrap();
            let hit_simple: IRawElementProviderSimple = hit.cast().unwrap();
            assert_eq!(
                BSTR::try_from(
                    &hit_simple
                        .GetPropertyValue(UIA_AutomationIdPropertyId)
                        .unwrap()
                )
                .unwrap(),
                "inkcove.main"
            );
            let focused = root_root.GetFocus().unwrap();
            let focused_simple: IRawElementProviderSimple = focused.cast().unwrap();
            assert_eq!(
                BSTR::try_from(
                    &focused_simple
                        .GetPropertyValue(UIA_AutomationIdPropertyId)
                        .unwrap()
                )
                .unwrap(),
                "inkcove.main"
            );
        }
    }
}
