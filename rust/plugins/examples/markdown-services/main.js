// example.markdown-services：可替换服务与中间件（手册第 13 章）。
const SNIPPETS = [
  { title: 'Markdown 表格', detail: '| 列 | 列 |\n| --- | --- |' },
  { title: '待办清单', detail: '- [ ] 事项' },
  { title: '折叠块', detail: '<details><summary>标题</summary>内容</details>' },
];
// 搜索别名：把常见缩写展开成完整的词。
const ALIASES = { 'md': 'Markdown', 'todo': '待办' };

function splitRows(content, path) {
  const sep = /\.tsv$/i.test(path || '') ? '\t' : ',';
  return content.trimEnd().split(/\r?\n/).filter((l) => l.length).map((line) => line.split(sep).map((c) => c.trim()));
}

exports.activate = (context) => {
  const subs = context.subscriptions;

  subs.push(inkcove.search.registerProvider('snippets', ({ query, limit }) =>
    SNIPPETS.filter((s) => s.title.toLowerCase().includes(query.toLowerCase())).slice(0, limit || 20)));

  subs.push(inkcove.formatting.registerFormatter('csv', ({ content, path }) => {
    const rows = splitRows(content, path);
    const widths = rows.reduce((w, r) => r.map((c, i) => Math.max(w[i] || 0, c.length)), []);
    return rows.map((r) => r.map((c, i) => (i === r.length - 1 ? c : c.padEnd(widths[i]))).join(', ')).join('\n') + '\n';
  }));

  subs.push(inkcove.preview.registerProvider('csv', ({ content, path }) => {
    const [head = [], ...rows] = splitRows(content, path);
    const h = inkcove.ui.h;
    return h('column', null,
      h('text', { text: path.split(/[\/]/).pop(), style: 'heading' }),
      h('text', { text: `${rows.length} 行 · ${head.length} 列`, style: 'caption', tone: 'muted' }),
      h('table', {
        columns: head.map((c, i) => ({ key: String(i), title: c })),
        rows: rows.slice(0, 500).map((r) => Object.fromEntries(head.map((_, i) => [String(i), r[i] || '']))),
      }));
  }));

  subs.push(inkcove.workflows.registerNode('word-count', ({ input, config }) => {
    const text = typeof input === 'string' ? input : String((input && (input.text || input.content)) || '');
    const words = (text.match(/[一-鿿]|[A-Za-z0-9]+/g) || []).length;
    if (config && config.minWords && words < config.minWords) throw new Error(`字数 ${words} 少于 ${config.minWords}`);
    return { words, paragraphs: text.split(/\n\s*\n/).filter((p) => p.trim()).length };
  }));

  // 搜索前展开别名（search.willQuery 拦截器）。
  subs.push(inkcove.hooks.use('search.willQuery', {
    before(p) {
      const expanded = ALIASES[p.query.toLowerCase()];
      if (expanded) p.query = expanded;
    },
  }));

  // 保存前中间件：before 去掉行尾空格；after 记录最后一次保存；onError 兜底按原文保存。
  subs.push(inkcove.hooks.use('document.willSave', {
    priority: 10,
    before(p) {
      if (/\.md$/i.test(p.path)) p.content = p.content.replace(/[ \t]+$/gm, '');
    },
    after(p) {
      inkcove.storage.set('lastSaved', p.path);
    },
    onError(error) {
      console.warn('保存前整理失败，按原文保存：', error.message);
    },
  }));
};
