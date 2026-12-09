import './popup.css';

import { checkUrl, fetchStatus, pairBridge, probeBridge, sendCapture } from '../lib/bridge';
import type { BridgeFolder, CapturePayload, CaptureReport } from '../lib/types';
import {
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_IMAGES_PER_CAPTURE,
  sourceFromPage,
} from '../lib/payload';
import type { CaptureOptions } from '../lib/payload';
import type { CollectedPageImage } from '../lib/collect';
import {
  collectImagesFromTab,
  detectSelectionInTab,
  extractArticleFromTab,
  extractSelectionFromTab,
  isCapturablePage,
  probeSiteInTab,
} from '../lib/tabExtract';
import type { ExtractedArticle } from '../lib/article';
import { enrichPayloadWithImageBytes, upgradeImageUrl } from '../lib/imageFetch';
import { clearToken, enqueueOffline, loadOfflineQueue, loadToken, saveToken } from '../lib/session';
import { describeFailure } from '../lib/errors';
import { shouldShowSitePanel, shouldShowSiteToggle } from '../lib/selection';
import { discoverArticleVideos, discoverTabVideos } from '../lib/videoDiscover';
import { scopeXCandidatesToPage } from '../lib/xVideo';
import {
  articleFullySaved,
  articleResultDetail,
  captureArticleWithVideos,
  type ArticleFlowDeps,
  type SentArticle,
} from '../lib/articleVideos';
import { formatBytes, formatDuration, type VideoCandidate } from '../lib/video';
import {
  VIDEO_JOBS_KEY,
  VIDEO_MSG,
  awaitCommittedVideos,
  awaitPrefetchedVideos,
  isTerminalPhase,
  parseJobStates,
  type VideoJobState,
  type VideoPrefetchResponse,
} from '../lib/videoJob';
import { VIDEO_CAPTURE_KEY, loadVideoCaptureFlag, syncVideoCaptureFlag, videoEnabledFromHealth } from '../lib/videoGate';
import {
  estimatedVariantBytes,
  highestVariant,
  isStreamingSite,
  skipsArticleVideos,
  mediaSummary,
  nearestVariant,
  variantOptionLabel,
  variantResolution,
} from '../lib/videoUi';
import { silentDiag } from '../lib/log';
import { isWechatUrl } from '../lib/sites/wechatUrl';
import type { SiteProbeResult } from '../lib/sites/types';
import { X_THREAD_PREF_KEY, type XPageKind, type XProgress } from '../lib/x';

type ConnState = 'checking' | 'ready' | 'not_running' | 'unpaired' | 'no_library' | 'unsupported' | 'error';
type TabView = 'article' | 'images';
type CardKind = 'ok' | 'warn' | 'err' | 'info';
/** selection：打开弹窗时页面有选区，只保存选中部分；page：整页（可从 selection 单向切到 page） */
type CaptureMode = 'selection' | 'page';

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
  mode: CaptureMode;
  conn: ConnState;
  connNote: string;
  library: string | null;
  inbox: number;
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
  /** 桌面端轻量视频总开关（本地镜像）。 */
  videoEnabled: boolean;
  /** 最近一次探测到的桥协议。 */
  videoProtocol: number | null;
  /** 可保存的视频候选。 */
  videos: VideoCandidate[];
  /** 视频候选已探测过（避免切页签重复扫描）。 */
  videosDiscovered: boolean;
  /** 当前页有视频位但全是流媒体/加密，展示温和提示。 */
  videoUnsupported: boolean;
  /** 视频卡/文章条选中的清晰度 URL，键为候选最高档 URL。 */
  videoChoices: Map<string, string>;
  /** 文章页单行条的目标高度；null = 最高画质。 */
  articleTargetHeight: number | null;
  /** 打开弹窗时选区字符数；切页/重绘后仍保留「约 N 字」 */
  selectionChars: number;
  /** 混排网格中选中的视频 URL。 */
  selectedVideos: Set<string>;
  /** 后台视频任务（用于顶部进度条）。 */
  videoJobs: VideoJobState[];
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
  site: null,
  sitePrefs: {},
  xKind: null,
  xExpand: true,
  xProgress: null,
  videoEnabled: false,
  videoProtocol: null,
  videos: [],
  videosDiscovered: false,
  videoUnsupported: false,
  videoChoices: new Map(),
  articleTargetHeight: null,
  selectionChars: 0,
  selectedVideos: new Set(),
  videoJobs: [],
};

const MAX_SHOWN = 80;
/** 弹窗打开期间的视频任务快照，用来识别独立视频向终态的跃迁 */
let videoJobsSnapshot: VideoJobState[] = [];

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
  saveSelectionBtn: el<HTMLButtonElement>('save-selection-btn'),
  saveArticleLabel: el<HTMLSpanElement>('save-article-label'),
  siteToggleLabel: el<HTMLDivElement>('site-toggle-label'),
  siteToggleHint: el<HTMLDivElement>('site-toggle-hint'),
  articleVideoRow: el<HTMLDivElement>('article-video-row'),
  avTitle: el<HTMLDivElement>('av-title'),
  avSub: el<HTMLDivElement>('av-sub'),
  articleResSelect: el<HTMLSelectElement>('article-res-select'),
  unsupportedNote: el<HTMLDivElement>('unsupported-note'),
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

function videoJobProgressPercent(job: VideoJobState): number | null {
  if (job.total <= 0) return null;
  return Math.max(0, Math.min(1, job.received / job.total));
}

function videoJobCard(): HTMLElement | null {
  const active = state.videoJobs.filter((job) => !isTerminalPhase(job.phase));
  if (active.length === 0) return null;
  // 有下载/上传就先展示它们，避免被排队任务挡住真实进度
  const job =
    active.find((item) => item.phase === 'downloading') ??
    active.find((item) => item.phase === 'uploading') ??
    active.find((item) => item.phase === 'held') ??
    active.find((item) => item.phase === 'queued') ??
    active[0]!;
  const position = active.indexOf(job) + 1;
  const total = active.length;
  const percent = videoJobProgressPercent(job);
  const where = total > 1 ? ` ${position}/${total}` : '';
  if (job.phase === 'downloading') {
    const pct = percent !== null ? Math.round(percent * 100) : null;
    const bytes =
      job.total > 0
        ? `${formatBytes(job.received)} / ${formatBytes(job.total)}`
        : `已下载 ${formatBytes(job.received)}（总大小未知）`;
    return alertCard(
      'info',
      `正在下载视频${where}${pct !== null ? ` ${pct}%` : ''}`,
      `${bytes} · 关闭弹窗也会在后台继续完成`,
      [],
      false,
      percent === null ? 'indeterminate' : percent,
    );
  }
  if (job.phase === 'uploading') {
    return alertCard(
      'info',
      `正在写入本地图库${where}`,
      job.attachTo
        ? '视频已下载完，正在附加到文章；关闭弹窗也会继续完成'
        : '视频已下载完，正在写入本地图库；关闭弹窗也会继续完成',
      [],
      false,
      percent,
    );
  }
  if (job.phase === 'held') {
    return alertCard('info', `视频已下载${where}`, '等待文章保存后写入图库', [], false, percent);
  }
  return alertCard(
    'info',
    `视频排队中${where}`,
    '关闭弹窗也会在后台继续完成',
    [],
    false,
    percent,
  );
}

/** 独立视频任务从排队/下载/上传跃迁到 done/error 时给一次终态反馈 */
function announceVideoTransitions(next: VideoJobState[]): void {
  for (const job of next) {
    // 文章附带的视频由文章完成态统一提示，绝不能被独立视频横幅抢走
    if (!isTerminalPhase(job.phase) || job.hold || job.attachTo) continue;
    const previous = videoJobsSnapshot.find((item) => item.id === job.id);
    if (!previous || isTerminalPhase(previous.phase)) continue;
    const title = job.phase === 'done' ? '视频已保存' : '视频未保存';
    if (job.phase === 'done') {
      setOp({ type: 'success', title, detail: job.message || '已写入 Fullfold。' }, 5500);
    } else if (job.phase === 'error') {
      setOp({ type: 'warn', title, detail: job.message || '后台下载没有完成。' });
    }
  }
  videoJobsSnapshot = next;
}

function renderBanners(): void {
  const cards: HTMLElement[] = [];
  if (state.op) {
    cards.push(opCard(state.op));
  } else {
    const conn = connectionCard();
    if (conn) cards.push(conn);
  }
  const videoJob = videoJobCard();
  if (videoJob) cards.push(videoJob);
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
  // 选区模式不走站点整页提取，面板与开关一起收起，避免误导
  const show = shouldShowSitePanel({
    hasSite: Boolean(state.site),
    tabView: state.tabView,
    mode: state.mode,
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

function visibleVideos(): VideoCandidate[] {
  return state.videoEnabled ? state.videos.filter((video) => video.status === 'ok') : [];
}

/** 文章页只计本帖/本页的视频；媒体网格仍展示全页候选，避免评论区视频混进文章计数。 */
function articleScopedVideos(): VideoCandidate[] {
  const videos = visibleVideos();
  if (!state.pageUrl) return videos;
  return scopeXCandidatesToPage({ candidates: videos }, state.pageUrl, []).candidates;
}

/** 媒体网格与全选共用同一份「前 MAX_SHOWN 项」，视频优先、图片补足。 */
function shownMedia(): { videos: VideoCandidate[]; images: CollectedPageImage[] } {
  const videos = visibleVideos().slice(0, MAX_SHOWN);
  const images = state.images.slice(0, Math.max(0, MAX_SHOWN - videos.length));
  return { videos, images };
}

function variantOptionsFor(video: VideoCandidate): HTMLOptionElement[] {
  const variants = video.variants ?? [];
  return variants.map((variant) => {
    const option = document.createElement('option');
    option.value = String(variant.height || variant.bitrate || 0);
    option.textContent = variantOptionLabel(variant, video.duration);
    return option;
  });
}

function selectedVideoVariant(video: VideoCandidate): string {
  const chosen = state.videoChoices.get(video.url);
  if (chosen) return chosen;
  return highestVariant(video)?.url ?? video.url;
}

function setArticleTarget(height: number | null): void {
  state.articleTargetHeight = height;
  for (const video of visibleVideos()) {
    const variant = nearestVariant(video.variants ?? [], height);
    if (variant) state.videoChoices.set(video.url, variant.url);
  }
}

function renderArticleVideoRow(): void {
  const videos = articleScopedVideos();
  const showRow = state.videoEnabled && state.tabView === 'article' && videos.length > 0;
  const showUnsupported =
    state.videoEnabled && state.tabView === 'article' && !showRow && state.videoUnsupported;
  els.articleVideoRow.classList.toggle('hidden', !showRow);
  els.unsupportedNote.classList.toggle('hidden', !showUnsupported);
  if (!showRow) return;
  els.avTitle.textContent = `含 ${videos.length} 个视频`;
  const withVariants = videos.find((video) => (video.variants?.length ?? 0) > 1) ?? videos[0];
  const variants = withVariants?.variants ?? [];
  if (variants.length > 1 && withVariants) {
    const options = variantOptionsFor(withVariants);
    els.articleResSelect.replaceChildren(...options);
    const target = state.articleTargetHeight;
    const matched = target
      ? options.findIndex((option) => Number(option.value) === target)
      : -1;
    els.articleResSelect.selectedIndex = matched >= 0 ? matched : 0;
    els.articleResSelect.classList.remove('hidden');
    els.avSub.textContent = '随文章保存，默认最高画质';
  } else {
    els.articleResSelect.classList.add('hidden');
    els.articleResSelect.replaceChildren();
    const variant = highestVariant(videos[0]!);
    const bytes = estimatedVariantBytes(variant, videos[0]!.duration);
    els.avSub.textContent = `随文章保存 · MP4${bytes > 0 ? ` · 约 ${formatBytes(bytes)}` : ''}`;
  }
}

async function discoverVideos(): Promise<void> {
  const pageUrl = state.pageUrl || state.tab?.url || '';
  if (!state.videoEnabled || !state.tab?.id || !isCapturablePage(pageUrl)) {
    state.videos = [];
    state.videoUnsupported = false;
    state.videosDiscovered = false;
    renderVideoUi();
    return;
  }
  // 公众号：内嵌视频号是 blob/m3u8，拉不到 MP4；直接按无视频处理，也不显示「不支持」提示。
  if (isWechatUrl(pageUrl)) {
    state.videos = [];
    state.videoChoices = new Map();
    state.selectedVideos.clear();
    state.videoUnsupported = false;
    state.videosDiscovered = true;
    renderVideoUi();
    return;
  }
  // 流媒体站点直接短路：不扫帧、不读嗅探，B 站档位 A 卡片/文章永远不被视频阻塞。
  if (isStreamingSite(pageUrl)) {
    state.videos = [];
    state.videoChoices = new Map();
    state.selectedVideos.clear();
    state.videoUnsupported = true;
    state.videosDiscovered = true;
    renderVideoUi();
    return;
  }
  state.videosDiscovered = true;
  try {
    const selectionOnly = state.mode === 'selection';
    const result = await discoverTabVideos(
      state.tab.id,
      state.tab.url || state.pageUrl,
      silentDiag,
      selectionOnly ? { selectionOnly: true } : {},
    );
    // 选区模式只保留扫描到选区 DOM 的候选；嗅探是全页共享的，不能把整页视频算进选区。
    const candidates = selectionOnly
      ? result.candidates.filter((video) => video.sources.includes('scan'))
      : result.candidates;
    const saveable = candidates.filter((video) => video.status === 'ok');
    state.videos = saveable;
    state.videoChoices = new Map(
      saveable.map((video) => {
        const variant = highestVariant(video);
        return [video.url, variant?.url ?? video.url];
      }),
    );
    // 网格只展示前 MAX_SHOWN 项，默认选择也只覆盖这些，保存不会被看不见的候选撑爆
    state.selectedVideos = new Set(saveable.slice(0, MAX_SHOWN).map((video) => video.url));
    const hasSelectedHls = selectionOnly
      ? candidates.some((video) => video.status === 'hls')
      : result.hls.length > 0;
    state.videoUnsupported =
      saveable.length === 0 &&
      (hasSelectedHls || result.blobs.length > 0 || (result.xUnavailable ?? 0) > 0);
  } catch {
    state.videos = [];
    state.videoUnsupported = isStreamingSite(pageUrl);
  }
  renderVideoUi();
}

function renderVideoUi(): void {
  renderArticleVideoRow();
  renderTabs();
  renderGrid();
  updateControls();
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
  const hasVideos = visibleVideos().length > 0;
  els.tabImagesLabel.textContent = hasVideos ? '图片与视频' : '页面图片';
}

function renderImageSummary(): void {
  const videos = visibleVideos();
  const total = state.images.length + videos.length;
  if (state.scanning) {
    els.imageSummary.textContent = state.videoEnabled ? '正在读取页面图片与视频…' : '正在读取页面图片…';
  } else if (state.scanError) {
    els.imageSummary.textContent = '没能读取页面图片';
  } else if (!state.scanned) {
    els.imageSummary.textContent = '还没有扫描这个页面';
  } else if (total === 0) {
    els.imageSummary.textContent = '没有找到可保存的素材';
  } else {
    const summary = mediaSummary(state.selectedVideos.size, state.selected.size);
    els.imageSummary.textContent = summary || '未选择素材';
  }

  els.imageCount.textContent = String(total);
  els.imageCount.classList.toggle('hidden', total === 0);
}

function articleLabel(): string {
  const site = state.site;
  if (!site) return '保存整页文章与快照';
  if (site.siteId === 'xiaohongshu') return '保存小红书笔记';
  if (site.siteId === 'bilibili') {
    return site.pageKind === 'video' || site.pageKind === 'bangumi' ? '保存视频卡片' : '保存整页文章';
  }
  if (site.siteId === 'unsplash') return '保存作品卡';
  if (site.siteId === 'wechat') {
    return site.pageKind === 'picture' ? '保存公众号图片帖' : '保存公众号文章';
  }
  return '保存文章';
}

function updateControls(): void {
  const canCapture = capturable();
  const blocked = state.busy || !canCapture || state.conn === 'no_library';
  const videos = visibleVideos();

  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.recheckBtn.disabled = state.busy || state.checking;
  els.unpairBtn.classList.toggle('hidden', !state.token);
  els.unpairBtn.disabled = state.busy;
  const inSelectionMode = state.mode === 'selection';
  els.scanMoreBtn.disabled = blocked || inSelectionMode;
  els.toggleAllBtn.disabled = blocked || state.images.length + videos.length === 0;
  els.saveArticleBtn.disabled = blocked;
  els.saveSelectionBtn.disabled = blocked;
  els.fullPageBtn.disabled = state.busy;
  els.saveSelectionBtn.classList.toggle('hidden', !inSelectionMode);
  els.fullPageBtn.classList.toggle('hidden', !inSelectionMode);
  els.saveArticleBtn.classList.toggle('hidden', inSelectionMode);
  els.saveImagesBtn.disabled = blocked || state.selected.size + state.selectedVideos.size === 0;

  const selectedCount = state.selected.size + state.selectedVideos.size;
  const photoOnly = state.site?.siteId === 'unsplash' && state.site.pageKind === 'photo';
  const imagesLabel = photoOnly ? '保存高清原图' : '保存所选图片';
  if (state.selectedVideos.size > 0) {
    els.saveImagesBtn.textContent = selectedCount > 0 ? `保存所选到图库（${selectedCount}）` : '保存所选到图库';
  } else {
    els.saveImagesBtn.textContent = selectedCount > 0 ? `${imagesLabel}（${selectedCount}）` : imagesLabel;
  }

  const videoArticle = articleScopedVideos().length > 0;
  const selectionSuffix = inSelectionMode && state.selectionChars > 0 ? `（约 ${state.selectionChars} 字）` : '';
  if (videoArticle) {
    els.saveArticleLabel.textContent = inSelectionMode ? `保存选中部分与视频${selectionSuffix}` : '保存文章与视频';
    if (els.saveSelectionLabel) els.saveSelectionLabel.textContent = `保存选中部分与视频${selectionSuffix}`;
  } else {
    els.saveArticleLabel.textContent = articleLabel();
    if (els.saveSelectionLabel) els.saveSelectionLabel.textContent = `保存选中部分${selectionSuffix}`;
  }

  const { videos: shownVideos, images: shownImages } = shownMedia();
  const hasAny = shownImages.length > 0 || shownVideos.length > 0;
  const allImagesSelected =
    shownImages.length === 0 || shownImages.every((img) => state.selected.has(img.url));
  const allVideosSelected =
    shownVideos.length === 0 || shownVideos.every((v) => state.selectedVideos.has(v.url));
  els.toggleAllBtn.textContent = hasAny && allImagesSelected && allVideosSelected ? '全不选' : '全选';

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
  renderArticleVideoRow();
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

function videoTile(video: VideoCandidate): HTMLElement {
  const selected = state.selectedVideos.has(video.url);
  const item = document.createElement('div');
  item.className = `media-tile video-card${selected ? ' selected' : ''}`;
  item.tabIndex = 0;
  item.dataset.kind = 'video';
  item.setAttribute('role', 'checkbox');
  item.setAttribute('aria-checked', String(selected));
  item.setAttribute('aria-label', video.title || '页面视频');
  item.title = [video.title || '', video.url].filter(Boolean).join('\n');

  const thumb = document.createElement('span');
  thumb.className = 'media-thumb';
  if (video.poster) {
    const img = document.createElement('img');
    img.loading = 'lazy';
    img.alt = '';
    img.src = video.poster;
    img.addEventListener('error', () => img.remove());
    thumb.append(img);
  }
  const play = document.createElement('span');
  play.className = 'play-badge';
  play.textContent = '▶';
  thumb.append(play);
  if (video.duration > 0) {
    const dur = document.createElement('span');
    dur.className = 'dur-pill';
    dur.textContent = formatDuration(video.duration);
    thumb.append(dur);
  }
  const check = document.createElement('span');
  check.className = 'check-dot';
  check.textContent = selected ? '✓' : '';
  thumb.append(check);

  const foot = document.createElement('span');
  foot.className = 'media-foot';
  const variants = video.variants ?? [];
  if (variants.length > 1) {
    const select = document.createElement('select');
    select.className = 'res-select';
    select.setAttribute('aria-label', '选择清晰度');
    const options = variantOptionsFor(video);
    const chosenIndex = variants.findIndex((v) => v.url === selectedVideoVariant(video));
    options.forEach((option, index) => {
      option.selected = index === (chosenIndex >= 0 ? chosenIndex : 0);
      select.append(option);
    });
    select.addEventListener('click', (event) => event.stopPropagation());
    select.addEventListener('keydown', (event) => event.stopPropagation());
    select.addEventListener('change', (event) => {
      event.stopPropagation();
      const chosen = variants[select.selectedIndex] ?? variants[0];
      if (chosen) {
        state.videoChoices.set(video.url, chosen.url);
        // 卡片上的选择同步成文章页的目标清晰度（同页多视频按高度就近匹配）
        state.articleTargetHeight = chosen.height > 0 ? chosen.height : state.articleTargetHeight;
      }
      // 只刷新文章条、计数与按钮，不重建网格，避免下拉失焦/闪一下
      renderArticleVideoRow();
      renderTabs();
      updateControls();
    });
    foot.append(select);
  } else {
    const label = document.createElement('span');
    label.textContent = 'MP4 视频';
    const meta = document.createElement('span');
    const variant = highestVariant(video);
    const bytes = estimatedVariantBytes(variant, video.duration);
    // 没有多档时右侧只在有真实尺寸时显示，避免「MP4 视频  MP4 视频」
    const resolution =
      video.height > 0
        ? `${video.height}p`
        : variant && (variant.height > 0 || variant.width > 0)
          ? variantResolution(variant)
          : '';
    meta.textContent = bytes > 0 ? formatBytes(bytes) : resolution;
    foot.append(label);
    if (meta.textContent) foot.append(meta);
  }

  item.append(thumb, foot);
  const toggle = (): void => {
    const nowSelected = !state.selectedVideos.has(video.url);
    if (nowSelected) state.selectedVideos.add(video.url);
    else state.selectedVideos.delete(video.url);
    item.classList.toggle('selected', nowSelected);
    item.setAttribute('aria-checked', String(nowSelected));
    check.textContent = nowSelected ? '✓' : '';
    updateControls();
  };
  item.addEventListener('click', toggle);
  item.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    event.preventDefault();
    toggle();
  });
  return item;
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
  thumb.src = img.previewUrl ?? img.url;
  thumb.addEventListener('error', () => thumb.classList.add('broken'));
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
  const videos = visibleVideos();
  const { videos: shownVideos, images: shownImages } = shownMedia();
  if (state.images.length === 0 && videos.length === 0) {
    const noun = state.videoEnabled ? '图片或视频' : '图片';
    showEmptyGrid(
      state.scanError
        ? '没能读取这个页面的图片，点提示里的「立即重试」再试一次。'
        : state.scanned
          ? state.mode === 'selection'
            ? `选区内没有可保存的${noun}（在「剪藏文章」里点「切换至整页保存」可扫描整页）。`
            : `没有发现可保存的${noun}（data:/blob: 媒体与跟踪像素已忽略）。`
          : '切换到「页面图片」时才会扫描，不会自动滚动网页。',
    );
    updateControls();
    return;
  }

  const fragment = document.createDocumentFragment();
  for (const video of shownVideos) fragment.append(videoTile(video));
  for (const img of shownImages) fragment.append(imageTile(img));

  if (state.images.length + videos.length > MAX_SHOWN) {
    const note = document.createElement('p');
    note.className = 'empty';
    note.textContent = `仅显示前 ${MAX_SHOWN} 项（共 ${state.images.length + videos.length} 项）。`;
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

async function applyVideoEnabled(enabled: boolean, protocol: number | null): Promise<void> {
  state.videoEnabled = enabled;
  state.videoProtocol = protocol;
  if (!enabled) {
    videoJobsSnapshot = [];
    state.videos = [];
    state.videosDiscovered = false;
    state.videoUnsupported = false;
    state.videoChoices = new Map();
    state.selectedVideos.clear();
    state.articleTargetHeight = null;
  }
  await syncVideoCaptureFlag(enabled);
  renderVideoUi();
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
    if (state.videoEnabled) await applyVideoEnabled(false, null);
    renderAll();
    return;
  }
  state.port = probe.port;
  const videoEnabled = videoEnabledFromHealth(probe.health);
  state.videoProtocol = probe.health.protocol;
  if (videoEnabled !== state.videoEnabled) await applyVideoEnabled(videoEnabled, probe.health.protocol);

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
  if (state.videoEnabled && !state.videosDiscovered && capturable()) {
    await discoverVideos();
  }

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
  renderArticleVideoRow();
  renderSitePanel();
  renderBanners();
  if (tab === 'article' && state.videoEnabled && !state.videosDiscovered && !state.busy) {
    await discoverVideos();
  }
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
      selectionOnly: state.mode === 'selection',
    });
    if (!result) throw new Error('无法读取页面图片，请刷新后重试。');
    state.images = result.images;
    if (result?.pageUrl) state.pageUrl = result.pageUrl;
    if (result?.pageTitle) state.pageTitle = result.pageTitle;
    state.scanned = true;
    state.scanError = false;
    state.selected = new Set(state.images.slice(0, MAX_IMAGES_PER_CAPTURE).map((img) => img.url));
    if (state.videoEnabled && !state.videosDiscovered) await discoverVideos();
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
  if (options.deferSuccess) {
    // 文章视频还在提交时不要留着「正在发送」卡，让顶部任务卡接管进度
    if (state.op?.type === 'saving') setOp(null);
  } else {
    const parts = [`新增 ${report.accepted}`];
    if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
    if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
    setOp({ type: 'success', title: label, detail: `${parts.join(' · ')}，已写入 Fullfold。` }, 6500);
  }
  state.saved = true;
  els.savedBadge.classList.remove('hidden');
  await refreshBridgeState();
  return { outcome: 'saved', report };
}

async function dispatchVideoSaves(videos: VideoCandidate[]): Promise<boolean> {
  if (videos.length === 0) return true;
  const options = currentCaptureOptions();
  const requests = videos.map((video) => ({
    videoUrl: selectedVideoVariant(video),
    pageUrl: state.pageUrl || state.tab?.url || '',
    pageTitle: state.pageTitle || state.tab?.title || '网页视频',
    ...(options.tags ? { tags: options.tags } : {}),
    ...(options.folders ? { folders: options.folders } : {}),
  }));
  try {
    const response = (await chrome.runtime.sendMessage({
      type: VIDEO_MSG.save,
      requests,
    })) as { ok?: boolean; message?: string; jobIds?: string[] } | undefined;
    if (!response?.ok) {
      setOp({
        type: 'warn',
        title: '视频未能开始下载',
        detail: response?.message ?? '后台下载没有响应，请确认桌面端仍在运行。',
      });
      return false;
    }
    await refreshVideoJobs();
    setOp(
      {
        type: 'info',
        title: videos.length > 1 ? `${videos.length} 个视频正在后台下载` : '视频正在后台下载',
        detail: '关闭弹窗也会继续完成，进度会显示在顶部。',
      },
      6500,
    );
    return true;
  } catch {
    setOp({
      type: 'warn',
      title: '视频未能开始下载',
      detail: '与后台的连接中断，请重新打开插件后再试。',
    });
    return false;
  }
}

async function refreshVideoJobs(): Promise<void> {
  try {
    if (!chrome.storage?.session) {
      state.videoJobs = [];
      renderBanners();
      return;
    }
    const data = await chrome.storage.session.get(VIDEO_JOBS_KEY);
    const next = parseJobStates(data[VIDEO_JOBS_KEY]);
    announceVideoTransitions(next);
    state.videoJobs = next;
  } catch {
    state.videoJobs = [];
  }
  renderBanners();
}

async function handleSaveImages(): Promise<void> {
  if (state.busy) return;
  const selected = state.images.filter((img) => state.selected.has(img.url));
  const selectedVideos = visibleVideos().filter((video) => state.selectedVideos.has(video.url));
  if (selected.length === 0 && selectedVideos.length === 0) {
    setOp({ type: 'warn', title: '还没有选中素材', detail: '点一下卡片右上角的圆形勾选，再保存。' });
    return;
  }

  state.retry = handleSaveImages;
  if (selected.length === 0) {
    setBusy(true);
    try {
      await dispatchVideoSaves(selectedVideos);
    } finally {
      setBusy(false);
    }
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
    const limitNote = truncated ? `单次最多 ${MAX_IMAGES_PER_CAPTURE} 张，超出的图片未发送。` : '';
    if (outcome === 'saved' && selectedVideos.length > 0) {
      const started = await dispatchVideoSaves(selectedVideos);
      if (started) {
        setOp({
          type: 'info',
          title: `已保存：图片 ${list.length}，视频下载中`,
          detail: `视频会在后台继续下载，进度显示在顶部。${limitNote}`,
        });
      } else {
        const videoError = state.op?.type === 'warn' ? state.op.detail : '后台下载没有响应。';
        // 图片已经落盘，重试只能重试视频，绝不再发一遍图片
        const retryVideos = async (): Promise<void> => {
          setBusy(true);
          try {
            await dispatchVideoSaves(selectedVideos);
          } finally {
            setBusy(false);
          }
        };
        state.retry = retryVideos;
        setOp({
          type: 'warn',
          title: `已保存 ${list.length} 张图片，但视频未能开始下载`,
          detail: `${videoError}${limitNote ? ` ${limitNote}` : ''}`,
          retryable: true,
        });
      }
    } else if (outcome === 'queued' && selectedVideos.length > 0) {
      // 离线队列只含图片；视频体积大且需要桌面端实时能力，不能假装已入队
      if (state.op?.type === 'warn') {
        setOp({
          ...state.op,
          detail: `${state.op.detail} 图片已暂存；视频需等桌面端运行后重新选择保存。${limitNote ? ` ${limitNote}` : ''}`,
        });
      }
    } else if (truncated) {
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
 * 把提取好的文章（整页或选区）构建为载荷、本地化配图并发送。
 */
async function sendExtractedArticle(
  article: ExtractedArticle,
  page: { url: string; title: string },
  tab: chrome.tabs.Tab,
  label: string,
  options: { deferSuccess?: boolean } = {},
): Promise<SentArticle | null> {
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
  const sent = await doCapture(finalPayload, label, options);
  return sent.report ? { report: sent.report, imagesSent: rawPayload.images.length } : null;
}

function siteSavedLabel(): string {
  const site = state.site;
  if (site?.siteId === 'xiaohongshu') return '已保存小红书笔记';
  if (site?.siteId === 'bilibili') {
    return site.pageKind === 'video' || site.pageKind === 'bangumi' ? '已保存视频卡片' : '已保存哔哩哔哩文章';
  }
  if (site?.siteId === 'unsplash') return '已保存 Unsplash 作品';
  if (site?.siteId === 'wechat') {
    return site.pageKind === 'picture' ? '已保存公众号图片帖' : '已保存公众号文章';
  }
  return '已保存文章';
}

function warnUnsupportedPage(): void {
  setOp({ type: 'warn', title: '当前页面不支持剪藏', detail: '请切换到普通网页（http/https）再试。' });
}

async function loadVideoJobStates(): Promise<VideoJobState[]> {
  try {
    if (!chrome.storage?.session) return [];
    const data = await chrome.storage.session.get(VIDEO_JOBS_KEY);
    return parseJobStates(data[VIDEO_JOBS_KEY]);
  } catch {
    return [];
  }
}

function waitForVideoJobsChange(): Promise<void> {
  return new Promise((resolve) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const done = (): void => {
      if (timer !== undefined) clearTimeout(timer);
      chrome.storage.onChanged?.removeListener(listener);
      resolve();
    };
    const listener = (
      changes: Record<string, chrome.storage.StorageChange>,
      area: string,
    ): void => {
      if (area === 'session' && changes[VIDEO_JOBS_KEY]) done();
    };
    timer = setTimeout(done, 2000);
    chrome.storage.onChanged?.addListener(listener);
  });
}

async function prefetchPopupVideos(
  requests: Parameters<ArticleFlowDeps['prefetchVideos']>[0],
): Promise<VideoPrefetchResponse> {
  try {
    const response = (await chrome.runtime.sendMessage({
      type: VIDEO_MSG.prefetch,
      requests,
    })) as { ok?: boolean; message?: string; jobIds?: string[] } | undefined;
    if (!response?.ok || !Array.isArray(response.jobIds)) {
      return { ok: false, message: response?.message ?? '视频下载任务没有启动' };
    }
    return awaitPrefetchedVideos(response.jobIds, {
      loadJobs: loadVideoJobStates,
      waitForChange: waitForVideoJobsChange,
      discard: discardPopupVideos,
      onProgress: (jobs) => {
        // 只合并这批任务，不能用单批 prefetch 状态覆盖页面上其他独立视频任务
        const merged = new Map(state.videoJobs.map((job) => [job.id, job]));
        for (const job of jobs) merged.set(job.id, job);
        state.videoJobs = [...merged.values()];
        renderBanners();
      },
    });
  } catch {
    return { ok: false, message: '与后台的连接中断，视频没有开始下载。' };
  }
}

async function discardPopupVideos(jobIds: string[]): Promise<void> {
  if (jobIds.length === 0) return;
  await chrome.runtime
    .sendMessage({ type: VIDEO_MSG.discard, jobIds })
    .catch(() => undefined);
}

async function commitPopupVideos(
  jobIds: string[],
  articleId: string,
): Promise<{ ok: true; jobIds: string[] } | { ok: false; message: string }> {
  try {
    const response = (await chrome.runtime.sendMessage({
      type: VIDEO_MSG.commit,
      jobIds,
      attachTo: articleId,
    })) as { ok?: boolean; jobIds?: string[]; message?: string } | undefined;
    if (!response?.ok) return { ok: false, message: response?.message ?? '视频写入文章失败' };
    return { ok: true, jobIds: response.jobIds ?? [] };
  } catch {
    return { ok: false, message: '与后台的连接中断，视频没有写入文章。' };
  }
}

function withChosenVariants<T extends { candidates: VideoCandidate[] }>(merged: T): T {
  const target = state.articleTargetHeight;
  return {
    ...merged,
    candidates: merged.candidates.map((candidate) => {
      // 卡片下拉明确选过的 URL 优先；没选过才用高度/码率最近邻
      const chosenUrl = state.videoChoices.get(candidate.url);
      const variant =
        (candidate.variants ?? []).find((item) => item.url === chosenUrl) ??
        nearestVariant(candidate.variants ?? [], target);
      return variant ? { ...candidate, url: variant.url } : candidate;
    }),
  };
}

async function saveArticleFlow(
  tab: chrome.tabs.Tab,
  tabId: number,
  label: string,
  extract: ArticleFlowDeps['extract'],
  scope: 'page' | 'selection' = 'page',
) {
  return captureArticleWithVideos({
    probeProtocol: async () => {
      const probe = await probeBridge();
      if (!probe.ok) {
        if (state.videoEnabled) await applyVideoEnabled(false, null);
        return null;
      }
      state.videoProtocol = probe.health.protocol;
      const enabled = videoEnabledFromHealth(probe.health);
      if (enabled !== state.videoEnabled) await applyVideoEnabled(enabled, probe.health.protocol);
      // B 站 / YouTube 等流媒体站点与公众号都按无视频保存，绝不让分片嗅探阻塞整篇
      return enabled && !skipsArticleVideos(tab.url || state.pageUrl || '') ? probe.health.protocol : 2;
    },
    extract,
    appendUnplacedVideos: scope === 'page',
    onVideoDownloadStart: () => {
      // 顶部已有视频任务卡，拿掉文章的「正在提取」进度卡，避免两个进度条并存
      setOp(null);
      renderBanners();
    },
    sendArticle: (article, page) =>
      sendExtractedArticle(article, page, tab, label, { deferSuccess: true }),
    discover: async (pageUrl, slots) =>
      withChosenVariants(await discoverArticleVideos(tabId, pageUrl, silentDiag, slots)),
    prefetchVideos: prefetchPopupVideos,
    commitVideos: (jobIds, articleId) => commitPopupVideos(jobIds, articleId),
    awaitVideosWritten: (jobIds) =>
      awaitCommittedVideos(jobIds, {
        loadJobs: loadVideoJobStates,
        waitForChange: waitForVideoJobsChange,
      }),
    discardVideos: discardPopupVideos,
    logger: silentDiag,
  });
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
      tab.id,
      siteSavedLabel(),
      async (videoPlaceholders) => {
        const page = await extractArticleFromTab(
          tab.id as number,
          {
            expandThread: state.xExpand,
            pageUrl: tab.url,
            prefs: { ...state.sitePrefs },
            videoPlaceholders,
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
      'page',
    );
    if (result.kind === 'extract_failed') {
      state.xProgress = null;
      renderSitePanel();
      failWith(result.error, '没能提取这篇文章');
      return;
    }
    if (result.kind === 'video_failed') {
      state.xProgress = null;
      renderSitePanel();
      setOp({ type: 'failed', title: '视频没有下载完，文章未保存', detail: result.message, suggestImages: false });
      return;
    }
    if (result.kind === 'not_saved') {
      state.xProgress = null;
      renderSitePanel();
      return;
    }
    const fullySaved = articleFullySaved(result.videos);
    const detail = articleResultDetail(result);
    const duplicate = result.videos?.articleExists === true;
    if (fullySaved && !duplicate) {
      setOp({ type: 'success', title: siteSavedLabel(), detail: `${detail}，已写入 Fullfold。` }, 6500);
    } else if (duplicate) {
      setOp({ type: 'info', title: siteSavedLabel(), detail: '文章已存在，未重复写入。' });
    } else {
      setOp({ type: 'info', title: siteSavedLabel(), detail: `${detail}。` });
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
    setOp({
      type: 'saving',
      title: '正在提取选中部分…',
      detail: '只保存你在页面上选中的内容。',
      progress: null,
    });
    const result = await saveArticleFlow(
      tab,
      tab.id,
      '已保存选中部分',
      (videoPlaceholders) => extractSelectionFromTab(tab.id as number, { videoPlaceholders }),
      'selection',
    );
    if (result.kind === 'extract_failed') {
      if (result.noSelection) selectionLost = true;
      else failWith(result.error, '没能提取选中部分');
      return;
    }
    if (result.kind === 'video_failed') {
      setOp({ type: 'failed', title: '视频没有下载完，选中部分未保存', detail: result.message, suggestImages: false });
      return;
    }
    if (result.kind === 'not_saved') return;
    const detail = articleResultDetail(result);
    const duplicate = result.videos?.articleExists === true;
    if (articleFullySaved(result.videos) && !duplicate) {
      setOp({ type: 'success', title: '已保存选中部分', detail: `${detail}，已写入 Fullfold。` }, 6500);
    } else if (duplicate) {
      setOp({ type: 'info', title: '已保存选中部分', detail: '文章已存在，未重复写入。' });
    } else {
      setOp({ type: 'info', title: '已保存选中部分', detail: `${detail}。` });
    }
  } catch (error) {
    failWith(error);
  } finally {
    if (selectionLost) {
      state.mode = 'page';
      resetFullPageState();
    }
    setBusy(false);
  }

  if (!selectionLost) return;
  renderGrid();
  renderSitePanel();
  renderBanners();
  if (state.videoEnabled) void discoverVideos();
  if (state.tabView === 'images' && !state.scanned && !state.scanning) void scanImages({ scroll: false });
  setOp({
    type: 'warn',
    title: '页面上已没有选中内容',
    detail: '已切换为整页模式，确认后可保存整页文章。',
  });
}

/** 切回整页时作废旧选区态与失败重试，避免「立即重试」误跑选区保存 */
function resetFullPageState(): void {
  state.images = [];
  state.selected.clear();
  state.scanned = false;
  state.scanError = false;
  state.retry = null;
  state.selectionChars = 0;
  state.videos = [];
  state.videosDiscovered = false;
  state.videoUnsupported = false;
  state.videoChoices = new Map();
  state.selectedVideos.clear();
  state.articleTargetHeight = null;
  if (state.op?.type === 'failed') state.op = null;
}

/** 选区模式 → 整页模式（本次弹窗会话内单向切换）；图片列表作废，回到图片页时按整页重扫 */
function switchToFullPage(): void {
  if (state.mode === 'page') return;
  state.mode = 'page';
  resetFullPageState();
  renderGrid();
  // 回到整页模式后 X 面板重新可见
  renderSitePanel();
  renderBanners();
  if (state.videoEnabled) void discoverVideos();
  if (state.tabView === 'images' && !state.scanned && !state.scanning) void scanImages({ scroll: false });
}

async function detectCaptureMode(): Promise<void> {
  const tabId = state.tab?.id;
  if (!tabId || !capturable()) return;
  const info = await detectSelectionInTab(tabId);
  if (!info.hasSelection) return;
  state.mode = 'selection';
  state.selectionChars = info.chars;
  updateControls();
  // X 识别可能先完成并显示面板，这里必须同步收起，否则选区模式下会残留
  renderSitePanel();
}

function handleToggleAll(): void {
  const { videos, images } = shownMedia();
  const hasAny = videos.length > 0 || images.length > 0;
  const allSelected =
    hasAny &&
    images.every((img) => state.selected.has(img.url)) &&
    videos.every((video) => state.selectedVideos.has(video.url));
  if (allSelected) {
    for (const img of images) state.selected.delete(img.url);
    for (const video of videos) state.selectedVideos.delete(video.url);
  } else {
    for (const img of images) state.selected.add(img.url);
    for (const video of videos) state.selectedVideos.add(video.url);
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
  els.articleResSelect.addEventListener('change', () => {
    const height = Number(els.articleResSelect.value);
    setArticleTarget(Number.isFinite(height) && height > 0 ? height : null);
    renderVideoUi();
  });
  els.saveSelectionBtn.addEventListener('click', () => void handleSaveSelection());
  els.fullPageBtn.addEventListener('click', () => {
    if (state.busy) return;
    switchToFullPage();
  });
  chrome.storage.onChanged?.addListener((changes, area) => {
    if (area === 'session' && changes[VIDEO_JOBS_KEY]) {
      const next = parseJobStates(changes[VIDEO_JOBS_KEY].newValue);
      announceVideoTransitions(next);
      state.videoJobs = next;
      renderBanners();
    }
    if (area === 'local' && changes[VIDEO_CAPTURE_KEY]) {
      const enabled = changes[VIDEO_CAPTURE_KEY].newValue === true;
      if (!enabled && state.videoEnabled) {
        void applyVideoEnabled(false, state.videoProtocol);
      } else if (enabled && !state.videoEnabled) {
        void applyVideoEnabled(true, state.videoProtocol).then(() => {
          if (!state.videosDiscovered) void discoverVideos();
        });
      }
    }
  });
}

async function init(): Promise<void> {
  bindEvents();
  state.tab = await getActiveTab();
  state.pageUrl = state.tab?.url ?? '';
  state.pageTitle = state.tab?.title ?? '';
  state.token = await loadToken();
  state.videoEnabled = await loadVideoCaptureFlag();
  await refreshVideoJobs();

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
  // 先判选区再识别站点：有选区时站点自动切图页绝不抢走「保存选中部分」。
  await detectCaptureMode();
  await Promise.all([detectSitePage(), refreshBridgeState()]);
  if (state.videoEnabled && !state.videosDiscovered && state.mode === 'page') {
    await discoverVideos();
  }
  // Unsplash 照片/图集：无选区时自动切到「页面图片」，由 switchTab 触发一次不滚动扫描。
  if (state.mode === 'page' && state.site?.preferredTab === 'images') {
    await switchTab('images');
  }
}

void init();
