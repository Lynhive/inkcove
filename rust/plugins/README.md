# Inkcove 插件

Inkcove 支持两类第三方插件，都以 ZIP 包分发、安装到工作区 `.mochi/plugins/<id>`：

| 类型 | 清单 | 能力 |
| --- | --- | --- |
| **代码插件** | `manifestVersion: 3` + `main` | JavaScript（QuickJS 沙箱）：命令、快捷键、事件与拦截器、状态栏、声明式视图、可调用的原生工具、AI 工具与 Skill |
| 声明式插件 | `manifestVersion: 2` | 只有 JSON：导航入口与静态界面，不执行代码 |

Inkcove 不嵌入浏览器，也不加载 HTML / iframe / Electron 插件。代码插件运行在内存受限的 QuickJS 隔离线程中，界面由宿主用原生控件绘制。

**开发手册：[`docs/`](docs/README.md)**（架构、快速开始、清单、API、钩子、界面、AI、安全、调试、最佳实践、扩展宿主）
**示例：[`examples/`](examples)**　**TypeScript 声明：[`sdk/inkcove.d.ts`](sdk/inkcove.d.ts)**

## 三十秒示例

```json
// manifest.json
{
  "manifestVersion": 3,
  "id": "me.hello",
  "name": "你好",
  "version": "1.0.0",
  "main": "main.js",
  "contributes": {
    "commands": [{ "id": "me.hello.say", "title": "说你好" }],
    "keybindings": [{ "command": "me.hello.say", "key": "Ctrl+Alt+H" }]
  }
}
```

```js
// main.js
exports.activate = (context) => {
  context.subscriptions.push(
    inkcove.commands.register('me.hello.say', () => inkcove.ui.showInformationMessage('你好，Inkcove！')),
  );
};
```

```text
cargo build -p mochi-plugin-host --bin inkcove-plugin
target/debug/inkcove-plugin run plugins/examples/hello-world --command example.hello-world.greet
```

## 安装与信任

1. 「设置 → 第三方插件 → 打包插件工程」或 `inkcove-plugin package <目录>` 生成 ZIP；
2. 「导入原生 ZIP」安装到当前工作区；
3. 代码插件显示“需要信任”，点击“信任”后运行。插件文件变化后需要重新信任。

开发时把工程目录加入开发者目录（`app.plugins.developmentPaths`，或让 Inkcove AI 调用 `plugins_manage develop`），即可免信任加载并在保存后自动重载。

## 让 AI 来写

Inkcove AI 的“插件创作”Skill 可辅助生成、运行和调试插件。

## 声明式插件（v2）

```json
{
  "manifestVersion": 2,
  "id": "com.example.reading-log",
  "name": "阅读记录",
  "version": "1.0.0",
  "permissions": ["plugin-storage", "workspace-read"],
  "contributions": {
    "navigation": true,
    "ui": "ui.json",
    "slots": [
      { "slot": "navigation", "title": "阅读记录", "icon": "BookOpen" },
      { "slot": "right-sidebar", "title": "阅读详情", "ui": "inspector.json" }
    ]
  }
}
```

`ui.json` 描述标题与卡片分区（`kind`、`title`、`actions`、`sections[{ title, cards }]`）。`quick-navigation` 是旧 Electron 插件迁移为 v2 的示例。需要交互、数据或事件时请使用 v3 代码插件。
