// 任务看板：演示完整视图控件、视图状态、对话框、菜单贡献点与上下文键。
const { h } = inkcove.ui;

const PRIORITIES = [
  { value: 'high', label: '高' },
  { value: 'normal', label: '普通' },
  { value: 'low', label: '低' },
];
const label = (value) => (PRIORITIES.find((p) => p.value === value) || PRIORITIES[1]).label;

const load = () => inkcove.storage.get('tasks', []);
function save(tasks) {
  inkcove.storage.set('tasks', tasks);
  // 上下文键自动加上插件 id 前缀：manifest 中写作 example.task-board.doneCount。
  inkcove.context.set('doneCount', tasks.filter((t) => t.done).length);
  inkcove.context.set('count', tasks.length);
}

function addTask(title, priority, file) {
  const text = String(title || '').trim();
  if (!text) return false;
  const tasks = load();
  tasks.push({ id: Date.now() + '-' + tasks.length, title: text, priority: priority || 'normal', file: file || '', done: false });
  save(tasks);
  return true;
}

function render(state) {
  const tasks = load();
  const open = tasks.filter((t) => !t.done);
  const byFile = {};
  for (const t of tasks) (byFile[t.file || '（未关联文件）'] ||= []).push(t);
  return h('column', null,
    h('row', null,
      h('text', { text: '任务看板', style: 'heading' }),
      h('badge', { text: `${open.length} 项待办`, tone: open.length ? 'accent' : 'muted' }),
    ),
    h('form', { id: 'add', submitLabel: '添加任务' },
      h('input', { name: 'title', label: '任务', placeholder: '要做什么？回车添加' }),
      h('select', { name: 'priority', label: '优先级', options: PRIORITIES, value: 'normal' }),
      h('checkbox', { name: 'linkActive', label: '关联当前文档' }),
    ),
    h('tabs', {
      name: 'tab',
      tabs: [
        {
          id: 'list', label: '列表', children: [
            tasks.length
              ? h('table', {
                name: 'sort',
                sortable: true,
                rowAction: 'toggle',
                columns: [
                  { key: 'state', title: '状态', width: 0.6 },
                  { key: 'title', title: '任务', width: 2 },
                  { key: 'priority', title: '优先级', width: 0.8 },
                ],
                rows: tasks.map((t) => ({ state: t.done ? '✓' : '○', title: t.title, priority: label(t.priority), value: t.id })),
              })
              : h('text', { text: '还没有任务。', tone: 'muted' }),
          ],
        },
        {
          id: 'files', label: '按文件', children: [
            h('tree', {
              name: 'expanded',
              action: 'toggle',
              items: Object.entries(byFile).map(([file, items]) => ({
                id: 'file:' + file,
                label: file,
                description: `${items.length} 项`,
                expanded: true,
                children: items.map((t) => ({ id: t.id, label: (t.done ? '✓ ' : '○ ') + t.title, value: t.id })),
              })),
            }),
          ],
        },
      ],
    }),
    h('toggle', { name: 'compact', label: '完成后自动清除', id: 'compactChanged' }),
    state.compact ? h('text', { text: '已开启：完成的任务会被立即移除。', style: 'caption', tone: 'muted' }) : null,
  );
}

let view;

async function toggle(id) {
  const tasks = load();
  const task = tasks.find((t) => t.id === id);
  if (!task) return;
  task.done = !task.done;
  save(view.state.compact ? tasks.filter((t) => !t.done) : tasks);
}

exports.activate = (context) => {
  save(load()); // 启动时同步上下文键
  view = inkcove.ui.registerView('tasks', {
    render,
    async onAction(action, value, state) {
      if (action === 'add') {
        let file = '';
        if (value.linkActive) {
          const doc = await inkcove.documents.active().catch(() => null);
          file = (doc && doc.path) || '';
        }
        if (addTask(value.title, value.priority, file)) view.setState({ title: '' });
      } else if (action === 'toggle') {
        await toggle(value);
      } else if (action === 'compactChanged' && value) {
        save(load().filter((t) => !t.done));
      }
    },
  });
  context.subscriptions.push(
    view,
    inkcove.commands.register('example.task-board.open', () => inkcove.ui.openView('tasks')),
    inkcove.commands.register('example.task-board.quickAdd', async () => {
      const title = await inkcove.ui.showInputBox({ title: '快速添加任务', placeholder: '任务内容' });
      if (!title) return false;
      const priority = await inkcove.ui.showQuickPick(PRIORITIES, { placeholder: '选择优先级' });
      if (!priority) return false;
      addTask(title, priority.value);
      view.refresh();
      return true;
    }),
    inkcove.commands.register('example.task-board.addFile', async (target) => {
      const file = target && target.path ? String(target.path) : '';
      inkcove.context.set('busy', true);
      try {
        const title = await inkcove.ui.showInputBox({ title: '为文件创建任务', prompt: file, value: '阅读 ' + file.split(/[\\/]/).pop() });
        if (!title) return false;
        addTask(title, 'normal', file);
        view.refresh();
        return true;
      } finally {
        inkcove.context.set('busy', false);
      }
    }),
    inkcove.commands.register('example.task-board.clearDone', async () => {
      const done = load().filter((t) => t.done).length;
      if (!(await inkcove.ui.showConfirm(`清除 ${done} 项已完成任务？`, { danger: true, confirmLabel: '清除' }))) return false;
      save(load().filter((t) => !t.done));
      view.refresh();
      return true;
    }),
    inkcove.commands.register('example.task-board.refresh', () => view.refresh()),
  );
};

exports.count = () => load().length;
