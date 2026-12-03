// AI 工具箱：演示 AI 工具、AI Skill 与 ai.willSendMessage 拦截器。

const WEEKDAYS = ['日', '一', '二', '三', '四', '五', '六'];

function isoWeek(date) {
  const d = new Date(Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()));
  const day = d.getUTCDay() || 7;
  d.setUTCDate(d.getUTCDate() + 4 - day);
  const yearStart = new Date(Date.UTC(d.getUTCFullYear(), 0, 1));
  return Math.ceil(((d - yearStart) / 86400000 + 1) / 7);
}

function dateInfo() {
  const now = new Date();
  const pad = (n) => String(n).padStart(2, '0');
  return {
    date: `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`,
    weekday: `星期${WEEKDAYS[now.getDay()]}`,
    isoWeek: isoWeek(now),
  };
}

function outline(markdown) {
  const headings = [];
  let fenced = false;
  markdown.split('\n').forEach((line, index) => {
    if (/^\s*```/.test(line)) fenced = !fenced;
    if (fenced) return;
    const m = /^(#{1,6})\s+(.+?)\s*#*\s*$/.exec(line);
    if (m) headings.push({ level: m[1].length, text: m[2], line: index + 1 });
  });
  return headings;
}

exports.activate = (context) => {
  context.subscriptions.push(
    // 工具处理器收到模型给出的参数对象；返回值必须可 JSON 序列化。
    inkcove.ai.registerTool('document_outline', async ({ path }) => {
      if (typeof path !== 'string' || !path) throw new Error('缺少 path');
      const content = await inkcove.workspace.readFile(path);
      return { path, headings: outline(content) };
    }),
    inkcove.ai.registerTool('date_info', () => dateInfo()),

    // 发送前展开占位符。拦截器只能修改 text 字段，必须快速完成。
    inkcove.ai.onWillSendMessage((payload) => {
      if (!payload.text.includes('{{')) return;
      const info = dateInfo();
      payload.text = payload.text
        .replace(/\{\{today\}\}/g, info.date)
        .replace(/\{\{weekday\}\}/g, info.weekday);
    }),
  );
};

exports.outline = outline;
