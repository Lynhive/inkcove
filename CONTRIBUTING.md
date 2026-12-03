# 参与贡献 · Contributing to Inkcove

感谢你愿意参与改进 Inkcove！我们欢迎来自社区的 Bug 修复、功能改进、国际化翻译、插件与文档贡献。

## 开源范围

- **本仓库当前包含（MIT 开源）**：Windows Rust 原生桌面端（`mochi-app`）、核心知识与同步引擎（`mochi-core`、`mochi-blocks`、`mochi-sync`）、共享原生 UI 组件与扩展插槽示例（`mochi-ui-kit`、`inkcove-surface-pack`）、隔离的 QuickJS 插件宿主（`mochi-plugin-host`）、多语言目录（`mochi-i18n`）、墨池浏览器扩展（`browser-extension`）、自托管同步服务（`sync-server`）以及社区资源工具（`community`）。
- **主程序内置能力**：Inkcove AI 与日程随主程序提供，`inkcove-mcp.exe` 随独立版及 Microsoft Store 版安装，无需安装 AI 或日程扩展。
- **官方插件**包括自动化、番茄钟、桌面卡片和伙伴。1.5 安装器随附前三项。`inkcove-surface-pack` 是供开发者测试原生界面的 SDK 示例。[下载与安装](docs/DOWNLOADS.md#standalone-zh)

## 提交 Pull Request 流程

1. **先讨论较大改动**：提交新功能或架构调整前，请先开一个 Issue 对齐设计方向，避免重复劳动。
2. **Fork 并新建分支**：从 `main` 拉取清晰命名的特性/修复分支，直接向本仓库 `main` 发起 Pull Request。
3. **直接审阅与合并**：审核通过且 CI 绿灯后，维护者会在 GitHub 上直接合并（Merge / Squash）你的 PR，并保留完整贡献记录。
4. **保持提交聚焦**：请不要在同一个 PR 中混入无关的格式化、大范围重命名和功能改动；拆分成聚焦的小 PR 更容易快速合并。

## 开发环境

- **Windows 10 / 11 (x64)**
- **Rust 工具链**：由 [`rust/rust-toolchain.toml`](rust/rust-toolchain.toml) 固定（Rust 1.89.0，含 `rustfmt` 与 `clippy`）
- **Visual Studio Build Tools**（使用 C++ 的桌面开发）与 **Windows SDK**
- **Node.js 22+ & Python 3**（用于模块体积检查、版本号校验、图标生成与翻译目录校验）

> 请保留完整仓库目录结构（`shared/` 与 `tests/fixtures/` 会被 Rust 代码和单测在编译期引用）。详细构建与打包命令见 [rust/README.md](rust/README.md)。

## 提交前检查

在 `rust/` 目录下执行：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked
cargo test --workspace --all-targets --all-features --locked
node tools/check-module-size.cjs
node tools/check-shared-primitives.cjs
node tools/check-versions.cjs
python crates/mochi-i18n/tools/check_catalogs.py
```

部分交互测试（Direct2D 绘制、系统剪贴板、窗口焦点及 PowerShell 脚本测试）依赖本机交互桌面或执行策略；若本地偶发失败而 CI 通过，可在 PR 中注明环境信息。

## 代码约定

- **分层依赖**：保持 `mochi-app → mochi-ui-kit / mochi-plugin-host / mochi-sync / mochi-core → mochi-blocks` 与 `inkcove-surface-pack → mochi-ui-kit / mochi-core`，`mochi-core` 与 `mochi-blocks` 不引入桌面 UI 依赖。
- **双语国际化**：面向用户的文案请同时维护 `rust/crates/mochi-i18n/locales/` 中的简体中文与英文词条，或使用 `mochi_i18n::pick`，不要在代码里新增只写死的中文界面文案。
- 所有 Rust 源文件上限为 1,500 行。门面模块适用 `rust/tools/check-module-size.cjs` 中的更低上限。
- 原子文件写入和 Windows 平台调用共用 `mochi-platform`。路径、颜色、文本和时间转换通过对应的基础模块处理。
- **数据格式兼容**：修改工作区文件、设置键或 SQLite Schema 前，请在 PR 中说明向后兼容与迁移方案。
- **独立版更新**：检查更新只读取 `https://inkcove.org/updates/latest.json` 静态清单；用户确认后才从 Cloudflare R2 下载 `download.inkcove.org/releases/<version>/` 下不可变的版本安装器，并校验大小、SHA-256 和已配置的签名。维护此流程时保留检查与下载两个阶段。

## 许可证

向本仓库提交贡献即表示你同意以 [MIT License](LICENSE) 授权你的改动。引入第三方代码或资源时，请明确标明来源与协议，并将许可证文件放入 `rust/crates/mochi-app/assets/licenses/` 且登记在 `rust/crates/mochi-app/build.rs`。
