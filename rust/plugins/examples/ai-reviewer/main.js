// example.ai-reviewer：扩展平台 2.0 的 AI 能力（手册第 14 章）。
const DEFAULT_TERMS = { 'Inkcove': '本地优先的知识库应用', 'Agent': '可以调用工具、多轮完成任务的 AI 助手' };

function terms() {
  try {
    return Object.assign({}, DEFAULT_TERMS, JSON.parse(inkcove.storage.get('terms', '{}')));
  } catch (_) {
    return DEFAULT_TERMS;
  }
}

// 双 Agent 流水线：审稿人给出意见 → 改写者按意见改写。也作为导出供其他插件调用。
async function review(path) {
  const notes = await inkcove.ai.run({
    agent: 'plugin:example.ai-reviewer/reviewer',
    prompt: `请审读 ${path}，列出最重要的三条修改建议。`,
  });
  const rewrite = await inkcove.ai.run({
    agent: 'plugin:example.ai-reviewer/writer',
    messages: [{ role: 'user', content: `原文路径：${path}\n\n审稿意见：\n${notes.content}\n\n请改写第一条意见涉及的段落。` }],
  });
  return { notes: notes.content, rewrite: rewrite.content, toolCalls: notes.toolCalls + rewrite.toolCalls };
}
exports.review = review;

exports.activate = (context) => {
  const subs = context.subscriptions;

  subs.push(inkcove.ai.registerTool('word_stats', ({ text }) => ({
    characters: text.length,
    paragraphs: text.split(/\n\s*\n/).filter((p) => p.trim()).length,
  })));

  // 补充上下文：只附上消息里出现的术语（没有就不提供）。
  subs.push(inkcove.ai.registerContextProvider('glossary', ({ message }) => {
    const hits = Object.entries(terms()).filter(([word]) => (message || '').includes(word));
    return hits.length ? { title: '相关术语', content: hits.map(([w, d]) => `${w}：${d}`).join('\n') } : null;
  }));

  // 工具执行策略：只能收紧。删除文件一律拒绝；写入“合同/”需要用户确认。
  subs.push(inkcove.ai.onWillExecuteTool((call) => {
    if (call.name === 'file_delete' || call.name === 'folder_delete') {
      call.decision = 'deny';
      call.reason = '审稿助手禁止 AI 删除文件';
    } else if (call.name === 'file_write' && String(call.args.path || '').startsWith('合同/')) {
      call.decision = 'ask';
      call.reason = '写入合同文件需要你确认';
    }
  }));

  // 模型路由：短问题改用配置的轻量模型。
  subs.push(inkcove.ai.onWillSelectModel((p) => {
    const quick = inkcove.config.get('quickModel');
    if (quick && p.message.length < 80 && !p.provider) p.model = quick;
  }));

  // 回复后处理。
  subs.push(inkcove.ai.onWillCompleteResponse((p) => {
    if (inkcove.config.get('signature')) p.content += '\n\n— 已经过审稿助手';
  }));

  subs.push(inkcove.ai.onDidExecuteTool(({ name, ok, durationMs }) => {
    if (!ok) console.warn(`工具 ${name} 失败（${durationMs} ms）`);
  }));

  subs.push(inkcove.commands.register('example.ai-reviewer.review', async () => {
    const doc = await inkcove.documents.active();
    if (!doc || !doc.path) return inkcove.ui.showWarningMessage('请先打开一篇笔记');
    inkcove.ui.showInformationMessage('审稿中……');
    try {
      const result = await review(doc.path);
      inkcove.ui.showInformationMessage(result.notes.slice(0, 200));
      return result;
    } catch (error) {
      inkcove.ui.showErrorMessage('审稿失败：' + error.message);
    }
  }));
};
