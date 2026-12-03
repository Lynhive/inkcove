// 墨池互动页面运行时：在 QuickJS 中为页面脚本提供最小 DOM、Canvas 2D、事件与计时器。
// 宿主只通过 __mochi 上的入口交互；DOM 与画布变化按帧打包成 JSON 交回，绘制在宿主完成。
(function (host) {
  'use strict';
  const G = globalThis;
  const TAU = Math.PI * 2;
  let nextId = 1;
  let domDirty = true;
  let titleDirty = false;
  let liveIndex = new Map();
  let rects = {};
  let viewport = [800, 600];
  let dark = false;
  let hiddenClasses = new Set();
  const canvases = new Map();
  const warned = new Set();

  function markDirty() { domDirty = true; }
  function round2(v) { return Math.round(v * 100) / 100; }
  function report(error) {
    const text = error && error.message !== undefined
      ? (error.name || 'Error') + ': ' + error.message + (error.stack ? '\n' + error.stack : '')
      : String(error);
    host.log(2, text);
  }
  function guard(fn) { try { return fn(); } catch (e) { report(e); } }
  function warnOnce(key, text) { if (!warned.has(key)) { warned.add(key); host.log(1, text); } }
  function format(args) {
    return args.map(v => {
      if (typeof v === 'string') return v;
      if (v instanceof Error) return v.name + ': ' + v.message;
      try { const s = JSON.stringify(v); return s === undefined ? String(v) : s; } catch (e) { return String(v); }
    }).join(' ');
  }

  // ---------- 事件 ----------
  class EventTarget_ {
    addEventListener(type, fn, opts) {
      if (!fn) return;
      const map = this.__listeners || (this.__listeners = {});
      const list = map[type] || (map[type] = []);
      if (!list.some(e => e.fn === fn)) list.push({ fn, once: !!(opts && typeof opts === 'object' && opts.once) });
    }
    removeEventListener(type, fn) {
      const list = this.__listeners && this.__listeners[type];
      if (!list) return;
      const i = list.findIndex(e => e.fn === fn);
      if (i >= 0) list.splice(i, 1);
    }
    dispatchEvent(ev) { return dispatchTo(this, ev); }
  }
  class Event_ {
    constructor(type, init) {
      Object.assign(this, init || {});
      this.type = String(type);
      this.bubbles = !!(init && init.bubbles);
      this.cancelable = !!(init && init.cancelable);
      this.defaultPrevented = false;
      this.target = null;
      this.currentTarget = null;
      this.timeStamp = host.now();
      this.__stop = false;
      this.__stopNow = false;
    }
    preventDefault() { this.defaultPrevented = true; }
    stopPropagation() { this.__stop = true; }
    stopImmediatePropagation() { this.__stop = true; this.__stopNow = true; }
    composedPath() { return pathOf(this.target); }
  }
  class CustomEvent_ extends Event_ {
    constructor(type, init) { super(type, init); this.detail = init && init.detail !== undefined ? init.detail : null; }
  }
  const winTarget = new EventTarget_();
  function pathOf(target) {
    const path = [];
    for (let n = target; n; n = n.parentNode) path.push(n);
    if (path[path.length - 1] === document || target === G) path.push(G);
    return path;
  }
  function compileInline(el, type, code) {
    const cache = el.__inline || (el.__inline = {});
    if (!cache[type] || cache[type].code !== code) cache[type] = { code, fn: new Function('event', code) };
    return cache[type].fn;
  }
  function fire(target, ev) {
    ev.currentTarget = target;
    const owner = target === G ? winTarget : target;
    const list = owner.__listeners && owner.__listeners[ev.type];
    if (list) {
      for (const entry of list.slice()) {
        if (entry.once) owner.removeEventListener(ev.type, entry.fn);
        guard(() => typeof entry.fn === 'function' ? entry.fn.call(target, ev) : entry.fn.handleEvent(ev));
        if (ev.__stopNow) return;
      }
    }
    const handler = target['on' + ev.type];
    if (typeof handler === 'function') {
      guard(() => { if (handler.call(target, ev) === false) ev.preventDefault(); });
    } else if (target.nodeType === 1) {
      const code = target.getAttribute('on' + ev.type);
      if (code) guard(() => compileInline(target, ev.type, code).call(target, ev));
    }
  }
  function dispatchTo(target, ev) {
    ev.target = target;
    const path = pathOf(target);
    fire(path[0], ev);
    if (ev.bubbles) for (let i = 1; i < path.length && !ev.__stop; i++) fire(path[i], ev);
    ev.currentTarget = null;
    return !ev.defaultPrevented;
  }
  function hasListener(target, type) {
    const owner = target === G ? winTarget : target;
    if (owner.__listeners && owner.__listeners[type] && owner.__listeners[type].length) return true;
    if (typeof target['on' + type] === 'function') return true;
    return target.nodeType === 1 && target.hasAttribute('on' + type);
  }

  // ---------- 节点 ----------
  class Node_ extends EventTarget_ {
    constructor(nodeType, name, id) {
      super();
      this.nodeType = nodeType;
      this.nodeName = name;
      this.parentNode = null;
      this.childNodes = [];
      this.__id = id || nextId++;
    }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get firstChild() { return this.childNodes[0] || null; }
    get lastChild() { return this.childNodes[this.childNodes.length - 1] || null; }
    get nextSibling() { const p = this.parentNode; return p ? p.childNodes[p.childNodes.indexOf(this) + 1] || null : null; }
    get previousSibling() { const p = this.parentNode; return p ? p.childNodes[p.childNodes.indexOf(this) - 1] || null : null; }
    get ownerDocument() { return document; }
    get isConnected() { let n = this; while (n.parentNode) n = n.parentNode; return n === document; }
    hasChildNodes() { return this.childNodes.length > 0; }
    appendChild(child) { return this.insertBefore(child, null); }
    insertBefore(child, ref) {
      if (child.nodeType === 11) {
        for (const c of child.childNodes.slice()) this.insertBefore(c, ref);
        return child;
      }
      if (child.parentNode) child.parentNode.removeChild(child);
      const i = ref ? this.childNodes.indexOf(ref) : -1;
      if (i < 0) this.childNodes.push(child); else this.childNodes.splice(i, 0, child);
      child.parentNode = this;
      markDirty();
      return child;
    }
    removeChild(child) {
      const i = this.childNodes.indexOf(child);
      if (i >= 0) { this.childNodes.splice(i, 1); child.parentNode = null; markDirty(); }
      return child;
    }
    replaceChild(next, old) { this.insertBefore(next, old); return this.removeChild(old); }
    remove() { if (this.parentNode) this.parentNode.removeChild(this); }
    contains(n) { for (; n; n = n.parentNode) if (n === this) return true; return false; }
    get textContent() {
      if (this.nodeType === 3) return this.__data;
      let out = '';
      for (const c of this.childNodes) if (c.nodeType === 1 || c.nodeType === 3) out += c.textContent;
      return out;
    }
    set textContent(value) {
      const s = value == null ? '' : String(value);
      if (s && this.childNodes.length === 1 && this.childNodes[0].nodeType === 3) {
        this.childNodes[0].data = s;
        return;
      }
      if (!this.childNodes.length && !s) return;
      for (const c of this.childNodes) c.parentNode = null;
      this.childNodes = [];
      if (s) this.appendChild(new Text_(s));
      markDirty();
    }
    cloneNode(deep) {
      let copy;
      if (this.nodeType === 3) copy = new Text_(this.__data);
      else if (this.nodeType === 11) copy = new Fragment_();
      else {
        copy = new Element_(this.localName);
        for (const [k, v] of this.__attrs) copy.__attrs.set(k, v);
        copy.__value = this.__value;
        copy.__checked = this.__checked;
      }
      if (deep) for (const c of this.childNodes) copy.appendChild(c.cloneNode(true));
      return copy;
    }
  }
  class Text_ extends Node_ {
    constructor(text, id) { super(3, '#text', id); this.__data = String(text); }
    get data() { return this.__data; }
    set data(v) { v = String(v); if (v !== this.__data) { this.__data = v; markDirty(); } }
    get nodeValue() { return this.__data; }
    set nodeValue(v) { this.data = v; }
    get textContent() { return this.__data; }
    set textContent(v) { this.data = v == null ? '' : v; }
    get length() { return this.__data.length; }
  }
  class Comment_ extends Node_ { constructor(text) { super(8, '#comment'); this.data = String(text); } }
  class Fragment_ extends Node_ {
    constructor() { super(11, '#document-fragment'); }
    querySelector(s) { return query(this, s, true); }
    querySelectorAll(s) { return query(this, s, false); }
    get children() { return this.childNodes.filter(n => n.nodeType === 1); }
    append(...items) { for (const n of items) this.appendChild(toNode(n)); }
  }
  function toNode(v) { return v instanceof Node_ ? v : new Text_(v); }

  const VOID = new Set(['br', 'hr', 'img', 'input', 'meta', 'link', 'wbr', 'col', 'source']);
  const REFLECT = ['href', 'src', 'title', 'name', 'placeholder', 'alt', 'role', 'lang', 'tabIndex', 'htmlFor'];
  function escapeHtml(s, attr) {
    s = String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    return attr ? s.replace(/"/g, '&quot;') : s;
  }
  function serializeHtml(n) {
    if (n.nodeType === 3) return escapeHtml(n.__data, false);
    if (n.nodeType !== 1) return '';
    let s = '<' + n.localName;
    for (const [k, v] of n.__attrs) s += ' ' + k + '="' + escapeHtml(v, true) + '"';
    s += '>';
    if (VOID.has(n.localName)) return s;
    for (const c of n.childNodes) s += serializeHtml(c);
    return s + '</' + n.localName + '>';
  }

  function makeStyle(el) {
    const data = {};
    const api = {
      setProperty(k, v) { data[camel(k)] = String(v); if (watched(k)) markDirty(); },
      getPropertyValue(k) { return data[camel(k)] || ''; },
      removeProperty(k) { const old = data[camel(k)] || ''; delete data[camel(k)]; markDirty(); return old; },
    };
    return new Proxy(data, {
      get(t, k) {
        if (k in api) return api[k];
        if (k === 'cssText') return Object.keys(t).map(n => kebab(n) + ': ' + t[n]).join('; ');
        return t[k] === undefined ? '' : t[k];
      },
      set(t, k, v) {
        if (k === 'cssText') {
          for (const n of Object.keys(t)) delete t[n];
          parseDecls(String(v), t);
          markDirty();
          return true;
        }
        t[k] = v == null ? '' : String(v);
        if (watched(k)) markDirty();
        return true;
      },
    });
  }
  function camel(k) { return String(k).replace(/-([a-z])/g, (_, c) => c.toUpperCase()); }
  function kebab(k) { return String(k).replace(/[A-Z]/g, c => '-' + c.toLowerCase()); }
  function watched(k) { k = camel(k); return k === 'display' || k === 'visibility'; }
  function parseDecls(text, into) {
    for (const part of text.split(';')) {
      const i = part.indexOf(':');
      if (i > 0) into[camel(part.slice(0, i).trim())] = part.slice(i + 1).trim();
    }
  }

  function classListOf(el) {
    const read = () => el.className.split(/\s+/).filter(Boolean);
    const write = list => el.setAttribute('class', list.join(' '));
    return {
      add(...names) { const l = read(); for (const n of names) if (!l.includes(n)) l.push(n); write(l); },
      remove(...names) { write(read().filter(n => !names.includes(n))); },
      toggle(name, force) {
        const has = read().includes(name);
        const want = force === undefined ? !has : !!force;
        if (want && !has) this.add(name); else if (!want && has) this.remove(name);
        return want;
      },
      contains(name) { return read().includes(name); },
      replace(a, b) { const l = read(); const i = l.indexOf(a); if (i < 0) return false; l[i] = b; write(l); return true; },
      item(i) { return read()[i] || null; },
      forEach(fn) { read().forEach(fn); },
      get length() { return read().length; },
      get value() { return el.className; },
      toString() { return el.className; },
      [Symbol.iterator]() { return read()[Symbol.iterator](); },
    };
  }

  class Element_ extends Node_ {
    constructor(tag, id) {
      super(1, String(tag).toUpperCase(), id);
      this.localName = String(tag).toLowerCase();
      this.tagName = this.nodeName;
      this.__attrs = new Map();
      this.style = makeStyle(this);
    }
    get id() { return this.getAttribute('id') || ''; }
    set id(v) { this.setAttribute('id', v); }
    get className() { return this.getAttribute('class') || ''; }
    set className(v) { this.setAttribute('class', v); }
    get classList() { return classListOf(this); }
    getAttribute(n) { n = String(n).toLowerCase(); return this.__attrs.has(n) ? this.__attrs.get(n) : null; }
    setAttribute(n, v) {
      n = String(n).toLowerCase();
      this.__attrs.set(n, String(v));
      if (n === 'style') this.style.cssText = String(v);
      if (this.localName === 'canvas' && (n === 'width' || n === 'height')) resetCanvas(this);
      markDirty();
    }
    removeAttribute(n) { n = String(n).toLowerCase(); if (this.__attrs.delete(n)) markDirty(); }
    hasAttribute(n) { return this.__attrs.has(String(n).toLowerCase()); }
    toggleAttribute(n, force) {
      const want = force === undefined ? !this.hasAttribute(n) : !!force;
      if (want) this.setAttribute(n, ''); else this.removeAttribute(n);
      return want;
    }
    get attributes() { return [...this.__attrs].map(([name, value]) => ({ name, value })); }
    get dataset() {
      const el = this;
      return new Proxy({}, {
        get(_, k) { return typeof k === 'string' ? el.getAttribute('data-' + kebab(k)) ?? undefined : undefined; },
        set(_, k, v) { el.setAttribute('data-' + kebab(k), v); return true; },
        deleteProperty(_, k) { el.removeAttribute('data-' + kebab(k)); return true; },
      });
    }
    get children() { return this.childNodes.filter(n => n.nodeType === 1); }
    get childElementCount() { return this.children.length; }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { const c = this.children; return c[c.length - 1] || null; }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
    get innerHTML() { return this.childNodes.map(serializeHtml).join(''); }
    set innerHTML(html) {
      for (const c of this.childNodes) c.parentNode = null;
      this.childNodes = [];
      for (const n of parseFragment(String(html == null ? '' : html))) this.appendChild(n);
      markDirty();
    }
    get outerHTML() { return serializeHtml(this); }
    insertAdjacentHTML(where, html) {
      const nodes = parseFragment(String(html));
      const frag = new Fragment_();
      for (const n of nodes) frag.appendChild(n);
      this.insertAdjacentElement(where, frag);
    }
    insertAdjacentElement(where, node) {
      switch (String(where).toLowerCase()) {
        case 'beforebegin': if (this.parentNode) this.parentNode.insertBefore(node, this); break;
        case 'afterbegin': this.insertBefore(node, this.firstChild); break;
        case 'beforeend': this.appendChild(node); break;
        case 'afterend': if (this.parentNode) this.parentNode.insertBefore(node, this.nextSibling); break;
      }
      return node;
    }
    insertAdjacentText(where, text) { this.insertAdjacentElement(where, new Text_(text)); }
    get innerText() { return this.textContent; }
    set innerText(v) { this.textContent = v; }
    append(...items) { for (const n of items) this.appendChild(toNode(n)); }
    prepend(...items) { const first = this.firstChild; for (const n of items) this.insertBefore(toNode(n), first); }
    replaceChildren(...items) { this.textContent = ''; this.append(...items); }
    before(...items) { if (this.parentNode) for (const n of items) this.parentNode.insertBefore(toNode(n), this); }
    after(...items) { if (!this.parentNode) return; let ref = this.nextSibling; for (const n of items) this.parentNode.insertBefore(toNode(n), ref); }
    replaceWith(...items) { this.before(...items); this.remove(); }
    querySelector(s) { return query(this, s, true); }
    querySelectorAll(s) { return query(this, s, false); }
    getElementsByClassName(names) { const want = String(names).split(/\s+/).filter(Boolean); return descendants(this).filter(e => want.every(n => e.classList.contains(n))); }
    getElementsByTagName(tag) { tag = String(tag).toLowerCase(); return descendants(this).filter(e => tag === '*' || e.localName === tag); }
    matches(s) { return parseSelector(s).some(sel => matchComplex(this, sel)); }
    closest(s) { const sels = parseSelector(s); for (let n = this; n && n.nodeType === 1; n = n.parentNode) if (sels.some(sel => matchComplex(n, sel))) return n; return null; }
    getBoundingClientRect() {
      const r = rects[this.__id] || [0, 0, 0, 0];
      return { x: r[0], y: r[1], left: r[0], top: r[1], width: r[2], height: r[3], right: r[0] + r[2], bottom: r[1] + r[3] };
    }
    getClientRects() { return [this.getBoundingClientRect()]; }
    get offsetWidth() { return (rects[this.__id] || [0, 0, 0, 0])[2]; }
    get offsetHeight() { return (rects[this.__id] || [0, 0, 0, 0])[3]; }
    get offsetLeft() { return (rects[this.__id] || [0, 0, 0, 0])[0]; }
    get offsetTop() { return (rects[this.__id] || [0, 0, 0, 0])[1]; }
    get clientWidth() { return this.offsetWidth; }
    get clientHeight() { return this.offsetHeight; }
    get scrollWidth() { return this.offsetWidth; }
    get scrollHeight() { return this.offsetHeight; }
    get offsetParent() { return this.parentElement; }
    focus() {}
    blur() {}
    scrollIntoView() {}
    scrollTo() {}
    animate() { return { finished: Promise.resolve(), cancel() {}, onfinish: null }; }
    click() { if (!this.disabled) dispatchTo(this, new Event_('click', { bubbles: true, cancelable: true, button: 0 })); }
    get value() {
      if (this.localName === 'select') { const o = this.options[this.selectedIndex]; return o ? o.value : ''; }
      if (this.localName === 'option') return this.getAttribute('value') ?? this.textContent.trim();
      if (this.localName === 'textarea') return this.__value !== undefined ? this.__value : this.textContent;
      if (this.__value !== undefined) return this.__value;
      const attr = this.getAttribute('value');
      if (attr !== null) return attr;
      if (this.type === 'range') {
        const min = parseFloat(this.min || '0'), max = parseFloat(this.max || '100');
        return String(max < min ? min : min + (max - min) / 2);
      }
      if (this.type === 'checkbox' || this.type === 'radio') return 'on';
      return '';
    }
    set value(v) {
      if (this.localName === 'select') {
        const i = this.options.findIndex(o => o.value === String(v));
        this.__selected = i;
      } else this.__value = String(v);
      markDirty();
    }
    get valueAsNumber() { return parseFloat(this.value); }
    set valueAsNumber(v) { this.value = String(v); }
    get checked() { return this.__checked !== undefined ? this.__checked : this.hasAttribute('checked'); }
    set checked(v) {
      this.__checked = !!v;
      if (v && this.type === 'radio' && this.getAttribute('name')) {
        for (const other of descendants(document)) {
          if (other !== this && other.localName === 'input' && other.type === 'radio' && other.getAttribute('name') === this.getAttribute('name')) other.__checked = false;
        }
      }
      markDirty();
    }
    get disabled() { return this.hasAttribute('disabled'); }
    set disabled(v) { this.toggleAttribute('disabled', !!v); }
    get hidden() { return this.hasAttribute('hidden'); }
    set hidden(v) { this.toggleAttribute('hidden', !!v); }
    get type() { return (this.getAttribute('type') || (this.localName === 'button' ? 'submit' : 'text')).toLowerCase(); }
    set type(v) { this.setAttribute('type', v); }
    get min() { return this.getAttribute('min') || ''; }
    set min(v) { this.setAttribute('min', v); }
    get max() { return this.getAttribute('max') || ''; }
    set max(v) { this.setAttribute('max', v); }
    get step() { return this.getAttribute('step') || ''; }
    set step(v) { this.setAttribute('step', v); }
    get options() { return descendants(this).filter(e => e.localName === 'option'); }
    get selectedIndex() {
      const opts = this.options;
      if (this.__selected !== undefined && this.__selected >= 0 && this.__selected < opts.length) return this.__selected;
      const i = opts.findIndex(o => o.hasAttribute('selected'));
      return i >= 0 ? i : (opts.length ? 0 : -1);
    }
    set selectedIndex(i) { this.__selected = Number(i); markDirty(); }
    get selected() { const s = this.parentNode && this.parentNode.closest ? this.closest('select') : null; return s ? s.options[s.selectedIndex] === this : this.hasAttribute('selected'); }
    get width() { return this.localName === 'canvas' ? parseInt(this.getAttribute('width') || '300', 10) : this.offsetWidth; }
    set width(v) { this.setAttribute('width', String(Math.max(0, Math.floor(+v || 0)))); }
    get height() { return this.localName === 'canvas' ? parseInt(this.getAttribute('height') || '150', 10) : this.offsetHeight; }
    set height(v) { this.setAttribute('height', String(Math.max(0, Math.floor(+v || 0)))); }
    getContext(kind) {
      if (this.localName !== 'canvas') return null;
      if (String(kind) !== '2d') { warnOnce('ctx:' + kind, 'getContext("' + kind + '") 暂不支持，仅支持 2d'); return null; }
      let ctx = canvases.get(this.__id);
      if (!ctx) { ctx = new Context2D(this); canvases.set(this.__id, ctx); }
      return ctx;
    }
    toDataURL() { warnOnce('toDataURL', 'canvas.toDataURL 暂不支持'); return 'data:,'; }
  }
  for (const name of REFLECT) {
    const attr = name === 'htmlFor' ? 'for' : name.toLowerCase();
    Object.defineProperty(Element_.prototype, name, {
      get() { return this.getAttribute(attr) || ''; },
      set(v) { this.setAttribute(attr, v); },
    });
  }

  function descendants(root) {
    const out = [];
    const walk = n => { for (const c of n.childNodes) if (c.nodeType === 1) { out.push(c); walk(c); } };
    walk(root);
    return out;
  }

  // ---------- 选择器（标签、#id、.class、[属性]、少量伪类；后代、子、相邻组合） ----------
  const selectorCache = new Map();
  function parseSelector(text) {
    text = String(text).trim();
    if (selectorCache.has(text)) return selectorCache.get(text);
    const groups = [];
    let depth = 0, start = 0;
    for (let i = 0; i <= text.length; i++) {
      const ch = text[i];
      if (ch === '(' || ch === '[') depth++;
      else if (ch === ')' || ch === ']') depth--;
      else if ((ch === ',' && depth === 0) || i === text.length) { groups.push(text.slice(start, i).trim()); start = i + 1; }
    }
    const parsed = groups.filter(Boolean).map(parseComplex);
    selectorCache.set(text, parsed);
    return parsed;
  }
  function parseComplex(text) {
    const parts = [];
    let i = 0, comb = null;
    while (i < text.length) {
      const ch = text[i];
      if (ch === ' ' || ch === '>' || ch === '+' || ch === '~') {
        if (ch !== ' ') comb = ch; else if (!comb) comb = ' ';
        i++;
        continue;
      }
      let j = i, depth = 0;
      while (j < text.length) {
        const c = text[j];
        if (c === '(' || c === '[') depth++;
        else if (c === ')' || c === ']') depth--;
        else if (depth === 0 && (c === ' ' || c === '>' || c === '+' || c === '~')) break;
        j++;
      }
      parts.push({ comb: parts.length ? (comb || ' ') : null, compound: parseCompound(text.slice(i, j)) });
      comb = null;
      i = j;
    }
    return parts;
  }
  function parseCompound(text) {
    const c = { tag: null, id: null, classes: [], attrs: [], pseudos: [] };
    const re = /([#.]?)([\w-]+|\*)|\[([\w-]+)(?:([~^$*|]?=)\s*["']?([^"'\]]*)["']?)?\]|:([\w-]+)(?:\(([^)]*)\))?/g;
    let m;
    while ((m = re.exec(text))) {
      if (m[2] !== undefined) {
        if (m[1] === '#') c.id = m[2];
        else if (m[1] === '.') c.classes.push(m[2]);
        else if (m[2] !== '*') c.tag = m[2].toLowerCase();
      } else if (m[3] !== undefined) c.attrs.push({ name: m[3].toLowerCase(), op: m[4] || null, value: m[5] });
      else if (m[6] !== undefined) c.pseudos.push({ name: m[6], arg: m[7] });
    }
    return c;
  }
  function matchCompound(el, c) {
    if (el.nodeType !== 1) return false;
    if (c.tag && el.localName !== c.tag) return false;
    if (c.id && el.id !== c.id) return false;
    if (c.classes.length) { const cl = el.className.split(/\s+/); if (!c.classes.every(n => cl.includes(n))) return false; }
    for (const a of c.attrs) {
      const v = el.getAttribute(a.name);
      if (v === null) return false;
      if (a.op === '=' && v !== a.value) return false;
      if (a.op === '~=' && !v.split(/\s+/).includes(a.value)) return false;
      if (a.op === '^=' && !v.startsWith(a.value)) return false;
      if (a.op === '$=' && !v.endsWith(a.value)) return false;
      if (a.op === '*=' && !v.includes(a.value)) return false;
    }
    for (const p of c.pseudos) {
      const siblings = el.parentNode ? el.parentNode.children : [el];
      if (p.name === 'first-child' && siblings[0] !== el) return false;
      if (p.name === 'last-child' && siblings[siblings.length - 1] !== el) return false;
      if (p.name === 'checked' && !el.checked) return false;
      if (p.name === 'disabled' && !el.disabled) return false;
      if (p.name === 'enabled' && el.disabled) return false;
      if (p.name === 'not' && parseSelector(p.arg || '').some(sel => matchComplex(el, sel))) return false;
      if (p.name === 'nth-child') {
        const n = siblings.indexOf(el) + 1, arg = (p.arg || '').trim();
        if (arg === 'odd' ? n % 2 !== 1 : arg === 'even' ? n % 2 !== 0 : /^\d+$/.test(arg) && n !== +arg) return false;
      }
    }
    return true;
  }
  function matchComplex(el, parts, index) {
    if (index === undefined) index = parts.length - 1;
    if (!matchCompound(el, parts[index].compound)) return false;
    if (index === 0) return true;
    const comb = parts[index].comb;
    if (comb === '>') return !!el.parentElement && matchComplex(el.parentElement, parts, index - 1);
    if (comb === '+') return !!el.previousElementSibling && matchComplex(el.previousElementSibling, parts, index - 1);
    if (comb === '~') { for (let s = el.previousElementSibling; s; s = s.previousElementSibling) if (matchComplex(s, parts, index - 1)) return true; return false; }
    for (let a = el.parentElement; a; a = a.parentElement) if (matchComplex(a, parts, index - 1)) return true;
    return false;
  }
  function query(root, text, first) {
    const sels = parseSelector(text);
    const out = [];
    for (const el of descendants(root)) {
      if (sels.some(sel => matchComplex(el, sel))) { if (first) return el; out.push(el); }
    }
    return first ? null : out;
  }

  // ---------- 文档与窗口 ----------
  class Document_ extends Node_ {
    constructor() { super(9, '#document'); this.__title = ''; this.readyState = 'loading'; }
    get documentElement() { return this.__html; }
    get head() { return this.__head; }
    get body() { return this.__body; }
    get title() { return this.__title; }
    set title(v) { this.__title = String(v); titleDirty = true; }
    get activeElement() { return this.__body; }
    get visibilityState() { return 'visible'; }
    get hidden() { return false; }
    getElementById(id) { id = String(id); for (const e of descendants(this)) if (e.getAttribute('id') === id) return e; return null; }
    querySelector(s) { return query(this, s, true); }
    querySelectorAll(s) { return query(this, s, false); }
    getElementsByClassName(n) { return Element_.prototype.getElementsByClassName.call(this, n); }
    getElementsByTagName(t) { return Element_.prototype.getElementsByTagName.call(this, t); }
    getElementsByName(n) { return descendants(this).filter(e => e.getAttribute('name') === String(n)); }
    createElement(tag) { return new Element_(tag); }
    createElementNS(_, tag) { warnOnce('ns:' + tag, '<' + tag + '> 等命名空间元素（如 SVG）暂不支持'); return new Element_(tag); }
    createTextNode(text) { return new Text_(text); }
    createComment(text) { return new Comment_(text); }
    createDocumentFragment() { return new Fragment_(); }
    createEvent() { return new Event_(''); }
  }
  const document = new Document_();

  function build(json) {
    if (json.x !== undefined) return new Text_(json.x, json.i);
    const el = new Element_(json.t, json.i);
    if (json.a) for (const k of Object.keys(json.a)) el.__attrs.set(k, json.a[k]);
    if (json.a && json.a.style) el.style.cssText = json.a.style;
    if (json.c) for (const c of json.c) { const n = build(c); n.parentNode = el; el.childNodes.push(n); }
    if (json.i && json.i >= nextId) nextId = json.i + 1;
    return el;
  }
  function parseFragment(html) {
    if (!/[<&]/.test(html)) return html ? [new Text_(html)] : [];
    return JSON.parse(host.parseHtml(html)).map(build);
  }

  function isHidden(el) {
    if (el.hasAttribute('hidden')) return true;
    const d = el.style.display, v = el.style.visibility;
    if (d === 'none' || v === 'hidden') return true;
    if (hiddenClasses.size && d === '') { for (const n of el.className.split(/\s+/)) if (hiddenClasses.has(n)) return true; }
    return false;
  }
  const SENT = ['id', 'class', 'type', 'min', 'max', 'step', 'disabled', 'width', 'height', 'for', 'start', 'colspan', 'title'];
  function serialize(n) {
    if (n.nodeType === 3) return { i: n.__id, x: n.__data };
    if (n.nodeType !== 1) return null;
    liveIndex.set(n.__id, n);
    const out = { i: n.__id, t: n.localName };
    const a = {};
    for (const k of SENT) { const v = n.__attrs.get(k); if (v !== undefined) a[k] = v; }
    if (n.localName === 'input' || n.localName === 'select' || n.localName === 'textarea') {
      a.value = n.value;
      if (n.checked) a.checked = '';
    }
    if (n.localName === 'select') {
      a.label = (n.options[n.selectedIndex] || { textContent: '' }).textContent.trim();
      a.count = String(n.options.length);
      a.index = String(n.selectedIndex);
    }
    if (Object.keys(a).length) out.a = a;
    if (isHidden(n)) { out.h = 1; return out; }
    if (n.childNodes.length && n.localName !== 'select') {
      out.c = [];
      for (const c of n.childNodes) { const s = serialize(c); if (s) out.c.push(s); }
    }
    return out;
  }

  // ---------- 计时器 ----------
  let timerSeq = 0;
  const timers = new Map();
  let rafSeq = 0;
  let rafs = new Map();
  const RAF_INTERVAL = 16;
  let rafDue = null;
  function requestFrame(fn) {
    const id = ++rafSeq;
    if (!rafs.size && rafDue === null) rafDue = host.now() + RAF_INTERVAL;
    rafs.set(id, fn);
    return id;
  }
  function addTimer(fn, ms, args, repeat) {
    if (typeof fn !== 'function') { const code = String(fn); fn = () => (0, eval)(code); }
    ms = Math.max(0, +ms || 0);
    if (repeat) ms = Math.max(ms, 10);
    const id = ++timerSeq;
    timers.set(id, { fn, args, due: host.now() + ms, ms, repeat });
    return id;
  }

  // ---------- Canvas 2D：路径在 JS 中展平并变换到画布像素，宿主只收多边形与文字 ----------
  function defaultState() {
    return {
      fillStyle: '#000000', strokeStyle: '#000000', lineWidth: 1, lineCap: 'butt', lineJoin: 'miter', miterLimit: 10,
      font: '10px sans-serif', textAlign: 'start', textBaseline: 'alphabetic', direction: 'ltr', globalAlpha: 1,
      globalCompositeOperation: 'source-over', shadowBlur: 0, shadowColor: 'rgba(0, 0, 0, 0)', shadowOffsetX: 0,
      shadowOffsetY: 0, lineDashOffset: 0, imageSmoothingEnabled: true, filter: 'none', letterSpacing: '0px',
      dash: [], m: [1, 0, 0, 1, 0, 0],
    };
  }
  const MAX_PENDING = 20000;
  function resetCanvas(el) {
    const ctx = canvases.get(el.__id);
    if (ctx) { ctx.__s = defaultState(); ctx.__stack = []; ctx.__ops = []; ctx.__reset = true; ctx.beginPath(); }
  }
  function parseFont(font) {
    const s = String(font);
    let size = 10;
    const m = /(\d*\.?\d+)\s*(px|pt|em|rem|%)/.exec(s);
    if (m) {
      const v = parseFloat(m[1]);
      size = m[2] === 'px' ? v : m[2] === 'pt' ? v * 4 / 3 : m[2] === '%' ? v * 0.16 : v * 16;
    }
    const w = /\b([1-9]00)\b/.exec(s);
    const bold = /\bbold(er)?\b/.test(s) || (w && +w[1] >= 600);
    return { size, bold: !!bold, mono: /mono|courier|consolas/i.test(s) };
  }
  function styleColor(style) {
    if (style && typeof style === 'object') {
      if (style.__stops && style.__stops.length) {
        const stops = style.__stops.slice().sort((a, b) => a[0] - b[0]);
        return stops[Math.floor((stops.length - 1) / 2)][1];
      }
      return '#000000';
    }
    return String(style);
  }

  class Context2D {
    constructor(canvas) {
      this.canvas = canvas;
      this.__s = defaultState();
      this.__stack = [];
      this.__ops = [];
      this.__reset = true;
      this.beginPath();
    }
    __push(op) {
      if (this.__ops.length >= MAX_PENDING) this.__ops.splice(0, this.__ops.length - MAX_PENDING + 1);
      this.__ops.push(op);
    }
    // 坐标保留两位小数：足够亚像素精度，同时让每帧交给宿主的 JSON 小几倍。
    __pt(x, y) { const m = this.__s.m; return [round2(m[0] * x + m[2] * y + m[4]), round2(m[1] * x + m[3] * y + m[5])]; }
    __add(x, y) {
      const m = this.__s.m, pts = this.__sub.pts;
      pts.push(round2(m[0] * x + m[2] * y + m[4]), round2(m[1] * x + m[3] * y + m[5]));
      this.__last = [x, y];
    }
    __scale() { const m = this.__s.m; return Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2])) || 0; }
    __shadow() {
      const s = this.__s;
      if (!(s.shadowBlur > 0 || s.shadowOffsetX || s.shadowOffsetY)) return 0;
      if (/^(transparent|rgba\([^)]*,\s*0(\.0*)?\s*\))$/i.test(String(s.shadowColor).trim())) return 0;
      return [s.shadowBlur, String(s.shadowColor), s.shadowOffsetX, s.shadowOffsetY];
    }
    save() { const s = this.__s; this.__stack.push(Object.assign({}, s, { m: s.m.slice(), dash: s.dash.slice() })); }
    restore() { if (this.__stack.length) this.__s = this.__stack.pop(); }
    reset() { this.__s = defaultState(); this.__stack = []; this.__ops = []; this.__reset = true; this.beginPath(); }
    // 变换
    setTransform(a, b, c, d, e, f) {
      if (a && typeof a === 'object') this.__s.m = [a.a ?? a.m11, a.b ?? a.m12, a.c ?? a.m21, a.d ?? a.m22, a.e ?? a.m41, a.f ?? a.m42].map(Number);
      else if (a === undefined) this.__s.m = [1, 0, 0, 1, 0, 0];
      else this.__s.m = [a, b, c, d, e, f].map(Number);
    }
    resetTransform() { this.__s.m = [1, 0, 0, 1, 0, 0]; }
    getTransform() { const m = this.__s.m; return { a: m[0], b: m[1], c: m[2], d: m[3], e: m[4], f: m[5], is2D: true }; }
    transform(a, b, c, d, e, f) {
      const m = this.__s.m;
      this.__s.m = [m[0] * a + m[2] * b, m[1] * a + m[3] * b, m[0] * c + m[2] * d, m[1] * c + m[3] * d, m[0] * e + m[2] * f + m[4], m[1] * e + m[3] * f + m[5]];
    }
    translate(x, y) { this.transform(1, 0, 0, 1, +x, +y); }
    scale(x, y) { this.transform(+x, 0, 0, y === undefined ? +x : +y, 0, 0); }
    rotate(a) { const c = Math.cos(a), s = Math.sin(a); this.transform(c, s, -s, c, 0, 0); }
    // 路径
    beginPath() { this.__path = []; this.__sub = null; this.__last = null; }
    moveTo(x, y) {
      x = +x; y = +y;
      if (!isFinite(x) || !isFinite(y)) return;
      this.__sub = { pts: this.__pt(x, y), closed: false, firstUser: [x, y] };
      this.__path.push(this.__sub);
      this.__last = [x, y];
    }
    lineTo(x, y) {
      x = +x; y = +y;
      if (!isFinite(x) || !isFinite(y)) return;
      if (!this.__sub) return this.moveTo(x, y);
      this.__add(x, y);
    }
    closePath() {
      if (!this.__sub) return;
      const sub = this.__sub;
      sub.closed = true;
      // 闭合后的下一段从本段起点开始，与浏览器一致。
      this.__sub = { pts: [sub.pts[0], sub.pts[1]], closed: false, firstUser: sub.firstUser };
      this.__path.push(this.__sub);
      this.__last = sub.firstUser.slice();
    }
    __segments(len) { return Math.max(4, Math.min(256, Math.ceil(len * Math.max(this.__scale(), 0.01) / 3))); }
    __curve(points) {
      for (let i = 0; i < points.length; i += 2) this.lineTo(points[i], points[i + 1]);
    }
    rect(x, y, w, h) {
      this.moveTo(x, y); this.lineTo(+x + +w, y); this.lineTo(+x + +w, +y + +h); this.lineTo(x, +y + +h);
      this.closePath();
    }
    roundRect(x, y, w, h, radii) {
      x = +x; y = +y; w = +w; h = +h;
      let r = Array.isArray(radii) ? radii : [radii === undefined ? 0 : radii];
      r = r.map(v => typeof v === 'object' ? +(v.x || 0) : +v || 0);
      const [tl, tr, br, bl] = r.length === 1 ? [r[0], r[0], r[0], r[0]] : r.length === 2 ? [r[0], r[1], r[0], r[1]] : r.length === 3 ? [r[0], r[1], r[2], r[1]] : r;
      const lim = v => Math.max(0, Math.min(v, Math.abs(w) / 2, Math.abs(h) / 2));
      const a = lim(tl), b = lim(tr), c = lim(br), d = lim(bl);
      this.moveTo(x + a, y);
      this.lineTo(x + w - b, y); if (b) this.arc(x + w - b, y + b, b, -Math.PI / 2, 0);
      this.lineTo(x + w, y + h - c); if (c) this.arc(x + w - c, y + h - c, c, 0, Math.PI / 2);
      this.lineTo(x + d, y + h); if (d) this.arc(x + d, y + h - d, d, Math.PI / 2, Math.PI);
      this.lineTo(x, y + a); if (a) this.arc(x + a, y + a, a, Math.PI, Math.PI * 1.5);
      this.closePath();
    }
    arc(x, y, r, a0, a1, ccw) { this.ellipse(x, y, r, r, 0, a0, a1, ccw); }
    ellipse(x, y, rx, ry, rot, a0, a1, ccw) {
      x = +x; y = +y; rx = +rx; ry = +ry; rot = +rot || 0; a0 = +a0; a1 = +a1;
      if (![x, y, rx, ry, a0, a1].every(isFinite) || rx < 0 || ry < 0) return;
      let sweep = a1 - a0;
      if (!ccw) { if (sweep >= TAU) sweep = TAU; else { sweep %= TAU; if (sweep < 0) sweep += TAU; } }
      else { if (-sweep >= TAU) sweep = -TAU; else { sweep %= TAU; if (sweep > 0) sweep -= TAU; } }
      const n = this.__segments(Math.abs(sweep) * Math.max(rx, ry));
      const cr = Math.cos(rot), sr = Math.sin(rot);
      let ex = rx * Math.cos(a0), ey = ry * Math.sin(a0);
      if (this.__sub) this.lineTo(x + ex * cr - ey * sr, y + ex * sr + ey * cr);
      else this.moveTo(x + ex * cr - ey * sr, y + ex * sr + ey * cr);
      for (let i = 1; i <= n; i++) {
        const t = a0 + sweep * i / n;
        ex = rx * Math.cos(t); ey = ry * Math.sin(t);
        this.__add(x + ex * cr - ey * sr, y + ex * sr + ey * cr);
      }
    }
    arcTo(x1, y1, x2, y2, r) {
      x1 = +x1; y1 = +y1; x2 = +x2; y2 = +y2; r = +r;
      if (!this.__last) { this.moveTo(x1, y1); return; }
      const [x0, y0] = this.__last;
      const v1 = [x0 - x1, y0 - y1], v2 = [x2 - x1, y2 - y1];
      const l1 = Math.hypot(v1[0], v1[1]), l2 = Math.hypot(v2[0], v2[1]);
      const cross = v1[0] * v2[1] - v1[1] * v2[0];
      if (!r || !l1 || !l2 || Math.abs(cross) < 1e-9) { this.lineTo(x1, y1); return; }
      const angle = Math.acos(Math.max(-1, Math.min(1, (v1[0] * v2[0] + v1[1] * v2[1]) / (l1 * l2))));
      const t = r / Math.tan(angle / 2);
      const p1 = [x1 + v1[0] / l1 * t, y1 + v1[1] / l1 * t], p2 = [x1 + v2[0] / l2 * t, y1 + v2[1] / l2 * t];
      const d = r / Math.sin(angle / 2);
      const bis = [v1[0] / l1 + v2[0] / l2, v1[1] / l1 + v2[1] / l2];
      const bl = Math.hypot(bis[0], bis[1]);
      const c = [x1 + bis[0] / bl * d, y1 + bis[1] / bl * d];
      const s = Math.atan2(p1[1] - c[1], p1[0] - c[0]), e = Math.atan2(p2[1] - c[1], p2[0] - c[0]);
      this.lineTo(p1[0], p1[1]);
      this.arc(c[0], c[1], r, s, e, cross > 0);
    }
    quadraticCurveTo(cx, cy, x, y) {
      if (!this.__last) this.moveTo(cx, cy);
      const [x0, y0] = this.__last;
      const n = this.__segments(Math.hypot(cx - x0, cy - y0) + Math.hypot(x - cx, y - cy)) / 2 | 0 || 4;
      const pts = [];
      for (let i = 1; i <= n; i++) { const t = i / n, u = 1 - t; pts.push(u * u * x0 + 2 * u * t * cx + t * t * x, u * u * y0 + 2 * u * t * cy + t * t * y); }
      this.__curve(pts);
    }
    bezierCurveTo(c1x, c1y, c2x, c2y, x, y) {
      if (!this.__last) this.moveTo(c1x, c1y);
      const [x0, y0] = this.__last;
      const n = this.__segments(Math.hypot(c1x - x0, c1y - y0) + Math.hypot(c2x - c1x, c2y - c1y) + Math.hypot(x - c2x, y - c2y)) / 2 | 0 || 4;
      const pts = [];
      for (let i = 1; i <= n; i++) {
        const t = i / n, u = 1 - t;
        pts.push(u * u * u * x0 + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * x, u * u * u * y0 + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * y);
      }
      this.__curve(pts);
    }
    // 绘制
    __subpaths(minPoints, closeLoops) {
      const out = [];
      for (const sp of this.__path) {
        if (sp.pts.length < minPoints * 2) continue;
        const pts = sp.pts.slice();
        if (closeLoops && sp.closed) pts.push(pts[0], pts[1]);
        out.push(pts);
      }
      return out;
    }
    fill(a, b) {
      const rule = (typeof a === 'string' ? a : b) === 'evenodd' ? 1 : 0;
      if (a && typeof a === 'object') { warnOnce('path2d', 'Path2D 暂不支持'); return; }
      const paths = this.__subpaths(3, false);
      if (!paths.length) return;
      const g = this.__grad(this.__s.fillStyle);
      this.__push(g ? ['f', styleColor(this.__s.fillStyle), this.__s.globalAlpha, rule, paths, this.__shadow(), g] : ['f', styleColor(this.__s.fillStyle), this.__s.globalAlpha, rule, paths, this.__shadow()]);
    }
    stroke(a) {
      if (a && typeof a === 'object') { warnOnce('path2d', 'Path2D 暂不支持'); return; }
      const paths = this.__subpaths(2, true);
      if (!paths.length) return;
      const s = this.__s, k = this.__scale(), g = this.__grad(s.strokeStyle);
      this.__push(g ? ['s', styleColor(s.strokeStyle), s.globalAlpha, s.lineWidth * k, paths, s.lineCap, s.lineJoin, s.dash.map(v => v * k), this.__shadow(), g] : ['s', styleColor(s.strokeStyle), s.globalAlpha, s.lineWidth * k, paths, s.lineCap, s.lineJoin, s.dash.map(v => v * k), this.__shadow()]);
    }
    fillRect(x, y, w, h) {
      const saved = [this.__path, this.__sub, this.__last];
      this.beginPath(); this.rect(x, y, w, h); this.fill();
      [this.__path, this.__sub, this.__last] = saved;
    }
    strokeRect(x, y, w, h) {
      const saved = [this.__path, this.__sub, this.__last];
      this.beginPath(); this.rect(x, y, w, h); this.stroke();
      [this.__path, this.__sub, this.__last] = saved;
    }
    clearRect(x, y, w, h) {
      const p = [this.__pt(x, y), this.__pt(+x + +w, y), this.__pt(+x + +w, +y + +h), this.__pt(x, +y + +h)];
      const xs = p.map(q => q[0]), ys = p.map(q => q[1]);
      const l = Math.min(...xs), t = Math.min(...ys), r = Math.max(...xs), b = Math.max(...ys);
      if (l <= 0 && t <= 0 && r >= this.canvas.width && b >= this.canvas.height) { this.__ops = []; this.__reset = true; return; }
      this.__push(['c', l, t, r - l, b - t]);
    }
    __text(text, x, y, maxWidth, style) {
      const s = this.__s, f = parseFont(s.font), k = this.__scale(), p = this.__pt(+x, +y);
      const align = { start: 0, left: 0, center: 1, end: 2, right: 2 }[s.textAlign] || 0;
      const base = { alphabetic: 0, top: 1, hanging: 1, middle: 2, bottom: 3, ideographic: 3 }[s.textBaseline] || 0;
      this.__push(['t', String(text), p[0], p[1], f.size * k, styleColor(style), s.globalAlpha, align, base, f.bold ? 1 : 0, maxWidth ? maxWidth * k : 0, this.__shadow(), f.mono ? 1 : 0]);
    }
    fillText(text, x, y, maxWidth) { this.__text(text, x, y, maxWidth, this.__s.fillStyle); }
    strokeText(text, x, y, maxWidth) { this.__text(text, x, y, maxWidth, this.__s.strokeStyle); }
    measureText(text) {
      const f = parseFont(this.__s.font);
      const width = host.measure(String(text), f.size, f.bold);
      return {
        width, actualBoundingBoxLeft: 0, actualBoundingBoxRight: width,
        actualBoundingBoxAscent: f.size * 0.8, actualBoundingBoxDescent: f.size * 0.2,
        fontBoundingBoxAscent: f.size * 0.9, fontBoundingBoxDescent: f.size * 0.25,
      };
    }
    setLineDash(list) { if (Array.isArray(list) && list.every(v => isFinite(v) && v >= 0)) this.__s.dash = list.length % 2 ? list.concat(list) : list.slice(); }
    getLineDash() { return this.__s.dash.slice(); }
    __grad(style) {
      if (!style || typeof style !== 'object' || !style.__linear || !style.__stops || style.__stops.length < 2) return 0;
      const [x0, y0, x1, y1] = style.__linear;
      const p0 = this.__pt(x0, y0), p1 = this.__pt(x1, y1);
      return [p0[0], p0[1], p1[0], p1[1], style.__stops];
    }
    createLinearGradient(x0, y0, x1, y1) { return { __linear: [+x0 || 0, +y0 || 0, +x1 || 0, +y1 || 0], __stops: [], addColorStop(o, c) { this.__stops.push([+o, String(c)]); } }; }
    createRadialGradient(x0, y0, r0, x1, y1, r1) { return this.createLinearGradient((+x1 || 0) - (+r1 || 0), +y1 || 0, (+x1 || 0) + (+r1 || 0), +y1 || 0); }
    createConicGradient(_a, x, y) { return this.createLinearGradient((+x || 0) - 50, +y || 0, (+x || 0) + 50, +y || 0); }
    createPattern() { warnOnce('pattern', 'createPattern 暂不支持'); return null; }
    drawImage() { warnOnce('drawImage', 'drawImage 暂不支持'); }
    getImageData(x, y, w, h) { warnOnce('imageData', 'getImageData/putImageData 暂不支持'); return { width: w, height: h, data: new Uint8ClampedArray(Math.max(0, w * h * 4)) }; }
    createImageData(w, h) { return { width: w, height: h, data: new Uint8ClampedArray(Math.max(0, w * h * 4)) }; }
    putImageData() { warnOnce('imageData', 'getImageData/putImageData 暂不支持'); }
    clip() { warnOnce('clip', 'clip() 暂不支持，绘制不会被裁剪'); }
    isPointInPath(x, y, rule) {
      if (typeof x === 'object') { warnOnce('path2d', 'Path2D 暂不支持'); return false; }
      const p = [+x, +y];
      let wind = 0, inside = false;
      for (const pts of this.__subpaths(3, false)) {
        for (let i = 0, j = pts.length - 2; i < pts.length; j = i, i += 2) {
          const xi = pts[i], yi = pts[i + 1], xj = pts[j], yj = pts[j + 1];
          if ((yi > p[1]) !== (yj > p[1]) && p[0] < (xj - xi) * (p[1] - yi) / (yj - yi) + xi) { inside = !inside; wind += yj > yi ? 1 : -1; }
        }
      }
      return rule === 'evenodd' ? inside : wind !== 0;
    }
    isPointInStroke() { return false; }
  }
  for (const key of Object.keys(defaultState())) {
    if (key === 'm' || key === 'dash') continue;
    Object.defineProperty(Context2D.prototype, key, {
      get() { return this.__s[key]; },
      set(v) {
        if ((key === 'lineWidth' || key === 'miterLimit') && !(+v > 0)) return;
        if (key === 'globalAlpha' && !(+v >= 0 && +v <= 1)) return;
        if (key === 'shadowBlur' && !(+v >= 0)) return;
        this.__s[key] = typeof this.__s[key] === 'number' ? +v : v;
      },
    });
  }

  // ---------- 全局对象 ----------
  function storage() {
    const data = new Map();
    return {
      getItem: k => data.has(String(k)) ? data.get(String(k)) : null,
      setItem: (k, v) => { data.set(String(k), String(v)); },
      removeItem: k => { data.delete(String(k)); },
      clear: () => data.clear(),
      key: i => [...data.keys()][i] ?? null,
      get length() { return data.size; },
    };
  }
  const globals = {
    window: G, self: G, globalThis: G, document,
    Node: Node_, Element: Element_, HTMLElement: Element_, HTMLCanvasElement: Element_, HTMLInputElement: Element_,
    HTMLButtonElement: Element_, Text: Text_, DocumentFragment: Fragment_, EventTarget: EventTarget_,
    Event: Event_, CustomEvent: CustomEvent_, MouseEvent: Event_, PointerEvent: Event_, KeyboardEvent: Event_,
    UIEvent: Event_, InputEvent: Event_, FocusEvent: Event_, CanvasRenderingContext2D: Context2D,
    console: {
      log: (...a) => host.log(0, format(a)), info: (...a) => host.log(0, format(a)), debug: (...a) => host.log(0, format(a)),
      warn: (...a) => host.log(1, format(a)), error: (...a) => host.log(2, format(a)), table: (...a) => host.log(0, format(a)),
      assert: (ok, ...a) => { if (!ok) host.log(2, 'Assertion failed: ' + format(a)); }, group() {}, groupEnd() {}, time() {}, timeEnd() {}, clear() {},
    },
    setTimeout: (fn, ms, ...args) => addTimer(fn, ms, args, false),
    setInterval: (fn, ms, ...args) => addTimer(fn, ms, args, true),
    clearTimeout: id => { timers.delete(id); },
    clearInterval: id => { timers.delete(id); },
    requestAnimationFrame: requestFrame,
    cancelAnimationFrame: id => { rafs.delete(id); if (!rafs.size) rafDue = null; },
    queueMicrotask: fn => { Promise.resolve().then(fn); },
    performance: { now: () => host.now(), mark() {}, measure() {} },
    localStorage: storage(), sessionStorage: storage(),
    navigator: { userAgent: 'Inkcove Interactive', language: 'zh-CN', languages: ['zh-CN'], onLine: false, hardwareConcurrency: 1 },
    location: { href: 'about:blank', protocol: 'about:', host: '', hostname: '', pathname: '', search: '', hash: '', reload() {} },
    history: { pushState() {}, replaceState() {}, back() {} },
    screen: { get width() { return viewport[0]; }, get height() { return viewport[1]; } },
    devicePixelRatio: 1,
    alert: msg => host.log(1, String(msg)),
    confirm: () => false,
    prompt: () => null,
    getComputedStyle: el => (el && el.style) || makeStyle(null),
    matchMedia: q => ({
      matches: /prefers-color-scheme:\s*dark/.test(q) ? dark : /prefers-color-scheme:\s*light/.test(q) ? !dark : false,
      media: String(q), onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {},
    }),
    structuredClone: v => JSON.parse(JSON.stringify(v)),
    addEventListener: (t, f, o) => winTarget.addEventListener(t, f, o),
    removeEventListener: (t, f) => winTarget.removeEventListener(t, f),
    dispatchEvent: ev => dispatchTo(G, ev),
    scrollTo() {}, scrollBy() {}, focus() {}, blur() {},
  };
  for (const k of Object.keys(globals)) {
    const desc = Object.getOwnPropertyDescriptor(globals, k);
    Object.defineProperty(G, k, Object.assign(desc, { configurable: true }));
  }
  Object.defineProperty(G, 'innerWidth', { get: () => viewport[0], configurable: true });
  Object.defineProperty(G, 'innerHeight', { get: () => viewport[1], configurable: true });
  Object.defineProperty(G, 'scrollX', { get: () => 0, configurable: true });
  Object.defineProperty(G, 'scrollY', { get: () => 0, configurable: true });

  // ---------- 宿主入口 ----------
  const api = {
    boot(json) {
      const init = JSON.parse(json);
      dark = !!init.dark;
      viewport = init.viewport || viewport;
      hiddenClasses = new Set(init.hiddenClasses || []);
      rects = init.rects || {};
      document.__title = init.title || '';
      const html = new Element_('html'), head = new Element_('head');
      const body = build(init.body);
      html.appendChild(head); html.appendChild(body);
      html.parentNode = document;
      document.childNodes = [html];
      document.__html = html; document.__head = head; document.__body = body;
      domDirty = true;
    },
    loaded() {
      document.readyState = 'interactive';
      dispatchTo(document, new Event_('DOMContentLoaded', { bubbles: true }));
      document.readyState = 'complete';
      fire(G, new Event_('load'));
    },
    tick() {
      const now = host.now();
      const due = [...timers].filter(([, t]) => t.due <= now).sort((a, b) => a[1].due - b[1].due);
      for (const [id, t] of due) {
        if (!timers.has(id)) continue;
        if (t.repeat) t.due = now + t.ms; else timers.delete(id);
        guard(() => t.fn.apply(G, t.args));
      }
      if (rafs.size && rafDue !== null && now >= rafDue) {
        const list = [...rafs.values()];
        rafs = new Map();
        rafDue = now + RAF_INTERVAL;
        for (const fn of list) guard(() => fn(now));
        if (!rafs.size) rafDue = null;
      }
    },
    nextDelay() {
      const now = host.now();
      let next = Infinity;
      for (const t of timers.values()) next = Math.min(next, t.due - now);
      if (rafs.size && rafDue !== null) next = Math.min(next, rafDue - now);
      return next === Infinity ? -1 : Math.max(0, next);
    },
    event(json) {
      const e = JSON.parse(json);
      const target = e.id ? liveIndex.get(e.id) : document.body;
      if (!target) return false;
      if (e.value !== undefined) target.value = e.value;
      if (e.checked !== undefined) target.checked = e.checked;
      if (e.select !== undefined) target.selectedIndex = e.select;
      const init = { bubbles: true, cancelable: true };
      for (const k of ['key', 'code', 'shiftKey', 'ctrlKey', 'altKey', 'metaKey', 'repeat', 'button', 'buttons', 'deltaY']) if (e[k] !== undefined) init[k] = e[k];
      if (e.x !== undefined) {
        Object.assign(init, { offsetX: e.x, offsetY: e.y, clientX: e.cx, clientY: e.cy, pageX: e.cx, pageY: e.cy, screenX: e.cx, screenY: e.cy, layerX: e.x, layerY: e.y, movementX: e.mx || 0, movementY: e.my || 0, pointerId: 1, pointerType: 'mouse', isPrimary: true });
      }
      if (e.type === 'keydown' || e.type === 'keyup') {
        const listening = [target, document, G].some(t => hasListener(t, e.type));
        dispatchTo(target, new Event_(e.type, init));
        return listening;
      }
      dispatchTo(target, new Event_(e.type, init));
      return true;
    },
    resize(json) {
      const v = JSON.parse(json);
      rects = v.rects || {};
      viewport = v.viewport;
      if (v.notify) fire(G, new Event_('resize'));
    },
    frame() {
      const out = {};
      if (domDirty) {
        liveIndex = new Map();
        out.dom = serialize(document.body);
        domDirty = false;
      }
      const list = [];
      for (const [id, ctx] of canvases) {
        if (!liveIndex.has(id)) continue;
        if (ctx.__reset || ctx.__ops.length) {
          list.push([id, ctx.__reset ? 1 : 0, ctx.__ops, [ctx.canvas.width, ctx.canvas.height]]);
          ctx.__ops = [];
          ctx.__reset = false;
        }
      }
      if (list.length) out.canvas = list;
      if (titleDirty) { out.title = document.__title; titleDirty = false; }
      return out.dom || out.canvas || out.title !== undefined ? JSON.stringify(out) : '';
    },
  };
  Object.defineProperty(G, '__mochi', { value: Object.freeze(api), enumerable: false, configurable: false, writable: false });
})(globalThis.__mochi_host);
delete globalThis.__mochi_host;
