//! 快照配图右键菜单脚本的最小 DOM 行为回归：
//! 无持久按钮/宿主/悬停标记；仅实际右键时创建一次性页面内菜单，关闭/Esc/滚动/失焦/切文即移除。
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
    this.clientWidth = 1000;
    this.clientHeight = 600;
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
  dispatch(type, ev) {
    const event = Object.assign({
      type,
      target: this,
      defaultPrevented: false,
      stopped: false,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this.stopped = true; },
    }, ev || {});
    for (const fn of this.listeners[type] || []) fn(event);
    return event;
  }
  attachShadow() {
    const root = new Element('shadow-root');
    this.shadowRoot = root;
    return root;
  }
}

function makeDocument(images) {
  const doc = {
    readyState: 'complete',
    documentElement: new Element('html'),
    body: new Element('body'),
    _listeners: {},
    hidden: false,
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
  const winListeners = {};
  const win = {
    innerWidth: 1000,
    innerHeight: 600,
    ipc: {
      postMessage(raw) {
        posted.push(JSON.parse(raw));
      },
    },
    addEventListener(type, fn) { (winListeners[type] = winListeners[type] || []).push(fn); },
    getSelection() {
      return {
        isCollapsed: !selectionText,
        toString() { return selectionText || ''; },
      };
    },
  };
  vm.runInNewContext(scriptText, { window: win, document: doc, console }, { filename: 'adopt_image.js' });
  assert.ok(win.__ffAdopt && typeof win.__ffAdopt.sync === 'function', 'window.__ffAdopt.sync 必须存在');
  const fireWin = (type, ev) => {
    const event = Object.assign({
      type,
      defaultPrevented: false,
      stopped: false,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this.stopped = true; },
    }, ev || {});
    for (const fn of winListeners[type] || []) fn(event);
    return event;
  };
  return { doc, win, posted, fireWin };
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

function dispatchDoc(doc, type, ev) {
  const event = Object.assign({
    type,
    target: doc.body,
    composedPath() { return [this.target]; },
    defaultPrevented: false,
    stopped: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this.stopped = true; },
  }, ev || {});
  for (const fn of doc._listeners[type] || []) fn(event);
  return event;
}

function menuHosts(doc) {
  return doc.documentElement.children.filter(
    (c) => c.getAttribute && c.getAttribute('data-ff-menu-host') === '1'
  );
}

function activeMenu(doc) {
  const hosts = menuHosts(doc);
  assert.strictEqual(hosts.length, 1, '应恰有一个临时菜单宿主');
  const shadow = hosts[0].shadowRoot;
  assert.ok(shadow, '菜单使用 closed shadow DOM');
  const panel = shadow.children.find((c) => c.className === 'ff-menu');
  assert.ok(panel, '应存在菜单面板');
  const btn = panel.children.find((c) => c.tagName === 'BUTTON');
  assert.ok(btn, '应存在菜单项按钮');
  return { host: hosts[0], panel, btn };
}

function syncBase(win, extra) {
  win.__ffAdopt.sync(Object.assign({
    itemId: 'cap_1',
    dark: false,
    labels: { add: '＋ 加入图库', added: '✓ 已加入图库' },
    images: { 'files/inline/a.png': 'available', 'files/inline/b.png': 'available' },
  }, extra || {}));
}

const good = makeImg('http://fullfold.localhost/cap_1/inline/a.png');
const otherItem = makeImg('http://fullfold.localhost/cap_2/inline/a.png');
const unknown = makeImg('http://fullfold.localhost/cap_1/inline/unknown.png');
const remote = makeImg('https://example.com/x.png');
const traversal = makeImg('http://fullfold.localhost/cap_1/../secret.png');
const relative = makeImg('', 'inline/b.png');
const images = [good, otherItem, unknown, remote, traversal, relative];

const { doc, win, posted, fireWin } = boot(images);
syncBase(win);

// 启动与同步后不创建任何 DOM：无持久按钮、宿主、悬停热区或覆盖层。
assert.strictEqual(doc.createElementCount, 0, '未右键前不得创建任何 DOM 元素');
assert.strictEqual(doc.documentElement.children.length, 1, '根节点下只能有原 body');
assert.strictEqual(doc.body.children.length, 0, '不得向正文插入任何元素');

// 白名单本地配图右键：创建一次性菜单、上报开态并阻止浏览器默认菜单。
let ev = dispatchContextMenu(doc, good, 123, 45);
assert.strictEqual(ev.defaultPrevented, true);
assert.strictEqual(ev.stopped, true);
let menu = activeMenu(doc);
assert.strictEqual(menu.btn.textContent, '＋ 加入图库');
assert.strictEqual(menu.btn.getAttribute('data-added'), '0');
assert.strictEqual(menu.panel.style.left, '123px');
assert.strictEqual(menu.panel.style.top, '45px');
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: true, itemId: 'cap_1', dest: 'files/inline/a.png' },
]);

// 菜单内 mousedown 不关闭；外部 mousedown 关闭并移除宿主、上报关闭。
dispatchDoc(doc, 'mousedown', { target: menu.host, composedPath: () => [menu.host] });
assert.strictEqual(menuHosts(doc).length, 1, '菜单内按下不关闭');
posted.length = 0;
dispatchDoc(doc, 'mousedown', { target: doc.body });
assert.strictEqual(menuHosts(doc).length, 0, '外部按下立即关闭并移除宿主');
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png' },
]);

// Esc 关闭并阻止继续传播。
posted.length = 0;
dispatchContextMenu(doc, relative, 10, 20);
menu = activeMenu(doc);
assert.strictEqual(menu.btn.textContent, '＋ 加入图库');
assert.strictEqual(menu.panel.style.left, '10px');
assert.strictEqual(menu.panel.style.top, '20px');
posted.length = 0;
let esc = dispatchDoc(doc, 'keydown', { key: 'Escape' });
assert.strictEqual(esc.defaultPrevented, true);
assert.strictEqual(esc.stopped, true);
assert.strictEqual(menuHosts(doc).length, 0, 'Esc 移除菜单');
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/b.png' },
]);

// 滚动 / 滚轮 / 失焦均关闭，避免菜单停在错位目标上。
for (const [kind, fire] of [
  ['scroll', () => dispatchDoc(doc, 'scroll')],
  ['wheel', () => fireWin('wheel')],
  ['blur', () => fireWin('blur')],
  ['resize', () => fireWin('resize')],
]) {
  posted.length = 0;
  dispatchContextMenu(doc, good, 50, 60);
  assert.strictEqual(menuHosts(doc).length, 1, `${kind} 前菜单存在`);
  fire();
  assert.strictEqual(menuHosts(doc).length, 0, `${kind} 必须关闭菜单`);
  assert.deepStrictEqual(posted[posted.length - 1], {
    type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png',
  });
}

// GPUI 侧 Esc 兜底：通过 window.__ffAdopt.close() 远程关闭并上报收口。
posted.length = 0;
dispatchContextMenu(doc, good, 50, 60);
assert.strictEqual(menuHosts(doc).length, 1);
posted.length = 0;
win.__ffAdopt.close();
assert.strictEqual(menuHosts(doc).length, 0);
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png' },
]);

// 同步白名单/切文：切文立即关闭菜单；同文状态更新菜单文案与主题。
posted.length = 0;
dispatchContextMenu(doc, good, 50, 60);
syncBase(win, {
  dark: true,
  images: { 'files/inline/a.png': 'gallery', 'files/inline/b.png': 'available' },
});
menu = activeMenu(doc);
assert.strictEqual(menu.btn.textContent, '✓ 已加入图库');
assert.strictEqual(menu.btn.getAttribute('data-added'), '1');
assert.strictEqual(menu.panel.getAttribute('data-dark'), '1');
posted.length = 0;
win.__ffAdopt.sync({ itemId: 'cap_2', images: { 'files/inline/a.png': 'available' } });
assert.strictEqual(menuHosts(doc).length, 0, '切文同步必须移除菜单');
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png' },
]);
syncBase(win);

// 点击菜单项：先移除菜单再上报入库目标，一次性消费。
posted.length = 0;
dispatchContextMenu(doc, good, 100, 120);
menu = activeMenu(doc);
posted.length = 0;
const clickEv = menu.btn.dispatch('click');
assert.strictEqual(clickEv.defaultPrevented, true);
assert.strictEqual(clickEv.stopped, true);
assert.strictEqual(menuHosts(doc).length, 0, '点击后菜单立即移除');
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png' },
  { type: 'adopt-image', itemId: 'cap_1', dest: 'files/inline/a.png' },
]);
// 已移除按钮再触发也不会重复上报。
posted.length = 0;
menu.btn.dispatch('click');
assert.deepStrictEqual(posted, []);

// 其他条目、未知图、远程图、路径穿越、非图片目标：不建菜单且保留普通右键。
for (const target of [otherItem, unknown, remote, traversal, doc.body]) {
  posted.length = 0;
  ev = dispatchContextMenu(doc, target);
  assert.strictEqual(ev.defaultPrevented, false, '普通右键不得被拦截');
  assert.strictEqual(ev.stopped, false);
  assert.deepStrictEqual(posted, []);
  assert.strictEqual(menuHosts(doc).length, 0);
}

// 有菜单时右键空白/非白名单图：关闭旧菜单并保留原生右键。
posted.length = 0;
dispatchContextMenu(doc, good, 50, 60);
assert.strictEqual(menuHosts(doc).length, 1);
posted.length = 0;
ev = dispatchContextMenu(doc, doc.body);
assert.strictEqual(ev.defaultPrevented, false);
assert.strictEqual(menuHosts(doc).length, 0);
assert.deepStrictEqual(posted, [
  { type: 'adopt-image-menu-state', open: false, itemId: 'cap_1', dest: 'files/inline/a.png' },
]);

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
  syncBase(selected.win);
  const selEv = dispatchContextMenu(selected.doc, good);
  assert.strictEqual(selEv.defaultPrevented, false, '选区状态右键保持原样');
  assert.deepStrictEqual(selected.posted, []);
  assert.strictEqual(menuHosts(selected.doc).length, 0);
}

console.log('adopt_image_dom_test: ok');
