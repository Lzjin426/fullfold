import { imageSiteSaveMode } from '../lib/imageSite';
import { currentLang, t, tf } from '../lib/i18n';
import { installAiChatPanel } from './aiChatPanel';
import './popup.css';

import {
  disconnectToken,
  fetchStatus,
  manifestDisplayVersion,
  manifestVersion,
  pairBridge,
  pollPairing,
  probeBridge,
  requestPairing,
} from '../lib/bridge';
import { pluginVersionStatus, type PluginVersionStatus } from '../lib/version';
import type { BridgeFolder, BridgeHealth } from '../lib/types';
import { sourceFromPage, type CaptureOptions } from '../lib/payload';
import type { CollectedPageImage } from '../lib/collect';
import { collectPagePreview, formatDurationLabel, type PagePreviewInfo } from '../lib/pagePreview';
import {
  invertGallerySelection,
  quickPickImages,
  selectedGalleryImages,
  selectAllGalleryVisible,
  toggleGallerySelection,
} from '../lib/gallery';
import { describeImageFailureReason, partialSaveDetail } from '../lib/partialSave';
import { collectImagesFromTab, isCapturablePage, probeSiteInTab } from '../lib/tabExtract';
import {
  clearToken,
  loadAnyToken,
  loadOfflineFailures,
  loadOfflineQueueState,
  loadToken,
  saveToken,
  VIDEO_AUTO_SESSION_KEY,
} from '../lib/session';
import { collectPageVideo, platformFromUrl } from '../lib/video';
import type { PageVideoInfo } from '../lib/video';
import type { VideoPlatform } from '../lib/types';
import { VIDEO_SESSION_PLATFORMS } from '../lib/types';
import type { SaveFinish, SaveProgress, SaveTask } from '../lib/saveTasks';
import { describeFailure } from '../lib/errors';
import {
  badCodeMessage,
  editionLabel,
  editionOf,
  extensionEdition,
  pairedMessage,
} from '../lib/edition';
import type { BridgeEdition } from '../lib/edition';
import { shouldShowSiteToggle } from '../lib/selection';
import type { SiteProbeResult } from '../lib/sites/types';
import { X_THREAD_PREF_KEY, type XPageKind } from '../lib/x';
import {
  DRAG_SAVE_ENABLED_KEY,
  INLINE_SAVE_ENABLED_KEY,
  INLINE_SETTING_KEYS,
  INLINE_SITE_ENABLED_KEYS,
  dragSaveEnabledFrom,
  inlineSettingsFrom,
  type InlineSettings,
} from '../lib/contentSettings';
import type { InlineSite } from '../lib/inlineClip';
import {
  MSG_FULLFOLD_CAPTURE,
  MSG_OPEN_GALLERY,
  type ActionResult,
} from '../lib/contentMessages';

type ConnState = 'checking' | 'ready' | 'not_running' | 'unpaired' | 'no_library' | 'unsupported' | 'error';
type CardKind = 'ok' | 'warn' | 'err' | 'info';
type PairPhase = 'idle' | 'requesting' | 'waiting' | 'rejected' | 'expired' | 'error';

/** 弹窗部分失败结果卡展示所需的数据，全部来自后台真实保存结果。 */
interface PartialCardInfo {
  savedCount: number;
  unsavedCount: number;
  retryImages: CollectedPageImage[];
  failures: Array<{ url: string; reason: string }>;
  reason: string;
}

interface QuickPickState {
  expanded: boolean;
  loading: boolean;
  scanned: boolean;
  error: string;
  rawImages: CollectedPageImage[];
  validImages: CollectedPageImage[];
  selected: Set<string>;
  pageUrl: string;
  pageTitle: string;
  excerpt: string;
}

type OpState =
  | { type: 'saving'; title: string; detail: string; progress: number | null }
  | { type: 'warn'; title: string; detail: string; retryable?: boolean }
  | { type: 'info'; title: string; detail: string }
  | { type: 'failed'; title: string; detail: string; suggestImages: boolean }
  | {
      type: 'partial';
      title: string;
      detail: string;
      retryable: boolean;
      retryLabel?: string;
      partial?: PartialCardInfo;
    }
  | { type: 'success'; title: string; detail: string };

interface State {
  tab: chrome.tabs.Tab | null;
  token: string | null;
  /** 当前 token 所在的 edition 槽位；离线时据此仍可清空本浏览器本地 token。 */
  tokenEdition: BridgeEdition | null;
  port: number | null;
  pageUrl: string;
  pageTitle: string;
  checking: boolean;
  folders: BridgeFolder[];
  tags: string[];
  busy: boolean;
  conn: ConnState;
  connNote: string;
  /** 当前探测到的桌面端版本（正式版 / 开发版 / 老桌面端未知）。 */
  edition: BridgeEdition;
  library: string | null;
  inbox: number;
  /** 桌面端声明的最低兼容插件版本；老桌面端 / 未连上时为 null。 */
  minCompatibleExtension: string | null;
  /** 桌面端随附的最新插件版本；老桌面端 / 未连上时为 null。 */
  desktopExtensionVersion: string | null;
  /**
   * 桌面端是否支持自动连接：true 支持，false 已确认缺少能力（端点 404 或显式不支持），
   * null 尚未得知（老桌面端没有能力位时只有在实际请求 404 后才判为 false）。
   */
  desktopAutoPair: boolean | null;
  /** 当前展开的更新步骤（插件或桌面端），只展开一个。 */
  openUpdateGuide: 'plugin' | 'desktop' | null;
  offlineCount: number;
  offlineFailures: number;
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
  /** 视频页探测结果；null 表示还没探测或无法读取。 */
  videoInfo: PageVideoInfo | null;
  /** 视频平台（按页面域名判定）。 */
  videoPlatform: VideoPlatform | null;
  /** 后台正在跑的任务 ID；用于取消与结果过滤。 */
  runningTaskId: string | null;
  /** 最近一次任务（重试 / 重复文章更新与强制刷新用）。 */
  lastTask: SaveTask | null;
  /** 结果卡的附加动作（打开条目 / 更新标签 / 强制刷新）。 */
  opActions: CardAction[] | null;
  /** 方案 A 自动匹配状态。 */
  pairPhase: PairPhase;
  pairRequestId: string | null;
  pairMessage: string;
  pairPollTimer: ReturnType<typeof setInterval> | null;
  showPairCode: boolean;
  /** 网页内拖拽存原图 / Alt+右键秒存开关。 */
  dragSaveEnabled: boolean;
  /** 页内一键按钮总开关 + 三站分站开关（默认全开）。 */
  inlineSettings: InlineSettings;
  /** 右上角齿轮是否切入设置子视图（整页隐藏主面板，返回时恢复）。 */
  drawerOpen: boolean;
  /** 进入设置子视图前主面板滚动位置，返回时还原。 */
  mainScrollTop: number;
  /** 断开连接二次确认层是否可见。 */
  disconnectConfirmOpen: boolean;
  /** 轻量读取到的当前页真实预览信息（可能尚未就绪或为空）。 */
  preview: PagePreviewInfo | null;
  /** 弹窗内联快选状态；首次展开时才扫描当前页。 */
  pick: QuickPickState;
}

const state: State = {
  tab: null,
  token: null,
  tokenEdition: null,
  port: null,
  pageUrl: '',
  pageTitle: '',
  checking: false,
  folders: [],
  tags: [],
  busy: false,
  conn: 'checking',
  connNote: '',
  edition: 'unknown',
  library: null,
  inbox: 0,
  minCompatibleExtension: null,
  desktopExtensionVersion: null,
  desktopAutoPair: null,
  openUpdateGuide: null,
  offlineCount: 0,
  offlineFailures: 0,
  op: null,
  retry: null,
  site: null,
  sitePrefs: {},
  xKind: null,
  xExpand: true,
  videoInfo: null,
  videoPlatform: null,
  runningTaskId: null,
  lastTask: null,
  opActions: null,
  pairPhase: 'idle',
  pairRequestId: null,
  pairMessage: '',
  pairPollTimer: null,
  showPairCode: false,
  dragSaveEnabled: true,
  inlineSettings: inlineSettingsFrom({}),
  drawerOpen: false,
  mainScrollTop: 0,
  disconnectConfirmOpen: false,
  preview: null,
  pick: {
    expanded: false,
    loading: false,
    scanned: false,
    error: '',
    rawImages: [],
    validImages: [],
    selected: new Set(),
    pageUrl: '',
    pageTitle: '',
    excerpt: '',
  },
};

const PAIR_POLL_MS = 500;
const PAIR_TIMEOUT_MS = 65_000;
const DEFAULT_QUICK_TAGS = [t('设计'), t('灵感'), t('技术'), t('稍后读')];

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing element #${id}`);
  return node as T;
}

const els = {
  recheckBtn: el<HTMLButtonElement>('recheck-btn'),
  badge: el<HTMLSpanElement>('bridge-badge'),
  badgeText: el<HTMLSpanElement>('bridge-badge-text'),
  settingsToggle: el<HTMLButtonElement>('settings-toggle'),
  bannerSlot: el<HTMLDivElement>('banner-slot'),
  pairPanel: el<HTMLElement>('pair-panel'),
  pairTitle: el<HTMLDivElement>('pair-title'),
  pairDesc: el<HTMLDivElement>('pair-desc'),
  pairStatus: el<HTMLDivElement>('pair-status'),
  pairLink: el<HTMLButtonElement>('pair-link'),
  pairCodeWrap: el<HTMLDivElement>('pair-code-wrap'),
  pairCode: el<HTMLInputElement>('pair-code'),
  pairBtn: el<HTMLButtonElement>('pair-btn'),
  extBody: el<HTMLDivElement>('ext-body'),
  mainContent: el<HTMLDivElement>('main-content'),
  articlePane: el<HTMLElement>('article-pane'),
  commandList: el<HTMLDivElement>('command-list'),
  settingsDrawer: el<HTMLElement>('settings-drawer'),
  settingsScroll: el<HTMLDivElement>('settings-scroll'),
  settingsBackBtn: el<HTMLButtonElement>('settings-back-btn'),
  sitePanel: el<HTMLElement>('site-panel'),
  siteProgress: el<HTMLDivElement>('site-progress'),
  siteProgressFill: el<HTMLDivElement>('site-progress-fill'),
  siteToggleRow: el<HTMLDivElement>('site-toggle-row'),
  siteToggle: el<HTMLButtonElement>('site-toggle'),
  siteToggleLabel: el<HTMLSpanElement>('site-toggle-label'),
  videoSessionSetting: el<HTMLLabelElement>('video-session-setting'),
  videoSessionEnabled: el<HTMLInputElement>('video-session-enabled'),
  folderSelect: el<HTMLSelectElement>('folder-select'),
  tagsInput: el<HTMLInputElement>('tags-input'),
  tagChips: el<HTMLDivElement>('tag-chips'),
  unpairBtn: el<HTMLButtonElement>('unpair-btn'),
  disconnectConfirm: el<HTMLDivElement>('disconnect-confirm'),
  disconnectCancel: el<HTMLButtonElement>('disconnect-cancel'),
  disconnectConfirmBtn: el<HTMLButtonElement>('disconnect-confirm-btn'),
  saveArticleBtn: el<HTMLButtonElement>('save-article-btn'),
  saveArticleLabel: el<HTMLSpanElement>('save-article-label'),
  shotRegion: el<HTMLButtonElement>('shot-region'),
  openGallery: el<HTMLButtonElement>('open-gallery'),
  pickPanel: el<HTMLDivElement>('quick-pick-panel'),
  pickCount: el<HTMLSpanElement>('pick-count'),
  pickAll: el<HTMLButtonElement>('pick-all'),
  pickInvert: el<HTMLButtonElement>('pick-invert'),
  pickClear: el<HTMLButtonElement>('pick-clear'),
  pickCollapse: el<HTMLButtonElement>('pick-collapse'),
  pickGrid: el<HTMLDivElement>('pick-grid'),
  pickEmpty: el<HTMLDivElement>('pick-empty'),
  pickViewAll: el<HTMLButtonElement>('pick-view-all'),
  dragSaveRow: el<HTMLDivElement>('drag-save-row'),
  dragSaveToggle: el<HTMLButtonElement>('drag-save-toggle'),
  inlineSaveToggle: el<HTMLButtonElement>('inline-save-toggle'),
  inlineSaveXToggle: el<HTMLButtonElement>('inline-save-x-toggle'),
  inlineSaveUnsplashToggle: el<HTMLButtonElement>('inline-save-unsplash-toggle'),
  inlineSaveXhsToggle: el<HTMLButtonElement>('inline-save-xiaohongshu-toggle'),
  inlineSaveGithubToggle: el<HTMLButtonElement>('inline-save-github-toggle'),
  inlineSavePinterestToggle: el<HTMLButtonElement>('inline-save-pinterest-toggle'),
  inlineSaveBilibiliToggle: el<HTMLButtonElement>('inline-save-bilibili-toggle'),
  inlineSaveWechatToggle: el<HTMLButtonElement>('inline-save-wechat-toggle'),
  inlineSaveZhihuToggle: el<HTMLButtonElement>('inline-save-zhihu-toggle'),
  inlineSaveJikeToggle: el<HTMLButtonElement>('inline-save-jike-toggle'),
  inlineSaveTelegramToggle: el<HTMLButtonElement>('inline-save-telegram-toggle'),
  inlineSaveSubstackToggle: el<HTMLButtonElement>('inline-save-substack-toggle'),
  destName: el<HTMLSpanElement>('dest-name'),
  closePopupBtn: el<HTMLButtonElement>('close-popup-btn'),
  articleView: el<HTMLDivElement>('article-view'),
  pageCoverImg: el<HTMLImageElement>('page-cover-img'),
  fieldsGroup: el<HTMLDivElement>('fields-group'),
  pageTitle: el<HTMLElement>('page-title'),
  pageMeta: el<HTMLElement>('page-meta'),
  offlineRow: el<HTMLDivElement>('offline-row'),
  offlineLabel: el<HTMLSpanElement>('offline-label'),
  flushOfflineBtn: el<HTMLButtonElement>('flush-offline-btn'),
  bottomBar: el<HTMLDivElement>('bottom-bar'),
};

/** 把静态 HTML 上的 data-i18n* 文案切到当前语言（英文模式同样保持单行不换行错位）。 */
function applyStaticI18n(): void {
  document.documentElement.lang = currentLang() === 'en' ? 'en' : 'zh-CN';
  for (const node of Array.from(document.querySelectorAll<HTMLElement>('[data-i18n]'))) {
    const key = node.dataset.i18n;
    if (key) node.textContent = t(key);
  }
  for (const node of Array.from(document.querySelectorAll<HTMLElement>('[data-i18n-placeholder]'))) {
    const key = node.dataset.i18nPlaceholder;
    if (key) node.setAttribute('placeholder', t(key));
  }
  for (const node of Array.from(document.querySelectorAll<HTMLElement>('[data-i18n-title]'))) {
    const key = node.dataset.i18nTitle;
    if (key) node.setAttribute('title', t(key));
  }
  for (const node of Array.from(document.querySelectorAll<HTMLElement>('[data-i18n-aria-label]'))) {
    const key = node.dataset.i18nAriaLabel;
    if (key) node.setAttribute('aria-label', t(key));
  }
}

let opTimer: ReturnType<typeof setTimeout> | undefined;

function capturable(): boolean {
  return Boolean(state.tab?.id && isCapturablePage(state.tab?.url));
}

/** 当前状态下可否使用弹窗内联快选（配对中/出错/未选库/不支持页均不可）。 */
function canPick(): boolean {
  return (
    capturable() &&
    state.conn !== 'unpaired' &&
    state.conn !== 'error' &&
    state.conn !== 'no_library' &&
    state.conn !== 'unsupported'
  );
}

function pickSaving(): boolean {
  return state.op?.type === 'saving';
}

function pickLocked(): boolean {
  return state.busy || pickSaving() || !state.pick.expanded;
}

function isHttpImageUrl(value: string | null | undefined): value is string {
  return typeof value === 'string' && /^https?:\/\//i.test(value.trim());
}

function closePopup(): void {
  try {
    window.close();
  } catch {
    // 测试/受限环境忽略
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
  state.opActions = null;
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
    close.setAttribute('aria-label', t('关闭提示'));
    close.textContent = '×';
    close.addEventListener('click', () => {
      state.retry = null;
      setOp(null);
    });
    card.append(close);
  }

  return card;
}

function connectionCard(): HTMLElement | null {
  switch (state.conn) {
    case 'no_library':
      return alertCard(
        'warn',
        t('桌面端还没有选择储存库'),
        t('请先在 Fullfold 窗口里新建或打开一个储存库，再点击右上角状态点重新检测。'),
        [{ label: t('重新检测'), onClick: () => void recheck() }],
      );
    case 'unsupported':
      return alertCard(
        'warn',
        t('当前页面不支持剪藏'),
        t('浏览器内置页、扩展商店、PDF 或空白页受系统限制无法读取，请切换到普通网页再试。'),
      );
    case 'not_running':
      return alertCard(
        'info',
        t('Fullfold 桌面端未运行'),
        t('仍可照常剪藏，内容会先安全暂存在离线队列，打开桌面端后自动补存。'),
        [{ label: t('重新检测'), onClick: () => void recheck() }],
      );
    case 'error':
      // 连接出错时只在这里给出一处提示；主按钮切换成「重新检测」作为恢复动作。
      return alertCard('err', t('连接 Fullfold 出错'), state.connNote || t('请重新检测，或确认桌面端正在运行。'));
    default:
      return null;
  }
}

function fileNameFromUrl(rawUrl: string): string {
  try {
    const url = new URL(rawUrl);
    const segment = url.pathname.split('/').filter(Boolean).pop() ?? '';
    if (!segment) return '';
    try {
      return decodeURIComponent(segment);
    } catch {
      return segment;
    }
  } catch {
    return '';
  }
}

function partialResultCard(op: Extract<OpState, { type: 'partial' }>): HTMLElement {
  const partial = op.partial;
  const saved = partial?.savedCount ?? 0;
  const unsaved = partial?.unsavedCount ?? 0;
  const library = state.library?.trim() || 'Fullfold';
  const retryImages = op.retryable && partial ? partial.retryImages : [];
  const hasRealCounts = Boolean(partial) && saved > 0 && unsaved > 0;

  const card = document.createElement('div');
  card.className = 'alert-card partial-result warn';
  card.setAttribute('role', 'group');
  const body = document.createElement('div');
  body.className = 'partial-body';

  const title = document.createElement('div');
  title.className = 'partial-title';
  const desc = document.createElement('div');
  desc.className = 'partial-desc';

  if (hasRealCounts) {
    title.textContent = tf('还有 {0} 张没保存', unsaved);
    if (op.retryable && retryImages.length > 0) {
      desc.textContent =
        unsaved === 1
          ? tf('{0} 张已存入「{1}」。请保留网页，重试剩下这张。', saved, library)
          : tf('{0} 张已存入「{1}」。请保留网页，重试剩下的 {2} 张。', saved, library, unsaved);
    } else {
      desc.textContent =
        op.detail ||
        partialSaveDetail(saved, unsaved, partial?.reason ?? '', false);
    }
  } else {
    // 缺失计数/部分结果信息时回退后台给出的安全文案，不编造数量或库名。
    title.textContent = op.title;
    desc.textContent = op.detail;
  }
  body.append(title, desc);

  if (op.retryable && retryImages.length > 0) {
    const failureByUrl = new Map<string, string>();
    for (const failure of partial?.failures ?? []) {
      if (failure.url && !failureByUrl.has(failure.url)) failureByUrl.set(failure.url, failure.reason);
    }
    const list = document.createElement('div');
    list.className = 'partial-items';
    for (const image of retryImages) {
      const item = document.createElement('div');
      item.className = 'partial-item';
      const thumb = document.createElement('span');
      thumb.className = 'partial-thumb';
      thumb.setAttribute('aria-hidden', 'true');
      const img = document.createElement('img');
      img.alt = '';
      img.loading = 'lazy';
      img.decoding = 'async';
      img.draggable = false;
      img.src = image.previewUrl || image.url;
      img.addEventListener('error', () => thumb.classList.add('failed'));
      thumb.append(img);
      const text = document.createElement('span');
      text.className = 'partial-item-text';
      const name =
        image.alt?.trim() || image.caption?.trim() || fileNameFromUrl(image.url) || t('页面图片');
      const reason = describeImageFailureReason(failureByUrl.get(image.url) || partial?.reason || '');
      text.textContent = `${name} · ${reason}`;
      text.title = text.textContent;
      item.append(thumb, text);
      list.append(item);
    }
    body.append(list);
  }

  const actions = document.createElement('div');
  actions.className = 'partial-actions';
  const later = document.createElement('button');
  later.type = 'button';
  later.className = 'mini-btn partial-later';
  later.textContent = t('稍后');
  later.addEventListener('click', () => {
    state.retry = null;
    setOp(null);
    updateControls();
  });
  actions.append(later);
  if (op.retryable && state.retry) {
    const retryBtn = document.createElement('button');
    retryBtn.type = 'button';
    retryBtn.className = 'pill partial-retry';
    retryBtn.textContent = op.retryLabel ?? t('重试');
    retryBtn.addEventListener('click', () => {
      const retry = state.retry;
      state.retry = null;
      setOp(null);
      if (retry) void retry();
    });
    actions.append(retryBtn);
  }
  body.append(actions);
  card.append(body);
  return card;
}

function opCard(op: OpState): HTMLElement {
  if (op.type === 'partial') {
    return partialResultCard(op);
  }
  if (op.type === 'saving') {
    const actions: CardAction[] = [];
    if (state.runningTaskId) {
      actions.push({
        label: t('取消保存'),
        onClick: () => {
          const taskId = state.runningTaskId;
          if (!taskId) return;
          void chrome.runtime.sendMessage({ type: 'cancel-save-task', taskId }).catch(() => undefined);
          setOp({ type: 'info', title: t('正在取消…'), detail: t('已经停下这次保存，不会写入内容。') }, 4000);
        },
      });
    }
    return alertCard('info', op.title, op.detail, actions, false, op.progress === null ? 0.12 : op.progress);
  }
  if (op.type === 'failed') {
    const actions: CardAction[] = [];
    if (state.retry) {
      actions.push({
        label: t('立即重试'),
        onClick: () => {
          const retry = state.retry;
          setOp(null);
          if (retry) void retry();
        },
      });
    }
    if (op.suggestImages && capturable()) {
      actions.push({
        label: t('改存精选图片'),
        onClick: () => {
          setOp(null);
          void handleOpenGallery();
        },
      });
    }
    return alertCard('err', op.title, op.detail, actions, true);
  }
  if (op.type === 'info') {
    return alertCard('info', op.title, op.detail, state.opActions ?? [], true);
  }
  if (op.type === 'warn') {
    const actions: CardAction[] = [];
    if (state.offlineCount > 0) {
      actions.push({ label: tf('立即同步（{0}）', state.offlineCount), onClick: () => void handleFlushOffline() });
    }
    if (op.retryable && state.retry) {
      actions.push({
        label: t('重试'),
        onClick: () => {
          const retry = state.retry;
          setOp(null);
          if (retry) void retry();
        },
      });
    }
    return alertCard('warn', op.title, op.detail, actions);
  }
  return alertCard('ok', op.title, op.detail, state.opActions ?? [], true);
}

function renderBanners(): void {
  if (
    state.openUpdateGuide === 'plugin' &&
    pluginStatus() !== 'incompatible' &&
    pluginStatus() !== 'update_available'
  ) {
    state.openUpdateGuide = null;
  }
  if (state.openUpdateGuide === 'desktop' && state.desktopAutoPair !== false) {
    state.openUpdateGuide = null;
  }
  const cards: HTMLElement[] = [];
  if (state.op) {
    cards.push(opCard(state.op));
  } else {
    const conn = connectionCard();
    if (conn) cards.push(conn);
  }
  // 版本提醒与连接状态、保存结果相互独立：操作结果出现时也不吞掉升级提示。
  const plugin = pluginUpdateCard();
  if (plugin) cards.push(plugin);
  const desktop = desktopUpdateCard();
  if (desktop) cards.push(desktop);
  els.bannerSlot.replaceChildren(...cards);
}

/** 版本提醒卡片的步骤区：直接列出可执行步骤，不跳审稿页或真实下载。 */
function versionGuideBlock(lines: string[]): HTMLElement {
  const guide = document.createElement('div');
  guide.className = 'version-guide';
  for (const line of lines) {
    const row = document.createElement('div');
    row.className = 'version-guide-line';
    row.textContent = line;
    guide.append(row);
  }
  return guide;
}

function versionNoticeCard(options: {
  kind: CardKind;
  title: string;
  desc: string;
  lines: string[];
  guideOpen: boolean;
  toggleLabel: string;
  onToggle: () => void;
}): HTMLElement {
  const card = document.createElement('div');
  card.className = `alert-card ${options.kind}`;

  const icon = document.createElement('span');
  icon.className = 'alert-icon';
  icon.setAttribute('aria-hidden', 'true');
  card.append(icon);

  const body = document.createElement('div');
  body.className = 'alert-body';

  const titleNode = document.createElement('div');
  titleNode.className = 'alert-title';
  titleNode.textContent = options.title;
  body.append(titleNode);

  const descNode = document.createElement('div');
  descNode.className = 'alert-desc';
  descNode.textContent = options.desc;
  body.append(descNode);

  if (options.guideOpen) body.append(versionGuideBlock(options.lines));

  const actions = document.createElement('div');
  actions.className = 'alert-actions';
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'mini-btn';
  toggle.textContent = options.toggleLabel;
  toggle.setAttribute('aria-expanded', String(options.guideOpen));
  toggle.addEventListener('click', options.onToggle);
  actions.append(toggle);

  const recheckBtn = document.createElement('button');
  recheckBtn.type = 'button';
  recheckBtn.className = 'mini-btn';
  recheckBtn.textContent = t('重新检测');
  recheckBtn.addEventListener('click', () => void recheck());
  actions.append(recheckBtn);
  body.append(actions);
  card.append(body);
  return card;
}

/**
 * 插件版本提醒：不兼容时明确更新插件并暂无法剪藏；兼容但落后随附版本时只轻提示。
 * 提醒完全由当前清单版本与桌面端 health 声明推导，不提供关闭按钮；只有收到对应
 * 新版本信息后才消失。重新检测只刷新真实状态，不伪造成功。
 */
function pluginUpdateCard(): HTMLElement | null {
  const status = pluginStatus();
  if (status !== 'incompatible' && status !== 'update_available') return null;
  const current = manifestVersion();
  if (!current) return null;
  const display = manifestDisplayVersion() ?? current;
  const latest = state.desktopExtensionVersion ?? '';
  const minimum = state.minCompatibleExtension ?? '';
  const guideOpen = state.openUpdateGuide === 'plugin';
  const toggle = (): void => {
    state.openUpdateGuide = guideOpen ? null : 'plugin';
    renderBanners();
  };
  if (status === 'incompatible') {
    return versionNoticeCard({
      kind: 'warn',
      title: tf('插件版本过旧，需更新至 v{0} 或以上', minimum),
      desc: tf('当前 v{0}。更新前暂时无法剪藏网页、图片和视频；原配对仍有效，无需断开连接。', display),
      lines: [
        tf('当前 v{0} / 最低兼容 v{1}', display, minimum),
        t('如果通过商店安装，请在浏览器扩展管理页检查更新。'),
        t('如果手动安装，请下载并解压新版离线包，替换原目录后重新加载。'),
        t('原来的配对仍然有效，无需断开连接；只有收到新的版本信息后，更新提醒才会消失。'),
        tf('当前仍为 v{0}，更新未生效时请重新加载插件后再打开弹窗。', display),
      ],
      guideOpen,
      toggleLabel: guideOpen ? t('收起更新步骤') : t('更新浏览器插件'),
      onToggle: toggle,
    });
  }
  return versionNoticeCard({
    kind: 'info',
    title: tf('插件可更新至 v{0}', latest),
    desc: tf('当前 v{0}，仍可正常剪藏。', display),
    lines: [
      tf('当前 v{0} / 随附版本 v{1}', display, latest),
      t('如果通过商店安装，请在浏览器扩展管理页检查更新。'),
      t('如果手动安装，请下载并解压新版离线包，替换原目录后重新加载。'),
      t('只有收到新的版本信息后，更新提醒才会消失。'),
      t('原来的配对仍然有效，无需断开连接。'),
    ],
    guideOpen,
    toggleLabel: guideOpen ? t('收起更新步骤') : t('查看更新'),
    onToggle: toggle,
  });
}

/**
 * 桌面端过旧提醒：只在明确得知桌面端缺少自动连接能力时出现，且必须已收到
 * 新桌面端暴露能力位（auto_pair=true）才消失；仍可通过配对码连接和剪藏。
 */
function desktopUpdateCard(): HTMLElement | null {
  if (state.desktopAutoPair !== false) return null;
  if (state.conn !== 'ready' && state.conn !== 'no_library') return null;
  const guideOpen = state.openUpdateGuide === 'desktop';
  return versionNoticeCard({
    kind: 'info',
    title: t('桌面端可更新'),
    desc: t('已通过配对码连接；更新 Fullfold 桌面端后可使用自动连接，当前连接与剪藏仍可继续。'),
    lines: [
      t('在 Fullfold 中打开「设置 → 关于与更新」，点「检查更新」。'),
      t('按提示完成更新并重启桌面端，再回到插件点「重新检测」。'),
      t('不方便更新时，可以继续使用 6 位配对码连接；原配对仍然有效。'),
    ],
    guideOpen,
    toggleLabel: guideOpen ? t('收起更新步骤') : t('查看更新'),
    onToggle: () => {
      state.openUpdateGuide = guideOpen ? null : 'desktop';
      renderBanners();
    },
  });
}

/* ------------------------------------------------------------------ */
/* 顶栏 / 主体 / 底栏                                                   */
/* ------------------------------------------------------------------ */

function setConnBadge(): void {
  const map: Record<ConnState, { text: string; cls: string }> = {
    checking: { text: t('检测中'), cls: 'checking' },
    ready: { text: t('已连接'), cls: 'ok' },
    not_running: { text: t('桌面端未运行'), cls: 'wait' },
    unpaired: { text: t('未配对'), cls: 'wait' },
    no_library: { text: t('未选库'), cls: 'wait' },
    unsupported: { text: t('不可剪藏'), cls: '' },
    // 连接出错由顶部提示统一说明，库名旁不再重复错误文案。
    error: { text: '', cls: 'err' },
  };
  const item = map[state.conn];
  els.badgeText.textContent = item.text;
  els.badge.className = `conn-dot ${item.cls}`.trim();
  els.recheckBtn.dataset.conn = state.conn;
  const libraryName = state.library?.trim() || 'Fullfold';
  els.destName.textContent = libraryName;
  els.destName.title = libraryName;

  const label = editionLabel(state.edition);
  const plugin = manifestDisplayVersion();
  let title: string;
  if (state.conn === 'ready') {
    title = tf('已连接 {0}', label);
    if (state.library) title += tf(' · 图库「{0}」· 收件箱 {1}', state.library, state.inbox);
    if (plugin) title += tf(' · 插件 v{0}', plugin);
    title += t('（点击重新检测）');
  } else if (state.conn === 'unpaired') {
    title = tf('已找到 {0}，点击重新检测', label);
  } else if (state.conn === 'not_running') {
    title = t('未检测到 Fullfold 桌面端，点击重新检测');
  } else if (state.conn === 'no_library') {
    title = tf('{0} 尚未打开储存库，点击重新检测', label);
  } else if (state.conn === 'unsupported') {
    title = t('当前页面不支持捕获');
  } else if (state.conn === 'error') {
    title = state.connNote || t('连接状态异常，点击重新检测');
  } else {
    title = t('正在检测 Fullfold 桌面端…');
  }
  els.recheckBtn.title = title;
  els.recheckBtn.setAttribute('aria-label', title);
}

function renderSitePanel(): void {
  const toggle = state.site?.toggle;
  const showToggle = shouldShowSiteToggle({ hasToggle: Boolean(toggle), tabView: 'article' });
  const showSession =
    Boolean(state.videoInfo?.hasVideo) &&
    Boolean(state.videoPlatform && VIDEO_SESSION_PLATFORMS.includes(state.videoPlatform));
  els.sitePanel.classList.toggle('hidden', !showToggle && !showSession);
  if (toggle) {
    els.siteToggleLabel.textContent = toggle.label;
    els.siteToggleLabel.title = toggle.hint;
    els.siteToggle.setAttribute('aria-label', toggle.label);
    els.siteToggle.title = toggle.hint;
  }
  els.siteToggleRow.classList.toggle('hidden', !showToggle);
  if (showToggle) {
    const enabled = toggle
      ? state.sitePrefs[toggle.prefKey] ?? toggle.defaultValue
      : state.xExpand;
    els.siteToggle.classList.toggle('on', enabled);
    els.siteToggle.setAttribute('aria-checked', String(enabled));
  }
  els.siteToggle.disabled = state.busy;
  els.videoSessionSetting.classList.toggle('hidden', !showSession);
  els.siteProgress.classList.add('hidden');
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

function renderLayout(): void {
  const pairMode = state.conn === 'unpaired';
  const errorMode = state.conn === 'error';
  const showMain = state.conn !== 'unsupported';
  if (state.pick.expanded && !canPick()) state.pick.expanded = false;
  document.body.classList.toggle('unsupported-page', state.conn === 'unsupported');
  if (pairMode || !state.token) state.disconnectConfirmOpen = false;
  // 未配对 / 不支持页面不能停留在设置子视图，强制退回主面板。
  const settingsOpen = state.drawerOpen && showMain && !pairMode;
  if (!settingsOpen) state.drawerOpen = false;
  document.body.classList.toggle('pair-mode', pairMode);
  document.body.classList.toggle('error-mode', errorMode);
  document.body.classList.toggle('settings-mode', settingsOpen);
  els.mainContent.classList.toggle('hidden', !showMain || settingsOpen);
  els.bottomBar.classList.toggle('hidden', !showMain || settingsOpen);
  els.pairPanel.classList.toggle('hidden', !pairMode);
  els.articleView.classList.toggle('hidden', pairMode);
  els.fieldsGroup.classList.toggle('hidden', pairMode || errorMode);
  // 未配对或连接出错时仍保留底栏「区域截图」入口：复制到剪贴板不需要配对或选库；
  // 挑图快选/拖拽开关依赖桌面端保存，不可保存时不展示。
  els.commandList.classList.toggle('hidden', pairMode || errorMode);
  els.openGallery.classList.toggle('hidden', pairMode || errorMode);
  els.dragSaveRow.classList.toggle('hidden', pairMode || errorMode);
  // 连接出错只保留顶部一处错误提示，库名旁不再重复状态；主按钮即为「重新检测」。
  els.recheckBtn.classList.toggle('hidden', errorMode);
  els.settingsDrawer.classList.toggle('hidden', !settingsOpen);
  els.settingsToggle.setAttribute('aria-expanded', String(settingsOpen));
  els.settingsToggle.classList.toggle('active', settingsOpen);
}

/** 整页切入设置子视图：记住主面板滚动位置，隐藏主面板与底栏。 */
function openSettings(): void {
  if (state.conn === 'unpaired' || state.conn === 'unsupported' || state.drawerOpen) return;
  state.mainScrollTop = els.extBody.scrollTop;
  state.drawerOpen = true;
  els.settingsScroll.scrollTop = 0;
  renderLayout();
  els.settingsBackBtn.focus({ preventScroll: true });
}

/** 返回主面板：恢复进入设置前的滚动位置，焦点回到齿轮入口。 */
function closeSettings(): void {
  if (!state.drawerOpen) return;
  state.drawerOpen = false;
  renderLayout();
  els.extBody.scrollTop = state.mainScrollTop;
  els.settingsToggle.focus({ preventScroll: true });
}

function showPairCodeEntry(): void {
  if (state.conn !== 'unpaired') return;
  state.showPairCode = true;
  renderPairPanel();
  els.pairCode.focus({ preventScroll: true });
}

function openUpdateGuide(kind: 'plugin' | 'desktop'): void {
  if (state.openUpdateGuide !== kind) {
    state.openUpdateGuide = kind;
    renderBanners();
  }
}

function pairCtaLabel(): string {
  if (state.pairPhase === 'requesting' || state.pairPhase === 'waiting') return t('等待确认…');
  if (state.pairPhase === 'rejected' || state.pairPhase === 'expired') return t('重新发送请求');
  if (state.desktopAutoPair === false) return t('使用配对码连接');
  return t('请求连接桌面端');
}

function renderPairPanel(): void {
  if (state.conn !== 'unpaired') return;
  const desktopOld = state.desktopAutoPair === false;
  const label = editionLabel(state.edition);
  const baseTitle = tf('检测到运行中的 {0}', label);
  let title = baseTitle;
  let desc = t('发送请求后，在桌面端顶部点一次「允许」即可永久连接。');
  if (state.pairPhase === 'waiting') {
    title = t('等待桌面端允许…');
    desc = t('请在 Fullfold 桌面端顶部点一次「允许」，弹窗会自动完成连接。');
  } else if (state.pairPhase === 'rejected') {
    title = t('桌面端已拒绝连接');
    desc = t('可以重新发送请求，或改用 6 位配对码。');
  } else if (state.pairPhase === 'expired') {
    title = t('连接请求已超时');
    desc = t('可以重新发送请求，或改用 6 位配对码。');
  } else if (desktopOld) {
    title = t('桌面端过旧，暂不支持自动连接');
    desc = t('请在 Fullfold 桌面端「设置 → 关于与更新」检查更新；现在也可以使用下方 6 位配对码连接。');
  }
  els.pairTitle.textContent = title;
  els.pairDesc.textContent = desc;
  els.pairStatus.textContent = state.pairMessage;
  els.pairStatus.classList.toggle('hidden', state.pairMessage.trim().length === 0);
  els.pairLink.textContent = desktopOld
    ? t('使用配对码连接')
    : state.showPairCode
      ? t('收起 6 位配对码')
      : t('改用 6 位配对码');
  els.pairCodeWrap.classList.toggle('show', desktopOld || state.showPairCode);
  els.pairCode.disabled = state.busy;
  els.pairBtn.disabled = state.busy;
  const waiting = state.pairPhase === 'waiting' || state.pairPhase === 'requesting';
  els.pairLink.disabled = state.busy || waiting;
}

function materialMode() {
  const site = state.site;
  return imageSiteSaveMode(site?.siteId, site?.pageKind, site?.mediaKind);
}

function articleLabel(): string {
  const mode = materialMode();
  if (mode === 'list') return t('挑选本页图片');
  if (mode === 'detail') return t('收原图');
  const site = state.site;
  if (!site) return t('剪藏当前网页');
  if (site.siteId === 'xiaohongshu') return t('保存小红书笔记');
  if (site.siteId === 'bilibili') return t('剪藏网页');
  if (site.siteId === 'zhihu') return t('保存知乎内容');
  if (site.siteId === 'weibo') return t('保存微博');
  if (site.siteId === 'sspai') return t('保存少数派文章');
  if (site.siteId === 'juejin') return t('保存掘金文章');
  if (site.siteId === 'csdn') return t('保存 CSDN 文章');
  if (site.siteId === 'wechat') {
    return site.pageKind === 'picture' ? t('保存公众号图片帖') : t('保存公众号文章');
  }
  if (site.siteId === 'jike') return t('保存即刻帖子');
  if (site.siteId === 'telegram') return t('保存 Telegram 消息');
  if (site.siteId === 'substack') return t('保存 Substack 文章');
  return t('保存文章');
}

interface CoverView {
  key: string;
  index: number;
  url: string;
  status: 'loading' | 'ok' | 'error';
}

let coverView: CoverView | null = null;
let pickDomKey = '';

function pageCoverCandidates(): string[] {
  const out: string[] = [];
  const push = (raw: string | null | undefined): void => {
    if (!isHttpImageUrl(raw)) return;
    const url = raw.trim();
    if (!out.includes(url)) out.push(url);
  };
  push(state.preview?.coverUrl);
  push(state.videoInfo?.poster);
  return out;
}

function renderPagePreview(): void {
  const title = state.pageTitle.trim() || state.tab?.title?.trim() || t('当前网页');
  els.pageTitle.textContent = title;
  els.pageTitle.title = title;
  let host = '';
  try {
    host = new URL(state.pageUrl).hostname.replace(/^www\./i, '');
  } catch {
    host = '';
  }
  const siteLabel = state.site?.siteLabel?.trim() || state.preview?.siteName?.trim() || '';
  const author = state.preview?.author?.trim() || '';
  const duration = formatDurationLabel(state.videoInfo?.durationMs ?? state.preview?.durationMs);
  const parts = [siteLabel || host, author, duration].filter((part) => part.length > 0);
  const meta = parts.join(' · ');
  els.pageMeta.textContent = meta;
  els.pageMeta.title = meta;

  const candidates = pageCoverCandidates();
  const key = candidates.join('\n');
  if (candidates.length === 0) {
    coverView = null;
  } else if (!coverView || coverView.key !== key) {
    coverView = { key, index: 0, url: candidates[0]!, status: 'loading' };
    if (els.pageCoverImg.getAttribute('src') !== coverView.url) {
      els.pageCoverImg.src = coverView.url;
    }
  } else if (coverView.status === 'error' && coverView.index + 1 < candidates.length) {
    coverView.index += 1;
    coverView.url = candidates[coverView.index]!;
    coverView.status = 'loading';
    els.pageCoverImg.src = coverView.url;
  } else if (
    coverView.status === 'loading' &&
    els.pageCoverImg.getAttribute('src') !== coverView.url
  ) {
    els.pageCoverImg.src = coverView.url;
  }
  els.articleView.classList.toggle('has-cover', coverView?.status === 'ok');
}

async function detectPagePreview(): Promise<void> {
  state.preview = null;
  if (!capturable() || !state.tab?.id) {
    renderPagePreview();
    return;
  }
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: state.tab.id },
      func: collectPagePreview,
    });
    const raw = injection?.result as PagePreviewInfo | null | undefined;
    state.preview = raw && typeof raw === 'object' ? raw : null;
  } catch {
    state.preview = null;
  }
  renderPagePreview();
}

function syncOfflineRow(): void {
  const count = state.offlineCount;
  els.offlineRow.classList.toggle('hidden', count <= 0);
  const text = count > 0 ? tf('离线队列 {0} 条待同步', count) : '';
  els.offlineLabel.textContent = text;
  els.offlineRow.title = text;
  els.flushOfflineBtn.disabled = state.busy;
}

function updateControls(): void {
  const pairMode = state.conn === 'unpaired';
  const incompatible = pluginIncompatible();
  const canCapture = capturable();
  const blocked =
    state.busy || !canCapture || state.conn === 'no_library' || state.conn === 'error' || incompatible;
  if (state.pick.expanded && (!canPick() || incompatible)) state.pick.expanded = false;

  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.recheckBtn.disabled = state.busy || state.checking;
  els.unpairBtn.classList.toggle('hidden', !state.token || pairMode);
  els.unpairBtn.disabled = state.busy;
  const confirmVisible = state.disconnectConfirmOpen && Boolean(state.token) && !pairMode;
  els.disconnectConfirm.classList.toggle('hidden', !confirmVisible);
  els.disconnectConfirm.setAttribute('aria-hidden', String(!confirmVisible));
  document.body.classList.toggle('confirm-open', confirmVisible);
  for (const sibling of Array.from(els.disconnectConfirm.parentElement!.children)) {
    if (sibling instanceof HTMLElement && sibling !== els.disconnectConfirm) {
      sibling.inert = confirmVisible;
    }
  }
  if (confirmVisible) {
    const desc = els.disconnectConfirm.querySelector<HTMLElement>('.confirm-desc')!;
    desc.textContent = state.port === null
      ? t('当前离线，将清除本浏览器正式版和开发版的本地配对。桌面授权仍保留，不影响历史剪藏、离线队列或插件设置。')
      : t('仅断开当前浏览器与 Fullfold 的配对，不影响历史剪藏、离线队列或插件设置，可随时重新配对。');
  }
  els.disconnectCancel.disabled = state.busy;
  els.disconnectConfirmBtn.disabled = state.busy;

  // 区域截图里的「复制」无需配对/选库，入口始终可用；保存截图时再由后台校验配对与有效库。
  // 插件不兼容时剪藏相关动作统一暂停，避免承诺桌面端会拒绝的保存。
  els.shotRegion.disabled = state.busy || !canCapture || incompatible;
  els.openGallery.disabled = blocked || pairMode || state.busy || pickSaving();
  els.settingsToggle.disabled = pairMode || state.conn === 'unsupported';
  els.dragSaveToggle.disabled = pairMode || state.busy || pickSaving();
  els.dragSaveToggle.classList.toggle('on', state.dragSaveEnabled);
  els.dragSaveToggle.setAttribute('aria-checked', String(state.dragSaveEnabled));

  const inlineLocked = pairMode || state.busy || pickSaving();
  const inlineSiteLocked = inlineLocked || !state.inlineSettings.enabled;
  const syncInlineSwitch = (button: HTMLButtonElement, checked: boolean, disabled: boolean): void => {
    button.disabled = disabled;
    button.classList.toggle('on', checked);
    button.setAttribute('aria-checked', String(checked));
  };
  syncInlineSwitch(els.inlineSaveToggle, state.inlineSettings.enabled, inlineLocked);
  syncInlineSwitch(els.inlineSaveXToggle, state.inlineSettings.sites.x, inlineSiteLocked);
  syncInlineSwitch(
    els.inlineSaveUnsplashToggle,
    state.inlineSettings.sites.unsplash,
    inlineSiteLocked,
  );
  syncInlineSwitch(
    els.inlineSaveXhsToggle,
    state.inlineSettings.sites.xiaohongshu,
    inlineSiteLocked,
  );
  syncInlineSwitch(els.inlineSaveGithubToggle, state.inlineSettings.sites.github, inlineSiteLocked);
  syncInlineSwitch(
    els.inlineSavePinterestToggle,
    state.inlineSettings.sites.pinterest,
    inlineSiteLocked,
  );
  syncInlineSwitch(
    els.inlineSaveBilibiliToggle,
    state.inlineSettings.sites.bilibili,
    inlineSiteLocked,
  );
  syncInlineSwitch(els.inlineSaveWechatToggle, state.inlineSettings.sites.wechat, inlineSiteLocked);
  syncInlineSwitch(els.inlineSaveZhihuToggle, state.inlineSettings.sites.zhihu, inlineSiteLocked);
  syncInlineSwitch(els.inlineSaveJikeToggle, state.inlineSettings.sites.jike, inlineSiteLocked);
  syncInlineSwitch(els.inlineSaveTelegramToggle, state.inlineSettings.sites.telegram, inlineSiteLocked);
  syncInlineSwitch(els.inlineSaveSubstackToggle, state.inlineSettings.sites.substack, inlineSiteLocked);

  // 唯一主操作按钮：按真实连接态切换语义与真实可用的动作。
  // 普通离线（not_running）仍可保存进离线队列；连接出错（error）则变成「重新检测」。
  els.saveArticleBtn.classList.remove('hidden');
  const recovery = state.conn === 'checking' || state.conn === 'error';
  els.saveArticleBtn.classList.toggle('recovery', recovery);
  if (state.conn === 'checking') {
    els.saveArticleBtn.disabled = true;
    els.saveArticleLabel.textContent = t('检测中');
  } else if (state.conn === 'error') {
    els.saveArticleBtn.disabled = state.busy || state.checking;
    els.saveArticleLabel.textContent = t('重新检测');
  } else if (pairMode) {
    const waiting = state.pairPhase === 'requesting' || state.pairPhase === 'waiting';
    els.saveArticleBtn.disabled = state.busy || waiting;
    els.saveArticleLabel.textContent = pairCtaLabel();
  } else if (incompatible) {
    els.saveArticleBtn.disabled = state.busy;
    els.saveArticleLabel.textContent = t('更新浏览器插件');
  } else if (state.pick.expanded) {
    const selectedCount = state.pick.validImages.filter((image) =>
      state.pick.selected.has(image.url),
    ).length;
    els.saveArticleBtn.disabled = blocked || state.busy || pickSaving() || selectedCount === 0;
    els.saveArticleLabel.textContent = tf('保存 {0} 张图片', selectedCount);
  } else {
    els.saveArticleBtn.disabled = blocked;
    els.saveArticleLabel.textContent = articleLabel();
  }

  els.closePopupBtn.disabled = false;
  renderPagePreview();
  syncOfflineRow();
  renderSitePanel();
  syncChipStates();
  renderQuickPick();
}

function renderQuickPick(): void {
  const pick = state.pick;
  const saving = pickSaving();
  const locked = state.busy || saving;
  const app = document.getElementById('app');
  app?.classList.toggle('pick-mode', pick.expanded);
  els.pickPanel.classList.toggle('hidden', !pick.expanded);
  els.openGallery.setAttribute('aria-expanded', String(pick.expanded));
  els.openGallery.classList.toggle('expanded', pick.expanded);
  if (!pick.expanded) {
    els.pickGrid.replaceChildren();
    els.pickEmpty.classList.add('hidden');
    els.pickViewAll.classList.add('hidden');
    pickDomKey = '';
    return;
  }
  const selectedCount = pick.validImages.filter((image) => pick.selected.has(image.url)).length;
  els.pickCount.textContent = tf('已选 {0} / {1}', selectedCount, pick.validImages.length);
  const hasImages = pick.validImages.length > 0;
  els.pickAll.disabled = locked || !hasImages || selectedCount === pick.validImages.length;
  els.pickInvert.disabled = locked || !hasImages;
  els.pickClear.disabled = locked || selectedCount === 0;
  els.pickCollapse.disabled = locked;

  const domKey = pick.loading
    ? 'loading'
    : pick.error
      ? `error:${pick.error}`
      : `ready:${pick.validImages.map((image) => image.url).join('\n')}`;
  if (domKey !== pickDomKey) {
    pickDomKey = domKey;
    els.pickGrid.replaceChildren();
    if (pick.loading) {
      els.pickEmpty.textContent = t('正在扫描页面图片…');
      els.pickEmpty.classList.remove('hidden');
    } else if (pick.error) {
      els.pickEmpty.textContent = pick.error;
      els.pickEmpty.classList.remove('hidden');
    } else if (!hasImages) {
      els.pickEmpty.textContent = t('没有找到可保存的图片');
      els.pickEmpty.classList.remove('hidden');
    } else {
      els.pickEmpty.textContent = '';
      els.pickEmpty.classList.add('hidden');
      const fragment = document.createDocumentFragment();
      pick.validImages.forEach((image, index) => {
        const item = document.createElement('button');
        item.type = 'button';
        item.className = 'pick-item';
        item.dataset.url = image.url;
        item.setAttribute('aria-pressed', 'false');
        item.setAttribute(
          'aria-label',
          image.alt?.trim() || image.caption?.trim() || tf('页面图片 {0}', index + 1),
        );
        item.title = [image.alt || image.caption || '', image.url].filter(Boolean).join('\n');
        item.dataset.emptyLabel = t('无预览');
        const thumb = document.createElement('img');
        thumb.alt = '';
        thumb.loading = 'lazy';
        thumb.draggable = false;
        thumb.src = image.previewUrl || image.url;
        thumb.addEventListener('error', () => item.classList.add('failed'));
        const check = document.createElement('span');
        check.className = 'pick-check';
        check.setAttribute('aria-hidden', 'true');
        check.innerHTML =
          '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12 5 5 9-10"/></svg>';
        item.append(thumb, check);
        item.addEventListener('click', () => {
          if (pickLocked()) return;
          state.pick.selected = toggleGallerySelection(state.pick.selected, image.url);
          updateControls();
        });
        fragment.append(item);
      });
      els.pickGrid.append(fragment);
    }
  }
  for (const node of Array.from(els.pickGrid.querySelectorAll<HTMLButtonElement>('.pick-item'))) {
    const on = pick.selected.has(node.dataset.url ?? '');
    node.classList.toggle('selected', on);
    node.setAttribute('aria-pressed', String(on));
    node.disabled = locked;
  }
  const canViewAll = pick.scanned && !pick.loading && !pick.error && pick.rawImages.length > 0;
  els.pickViewAll.classList.toggle('hidden', !canViewAll);
  els.pickViewAll.disabled = locked || !canViewAll;
  els.pickViewAll.textContent = canViewAll ? tf('查看全部（{0} 张）', pick.rawImages.length) : '';
}

function renderAll(): void {
  setConnBadge();
  renderLayout();
  renderPairPanel();
  renderSitePanel();
  renderBanners();
  updateControls();
}

function setBusy(busy: boolean): void {
  state.busy = busy;
  updateControls();
}

/* ------------------------------------------------------------------ */
/* 文件夹 / 标签                                                        */
/* ------------------------------------------------------------------ */

function captureOptionsFrom(folderSelect: HTMLSelectElement, tagsInput: HTMLInputElement): CaptureOptions {
  const folderId = folderSelect.value.trim();
  const rawTags = tagsInput.value
    .split(/[\s,，;；]+/)
    .map((t) => t.trim())
    .filter((t) => t.length > 0);
  const options: CaptureOptions = {};
  if (folderId) options.folders = [folderId];
  if (rawTags.length > 0) options.tags = rawTags;
  return options;
}

function parseTagsFrom(input: HTMLInputElement): string[] {
  return input.value
    .split(/[\s,，;；]+/)
    .map((t) => t.trim())
    .filter(Boolean);
}

function fillFolderSelect(select: HTMLSelectElement): void {
  const prev = select.value;
  select.replaceChildren();
  const defOpt = document.createElement('option');
  defOpt.value = '';
  defOpt.textContent = t('默认（未分类）');
  select.append(defOpt);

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
    select.append(opt);
  }
  if (prev && byId.has(prev)) select.value = prev;
}

function syncChipStates(): void {
  const active = new Set(parseTagsFrom(els.tagsInput));
  for (const chip of els.tagChips.querySelectorAll<HTMLButtonElement>('.chip')) {
    chip.classList.toggle('on', active.has(chip.dataset.tag ?? ''));
  }
}

function renderTagChips(container: HTMLDivElement, input: HTMLInputElement): void {
  container.replaceChildren();
  const source = state.tags.length > 0 ? state.tags : DEFAULT_QUICK_TAGS;
  const topTags = source.slice(0, 8);
  const active = new Set(parseTagsFrom(input));
  for (const tag of topTags) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = `chip${active.has(tag) ? ' on' : ''}`;
    chip.dataset.tag = tag;
    chip.textContent = `#${tag}`;
    chip.addEventListener('click', () => {
      const tags = parseTagsFrom(input);
      const at = tags.indexOf(tag);
      if (at >= 0) tags.splice(at, 1);
      else tags.push(tag);
      input.value = tags.join(' ');
      syncChipStates();
    });
    container.append(chip);
  }
}

function renderFoldersAndTags(): void {
  fillFolderSelect(els.folderSelect);
  renderTagChips(els.tagChips, els.tagsInput);
}

/* ------------------------------------------------------------------ */
/* 连接状态与方案 A 自动匹配                                             */
/* ------------------------------------------------------------------ */

async function refreshOfflineCount(): Promise<void> {
  const queue = await loadOfflineQueueState();
  // 读取失败时保留上次显示数量，不把加载失败误显示为 0 条。
  if (queue.ok) state.offlineCount = queue.items.length;
  state.offlineFailures = (await loadOfflineFailures()).length;
}

function healthVersionOf(value: string | null | undefined): string | null {
  return typeof value === 'string' && value.trim().length > 0 ? value.trim() : null;
}

/** 从 health 读取桌面端最低兼容插件版本；字段缺失或为空时返回 null（老桌面端）。 */
function minCompatibleExtensionOf(health: BridgeHealth): string | null {
  return healthVersionOf(health.min_extension_version);
}

/** 从 health 读取桌面端随附的最新插件版本；老桌面端没有该字段时为 null。 */
function desktopExtensionVersionOf(health: BridgeHealth): string | null {
  return healthVersionOf(health.extension_version);
}

/** 桌面端自动连接能力位：缺失表示未知（老桌面端可能没有该位但端点仍可用）。 */
function autoPairCapabilityOf(health: BridgeHealth): boolean | null {
  const value = health.capabilities?.auto_pair;
  return typeof value === 'boolean' ? value : null;
}

const DESKTOP_NO_AUTO_PAIR_KEY = 'Fullfold.desktopNoAutoPair';

/** 按扩展自身版本线隔离（正式版 / 开发版各记各的），避免两端提醒串用。 */
function desktopNoAutoPairKey(): string {
  return `${DESKTOP_NO_AUTO_PAIR_KEY}.${extensionEdition()}`;
}

async function loadDesktopNoAutoPair(): Promise<boolean> {
  try {
    const key = desktopNoAutoPairKey();
    const data = await chrome.storage.local.get(key);
    return (data as Record<string, unknown>)[key] === true;
  } catch {
    return false;
  }
}

async function saveDesktopNoAutoPair(missing: boolean): Promise<void> {
  try {
    const key = desktopNoAutoPairKey();
    if (missing) await chrome.storage.local.set({ [key]: true });
    else await chrome.storage.local.remove(key);
  } catch {
    // 本地缓存写入失败不影响本次提醒与连接；下次 health 仍能重新判断。
  }
}

/** 按 health 更新桌面端版本信息、能力与自动连接提醒；能力恢复 true 时清除旧标记。 */
async function applyHealthPolicy(
  health: BridgeHealth,
  isCurrent: () => boolean = () => true,
): Promise<boolean> {
  const edition = editionOf(health);
  const minCompatible = minCompatibleExtensionOf(health);
  const desktopVersion = desktopExtensionVersionOf(health);
  const advertised = autoPairCapabilityOf(health);
  let desktopAutoPair: boolean | null;
  if (advertised === true) desktopAutoPair = true;
  else if (advertised === false) desktopAutoPair = false;
  else desktopAutoPair = (await loadDesktopNoAutoPair()) ? false : null;
  // 并发刷新时旧结果不得覆盖新结果：全部读完后再确认自己仍是最新一次请求。
  if (!isCurrent()) return false;
  state.edition = edition;
  state.minCompatibleExtension = minCompatible;
  state.desktopExtensionVersion = desktopVersion;
  state.desktopAutoPair = desktopAutoPair;
  if (advertised === true) await saveDesktopNoAutoPair(false);
  return true;
}

function resetHealthPolicy(): void {
  state.edition = 'unknown';
  state.minCompatibleExtension = null;
  state.desktopExtensionVersion = null;
  state.desktopAutoPair = null;
  state.openUpdateGuide = null;
}

/** 自动配对端点明确返回 404 / 不支持：记下桌面端缺少该能力，直到收到能力变化。 */
async function markDesktopAutoPairUnsupported(): Promise<void> {
  state.desktopAutoPair = false;
  await saveDesktopNoAutoPair(true);
}

function pluginStatus(): PluginVersionStatus {
  return pluginVersionStatus(
    manifestVersion(),
    state.desktopExtensionVersion,
    state.minCompatibleExtension,
  );
}

function pluginIncompatible(): boolean {
  return pluginStatus() === 'incompatible';
}

async function getActiveTab(): Promise<chrome.tabs.Tab | null> {
  const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
  return tabs[0] ?? null;
}

let bridgeSeq = 0;
let autoFlushing = false;

function stopPairPolling(): void {
  if (state.pairPollTimer !== null) {
    clearInterval(state.pairPollTimer);
    state.pairPollTimer = null;
  }
}

function resetPairFlow(): void {
  stopPairPolling();
  state.pairPhase = 'idle';
  state.pairRequestId = null;
  state.pairMessage = '';
  state.showPairCode = false;
}

function newPairRequestId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
      return crypto.randomUUID();
    }
  } catch {
    // 落到下方兜底
  }
  return `req-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`;
}

function pairErrorText(code: string, fallback: string): string {
  if (code === 'unsupported') return t('当前桌面端版本不支持自动连接，请更新桌面端，或改用 6 位配对码连接。');
  if (code === 'pair_pending') return t('桌面端已有一条待确认的连接请求，请先在桌面端处理或稍后再试。');
  if (code === 'rate_limited') return t('请求太频繁，请稍等几秒再试。');
  if (code === 'forbidden') return t('桌面端拒绝了这次自动连接请求。');
  if (code === 'network_error' || code === 'not_running') return t('与桌面端的连接中断，请确认 Fullfold 仍在运行。');
  return fallback;
}

function startPairPolling(port: number, requestId: string): void {
  stopPairPolling();
  const started = Date.now();
  const pollOnce = async (): Promise<void> => {
    if (state.pairRequestId !== requestId) {
      stopPairPolling();
      return;
    }
    if (Date.now() - started > PAIR_TIMEOUT_MS) {
      stopPairPolling();
      state.pairPhase = 'expired';
      state.pairRequestId = null;
      state.pairMessage = t('连接请求已超时，请重新发送或改用 6 位配对码。');
      renderAll();
      return;
    }
    const res = await pollPairing(port, requestId);
    if (state.pairRequestId !== requestId) return;
    if (!res.ok) {
      if (res.code === 'network_error') return;
      stopPairPolling();
      state.pairPhase = 'error';
      state.pairRequestId = null;
      state.pairMessage = pairErrorText(res.code, res.message);
      renderAll();
      return;
    }
    if (res.status === 'approved' && res.token) {
      stopPairPolling();
      await saveToken(res.token, state.edition);
      state.token = res.token;
      state.tokenEdition = state.edition;
      state.pairPhase = 'idle';
      state.pairRequestId = null;
      state.pairMessage = '';
      state.showPairCode = false;
      state.connNote = '';
      setOp({ type: 'success', title: t('已连接 Fullfold'), detail: pairedMessage(state.edition) }, 5000);
      await refreshBridgeState();
      return;
    }
    if (res.status === 'rejected') {
      stopPairPolling();
      state.pairPhase = 'rejected';
      state.pairRequestId = null;
      state.pairMessage = t('桌面端已拒绝连接，可以重新发送请求或改用 6 位配对码。');
      renderAll();
      return;
    }
    if (res.status === 'expired') {
      stopPairPolling();
      state.pairPhase = 'expired';
      state.pairRequestId = null;
      state.pairMessage = t('连接请求已超时，请重新发送或改用 6 位配对码。');
      renderAll();
    }
  };
  state.pairPollTimer = setInterval(() => void pollOnce(), PAIR_POLL_MS);
}

async function handlePairRequest(): Promise<void> {
  if (state.busy) return;
  if (state.pairPhase === 'requesting' || state.pairPhase === 'waiting') return;
  setBusy(true);
  setOp(null);
  state.pairPhase = 'requesting';
  state.pairMessage = t('正在向桌面端发送连接请求…');
  renderAll();
  try {
    const probe = await probeBridge();
    if (!probe.ok) {
      state.port = null;
      resetHealthPolicy();
      state.conn = 'not_running';
      state.pairPhase = 'idle';
      state.pairMessage = '';
      renderAll();
      return;
    }
    state.port = probe.port;
    await applyHealthPolicy(probe.health);
    const requestId = newPairRequestId();
    const res = await requestPairing(probe.port, requestId);
    if (!res.ok) {
      state.pairPhase = 'error';
      state.pairRequestId = null;
      state.pairMessage = pairErrorText(res.code, res.message);
      if (res.code === 'unsupported') {
        await markDesktopAutoPairUnsupported();
        state.showPairCode = true;
      }
      renderAll();
      return;
    }
    if (state.desktopAutoPair !== true) {
      state.desktopAutoPair = true;
      await saveDesktopNoAutoPair(false);
    }
    state.pairRequestId = res.requestId;
    state.pairPhase = 'waiting';
    state.pairMessage = t('等待桌面端允许…');
    renderAll();
    startPairPolling(probe.port, res.requestId);
  } finally {
    setBusy(false);
    renderAll();
  }
}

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
    // 桌面端不可达时仍读取本浏览器已保存的 token，保证设置抽屉里的「断开连接」可用。
    const stored = await loadAnyToken();
    if (seq !== bridgeSeq) return;
    state.token = stored?.token ?? null;
    state.tokenEdition = stored?.edition ?? null;
    resetHealthPolicy();
    state.conn = 'not_running';
    state.connNote = '';
    resetPairFlow();
    renderAll();
    return;
  }
  state.port = probe.port;
  if (!(await applyHealthPolicy(probe.health, () => seq === bridgeSeq))) return;
  // 按 edition 读取独立 token：正式版与开发版互不覆盖、互不串用。
  const stored = await loadToken(state.edition);
  if (seq !== bridgeSeq) return;
  state.token = stored;
  state.tokenEdition = stored ? state.edition : null;
  // 桌面端在线时顺带让后台重建右键菜单：视频菜单依赖 /v1/health 的能力位。
  void chrome.runtime.sendMessage({ type: 'refresh-menus' }).catch(() => undefined);

  if (!state.token) {
    state.conn = 'unpaired';
    state.connNote = '';
    state.library = probe.health.library;
    state.inbox = probe.health.inbox;
    if (state.pairPhase !== 'waiting' && state.pairPhase !== 'requesting') {
      stopPairPolling();
    }
    renderAll();
    return;
  }

  const result = await fetchStatus(probe.port, state.token);
  if (seq !== bridgeSeq) return;
  if (!result.ok) {
    if (result.code === 'unauthorized') {
      await clearToken(state.edition);
      state.token = null;
      state.tokenEdition = null;
      state.conn = 'unpaired';
      state.connNote = tf('当前浏览器已断开连接，请重新连接 {0}。', editionLabel(state.edition));
      state.op = null;
      resetPairFlow();
      state.pairMessage = state.connNote;
    } else {
      state.conn = 'error';
      // bridge.ts 已把 HTTP 错误翻成当前语言的用户文案；不要再用 describeFailure
      // 兜底处理（英文句子会被误判成英文堆栈，落到“改存图片”的错误提示）。
      state.connNote = result.message || t('请重新检测，或确认桌面端正在运行。');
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
  if (state.conn === 'ready') resetPairFlow();
  renderFoldersAndTags();
  renderAll();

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
    // 不可剪藏的页面也要让用户看到配对入口：先探测，配对完成后再提示页面受限。
    state.checking = true;
    state.conn = 'checking';
    renderAll();
    try {
      await refreshBridgeState();
      const conn = state.conn as ConnState;
      if (conn === 'ready' || conn === 'no_library') state.conn = 'unsupported';
    } finally {
      state.checking = false;
      renderAll();
      updateControls();
    }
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
    setOp({ type: 'warn', title: t('配对码格式不对'), detail: t('配对码是桌面端生成的 6 位数字，请重新输入。') });
    return;
  }

  setBusy(true);
  try {
    const probe = await probeBridge();
    if (!probe.ok) {
      setOp({ type: 'warn', title: t('还没检测到桌面端'), detail: t('先打开 Fullfold 桌面端，再点右上角状态点重新检测。') });
      return;
    }
    state.port = probe.port;
    await applyHealthPolicy(probe.health);
    const result = await pairBridge(probe.port, code);
    if (!result.ok) {
      const detail =
        result.code === 'bad_code' ? badCodeMessage(state.edition) : describeFailure(result.message).message;
      setOp({ type: 'warn', title: t('配对没有成功'), detail });
      return;
    }
    await saveToken(result.token, state.edition);
    state.token = result.token;
    state.tokenEdition = state.edition;
    state.connNote = '';
    els.pairCode.value = '';
    resetPairFlow();
    setOp({ type: 'success', title: t('配对成功'), detail: pairedMessage(state.edition) }, 6000);
    await refreshBridgeState();
  } finally {
    setBusy(false);
  }
}

function openDisconnectConfirm(): void {
  if (state.busy || !state.token) return;
  state.disconnectConfirmOpen = true;
  updateControls();
  els.disconnectCancel.focus();
}

function closeDisconnectConfirm(): void {
  if (state.busy) return;
  state.disconnectConfirmOpen = false;
  updateControls();
  els.unpairBtn.focus();
}

/** 确认断开：仅清空当前浏览器的本地 token（桌面端可达时顺手吊销当前 token）。 */
async function handleDisconnect(): Promise<void> {
  if (state.busy) return;
  const token = state.token;
  const port = state.port;
  const offline = port === null;
  state.disconnectConfirmOpen = false;
  setBusy(true);
  try {
    // 桌面端不可达/旧版不支持时忽略失败：本地断开必须无条件成功。
    if (token && port !== null) {
      await disconnectToken(port, token).catch(() => undefined);
    }
    if (offline) {
      // 离线时不知道上次连的是正式版还是开发版，清空本浏览器全部本地配对 token。
      await clearToken();
    } else if (state.tokenEdition === 'release' || state.tokenEdition === 'dev') {
      await clearToken(state.tokenEdition);
    } else if (state.edition === 'release' || state.edition === 'dev') {
      await clearToken(state.edition);
    } else {
      await clearToken();
    }
    state.token = null;
    state.tokenEdition = null;
    state.folders = [];
    state.tags = [];
    state.connNote = '';
    resetPairFlow();
    renderFoldersAndTags();
    setOp(
      {
        type: 'success',
        title: t('已断开连接'),
        detail: t('当前浏览器已与 Fullfold 断开，历史剪藏不受影响，可随时重新配对。'),
      },
      5000,
    );
    await refreshBridgeState();
  } finally {
    setBusy(false);
    if (!state.token) {
      (els.pairPanel.classList.contains('hidden') ? els.recheckBtn : els.saveArticleBtn).focus();
    }
  }
}

async function handleFlushOffline(): Promise<void> {
  if (state.busy) return;
  setBusy(true);
  setOp({ type: 'saving', title: t('正在同步离线队列…'), detail: t('把之前暂存的内容补存进 Fullfold。'), progress: 0.4 });
  try {
    const res = (await chrome.runtime.sendMessage({ type: 'flush-offline' })) as
      | { synced: number; remaining: number }
      | undefined;
    await refreshOfflineCount();
    if (res && res.synced > 0) {
      setOp(
        {
          type: 'success',
          title: tf('已同步 {0} 条离线记录', res.synced),
          detail: res.remaining > 0 ? tf('还有 {0} 条待同步。', res.remaining) : t('离线队列已清空。'),
        },
        6000,
      );
      // 恢复到真实连接状态（掉线再补存时 state.port 可能已被清空）。
      await refreshBridgeState();
    } else {
      setOp({
        type: 'warn',
        title: t('现在还不能同步'),
        detail: t('桌面端仍未运行或尚未配对，内容会继续留在离线队列里。'),
      });
    }
  } catch {
    setOp({
      type: 'warn',
      title: t('同步没有完成'),
      detail: t('与后台的连接中断了，稍后再点一次「立即同步」即可。'),
    });
  } finally {
    setBusy(false);
  }
}

/* ------------------------------------------------------------------ */
/* 网页截图 / 挑图画廊 / 拖拽开关                                       */
/* ------------------------------------------------------------------ */

async function injectContentScript(tabId: number): Promise<void> {
  if (typeof chrome.scripting?.executeScript !== 'function') {
    throw new Error('scripting-unavailable');
  }
  await chrome.scripting.executeScript({ target: { tabId }, files: ['content.js'] });
}

async function messageContentTab<T>(tabId: number, message: unknown): Promise<T | undefined> {
  if (typeof chrome.tabs?.sendMessage !== 'function') {
    await injectContentScript(tabId).catch(() => undefined);
    throw new Error('tabs-messaging-unavailable');
  }
  let first: T | undefined;
  let firstError: unknown;
  try {
    first = (await chrome.tabs.sendMessage(tabId, message)) as T | undefined;
  } catch (error) {
    firstError = error;
  }
  if (first !== undefined) return first;
  // undefined 或异常都说明当前页面没有可用响应：补注入一次 content script 再重试。
  await injectContentScript(tabId).catch((injectError) => {
    throw injectError ?? firstError;
  });
  return (await chrome.tabs.sendMessage(tabId, message)) as T | undefined;
}

function screenshotStartFailureDetail(result: ActionResult | undefined): string {
  return (
    result?.detail ||
    result?.message ||
    t('页面里的截图工具没有响应。请重新打开插件再点一次「区域截图」；如果仍不行，请刷新页面后重试。')
  );
}

function screenshotStartErrorDetail(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error ?? '');
  if (
    /extension context invalidated|context invalidated|message port closed|message channel closed|receiving end does not exist|could not establish connection|back\/forward cache/i.test(
      raw,
    )
  ) {
    return t('页面里的插件脚本没有连上。请刷新页面后重新打开插件，再点一次「区域截图」。');
  }
  if (
    /cannot access|activeTab|permission|not allowed|missing host/i.test(raw)
  ) {
    return t('当前页面还没有临时权限。请点一下工具栏的 Fullfold 图标后重新点「区域截图」；若仍失败请刷新页面。');
  }
  return t('没能开始区域截图。请重新打开插件再点一次「区域截图」；若仍失败请刷新页面。');
}

async function handleScreenshot(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  setOp(null);
  setBusy(true);
  try {
    const result = await messageContentTab<ActionResult>(tab.id, {
      type: MSG_FULLFOLD_CAPTURE,
      mode: 'region',
    });
    if (!result || result.ok !== true) {
      setOp({
        type: 'failed',
        title: t('截图没有完成'),
        detail: screenshotStartFailureDetail(result),
        suggestImages: false,
      });
      return;
    }
    // 区域框选在页面里进行，关掉弹窗让页面立即可操作。
    closePopup();
  } catch (error) {
    setOp({
      type: 'failed',
      title: t('截图没有完成'),
      detail: screenshotStartErrorDetail(error),
      suggestImages: false,
    });
  } finally {
    setBusy(false);
  }
}

async function handleOpenGallery(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  setOp({
    type: 'saving',
    title: t('正在扫描页面图片…'),
    detail: t('只读取当前页面，不会自动滚动网页。'),
    progress: null,
  });
  setBusy(true);
  try {
    const result = await collectImagesFromTab(tab.id, tab.url, { scroll: false });
    if (!result) throw new Error(t('无法读取页面图片，请刷新后重试。'));
    if (result.images.length === 0) {
      setOp({
        type: 'warn',
        title: t('没有找到可保存的图片'),
        detail: t('页面临时媒体与跟踪像素已忽略，可以换一个图文页面再试。'),
      });
      return;
    }
    if (result.pageUrl) state.pageUrl = result.pageUrl;
    if (result.pageTitle) state.pageTitle = result.pageTitle;
    const opened = await messageContentTab<ActionResult>(tab.id, {
      type: MSG_OPEN_GALLERY,
      options: captureOptionsFrom(els.folderSelect, els.tagsInput),
      images: result.images,
      pageUrl: result.pageUrl || state.pageUrl,
      pageTitle: result.pageTitle || state.pageTitle,
      ...(result.excerpt ? { excerpt: result.excerpt } : {}),
    });
    if (!opened || opened.ok !== true) {
      setOp({
        type: 'failed',
        title: t('没能打开挑图画廊'),
        detail:
          opened?.detail ||
          opened?.message ||
          t('页面里的挑图工具没有响应。请重新打开插件再点一次「挑选本页图片」；若仍失败请刷新页面。'),
        suggestImages: false,
      });
      return;
    }
    setOp(null);
    closePopup();
  } catch (error) {
    const message = describeFailure(error).message;
    state.retry = () => handleOpenGallery();
    setOp({
      type: 'failed',
      title: t('无法读取这个页面的图片'),
      detail: message,
      suggestImages: false,
    });
  } finally {
    setBusy(false);
  }
}

/** 首次展开或扫描失败重试：只读当前页；成功后缓存整套有效图片供快选与「查看全部」复用。 */
async function scanQuickPick(force = false): Promise<void> {
  if (state.pick.loading && !force) return;
  if (state.pick.scanned && !force) {
    renderQuickPick();
    return;
  }
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  state.pick.loading = true;
  state.pick.error = '';
  pickDomKey = '';
  renderQuickPick();
  try {
    const result = await collectImagesFromTab(tab.id, tab.url, { scroll: false });
    if (!result) throw new Error(t('无法读取页面图片，请刷新后重试。'));
    const pageUrl = result.pageUrl || state.pageUrl;
    const pageTitle = result.pageTitle || state.pageTitle;
    if (result.pageUrl) state.pageUrl = result.pageUrl;
    if (result.pageTitle) state.pageTitle = result.pageTitle;
    state.pick.pageUrl = pageUrl;
    state.pick.pageTitle = pageTitle;
    state.pick.excerpt = (result.excerpt ?? '').trim();
    state.pick.rawImages = result.images;
    state.pick.validImages = quickPickImages(result.images);
    state.pick.selected = new Set<string>();
    state.pick.scanned = true;
    state.pick.loading = false;
    state.pick.error = '';
    pickDomKey = '';
    setOp(null);
    updateControls();
  } catch (error) {
    state.pick.loading = false;
    state.pick.scanned = false;
    const message = describeFailure(error).message;
    state.pick.error = message;
    state.retry = () => scanQuickPick(true);
    pickDomKey = '';
    setOp({
      type: 'failed',
      title: t('无法读取这个页面的图片'),
      detail: message,
      suggestImages: false,
    });
    updateControls();
  }
}

function toggleQuickPick(): void {
  if (state.busy || pickSaving()) return;
  if (state.pick.expanded) {
    state.pick.expanded = false;
    updateControls();
    return;
  }
  if (!canPick()) return;
  state.pick.expanded = true;
  pickDomKey = '';
  updateControls();
  if (!state.pick.scanned && !state.pick.loading) void scanQuickPick();
}

async function handleOpenGalleryFromPick(): Promise<void> {
  if (state.busy || pickSaving()) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  const pick = state.pick;
  if (!pick.scanned || pick.rawImages.length === 0) {
    void handleOpenGallery();
    return;
  }
  setOp(null);
  setBusy(true);
  try {
    const opened = await messageContentTab<ActionResult>(tab.id, {
      type: MSG_OPEN_GALLERY,
      options: captureOptionsFrom(els.folderSelect, els.tagsInput),
      images: pick.rawImages,
      pageUrl: pick.pageUrl || state.pageUrl,
      pageTitle: pick.pageTitle || state.pageTitle,
      ...(pick.excerpt ? { excerpt: pick.excerpt } : {}),
    });
    if (!opened || opened.ok !== true) {
      state.retry = () => {
        setOp(null);
        return handleOpenGalleryFromPick();
      };
      setOp({
        type: 'failed',
        title: t('没能打开挑图画廊'),
        detail:
          opened?.detail ||
          opened?.message ||
          t('页面里的挑图工具没有响应。请重新打开插件再点一次「挑选本页图片」；若仍失败请刷新页面。'),
        suggestImages: false,
      });
      return;
    }
    closePopup();
  } catch (error) {
    const message = describeFailure(error).message;
    state.retry = () => {
      setOp(null);
      return handleOpenGallery();
    };
    setOp({
      type: 'failed',
      title: t('无法读取这个页面的图片'),
      detail: message,
      suggestImages: false,
    });
  } finally {
    setBusy(false);
  }
}

async function handleSaveQuickPick(): Promise<void> {
  if (state.busy || pickSaving()) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  if (!canPick()) return;
  const chosen = selectedGalleryImages(state.pick.validImages, state.pick.selected);
  if (chosen.length === 0) return;
  await dispatchSaveTask({
    taskId: newTaskId(),
    kind: 'images',
    tabId: tab.id,
    pageUrl: state.pick.pageUrl || state.pageUrl || tab.url || '',
    pageTitle: state.pick.pageTitle || state.pageTitle || tab.title || '',
    label: tf('已保存 {0} 张图片', chosen.length),
    options: captureOptionsFrom(els.folderSelect, els.tagsInput),
    images: chosen,
    ...(() => {
      const rawPage = state.pick.pageUrl || state.pageUrl || tab.url || '';
      const source = sourceFromPage(
        rawPage,
        state.pick.pageTitle || state.pageTitle || tab.title || '',
        tab.url || rawPage,
      );
      if (state.pick.excerpt) source.excerpt = state.pick.excerpt;
      if (!source.excerpt && !source.private_url) return {};
      return { source };
    })(),
  });
}

function toggleDragSave(): void {
  state.dragSaveEnabled = !state.dragSaveEnabled;
  els.dragSaveToggle.classList.toggle('on', state.dragSaveEnabled);
  els.dragSaveToggle.setAttribute('aria-checked', String(state.dragSaveEnabled));
  void chrome.storage.local
    .set({ [DRAG_SAVE_ENABLED_KEY]: state.dragSaveEnabled })
    .catch(() => undefined);
}

function toggleInlineMaster(): void {
  state.inlineSettings = { ...state.inlineSettings, enabled: !state.inlineSettings.enabled };
  void chrome.storage.local
    .set({ [INLINE_SAVE_ENABLED_KEY]: state.inlineSettings.enabled })
    .catch(() => undefined);
  updateControls();
}

function toggleInlineSite(site: InlineSite): void {
  const next = !state.inlineSettings.sites[site];
  state.inlineSettings = {
    ...state.inlineSettings,
    sites: { ...state.inlineSettings.sites, [site]: next },
  };
  void chrome.storage.local
    .set({ [INLINE_SITE_ENABLED_KEYS[site]]: next })
    .catch(() => undefined);
  updateControls();
}

/* ------------------------------------------------------------------ */
/* 文章保存任务                                                         */
/* ------------------------------------------------------------------ */

function newTaskId(): string {
  return `task-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

/** 把保存任务交给后台 Service Worker；弹窗之后关掉也会继续跑完。 */
async function dispatchSaveTask(task: SaveTask): Promise<void> {
  // 新请求开始即丢弃上一次结果卡的重试闭包，避免旧失败项串到新任务。
  state.retry = null;
  state.opActions = null;
  state.runningTaskId = task.taskId;
  state.lastTask = task;
  setOp({
    type: 'saving',
    title: task.kind === 'video' ? t('正在保存视频…') : t('正在保存到 Fullfold…'),
    detail: t('可以关闭弹窗，保存会在后台继续。'),
    progress: null,
  });
  updateControls();
  try {
    const res = (await chrome.runtime.sendMessage({ type: 'save-task', task })) as
      | { ok?: boolean }
      | undefined;
    if (res && res.ok === false) throw new Error(t('后台没有接收这次任务'));
  } catch {
    if (state.runningTaskId !== task.taskId) return;
    state.runningTaskId = null;
    setOp({
      type: 'failed',
      title: t('没能开始保存'),
      detail: t('后台暂时不可用，请再点一次保存。'),
      suggestImages: false,
    });
    updateControls();
  }
}

function retryLastTask(): (() => Promise<void>) | null {
  const task = state.lastTask;
  if (!task) return null;
  return () => dispatchSaveTask({ ...task, taskId: newTaskId() });
}

/** 后台进度：仅更新仍属于当前任务的进度卡。 */
function handleSaveProgress(msg: SaveProgress): void {
  if (msg.taskId !== state.runningTaskId) return;
  setOp({ type: 'saving', title: msg.title, detail: msg.detail ?? '', progress: msg.progress });
}

/** 后台结束：恢复结果卡；重复文章给出「更新标签」与「强制重新抓取」。 */
function handleSaveFinish(msg: SaveFinish): void {
  if (msg.taskId !== state.runningTaskId) return;
  state.runningTaskId = null;
  const task = state.lastTask;
  if (msg.outcome === 'cancelled') {
    state.retry = null;
    setOp({ type: 'info', title: t('已取消保存'), detail: t('这次没有写入任何内容。') }, 5000);
    updateControls();
    return;
  }
  if (msg.outcome === 'failed') {
    state.retry = retryLastTask();
    setOp({
      type: 'failed',
      title: msg.title,
      detail: msg.detail,
      suggestImages: Boolean(msg.suggestImages),
    });
    updateControls();
    return;
  }
  if (msg.outcome === 'queued') {
    state.retry = null;
    if (task?.kind === 'images') {
      state.pick.selected = new Set<string>();
      state.pick.expanded = false;
    }
    setOp({ type: 'warn', title: msg.title, detail: msg.detail });
    // 进入离线队列说明当前连不上桌面端，刷新真实连接状态；主按钮仍保持可暂存。
    void refreshBridgeState();
    return;
  }
  if (msg.outcome === 'partial') {
    const info = msg.partial;
    const retryImages =
      info &&
      Array.isArray(info.retryImages) &&
      info.retryImages.every(
        (image) => image && typeof image.url === 'string' && image.url.trim().length > 0,
      )
        ? info.retryImages
        : [];
    const baseTask = task && task.kind === 'images' ? task : null;
    const canRetry = Boolean(
      baseTask &&
        info &&
        info.retryable === true &&
        retryImages.length > 0 &&
        retryImages.length === info.unsavedCount,
    );
    state.retry =
      canRetry && baseTask
        ? () =>
            dispatchSaveTask({
              ...baseTask,
              taskId: newTaskId(),
              label: tf('已保存 {0} 张图片', retryImages.length),
              images: retryImages,
            })
        : null;
    const failures =
      info && Array.isArray(info.failures)
        ? info.failures.filter(
            (failure): failure is { url: string; reason: string } =>
              typeof failure === 'object' &&
              failure !== null &&
              typeof (failure as { url?: unknown }).url === 'string',
          )
        : [];
    const partial: PartialCardInfo | undefined = info
      ? {
          savedCount: info.savedCount,
          unsavedCount: info.unsavedCount,
          retryImages: canRetry ? retryImages : [],
          failures: failures.map((failure) => ({
            url: failure.url,
            reason: typeof failure.reason === 'string' ? failure.reason : '',
          })),
          reason: typeof info.reason === 'string' ? info.reason : '',
        }
      : undefined;
    setOp({
      type: 'partial',
      title: msg.title || t('图片保存结果'),
      detail: msg.detail,
      retryable: canRetry,
      retryLabel: canRetry ? tf('重试 {0} 张', retryImages.length) : undefined,
      partial,
    });
    updateControls();
    void refreshBridgeState();
    return;
  }
  if (msg.outcome === 'unknown') {
    state.retry = null;
    setOp({
      type: 'failed',
      title: msg.title || t('保存结果未确认'),
      detail: msg.detail,
      suggestImages: false,
    });
    updateControls();
    return;
  }
  state.retry = null;
  if (task?.kind === 'images') {
    state.pick.selected = new Set<string>();
    state.pick.expanded = false;
  }
  const actions: CardAction[] = [];
  const savedId = msg.savedIds?.[0];
  if (savedId) {
    actions.push({
      label: t('在 Fullfold 中打开'),
      onClick: () => {
        void chrome.runtime.sendMessage({ type: 'open-item', id: savedId }).catch(() => undefined);
      },
    });
  }
  // 图片重复已由桌面端合并所选元数据且没有「重抓正文」语义，不显示无效动作。
  if (msg.duplicate && task && task.kind !== 'images') {
    actions.push({
      label: t('更新标签/文件夹'),
      onClick: () => {
        void dispatchSaveTask({ ...task, taskId: newTaskId() });
      },
    });
    actions.push({
      label: t('强制重新抓取'),
      onClick: () => {
        void dispatchSaveTask({ ...task, taskId: newTaskId(), refresh: true });
      },
    });
  }
  setOp({ type: msg.duplicate ? 'info' : 'success', title: msg.title, detail: msg.detail }, msg.duplicate ? 0 : 6500);
  state.opActions = actions.length > 0 ? actions : null;
  renderBanners();
  updateControls();
  void refreshBridgeState();
}

function siteSavedLabel(): string {
  const site = state.site;
  if (site?.siteId === 'xiaohongshu') return t('已保存小红书笔记');
  if (site?.siteId === 'bilibili') return t('已保存哔哩哔哩文章');
  if (site?.siteId === 'unsplash') return t('已保存 Unsplash 作品');
  if (site?.siteId === 'zhihu') return t('已保存知乎内容');
  if (site?.siteId === 'weibo') return t('已保存微博');
  if (site?.siteId === 'pinterest') return t('已保存 Pinterest');
  if (site?.siteId === 'sspai') return t('已保存少数派文章');
  if (site?.siteId === 'juejin') return t('已保存掘金文章');
  if (site?.siteId === 'csdn') return t('已保存 CSDN 文章');
  if (site?.siteId === 'wechat') {
    return site.pageKind === 'picture' ? t('已保存公众号图片帖') : t('已保存公众号文章');
  }
  if (site?.siteId === 'jike') return t('已保存即刻帖子');
  if (site?.siteId === 'telegram') return t('已保存 Telegram 消息');
  if (site?.siteId === 'substack') return t('已保存 Substack 文章');
  return t('已保存文章');
}

function warnUnsupportedPage(): void {
  setOp({ type: 'warn', title: t('当前页面不支持剪藏'), detail: t('请切换到普通网页（http/https）再试。') });
}

async function handleSaveArticle(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    warnUnsupportedPage();
    return;
  }
  const mode = materialMode();
  if (mode === 'list') {
    toggleQuickPick();
    return;
  }
  if (mode === 'detail') {
    const options = captureOptionsFrom(els.folderSelect, els.tagsInput);
    setBusy(true);
    try {
      const result = await collectImagesFromTab(tab.id, tab.url, { scroll: false });
      if (!result || result.images.length !== 1) throw new Error(t('无法确认当前作品的原图，请刷新后重试。'));
      const pageUrl = result.pageUrl || state.pageUrl;
      const pageTitle = result.pageTitle || state.pageTitle;
      await dispatchSaveTask({
        taskId: newTaskId(),
        kind: 'images',
        tabId: tab.id,
        pageUrl,
        pageTitle,
        label: t('已保存原图到 Fullfold'),
        options,
        images: result.images,
        source: (() => {
          const source = sourceFromPage(
            result.sourceUrl || pageUrl,
            pageTitle,
            result.privateUrl || tab.url || '',
          );
          if (result.author) source.author = result.author;
          if (result.excerpt) source.excerpt = result.excerpt;
          if (result.images[0]?.publishedAt) source.published_at = result.images[0].publishedAt;
          return source;
        })(),
      });
    } catch (error) {
      state.retry = handleSaveArticle;
      setOp({ type: 'failed', title: t('无法读取这个页面的图片'), detail: describeFailure(error).message, suggestImages: false });
    } finally {
      setBusy(false);
    }
    return;
  }
  await dispatchSaveTask({
    taskId: newTaskId(),
    kind: 'article',
    tabId: tab.id,
    pageUrl: state.pageUrl || tab.url || '',
    pageTitle: state.pageTitle || tab.title || '',
    label: siteSavedLabel(),
    options: captureOptionsFrom(els.folderSelect, els.tagsInput),
    expandThread: state.xExpand,
    prefs: { ...state.sitePrefs },
  });
}

async function detectPageVideo(): Promise<void> {
  state.videoInfo = null;
  state.videoPlatform = state.pageUrl ? platformFromUrl(state.pageUrl) : null;
  if (!capturable() || !state.tab?.id) {
    renderSitePanel();
    return;
  }
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: state.tab.id },
      func: collectPageVideo,
    });
    state.videoInfo = (injection?.result as PageVideoInfo | null) ?? null;
  } catch {
    state.videoInfo = null;
  }
  renderSitePanel();
}

function onGlobalKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && state.disconnectConfirmOpen) {
    event.preventDefault();
    closeDisconnectConfirm();
    return;
  }
  if (state.disconnectConfirmOpen) {
    if (event.key === 'Tab') {
      event.preventDefault();
      (document.activeElement === els.disconnectCancel
        ? els.disconnectConfirmBtn : els.disconnectCancel).focus();
    }
    return;
  }
  if (event.key === 'Escape' && state.drawerOpen) {
    event.preventDefault();
    closeSettings();
    return;
  }
  if (event.key !== 'Enter') return;
  if (event.isComposing || event.keyCode === 229) return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const target = event.target as HTMLElement | null;
  if (target?.id === 'pair-code') return;
  const tag = target?.tagName?.toLowerCase();
  if (tag === 'button' || tag === 'select' || tag === 'a' || tag === 'textarea') return;
  if (target?.isContentEditable) return;
  if (state.busy) return;
  // 设置子视图覆盖主面板时，回车只作用于设置内控件，不触发背后的剪藏/配对动作。
  if (state.drawerOpen) return;

  if (state.conn === 'unpaired') {
    event.preventDefault();
    if (state.desktopAutoPair === false) {
      showPairCodeEntry();
      return;
    }
    if (state.pairPhase !== 'waiting' && state.pairPhase !== 'requesting') {
      void handlePairRequest();
    }
    return;
  }
  if (state.conn === 'error') {
    event.preventDefault();
    if (!els.saveArticleBtn.disabled) void recheck();
    return;
  }
  if (state.conn !== 'ready') return;
  event.preventDefault();
  if (pluginIncompatible()) {
    openUpdateGuide('plugin');
    return;
  }
  if (!els.saveArticleBtn.disabled) {
    if (state.pick.expanded) void handleSaveQuickPick();
    else void handleSaveArticle();
  }
}

function bindEvents(): void {
  els.videoSessionEnabled.addEventListener('change', () => {
    void chrome.storage.local.set({ [VIDEO_AUTO_SESSION_KEY]: els.videoSessionEnabled.checked });
  });
  els.tagsInput.addEventListener('input', syncChipStates);
  els.pairBtn.addEventListener('click', () => void handlePair());
  els.pairLink.addEventListener('click', () => {
    if (state.busy) return;
    if (state.desktopAutoPair === false) {
      showPairCodeEntry();
      return;
    }
    state.showPairCode = !state.showPairCode;
    renderPairPanel();
  });
  els.pairCode.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      void handlePair();
    }
  });
  els.unpairBtn.addEventListener('click', openDisconnectConfirm);
  els.disconnectCancel.addEventListener('click', closeDisconnectConfirm);
  els.disconnectConfirmBtn.addEventListener('click', () => void handleDisconnect());
  els.disconnectConfirm.addEventListener('click', (event) => {
    if (event.target === els.disconnectConfirm) closeDisconnectConfirm();
  });
  els.recheckBtn.addEventListener('click', () => void recheck());
  els.closePopupBtn.addEventListener('click', closePopup);
  els.flushOfflineBtn.addEventListener('click', () => void handleFlushOffline());
  els.settingsToggle.addEventListener('click', () => {
    if (state.conn === 'unpaired' || state.conn === 'unsupported') return;
    if (state.drawerOpen) closeSettings();
    else openSettings();
  });
  els.settingsBackBtn.addEventListener('click', closeSettings);
  els.shotRegion.addEventListener('click', () => void handleScreenshot());
  els.openGallery.addEventListener('click', toggleQuickPick);
  els.pickAll.addEventListener('click', () => {
    if (pickLocked()) return;
    state.pick.selected = selectAllGalleryVisible(state.pick.validImages);
    updateControls();
  });
  els.pickInvert.addEventListener('click', () => {
    if (pickLocked()) return;
    state.pick.selected = invertGallerySelection(state.pick.selected, state.pick.validImages);
    updateControls();
  });
  els.pickClear.addEventListener('click', () => {
    if (pickLocked()) return;
    state.pick.selected = new Set<string>();
    updateControls();
  });
  els.pickCollapse.addEventListener('click', toggleQuickPick);
  els.pickViewAll.addEventListener('click', () => void handleOpenGalleryFromPick());
  els.pageCoverImg.addEventListener('load', () => {
    if (!coverView || els.pageCoverImg.getAttribute('src') !== coverView.url) return;
    coverView.status = 'ok';
    els.articleView.classList.add('has-cover');
  });
  els.pageCoverImg.addEventListener('error', () => {
    if (!coverView || els.pageCoverImg.getAttribute('src') !== coverView.url) return;
    coverView.status = 'error';
    renderPagePreview();
  });
  els.dragSaveToggle.addEventListener('click', toggleDragSave);
  els.inlineSaveToggle.addEventListener('click', toggleInlineMaster);
  els.inlineSaveXToggle.addEventListener('click', () => toggleInlineSite('x'));
  els.inlineSaveUnsplashToggle.addEventListener('click', () => toggleInlineSite('unsplash'));
  els.inlineSaveXhsToggle.addEventListener('click', () => toggleInlineSite('xiaohongshu'));
  els.inlineSaveGithubToggle.addEventListener('click', () => toggleInlineSite('github'));
  els.inlineSavePinterestToggle.addEventListener('click', () => toggleInlineSite('pinterest'));
  els.inlineSaveBilibiliToggle.addEventListener('click', () => toggleInlineSite('bilibili'));
  els.inlineSaveWechatToggle.addEventListener('click', () => toggleInlineSite('wechat'));
  els.inlineSaveZhihuToggle.addEventListener('click', () => toggleInlineSite('zhihu'));
  els.inlineSaveJikeToggle.addEventListener('click', () => toggleInlineSite('jike'));
  els.inlineSaveTelegramToggle.addEventListener('click', () => toggleInlineSite('telegram'));
  els.inlineSaveSubstackToggle.addEventListener('click', () => toggleInlineSite('substack'));
  els.saveArticleBtn.addEventListener('click', () => {
    if (state.conn === 'error') void recheck();
    else if (state.conn === 'unpaired') {
      if (state.desktopAutoPair === false) showPairCodeEntry();
      else void handlePairRequest();
    } else if (pluginIncompatible()) openUpdateGuide('plugin');
    else if (state.pick.expanded) void handleSaveQuickPick();
    else void handleSaveArticle();
  });
  els.siteToggle.addEventListener('click', () => {
    const toggle = state.site?.toggle;
    if (!toggle) return;
    const next = !(state.sitePrefs[toggle.prefKey] ?? toggle.defaultValue);
    state.sitePrefs[toggle.prefKey] = next;
    if (toggle.prefKey === X_THREAD_PREF_KEY) state.xExpand = next;
    renderSitePanel();
    void chrome.storage.local.set({ [toggle.prefKey]: next }).catch(() => undefined);
  });
  document.addEventListener('keydown', onGlobalKeydown);
}

async function init(): Promise<void> {
  applyStaticI18n();
  bindEvents();
  chrome.runtime.onMessage.addListener((msg: unknown) => {
    if (typeof msg !== 'object' || msg === null) return false;
    const type = (msg as { type?: string }).type;
    if (type === 'save-progress') handleSaveProgress(msg as SaveProgress);
    else if (type === 'save-finish') handleSaveFinish(msg as SaveFinish);
    return false;
  });
  state.tab = await getActiveTab();
  state.pageUrl = state.tab?.url ?? '';
  state.pageTitle = state.tab?.title ?? '';
  const storedSettings = await chrome.storage.local
    .get([VIDEO_AUTO_SESSION_KEY, DRAG_SAVE_ENABLED_KEY, ...INLINE_SETTING_KEYS])
    .catch(() => ({}));
  const settingsRecord = storedSettings as Record<string, unknown>;
  els.videoSessionEnabled.checked = settingsRecord[VIDEO_AUTO_SESSION_KEY] !== false;
  state.dragSaveEnabled = dragSaveEnabledFrom(settingsRecord[DRAG_SAVE_ENABLED_KEY]);
  state.inlineSettings = inlineSettingsFrom(settingsRecord);

  renderLayout();
  renderAll();

  // 轻量预览探测与主流程并行，不阻塞弹窗首屏；预览到达后只刷新预览区。
  void detectPagePreview();
  // AI 对话页：在预览区上方挂载对话轮次面板（识别失败静默不显示）。
  void installAiChatPanel();

  // 配对入口优先：即使当前是浏览器内置页，也先探测桌面端并把配对框露出来。
  await Promise.all([detectSitePage(), detectPageVideo(), refreshBridgeState()]);
  if (!capturable()) {
    if (state.conn === 'unpaired') {
      state.pairMessage = t('当前页面不能剪藏，但可以先完成配对；配好后去普通网页使用。');
    } else if (state.conn !== 'not_running' && state.conn !== 'no_library' && state.conn !== 'error') {
      state.conn = 'unsupported';
    }
    renderAll();
    return;
  }
  renderAll();
}

void init();
