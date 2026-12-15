/**
 * 场景 2 & 4b：网页图片拖拽投递（Drag-to-Save）与 Alt+右键秒存原图。
 *
 * - 只有从图片开始的拖拽才会浮出投递胶囊；普通文字拖拽/取消拖拽零干扰零残留；
 * - 胶囊轻盈磨砂、无脉冲动画，松手后经后台反防盗链链路保存高清原图；
 * - Alt+右键直接拦截菜单，就近浮出极轻反馈后淡出。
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

let enabled = true;
let state: DragState = initialDragState();
let dragged: ExtractedImageInfo | null = null;
let dockEl: HTMLDivElement | null = null;
let dropZoneEl: HTMLDivElement | null = null;
let dropMainEl: HTMLDivElement | null = null;
let installed = false;

function buildDock(): HTMLDivElement {
  const dock = document.createElement('div');
  dock.className = 'ff-dock';
  dock.setAttribute('role', 'dialog');
  dock.setAttribute('aria-label', t('拖入保存到 Fullfold'));

  const head = document.createElement('div');
  head.className = 'ff-dock-head';
  const brand = document.createElement('div');
  brand.className = 'ff-brand-row';
  brand.append(createBrandIcon(22));
  const title = document.createElement('span');
  title.className = 'ff-dock-title';
  title.textContent = t('拖入保存到 Fullfold');
  brand.append(title);
  const dot = document.createElement('span');
  dot.className = 'ff-conn-dot';
  dot.setAttribute('aria-hidden', 'true');
  head.append(brand, dot);

  const zone = document.createElement('div');
  zone.className = 'ff-dropzone';
  const main = document.createElement('div');
  main.className = 'ff-drop-main';
  main.textContent = t('松手保存原图');
  const sub = document.createElement('div');
  sub.className = 'ff-drop-sub';
  sub.textContent = t('自动解析高清原图并记录来源网址');
  zone.append(main, sub);

  dock.append(head, zone);
  dropZoneEl = zone;
  dropMainEl = main;

  zone.addEventListener('dragenter', (event) => {
    event.preventDefault();
    state = reduceDragState(state, { type: 'dock-enter' });
    updateDock();
  });
  zone.addEventListener('dragover', (event) => {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
    state = reduceDragState(state, { type: 'dock-enter' });
    updateDock();
  });
  zone.addEventListener('dragleave', (event) => {
    if (event.relatedTarget && zone.contains(event.relatedTarget as Node)) return;
    state = reduceDragState(state, { type: 'dock-leave' });
    updateDock();
  });
  const handleDrop = (event: DragEvent): void => {
    event.preventDefault();
    event.stopPropagation();
    if (!dragged) return;
    const info = dragged;
    state = reduceDragState(state, { type: 'drop' });
    dragged = null;
    hideDock();
    if (info) void saveImageInfo(info);
  };
  zone.addEventListener('drop', handleDrop);
  dock.addEventListener('dragover', (event) => event.preventDefault());
  dock.addEventListener('drop', handleDrop);
  return dock;
}

function updateDock(): void {
  if (!dockEl || !dropZoneEl || !dropMainEl) return;
  const hot = dockHot(state);
  dropZoneEl.classList.toggle('hot', hot);
  dropMainEl.textContent = hot ? t('松手即存入 Fullfold') : t('松手保存原图');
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

function hideDock(): void {
  if (!dockEl) return;
  const el = dockEl;
  dockEl = null;
  dropZoneEl = null;
  dropMainEl = null;
  el.remove();
  removeEmptyShadowUi();
}

async function saveImageInfo(info: ExtractedImageInfo, anchor?: { x: number; y: number }): Promise<void> {
  const toast = showToast(t('正在获取高清原图…'), { anchor, durationMs: 0 });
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
    if (result?.ok) {
      toast.update(resultMessage(result), { durationMs: 2200 });
    } else {
      toast.update(result?.detail || result?.message || t('保存失败，请重试'), {
        error: true,
        durationMs: 3200,
      });
    }
  } catch {
    toast.update(t('保存失败，请重试'), { error: true, durationMs: 3200 });
  }
}

function dockContainsPoint(x: number, y: number): boolean {
  if (!dockEl) return false;
  const rect = dockEl.getBoundingClientRect();
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
}

/** 原生拖拽事件在 Shadow DOM 上的命中行为各浏览器略有差异，文档级坐标兜底。 */
function onDocumentDragOver(event: DragEvent): void {
  if (!enabled || !dockVisible(state) || !dockEl) return;
  if (!dockContainsPoint(event.clientX, event.clientY)) return;
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  state = reduceDragState(state, { type: 'dock-enter' });
  updateDock();
}

function onDocumentDrop(event: DragEvent): void {
  if (!enabled || !dockVisible(state) || !dragged) return;
  if (!dockContainsPoint(event.clientX, event.clientY)) return;
  event.preventDefault();
  event.stopPropagation();
  const info = dragged;
  state = reduceDragState(state, { type: 'drop' });
  dragged = null;
  hideDock();
  if (info) void saveImageInfo(info);
}

function onDragStart(event: DragEvent): void {
  if (!enabled) return;
  const info = extractImageInfo(event.target);
  if (!info) {
    if (state.phase !== 'idle') {
      state = reduceDragState(state, { type: 'dragstart-other' });
      dragged = null;
      hideDock();
    }
    return;
  }
  dragged = info;
  state = reduceDragState(state, { type: 'dragstart-image' }, info.url);
  showDock();
}

function onDragEnd(): void {
  if (state.phase === 'idle' && !dragged) return;
  state = reduceDragState(state, { type: 'dragend' });
  dragged = null;
  hideDock();
}

function onContextMenu(event: MouseEvent): void {
  if (!enabled || !event.altKey) return;
  const info = extractImageInfo(event.target);
  if (!info) return;
  event.preventDefault();
  event.stopPropagation();
  event.stopImmediatePropagation();
  void saveImageInfo(info, { x: event.clientX, y: event.clientY });
}

export function setDragSaveEnabled(next: boolean): void {
  enabled = next;
  if (!enabled) {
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
  chrome.storage.onChanged?.addListener((changes, area) => {
    if (area !== 'local' || !(DRAG_SAVE_ENABLED_KEY in changes)) return;
    setDragSaveEnabled(dragSaveEnabledFrom(changes[DRAG_SAVE_ENABLED_KEY]?.newValue));
  });
  document.addEventListener('dragstart', onDragStart, true);
  document.addEventListener('dragend', onDragEnd, true);
  document.addEventListener('dragover', onDocumentDragOver, true);
  document.addEventListener('drop', onDocumentDrop, true);
  document.addEventListener('contextmenu', onContextMenu, true);
}

/** 测试/调试：当前拖拽状态只读快照。 */
export function currentDragState(): DragState {
  return state;
}
