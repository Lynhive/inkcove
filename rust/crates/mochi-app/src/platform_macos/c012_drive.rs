//! C-012 B1 evidence-only driver. Enabled only by `INKCOVE_C012_DRIVE=b1`.
//! It renders the fixed manual through the normal presentation path and logs
//! cold-first / other-slide / revisit timings; it never decodes or warms images itself.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSModalPanelRunLoopMode, NSEventTrackingRunLoopMode};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

use crate::platform_macos::with_runtime;
use crate::ui::doc_lens::DocLens;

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
    #[name = "InkcoveC012Ticker"]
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

fn finish() {
    eprintln!("[c012] DONE");
    std::process::exit(0);
}

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C012_DRIVE") else {
        return;
    };
    if scenario != "b1" {
        eprintln!("[c012] unknown scenario {scenario}");
        finish();
        return;
    }
    let mtm = MainThreadMarker::new().expect("c012: main thread");
    let ticker = Ticker::alloc(mtm).set_ivars(TickerIvars);
    let ticker: Retained<Ticker> = unsafe { msg_send![super(ticker), init] };
    let mut timers = Vec::new();
    for _ in 0..2 {
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.05,
                any_ref(&*ticker),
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
    eprintln!("[c012] scenario=b1");
    after(900, scenario_b1);
}

fn scenario_b1() {
    let outcome = with_runtime(|rt| {
        let (width, height) = rt.viewport_size();
        let scale = rt.backing_scale();
        let Some(active) = rt.active else {
            return Err("no active document".to_string());
        };
        let begin = Instant::now();
        let switched = rt.set_lens(DocLens::Presentation);
        let set_lens_ms = begin.elapsed().as_secs_f64() * 1000.0;
        let slides = rt.tabs[active].slides.clone();
        // The pilot showed slide 2 has image syntax below the fold and its first
        // viewport decodes nothing; slide 3 is the first that actually misses
        // the pixel cache. Allow the selection from the recorded pilot, while
        // retaining the simpler markdown-reference choice as a fallback.
        let (target, selection) = match std::env::var("INKCOVE_C012_TARGET")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
        {
            Some(index) if index < slides.len() => (index, "env target".to_string()),
            _ => match slides.iter().position(|s| s.markdown.contains("assets/")) {
                Some(index) => (index, "first markdown assets/".to_string()),
                None => return Err("manual has no image-bearing slide".to_string()),
            },
        };
        eprintln!(
            "[c012] setup switched={switched} set_lens_ms={set_lens_ms:.3} slides={} target_index={target} selection={selection:?} target_title={:?} target_bytes={}",
            slides.len(),
            slides[target].title,
            slides[target].markdown.len()
        );
        rt.tabs[active].slide_index = target;
        rt.tabs[active].slide_scroll = 0.0;
        rt.dirty = true;
        let cold_start = Instant::now();
        let cold_ok = rt.ensure_frame(width, height, scale);
        let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
        let last_frame_ms = rt.last_frame_ms;
        eprintln!(
            "[c012] cold target={target} ok={cold_ok} total_from_set_lens_ms={:.3} ensure_ms={cold_ms:.3} last_frame_ms={last_frame_ms:.3}",
            begin.elapsed().as_secs_f64() * 1000.0
        );

        let alt = (target + 1) % slides.len();
        rt.tabs[active].slide_index = alt;
        rt.tabs[active].slide_scroll = 0.0;
        rt.dirty = true;
        let alt_start = Instant::now();
        let alt_ok = rt.ensure_frame(width, height, scale);
        eprintln!(
            "[c012] alt index={alt} ok={alt_ok} ensure_ms={:.3} last_frame_ms={:.3}",
            alt_start.elapsed().as_secs_f64() * 1000.0,
            rt.last_frame_ms
        );

        rt.tabs[active].slide_index = target;
        rt.tabs[active].slide_scroll = 0.0;
        rt.dirty = true;
        let revisit_start = Instant::now();
        let revisit_ok = rt.ensure_frame(width, height, scale);
        eprintln!(
            "[c012] revisit target={target} ok={revisit_ok} ensure_ms={:.3} last_frame_ms={:.3}",
            revisit_start.elapsed().as_secs_f64() * 1000.0,
            rt.last_frame_ms
        );
        Ok(())
    });
    match outcome {
        Ok(()) => finish(),
        Err(reason) => {
            eprintln!("[c012] FAILED {reason}");
            finish();
        }
    }
}
