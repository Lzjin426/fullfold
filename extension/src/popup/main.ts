import './popup.css';

import { checkUrl, fetchStatus, pairBridge, probeBridge, probeBridgeProtocol, sendCapture } from '../lib/bridge';
import type { BridgeFolder, CapturePayload, CaptureReport } from '../lib/types';
import {
  articleFullySaved,
  articleResultDetail,
  captureArticleWithVideos,
  type ArticleFlowDeps,
  type ArticleFlowResult,
} from '../lib/articleVideos';
import { chromeLocalDiagStore, createDiagLogger, relaySink, storeSink } from '../lib/diagLog';
import { discoverArticleVideos } from '../lib/videoDiscover';
import {
  awaitCommittedVideos,
  awaitPrefetchedVideos,
  commitProgressText,
  parseJobStates,
  prefetchProgressText,
  VIDEO_JOBS_KEY,
  VIDEO_MSG,
  type CommittedVideosResult,
  type VideoJobState,
  type VideoPrefetchResponse,
  type VideoSaveRequest,
  type VideoSaveResponse,
} from '../lib/videoJob';
import {
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_IMAGES_PER_CAPTURE,
  sourceFromPage,
} from '../lib/payload';
import type { CaptureOptions } from '../lib/payload';
import { collectPageImages } from '../lib/collect';
import type { CollectedPageImage, CollectPageImagesResult } from '../lib/collect';
import {
  detectSelectionInTab,
  extractArticleFromTab,
  extractSelectionFromTab,
  isCapturablePage,
} from '../lib/tabExtract';
import type { ExtractedArticle } from '../lib/article';
import { enrichPayloadWithImageBytes, upgradeImageUrl } from '../lib/imageFetch';
import { clearToken, enqueueOffline, loadOfflineQueue, loadToken, saveToken } from '../lib/session';
import { describeFailure } from '../lib/errors';
import { initVideoPanel, type VideoMessageKind } from './videos';

type ConnState = 'checking' | 'ready' | 'not_running' | 'unpaired' | 'no_library' | 'unsupported' | 'error';
type TabView = 'article' | 'images' | 'videos';
type CardKind = 'ok' | 'warn' | 'err' | 'info';
/** selection：打开弹窗时页面有选区，只保存选中部分；page：整页（可从 selection 单向切到 page） */
type CaptureMode = 'selection' | 'page';

type OpState =
  | { type: 'saving'; title: string; detail: string; progress: number | null }
  | { type: 'warn'; title: string; detail: string }
  | { type: 'failed'; title: string; detail: string; suggestImages: boolean }
  | { type: 'success'; title: string; detail: string };

interface State {
  tab: chrome.tabs.Tab | null;
  token: string | null;
  port: number | null;
  pageUrl: string;
  pageTitle: string;
  images: CollectedPageImage[];
  scanned: boolean;
  scanning: boolean;
  scanError: boolean;
  pendingScan: boolean;
  checking: boolean;
  saved: boolean;
  selected: Set<string>;
  folders: BridgeFolder[];
  tags: string[];
  busy: boolean;
  tabView: TabView;
  mode: CaptureMode;
  conn: ConnState;
  connNote: string;
  library: string | null;
  inbox: number;
  offlineCount: number;
  op: OpState | null;
  retry: (() => Promise<void>) | null;
}

const state: State = {
  tab: null,
  token: null,
  port: null,
  pageUrl: '',
  pageTitle: '',
  images: [],
  scanned: false,
  scanning: false,
  scanError: false,
  pendingScan: false,
  checking: false,
  saved: false,
  selected: new Set(),
  folders: [],
  tags: [],
  busy: false,
  tabView: 'article',
  mode: 'page',
  conn: 'checking',
  connNote: '',
  library: null,
  inbox: 0,
  offlineCount: 0,
  op: null,
  retry: null,
};

const MAX_SHOWN = 80;

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing element #${id}`);
  return node as T;
}

const els = {
  badge: el<HTMLSpanElement>('bridge-badge'),
  badgeText: el<HTMLSpanElement>('bridge-badge-text'),
  recheckBtn: el<HTMLButtonElement>('recheck-btn'),
  bannerSlot: el<HTMLDivElement>('banner-slot'),
  pairPanel: el<HTMLElement>('pair-panel'),
  pairCode: el<HTMLInputElement>('pair-code'),
  pairBtn: el<HTMLButtonElement>('pair-btn'),
  mainContent: el<HTMLDivElement>('main-content'),
  tabArticle: el<HTMLButtonElement>('tab-article'),
  tabImages: el<HTMLButtonElement>('tab-images'),
  tabVideos: el<HTMLButtonElement>('tab-videos'),
  articlePane: el<HTMLElement>('article-pane'),
  imagesPane: el<HTMLElement>('images-pane'),
  videosPane: el<HTMLElement>('videos-pane'),
  pageThumb: el<HTMLDivElement>('page-thumb'),
  pageInitial: el<HTMLSpanElement>('page-initial'),
  pageTitle: el<HTMLDivElement>('page-title'),
  pageDomain: el<HTMLSpanElement>('page-domain'),
  savedBadge: el<HTMLSpanElement>('saved-badge'),
  folderSelect: el<HTMLSelectElement>('folder-select'),
  tagsInput: el<HTMLInputElement>('tags-input'),
  tagChips: el<HTMLDivElement>('tag-chips'),
  imageCount: el<HTMLSpanElement>('image-count'),
  imageSummary: el<HTMLSpanElement>('image-summary'),
  scanMoreBtn: el<HTMLButtonElement>('scan-more-btn'),
  toggleAllBtn: el<HTMLButtonElement>('toggle-all'),
  grid: el<HTMLDivElement>('image-grid'),
  saveImagesBtn: el<HTMLButtonElement>('save-images-btn'),
  saveArticleBtn: el<HTMLButtonElement>('save-article-btn'),
  saveSelectionBtn: el<HTMLButtonElement>('save-selection-btn'),
  saveSelectionLabel: el<HTMLSpanElement>('save-selection-label'),
  fullPageBtn: el<HTMLButtonElement>('full-page-btn'),
  footerLib: el<HTMLSpanElement>('footer-lib'),
  unpairBtn: el<HTMLButtonElement>('unpair-btn'),
};

let opTimer: ReturnType<typeof setTimeout> | undefined;

function capturable(): boolean {
  return Boolean(state.tab?.id && isCapturablePage(state.tab?.url));
}

function pageHost(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/* ------------------------------------------------------------------ */
/* 顶部固定提示区                                                       */
/* ------------------------------------------------------------------ */

interface CardAction {
  label: string;
  onClick: () => void;
}

function clearOpTimer(): void {
  if (opTimer !== undefined) {
    clearTimeout(opTimer);
    opTimer = undefined;
  }
}

function setOp(op: OpState | null, autoHideMs = 0): void {
  clearOpTimer();
  state.op = op;
  renderBanners();
  if (op && autoHideMs > 0) {
    opTimer = setTimeout(() => {
      state.op = null;
      opTimer = undefined;
      renderBanners();
    }, autoHideMs);
  }
}

function alertCard(
  kind: CardKind,
  title: string,
  desc: string,
  actions: CardAction[] = [],
  closable = false,
  progress: number | null = null,
): HTMLElement {
  const card = document.createElement('div');
  card.className = `alert-card ${kind}`;

  const icon = document.createElement('span');
  icon.className = 'alert-icon';
  icon.setAttribute('aria-hidden', 'true');
  icon.textContent = kind === 'ok' ? '✓' : kind === 'err' ? '×' : kind === 'warn' ? '!' : 'ℹ';
  card.append(icon);

  const body = document.createElement('div');
  body.className = 'alert-body';

  const titleNode = document.createElement('div');
  titleNode.className = 'alert-title';
  titleNode.textContent = title;
  body.append(titleNode);

  if (desc) {
    const descNode = document.createElement('div');
    descNode.className = 'alert-desc';
    descNode.textContent = desc;
    body.append(descNode);
  }

  if (progress !== null) {
    const track = document.createElement('div');
    track.className = 'progress-bar';
    const fill = document.createElement('div');
    fill.className = 'progress-fill';
    fill.style.width = `${Math.max(6, Math.round(progress * 100))}%`;
    track.append(fill);
    body.append(track);
  }

  if (actions.length > 0) {
    const row = document.createElement('div');
    row.className = 'alert-actions';
    for (const action of actions) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'mini-btn';
      btn.textContent = action.label;
      btn.addEventListener('click', action.onClick);
      row.append(btn);
    }
    body.append(row);
  }

  card.append(body);

  if (closable) {
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'alert-close';
    close.setAttribute('aria-label', '关闭提示');
    close.textContent = '×';
    close.addEventListener('click', () => setOp(null));
    card.append(close);
  }

  return card;
}

function connectionCard(): HTMLElement | null {
  switch (state.conn) {
    case 'not_running': {
      const desc =
        '你仍可以直接保存，内容会先暂存在离线队列' +
        (state.offlineCount > 0 ? `（已有 ${state.offlineCount} 条待同步）` : '') +
        '，打开软件后会自动入库。';
      const actions: CardAction[] = [{ label: '重新检测', onClick: () => void recheck() }];
      if (state.offlineCount > 0) {
        actions.push({ label: `立即同步（${state.offlineCount}）`, onClick: () => void handleFlushOffline() });
      }
      return alertCard('warn', 'Fullfold 桌面端当前没有打开', desc, actions);
    }
    case 'unpaired': {
      const title = state.connNote
        ? '配对已失效，需要重新配对'
        : '已找到 Fullfold 桌面端，完成配对即可开始剪藏';
      const desc = state.connNote || '只需配对一次，后续右键和快捷键都会自动连接。';
      return alertCard('info', title, desc);
    }
    case 'no_library':
      return alertCard(
        'warn',
        '桌面端还没有选择储存库',
        '请先在 Fullfold 窗口里新建或打开一个储存库，再点击重新检测。',
        [{ label: '重新检测', onClick: () => void recheck() }],
      );
    case 'unsupported':
      return alertCard(
        'warn',
        '当前页面不支持剪藏',
        '浏览器内置页、扩展商店、PDF 或空白页受系统限制无法读取，请切换到普通网页再试。',
      );
    case 'error':
      return alertCard('err', '连接 Fullfold 出错', state.connNote || '请重新检测，或确认桌面端正在运行。', [
        { label: '重新检测', onClick: () => void recheck() },
      ]);
    default:
      return null;
  }
}

function opCard(op: OpState): HTMLElement {
  if (op.type === 'saving') {
    return alertCard('info', op.title, op.detail, [], false, op.progress === null ? 0.12 : op.progress);
  }
  if (op.type === 'failed') {
    const actions: CardAction[] = [];
    if (state.retry) {
      actions.push({
        label: '立即重试',
        onClick: () => {
          const retry = state.retry;
          setOp(null);
          if (retry) void retry();
        },
      });
    }
    if (op.suggestImages && capturable() && state.tabView !== 'images') {
      actions.push({
        label: '改存精选图片',
        onClick: () => {
          setOp(null);
          void switchTab('images');
        },
      });
    }
    return alertCard('err', op.title, op.detail, actions, true);
  }
  if (op.type === 'warn') {
    const actions: CardAction[] = [];
    if (state.offlineCount > 0) {
      actions.push({ label: `立即同步（${state.offlineCount}）`, onClick: () => void handleFlushOffline() });
    }
    return alertCard('warn', op.title, op.detail, actions);
  }
  return alertCard('ok', op.title, op.detail, [], true);
}

function renderBanners(): void {
  const cards: HTMLElement[] = [];
  if (state.op) {
    cards.push(opCard(state.op));
  } else {
    const conn = connectionCard();
    if (conn) cards.push(conn);
  }
  els.bannerSlot.replaceChildren(...cards);
}

/* ------------------------------------------------------------------ */
/* 顶栏 / 主体 / 底栏                                                   */
/* ------------------------------------------------------------------ */

function setConnBadge(): void {
  const map: Record<ConnState, { text: string; cls: string }> = {
    checking: { text: '检测中', cls: 'checking' },
    ready: { text: '已连接', cls: 'ok' },
    not_running: { text: '软件未开', cls: 'err' },
    unpaired: { text: '未配对', cls: 'warn' },
    no_library: { text: '未选库', cls: 'warn' },
    unsupported: { text: '不可剪藏', cls: '' },
    error: { text: '连接异常', cls: 'err' },
  };
  const item = map[state.conn];
  els.badgeText.textContent = item.text;
  els.badge.className = `conn-pill ${item.cls}`.trim();
  els.badge.title =
    state.conn === 'ready' && state.library ? `已连接到图库「${state.library}」` : '连接状态';
}

function footerText(): string {
  switch (state.conn) {
    case 'ready':
      return state.library ? `当前库：${state.library} · 收件箱 ${state.inbox}` : '桌面端尚未打开任何储存库';
    case 'not_running':
      return '等待 Fullfold 桌面端启动…';
    case 'unpaired':
      return '尚未绑定本地储存库';
    case 'no_library':
      return '桌面端尚未打开任何储存库';
    case 'unsupported':
      return '当前页面不支持捕获';
    case 'error':
      return '连接状态异常';
    default:
      return '正在检测 Fullfold 桌面端…';
  }
}

function renderPageCard(): void {
  const host = state.pageUrl ? pageHost(state.pageUrl) : '';
  const title = state.pageTitle || host || '当前页面';
  els.pageTitle.textContent = title;
  els.pageTitle.title = title;
  els.pageDomain.textContent = host || '—';
  const initial = (host.replace(/^www\./i, '').charAt(0) || 'F').toUpperCase();
  els.pageInitial.textContent = initial;
  els.pageThumb.replaceChildren(els.pageInitial);
  const favicon = state.tab?.favIconUrl;
  if (favicon && /^(https?:|data:image\/)/i.test(favicon)) {
    const img = document.createElement('img');
    img.alt = '';
    img.src = favicon;
    img.addEventListener('error', () => img.remove());
    els.pageThumb.append(img);
  }
  els.savedBadge.classList.toggle('hidden', !state.saved);
}

function renderTabs(): void {
  const showTabs = state.conn !== 'unpaired' && state.conn !== 'unsupported';
  document.body.classList.toggle('unsupported-page', state.conn === 'unsupported');
  els.mainContent.classList.toggle('hidden', !showTabs);
  const views: Array<[TabView, HTMLButtonElement, HTMLElement]> = [
    ['article', els.tabArticle, els.articlePane],
    ['images', els.tabImages, els.imagesPane],
    ['videos', els.tabVideos, els.videosPane],
  ];
  for (const [view, tabBtn, pane] of views) {
    const isActive = state.tabView === view;
    tabBtn.classList.toggle('active', isActive);
    tabBtn.setAttribute('aria-selected', String(isActive));
    pane.classList.toggle('hidden', !isActive);
  }
}

function renderImageSummary(): void {
  if (state.scanning) {
    els.imageSummary.textContent = '正在读取页面图片…';
  } else if (state.scanError) {
    els.imageSummary.textContent = '没能读取页面图片';
  } else if (!state.scanned) {
    els.imageSummary.textContent = '还没有扫描这个页面';
  } else if (state.images.length === 0) {
    els.imageSummary.textContent = '没有找到可保存的图片';
  } else {
    els.imageSummary.textContent = `已选 ${state.selected.size} / ${state.images.length} 张`;
  }

  const hasImages = state.images.length > 0;
  els.imageCount.textContent = String(state.images.length);
  els.imageCount.classList.toggle('hidden', !hasImages);
}

function updateControls(): void {
  const canCapture = capturable();
  const blocked = state.busy || !canCapture || state.conn === 'no_library';

  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.recheckBtn.disabled = state.busy || state.checking;
  els.unpairBtn.classList.toggle('hidden', !state.token);
  els.unpairBtn.disabled = state.busy;
  const inSelectionMode = state.mode === 'selection';
  // 选区模式只收集选区内的图片，滚动整页扫图没有意义。
  els.scanMoreBtn.disabled = blocked || inSelectionMode;
  els.toggleAllBtn.disabled = blocked || state.images.length === 0;
  els.saveArticleBtn.disabled = blocked;
  els.saveSelectionBtn.disabled = blocked;
  els.fullPageBtn.disabled = state.busy;
  els.saveSelectionBtn.classList.toggle('hidden', !inSelectionMode);
  els.fullPageBtn.classList.toggle('hidden', !inSelectionMode);
  els.saveArticleBtn.classList.toggle('hidden', inSelectionMode);
  els.saveImagesBtn.disabled = blocked || state.selected.size === 0;

  const selectedCount = state.selected.size;
  els.saveImagesBtn.textContent = selectedCount > 0 ? `保存所选图片（${selectedCount}）` : '保存所选图片';

  const shown = state.images.slice(0, MAX_SHOWN);
  const allSelected = shown.length > 0 && shown.every((img) => state.selected.has(img.url));
  els.toggleAllBtn.textContent = allSelected ? '全不选' : '全选';

  renderImageSummary();
}

function renderAll(): void {
  setConnBadge();
  els.footerLib.textContent = footerText();
  els.pairPanel.classList.toggle('hidden', state.conn !== 'unpaired');
  els.footerLib.title = els.footerLib.textContent ?? '';
  renderTabs();
  renderPageCard();
  renderBanners();
  updateControls();
}

function setBusy(busy: boolean): void {
  state.busy = busy;
  updateControls();
  if (
    !busy &&
    state.pendingScan &&
    state.tabView === 'images' &&
    !state.scanned &&
    !state.scanning &&
    capturable() &&
    state.conn !== 'unpaired' &&
    state.conn !== 'unsupported'
  ) {
    state.pendingScan = false;
    void scanImages({ scroll: false });
  }
}

/* ------------------------------------------------------------------ */
/* 文件夹 / 标签                                                        */
/* ------------------------------------------------------------------ */

function currentCaptureOptions(): CaptureOptions {
  const folderId = els.folderSelect.value.trim();
  const rawTags = els.tagsInput.value
    .split(/[\s,，;；]+/)
    .map((t) => t.trim())
    .filter((t) => t.length > 0);
  const options: CaptureOptions = {};
  if (folderId) options.folders = [folderId];
  if (rawTags.length > 0) options.tags = rawTags;
  return options;
}

function parseTags(): string[] {
  return els.tagsInput.value
    .split(/[\s,，;；]+/)
    .map((t) => t.trim())
    .filter(Boolean);
}

function renderFoldersAndTags(): void {
  const prev = els.folderSelect.value;
  els.folderSelect.replaceChildren();
  const defOpt = document.createElement('option');
  defOpt.value = '';
  defOpt.textContent = '默认（未分类）';
  els.folderSelect.append(defOpt);

  const byId = new Map(state.folders.map((f) => [f.id, f]));
  const depthOf = (id: string): number => {
    let d = 0;
    let cur = byId.get(id)?.parent ?? null;
    while (cur && d < 5) {
      d += 1;
      cur = byId.get(cur)?.parent ?? null;
    }
    return d;
  };
  for (const folder of state.folders) {
    const opt = document.createElement('option');
    opt.value = folder.id;
    opt.textContent = `${'　'.repeat(depthOf(folder.id))}${folder.name}`;
    els.folderSelect.append(opt);
  }
  if (prev && byId.has(prev)) els.folderSelect.value = prev;

  els.tagChips.replaceChildren();
  const topTags = state.tags.slice(0, 12);
  if (topTags.length === 0) {
    els.tagChips.classList.add('hidden');
    return;
  }
  els.tagChips.classList.remove('hidden');
  const active = new Set(parseTags());
  for (const tag of topTags) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = `chip${active.has(tag) ? ' active' : ''}`;
    chip.textContent = `#${tag}`;
    chip.addEventListener('click', () => {
      const tags = parseTags();
      const at = tags.indexOf(tag);
      if (at >= 0) tags.splice(at, 1);
      else tags.push(tag);
      els.tagsInput.value = tags.join(' ');
      chip.classList.toggle('active', at < 0);
    });
    els.tagChips.append(chip);
  }
}

/* ------------------------------------------------------------------ */
/* 图片网格                                                             */
/* ------------------------------------------------------------------ */

function showEmptyGrid(text: string): void {
  const p = document.createElement('p');
  p.className = 'empty';
  p.textContent = text;
  els.grid.replaceChildren(p);
}

function renderGrid(): void {
  if (state.images.length === 0) {
    showEmptyGrid(
      state.scanError
        ? '没能读取这个页面的图片，点提示里的「立即重试」再试一次。'
        : state.scanned
          ? state.mode === 'selection'
            ? '选区内没有可保存的图片（在「剪藏文章」里点「切换至整页保存」可扫描整页图片）。'
            : '没有发现可保存的图片（data:/blob: 图片与跟踪像素已忽略）。'
          : '切换到「页面图片」时才会扫描，不会自动滚动网页。',
    );
    updateControls();
    return;
  }

  const fragment = document.createDocumentFragment();
  const shown = state.images.slice(0, MAX_SHOWN);
  for (const img of shown) {
    const selected = state.selected.has(img.url);
    const item = document.createElement('button');
    item.type = 'button';
    item.className = `img-card${selected ? ' selected' : ''}`;
    item.setAttribute('role', 'checkbox');
    item.setAttribute('aria-checked', String(selected));
    const label = img.alt || img.caption || '页面图片';
    item.setAttribute('aria-label', label);
    item.title = [img.caption || img.alt || '', img.url].filter(Boolean).join('\n');

    const thumb = document.createElement('img');
    thumb.loading = 'lazy';
    thumb.alt = '';
    thumb.src = img.url;
    thumb.addEventListener('error', () => thumb.classList.add('broken'));

    const badge = document.createElement('span');
    badge.className = 'check-badge';
    badge.setAttribute('aria-hidden', 'true');
    badge.textContent = selected ? '✓' : '';

    const meta = document.createElement('span');
    meta.className = 'dim-badge';
    meta.textContent = img.width > 0 && img.height > 0 ? `${img.width}×${img.height}` : '尺寸未知';

    item.append(thumb, badge, meta);
    item.addEventListener('click', () => {
      const nowSelected = !state.selected.has(img.url);
      if (nowSelected) state.selected.add(img.url);
      else state.selected.delete(img.url);
      item.classList.toggle('selected', nowSelected);
      item.setAttribute('aria-checked', String(nowSelected));
      badge.textContent = nowSelected ? '✓' : '';
      updateControls();
    });
    fragment.append(item);
  }

  if (state.images.length > MAX_SHOWN) {
    const note = document.createElement('p');
    note.className = 'empty';
    note.textContent = `仅显示前 ${MAX_SHOWN} 张（共 ${state.images.length} 张）。`;
    fragment.append(note);
  }

  els.grid.replaceChildren(fragment);
  updateControls();
}

/* ------------------------------------------------------------------ */
/* 连接状态                                                             */
/* ------------------------------------------------------------------ */

async function refreshOfflineCount(): Promise<void> {
  const queue = await loadOfflineQueue();
  state.offlineCount = queue.length;
}

async function getActiveTab(): Promise<chrome.tabs.Tab | null> {
  const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
  return tabs[0] ?? null;
}

let bridgeSeq = 0;
let autoFlushing = false;

/** 只刷新图库名 / 收件箱 / 文件夹，不重新探测端口，避免与自动同步互相触发。 */
async function refreshStatusCounts(): Promise<void> {
  if (state.port === null || !state.token) return;
  const result = await fetchStatus(state.port, state.token);
  if (!result.ok) return;
  state.library = result.status.library;
  state.inbox = result.status.inbox;
  state.folders = result.status.folders;
  state.tags = result.status.tags;
  renderFoldersAndTags();
  renderAll();
}

async function refreshBridgeState(): Promise<void> {
  // 递增序号：并发触发（重新检测 / 配对 / 同步）时只采用最后一次请求的结果。
  const seq = ++bridgeSeq;
  await refreshOfflineCount();
  if (seq !== bridgeSeq) return;

  const probe = await probeBridge();
  if (seq !== bridgeSeq) return;
  if (!probe.ok) {
    state.port = null;
    state.conn = 'not_running';
    state.connNote = '';
    renderAll();
    return;
  }
  state.port = probe.port;

  if (!state.token) {
    state.conn = 'unpaired';
    state.connNote = '';
    state.library = probe.health.library;
    state.inbox = probe.health.inbox;
    renderAll();
    return;
  }

  const result = await fetchStatus(probe.port, state.token);
  if (seq !== bridgeSeq) return;
  if (!result.ok) {
    if (result.code === 'unauthorized') {
      await clearToken();
      state.token = null;
      state.conn = 'unpaired';
      state.connNote = '配对已失效，请重新输入桌面端设置里的 6 位配对码。';
      state.op = null;
    } else {
      state.conn = 'error';
      state.connNote = describeFailure(result.message).message;
    }
    renderAll();
    return;
  }

  const status = result.status;
  state.folders = status.folders;
  state.tags = status.tags;
  state.library = status.library;
  state.inbox = status.inbox;
  state.conn = status.library ? 'ready' : 'no_library';
  state.connNote = '';
  renderFoldersAndTags();
  renderAll();

  if (capturable()) {
    const check = await checkUrl(probe.port, state.token, state.pageUrl);
    if (seq !== bridgeSeq) return;
    state.saved = Boolean(check.ok && check.saved);
    els.savedBadge.classList.toggle('hidden', !state.saved);
  }

  if (status.library && state.offlineCount > 0 && state.op === null && !autoFlushing) {
    autoFlushing = true;
    void chrome.runtime
      .sendMessage({ type: 'flush-offline' })
      .then(async (res) => {
        const synced = (res as { synced?: number } | undefined)?.synced ?? 0;
        await refreshOfflineCount();
        if (seq !== bridgeSeq) return;
        renderBanners();
        updateControls();
        if (synced > 0) await refreshStatusCounts();
      })
      .catch(() => undefined)
      .finally(() => {
        autoFlushing = false;
      });
  }
}

async function recheck(): Promise<void> {
  if (state.busy || state.checking) return;
  if (!capturable()) {
    state.conn = 'unsupported';
    state.connNote = '';
    renderAll();
    return;
  }
  state.checking = true;
  setOp(null);
  state.conn = 'checking';
  renderAll();
  try {
    await refreshBridgeState();
  } finally {
    state.checking = false;
    updateControls();
  }
}

async function handlePair(): Promise<void> {
  if (state.busy) return;
  const code = els.pairCode.value.trim();
  if (!/^\d{6}$/.test(code)) {
    setOp({ type: 'warn', title: '配对码格式不对', detail: '配对码是桌面端生成的 6 位数字，请重新输入。' });
    return;
  }

  setBusy(true);
  try {
    const probe = await probeBridge();
    if (!probe.ok) {
      setOp({ type: 'warn', title: '还没检测到桌面端', detail: '先打开 Fullfold 桌面端，再点右上角的重新检测。' });
      return;
    }
    const result = await pairBridge(probe.port, code);
    if (!result.ok) {
      setOp({ type: 'warn', title: '配对没有成功', detail: describeFailure(result.message).message });
      return;
    }
    await saveToken(result.token);
    state.token = result.token;
    state.connNote = '';
    els.pairCode.value = '';
    setOp({ type: 'success', title: '配对成功', detail: '已绑定这台电脑上的 Fullfold，可以开始剪藏了。' }, 6000);
    await refreshBridgeState();
  } finally {
    setBusy(false);
  }
}

async function handleUnpair(): Promise<void> {
  if (state.busy) return;
  await clearToken();
  state.token = null;
  state.folders = [];
  state.tags = [];
  state.connNote = '';
  renderFoldersAndTags();
  await refreshBridgeState();
}

async function handleFlushOffline(): Promise<void> {
  if (state.busy) return;
  setBusy(true);
  setOp({ type: 'saving', title: '正在同步离线队列…', detail: '把之前暂存的内容补存进 Fullfold。', progress: 0.4 });
  try {
    const res = (await chrome.runtime.sendMessage({ type: 'flush-offline' })) as
      | { synced: number; remaining: number }
      | undefined;
    await refreshOfflineCount();
    if (res && res.synced > 0) {
      setOp(
        {
          type: 'success',
          title: `已同步 ${res.synced} 条离线记录`,
          detail: res.remaining > 0 ? `还有 ${res.remaining} 条待同步。` : '离线队列已清空。',
        },
        6000,
      );
      await refreshStatusCounts();
    } else {
      setOp({
        type: 'warn',
        title: '现在还不能同步',
        detail: '桌面端仍未运行或尚未配对，内容会继续留在离线队列里。',
      });
    }
  } catch {
    setOp({
      type: 'warn',
      title: '同步没有完成',
      detail: '与后台的连接中断了，稍后再点一次「立即同步」即可。',
    });
  } finally {
    setBusy(false);
  }
}

/* ------------------------------------------------------------------ */
/* 扫描与保存                                                           */
/* ------------------------------------------------------------------ */

async function switchTab(tab: TabView): Promise<void> {
  if (state.tabView === tab) return;
  state.tabView = tab;
  renderTabs();
  renderBanners();
  if (tab === 'images' && !state.scanned && !state.scanning) {
    if (state.busy) state.pendingScan = true;
    else await scanImages({ scroll: false });
  }
}

async function scanImages(options: { scroll: boolean }): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    showEmptyGrid('当前页面不支持捕获（仅支持 http/https 网页）。');
    return;
  }

  if (options.scroll) {
    setOp({
      type: 'saving',
      title: '正在滚动页面加载更多图片…',
      detail: '只滚动这一次，扫完会回到你原来的阅读位置。',
      progress: null,
    });
  }

  state.images = [];
  state.selected.clear();
  state.scanning = true;
  state.scanError = false;
  state.pendingScan = false;
  renderGrid();
  setBusy(true);
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: collectPageImages,
      // 选区模式只收集选区内的图片，collectPageImages 会自行跳过滚动。
      args: [{ scroll: options.scroll, selectionOnly: state.mode === 'selection' }],
    });
    const result = injection?.result as CollectPageImagesResult | undefined;
    state.images = result?.images ?? [];
    if (result?.pageUrl) state.pageUrl = result.pageUrl;
    if (result?.pageTitle) state.pageTitle = result.pageTitle;
    state.scanned = true;
    state.scanError = false;
    state.selected = new Set(state.images.slice(0, MAX_IMAGES_PER_CAPTURE).map((img) => img.url));
    if (state.op?.type === 'saving') setOp(null);
    renderPageCard();
    renderGrid();
  } catch (error) {
    // 扫描失败不标记为「已扫描」，切回图片页或点「立即重试」都会重新尝试。
    state.scanned = false;
    state.scanError = true;
    state.retry = () => scanImages(options);
    setOp({
      type: 'failed',
      title: '无法读取这个页面的图片',
      detail: describeFailure(error).message,
      suggestImages: false,
    });
    renderGrid();
  } finally {
    state.scanning = false;
    setBusy(false);
    renderGrid();
  }
}

function failWith(raw: unknown, title = '保存失败'): void {
  const copy = describeFailure(raw);
  setOp({ type: 'failed', title, detail: copy.message, suggestImages: copy.suggestImages });
}

type CaptureOutcome = 'saved' | 'queued' | 'failed';

interface CaptureUiOptions {
  /** 送达后先不显示成功状态（提示、「已保存过」徽标），由调用方等后续步骤（如写入视频）结束后再显示 */
  deferSuccess?: boolean;
}

interface CaptureResult {
  outcome: CaptureOutcome;
  /** 仅 saved 时存在：桌面端报告（保存文章附带视频要用文章 ID） */
  report?: CaptureReport;
}

/** 送达桌面端后的成功状态：亮「已保存过」徽标并刷新图库信息 */
async function showSavedState(): Promise<void> {
  state.saved = true;
  els.savedBadge.classList.remove('hidden');
  await refreshBridgeState();
}

async function doCapture(
  payload: CapturePayload,
  label: string,
  options: CaptureUiOptions = {},
): Promise<CaptureResult> {
  const token = state.token ?? (await loadToken());
  if (!token) {
    state.token = null;
    state.conn = 'unpaired';
    state.connNote = '还没有完成配对，输入桌面端设置里的 6 位配对码即可保存。';
    state.op = null;
    renderAll();
    return { outcome: 'failed' };
  }

  const limitIssue = checkPayloadLimits(payload);
  if (limitIssue) {
    failWith(limitIssue);
    return { outcome: 'failed' };
  }

  setOp({ type: 'saving', title: '正在发送到 Fullfold…', detail: '内容正在写入本地图库。', progress: 0.9 });
  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, label);
    state.offlineCount = count;
    state.conn = 'not_running';
    setOp({
      type: 'warn',
      title: '已先暂存到离线队列',
      detail: `Fullfold 桌面端没有响应（共 ${count} 条待同步），打开软件后会自动入库。`,
    });
    renderAll();
    return { outcome: 'queued' };
  }
  state.port = probe.port;

  const result = await sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, label);
      state.offlineCount = count;
      state.conn = 'not_running';
      setOp({
        type: 'warn',
        title: '连接中断，已先暂存到离线队列',
        detail: `共 ${count} 条待同步，桌面端恢复后会自动补存。`,
      });
      renderAll();
      return { outcome: 'queued' };
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      state.token = null;
      state.conn = 'unpaired';
      state.connNote = '配对已失效，请重新输入桌面端设置里的 6 位配对码。';
      setOp(null);
      renderAll();
      return { outcome: 'failed' };
    }
    failWith(result.message);
    return { outcome: 'failed' };
  }

  const report = result.report;
  if (options.deferSuccess) return { outcome: 'saved', report };
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  setOp({ type: 'success', title: label, detail: `${parts.join(' · ')}，已写入 Fullfold。` }, 6500);
  await showSavedState();
  return { outcome: 'saved', report };
}

async function handleSaveImages(): Promise<void> {
  if (state.busy) return;
  const selected = state.images.filter((img) => state.selected.has(img.url));
  if (selected.length === 0) {
    setOp({ type: 'warn', title: '还没有选中图片', detail: '点一下缩略图右上角的圆形勾选，再保存。' });
    return;
  }

  let list = selected.map((img) => ({ ...img, url: upgradeImageUrl(img.url) }));
  let truncated = false;
  if (list.length > MAX_IMAGES_PER_CAPTURE) {
    list = list.slice(0, MAX_IMAGES_PER_CAPTURE);
    truncated = true;
  }

  const pageUrl = state.pageUrl || state.tab?.url || '';
  const source = sourceFromPage(pageUrl, state.tab?.title ?? '');
  const rawPayload = buildImagesPayload(source, list, 'cover', currentCaptureOptions());
  state.retry = handleSaveImages;

  setBusy(true);
  try {
    setOp({
      type: 'saving',
      title: `正在本地化图片 0 / ${list.length}…`,
      detail: '会在浏览器内携带登录态抓取原图，以绕过防盗链。',
      progress: 0,
    });
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, pageUrl, (done, total) => {
      setOp({
        type: 'saving',
        title: `正在本地化图片 ${done} / ${total}…`,
        detail: '会在浏览器内携带登录态抓取原图，以绕过防盗链。',
        progress: total > 0 ? done / total : null,
      });
    });
    const { outcome } = await doCapture(payload, `已保存 ${list.length} 张图片`);
    if (truncated) {
      const limitNote = `单次最多 ${MAX_IMAGES_PER_CAPTURE} 张，超出的图片未发送。`;
      if (outcome === 'saved') {
        setOp(
          {
            type: 'success',
            title: `已保存 ${list.length} 张图片`,
            detail: limitNote,
          },
          6500,
        );
      } else if (outcome === 'queued' && state.op?.type === 'warn') {
        // 离线暂存仍是警告态，只补充截断说明，绝不改成绿色成功。
        setOp({ ...state.op, detail: `${state.op.detail} ${limitNote}` });
      }
    }
  } catch (error) {
    failWith(error);
  } finally {
    setBusy(false);
  }
}

/**
 * 把提取好的文章（整页或选区）构建为载荷、本地化配图并发送。
 */
async function sendExtractedArticle(
  article: ExtractedArticle,
  page: { url: string; title: string },
  tab: chrome.tabs.Tab,
  label: string,
  options: CaptureUiOptions = {},
): Promise<CaptureResult> {
  const rawPayload = buildExtractedArticlePayload(article, page, tab, currentCaptureOptions());

  let finalPayload = rawPayload;
  if (rawPayload.images.length > 0) {
    const detail = '配图会和文章一起存进本地图库。';
    setOp({
      type: 'saving',
      title: `正在本地化配图 0 / ${rawPayload.images.length}…`,
      detail,
      progress: 0,
    });
    const enriched = await enrichPayloadWithImageBytes(rawPayload, rawPayload.source.url, (done, total) => {
      setOp({
        type: 'saving',
        title: `正在本地化配图 ${done} / ${total}…`,
        detail,
        progress: total > 0 ? done / total : null,
      });
    });
    finalPayload = enriched.payload;
  }
  return doCapture(finalPayload, label, options);
}

function warnUnsupportedPage(): void {
  setOp({ type: 'warn', title: '当前页面不支持剪藏', detail: '请切换到普通网页（http/https）再试。' });
}

const articleVideoLogger = createDiagLogger(relaySink(storeSink(chromeLocalDiagStore())));

const NO_BACKGROUND_REPLY: VideoSaveResponse = { ok: false, message: '后台无响应，请重试。' };
/** 没收到 storage 变更通知时也定期重查任务状态 */
const JOB_RECHECK_MS = 2000;

/** 等视频任务状态变化（或超时），用于盯暂存任务的进展 */
function nextVideoJobChange(): Promise<void> {
  return new Promise((resolve) => {
    const done = (): void => {
      clearTimeout(timer);
      chrome.storage.onChanged.removeListener(onChanged);
      resolve();
    };
    const onChanged = (changes: Record<string, chrome.storage.StorageChange>, areaName: string): void => {
      if (areaName === 'session' && VIDEO_JOBS_KEY in changes) done();
    };
    const timer = setTimeout(done, JOB_RECHECK_MS);
    chrome.storage.onChanged.addListener(onChanged);
  });
}

async function discardVideosInBackground(jobIds: string[]): Promise<void> {
  await chrome.runtime.sendMessage({ type: VIDEO_MSG.discard, jobIds }).catch(() => {});
}

async function loadVideoJobs(): Promise<VideoJobState[]> {
  const data = await chrome.storage.session.get(VIDEO_JOBS_KEY);
  return parseJobStates(data[VIDEO_JOBS_KEY]);
}

/**
 * 让 background 派发「下载并暂存」任务，然后在弹窗里盯任务状态直到全部有结果。
 * 不让 background 占着消息通道等：大视频下载可能超过 Service Worker 单次事件的时限。
 */
async function prefetchVideosInBackground(
  requests: VideoSaveRequest[],
  onProgress: (text: string) => void,
): Promise<VideoPrefetchResponse> {
  const dispatched =
    ((await chrome.runtime.sendMessage({ type: VIDEO_MSG.prefetch, requests })) as VideoSaveResponse | undefined) ??
    NO_BACKGROUND_REPLY;
  if (!dispatched.ok) return dispatched;
  const jobIds = dispatched.jobIds;
  return awaitPrefetchedVideos(jobIds, {
    loadJobs: loadVideoJobs,
    waitForChange: nextVideoJobChange,
    discard: discardVideosInBackground,
    onProgress: (jobs) => onProgress(prefetchProgressText(jobIds, jobs)),
  });
}

/** 盯已提交的视频直到全部上传结束，期间回报「正在写入视频 i/n」 */
function awaitVideosWrittenInPopup(
  jobIds: string[],
  onProgress: (text: string) => void,
): Promise<CommittedVideosResult> {
  return awaitCommittedVideos(jobIds, {
    loadJobs: loadVideoJobs,
    waitForChange: nextVideoJobChange,
    onProgress: (jobs) => onProgress(commitProgressText(jobIds, jobs)),
  });
}

async function commitVideosInBackground(jobIds: string[], attachTo: string): Promise<VideoSaveResponse> {
  const res = (await chrome.runtime.sendMessage({ type: VIDEO_MSG.commit, jobIds, attachTo })) as
    | VideoSaveResponse
    | undefined;
  return res ?? NO_BACKGROUND_REPLY;
}

interface ArticleSaveSpec {
  /** 结果提示的标题，如「已保存文章」 */
  label: string;
  /** 开始提取时的提示 */
  startTitle: string;
  startDetail: string;
  extract: ArticleFlowDeps['extract'];
  /** 正文里没有占位的页面视频是否追加到文末（整页 true，选区 false） */
  appendUnplacedVideos: boolean;
}

/**
 * 整页 / 选区共用的保存流程：提取 → 下载视频 → 存文章 → 写入视频，并把各阶段进度和最终状态显示出来。
 * 返回流程结果供调用方处理各自特有的分支（如选区已失效）；提取失败的提示由调用方给出。
 */
async function saveArticleWithVideos(
  tab: chrome.tabs.Tab,
  tabId: number,
  spec: ArticleSaveSpec,
): Promise<ArticleFlowResult> {
  const { label } = spec;
  const showProgress = (title: string, detail = ''): void => {
    setOp({ type: 'saving', title, detail, progress: null });
  };
  showProgress(spec.startTitle, spec.startDetail);
  const result = await captureArticleWithVideos({
    probeProtocol: probeBridgeProtocol,
    extract: spec.extract,
    appendUnplacedVideos: spec.appendUnplacedVideos,
    // 成功状态等视频也写完再显示，免得视频还在传就显示已保存
    sendArticle: async (article, page) => {
      const sent = await sendExtractedArticle(article, page, tab, label, { deferSuccess: true });
      return sent.report ?? null;
    },
    discover: (pageUrl, slots) => {
      showProgress('正在查找页面视频…');
      return discoverArticleVideos(tabId, pageUrl, articleVideoLogger, slots);
    },
    onVideoDownloadStart: (count) => {
      showProgress(`正在下载 ${count} 个视频…`, '下完后才会保存文章，请勿关闭弹窗。');
    },
    prefetchVideos: (requests) => prefetchVideosInBackground(requests, showProgress),
    awaitVideosWritten: (jobIds) => awaitVideosWrittenInPopup(jobIds, showProgress),
    commitVideos: commitVideosInBackground,
    discardVideos: discardVideosInBackground,
    logger: articleVideoLogger,
  });
  if (result.kind === 'video_failed') {
    // 视频流程自带完整说明，原样显示，不走按关键词改写的通用失败文案
    setOp({ type: 'failed', title: '视频没有下载完，文章未保存', detail: result.message, suggestImages: false });
    return result;
  }
  if (result.kind !== 'saved') return result;

  const detail = articleResultDetail(result.report, result.videos, ' · ', result.probeFailed);
  await showSavedState();
  if (!articleFullySaved(result.videos)) {
    // 文章在库里，但有视频没写进去：保持警告态，不显示绿色成功
    setOp({ type: 'warn', title: label, detail: `${detail}。` });
    return result;
  }
  setOp({ type: 'success', title: label, detail: `${detail}，已写入 Fullfold。` }, 6500);
  return result;
}

async function handleSaveArticle(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }

  state.retry = handleSaveArticle;
  setBusy(true);
  try {
    const tabId = tab.id;
    const result = await saveArticleWithVideos(tab, tabId, {
      label: '已保存文章',
      startTitle: '正在提取正文与高保真快照…',
      startDetail: '整页内容会先在本机解析，不会上传到任何服务器。',
      extract: (videoPlaceholders) => extractArticleFromTab(tabId, { videoPlaceholders }),
      appendUnplacedVideos: true,
    });
    if (result.kind === 'extract_failed') failWith(result.error, '没能提取这篇文章');
  } catch (error) {
    failWith(error);
  } finally {
    setBusy(false);
  }
}

async function handleSaveSelection(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }

  state.retry = handleSaveSelection;
  setBusy(true);
  let selectionLost = false;
  try {
    const tabId = tab.id;
    // 选区里的视频和整页一样：先下完再保存，位置留在选中的正文里
    const result = await saveArticleWithVideos(tab, tabId, {
      label: '已保存选中部分',
      startTitle: '正在提取选中部分…',
      startDetail: '只保存你在页面上选中的内容。',
      extract: (videoPlaceholders) => extractSelectionFromTab(tabId, { videoPlaceholders }),
      appendUnplacedVideos: false,
    });
    if (result.kind !== 'extract_failed') return;
    if (!result.noSelection) {
      failWith(result.error, '没能提取选中部分');
      return;
    }
    selectionLost = true;
  } catch (error) {
    failWith(error);
  } finally {
    setBusy(false);
  }

  // 选区已失效：退回整页模式，让用户确认后再保存整页
  if (!selectionLost) return;
  switchToFullPage();
  setOp({
    type: 'warn',
    title: '页面上已没有选中内容',
    detail: '已切换为整页模式，确认后可保存整页文章。',
  });
}

/**
 * 选区模式 → 整页模式（本次弹窗会话内单向切换）；图片列表作废，回到图片页时按整页重扫；
 * 视频列表立即按整页重扫（不滚动页面，很快）。
 */
function switchToFullPage(): void {
  if (state.mode === 'page') return;
  state.mode = 'page';
  state.images = [];
  state.selected.clear();
  state.scanned = false;
  state.scanError = false;
  renderGrid();
  if (state.tabView === 'images') void scanImages({ scroll: false });
  void videoPanel?.scan();
}

async function detectCaptureMode(): Promise<void> {
  const tabId = state.tab?.id;
  if (!tabId || !capturable()) return;
  const info = await detectSelectionInTab(tabId);
  if (!info.hasSelection) return;
  state.mode = 'selection';
  els.saveSelectionLabel.textContent = `保存选中部分（约 ${info.chars} 字）`;
  updateControls();
}

function handleToggleAll(): void {
  const shown = state.images.slice(0, MAX_SHOWN);
  const allSelected = shown.length > 0 && shown.every((img) => state.selected.has(img.url));
  if (allSelected) {
    for (const img of shown) state.selected.delete(img.url);
  } else {
    for (const img of shown) state.selected.add(img.url);
  }
  renderGrid();
}

/** 视频面板的提示统一走顶部提示区，与文章/图片保存的反馈一致。 */
function showVideoMessage(text: string, kind: VideoMessageKind, autoHideMs: number): void {
  // 视频任务在后台执行，没有可在弹窗内重放的操作，清掉上一次文章/图片保存留下的重试入口
  state.retry = null;
  if (kind === 'busy') {
    setOp({ type: 'saving', title: text, detail: '', progress: null });
    return;
  }
  if (kind === 'error') {
    setOp({ type: 'failed', title: '视频没有保存成功', detail: text, suggestImages: false }, autoHideMs);
    return;
  }
  if (kind === 'success') {
    setOp({ type: 'success', title: text, detail: '' }, autoHideMs);
    return;
  }
  setOp({ type: 'warn', title: text, detail: '' }, autoHideMs);
}

function bindEvents(): void {
  els.pairBtn.addEventListener('click', () => void handlePair());
  els.pairCode.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') void handlePair();
  });
  els.unpairBtn.addEventListener('click', () => void handleUnpair());
  els.recheckBtn.addEventListener('click', () => void recheck());
  els.tabArticle.addEventListener('click', () => void switchTab('article'));
  els.tabImages.addEventListener('click', () => void switchTab('images'));
  els.tabVideos.addEventListener('click', () => void switchTab('videos'));
  els.scanMoreBtn.addEventListener('click', () => void scanImages({ scroll: true }));
  els.toggleAllBtn.addEventListener('click', handleToggleAll);
  els.saveImagesBtn.addEventListener('click', () => void handleSaveImages());
  els.saveArticleBtn.addEventListener('click', () => void handleSaveArticle());
  els.saveSelectionBtn.addEventListener('click', () => void handleSaveSelection());
  els.fullPageBtn.addEventListener('click', () => {
    if (state.busy) return;
    switchToFullPage();
  });
}

/** 弹窗「视频」页签；init 里创建 */
let videoPanel: { scan(): Promise<void> } | null = null;

async function init(): Promise<void> {
  bindEvents();
  videoPanel = initVideoPanel({
    getTab: () => state.tab,
    getOptions: currentCaptureOptions,
    showMessage: showVideoMessage,
    isSelectionMode: () => state.mode === 'selection',
  });
  state.tab = await getActiveTab();
  state.pageUrl = state.tab?.url ?? '';
  state.pageTitle = state.tab?.title ?? '';
  state.token = await loadToken();

  // 默认落在「剪藏文章」，绝不自动扫图、绝不滚动用户正在阅读的网页。
  state.tabView = 'article';
  renderPageCard();
  renderTabs();

  if (!capturable()) {
    state.conn = 'unsupported';
    renderAll();
    return;
  }

  renderAll();

  // 选区检测与桌面端探测互不依赖，并行执行。
  // 视频查找很快且不滚动页面，但要等选区检测完：选区模式下只列选区内的视频。
  const modeDetected = detectCaptureMode();
  void modeDetected.catch(() => {}).then(() => videoPanel?.scan());
  await Promise.all([modeDetected, refreshBridgeState()]);
}

void init();
