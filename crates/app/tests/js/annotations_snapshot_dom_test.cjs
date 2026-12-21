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
  get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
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
    const sels = String(sel).split(',').map((s) => s.trim()).filter(Boolean);
    let cur = this;
    while (cur && cur.nodeType === 1) {
      if (sels.some((s) => matchesSimple(cur, s))) return cur;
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
    innerHeight: 900,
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
      add_note: '写批注', edit_note: '改批注', copy: '复制', delete: '删除',
      save: '保存', cancel: '取消', note_placeholder: '写下你的批注，Enter 保存…',
      style_highlight: '高亮', style_underline: '下划线',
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
  for (const b of list) if (b.textContent === text || b.getAttribute('aria-label') === text) return b;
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
  assert.strictEqual(styleButtons.length, 2, '新浮条只保留高亮与下划线两枚样式按钮');
  for (const b of styleButtons) {
    assert.ok(b.querySelectorAll('.ff-ga').length === 1, '每枚样式都含字母 A');
    assert.strictEqual(b.querySelectorAll('.ff-ga')[0].textContent, 'A');
    assert.notStrictEqual(b.textContent, '~');
    assert.ok(!b.querySelectorAll('.ff-gwave').length, '新浮条不再提供波浪线');
  }
  const green = shadow.querySelectorAll('.ff-glyph');
  assert.strictEqual(green.length, 2);
  assert.ok(green[0].className.includes('ff-hlight'));
  assert.strictEqual(green[1].querySelectorAll('.ff-gline').length, 1);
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

  // 重新划词 -> 点写批注 -> 批注框正常展开 -> 保存创建带批注。
  env.setSelection(text, 1, 4);
  env.fire(env.doc, 'mouseup');
  shadow = env.shadow();
  env.fire(buttonByText(shadow, '.ff-act', '写批注'), 'click');
  shadow = env.shadow();
  const boxes = shadow.querySelectorAll('.ff-box');
  assert.strictEqual(boxes.length, 1, '点写批注后批注框必须打开');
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

function testLegacyWavyStillEditsColorNoteAndDeleteWithoutRewritingStyle() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('前文第一句，后文第二句。'));
  env.doc.body.appendChild(p);
  env.window.__ffAnno.sync(makePayload([
    { id: 'h3', quote: '第二句', prefix: '，', suffix: '。', color: 'purple', style: 'wavy', note: '旧波浪批注' },
  ]));
  const hl = env.doc.querySelectorAll('ff-hl')[0];
  assert.ok(hl);
  assert.strictEqual(hl.getAttribute('data-ff-style'), 'wavy', '旧波浪线照常渲染');
  env.fire(hl, 'click');
  const shadow = env.shadow();
  assert.strictEqual(shadow.querySelectorAll('.ff-btn').length, 2, '编辑旧波浪线也只展示高亮/下划线按钮');
  assert.strictEqual(shadow.querySelectorAll('.ff-dot').length, 8, '全部八色仍可选');
  env.fire(shadow.querySelectorAll('.ff-dot')[1], 'click');
  const colorUp = env.posted.filter((m) => m.type === 'hl-update' && m.id === 'h3' && m.color === 'red');
  assert.strictEqual(colorUp.length, 1);
  assert.ok(!('style' in colorUp[0]), '改色不得把旧波浪样式覆盖成高亮');
  env.fire(buttonByText(env.shadow(), '.ff-act', '改批注'), 'click');
  const ta = env.shadow().querySelectorAll('.ff-ta')[0];
  ta.value = '更新后的批注';
  env.fire(ta, 'input');
  env.fire(buttonByText(env.shadow(), '.ff-act', '保存'), 'click');
  const noteUp = env.posted.filter((m) => m.type === 'hl-update' && m.id === 'h3' && m.note === '更新后的批注');
  assert.strictEqual(noteUp.length, 1);
  assert.ok(!('style' in noteUp[0]), '保存批注不得把旧波浪样式覆盖成高亮');
  env.fire(buttonByText(env.shadow(), '.ff-act', '复制'), 'click');
  assert.strictEqual(env.clipboard[0], '第二句');
  env.fire(hl, 'click');
  env.fire(buttonByText(env.shadow(), '.ff-act', '删除'), 'click');
  assert.ok(env.posted.some((m) => m.type === 'hl-delete' && m.id === 'h3'));
}

function marginShadow(env) {
  const host = env.doc.querySelectorAll('[data-ff-margin-ui]')[0];
  return host ? host.__shadowRoot : null;
}
function setHlRect(env, rects) {
  const nodes = env.doc.querySelectorAll('ff-hl[data-ff-hl-id]');
  for (const n of nodes) {
    const r = rects[n.getAttribute('data-ff-hl-id')];
    if (r) n.getBoundingClientRect = () => ({ left: 20, right: 120, width: 100, height: r.height, top: r.top, bottom: r.bottom });
  }
}
function testWideMarginStrictlyHonorsNotesOpen() {
  const env = makeEnv();
  env.window.innerWidth = 1400;
  env.window.innerHeight = 900;
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('拍这座楼梯时先看扶手。'));
  env.doc.body.appendChild(p);
  const payload = makePayload([{ id: 'w1', quote: '先看扶手', color: 'yellow', style: 'highlight', note: '宽窗批注' }]);
  payload.notes_open = false;
  env.window.__ffAnno.sync(payload);
  let ms = marginShadow(env);
  assert.ok(ms, 'margin host exists');
  assert.strictEqual(ms.querySelectorAll('.ff-card').length, 0, 'notes_open=false 宽窗不得渲染卡片');
  assert.strictEqual(ms.querySelectorAll('.ff-m-head').length, 0, '关闭态不显示页内头');
  payload.notes_open = true;
  env.window.__ffAnno.sync(payload);
  ms = marginShadow(env);
  assert.strictEqual(ms.querySelectorAll('.ff-card').length, 1, '打开后宽窗显示随文卡');
  const head = ms.querySelectorAll('.ff-m-head')[0];
  assert.ok(head);
  const icons = head.querySelectorAll('.ff-m-icon');
  env.fire(icons[icons.length - 1], 'click');
  assert.ok(env.posted.some((m) => m.type === 'anno-close'), '页内 X 发 anno-close');
  payload.notes_open = false;
  env.window.__ffAnno.sync(payload);
  assert.strictEqual(marginShadow(env).querySelectorAll('.ff-card').length, 0, '宿主关闭后卡片立即消失');
}
function testWideMarginClipsOffscreenAnchorsAndKeepsLongNoteScrollable() {
  const env = makeEnv();
  env.window.innerWidth = 1400;
  env.window.innerHeight = 900;
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('第一段引文 第二段引文 第三段引文'));
  env.doc.body.appendChild(p);
  const longNote = '这是一条很长的批注。'.repeat(18);
  const payload = makePayload([
    { id: 'h1', quote: '第一段引文', color: 'yellow', style: 'highlight', note: '旧卡' },
    { id: 'h2', quote: '第二段引文', color: 'blue', style: 'underline', note: '当前卡' },
    { id: 'h3', quote: '第三段引文', color: 'purple', style: 'wavy', note: longNote },
  ]);
  payload.notes_open = true;
  env.window.__ffAnno.sync(payload);
  setHlRect(env, {
    h1: { top: -420, bottom: -398, height: 22 },
    h2: { top: 96, bottom: 120, height: 24 },
    h3: { top: 132, bottom: 154, height: 22 },
  });
  env.window.__ffMargin.render();
  const ms = marginShadow(env);
  const cards = ms.querySelectorAll('.ff-card');
  assert.strictEqual(cards.length, 2, '滚出视口上方的旧卡不再渲染/堆叠');
  const ids = cards.map((c) => c.getAttribute('data-ff-note-id')).sort();
  assert.deepStrictEqual(ids, ['h2', 'h3']);
  const tops = cards.map((c) => parseFloat(c.style.top)).sort((a, b) => a - b);
  assert.ok(Number.isFinite(tops[0]) && Number.isFinite(tops[1]), 'cards positioned');
  assert.ok(tops[1] >= tops[0] + 90 + 10 - 0.01, '同列卡片防重叠');
  const css = ms.querySelectorAll('style')[0].textContent;
  assert.ok(css.includes('max-height:145px') && css.includes('overflow-y:auto'), '长批注卡内限高可滚');
}
function testNarrowBadgesAggregateByParagraphAndOpenSheet() {
  const env = makeEnv();
  env.window.innerWidth = 600;
  env.window.innerHeight = 800;
  const p1 = env.doc.createElement('p');
  p1.appendChild(env.doc.createTextNode('同一段第一句，同一段第二句。'));
  const p2 = env.doc.createElement('p');
  p2.appendChild(env.doc.createTextNode('下一段只有一句。'));
  env.doc.body.appendChild(p1);
  env.doc.body.appendChild(p2);
  const payload = makePayload([
    { id: 'b1', quote: '同一段第一句', color: 'yellow', style: 'highlight', note: '一' },
    { id: 'b2', quote: '同一段第二句', color: 'blue', style: 'underline', note: '二' },
    { id: 'b3', quote: '下一段只有一句', color: 'green', style: 'highlight', note: '三' },
  ]);
  payload.notes_open = false;
  env.window.__ffAnno.sync(payload);
  const badges = marginShadow(env).querySelectorAll('.ff-mbadge');
  assert.strictEqual(badges.length, 2, '同一段两处高亮聚合为一个标记 + 下一段一个');
  const counts = badges.map((b) => b.textContent).sort();
  assert.deepStrictEqual(counts, ['1', '2'], '标记显示真实数量，不再写死 1');
  const tops = badges.map((b) => parseFloat(b.style.top)).sort((a, b) => a - b);
  assert.ok(tops[1] >= tops[0] + 18 + 3 - 0.01, '标记互不重叠');
  const groupTwo = badges.find((b) => b.textContent === '2');
  env.fire(groupTwo, 'click');
  assert.ok(env.posted.some((m) => m.type === 'anno-open'), '点击标记请求展开标注层');
  const sheet = marginShadow(env).querySelectorAll('.ff-msheet');
  assert.strictEqual(sheet.length, 1, '窄窗点开为临时浮层');
  assert.strictEqual(sheet[0].querySelectorAll('.ff-card').length, 3, '浮层展示全部标注卡');
}
function testAnnotationToolbarGeometryHoverAndHistory() {
  const env = makeEnv();
  const p = env.doc.createElement('p');
  p.appendChild(env.doc.createTextNode('开头'));
  const em = env.doc.createElement('em');
  em.appendChild(env.doc.createTextNode('结尾'));
  p.appendChild(em);
  p.appendChild(env.doc.createTextNode('无批注'));
  env.doc.body.appendChild(p);
  const payload = makePayload([
    { id: 'a', quote: '开头结尾', style: 'wavy', color: 'yellow', note: '只读批注' },
    { id: 'b', quote: '无批注', style: 'underline', color: 'blue', note: '' },
  ]);
  payload.item_id = 'article';
  env.window.__ffAnno.sync(payload);
  const marks = env.doc.querySelectorAll('ff-hl');
  assert.strictEqual(marks.length, 3);
  assert.strictEqual(env.doc.querySelectorAll('[data-ff-note-dot]').length, 1);
  for (const mark of [marks[2], marks[0]]) {
    env.fire(mark, 'mouseover');
    assert.strictEqual(mark.style['background-color'], 'transparent');
    assert.strictEqual(mark.style['text-decoration-thickness'], '2.5px');
    if (mark === marks[2]) {
      assert.ok(!env.shadow() || !env.shadow().querySelectorAll('.ff-box').length);
    } else {
      assert.strictEqual(env.shadow().querySelectorAll('.ff-box')[0].textContent, '只读批注');
      assert.strictEqual(env.shadow().querySelectorAll('button').length, 0);
    }
    env.fire(mark, 'mouseout');
    assert.strictEqual(mark.style['text-decoration-thickness'], '2px');
  }
  marks[0].getBoundingClientRect = () => ({ left: 175, right: 240, top: 6, bottom: 30 });
  marks[1].getBoundingClientRect = () => ({ left: 15, right: 55, top: 35, bottom: 57 });
  env.fire(marks[1], 'click');
  const pill = env.shadow().querySelectorAll('.ff-pill')[0];
  assert.strictEqual(pill.style.top, '67px', '首行贴顶时避开整个跨节点标注');
  assert.strictEqual(pill.style.left, '77.5px');
  assert.strictEqual(buttonByText(pill, '.ff-act', '删除').getAttribute('aria-label'), '删除');
  const history = () => env.posted.filter(m => m.type === 'hl-undo' || m.type === 'hl-redo');
  env.fire(env.doc, 'keydown', { key: 'z', ctrlKey: true, isComposing: true });
  env.fire(buttonByText(pill, '.ff-act', '改批注'), 'click');
  const ta = env.shadow().querySelectorAll('.ff-ta')[0];
  env.fire(ta, 'keydown', { key: 'z', metaKey: true });
  env.fire(ta, 'keydown', { key: 'z', metaKey: true, shiftKey: true });
  assert.strictEqual(history().length, 0);
  env.fire(buttonByText(env.shadow(), '.ff-act', '取消'), 'click');
  env.fire(env.doc, 'keydown', { key: 'z', metaKey: true });
  env.fire(env.doc, 'keydown', { key: 'z', ctrlKey: true, shiftKey: true });
  assert.deepStrictEqual(history().map(m => [m.type, m.item_id]), [['hl-undo', 'article'], ['hl-redo', 'article']]);
  env.window.__ffAnno.sync(payload);
  assert.strictEqual(env.doc.body.textContent, '开头结尾无批注');
  assert.strictEqual(env.doc.querySelectorAll('[data-ff-note-dot]').length, 1);
}
testAnnotationToolbarGeometryHoverAndHistory();
testMultiHighlightSameParagraph();
testCreatePillAndNoteBox();
testEditNoteStyleColorCopyDeleteAndBlankClose();
testCreateBlankClickCloses();
testLegacyWavyStillEditsColorNoteAndDeleteWithoutRewritingStyle();
testWideMarginStrictlyHonorsNotesOpen();
testWideMarginClipsOffscreenAnchorsAndKeepsLongNoteScrollable();
testNarrowBadgesAggregateByParagraphAndOpenSheet();
console.log('annotations snapshot DOM behaviour tests passed');
