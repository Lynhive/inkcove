# Inkcove 社区市场发布模板

本目录提供社区资源的打包脚本与 GitHub Actions 发布模板。[官方市场](https://github.com/Lynhive/inkcove-community)

使用时，将本目录中的所有文件（包含隐藏目录 `.github/`）复制到社区仓库根目录，按规范放入各类资源包，推送 `market-v*` 标签即可自动构建并发布到 GitHub Release。

## 目录结构

资源按类型存放在对应父目录下，每个子目录代表一个独立的资源包，且必须包含 `marketplace.json`：

```text
plugins/github/
  ├── marketplace.json
  ├── manifest.json
  └── ui.json
workflows/code-review/
  ├── marketplace.json
  └── workflow.json
templates/coding-agent/
  ├── marketplace.json
  └── 编码助手.md
```

### 目录与类型对应关系

| 父目录 | `kind` 值 | 额外必需文件 |
| --- | --- | --- |
| `documents/` | `document` | — |
| `bases/` | `base` | — |
| `canvases/` | `canvas` | — |
| `workflows/` | `workflow` | `workflow.json` |
| `templates/` | `template` | 根目录至少包含一个 `.md` / `.mc` / `.txt` 文件 |
| `agents/` | `agent` | — |
| `knowledge-bases/` | `knowledge-base` | — |
| `plugins/` | `plugin` | `manifest.json`（`id` 与 `version` 需与 `marketplace.json` 一致） |

## `marketplace.json` 规范

以 `templates/coding-agent/marketplace.json` 为例：

```json
{
  "id": "coding-agent",
  "kind": "template",
  "category": "agent",
  "title": "编码助手",
  "version": "1.0.0",
  "summary": "从需求拆解到代码审查的助手模版。",
  "description": "这里填写完整使用说明、适用场景和所需配置。",
  "image": "cover.png",
  "official": true,
  "author": "Inkcove"
}
```

- **必填字段**：`id`（仅限小写字母、数字和连字符，且必须与所在目录名一致）、`title`、`version`、`summary`。
- **可选字段**：
  - `kind`：默认取父目录对应的单数值；若填写则必须与父目录匹配。
  - `category`：展示分类，取值范围与 `kind` 相同，可与 `kind` 不同（例如 Agent 模版可设为 `kind: "template"`、`category: "agent"`）。
  - `image`：封面图，支持包内本地图片（`.png` / `.jpg` / `.jpeg` / `.webp`）或 `https://` 链接；本地图片会在构建时作为独立附件一并上传。
  - `official`：布尔值，默认 `false`，由维护者审核后标记。
  - `description` / `author`：详细说明与作者信息。

## 本地打包

运行打包脚本（输出目录必须为空）：

```sh
python tools/package-release.py --root . --output dist --tag market-v1.0.0
```

脚本会执行以下操作：
- 校验所有资源包的目录结构、元数据与文件安全规则（禁止符号链接、Windows 保留文件名及大小写冲突路径，单个 ZIP 不超过 128 MiB）。
- 为每个资源包生成独立的 `<id>-<kind>.zip`（例如 `github-plugin.zip`、`coding-agent-template.zip`），压缩包根目录直接是资源内容，并固定文件顺序与时间戳以保证构建可复现。
- 生成汇总索引 `marketplace.json`，记录每个包的元数据、下载地址及 SHA-256 校验值。

## 自动发布

工作流定义在 [`.github/workflows/release.yml`](.github/workflows/release.yml)：

- 推送 `market-v*` 标签（或在 GitHub Actions 中手动触发）后，会自动运行打包脚本。
- 工作流会先创建草稿 Release，上传 `dist/` 下的全部 ZIP、封面图和索引文件，再将其发布为 Latest Release。
- 客户端默认读取最新的正式 Release，因此每次发布都应包含当前全部可用资源。

## 命令行安装

资源发布后，可用 `inkcove-community` 安装。以下命令中的资源 ID 为示例。

```sh
inkcove-community install plugin github
inkcove-community install workflow code-review
inkcove-community install template coding-agent
inkcove-community install template coding-agent --workspace /path/to/workspace
```

- `inkcove-community` 随 `inkcove-sdk-tools.zip` 发行包提供（不内置在默认桌面端安装包中）；未加入 `PATH` 时请使用完整路径运行。
- 未指定 `--workspace` 时默认作用于当前目录。
- 安装过程不会执行任何脚本，也不会自动覆盖已存在的插件或模版（工作流导入后定时任务默认关闭，模版会放入 `.mochi/templates/<id>/`）。
