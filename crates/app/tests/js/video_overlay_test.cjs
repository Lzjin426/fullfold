//! 视频放大灯箱页内 `#ffnote` 浮层的最小 DOM/JS 行为回归（真实执行播放页脚本）。
//! 覆盖浮层显隐、权威同步、增改删 IPC、错误保留、Esc/输入保护与前后台协议。
'use strict';
const fs = require('fs');
const path = require('path');
const vm = require('vm');
const assert = require('assert');

// 支持三种运行方式：
//   1) node --test crates/app/tests/js/video_overlay_test.cjs（默认读取同名 fixture）
//   2) node crates/app/tests/js/video_overlay_test.cjs <script_path>（Rust 测试传实际提取脚本）
//   3) FULLFOLD_VIDEO_PLAYER_JS=<script_path> node ...（自定义脚本）
function resolveScriptPath() {
  const arg = process.argv[2];
  if (arg && !arg.startsWith('-')) return arg;
  if (process.env.FULLFOLD_VIDEO_PLAYER_JS) return process.env.FULLFOLD_VIDEO_PLAYER_JS;
  return path.join(__dirname, 'video_overlay_player_fixture.js');
}
const scriptText = fs.readFileSync(resolveScriptPath(), 'utf8');
const messages = [];
const documentListeners = {};
const document = {
  activeElement: null,
  hidden: false,
  visibilityState: 'visible',
  addEventListener(type, fn) { (documentListeners[type] = documentListeners[type] || []).push(fn); },
};
const windowListeners = {};
const window = {
  innerHeight: 600,
  ipc: { postMessage(text) { messages.push(JSON.parse(text)); } },
  addEventListener(type, fn) { (windowListeners[type] = windowListeners[type] || []).push(fn); },
  requestAnimationFrame(fn) { fn(); return 1; },
};

function matchPart(el, part) {
  part = part.trim();
  if (!part) return false;
  if (part.startsWith('#')) return el.id === part.slice(1);
  if (part.startsWith('.')) return String(el.className || '').split(/\s+/).includes(part.slice(1));
  if (part === '[data-act]') return el.attributes['data-act'] != null;
  if (part === '[role=button]') return el.attributes.role === 'button';
  if (part === '[contenteditable=true]') return el.attributes.contenteditable === 'true';
  return String(el.tagName || '').toLowerCase() === part.toLowerCase();
}
class El {
  constructor(tag, id) {
    this.tagName = String(tag || 'div').toUpperCase();
    this.id = id || '';
    this.className = '';
    this.hidden = false;
    this.textContent = '';
    this.value = '';
    this.disabled = false;
    this.title = '';
    this.style = {};
    this.children = [];
    this.parent = null;
    this.attributes = {};
    this.listeners = {};
    this.isContentEditable = false;
  }
  get firstChild() { return this.children[0] || null; }
  appendChild(child) {
    child.parent = this;
    this.children.push(child);
    return child;
  }
  removeChild(child) {
    const ix = this.children.indexOf(child);
    if (ix >= 0) this.children.splice(ix, 1);
    child.parent = null;
    return child;
  }
  setAttribute(k, v) { this.attributes[k] = String(v); if (k === 'id') this.id = String(v); }
  getAttribute(k) { return this.attributes[k] != null ? this.attributes[k] : null; }
  addEventListener(type, fn) { (this.listeners[type] = this.listeners[type] || []).push(fn); }
  focus() { document.activeElement = this; }
  blur() { if (document.activeElement === this) document.activeElement = null; }
  setSelectionRange() {}
  closest(selector) {
    const parts = selector.split(',');
    for (let cur = this; cur; cur = cur.parent) {
      for (const part of parts) if (matchPart(cur, part)) return cur;
    }
    return null;
  }
  click() { dispatch(this, 'click', {}); }
  addEventListenerOnce() {}
}
function makeEvent(target, props) {
  return Object.assign({
    target,
    defaultPrevented: false,
    stopped: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this.stopped = true; },
  }, props || {});
}
function invoke(el, type, ev) {
  for (const fn of (el.listeners[type] || []).slice()) fn(ev);
}
function emitWindow(type, ev) {
  for (const fn of (windowListeners[type] || []).slice()) fn(ev);
}
function emitDocument(type, ev) {
  for (const fn of (documentListeners[type] || []).slice()) fn(ev);
}
function dispatch(target, type, props) {
  const ev = makeEvent(target, props);
  invoke(target, type, ev);
  for (let cur = target.parent; cur && !ev.stopped; cur = cur.parent) invoke(cur, type, ev);
  if (!ev.stopped) for (const fn of (windowListeners[type] || []).slice()) fn(ev);
  return ev;
}

const video = new El('video', 'v');
Object.assign(video, {
  currentTime: 2.4, duration: 10, paused: true, ended: false, readyState: 1,
  volume: 1, muted: false, playbackRate: 1, videoWidth: 640, videoHeight: 360,
  clientWidth: 640, clientHeight: 360, playCalls: 0, pauseCalls: 0,
  play() {
    this.playCalls += 1;
    const wasPaused = this.paused;
    this.paused = false;
    this.ended = false;
    if (wasPaused) invoke(this, 'play', makeEvent(this, {}));
    return Promise.resolve();
  },
  pause() {
    this.pauseCalls += 1;
    const wasPlaying = !this.paused;
    this.paused = true;
    if (wasPlaying) invoke(this, 'pause', makeEvent(this, {}));
  },
  getBoundingClientRect() { return { top: 0, left: 0, width: 640, height: 360 }; },
});
const wrap = new El('div', 'wrap');
const err = new El('div', 'err');
const ids = {};
for (const id of [
  'ffnote', 'ffnote-card', 'ffnote-title', 'ffnote-count', 'ffnote-close',
  'ffnote-list', 'ffnote-empty', 'ffnote-msg', 'ffnote-editor', 'ffnote-editor-meta',
  'ffnote-input', 'ffnote-error', 'ffnote-counter', 'ffnote-cancel', 'ffnote-save', 'ffnote-add',
]) ids[id] = new El(id === 'ffnote-input' ? 'textarea' : 'div', id);
const note = ids.ffnote;
const card = ids['ffnote-card'];
card.appendChild(ids['ffnote-title']); card.appendChild(ids['ffnote-count']);
card.appendChild(ids['ffnote-close']); card.appendChild(ids['ffnote-list']);
card.appendChild(ids['ffnote-empty']); card.appendChild(ids['ffnote-msg']);
card.appendChild(ids['ffnote-editor']); card.appendChild(ids['ffnote-add']);
ids['ffnote-editor'].appendChild(ids['ffnote-editor-meta']); ids['ffnote-editor'].appendChild(ids['ffnote-input']);
ids['ffnote-editor'].appendChild(ids['ffnote-error']); ids['ffnote-editor'].appendChild(ids['ffnote-counter']);
ids['ffnote-editor'].appendChild(ids['ffnote-cancel']); ids['ffnote-editor'].appendChild(ids['ffnote-save']);
note.appendChild(card);
note.hidden = true;
for (const id of ['ffnote-close', 'ffnote-cancel', 'ffnote-save', 'ffnote-add']) ids[id].setAttribute('role', 'button');
ids['ffnote-editor'].hidden = true;
ids['ffnote-empty'].hidden = true;
ids['ffnote-msg'].hidden = true;
ids['ffnote-error'].hidden = true;

document.getElementById = (id) => {
  const fixed = { v: video, wrap, err }[id] || ids[id];
  if (fixed) return fixed;
  return null;
};
document.createElement = (tag) => new El(tag);

vm.runInNewContext(scriptText, {
  window, document, console, Math, JSON, Date, Array, String, Number, Object,
  parseInt, parseFloat, isFinite, setTimeout, clearTimeout,
});

function last(type) { for (let i = messages.length - 1; i >= 0; i--) if (messages[i].type === type) return messages[i]; return null; }
function ofType(type) { return messages.filter((m) => m.type === type); }
function payload(notes) {
  return {
    theme: 'dark', selected: notes.length ? notes[0].id : null, notes,
    total_count: notes.length, max_chars: 800, max_notes: 200, draft: null,
    labels: {
      title: '视频笔记', empty: '还没有标注', add: '记下当前画面', continue: '继续编辑草稿',
      edit: '编辑', delete: '删除', close: '关闭', save: '保存', cancel: '取消',
      placeholder: '记下这一刻…', missing: '标注已不存在',
    },
  };
}
const n1 = { id: 'mn_1', at_ms: 1200, at: '0:01.2', text: '第一条' };
window.__ffNoteSync(payload([n1]), 7);
window.__ffVideoCmd('overlay:1');
assert.strictEqual(note.hidden, false, 'overlay:1 显示浮层');
assert.strictEqual(document.activeElement, note, '打开浮层先聚焦面板容器');
assert.strictEqual(ids['ffnote-title'].textContent, '视频笔记');
assert.strictEqual(ids['ffnote-list'].children.length, 1);
assert.strictEqual(ids['ffnote-list'].children[0].children[1].textContent, '第一条');
assert.strictEqual(ids['ffnote-count'].textContent, '1/200');
assert.ok(messages.some((m) => m.type === 'video-ready'));

// 生成旧代次同步/结果必须忽略，不能串到新页面。
const beforeOld = ids['ffnote-title'].textContent;
window.__ffNoteSync(payload([]), 6);
assert.strictEqual(ids['ffnote-list'].children.length, 1, '旧代次同步忽略');
window.__ffNoteResult('op_unknown', true, '', 6);
assert.strictEqual(ids['ffnote-title'].textContent, beforeOld);

// 新增：暂停视频、取当前毫秒、输入不静默截断（超过 800 字仍原样上报由宿主校验）。
messages.length = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(ids['ffnote-editor'].hidden, false);
assert.strictEqual(video.pauseCalls, 1, '新增前暂停视频');
assert.strictEqual(last('video-note-editing').editing, true);
assert.strictEqual(document.activeElement, ids['ffnote-input']);
const longText = '字'.repeat(801);
ids['ffnote-input'].value = longText;
dispatch(ids['ffnote-input'], 'input', {});
ids['ffnote-save'].click();
const add = last('video-note-add');
assert.ok(add && add.op_id && add.at_ms === 2400, '新增 IPC 带操作号与当前时间');
assert.strictEqual(add.text, longText, '不得用 maxlength 静默截断');
assert.strictEqual(add.generation, 7);

// 保存失败：保留编辑器与完整文本并显示明确错误；成功后才收起。
window.__ffNoteResult(add.op_id, false, '标注不能超过 800 字', 7);
assert.strictEqual(ids['ffnote-editor'].hidden, false);
assert.strictEqual(ids['ffnote-input'].value, longText);
assert.strictEqual(ids['ffnote-error'].hidden, false);
assert.ok(ids['ffnote-error'].textContent.includes('800'));
ids['ffnote-save'].click();
const retried = last('video-note-add');
assert.ok(retried && retried.op_id !== add.op_id, '失败后重试必须生成新操作号并保留原文');
assert.strictEqual(retried.text, longText);
window.__ffNoteResult(retried.op_id, true, '', 7);
assert.strictEqual(ids['ffnote-editor'].hidden, true, '成功后收起编辑框');
assert.strictEqual(last('video-note-editing').editing, false);

// 权威回填：新列表生效；编辑走 update；删除不乐观移除，等权威回填。
window.__ffNoteSync(payload([n1, { id: 'mn_2', at_ms: 3000, at: '0:03.0', text: '第二条' }]), 7);
assert.strictEqual(ids['ffnote-list'].children.length, 2);
const editBtn = ids['ffnote-list'].children[1].children[0].children[2];
messages.length = 0;
editBtn.click();
assert.strictEqual(ids['ffnote-input'].value, '第二条');
ids['ffnote-input'].value = '改好了';
ids['ffnote-save'].click();
const upd = last('video-note-update');
assert.ok(upd && upd.note_id === 'mn_2' && upd.text === '改好了');
window.__ffNoteResult(upd.op_id, true, '', 7);
messages.length = 0;
const delBtn = ids['ffnote-list'].children[0].children[0].children[3];
delBtn.click();
const del = last('video-note-delete');
assert.ok(del && del.note_id === 'mn_1');
assert.strictEqual(ids['ffnote-list'].children.length, 2, '删除不得乐观移除');
window.__ffNoteResult(del.op_id, true, '', 7);
window.__ffNoteSync(payload([{ id: 'mn_2', at_ms: 3000, at: '0:03.0', text: '改好了' }]), 7);
assert.strictEqual(ids['ffnote-list'].children.length, 1);

// 输入态：空格/m/Esc 不得被播放器快捷键劫持；Esc 只收编辑框并保留草稿。
messages.length = 0;
window.__ffVideoCmd('overlay:add');
ids['ffnote-input'].value = '半截草稿';
const playBefore = video.playCalls;
const muteBefore = video.muted;
dispatch(ids['ffnote-input'], 'keydown', { key: ' ', ctrlKey: false, metaKey: false, isComposing: false });
dispatch(ids['ffnote-input'], 'keydown', { key: 'm', ctrlKey: false, metaKey: false, isComposing: false });
assert.strictEqual(video.playCalls, playBefore, '输入空格不得触发播放');
assert.strictEqual(video.muted, muteBefore, '输入 m 不得静音');
messages.length = 0;
dispatch(ids['ffnote-input'], 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
assert.strictEqual(ids['ffnote-editor'].hidden, true);
assert.ok(last('video-note-stash') && last('video-note-stash').text === '半截草稿');
assert.strictEqual(ofType('video-close-lightbox').length, 0, 'Esc 只收编辑框，不关灯箱');
assert.strictEqual(note.hidden, false, '浮层保持打开');

// 非编辑态 Esc 只请求关闭浮层（绝不发关灯箱命令）。
messages.length = 0;
dispatch(note, 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
assert.ok(last('video-note-close'), 'Esc 关闭浮层');
assert.strictEqual(ofType('video-close-lightbox').length, 0);

// 非编辑态空格仍可转发播放器快捷键（不误吞普通播放控制）。
messages.length = 0;
video.playCalls = 0; video.paused = true;
dispatch(note, 'keydown', { key: ' ', ctrlKey: false, metaKey: false, isComposing: false });
assert.strictEqual(video.playCalls, 1, '浮层非编辑态空格仍可播放/暂停');

// 宿主关闭浮层时隐藏并归还焦点（页面侧失焦）。
note.focus();
window.__ffVideoCmd('overlay:0');
assert.strictEqual(note.hidden, true);
assert.strictEqual(document.activeElement, null);

// ---- 滚轮：浮层内列表/输入框走原生滚动，不 preventDefault 也不上报 video-scroll；浮层外维持原规则 ----
const n2 = { id: 'mn_2', at_ms: 3000, at: '0:03.0', text: '第二条' };
window.__ffNoteSync(payload([n1, n2]), 7);
window.__ffVideoCmd('overlay:1');
assert.strictEqual(note.hidden, false);
messages.length = 0;
let wheelPrevented = 0;
const insideList = dispatch(ids['ffnote-list'], 'wheel', {
  deltaY: 100, deltaMode: 0, ctrlKey: false, preventDefault() { wheelPrevented += 1; this.defaultPrevented = true; },
});
assert.strictEqual(insideList.defaultPrevented, false, '浮层列表滚轮不得被全局阻止');
assert.strictEqual(wheelPrevented, 0);
assert.strictEqual(ofType('video-scroll').length, 0, '浮层内滚轮不得上报宿主滚动');
const insideInput = dispatch(ids['ffnote-input'], 'wheel', {
  deltaY: 40, deltaMode: 0, ctrlKey: false, preventDefault() { wheelPrevented += 1; this.defaultPrevented = true; },
});
assert.strictEqual(insideInput.defaultPrevented, false, '浮层输入框滚轮必须原生滚动');
assert.strictEqual(wheelPrevented, 0);
assert.strictEqual(ofType('video-scroll').length, 0);
wheelPrevented = 0;
messages.length = 0;
const outsideVideo = dispatch(video, 'wheel', {
  deltaY: 100, deltaMode: 0, ctrlKey: false, preventDefault() { wheelPrevented += 1; this.defaultPrevented = true; },
});
assert.strictEqual(outsideVideo.defaultPrevented, true, '浮层外视频区域滚轮仍应阻止默认滚动');
assert.strictEqual(wheelPrevented, 1);
assert.strictEqual(ofType('video-scroll').length, 1, '浮层外滚轮仍回传 video-scroll');

// ---- 草稿优先与取消/继续草稿语义（对齐 GPUI media_notes_edit_note，且编辑/继续草稿先暂停视频）----
window.__ffNoteSync(payload([n1, n2]), 7);
function editButtonFor(id) {
  const item = [...ids['ffnote-list'].children].find((el) => el.getAttribute('data-id') === id);
  assert.ok(item, '应渲染记录 ' + id);
  return item.children[0].children[2];
}
messages.length = 0;
video.pauseCalls = 0;
editButtonFor('mn_1').click();
assert.strictEqual(video.pauseCalls, 1, '编辑已有标注前必须暂停视频');
assert.strictEqual(ids['ffnote-input'].value, '第一条');
ids['ffnote-input'].value = 'A 新文字';
dispatch(ids['ffnote-input'], 'input', {});
dispatch(ids['ffnote-input'], 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
assert.strictEqual(ids['ffnote-editor'].hidden, true);
assert.ok(last('video-note-stash').text === 'A 新文字' && last('video-note-stash').note_id === 'mn_1');
// 点击 A 自己的编辑图标也必须继续草稿文本（不能回退到权威旧文本）。
const pauseBeforeSameDraft = video.pauseCalls;
editButtonFor('mn_1').click();
assert.strictEqual(ids['ffnote-input'].value, 'A 新文字', '点击原记录编辑也必须继续既有草稿');
assert.strictEqual(video.pauseCalls, pauseBeforeSameDraft + 1);
dispatch(ids['ffnote-input'], 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
assert.strictEqual(ids['ffnote-editor'].hidden, true);
// 第一次点击只提示旧稿时间；确认后编辑 B，取消 B 时找回 A。
const pauseBeforeDraftResume = video.pauseCalls;
editButtonFor('mn_2').click();
assert.strictEqual(ids['ffnote-editor'].hidden, true);
assert.strictEqual(video.pauseCalls, pauseBeforeDraftResume);
editButtonFor('mn_2').click();
assert.strictEqual(ids['ffnote-input'].value, '第二条');
assert.strictEqual(video.pauseCalls, pauseBeforeDraftResume + 1);
messages.length = 0;
dispatch(ids['ffnote-input'], 'keydown', { key:'Enter', ctrlKey:true, isComposing:true });
assert.strictEqual(ofType('video-note-update').length, 0);
ids['ffnote-cancel'].click();
assert.strictEqual(last('video-note-stash').text, 'A 新文字');
assert.strictEqual(last('video-note-stash').note_id, 'mn_1');
editButtonFor('mn_1').click();
assert.strictEqual(ids['ffnote-input'].value, 'A 新文字');
ids['ffnote-cancel'].click();
assert.strictEqual(ids['ffnote-editor'].hidden, true);
// 草稿清空后再点 B 才载入 B 的权威文本；继续草稿入口同样先暂停。
editButtonFor('mn_2').click();
assert.strictEqual(ids['ffnote-input'].value, '第二条');
ids['ffnote-cancel'].click();
messages.length = 0;
const pauseBeforeAdd = video.pauseCalls;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(video.pauseCalls, pauseBeforeAdd + 1);
ids['ffnote-input'].value = '新增草稿';
dispatch(ids['ffnote-input'], 'input', {});
dispatch(ids['ffnote-input'], 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
messages.length = 0;
const pauseBeforeContinue = video.pauseCalls;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(ids['ffnote-input'].value, '新增草稿', '继续编辑草稿必须保留草稿文字');
assert.strictEqual(video.pauseCalls, pauseBeforeContinue + 1, '继续编辑草稿前必须暂停视频');
ids['ffnote-cancel'].click();

// ---- 浮层失去焦点/隐藏/卸载时同步冲刷暂存（只 set value 不走 input 事件也要兜底）----
window.__ffVideoCmd('overlay:add');
ids['ffnote-input'].value = '失焦草稿';
messages.length = 0;
dispatch(ids['ffnote-input'], 'blur', {});
assert.ok(ofType('video-note-stash').some((m) => m.text === '失焦草稿'), 'blur 必须冲刷暂存');
ids['ffnote-input'].value = '隐藏草稿';
messages.length = 0;
document.hidden = true;
document.visibilityState = 'hidden';
emitDocument('visibilitychange', {});
assert.ok(ofType('video-note-stash').some((m) => m.text === '隐藏草稿'), 'visibilitychange 隐藏必须冲刷暂存');
document.hidden = false;
document.visibilityState = 'visible';
ids['ffnote-input'].value = '卸载草稿';
messages.length = 0;
emitWindow('pagehide', {});
assert.ok(ofType('video-note-stash').some((m) => m.text === '卸载草稿'), 'pagehide 必须冲刷暂存');
messages.length = 0;
emitWindow('beforeunload', {});
assert.ok(ofType('video-note-stash').some((m) => m.text === '卸载草稿'), 'beforeunload 必须冲刷暂存');
ids['ffnote-cancel'].click();

// ---- 冲刷握手：overlay:flush:<id> 带出当前编辑输入与待保存态 ----
messages.length = 0;
window.__ffVideoCmd('overlay:add');
ids['ffnote-input'].value = '冲刷文字';
dispatch(ids['ffnote-input'], 'input', {});
messages.length = 0;
window.__ffVideoCmd('overlay:flush:31');
let flush = last('video-note-flush');
assert.ok(flush, 'overlay:flush 必须返回 video-note-flush');
assert.strictEqual(flush.flush_id, 31);
assert.strictEqual(flush.editing, true);
assert.strictEqual(flush.pending_save, false);
assert.strictEqual(flush.text, '冲刷文字');
assert.strictEqual(flush.generation, 7);
ids['ffnote-save'].click();
const flushAdd = last('video-note-add');
messages.length = 0;
window.__ffVideoCmd('overlay:flush:32');
flush = last('video-note-flush');
assert.ok(flush && flush.flush_id === 32);
assert.strictEqual(flush.editing, true);
assert.strictEqual(flush.pending_save, true, '保存进行中必须回传 pending_save 避免宿主重复暂存');
window.__ffNoteResult(flushAdd.op_id, true, '', 7);
assert.strictEqual(ids['ffnote-editor'].hidden, true);
ids['ffnote-add'].focus();

// ---- Esc 优先级：浮层打开但焦点在浮层外（body/video）时只关浮层，第二次才关灯箱 ----
window.__ffNoteSync(payload([n1, n2]), 7);
window.__ffVideoCmd('overlay:1');
assert.strictEqual(note.hidden, false);
video.focus();
messages.length = 0;
const escOutside = makeEvent(video, { key: 'Escape', ctrlKey: false, metaKey: false, altKey: false, isComposing: false });
emitWindow('keydown', escOutside);
assert.strictEqual(escOutside.defaultPrevented, true);
assert.ok(last('video-note-close'), '焦点在浮层外按 Esc 也必须先关浮层');
assert.strictEqual(ofType('video-close-lightbox').length, 0, '第一次 Esc 不得关闭灯箱');
window.__ffVideoCmd('overlay:0');
assert.strictEqual(note.hidden, true);
messages.length = 0;
const escSecond = makeEvent(video, { key: 'Escape', ctrlKey: false, metaKey: false, altKey: false, isComposing: false });
emitWindow('keydown', escSecond);
assert.strictEqual(ofType('video-close-lightbox').length, 1, '浮层未打开时 Esc 才关闭灯箱');
// 焦点在浮层外但编辑器开着：Esc 只收起编辑器并暂存，不关浮层/灯箱。
window.__ffVideoCmd('overlay:1');
window.__ffVideoCmd('overlay:add');
ids['ffnote-input'].value = '编辑中';
dispatch(ids['ffnote-input'], 'input', {});
video.focus();
messages.length = 0;
emitWindow('keydown', makeEvent(video, { key: 'Escape', ctrlKey: false, metaKey: false, altKey: false, isComposing: false }));
assert.strictEqual(ids['ffnote-editor'].hidden, true, '浮层外 Esc 先收编辑框');
assert.strictEqual(note.hidden, false, '仍保持浮层打开');
assert.strictEqual(ofType('video-note-close').length, 0);
assert.strictEqual(ofType('video-close-lightbox').length, 0);
assert.ok(ofType('video-note-stash').some((m) => m.text === '编辑中'));


// ---- 标注编辑自动暂停/恢复：只恢复“因编辑自动暂停且用户未手动改状态”的播放 ----
function closeOverlayForReset() {
  window.__ffVideoCmd('overlay:0');
  assert.strictEqual(note.hidden, true, '重置前应关闭浮层');
}
function openOverlayForTest() {
  window.__ffNoteSync(payload([n1, n2]), 7);
  window.__ffVideoCmd('overlay:1');
  assert.strictEqual(note.hidden, false, '浮层应打开');
}

// 1) 播放中进入新增：自动暂停并打标；保存失败留在编辑保留标记；保存成功自动恢复一次。
closeOverlayForReset();
openOverlayForTest();
video.paused = false; video.ended = false; video.playCalls = 0; video.pauseCalls = 0;
messages.length = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(ids['ffnote-editor'].hidden, false);
assert.strictEqual(video.paused, true, '进入新增编辑必须暂停播放中的视频');
assert.strictEqual(video.pauseCalls, 1);
assert.strictEqual(window.__ffNoteState().pausedForEdit, true, '自动暂停必须打标');
ids['ffnote-input'].value = '自动暂停后保存';
ids['ffnote-save'].click();
const autoAdd1 = last('video-note-add');
window.__ffNoteResult(autoAdd1.op_id, false, '模拟保存失败', 7);
assert.strictEqual(ids['ffnote-editor'].hidden, false, '保存失败留在编辑态');
assert.strictEqual(video.paused, true, '保存失败保持暂停');
assert.strictEqual(video.playCalls, 0, '保存失败不得提前恢复播放');
assert.strictEqual(window.__ffNoteState().pausedForEdit, true, '保存失败必须保留自动暂停标记');
ids['ffnote-save'].click();
const autoAdd2 = last('video-note-add');
window.__ffNoteResult(autoAdd2.op_id, true, '', 7);
assert.strictEqual(ids['ffnote-editor'].hidden, true);
assert.strictEqual(video.paused, false, '保存成功应自动恢复播放');
assert.strictEqual(video.playCalls, 1, '只能恢复一次');
assert.strictEqual(window.__ffNoteState().pausedForEdit, false, '恢复后清除标记');

// 2) 原本手动暂停：编辑不打标，取消/关闭浮层都绝不强制播放。
closeOverlayForReset();
openOverlayForTest();
video.paused = true; video.ended = false; video.playCalls = 0; video.pauseCalls = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(video.paused, true);
assert.strictEqual(video.pauseCalls, 1);
assert.strictEqual(window.__ffNoteState().pausedForEdit, false, '原本已暂停不得打自动暂停标');
ids['ffnote-input'].value = '原本暂停后取消';
ids['ffnote-cancel'].click();
assert.strictEqual(ids['ffnote-editor'].hidden, true);
assert.strictEqual(video.paused, true, '取消编辑后保持暂停');
assert.strictEqual(video.playCalls, 0, '原本暂停的视频绝不能被强制播放');
// 关闭浮层路径同样不强制播放。
window.__ffVideoCmd('overlay:add');
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
ids['ffnote-input'].value = '原本暂停后关浮层';
window.__ffVideoCmd('overlay:0');
assert.strictEqual(note.hidden, true);
assert.strictEqual(video.paused, true);
assert.strictEqual(video.playCalls, 0, '关闭浮层也不得强制播放原本暂停的视频');

// 3) 编辑中用户手动播放/暂停会清标记，退出编辑不再自动改变播放状态。
closeOverlayForReset();
openOverlayForTest();
video.paused = false; video.ended = false; video.playCalls = 0; video.pauseCalls = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(video.paused, true);
assert.strictEqual(window.__ffNoteState().pausedForEdit, true);
window.__ffVideoCmd('toggle');
assert.strictEqual(video.paused, false, '编辑中允许用户手动播放');
assert.strictEqual(video.playCalls, 1);
assert.strictEqual(window.__ffNoteState().pausedForEdit, false, '手动播放必须清自动暂停标记');
ids['ffnote-input'].value = '编辑中手动播放';
ids['ffnote-save'].click();
const manualPlaySave = last('video-note-add');
window.__ffNoteResult(manualPlaySave.op_id, true, '', 7);
assert.strictEqual(video.paused, false);
assert.strictEqual(video.playCalls, 1, '退出编辑不得多播放一次');
// 手动播放后再手动暂停：退出编辑不得恢复。
closeOverlayForReset();
openOverlayForTest();
video.paused = false; video.ended = false; video.playCalls = 0; video.pauseCalls = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(window.__ffNoteState().pausedForEdit, true);
window.__ffVideoCmd('toggle');
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
window.__ffVideoCmd('pause');
assert.strictEqual(video.paused, true);
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
ids['ffnote-input'].value = '编辑中手动暂停';
ids['ffnote-save'].click();
const manualPauseSave = last('video-note-add');
window.__ffNoteResult(manualPauseSave.op_id, true, '', 7);
assert.strictEqual(video.paused, true, '用户手动暂停后退出编辑保持暂停');
assert.strictEqual(video.playCalls, 1, '不得自动恢复播放');

// 4) 编辑中聚焦输入框且视频正在播放：自动暂停并打标，退出后恢复。
closeOverlayForReset();
openOverlayForTest();
video.paused = true; video.ended = false; video.playCalls = 0; video.pauseCalls = 0;
window.__ffVideoCmd('overlay:add'); // 原本暂停，不打标
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
video.play(); // 编辑中用户手动播放
assert.strictEqual(video.paused, false);
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
dispatch(ids['ffnote-input'], 'focus', {});
assert.strictEqual(video.paused, true, '编辑中聚焦输入框应暂停正在播放的视频');
assert.strictEqual(window.__ffNoteState().pausedForEdit, true, '聚焦输入框触发的暂停要打标');
assert.strictEqual(video.playCalls, 1);
ids['ffnote-input'].value = '聚焦自动暂停';
ids['ffnote-save'].click();
const focusSave = last('video-note-add');
window.__ffNoteResult(focusSave.op_id, true, '', 7);
assert.strictEqual(video.paused, false);
assert.strictEqual(video.playCalls, 2, '退出编辑恢复一次播放');
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);

// 5) 多轮进入/退出：新增/编辑/关闭浮层均能按规则恢复且不叠加播放。
closeOverlayForReset();
openOverlayForTest();
video.paused = false; video.ended = false; video.playCalls = 0;
for (let round = 0; round < 2; round++) {
  window.__ffVideoCmd('overlay:add');
  assert.strictEqual(video.paused, true);
  assert.strictEqual(window.__ffNoteState().pausedForEdit, true);
  dispatch(ids['ffnote-input'], 'keydown', { key: 'Escape', ctrlKey: false, metaKey: false, isComposing: false });
  assert.strictEqual(ids['ffnote-editor'].hidden, true);
  assert.strictEqual(video.paused, false, 'Esc 退出编辑应恢复播放');
  assert.strictEqual(window.__ffNoteState().pausedForEdit, false);
}
assert.strictEqual(video.playCalls, 2, '两轮编辑各恢复一次');
// 关闭浮层（编辑中）同样恢复一次。
window.__ffVideoCmd('overlay:add');
assert.strictEqual(video.paused, true);
assert.strictEqual(window.__ffNoteState().pausedForEdit, true);
ids['ffnote-input'].value = '关浮层草稿';
window.__ffVideoCmd('overlay:0');
assert.strictEqual(note.hidden, true);
assert.strictEqual(video.paused, false, '编辑中关闭浮层回观看应恢复播放');
assert.strictEqual(video.playCalls, 3);
assert.strictEqual(window.__ffNoteState().pausedForEdit, false);

// 6) 关闭视频灯箱的 teardown：冲刷草稿/收起编辑，但绝不自动恢复播放。
openOverlayForTest();
video.paused = false; video.ended = false; video.playCalls = 0;
window.__ffVideoCmd('overlay:add');
assert.strictEqual(video.paused, true);
assert.strictEqual(window.__ffNoteState().pausedForEdit, true);
ids['ffnote-input'].value = '灯箱关闭草稿';
dispatch(ids['ffnote-input'], 'input', {});
messages.length = 0;
window.__ffVideoCmd('overlay:teardown');
assert.strictEqual(note.hidden, true, 'teardown 关闭浮层');
assert.strictEqual(ids['ffnote-editor'].hidden, true, 'teardown 收起编辑框');
assert.strictEqual(video.paused, true, 'teardown 不得恢复播放');
assert.strictEqual(video.playCalls, 0, '灯箱销毁后绝不自动 play');
assert.strictEqual(window.__ffNoteState().pausedForEdit, false, 'teardown 必须清标记');
assert.ok(ofType('video-note-stash').some((m) => m.text === '灯箱关闭草稿'), 'teardown 仍须暂存草稿');
assert.ok(ofType('video-note-editing').some((m) => m.editing === false), 'teardown 上报编辑结束');
