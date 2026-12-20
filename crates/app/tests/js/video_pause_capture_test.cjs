//! 视频暂停捕获专用 ACK 的最小 JS 行为回归（真实执行播放页脚本）：
//! 已暂停/真实 0 秒也必须立即回传精确 currentTime；普通 progress 不冒充 ACK。
'use strict';
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');

const scriptText = fs.readFileSync(process.argv[2], 'utf8');
const messages = [];
const winListeners = {};
const vListeners = {};

const v = {
  style: {},
  clientWidth: 640,
  clientHeight: 360,
  currentTime: 0,
  duration: 5,
  paused: true,
  ended: false,
  readyState: 1,
  volume: 1,
  muted: false,
  playbackRate: 1,
  videoWidth: 640,
  videoHeight: 360,
  pauseCalls: 0,
  addEventListener(type, fn) { (vListeners[type] = vListeners[type] || []).push(fn); },
  play() { this.paused = false; this.ended = false; return Promise.resolve(); },
  pause() {
    this.pauseCalls += 1;
    const wasPaused = this.paused;
    this.paused = true;
    // 真实浏览器仅在播放中调用 pause() 时派发 pause 事件；已暂停时调用不会派生 progress。
    if (!wasPaused) dispatch(vListeners, 'pause');
  },
  getBoundingClientRect() { return { top: 0, left: 0, width: 640, height: 360 }; },
};
function dispatch(map, type, ev) {
  for (const fn of map[type] || []) fn(Object.assign({ type, preventDefault() {} }, ev || {}));
}
const stub = () => ({ style: {}, addEventListener() {}, getBoundingClientRect() { return { top: 0, left: 0, width: 640, height: 360 }; } });
const document = {
  getElementById(id) { return id === 'v' ? v : stub(); },
  fullscreenElement: null,
  activeElement: null,
};
const window = {
  innerHeight: 600,
  ipc: { postMessage(text) { messages.push(JSON.parse(text)); } },
  addEventListener(type, fn) { (winListeners[type] = winListeners[type] || []).push(fn); },
  requestAnimationFrame(fn) { fn(); return 1; },
};
vm.runInNewContext(scriptText, { window, document, isFinite, Math, JSON, parseFloat, console });

function pausedAcks() { return messages.filter((m) => m.type === 'video-paused'); }

// 脚本完整执行后立即发出带 video_id/generation 的就绪信号。
const ready = messages.filter((m) => m.type === 'video-ready');
assert.strictEqual(ready.length, 1, '脚本加载完成必须发出一次 video-ready');
assert.strictEqual(ready[0].video_id, 'v1');
assert.strictEqual(ready[0].generation, 7);
assert.ok(typeof window.__ffVideoCmd === 'function', '就绪时命令桥必须可用');

// 已暂停且位于真实 0 秒：仍必须收到专用 ACK，capture_id 与 video_id/generation 精确绑定。
v.paused = true;
v.ended = false;
v.currentTime = 0;
messages.length = 0;
v.pauseCalls = 0;
window.__ffVideoCmd('pausecap:41');
let acks = pausedAcks();
assert.strictEqual(acks.length, 1, '已暂停时 pausecap 也必须立即回 ACK');
assert.strictEqual(acks[0].capture_id, 41);
assert.strictEqual(acks[0].sec, 0, '真实零点必须保留为 0，不得被当成缺失值');
assert.strictEqual(acks[0].video_id, 'v1');
assert.strictEqual(acks[0].generation, 7);

// 播放中位于 1.25 秒：暂停并回传精确秒数与请求号。
v.paused = false;
v.currentTime = 1.25;
messages.length = 0;
v.pauseCalls = 0;
window.__ffVideoCmd('pausecap:42');
acks = pausedAcks();
assert.strictEqual(acks.length, 1);
assert.strictEqual(acks[0].capture_id, 42);
assert.strictEqual(acks[0].sec, 1.25);
assert.strictEqual(v.paused, true);
assert.strictEqual(v.pauseCalls, 1);

// 普通进度/跳转/旧 pausecap 命令不会产生新的视频暂停 ACK。
messages.length = 0;
v.paused = false;
v.currentTime = 0.5;
dispatch(vListeners, 'timeupdate');
dispatch(vListeners, 'seeked');
window.__ffVideoCmd('pause');
window.__ffVideoCmd('pausecap:abc');
assert.strictEqual(pausedAcks().length, 0, '普通 progress 或非法命令不得冒充暂停 ACK');


// 指针停在视频区域滚动：wheel 必须转成 video-scroll 回传宿主并阻止页面默认滚动；
// 同一轮只作为滚动增量，不触发暂停/重载命令。
messages.length = 0;
let prevented = 0;
dispatch(winListeners, 'wheel', { deltaY: 100, deltaMode: 0, ctrlKey: false, preventDefault() { prevented += 1; } });
let scrolls = messages.filter((m) => m.type === 'video-scroll');
assert.strictEqual(scrolls.length, 1, '滚轮必须立即回传 video-scroll');
assert.strictEqual(scrolls[0].dy, 100);
assert.strictEqual(scrolls[0].video_id, 'v1');
assert.strictEqual(prevented, 1, '视频页必须阻止默认滚动');
assert.strictEqual(pausedAcks().length, 0, '滚动不得触发暂停');

// 行滚动模式（deltaMode=1）换算为像素；Ctrl+滚轮（缩放）不劫持。
messages.length = 0;
prevented = 0;
dispatch(winListeners, 'wheel', { deltaY: 2, deltaMode: 1, ctrlKey: false, preventDefault() { prevented += 1; } });
scrolls = messages.filter((m) => m.type === 'video-scroll');
assert.strictEqual(scrolls.length, 1);
assert.strictEqual(scrolls[0].dy, 66, '行滚动模式需按行高换算');
messages.length = 0;
prevented = 0;
dispatch(winListeners, 'wheel', { deltaY: 50, deltaMode: 0, ctrlKey: true, preventDefault() { prevented += 1; } });
assert.strictEqual(messages.filter((m) => m.type === 'video-scroll').length, 0, 'Ctrl+滚轮不得被劫持');
assert.strictEqual(prevented, 0);

// 超大单次滚动增量限幅，避免异常输入。
messages.length = 0;
dispatch(winListeners, 'wheel', { deltaY: 5000, deltaMode: 0, ctrlKey: false, preventDefault() {} });
scrolls = messages.filter((m) => m.type === 'video-scroll');
assert.strictEqual(scrolls[0].dy, 600);

// 容器比例贴合真实视频比例时用 fill 消除 contain 底色细线；极端比例仍 contain 不裁切。
v.videoWidth = 640;
v.videoHeight = 360;
v.clientWidth = 640;
v.clientHeight = 359;
dispatch(winListeners, 'resize');
assert.strictEqual(v.style.objectFit, 'fill', '亚像素比例差必须铺满避免底色线');
v.clientWidth = 640;
v.clientHeight = 480;
dispatch(winListeners, 'resize');
assert.strictEqual(v.style.objectFit, 'contain', '比例偏差大时必须保持 contain 不裁切');
