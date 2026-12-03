//! 每个代码插件一个隔离线程：独立的 QuickJS 堆、内存上限、CPU 时间片与熔断。
//!
//! 线程内串行处理任务；Promise 由本线程的事件循环推进，计时器在空闲时触发。
//! 原生调用（工具、网络）期间暂停时间片计时，只统计插件自身的脚本执行时间。
use crate::host::HostShared;
use crate::registry::{LogLevel, PluginState};
use rquickjs::{context::EvalOptions, Context, Ctx, Function, Object};
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PRELUDE: &str = include_str!("prelude.js");
const STACK_LIMIT: usize = 512 * 1024;
/// 激活时的单次脚本时间片与等待 Promise 的总时限。
pub const ACTIVATION_SLICE: Duration = Duration::from_secs(5);
pub const ACTIVATION_WAIT: Duration = Duration::from_secs(20);
/// 拦截器单次时间片：它在用户操作的关键路径上。
pub const FILTER_SLICE: Duration = Duration::from_millis(250);
const TIMER_SLICE: Duration = Duration::from_secs(2);
/// 累计超时这么多次后停止该插件，避免反复卡住。
const MAX_TIMEOUTS: u32 = 3;
/// CPU 预算：每个统计窗口内脚本自身的执行时间上限（原生调用不计入）。
/// 超过即停止插件，防止后台计时器或事件处理长期占满一个核心。
pub const CPU_WINDOW: Duration = Duration::from_secs(60);
pub const CPU_BUDGET: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Event,
    Filter,
    Command,
    AiTool,
    Render,
    ViewAction,
    Invoke,
    /// 对话框结果：name 为票据号。
    Resolve,
    /// 服务实现调用：name 为 `<服务>/<实现 id>`。
    Service,
}

impl Kind {
    fn wire(self) -> &'static str {
        match self {
            Kind::Event => "event",
            Kind::Filter => "filter",
            Kind::Command => "command",
            Kind::AiTool => "aiTool",
            Kind::Render => "render",
            Kind::ViewAction => "viewAction",
            Kind::Invoke => "invoke",
            Kind::Resolve => "resolve",
            Kind::Service => "service",
        }
    }
}

pub type Reply = Sender<Result<Value, String>>;

pub enum Job {
    Activate,
    Dispatch {
        kind: Kind,
        name: String,
        payload: Value,
        reply: Option<Reply>,
        /// 等待异步结果的总时限。
        wait: Duration,
    },
    Stop,
}

/// 插件运行时的静态信息。
pub struct PluginMeta {
    pub id: String,
    pub manifest: mochi_core::plugins::Manifest,
    pub directory: std::path::PathBuf,
    pub slice: Duration,
    pub memory: usize,
}

struct Pending {
    ticket: u32,
    reply: Option<Reply>,
    deadline: Instant,
    activation: bool,
}

struct Clock {
    start: Instant,
    deadline: Cell<Option<Instant>>,
    interrupted: Cell<bool>,
    in_filter: Cell<bool>,
    /// 当前时间片内原生调用耗时（从脚本时间中扣除）。
    native: Cell<Duration>,
}

pub struct Isolate {
    meta: Arc<PluginMeta>,
    host: Arc<HostShared>,
    rt: rquickjs::Runtime,
    ctx: Context,
    clock: Rc<Clock>,
    pending: Vec<Pending>,
    deferred: VecDeque<Job>,
    activating: bool,
    timeouts: u32,
    halted: Option<String>,
    stop: bool,
    stop_reason: Option<String>,
    cpu_window: Instant,
    cpu_used: Duration,
}

impl Isolate {
    fn new(meta: Arc<PluginMeta>, host: Arc<HostShared>) -> Result<Self, String> {
        let rt = rquickjs::Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(meta.memory);
        rt.set_max_stack_size(STACK_LIMIT);
        rt.set_gc_threshold(4 * 1024 * 1024);
        let clock = Rc::new(Clock {
            start: Instant::now(),
            deadline: Cell::new(None),
            interrupted: Cell::new(false),
            in_filter: Cell::new(false),
            native: Cell::new(Duration::ZERO),
        });
        let watch = clock.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            let expired = watch.deadline.get().is_some_and(|d| Instant::now() >= d);
            if expired {
                watch.interrupted.set(true);
            }
            expired
        })));
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let mut isolate = Isolate {
            meta,
            host,
            rt,
            ctx,
            clock,
            pending: Vec::new(),
            deferred: VecDeque::new(),
            activating: false,
            timeouts: 0,
            halted: None,
            stop: false,
            stop_reason: None,
            cpu_window: Instant::now(),
            cpu_used: Duration::ZERO,
        };
        let info = json!({
            "id": isolate.meta.id,
            "name": isolate.meta.manifest.name,
            "version": isolate.meta.manifest.version,
            "directory": isolate.meta.directory,
            "workspace": isolate.host.root,
            "dataPath": crate::storage::data_dir(&isolate.host.root, &isolate.meta.id),
            "hostVersion": mochi_core::plugins::HOST_VERSION,
            "apiVersion": mochi_core::plugins::api::API_VERSION,
            "proposals": isolate.meta.manifest.enabled_api_proposals,
            "filters": crate::catalog::HOOKS
                .iter()
                .filter(|h| h.kind == crate::catalog::HookKind::Filter)
                .map(|h| h.name)
                .collect::<Vec<_>>(),
        })
        .to_string();
        let host = isolate.host.clone();
        let meta = isolate.meta.clone();
        let clock = isolate.clock.clone();
        isolate.run(ACTIVATION_SLICE, move |ctx| {
            install(&ctx, host, meta, clock, info)?;
            ctx.eval::<(), _>(PRELUDE)
        })?;
        Ok(isolate)
    }

    /// 线程入口：创建运行时并处理任务直到停止。
    pub fn spawn(
        meta: Arc<PluginMeta>,
        host: Arc<HostShared>,
        rx: Receiver<Job>,
        generation: u64,
        finished: Sender<()>,
    ) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name(format!("inkcove-plugin:{}", meta.id))
            .stack_size(1536 * 1024)
            .spawn(move || {
                {
                    let id = meta.id.clone();
                    let shared = host.clone();
                    match Isolate::new(meta, host) {
                        Ok(isolate) => isolate.main_loop(rx),
                        Err(error) => {
                            shared.with_registry(|r| {
                                r.log(
                                    &id,
                                    LogLevel::Error,
                                    if crate::is_en() {
                                        format!("Runtime initialization failed: {error}")
                                    } else {
                                        format!("运行时初始化失败：{error}")
                                    },
                                );
                                r.set_state(&id, PluginState::Failed(error.clone()));
                            });
                            drain_with_error(&rx, &error);
                        }
                    }
                    shared.isolate_exited(&id, generation);
                }
                // Completion includes dropping the runtime and its host service references.
                let _ = finished.send(());
            })
            .map(drop)
    }

    fn main_loop(mut self, rx: Receiver<Job>) {
        const IDLE_GC_DELAY: Duration = Duration::from_secs(15);
        let mut dirty_since_gc = true;
        loop {
            let wait = self.next_wake();
            let job = if self.activating {
                // 激活完成前不处理后续任务，但仍要推进计时器与 Promise。
                match rx.recv_timeout(wait.unwrap_or(Duration::from_millis(50))) {
                    Ok(job) => {
                        if matches!(job, Job::Stop) {
                            Some(job)
                        } else {
                            self.deferred.push_back(job);
                            None
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else if let Some(job) = self.deferred.pop_front() {
                Some(job)
            } else {
                match wait {
                    Some(wait) => match rx.recv_timeout(wait) {
                        Ok(job) => Some(job),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                    None if dirty_since_gc => match rx.recv_timeout(IDLE_GC_DELAY) {
                        Ok(job) => Some(job),
                        Err(RecvTimeoutError::Timeout) => {
                            self.rt.run_gc();
                            dirty_since_gc = false;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                    None => match rx.recv() {
                        Ok(job) => Some(job),
                        Err(_) => break,
                    },
                }
            };
            if let Some(job) = job {
                dirty_since_gc = true;
                self.handle(job);
            }
            if self.halted.is_none() && !self.stop {
                self.fire_timers();
                self.settle();
            }
            if self.stop || self.halted.is_some() {
                break;
            }
        }
        let reason = self
            .halted
            .clone()
            .or_else(|| self.stop_reason.clone())
            .unwrap_or_else(|| crate::tr("插件已停止", "Plugin stopped").to_owned());
        for pending in self.pending.drain(..) {
            if let Some(reply) = pending.reply {
                let _ = reply.send(Err(reason.clone()));
            }
        }
        for job in self.deferred.drain(..) {
            reject(job, &reason);
        }
        if let Some(halt) = &self.halted {
            let id = self.meta.id.clone();
            let halt = halt.clone();
            self.host.with_registry(|r| {
                r.log(
                    &id,
                    LogLevel::Error,
                    if crate::is_en() {
                        format!("Plugin halted: {halt}")
                    } else {
                        format!("插件已停止运行：{halt}")
                    },
                );
                r.set_state(&id, PluginState::Halted(halt.clone()));
                r.clear_runtime(&id);
            });
            self.host.notify(
                &self.meta.id,
                "error",
                &if crate::is_en() {
                    format!("Plugin \"{}\" stopped: {halt}", self.meta.manifest.name)
                } else {
                    format!("插件「{}」已停止：{halt}", self.meta.manifest.name)
                },
            );
        }
        drain_with_error(&rx, &reason);
    }

    fn handle(&mut self, job: Job) {
        if let Some(reason) = &self.halted {
            reject(job, reason);
            return;
        }
        match job {
            Job::Activate => self.activate(),
            Job::Stop => {
                let _ = self.dispatch_blocking(
                    "deactivate",
                    "",
                    &Value::Null,
                    Duration::from_millis(1500),
                );
                self.stop = true;
            }
            Job::Dispatch {
                kind,
                name,
                payload,
                reply,
                wait,
            } => {
                if kind == Kind::Filter {
                    self.clock.in_filter.set(true);
                    let outcome =
                        self.dispatch_blocking(kind.wire(), &name, &payload, FILTER_SLICE);
                    self.clock.in_filter.set(false);
                    if let Some(reply) = reply {
                        let _ = reply.send(outcome);
                    }
                    return;
                }
                let slice = self.meta.slice;
                match self.dispatch(kind.wire(), &name, &payload, slice) {
                    Ok(ticket) => {
                        if let Some(text) = self.take(ticket) {
                            report(&self.host, &self.meta.id, kind, &name, &text, reply);
                        } else {
                            self.pending.push(Pending {
                                ticket,
                                reply,
                                deadline: Instant::now() + wait,
                                activation: false,
                            });
                        }
                    }
                    Err(error) => {
                        self.log(
                            LogLevel::Error,
                            if crate::is_en() {
                                format!("{} {name} failed: {error}", kind.wire())
                            } else {
                                format!("{} {name} 失败：{error}", kind.wire())
                            },
                        );
                        if let Some(reply) = reply {
                            let _ = reply.send(Err(error));
                        }
                    }
                }
            }
        }
    }

    fn activate(&mut self) {
        let Some(main) = self.meta.manifest.main.clone() else {
            self.finish_activation(Err(crate::tr(
                "清单缺少 main",
                "Manifest is missing main entry",
            )
            .into()));
            return;
        };
        self.host
            .with_registry(|r| r.set_state(&self.meta.id, PluginState::Activating));
        let started = Instant::now();
        match self.dispatch("activate", &main, &Value::Null, ACTIVATION_SLICE) {
            Ok(ticket) => match self.take(ticket) {
                Some(text) => self.finish_activation(parse_result(&text).map(|_| ())),
                None => {
                    self.activating = true;
                    self.pending.push(Pending {
                        ticket,
                        reply: None,
                        deadline: started + ACTIVATION_WAIT,
                        activation: true,
                    });
                }
            },
            Err(error) => self.finish_activation(Err(error)),
        }
    }

    fn finish_activation(&mut self, result: Result<(), String>) {
        self.activating = false;
        let id = self.meta.id.clone();
        let ms = self.clock.start.elapsed().as_millis() as u64;
        match result {
            Ok(()) => self.host.with_registry(|r| {
                if let Some(info) = r.plugins.get_mut(&id) {
                    info.activation_ms = Some(ms);
                }
                r.log(
                    &id,
                    LogLevel::Info,
                    if crate::is_en() {
                        format!("Activated ({ms} ms)")
                    } else {
                        format!("已激活（{ms} ms）")
                    },
                );
                r.set_state(&id, PluginState::Active);
            }),
            Err(error) => {
                self.host.with_registry(|r| {
                    r.log(
                        &id,
                        LogLevel::Error,
                        if crate::is_en() {
                            format!("Activation failed: {error}")
                        } else {
                            format!("激活失败：{error}")
                        },
                    );
                    r.set_state(&id, PluginState::Failed(first_line(&error)));
                    r.clear_runtime(&id);
                });
                self.host.notify(
                    &id,
                    "error",
                    &if crate::is_en() {
                        format!(
                            "Plugin \"{}\" failed to activate: {}",
                            self.meta.manifest.name,
                            first_line(&error)
                        )
                    } else {
                        format!(
                            "插件「{}」激活失败：{}",
                            self.meta.manifest.name,
                            first_line(&error)
                        )
                    },
                );
                // 失败的插件不再处理后续任务。
                self.stop_reason = Some(if crate::is_en() {
                    format!("Activation failed: {}", first_line(&error))
                } else {
                    format!("激活失败：{}", first_line(&error))
                });
                self.stop = true;
            }
        }
        self.host.wake();
    }

    /// 同步执行到结果（只推进微任务，不等待计时器）。
    fn dispatch_blocking(
        &mut self,
        kind: &str,
        name: &str,
        payload: &Value,
        slice: Duration,
    ) -> Result<Value, String> {
        let ticket = self.dispatch(kind, name, payload, slice)?;
        match self.take(ticket) {
            Some(text) => parse_result(&text),
            None => {
                self.forget(ticket);
                Err(if crate::is_en() {
                    format!("{kind} handler did not finish within {} ms; filters and deactivate hooks cannot await timers or network", slice.as_millis())
                } else {
                    format!(
                        "{kind} 处理器没有在 {} ms 内完成；拦截器与停用回调不能等待计时器或网络",
                        slice.as_millis()
                    )
                })
            }
        }
    }

    fn dispatch(
        &mut self,
        kind: &str,
        name: &str,
        payload: &Value,
        slice: Duration,
    ) -> Result<u32, String> {
        let kind = kind.to_owned();
        let name = name.to_owned();
        let json = payload.to_string();
        self.run(slice, move |ctx| {
            let api: Object = ctx.globals().get("__mochi")?;
            api.get::<_, Function>("dispatch")?.call((kind, name, json))
        })
    }

    fn take(&mut self, ticket: u32) -> Option<String> {
        let text: String = self
            .run(TIMER_SLICE, move |ctx| {
                let api: Object = ctx.globals().get("__mochi")?;
                api.get::<_, Function>("take")?.call((ticket,))
            })
            .ok()?;
        // 内存耗尽会作为普通异常被前导脚本捕获并返回；在这里识别并停止插件，
        // 否则堆仍处于临界状态，后续调用会反复失败。
        if text.contains("\"ok\":false") && text.contains("out of memory") {
            self.halted = Some(if crate::is_en() {
                format!(
                    "Exceeded {} MiB memory limit",
                    self.meta.memory / 1024 / 1024
                )
            } else {
                format!("超过 {} MiB 内存上限", self.meta.memory / 1024 / 1024)
            });
        }
        (!text.is_empty()).then_some(text)
    }

    fn forget(&mut self, ticket: u32) {
        let _ = self.run(TIMER_SLICE, move |ctx| {
            let api: Object = ctx.globals().get("__mochi")?;
            api.get::<_, Function>("forget")?.call::<_, ()>((ticket,))
        });
    }

    fn fire_timers(&mut self) {
        let due = self
            .run(TIMER_SLICE, |ctx| {
                let api: Object = ctx.globals().get("__mochi")?;
                api.get::<_, Function>("nextTimer")?.call::<_, f64>(())
            })
            .unwrap_or(-1.0);
        if (0.0..=0.5).contains(&due) {
            let slice = self.meta.slice;
            let _ = self.run(slice, |ctx| {
                let api: Object = ctx.globals().get("__mochi")?;
                api.get::<_, Function>("runTimers")?.call::<_, ()>(())
            });
        }
    }

    fn settle(&mut self) {
        let now = Instant::now();
        let mut i = 0;
        while i < self.pending.len() {
            let ticket = self.pending[i].ticket;
            if let Some(text) = self.take(ticket) {
                let pending = self.pending.remove(i);
                if pending.activation {
                    self.finish_activation(parse_result(&text).map(|_| ()));
                } else {
                    report(
                        &self.host,
                        &self.meta.id,
                        Kind::Command,
                        "",
                        &text,
                        pending.reply,
                    );
                }
                continue;
            }
            if now >= self.pending[i].deadline {
                let pending = self.pending.remove(i);
                self.forget(ticket);
                if pending.activation {
                    self.finish_activation(Err(if crate::is_en() {
                        format!(
                            "Promise returned by activate() did not settle within {} s",
                            ACTIVATION_WAIT.as_secs()
                        )
                    } else {
                        format!(
                            "activate() 返回的 Promise 在 {} 秒内没有完成",
                            ACTIVATION_WAIT.as_secs()
                        )
                    }));
                } else if let Some(reply) = pending.reply {
                    let _ = reply.send(Err(
                        crate::tr("插件处理超时", "Plugin call timed out").into()
                    ));
                }
                continue;
            }
            i += 1;
        }
    }

    fn next_wake(&mut self) -> Option<Duration> {
        if self.halted.is_some() {
            return Some(Duration::ZERO);
        }
        let timer = self
            .run(TIMER_SLICE, |ctx| {
                let api: Object = ctx.globals().get("__mochi")?;
                api.get::<_, Function>("nextTimer")?.call::<_, f64>(())
            })
            .unwrap_or(-1.0);
        let timer = (timer >= 0.0).then(|| Duration::from_millis(timer.ceil() as u64));
        // 等待异步结果时周期性检查（Promise 可能由其他线程的回复推动）。
        let pending = (!self.pending.is_empty()).then(|| Duration::from_millis(20));
        match (timer, pending) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// 累计脚本 CPU 时间；超过窗口预算时停止插件。
    fn account_cpu(&mut self, used: Duration) {
        if self.cpu_window.elapsed() >= CPU_WINDOW {
            self.cpu_window = Instant::now();
            self.cpu_used = Duration::ZERO;
        }
        self.cpu_used += used;
        let total = used.as_micros() as u64;
        let id = self.meta.id.clone();
        self.host.with_registry(|r| {
            if let Some(info) = r.plugins.get_mut(&id) {
                info.cpu_us = info.cpu_us.saturating_add(total);
            }
        });
        if self.cpu_used > CPU_BUDGET && self.halted.is_none() {
            self.halted = Some(if crate::is_en() {
                format!(
                    "Script exceeded {} s CPU budget within {} s window",
                    CPU_BUDGET.as_secs(),
                    CPU_WINDOW.as_secs()
                )
            } else {
                format!(
                    "{} 秒内脚本执行超过 {} 秒（CPU 预算）",
                    CPU_WINDOW.as_secs(),
                    CPU_BUDGET.as_secs()
                )
            });
        }
    }

    fn log(&self, level: LogLevel, text: String) {
        self.host
            .with_registry(|r| r.log(&self.meta.id, level, text));
    }

    /// 在时间片内执行一段脚本交互，并清空随后产生的 Promise 任务。
    fn run<R>(
        &mut self,
        slice: Duration,
        body: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<R>,
    ) -> Result<R, String> {
        if let Some(halt) = &self.halted {
            return Err(halt.clone());
        }
        self.clock.interrupted.set(false);
        self.clock.native.set(Duration::ZERO);
        let began = Instant::now();
        self.clock.deadline.set(Some(began + slice));
        let result = self.ctx.with(|ctx| match body(ctx.clone()) {
            Ok(value) => Ok(value),
            Err(rquickjs::Error::Exception) => Err(describe(ctx.catch())),
            Err(error) => Err(error.to_string()),
        });
        let mut job_error = None;
        while !self.clock.interrupted.get() {
            match self.rt.execute_pending_job() {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    job_error = Some(error.0.with(|ctx| describe(ctx.catch())));
                }
            }
        }
        self.clock.deadline.set(None);
        self.account_cpu(began.elapsed().saturating_sub(self.clock.native.get()));
        if let Some(error) = job_error {
            self.log(LogLevel::Error, error);
        }
        if self.clock.interrupted.get() {
            self.timeouts += 1;
            let id = self.meta.id.clone();
            let count = self.timeouts;
            self.host.with_registry(|r| {
                if let Some(info) = r.plugins.get_mut(&id) {
                    info.timeouts = count;
                }
                r.log(
                    &id,
                    LogLevel::Error,
                    if crate::is_en() {
                        format!(
                            "Script interrupted after {} ms (#{count})",
                            slice.as_millis()
                        )
                    } else {
                        format!(
                            "脚本执行超过 {} ms 被中断（第 {count} 次）",
                            slice.as_millis()
                        )
                    },
                );
            });
            if self.timeouts >= MAX_TIMEOUTS {
                self.halted = Some(if crate::is_en() {
                    format!("{MAX_TIMEOUTS} consecutive execution timeouts")
                } else {
                    format!("连续 {MAX_TIMEOUTS} 次执行超时")
                });
            }
            return Err(if crate::is_en() {
                format!("Script interrupted after {} ms", slice.as_millis())
            } else {
                format!("脚本执行超过 {} ms 被中断", slice.as_millis())
            });
        }
        if let Err(message) = &result {
            if message.contains("out of memory") {
                self.halted = Some(if crate::is_en() {
                    format!(
                        "Exceeded {} MiB memory limit",
                        self.meta.memory / 1024 / 1024
                    )
                } else {
                    format!("超过 {} MiB 内存上限", self.meta.memory / 1024 / 1024)
                });
            }
        }
        result
    }
}

fn install<'js>(
    ctx: &Ctx<'js>,
    host: Arc<HostShared>,
    meta: Arc<PluginMeta>,
    clock: Rc<Clock>,
    info: String,
) -> rquickjs::Result<()> {
    let api = Object::new(ctx.clone())?;
    {
        let host = host.clone();
        let meta = meta.clone();
        let clock = clock.clone();
        api.set(
            "call",
            Function::new(ctx.clone(), move |op: String, args: String| -> String {
                // 原生操作可能阻塞（工具、网络），期间不计入脚本时间片。
                let saved = clock.deadline.take();
                let started = Instant::now();
                let args: Value = serde_json::from_str(&args).unwrap_or(Value::Null);
                let result = host.op(&meta, &op, args, clock.in_filter.get());
                clock.native.set(clock.native.get() + started.elapsed());
                clock
                    .deadline
                    .set(saved.map(|deadline| deadline + started.elapsed()));
                match result {
                    Ok(value) => json!({"ok": true, "value": value}).to_string(),
                    Err(error) => json!({"ok": false, "error": error}).to_string(),
                }
            })?,
        )?;
    }
    {
        let host = host.clone();
        let id = meta.id.clone();
        api.set(
            "log",
            Function::new(ctx.clone(), move |level: i32, text: String| {
                let level = match level {
                    0 => LogLevel::Debug,
                    2 => LogLevel::Warn,
                    3 => LogLevel::Error,
                    _ => LogLevel::Info,
                };
                host.with_registry(|r| r.log(&id, level, text));
            })?,
        )?;
    }
    {
        let clock = clock.clone();
        api.set(
            "now",
            Function::new(ctx.clone(), move || {
                clock.start.elapsed().as_secs_f64() * 1000.0
            })?,
        )?;
    }
    api.set(
        "compile",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, source: String, filename: String| -> rquickjs::Result<Function<'js>> {
                let mut options = EvalOptions::default();
                options.strict = false;
                options.filename = Some(filename);
                ctx.eval_with_options(source, options)
            },
        )?,
    )?;
    ctx.globals().set("__host", api)?;
    ctx.globals().set("__plugin_info", info)?;
    Ok(())
}

fn report(
    host: &HostShared,
    plugin: &str,
    kind: Kind,
    name: &str,
    text: &str,
    reply: Option<Reply>,
) {
    let result = parse_result(text);
    if let Err(error) = &result {
        host.with_registry(|r| {
            r.log(
                plugin,
                LogLevel::Error,
                if name.is_empty() {
                    error.clone()
                } else if crate::is_en() {
                    format!("{} {name} failed: {error}", kind.wire())
                } else {
                    format!("{} {name} 失败：{error}", kind.wire())
                },
            )
        });
    }
    if let Some(reply) = reply {
        let _ = reply.send(result);
    }
}

fn parse_result(text: &str) -> Result<Value, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if value["ok"] == true {
        Ok(value["value"].take())
    } else {
        Err(value["error"]
            .as_str()
            .unwrap_or(crate::tr("插件处理失败", "Plugin call failed"))
            .to_owned())
    }
}

fn reject(job: Job, reason: &str) {
    if let Job::Dispatch {
        reply: Some(reply), ..
    } = job
    {
        let _ = reply.send(Err(reason.to_owned()));
    }
}

fn drain_with_error(rx: &Receiver<Job>, reason: &str) {
    while let Ok(job) = rx.try_recv() {
        reject(job, reason);
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).to_owned()
}

fn describe(value: rquickjs::Value<'_>) -> String {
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
