/**
 * 场景 2 & 4b：网页图片拖拽投递（Drag-to-Save）与 Alt+右键秒存原图。
 *
 * - 只有从图片开始的拖拽才会在视口右上角（紧贴浏览器插件图标下方）浮出接收区；
 *   普通文字拖拽/取消拖拽（dragend / Esc）零干扰零残留；
 * - 图片悬入接收区给出克制就绪反馈，松手后就地切换保存中 → 成功/失败反馈并淡出；
 * - 拖拽松手经后台反防盗链链路保存高清原图；Alt+右键仍走就近轻提示。
 */
import { t } from '../lib/i18n';
import { DRAG_SAVE_ENABLED_KEY, dragSaveEnabledFrom } from '../lib/contentSettings';
import {
  dockHot,
  dockVisible,
  initialDragState,
  reduceDragState,
  type DragState,
} from '../lib/dragState';
import { MSG_SAVE_PAGE_IMAGE, type ActionResult } from '../lib/contentMessages';
import { extractImageInfo, type ExtractedImageInfo } from './imageInfo';
import { createBrandIcon, ensureShadowRoot, removeEmptyShadowUi, resultMessage, showToast } from './ui';

interface SaveOutcome {
  ok: boolean;
  outcome?: string;
  message?: string;
}

interface DockFeedback {
  kind: 'done' | 'error';
  text: string;
}

let enabled = true;
let state: DragState = initialDragState();
let dragged: ExtractedImageInfo | null = null;
let dockEl: HTMLDivElement | null = null;
let dockTitleEl: HTMLDivElement | null = null;
let saving = false;
let feedback: DockFeedback | null = null;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let saveSeq = 0;
let installed = false;

const onStorageChanged = (
  changes: Record<string, chrome.storage.StorageChange>,
  area: string,
): void => {
  if (area !== 'local' || !(DRAG_SAVE_ENABLED_KEY in changes)) return;
  setDragSaveEnabled(dragSaveEnabledFrom(changes[DRAG_SAVE_ENABLED_KEY]?.newValue));
};

function createCheckIcon(): HTMLSpanElement {
  const wrap = document.createElement('span');
  wrap.className = 'ff-dock-check';
  wrap.setAttribute('aria-hidden', 'true');
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '2.2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  const path = document.createElementNS(ns, 'path');
  path.setAttribute('d', 'M4.5 12.5l4.7 4.7L19.5 7');
  svg.append(path);
  wrap.append(svg);
  return wrap;
}

function clearHideTimer(): void {
  if (hideTimer !== undefined) {
    clearTimeout(hideTimer);
    hideTimer = undefined;
  }
}

function buildDock(): HTMLDivElement {
  const dock = document.createElement('div');
  dock.className = 'ff-dock';
  dock.setAttribute('role', 'status');
  dock.setAttribute('aria-live', 'polite');
  dock.setAttribute('aria-label', t('松手存入 Fullfold'));

  const title = document.createElement('div');
  title.className = 'ff-dock-title';
  title.textContent = t('松手存入 Fullfold');

  dock.append(createBrandIcon(22), title, createCheckIcon());
  // 兜底监听：窗口捕获阶段被宿主页面干扰时，接收区自身仍能接收投放。
  dock.addEventListener('dragenter', (event) => event.preventDefault());
  dock.addEventListener('dragover', (event) => {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
    if (dockVisible(state) && !saving && !feedback) {
      state = reduceDragState(state, { type: 'dock-enter' });
      updateDock();
    }
  });
  dock.addEventListener('drop', (event) => completeDrop(event));
  dockTitleEl = title;
  return dock;
}

function updateDock(): void {
  if (!dockEl || !dockTitleEl) return;
  const showFeedback = feedback !== null;
  const hot = !showFeedback && !saving && dockHot(state);
  dockEl.classList.toggle('hot', hot);
  dockEl.classList.toggle('saving', saving && !showFeedback);
  dockEl.classList.toggle('done', feedback?.kind === 'done');
  dockEl.classList.toggle('error', feedback?.kind === 'error');
  if (feedback) dockTitleEl.textContent = feedback.text;
  else if (saving) dockTitleEl.textContent = t('正在保存原图…');
  else dockTitleEl.textContent = hot ? t('松手保存原图') : t('松手存入 Fullfold');
}

function showDock(): void {
  if (!dockVisible(state)) return;
  if (!dockEl) {
    dockEl = buildDock();
    ensureShadowRoot().container.append(dockEl);
    requestAnimationFrame(() => dockEl?.classList.add('shown'));
  }
  updateDock();
}

function hideDock(options: { animated?: boolean } = {}): void {
  clearHideTimer();
  if (!dockEl) return;
  const el = dockEl;
  dockEl = null;
  dockTitleEl = null;
  if (options.animated) {
    el.classList.remove('shown');
    el.style.pointerEvents = 'none';
    hideTimer = setTimeout(() => {
      hideTimer = undefined;
      el.remove();
      removeEmptyShadowUi();
    }, 180);
    return;
  }
  el.remove();
  removeEmptyShadowUi();
}

function scheduleDockFade(delayMs: number): void {
  clearHideTimer();
  hideTimer = setTimeout(() => {
    hideTimer = undefined;
    hideDock({ animated: true });
  }, delayMs);
}

async function requestSave(info: ExtractedImageInfo): Promise<SaveOutcome> {
  try {
    const result = (await chrome.runtime.sendMessage({
      type: MSG_SAVE_PAGE_IMAGE,
      url: info.url,
      pageUrl: location.href,
      pageTitle: document.title,
      alt: info.alt,
      caption: info.caption,
      width: info.width,
      height: info.height,
    })) as ActionResult | undefined;
    if (result?.ok) return { ok: true, outcome: result.outcome };
    return { ok: false, message: result?.detail || result?.message || t('保存失败，请重试') };
  } catch {
    return { ok: false, message: t('保存失败，请重试') };
  }
}

/** 拖拽松手后：接收区就地展示保存中 → 成功/失败，再轻淡收起。 */
async function saveImageInDock(info: ExtractedImageInfo): Promise<void> {
  const id = ++saveSeq;
  saving = true;
  feedback = null;
  updateDock();
  const result = await requestSave(info);
  if (id !== saveSeq) return;
  saving = false;
  feedback = result.ok
    ? { kind: 'done', text: t('已存原图') }
    : { kind: 'error', text: result.message || t('保存失败，请重试') };
  updateDock();
  scheduleDockFade(result.ok ? 1600 : 2800);
}

/** Alt+右键：就近轻提示，不占用右上角拖拽接收区。 */
async function saveImageWithToast(
  info: ExtractedImageInfo,
  anchor?: { x: number; y: number },
): Promise<void> {
  const toast = showToast(t('正在获取高清原图…'), { anchor, durationMs: 0 });
  const result = await requestSave(info);
  if (result.ok) {
    toast.update(resultMessage({ ok: true, outcome: result.outcome }), { durationMs: 2200 });
  } else {
    toast.update(result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
  }
}

function dockContainsPoint(x: number, y: number): boolean {
  if (!dockEl) return false;
  const rect = dockEl.getBoundingClientRect();
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
}

/** 原生拖拽事件在 Shadow DOM 上的命中行为各浏览器略有差异，窗口级坐标兜底。 */
function enterDockIfOver(event: DragEvent): boolean {
  if (!enabled || !dockVisible(state) || !dockEl || saving || feedback) return false;
  if (!dockContainsPoint(event.clientX, event.clientY)) {
    if (state.phase === 'over') {
      state = reduceDragState(state, { type: 'dock-leave' });
      updateDock();
    }
    return false;
  }
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  state = reduceDragState(state, { type: 'dock-enter' });
  updateDock();
  return true;
}

function onDragEnter(event: DragEvent): void {
  enterDockIfOver(event);
}

function onDocumentDragOver(event: DragEvent): void {
  enterDockIfOver(event);
}

function completeDrop(event: DragEvent): void {
  event.preventDefault();
  event.stopPropagation();
  if (!dragged || saving) return;
  const info = dragged;
  dragged = null;
  state = reduceDragState(state, { type: 'drop' });
  void saveImageInDock(info);
}

function onDocumentDrop(event: DragEvent): void {
  if (!enabled || !dragged || saving) return;
  if (!dockEl || !dockContainsPoint(event.clientX, event.clientY)) return;
  completeDrop(event);
}

function onDragStart(event: DragEvent): void {
  if (!enabled) return;
  const info = extractImageInfo(event.target);
  if (!info) {
    if (saving) return;
    if (state.phase !== 'idle' || dockVisible(state) || dragged || feedback) {
      saveSeq += 1;
      state = reduceDragState(state, { type: 'dragstart-other' });
      dragged = null;
      feedback = null;
      hideDock();
    }
    return;
  }
  clearHideTimer();
  saveSeq += 1;
  saving = false;
  feedback = null;
  dragged = info;
  state = reduceDragState(state, { type: 'dragstart-image' }, info.url);
  showDock();
}

function onDragEnd(): void {
  if (saving || feedback) return;
  if (state.phase === 'idle' && !dragged) return;
  state = reduceDragState(state, { type: 'dragend' });
  dragged = null;
  hideDock();
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.key !== 'Escape' || !enabled) return;
  if (feedback && dockEl) {
    hideDock();
    return;
  }
  if (saving || !dockVisible(state)) return;
  saveSeq += 1;
  state = reduceDragState(state, { type: 'cancel' });
  dragged = null;
  feedback = null;
  hideDock();
}

function onContextMenu(event: MouseEvent): void {
  if (!enabled || !event.altKey) return;
  const info = extractImageInfo(event.target);
  if (!info) return;
  event.preventDefault();
  event.stopPropagation();
  event.stopImmediatePropagation();
  void saveImageWithToast(info, { x: event.clientX, y: event.clientY });
}

export function setDragSaveEnabled(next: boolean): void {
  enabled = next;
  if (!enabled) {
    saveSeq += 1;
    saving = false;
    feedback = null;
    state = reduceDragState(state, { type: 'cancel' });
    dragged = null;
    hideDock();
  }
}

export function installDragSave(): void {
  if (installed) return;
  installed = true;
  chrome.storage.local
    .get(DRAG_SAVE_ENABLED_KEY)
    .then((stored) => {
      const value = (stored as Record<string, unknown>)[DRAG_SAVE_ENABLED_KEY];
      setDragSaveEnabled(dragSaveEnabledFrom(value));
    })
    .catch(() => undefined);
  chrome.storage.onChanged?.addListener(onStorageChanged);
  window.addEventListener('dragstart', onDragStart, true);
  window.addEventListener('dragend', onDragEnd, true);
  window.addEventListener('dragenter', onDragEnter, true);
  window.addEventListener('dragover', onDocumentDragOver, true);
  window.addEventListener('drop', onDocumentDrop, true);
  window.addEventListener('keydown', onKeyDown, true);
  window.addEventListener('contextmenu', onContextMenu, true);
}

/** 测试/热重载清理全局监听，真实页面内容脚本只安装一次。 */
export function uninstallDragSave(): void {
  if (!installed) return;
  installed = false;
  chrome.storage.onChanged?.removeListener?.(onStorageChanged);
  window.removeEventListener('dragstart', onDragStart, true);
  window.removeEventListener('dragend', onDragEnd, true);
  window.removeEventListener('dragenter', onDragEnter, true);
  window.removeEventListener('dragover', onDocumentDragOver, true);
  window.removeEventListener('drop', onDocumentDrop, true);
  window.removeEventListener('keydown', onKeyDown, true);
  window.removeEventListener('contextmenu', onContextMenu, true);
  saveSeq += 1;
  saving = false;
  feedback = null;
  state = initialDragState();
  dragged = null;
  hideDock();
}

/** 测试/调试：当前拖拽状态只读快照。 */
export function currentDragState(): DragState {
  return state;
}
