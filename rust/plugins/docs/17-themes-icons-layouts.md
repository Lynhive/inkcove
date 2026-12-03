# 17 主题、图标包、语法高亮与布局预设

外观类贡献**只是数据**：不需要 `main`，不需要任何权限，声明式插件（manifestVersion 2）与尚未激活的代码插件都可以提供。用 `inkcove-plugin new <目录> --template theme` 生成一个包含全部四种贡献的模板。

## 主题

```json
"contributes": {
  "themes": [{
    "id": "dusk",
    "label": "暮色",
    "dark": true,
    "colors": { "background": "#232136", "foreground": "#e0def4", "accent": "#c4a7e7", "border": "#393552" }
  }]
}
```

可用令牌：`background`、`foreground`、`muted`、`surface`、`surfaceMuted`、`surfaceElevated`、`border`、`accent`、`accentForeground`、`danger`、`warning`、`navigationBackground`、`sidebarBackground`、`mainBackground`、`aiPanelBackground`。颜色写作 `#rrggbb`。

- 在命令面板执行“使用主题：暮色”；选中值保存在 `appearance.pluginTheme`（`<插件 id>/<主题 id>`）。“恢复默认主题”清空它。
- 主题只在**明暗一致**的模式下生效（`dark: true` 的主题在浅色模式下不改变颜色），这样跟随系统切换明暗时不会出现浅底浅字。
- 用户在外观设置中单独改过的颜色优先于主题；`accent` 会同时派生悬停、选中等配套颜色。

## 图标包

```json
"iconPacks": [{ "id": "rounded", "label": "圆角图标", "icons": { "Folder": "icons/folder.svg", "File": "icons/file.svg" } }]
```

- 键为 Inkcove 图标名，值为包内的 SVG 文件。SVG 按 24×24 描边图标解析，支持 `path`、`circle`、`ellipse`、`rect`、`line`、`polyline`、`polygon`；每个文件最多 64 KiB、64 个图形。
- 没有覆盖的图标保持原样；解析失败的图标也保持原样。
- 选中值保存在 `appearance.pluginIconPack`；命令“使用图标包：…”与“恢复默认图标”。

## 语法高亮

```json
"syntaxes": [{
  "language": "ledger",
  "aliases": ["journal"],
  "rules": [
    { "token": "comment", "pattern": ";.*$" },
    { "token": "number", "pattern": "-?\\d+(\\.\\d+)?" },
    { "token": "keyword", "pattern": "^\\d{4}-\\d{2}-\\d{2}" }
  ]
}]
```

用于语言名或别名匹配的 Markdown 代码块（```` ```ledger ````）。规则按顺序匹配，重叠时前面的规则优先。`token` 取 `keyword`、`string`、`comment`、`number`、`function`、`type`、`operator`、`punctuation`、`variable`、`constant`。正则使用 Rust `regex` 语法（不支持回溯引用与环视），编译后的正则受体积限制。内置语言优先于插件语法。

## 布局预设

```json
"layouts": [{
  "id": "focus",
  "label": "专注写作",
  "description": "收起导航栏，加大界面字号",
  "settings": { "navigation.collapsed": true, "appearance.uiFontSize": 15, "chrome.statusBarHeight": 20 }
}]
```

命令“应用布局：专注写作”一次写入这些设置。布局只能修改外观与布局相关的设置（键以 `appearance.`、`chrome.`、`layout.`、`editor.font`、`editor.lineHeight`、`navigation.` 开头），不能改权限、AI 或同步设置；清单校验与应用时都会检查。

## 格式化器

格式化器属于服务能力（非外观主题配置），常与语法定义配套提供（参见第 13 章 `formatters`）。命令 `mochi.formatDocument`（“格式化文档”）会按当前文件扩展名调用首个匹配的格式化器。
