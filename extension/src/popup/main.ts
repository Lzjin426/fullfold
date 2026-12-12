import './popup.css';

import { checkUrl, fetchStatus, manifestVersion, pairBridge, probeBridge, sendCapture } from '../lib/bridge';
import { isOlder } from '../lib/version';
import type { BridgeFolder, CapturePayload, CaptureReport } from '../lib/types';
import {
  articleImageOverflowNotice,
  articleImageQueuedNotice,
  articleImageStats,
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_PAGE_IMAGES,
  sourceFromPage,
} from '../lib/payload';
import type { CaptureOptions } from '../lib/payload';
import type { CollectedPageImage } from '../lib/collect';
import {
  collectImagesFromTab,
  extractArticleFromTab,
  isCapturablePage,
  probeSiteInTab,
} from '../lib/tabExtract';
import type { ExtractedArticle } from '../lib/article';
import { enrichPayloadWithImageBytes, fetchPreviewThumbnails, upgradeImageUrl } from '../lib/imageFetch';
import { captureBestSiteIcon, defaultSiteIconUrl } from '../lib/siteIcon';
import { clearToken, enqueueOffline, loadOfflineQueue, loadToken, saveToken } from '../lib/session';
import { describeFailure } from '../lib/errors';
import {
  badCodeMessage,
  editionLabel,
  editionOf,
  foundDesktopTitle,
  pairedMessage,
} from '../lib/edition';
import type { BridgeEdition } from '../lib/edition';
import { shouldShowSitePanel, shouldShowSiteToggle } from '../lib/selection';
import { captureReportCounts } from '../lib/report';
import type { SiteProbeResult } from '../lib/sites/types';
import { X_THREAD_PREF_KEY, type XPageKind, type XProgress } from '../lib/x';

type ConnState = 'checking' | 'ready' | 'not_running' | 'unpaired' | 'no_library' | 'unsupported' | 'error';
type TabView = 'article' | 'images';
type CardKind = 'ok' | 'warn' | 'err' | 'info';

type OpState =
  | { type: 'saving'; title: string; detail: string; progress: number | null }
  | { type: 'warn'; title: string; detail: string; retryable?: boolean }
  | { type: 'info'; title: string; detail: string }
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
  conn: ConnState;
  connNote: string;
  /** 当前探测到的桌面端版本（正式版 / 开发版 / 老桌面端未知）。 */
  edition: BridgeEdition;
  library: string | null;
  inbox: number;
  /** 桌面端内置的最新插件版本；老桌面端 / 未连上时为 null。 */
  bundledExtension: string | null;
  /** 本次弹窗会话里用户关掉了「插件有新版本」提示。 */
  updateHintDismissed: boolean;
  offlineCount: number;
  op: OpState | null;
  retry: (() => Promise<void>) | null;
  /** 站点识别结果（普通页面为 null）。 */
  site: SiteProbeResult | null;
  /** 站点开关当前值，键为 prefKey。 */
  sitePrefs: Record<string, boolean>;
  /** X 页面识别结果（兼容既有 X 面板文案）。 */
  xKind: XPageKind | null;
  /** 「自动展开长帖并补全长串」开关，默认开启。 */
  xExpand: boolean;
  /** X 提取过程状态，用于面板进度条。 */
  xProgress: XProgress | null;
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
  conn: 'checking',
  connNote: '',
  edition: 'unknown',
  library: null,
  inbox: 0,
  bundledExtension: null,
  updateHintDismissed: false,
  offlineCount: 0,
  op: null,
  retry: null,
  site: null,
  sitePrefs: {},
  xKind: null,
  xExpand: true,
  xProgress: null,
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
  tabImagesLabel: el<HTMLSpanElement>('tab-images-label'),
  articlePane: el<HTMLElement>('article-pane'),
  imagesPane: el<HTMLElement>('images-pane'),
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
  sitePanel: el<HTMLElement>('site-panel'),
  siteBadge: el<HTMLSpanElement>('site-badge'),
  siteCount: el<HTMLSpanElement>('site-count'),
  siteDesc: el<HTMLDivElement>('site-desc'),
  siteProgress: el<HTMLDivElement>('site-progress'),
  siteProgressFill: el<HTMLDivElement>('site-progress-fill'),
  siteToggle: el<HTMLButtonElement>('site-toggle'),
  saveArticleLabel: el<HTMLSpanElement>('save-article-label'),
  siteToggleLabel: el<HTMLDivElement>('site-toggle-label'),
  siteToggleHint: el<HTMLDivElement>('site-toggle-hint'),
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
  progress: number | 'indeterminate' | null = null,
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
    fill.className = progress === 'indeterminate' ? 'progress-fill indeterminate' : 'progress-fill';
    if (progress !== 'indeterminate') fill.style.width = `${Math.max(6, Math.round(progress * 100))}%`;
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
        : foundDesktopTitle(state.edition);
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
  if (op.type === 'info') {
    return alertCard('info', op.title, op.detail, [], true);
  }
  if (op.type === 'warn') {
    const actions: CardAction[] = [];
    if (state.offlineCount > 0) {
      actions.push({ label: `立即同步（${state.offlineCount}）`, onClick: () => void handleFlushOffline() });
    }
    if (op.retryable && state.retry) {
      actions.push({
        label: '重试',
        onClick: () => {
          const retry = state.retry;
          setOp(null);
          if (retry) void retry();
        },
      });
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
    const update = extensionUpdateCard();
    if (update) cards.push(update);
  }
  els.bannerSlot.replaceChildren(...cards);
}

/**
 * 桌面端内置版本比当前插件新时给一条可关闭提示；关闭只在本次弹窗会话生效。
 * 版本相同/更新、老桌面端不带版本号、清单版本读不到时都不显示。
 */
function extensionUpdateCard(): HTMLElement | null {
  if (state.updateHintDismissed) return null;
  const current = manifestVersion();
  const latest = state.bundledExtension;
  if (!current || !latest || !isOlder(current, latest)) return null;
  const card = alertCard(
    'info',
    `插件有新版本 v${latest}`,
    `当前 v${current}。去桌面端「设置 → 浏览器扩展」按步骤更新，再回到扩展管理页点刷新。`,
  );
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'alert-close';
  close.setAttribute('aria-label', '关闭提示');
  close.textContent = '×';
  close.addEventListener('click', () => {
    state.updateHintDismissed = true;
    renderBanners();
  });
  card.append(close);
  return card;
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
    state.conn === 'ready' && state.library
      ? `已连接到 ${editionLabel(state.edition)} 的图库「${state.library}」`
      : '连接状态';
}

function footerText(): string {
  const label = editionLabel(state.edition);  switch (state.conn) {
    case 'ready':
      return state.library
        ? `${label} · 当前库：${state.library} · 收件箱 ${state.inbox}`
        : `${label} 尚未打开任何储存库`;
    case 'not_running':
      return '等待 Fullfold 桌面端启动…';
    case 'unpaired':
      return `已找到 ${label}，输入配对码完成绑定`;
    case 'no_library':
      return `${label} 尚未打开任何储存库`;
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

function xStageText(progress: XProgress | null, kind: XPageKind | null): string | null {
  if (!progress) return null;
  if (progress.stage === 'expand') return '正在展开折叠的长帖…';
  if (progress.stage === 'collect') return `正在补齐同作者长串…已收 ${progress.count} 条`;
  if (progress.stage === 'save') return '正在保存原图与正文…';
  if (kind === 'article') return '已保存 X 长文章';
  return progress.truncated
    ? `已收齐前 ${progress.count} 条（达到 30 条上限）`
    : `已收齐 ${progress.count} 条推文`;
}

function xProgressWidth(progress: XProgress | null): number {
  if (!progress) return 0;
  if (progress.stage === 'expand') return 18;
  if (progress.stage === 'collect') return Math.min(75, 25 + progress.count * 2);
  if (progress.stage === 'save') return 88;
  return 100;
}

function renderSitePanel(): void {
  const show = shouldShowSitePanel({
    hasSite: Boolean(state.site),
  });
  els.sitePanel.classList.toggle('hidden', !show);
  const toggle = state.site?.toggle;
  const enabled = toggle
    ? state.sitePrefs[toggle.prefKey] ?? toggle.defaultValue
    : state.xExpand;
  els.siteToggle.classList.toggle('on', enabled);
  els.siteToggle.setAttribute('aria-checked', String(enabled));
  els.siteToggle.disabled = state.busy;
  const row = document.getElementById('site-toggle-row');
  row?.classList.toggle(
    'hidden',
    !shouldShowSiteToggle({ hasToggle: Boolean(toggle), tabView: state.tabView }),
  );
  if (toggle) {
    els.siteToggleLabel.textContent = toggle.label;
    els.siteToggleHint.textContent = toggle.hint;
  }
  if (!show || !state.site) return;

  els.siteBadge.textContent = state.site.badgeText;
  const isX = state.site.siteId === 'x' && state.xKind;
  const stage = isX ? xStageText(state.xProgress, state.xKind) : null;
  els.siteDesc.textContent = stage ?? state.site.description;
  const count = state.xProgress?.count ?? state.site.imageCountHint ?? 0;
  const showCount = count > 0 && !(isX && state.xKind === 'article');
  els.siteCount.textContent = showCount ? `${count} ${state.site.siteId === 'x' ? '条' : '图'}` : '';
  const hasProgress = Boolean(isX && state.xProgress);
  els.siteProgress.classList.toggle('hidden', !hasProgress);
  els.siteProgressFill.style.width = `${hasProgress ? xProgressWidth(state.xProgress) : 0}%`;
}

async function loadSitePreference(key: string, fallback: boolean): Promise<boolean> {
  try {
    const stored = await chrome.storage.local.get(key);
    return stored[key] === undefined ? fallback : stored[key] !== false;
  } catch {
    return fallback;
  }
}

async function detectSitePage(): Promise<void> {
  if (!state.tab?.id || !isCapturablePage(state.pageUrl)) {
    state.site = null;
    state.xKind = null;
    renderSitePanel();
    return;
  }
  state.site = await probeSiteInTab(state.tab.id, state.pageUrl);
  state.xKind =
    state.site?.siteId === 'x' && ['article', 'thread', 'post'].includes(state.site.pageKind)
      ? (state.site.pageKind as XPageKind)
      : null;
  const toggle = state.site?.toggle;
  if (toggle) {
    state.sitePrefs[toggle.prefKey] = await loadSitePreference(toggle.prefKey, toggle.defaultValue);
    if (toggle.prefKey === X_THREAD_PREF_KEY) state.xExpand = state.sitePrefs[toggle.prefKey];
  }
  renderSitePanel();
  updateControls();
}

function renderTabs(): void {
  const showTabs = state.conn !== 'unpaired' && state.conn !== 'unsupported';
  document.body.classList.toggle('unsupported-page', state.conn === 'unsupported');
  els.mainContent.classList.toggle('hidden', !showTabs);
  const isArticle = state.tabView === 'article';
  els.tabArticle.classList.toggle('active', isArticle);
  els.tabArticle.setAttribute('aria-selected', String(isArticle));
  els.tabImages.classList.toggle('active', !isArticle);
  els.tabImages.setAttribute('aria-selected', String(!isArticle));
  els.articlePane.classList.toggle('hidden', !isArticle);
  els.imagesPane.classList.toggle('hidden', isArticle);
}

function renderImageSummary(): void {
  const total = state.images.length;
  if (state.scanning) {
    els.imageSummary.textContent = '正在读取页面图片…';
  } else if (state.scanError) {
    els.imageSummary.textContent = '没能读取页面图片';
  } else if (!state.scanned) {
    els.imageSummary.textContent = '还没有扫描这个页面';
  } else if (total === 0) {
    els.imageSummary.textContent = '没有找到可保存的素材';
  } else if (state.selected.size === 0) {
    els.imageSummary.textContent = '未选择素材';
  } else {
    els.imageSummary.textContent = `已选 ${state.selected.size} 张图片`;
  }

  els.imageCount.textContent = String(total);
  els.imageCount.classList.toggle('hidden', total === 0);
}

function articleLabel(): string {
  const site = state.site;
  if (!site) return '保存整页文章与快照';
  if (site.siteId === 'xiaohongshu') return '保存小红书笔记';
  if (site.siteId === 'bilibili') return '保存整页文章';
  if (site.siteId === 'unsplash') return '保存作品卡';
  if (site.siteId === 'zhihu') return '保存知乎内容';
  if (site.siteId === 'weibo') return site.pageKind === 'video' ? '保存微博文字' : '保存微博';
  if (site.siteId === 'pinterest') return '保存 Pinterest 图片';
  if (site.siteId === 'sspai') return '保存少数派文章';
  if (site.siteId === 'juejin') return '保存掘金文章';
  if (site.siteId === 'csdn') return '保存 CSDN 文章';
  if (site.siteId === 'wechat') {
    return site.pageKind === 'picture' ? '保存公众号图片帖' : '保存公众号文章';
  }
  return '保存文章';
}

function updateControls(): void {
  const canCapture = capturable();
  const blocked = state.busy || !canCapture || state.conn === 'no_library';

  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.recheckBtn.disabled = state.busy || state.checking;
  els.unpairBtn.classList.toggle('hidden', !state.token);
  els.unpairBtn.disabled = state.busy;
  els.scanMoreBtn.disabled = blocked;
  els.toggleAllBtn.disabled = blocked || state.images.length === 0;
  els.saveArticleBtn.disabled = blocked;
  els.saveImagesBtn.disabled = blocked || state.selected.size === 0;

  const selectedCount = state.selected.size;
  const photoOnly = state.site?.siteId === 'unsplash' && state.site.pageKind === 'photo';
  const imagesLabel = photoOnly ? '保存高清原图' : '保存所选图片';
  els.saveImagesBtn.textContent = selectedCount > 0 ? `${imagesLabel}（${selectedCount}）` : imagesLabel;

  els.saveArticleLabel.textContent = articleLabel();

  const shownImages = state.images.slice(0, MAX_SHOWN);
  const hasAny = shownImages.length > 0;
  const allImagesSelected =
    shownImages.length === 0 || shownImages.every((img) => state.selected.has(img.url));
  els.toggleAllBtn.textContent = hasAny && allImagesSelected ? '全不选' : '全选';

  renderImageSummary();
}

function renderAll(): void {
  setConnBadge();
  els.footerLib.textContent = footerText();
  els.pairPanel.classList.toggle('hidden', state.conn !== 'unpaired');
  els.footerLib.title = els.footerLib.textContent ?? '';
  renderTabs();
  renderPageCard();
  renderSitePanel();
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

/** 缩略图缓存：url → objectURL；null 表示抓取失败（中性占位）。 */
const previewCache = new Map<string, string | null>();
/** 正在抓取的缩略图地址，避免重渲染时重复请求。 */
const previewPending = new Set<string>();

function previewUrlOf(img: CollectedPageImage): string {
  return img.previewUrl ?? img.url;
}

/** 缩略图抓取完成后把结果贴到同地址的卡片上。 */
function applyPreviewThumbnail(url: string, objectUrl: string | null): void {
  for (const thumb of document.querySelectorAll<HTMLImageElement>('.media-thumb img')) {
    if (thumb.dataset.previewUrl !== url) continue;
    if (objectUrl) {
      thumb.src = objectUrl;
      thumb.classList.remove('broken');
      thumb.parentElement?.classList.remove('failed');
    } else {
      thumb.removeAttribute('src');
      thumb.classList.add('broken');
      thumb.parentElement?.classList.add('failed');
    }
  }
}

/**
 * 经扩展上下文带 Referer 抓取缩略图再转 objectURL：
 * 直接拿原图地址当 img.src 会被防盗链拦成破图，且无法携带页面 Referer。
 */
function ensurePreviewThumbnails(images: CollectedPageImage[]): void {
  const missing: string[] = [];
  for (const img of images) {
    const url = previewUrlOf(img);
    if (/^data:image\//i.test(url)) continue;
    if (previewCache.has(url) || previewPending.has(url)) continue;
    previewPending.add(url);
    missing.push(url);
  }
  if (missing.length === 0) return;
  const pageUrl = state.pageUrl || state.tab?.url || '';
  void fetchPreviewThumbnails(missing, pageUrl, {}, (url, objectUrl) => {
    previewCache.set(url, objectUrl);
    previewPending.delete(url);
    applyPreviewThumbnail(url, objectUrl);
  });
}

function imageTile(img: CollectedPageImage): HTMLElement {
  const selected = state.selected.has(img.url);
  const item = document.createElement('button');
  item.type = 'button';
  item.className = `img-card media-tile${selected ? ' selected' : ''}`;
  item.dataset.kind = 'image';
  item.setAttribute('role', 'checkbox');
  item.setAttribute('aria-checked', String(selected));
  const label = img.alt || img.caption || '页面图片';
  item.setAttribute('aria-label', label);
  item.title = [img.caption || img.alt || '', img.url].filter(Boolean).join('\n');

  const thumbWrap = document.createElement('span');
  thumbWrap.className = 'media-thumb';
  const thumb = document.createElement('img');
  thumb.loading = 'lazy';
  thumb.alt = '';
  const previewUrl = previewUrlOf(img);
  thumb.dataset.previewUrl = previewUrl;
  const cached = previewCache.get(previewUrl);
  if (/^data:image\//i.test(previewUrl)) {
    thumb.src = previewUrl;
  } else if (cached) {
    thumb.src = cached;
  } else if (cached === null) {
    thumb.classList.add('broken');
    thumbWrap.classList.add('failed');
  }
  thumb.addEventListener('error', () => {
    thumb.removeAttribute('src');
    thumb.classList.add('broken');
    thumbWrap.classList.add('failed');
  });
  const check = document.createElement('span');
  check.className = 'check-dot';
  check.textContent = selected ? '✓' : '';
  thumbWrap.append(thumb, check);

  const meta = document.createElement('span');
  meta.className = 'media-foot';
  const format = document.createElement('span');
  format.textContent = '原图';
  const size = document.createElement('span');
  size.textContent = img.width > 0 && img.height > 0 ? `${img.width}×${img.height}` : '尺寸未知';
  meta.append(format, size);

  item.append(thumbWrap, meta);
  item.addEventListener('click', () => {
    const nowSelected = !state.selected.has(img.url);
    if (nowSelected) state.selected.add(img.url);
    else state.selected.delete(img.url);
    item.classList.toggle('selected', nowSelected);
    item.setAttribute('aria-checked', String(nowSelected));
    check.textContent = nowSelected ? '✓' : '';
    updateControls();
  });
  return item;
}

function renderGrid(): void {
  const shownImages = state.images.slice(0, MAX_SHOWN);
  if (state.images.length === 0) {
    showEmptyGrid(
      state.scanError
        ? '没能读取这个页面的图片，点提示里的「立即重试」再试一次。'
        : state.scanned
          ? '没有发现可保存的图片（data:/blob: 媒体与跟踪像素已忽略）。'
          : '切换到「页面图片」时才会扫描，不会自动滚动网页。',
    );
    updateControls();
    return;
  }

  const fragment = document.createDocumentFragment();
  for (const img of shownImages) fragment.append(imageTile(img));

  if (state.images.length > MAX_SHOWN) {
    const note = document.createElement('p');
    note.className = 'empty';
    note.textContent = `仅显示前 ${MAX_SHOWN} 项（共 ${state.images.length} 项）。`;
    fragment.append(note);
  }

  els.grid.replaceChildren(fragment);
  ensurePreviewThumbnails(shownImages);
  updateControls();
}

/* ------------------------------------------------------------------ */
/* 连接状态                                                             */
/* ------------------------------------------------------------------ */

async function refreshOfflineCount(): Promise<void> {
  const queue = await loadOfflineQueue();
  state.offlineCount = queue.length;
}

/** 从 health 读取桌面端内置插件版本；字段缺失或为空时返回 null（老桌面端）。 */
function bundledExtensionOf(health: { extension_version?: string | null }): string | null {
  const version = health.extension_version;
  return typeof version === 'string' && version.trim().length > 0 ? version.trim() : null;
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
    state.edition = 'unknown';
    state.bundledExtension = null;
    state.conn = 'not_running';
    state.connNote = '';
    renderAll();
    return;
  }
  state.port = probe.port;
  state.edition = editionOf(probe.health);
  state.bundledExtension = bundledExtensionOf(probe.health);
  // 桌面端在线时顺带让后台重建右键菜单：视频菜单依赖 /v1/health 的能力位。
  void chrome.runtime.sendMessage({ type: 'refresh-menus' }).catch(() => undefined);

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
      state.connNote = `配对已失效，请重新输入 ${editionLabel(state.edition)} 设置里的 6 位配对码。`;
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
    state.edition = editionOf(probe.health);
    state.bundledExtension = bundledExtensionOf(probe.health);
    const result = await pairBridge(probe.port, code);
    if (!result.ok) {
      const detail =
        result.code === 'bad_code' ? badCodeMessage(state.edition) : describeFailure(result.message).message;
      setOp({ type: 'warn', title: '配对没有成功', detail });
      return;
    }
    await saveToken(result.token);
    state.token = result.token;
    state.connNote = '';
    els.pairCode.value = '';
    setOp({ type: 'success', title: '配对成功', detail: pairedMessage(state.edition) }, 6000);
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
  renderSitePanel();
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
    const result = await collectImagesFromTab(tab.id, tab.url, {
      scroll: options.scroll,
    });
    if (!result) throw new Error('无法读取页面图片，请刷新后重试。');
    state.images = result.images;
    if (result?.pageUrl) state.pageUrl = result.pageUrl;
    if (result?.pageTitle) state.pageTitle = result.pageTitle;
    state.scanned = true;
    state.scanError = false;
    state.selected = new Set(state.images.slice(0, MAX_PAGE_IMAGES).map((img) => img.url));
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

async function doCapture(
  payload: CapturePayload,
  label: string,
  options: { deferSuccess?: boolean } = {},
): Promise<{ outcome: CaptureOutcome; report?: CaptureReport }> {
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
  state.edition = editionOf(probe.health);
  state.bundledExtension = bundledExtensionOf(probe.health);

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
      state.connNote = `配对已失效，请重新输入 ${editionLabel(state.edition)} 设置里的 6 位配对码。`;
      setOp(null);
      renderAll();
      return { outcome: 'failed' };
    }
    failWith(result.message);
    return { outcome: 'failed' };
  }

  const report = result.report;
  if (options.deferSuccess) {
    // 文章视频还在提交时不要留着「正在发送」卡，让顶部任务卡接管进度
    if (state.op?.type === 'saving') setOp(null);
  } else {
    setOp({ type: 'success', title: label, detail: `${captureReportCounts(report, ' · ')}，已写入 Fullfold。` }, 6500);
  }
  state.saved = true;
  els.savedBadge.classList.remove('hidden');
  await refreshBridgeState();
  return { outcome: 'saved', report };
}

async function handleSaveImages(): Promise<void> {
  if (state.busy) return;
  const selected = state.images.filter((img) => state.selected.has(img.url));
  if (selected.length === 0) {
    setOp({ type: 'warn', title: '还没有选中素材', detail: '点一下卡片右上角的圆形勾选，再保存。' });
    return;
  }

  state.retry = handleSaveImages;

  let list = selected.map((img) => ({ ...img, url: upgradeImageUrl(img.url) }));
  let truncated = false;
  if (list.length > MAX_PAGE_IMAGES) {
    list = list.slice(0, MAX_PAGE_IMAGES);
    truncated = true;
  }

  const pageUrl = state.pageUrl || state.tab?.url || '';
  const source = sourceFromPage(pageUrl, state.tab?.title ?? '');
  const rawPayload = buildImagesPayload(source, list, 'cover', currentCaptureOptions());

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
    const limitNote = truncated ? `单次最多 ${MAX_PAGE_IMAGES} 张，超出的图片未发送。` : '';
    if (truncated) {
      if (outcome === 'saved') {
        setOp({ type: 'success', title: `已保存 ${list.length} 张图片`, detail: limitNote }, 6500);
      } else if (outcome === 'queued' && state.op?.type === 'warn') {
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
 * 把提取好的整页文章构建为载荷、本地化配图并发送。
 */
async function sendExtractedArticle(
  article: ExtractedArticle,
  page: { url: string; title: string; iconCandidates?: string[] },
  tab: chrome.tabs.Tab,
  label: string,
  options: { deferSuccess?: boolean } = {},
): Promise<{ report: CaptureReport; imagesSent: number; overflow: string } | null> {
  // 站点图标：页面声明的 icon → 浏览器 favIconUrl → 站点根兜底；失败不影响保存。
  const siteUrl = page.url || tab.url || '';
  const siteIcon = await captureBestSiteIcon(
    [...(page.iconCandidates ?? []), tab.favIconUrl, defaultSiteIconUrl(siteUrl)],
    {},
    siteUrl,
  );
  const rawPayload = buildExtractedArticlePayload(article, page, tab, {
    ...currentCaptureOptions(),
    siteIcon,
  });
  const stats = articleImageStats(article);
  const overflow = articleImageOverflowNotice(stats.total, rawPayload.images.length);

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
  const sent = await doCapture(finalPayload, label, options);
  // 离线队列路径同样要提示超限：载荷已被截断，只暂存前 N 张。
  const queuedNote = articleImageQueuedNotice(stats.total, finalPayload.images.length);
  if (queuedNote && sent.outcome === 'queued' && state.op?.type === 'warn') {
    setOp({ ...state.op, detail: `${state.op.detail} ${queuedNote}` });
  }
  return sent.report
    ? { report: sent.report, imagesSent: finalPayload.images.length, overflow }
    : null;
}

function siteSavedLabel(): string {
  const site = state.site;
  if (site?.siteId === 'xiaohongshu') return '已保存小红书笔记';
  if (site?.siteId === 'bilibili') return '已保存哔哩哔哩文章';
  if (site?.siteId === 'unsplash') return '已保存 Unsplash 作品';
  if (site?.siteId === 'zhihu') return '已保存知乎内容';
  if (site?.siteId === 'weibo') return '已保存微博';
  if (site?.siteId === 'pinterest') return '已保存 Pinterest';
  if (site?.siteId === 'sspai') return '已保存少数派文章';
  if (site?.siteId === 'juejin') return '已保存掘金文章';
  if (site?.siteId === 'csdn') return '已保存 CSDN 文章';
  if (site?.siteId === 'wechat') {
    return site.pageKind === 'picture' ? '已保存公众号图片帖' : '已保存公众号文章';
  }
  return '已保存文章';
}

function warnUnsupportedPage(): void {
  setOp({ type: 'warn', title: '当前页面不支持剪藏', detail: '请切换到普通网页（http/https）再试。' });
}

/** 提取页面的结果形状。 */
type ExtractedPage = {
  url: string;
  title: string;
  iconCandidates: string[];
  extraction: { ok: true; article: ExtractedArticle } | { ok: false; error: string };
};

type SaveOutcome =
  | { kind: 'extract_failed'; error: string }
  | { kind: 'not_saved' }
  | { kind: 'saved'; duplicate: boolean; detail: string };

/** 整页文章：提取 → 本地化配图 → 发送，并把结果整理成可展示的数量文案。 */
async function saveArticleFlow(
  tab: chrome.tabs.Tab,
  label: string,
  extract: () => Promise<ExtractedPage>,
): Promise<SaveOutcome> {
  const page = await extract();
  if (!page.extraction.ok) {
    return { kind: 'extract_failed', error: page.extraction.error };
  }
  const sent = await sendExtractedArticle(page.extraction.article, page, tab, label);
  if (!sent) return { kind: 'not_saved' };

  const duplicate = sent.report.accepted === 0 && sent.report.duplicates > 0;
  if (duplicate) return { kind: 'saved', duplicate: true, detail: '文章已存在' };
  const imagesFailed = sent.report.failed.length;
  const imagesSaved = Math.max(0, sent.imagesSent - imagesFailed);
  const parts = [`新增 ${sent.report.accepted}`];
  if (sent.report.duplicates > 0) parts.push(`重复 ${sent.report.duplicates}`);
  if (imagesSaved > 0) parts.push(`图片 ${imagesSaved}`);
  if (imagesFailed > 0) parts.push(`图片失败 ${imagesFailed}`);
  // 图片总数超上限与下载失败是两种原因：这里单独给出可解释的超限文案。
  if (sent.overflow) parts.push(sent.overflow);
  return { kind: 'saved', duplicate: false, detail: parts.join('，') };
}

async function handleSaveArticle(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }

  state.retry = handleSaveArticle;
  state.xProgress = null;
  renderSitePanel();
  setBusy(true);
  try {
    setOp({
      type: 'saving',
      title: '正在提取正文与高保真快照…',
      detail: '整页内容会先在本机解析，不会上传到任何服务器。',
      progress: null,
    });
    const result = await saveArticleFlow(
      tab,
      siteSavedLabel(),
      async () => {
        const page = await extractArticleFromTab(
          tab.id as number,
          {
            expandThread: state.xExpand,
            pageUrl: tab.url,
            prefs: { ...state.sitePrefs },
          },
          (progress) => {
            state.xProgress = progress;
            renderSitePanel();
            if (progress.stage === 'expand' || progress.stage === 'collect') {
              setOp({
                type: 'saving',
                title:
                  progress.stage === 'expand'
                    ? '正在展开折叠的长帖…'
                    : `正在补齐同作者长串…已收 ${progress.count} 条`,
                detail: '只在本机解析页面，滚完会自动回到你原来的阅读位置。',
                progress: null,
              });
            }
          },
        );
        if (page.extraction.ok && page.extraction.article.xMeta) {
          state.xKind = page.extraction.article.xMeta.kind;
          state.xProgress = {
            stage: 'save',
            count: page.extraction.article.xMeta.count,
            truncated: page.extraction.article.xMeta.truncated,
          };
          renderSitePanel();
        }
        return page;
      },
    );
    if (result.kind === 'extract_failed') {
      state.xProgress = null;
      renderSitePanel();
      failWith(result.error, '没能提取这篇文章');
      return;
    }
    if (result.kind === 'not_saved') {
      state.xProgress = null;
      renderSitePanel();
      return;
    }
    if (result.duplicate) {
      setOp({ type: 'info', title: siteSavedLabel(), detail: '文章已存在，未重复写入。' });
    } else {
      setOp({ type: 'success', title: siteSavedLabel(), detail: `${result.detail}，已写入 Fullfold。` }, 6500);
    }
    if (state.xKind) {
      const previous = state.xProgress as XProgress | null;
      state.xProgress = {
        stage: 'done',
        count: previous?.count ?? 1,
        truncated: previous?.truncated ?? false,
      };
      renderSitePanel();
    }
  } catch (error) {
    state.xProgress = null;
    renderSitePanel();
    failWith(error);
  } finally {
    setBusy(false);
  }
}

function handleToggleAll(): void {
  const images = state.images.slice(0, MAX_SHOWN);
  const hasAny = images.length > 0;
  const allSelected = hasAny && images.every((img) => state.selected.has(img.url));
  if (allSelected) {
    for (const img of images) state.selected.delete(img.url);
  } else {
    for (const img of images) state.selected.add(img.url);
  }
  renderGrid();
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
  els.scanMoreBtn.addEventListener('click', () => void scanImages({ scroll: true }));
  els.toggleAllBtn.addEventListener('click', handleToggleAll);
  els.saveImagesBtn.addEventListener('click', () => void handleSaveImages());
  els.saveArticleBtn.addEventListener('click', () => void handleSaveArticle());
  els.siteToggle.addEventListener('click', () => {
    const toggle = state.site?.toggle;
    if (!toggle) return;
    const next = !(state.sitePrefs[toggle.prefKey] ?? toggle.defaultValue);
    state.sitePrefs[toggle.prefKey] = next;
    if (toggle.prefKey === X_THREAD_PREF_KEY) state.xExpand = next;
    renderSitePanel();
    void chrome.storage.local.set({ [toggle.prefKey]: next }).catch(() => undefined);
  });
}

async function init(): Promise<void> {
  bindEvents();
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
  await Promise.all([detectSitePage(), refreshBridgeState()]);
  // Unsplash 照片/图集：自动切到「页面图片」，由 switchTab 触发一次不滚动扫描。
  if (state.site?.preferredTab === 'images') {
    await switchTab('images');
  }
}

void init();
