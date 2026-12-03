# 11 扩展宿主本身（源码级定制）

插件 API 覆盖了 Inkcove 的命令、事件、文档、界面和可调用的原生工具。当你需要的扩展点还不存在时，Inkcove 是开源的：在 Rust 源码中加一个钩子点、宿主操作或内置命令，所有插件就都能用上。宿主的设计让这类改动很小，并且由测试强制保持文档、类型声明和 AI Skill 同步。

> 原生代码无法在运行时由插件替换或打补丁，这是有意设置的安全边界。“源码级定制”指的是修改 Inkcove 源码并构建自有版本，或将扩展点贡献回上游。

## 新增一个钩子点

以“导出完成后通知插件”为例。

**1. 登记**：在 `crates/mochi-plugin-host/src/catalog.rs` 的 `HOOKS` 中添加一项：

```rust
HookSpec {
    name: "document.exported",
    kind: HookKind::Event,
    permission: Some(Permission::WorkspaceRead),
    cancellable: false,
    payload: "path: string, target: string, format: string",
    description: "文档导出完成。",
},
```

拦截器钩子用 `HookKind::Filter`，载荷中可修改的字段写成 `*字段名`；允许取消时 `cancellable: true`。

**2. 调用**：在应用中动作发生的位置调用一次：

```rust
// 事件：异步投递，不等待
self.plugin_emit("document.exported", serde_json::json!({ "path": path, "target": target, "format": "pdf" }));

// 拦截器：同步执行，采纳可修改字段
if let Some(host) = self.plugin_host() {
    let outcome = host.filter("document.willExport", serde_json::json!({ "path": path, "options": options }));
    if let Some((plugin, reason)) = outcome.cancelled { /* 告诉用户并放弃动作 */ }
    let options = outcome.payload["options"].clone();
}
```

`plugin_emit` / `plugin_host` 定义在 `crates/mochi-app/src/app/plugin_runtime.rs`。在界面线程调用拦截器是安全的：宿主保证整条链在 1200 ms 内返回，并禁止拦截器调用可能回到界面线程的操作。

**3. 同步文档与类型**：

- `plugins/sdk/inkcove.d.ts` 的 `HookPayloads` 中加入 `'document.exported': { … }`（拦截器同时加入 `FilterHook`）；
- 本手册 [05](05-hooks-and-events.md) 的表格（可用 `inkcove-plugin hooks` 重新生成）；
- AI Skill `crates/mochi-core/assets/plugin-development-guide.md` 的钩子清单。

`cargo test -p mochi-plugin-host` 会在任何一处遗漏时失败。

## 新增一个宿主操作

当插件需要一种原生工具无法表达的能力时（通常与界面有关）：

1. 在 `catalog::OPS` 登记 `OpSpec`：操作名、所需权限、是否在拦截器中禁用（可能阻塞或回到界面线程的必须禁用）。
2. 在 `HostShared::op`（`host.rs`）中实现。需要界面线程执行的动作，新增一个 `UiRequest` 变体并用 `self.post(...)` 投递，然后在 `plugin_runtime.rs` 的 `handle_plugin_request` 中处理。
3. 在 `prelude.js` 中把它包装成 `inkcove.*` 上的友好 API（同步操作用 `call`，异步用 `acall`）。
4. 更新 `inkcove.d.ts`、[04 API 参考](04-api-reference.md) 与 AI Skill。

宿主未登记的操作会被拒绝，所以运行库无法绕过 `OPS`。

## 优先考虑原生工具

如果新能力不依赖界面（读写某种数据、调用某个服务），更好的做法是把它实现为**原生工具**（`crates/mochi-core/src/ai_engine/ai/tools/`）。这样它同时提供给 Inkcove AI 和所有插件（经 `inkcove.tools.call`），并自动获得统一的权限检查、审批提案与备份机制。插件 API 无需任何改动。

## 新增内置命令

1. 在 `catalog::BUILTIN_COMMANDS` 添加 `("mochi.xxx", "说明")`；
2. 在 `crates/mochi-app/src/app/plugin_runtime.rs` 的 `BUILTIN_ACTIONS` 中映射到 `CommandAction`（或像 `mochi.save` 一样在 `handle_plugin_request` 中特殊处理）；
3. 更新 `inkcove.d.ts` 的 `BuiltinCommand` 与 [04](04-api-reference.md) 中的列表。

## 新增界面插槽或视图节点

- 视图节点在 `crates/mochi-app/src/ui/plugin_view.rs` 中绘制。新增节点类型时同时处理布局高度、绘制与命中区域，并在 `inkcove.d.ts` 的 `ViewNode` 中声明。
- 插槽由 `mochi_core::plugins::PluginSlot` 定义，应用在 `App::plugin_slots()` 中统一读取。

## 提交上游

改动扩展点属于公共 API 变更：在 PR 中说明使用场景、载荷字段与权限选择理由；字段一经发布不应删除或改变含义（可以新增）。
