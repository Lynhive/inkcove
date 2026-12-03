// 保存时整理格式：演示拦截器（filter 钩子）。
//
// 拦截器在界面线程等待期间同步执行，必须很快完成（≤ 250 ms），
// 不能调用 tools / fetch / commands.execute 等可能阻塞的 API。
// 这里只做纯字符串处理，并且只改写清单中标为可修改的字段 content。

function format(content, options) {
  let text = content;
  if (options.trimTrailingWhitespace) {
    // Markdown 行尾两个空格表示强制换行，予以保留。
    text = text.replace(/(\S)[ \t]+$/gm, (match, last) => (match.slice(1) === '  ' ? match : last));
  }
  if (options.cjkSpacing) {
    text = text
      .replace(/([㐀-鿿])([A-Za-z0-9])/g, '$1 $2')
      .replace(/([A-Za-z0-9])([㐀-鿿])/g, '$1 $2');
  }
  if (options.finalNewline && text.length > 0 && !text.endsWith('\n')) {
    text += '\n';
  }
  return text;
}

exports.activate = (context) => {
  context.subscriptions.push(
    inkcove.documents.onWillSave((payload) => {
      if (!inkcove.config.get('enabled')) return;
      if (!/\.(md|markdown|txt)$/i.test(payload.path)) return;
      payload.content = format(payload.content, inkcove.config.all());
    }),
    inkcove.commands.register('example.save-formatter.toggle', () => {
      const next = !inkcove.config.get('enabled');
      inkcove.config.set('enabled', next);
      inkcove.ui.showInformationMessage(next ? '保存时整理格式：已开启' : '保存时整理格式：已关闭');
      return next;
    }),
  );
};

// 导出纯函数，其他插件可以通过 inkcove.plugins.invoke('example.save-formatter', 'format', text, options) 复用。
exports.format = format;
