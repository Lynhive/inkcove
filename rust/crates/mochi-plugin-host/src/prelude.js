// Inkcove插件运行时前导脚本：在插件代码之前执行，定义全局 `inkcove` API。
//
// 宿主只暴露一个原生桥 `__host`（call/log/now/compile），本脚本读取后立即从全局删除。
// 所有能力都经 `__host.call(op, json)` 进入 Rust，由宿主按插件清单权限逐次检查；
// 这里的 JavaScript 只负责易用性封装，不是安全边界。
(function (global) {
  'use strict';
  const host = global.__host;
  const info = JSON.parse(global.__plugin_info);
  delete global.__host;
  delete global.__plugin_info;

  // ---------------------------------------------------------------- 基础设施
  function errorText(e) {
    if (e instanceof Error) {
      const head = (e.name || 'Error') + ': ' + e.message;
      return e.stack ? head + '\n' + String(e.stack).trim() : head;
    }
    if (typeof e === 'string') return e;
    try { return JSON.stringify(e); } catch (_) { return String(e); }
  }
  function show(v) {
    if (typeof v === 'string') return v;
    if (v instanceof Error) return errorText(v);
    if (v === undefined) return 'undefined';
    if (typeof v === 'function') return '[Function ' + (v.name || 'anonymous') + ']';
    try { return JSON.stringify(v); } catch (_) { return String(v); }
  }
  function call(op, args) {
    const r = JSON.parse(host.call(op, JSON.stringify(args === undefined ? {} : args)));
    if (!r.ok) {
      const e = new Error(r.error);
      e.code = r.code || 'E_HOST';
      throw e;
    }
    return r.value;
  }
  function acall(op, args) {
    try { return Promise.resolve(call(op, args)); } catch (e) { return Promise.reject(e); }
  }
  function log(level, args) { host.log(level, Array.prototype.map.call(args, show).join(' ')); }
  global.console = {
    debug() { log(0, arguments); },
    log() { log(1, arguments); },
    info() { log(1, arguments); },
    warn() { log(2, arguments); },
    error() { log(3, arguments); },
  };

  class Disposable {
    constructor(fn) { this._fn = fn; }
    dispose() { const fn = this._fn; this._fn = null; if (fn) fn(); }
    static from(...items) {
      return new Disposable(() => items.forEach((d) => d && typeof d.dispose === 'function' && d.dispose()));
    }
  }

  // 计时器由宿主事件循环驱动：宿主询问 nextTimer，到期时调用 runTimers。
  let timerSeq = 0;
  const timers = new Map();
  function addTimer(fn, ms, args, repeat) {
    if (typeof fn !== 'function') throw new TypeError('计时器回调必须是函数');
    const id = ++timerSeq;
    const delay = Math.max(repeat ? 10 : 0, Number(ms) || 0);
    timers.set(id, { fn, args, due: host.now() + delay, interval: repeat ? delay : 0 });
    return id;
  }
  global.setTimeout = (fn, ms, ...args) => addTimer(fn, ms, args, false);
  global.setInterval = (fn, ms, ...args) => addTimer(fn, ms, args, true);
  global.clearTimeout = (id) => { timers.delete(id); };
  global.clearInterval = global.clearTimeout;
  global.queueMicrotask = (fn) => { Promise.resolve().then(fn); };

  // ---------------------------------------------------------------- 事件与拦截器
  function matches(pattern, name) {
    if (pattern === '*' || pattern === name) return true;
    if (pattern.endsWith('.*')) {
      const prefix = pattern.slice(0, -1);
      return name.length > prefix.length && name.startsWith(prefix);
    }
    return false;
  }
  const listeners = new Map();
  function on(name, fn) {
    if (typeof name !== 'string' || !name) throw new TypeError('事件名必须是非空字符串');
    if (typeof fn !== 'function') throw new TypeError('事件处理器必须是函数');
    let list = listeners.get(name);
    if (!list) {
      call('events.subscribe', { name });
      list = [];
      listeners.set(name, list);
    }
    list.push(fn);
    return new Disposable(() => {
      const current = listeners.get(name);
      if (!current) return;
      const i = current.indexOf(fn);
      if (i >= 0) current.splice(i, 1);
      if (current.length === 0) {
        listeners.delete(name);
        try { call('events.unsubscribe', { name }); } catch (_) { /* 宿主已停止 */ }
      }
    });
  }
  function once(name, fn) {
    const d = on(name, (payload) => { d.dispose(); return fn(payload); });
    return d;
  }
  // 中间件：每个插件对每个钩子只在宿主登记一次（优先级取本插件最高者、阶段取并集），
  // 本插件内的多个中间件按优先级在这里依次执行。
  const filterHooks = new Set(info.filters || []);
  const interceptors = new Map();
  const PHASES = ['before', 'after', 'around'];
  const warned = new Set();
  function deprecated(api, replacement) {
    if (warned.has(api)) return;
    warned.add(api);
    console.warn(api + ' 已弃用，请改用 ' + replacement + '（运行 inkcove-plugin migrate 可自动改写）');
  }
  function syncInterceptor(name) {
    const list = interceptors.get(name);
    if (!list || list.length === 0) {
      interceptors.delete(name);
      try { call('hooks.release', { name }); } catch (_) { /* 宿主已停止 */ }
      return;
    }
    const phases = PHASES.filter((p) => list.some((e) => typeof e[p] === 'function'));
    call('hooks.intercept', { name, priority: list[0].priority, phases });
  }
  function use(name, middleware) {
    const m = typeof middleware === 'function' ? { before: middleware } : Object.assign({}, middleware || {});
    for (const key of ['before', 'after', 'around', 'onError']) {
      if (m[key] !== undefined && typeof m[key] !== 'function') throw new TypeError('中间件的 ' + key + ' 必须是函数');
    }
    if (!m.before && !m.after && !m.around) throw new TypeError('中间件需要 before、after 或 around 之一');
    if (!filterHooks.has(name)) {
      // 通知类钩子没有可修改的载荷：after 等价于订阅事件。
      if (m.before || m.around) throw new TypeError(name + ' 是通知类钩子，只能使用 after');
      return on(name, (payload) => Promise.resolve().then(() => m.after(payload, { hook: name, phase: 'after' })).catch((e) => {
        if (m.onError) return m.onError(e, payload, { hook: name, phase: 'after' });
        throw e;
      }));
    }
    const entry = Object.assign({ priority: Number(m.priority || 0) | 0 }, m);
    let list = interceptors.get(name);
    if (!list) { list = []; interceptors.set(name, list); }
    list.push(entry);
    list.sort((a, b) => b.priority - a.priority);
    try { syncInterceptor(name); } catch (e) { list.splice(list.indexOf(entry), 1); syncInterceptor(name); throw e; }
    return new Disposable(() => {
      const current = interceptors.get(name);
      if (!current) return;
      const i = current.indexOf(entry);
      if (i >= 0) current.splice(i, 1);
      syncInterceptor(name);
    });
  }
  function intercept(name, fn, options) {
    deprecated('inkcove.hooks.intercept', 'inkcove.hooks.use(name, { before })');
    if (typeof fn !== 'function') throw new TypeError('拦截器必须是函数');
    return use(name, { before: fn, priority: options && options.priority });
  }
  const events = {
    on, once,
    emit(name, payload) { return call('events.emit', { name, payload: payload === undefined ? null : payload }); },
  };
  const hooks = { use, intercept };

  // ---------------------------------------------------------------- 命令
  const commandHandlers = new Map();
  const commands = {
    register(id, handler, options) {
      if (typeof handler !== 'function') throw new TypeError('命令处理器必须是函数');
      if (commandHandlers.has(id)) throw new Error('命令已注册：' + id);
      call('commands.register', Object.assign({ id }, options || {}));
      commandHandlers.set(id, handler);
      return new Disposable(() => {
        commandHandlers.delete(id);
        try { call('commands.unregister', { id }); } catch (_) { /* 宿主已停止 */ }
      });
    },
    execute(id, ...args) {
      const own = commandHandlers.get(id);
      if (own) {
        try { return Promise.resolve(own(...args)); } catch (e) { return Promise.reject(e); }
      }
      return acall('commands.execute', { id, args });
    },
    list() { return call('commands.list'); },
  };

  // ---------------------------------------------------------------- 界面
  function h(type, props, ...children) {
    const node = Object.assign({ type }, props || {});
    const flat = children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false);
    if (flat.length) node.children = flat.map((c) => (typeof c === 'object' ? c : { type: 'text', text: String(c) }));
    return node;
  }
  const views = new Map();
  function renderView(id) {
    const provider = views.get(id);
    if (!provider) throw new Error('视图未注册：' + id);
    const out = provider.render(call('ui.view.getState', { view: id }) || {});
    const push = (tree) => call('ui.view.update', { view: id, tree: tree || h('column') });
    return out && typeof out.then === 'function' ? out.then(push) : push(out);
  }
  function createStatusBarItem(options) {
    const o = options || {};
    const id = String(o.id || 'item' + (++timerSeq));
    let visible = false;
    const state = { text: '', tooltip: '', command: null, when: '', alignment: o.alignment === 'right' ? 'right' : 'left', priority: Number(o.priority || 0) | 0 };
    const sync = () => { if (visible) call('ui.statusBar.set', Object.assign({ id }, state)); };
    const item = {
      id,
      get text() { return state.text; }, set text(v) { state.text = String(v); sync(); },
      get tooltip() { return state.tooltip; }, set tooltip(v) { state.tooltip = String(v || ''); sync(); },
      get command() { return state.command; }, set command(v) { state.command = v ? String(v) : null; sync(); },
      get when() { return state.when; }, set when(v) { state.when = String(v || ''); sync(); },
      show() { visible = true; sync(); return item; },
      hide() { if (visible) { visible = false; call('ui.statusBar.remove', { id }); } return item; },
      dispose() { try { item.hide(); } catch (_) { /* 宿主已停止 */ } },
    };
    if (o.text !== undefined) state.text = String(o.text);
    if (o.tooltip !== undefined) state.tooltip = String(o.tooltip);
    if (o.command !== undefined) state.command = o.command;
    if (o.when !== undefined) state.when = String(o.when || '');
    return item;
  }
  const notify = (level) => (message) => call('ui.notify', { level, message: show(message) });
  // 对话框：宿主返回票据，用户回答后经 resolve 分发兑现。
  const prompts = new Map();
  function prompt(kind, options) {
    const ticket = call('ui.prompt', { kind, options });
    return new Promise((resolve) => prompts.set(ticket, resolve));
  }
  function showQuickPick(items, options) {
    const list = Array.from(items || []);
    const o = options || {};
    return prompt('pick', { placeholder: o.placeholder, items: list }).then((index) =>
      (index === null || index === undefined ? undefined : list[index]));
  }
  const ui = {
    h,
    showInformationMessage: notify('info'),
    showWarningMessage: notify('warning'),
    showErrorMessage: notify('error'),
    createStatusBarItem,
    registerView(id, provider) {
      const p = typeof provider === 'function' ? { render: provider } : provider;
      if (!p || typeof p.render !== 'function') throw new TypeError('视图提供者需要 render() 函数');
      views.set(id, p);
      return {
        id,
        refresh() { return renderView(id); },
        get state() { return call('ui.view.getState', { view: id }) || {}; },
        setState(patch, options) {
          call('ui.view.setState', { view: id, state: patch || {}, replace: !!(options && options.replace) });
          return renderView(id);
        },
        dispose() { views.delete(id); },
      };
    },
    showInputBox(options) {
      return prompt('input', options || {}).then((v) => (v === null || v === undefined ? undefined : String(v)));
    },
    showQuickPick,
    showConfirm(message, options) {
      return prompt('confirm', Object.assign({}, options || {}, { message: show(message) })).then((v) => v === true);
    },
    refresh(id) { return renderView(id); },
    refreshView(id) { deprecated('inkcove.ui.refreshView', 'inkcove.ui.refresh'); return renderView(id); },
    openView(id) { return call('ui.view.open', { view: id }); },
    openFile(path) { return call('ui.openFile', { path }); },
    insertText(text) { return call('ui.insertText', { text: String(text) }); },
  };

  // ---------------------------------------------------------------- 原生工具与工作区
  const tools = {
    call(name, args) { return acall('tools.call', { name, args: args || {} }); },
    list() { return call('tools.list'); },
  };
  const workspace = {
    root: info.workspace,
    async readFile(path) { return (await tools.call('file_read', { path })).content; },
    writeFile(path, content, options) {
      return tools.call('file_write', { path, content: String(content), mode: (options && options.overwrite) === false ? 'create' : 'overwrite' });
    },
    createFile(path, content) { return tools.call('file_write', { path, content: String(content || ''), mode: 'create' }); },
    list(path) { return tools.call('folder_list', path ? { path } : {}); },
    createFolder(path) {
      const clean = String(path).replace(/[\\]/g, '/').replace(/[/]+$/, '');
      const i = clean.lastIndexOf('/');
      return tools.call('folder_create', i < 0 ? { name: clean } : { parentPath: clean.slice(0, i), name: clean.slice(i + 1) });
    },
    deleteFile(path) { return tools.call('file_delete', { path }); },
    deleteFolder(path) { return tools.call('folder_delete', { path }); },
    rename(path, newPath) { return tools.call('path_rename', { oldPath: path, newPath }); },
    search(query, options) { return tools.call('content_search', Object.assign({ query }, options || {})); },
    onDidCreateFile(fn) { return on('file.created', fn); },
    onDidChangeFile(fn) { return on('file.changed', fn); },
    onDidDeleteFile(fn) { return on('file.deleted', fn); },
    onDidRenameFile(fn) { return on('file.renamed', fn); },
  };
  const documents = {
    active() { return tools.call('current_document_get', {}); },
    onDidOpen(fn) { return on('document.opened', fn); },
    onDidClose(fn) { return on('document.closed', fn); },
    onDidActivate(fn) { return on('document.activated', fn); },
    onDidSave(fn) { return on('document.saved', fn); },
    onWillSave(fn, options) { return use('document.willSave', { before: fn, priority: options && options.priority }); },
  };
  const settings = {
    async get(key) {
      const out = await tools.call('settings_get', { keys: [String(key)] });
      const entry = out && out.settings && out.settings[0];
      return entry ? entry.value : undefined;
    },
    update(key, value) { return tools.call('settings_update', { changes: [{ key: String(key), value }] }); },
    list(category) { return tools.call('settings_list', category ? { category } : {}); },
    onDidChange(fn) { return on('settings.changed', fn); },
  };

  // ---------------------------------------------------------------- 存储、配置、网络
  const storage = {
    get(key, fallback) { const v = call('storage.get', { key }); return v === null || v === undefined ? fallback : v; },
    set(key, value) { call('storage.set', { key, value: value === undefined ? null : value }); },
    delete(key) { call('storage.delete', { key }); },
    keys() { return call('storage.keys'); },
  };
  const config = {
    get(key) { return call('config.get', { key }); },
    all() { return call('config.get', {}); },
    set(key, value) { call('config.set', { key, value: value === undefined ? null : value }); },
  };
  function fetch(url, init) {
    const o = init || {};
    return acall('net.fetch', {
      url: String(url),
      method: o.method || 'GET',
      headers: o.headers || {},
      body: o.body === undefined || o.body === null ? null : (typeof o.body === 'string' ? o.body : JSON.stringify(o.body)),
      timeoutMs: o.timeoutMs,
    }).then((r) => ({
      ok: r.status >= 200 && r.status < 300,
      status: r.status,
      headers: r.headers,
      text() { return Promise.resolve(r.body); },
      json() { return Promise.resolve().then(() => JSON.parse(r.body)); },
    }));
  }

  // ---------------------------------------------------------------- AI
  const aiTools = new Map();
  const ai = {
    registerTool(name, handler) {
      if (typeof handler !== 'function') throw new TypeError('AI 工具处理器必须是函数');
      call('ai.registerTool', { name });
      aiTools.set(name, handler);
      return new Disposable(() => aiTools.delete(name));
    },
    onWillSendMessage(fn, options) { return use('ai.willSendMessage', { before: fn, priority: options && options.priority }); },
    onWillSelectModel(fn, options) { return use('ai.willSelectModel', { before: fn, priority: options && options.priority }); },
    onWillExecuteTool(fn, options) { return use('ai.tool.willExecute', { before: fn, priority: options && options.priority }); },
    onDidExecuteTool(fn) { return on('ai.tool.executed', fn); },
    onWillCompleteResponse(fn, options) { return use('ai.responseWillComplete', { before: fn, priority: options && options.priority }); },
    registerContextProvider(id, provide) {
      if (typeof provide !== 'function') throw new TypeError('上下文提供者必须是函数');
      return services.register('ai.context', id, { provide });
    },
    registerModelProvider(id, provider) {
      const impl = typeof provider === 'function' ? { complete: provider } : provider;
      if (!impl || typeof impl.complete !== 'function') throw new TypeError('模型服务需要 complete(request) 函数');
      return services.register('ai.model', id, impl);
    },
    agents() { return call('ai.agents'); },
    run(options) {
      const o = typeof options === 'string' ? { prompt: options } : Object.assign({}, options || {});
      return acall('ai.run', o);
    },
    onDidSendMessage(fn) { return on('ai.messageSent', fn); },
    onDidCompleteResponse(fn) { return on('ai.responseCompleted', fn); },
  };

  const serviceImpls = new Map();
  const services = {
    register(service, id, impl) {
      if (!impl || (typeof impl !== 'function' && typeof impl !== 'object')) throw new TypeError('服务实现必须是函数或对象');
      const key = service + '/' + id;
      if (serviceImpls.has(key)) throw new Error('服务实现已登记：' + key);
      call('services.register', { service, id });
      serviceImpls.set(key, impl);
      return new Disposable(() => {
        serviceImpls.delete(key);
        try { call('services.unregister', { service, id }); } catch (_) { /* 宿主已停止 */ }
      });
    },
  };
  const single = (service, method) => (id, impl) => services.register(service, id, typeof impl === 'function' ? { [method]: impl } : impl);
  const workflows = { registerNode: single('workflow.node', 'run') };
  const search = { registerProvider: single('search', 'search') };
  const preview = { registerProvider: single('preview', 'render') };
  const formatting = { registerFormatter: single('formatter', 'format') };
  const audit = { list(limit) { return call('audit.list', { limit: limit || 100 }); } };

  const contextKeys = {
    set(key, value) { call('context.set', { key: String(key), value: value === undefined ? null : value }); },
    get(key) { const v = call('context.get', { key: String(key) }); return v === null ? undefined : v; },
    evaluate(expression) { return call('context.evaluate', { expression: String(expression) }); },
  };

  const plugins = {
    list() { return call('plugins.list'); },
    invoke(id, method, ...args) { return acall('plugins.invoke', { id, method, args }); },
  };

  const assets = {
    readText(path) {
      const text = call('asset.read', { path });
      if (text === null) throw new Error('插件资源不存在：' + path);
      return text;
    },
  };

  const inkcove = Object.freeze({
    version: info.hostVersion,
    plugin: Object.freeze({ id: info.id, name: info.name, version: info.version, path: info.directory, dataPath: info.dataPath }),
    Disposable,
    events, hooks, commands, ui, tools, workspace, documents, settings,
    storage, config, fetch, ai, plugins, assets, context: contextKeys,
    services, workflows, search, preview, formatting, audit,
    api: Object.freeze({ version: info.apiVersion, proposals: Object.freeze((info.proposals || []).slice()) }),
  });
  Object.defineProperty(global, 'inkcove', { value: inkcove, enumerable: false, writable: false, configurable: false });
  Object.defineProperty(global, 'mochi', { value: inkcove, enumerable: false, writable: false, configurable: false });

  // ---------------------------------------------------------------- CommonJS 模块
  function dirname(p) { const i = p.lastIndexOf('/'); return i < 0 ? '' : p.slice(0, i); }
  function normalize(p) {
    const out = [];
    for (const part of p.split('/')) {
      if (!part || part === '.') continue;
      if (part === '..') { if (!out.length) throw new Error('模块路径越出插件目录：' + p); out.pop(); } else out.push(part);
    }
    return out.join('/');
  }
  const moduleCache = new Map();
  function makeRequire(fromDir) {
    return function require(spec) {
      if (spec === 'inkcove' || spec === 'mochi') return inkcove;
      if (typeof spec !== 'string' || !(spec.startsWith('./') || spec.startsWith('../'))) {
        throw new Error("只能 require 插件包内的相对路径或 'inkcove'：" + spec + '（第三方库请先用打包工具合并为单个 CommonJS 文件）');
      }
      const base = normalize((fromDir ? fromDir + '/' : '') + spec);
      for (const candidate of [base, base + '.js', base + '.json', base + '/index.js']) {
        if (moduleCache.has(candidate)) return moduleCache.get(candidate).exports;
        const source = call('module.read', { path: candidate });
        if (source === null) continue;
        return load(candidate, source);
      }
      throw new Error('找不到模块：' + spec);
    };
  }
  function load(path, source) {
    const module = { exports: {}, id: path, filename: path };
    moduleCache.set(path, module);
    if (path.endsWith('.json')) {
      module.exports = JSON.parse(source);
      return module.exports;
    }
    if (/^\s*(import\s[^(]|export\s)/m.test(source)) {
      throw new SyntaxError(path + ' 使用了 ES 模块语法。Inkcove插件使用 CommonJS：用 module.exports / require，或用 esbuild --format=cjs 打包。');
    }
    const fn = host.compile('(function (exports, require, module, __filename, __dirname) {' + source + '\n})', info.id + '/' + path);
    fn.call(module.exports, module.exports, makeRequire(dirname(path)), module, path, dirname(path));
    return module.exports;
  }

  // ---------------------------------------------------------------- 宿主调度入口
  let mainModule = null;
  let context = null;
  let ticketSeq = 0;
  const results = new Map();
  function settle(ticket, ok, value) {
    let text;
    try {
      text = JSON.stringify(ok ? { ok: true, value: value === undefined ? null : value } : { ok: false, error: errorText(value) });
    } catch (e) {
      text = JSON.stringify({ ok: false, error: '返回值无法序列化为 JSON：' + errorText(e) });
    }
    results.set(ticket, text);
  }
  async function runEvent(name, payload) {
    const tasks = [];
    for (const [pattern, list] of listeners) {
      if (!matches(pattern, name)) continue;
      for (const fn of list.slice()) {
        tasks.push(Promise.resolve().then(() => fn(payload, name)).catch((e) => console.error('事件 ' + name + ' 处理失败：', e)));
      }
    }
    await Promise.all(tasks);
    return null;
  }
  async function guard(entry, fn, args, ctx, current) {
    try {
      return await fn(...args);
    } catch (e) {
      if (typeof entry.onError !== 'function') throw e;
      const out = await entry.onError(e, current, ctx);
      return out === undefined ? current : out;
    }
  }
  const isPayload = (v) => v !== undefined && v !== null && typeof v === 'object';
  // 宿主请求：{ phase: 'before' | 'after', payload, chain, index }。
  async function runFilter(name, request) {
    const phase = (request && request.phase) || 'before';
    let current = request ? request.payload : null;
    let cancelled = null;
    let cancelledBy = null;
    const ctx = {
      hook: name,
      phase,
      cancel(reason) { cancelled = String(reason || '已被插件取消'); },
      get cancelled() { return cancelled !== null; },
    };
    const list = (interceptors.get(name) || []).slice();
    const hasAfter = list.some((e) => typeof e.after === 'function');
    if (phase === 'after') {
      for (const entry of list.filter((e) => typeof e.after === 'function').reverse()) {
        const out = await guard(entry, entry.after, [current, ctx], ctx, current);
        if (isPayload(out)) current = out;
        if (cancelled !== null) break;
      }
      return { payload: current, cancelled };
    }
    for (const entry of list) {
      if (typeof entry.before !== 'function') continue;
      const out = await guard(entry, entry.before, [current, ctx], ctx, current);
      if (isPayload(out)) current = out;
      if (cancelled !== null) return { payload: current, cancelled, hasAfter };
    }
    const arounds = list.filter((e) => typeof e.around === 'function');
    if (arounds.length === 0) return { payload: current, cancelled, hasAfter };
    // around：最内层的 next 交给宿主执行拦截链的剩余部分。
    let continued = false;
    let next = (p) => {
      if (continued) return Promise.reject(new Error('next() 只能调用一次'));
      continued = true;
      try {
        const r = call('hooks.next', { chain: request.chain, index: request.index, payload: isPayload(p) ? p : current });
        if (r.cancelled) { cancelledBy = r.cancelled[0]; cancelled = r.cancelled[1]; }
        return Promise.resolve(r.payload);
      } catch (e) { return Promise.reject(e); }
    };
    for (const entry of arounds.slice().reverse()) {
      const inner = next;
      next = (p) => {
        const input = isPayload(p) ? p : current;
        return guard(entry, entry.around, [input, inner, ctx], ctx, input).then((out) => (isPayload(out) ? out : input));
      };
    }
    current = await next(current);
    return { payload: current, cancelled, cancelledBy, around: true, hasAfter };
  }
  const handlers = {
    activate(main) {
      mainModule = { exports: makeRequire('')('./' + main) };
      context = { subscriptions: [], plugin: inkcove.plugin, workspaceRoot: info.workspace, storagePath: info.dataPath };
      const fn = mainModule.exports && mainModule.exports.activate;
      return typeof fn === 'function' ? fn(context, inkcove) : null;
    },
    async deactivate() {
      try {
        const fn = mainModule && mainModule.exports && mainModule.exports.deactivate;
        if (typeof fn === 'function') await fn();
      } finally {
        if (context) for (const d of context.subscriptions.splice(0)) { try { d && d.dispose && d.dispose(); } catch (_) { /* 继续释放其余资源 */ } }
        timers.clear();
      }
      return null;
    },
    event: runEvent,
    filter: runFilter,
    command(id, payload) {
      const fn = commandHandlers.get(id);
      if (!fn) throw new Error('插件没有注册命令处理器：' + id);
      return fn(...((payload && payload.args) || []));
    },
    aiTool(name, payload) {
      const fn = aiTools.get(name);
      if (!fn) throw new Error('插件没有注册 AI 工具处理器：' + name);
      return fn(payload || {});
    },
    render(view) { return renderView(view); },
    async viewAction(view, payload) {
      const provider = views.get(view);
      if (!provider) throw new Error('视图未注册：' + view);
      if (typeof provider.onAction === 'function') await provider.onAction(payload.action, payload.value, payload.state || {});
      await renderView(view);
      return null;
    },
    resolve(ticket, payload) {
      const fn = prompts.get(Number(ticket));
      if (fn) { prompts.delete(Number(ticket)); fn(payload ? payload.value : null); }
      return null;
    },
    service(key, payload) {
      const impl = serviceImpls.get(key);
      if (!impl) throw new Error('插件没有登记服务实现：' + key + '（在 activate 中调用 inkcove.services.register）');
      const fn = typeof impl === 'function' ? impl : impl[payload.method];
      if (typeof fn !== 'function') throw new Error('服务实现 ' + key + ' 缺少方法 ' + payload.method);
      return fn.call(impl, payload.args);
    },
    invoke(method, payload) {
      const target = mainModule && mainModule.exports;
      const fn = target && target[method];
      if (typeof fn !== 'function') throw new Error('插件没有导出函数 ' + method);
      return fn.apply(target, (payload && payload.args) || []);
    },
  };
  Object.defineProperty(global, '__mochi', {
    enumerable: false,
    value: Object.freeze({
      dispatch(kind, name, json) {
        const ticket = ++ticketSeq;
        try {
          const out = handlers[kind](name, JSON.parse(json));
          if (out && typeof out.then === 'function') out.then((v) => settle(ticket, true, v), (e) => settle(ticket, false, e));
          else settle(ticket, true, out);
        } catch (e) {
          settle(ticket, false, e);
        }
        return ticket;
      },
      take(ticket) {
        const r = results.get(ticket);
        if (r === undefined) return '';
        results.delete(ticket);
        return r;
      },
      forget(ticket) { results.delete(ticket); },
      nextTimer() {
        let next = -1;
        const now = host.now();
        for (const t of timers.values()) {
          const wait = Math.max(0, t.due - now);
          if (next < 0 || wait < next) next = wait;
        }
        return next;
      },
      runTimers() {
        const now = host.now();
        for (const [id, t] of Array.from(timers)) {
          if (t.due > now || !timers.has(id)) continue;
          if (t.interval) t.due = now + t.interval; else timers.delete(id);
          try { t.fn(...t.args); } catch (e) { console.error('计时器回调失败：', e); }
        }
      },
    }),
  });
})(globalThis);
