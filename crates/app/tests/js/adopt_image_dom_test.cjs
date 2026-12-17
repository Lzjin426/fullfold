//! 快照配图右键脚本的最小 DOM 行为回归：
//! 不创建任何悬浮按钮/宿主/热区，只为本条目白名单本地配图上报右键菜单，普通右键与选区保持原样。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');

class Element {
  constructor(tag) {
    this.nodeType = 1;
    this.tagName = String(tag).toUpperCase();
    this.children = [];
    this.parentNode = null;
    this.attributes = {};
    this.style = {};
    this.listeners = {};
    this.className = '';
    this.textContent = '';
    this.type = '';
    this.src = '';
    this.currentSrc = '';
  }
  setAttribute(k, v) { this.attributes[k] = String(v); }
  getAttribute(k) {
    return Object.prototype.hasOwnProperty.call(this.attributes, k) ? this.attributes[k] : null;
  }
  appendChild(node) {
    if (node.parentNode && node.parentNode.removeChild) node.parentNode.removeChild(node);
    node.parentNode = this;
    this.children.push(node);
    return node;
  }
  removeChild(node) {
    const ix = this.children.indexOf(node);
    if (ix >= 0) this.children.splice(ix, 1);
    node.parentNode = null;
    return node;
  }
  closest(sel) {
    let cur = this;
    while (cur) {
      if (sel === 'img' && cur.tagName === 'IMG') return cur;
      cur = cur.parentNode;
    }
    return null;
  }
  addEventListener(type, fn) {
    (this.listeners[type] = this.listeners[type] || []).push(fn);
  }
}

function makeDocument(images) {
  const doc = {
    readyState: 'complete',
    documentElement: new Element('html'),
    body: new Element('body'),
    _listeners: {},
    createElementCount: 0,
    createElement(tag) { this.createElementCount++; return new Element(tag); },
    addEventListener(type, fn) { (this._listeners[type] = this._listeners[type] || []).push(fn); },
    querySelectorAll(sel) { return sel === 'img' ? images : []; },
  };
  doc.documentElement.appendChild(doc.body);
  return doc;
}

function boot(images, selectionText) {
  const doc = makeDocument(images);
  const posted = [];
  const win = {
    ipc: {
      postMessage(raw) {
        posted.push(JSON.parse(raw));
      },
    },
    addEventListener() {},
    getSelection() {
      return {
        isCollapsed: !selectionText,
        toString() { return selectionText || ''; },
      };
    },
    requestAnimationFrame(fn) { fn(); },
    setTimeout(fn) { fn(); },
  };
  vm.runInNewContext(scriptText, { window: win, document: doc, console }, { filename: 'adopt_image.js' });
  assert.ok(win.__ffAdopt && typeof win.__ffAdopt.sync === 'function', 'window.__ffAdopt.sync 必须存在');
  return { doc, win, posted };
}

function makeImg(src, attrSrc) {
  const el = new Element('img');
  el.src = src || '';
  el.currentSrc = src || '';
  if (attrSrc !== undefined) el.setAttribute('src', attrSrc);
  return el;
}

function dispatchContextMenu(doc, target, x, y, button, extra) {
  const ev = Object.assign({
    type: 'contextmenu',
    target,
    button: button === undefined ? 2 : button,
    clientX: x === undefined ? 30 : x,
    clientY: y === undefined ? 40 : y,
    defaultPrevented: false,
    stopped: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this.stopped = true; },
  }, extra || {});
  for (const fn of doc._listeners.contextmenu || []) fn(ev);
  return ev;
}

const good = makeImg('http://fullfold.localhost/cap_1/inline/a.png');
const otherItem = makeImg('http://fullfold.localhost/cap_2/inline/a.png');
const unknown = makeImg('http://fullfold.localhost/cap_1/inline/unknown.png');
const remote = makeImg('https://example.com/x.png');
const traversal = makeImg('http://fullfold.localhost/cap_1/../secret.png');
const relative = makeImg('', 'inline/b.png');
const images = [good, otherItem, unknown, remote, traversal, relative];

const { doc, win, posted } = boot(images);
win.__ffAdopt.sync({
  itemId: 'cap_1',
  images: {
    'files/inline/a.png': true,
    'files/inline/b.png': true,
  },
});

// 不创建任何悬浮按钮、宿主、阴影 DOM 或隐藏热区。
assert.strictEqual(doc.createElementCount, 0, '不得创建任何 DOM 元素');
assert.strictEqual(doc.documentElement.children.length, 1, '根节点下只能有原 body，无注入宿主');
assert.strictEqual(doc.body.children.length, 0, '不得向正文插入任何按钮或覆盖层');

// 白名单本地配图右键：上报菜单并阻止浏览器默认菜单。
let ev = dispatchContextMenu(doc, good, 123, 45);
assert.strictEqual(ev.defaultPrevented, true);
assert.strictEqual(ev.stopped, true);
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu', itemId: 'cap_1', dest: 'files/inline/a.png', x: 123, y: 45 },
]);

// 相对路径配图归一化到 files/ 前缀。
posted.length = 0;
ev = dispatchContextMenu(doc, relative, 10, 20);
assert.strictEqual(ev.defaultPrevented, true);
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu', itemId: 'cap_1', dest: 'files/inline/b.png', x: 10, y: 20 },
]);

// 其他条目、未知图、远程图、路径穿越、非图片目标：完全保留普通右键。
for (const target of [otherItem, unknown, remote, traversal, doc.body]) {
  posted.length = 0;
  ev = dispatchContextMenu(doc, target);
  assert.strictEqual(ev.defaultPrevented, false, '普通右键不得被拦截');
  assert.strictEqual(ev.stopped, false);
  assert.deepStrictEqual(posted, []);
}

// 非右键按钮与已阻止事件不接管。
posted.length = 0;
ev = dispatchContextMenu(doc, good, 1, 2, 0);
assert.strictEqual(ev.defaultPrevented, false);
assert.deepStrictEqual(posted, []);
ev = dispatchContextMenu(doc, good, 1, 2, 2, { defaultPrevented: true });
assert.strictEqual(ev.defaultPrevented, true);
assert.strictEqual(ev.stopped, false);
assert.deepStrictEqual(posted, []);

// 有文本选区时保留浏览器普通右键（复制/选区菜单）。
{
  const selected = boot([good], '被选中的文字');
  selected.win.__ffAdopt.sync({ itemId: 'cap_1', images: { 'files/inline/a.png': true } });
  const selEv = dispatchContextMenu(selected.doc, good);
  assert.strictEqual(selEv.defaultPrevented, false, '选区状态右键保持原样');
  assert.deepStrictEqual(selected.posted, []);
}

// 切换文章同步后，旧条目白名单与当前文章不匹配，不再拦截。
win.__ffAdopt.sync({ itemId: 'cap_2', images: { 'files/inline/a.png': true } });
posted.length = 0;
ev = dispatchContextMenu(doc, good);
assert.strictEqual(ev.defaultPrevented, false);
assert.deepStrictEqual(posted, []);

console.log('adopt_image_dom_test: ok');
