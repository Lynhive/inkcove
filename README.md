<div align='center'>

<img src='public/logo.svg' alt='' width='64' height='64'>

# 墨池 · Inkcove

墨池是 Windows 上的本地 Markdown 笔记软件。用文件夹组织笔记和附件，在同一个窗口里写作、查找资料、整理表格，也可以针对正在读的段落向 AI 提问。

[下载](docs/DOWNLOADS.md#zh) · [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG) · [快速开始](#快速开始) · [从源码构建](#从源码构建) · [English](README.en.md)

</div>

![笔记工作区展示文件列表、编辑区和大纲](docs/screenshots/study-editor.webp)

[编辑与分屏](#写作与阅读) · [多维表格](#整理结构化信息) · [思维导图](#梳理思路) · [AI 助手](#在文档旁使用-ai) · [模板](#从模板开始) · [日程](#安排日程与待办) · [工作流](#自动化重复步骤)

## 快速开始

1. 下载 [Windows 独立版](https://download.inkcove.org/inkcove.exe)，或从 [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG) 安装墨池。首次启动时选择一个本地文件夹作为工作区。网页剪藏需要独立版和[浏览器扩展](docs/DOWNLOADS.md#extension-zh)。
2. 按 <kbd>Ctrl+N</kbd> 新建笔记。墨池默认使用 <code>.md</code> 格式，也可用导入命令加入已有文件。
3. 按 <kbd>Ctrl+P</kbd> 快速打开文件，按 <kbd>Ctrl+Shift+F</kbd> 搜索工作区。需要随手记录时，按 <kbd>Ctrl+Shift+Space</kbd> 打开快速捕获，再从收件箱整理。

![首页工作台展示最近编辑、今日安排与写作足迹](docs/screenshots/study-home.webp)

## 写作与阅读

在左侧知识库按文件夹浏览笔记，点右侧大纲跳到对应段落。需要一边写、一边查资料时，按 <kbd>Ctrl+Shift+P</kbd> 打开命令面板，选择“向右拆分编辑器”。两个窗格可以分别切换标签，滚动其中一侧时，另一侧的参考资料会留在原处。

![分屏视图并排显示两份文档](docs/screenshots/study-split.webp)

编辑器能直接排版行内和独立公式。需要修改标记时，可以切到块源码或全文源码。用 <code>.mc</code> 新建笔记还可以使用折叠块和代码卡片。

![编辑器排版显示公式和大纲](docs/screenshots/study-math.webp)

代码块按语言高亮，带行号和复制按钮。可在外观设置中切换浅色与深色主题。

![深色主题下的代码块编辑界面](docs/screenshots/study-code.webp)

## 整理结构化信息

从命令面板新建多维表格，根据记录内容添加文本、日期或选项字段。把常用的筛选和排序保存为视图，下次打开即可接着用。

![多维表格与 AI 助手分析视图](docs/screenshots/study-vocabulary.webp)

在看板里按字段分组，每列显示一组记录。切回表格，可以逐行查看和编辑同一批数据。

![看板视图按列展示记录](docs/screenshots/study-board.webp)

<details>
<summary>查看同一批记录的表格视图</summary>

![多维表格的行列视图](docs/screenshots/study-problem-set.webp)

</details>

## 梳理思路

在思维导图里添加主题和子节点，折叠暂时用不到的分支，再拖动或缩放画布查看其余部分。需要自由摆放笔记、文字和连线时，可以新建自由画布。

![思维导图展示展开与折叠的节点](docs/screenshots/study-mindmap.webp)

## 在文档旁使用 AI

墨池 AI 随主程序提供。在“设置 → AI 配置”中选择模型服务，打开文档后按 <kbd>Ctrl+J</kbd> 调出侧栏，围绕当前文档或选区提问。也可打开「墨池 AI」页面继续对话。

![文档与 AI 助手侧栏并排显示](docs/screenshots/study-assistant.webp)

![墨池 AI 独立页面与交互动画演示](docs/screenshots/study-ai-page.webp)

## 从模板开始

在模板中心选择模板新建文档；常用结构也可以保存为自己的模板。

![模板中心展示可选模板](docs/screenshots/study-templates.webp)

## 安排日程与待办

按 <kbd>Ctrl+Alt+S</kbd> 打开内置日程。添加任务、事件或重复安排，在今日待办、周计划和月历视图间切换并查看完成状态。

![日程页面展示待办事项与状态](docs/screenshots/study-agenda.webp)

![日程月历视图展示整月安排](docs/screenshots/study-agenda-month.webp)

![日程周计划视图展示本周任务与时长统计](docs/screenshots/study-agenda-week.webp)

## 桌面卡片

安装桌面卡片扩展后，可将日程、常用笔记、AI 助手、番茄钟或文件入口嵌入 Windows 桌面，支持自由调节位置、尺寸、透明度与实时预览。

![桌面卡片配置界面与实时桌面预览](docs/screenshots/study-desktop-cards.webp)

## 自动化重复步骤

安装自动化扩展后打开工作流中心，用节点和连线组合步骤，再为节点设置输入、条件和运行参数。

![工作流画布展示节点与连线](docs/screenshots/study-workflow.webp)

## 更多功能

| 功能 | 用法 |
| --- | --- |
| 链接与检索 | 通过反向链接找到引用当前笔记的位置，在知识图谱中查看笔记之间的联系。 |
| 网页剪藏 | 独立版可搭配 Chrome / Edge 扩展把网页存入工作区；Microsoft Store 版暂不支持。[下载](docs/DOWNLOADS.md#zh) · [安装与连接](browser-extension/README.md) |
| 官方插件 | 在扩展设置中安装自动化、番茄钟和桌面卡片。[下载与安装](docs/DOWNLOADS.md#standalone-zh) |
| 外观与插件 | 调整字体、主题和快捷键。[官方市场](https://github.com/Lynhive/inkcove-community) · [扩展打包说明](community/README.md) |
| 同步 | 在自己的服务器上部署端到端加密的工作区同步。[同步服务](sync-server/README.md) |

## 更新与反馈

独立版的下载链接始终指向当前稳定版。应用从 `inkcove.org` 读取静态版本清单，发现新版后由你确认下载。商店版通过 Microsoft Store 更新。[下载与更新](docs/DOWNLOADS.md#zh) · [GitHub 源码与问题反馈](https://github.com/Lynhive/inkcove)

## 从源码构建

客户端使用 Rust、Win32、Direct2D 和 DirectWrite。准备 Windows 10 或 11 x64、Visual Studio C++ Build Tools、Windows SDK 与仓库指定的 Rust 工具链，然后在仓库根目录运行：

~~~powershell
cd rust
cargo run --locked -p mochi-app
~~~

更多信息：[Rust 开发文档](rust/README.md) · [工具链配置](rust/rust-toolchain.toml) · [仓库结构](REPOSITORY.md)

[MIT 许可证](LICENSE) · [参与贡献](CONTRIBUTING.md) · [安全策略](SECURITY.md) · [隐私政策](PRIVACY_POLICY.md) · [服务条款](TERMS_OF_SERVICE.md)
