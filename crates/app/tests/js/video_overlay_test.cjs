//! 视频放大灯箱页内 `#ffnote` 浮层的最小 DOM/JS 行为回归（真实执行播放页脚本）。
//! 覆盖浮层显隐、权威同步、增改删 IPC、错误保留、Esc/输入保护与前后台协议。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');
const messages = [];
const document = { activeElement: null };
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
  play() { this.playCalls += 1; this.paused = false; this.ended = false; return Promise.resolve(); },
  pause() { this.pauseCalls += 1; this.paused = true; },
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
