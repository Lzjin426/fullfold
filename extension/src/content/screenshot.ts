/**
 * 场景 3：区域自由框选截图。
 *
 * 半透明遮罩 + 按住拖拽自由框选，四角微调与方向键微调，
 * 底部操作条（取消 / 复制 / 存到 Fullfold），Esc 退出。
 */
import { t, tf } from '../lib/i18n';
import {
  computeCropRect,
  nudgeRect,
  readViewportSnapshot,
  resizeRectByHandle,
  normalizeRect,
  viewportSnapshotsEqual,
  type Rect,
  type ResizeHandle,
  type ViewportSnapshot,
} from '../lib/screenshotGeometry';
import {
  captureWithThrottle,
  classifyCaptureError,
  type CaptureAttemptResult,
  type CaptureFailureKind,
  type CaptureThrottleState,
} from '../lib/captureThrottle';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_SAVE_SCREENSHOT,
  type ActionResult,
} from '../lib/contentMessages';
import { CONTENT_DOCUMENT_TOKEN } from './documentToken';
import {
  resetShadowUiContainer,
  createBrandIcon,
  ensureShadowRoot,
  removeEmptyShadowUi,
  setShadowUiVisible,
  showProgress,
  showToast,
} from './ui';

const TARGET_MAX_BYTES = 4 * 1024 * 1024;
const captureThrottleState: CaptureThrottleState = { lastCaptureAt: 0 };

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

function viewportBounds(): Rect {
  return { x: 0, y: 0, width: Math.max(1, window.innerWidth), height: Math.max(1, window.innerHeight) };
}

interface CaptureVisibleResult extends CaptureAttemptResult {
  ok: boolean;
  dataUrl?: string;
  error?: string;
  code?: string;
  message?: string;
}

export class RegionCaptureError extends Error {
  kind: CaptureFailureKind;
  constructor(kind: CaptureFailureKind, message: string) {
    super(message);
    this.name = 'RegionCaptureError';
    this.kind = kind;
  }
}

/** 把截图失败分类翻成用户能直接照做的中文指引（不把权限/上下文/切换问题一律说成“请置于前台”）。 */
export function regionCaptureErrorMessage(kind: CaptureFailureKind): string {
  switch (kind) {
    case 'rate-limit':
      return t('截图请求太频繁，请稍后重试。');
    case 'permission':
      return t('截图需要当前标签页的临时授权：请点一下工具栏的 Fullfold 图标，关闭弹窗后再点一次复制或存到 Fullfold；选区会保留。');
    case 'context':
      return t('插件刚更新或重载过，这个页面里的旧脚本已失效。请重新点击工具栏的 Fullfold 图标并再次选择「区域截图」；若仍失败请刷新页面。');
    case 'port-closed':
      return t('与后台的连接中断，这张画面没有取到。请再点一次操作；若仍失败请刷新页面，选区会保留。');
    case 'inactive-tab':
      return t('当前标签页不在活动状态，未截取画面。请切回原标签页后再点一次复制或存到 Fullfold，选区会保留。');
    case 'tab-switched':
      return t('截图期间切换了标签页，已丢弃这张画面以免截错页面。请回到原标签页后再点一次操作，选区会保留。');
    case 'viewport-changed':
      return t('页面在选区后发生了滚动、缩放或视口变化，原选区已失效，请重新框选。');
    case 'unsupported':
      return t('当前浏览器或页面不支持截取可见视口，请改用系统截图。');
    default:
      return t('截图没有完成，请稍后重试；选区会保留。');
  }
}

/**
 * 抓取当前可见视口：
 * - 统一经过 captureWithThrottle：任意两次捕获发起间隔 ≥ 550ms；
 * - 命中 Chrome 限频错误时按 650ms / 1300ms 有界退避重试（最多 2 次）；
 * - 捕获前隐藏整个 Shadow UI，避免进度条/遮罩被截进图片；
 * - 失败时保留选区并分类抛出真实原因，调用方可原地重试。
 */
export async function captureVisibleFrame(): Promise<string> {
  const result = await captureWithThrottle({
    state: captureThrottleState,
    request: async () => {
      setShadowUiVisible(false);
      try {
        if (typeof chrome.runtime?.sendMessage !== 'function') {
          return { ok: false, code: 'unsupported', error: 'runtime-send-unavailable' };
        }
        await nextFrame();
        const response = (await chrome.runtime.sendMessage({
          type: MSG_CAPTURE_VISIBLE,
          documentToken: CONTENT_DOCUMENT_TOKEN,
        })) as CaptureVisibleResult | undefined;
        if (response?.ok && response.dataUrl) return { ok: true, dataUrl: response.dataUrl };
        return {
          ok: false,
          error: response?.error || response?.message || '',
          code: response?.code,
        };
      } catch (error) {
        return { ok: false, error: error instanceof Error ? error.message : String(error) };
      } finally {
        setShadowUiVisible(true);
      }
    },
  });
  if (!result.ok || !result.dataUrl) {
    const kind = classifyCaptureError(result.error, result.code);
    throw new RegionCaptureError(kind, regionCaptureErrorMessage(kind));
  }
  return result.dataUrl;
}

export function loadImage(dataUrl: string): Promise<HTMLImageElement> {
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

export async function saveScreenshotCanvas(canvas: HTMLCanvasElement, alt: string): Promise<ActionResult> {
  const encoded = await encodeCanvas(canvas);
  if (typeof chrome.runtime?.sendMessage !== 'function') {
    return { ok: false, outcome: 'failed', message: t('保存失败，请重试') };
  }
  try {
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
  } catch (error) {
    const kind = classifyCaptureError(error);
    if (kind === 'context') {
      return {
        ok: false,
        outcome: 'failed',
        message: t('插件刚更新或重载过，请刷新页面后重试。'),
      };
    }
    if (kind === 'port-closed') {
      return {
        ok: false,
        outcome: 'failed',
        message: t('与后台的连接中断，请稍后重试；若仍失败请刷新页面。'),
      };
    }
    return { ok: false, outcome: 'failed', message: t('保存失败，请重试') };
  }
}

/* ------------------------------------------------------------------ */
/* 区域截图                                                             */
/* ------------------------------------------------------------------ */

export interface RegionCaptureHandle {
  close: () => void;
}

export function startRegionCapture(): RegionCaptureHandle {
  const shadowHandle = ensureShadowRoot();
  const { container } = shadowHandle;
  // 扩展更新后旧内容脚本留下的遮罩没有句柄可关，先清空旧浮层，避免新旧遮罩重叠。
  resetShadowUiContainer(container);
  shadowHandle.host.style.visibility = '';

  const overlay = document.createElement('div');
  overlay.className = 'ff-shot-overlay';
  overlay.setAttribute('role', 'dialog');
  overlay.setAttribute('aria-label', t('区域截图'));

  const hint = document.createElement('div');
  hint.className = 'ff-shot-hint';
  hint.append(createBrandIcon(18));
  const hintText = document.createElement('span');
  hintText.textContent = tf('拖动框选区域 · {0} 取消', 'Esc');
  hint.append(hintText);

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
  const cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.className = 'ff-btn-ghost';
  cancelBtn.textContent = t('取消');
  const copyBtn = document.createElement('button');
  copyBtn.type = 'button';
  copyBtn.className = 'ff-btn-sec';
  copyBtn.textContent = t('复制');
  const saveBtn = document.createElement('button');
  saveBtn.type = 'button';
  saveBtn.className = 'ff-btn-ink';
  saveBtn.textContent = t('存到 Fullfold');
  bar.append(cancelBtn, copyBtn, saveBtn);

  overlay.append(hint, selectionEl, sizeLabel, bar);
  container.append(overlay);

  let selection: Rect | null = null;
  let dragMode: 'idle' | 'pending' | 'dragging' | 'resizing' = 'idle';
  let selectionViewport: ViewportSnapshot | null = null;
  let dragStartViewport: ViewportSnapshot | null = null;
  let resizeStartViewport: ViewportSnapshot | null = null;
  let dragStart = { x: 0, y: 0 };
  let resizeStart: { x: number; y: number; rect: Rect; handle: ResizeHandle } | null = null;
  let busy = false;
  let closed = false;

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
    const gap = 8;
    const left = Math.max(8, Math.min(rect.x + rect.width - barWidth, window.innerWidth - barWidth - 8));
    let top = rect.y + rect.height + gap;
    if (top + barHeight > window.innerHeight - 8) top = rect.y - barHeight - gap;
    if (top < 8) {
      top = Math.max(8, Math.min(window.innerHeight - barHeight - 8, rect.y + rect.height - barHeight - gap));
    }
    bar.style.left = `${Math.round(left)}px`;
    bar.style.top = `${Math.round(top)}px`;
  };

  const renderSelection = (): void => {
    if (!selection) {
      selectionEl.style.display = 'none';
      bar.style.display = 'none';
      sizeLabel.style.display = 'none';
      return;
    }
    selectionEl.style.display = 'block';
    selectionEl.style.left = `${Math.round(selection.x)}px`;
    selectionEl.style.top = `${Math.round(selection.y)}px`;
    selectionEl.style.width = `${Math.round(selection.width)}px`;
    selectionEl.style.height = `${Math.round(selection.height)}px`;
    for (const { el } of handles) el.style.display = '';
    placeLabel(selection, `${Math.round(selection.width)} × ${Math.round(selection.height)}`);
    placeBar(selection);
  };

  const clearInvalidSelection = (): void => {
    selection = null;
    selectionViewport = null;
    dragMode = 'idle';
    resizeStart = null;
    resizeStartViewport = null;
    dragStartViewport = null;
    hint.style.display = '';
    renderSelection();
  };

  const selectionSnapshotCurrent = (): boolean =>
    selectionViewport !== null && viewportSnapshotsEqual(selectionViewport, readViewportSnapshot());

  const invalidateStaleSelection = (): void => {
    clearInvalidSelection();
    showToast(regionCaptureErrorMessage('viewport-changed'), { error: true, durationMs: 4800 });
  };

  const setBusy = (next: boolean): void => {
    busy = next;
    for (const btn of [cancelBtn, copyBtn, saveBtn]) {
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
    removeEmptyShadowUi();
  };

  const onMouseMove = (event: MouseEvent): void => {
    if (busy || closed) return;
    const x = event.clientX;
    const y = event.clientY;
    if (dragMode === 'resizing' && resizeStart && selection) {
      if (!resizeStartViewport || !viewportSnapshotsEqual(resizeStartViewport, readViewportSnapshot())) {
        invalidateStaleSelection();
        return;
      }
      const rect = resizeRectByHandle(
        resizeStart.rect,
        resizeStart.handle,
        x - resizeStart.x,
        y - resizeStart.y,
        viewportBounds(),
      );
      selection = rect;
      renderSelection();
      return;
    }
    if (dragMode === 'pending' || dragMode === 'dragging') {
      if (dragStartViewport && !viewportSnapshotsEqual(dragStartViewport, readViewportSnapshot())) {
        invalidateStaleSelection();
        return;
      }
      if (dragMode === 'pending') {
        const dx = x - dragStart.x;
        const dy = y - dragStart.y;
        if (Math.hypot(dx, dy) >= 4) dragMode = 'dragging';
      }
      if (dragMode === 'dragging') {
        selection = normalizeRect(dragStart.x, dragStart.y, x, y, viewportBounds());
        renderSelection();
      }
    }
  };

  const onMouseDown = (event: MouseEvent): void => {
    if (busy || closed || event.button !== 0) return;
    const target = event.target as Element | null;
    const handleEl = target?.closest?.('.ff-handle') as HTMLElement | null;
    if (handleEl && selection) {
      const handle = handleEl.dataset.handle as ResizeHandle | undefined;
      if (handle) {
        event.preventDefault();
        event.stopPropagation();
        // 拖角前先核对旧快照：滚动/缩放后的过期选框不能借微调重新标成有效。
        if (!selectionSnapshotCurrent()) {
          invalidateStaleSelection();
          return;
        }
        dragMode = 'resizing';
        resizeStartViewport = readViewportSnapshot();
        resizeStart = { x: event.clientX, y: event.clientY, rect: { ...selection }, handle };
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
    dragStartViewport = readViewportSnapshot();
    selection = null;
    selectionViewport = null;
    resizeStart = null;
    resizeStartViewport = null;
    hint.style.display = 'none';
    renderSelection();
  };

  const onMouseUp = (): void => {
    if (busy || closed) return;
    if (dragMode === 'resizing') {
      dragMode = 'idle';
      resizeStart = null;
      const startSpace = resizeStartViewport;
      resizeStartViewport = null;
      if (!selection) return;
      const current = readViewportSnapshot();
      if (!startSpace || !viewportSnapshotsEqual(startSpace, current)) {
        invalidateStaleSelection();
        return;
      }
      // 只有整个拖角过程都在同一视口坐标系里，才允许把新框标记为有效。
      selectionViewport = current;
      renderSelection();
      return;
    }
    if (dragMode === 'dragging') {
      dragMode = 'idle';
      const startSpace = dragStartViewport;
      dragStartViewport = null;
      const current = readViewportSnapshot();
      if (startSpace && !viewportSnapshotsEqual(startSpace, current)) {
        invalidateStaleSelection();
        return;
      }
      if (selection && selection.width >= 4 && selection.height >= 4) {
        selectionViewport = current;
        renderSelection();
      } else {
        selection = null;
        selectionViewport = null;
        renderSelection();
      }
      return;
    }
    if (dragMode === 'pending') {
      dragMode = 'idle';
      dragStartViewport = null;
      selection = null;
      selectionViewport = null;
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
    // 方向键微调前校验旧快照，不能借微调把滚动/缩放后的过期选框重标成有效。
    if (!selectionSnapshotCurrent()) {
      invalidateStaleSelection();
      return;
    }
    selection = nudgeRect(selection, dx, dy, viewportBounds());
    selectionViewport = readViewportSnapshot();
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
    try {
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
    } catch (error) {
      if (error instanceof DOMException && error.name === 'NotAllowedError') {
        throw new Error(t('浏览器不允许写入剪贴板，请点击页面后再试，或改用「存到 Fullfold」。'));
      }
      throw error;
    }
  };

  const runAction = async (kind: 'save' | 'copy'): Promise<void> => {
    if (!selection || busy) return;
    const currentSpace = readViewportSnapshot();
    if (!selectionViewport || !viewportSnapshotsEqual(selectionViewport, currentSpace)) {
      // 选区之后页面已滚动/缩放/改视口：旧坐标无法可靠对应画面，请用户重新框选。
      invalidateStaleSelection();
      return;
    }
    // 选区、截图与裁切共用同一份视口坐标系快照；解码后再变视口也不会错位。
    const targetRect = { ...selection };
    const captureSpace = currentSpace;
    setBusy(true);
    const progress = showProgress(t('正在生成截图…'));
    let viewportChangedDuringCapture = false;
    const markViewportChanged = (): void => {
      viewportChangedDuringCapture = true;
    };
    const visualViewport = window.visualViewport;
    try {
      hideOverlayForCapture();
      window.addEventListener('scroll', markViewportChanged, true);
      window.addEventListener('resize', markViewportChanged);
      visualViewport?.addEventListener('resize', markViewportChanged);
      visualViewport?.addEventListener('scroll', markViewportChanged);
      await nextFrame();
      if (
        viewportChangedDuringCapture ||
        !viewportSnapshotsEqual(captureSpace, readViewportSnapshot())
      ) {
        throw new RegionCaptureError(
          'viewport-changed',
          regionCaptureErrorMessage('viewport-changed'),
        );
      }
      const dataUrl = await captureVisibleFrame();
      restoreOverlay();
      // 采集期间即使滚走又转回，监听标记也会命中；绝不能拿错位画面去裁切。
      if (
        viewportChangedDuringCapture ||
        !viewportSnapshotsEqual(captureSpace, readViewportSnapshot())
      ) {
        throw new RegionCaptureError(
          'viewport-changed',
          regionCaptureErrorMessage('viewport-changed'),
        );
      }
      // captureVisibleFrame 已在内部恢复可见；restoreOverlay 保底处理异常路径。
      const img = await loadImage(dataUrl);
      let crop: ReturnType<typeof computeCropRect>;
      try {
        crop = computeCropRect({
          rect: targetRect,
          viewportCssWidth: captureSpace.viewportWidth,
          viewportCssHeight: captureSpace.viewportHeight,
          imageWidth: img.naturalWidth,
          imageHeight: img.naturalHeight,
          visualViewport: {
            scale: captureSpace.visualViewportScale,
            width: captureSpace.visualViewportWidth,
            height: captureSpace.visualViewportHeight,
            offsetLeft: captureSpace.visualViewportOffsetLeft,
            offsetTop: captureSpace.visualViewportOffsetTop,
          },
          visualViewportTrusted: captureSpace.visualViewportTrusted,
        });
      } catch {
        // 可视区域/缩放元数据不完整或自相矛盾：拒绝裁切，绝不能按布局视口猜错图。
        throw new RegionCaptureError(
          'viewport-changed',
          regionCaptureErrorMessage('viewport-changed'),
        );
      }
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
        if (result.outcome === 'queued') {
          showToast(t('已暂存，打开 Fullfold 后自动存入'));
          close();
        } else if (result.outcome === 'exists') {
          showToast(t('这张截图已经在库里'));
          close();
        } else if (result.outcome === 'saved' || result.outcome === undefined) {
          showToast(t('区域截图已存入 Fullfold'));
          close();
        } else {
          restoreOverlay();
          showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
          setBusy(false);
        }
      } else {
        restoreOverlay();
        showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
        setBusy(false);
      }
    } catch (error) {
      restoreOverlay();
      progress.close();
      if (error instanceof RegionCaptureError && error.kind === 'viewport-changed') {
        clearInvalidSelection();
      }
      const message = error instanceof Error ? error.message : t('保存失败，请重试');
      showToast(message, { error: true, durationMs: 4800 });
      setBusy(false);
    } finally {
      window.removeEventListener('scroll', markViewportChanged, true);
      window.removeEventListener('resize', markViewportChanged);
      visualViewport?.removeEventListener('resize', markViewportChanged);
      visualViewport?.removeEventListener('scroll', markViewportChanged);
    }
  };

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
