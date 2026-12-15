//! 最小 DOM 桩 + Node 行为回归：直接运行注入脚本，验证同段落多条标注、
//! 新建/改样式/写批注/复制/删除、空白关闭与 composedPath 内部点击保护。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');

function makeStyle() {
  return {
    setProperty(k, v) { this[k] = String(v); },
    removeProperty(k) { delete this[k]; },
  };
}

class TextNode {
  constructor(value, doc) {
    this.nodeType = 3;
    this.nodeValue = String(value);
    this.ownerDocument = doc;
    this.parentNode = null;
  }
  get parentElement() {
    return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null;
  }
  get textContent() { return this.nodeValue; }
  set textContent(v) { this.nodeValue = String(v); }
  splitText(offset) {
    const rest = this.nodeValue.slice(offset);
    this.nodeValue = this.nodeValue.slice(0, offset);
    const next = new TextNode(rest, this.ownerDocument);
    const parent = this.parentNode;
    if (parent) {
      const ix = parent.childNodes.indexOf(this);
      next.parentNode = parent;
      parent.childNodes.splice(ix + 1, 0, next);
    }
    return next;
  }
}

class Element {
  constructor(tag, doc) {
    this.nodeType = 1;
    this.tagName = String(tag).toUpperCase();
    this.ownerDocument = doc;
    this.childNodes = [];
    this.parentNode = null;
    this.attributes = {};
    this.style = makeStyle();
    this.className = '';
    this.value = '';
    this.title = '';
    this.placeholder = '';
    this._listeners = {};
  }
  get parentElement() {
    return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null;
  }
  get firstChild() { return this.childNodes[0] || null; }
  get textContent() { return this.childNodes.map((c) => c.textContent).join(''); }
  set textContent(v) {
    this.childNodes = [];
    if (String(v).length) {
      const t = new TextNode(String(v), this.ownerDocument);
      t.parentNode = this;
      this.childNodes.push(t);
    }
  }
  setAttribute(k, v) {
    this.attributes[k] = String(v);
    if (k === 'class') this.className = String(v);
  }
  getAttribute(k) {
    return Object.prototype.hasOwnProperty.call(this.attributes, k) ? this.attributes[k] : null;
  }
  appendChild(n) {
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    this.childNodes.push(n);
    return n;
  }
  insertBefore(n, ref) {
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    if (!ref) { this.childNodes.push(n); return n; }
    const ix = this.childNodes.indexOf(ref);
    if (ix < 0) this.childNodes.push(n); else this.childNodes.splice(ix, 0, n);
    return n;
  }
  removeChild(n) {
    const ix = this.childNodes.indexOf(n);
    if (ix >= 0) this.childNodes.splice(ix, 1);
    n.parentNode = null;
    return n;
  }
  remove() { if (this.parentNode) this.parentNode.removeChild(this); }
  contains(n) {
    let cur = n;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parentNode;
    }
    return false;
  }
  closest(sel) {
    let cur = this;
    while (cur && cur.nodeType === 1) {
      if (matchesSimple(cur, sel)) return cur;
      cur = cur.parentNode;
    }
    return null;
  }
  addEventListener(type, fn, opts) {
    const cap = opts === true || !!(opts && opts.capture);
    (this._listeners[type] = this._listeners[type] || []).push({ fn, cap });
  }
  querySelectorAll(sel) { return collect(this, sel); }
  getBoundingClientRect() {
    return { left: 20, top: 30, right: 120, bottom: 50, width: 100, height: 20 };
  }
  focus() { this.focused = true; }
  scrollIntoView() {}
  animate() {}
  attachShadow() {
    const root = new ShadowRoot(this);
    this.__shadowRoot = root;
    return root;
  }
}

class ShadowRoot {
  constructor(host) {
    this.host = host;
    this.childNodes = [];
    this._listeners = {};
  }
  appendChild(n) {
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    this.childNodes.push(n);
    return n;
  }
  removeChild(n) {
    const ix = this.childNodes.indexOf(n);
    if (ix >= 0) this.childNodes.splice(ix, 1);
    n.parentNode = null;
    return n;
  }
  querySelectorAll(sel) { return collect(this, sel); }
  addEventListener() {}
}

function matchesSimple(el, sel) {
  sel = sel.trim();
  if (!sel) return false;
  const parts = sel.match(/([a-zA-Z0-9_-]+|\.[a-zA-Z0-9_-]+|\[[^\]]+\])/g) || [];
  if (!parts.length) return false;
  for (const part of parts) {
    if (part[0] === '.') {
      if (!String(el.className).split(/\s+/).includes(part.slice(1))) return false;
    } else if (part[0] === '[') {
      const body = part.slice(1, -1);
      const eq = body.indexOf('=');
      if (eq < 0) {
        if (el.getAttribute(body) === null) return false;
      } else {
        const k = body.slice(0, eq).trim();
        const v = body.slice(eq + 1).trim().replace(/^["']|["']$/g, '');
        if (el.getAttribute(k) !== v) return false;
      }
    } else if (el.tagName !== part.toUpperCase()) {
      return false;
    }
  }
  return true;
}

function collect(root, selector) {
  const sels = String(selector).split(',').map((s) => s.trim()).filter(Boolean);
  const out = [];
  function walk(node) {
    for (const child of node.childNodes || []) {
      if (child.nodeType !== 1) continue;
      if (sels.some((s) => matchesSimple(child, s))) out.push(child);
      walk(child);
    }
  }
  walk(root);
  return out;
}

class Document {
  constructor() {
    this.nodeType = 9;
    this.readyState = 'complete';
    this._listeners = {};
    this.documentElement = new Element('html', this);
    this.body = new Element('body', this);
    this.documentElement.appendChild(this.body);
    this.documentElement.parentNode = this;
    this.childNodes = [this.documentElement];
  }
  createElement(tag) { return new Element(tag, this); }
  createElementNS(ns, tag) { return new Element(tag, this); }
  createTextNode(text) { return new TextNode(text, this); }
  createTreeWalker(root, _what, filter) {
    const texts = [];
    function walk(node) {
      for (const child of node.childNodes || []) {
        if (child.nodeType === 3) {
          if (!filter || !filter.acceptNode || filter.acceptNode(child) === 1) texts.push(child);
        } else if (child.nodeType === 1) {
          walk(child);
        }
      }
    }
    walk(root);
    let ix = 0;
    return { nextNode() { return ix < texts.length ? texts[ix++] : null; } };
  }
  querySelectorAll(sel) { return collect(this, sel); }
  addEventListener(type, fn, opts) {
    const cap = opts === true || !!(opts && opts.capture);
    (this._listeners[type] = this._listeners[type] || []).push({ fn, cap });
  }
}

function makeEnv() {
  const doc = new Document();
  const posted = [];
  const clipboard = [];
  const listeners = {};
  const selection = {
    rangeCount: 0,
    isCollapsed: true,
    toString() { return ''; },
    getRangeAt() { throw new Error('no selection'); },
  };
  const windowObj = {
    innerWidth: 1024,
    ipc: { postMessage(raw) { posted.push(JSON.parse(raw)); } },
    getSelection() { return selection; },
    addEventListener(type, fn, opts) {
      const cap = opts === true || !!(opts && opts.capture);
      (listeners[type] = listeners[type] || []).push({ fn, cap });
    },
  };
  const sandbox = {
    window: windowObj,
    document: doc,
    navigator: { clipboard: { writeText(t) { clipboard.push(t); return Promise.resolve(); } } },
    NodeFilter: { SHOW_TEXT: 4, FILTER_ACCEPT: 1, FILTER_REJECT: 2 },
    setTimeout(fn) { fn(); return 0; },
    console,
  };
  vm.runInNewContext(scriptText, sandbox, { filename: 'annotations_js.js' });
  const fire = (target, type, props) => {
    const path = [];
    let n = target;
    while (n) {
      path.push(n);
      if (n.host) n = n.host;
      else if (n.nodeType === 9) n = null;
      else n = n.parentNode;
    }
    path.push(sandbox);
    const ev = Object.assign({
      type,
      target,
      button: 0,
      ctrlKey: false,
      metaKey: false,
      shiftKey: false,
      altKey: false,
      isComposing: false,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this._stopped = true; },
      composedPath() { return path; },
    }, props || {});
    const invoke = (node, cap) => {
      if (!node) return;
      const groups = [node._listeners, node === sandbox ? listeners : null];
      for (const map of groups) {
        if (!map || !map[type]) continue;
        for (const item of map[type].slice()) {
          if (item.cap !== cap) continue;
          item.fn(ev);
        }
      }
    };
    for (let i = path.length - 1; i >= 0 && !ev._stopped; i--) invoke(path[i], true);
    if (!ev._stopped) {
      for (let i = 0; i < path.length && !ev._stopped; i++) invoke(path[i], false);
    }
    return ev;
  };
  const setSelection = (textNode, start, end) => {
    selection.rangeCount = 1;
    selection.isCollapsed = start === end;
    selection.toString = () => textNode.nodeValue.slice(start, end);
    selection.getRangeAt = () => ({
      startContainer: textNode,
      startOffset: start,
      getBoundingClientRect: () => ({ left: 10, top: 20, bottom: 40, width: 100, height: 20 }),
    });
  };
  const shadow = () => {
    const host = doc.querySelectorAll('[data-ff-anno-ui]')[0];
    return host ? host.__shadowRoot : null;
  };
  return { doc, sandbox, posted, clipboard, window: windowObj, fire, setSelection, shadow };
}

const KEYS = ['yellow', 'red', 'green', 'blue', 'purple', 'gray', 'orange', 'pink'];
const LABELS = { yellow: '暖黄', red: '珊瑚红', green: '青草绿', blue: '天空蓝', purple: '淡紫', gray: '暖灰', orange: '琥珀橙', pink: '玫瑰粉' };
function makePayload(highlights) {
  return {
    dark: false,
    default_color: 'yellow',
    ui: {
      add_note: '加批注', edit_note: '改批注', copy: '复制', delete: '删除',
      save: '保存', cancel: '取消', note_placeholder: '写下你的批注，Enter 保存…',
      style_highlight: '高亮', style_underline: '横线', style_wavy: '波浪',
    },
    palette: KEYS.map((key) => ({
      key, label: LABELS[key], dot: '#336699',
      lightBg: '#FACC15', lightBgAlpha: 0.34, darkBg: '#FACC15', darkBgAlpha: 0.24,
      lightLine: '#CA8A04', darkLine: '#FACC15', lightHaloAlpha: 0.22, darkHaloAlpha: 0.18,
    })),
    highlights: highlights || [],
  };
}

function buttonByText(root, cls, text) {
  const list = root.querySelectorAll(cls);
  for (const b of list) if (b.textContent === text) return b;
  throw new Error('button not found: ' + cls + ' ' + text);
}

function testMultiHighlightSameParagraph() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('前文第一句，后文第二句，结尾。'));
  env.doc.body.appendChild(p);
  env.window.__ffAnno.sync(makePayload([
    { id: 'h1', quote: '第一句', prefix: '前文', suffix: '，后文', color: 'yellow', style: 'highlight', note: '' },
    { id: 'h2', quote: '后文第二句', prefix: '，', suffix: '，结尾', color: 'blue', style: 'underline', note: '' },
    { id: 'h3', quote: '结尾', prefix: '第二句，', suffix: '。', color: 'purple', style: 'wavy', note: '' },
  ]));
  const nodes = env.doc.querySelectorAll('ff-hl');
  assert.strictEqual(nodes.length, 3, '同段落三条标注必须全部渲染');
  assert.deepStrictEqual(nodes.map((n) => n.textContent), ['第一句', '后文第二句', '结尾']);
  assert.deepStrictEqual(nodes.map((n) => n.getAttribute('data-ff-style')), ['highlight', 'underline', 'wavy']);
  assert.strictEqual(env.doc.body.textContent, '前文第一句，后文第二句，结尾。');
  // 特殊字符 ID 的悬停/移出仍精确命中并恢复底色。
  assert.strictEqual(env.window.__ffAnno.reveal('h2'), true);
}

function testCreatePillAndNoteBox() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  const text = env.doc.createTextNode('甲乙丙丁戊己庚辛');
  p.appendChild(text);
  env.doc.body.appendChild(p);
  env.window.__ffAnno.sync(makePayload([]));
  env.setSelection(text, 2, 5);
  env.fire(env.doc, 'mouseup');
  let shadow = env.shadow();
  assert.ok(shadow, '划词后应创建浮条');
  assert.strictEqual(shadow.querySelectorAll('.ff-pill').length, 1);
  const styleButtons = shadow.querySelectorAll('.ff-btn');
  assert.strictEqual(styleButtons.length, 3, '三枚样式按钮');
  for (const b of styleButtons) {
    assert.ok(b.querySelectorAll('.ff-ga').length === 1, '每枚样式都含字母 A');
    assert.strictEqual(b.querySelectorAll('.ff-ga')[0].textContent, 'A');
    assert.notStrictEqual(b.textContent, '~');
  }
  const green = shadow.querySelectorAll('.ff-glyph');
  assert.strictEqual(green.length, 3);
  assert.ok(green[0].className.includes('ff-hlight'));
  assert.strictEqual(green[1].querySelectorAll('.ff-gline').length, 1);
  assert.strictEqual(green[2].querySelectorAll('.ff-gwave').length, 1);
  assert.strictEqual(shadow.querySelectorAll('.ff-dot').length, 8);
  // create 模式点样式立即发出 hl-create（underline + 默认黄色 + 空批注）。
  env.fire(styleButtons[1], 'click');
  const created = env.posted.filter((m) => m.type === 'hl-create');
  assert.strictEqual(created.length, 1);
  assert.strictEqual(created[0].quote, '丙丁戊');
  assert.strictEqual(created[0].style, 'underline');
  assert.strictEqual(created[0].color, 'yellow');
  assert.strictEqual(created[0].note, '');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0, '创建后收起浮条');

  // create 模式点颜色立即发出 hl-create（默认高亮样式 + 新颜色）。
  env.setSelection(text, 0, 2);
  env.fire(env.doc, 'mouseup');
  shadow = env.shadow();
  env.fire(shadow.querySelectorAll('.ff-dot')[1], 'click');
  const createdColor = env.posted.filter((m) => m.type === 'hl-create');
  assert.strictEqual(createdColor.length, 2);
  assert.strictEqual(createdColor[1].quote, '甲乙');
  assert.strictEqual(createdColor[1].style, 'highlight');
  assert.strictEqual(createdColor[1].color, 'red');
  assert.strictEqual(createdColor[1].note, '');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0, '点颜色创建后收起浮条');

  // 重新划词 -> 点加批注 -> 批注框正常展开 -> 保存创建带批注。
  env.setSelection(text, 1, 4);
  env.fire(env.doc, 'mouseup');
  shadow = env.shadow();
  env.fire(buttonByText(shadow, '.ff-act', '加批注'), 'click');
  shadow = env.shadow();
  const boxes = shadow.querySelectorAll('.ff-box');
  assert.strictEqual(boxes.length, 1, '点加批注后批注框必须打开');
  const ta = shadow.querySelectorAll('.ff-ta')[0];
  assert.ok(ta, '批注框内有 textarea');
  ta.value = '新批注';
  env.fire(ta, 'input');
  env.fire(buttonByText(shadow, '.ff-act', '保存'), 'click');
  const created2 = env.posted.filter((m) => m.type === 'hl-create');
  assert.strictEqual(created2.length, 3);
  assert.strictEqual(created2[2].style, 'highlight');
  assert.strictEqual(created2[2].note, '新批注');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0);
}

function testEditNoteStyleColorCopyDeleteAndBlankClose() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('前文第一句，后文第二句。'));
  env.doc.body.appendChild(p);
  env.window.__ffAnno.sync(makePayload([
    { id: 'h1', quote: '第一句', prefix: '前文', suffix: '，后文', color: 'yellow', style: 'highlight', note: '旧批注' },
  ]));
  const hl = env.doc.querySelectorAll('ff-hl')[0];
  assert.ok(hl);
  env.fire(hl, 'click');
  let shadow = env.shadow();
  assert.strictEqual(shadow.querySelectorAll('.ff-pill').length, 1);
  assert.ok(env.posted.some((m) => m.type === 'hl-focus' && m.id === 'h1'));
  assert.strictEqual(shadow.querySelectorAll('.ff-dot').length, 8);
  assert.ok(shadow.querySelectorAll('.ff-act').some((b) => b.textContent === '改批注'));

  // 点浮条内部样式按钮：composedPath 判定在 host 内，不得误关，且发出 hl-update。
  const styleButtons = shadow.querySelectorAll('.ff-btn');
  env.fire(styleButtons[1], 'click');
  assert.ok(env.posted.some((m) => m.type === 'hl-update' && m.id === 'h1' && m.style === 'underline'));
  shadow = env.shadow();
  assert.strictEqual(shadow.querySelectorAll('.ff-pill').length, 1, '内部按钮点击后浮条仍在');

  // 改批注框打开、保存。
  env.fire(buttonByText(shadow, '.ff-act', '改批注'), 'click');
  shadow = env.shadow();
  assert.strictEqual(shadow.querySelectorAll('.ff-box').length, 1);
  const ta = shadow.querySelectorAll('.ff-ta')[0];
  assert.strictEqual(ta.value, '旧批注');
  ta.value = '新批注';
  env.fire(ta, 'input');
  env.fire(buttonByText(shadow, '.ff-act', '保存'), 'click');
  assert.ok(env.posted.some((m) => m.type === 'hl-update' && m.id === 'h1' && m.note === '新批注'));
  shadow = env.shadow();
  assert.strictEqual(shadow.querySelectorAll('.ff-box').length, 0, '保存后批注框收起');
  assert.strictEqual(shadow.querySelectorAll('.ff-pill').length, 1);

  // 换色发送 hl-update。
  env.fire(shadow.querySelectorAll('.ff-dot')[1], 'click');
  assert.ok(env.posted.some((m) => m.type === 'hl-update' && m.id === 'h1' && m.color === 'red'));

  // 复制原句并关闭。
  shadow = env.shadow();
  env.fire(buttonByText(shadow, '.ff-act', '复制'), 'click');
  assert.strictEqual(env.clipboard[0], '第一句');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0);

  // 重新点开标注后点空白处关闭（编辑态也要响应空白关闭）。
  env.fire(hl, 'click');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 1);
  env.fire(env.doc.body, 'click');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0, '点空白处关闭浮条');

  // 删除发送 hl-delete 并关闭。
  env.fire(hl, 'click');
  shadow = env.shadow();
  env.fire(buttonByText(shadow, '.ff-act', '删除'), 'click');
  assert.ok(env.posted.some((m) => m.type === 'hl-delete' && m.id === 'h1'));
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0);
}

function testCreateBlankClickCloses() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  const text = env.doc.createTextNode('甲乙丙丁');
  p.appendChild(text);
  env.doc.body.appendChild(p);
  env.window.__ffAnno.sync(makePayload([]));
  env.setSelection(text, 0, 2);
  env.fire(env.doc, 'mouseup');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 1);
  env.fire(env.doc.body, 'click');
  assert.strictEqual(env.shadow().querySelectorAll('.ff-pill').length, 0, 'create 模式点空白处关闭');
}

testMultiHighlightSameParagraph();
testCreatePillAndNoteBox();
testEditNoteStyleColorCopyDeleteAndBlankClose();
testCreateBlankClickCloses();
console.log('annotations snapshot DOM behaviour tests passed');
