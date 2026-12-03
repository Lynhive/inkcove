// 状态栏字数：演示事件订阅、状态栏条目与原生工具调用。
const { count } = require('./lib/count');

exports.activate = (context) => {
  const item = inkcove.ui.createStatusBarItem({
    id: 'words',
    text: '字数 —',
    tooltip: '点击刷新',
    command: 'example.word-count.refresh',
    alignment: 'right',
  }).show();
  context.subscriptions.push(item);

  async function refresh() {
    try {
      const doc = await inkcove.documents.active();
      if (!doc || typeof doc.content !== 'string') {
        item.text = '字数 —';
        return null;
      }
      const stats = count(doc.content);
      item.text = `${stats.characters} 字 · ${stats.paragraphs} 段`;
      item.tooltip = doc.path || '';
      return stats;
    } catch (error) {
      // 没有活动文档或宿主不支持时不是错误：保持占位即可。
      console.warn('无法读取活动文档：', error.message || error);
      item.text = '字数 —';
      return null;
    }
  }

  // 防抖：连续切换标签时只统计最后一次。
  let pending = null;
  const schedule = () => {
    if (pending) clearTimeout(pending);
    pending = setTimeout(() => { pending = null; refresh(); }, 150);
  };

  context.subscriptions.push(
    inkcove.commands.register('example.word-count.refresh', refresh),
    inkcove.documents.onDidActivate(schedule),
    inkcove.documents.onDidSave(schedule),
  );
  schedule();
};
