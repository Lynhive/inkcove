# 02 快速开始

## 1. 建立工程

任意位置新建文件夹 `my-first-plugin/`，放两个文件：

```json
// manifest.json
{
  "manifestVersion": 3,
  "id": "me.first-plugin",
  "name": "我的第一个插件",
  "version": "0.1.0",
  "main": "main.js",
  "permissions": ["workspace-read"],
  "contributes": {
    "commands": [
      { "id": "me.first-plugin.countFiles", "title": "统计当前文件夹的文件数", "category": "我的插件" }
    ],
    "keybindings": [
      { "command": "me.first-plugin.countFiles", "key": "Ctrl+Alt+F" }
    ]
  }
}
```

```js
// main.js
exports.activate = (context) => {
  context.subscriptions.push(
    inkcove.commands.register('me.first-plugin.countFiles', async () => {
      const { children } = await inkcove.workspace.list(); // 不传路径即工作区根目录
      const count = children.length;
      inkcove.ui.showInformationMessage(`工作区根目录有 ${count} 个条目`);
      return count;
    }),
  );
};
```

要点：

- `id` 只能含 ASCII 字母、数字、`.`、`_`、`-`；命令 ID 必须以 `<插件 id>.` 开头。
- 入口是 **CommonJS**：用 `exports.activate` / `module.exports`，不能用 `import` / `export`。
- 注册函数返回 Disposable，放进 `context.subscriptions`，停用时自动释放。

## 2. 在命令行中试运行

仓库自带开发工具 `inkcove-plugin`（`cargo build -p mochi-plugin-host --bin inkcove-plugin`）：

```text
inkcove-plugin validate my-first-plugin
inkcove-plugin run my-first-plugin --workspace D:\我的笔记 --command me.first-plugin.countFiles
```

`run` 在无界面宿主中加载插件，使用真实的原生工具，界面请求打印到终端。更多见 [09 测试与调试](09-testing-and-debugging.md)。

## 3. 在 Inkcove 中热重载开发

把工程目录加入开发者目录（二选一）：

- 让 Inkcove AI 执行：“把 D:\dev\my-first-plugin 加入插件开发者目录”（控制台工具 `plugins_manage` 的 `develop` 操作）；
- 或在应用设置文件中设置 `app.plugins.developmentPaths` 为目录数组（JSON 字符串）。

开发者目录中的插件**免信任确认**直接加载，文件保存后约 1.5 秒自动重载。按 `Ctrl+Shift+P` 打开命令面板即可看到你的命令；`Ctrl+Alt+F` 直接执行。

## 4. 打包与安装

```text
inkcove-plugin package my-first-plugin            # 生成 me.first-plugin-0.1.0.zip
```

或在「设置 → 第三方插件」点击“打包插件工程”。分发 ZIP 后，用户在同一页面点击“导入原生 ZIP”安装到工作区。代码插件导入后显示“需要信任”，用户点击“信任”后才会运行；插件内容（任何文件）变化后需要重新信任。

## 5. 使用 TypeScript（可选）

```powershell
npm i -D esbuild typescript
New-Item -ItemType Directory -Force src | Out-Null
inkcove-plugin types | Set-Content -Encoding utf8 src/inkcove.d.ts
npx esbuild src/main.ts --bundle --format=cjs --platform=neutral --target=es2020 --outfile=main.js
```

仓库中也包含可直接复制的 [SDK 类型声明](../sdk/inkcove.d.ts)。

`--bundle` 会把 npm 依赖合并进 `main.js`。注意依赖不能使用 Node 内置模块（`fs`、`path`、`http`……），它们在沙箱中不存在。

## 下一步

- 看 [`plugins/examples`](../examples) 中的五个示例；
- 查 [05 钩子与事件](05-hooks-and-events.md) 了解可以响应哪些时机；
- 查 [04 API 参考](04-api-reference.md) 了解可以调用哪些能力。
