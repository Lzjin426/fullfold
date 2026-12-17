//! 快照配图入库脚本的最小 DOM 行为回归：
//! 只为本条目白名单本地配图创建胶囊、点击上报规范化目标、同步状态切换文案与隐藏小图。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');

class ShadowRoot {
  constructor(host) {
    this.host = host;
    this.children = [];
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
}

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
  contains(node) {
    let cur = node;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parentNode;
    }
    return false;
  }
  attachShadow() {
    this.shadowRoot = new ShadowRoot(this);
    return this.shadowRoot;
  }
  addEventListener(type, fn) {
    (this.listeners[type] = this.listeners[type] || []).push(fn);
  }
  click() {
    const ev = {
      defaultPrevented: false,
      stopped: false,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this.stopped = true; },
    };
    for (const fn of this.listeners.click || []) fn(ev);
    return ev;
  }
  getBoundingClientRect() {
    return this._rect || { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
  }
}

function rect(left, top, width, height) {
  return { left, top, right: left + width, bottom: top + height, width, height };
}

function makeDocument(images) {
  const doc = {
    readyState: 'complete',
    documentElement: new Element('html'),
    body: new Element('body'),
    _listeners: {},
    createElement(tag) { return new Element(tag); },
    addEventListener(type, fn) { (this._listeners[type] = this._listeners[type] || []).push(fn); },
    querySelectorAll(sel) { return sel === 'img' ? images : []; },
  };
  doc.documentElement.appendChild(doc.body);
  return doc;
}

function boot(images) {
  const doc = makeDocument(images);
  const posted = [];
  const win = {
    ipc: { postMessage(raw) { posted.push(JSON.parse(raw)); } },
    addEventListener() {},
    requestAnimationFrame(fn) { fn(); },
    setTimeout(fn) { fn(); },
  };
  vm.runInNewContext(scriptText, { window: win, document: doc, console }, { filename: 'adopt_image.js' });
  assert.ok(win.__ffAdopt && typeof win.__ffAdopt.sync === 'function', 'window.__ffAdopt.sync 必须存在');
  return { doc, win, posted };
}

function shadowButtons(doc) {
  const host = doc.documentElement.children.find(
    (c) => c.getAttribute && c.getAttribute('data-ff-adopt-ui') === '1'
  );
  assert.ok(host, '必须挂载 data-ff-adopt-ui 宿主');
  assert.ok(host.shadowRoot, '宿主必须使用 Shadow DOM');
  return host.shadowRoot.children.filter((c) => c.tagName === 'BUTTON');
}

function makeImg(src, bounds, attrSrc) {
  const el = new Element('img');
  el.src = src || '';
  el.currentSrc = src || '';
  if (attrSrc !== undefined) el.setAttribute('src', attrSrc);
  el._rect = bounds;
  return el;
}

const good = makeImg('http://fullfold.localhost/cap_1/inline/a.png', rect(10, 20, 400, 300));
const otherItem = makeImg('http://fullfold.localhost/cap_2/inline/a.png', rect(10, 20, 400, 300));
const unknown = makeImg('http://fullfold.localhost/cap_1/inline/unknown.png', rect(10, 20, 400, 300));
const remote = makeImg('https://example.com/x.png', rect(10, 20, 400, 300));
const traversal = makeImg('http://fullfold.localhost/cap_1/../secret.png', rect(10, 20, 400, 300));
const tiny = makeImg('http://fullfold.localhost/cap_1/inline/tiny.png', rect(10, 20, 80, 60));
const relative = makeImg('', rect(40, 50, 300, 200), 'inline/b.png');
const images = [good, otherItem, unknown, remote, traversal, tiny, relative];

const { doc, win, posted } = boot(images);
win.__ffAdopt.sync({
  itemId: 'cap_1',
  dark: false,
  labels: { add: '＋ 加入图库', added: '✓ 已加入图库' },
  images: {
    'files/inline/a.png': 'available',
    'files/inline/b.png': 'gallery',
    'files/inline/tiny.png': 'available',
  },
});

let buttons = shadowButtons(doc);
assert.strictEqual(buttons.length, 3, '只为本条目白名单本地配图建按钮');
const byDest = (dest) => buttons.find((b) => b.getAttribute('data-dest') === dest);
const btnA = byDest('files/inline/a.png');
const btnB = byDest('files/inline/b.png');
const btnTiny = byDest('files/inline/tiny.png');
assert.ok(btnA && btnB && btnTiny, '按钮目标必须规范化到 files/ 前缀');
assert.strictEqual(btnA.textContent, '＋ 加入图库');
assert.strictEqual(btnA.getAttribute('data-added'), '0');
assert.strictEqual(btnB.textContent, '✓ 已加入图库');
assert.strictEqual(btnB.getAttribute('data-added'), '1');
assert.strictEqual(btnA.style.left, '402px');
assert.strictEqual(btnA.style.top, '28px');
assert.strictEqual(btnA.style.display, 'inline-flex');
assert.strictEqual(btnTiny.style.display, 'none', '过小图片隐藏胶囊');

btnA.click();
assert.deepStrictEqual(posted, [
  { type: 'adopt-image', itemId: 'cap_1', dest: 'files/inline/a.png' },
]);

win.__ffAdopt.sync({
  itemId: 'cap_1',
  dark: true,
  labels: { add: '＋ Add to gallery', added: '✓ In gallery' },
  images: {
    'files/inline/a.png': 'gallery',
    'files/inline/b.png': 'trash',
    'files/inline/tiny.png': 'available',
  },
});
buttons = shadowButtons(doc);
const btnA2 = buttons.find((b) => b.getAttribute('data-dest') === 'files/inline/a.png');
const btnB2 = buttons.find((b) => b.getAttribute('data-dest') === 'files/inline/b.png');
assert.strictEqual(btnA2.textContent, '✓ In gallery');
assert.strictEqual(btnA2.getAttribute('data-added'), '1');
assert.strictEqual(btnA2.getAttribute('data-dark'), '1');
assert.strictEqual(btnB2.textContent, '＋ Add to gallery', '回收站状态仍显示可点击的加入入口');

good._rect = rect(10, 20, 80, 60);
win.__ffAdopt.rescan();
buttons = shadowButtons(doc);
const hidden = buttons.find((b) => b.getAttribute('data-dest') === 'files/inline/a.png');
assert.strictEqual(hidden.style.display, 'none');

console.log('adopt_image_dom_test: ok');
