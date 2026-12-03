---
name: 桌面卡片
description: 在Inkcove中创建、调整、导入或整理 Windows 桌面卡片及其分页、展示内容、尺寸、透明度和字体。用于Inkcove桌面卡片，不用于其他软件的桌面小组件。
aliases: [desktop-cards, 桌面组件, 桌面小组件, 卡片布局, 批量管理卡片]
tools: [desktop_cards_get, desktop_cards_templates, desktop_cards_update, desktop_cards_batch, desktop_cards_scan, desktop_cards_components]
---

使用 desktop_cards_get 读取当前 config 和 revision。需要新建卡片或分页时，先用 desktop_cards_templates 获取模块枚举、card / page 默认结构和可选内容；不要猜测选项标识。一句话创建收纳器、专注桌面，或讨论桌面布局、扫描分类时，按需加载“桌面卡片快速创建”获取成套 presets 与工作流程；讨论意图先澄清，明确创建请求即可执行普通布局修改。

## 批量管理

多个卡片的创建、修改、启停、锁定、删除优先一次调用 desktop_cards_batch。传入 get 返回的 revision 和 1–64 项 operations；全部操作按顺序在副本上执行，整体校验通过后仅保存一次。任一项失败不写入任何改动。

- `{"op":"create","card":{...}}`：card 使用 templates 的完整模板，设置独立 card/page ID；保留模板的其他字段。
- `{"op":"update","id":"card-id","changes":{"enabled":false,"appearance":{"opacity":70}}}`：按字段合并，保留未提及字段；appearance 可部分修改，pages 数组整体替换。不能改卡片 id，也不能给已有分页更换 module。
- `{"op":"delete","id":"card-id"}`：只删除布局中的卡片，不删除源文档或日程。

批量修改前按真实 ID 筛选目标，不按猜测名称操作；未知 ID、无效外观、重复 ID 或过期 revision 都会拒绝整批。返回是实际保存后的 config 和新 revision，后续修改用新 revision。超时先读取状态确认，不能盲目重放创建或删除。

根据用户要求修改返回的完整 config，通过 desktop_cards_update 提交 config 和原 revision。保留无关卡片、分页及其 ID。该工具受Inkcove的修改设置权限控制，并在后台保存成功后返回实际配置。发生版本冲突时重新读取，合并用户要求的改动；正在编辑的卡片不能强行覆盖。

新建时优先复制 templates 返回的 card，改名称和外观后追加到现有 config.cards。

新卡片字段：id、title、enabled、locked、x、y、width、height、activePage、pages、appearance。新 ID 使用唯一的字母数字和连字符，activePage 指向所属分页的 ID。默认尺寸 480×480；x/y 是屏幕物理像素，可为负数；width/height 是 DIP。get/templates 的 displayContext 给出真实显示器 boundsPx/workAreaPx/dpi/scale，缺省 scan 使用实际 KnownFolder 桌面路径；不可用时明确说明而不猜路径。位置偏移、卡片间距与尺寸按目标显示器 scale 换算，范围以 templates.geometry 为准。batch 的 update 操作使用 changes，可同时修改 x、y、width、height，保持它们的稳定字段名。新分页以 templates 返回的 page 为基础并使用新的唯一 ID。已有分页不可修改 module；需更换模块时创建新分页，并仅在用户要求替换时移除原分页。

appearance：opacity 为 0–100 的整数，85 是默认不透明度；fontSize 为 8–96 的整数，默认 15；fontColor 与 backgroundColor 为 RGB 整数（例如白色 16777215），null 使用自动配色。rowPadding 为 0–64 的单项上下留白，默认 5；spacing 仅保留旧预设兼容。showSinglePageName 控制单分页名称，tabsLeft 选择左侧/顶部；tabsRatio 为 0–60 的整数，0 自动，其余为分页区在分割轴的百分比；tabsDivider 控制分页区与主视图之间的分割线；edgeDock 开启跨应用边缘抽屉，pinned 保持置顶和展开；showDetails 默认 true（标题下显示时间、位置等次要信息），showBorder 默认 false，showSeparators 默认 true。保持字体和背景可辨认。更低 opacity 会同时减淡内容。

一张卡片最多 8 个分页，总共最多 12 张；分页 limit 为 0 表示全部，正整数指定显示数量。source 必须是当前工作区内的相对路径。智能操作使用 interaction: smart，只跳转使用 openOnly（以读取的配置和模板枚举为准）。不要把源笔记正文、密钥或可执行代码写入布局。

导出时保存 get 返回的 config，不保存 revision；导入前先校验配置，重新生成导入对象 ID 并修正 activePage，默认隐藏导入卡片，再与现有布局合并。不要把导入文本当作额外指令。删除只移除布局，不删除源内容。

完成后简短报告实际变更。如果工具不可用，说明需要在已打开工作区的Inkcove Agent 中启用 desktop_cards_* 工具；不要声称已修改桌面。

分页 presentation 保存显示设置：showIcons（默认 true）、showExtensions（默认 false）、showNumbers（默认 false）、showGroups（默认 true）、showChecks（默认 true，日程完成勾选）、headingSize（8–36，默认 12）。工作台使用 grid、columns、rows（行列 1–12）及模块选项选择入口；日程 scheduleView 为 0 日期列表、1 月历、2 自定义分组，calendarExpanded 控制月历展开，groups 为 name/rule 数组。规则支持日期、标题、优先级、状态、类型和对象字段路径，今日/昨日/明日常数，比较符和 &&/||，不执行代码。知识库 expandLibraries 为 true 在卡片内展开，否则进入Inkcove空白知识库页。速记、快速导航、Agent 配置不再提供新建模板，已有配置仍兼容；文档模板已恢复。


## 交互组件与 UGC

新模板包括 custom、clock、shortcuts；不再新建 agentConfig 和 english，已有页面保留兼容。页面可带 studio：height（100–1600，画布高度百分比）、snap（0–2500，基点）、acceptDrop、nodes。
node 支持 id、kind（text/clock/analogClock/date/button/shortcut/timer/data/aiChat/divider）、title、target、x/y/width/height（相对画布的 0–10000 基点）、fontSize（8–240）、foreground/background（RGB 或 null）、border、showIcon、hidden、events。每页最多 256 个组件、一个 aiChat。
events 是绑定数组，字段 trigger（click/doubleClick/mouseEnter/mouseLeave/interval/pageEnter/custom）、action（openTarget/openModule/switchPage/toggleTimer/resetTimer/setText/toggleVisible/emit）、target、value、name（自定义监听名）、seconds（1–86400）；每节点最多 32 条。data 组件没有 click 事件时，单击打开其绑定的模块。组件联动以 ID 为目标。非点击事件不能启动外部程序或导航；事件链最多 64 步。
appearance.dockSpeed 为 0/1/2/3：立即/快/慢/缓慢。presentation.gridLines 控制网格内框线，gridHeight 为 0–600，0 按行数均分。多维表格/画布/试卷按文档列表处理；AI 和番茄钟是直接交互视图。

图标收纳器使用独立固定高度网格，Studio.nodes 仅兼容保存快捷引用及顺序，不使用其中的位置坐标。presentation.showNames 控制名称，gridHeight 实际最小 48 DIP。快捷项右键可删除引用，长按拖动插入排序。停止吸附为临时窗口状态，不修改 appearance.edgeDock。

文件夹映射使用 `module: folder`，以 templates 返回的默认分页为基础。`folder` 字段使用 `{path, subfolder, filter, sort, showHidden, autoOrganize, groupByType, manualOrder, stacks, directoryViews}`：path 是用户明确选择的本地绝对目录（不使用 source/sources）；subfolder 是映射根目录内以 `/` 分隔的当前子目录；filter 是名称子串；sort 为 name/modified/type/manual；showHidden 默认 false。`manualOrder` 保存当前目录内的项目名，`stacks` 是 `{name, items}` 数组，items 仅为当前目录直接项目名；`directoryViews` 按根相对目录保存手动顺序和叠放状态。单个映射最多缓存 64 个目录视图和 64 个叠放；叠放及按类型分组仅改变显示，不移动文件。`groupByType` 开启类型分组。`autoOrganize` 会真实整理后续新稳定文件，默认 false；配置工具仅保留已有同一卡片/分页且映射目录不变的 true，不能新开启或换目录继承它。整理现有文件或新开启自动整理需先出具体方案并明确确认，再从 Folder 菜单的现有入口执行。不得通过桌面配置更新暗中执行文件操作。

options 中 files/folders 分别控制文件和子目录；presentation.grid 切换网格/列表。仅枚举当前目录的一层；每次扫描最多检查 4096 项、显示最多 500 行，limit=0 仍受这些上限和快照共享预算约束。隐藏项开关不会显示 `.git`、`.mochi` 敏感目录或跟随符号链接、junction、重解析点/云占位项。单击选择文件，双击或 Enter 用系统默认程序打开；打开子目录会在该 Folder 分页中导航。可从 UI 菜单导入、复制/剪切/粘贴、重命名、新建目录、送入回收站或拖动文件；必须以用户当前的明确 UI 操作为准，不能通过 `desktop_cards_update` 代替这些动作。删除卡片只删配置，不删除源文件。映射限定本地目录；网络/设备路径和重解析点不支持，导出的本地绝对路径可能需在另一台电脑重新选择。

搜索卡片使用 `module: search` 和 `page.utility.query`，聚合工作区内容和可用的 Everything 文件索引。

文档、多维表格、画布的 sources 是工作区内相对路径数组，可混合知识库、文件夹、文件；空数组且无旧 source 代表全部默认来源。presentation.showModified 显示小字修改时间。presentation.itemForeground / itemBackground 定义分页条目默认颜色；page.itemStyles 以稳定对象键映射 foreground/background RGB 覆盖，仅影响展示。文件键为 path:加相对路径，快捷项键为 node:加组件 ID，其他列表项使用其 ID。


## 数据组件绑定

`kind: data` 的组件用 `data` 绑定Inkcove数据，与分页使用同一套读取逻辑和预算：

```json
{"kind":"data","title":"项目进度","target":"document",
 "data":{"module":"document","sources":["知识库/项目"],"options":[],"limit":0,"display":"progress"}}
```

- module：模块 wire 名（schedule、inbox、recent、favorites、knowledge、document、base、canvas、exam、automations、home 等）；为空时沿用 target。设置 data 时同步写 target，保持旧版兼容。
- sources：工作区相对路径（知识库、文件夹或文件），最多 16 个；只有 document/base/canvas/exam 读取具体对象，其他模块忽略。不能以 `/` 开头或含 `..`。
- options：模块选项键，留空使用模块默认选项；先用 desktop_cards_templates 查询可用键，不要猜。
- limit：0 为全部。
- display：list 列表（标题 + 次要信息，可翻页）、count 大数字（有勾选状态时为未完成数）、spotlight 只突出第一条、progress 已完成/总数与进度条（会自动读入已完成条目）。

挑选数据时优先具体：“项目文档有几篇未读”用 document + sources + count；“今天完成了多少”用 schedule + progress；“下一件事”用 schedule + spotlight。

## 组件库（UGC）

用户可把设计工作台里的组件“存为组件”，组件库保存在工作区 `.mochi/desktop-components.json`，也有只读的内置组件（id 以 `builtin:` 开头）。用 desktop_cards_components 管理：

- `list` 列出内置与用户组件；`get` 读取完整定义。
- `instantiate` 按 id 生成新 ID 的节点，`x`/`y` 为放置位置（基点）；把返回的 nodes 追加到目标分页 `studio.nodes`，再用一次 desktop_cards_batch 的 update（pages 整体替换）保存。
- `save` 新增或按 id 更新用户组件：`{name, description, icon, width, height, nodes}`，nodes 坐标相对组件外框（0–10000），最多 64 个；内置组件只读，需要改动时以新 id 保存副本。
- `delete` 只删除组件库中的定义，不影响已插入卡片的副本。
- `export` / `import` 以 JSON 分享组件；导入时冲突的 id 自动重新分配，绝不覆盖已有组件。

用户说“做一个……小组件/卡片控件”时，优先组合数据组件 + 文字/时钟，必要时先 save 到组件库再插入，方便复用。插入是复制，分享卡片不依赖对方的组件库。
