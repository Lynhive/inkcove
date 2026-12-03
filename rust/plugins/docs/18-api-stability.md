# 18 API 稳定性契约

插件 API 有版本号（当前见 `inkcove.api.version`，或 `inkcove-plugin api`）。每个钩子、宿主操作与服务都标注稳定性：

| 分类 | 含义 |
| --- | --- |
| Stable | 正式支持；遵循语义化版本，同一主版本内不做破坏性修改 |
| Proposed | 实验性能力；插件必须在清单 `enabledApiProposals` 中显式启用，可能在次版本中变化 |
| Internal | 运行库内部使用；插件代码无法直接调用（原生桥在插件代码运行前就被收回） |
| Deprecated | 计划移除；仍可使用但会记录警告，并给出替代方案与移除版本 |

第 05 章的钩子表与宿主操作表都有“稳定性”一列，由 `catalog.rs` 生成。

## 声明兼容的版本

```json
"engines": { "inkcove": ">=1.4.0", "inkcoveApi": "^1.2.0" },
"enabledApiProposals": ["aiRun", "hooksAround"]
```

宿主在**激活前**执行校验：若 API 版本不满足、启用了未知提案或使用了已移除的 API，将直接拒绝加载并在插件列表中说明原因，避免到运行时才出错。运行时可通过 `inkcove.api.proposals` 查看已启用的提案。

## 当前提案

| 提案 | 内容 |
| --- | --- |
| `aiRun` | `inkcove.ai.run`：在插件中无界面运行 Inkcove AI Agent（第 14 章） |
| `hooksAround` | `inkcove.hooks.use` 的 `around` 中间件（第 13 章） |

未启用提案就调用相应 API 会得到“… 是实验性 API，需要在 manifest.json 的 enabledApiProposals 中启用 …”的错误。

## 弃用

| 旧写法 | 替代 | 弃用于 | 移除于 |
| --- | --- | --- | --- |
| `inkcove.ui.refreshView(id)` | `inkcove.ui.refresh(id)`，或视图句柄的 `view.refresh()` | 1.2.0 | 2.0.0 |
| `inkcove.hooks.intercept(name, fn, opts)` | `inkcove.hooks.use(name, { before: fn, priority })` | 1.2.0 | 2.0.0 |

加载插件时宿主扫描源码中的弃用用法，写入插件日志（文件与行号）；`inkcove-plugin doctor` 列出全部用法，`inkcove-plugin migrate --write` 自动改写。到达移除版本后仍使用旧写法的插件不会被加载。

## 承诺

1. Stable API 在同一主版本内只增不改：新增字段、新增钩子、新增可选参数都不算破坏性修改。
2. 钩子载荷中标 `*` 的可写字段不会变为只读；可取消的钩子不会变为不可取消。
3. 新的权限要求只加在新 API 上，不会追加到已有 API。
4. 提案可能在次版本中改变或撤回；依赖提案的插件应锁定 `engines.inkcoveApi` 的次版本（如 `~1.2`）。
5. 弃用到移除之间至少隔一个主版本。

## 宿主开发者

在 `catalog.rs` 新增钩子或宿主操作时必须填写 `stability`。新能力通常先以 `Stability::Proposed("名称")` 发布并登记到 `mochi_core::plugins::api::PROPOSALS`；弃用时登记到 `DEPRECATIONS`，运行库与迁移工具会自动识别。宿主测试保证每个钩子、操作、服务都出现在本手册、`inkcove.d.ts` 与 AI Skill 指南中。
