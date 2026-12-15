/**
 * 场景 3：网页截图（区域智能吸附 / 可视区域 / 整页长截图）。
 *
 * - 区域截图：半透明遮罩 + 悬停自动吸附 DOM 元素块，按住拖拽自由框选，四角微调与方向键微调，
 *   底部操作条（智能吸附 / 取消 / 复制 / 存到 Fullfold），Esc 退出；
 * - 可视区域：一键截取当前视口并存入 Fullfold 图库；
 * - 整页长图：分段滚动 + 拼接，固定/吸顶元素不重复，带高度上限保护与温和进度反馈。
 */
import { t, tf } from '../lib/i18n';
import {
  computeCropRect,
  nudgeRect,
  outputScaleFor,
  pickSmartSnapRect,
  planFullPageCapture,
  resizeRectByHandle,
  normalizeRect,
  type Rect,
  type ResizeHandle,
  type SnapCandidate,
} from '../lib/screenshotGeometry';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_SAVE_SCREENSHOT,
  type ActionResult,
} from '../lib/contentMessages';
import { createBrandIcon, ensureShadowRoot, setShadowUiVisible, showProgress, showToast } from './ui';

const TARGET_MAX_BYTES = 4 * 1024 * 1024;
const CAPTURE_FRAME_DELAY_MS = 140;

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

function viewportBounds(): Rect {
  return { x: 0, y: 0, width: Math.max(1, window.innerWidth), height: Math.max(1, window.innerHeight) };
}

interface CaptureVisibleResult {
  ok?: boolean;
  dataUrl?: string;
}

async function captureVisibleFrame(): Promise<string> {
  setShadowUiVisible(false);
  try {
    await nextFrame();
    const result = (await chrome.runtime.sendMessage({ type: MSG_CAPTURE_VISIBLE })) as
      | CaptureVisibleResult
      | undefined;
    if (!result?.ok || !result.dataUrl) throw new Error(t('无法截取当前视口，请确认页面处于前台后重试。'));
    return result.dataUrl;
  } finally {
    setShadowUiVisible(true);
  }
}

function loadImage(dataUrl: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error(t('截图解码失败，请重试。')));
    img.src = dataUrl;
  });
}

function blobToDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ''));
    reader.onerror = () => reject(new Error(t('截图编码失败，请重试。')));
    reader.readAsDataURL(blob);
  });
}

function canvasToBlob(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob | null> {
  return new Promise((resolve) => {
    try {
      canvas.toBlob((blob) => resolve(blob), type, quality);
    } catch {
      resolve(null);
    }
  });
}

function scaleCanvas(source: HTMLCanvasElement, scale: number): HTMLCanvasElement {
  const next = document.createElement('canvas');
  next.width = Math.max(1, Math.round(source.width * scale));
  next.height = Math.max(1, Math.round(source.height * scale));
  const ctx = next.getContext('2d');
  if (ctx) {
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(source, 0, 0, next.width, next.height);
  }
  return next;
}

interface EncodedImage {
  dataUrl: string;
  width: number;
  height: number;
}

/** 编码为 data URL：优先 PNG；超体积自动降级高质量 JPEG 并按需等比缩小，保证本地桥/存储可用。 */
async function encodeCanvas(canvas: HTMLCanvasElement): Promise<EncodedImage> {
  let current = canvas;
  let blob = await canvasToBlob(current, 'image/png');
  if (!blob) throw new Error(t('截图编码失败，请重试。'));
  if (blob.size > TARGET_MAX_BYTES) {
    let best: Blob | null = null;
    for (const quality of [0.92, 0.85, 0.78, 0.7]) {
      const jpeg = await canvasToBlob(current, 'image/jpeg', quality);
      if (!jpeg) continue;
      best = jpeg;
      if (jpeg.size <= TARGET_MAX_BYTES) break;
    }
    if (best) blob = best;
  }
  let guard = 0;
  while (blob.size > TARGET_MAX_BYTES && current.width > 360 && guard < 6) {
    guard += 1;
    const ratio = Math.max(0.55, Math.sqrt(TARGET_MAX_BYTES / blob.size) * 0.94);
    current = scaleCanvas(current, ratio);
    const jpeg = await canvasToBlob(current, 'image/jpeg', 0.86);
    if (!jpeg) break;
    blob = jpeg;
  }
  return { dataUrl: await blobToDataUrl(blob), width: current.width, height: current.height };
}

function cropCanvasFromImage(img: HTMLImageElement, crop: {
  x: number;
  y: number;
  width: number;
  height: number;
}): HTMLCanvasElement {
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, crop.width);
  canvas.height = Math.max(1, crop.height);
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error(t('截图编码失败，请重试。'));
  ctx.drawImage(img, crop.x, crop.y, crop.width, crop.height, 0, 0, canvas.width, canvas.height);
  return canvas;
}

async function saveScreenshotCanvas(canvas: HTMLCanvasElement, alt: string): Promise<ActionResult> {
  const encoded = await encodeCanvas(canvas);
  const result = (await chrome.runtime.sendMessage({
    type: MSG_SAVE_SCREENSHOT,
    dataUrl: encoded.dataUrl,
    pageUrl: location.href,
    pageTitle: document.title,
    alt,
    width: encoded.width,
    height: encoded.height,
  })) as ActionResult | undefined;
  return result ?? { ok: false, message: t('保存失败，请重试') };
}

/* ------------------------------------------------------------------ */
/* 可视区域截图                                                         */
/* ------------------------------------------------------------------ */

export async function captureViewportScreenshot(): Promise<ActionResult> {
  const progress = showProgress(t('正在截取当前可视区域…'));
  try {
    const dataUrl = await captureVisibleFrame();
    const img = await loadImage(dataUrl);
    const cssWidth = document.documentElement.clientWidth || window.innerWidth;
    const crop = computeCropRect({
      rect: { x: 0, y: 0, width: cssWidth, height: window.innerHeight },
      viewportCssWidth: window.innerWidth,
      viewportCssHeight: window.innerHeight,
      imageWidth: img.naturalWidth,
      imageHeight: img.naturalHeight,
    });
    const canvas = cropCanvasFromImage(img, crop);
    const result = await saveScreenshotCanvas(canvas, tf('{0} · 可视区域截图', document.title || location.hostname));
    progress.close();
    if (result.ok) {
      showToast(result.outcome === 'queued' ? t('已暂存，打开 Fullfold 后自动存入') : t('可视区域截图已存入 Fullfold'));
    } else {
      showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
    }
    return result;
  } catch (error) {
    progress.close();
    const message = error instanceof Error ? error.message : t('保存失败，请重试');
    showToast(message, { error: true, durationMs: 3200 });
    return { ok: false, message };
  }
}

/* ------------------------------------------------------------------ */
/* 整页长截图                                                           */
/* ------------------------------------------------------------------ */

interface SavedVisibility {
  el: HTMLElement;
  value: string;
  priority: string;
}

function collectFixedElements(): SavedVisibility[] {
  const out: SavedVisibility[] = [];
  const all = document.querySelectorAll<HTMLElement>('body *');
  const limit = Math.min(all.length, 12000);
  for (let i = 0; i < limit; i += 1) {
    const el = all[i]!;
    if (el.id === 'fullfold-content-root') continue;
    let position = '';
    try {
      position = getComputedStyle(el).position;
    } catch {
      continue;
    }
    if (position !== 'fixed' && position !== 'sticky') continue;
    out.push({
      el,
      value: el.style.getPropertyValue('visibility'),
      priority: el.style.getPropertyPriority('visibility'),
    });
  }
  return out;
}

function hideElements(elements: SavedVisibility[]): void {
  for (const entry of elements) {
    entry.el.style.setProperty('visibility', 'hidden', 'important');
  }
}

function restoreElements(elements: SavedVisibility[]): void {
  for (const entry of elements) {
    if (entry.value) entry.el.style.setProperty('visibility', entry.value, entry.priority);
    else entry.el.style.removeProperty('visibility');
  }
}

interface SegmentShot {
  img: HTMLImageElement;
  sourceX: number;
  sourceY: number;
  sourceWidth: number;
  sourceHeight: number;
}

export async function captureFullPageScreenshot(): Promise<ActionResult> {
  const originalScrollX = window.scrollX;
  const originalScrollY = window.scrollY;
  const pageHeight = Math.max(document.documentElement.scrollHeight, document.body.scrollHeight);
  const viewportHeight = window.innerHeight;
  const plan = planFullPageCapture(pageHeight, viewportHeight);
  const total = plan.segments.length;
  const progress = showProgress(tf('正在滚动拼接整页长截图… 1 / {0}', total));
  const fixedElements = collectFixedElements();
  let hidden = false;
  try {
    const shots: SegmentShot[] = [];
    let scaleX = 1;
    let scaleY = 1;
    let outputWidth = 0;
    let clientWidth = document.documentElement.clientWidth || window.innerWidth;

    for (const segment of plan.segments) {
      progress.update(tf('正在滚动拼接整页长截图… {0} / {1}', segment.index + 1, total));
      if (segment.index > 0 && !hidden && fixedElements.length > 0) {
        hideElements(fixedElements);
        hidden = true;
      }
      window.scrollTo(0, segment.targetScrollY);
      await nextFrame();
      await nextFrame();
      await sleep(CAPTURE_FRAME_DELAY_MS);
      const dataUrl = await captureVisibleFrame();
      const img = await loadImage(dataUrl);
      if (segment.index === 0) {
        scaleX = img.naturalWidth / Math.max(1, window.innerWidth);
        scaleY = img.naturalHeight / Math.max(1, window.innerHeight);
        clientWidth = document.documentElement.clientWidth || window.innerWidth;
        outputWidth = Math.max(1, Math.min(img.naturalWidth, Math.round(clientWidth * scaleX)));
      }
      const sourceY = Math.min(
        img.naturalHeight - 1,
        Math.max(0, Math.round(segment.cropTopCss * scaleY)),
      );
      const sourceHeight = Math.min(
        img.naturalHeight - sourceY,
        Math.max(1, Math.round(segment.heightCss * scaleY)),
      );
      shots.push({
        img,
        sourceX: 0,
        sourceY,
        sourceWidth: Math.min(outputWidth, img.naturalWidth),
        sourceHeight,
      });
    }

    const rawWidth = Math.max(1, outputWidth);
    const rawHeight = Math.max(1, Math.round(plan.totalHeightCss * scaleY));
    const outputScale = outputScaleFor(rawWidth, rawHeight);
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(rawWidth * outputScale));
    canvas.height = Math.max(1, Math.round(rawHeight * outputScale));
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error(t('截图编码失败，请重试。'));
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';

    plan.segments.forEach((segment, index) => {
      const shot = shots[index];
      if (!shot) return;
      const topCss = segment.targetScrollY + segment.cropTopCss;
      const destY = Math.round(topCss * scaleY * outputScale);
      const destH = Math.max(1, Math.round(segment.heightCss * scaleY * outputScale));
      ctx.drawImage(
        shot.img,
        shot.sourceX,
        shot.sourceY,
        shot.sourceWidth,
        shot.sourceHeight,
        0,
        destY,
        canvas.width,
        Math.min(destH, canvas.height - destY),
      );
    });

    const altTitle = document.title || location.hostname;
    const result = await saveScreenshotCanvas(
      canvas,
      plan.truncated
        ? tf('{0} · 整页长截图（前 {1}px）', altTitle, plan.totalHeightCss)
        : tf('{0} · 整页长截图', altTitle),
    );
    progress.close();
    if (result.ok) {
      showToast(result.outcome === 'queued' ? t('已暂存，打开 Fullfold 后自动存入') : t('整页长截图已存入 Fullfold'));
    } else {
      showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
    }
    return result;
  } catch (error) {
    progress.close();
    const message = error instanceof Error ? error.message : t('保存失败，请重试');
    showToast(message, { error: true, durationMs: 3200 });
    return { ok: false, message };
  } finally {
    if (hidden) restoreElements(fixedElements);
    window.scrollTo(originalScrollX, originalScrollY);
  }
}

/* ------------------------------------------------------------------ */
/* 区域 / 元素截图                                                      */
/* ------------------------------------------------------------------ */

const INLINE_TAGS = new Set(['SPAN', 'A', 'B', 'EM', 'STRONG', 'I', 'CODE', 'SMALL', 'SUB', 'SUP', 'MARK']);

function isInlineCandidate(el: Element, display: string): boolean {
  if (el instanceof HTMLImageElement) return false;
  if (display === 'inline') return true;
  return INLINE_TAGS.has(el.tagName) && el.children.length === 0;
}

function buildSnapCandidates(target: Element, bounds: Rect): SnapCandidate[] {
  const out: SnapCandidate[] = [];
  let current: Element | null = target;
  let guard = 0;
  while (current && guard < 12) {
    guard += 1;
    if (current.id === 'fullfold-content-root') break;
    const rect = current.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) {
      let display = '';
      try {
        display = getComputedStyle(current).display;
      } catch {
        display = '';
      }
      out.push({
        rect: {
          x: rect.left,
          y: rect.top,
          width: rect.width,
          height: rect.height,
        },
        inline: isInlineCandidate(current, display),
      });
    }
    if (current === document.body || current === document.documentElement) break;
    current = current.parentElement;
  }
  if (out.length === 0) out.push({ rect: bounds });
  return out;
}

export interface RegionCaptureHandle {
  close: () => void;
}

export function startRegionCapture(): RegionCaptureHandle {
  const { container } = ensureShadowRoot();
  const bounds = viewportBounds();

  const overlay = document.createElement('div');
  overlay.className = 'ff-shot-overlay';
  overlay.setAttribute('role', 'dialog');
  overlay.setAttribute('aria-label', t('区域截图'));

  const hint = document.createElement('div');
  hint.className = 'ff-shot-hint';
  hint.append(createBrandIcon(18));
  const hintText = document.createElement('span');
  hintText.textContent = tf('悬停自动吸附网页元素块，拖动自由框选 · {0} 退出', 'Esc');
  hint.append(hintText);

  const hoverEl = document.createElement('div');
  hoverEl.className = 'ff-shot-hover';
  hoverEl.style.display = 'none';

  const selectionEl = document.createElement('div');
  selectionEl.className = 'ff-shot-selection';
  selectionEl.style.display = 'none';
  const handles: Array<{ handle: ResizeHandle; el: HTMLSpanElement }> = (
    ['nw', 'ne', 'sw', 'se'] as ResizeHandle[]
  ).map((handle) => {
    const span = document.createElement('span');
    span.className = `ff-handle ${handle}`;
    span.dataset.handle = handle;
    selectionEl.append(span);
    return { handle, el: span };
  });

  const sizeLabel = document.createElement('div');
  sizeLabel.className = 'ff-size-label';
  sizeLabel.style.display = 'none';

  const bar = document.createElement('div');
  bar.className = 'ff-crop-bar';
  bar.style.display = 'none';
  const smartBtn = document.createElement('button');
  smartBtn.type = 'button';
  smartBtn.className = 'ff-btn-sec';
  const cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.className = 'ff-btn-sec';
  cancelBtn.textContent = t('取消');
  const copyBtn = document.createElement('button');
  copyBtn.type = 'button';
  copyBtn.className = 'ff-btn-sec';
  copyBtn.textContent = t('复制');
  const saveBtn = document.createElement('button');
  saveBtn.type = 'button';
  saveBtn.className = 'ff-btn-ink';
  saveBtn.textContent = t('存到 Fullfold');
  bar.append(smartBtn, cancelBtn, copyBtn, saveBtn);

  overlay.append(hint, hoverEl, selectionEl, sizeLabel, bar);
  container.append(overlay);

  let selection: Rect | null = null;
  let hover: Rect | null = null;
  let selectionSnapped = true;
  let snapEnabled = true;
  let dragMode: 'idle' | 'pending' | 'dragging' | 'resizing' = 'idle';
  let dragStart = { x: 0, y: 0 };
  let pendingHover: Rect | null = null;
  let resizeStart: { x: number; y: number; rect: Rect; handle: ResizeHandle } | null = null;
  let busy = false;
  let closed = false;

  const updateSmartButton = (): void => {
    smartBtn.textContent = snapEnabled ? t('智能吸附 ✓') : t('智能吸附');
    smartBtn.classList.toggle('active', snapEnabled);
  };
  updateSmartButton();

  const elementAtPoint = (x: number, y: number): Element | null => {
    const prevPointer = overlay.style.pointerEvents;
    const prevBar = bar.style.pointerEvents;
    // 暂时让遮罩不参与命中测试，拿到页面真实元素；同步恢复不产生闪烁。
    overlay.style.pointerEvents = 'none';
    bar.style.pointerEvents = 'none';
    try {
      return document.elementFromPoint(x, y);
    } finally {
      overlay.style.pointerEvents = prevPointer;
      bar.style.pointerEvents = prevBar;
    }
  };

  const snapAtPoint = (x: number, y: number): Rect => {
    const target = elementAtPoint(x, y);
    if (!target) return bounds;
    return pickSmartSnapRect(buildSnapCandidates(target, bounds), bounds);
  };

  const placeLabel = (rect: Rect, text: string): void => {
    sizeLabel.textContent = text;
    sizeLabel.style.display = 'block';
    const labelWidth = sizeLabel.offsetWidth || 140;
    const left = Math.max(8, Math.min(rect.x, window.innerWidth - labelWidth - 8));
    const top = rect.y > 32 ? rect.y - 28 : Math.min(window.innerHeight - 26, rect.y + rect.height + 8);
    sizeLabel.style.left = `${Math.round(left)}px`;
    sizeLabel.style.top = `${Math.round(top)}px`;
  };

  const placeBar = (rect: Rect): void => {
    bar.style.display = 'inline-flex';
    const barWidth = bar.offsetWidth || 230;
    const barHeight = bar.offsetHeight || 38;
    const left = Math.max(8, Math.min(rect.x + rect.width - barWidth, window.innerWidth - barWidth - 8));
    let top = rect.y + rect.height + 10;
    if (top + barHeight > window.innerHeight - 8) top = rect.y - barHeight - 10;
    if (top < 8) top = Math.max(8, Math.min(window.innerHeight - barHeight - 8, rect.y + rect.height - barHeight - 10));
    bar.style.left = `${Math.round(left)}px`;
    bar.style.top = `${Math.round(top)}px`;
  };

  const renderHover = (): void => {
    if (selection || !hover || dragMode === 'dragging' || dragMode === 'resizing') {
      hoverEl.style.display = 'none';
      if (!selection) {
        sizeLabel.style.display = 'none';
        bar.style.display = 'none';
      }
      return;
    }
    hoverEl.style.display = 'block';
    hoverEl.style.left = `${Math.round(hover.x)}px`;
    hoverEl.style.top = `${Math.round(hover.y)}px`;
    hoverEl.style.width = `${Math.round(hover.width)}px`;
    hoverEl.style.height = `${Math.round(hover.height)}px`;
    placeLabel(hover, `${Math.round(hover.width)} × ${Math.round(hover.height)} · ${t('智能吸附')}`);
    bar.style.display = 'none';
  };

  const renderSelection = (): void => {
    if (!selection) {
      selectionEl.style.display = 'none';
      bar.style.display = 'none';
      sizeLabel.style.display = 'none';
      return;
    }
    hoverEl.style.display = 'none';
    selectionEl.style.display = 'block';
    selectionEl.style.left = `${Math.round(selection.x)}px`;
    selectionEl.style.top = `${Math.round(selection.y)}px`;
    selectionEl.style.width = `${Math.round(selection.width)}px`;
    selectionEl.style.height = `${Math.round(selection.height)}px`;
    for (const { el } of handles) el.style.display = '';
    const text = `${Math.round(selection.width)} × ${Math.round(selection.height)}${
      selectionSnapped ? ` · ${t('智能吸附')}` : ''
    }`;
    placeLabel(selection, text);
    placeBar(selection);
  };

  const setBusy = (next: boolean): void => {
    busy = next;
    for (const btn of [smartBtn, cancelBtn, copyBtn, saveBtn]) {
      (btn as HTMLButtonElement).disabled = next;
    }
  };

  const close = (): void => {
    if (closed) return;
    closed = true;
    document.removeEventListener('mousemove', onMouseMove, true);
    document.removeEventListener('mouseup', onMouseUp, true);
    document.removeEventListener('keydown', onKeydown, true);
    overlay.remove();
  };

  const onMouseMove = (event: MouseEvent): void => {
    if (busy || closed) return;
    const x = event.clientX;
    const y = event.clientY;
    if (dragMode === 'resizing' && resizeStart && selection) {
      const rect = resizeRectByHandle(
        resizeStart.rect,
        resizeStart.handle,
        x - resizeStart.x,
        y - resizeStart.y,
        bounds,
      );
      selection = rect;
      selectionSnapped = false;
      renderSelection();
      return;
    }
    if (dragMode === 'pending' || dragMode === 'dragging') {
      if (dragMode === 'pending') {
        const dx = x - dragStart.x;
        const dy = y - dragStart.y;
        if (Math.hypot(dx, dy) >= 4) dragMode = 'dragging';
      }
      if (dragMode === 'dragging') {
        selection = normalizeRect(dragStart.x, dragStart.y, x, y, bounds);
        selectionSnapped = false;
        renderSelection();
        return;
      }
    }
    if (selection) return;
    if (snapEnabled) {
      hover = snapAtPoint(x, y);
      hint.style.display = 'none';
      renderHover();
    }
  };

  const onMouseDown = (event: MouseEvent): void => {
    if (busy || closed || event.button !== 0) return;
    const target = event.target as Element | null;
    const handleEl = target?.closest?.('.ff-handle') as HTMLElement | null;
    if (handleEl && selection) {
      const handle = handleEl.dataset.handle as ResizeHandle | undefined;
      if (handle) {
        dragMode = 'resizing';
        resizeStart = { x: event.clientX, y: event.clientY, rect: { ...selection }, handle };
        event.preventDefault();
        event.stopPropagation();
        return;
      }
    }
    if (target?.closest?.('.ff-crop-bar')) return;
    if (selection && target?.closest?.('.ff-shot-selection')) {
      event.preventDefault();
      return;
    }
    event.preventDefault();
    dragMode = 'pending';
    dragStart = { x: event.clientX, y: event.clientY };
    pendingHover = snapEnabled ? snapAtPoint(event.clientX, event.clientY) : null;
    selection = null;
    resizeStart = null;
    renderHover();
  };

  const onMouseUp = (event: MouseEvent): void => {
    if (busy || closed) return;
    if (dragMode === 'resizing') {
      dragMode = 'idle';
      resizeStart = null;
      return;
    }
    if (dragMode === 'dragging') {
      dragMode = 'idle';
      if (selection && selection.width >= 4 && selection.height >= 4) {
        selectionSnapped = false;
        renderSelection();
      } else {
        selection = null;
        renderSelection();
      }
      return;
    }
    if (dragMode === 'pending') {
      dragMode = 'idle';
      const rect =
        pendingHover ??
        (snapEnabled
          ? snapAtPoint(event.clientX, event.clientY)
          : normalizeRect(event.clientX - 60, event.clientY - 40, event.clientX + 60, event.clientY + 40, bounds));
      selection = normalizeRect(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height, bounds);
      selectionSnapped = snapEnabled && pendingHover !== null;
      hover = null;
      pendingHover = null;
      renderSelection();
    }
  };

  const onKeydown = (event: KeyboardEvent): void => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!busy) close();
      return;
    }
    if (!selection || busy) return;
    const step = event.shiftKey ? 10 : 1;
    let dx = 0;
    let dy = 0;
    if (event.key === 'ArrowLeft') dx = -step;
    else if (event.key === 'ArrowRight') dx = step;
    else if (event.key === 'ArrowUp') dy = -step;
    else if (event.key === 'ArrowDown') dy = step;
    else return;
    event.preventDefault();
    event.stopPropagation();
    selection = nudgeRect(selection, dx, dy, bounds);
    selectionSnapped = false;
    renderSelection();
  };

  const hideOverlayForCapture = (): void => {
    setShadowUiVisible(false);
  };
  const restoreOverlay = (): void => {
    setShadowUiVisible(true);
  };

  const copyCanvasToClipboard = async (canvas: HTMLCanvasElement): Promise<void> => {
    const blob = await canvasToBlob(canvas, 'image/png');
    if (!blob) throw new Error(t('截图编码失败，请重试。'));
    if (typeof ClipboardItem === 'undefined' || !navigator.clipboard?.write) {
      throw new Error(t('当前浏览器环境不支持复制图片，请使用「存到 Fullfold」。'));
    }
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
  };

  const runAction = async (kind: 'save' | 'copy'): Promise<void> => {
    if (!selection || busy) return;
    const targetRect = { ...selection };
    setBusy(true);
    const progress = showProgress(t('正在生成截图…'));
    try {
      hideOverlayForCapture();
      await nextFrame();
      const dataUrl = await captureVisibleFrame();
      restoreOverlay();
      // captureVisibleFrame 已在内部恢复可见；restoreOverlay 保底处理异常路径。
      const img = await loadImage(dataUrl);
      const crop = computeCropRect({
        rect: targetRect,
        viewportCssWidth: window.innerWidth,
        viewportCssHeight: window.innerHeight,
        imageWidth: img.naturalWidth,
        imageHeight: img.naturalHeight,
      });
      const canvas = cropCanvasFromImage(img, crop);
      if (kind === 'copy') {
        await copyCanvasToClipboard(canvas);
        progress.close();
        showToast(t('已复制截图'));
        close();
        return;
      }
      const result = await saveScreenshotCanvas(
        canvas,
        tf('{0} · 区域截图', document.title || location.hostname),
      );
      progress.close();
      if (result.ok) {
        showToast(result.outcome === 'queued' ? t('已暂存，打开 Fullfold 后自动存入') : t('区域截图已存入 Fullfold'));
        close();
      } else {
        restoreOverlay();
        showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
        setBusy(false);
      }
    } catch (error) {
      restoreOverlay();
      progress.close();
      const message = error instanceof Error ? error.message : t('保存失败，请重试');
      showToast(message, { error: true, durationMs: 3200 });
      setBusy(false);
    }
  };

  smartBtn.addEventListener('click', () => {
    snapEnabled = !snapEnabled;
    updateSmartButton();
  });
  cancelBtn.addEventListener('click', () => {
    if (!busy) close();
  });
  copyBtn.addEventListener('click', () => void runAction('copy'));
  saveBtn.addEventListener('click', () => void runAction('save'));
  bar.addEventListener('mousedown', (event) => event.stopPropagation());
  bar.addEventListener('click', (event) => event.stopPropagation());

  overlay.addEventListener('mousedown', onMouseDown);
  document.addEventListener('mousemove', onMouseMove, true);
  document.addEventListener('mouseup', onMouseUp, true);
  document.addEventListener('keydown', onKeydown, true);
  return { close };
}
