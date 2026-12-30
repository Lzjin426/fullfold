/**
 * 场景 2 & 4b：网页图片拖拽投递（Drag-to-Save，第 3 版交互）与 Alt+右键秒存原图。
 *
 * - 只有从图片开始的拖拽才进入拖拽态；普通文字/链接拖拽不拦截、不显示任何浮层；
 * - 起拖时把浏览器原生大图拖影替换为 45px 小缩略图，避免大幅原图遮挡页面；
 * - 接收区约 152×54、圆角 15，定在起拖点右上方（右 112 / 上 66），不追鼠标；
 *   边缘空间不足左右/上下翻转，窄窗留边；
 * - 拖入接收区变蓝并把图标换成拖图缩略图、文案「松开保存」；移出复原；
 *   只有区内松手才存原图；外放、Esc、拖出窗口、拖拽结束都彻底收起；
 * - 保存成功/失败在接收区就地反馈，失败绝不报成功；开关关闭时不干扰网页拖放。
 */
import { t } from '../lib/i18n';
import {
  DRAG_SAVE_ENABLED_KEY,
  SAVE_REQUEST_TIMEOUT_MS,
  dragSaveEnabledFrom,
} from '../lib/contentSettings';
export { SAVE_REQUEST_TIMEOUT_MS };
import {
  dockHot,
  dockVisible,
  hotDropTargetRect,
  initialDragState,
  layoutDropTarget,
  pointInDropTarget,
  reduceDragState,
  type DragState,
  type DropTargetLayout,
} from '../lib/dragState';
import { classifyCaptureError } from '../lib/captureThrottle';
import {
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_PAGE_VIDEO,
  type ActionResult,
} from '../lib/contentMessages';
import { extractImageInfo, type ExtractedImageInfo } from './imageInfo';
import { extractVideoDrag, videoForDragSurface, type VideoDragInfo } from './videoDrag';
import {
  BRAND_ICON_DATA_URL,
  installBrandIconFallback,
  setBrandIconSource,
  setBrandThumbSource,
} from './brandIcon';
import { createBrandIcon, ensureShadowRoot, removeEmptyShadowUi, showToast } from './ui';
import { withHardTimeout } from '../lib/timeout';
import { canonicalPageUrl } from '../lib/canonicalUrl';

interface SaveOutcome {
  ok: boolean;
  outcome?: string;
  message?: string;
  degraded?: boolean;
  note?: string;
}

interface DockFeedback {
  kind: 'done' | 'queued' | 'error';
  text: string;
}

const FEEDBACK_DONE_MS = 1600;
const FEEDBACK_QUEUED_MS = 3000;
const FEEDBACK_ERROR_MS = 4200;
const DRAG_GHOST_HOTSPOT = 22;

let enabled = true;
let state: DragState = initialDragState();
type DraggedImage = ExtractedImageInfo & { kind: 'image' };
type DraggedItem = DraggedImage | VideoDragInfo;
type PendingToken = object;

let dragged: DraggedItem | null = null;
let draggedThumbUrl = '';
let armedDraggable: HTMLElement | null = null;
let armedDraggablePrev: string | null = null;
let dockEl: HTMLDivElement | null = null;
let dockIconEl: HTMLImageElement | null = null;
let dockTitleEl: HTMLDivElement | null = null;
let layout: DropTargetLayout | null = null;
let pointerStart: { x: number; y: number } | null = null;
let ghostEl: HTMLDivElement | null = null;
let saving = false;
/** 当前保存中的类型与 dragged 解耦：松手后 dragend 清空 dragged 仍能准确显示视频/图片文案。 */
let savingKind: DraggedItem['kind'] | null = null;
let feedback: DockFeedback | null = null;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let saveSeq = 0;
let installed = false;
let storageListening = false;
/** 正在进行的保存占位：key → 本次请求的独占令牌，过期请求不得删掉新请求的占位。 */
const pendingSaveUrls = new Map<string, PendingToken>();
let activeSave: { key: string; token: PendingToken } | null = null;

export interface DragSaveInstallOptions {
  /** 是否自行注册 chrome.storage.onChanged（content/index 统一总线时传 false）。 */
  listenStorage?: boolean;
}

/** 供 content/index 的统一存储总线复用（也保留拖拽单测直接安装时自行监听）。 */
export function handleDragSaveStorageChange(
  changes: Record<string, { oldValue?: unknown; newValue?: unknown } | undefined>,
  area = 'local',
): void {
  if (area !== 'local' || !(DRAG_SAVE_ENABLED_KEY in changes)) return;
  setDragSaveEnabled(dragSaveEnabledFrom(changes[DRAG_SAVE_ENABLED_KEY]?.newValue));
}

const onStorageChanged = (
  changes: Record<string, chrome.storage.StorageChange>,
  area: string,
): void => {
  handleDragSaveStorageChange(changes, area);
};

function clearHideTimer(): void {
  if (hideTimer !== undefined) {
    clearTimeout(hideTimer);
    hideTimer = undefined;
  }
}

function clearGhost(): void {
  if (ghostEl) {
    ghostEl.remove();
    ghostEl = null;
  }
}

function buildDock(): HTMLDivElement {
  const dock = document.createElement('div');
  dock.className = 'ff-dock';
  dock.setAttribute('role', 'status');
  dock.setAttribute('aria-live', 'polite');
  dock.setAttribute('aria-label', t('存入 Fullfold'));
  const icon = createBrandIcon(28);
  icon.classList.add('ff-dock-icon');
  const title = document.createElement('div');
  title.className = 'ff-dock-title';
  title.textContent = t('存入 Fullfold');
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'ff-dock-close';
  close.setAttribute('aria-label', t('关闭'));
  close.textContent = '×';
  close.addEventListener('click', onDockCloseClick);
  dock.append(icon, title, close);
  dockIconEl = icon;
  dockTitleEl = title;
  return dock;
}

function applyDockVisual(): void {
  if (!dockEl || !dockIconEl || !dockTitleEl) return;
  const showFeedback = feedback !== null;
  const hot = !showFeedback && !saving && dockHot(state) && layout !== null;
  const visible = showFeedback || saving || dockVisible(state);
  const video = dragged?.kind === 'video' ? dragged : null;
  dockEl.classList.toggle('on', visible);
  dockEl.classList.toggle('hot', hot);
  dockEl.classList.toggle('saving', saving && !showFeedback);
  dockEl.classList.toggle('done', feedback?.kind === 'done');
  dockEl.classList.toggle('queued', feedback?.kind === 'queued');
  dockEl.classList.toggle('error', feedback?.kind === 'error');
  // 原图降级/旧端格式转换说明较长：在接收区定宽内换行，避免 504px 单行文案被视口截断。
  dockEl.classList.toggle('long', feedback !== null && feedback.text.length > 16);
  if (feedback) {
    setBrandIconSource(dockIconEl);
    dockTitleEl.textContent = feedback.text;
  } else if (saving) {
    setBrandIconSource(dockIconEl);
    dockTitleEl.textContent = savingKind === 'video' ? t('正在提交视频…') : t('正在保存原图…');
  } else if (hot) {
    const thumb = video
      ? draggedThumbUrl || video.poster || ''
      : draggedThumbUrl || (dragged as DraggedImage | null)?.url || BRAND_ICON_DATA_URL;
    if (thumb && thumb !== BRAND_ICON_DATA_URL) setBrandThumbSource(dockIconEl, thumb);
    else setBrandIconSource(dockIconEl);
    dockTitleEl.textContent = video
      ? video.unique
        ? t('松开下载视频')
        : video.reason || t('无法唯一确认这条视频，未保存')
      : t('松开保存');
  } else if (video) {
    const thumb = draggedThumbUrl || video.poster || '';
    if (thumb) setBrandThumbSource(dockIconEl, thumb);
    else setBrandIconSource(dockIconEl);
    dockTitleEl.textContent = video.unique
      ? t('松开下载视频')
      : video.reason || t('无法唯一确认这条视频，未保存');
  } else {
    setBrandIconSource(dockIconEl);
    dockTitleEl.textContent = t('存入 Fullfold');
  }
  dockEl.setAttribute('aria-label', dockTitleEl.textContent);
}

function showDock(start: { x: number; y: number }): void {
  clearHideTimer();
  const { container } = ensureShadowRoot();
  // 旧反馈淡出中又起拖：直接清掉旧节点，保证只存在一个接收区。
  for (const stale of Array.from(container.querySelectorAll('.ff-dock'))) stale.remove();
  dockEl = buildDock();
  container.append(dockEl);
  const width = dockEl.offsetWidth || 152;
  const height = dockEl.offsetHeight || 54;
  layout = layoutDropTarget(start.x, start.y, window.innerWidth, window.innerHeight, width, height);
  if (layout.width < 152) dockEl.style.width = `${layout.width}px`;
  if (layout.height < 54) dockEl.style.height = `${layout.height}px`;
  dockEl.style.left = `${layout.left}px`;
  dockEl.style.top = `${layout.top}px`;
  dockEl.style.transformOrigin = layout.transformOrigin;
  applyDockVisual();
  // 触发一次布局后再加 on，保证展开过渡从缩小态开始。
  void dockEl.offsetWidth;
  dockEl.classList.add('on');
}

function hideDock(options: { animated?: boolean } = {}): void {
  clearHideTimer();
  clearGhost();
  pointerStart = null;
  const el = dockEl;
  dockEl = null;
  dockIconEl = null;
  dockTitleEl = null;
  layout = null;
  dragged = null;
  draggedThumbUrl = '';
  state = initialDragState();
  if (!el) {
    removeEmptyShadowUi();
    return;
  }
  el.classList.remove('on', 'hot');
  el.style.pointerEvents = 'none';
  if (options.animated) {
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
    feedback = null;
    saving = false;
    savingKind = null;
    hideDock({ animated: true });
  }, delayMs);
}

/** 缩略图用页面上实际渲染的那张（已缓存/同尺寸），保存仍用解析出的高清原图。 */
function thumbnailUrlOf(info: DraggedItem): string {
  if (info.kind === 'video') return info.thumbUrl || info.poster || '';
  if (info.element instanceof HTMLImageElement) {
    return info.element.currentSrc || info.element.src || info.url;
  }
  return info.url;
}

function makeDragThumb(url: string): HTMLDivElement {
  const wrap = document.createElement('div');
  wrap.className = 'ff-drag-ghost';
  // 万一缩略图解码失败，拖影底下仍露出官方图标，不会变成破图或空白方块。
  wrap.style.backgroundImage = `url("${BRAND_ICON_DATA_URL}")`;
  wrap.style.backgroundSize = 'cover';
  wrap.style.backgroundPosition = 'center';
  const img = document.createElement('img');
  img.alt = '';
  img.draggable = false;
  installBrandIconFallback(img);
  if (url && url !== BRAND_ICON_DATA_URL) setBrandThumbSource(img, url);
  else setBrandIconSource(img);
  wrap.append(img);
  return wrap;
}

/** 用 45px 缩略图覆盖浏览器原生拖影；失败时退回 1×1 透明画布，至少不出现巨型原图。 */
function applyCustomDragImage(event: DragEvent, url: string): void {
  const dt = event.dataTransfer;
  if (!dt?.setDragImage) return;
  try {
    const { container } = ensureShadowRoot();
    clearGhost();
    ghostEl = makeDragThumb(url);
    container.append(ghostEl);
    dt.setDragImage(ghostEl, DRAG_GHOST_HOTSPOT, DRAG_GHOST_HOTSPOT);
  } catch {
    clearGhost();
    try {
      const canvas = document.createElement('canvas');
      canvas.width = 1;
      canvas.height = 1;
      dt.setDragImage(canvas, 0, 0);
    } catch {
      // 浏览器不支持 setDragImage 时保留网页自身拖拽行为。
    }
  }
}

function restoreArmedDraggable(): void {
  if (!armedDraggable) return;
  if (armedDraggablePrev === null) armedDraggable.removeAttribute('draggable');
  else armedDraggable.setAttribute('draggable', armedDraggablePrev);
  armedDraggable = null;
  armedDraggablePrev = null;
}

/** 视频画面本身默认可拖性因浏览器/站点而异：按下时临时开启，松手/结束立即还原，不拦截点击与控件。 */
function armVideoDraggable(event: PointerEvent): void {
  restoreArmedDraggable();
  const video = videoForDragSurface(event.target, event.clientY);
  if (!video) return;
  const prev = video.getAttribute('draggable');
  if (prev === 'true') return;
  armedDraggable = video;
  armedDraggablePrev = prev;
  video.setAttribute('draggable', 'true');
}

function pendingKeyOf(info: DraggedItem): string {
  return info.kind === 'video' ? info.key : info.url;
}

function acquirePending(key: string): PendingToken | null {
  if (pendingSaveUrls.has(key)) return null;
  const token: PendingToken = {};
  pendingSaveUrls.set(key, token);
  return token;
}

function releasePending(key: string, token: PendingToken): void {
  // 仅当占位仍属于本次请求时删除：过期请求不得清掉后来同 key 的新保存。
  if (pendingSaveUrls.get(key) === token) pendingSaveUrls.delete(key);
}

/** 取消当前保存：递增序号使在途回包过期，并立即释放本次去重占位。 */
function abandonActiveSave(): void {
  saveSeq += 1;
  if (activeSave) {
    releasePending(activeSave.key, activeSave.token);
    activeSave = null;
  }
  saving = false;
  savingKind = null;
}

/** 带硬超时的统一保存请求；无论成功、失败、超时都在 finally 释放本次占位。 */
async function requestSave(info: DraggedItem, token: PendingToken): Promise<SaveOutcome> {
  const key = pendingKeyOf(info);
  try {
    const sent = await withHardTimeout<ActionResult | undefined>(
      () =>
        (info.kind === 'video'
          ? chrome.runtime.sendMessage({
              type: MSG_SAVE_PAGE_VIDEO,
              pageUrl: info.pageUrl,
              pageTitle: document.title,
              title: info.title || document.title,
              ...(info.mediaUrl ? { mediaUrl: info.mediaUrl } : {}),
              ...(info.poster ? { poster: info.poster } : {}),
              ...(info.width ? { width: info.width } : {}),
              ...(info.height ? { height: info.height } : {}),
            })
          : chrome.runtime.sendMessage({
              type: MSG_SAVE_PAGE_IMAGE,
              url: info.url,
              pageUrl: canonicalPageUrl(document, location.href),
              pageTitle: document.title,
              ...(info.fallbackUrls && info.fallbackUrls.length > 0
                ? { fallbackUrls: info.fallbackUrls }
                : {}),
              alt: info.alt,
              caption: info.caption,
              width: info.width,
              height: info.height,
              ...(info.sourceUrl ? { sourceUrl: info.sourceUrl } : {}),
              ...(info.author ? { author: info.author } : {}),
              ...(info.publishedAt ? { publishedAt: info.publishedAt } : {}),
            })) as Promise<ActionResult | undefined>,
      SAVE_REQUEST_TIMEOUT_MS,
    );
    if (sent.timedOut) {
      return { ok: false, message: t('这次保存等待超时，桌面端可能正忙。稍等几秒后可以重试。') };
    }
    return outcomeFromResult(sent.value);
  } catch (error) {
    return saveErrorOutcome(error);
  } finally {
    releasePending(key, token);
  }
}

function outcomeFromResult(result: ActionResult | undefined): SaveOutcome {
  if (result?.ok && result.outcome !== 'unknown') {
    return {
      ok: true,
      outcome: result.outcome,
      degraded: result.degraded,
      note: result.note || result.message,
    };
  }
  if (result?.ok && result.outcome === 'unknown') {
    return {
      ok: false,
      outcome: 'unknown',
      message: result.detail || t('桌面端没有确认保存结果，请稍后重试。'),
    };
  }
  return {
    ok: false,
    outcome: result?.outcome,
    message: result?.detail || result?.message || t('保存失败，请重试'),
  };
}

function saveErrorOutcome(error: unknown): SaveOutcome {
  const kind = classifyCaptureError(error);
  if (kind === 'context') {
    return { ok: false, message: t('插件刚更新或重载过，请刷新页面后重试。') };
  }
  if (kind === 'port-closed') {
    return { ok: false, message: t('与后台的连接中断，请稍后重试；若仍失败请刷新页面。') };
  }
  return { ok: false, message: t('保存失败，请重试') };
}

/** 拖拽松手后：接收区就地展示保存中 → 成功/失败，再轻淡收起。 */
async function saveDraggedInDock(info: DraggedItem): Promise<void> {
  const id = ++saveSeq;
  saving = true;
  savingKind = info.kind;
  feedback = null;
  applyDockVisual();

  const key = pendingKeyOf(info);
  const token = acquirePending(key);
  let result: SaveOutcome;
  if (!token) {
    result = {
      ok: false,
      message:
        info.kind === 'video'
          ? t('这条视频正在提交，请稍候。')
          : t('这张图片正在保存，请稍候。'),
    };
  } else {
    activeSave = { key, token };
    try {
      result = await requestSave(info, token);
    } catch {
      result = { ok: false, message: t('保存失败，请重试') };
    } finally {
      if (activeSave?.token === token) activeSave = null;
      if (id === saveSeq) {
        saving = false;
        savingKind = null;
      }
    }
  }
  if (id !== saveSeq) return;
  saving = false;
  savingKind = null;
  let next: DockFeedback;
  const degradedNote = result.ok && result.degraded && result.note ? result.note : '';
  const note = result.ok && result.note ? result.note : '';
  if (!result.ok) {
    next = { kind: 'error', text: result.message || t('保存失败，请重试') };
  } else if (result.outcome === 'queued') {
    // 离线队列不是已入库：明确告诉用户已暂存，绝不显示「已存原图」或「已提交下载」。
    const queued =
      info.kind === 'video'
        ? t('已暂存，打开 Fullfold 后自动登记（不自动下载）')
        : t('已暂存，打开 Fullfold 后自动存入');
    next = { kind: 'queued', text: note ? `${queued} ${note}` : queued };
  } else if (result.outcome === 'exists') {
    const exists = info.kind === 'video' ? t('视频已在库中，未重复下载') : t('已在库中');
    next = { kind: 'done', text: degradedNote ? `${exists} ${degradedNote}` : exists };
  } else if (result.outcome === 'saved' || result.outcome === undefined) {
    // 视频 202 只表示已提交给桌面端：绝不写成「已下载」。
    const done = info.kind === 'video' ? t('已提交下载') : t('已存原图');
    next = { kind: 'done', text: degradedNote || (info.kind === 'video' && note ? note : done) };
  } else {
    next = { kind: 'error', text: t('桌面端没有确认保存结果，请稍后重试。') };
  }
  feedback = next;
  applyDockVisual();
  scheduleDockFade(
    next.kind === 'error'
      ? FEEDBACK_ERROR_MS
      : next.kind === 'queued'
        ? FEEDBACK_QUEUED_MS
        : FEEDBACK_DONE_MS,
  );
}

/** Alt+右键：就近轻提示，不占用拖拽接收区。 */
async function saveImageWithToast(
  info: ExtractedImageInfo,
  anchor?: { x: number; y: number },
): Promise<void> {
  // 同一张图还在保存中：保留第一张提示等待结果，不重复发请求也不顶掉原提示。
  const token = acquirePending(info.url);
  if (!token) return;
  let toast: ReturnType<typeof showToast> | null = null;
  let result: SaveOutcome;
  try {
    toast = showToast(t('正在获取高清原图…'), { anchor, durationMs: 0 });
    result = await requestSave({ kind: 'image', ...info }, token);
  } catch {
    releasePending(info.url, token);
    result = { ok: false, message: t('保存失败，请重试') };
  }
  if (!toast) return;
  const note = result.ok && result.degraded && result.note ? result.note : '';
  if (result.ok && result.outcome === 'queued') {
    const base = t('已暂存，打开 Fullfold 后自动存入');
    toast.update(note ? `${base} ${note}` : base, { durationMs: 2600 });
  } else if (result.ok && result.outcome === 'exists') {
    const base = t('已在库中，未重复保存');
    toast.update(note ? `${base} ${note}` : base, { durationMs: 2600 });
  } else if (result.ok && (result.outcome === 'saved' || result.outcome === undefined)) {
    toast.update(note || t('已存入 Fullfold'), { durationMs: note ? 3000 : 2200 });
  } else if (!result.ok) {
    toast.update(result.message || t('保存失败，请重试'), { error: true, durationMs: 3600 });
  } else {
    toast.update(t('桌面端没有确认保存结果，请稍后重试。'), { error: true, durationMs: 3600 });
  }
}

function isInsideTarget(x: number, y: number): boolean {
  if (!layout) return false;
  // 变蓝时 CSS 会把接收区按 transformOrigin 放大 3.5%：命中范围必须同步放大，
  // 否则蓝区最外沿看起来可收、松手却判成区外而无法保存。
  const rect = state.phase === 'over' ? hotDropTargetRect(layout) : layout;
  return pointInDropTarget(rect, x, y);
}

function setHot(over: boolean): void {
  if (saving || feedback || !dragged) return;
  if (over && state.phase === 'armed') {
    state = reduceDragState(state, { type: 'dock-enter' });
    applyDockVisual();
  } else if (!over && state.phase === 'over') {
    state = reduceDragState(state, { type: 'dock-leave' });
    applyDockVisual();
  }
}

function cancelActiveDrag(): void {
  if (saving || feedback) return;
  if (state.phase === 'idle' && !dragged) {
    clearGhost();
    restoreArmedDraggable();
    return;
  }
  saveSeq += 1;
  state = reduceDragState(state, { type: 'cancel' });
  dragged = null;
  feedback = null;
  restoreArmedDraggable();
  hideDock();
}

/** 保存中/反馈态由用户主动收起（Esc 或关闭按钮）：立即释放占位，在途回包按过期忽略。 */
function dismissDock(): void {
  clearHideTimer();
  abandonActiveSave();
  feedback = null;
  state = reduceDragState(state, { type: 'cancel' });
  dragged = null;
  restoreArmedDraggable();
  hideDock();
}

function onDockCloseClick(event: MouseEvent): void {
  event.preventDefault();
  event.stopPropagation();
  event.stopImmediatePropagation();
  if (!saving && !feedback) return;
  dismissDock();
}

function completeDrop(event: DragEvent): void {
  if (!enabled || !dragged || saving || feedback) return;
  if (!isInsideTarget(event.clientX, event.clientY)) {
    setHot(false);
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  const info = dragged;
  dragged = null;
  pointerStart = null;
  state = reduceDragState(state, { type: 'drop' });
  feedback = null;
  clearGhost();
  if (info.kind === 'video' && !info.unique) {
    // 无法唯一确认视频：明确提示，不保存条目、不下载、不误存封面。
    feedback = { kind: 'error', text: info.reason || t('无法唯一确认这条视频，未保存') };
    applyDockVisual();
    scheduleDockFade(FEEDBACK_ERROR_MS);
    return;
  }
  void saveDraggedInDock(info);
}

function onPointerUp(): void {
  // 单击/暂停/进度条操作不产生 dragstart：按下后立即还原临时可拖性。
  restoreArmedDraggable();
  pointerStart = null;
}

function onPointerDown(event: PointerEvent): void {
  if (!enabled) return;
  if (event.button !== 0) return;
  if (typeof event.isPrimary === 'boolean' && !event.isPrimary) return;
  pointerStart = { x: event.clientX, y: event.clientY };
  armVideoDraggable(event);
}

function onDragEnter(event: DragEvent): void {
  if (!enabled || !dragged || saving || feedback || !dockVisible(state)) return;
  const over = isInsideTarget(event.clientX, event.clientY);
  if (over) {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  }
  setHot(over);
}

function onDocumentDragOver(event: DragEvent): void {
  if (!enabled || !dragged || saving || feedback || !dockVisible(state)) return;
  const { clientX: x, clientY: y } = event;
  if (x <= 0 || y <= 0 || x >= window.innerWidth || y >= window.innerHeight) {
    // 拖出窗口：彻底收起，回到窗口内也不恢复。
    cancelActiveDrag();
    return;
  }
  const over = isInsideTarget(x, y);
  if (over) {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  }
  setHot(over);
}

function onDocumentDrop(event: DragEvent): void {
  if (!enabled || !dragged || saving || feedback) return;
  if (!isInsideTarget(event.clientX, event.clientY)) {
    // 区外松手：不拦截网页自己的 drop，同时立刻彻底收起接收区。
    cancelActiveDrag();
    return;
  }
  completeDrop(event);
}

function onDragLeave(event: DragEvent): void {
  if (!enabled || !dragged || saving || feedback) return;
  // relatedTarget 为空表示离开整个文档/窗口；页面内部元素切换不收起。
  if (event.relatedTarget === null) cancelActiveDrag();
}

function onDragStart(event: DragEvent): void {
  if (!enabled) return;
  // 视频优先于图片：拖播放器封面/画面时不能误存封面原图。
  const video = extractVideoDrag(event.target);
  const info: DraggedItem | null = video
    ? video
    : (() => {
        const image = extractImageInfo(event.target);
        return image ? ({ kind: 'image', ...image } as DraggedImage) : null;
      })();
  if (!info) {
    pointerStart = null;
    restoreArmedDraggable();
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
  const start = pointerStart ?? { x: event.clientX || 0, y: event.clientY || 0 };
  pointerStart = null;
  abandonActiveSave();
  feedback = null;
  dragged = info;
  draggedThumbUrl = thumbnailUrlOf(info);
  const key = info.kind === 'video' ? info.key : info.url;
  state = reduceDragState(state, { type: 'dragstart-image' }, key);
  applyCustomDragImage(event, draggedThumbUrl);
  showDock(start);
}

function onDragEnd(): void {
  pointerStart = null;
  restoreArmedDraggable();
  clearGhost();
  if (!enabled) {
    if (!saving && !feedback) hideDock();
    return;
  }
  if (saving || feedback) {
    // 区内松手后的保存/反馈流程继续；拖拽结束本身不再保留拖拽态。
    state = initialDragState();
    dragged = null;
    return;
  }
  if (state.phase === 'idle' && !dragged) {
    hideDock();
    return;
  }
  saveSeq += 1;
  state = reduceDragState(state, { type: 'dragend' });
  dragged = null;
  hideDock();
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.key !== 'Escape' || !enabled) return;
  if (saving || (feedback && dockEl)) {
    // 保存中/反馈态 Esc 立刻收起，不把按键透传给网页输入框或页面快捷键。
    event.preventDefault();
    event.stopPropagation();
    event.stopImmediatePropagation();
    dismissDock();
    return;
  }
  if (!dockVisible(state)) return;
  cancelActiveDrag();
}

function onWindowBlur(): void {
  if (!enabled) return;
  if (dragged && !saving && !feedback) cancelActiveDrag();
  else clearGhost();
}

function onViewportChange(): void {
  if (!enabled) return;
  if (dragged && !saving && !feedback) cancelActiveDrag();
}

function onContextMenu(event: MouseEvent): void {
  if (!enabled || !event.altKey) return;
  // 视频/播放器封面不走 Alt+右键存图，避免把封面当原图保存。
  if (extractVideoDrag(event.target)) return;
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
    abandonActiveSave();
    feedback = null;
    state = reduceDragState(state, { type: 'cancel' });
    dragged = null;
    clearHideTimer();
    clearGhost();
    restoreArmedDraggable();
    hideDock();
  }
}

export function installDragSave(options: DragSaveInstallOptions = {}): void {
  if (installed) return;
  installed = true;
  chrome.storage.local
    .get(DRAG_SAVE_ENABLED_KEY)
    .then((stored) => {
      const value = (stored as Record<string, unknown>)[DRAG_SAVE_ENABLED_KEY];
      setDragSaveEnabled(dragSaveEnabledFrom(value));
    })
    .catch(() => undefined);
  if (options.listenStorage !== false) {
    chrome.storage.onChanged?.addListener(onStorageChanged);
    storageListening = true;
  }
  window.addEventListener('pointerdown', onPointerDown, true);
  window.addEventListener('pointerup', onPointerUp, true);
  window.addEventListener('pointercancel', onPointerUp, true);
  window.addEventListener('dragstart', onDragStart, true);
  window.addEventListener('dragend', onDragEnd, true);
  window.addEventListener('dragenter', onDragEnter, true);
  window.addEventListener('dragover', onDocumentDragOver, true);
  window.addEventListener('drop', onDocumentDrop, true);
  window.addEventListener('dragleave', onDragLeave, true);
  window.addEventListener('keydown', onKeyDown, true);
  window.addEventListener('contextmenu', onContextMenu, true);
  window.addEventListener('blur', onWindowBlur);
  window.addEventListener('resize', onViewportChange);
  window.addEventListener('scroll', onViewportChange, true);
}

/** 测试/热重载清理全局监听，真实页面内容脚本只安装一次。 */
export function uninstallDragSave(): void {
  if (!installed) return;
  installed = false;
  if (storageListening) {
    chrome.storage.onChanged?.removeListener?.(onStorageChanged);
    storageListening = false;
  }
  window.removeEventListener('pointerdown', onPointerDown, true);
  window.removeEventListener('pointerup', onPointerUp, true);
  window.removeEventListener('pointercancel', onPointerUp, true);
  window.removeEventListener('dragstart', onDragStart, true);
  window.removeEventListener('dragend', onDragEnd, true);
  window.removeEventListener('dragenter', onDragEnter, true);
  window.removeEventListener('dragover', onDocumentDragOver, true);
  window.removeEventListener('drop', onDocumentDrop, true);
  window.removeEventListener('dragleave', onDragLeave, true);
  window.removeEventListener('keydown', onKeyDown, true);
  window.removeEventListener('contextmenu', onContextMenu, true);
  window.removeEventListener('blur', onWindowBlur);
  window.removeEventListener('resize', onViewportChange);
  window.removeEventListener('scroll', onViewportChange, true);
  abandonActiveSave();
  feedback = null;
  state = initialDragState();
  dragged = null;
  clearHideTimer();
  clearGhost();
  restoreArmedDraggable();
  hideDock();
}

/** 测试/调试：当前拖拽状态只读快照。 */
export function currentDragState(): DragState {
  return state;
}
