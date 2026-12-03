//! QuickJS 运行时：内存与时间限额、宿主函数、按帧交换页面状态。
//!
//! 引擎不提供文件、网络或进程接口；页面脚本只能访问 `prelude.js` 定义的对象。
//! 所有调用都在界面线程同步执行，因此每次调用都有时间预算，超时由中断回调终止。
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Function, Object, Value};

const PRELUDE: &str = include_str!("prelude.js");
/// 单个页面的脚本堆上限。超过后引擎抛出内存不足，页面停止运行。
pub const MEMORY_LIMIT: usize = 32 * 1024 * 1024;
const STACK_LIMIT: usize = 256 * 1024;
const BOOT_BUDGET: Duration = Duration::from_millis(1500);
const TASK_BUDGET: Duration = Duration::from_millis(200);
const CONSOLE_LIMIT: usize = 200;
/// 累计超时这么多次后停止调度，避免反复冻结界面。
const MAX_TIMEOUTS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Log,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConsoleLine {
    pub level: Level,
    pub text: String,
}

/// 页面停止运行的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Timeout,
    Memory,
}

/// 宿主为脚本提供的原生能力：文字测量与 HTML 片段解析。
pub struct HostFns {
    pub measure: fn(&str, f32, bool) -> f32,
    pub parse_html: fn(&str) -> String,
}

struct Shared {
    start: Instant,
    clock_sample: Cell<Instant>,
    deadline: Cell<Option<Instant>>,
    interrupted: Cell<bool>,
    console: RefCell<Vec<ConsoleLine>>,
}

#[derive(Clone, Copy)]
enum Wake {
    Unknown,
    Idle,
    At(Instant),
}

impl Shared {
    fn push(&self, level: Level, text: String) {
        let mut console = self.console.borrow_mut();
        if console.len() >= CONSOLE_LIMIT {
            console.remove(0);
        }
        let text: String = mochi_core::text_util::truncate_chars(&text, 4000).to_owned();
        console.push(ConsoleLine { level, text });
    }
}

pub struct Runtime {
    ctx: Context,
    rt: rquickjs::Runtime,
    shared: Rc<Shared>,
    timeouts: usize,
    halt: Option<Halt>,
    read: usize,
    wake: Wake,
    #[cfg(test)]
    vm_calls: (usize, usize, usize),
}

impl Runtime {
    pub fn new(host: HostFns) -> Result<Runtime, String> {
        let rt = rquickjs::Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(MEMORY_LIMIT);
        rt.set_max_stack_size(STACK_LIMIT);
        rt.set_gc_threshold(2 * 1024 * 1024);
        let start = Instant::now();
        let shared = Rc::new(Shared {
            start,
            clock_sample: Cell::new(start),
            deadline: Cell::new(None),
            interrupted: Cell::new(false),
            console: RefCell::new(Vec::new()),
        });
        let watch = shared.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            let expired = watch.deadline.get().is_some_and(|d| Instant::now() >= d);
            if expired {
                watch.interrupted.set(true);
            }
            expired
        })));
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let mut runtime = Runtime {
            ctx,
            rt,
            shared,
            timeouts: 0,
            halt: None,
            read: 0,
            wake: Wake::Unknown,
            #[cfg(test)]
            vm_calls: (0, 0, 0),
        };
        let shared = runtime.shared.clone();
        let installed = runtime.run(BOOT_BUDGET, move |ctx| {
            let api = Object::new(ctx.clone())?;
            let clock = shared.clone();
            api.set(
                "now",
                Function::new(ctx.clone(), move || {
                    let now = Instant::now();
                    clock.clock_sample.set(now);
                    now.duration_since(clock.start).as_secs_f64() * 1000.0
                })?,
            )?;
            let sink = shared.clone();
            api.set(
                "log",
                Function::new(ctx.clone(), move |level: i32, text: String| {
                    let level = match level {
                        2 => Level::Error,
                        1 => Level::Warn,
                        _ => Level::Log,
                    };
                    sink.push(level, text);
                })?,
            )?;
            let measure = host.measure;
            api.set(
                "measure",
                Function::new(ctx.clone(), move |text: String, size: f64, bold: bool| {
                    f64::from(measure(&text, size as f32, bold))
                })?,
            )?;
            let parse = host.parse_html;
            api.set(
                "parseHtml",
                Function::new(ctx.clone(), move |html: String| parse(&html))?,
            )?;
            ctx.globals().set("__mochi_host", api)?;
            ctx.eval::<(), _>(PRELUDE)
        });
        match installed {
            Some(()) => Ok(runtime),
            None => Err(runtime
                .take_console()
                .into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("\n")),
        }
    }

    pub fn halted(&self) -> Option<Halt> {
        self.halt
    }

    /// 脚本堆当前占用（字节）。
    pub fn memory_used(&self) -> i64 {
        self.rt.memory_usage().memory_used_size
    }

    pub fn run_gc(&mut self) {
        self.rt.run_gc();
    }

    /// 初始化文档并依次执行页面脚本，最后派发 `DOMContentLoaded` 与 `load`。
    pub fn boot(&mut self, init: &str, scripts: &[String]) {
        let init = init.to_owned();
        self.call_api(BOOT_BUDGET, "boot", Some(init));
        for code in scripts {
            if self.halt.is_some() {
                return;
            }
            let code = code.clone();
            self.run(BOOT_BUDGET, move |ctx| ctx.eval::<(), _>(code));
        }
        self.call_api(BOOT_BUDGET, "loaded", None);
    }

    /// 执行到期的计时器与动画帧回调。
    pub fn tick(&mut self) {
        #[cfg(test)]
        {
            self.vm_calls.0 += 1;
        }
        self.call_api(TASK_BUDGET, "tick", None);
    }

    pub fn task_due(&mut self) -> bool {
        self.next_delay().is_some_and(|delay| delay <= 0.0)
    }

    #[cfg(test)]
    /// Actual VM entries for tick, frame, and schedule lookup.
    pub fn vm_calls(&self) -> (usize, usize, usize) {
        self.vm_calls
    }

    /// 距下一个计时器或动画帧的毫秒数；没有待办时为 `None`。
    pub fn next_delay(&mut self) -> Option<f64> {
        if self.halt.is_some() {
            return None;
        }
        if matches!(self.wake, Wake::Unknown) {
            #[cfg(test)]
            {
                self.vm_calls.2 += 1;
            }
            let clock = self.shared.clone();
            let queried = self.run(TASK_BUDGET, move |ctx| {
                let api: Object = ctx.globals().get("__mochi")?;
                let delay: f64 = api.get::<_, Function>("nextDelay")?.call(())?;
                Ok((delay, clock.clock_sample.get()))
            });
            self.wake = match queried {
                Some((delay, sampled)) if delay >= 0.0 && delay.is_finite() => {
                    Duration::try_from_secs_f64(delay / 1000.0)
                        .ok()
                        .and_then(|delay| sampled.checked_add(delay))
                        .map_or(Wake::Idle, Wake::At)
                }
                Some(_) => Wake::Idle,
                None => Wake::Unknown,
            };
        }
        match self.wake {
            Wake::At(due) => {
                Some(due.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.0)
            }
            Wake::Unknown | Wake::Idle => None,
        }
    }

    /// 派发一个输入事件。键盘事件返回页面是否在监听该事件。
    pub fn event(&mut self, json: String) -> bool {
        if self.halt.is_some() {
            return false;
        }
        self.run(TASK_BUDGET, move |ctx| {
            let api: Object = ctx.globals().get("__mochi")?;
            api.get::<_, Function>("event")?.call((json,))
        })
        .unwrap_or(false)
    }

    /// 同步元素几何与视口尺寸；`notify` 为真时向页面派发 `resize`。
    pub fn resize(&mut self, json: String) {
        self.call_api(TASK_BUDGET, "resize", Some(json));
    }

    /// 取出自上一帧以来的 DOM 与画布变化；没有变化时为 `None`。
    pub fn frame(&mut self) -> Option<String> {
        if self.halt.is_some() {
            return None;
        }
        #[cfg(test)]
        {
            self.vm_calls.1 += 1;
        }
        let out: String = self.run(TASK_BUDGET, |ctx| {
            let api: Object = ctx.globals().get("__mochi")?;
            api.get::<_, Function>("frame")?.call(())
        })?;
        (!out.is_empty()).then_some(out)
    }

    /// 自上次读取以来新增的控制台输出。
    pub fn take_console(&mut self) -> Vec<ConsoleLine> {
        let console = self.shared.console.borrow();
        let start = self.read.min(console.len());
        let lines = console[start..].to_vec();
        self.read = console.len();
        drop(console);
        if self.read >= CONSOLE_LIMIT {
            self.shared.console.borrow_mut().clear();
            self.read = 0;
        }
        lines
    }

    fn call_api(&mut self, budget: Duration, name: &'static str, arg: Option<String>) {
        if self.halt.is_some() {
            return;
        }
        self.run(budget, move |ctx| {
            let api: Object = ctx.globals().get("__mochi")?;
            let f: Function = api.get(name)?;
            match arg {
                Some(arg) => f.call::<_, ()>((arg,)),
                None => f.call::<_, ()>(()),
            }
        });
    }

    /// 在预算内执行一段脚本交互，并清空随后产生的 Promise 任务。
    fn run<R>(
        &mut self,
        budget: Duration,
        body: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<R>,
    ) -> Option<R> {
        // Every entry can execute user callbacks or Promise jobs that alter scheduling.
        self.wake = Wake::Unknown;
        self.shared.interrupted.set(false);
        self.shared.deadline.set(Some(Instant::now() + budget));
        let result = self.ctx.with(|ctx| match body(ctx.clone()) {
            Ok(value) => Ok(value),
            Err(rquickjs::Error::Exception) => Err(describe(ctx.catch())),
            Err(error) => Err(error.to_string()),
        });
        let result = match result {
            Ok(value) => Some(value),
            Err(message) => {
                self.record_failure(message, budget);
                None
            }
        };
        while !self.shared.interrupted.get() && self.halt.is_none() {
            match self.rt.execute_pending_job() {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    let message = error.0.with(|ctx| describe(ctx.catch()));
                    self.record_failure(message, budget);
                }
            }
        }
        self.shared.deadline.set(None);
        if self.shared.interrupted.get() {
            self.timeouts += 1;
            if self.timeouts >= MAX_TIMEOUTS {
                self.halt = Some(Halt::Timeout);
            }
        }
        result
    }

    fn record_failure(&mut self, message: String, budget: Duration) {
        if self.shared.interrupted.get() {
            self.shared.push(
                Level::Error,
                mochi_i18n::message(
                    "surfaces.interactive.timeout",
                    &[("ms", budget.as_millis().to_string())],
                ),
            );
            return;
        }
        if message.contains("out of memory") {
            self.halt = Some(Halt::Memory);
        }
        self.shared.push(Level::Error, message);
    }
}

fn describe(value: Value<'_>) -> String {
    if let Some(exception) = value.as_exception() {
        let message = exception.message().unwrap_or_default();
        let stack = exception.stack().unwrap_or_default();
        let name: Option<String> = exception.get("name").ok();
        let head = match name {
            Some(name) if !name.is_empty() => format!("{name}: {message}"),
            _ => message,
        };
        return if stack.trim().is_empty() {
            head
        } else {
            format!("{head}\n{}", stack.trim_end())
        };
    }
    if let Some(s) = value.as_string() {
        return s.to_string().unwrap_or_default();
    }
    format!("{value:?}")
}
