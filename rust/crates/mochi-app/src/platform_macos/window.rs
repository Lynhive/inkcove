//! 标准窗口：`NSWindow` `[Titled, Closable, Miniaturizable, Resizable]`
//! （原生标题栏 + 交通灯），contentView = 文档区 `DocView`。

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask};
use objc2_foundation::{NSSize, NSRect, NSString};

use crate::platform_macos::app::AppDelegate;
use crate::platform_macos::view::DocView;

/// 初始内容区大小（逻辑 pt）。
pub const INITIAL_WIDTH: f64 = 1000.0;
pub const INITIAL_HEIGHT: f64 = 760.0;

pub fn create_window(
    mtm: MainThreadMarker,
    delegate: &AppDelegate,
) -> (Retained<NSWindow>, Retained<DocView>) {
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let content = NSRect::new(
        objc2_foundation::NSPoint::new(0.0, 0.0),
        NSSize::new(INITIAL_WIDTH, INITIAL_HEIGHT),
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            content,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("Inkcove"));
    window.setMinSize(NSSize::new(480.0, 320.0));
    window.center();
    // 窗口关闭后 App 继续活着；由 objc2 的 Retained 管生命周期，不用 AppKit 的 releasedWhenClosed。
    unsafe { window.setReleasedWhenClosed(false) };
    window.setDelegate(Some(ProtocolObject::from_ref(delegate)));

    let view = DocView::new(mtm, content);
    // 文档区：isFlipped（DocView 覆写）+ wantsLayer + acceptsFirstResponder（覆写）。
    view.as_super().setWantsLayer(true);
    window.setContentView(Some(view.as_super()));
    window.setAcceptsMouseMovedEvents(true);
    window.makeFirstResponder(Some(view.as_super().as_super()));
    window.makeKeyAndOrderFront(None);

    (window, view)
}
