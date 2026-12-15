//! 快照外链/按钮桥接脚本 DOM 行为回归：相对链接补全、协议拦截、
//! 按钮兜底 source_url、#anchor 放行与标注/划词/拖选互不干扰。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');

class Element {
  constructor(tag, doc) {
    this.nodeType = 1;
    this.tagName = String(tag).toUpperCase();
    this.ownerDocument = doc;
    this.parentNode = null;
    this.children = [];
    this.attributes = {};
    this._listeners = {};
    this.disabled = false;
  }
  setAttribute(k, v) { this.attributes[k] = String(v); }
  getAttribute(k) { return Object.prototype.hasOwnProperty.call(this.attributes, k) ? this.attributes[k] : null; }
  appendChild(c) { c.parentNode = this; this.children.push(c); return c; }
  addEventListener(type, fn, opts) {
    const cap = opts === true || !!(opts && opts.capture);
    (this._listeners[type] = this._listeners[type] || []).push({ fn, cap });
  }
  matches(sel) {
    return String(sel).split(',').some((part) => matchesSimple(this, part.trim()));
  }
  closest(sel) {
    let cur = this;
    while (cur && cur.nodeType === 1) {
      if (cur.matches(sel)) return cur;
      cur = cur.parentNode;
    }
    return null;
  }
  querySelector(sel) {
    for (const c of this.children) {
      if (c.matches(sel)) return c;
      const deep = c.querySelector(sel);
      if (deep) return deep;
    }
    return null;
  }
  querySelectorAll(sel) {
    const out = [];
    const walk = (n) => {
      for (const c of n.children || []) {
        if (c.matches(sel)) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
}

function matchesSimple(el, sel) {
  if (!sel) return false;
  const attr = /^\[([a-zA-Z0-9_-]+)(\*)?(?:="([^"]*)")?\]$/.exec(sel);
  if (attr) {
    const val = el.getAttribute(attr[1]);
    if (attr[2]) return val !== null && val.includes(attr[3] || '');
    if (attr[3] !== undefined) return val === attr[3];
    return val !== null;
  }
  const parts = sel.match(/([a-zA-Z0-9_-]+|\[[^\]]+\])/g) || [];
  for (const p of parts) {
    if (p[0] === '[') {
      if (!matchesSimple(el, p)) return false;
    } else if (el.tagName !== p.toUpperCase()) {
      return false;
    }
  }
  return parts.length > 0;
}

class Document {
  constructor() {
    this.nodeType = 9;
    this.readyState = 'loading';
    this._listeners = {};
    this.documentElement = new Element('html', this);
    this.body = new Element('body', this);
    this.documentElement.appendChild(this.body);
  }
  createElement(tag) { return new Element(tag, this); }
  addEventListener(type, fn, opts) {
    const cap = opts === true || !!(opts && opts.capture);
    (this._listeners[type] = this._listeners[type] || []).push({ fn, cap });
  }
  querySelector(sel) { return this.documentElement.querySelector(sel); }
  querySelectorAll(sel) { return this.documentElement.querySelectorAll(sel); }
}

function setup() {
  const doc = new Document();
  const posted = [];
  const selection = { isCollapsed: true, text: '', toString() { return this.text; } };
  const windowObj = {
    ipc: { postMessage(raw) { posted.push(JSON.parse(raw)); } },
    getSelection() { return selection; },
    addEventListener() {},
  };
  const sandbox = { window: windowObj, document: doc, console };
  vm.runInNewContext(scriptText, sandbox, { filename: 'snapshot_links.js' });
  const dispatch = (type, ev, capture) => {
    const list = doc._listeners[type] || [];
    for (const item of list.slice()) {
      if (item.cap === capture) item.fn(ev);
    }
  };
  const makeEvent = (target, type, props) => Object.assign({
    type,
    target,
    button: 0,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this._stopped = true; },
    composedPath() { return [target, doc]; },
  }, props || {});
  const boot = () => {
    // 模拟浏览器 DOMContentLoaded：先跑文档级监听器，再结束 loading。
    doc.readyState = 'interactive';
    const ev = makeEvent(doc, 'DOMContentLoaded');
    dispatch('DOMContentLoaded', ev, false);
    doc.readyState = 'complete';
  };
  const fire = (target, type, props) => {
    const ev = makeEvent(target, type, props);
    // 目标元素自身监听器（例如未来标注脚本）先按捕获/冒泡顺序执行。
    const self = (cap) => {
      for (const item of (target._listeners[type] || []).slice()) {
        if (item.cap === cap) item.fn(ev);
      }
    };
    self(true);
    if (!ev._stopped) dispatch(type, ev, true);
    if (!ev._stopped) dispatch(type, ev, false);
    if (!ev._stopped) self(false);
    return ev;
  };
  return { doc, window: windowObj, posted, fire, boot, selection };
}

// --- 基本链接补全与协议拦截 ---
{
  const env = setup();
  const a = env.doc.createElement('a');
  a.setAttribute('href', '/about');
  env.doc.body.appendChild(a);
  const hash = env.doc.createElement('a');
  hash.setAttribute('href', '#section');
  env.doc.body.appendChild(hash);
  const badLinks = [];
  for (const bad of ['javascript:alert(1)', 'file:///etc/passwd', 'data:text/html,x', 'mailto:a@b.com']) {
    const el = env.doc.createElement('a');
    el.setAttribute('href', bad);
    env.doc.body.appendChild(el);
    badLinks.push(el);
  }
  env.boot();
  // rewriteAnchors 已在 boot 时运行，相对路径补全为原站绝对 URL。
  assert.strictEqual(a.getAttribute('href'), 'https://example.com/about');
  assert.strictEqual(hash.getAttribute('href'), '#section');
  const ev = env.fire(a, 'click');
  assert.strictEqual(ev.defaultPrevented, true);
  assert.strictEqual(env.posted.length, 1);
  assert.deepStrictEqual(env.posted[0], {
    type: 'open-external',
    url: 'https://example.com/about',
    fallback: false,
  });

  const hev = env.fire(hash, 'click');
  assert.strictEqual(hev.defaultPrevented, false, '页内锚点必须放行默认滚动');
  assert.strictEqual(env.posted.length, 1, '锚点不得走外链');

  for (const el of badLinks) {
    const bev = env.fire(el, 'click');
    assert.strictEqual(bev.defaultPrevented, true, '危险链接必须拦下');
    assert.strictEqual(env.posted.length, 1, '危险链接不得发给宿主');
  }
}

// --- 平台按钮目标解析与 source_url 兜底 ---
{
  const env = setup();
  const btn = env.doc.createElement('button');
  btn.setAttribute('data-url', '/author/7');
  const follow = env.doc.createElement('div');
  follow.setAttribute('role', 'button');
  const like = env.doc.createElement('div');
  like.setAttribute('data-url', 'javascript:void(0)');
  const share = env.doc.createElement('a');
  share.setAttribute('href', '#comments');
  env.doc.body.appendChild(btn);
  env.doc.body.appendChild(follow);
  env.doc.body.appendChild(like);
  env.doc.body.appendChild(share);
  env.boot();

  env.fire(btn, 'click');
  assert.deepStrictEqual(env.posted[0], {
    type: 'open-external',
    url: 'https://example.com/author/7',
    fallback: false,
  });
  env.fire(follow, 'click');
  assert.deepStrictEqual(env.posted[1], {
    type: 'open-external',
    url: 'https://example.com/post',
    fallback: true,
  });
  env.fire(like, 'click');
  assert.deepStrictEqual(env.posted[2], {
    type: 'open-external',
    url: 'https://example.com/post',
    fallback: true,
  });
  // 链接 href=#comments 仍属于页内锚点，放行滚动而不跳原网页。
  const shareEv = env.fire(share, 'click');
  assert.strictEqual(shareEv.defaultPrevented, false);
  assert.strictEqual(env.posted.length, 3);

  const dataBtn = env.doc.createElement('div');
  dataBtn.setAttribute('role', 'link');
  dataBtn.setAttribute('href', '#comments');
  env.doc.body.appendChild(dataBtn);
  env.fire(dataBtn, 'click');
  assert.deepStrictEqual(env.posted[3], {
    type: 'open-external',
    url: 'https://example.com/post#comments',
    fallback: false,
  });
}

// --- 阅读标注、标注浮条、划词与拖选优先通过 ---
{
  const env = setup();
  const hl = env.doc.createElement('ff-hl');
  hl.setAttribute('data-ff-hl-id', 'h1');
  env.doc.body.appendChild(hl);
  const uiHost = env.doc.createElement('div');
  uiHost.setAttribute('data-ff-anno-ui', '1');
  env.doc.body.appendChild(uiHost);
  env.boot();
  const hlEv = env.fire(hl, 'click');
  assert.strictEqual(hlEv.defaultPrevented, false, '标注点击不得被外链脚本抢先拦截');
  assert.strictEqual(env.posted.length, 0);
  const uiEv = env.fire(uiHost, 'click');
  assert.strictEqual(uiEv.defaultPrevented, false, '标注浮条内部点击必须让行');
  assert.strictEqual(env.posted.length, 0);

  const a = env.doc.createElement('a');
  a.setAttribute('href', 'https://example.com/ref');
  env.doc.body.appendChild(a);

  // 选中文字时点击链接：不得跳转/吞掉复制上下文。
  env.selection.isCollapsed = false;
  env.selection.text = '选中的文字';
  const selEv = env.fire(a, 'click');
  assert.strictEqual(selEv.defaultPrevented, false);
  assert.strictEqual(env.posted.length, 0);
  env.selection.isCollapsed = true;
  env.selection.text = '';

  // 拖选位移超过阈值后的 click 同样放行（保护划词）。
  env.fire(a, 'mousedown', { clientX: 10, clientY: 10 });
  env.fire(env.doc.createElement('p'), 'mousemove', { clientX: 40, clientY: 10 });
  const dragEv = env.fire(a, 'click');
  assert.strictEqual(dragEv.defaultPrevented, false);
  assert.strictEqual(env.posted.length, 0);

  // 已由图片预览/其他捕获监听器 preventDefault 的事件不得二次处理。
  const prevented = env.fire(a, 'click', { defaultPrevented: true });
  assert.strictEqual(prevented.defaultPrevented, true);
  assert.strictEqual(env.posted.length, 0);

  // 正常单击仍然走系统浏览器。
  env.fire(a, 'mousedown', { clientX: 10, clientY: 10 });
  env.fire(env.doc.createElement('p'), 'mousemove', { clientX: 12, clientY: 10 });
  const okEv = env.fire(a, 'click');
  assert.strictEqual(okEv.defaultPrevented, true);
  assert.deepStrictEqual(env.posted[0], {
    type: 'open-external',
    url: 'https://example.com/ref',
    fallback: false,
  });
}

console.log('snapshot links DOM behaviour tests passed');
