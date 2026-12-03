# Security Policy / 安全策略

[English](#english) · [简体中文](#简体中文)

---

## English

### Reporting a Vulnerability

Please report security issues privately to the maintainer at [lynhive@163.com](mailto:lynhive@163.com) with the subject **"Inkcove Security Report"**. Please include:

- The affected version or commit hash;
- Clear reproduction steps or a minimal proof of concept;
- Your assessment of the impact and attack surface.

We will acknowledge receipt as quickly as possible and credit you in the fix release notes if you wish.

### Areas of Particular Interest

- **Standalone updates** check the static manifest on `inkcove.org`. The client accepts only the versioned installer URL on `download.inkcove.org`, rejects redirects and verifies size and SHA-256. With a configured public key it also verifies the Ed25519 signature carried in the manifest. [Updater source](rust/crates/mochi-core/src/config/updates.rs)
- **Command & script execution**: Approval bypasses in `shell_run` (including shell metacharacter / command chaining checks on whitelisted commands) and Windows `.cmd`/`.bat` shim argument handling in stdio MCP servers.
- **AI tool boundaries**: Workspace path traversal, per-folder AI visibility/write permissions, or unapproved destructive edits.
- **Network & SSRF isolation**: QuickJS plugin sandbox `net.fetch` capability/redirect/private-IP guards, Markdown remote-image fetching (`security.loadRemoteImages`), link preview caching, and workflow HTTP nodes (`allowLocalNetwork` defaults to `false`).
- **Browser extension ↔ native host protocol**: Named-pipe ACLs and extension binding flow (`inkcove-clipper://`).
- **Settings & credential storage**: Windows DPAPI protection for API keys and E2E sync device secrets.

### Out of Scope

- Vulnerabilities that require an attacker to already execute arbitrary code as the current local OS user.
- Security issues solely within third-party AI model providers, relay services, or user-authored trusted workflows/scripts.

---

## 简体中文

### 报告漏洞

请将安全问题私下发送至 [维护者邮箱](mailto:lynhive@163.com)，主题注明「Inkcove 安全报告」。请附上以下信息：

- 受影响的版本或提交；
- 复现步骤或最小化概念验证（PoC）；
- 你判断的影响范围。

维护者会尽快确认收到，并在修复发布后致谢（如果你愿意）。

### 重点关注的范围

- **独立版更新**读取 `inkcove.org` 的静态清单，只接受 `download.inkcove.org` 上对应版本的安装器，拒绝重定向，校验大小和 SHA-256。配置发布公钥后还会验证清单中的 Ed25519 签名。[更新校验源码](rust/crates/mochi-core/src/config/updates.rs)
- **脚本与命令执行**：`shell_run` 审批流程与白名单元字符/命令拼接防护、stdio MCP 在 Windows 批处理垫片下的参数安全校验。
- **AI 工具调用**：越过工作区边界读写文件、逐目录 AI 权限绕过、未经批准的修改。
- **网络与 SSRF 隔离**：QuickJS 插件沙箱 `net.fetch` 白名单与重定向/私网拦截、笔记网络图片加载（支持 `security.loadRemoteImages` 开关）、网页链接缓存与工作流 HTTP 节点（默认禁止访问私网/回环，始终禁止云元数据地址）。
- **浏览器扩展与原生消息宿主协议**：命名管道当前用户 ACL 与绑定授权链路。
- **设置与凭据存储**：AI API Key、语音 API Key 与云同步设备私钥的 Windows DPAPI 保护。

### 不在范围内

- 需要攻击者已能在本机以当前用户身份运行任意代码的问题。
- 第三方 AI 服务、中转服务本身，或用户主动配置的可信本地脚本/工作流造成的问题。
