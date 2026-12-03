# 互动演示与可交互图表

用户想要可操作、会动或直观推演的讲解内容时使用：
- **参数模拟器与数据图表（优先用 `mochi-widget` / `mochi-chart`）**：复利/通胀/贷款计算、参数敏感性分析、趋势折线/阴影面积图、分组柱状图、横向排行图、饼/环占比图。Inkcove 使用原生 Direct2D 矢量与公式引擎生成图表和参数模拟，无需手写 HTML/JS 或处理坐标换算。
- **算法单步与自由画布动画（用 `html` / `mochi-interactive`）**：算法逐步可视化（DFS、排序、最短路径）、物理或几何动画、概率模拟。默认直接在 AI 回复中展示；用户要求保存或创建文件时，再生成 `.html` 文件。

## 原生声明式组件（`mochi-widget` / `mochi-chart`）

1. **带 KPI 与滑块的参数模拟器（```` ```mochi-widget ````）**：
```json
{
  "title": "10万元在不同选择下的真实购买力变化",
  "metrics": [
    { "label": "纯现金期末购买力", "formula": "principal / pow(1 + inflation / 100, years)", "prefix": "¥", "decimals": 0 },
    { "label": "均值投资期末购买力", "formula": "principal * pow(1 + invest_rate / 100, years) / pow(1 + inflation / 100, years)", "prefix": "¥", "decimals": 0, "tone": "positive" }
  ],
  "chart": {
    "type": "area",
    "yLabel": "实际购买力",
    "xLabel": "持有时间（年）",
    "prefix": "¥",
    "xRange": { "from": 0, "to": "years", "step": 1 },
    "series": [
      { "name": "均值投资", "formula": "principal * pow(1 + invest_rate / 100, x) / pow(1 + inflation / 100, x)", "color": "#7dd3fc", "area": true },
      { "name": "纯现金 0%", "formula": "principal / pow(1 + inflation / 100, x)", "color": "#f472b6" }
    ]
  },
  "controlsTitle": "调整长期均值假设",
  "controls": [
    { "id": "principal", "label": "初始本金", "min": 10000, "max": 500000, "step": 10000, "default": 100000, "prefix": "¥" },
    { "id": "inflation", "label": "年均通胀率 (%)", "min": 0, "max": 10, "step": 0.5, "default": 3, "suffix": "%" },
    { "id": "invest_rate", "label": "投资年化均值 (%)", "min": 0, "max": 15, "step": 0.5, "default": 7, "suffix": "%" },
    { "id": "years", "label": "时间跨度（年）", "min": 5, "max": 40, "step": 1, "default": 20 }
  ],
  "footnote": "*所有曲线均已扣除通胀水分，展示折算为今日物价的真实购买力。"
}
```
2. **极简无框内联图表（```` ```mochi-chart ````）**：无需滑块时，设置 `"variant": "minimal"` 并给出 `"x"` 与 `"series"`（或环形图 `"type": "donut", "slices": [...]`），可直接嵌入回复，并显示悬停位置的数值提示。

## 输出位置

- 用户说“互动演示一下”“在对话中显示 HTML”时，直接在本条回复里输出下述完整 `html` 代码块，不用纯文本步骤图或文件链接代替。
- 已有演示文件时可以读取源码并内嵌展示，不必再次写入。用户只是要求讲解或展示时，不修改当前文档。
- 用户明确要求保存、创建或修改文件时，使用下面的文件要求。

## 插入 .mc 文档

- 用户要求在文档内插入时，先读取目标段落和相邻上下文，沿用其中的变量、术语和具体例子；已有正文不重复讲解。
- 用 `document_range_propose_edit` 在相关段落后插入独立的 `mochi-interactive` 围栏，内容为完整 HTML，包含 `<meta name="mochi-interactive" content="height=360">`、`<title>` 和 `</html>`。围栏前后留空行。使用读取返回的行范围和 `oldText` / `originalHash`，不猜行号。
- 文档内会直接呈现演示，不需要创建独立 `.html` 文件。已有演示只修改对应块，保持其他正文不变。
- 一块只说明一个机制：简短标题、最多一句必要说明、核心图形、必要控件和当前状态。不加欢迎语、重复定义、长篇总结和无关装饰，初始状态直接展示文中的例子。
- 使用下面的轻量引擎支持范围。聊天的渲染开关不限制用户明确要求的文档编辑，但工具权限与审批仍然生效。修改成功后简短报告位置，不在回复里再贴整份源码。

## 保存文件时的要求

- 用 `file_write` 写入工作区，扩展名 `.html`，文件名用中文主题名，如 `知识库/算法/深度优先搜索.html`。
- `<head>` 必须包含 `<meta name="mochi-interactive" content="1">`。没有这个标记的 HTML 会交给系统浏览器打开。
- 写一个 `<title>`；它显示在Inkcove标签页的工具栏。
- 所有代码内联在一个文件里：不引用 CDN、外部脚本、外部样式、字体或图片。
- 完成后告诉用户文件路径，并说明在文件树中单击即可打开。

## 直接内嵌在回复中

用户只是想看懂一个概念、不需要保存文件时，把同样的完整页面写成回复里的 ```html 代码块，Inkcove会显示为一张「点击运行」卡片：

- 页面写法与本指南相同，`<meta name="mochi-interactive" content="height=360">` 中的 `height` 是卡片高度（160–720）。
- 一条回复最多一个演示；代码块前后用一两句话说明要点，关闭互动内容的用户也能读懂。
- 用户在齿轮菜单中关闭「回复中的互动内容」时，不要输出这种代码块。

## Inkcove如何显示页面

- 元素按Inkcove主题原生排版成单列：块级元素自上而下排列，`flex`、`grid`、定位、宽度、颜色等页面样式不会生效。视觉效果放进 `<canvas>`。
- 页面 CSS 只读取两项：画布（或其祖先）的 `background` / `background-color`，以及形如 `.hidden { display: none; }` 的类名（可配合 `classList` 切换显示）。支持 `:root` 中的 `var(--x)`。
- 画布支持两种尺寸写法：写明 `width="640" height="300"` 按比例缩放（最宽 880 像素），或用 `style="width:100%;flex:1"` 配合 `getBoundingClientRect()` 自适应铺满卡片；`<meta name="mochi-interactive" content="height=360">` 按实际内容紧凑设定，不要为了保险额外留大块底边空白。相邻行内标签（如 `<b>标题</b> <span>说明</span>`）之间保留空格或 ` · ` 分隔。
- 同一段中的按钮、滑块、复选框、下拉框和文字会排成一行，放不下时换行。
- 带 `class` 的 `<span>` 显示为徽标；类名含 `active`、`current`、`top`、`highlight`、`selected`、`visit` 时使用强调色，适合标出栈顶、当前节点。

## 支持的 HTML

`h1`–`h6`、`p`、`div`/`section` 等容器、`ul`/`ol`/`li`、`table`、`pre`/`code`、`blockquote`、`hr`、`b`/`strong`/`i`/`em`、`br`、`canvas`、`button`、`label`、`input type="range|checkbox|radio|button"`、`select`/`option`、`progress`/`meter`。

不支持：`svg`、`img`、`video`、`audio`、`iframe`、`textarea`、文本或数字输入框。需要数值输入时用滑块或按钮。

## 支持的脚本

- 现代 JavaScript（ES2023）：`let/const`、箭头函数、类、解构、展开、模板字符串、生成器、`async/await`、`Map/Set`。生成器很适合把算法拆成一步一步的状态。
- DOM：`getElementById`、`querySelector(All)`（标签、`#id`、`.class`、属性、后代与子选择器）、`createElement`、`appendChild`/`append`/`remove`、`textContent`、`innerHTML`、`classList`、`dataset`、`hidden`、`style.display`、`disabled`、`value`、`checked`、`getBoundingClientRect`。
- 事件：`click`、`input`、`change`（控件）；`mousedown`/`mousemove`/`mouseup`/`click` 及对应的 `pointer*`（画布，带 `offsetX/offsetY`）；`keydown`（监听 `document`，`e.key` 如 `' '`、`'ArrowRight'`）；`DOMContentLoaded`、`load`、`resize`。也可用 `onclick="..."`。
- 计时：`setTimeout`、`setInterval`、`requestAnimationFrame`、`performance.now()`。切到其他标签时暂停。
- Canvas 2D：路径（`moveTo`、`lineTo`、`arc`、`arcTo`、`ellipse`、`rect`、`roundRect`、贝塞尔曲线）、`fill`/`stroke`、`fillRect`/`strokeRect`/`clearRect`、`fillText`/`measureText`、`font`、`textAlign`、`textBaseline`、`lineWidth`、`lineCap`、`lineJoin`、`setLineDash`、`globalAlpha`、`save`/`restore`、`translate`/`rotate`/`scale`/`setTransform`、`shadowBlur`/`shadowColor`（近似）、`isPointInPath`。颜色支持十六进制、`rgb()`、`hsl()` 和常用颜色名。
- 内存中的 `localStorage`（关闭标签即清空）、`console.log`。

不支持：网络（`fetch`、`XMLHttpRequest`、`WebSocket`）、`import`、`Worker`、`drawImage`、`getImageData`/`putImageData`、`Path2D`、`createPattern`、`clip()`、WebGL、音频。支持 `createLinearGradient` 线性渐变。

## 限制

- 每次回调最多运行 200 毫秒，页面初始化最多 1.5 秒；累计超时两次后页面停止。不要写忙等循环，长计算拆成多步。
- 脚本内存上限 32 MB。
- 每帧动画先 `clearRect(0, 0, canvas.width, canvas.height)` 再整幅重绘；不清屏的轨迹最多保留 3 万条绘制指令。

## 推荐结构

1. 标题与一两句说明（颜色图例写在说明里）。
2. 一个画布展示主要可视化，用 CSS 给画布设深色或浅色背景。
3. 一行控件：下一步、自动播放/暂停、重置、速度滑块，必要时加键盘快捷键。
4. 状态区：用徽标显示栈/队列，用有序列表记录步骤，用一段文字说明当前在做什么。

把算法写成生成器，每次 `next()` 返回一帧状态；`render()` 只根据状态重绘画布和状态区。

```html
<!doctype html>
<html lang="zh">
<head>
<meta charset="utf-8">
<meta name="mochi-interactive" content="1">
<title>冒泡排序</title>
<style>canvas { background: #0f172a; } .hidden { display: none; }</style>
</head>
<body>
<h1>冒泡排序</h1>
<p>橙色是正在比较的两项，绿色是已就位的元素。</p>
<canvas id="view" width="640" height="300"></canvas>
<div><button id="step">下一步</button><button id="play">自动播放</button><button id="reset">重置</button></div>
<p id="status"></p>
<script>
const canvas = document.getElementById('view'), ctx = canvas.getContext('2d');
let steps, state, timer = null;
function* bubble(a) {
  a = a.slice();
  for (let end = a.length - 1; end > 0; end--) {
    for (let i = 0; i < end; i++) {
      yield { a: a.slice(), i, end, text: `比较 ${a[i]} 和 ${a[i + 1]}` };
      if (a[i] > a[i + 1]) [a[i], a[i + 1]] = [a[i + 1], a[i]];
    }
  }
  yield { a, i: -1, end: 0, text: '排序完成' };
}
function render() {
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  const w = canvas.width / state.a.length;
  state.a.forEach((v, k) => {
    ctx.fillStyle = k === state.i || k === state.i + 1 ? '#f59e0b' : k > state.end ? '#22c55e' : '#64748b';
    ctx.fillRect(k * w + 4, canvas.height - v * 25, w - 8, v * 25);
  });
  document.getElementById('status').textContent = state.text;
}
function step() { const r = steps.next(); if (!r.done) { state = r.value; render(); } else stop(); }
function stop() { clearInterval(timer); timer = null; document.getElementById('play').textContent = '自动播放'; }
function reset() { stop(); steps = bubble([5, 3, 8, 1, 9, 2, 7]); step(); }
document.getElementById('step').addEventListener('click', step);
document.getElementById('reset').addEventListener('click', reset);
document.getElementById('play').addEventListener('click', () => {
  if (timer) return stop();
  document.getElementById('play').textContent = '暂停';
  timer = setInterval(step, 500);
});
reset();
</script>
</body>
</html>
```

## 写完前检查

- 有 `mochi-interactive` 标记和 `<title>`，没有外部资源。
- 只用上面列出的元素与接口；视觉信息都在画布或文字里，不依赖页面样式。
- 画布文字与背景对比清晰；控件文字简短（2–4 个字）。
- 初始状态已经绘制好，用户打开即可看到第一帧。
