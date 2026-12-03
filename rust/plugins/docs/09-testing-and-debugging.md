# 09 测试与调试

## 命令行工具 inkcove-plugin

```text
cargo build -p mochi-plugin-host --bin inkcove-plugin     # 生成 target/debug/inkcove-plugin(.exe)
```

| 命令 | 作用 |
| --- | --- |
| `inkcove-plugin validate <目录>` | 校验清单；在临时工作区中激活插件；检查清单中声明的命令和 AI 工具是否都在 `activate` 中登记；打印插件日志 |
| `inkcove-plugin run <目录> [选项]` | 在无界面宿主中加载插件并执行一个动作，打印返回值、界面请求、状态栏与视图 |
| `inkcove-plugin package <目录> [输出.zip]` | 打包为可导入的 ZIP |
| `inkcove-plugin hooks` | 以 Markdown 输出全部钩子点与宿主操作 |
| `inkcove-plugin types` | 输出 `inkcove.d.ts` |

`run` 的选项：

| 选项 | 说明 |
| --- | --- |
| `--workspace <目录>` | 使用真实工作区（默认临时目录）。原生工具（文件、日程、多维表格、Git、设置……）真实执行 |
| `--command <id> [--args '<JSON 数组>']` | 执行命令并打印返回值 |
| `--event <名称> --payload '<JSON>'` | 广播事件 |
| `--filter <名称> --payload '<JSON>'` | 运行拦截链，打印结果与取消原因 |
| `--tool <名称> --payload '<JSON>'` | 以 AI 的方式调用插件工具（名称写清单里的短名） |
| `--view <id>` | 请求渲染视图并打印视图树 |
| `--wait <毫秒>` | 动作之后等待异步处理的时间，默认 800 |

示例：

```text
inkcove-plugin run plugins/examples/save-formatter --filter document.willSave --payload "{\"path\":\"a.md\",\"content\":\"标题   \"}"
拦截结果：{"path":"a.md","content":"标题\n"}

inkcove-plugin run plugins/examples/ai-toolkit --workspace D:\笔记 --tool document_outline --payload "{\"path\":\"周报.md\"}"
AI 工具返回：{"path":"周报.md","headings":[…]}
```

`run` 和 `validate` 中的插件都被视为已信任。命令行宿主没有窗口：`ui.*` 请求打印为“界面请求”，需要窗口的控制台工具返回“当前宿主不支持”。

## 在 Inkcove 中开发：开发者目录与热重载

把工程目录加入开发者目录后：

- 插件免信任直接加载，开发者目录中的同 id 插件优先于已安装版本；
- 宿主每 1.5 秒检查一次文件变化，变化后自动停用、重新读取清单并按需激活；
- 插件状态与日志在「设置 → 第三方插件」和 `plugins_manage runtime` / `logs` 中可见。

加入方式：让 Inkcove AI 调用 `plugins_manage`（`action: "develop"`，`data.path` 为绝对路径），或在应用设置中把 `app.plugins.developmentPaths` 设为 JSON 数组字符串，例如 `["D:\\dev\\my-plugin"]`。

## 日志

`console.log/info/warn/error/debug` 写入插件日志（每个插件保留最近 500 行）。宿主也会写入：激活耗时、激活失败的堆栈、未捕获的异常、超时与内存不足。错误堆栈中的位置形如 `my.plugin/main.js:12:5`，与源文件行号一致。

常见错误：

| 日志 | 原因与处理 |
| --- | --- |
| `插件缺少权限 workspace-read` | 在清单 `permissions` 中添加对应权限 |
| `…使用了 ES 模块语法` | 用 `module.exports` / `require`，或用 esbuild `--format=cjs` 打包 |
| `只能 require 插件包内的相对路径` | 第三方 npm 包需先打包进单个文件；Node 内置模块不可用 |
| `命令 x 必须以 <id>. 开头` | 命令 ID 加上插件 id 前缀 |
| `插件没有注册命令处理器` | 清单声明了命令但 `activate` 中没有 `inkcove.commands.register` |
| `拦截器中不能调用 tools.call` | 拦截器只能做快速的纯计算，数据请提前在事件中缓存 |
| `执行超时` / `超过内存上限` | 检查死循环、大数组；必要时调整 `limits`，或把工作拆成多次调用 |
| `需要信任` | 在设置页点击“信任”，或把工程目录加入开发者目录 |

## 单元测试

把业务逻辑写成不依赖 `inkcove` 的纯函数模块（见示例 `word-count/lib/count.js`），就可以用 Node 或任意 JS 测试框架直接测试：

```text
node -e "const { count } = require('./lib/count'); console.assert(count('你好 world').characters === 3)"
```

需要验证与宿主的交互时，用 `inkcove-plugin run` 写成脚本，在 CI 中检查输出。

## 宿主自身的测试

修改插件宿主（`crates/mochi-plugin-host`）时运行：

```text
cargo test -p mochi-plugin-host
```

测试覆盖激活、权限、拦截链、超时与内存限额、模块加载、视图、AI 工具、热重载，并保证：

- 本手册提到了每一个钩子、宿主操作、内置命令与权限（`documentation_covers_every_hook_and_op`）；
- `plugins/examples` 中的每个示例都能校验、激活、登记全部贡献并渲染全部视图（`bundled_examples_validate_and_activate`）。
