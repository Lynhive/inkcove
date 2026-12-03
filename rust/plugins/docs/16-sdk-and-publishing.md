# 16 SDK、打包与发布

## `inkcove-plugin` 命令行

`inkcove-plugin` 随 Inkcove 源码构建（`cargo build -p mochi-plugin-host --bin inkcove-plugin`）。它使用与 Inkcove 相同的插件宿主实现；命令行中的 `ui.*` 请求会打印为“界面请求”，需要窗口的控制台工具返回“当前宿主不支持”。

| 命令 | 作用 |
| --- | --- |
| `new <目录> [--template basic\|view\|ai-agent\|service\|theme] [--id] [--name]` | 生成工程：清单、入口、`inkcove.d.ts`、`jsconfig.json`、示例测试 |
| `dev <目录> [--workspace <目录>] [--trace]` | 无界面开发模式：激活插件、实时输出日志，文件变化后热重载；`--trace` 打印每个宿主操作及耗时 |
| `run <目录> --command <id> [--args JSON] \| --event <名> \| --filter <钩子> \| --tool <名> \| --view <id> [--payload JSON]` | 触发一次命令、事件、拦截器、AI 工具或视图渲染并打印结果 |
| `test <目录> [--json]` | 运行 `test/*.test.json` 中的用例 |
| `profile <目录> [--command <id> \| --filter <钩子>] [--iterations N] [--payload JSON]` | 激活耗时、每次调用的 p50 / p95、脚本 CPU 与宿主操作用量 |
| `validate <目录>` | 校验清单（与安装时相同的规则） |
| `doctor <目录>` | 全面体检：清单、API 版本与提案、弃用用法、未登记的贡献、权限与能力范围 |
| `migrate <目录> [--write]` | 把弃用 API 改写为替代写法（默认只显示差异） |
| `keygen <发布者> [输出文件]` | 生成 Ed25519 发布者密钥 |
| `pack <目录> [输出文件] [--key <密钥文件>]` | 打成 `.inkcove-plugin` 包，可选签名 |
| `verify <包> [--trust <发布者>=<公钥>]…` | 核对校验和与签名 |
| `publish <包> <仓库目录> [--name <仓库名>]` | 把包加入仓库目录并更新 `index.json` |
| `package <目录> [输出 zip]` | 旧格式 zip（兼容 1.x 安装方式） |
| `audit <工作区> <插件 id> [--limit N]` | 查看插件的审计日志 |
| `hooks` / `api` / `types` | 打印钩子与宿主操作表、API 版本与提案、TypeScript 声明 |
| `completions <bash\|powershell>` | 生成命令补全脚本 |

## 自动补全与类型

`inkcove-plugin new` 会把 `inkcove.d.ts` 复制到工程并生成 `jsconfig.json`，VS Code 等编辑器即可为 `inkcove.*` 提供补全、悬停文档与参数检查。声明中的钩子名是字面量联合类型，写错钩子名会直接标红。`inkcove-plugin types > inkcove.d.ts` 可以随时更新到当前宿主的版本。

## 测试文件

`test/basic.test.json`：

```json
{
  "files": { "笔记.md": "# 标题\n正文" },
  "cases": [
    { "name": "命令返回字数", "command": "acme.count", "expect": { "words": 2 } },
    { "name": "保存前去掉行尾空格", "filter": "document.willSave",
      "payload": { "path": "笔记.md", "content": "a  \n" }, "expect": { "content": "a\n" } },
    { "name": "AI 工具", "tool": "outline", "payload": { "path": "笔记.md" }, "expectContains": "标题" },
    { "name": "格式化服务", "service": "formatter/md", "payload": { "path": "a.md", "content": "x" }, "expect": "x\n" },
    { "name": "拒绝危险命令", "filter": "ai.tool.willExecute",
      "payload": { "name": "shell_run", "args": { "command": "rm -rf /" } }, "expect": { "decision": "deny" } },
    { "name": "取消", "filter": "command.willExecute", "payload": { "id": "mochi.newFile" }, "cancelled": true },
    { "name": "触发事件", "event": "workspace.opened" },
    { "name": "检查输出文件", "file": "输出.md", "expectContains": "完成" }
  ]
}
```

每个测试文件在独立的临时工作区和插件宿主中运行；`files` 是相对路径到 UTF-8 文件内容的映射，运行前写入该工作区。同一文件中的 `cases` 按数组顺序执行，并共享工作区和宿主，因此可以检查插件存储在重载前后的数据；不同测试文件互相隔离。每个文件至少需要一个 `cases` 项；缺失或空数组会让测试失败。

用例可指定一种操作：`command`、`filter`、`tool`、`service`（`<服务>/<id>`）、`invoke`（`<导出函数>`）、`event`、`view` 或 `file`（读取工作区文件）。`payload` 是传给 filter、tool、service 或 event 的 JSON 数据；`args` 是传给 command 或 invoke 的参数，数组中的每项作为一个参数；`wait` 是 event 和 file 操作等待的毫秒数。

视图操作使用 `view` 指定视图 ID。`viewAction` 是 `{ "action": "动作 ID", "value": JSON 值 }`，测试会调用真实视图动作并等待动作完成后的视图重渲染，再检查结果。`reload: true` 会通过插件宿主重新加载插件；可与 `view` 一起使用，以检查重新激活后的界面和插件存储。

```json
{
  "files": {},
  "cases": [
    { "name": "添加后查看条目", "view": "panel",
      "viewAction": { "action": "add", "value": { "draft": "示例条目" } },
      "expectContains": "示例条目", "expect": { "children": [
        { "type": "form" },
        { "type": "column", "children": [{ "type": "row", "children": [
          { "type": "text", "text": "示例条目" },
          { "type": "button", "id": "remove", "label": "删除", "value": 0 }
        ] }] },
        { "type": "text", "text": "共 1 条" }
      ] } },
    { "name": "空输入不增加条目", "view": "panel",
      "viewAction": { "action": "add", "value": { "draft": "   " } },
      "expectContains": "示例条目", "expect": { "children": [
        { "type": "form" },
        { "type": "column", "children": [{ "type": "row", "children": [
          { "type": "text", "text": "示例条目" },
          { "type": "button", "id": "remove", "label": "删除", "value": 0 }
        ] }] },
        { "type": "text", "text": "共 1 条" }
      ] } },
    { "name": "重载后条目仍在", "reload": true, "view": "panel", "expectContains": "示例条目" },
    { "name": "删除后列表为空", "view": "panel",
      "viewAction": { "action": "remove", "value": 0 }, "expectContains": "共 0 条" }
  ]
}
```

断言字段：`expect`（递归子集匹配：对象只比较列出的字段，数组长度必须相同）、`expectContains`、`expectError`、`cancelled`。`inkcove-plugin test --json` 的 `passed` 根据实际用例动态计算；没有用例时为 `false`。

## `.inkcove-plugin` 包格式

新包使用 `.inkcove-plugin` 扩展名，安装时也接受旧版 `.mochi-plugin` 包。包内容是 ZIP：

```text
manifest.json            插件清单（包根目录）
main.js …                插件文件
META-INF/checksums.json  { "format": 1, "files": { "<相对路径>": "<sha256>" } }
META-INF/signature.json  可选：{ "publisher", "publicKey", "signature" }（Ed25519，签名对象是 checksums.json 的原始字节）
```

安装时逐个核对校验和（多出或缺少文件都拒绝）；有签名则验证签名。用户可以在「设置 → 自定义 → 脚本安全」中开启“只安装已签名的插件包”：此时只接受受信发布者的签名包。受信发布者来自已配置的私有仓库，或此前在本机安装过其签名包的发布者（首次安装时记下公钥，之后同名发布者换了公钥的包一律拒绝）。

在插件工程的上一级目录运行。私钥保存在该目录，打包时只读取 `my-plugin/` 中的插件文件。

```powershell
inkcove-plugin keygen acme                       # acme.publisher.json：私钥，切勿提交
inkcove-plugin pack ./my-plugin ./release.inkcove-plugin --key acme.publisher.json
$publicKey = (Get-Content -Raw acme.publisher.json | ConvertFrom-Json).publicKey
inkcove-plugin verify ./release.inkcove-plugin --trust "acme=$publicKey"
```

安装：在「设置 → 插件」中点击导入按钮选择 `.inkcove-plugin` 文件。安装结果显示签名状态；代码插件安装后需要在列表中确认信任。

## 依赖、更新与回滚

- 清单 `dependencies`（`id → 版本要求`）在安装时检查，缺少或版本不符会拒绝并说明。
- 每次更新前，旧版本备份到 `.mochi/plugins/.backup/<id>/`（保留最近几个版本）；插件行“管理”菜单中的“回滚到 v…”恢复上一个版本。
- 更新改变内容指纹，插件需要重新信任；新增的权限会单独列出（第 15 章）。

## 私有插件仓库

仓库就是一个 `index.json` 加若干包，可以放在 HTTPS 服务器、共享盘或 Git 仓库中：

```json
{
  "schemaVersion": 1,
  "name": "团队插件",
  "plugins": [
    { "id": "acme.review", "name": "审稿", "version": "1.2.0", "package": "acme.review-1.2.0.inkcove-plugin",
      "sha256": "…", "publisher": "acme", "publicKey": "…" }
  ]
}
```

```sh
inkcove-plugin publish acme.review-1.2.0.inkcove-plugin \\fileserver\inkcove-plugins --name 团队插件
```

在「设置 → 自定义 → 脚本安全 → 私有插件仓库」（`app.plugins.registries`）中每行填一个仓库地址（HTTPS 的 `index.json` 或本地目录）。「设置 → 插件」任一插件的“管理”菜单中的“仓库与更新”会列出可安装的插件和已安装插件的新版本。下载的包按 `sha256` 与签名核对后才安装。

## 让 AI 写插件

`plugins_manage` 提供 `scaffold`、`validate`、`test`、`doctor`、`migrate`、`install-dev` 和 `logs` 等插件开发操作。可使用 Inkcove AI 的“插件创作”Skill 调用这些工具。
