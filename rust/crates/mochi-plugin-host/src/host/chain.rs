//! 拦截链与中间件：`before` / `after` / `around` / `onError`。
//!
//! - 顺序确定：按优先级从高到低，同优先级按插件 id 排序；`after` 阶段按相反顺序执行（洋葱模型）。
//! - `around`（提案 `hooksAround`）由插件在自己的线程上调用 `next()`，宿主经内部操作
//!   `hooks.next` 继续执行链的剩余部分并把结果交回；不调用 `next()` 即短路其余插件。
//! - 只合并钩子声明为可修改（`*`）且类型一致的字段；多个插件改写同一字段时记录冲突，
//!   后执行者生效。
//! - 拦截器失败或超时只跳过该插件，并广播 `hook.failed`。
use super::*;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub plugin: String,
    pub priority: i32,
    pub around: bool,
}

pub(super) struct ChainState {
    name: String,
    cancellable: bool,
    mutable: Vec<String>,
    candidates: Vec<Candidate>,
    deadline: Instant,
    /// 字段 → 最近改写它的插件。
    writers: BTreeMap<String, String>,
    conflicts: Vec<String>,
    /// 每个位置收到的载荷（around 调用 next 时据此计算它在 next 之前的改动）。
    received: HashMap<usize, Value>,
    /// around 位置 → next() 返回的内层结果。
    inner: HashMap<usize, Value>,
    continued: BTreeSet<usize>,
    /// 声明了 after 阶段的位置。
    afters: BTreeSet<usize>,
}

pub(super) type ChainRef = Arc<Mutex<ChainState>>;

fn lock(chain: &ChainRef) -> std::sync::MutexGuard<'_, ChainState> {
    chain.lock().unwrap_or_else(|e| e.into_inner())
}

impl HostShared {
    pub(super) fn permitted(info: &PluginInfo, name: &str) -> bool {
        match catalog::hook(name).and_then(|h| h.permission.as_ref()) {
            Some(permission) => info.has(permission),
            None => true,
        }
    }

    pub(super) fn filter_candidates(&self, name: &str, origin: Option<&str>) -> Vec<Candidate> {
        self.registry
            .lock()
            .map(|r| {
                let mut out: Vec<Candidate> = r
                    .interceptors
                    .iter()
                    .filter(|i| i.hook == name)
                    .map(|i| Candidate {
                        plugin: i.plugin.clone(),
                        priority: i.priority,
                        around: i.phases.iter().any(|p| p == "around"),
                    })
                    .collect();
                for plugin in r.plugins.values() {
                    // 仍在激活中的插件也算：拦截任务会排队到激活完成之后，
                    // 避免工作区刚打开时的第一次保存漏过拦截器。
                    if matches!(
                        plugin.state,
                        PluginState::Inactive | PluginState::Activating
                    ) && Self::activation_events(&plugin.manifest)
                        .iter()
                        .any(|e| e.strip_prefix("onHook:") == Some(name))
                        && !out.iter().any(|c| c.plugin == plugin.id)
                    {
                        out.push(Candidate {
                            plugin: plugin.id.clone(),
                            priority: 0,
                            around: false,
                        });
                    }
                }
                out.retain(|c| {
                    Some(c.plugin.as_str()) != origin
                        && r.plugins.get(&c.plugin).is_some_and(|p| {
                            Self::permitted(p, name)
                                && matches!(
                                    p.state,
                                    PluginState::Active
                                        | PluginState::Activating
                                        | PluginState::Inactive
                                )
                        })
                });
                out.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.plugin.cmp(&b.plugin)));
                out
            })
            .unwrap_or_default()
    }

    pub(super) fn filter(
        self: &Arc<Self>,
        name: &str,
        payload: Value,
        origin: Option<&str>,
    ) -> FilterOutcome {
        let unchanged = |payload| FilterOutcome {
            payload,
            cancelled: None,
            conflicts: Vec::new(),
        };
        let Some(spec) = catalog::hook(name).filter(|h| h.kind == HookKind::Filter) else {
            return unchanged(payload);
        };
        let candidates = self.filter_candidates(name, origin);
        if candidates.is_empty() {
            return unchanged(payload);
        }
        let token = self.chain_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let chain: ChainRef = Arc::new(Mutex::new(ChainState {
            name: name.to_owned(),
            cancellable: spec.cancellable,
            mutable: mutable_fields(spec.payload),
            candidates,
            deadline: Instant::now() + FILTER_CHAIN_BUDGET,
            writers: BTreeMap::new(),
            conflicts: Vec::new(),
            received: HashMap::new(),
            inner: HashMap::new(),
            continued: BTreeSet::new(),
            afters: BTreeSet::new(),
        }));
        self.chains
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(token, chain.clone());
        let (mut current, mut cancelled) = self.run_chain(token, &chain, 0, payload);
        if cancelled.is_none() {
            let afters: Vec<usize> = lock(&chain).afters.iter().rev().copied().collect();
            for index in afters {
                let (plugin, deadline) = {
                    let c = lock(&chain);
                    (c.candidates[index].plugin.clone(), c.deadline)
                };
                if Instant::now() >= deadline {
                    self.chain_over_budget(name);
                    break;
                }
                let request = json!({ "phase": "after", "payload": current });
                match self.dispatch_filter(
                    &plugin,
                    name,
                    request,
                    FILTER_SLICE + Duration::from_millis(150),
                ) {
                    Ok(result) => {
                        current = self.merge_tracked(&chain, &plugin, &current, &result);
                        if spec.cancellable {
                            if let Some(reason) = result.get("cancelled").and_then(Value::as_str) {
                                cancelled = Some((plugin, reason.to_owned()));
                                break;
                            }
                        }
                    }
                    Err(error) => self.hook_failed(name, &plugin, &error),
                }
            }
        }
        self.chains
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&token);
        let conflicts = lock(&chain).conflicts.clone();
        if !conflicts.is_empty() {
            self.with_registry(|r| {
                r.log(
                    "host",
                    LogLevel::Warn,
                    if crate::is_en() { format!("Multiple plugins modified the same field in {name} chain (last wins): {}", conflicts.join("; ")) } else { format!("{name} 拦截链中多个插件改写了同一字段（后执行者生效）：{}", conflicts.join("；")) },
                )
            });
        }
        FilterOutcome {
            payload: current,
            cancelled,
            conflicts,
        }
    }

    fn chain_over_budget(&self, name: &str) {
        self.with_registry(|r| {
            r.log(
                "host",
                LogLevel::Warn,
                if crate::is_en() {
                    format!(
                        "{name} filter chain exceeded {} ms; skipping remaining plugins",
                        FILTER_CHAIN_BUDGET.as_millis()
                    )
                } else {
                    format!(
                        "{name} 拦截链超过 {} ms，跳过其余插件",
                        FILTER_CHAIN_BUDGET.as_millis()
                    )
                },
            )
        });
    }

    /// 从 `start` 开始执行 before / around 阶段。
    fn run_chain(
        self: &Arc<Self>,
        token: u64,
        chain: &ChainRef,
        start: usize,
        mut current: Value,
    ) -> (Value, Option<(String, String)>) {
        let (name, len, cancellable) = {
            let c = lock(chain);
            (c.name.clone(), c.candidates.len(), c.cancellable)
        };
        for index in start..len {
            let (plugin, around, deadline) = {
                let c = lock(chain);
                let candidate = &c.candidates[index];
                (candidate.plugin.clone(), candidate.around, c.deadline)
            };
            let now = Instant::now();
            if now >= deadline {
                self.chain_over_budget(&name);
                break;
            }
            let fresh = self.with_registry(|r| r.state(&plugin) != Some(PluginState::Active));
            let wait = if around || fresh {
                // around 包裹链的剩余部分；首次调用可能包含激活时间。
                deadline.saturating_duration_since(now)
                    + FILTER_SLICE
                    + if fresh {
                        Duration::from_secs(3)
                    } else {
                        Duration::from_millis(150)
                    }
            } else {
                FILTER_SLICE + Duration::from_millis(150)
            };
            lock(chain).received.insert(index, current.clone());
            let request = json!({
                "phase": "before",
                "payload": current,
                "chain": token,
                "index": index,
            });
            match self.dispatch_filter(&plugin, &name, request, wait) {
                Ok(result) => {
                    let base = lock(chain)
                        .inner
                        .remove(&index)
                        .unwrap_or_else(|| current.clone());
                    current = self.merge_tracked(chain, &plugin, &base, &result);
                    if result.get("hasAfter").and_then(Value::as_bool) == Some(true) {
                        lock(chain).afters.insert(index);
                    }
                    if cancellable {
                        if let Some(reason) = result.get("cancelled").and_then(Value::as_str) {
                            let by = result
                                .get("cancelledBy")
                                .and_then(Value::as_str)
                                .unwrap_or(&plugin)
                                .to_owned();
                            return (current, Some((by, reason.to_owned())));
                        }
                    }
                    if result.get("around").and_then(Value::as_bool) == Some(true) {
                        // 剩余部分已由 next() 执行，或被 around 有意短路。
                        return (current, None);
                    }
                }
                Err(error) => self.hook_failed(&name, &plugin, &error),
            }
        }
        (current, None)
    }

    /// 内部操作 `hooks.next`：around 中间件继续执行链的剩余部分。
    pub(super) fn hooks_next(
        self: &Arc<Self>,
        meta: &PluginMeta,
        args: &Value,
    ) -> Result<Value, String> {
        let token = args
            .get("chain")
            .and_then(Value::as_u64)
            .ok_or(crate::tr("缺少拦截链标识", "Missing filter chain ID"))?;
        let index = args
            .get("index")
            .and_then(Value::as_u64)
            .ok_or(crate::tr("缺少拦截链位置", "Missing filter chain index"))?
            as usize;
        let chain = self
            .chains
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&token)
            .cloned()
            .ok_or(crate::tr(
                "拦截链已经结束；next() 只能在 around 返回之前调用",
                "Filter chain has ended; next() may only be called before around returns",
            ))?;
        let received = {
            let mut c = lock(&chain);
            if c.candidates.get(index).map(|x| x.plugin.as_str()) != Some(meta.id.as_str()) {
                return Err(crate::tr(
                    "只能继续自己所在位置的拦截链",
                    "Can only advance the filter chain at your own slot",
                )
                .into());
            }
            if !c.continued.insert(index) {
                return Err(
                    crate::tr("next() 只能调用一次", "next() may only be called once").into(),
                );
            }
            c.received.get(&index).cloned().unwrap_or(Value::Null)
        };
        let candidate = json!({ "payload": args.get("payload").cloned().unwrap_or(Value::Null) });
        let merged = self.merge_tracked(&chain, &meta.id, &received, &candidate);
        let (result, cancelled) = self.run_chain(token, &chain, index + 1, merged);
        lock(&chain).inner.insert(index, result.clone());
        Ok(json!({
            "payload": result,
            "cancelled": cancelled.map(|(plugin, reason)| json!([plugin, reason])),
        }))
    }

    fn dispatch_filter(
        self: &Arc<Self>,
        plugin: &str,
        name: &str,
        request: Value,
        wait: Duration,
    ) -> Result<Value, String> {
        let tx = self.sender(plugin, 0)?;
        let (reply, rx) = channel();
        tx.send(Job::Dispatch {
            kind: Kind::Filter,
            name: name.to_owned(),
            payload: request,
            reply: Some(reply),
            wait: FILTER_SLICE,
        })
        .map_err(|_| {
            if crate::is_en() {
                format!("Plugin {plugin} has stopped")
            } else {
                format!("插件 {plugin} 已停止")
            }
        })?;
        rx.recv_timeout(wait).map_err(|_| {
            if crate::is_en() {
                format!("Timed out ({} ms); skipped", wait.as_millis())
            } else {
                format!("超时（{} ms），已跳过", wait.as_millis())
            }
        })?
    }

    /// 合并一个插件的结果并记录字段冲突。
    fn merge_tracked(&self, chain: &ChainRef, plugin: &str, base: &Value, result: &Value) -> Value {
        let mut c = lock(chain);
        let candidate = result.get("payload").cloned().unwrap_or(Value::Null);
        let merged = merge_payload(base, candidate, &c.mutable);
        let changed: Vec<String> = c
            .mutable
            .iter()
            .filter(|field| merged.get(field.as_str()) != base.get(field.as_str()))
            .cloned()
            .collect();
        for field in changed {
            if let Some(previous) = c.writers.insert(field.clone(), plugin.to_owned()) {
                if previous != plugin {
                    let note = format!("{field}：{previous} → {plugin}");
                    if !c.conflicts.contains(&note) {
                        c.conflicts.push(note);
                    }
                }
            }
        }
        merged
    }

    fn hook_failed(self: &Arc<Self>, name: &str, plugin: &str, error: &str) {
        self.with_registry(|r| {
            r.log(
                plugin,
                LogLevel::Error,
                if crate::is_en() {
                    format!("Filter {name} failed: {error}")
                } else {
                    format!("拦截器 {name} 失败：{error}")
                },
            )
        });
        let error: String = mochi_core::text_util::truncate_chars(error, 500).to_owned();
        self.emit(
            "hook.failed",
            json!({ "hook": name, "plugin": plugin, "error": error }),
            Some(plugin),
        );
    }
}
