# 仓库结构与开源范围 · Repository Overview

本仓库为 **Inkcove** 的公开 MIT 开源仓库，包含 Windows Rust 原生桌面端及跨平台核心引擎、插件运行时、浏览器扩展与自托管同步服务。

## 目录结构

| 目录 / 文件 | 说明 |
| --- | --- |
| `rust/` | Rust Cargo 工作区（`mochi-app`、`mochi-core`、`mochi-blocks`、`mochi-sync`、`mochi-ui-kit`、`inkcove-surface-pack`、`mochi-plugin-host`、`mochi-i18n`、`mochi-installer`） |
| `windows/host/` | Windows 原生宿主模块，由 `mochi-app` 编译，包含副窗口、托盘、原生表面和 PDF 协调 |
| `browser-extension/` | Chrome / Edge 墨池浏览器扩展 |
| `sync-server/` | 端到端加密云同步后端服务（可自托管） |
| `community/` | 社区资源市场（插件、模板、工作流、Agent）打包与发布工具 |
| `shared/`、`tests/fixtures/` | 跨模块共享协议定义与测试夹具 |
| `public/logo.svg`、`scripts/generate-icons.mjs` | 应用矢量 Logo 与零依赖多尺寸图标生成脚本 |

## 开源范围

- **已开源（本仓库，MIT）**：Windows 原生客户端（Win32 / Direct2D / DirectWrite）及全部核心业务 crate（`mochi-core`、`mochi-blocks`、`mochi-sync`、`mochi-ui-kit`、`inkcove-surface-pack`）、QuickJS 插件沙箱（`mochi-plugin-host`）、MCP 服务（`inkcove-mcp`）、工作流引擎（`inkcove-workflow`）、墨池浏览器扩展和自托管同步服务端。

构建、测试与打包指南见 [rust/README.md](rust/README.md)，贡献流程见 [CONTRIBUTING.md](CONTRIBUTING.md)。
