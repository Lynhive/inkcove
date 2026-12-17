//! C-010 evidence driver：只在设置了 `INKCOVE_C010_DRIVE` 时启用。
//! 它走与窗口点击相同的 Runtime 指针入口，并把真正的 `Runtime.frame.image` 落成 PNG。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBitmapImageFileType, NSModalPanelRunLoopMode, NSEventTrackingRunLoopMode,
};
use objc2_foundation::{NSDictionary, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use crate::platform_macos::{with_runtime, Runtime};
use crate::ui::layout::Rect;
use crate::ui::navigation::{NavHit, NavItem};

struct Task {
    due: Instant,
    f: Box<dyn FnOnce()>,
}

thread_local! {
    static TASKS: RefCell<VecDeque<Task>> = RefCell::new(VecDeque::new());
    static TICKER: RefCell<Option<(Retained<Ticker>, Vec<Retained<NSTimer>>)>> = const { RefCell::new(None) };
}

struct TickerIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "InkcoveC010Ticker"]
    #[ivars = TickerIvars]
    struct Ticker;

    impl Ticker {
        #[unsafe(method(fire:))]
        fn fire(&self, _timer: &NSTimer) {
            run_due();
        }
    }

    unsafe impl NSObjectProtocol for Ticker {}
);

fn any_ref<T: ?Sized>(object: &T) -> &AnyObject {
    unsafe { &*(object as *const T as *const AnyObject) }
}

fn any_ref_free<T: ?Sized>(object: &T) -> &AnyObject {
    any_ref(object)
}

fn after(ms: u64, f: impl FnOnce() + 'static) {
    TASKS.with(|tasks| {
        tasks.borrow_mut().push_back(Task {
            due: Instant::now() + Duration::from_millis(ms),
            f: Box::new(f),
        });
    });
}

fn run_due() {
    loop {
        let task = TASKS.with(|tasks| {
            let mut queue = tasks.borrow_mut();
            let index = queue.iter().position(|task| task.due <= Instant::now())?;
            Some(queue.remove(index).expect("checked index").f)
        });
        match task {
            Some(f) => f(),
            None => break,
        }
    }
}

fn log(message: &str) {
    eprintln!("[c010] {message}");
}

fn out_dir() -> PathBuf {
    std::env::var_os("INKCOVE_C010_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("artifacts/c010"))
}

fn write_rep_png(rep: &objc2_app_kit::NSBitmapImageRep, path: &std::path::Path) -> bool {
    let props: Retained<NSDictionary<objc2_app_kit::NSBitmapImageRepPropertyKey, AnyObject>> =
        NSDictionary::new();
    let Some(data) =
        (unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) })
    else {
        log(&format!("png encode failed for {}", path.display()));
        return false;
    };
    match std::fs::write(path, data.to_vec()) {
        Ok(()) => true,
        Err(error) => {
            log(&format!("write {} failed: {error}", path.display()));
            false
        }
    }
}

fn ensure_now() -> bool {
    with_runtime(|runtime| {
        let (width, height) = runtime.viewport_size();
        let scale = runtime.backing_scale();
        runtime.dirty = true;
        runtime.ensure_frame(width, height, scale)
    })
}

fn snapshot(name: &str) -> bool {
    if !ensure_now() {
        log(&format!("ensure_frame FAILED for {name}"));
        return false;
    }
    let path = out_dir().join(name);
    let mtm = MainThreadMarker::new().expect("c010: main thread");
    let image = with_runtime(|runtime| runtime.frame.as_ref().map(|frame| frame.image.clone()));
    let Some(image) = image else {
        log("no frame image to dump");
        return false;
    };
    let rep = objc2_app_kit::NSBitmapImageRep::initWithCGImage(
        mtm.alloc::<objc2_app_kit::NSBitmapImageRep>(),
        &image,
    );
    let ok = write_rep_png(&rep, &path);
    log(&format!("snapshot {name}: {}", if ok { "ok" } else { "FAILED" }));
    ok
}

fn finish() {
    log("DONE");
    std::process::exit(0);
}

fn center(rect: Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn click(x: f32, y: f32) {
    with_runtime(|rt| {
        let _ = rt.pointer_down(x, y);
        let _ = rt.pointer_up(x, y);
    });
}

fn nav_point(rt: &Runtime, hit: NavHit) -> Option<(f32, f32)> {
    let (width, height) = rt.viewport_size();
    let chrome = rt.build_chrome(width, height);
    let area = chrome.tree.rect(chrome.navigation);
    let (_parts, layout) = rt.nav_layout(area);
    layout.rect_of(hit).map(center)
}

fn pages_log(rt: &Runtime) -> String {
    let (width, height) = rt.viewport_size();
    let chrome = rt.build_chrome(width, height);
    let nav = chrome.tree.rect(chrome.navigation).width();
    let side = chrome.tree.rect(chrome.sidebar).width();
    let right = chrome.tree.rect(chrome.right_sidebar).width();
    let editor = chrome.tree.rect(chrome.editor).width();
    format!(
        "view={:?} vp={}x{} widths nav={nav:.1} sidebar={side:.1} right={right:.1} editor={editor:.1}",
        rt.main_view, width, height
    )
}

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C010_DRIVE") else {
        return;
    };
    let mtm = MainThreadMarker::new().expect("c010: main thread");
    let ticker = Ticker::alloc(mtm).set_ivars(TickerIvars);
    let ticker: Retained<Ticker> = unsafe { msg_send![super(ticker), init] };
    let mut timers = Vec::new();
    for _ in 0..2 {
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.05,
                any_ref_free(&*ticker),
                sel!(fire:),
                None,
                true,
            )
        };
        unsafe {
            let run_loop = NSRunLoop::mainRunLoop();
            run_loop.addTimer_forMode(&timer, NSRunLoopCommonModes);
            run_loop.addTimer_forMode(&timer, NSModalPanelRunLoopMode);
            run_loop.addTimer_forMode(&timer, NSEventTrackingRunLoopMode);
        }
        timers.push(timer);
    }
    TICKER.with(|slot| *slot.borrow_mut() = Some((ticker, timers)));
    log(&format!("scenario={scenario}"));
    match scenario.as_str() {
        "page_nav" => scenario_page_nav(),
        "width" => scenario_width(),
        _ => {
            log(&format!("unknown scenario {scenario}"));
            finish();
        }
    }
}

fn scenario_page_nav() {
    after(700, || {
        // First enter Inbox through the real navigation hit (this worked before C-010).
        let Some((x, y)) = with_runtime(|rt| {
            let point = nav_point(rt, NavHit::Item(NavItem::Inbox));
            point
        }) else {
            log("no Inbox navigation hit");
            finish();
            return;
        };
        click(x, y);
        log(&format!("after click Inbox: {}", with_runtime(|rt| pages_log(rt))));
        snapshot("40-page-nav-1-inbox.png");

        // This is the #45 action: from a Page, click another nav item.
        let point = with_runtime(|rt| nav_point(rt, NavHit::Item(NavItem::Home)));
        let Some((x, y)) = point else {
            log("no Home navigation hit from Page");
            finish();
            return;
        };
        click(x, y);
        log(&format!("after click Home from Page: {}", with_runtime(|rt| pages_log(rt))));
        snapshot("40-page-nav-2-home-after.png");
        finish();
    });
}

fn scenario_width() {
    after(700, || {
        // Same magnitude as the old bug report: 260 + 600 + 450 > 1000.
        with_runtime(|rt| {
            rt.nav_collapsed = Some(false);
            rt.navigation_width = 260.0;
            rt.sidebar_width = 600.0;
            rt.ai_panel_width = 450.0;
            rt.outline_visible = true;
            rt.dirty = true;
        });
        log(&format!("overwide preference: {}", with_runtime(|rt| pages_log(rt))));
        snapshot("41-width-overwide-after.png");
        finish();
    });
}
