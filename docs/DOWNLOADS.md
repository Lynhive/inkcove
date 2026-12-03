# 下载 · Downloads

[简体中文](#zh) · [English](#en)

<a id="zh"></a>

## 下载

| 版本 | 获取方式 | 网页剪藏 |
| --- | --- | --- |
| Microsoft Store 版 | [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG) | 暂不支持 |
| 独立版 | [下载安装器](https://download.inkcove.org/inkcove.exe) | 支持 Chrome / Edge 扩展 |
| 浏览器扩展 | [下载 Chrome / Edge 扩展](https://download.inkcove.org/inkcove.zip) | 需搭配独立版 |

备用获取方式：[构建独立版](#standalone-zh) · [构建扩展 ZIP](#extension-zh) · [GitHub Actions 产物](#github-actions)

<a id="standalone-zh"></a>

### 独立版

运行下载的 `inkcove.exe`，首次启动时选择本地工作区。这个固定下载地址始终提供当前稳定版。以后可在应用里检查更新。独立版读取 `inkcove.org/updates/latest.json` 的静态清单，在本机比较版本；发现新版并经你确认后，才从 `download.inkcove.org` 下载对应安装器并校验。商店版通过 Microsoft Store 更新。[源码与反馈](https://github.com/Lynhive/inkcove)

准备 Windows 10 / 11 x64、Visual Studio C++ Build Tools、Windows SDK 和[指定 Rust 工具链](../rust/rust-toolchain.toml)。在本仓库根目录打开 PowerShell，运行：

```powershell
cd rust
cargo build --locked -p mochi-app -p mochi-core --bin Inkcove --bin inkcove-mcp --bin inkcove-clipper-host
.\target\debug\Inkcove.exe
```

这会将桌面端、MCP 服务程序和剪藏通信程序构建到同一目录。[完整构建与安装包说明](../rust/README.md)

墨池 AI 和日程随主程序提供。外部 MCP 客户端使用 `Inkcove.exe` 同目录的 `inkcove-mcp.exe`。如果外部客户端之前指向旧 AI 扩展目录，请在墨池中重新配置一次，后续 MCP 会随主程序更新。安装器随附自动化、番茄钟和桌面卡片，在扩展设置中可按需安装。[官方市场](https://github.com/Lynhive/inkcove-community)

<a id="extension-zh"></a>

### 浏览器扩展

解压下载的 `inkcove.zip`，在 Chrome / Edge 开启开发者模式，加载包含 `manifest.json` 的文件夹。[安装与连接步骤](../browser-extension/README.md#下载与安装)

也可安装 Node.js 22，在本仓库根目录打开 PowerShell，从源码生成扩展：

```powershell
cd browser-extension
npm ci
npm run package
```

Chrome 包为 `browser-extension/artifacts/inkcove-web-clipper-chrome-<版本>.zip`，Edge 包为 `browser-extension/artifacts/inkcove-web-clipper-edge-<版本>.zip`。也可直接加载生成的 `browser-extension/dist/`。[安装与连接步骤](../browser-extension/README.md#下载与安装)

<a id="en"></a>

## Downloads

| Edition | Get it | Web clipping |
| --- | --- | --- |
| Microsoft Store | [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG) | Not available yet |
| Standalone | [Download installer](https://download.inkcove.org/inkcove.exe) | Supports the Chrome / Edge extension |
| Browser extension | [Download for Chrome / Edge](https://download.inkcove.org/inkcove.zip) | Requires the standalone app |

Fallbacks: [Build the standalone app](#standalone-en) · [Build the extension ZIP](#extension-en) · [GitHub Actions artifacts](#github-actions)

<a id="standalone-en"></a>

### Standalone app

Run `inkcove.exe` and choose a local workspace on first launch. This download link always serves the current stable release. The app checks the static manifest at `inkcove.org/updates/latest.json` and compares versions locally. When you confirm an update, it downloads that version's installer from `download.inkcove.org` and verifies it. The Store edition updates through the Microsoft Store. [Source and issues](https://github.com/Lynhive/inkcove)

Install Visual Studio C++ Build Tools, the Windows SDK, and the [pinned Rust toolchain](../rust/rust-toolchain.toml) on Windows 10 / 11 x64. Open PowerShell at the repository root and run:

```powershell
cd rust
cargo build --locked -p mochi-app -p mochi-core --bin Inkcove --bin inkcove-mcp --bin inkcove-clipper-host
.\target\debug\Inkcove.exe
```

This builds the app, MCP server, and native messaging host into the same directory. [Full build and installer instructions](../rust/README.md)

Inkcove AI and Agenda are built in. External MCP clients use `inkcove-mcp.exe` beside `Inkcove.exe`. If a client still points to the old AI extension directory, configure it again from Inkcove so it follows future app updates. Automations, Pomodoro, and Desktop Cards ship with the standalone installer and can be installed from the extension settings. [Official marketplace](https://github.com/Lynhive/inkcove-community)

<a id="extension-en"></a>

### Browser extension

Extract the downloaded `inkcove.zip`. Enable Developer mode in Chrome / Edge and load the folder containing `manifest.json`. [Install and connect](../browser-extension/README.en.md#download--install)

Alternatively, install Node.js 22, open PowerShell at the repository root, and build the extension from source:

```powershell
cd browser-extension
npm ci
npm run package
```

The packages are `browser-extension/artifacts/inkcove-web-clipper-chrome-<version>.zip` and `browser-extension/artifacts/inkcove-web-clipper-edge-<version>.zip`. You can also load the generated `browser-extension/dist/` folder directly. [Install and connect](../browser-extension/README.en.md#download--install)

## GitHub Actions

登录 GitHub，打开最近一次成功的手动构建，在 **Artifacts** 下载以下文件。[Windows 构建记录](https://github.com/Lynhive/inkcove/actions/workflows/native.yml?query=event%3Aworkflow_dispatch)

Sign in to GitHub and open the latest successful manual run. Download the files under **Artifacts**. [Windows build history](https://github.com/Lynhive/inkcove/actions/workflows/native.yml?query=event%3Aworkflow_dispatch)

| Artifact | 内容 · Contents |
| --- | --- |
| `inkcove-windows-standalone` | 独立版安装器；解压后运行 `Inkcove-<版本>-x64-Setup.exe`。 / Standalone installer; extract and run `Inkcove-<version>-x64-Setup.exe`. |
| `inkcove-web-clipper-marketplace-zips` | Chrome / Edge 扩展 ZIP；先解压 artifact，再解压对应浏览器的 ZIP。 / Chrome / Edge ZIPs; extract the artifact, then the ZIP for your browser. |

维护者可在 **Actions → Native Rust → Run workflow** 生成新的安装包与扩展。 / Maintainers can use **Actions → Native Rust → Run workflow** to generate fresh downloads when artifacts expire.

工作流源码 · Workflow source：[Native Rust](../.github/workflows/native.yml) · [Inkcove Web Clipper](../.github/workflows/web-clipper.yml)
