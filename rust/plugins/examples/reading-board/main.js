// 阅读看板：演示声明式视图、视图交互、私有存储、自定义事件与插件间调用。
const { h } = inkcove.ui;

const load = () => inkcove.storage.get('items', []);
const save = (items) => {
  inkcove.storage.set('items', items);
  // 自定义事件必须以插件 id 开头；其他插件可以 inkcove.events.on('example.reading-board.changed', …)。
  inkcove.events.emit('example.reading-board.changed', { count: items.length });
};

function boardView() {
  const items = load();
  const done = items.filter((i) => i.done).length;
  return h('column', null,
    h('text', { text: '阅读看板', style: 'heading' }),
    h('progress', { value: items.length ? done / items.length : 0, label: `已读 ${done} / ${items.length}` }),
    items.length
      ? h('list', {
        items: items.map((item, index) => ({
          id: 'toggle',
          label: item.title,
          description: item.path,
          badge: item.done ? '已读' : '未读',
          value: index,
        })),
      })
      : h('text', { text: '还没有条目。打开一篇文档后点击下面的按钮。', tone: 'muted' }),
    h('row', null,
      h('button', { id: 'add', label: '加入当前文档', variant: 'primary' }),
      h('button', { id: 'clear', label: '清除已读', variant: 'secondary' }),
    ),
  );
}

function overviewView() {
  const items = load();
  const done = items.filter((i) => i.done);
  return h('column', null,
    h('text', { text: '阅读统计', style: 'title' }),
    h('section', { title: '概览' },
      h('keyValue', {
        items: [
          { key: '条目', value: String(items.length) },
          { key: '已读', value: String(done.length) },
          { key: '未读', value: String(items.length - done.length) },
        ],
      }),
    ),
    h('divider'),
    h('section', { title: '最近读完' },
      done.length
        ? h('list', { items: done.slice(-10).reverse().map((i) => ({ id: 'open', label: i.title, value: i.path })) })
        : h('text', { text: '暂无', tone: 'muted' }),
    ),
  );
}

async function addActive() {
  const doc = await inkcove.documents.active();
  if (!doc || !doc.path) {
    inkcove.ui.showWarningMessage('请先打开一篇文档');
    return false;
  }
  const items = load();
  if (!items.some((i) => i.path === doc.path)) {
    items.push({ title: doc.title || doc.path, path: doc.path, done: false, addedAt: Date.now() });
    save(items);
  }
  return true;
}

let board;
let overview;
const refreshAll = () => { board.refresh(); overview.refresh(); };

exports.activate = (context) => {
  board = inkcove.ui.registerView('board', {
    render: boardView,
    async onAction(action, value) {
      const items = load();
      if (action === 'toggle' && items[value]) {
        items[value].done = !items[value].done;
        save(items);
      } else if (action === 'clear') {
        save(items.filter((i) => !i.done));
      } else if (action === 'add') {
        await addActive();
      }
      overview.refresh(); // 当前视图在 onAction 之后自动重新渲染
    },
  });
  overview = inkcove.ui.registerView('overview', {
    render: overviewView,
    onAction(action, value) {
      if (action === 'open' && value) inkcove.ui.openFile(value);
    },
  });
  context.subscriptions.push(
    board,
    overview,
    inkcove.commands.register('example.reading-board.addActive', async () => {
      const added = await addActive();
      if (added) refreshAll();
      return added;
    }),
    inkcove.commands.register('example.reading-board.open', () => inkcove.ui.openView('board')),
    // 文件被删除或改名时同步清单。
    inkcove.workspace.onDidDeleteFile((e) => {
      const items = load();
      const next = items.filter((i) => i.path !== e.path);
      if (next.length !== items.length) { save(next); refreshAll(); }
    }),
    inkcove.workspace.onDidRenameFile((e) => {
      const items = load();
      let changed = false;
      for (const item of items) if (item.path === e.oldPath) { item.path = e.path; changed = true; }
      if (changed) { save(items); refreshAll(); }
    }),
  );
};

// 供其他插件调用：inkcove.plugins.invoke('example.reading-board', 'unreadCount')
exports.unreadCount = () => load().filter((i) => !i.done).length;
