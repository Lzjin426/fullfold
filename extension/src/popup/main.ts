import { currentLang, t, tf } from '../lib/i18n';
import './popup.css';

import {
  fetchStatus,
  manifestDisplayVersion,
  manifestVersion,
  pairBridge,
  pollPairing,
  probeBridge,
  requestPairing,
} from '../lib/bridge';
import { isOlder } from '../lib/version';
import type { BridgeFolder } from '../lib/types';
import type { CaptureOptions } from '../lib/payload';
import { collectImagesFromTab, isCapturablePage, probeSiteInTab } from '../lib/tabExtract';
import {
  clearToken,
  loadOfflineFailures,
  loadOfflineQueue,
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
  pairedMessage,
} from '../lib/edition';
import type { BridgeEdition } from '../lib/edition';
import { shouldShowSiteToggle } from '../lib/selection';
import type { SiteProbeResult } from '../lib/sites/types';
import { X_THREAD_PREF_KEY, type XPageKind } from '../lib/x';
import { DRAG_SAVE_ENABLED_KEY, dragSaveEnabledFrom } from '../lib/contentSettings';
import {
  MSG_FULLFOLD_CAPTURE,
  MSG_OPEN_GALLERY,
  type ActionResult,
} from '../lib/contentMessages';

type ConnState = 'checking' | 'ready' | 'not_running' | 'unpaired' | 'no_library' | 'unsupported' | 'error';
type CardKind = 'ok' | 'warn' | 'err' | 'info';
type PairPhase = 'idle' | 'requesting' | 'waiting' | 'rejected' | 'expired' | 'error';

type OpState =
  | { type: 'saving'; title: string; detail: string; progress: number | null }
  | { type: 'warn'; title: string; detail: string; retryable?: boolean }
  | { type: 'info'; title: string; detail: string }
  | { type: 'failed'; title: string; detail: string; suggestImages: boolean }
  | { type: 'partial'; title: string; detail: string; retryable: boolean; retryLabel?: string }
  | { type: 'success'; title: string; detail: string };

interface State {
  tab: chrome.tabs.Tab | null;
  token: string | null;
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
  /** 桌面端内置的最新插件版本；老桌面端 / 未连上时为 null。 */
  bundledExtension: string | null;
  /** 本次弹窗会话里用户关掉了「插件有新版本」提示。 */
  updateHintDismissed: boolean;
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
  /** 右上角齿轮收纳抽屉是否展开（默认收起）。 */
  drawerOpen: boolean;
}

const state: State = {
  tab: null,
  token: null,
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
  bundledExtension: null,
  updateHintDismissed: false,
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
  drawerOpen: false,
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
  mainContent: el<HTMLDivElement>('main-content'),
  articlePane: el<HTMLElement>('article-pane'),
  commandList: el<HTMLDivElement>('command-list'),
  settingsDrawer: el<HTMLDivElement>('settings-drawer'),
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
  saveArticleBtn: el<HTMLButtonElement>('save-article-btn'),
  saveArticleLabel: el<HTMLSpanElement>('save-article-label'),
  shotRegion: el<HTMLButtonElement>('shot-region'),
  openGallery: el<HTMLButtonElement>('open-gallery'),
  dragSaveRow: el<HTMLDivElement>('drag-save-row'),
  dragSaveToggle: el<HTMLButtonElement>('drag-save-toggle'),
  destName: el<HTMLSpanElement>('dest-name'),
  closePopupBtn: el<HTMLButtonElement>('close-popup-btn'),
  articleView: el<HTMLDivElement>('article-view'),
  fieldsGroup: el<HTMLDivElement>('fields-group'),
  pageTitle: el<HTMLElement>('page-title'),
  pageMeta: el<HTMLElement>('page-meta'),
  offlineRow: el<HTMLDivElement>('offline-row'),
  offlineLabel: el<HTMLSpanElement>('offline-label'),
  flushOfflineBtn: el<HTMLButtonElement>('flush-offline-btn'),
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

function opCard(op: OpState): HTMLElement {
  if (op.type === 'partial') {
    const actions: CardAction[] = [
      {
        label: t('稍后'),
        onClick: () => {
          state.retry = null;
          setOp(null);
        },
      },
    ];
    if (op.retryable && state.retry) {
      actions.push({
        label: op.retryLabel ?? t('重试'),
        onClick: () => {
          const retry = state.retry;
          state.retry = null;
          setOp(null);
          if (retry) void retry();
        },
      });
    }
    return alertCard('warn', op.title, op.detail, actions, true);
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
    tf('插件有新版本 v{0}', latest),
    tf(
      '当前 v{0}。去桌面端「设置 → 浏览器扩展」按步骤更新，再回到扩展管理页点刷新。',
      manifestDisplayVersion() ?? current,
    ),
  );
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'alert-close';
  close.setAttribute('aria-label', t('关闭提示'));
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
  const canCapture = capturable();
  document.body.classList.toggle('unsupported-page', state.conn === 'unsupported');
  document.body.classList.toggle('pair-mode', pairMode);
  document.body.classList.toggle('error-mode', errorMode);
  els.mainContent.classList.toggle('hidden', !showMain);
  els.pairPanel.classList.toggle('hidden', !pairMode);
  els.articleView.classList.toggle('hidden', pairMode);
  els.fieldsGroup.classList.toggle('hidden', pairMode || errorMode);
  // 未配对或连接出错时仍保留「区域截图」入口：复制到剪贴板不需要配对或选库；
  // 挑图画廊/拖拽开关依赖桌面端保存，不可保存时不展示。
  els.commandList.classList.toggle('hidden', (pairMode || errorMode) && !canCapture);
  els.openGallery.classList.toggle('hidden', pairMode || errorMode);
  els.dragSaveRow.classList.toggle('hidden', pairMode || errorMode);
  // 连接出错只保留顶部一处错误提示，库名旁不再重复状态；主按钮即为「重新检测」。
  els.recheckBtn.classList.toggle('hidden', errorMode);
  els.settingsDrawer.classList.toggle('hidden', pairMode || !state.drawerOpen);
  els.settingsToggle.setAttribute('aria-expanded', String(state.drawerOpen && !pairMode));
  els.settingsToggle.classList.toggle('active', state.drawerOpen && !pairMode);
}

function pairCtaLabel(): string {
  if (state.pairPhase === 'requesting' || state.pairPhase === 'waiting') return t('等待确认…');
  if (state.pairPhase === 'rejected' || state.pairPhase === 'expired') return t('重新发送请求');
  return t('请求连接桌面端');
}

function renderPairPanel(): void {
  if (state.conn !== 'unpaired') return;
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
  }
  els.pairTitle.textContent = title;
  els.pairDesc.textContent = desc;
  els.pairStatus.textContent = state.pairMessage;
  els.pairStatus.classList.toggle('hidden', state.pairMessage.trim().length === 0);
  els.pairLink.textContent = state.showPairCode ? t('收起 6 位配对码') : t('改用 6 位配对码');
  els.pairCodeWrap.classList.toggle('show', state.showPairCode);
  els.pairCode.disabled = state.busy;
  els.pairBtn.disabled = state.busy;
  const waiting = state.pairPhase === 'waiting' || state.pairPhase === 'requesting';
  els.pairLink.disabled = state.busy || waiting;
}

function articleLabel(): string {
  const site = state.site;
  if (!site) return t('剪藏当前网页');
  if (site.siteId === 'xiaohongshu') return t('保存小红书笔记');
  if (site.siteId === 'bilibili') return t('剪藏网页');
  if (site.siteId === 'unsplash') return t('保存作品卡');
  if (site.siteId === 'zhihu') return t('保存知乎内容');
  if (site.siteId === 'weibo') return t('保存微博');
  if (site.siteId === 'pinterest') return t('保存 Pinterest 图片');
  if (site.siteId === 'sspai') return t('保存少数派文章');
  if (site.siteId === 'juejin') return t('保存掘金文章');
  if (site.siteId === 'csdn') return t('保存 CSDN 文章');
  if (site.siteId === 'wechat') {
    return site.pageKind === 'picture' ? t('保存公众号图片帖') : t('保存公众号文章');
  }
  return t('保存文章');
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
  const siteLabel = state.site?.siteLabel?.trim() ?? '';
  const parts = [siteLabel, host].filter((part) => part.length > 0);
  const meta = parts.join(' · ');
  els.pageMeta.textContent = meta;
  els.pageMeta.title = meta;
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
  const canCapture = capturable();
  const blocked = state.busy || !canCapture || state.conn === 'no_library' || state.conn === 'error';

  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.recheckBtn.disabled = state.busy || state.checking;
  els.unpairBtn.classList.toggle('hidden', !state.token || pairMode);
  els.unpairBtn.disabled = state.busy;

  // 区域截图里的「复制」无需配对/选库，入口始终可用；保存截图时再由后台校验配对与有效库。
  els.shotRegion.disabled = state.busy || !canCapture;
  els.openGallery.disabled = blocked || pairMode;
  els.settingsToggle.disabled = pairMode || state.conn === 'unsupported';
  els.dragSaveToggle.disabled = pairMode;
  els.dragSaveToggle.classList.toggle('on', state.dragSaveEnabled);
  els.dragSaveToggle.setAttribute('aria-checked', String(state.dragSaveEnabled));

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
  } else {
    els.saveArticleBtn.disabled = blocked;
    els.saveArticleLabel.textContent = articleLabel();
  }

  els.closePopupBtn.disabled = false;
  renderPagePreview();
  syncOfflineRow();
  renderSitePanel();
  syncChipStates();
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
  const queue = await loadOfflineQueue();
  state.offlineCount = queue.length;
  state.offlineFailures = (await loadOfflineFailures()).length;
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
  if (code === 'unsupported') return t('当前桌面端版本不支持自动连接，请改用 6 位配对码。');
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
      state.edition = 'unknown';
      state.bundledExtension = null;
      state.conn = 'not_running';
      state.pairPhase = 'idle';
      state.pairMessage = '';
      renderAll();
      return;
    }
    state.port = probe.port;
    state.edition = editionOf(probe.health);
    state.bundledExtension = bundledExtensionOf(probe.health);
    const requestId = newPairRequestId();
    const res = await requestPairing(probe.port, requestId);
    if (!res.ok) {
      state.pairPhase = 'error';
      state.pairRequestId = null;
      state.pairMessage = pairErrorText(res.code, res.message);
      if (res.code === 'unsupported') state.showPairCode = true;
      renderAll();
      return;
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
    state.token = null;
    state.edition = 'unknown';
    state.bundledExtension = null;
    state.conn = 'not_running';
    state.connNote = '';
    resetPairFlow();
    renderAll();
    return;
  }
  state.port = probe.port;
  state.edition = editionOf(probe.health);
  state.bundledExtension = bundledExtensionOf(probe.health);
  // 按 edition 读取独立 token：正式版与开发版互不覆盖、互不串用。
  const stored = await loadToken(state.edition);
  if (seq !== bridgeSeq) return;
  state.token = stored;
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
      state.conn = 'unpaired';
      state.connNote = tf('配对已失效，请重新输入 {0} 设置里的 6 位配对码。', editionLabel(state.edition));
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
    state.edition = editionOf(probe.health);
    state.bundledExtension = bundledExtensionOf(probe.health);
    const result = await pairBridge(probe.port, code);
    if (!result.ok) {
      const detail =
        result.code === 'bad_code' ? badCodeMessage(state.edition) : describeFailure(result.message).message;
      setOp({ type: 'warn', title: t('配对没有成功'), detail });
      return;
    }
    await saveToken(result.token, state.edition);
    state.token = result.token;
    state.connNote = '';
    els.pairCode.value = '';
    resetPairFlow();
    setOp({ type: 'success', title: t('配对成功'), detail: pairedMessage(state.edition) }, 6000);
    await refreshBridgeState();
  } finally {
    setBusy(false);
  }
}

async function handleUnpair(): Promise<void> {
  if (state.busy) return;
  await clearToken(state.edition);
  state.token = null;
  state.folders = [];
  state.tags = [];
  state.connNote = '';
  resetPairFlow();
  renderFoldersAndTags();
  await refreshBridgeState();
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
      images: result.images,
      pageUrl: result.pageUrl || state.pageUrl,
      pageTitle: result.pageTitle || state.pageTitle,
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

function toggleDragSave(): void {
  state.dragSaveEnabled = !state.dragSaveEnabled;
  els.dragSaveToggle.classList.toggle('on', state.dragSaveEnabled);
  els.dragSaveToggle.setAttribute('aria-checked', String(state.dragSaveEnabled));
  void chrome.storage.local
    .set({ [DRAG_SAVE_ENABLED_KEY]: state.dragSaveEnabled })
    .catch(() => undefined);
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
              images: retryImages,
            })
        : null;
    setOp({
      type: 'partial',
      title: msg.title || t('图片保存结果'),
      detail: msg.detail,
      retryable: canRetry,
      retryLabel: canRetry ? tf('重试 {0} 张', retryImages.length) : undefined,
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
  if (msg.duplicate && task) {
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
  if (event.key !== 'Enter') return;
  if (event.isComposing || event.keyCode === 229) return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const target = event.target as HTMLElement | null;
  if (target?.id === 'pair-code') return;
  const tag = target?.tagName?.toLowerCase();
  if (tag === 'button' || tag === 'select' || tag === 'a' || tag === 'textarea') return;
  if (target?.isContentEditable) return;
  if (state.busy) return;

  if (state.conn === 'unpaired') {
    event.preventDefault();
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
  if (!els.saveArticleBtn.disabled) void handleSaveArticle();
}

function bindEvents(): void {
  els.videoSessionEnabled.addEventListener('change', () => {
    void chrome.storage.local.set({ [VIDEO_AUTO_SESSION_KEY]: els.videoSessionEnabled.checked });
  });
  els.tagsInput.addEventListener('input', syncChipStates);
  els.pairBtn.addEventListener('click', () => void handlePair());
  els.pairLink.addEventListener('click', () => {
    if (state.busy) return;
    state.showPairCode = !state.showPairCode;
    renderPairPanel();
  });
  els.pairCode.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      void handlePair();
    }
  });
  els.unpairBtn.addEventListener('click', () => void handleUnpair());
  els.recheckBtn.addEventListener('click', () => void recheck());
  els.closePopupBtn.addEventListener('click', closePopup);
  els.flushOfflineBtn.addEventListener('click', () => void handleFlushOffline());
  els.settingsToggle.addEventListener('click', () => {
    if (state.conn === 'unpaired' || state.conn === 'unsupported') return;
    state.drawerOpen = !state.drawerOpen;
    renderLayout();
  });
  els.shotRegion.addEventListener('click', () => void handleScreenshot());
  els.openGallery.addEventListener('click', () => void handleOpenGallery());
  els.dragSaveToggle.addEventListener('click', toggleDragSave);
  els.saveArticleBtn.addEventListener('click', () => {
    if (state.conn === 'error') void recheck();
    else if (state.conn === 'unpaired') void handlePairRequest();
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
    .get([VIDEO_AUTO_SESSION_KEY, DRAG_SAVE_ENABLED_KEY])
    .catch(() => ({}));
  const settingsRecord = storedSettings as Record<string, unknown>;
  els.videoSessionEnabled.checked = settingsRecord[VIDEO_AUTO_SESSION_KEY] !== false;
  state.dragSaveEnabled = dragSaveEnabledFrom(settingsRecord[DRAG_SAVE_ENABLED_KEY]);

  renderLayout();
  renderAll();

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
