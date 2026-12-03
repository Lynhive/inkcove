# 墨池浏览器扩展

[简体中文](README.md) · [English](README.en.md)

适用于 Chrome / Edge 的墨池浏览器扩展（Manifest V3），将网页正文、选区或截图保存到本地墨池独立版，内置中英双语界面。Microsoft Store 版暂不支持网页剪藏。

## 下载与安装

从[下载页](../docs/DOWNLOADS.md#zh)获取独立版和扩展。独立版安装包若附带扩展，也可在「设置 → 浏览器扩展」中点击「打开本地扩展文件夹」。

1. 将下载的 `inkcove.zip` 解压到固定目录，找到包含 `manifest.json` 的文件夹。
2. 打开 `chrome://extensions` 或 `edge://extensions`，开启「开发者模式」。
3. 点击「加载已解压的扩展程序」，选择该文件夹；从源码构建时选择 `browser-extension/dist/`。

## 构建与打包

```powershell
cd browser-extension
npm ci
npm test
npm run package
```

- **本地开发**：在 Chrome / Edge 扩展管理页开启「开发者模式」，点击「加载已解压的扩展程序」并选择 `dist/` 目录。
- **打包分发**：`npm run package` 会在 `artifacts/` 下生成 `inkcove-web-clipper-chrome-<版本>.zip` 和 `inkcove-web-clipper-edge-<版本>.zip`，可解压加载或提交扩展商店。

## 首次连接

1. 启动墨池独立版并打开一个工作区。
2. 打开扩展设置页，点击「连接 Inkcove」。
3. 在浏览器弹窗中允许打开 Inkcove，并在桌面端确认授权。连接完成后设置页会自动更新状态。
4. 如需在多个浏览器或配置文件中使用，重复上述步骤即可，已有连接不会互相覆盖。

> 说明：扩展通过 `inkcove-clipper://connect` 唤起桌面端完成授权，无需手动复制或填写扩展 ID。如需取消授权，可在扩展设置页点击「断开连接」，或在 Inkcove 设置中关闭浏览器扩展功能。如果移动了便携版桌面端的目录，重新运行一次桌面端即可刷新连接配置。

## 保存方式与格式

- **快速保存**：直接存入收件箱，方便后续整理、编辑标题摘要或归档。
- **默认知识库**：首次使用时会自动创建「知识库/浏览器收藏」，可在 Inkcove 或扩展设置中修改默认位置。
- **自定义位置**：保存时按需选择目标知识库或文件夹，不会改动默认设置。

每次保存都会生成一个独立的文件夹（`标题--ID/document.md|html|pdf` 与 `assets/`），移动或归档时不会破坏图片引用。单次保存上限为 100 MiB，单张图片上限为 20 MiB。

- **Markdown / 阅读版 HTML**：自动提取正文内容；启用离线图片后，会按需请求对应图片域名的访问权限，下载失败的图片会保留原链接并给出提示。
- **PDF**：保留原网页的打印排版（选区模式保留可复制文字，截图模式生成图片 PDF）。首次导出 PDF 时需要授予浏览器可选的 `debugger` 权限，生成完成后会立即释放。

## 隐私与本地数据

- **纯本地传输**：保存内容仅在用户主动操作时读取，通过浏览器 Native Messaging 与本机命名管道直接传给本地 Inkcove 桌面端。不开放本地 HTTP 端口，不经过云端，无任何统计或遥测。
- **任务缓存**：关闭扩展弹窗不会中断正在进行的保存任务。未完成或失败的任务会暂存在浏览器本地 IndexedDB 中以便重试，保存成功后会自动清理正文和附件数据；在记录列表中删除条目不会影响已保存到 Inkcove 的文件。
- **权限说明**：
  - `activeTab` / `scripting`：提取当前页面正文或进行截图框选。
  - `storage`：保存扩展偏好设置与任务记录。
  - `nativeMessaging`：与本地 Inkcove 桌面端通信。
  - `alarms`：浏览器重启后恢复中断的保存任务。
  - 可选站点权限 / `debugger`：分别用于按需下载离线图片和导出 PDF。

通信协议定义见 [`shared/web-clipper-protocol.json`](../shared/web-clipper-protocol.json)。

## 开源许可与致谢

本扩展基于 MIT 许可证开源，运行时依赖以下开源组件（完整许可证文本会随打包产物输出到 `licenses/`）：

- [Mozilla Readability](https://github.com/mozilla/readability)（Apache-2.0）
- [DOMPurify](https://github.com/cure53/DOMPurify)（Apache-2.0 / MPL-2.0）
- [Turndown](https://github.com/mixmark-io/turndown)（MIT）
- [turndown-plugin-gfm](https://github.com/mixmark-io/turndown-plugin-gfm)（MIT）
- [pdf-lib](https://github.com/Hopding/pdf-lib)（MIT）
