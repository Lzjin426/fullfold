/**
 * 页内一键按钮三站注入引擎（X / Unsplash / 小红书共用底座）：
 * - 每个站点按 URL 路由，MutationObserver + 弱映射标记保证每条推文/每张卡片只有一个按钮；
 * - X 注入到书签按钮左侧，Unsplash/小红书注入详情操作区与瀑布流悬停角标；
 * - 设置总开关 + 分站开关变更后立即移除/恢复 DOM，无需刷新页面；
 * - 点击只标记当前目标节点并交后台定向提取，超时/失败/折叠提示可关闭不卡死。
 */
import { ALL_HOSTS, DEV_INLINE, OWN_HOST, RELEASE_HOST } from '../lib/inlineHost';
import { t } from '../lib/i18n';
import {
  cardDomKey,
  detectInlineSite,
  detectInlineTheme,
  inlineVariantFor,
  xTweetDomKey,
  type InlineButtonState,
  type InlineCaptureKind,
  type InlineSite,
} from '../lib/inlineClip';
import {
  INLINE_SETTING_KEYS,
  SAVE_REQUEST_TIMEOUT_MS,
  inlineSettingsFrom,
  inlineSiteEnabled,
  type InlineSettings,
} from '../lib/contentSettings';
import { MSG_INLINE_CAPTURE, type ActionResult } from '../lib/contentMessages';
import { withHardTimeout } from '../lib/timeout';
import { classifyCaptureError } from '../lib/captureThrottle';
import { createInlineButton, type InlineButtonHandle } from './inlineButton';
import { xArticlePreview } from '../lib/x';
import { showToast } from './ui';
import {
  PINTEREST_CLOSEUP_SELECTOR,
  pinterestCardIsVideo,
  pinterestCloseupElement,
  pinterestPinIsVideo,
} from '../lib/sites/pinterestMedia';
import { unsplashPageKind } from '../lib/sites/unsplashUrl';
import { githubPageKind } from '../lib/sites/githubUrl';
import { isWechatUrl } from '../lib/sites/wechatUrl';
import {
  isJikeLongArticleDocument,
  isJikePostUrl,
  jikeInlineRoot,
} from '../lib/sites/jikeDetect';
import {
  isTelegramPublicMessageUrl,
  parseTelegramDataPost,
  telegramMessageElements,
} from '../lib/sites/telegramDetect';
import {
  isSubstackCustomDomainArticle,
  isSubstackHostPostUrl,
  isSubstackRestrictedDocument,
} from '../lib/sites/substackDetect';

export interface InstallInlineOptions {
  /** 是否自行监听 chrome.storage.onChanged（content/index 统一总线时传 false）。 */
  listenStorage?: boolean;
  /** 测试/特殊环境覆盖页面地址；缺省读取 location.href。 */
  url?: string;
}

type StorageChangeLike = { oldValue?: unknown; newValue?: unknown } | undefined;

const X_QUOTE_SELECTOR =
  '[data-testid="quoteTweet"], [data-testid*="quote" i], [role="link"]';
const X_SIDEBAR_SELECTOR =
  'aside, header, footer, [role="complementary"], [role="navigation"], ' +
  '[data-testid="sidebarColumn"], [data-testid*="sidebar" i]';
const X_TRANSLATION_SELECTOR =
  '.immersive-translate-target-wrapper, .immersive-translate-target-translation-block-wrapper, ' +
  '[data-immersive-translate-translation-element-mark="1"]';
const X_BOOKMARK_SELECTORS = [
  '[data-testid="bookmark"]',
  '[data-testid="removeBookmark"]',
  'button[aria-label="Bookmark"]',
  'button[aria-label="Remove Bookmark"]',
  '[role="button"][aria-label="Bookmark"]',
  '[role="button"][aria-label="Remove Bookmark"]',
  'button[aria-label="书签"]',
  'button[aria-label="取消书签"]',
  '[role="button"][aria-label="书签"]',
];
/**
 * 新版 X 的书签按钮 aria-label 会带计数（如「104 次加入书签。加入书签」/「0 次加入书签。加入书签」
 * 与英文「104 Bookmarks. Bookmark」），各语言也不统一；按语义关键字匹配并放行书签图标兜底。
 */
const X_BOOKMARK_LABEL_RE =
  /bookmark|书签|書籤|ブックマーク|북마크|lesezeichen|marque-page|segnalibro|marcador|закладк|yer imi|bladwijzer|zakładk|dấu trang|บุ๊กมาร์ก|إشارة مرجعية|बुकमार्क/i;
const X_UNSPLASH_CARD_SELECTOR = 'figure';
const XHS_CARD_SELECTOR =
  '.feeds-container .note-item, .feeds-page .note-item, section.note-item, .note-item, .note-card, .masonry-item';
const XHS_FAVORITE_SELECTORS = [
  '.interact-container .collect-wrapper',
  '.engage-bar .collect-wrapper',
  '.actions [title="收藏"]',
  '.actions [aria-label*="收藏"]',
  '.actions [data-act="star"]',
  '.collect-wrapper',
  '[title="收藏"]',
  '[aria-label*="收藏"]',
  '[aria-label*="Collect" i]',
  '[data-testid*="collect" i]',
];
const XHS_ACTION_BAR_SELECTORS = [
  '.interact-container',
  '.engage-bar',
  '.actions',
  '.bottom-container .buttons',
  '[class*="interact-container"]',
];

let installed = false;
let initialUrl: string | null = null;
let installLocationHref = '';
let listeningStorage = false;
let rawSettings: Record<string, unknown> = {};
let settings: InlineSettings = inlineSettingsFrom({});
let childObserver: MutationObserver | null = null;
let themeObserver: MutationObserver | null = null;
let scanScheduled = false;
let scanTimer: ReturnType<typeof setTimeout> | null = null;
let tokenSeq = 0;

const targetHandles = new WeakMap<Element, InlineButtonHandle>();
const liveHandles = new Set<InlineButtonHandle>();
const handleKeys = new WeakMap<InlineButtonHandle, string>();
const handleCleanups = new WeakMap<InlineButtonHandle, () => void>();

function currentUrl(): string {
  try {
    const live = typeof location !== 'undefined' ? location.href : '';
    if (initialUrl) {
      // 真实 SPA 地址切换（或测试里模拟导航）优先于安装时的覆盖地址，前提仍是受支持站点。
      if (live && live !== installLocationHref && detectInlineSite(live)) return live;
      return initialUrl;
    }
    return live;
  } catch {
    return initialUrl ?? '';
  }
}

function currentSite(): InlineSite | null {
  return detectInlineSite(currentUrl(), document);
}

function currentTheme(site: InlineSite) {
  return detectInlineTheme(site, document, typeof window !== 'undefined' ? window : undefined);
}

function disposeHandle(handle: InlineButtonHandle): void {
  targetHandles.delete(handle.target);
  liveHandles.delete(handle);
  const cleanup = handleCleanups.get(handle);
  if (cleanup) {
    try {
      cleanup();
    } catch {
      // 清理失败不影响移除按钮。
    }
    handleCleanups.delete(handle);
  }
  handleKeys.delete(handle);
  handle.destroy();
}

const RELEASE_CARD = 'data-fullfold-inline-card';
const RELEASE_PREV_POS = 'data-fullfold-inline-prev-pos';
const CARD_ATTR = DEV_INLINE ? 'data-fullfold-inline-dev-card' : RELEASE_CARD;
const PREV_POS = DEV_INLINE ? 'data-fullfold-inline-dev-prev-pos' : RELEASE_PREV_POS;

function restoreCard(card: HTMLElement): void {
  if (!card.hasAttribute(CARD_ATTR)) return;
  const previous = card.getAttribute(PREV_POS) ?? '';
  // Dev 先挂载时，旧正式版见到 relative 不会记录原值。退出时把恢复职责交还给它。
  if (DEV_INLINE && card.querySelector(`:scope > ${RELEASE_HOST}[data-ff-variant="corner"]`)) {
    card.setAttribute(RELEASE_CARD, '1');
    card.setAttribute(RELEASE_PREV_POS, previous);
  } else {
    card.style.position = previous;
  }
  card.removeAttribute(CARD_ATTR);
  card.removeAttribute(PREV_POS);
}

function removeOrphanHosts(): void {
  for (const host of Array.from(document.querySelectorAll(OWN_HOST))) {
    host.remove();
  }
  for (const card of document.querySelectorAll<HTMLElement>(`[${CARD_ATTR}]`)) restoreCard(card);
  restoreXBookmarkRows();
}

// 旧版把宿主塞进 display:contents / 块级书签槽，两个块级宿主会竖排把书签挤下一行。
// Dev 只在另一版宿主确实落在同一个书签槽时，用零特异性规则把该槽铺成横排；
// 不改原生行内 style，原生窄栏 display:none（类选择器）仍按原规则隐藏，断点恢复后自动横排。
const OTHER_HOST = DEV_INLINE ? RELEASE_HOST : '[data-fullfold-inline-dev-host]';
const X_ROW_ATTR = DEV_INLINE ? 'data-fullfold-inline-dev-x-row' : 'data-fullfold-inline-x-row';
const X_ROW_STYLE_ID = DEV_INLINE
  ? 'fullfold-inline-dev-x-row-style'
  : 'fullfold-inline-x-row-style';

function ensureXRowStyle(): void {
  if (document.getElementById(X_ROW_STYLE_ID)) return;
  const style = document.createElement('style');
  style.id = X_ROW_STYLE_ID;
  style.textContent = `[${X_ROW_ATTR}] { display: flex; flex-direction: row; align-items: center; }`;
  // 放在页面样式之前：与 X 窄栏隐藏同为类/属性级选择器时由原站规则按后序胜出。
  (document.head ?? document.documentElement).prepend(style);
}

function restoreXBookmarkRow(box: Element): void {
  box.removeAttribute(X_ROW_ATTR);
}

function restoreXBookmarkRows(): void {
  for (const box of Array.from(document.querySelectorAll(`[${X_ROW_ATTR}]`))) {
    restoreXBookmarkRow(box);
  }
  document.getElementById(X_ROW_STYLE_ID)?.remove();
}

function ensureXBookmarkRow(box: Element | null): void {
  if (!box || !(box instanceof HTMLElement)) return;
  if (!box.querySelector(OTHER_HOST)) {
    restoreXBookmarkRow(box);
    return;
  }
  if (box.hasAttribute(X_ROW_ATTR)) {
    // 自己加的规则会算出 flex，不能当原生横排而撤回，否则每次重扫会在 flex/block 间来回跳。
    ensureXRowStyle();
    return;
  }
  const style = getComputedStyle(box);
  const horizontalRow = style.display.includes('flex') && !style.flexDirection.startsWith('column');
  if (horizontalRow) return;
  ensureXRowStyle();
  box.setAttribute(X_ROW_ATTR, '1');
}

function pruneXBookmarkRows(): void {
  for (const box of Array.from(document.querySelectorAll(`[${X_ROW_ATTR}]`))) {
    if (!box.isConnected || !box.querySelector(OTHER_HOST)) restoreXBookmarkRow(box);
  }
}

function removeAllHandles(): void {
  for (const handle of Array.from(liveHandles)) disposeHandle(handle);
  removeOrphanHosts();
}

/** 某站点当前页面不再具备可准确定位的公开内容时，回收该站已挂载的句柄。 */
function disposeSiteHandles(site: InlineSite): void {
  for (const handle of Array.from(liveHandles)) {
    if (handle.site === site) disposeHandle(handle);
  }
}

function refreshThemes(): void {
  if (!installed) return;
  const site = currentSite();
  if (!site) return;
  const theme = currentTheme(site);
  for (const handle of liveHandles) {
    if (handle.site === site) handle.setTheme(theme);
  }
}

function scheduleScan(): void {
  if (!installed || scanScheduled) return;
  scanScheduled = true;
  const run = (): void => {
    scanScheduled = false;
    scanTimer = null;
    if (!installed) return;
    scanNow();
  };
  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(run);
  } else {
    scanTimer = setTimeout(run, 0);
  }
}

function mutationRelevant(record: MutationRecord, site: InlineSite): boolean {
  if (record.type === 'attributes') {
    if (site !== 'unsplash') return false;
    const el = record.target.nodeType === 1 ? (record.target as Element) : null;
    if (!el) return false;
    const attr = record.attributeName ?? '';
    if (/^(?:src|srcset|data-src)$/i.test(attr)) {
      // 懒加载/水合只改 img.src/srcset 时也必须重扫，否则照片容器一直不成立。
      if (!el.matches('img')) return false;
      return Boolean(
        el.closest(
          'main, [data-testid="photos-route"], dialog, [aria-modal="true"], [role="dialog"], .photo-modal, [data-testid="photo-modal"], figure',
        ),
      );
    }
    return /^(?:aria-label|title|href|data-testid)$/i.test(attr);
  }
  if (record.type !== 'childList') return false;
  const added = Array.from(record.addedNodes);
  const removed = Array.from(record.removedNodes);
  const nodes = [...added, ...removed];
  if (nodes.length === 0) return false;
  const isHostNode = (node: Node): boolean =>
    node.nodeType === 1 &&
    ((node as Element).matches(OWN_HOST) ||
      Boolean((node as Element).querySelector(OWN_HOST)));
  // 自己的按钮插入不触发重扫；按钮被页面移除时必须重扫补回。
  if (removed.some(isHostNode)) return true;
  // 正式版（尤其是旧版）进出会改变共享 DOM，Dev 需要重新接管定位和共存布局。
  if (DEV_INLINE && nodes.some((node) => node.nodeType === 1 &&
      ((node as Element).matches(RELEASE_HOST) ||
        Boolean((node as Element).querySelector?.(RELEASE_HOST))))) return true;
  const external = nodes.filter((node) => node.nodeType === 1 && !(node as Element).matches(ALL_HOSTS));
  if (external.length === 0) return false;
  const targetEl = record.target.nodeType === 1 ? (record.target as Element) : null;
  for (const node of external) {
    const el = node as Element;
    if (site === 'x') {
      if (el.closest(X_SIDEBAR_SELECTOR)) continue;
      if (
        el.matches('article, [role="article"], [data-testid="tweet"], [data-testid="bookmark"], [role="group"]') ||
        el.querySelector('article, [role="article"], [data-testid="tweet"], [data-testid="bookmark"]') ||
        targetEl?.closest('article, [role="article"], [data-testid="tweet"]')
      ) {
        return true;
      }
    } else if (site === 'unsplash') {
      if (
        el.matches(
          'figure, main, dialog, [aria-modal="true"], [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
        ) ||
        el.querySelector(
          'figure, main, dialog, [aria-modal="true"], [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
        ) ||
        targetEl?.closest(
          'figure, main, dialog, [aria-modal="true"], [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
        )
      ) {
        return true;
      }
    } else if (site === 'xiaohongshu') {
      if (
        el.matches(
          '.note-item, .note-container, .feeds-container, .note-detail-mask, #noteContainer, .actions, .interact-container',
        ) ||
        el.querySelector(
          '.note-item, .note-container, .note-detail-mask, .actions, .interact-container, #noteContainer',
        ) ||
        targetEl?.closest(
          '.note-item, .note-container, .feeds-container, .note-detail-mask, #noteContainer, .actions, .interact-container',
        )
      ) {
        return true;
      }
    } else if (site === 'github') {
      if (
        el.matches(
          '#repository-container-header, .pagehead-actions, [data-testid="repo-header-actions"], .gh-header-actions, #partial-discussion-header, [data-testid="issue-header"], [data-telemetry-action="pull_requests.header.region"], [data-component="PageHeader"], #readme, main',
        ) ||
        el.querySelector(
          '#repository-container-header, .pagehead-actions, [data-testid="repo-header-actions"], .gh-header-actions, #partial-discussion-header, [data-testid="issue-header"], [data-telemetry-action="pull_requests.header.region"], [data-component="PageHeader"], #readme',
        ) ||
        targetEl?.closest(
          '#repository-container-header, #partial-discussion-header, [data-testid="issue-header"], [data-telemetry-action="pull_requests.header.region"], [data-component="PageHeader"]',
        )
      ) {
        return true;
      }
    } else if (site === 'pinterest') {
      const pinTargets = `[data-testid="pin"], [data-testid="pin-card"], ${PINTEREST_CLOSEUP_SELECTOR}, [data-testid="grid"], .PinCard`;
      if (
        el.matches(`${pinTargets}, main`) ||
        el.querySelector(pinTargets) ||
        targetEl?.closest(`${pinTargets}, main`)
      ) {
        return true;
      }
    } else if (site === 'bilibili') {
      if (
        el.matches('.video-toolbar-left, .video-toolbar, .video-operations, .toolbar-left, main') ||
        el.querySelector('.video-toolbar-left, .video-toolbar, .video-operations, .toolbar-left') ||
        targetEl?.closest('.video-toolbar-left, .video-toolbar, .video-operations, .toolbar-left')
      ) {
        return true;
      }
    } else if (site === 'wechat') {
      if (
        el.matches('.rich_media_meta_list, #activity-name, #js_article, #img-content, #js_content') ||
        el.querySelector('.rich_media_meta_list, #activity-name, #js_article, #js_content') ||
        targetEl?.closest('.rich_media_meta_list, #js_article, #img-content')
      ) {
        return true;
      }
    } else if (site === 'zhihu') {
      if (
        el.matches('.Post-Header, .Post-Author, .AnswerItem, .ContentItem-actions, .RichText, main') ||
        el.querySelector('.Post-Header, .Post-Author, .AnswerItem, .ContentItem-actions, .RichText') ||
        targetEl?.closest('.Post-Header, .AnswerItem, .ContentItem-actions, main')
      ) {
        return true;
      }
    } else if (site === 'jike') {
      if (
        el.matches('.post-page, .post-wrap, .text, .image-wrap') ||
        el.querySelector('.post-page, .post-wrap') ||
        targetEl?.closest('.post-page, .post-wrap')
      ) {
        return true;
      }
    } else if (site === 'telegram') {
      if (
        el.matches('.tgme_widget_message, .tgme_channel_history, .tgme_widget_message_footer') ||
        el.querySelector('.tgme_widget_message, .tgme_channel_history') ||
        targetEl?.closest('.tgme_widget_message, .tgme_channel_history')
      ) {
        return true;
      }
    } else if (site === 'substack') {
      if (
        el.matches('.post-header, .post-ufi, .single-post, .post-title') ||
        el.querySelector('.post-header, .post-ufi, .single-post') ||
        targetEl?.closest('.post-header, .post-ufi, .single-post')
      ) {
        return true;
      }
    }
  }
  return false;
}

function ensureObservers(): void {
  if (typeof MutationObserver === 'undefined') return;
  const site = currentSite();
  if (!site) return;
  if (!childObserver) {
    childObserver = new MutationObserver((records) => {
      if (!installed) return;
      const s = currentSite();
      if (!s) return;
      if (records.some((record) => mutationRelevant(record, s))) scheduleScan();
    });
    childObserver.observe(document.documentElement ?? document, {
      childList: true,
      subtree: true,
      // 仅 Unsplash 的 mutationRelevant 会消费属性变化（懒加载 src、翻译/水合后的 aria/title/href）。
      attributes: true,
      attributeFilter: ['src', 'srcset', 'data-src', 'aria-label', 'title', 'href', 'data-testid'],
    });
  }
  if (!themeObserver) {
    themeObserver = new MutationObserver(() => refreshThemes());
    const attrOpts: MutationObserverInit = {
      attributes: true,
      attributeFilter: ['class', 'style', 'data-theme'],
    };
    if (document.documentElement) themeObserver.observe(document.documentElement, attrOpts);
    if (document.body) themeObserver.observe(document.body, attrOpts);
  }
}

function stopObservers(): void {
  childObserver?.disconnect();
  childObserver = null;
  themeObserver?.disconnect();
  themeObserver = null;
  scanScheduled = false;
  if (scanTimer !== null) {
    clearTimeout(scanTimer);
    scanTimer = null;
  }
}

function applySettingsSync(): void {
  if (!installed) return;
  const site = currentSite();
  if (!site || !inlineSiteEnabled(settings, site)) {
    removeAllHandles();
    stopObservers();
    return;
  }
  ensureObservers();
  scanNow();
}

/** 设置变更回写（content/index 统一总线或单测直接调用）；同步移除/恢复已注入 DOM。 */
export function handleInlineStorageChange(
  changes: Record<string, StorageChangeLike>,
  area = 'local',
): void {
  if (area !== 'local') return;
  let touched = false;
  for (const key of INLINE_SETTING_KEYS) {
    if (!(key in changes)) continue;
    rawSettings[key] = changes[key]?.newValue;
    touched = true;
  }
  if (!touched) return;
  settings = inlineSettingsFrom(rawSettings);
  if (installed) applySettingsSync();
}

function onStorageChanged(
  changes: Record<string, chrome.storage.StorageChange>,
  area: string,
): void {
  handleInlineStorageChange(changes as Record<string, StorageChangeLike>, area);
}

function pruneHandles(): void {
  for (const handle of Array.from(liveHandles)) {
    if (!handle.host.isConnected || !handle.target.isConnected) {
      disposeHandle(handle);
    }
  }
}

function registerHandle(
  handle: InlineButtonHandle,
  key: string,
  cleanup?: () => void,
): void {
  targetHandles.set(handle.target, handle);
  liveHandles.add(handle);
  handleKeys.set(handle, key);
  if (cleanup) handleCleanups.set(handle, cleanup);
  // 鼠标/键盘焦点进入时即时刷新主题，避免切换主题后立刻悬停仍是旧色。
  const updateTheme = (): void => handle.setTheme(currentTheme(handle.site));
  handle.host.addEventListener('pointerenter', updateTheme);
  handle.host.addEventListener('focusin', updateTheme);
}

function removeStrayHostsIn(root: Element, keep?: Element): void {
  for (const host of Array.from(root.querySelectorAll(OWN_HOST))) {
    if (host !== keep) host.remove();
  }
}

/** key 变化（SPA 同节点换下一张照片/下一则笔记/虚拟列表复用）时重置已保存态并清掉旧令牌。 */
function resetHandleKey(handle: InlineButtonHandle, target: Element, key: string): boolean {
  if (handleKeys.get(handle) === key) return false;
  handle.setState('idle');
  handleKeys.set(handle, key);
  if (target.hasAttribute('data-fullfold-inline-target')) {
    target.removeAttribute('data-fullfold-inline-target');
  }
  return true;
}

/** 详情类按钮全页最多保留 1 个：scope 切换/离开详情时回收旧句柄与 scope 外残留宿主。 */
function removeDetailHandles(kind: InlineCaptureKind, keep?: InlineButtonHandle): void {
  for (const handle of Array.from(liveHandles)) {
    if (handle.kind !== kind || handle === keep) continue;
    disposeHandle(handle);
  }
  for (const host of Array.from(
    document.querySelectorAll(`${OWN_HOST}[data-fullfold-inline-kind="${kind}"]`),
  )) {
    if (keep && host === keep.host) continue;
    // keep 所在 scope 内的其余孤儿交给 removeStrayHostsIn；scope 外一律清掉。
    if (keep && keep.target.contains(host)) continue;
    host.remove();
  }
}

function savedToastFor(site: InlineSite): string {
  if (site === 'x') return t('已保存到 Fullfold');
  if (site === 'unsplash') return t('已保存无裁切原图');
  if (site === 'pinterest') return t('已保存原图到 Fullfold');
  if (site === 'bilibili') return t('已登记视频信息与封面到 Fullfold（视频未下载）');
  return t('已剪藏到 Fullfold');
}

function errorToastDetail(result: ActionResult): string {
  if (result.detail) return result.detail;
  if (result.message) return result.message;
  if (result.outcome === 'unknown') return t('桌面端没有确认保存结果，请稍后重试。');
  return t('保存失败，请重试');
}

async function triggerInlineCapture(handle: InlineButtonHandle): Promise<void> {
  if (handle.state() === 'busy') return;
  if (handle.state() === 'saved') {
    showToast(t('已在库中，未重复保存'), { durationMs: 2400 });
    return;
  }
  const target = handle.target;
  if (!target.isConnected) {
    showToast(t('页面内容已变化，请刷新页面后重试。'), {
      error: true,
      durationMs: 4800,
      closable: true,
    });
    return;
  }
  const pageUrl = currentUrl();
  const preview = handle.kind === 'x-tweet' ? xArticlePreview(target, pageUrl) : null;
  handle.host.toggleAttribute('data-ff-article', !!preview);
  const progress = preview ? showToast(t('正在剪藏全文'), { durationMs: 0 }) : null;
  const token = `ff-${Date.now().toString(36)}-${(++tokenSeq).toString(36)}`;
  target.setAttribute('data-fullfold-inline-target', token);
  handle.setState('busy');
  handle.setVisible(true);
  handle.setTheme(currentTheme(handle.site));
  // 目标 key 或令牌已经切换（SPA 下一张照片 / 下一则笔记 / 虚拟列表复用）时，旧回包不得串到新目标。
  const keyAtStart = handleKeys.get(handle);
  const ownsRequest = (): boolean =>
    target.getAttribute('data-fullfold-inline-target') === token &&
    (keyAtStart === undefined || handleKeys.get(handle) === keyAtStart);
  let keepBusyOnCorner = false;
  try {
    const sent = await withHardTimeout<ActionResult | undefined>(
      () =>
        chrome.runtime.sendMessage({
          type: MSG_INLINE_CAPTURE,
          site: handle.site,
          kind: handle.kind,
          token,
          pageUrl,
          ...(preview ? { xArticleUrl: preview.url ?? '' } : {}),
          pageTitle: document.title,
        }) as Promise<ActionResult | undefined>,
      preview ? 90_000 : SAVE_REQUEST_TIMEOUT_MS,
    );
    if (!ownsRequest()) return;
    if (sent.timedOut) {
      handle.setState('idle');
      showToast(t('这次保存等待超时，桌面端可能正忙。稍等几秒后可以重试。'), {
        error: true,
        durationMs: 4800,
        closable: true,
      });
      return;
    }
    const result = sent.value;
    if (!result || typeof result !== 'object') {
      handle.setState('idle');
      showToast(t('保存失败，请重试'), { error: true, durationMs: 4800, closable: true });
      return;
    }
    if (result.ok && (result.outcome === 'saved' || result.outcome === 'exists')) {
      handle.setState('saved');
      if (preview) {
        setTimeout(() => {
          if (handleKeys.get(handle) === keyAtStart && handle.state() === 'saved') handle.setState('idle');
        }, 1800);
      }
      if (handle.variant === 'corner') {
        // 已保存态短暂保持可见，再回落为悬停显示。
        keepBusyOnCorner = true;
        setTimeout(() => {
          if (handle.state() === 'saved' && handle.host.isConnected) handle.setVisible(false);
        }, 1600);
      }
      if (result.outcome === 'exists') {
        showToast(t('已在库中，未重复保存'), { durationMs: 2600 });
      } else {
        const extra = result.degraded && result.note ? ` ${result.note}` : '';
        showToast(`${savedToastFor(handle.site)}${extra}`, { durationMs: 2600 });
      }
      return;
    }
    if (result.ok && result.outcome === 'queued') {
      handle.setState('idle');
      showToast(t('已暂存，打开 Fullfold 后自动存入'), {
        durationMs: 3200,
        closable: true,
      });
      return;
    }
    handle.setState('idle');
    showToast(errorToastDetail(result), { error: true, durationMs: 4800, closable: true });
  } catch (error) {
    if (!ownsRequest()) return;
    handle.setState('idle');
    const kind = classifyCaptureError(error);
    const message =
      kind === 'context'
        ? t('插件刚更新或重载过，请刷新页面后重试。')
        : kind === 'port-closed'
          ? t('与后台的连接中断，请稍后重试；若仍失败请刷新页面。')
          : t('保存失败，请重试');
    showToast(message, { error: true, durationMs: 4800, closable: true });
  } finally {
    progress?.close();
    const ownsMarker = target.getAttribute('data-fullfold-inline-target') === token;
    if (ownsMarker) target.removeAttribute('data-fullfold-inline-target');
    if (ownsMarker && handle.state() === 'busy') handle.setState('idle');
    if (!keepBusyOnCorner && handle.host.isConnected && handle.variant === 'corner') {
      // 悬停移开后由卡片监听决定；错误/取消时若指针已离开，隐藏角标。
      if (!handle.host.parentElement?.matches(':hover')) handle.setVisible(false);
    }
  }
}

/* ------------------------------------------------------------------ */
/* X                                                                   */
/* ------------------------------------------------------------------ */

function findXTweetElements(doc: Document): Element[] {
  const root =
    doc.querySelector('[data-testid="primaryColumn"]') ??
    doc.querySelector('[class*="timeline-max-width"]') ??
    doc.querySelector('main') ??
    doc;
  const primary = Array.from(
    root.querySelectorAll('[data-testid="tweet"], [role="article"], article'),
  );
  const raw =
    primary.length > 0
      ? primary
      : Array.from(root.querySelectorAll('[data-navigation-stop]'));
  const candidates = raw.filter((el) => {
    if (el.closest(X_SIDEBAR_SELECTOR) || el.closest(X_TRANSLATION_SELECTOR)) return false;
    if (!el.querySelector('[data-testid="tweetText"], [data-testid="User-Name"], time[datetime], a[href*="/status/"]')) {
      return false;
    }
    return true;
  });
  return candidates.filter(
    (el) => !candidates.some((other) => other !== el && other.contains(el)),
  );
}

function isXQuoteControl(el: Element, article: Element): boolean {
  const quote = el.closest(X_QUOTE_SELECTOR);
  return Boolean(quote && article.contains(quote));
}

const X_BOOKMARK_CONTROL_SELECTOR = 'button, [role="button"]';

function isXBookmarkLabel(label: string | null | undefined): boolean {
  return X_BOOKMARK_LABEL_RE.test((label ?? '').replace(/\s+/g, ' ').trim());
}

function isXBookmarkIconControl(el: Element): boolean {
  for (const icon of Array.from(el.querySelectorAll('use'))) {
    const href = icon.getAttribute('href') ?? icon.getAttribute('xlink:href') ?? '';
    if (/bookmark/i.test(href)) return true;
  }
  return false;
}

function xBookmarkAllowed(el: Element, article: Element): boolean {
  if (!article.contains(el)) return false;
  if (isXQuoteControl(el, article)) return false;
  if (el.closest(X_SIDEBAR_SELECTOR) || el.closest(X_TRANSLATION_SELECTOR)) return false;
  return true;
}

function findXBookmark(article: Element): Element | null {
  // 旧版 testid 与精确 aria-label 优先，保持既有行为。
  for (const selector of X_BOOKMARK_SELECTORS) {
    for (const el of Array.from(article.querySelectorAll(selector))) {
      if (!xBookmarkAllowed(el, article)) continue;
      return el;
    }
  }
  // 新版计数 aria-label（`N 次加入书签。加入书签`）与其它语言：按语义关键字匹配按钮。
  for (const el of Array.from(article.querySelectorAll(`${X_BOOKMARK_CONTROL_SELECTOR}[aria-label]`))) {
    if (!xBookmarkAllowed(el, article)) continue;
    if (isXBookmarkLabel(el.getAttribute('aria-label'))) return el;
  }
  // 语言无关兜底：书签按钮内的图标（use href 含 bookmark）。
  for (const icon of Array.from(article.querySelectorAll('use'))) {
    const href = icon.getAttribute('href') ?? icon.getAttribute('xlink:href') ?? '';
    if (!/bookmark/i.test(href)) continue;
    const control = icon.closest(X_BOOKMARK_CONTROL_SELECTOR);
    if (!control || !xBookmarkAllowed(control, article)) continue;
    if (isXBookmarkIconControl(control)) return control;
  }
  return null;
}

interface XActionPlacement {
  parent: Element;
  slot: Element;
  bookmarkBox: Element | null;
}

function hasOtherXControl(row: Element, branch: Element): boolean {
  return Array.from(row.children).some((other) => other !== branch &&
    (other.matches('button,[role="button"]') || other.querySelector('button,[role="button"]')));
}

/**
 * 从书签向上找到真正横排的动作栏（新版评论/信息流没有 role=group，书签还包在
 * display:contents 与块级槽里）。返回要插入的横排容器、容器内的书签分支和书签所在盒，
 * 宿主必须插在横排容器里该分支之前，不能塞进无盒/块级槽。
 */
function xBookmarkPlacement(article: Element, bookmark: Element): XActionPlacement | null {
  let branch: Element = bookmark;
  let bookmarkBox: Element | null = null;
  let parent: Element | null = bookmark.parentElement;
  while (parent && (parent === article || article.contains(parent))) {
    const style = getComputedStyle(parent);
    if (style.display === 'contents') {
      branch = parent;
      parent = parent.parentElement;
      continue;
    }
    if (!bookmarkBox) bookmarkBox = parent;
    const horizontal =
      (style.display.includes('flex') && !style.flexDirection.startsWith('column')) ||
      (parent.classList.contains('flex') && !parent.classList.contains('flex-col'));
    if ((horizontal && hasOtherXControl(parent, branch)) ||
        parent.matches('[role="group"]')) {
      return { parent, slot: branch, bookmarkBox };
    }
    branch = parent;
    parent = parent.parentElement;
  }
  const fallback = bookmark.parentElement;
  if (!fallback) return null;
  return { parent: fallback, slot: bookmark, bookmarkBox: bookmarkBox ?? fallback };
}

function mountXHandle(host: HTMLElement, article: Element, bookmark: Element): void {
  const placement = xBookmarkPlacement(article, bookmark);
  if (placement) mountBeforeControl(host, placement.parent, placement.slot);
  else if (host.parentElement !== article) article.append(host);
  ensureXBookmarkRow(placement?.bookmarkBox ?? null);
}

// 旧正式版要求紧邻书签或下载按钮。Dev 排在它之前，避免两版每帧轮流移动。
function mountBeforeControl(host: HTMLElement, parent: Element, control: Element | null): void {
  const previous = control ? control.previousElementSibling : parent.lastElementChild;
  const before = DEV_INLINE && previous?.matches(RELEASE_HOST) ? previous : control;
  if (host !== before && (host.parentElement !== parent || host.nextElementSibling !== before)) {
    parent.insertBefore(host, before);
  }
}

function createXHandle(article: Element, bookmark: Element): void {
  const site: InlineSite = 'x';
  const kind: InlineCaptureKind = 'x-tweet';
  const handle = createInlineButton({
    site,
    kind,
    variant: inlineVariantFor(site, kind),
    target: article,
    theme: currentTheme(site),
    onClick: (h) => triggerInlineCapture(h),
  });
  mountXHandle(handle.host, article, bookmark);
  registerHandle(handle, xTweetDomKey(article, currentUrl()));
}

function scanX(): void {
  const theme = currentTheme('x');
  for (const article of findXTweetElements(document)) {
    const bookmark = findXBookmark(article);
    const existing = targetHandles.get(article);
    if (!bookmark) {
      if (existing) disposeHandle(existing);
      continue;
    }
    if (existing && existing.host.isConnected) {
      removeStrayHostsIn(article, existing.host);
      mountXHandle(existing.host, article, bookmark);
      const key = xTweetDomKey(article, currentUrl());
      resetHandleKey(existing, article, key);
      existing.setTheme(theme);
      continue;
    }
    if (existing) disposeHandle(existing);
    removeStrayHostsIn(article);
    createXHandle(article, bookmark);
  }
  pruneXBookmarkRows();
}

/* ------------------------------------------------------------------ */
/* Unsplash                                                            */
/* ------------------------------------------------------------------ */

/** 取 URL 里的照片 ID（兼容 slug 尾缀与 /zh/、/premium_photo/ 前缀）。 */
function unsplashPhotoIdFromUrl(raw: string, base = 'https://unsplash.com'): string | null {
  try {
    const u = new URL(raw, base);
    const match =
      u.pathname.match(/\/(?:photos|premium_photos?|premium_vectors?)\/([^/?#]+)/i) ??
      u.pathname.match(/(?:^|\/)premium_(?:photo|vector)(?:s)?[-_]([^/?#]+)/i);
    if (!match?.[1]) return null;
    const segment = decodeURIComponent(match[1]);
    // Unsplash 照片 ID 固定 11 位且本身可能含连字符（如 OUtc-eJ9fHw）；先匹配尾部 11 位，
    // 再兼容旧测试/短 ID，避免把整段 slug 误当作品 ID。
    if (/^[A-Za-z0-9_-]{11}$/.test(segment)) return segment;
    const tail =
      segment.match(/-([A-Za-z0-9_-]{11})$/)?.[1] ??
      segment.match(/-([A-Za-z0-9_-]{6,})$/)?.[1];
    return tail ?? segment;
  } catch {
    return null;
  }
}

const UNSPLASH_CARD_MARKER_SELECTOR =
  '[data-testid="asset-grid-masonry-figure"], [data-testid="asset-grid-masonry-img"], ' +
  '[data-masonryposition], [data-testid*="related"], [data-testid*="sponsored"], [class*="sponsored"]';

/** 是否作品主图：排除头像/占位/广告/卡片，以及指向别的照片页的缩略图链接。 */
function isUnsplashWorkImage(img: Element, pageUrl: string): boolean {
  if (img.closest('header, nav, footer, [role="navigation"], a[href^="/@"]')) return false;
  if (img.closest(UNSPLASH_CARD_MARKER_SELECTOR)) return false;
  const pictureSource = img.closest('picture')?.querySelector('source[srcset], source[data-srcset]');
  const raw =
    `${img.getAttribute('src') ?? ''} ${img.getAttribute('srcset') ?? ''} ${img.getAttribute('data-src') ?? ''} ` +
    `${pictureSource?.getAttribute('srcset') ?? ''} ${pictureSource?.getAttribute('data-srcset') ?? ''}`;
  if (!/(images\.unsplash\.com|plus\.unsplash\.com)/i.test(raw)) return false;
  if (/profile-|placeholder|avatar/i.test(raw)) return false;
  const link = img.closest('a[href*="/photos/"], a[href*="/premium_photo"], a[href*="/premium_vector"]');
  if (link) {
    const href = link.getAttribute('href') ?? '';
    const linkedId = unsplashPhotoIdFromUrl(href, pageUrl);
    const currentId = unsplashPhotoIdFromUrl(pageUrl);
    if (linkedId && currentId ? linkedId !== currentId : /\/(?:photos|premium_photo|premium_vector)/i.test(href)) return false;
  }
  return true;
}

function hasUnsplashWorkImage(root: Element, pageUrl: string): boolean {
  return Array.from(root.querySelectorAll('img')).some((img) =>
    isUnsplashWorkImage(img, pageUrl),
  );
}

/**
 * 只认真正的照片容器：含作品图的 photo-modal/dialog，或含当前主图的 photos-route / main。
 * 照片详情 DOM 尚未水合时返回 null，绝不退回 body/header/搜索列表提前注入。
 */
function unsplashPhotoScope(doc: Document, pageUrl: string): Element | null {
  for (const modal of Array.from(
    doc.querySelectorAll('dialog[open], [aria-modal="true"], [data-testid="photo-modal"], [role="dialog"], .photo-modal'),
  )) {
    if (modal.closest('[hidden], [aria-hidden="true"]')) continue;
    if (hasUnsplashWorkImage(modal, pageUrl) && findUnsplashPlacement(modal, pageUrl)) return modal;
  }
  for (const route of Array.from(doc.querySelectorAll('[data-testid="photos-route"]'))) {
    if (hasUnsplashWorkImage(route, pageUrl)) return route;
  }
  const main = doc.querySelector('main');
  if (main && hasUnsplashWorkImage(main, pageUrl)) return main;
  return null;
}

type UnsplashActionRole = 'download' | 'download-size' | 'bookmark' | 'collection' | 'edit';

/** 顶部站点导航 / 页脚 / 相关推荐与瀑布流卡片里的下载链接绝不能当详情页主按钮锚点。 */
const UNSPLASH_NON_ACTION_SELECTOR =
  'nav, [role="navigation"], footer, aside, figure, ' +
  '[data-testid*="asset-grid" i], [data-testid*="related" i], [data-testid*="sponsored" i], ' +
  '[class*="sponsored" i], [data-masonryposition], [class*="masonry" i]';

const UNSPLASH_LEGACY_ANCHOR_SELECTOR =
  'button[data-act="down"], button.download, button[title*="Download" i], a[href*="/download"], [data-testid*="download" i]';

const UNSPLASH_DOWNLOAD_RE =
  /(?:\bdownload\b|下载|下載|ダウンロード|다운로드|t[ée]l[ée]charger|descargar|herunterladen|scaricare|baixar|скачать|unduh)/i;
const UNSPLASH_BOOKMARK_RE =
  /(?:\bbookmark\b|\bsave\b|收藏|书签|書籤|ブックマーク|북마크|guardar|enregistrer|merken|salvare|speichern|salvar|сохранить)/i;
const UNSPLASH_COLLECTION_RE =
  /(?:add\s+to\s+collection|\bcollection\b|收藏夹|收藏夾|添加到收藏|加入收藏|コレクション|컬렉션|colecci[óo]n|sammlung)/i;
const UNSPLASH_EDIT_RE =
  /(?:edit\s+(?:image|photo)|编辑图像|编辑图片|編輯圖像|編輯圖片|modifier|editar|bearbeiten|modifica|rediger|編集|편집|изменить)/i;

function unsplashControlText(el: Element): string {
  const parts: string[] = [];
  const push = (value: string | null | undefined): void => {
    const text = (value ?? '').replace(/\s+/g, ' ').trim();
    if (text && !parts.includes(text)) parts.push(text);
  };
  push(el.getAttribute('aria-label'));
  push(el.getAttribute('title'));
  push(el.getAttribute('data-testid'));
  push(el.getAttribute('data-act'));
  push(el.getAttribute('href'));
  push(el.textContent);
  const labelled = el.querySelector('svg title, [aria-label], [title], [data-testid]');
  if (labelled) {
    push(labelled.getAttribute('aria-label'));
    push(labelled.getAttribute('title'));
    push(labelled.getAttribute('data-testid'));
    push(labelled.textContent);
  }
  return parts.join(' | ');
}

function isUnsplashDownloadHistoryControl(el: Element): boolean {
  const raw = unsplashControlText(el);
  return /(?:download\s*history|history.{0,12}download|(?:下载|下載).{0,6}(?:历史|記錄|记录)|(?:历史|记录).{0,6}(?:下载|下載)|ダウンロード履歴|다운로드\s*(?:기록|내역)|historial.{0,12}descarga|historique.{0,12}t[ée]l[ée]chargement)/i.test(
    raw,
  );
}

function isUnsplashDownloadSizeControl(el: Element): boolean {
  const raw = unsplashControlText(el);
  return (
    /(?:choose|select|pick).{0,16}download|download.{0,16}(?:size|quality|resolution)/i.test(raw) ||
    /(?:下载|下載).{0,8}(?:尺寸|大小|质量|品質|分辨率|解析度)/.test(raw) ||
    /(?:尺寸|大小|质量|品質).{0,8}(?:下载|下載)/.test(raw) ||
    /(?:ダウンロード).{0,6}(?:サイズ|画質)|(?:サイズ|画質).{0,6}ダウンロード/.test(raw) ||
    /(?:다운로드).{0,6}(?:크기|품질)|(?:크기|품질).{0,6}다운로드/.test(raw) ||
    /(?:tama(?:ñ|n)o|taille|gr[öo](?:ß|ss)e|dimensione|tamanho|размер).{0,16}(?:descarga|t[ée]l[ée]chargement|download|herunterladen|scarica|baixar|скач)/i.test(
      raw,
    )
  );
}

function unsplashActionRole(el: Element): UnsplashActionRole | null {
  if (isUnsplashDownloadHistoryControl(el)) return null;
  if (isUnsplashDownloadSizeControl(el)) return 'download-size';
  const raw = unsplashControlText(el);
  const testid = el.getAttribute('data-testid') ?? '';
  const href = el.getAttribute('href') ?? '';
  if (
    el.matches('button[data-act="down"], button.download') ||
    /download/i.test(testid) ||
    /\/download(?:[?#/]|$)/i.test(href) ||
    UNSPLASH_DOWNLOAD_RE.test(raw)
  ) {
    return 'download';
  }
  if (UNSPLASH_EDIT_RE.test(raw)) return 'edit';
  if (UNSPLASH_COLLECTION_RE.test(raw)) return 'collection';
  if (UNSPLASH_BOOKMARK_RE.test(raw)) return 'bookmark';
  return null;
}

function unsplashHrefPhotoIdMatches(href: string, pageUrl: string): boolean | null {
  const hrefId = unsplashPhotoIdFromUrl(href, pageUrl);
  const pageId = unsplashPhotoIdFromUrl(pageUrl);
  if (!hrefId || !pageId) return null;
  return hrefId === pageId;
}

function unsplashActionControls(scope: Element): Element[] {
  return Array.from(scope.querySelectorAll('button, a[href], [role="button"]')).filter(
    (el) => !el.closest(UNSPLASH_NON_ACTION_SELECTOR),
  );
}

interface UnsplashActionRow {
  row: Element;
  controls: Element[];
  sizeTrigger: Element | null;
  editControl: Element | null;
}

/** 找屋顶式照片动作排：同时包含收藏/编辑/下载等多个动作的最近公共容器（不是站点 header/body）。 */
function findUnsplashActionRow(
  scope: Element,
  controls: Element[],
  roles: Map<Element, UnsplashActionRole | null>,
): UnsplashActionRow | null {
  const actionControls = controls.filter((el) => roles.get(el));
  const candidates = new Map<Element, number>();
  for (const control of actionControls) {
    let cur = control.parentElement;
    let depth = 1;
    while (cur && cur !== scope && depth <= 7) {
      if (!candidates.has(cur)) candidates.set(cur, depth);
      cur = cur.parentElement;
      depth += 1;
    }
  }
  let best: { row: Element; score: number } | null = null;
  for (const [candidate, depth] of candidates) {
    if (
      candidate.matches(
        'body, html, main, [data-testid="photos-route"], dialog, [aria-modal="true"], [role="dialog"], .photo-modal, [data-testid="photo-modal"], nav, footer, aside',
      )
    ) {
      continue;
    }
    if (candidate.querySelector('nav, footer')) continue;
    const inside = controls.filter((el) => candidate.contains(el));
    const roleSet = new Set<UnsplashActionRole>();
    for (const el of inside) {
      const role = roles.get(el);
      if (role) roleSet.add(role);
    }
    const companion =
      roleSet.has('bookmark') || roleSet.has('collection') || roleSet.has('edit');
    if (!companion || roleSet.size < 2) continue;
    const interactiveCount = candidate.querySelectorAll('button, a[href], [role="button"]').length;
    let score =
      roleSet.size * 10 +
      (roleSet.has('download') ? 20 : 0) +
      (roleSet.has('download-size') ? 8 : 0) -
      interactiveCount * 0.5 -
      depth * 2;
    if (score > (best?.score ?? -Infinity)) best = { row: candidate, score };
  }
  let row: Element | null = best?.row ?? null;
  if (!row) {
    // 兼容旧版动作排容器（.tools / photo-actions），但必须先排除导航、页脚与卡片。
    for (const known of Array.from(scope.querySelectorAll('.tools, [data-testid="photo-actions"]'))) {
      if (known.closest(UNSPLASH_NON_ACTION_SELECTOR)) continue;
      if (!known.querySelector('button, a[href], [role="button"]')) continue;
      row = known;
      break;
    }
  }
  if (!row) return null;
  const rowControls = controls.filter((el) => row.contains(el));
  return {
    row,
    controls: rowControls,
    sizeTrigger: rowControls.find((el) => roles.get(el) === 'download-size') ?? null,
    editControl: rowControls.find((el) => roles.get(el) === 'edit') ?? null,
  };
}

function pickUnsplashDownloadControl(
  controls: Element[],
  roles: Map<Element, UnsplashActionRole | null>,
  row: Element | null,
  pageUrl: string,
): Element | null {
  let best: { el: Element; score: number } | null = null;
  for (const el of controls) {
    if (roles.get(el) !== 'download') continue;
    const href = el.getAttribute('href') ?? '';
    if (/\/download(?:[?#/]|$)/i.test(href)) {
      // 相关照片卡片的 /photos/<other-id>/download 不得误当当前主图下载按钮。
      if (unsplashHrefPhotoIdMatches(href, pageUrl) === false) continue;
    }
    let score = 100;
    if (el.matches(UNSPLASH_LEGACY_ANCHOR_SELECTOR)) score += 20;
    if (/\/download(?:[?#/]|$)/i.test(href)) {
      const matched = unsplashHrefPhotoIdMatches(href, pageUrl);
      score += matched === true ? 40 : matched === null ? 5 : -120;
    }
    if (el.getAttribute('data-act') === 'down' || el.classList.contains('download')) score += 15;
    if (row && row.contains(el)) score += 30;
    try {
      const rect = el.getBoundingClientRect();
      if (rect.height > 0) {
        if (rect.top >= 0 && rect.top < 360) score += 15;
        else if (rect.top > 900) score -= 15;
      }
    } catch {
      // 非真实布局环境（jsdom）没有几何信息，按 DOM 结构与语义排序即可。
    }
    if (!best || score > best.score) best = { el, score };
  }
  return best?.el ?? null;
}

interface UnsplashPlacement {
  row: Element | null;
  anchor: Element | null;
  before: Element | null;
  appendTo: Element | null;
  afterEdit?: Element;
}

function findUnsplashPlacement(scope: Element, pageUrl: string): UnsplashPlacement | null {
  const controls = unsplashActionControls(scope);
  const roles = new Map<Element, UnsplashActionRole | null>();
  for (const el of controls) roles.set(el, unsplashActionRole(el));
  const rowInfo = findUnsplashActionRow(scope, controls, roles);
  const row = rowInfo?.row ?? null;
  const anchor = pickUnsplashDownloadControl(controls, roles, row, pageUrl);
  if (anchor) return { row, anchor, before: anchor, appendTo: null };
  if (!rowInfo) return null;
  // 下载按钮只有图标（无文案/aria/title/testid/href）：借助同一操作排里的尺寸下拉或编辑按钮。
  if (rowInfo.sizeTrigger) {
    let prev: Element | null = rowInfo.sizeTrigger.previousElementSibling;
    while (prev && !prev.matches('button, a[href], [role="button"]')) {
      if (prev.querySelector('button, a[href], [role="button"]')) break;
      prev = prev.previousElementSibling;
    }
    if (prev) {
      const prevRole = roles.get(prev);
      if (!prevRole || prevRole === 'download' || prevRole === 'download-size') {
        return { row, anchor: null, before: prev, appendTo: null };
      }
    }
    return { row, anchor: null, before: rowInfo.sizeTrigger, appendTo: null };
  }
  if (rowInfo.editControl) {
    return { row, anchor: null, before: null, appendTo: null, afterEdit: rowInfo.editControl };
  }
  return { row, anchor: null, before: null, appendTo: rowInfo.row };
}

function mountUnsplashDetailHost(host: HTMLElement, placement: UnsplashPlacement): void {
  // 图标无语义时，旧版从编辑按钮向右找插入点，正式版应紧跟编辑按钮。
  const edit = placement.afterEdit;
  if (edit?.parentElement) {
    const next = edit.nextElementSibling;
    const after = DEV_INLINE && next?.matches(RELEASE_HOST) ? next : edit;
    if (host.previousElementSibling !== after) after.after(host);
    return;
  }
  const control = placement.anchor ?? placement.before;
  const parent = control?.parentElement ?? placement.appendTo ?? placement.row;
  if (parent) mountBeforeControl(host, parent, control);
}

function ensureCardRelative(card: Element): void {
  const el = card as HTMLElement;
  let position = '';
  try {
    position = typeof window !== 'undefined' ? window.getComputedStyle(card).position : '';
  } catch {
    position = '';
  }
  if (position && position !== 'static') return;
  if (el.style.position && el.style.position !== 'static') return;
  if (card.hasAttribute(CARD_ATTR)) {
    // React 重写 style 后属性仍在：按原记录恢复 relative，不覆盖原位置值。
    el.style.position = 'relative';
    return;
  }
  card.setAttribute(CARD_ATTR, '1');
  card.setAttribute(PREV_POS, el.style.position || '');
  el.style.position = 'relative';
}

function isUnsplashCardFigure(fig: Element): boolean {
  if (fig.closest('header, nav, footer')) return false;
  if (
    fig.closest(
      '[data-testid*="sponsored"], [data-testid*="related"], [class*="sponsored"], [data-testid="photo-modal"]',
    )
  ) {
    return false;
  }
  if (!fig.querySelector('a[href*="/photos/"]')) return false;
  return Array.from(fig.querySelectorAll('img')).some((img) => {
    const raw = `${img.getAttribute('src') ?? ''} ${img.getAttribute('srcset') ?? ''} ${img.getAttribute('data-src') ?? ''}`;
    return /images\.unsplash\.com|plus\.unsplash\.com/i.test(raw) && !/profile-/i.test(raw);
  });
}

function attachCornerBehaviour(handle: InlineButtonHandle, card: Element): () => void {
  handle.setVisible(false);
  let hovered = false;
  const show = (): void => {
    hovered = true;
    handle.setVisible(true);
  };
  const hide = (): void => {
    hovered = false;
    if (handle.state() !== 'busy') handle.setVisible(false);
  };
  const onFocusIn = (): void => handle.setVisible(true);
  const onFocusOut = (event: Event): void => {
    const next = (event as FocusEvent).relatedTarget as Node | null;
    if (!next || !card.contains(next)) {
      if (handle.state() !== 'busy') handle.setVisible(false);
    }
  };
  const onButtonFocus = (): void => handle.setVisible(true);
  const onButtonBlur = (): void => {
    if (!hovered && handle.state() !== 'busy') handle.setVisible(false);
  };
  card.addEventListener('mouseenter', show);
  card.addEventListener('pointerenter', show);
  card.addEventListener('mouseleave', hide);
  card.addEventListener('pointerleave', hide);
  card.addEventListener('focusin', onFocusIn);
  card.addEventListener('focusout', onFocusOut);
  handle.button.addEventListener('focus', onButtonFocus);
  handle.button.addEventListener('blur', onButtonBlur);
  return () => {
    card.removeEventListener('mouseenter', show);
    card.removeEventListener('pointerenter', show);
    card.removeEventListener('mouseleave', hide);
    card.removeEventListener('pointerleave', hide);
    card.removeEventListener('focusin', onFocusIn);
    card.removeEventListener('focusout', onFocusOut);
    handle.button.removeEventListener('focus', onButtonFocus);
    handle.button.removeEventListener('blur', onButtonBlur);
    restoreCard(card as HTMLElement);
  };
}

function createCornerHandle(
  target: Element,
  site: InlineSite,
  kind: InlineCaptureKind,
  key: string,
): void {
  const handle = createInlineButton({
    site,
    kind,
    variant: inlineVariantFor(site, kind),
    target,
    theme: currentTheme(site),
    onClick: (h) => triggerInlineCapture(h),
  });
  ensureCardRelative(target);
  target.insertBefore(handle.host, target.firstChild);
  const cleanup = attachCornerBehaviour(handle, target);
  registerHandle(handle, key, cleanup);
}

function createUnsplashDetailHandle(
  scope: Element,
  placement: UnsplashPlacement,
  key: string,
): void {
  const site: InlineSite = 'unsplash';
  const kind: InlineCaptureKind = 'unsplash-photo';
  const handle = createInlineButton({
    site,
    kind,
    variant: inlineVariantFor(site, kind),
    target: scope,
    theme: currentTheme(site),
    onClick: (h) => triggerInlineCapture(h),
  });
  mountUnsplashDetailHost(handle.host, placement);
  registerHandle(handle, key);
}

function unsplashPhotoKey(): string {
  return `photo:${currentUrl().split('#')[0]}`;
}

function scanUnsplash(): void {
  const kind = unsplashPageKind(currentUrl());
  if (!kind) {
    removeDetailHandles('unsplash-photo');
    return;
  }
  const theme = currentTheme('unsplash');
  if (kind === 'photo') {
    const pageUrl = currentUrl();
    const scope = unsplashPhotoScope(document, pageUrl);
    if (!scope) {
      // 真实照片容器尚未出现：不向 body/header/搜索列表兜底注入。
      removeDetailHandles('unsplash-photo');
      return;
    }
    const key = unsplashPhotoKey();
    const placement = findUnsplashPlacement(scope, pageUrl);
    if (!placement) {
      removeDetailHandles('unsplash-photo');
      return;
    }
    const existing = targetHandles.get(scope);
    if (existing && existing.kind === 'unsplash-photo' && existing.host.isConnected) {
      removeDetailHandles('unsplash-photo', existing);
      removeStrayHostsIn(scope, existing.host);
      resetHandleKey(existing, scope, key);
      existing.setTheme(theme);
      // 水合/React 重渲染后锚点或动作排可能换位置：已有 host 也要跟随到新锚点，避免残留旧处。
      mountUnsplashDetailHost(existing.host, placement);
    } else {
      if (existing) disposeHandle(existing);
      removeDetailHandles('unsplash-photo');
      removeStrayHostsIn(scope);
      // 动作排/下载锚点尚未水合时继续等待 MutationObserver 重扫，绝不向 header 或 scope 首尾乱塞。
      createUnsplashDetailHandle(scope, placement, key);
    }
    return;
  }
  // 图集 / 合集：详情按钮不应残留；逐卡注入并复核 relative 定位。
  removeDetailHandles('unsplash-photo');
  for (const fig of Array.from(document.querySelectorAll(X_UNSPLASH_CARD_SELECTOR))) {
    const existing = targetHandles.get(fig);
    if (!isUnsplashCardFigure(fig)) {
      if (existing) disposeHandle(existing);
      continue;
    }
    if (existing && existing.host.isConnected) {
      removeStrayHostsIn(fig, existing.host);
      ensureCardRelative(fig);
      const key = cardDomKey(fig, currentUrl());
      resetHandleKey(existing, fig, key);
      existing.setTheme(theme);
      continue;
    }
    if (existing) disposeHandle(existing);
    removeStrayHostsIn(fig);
    createCornerHandle(fig, 'unsplash', 'unsplash-card', cardDomKey(fig, currentUrl()));
  }
}

/* ------------------------------------------------------------------ */
/* 小红书                                                               */
/* ------------------------------------------------------------------ */

function xhsNoteIdFromPageUrl(url: string): string | null {
  try {
    const match = new URL(url).pathname.match(
      /\/(?:explore|discovery\/item)\/([0-9a-f]{16,32})|\/user\/profile\/[^/]+\/([0-9a-f]{16,32})/i,
    );
    return match ? match[1] || match[2] || null : null;
  } catch {
    return null;
  }
}

function xhsNoteScope(doc: Document): Element | null {
  return (
    doc.querySelector('#noteContainer .note-container') ??
    doc.querySelector('.note-detail-mask .note-container') ??
    doc.querySelector('#noteContainer') ??
    doc.querySelector('.note-container, .note-detail-mask, .note-detail')
  );
}

function findXhsFavorite(scope: Element): Element | null {
  for (const selector of XHS_FAVORITE_SELECTORS) {
    for (const el of Array.from(scope.querySelectorAll(selector))) {
      if (el.closest('.feeds-container, .note-item, #note-comments')) continue;
      return el;
    }
  }
  return null;
}

function createXhsDetailHandle(scope: Element, noteId: string): void {
  const site: InlineSite = 'xiaohongshu';
  const kind: InlineCaptureKind = 'xhs-note';
  const favorite = findXhsFavorite(scope);
  const handle = createInlineButton({
    site,
    kind,
    variant: inlineVariantFor(site, kind),
    target: scope,
    theme: currentTheme(site),
    onClick: (h) => triggerInlineCapture(h),
  });
  if (favorite) {
    const item =
      favorite.closest('.collect-wrapper, .interact-item, .engage-item') ?? favorite;
    if (item.parentElement) item.parentElement.insertBefore(handle.host, item.nextSibling);
    else item.append(handle.host);
  } else {
    let bar: Element | null = null;
    for (const selector of XHS_ACTION_BAR_SELECTORS) {
      bar = scope.querySelector(selector) ?? document.querySelector(selector);
      if (bar) break;
    }
    if (bar) bar.append(handle.host);
    else scope.append(handle.host);
  }
  registerHandle(handle, `note:${noteId}`);
}

function isXhsCard(card: Element): boolean {
  if (card.closest('.note-detail-mask, .note-container, #note-comments, .recommend-container')) {
    return false;
  }
  if (!card.querySelector('a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"]')) {
    return false;
  }
  return Boolean(card.querySelector('img[src], img[data-src], img[data-srcset]'));
}

function scanXhs(): void {
  const theme = currentTheme('xiaohongshu');
  const noteId = xhsNoteIdFromPageUrl(currentUrl());
  const scope = noteId ? xhsNoteScope(document) : null;
  if (noteId && scope) {
    const key = `note:${noteId}`;
    const existing = targetHandles.get(scope);
    if (existing && existing.kind === 'xhs-note' && existing.host.isConnected) {
      removeDetailHandles('xhs-note', existing);
      removeStrayHostsIn(scope, existing.host);
      resetHandleKey(existing, scope, key);
      existing.setTheme(theme);
    } else {
      if (existing) disposeHandle(existing);
      removeDetailHandles('xhs-note');
      removeStrayHostsIn(scope);
      createXhsDetailHandle(scope, noteId);
    }
  } else {
    // 非笔记详情或容器未就绪：清掉旧详情按钮，避免上一则笔记按钮残留。
    removeDetailHandles('xhs-note');
  }
  // 列表/瀑布流卡片始终注入（详情弹层打开时底页卡片返回后仍可用）。
  const rawCards = Array.from(document.querySelectorAll(XHS_CARD_SELECTOR));
  for (const card of rawCards) {
    if (!isXhsCard(card)) continue;
    if (rawCards.some((other) => other !== card && other.contains(card))) continue;
    const existing = targetHandles.get(card);
    if (existing && existing.host.isConnected) {
      removeStrayHostsIn(card, existing.host);
      ensureCardRelative(card);
      const key = cardDomKey(card, currentUrl());
      resetHandleKey(existing, card, key);
      existing.setTheme(theme);
      continue;
    }
    if (existing) disposeHandle(existing);
    removeStrayHostsIn(card);
    createCornerHandle(card, 'xiaohongshu', 'xhs-card', cardDomKey(card, currentUrl()));
  }
}

/* ------------------------------------------------------------------ */
/* GitHub                                                              */
/* ------------------------------------------------------------------ */

function cleanInlineUrl(url: string): string {
  try {
    const u = new URL(url);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return url.split(/[?#]/)[0] ?? url;
  }
}

function createActionHandle(
  site: InlineSite,
  kind: InlineCaptureKind,
  target: Element,
  key: string,
  mount: (host: HTMLSpanElement) => void,
): void {
  const handle = createInlineButton({
    site,
    kind,
    variant: inlineVariantFor(site, kind),
    target,
    theme: currentTheme(site),
    onClick: (h) => triggerInlineCapture(h),
  });
  mount(handle.host);
  registerHandle(handle, key);
}

function syncActionHandle(
  site: InlineSite,
  kind: InlineCaptureKind,
  target: Element,
  key: string,
  mount: (host: HTMLSpanElement) => void,
  container: Element,
): void {
  const theme = currentTheme(site);
  const existing = targetHandles.get(target);
  if (existing && existing.kind === kind && existing.host.isConnected) {
    removeStrayHostsIn(container, existing.host);
    if (!container.contains(existing.host)) mount(existing.host);
    resetHandleKey(existing, target, key);
    existing.setTheme(theme);
    return;
  }
  if (existing) disposeHandle(existing);
  removeStrayHostsIn(container);
  createActionHandle(site, kind, target, key, mount);
}

function actionSlotHidden(el: Element): boolean {
  let node: Element | null = el;
  while (node && node !== document.body) {
    if (node.hasAttribute('hidden')) return true;
    const cls = typeof node.className === 'string' ? node.className : '';
    if (/(^|\s)(?:d-none|hide|hidden)(?:\s|$)/.test(cls)) return true;
    node = node.parentElement;
  }
  return false;
}

/** Issue / PR 头部操作区：旧 DOM `.gh-header-actions` 优先，其次新 React PageHeader 动作/头部区域。 */
function githubDiscussionHeaderBar(kind: 'issue' | 'pr'): Element | null {
  const legacy = document.querySelector(
    '.gh-header-actions, #partial-discussion-header .gh-header-actions, [data-testid="issue-header-actions"]',
  );
  if (legacy) return legacy;
  if (kind === 'issue') {
    const header = document.querySelector('[data-testid="issue-header"]');
    if (!header) return null;
    for (const selector of [
      '[data-component="PH_Actions"] [class*="menuActionsContainer"]',
      '[data-component="PH_Actions"]',
      '[data-component="PageHeader.ContextAreaActions"] [class*="menuActionsContainer"]',
      '[data-component="PageHeader.ContextAreaActions"]',
    ]) {
      for (const el of Array.from(header.querySelectorAll(selector))) {
        if (!actionSlotHidden(el)) return el;
      }
    }
    return null;
  }
  const region = document.querySelector('[data-telemetry-action="pull_requests.header.region"]');
  const header = region?.querySelector('[data-component="PageHeader"]') ?? region;
  if (!header) return null;
  const actions = header.querySelector('[data-component="PH_Actions"]');
  if (actions && !actionSlotHidden(actions)) return actions;
  const right = header.querySelector('[data-component="PH_Navigation"] [class*="rightContentWrapper"]');
  if (right) return right;
  const description = header.querySelector('[data-component="PageHeader.Description"]');
  if (description) return description;
  return header;
}

function scanGithub(): void {
  const url = currentUrl();
  const kind = githubPageKind(url);
  if (!kind) return;
  if (kind === 'repo') {
    const bar = document.querySelector(
      '#repository-container-header .pagehead-actions, ul.pagehead-actions, .pagehead-actions, [data-testid="repo-header-actions"]',
    );
    if (!bar) return;
    syncActionHandle(
      'github',
      'github-repo',
      bar,
      `github-repo:${cleanInlineUrl(url)}`,
      (host) => bar.append(host),
      bar,
    );
    return;
  }
  // 新 React 页面没有 .gh-header-actions 时绝不回退到 <main> 末尾误注入。
  const bar = githubDiscussionHeaderBar(kind);
  if (!bar) return;
  const captureKind = kind === 'pr' ? 'github-pr' : 'github-issue';
  syncActionHandle(
    'github',
    captureKind,
    bar,
    `${captureKind}:${cleanInlineUrl(url)}`,
    (host) => bar.append(host),
    bar,
  );
}

/* ------------------------------------------------------------------ */
/* Pinterest（单图悬停收原图，严禁整板批量）                             */
/* ------------------------------------------------------------------ */

const PINTEREST_CARD_SELECTORS =
  '[data-testid="pin"], [data-testid="pin-card"], .PinCard, [data-grid-item]';

function isPinterestInlineCard(card: Element, all: Element[]): boolean {
  if (
    card.closest(
      `header, nav, footer, [data-testid="related-pins"], [data-testid*="related" i], ${PINTEREST_CLOSEUP_SELECTOR}`,
    )
  ) {
    return false;
  }
  if (all.some((other) => other !== card && card.contains(other))) return false;
  if (!card.querySelector('a[href*="/pin/"], [data-pin-id]')) return false;
  return Array.from(card.querySelectorAll('img')).some((img) => {
    const raw = `${img.getAttribute('src') ?? ''} ${img.getAttribute('data-src') ?? ''} ${img.getAttribute('srcset') ?? ''}`;
    return /pinimg\.com/i.test(raw) && !/\/avatars?\//i.test(raw) && !/\/75x75/i.test(raw);
  });
}

function scanPinterest(): void {
  const url = currentUrl();
  const theme = currentTheme('pinterest');
  const closeup = pinterestCloseupElement(document, url);
  if (!closeup || pinterestPinIsVideo(document, url)) {
    removeDetailHandles('pinterest-pin');
  } else {
    const key = `pinterest-pin:${cleanInlineUrl(url)}`;
    const existing = targetHandles.get(closeup);
    if (existing && existing.kind === 'pinterest-pin' && existing.host.isConnected) {
      removeStrayHostsIn(closeup, existing.host);
      ensureCardRelative(closeup);
      resetHandleKey(existing, closeup, key);
      existing.setTheme(theme);
    } else {
      if (existing) disposeHandle(existing);
      removeStrayHostsIn(closeup);
      createCornerHandle(closeup, 'pinterest', 'pinterest-pin', key);
    }
  }
  const rawCards = Array.from(document.querySelectorAll(PINTEREST_CARD_SELECTORS));
  for (const card of rawCards) {
    const existing = targetHandles.get(card);
    if (!isPinterestInlineCard(card, rawCards) || pinterestCardIsVideo(card)) {
      if (existing?.kind === 'pinterest-card') disposeHandle(existing);
      continue;
    }
    if (existing && existing.kind === 'pinterest-card' && existing.host.isConnected) {
      removeStrayHostsIn(card, existing.host);
      ensureCardRelative(card);
      const key = cardDomKey(card, url);
      resetHandleKey(existing, card, key);
      existing.setTheme(theme);
      continue;
    }
    if (existing) disposeHandle(existing);
    removeStrayHostsIn(card);
    createCornerHandle(card, 'pinterest', 'pinterest-card', cardDomKey(card, url));
  }
}

/* ------------------------------------------------------------------ */
/* B 站视频页                                                           */
/* ------------------------------------------------------------------ */

function isBilibiliVideoInlineUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return (
      /(?:^|\.)bilibili\.com$/i.test(u.hostname) &&
      /^\/video\/(?:BV[0-9A-Za-z]+|av\d+)/i.test(u.pathname)
    );
  } catch {
    return false;
  }
}

function scanBilibili(): void {
  const url = currentUrl();
  if (!isBilibiliVideoInlineUrl(url)) return;
  const bar = document.querySelector(
    '.video-toolbar-left, .video-toolbar .toolbar-left, #arc_toolbar_report .video-toolbar-left, .video-operations, .video-toolbar, [class*="video-toolbar-left"]',
  );
  if (!bar) return;
  syncActionHandle(
    'bilibili',
    'bili-video',
    bar,
    `bili-video:${cleanInlineUrl(url)}`,
    (host) => bar.append(host),
    bar,
  );
}

/* ------------------------------------------------------------------ */
/* 微信公众号文章                                                       */
/* ------------------------------------------------------------------ */

function scanWechat(): void {
  const url = currentUrl();
  if (!isWechatUrl(url)) return;
  const metaList = document.querySelector('.rich_media_meta_list');
  const title = document.querySelector(
    '#activity-name, #js_image_content .rich_media_title, .rich_media_title',
  );
  const target = metaList ?? title?.parentElement ?? null;
  if (!target) return;
  const mount = (host: HTMLSpanElement): void => {
    if (metaList) {
      const publish = metaList.querySelector('#publish_time');
      if (publish?.parentElement === metaList) metaList.insertBefore(host, publish.nextSibling);
      else metaList.append(host);
      return;
    }
    if (title?.parentElement) title.parentElement.insertBefore(host, title.nextSibling);
    else target.append(host);
  };
  syncActionHandle(
    'wechat',
    'wechat-article',
    target,
    `wechat:${cleanInlineUrl(url)}`,
    mount,
    target,
  );
}

/* ------------------------------------------------------------------ */
/* 知乎专栏与回答                                                       */
/* ------------------------------------------------------------------ */

function zhihuInlinePageKind(url: string): 'column' | 'answer' | 'question' | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 'zhuanlan.zhihu.com') return /^\/p\/\d+/.test(u.pathname) ? 'column' : null;
    if (host !== 'www.zhihu.com') return null;
    if (!/^\/question\/\d+/.test(u.pathname)) return null;
    return /\/answer\/\d+/.test(u.pathname) ? 'answer' : 'question';
  } catch {
    return null;
  }
}

function zhihuAnswerIdFromUrl(url: string): string | null {
  const match = url.match(/\/answer\/(\d+)/);
  return match?.[1] ?? null;
}

function zhihuAnswerItemId(item: Element): string | null {
  for (const attr of ['itemid', 'data-answer-id', 'data-aid', 'data-id', 'name', 'id']) {
    const raw = (item.getAttribute(attr) ?? '').trim();
    const match = raw.match(/^(?:answer[-_]?)?(\d+)$/i);
    if (match?.[1]) return match[1];
  }
  return null;
}

function scanZhihu(): void {
  const url = currentUrl();
  const kind = zhihuInlinePageKind(url);
  if (!kind) return;
  if (kind === 'column') {
    const header =
      document.querySelector('.Post-Header, .Post-Main .Post-Header, article .Post-Header') ??
      document.querySelector('.Post-Main, article');
    if (!header) return;
    const mount = (host: HTMLSpanElement): void => {
      const author = header.querySelector('.Post-Author');
      if (author) author.append(host);
      else header.append(host);
    };
    syncActionHandle(
      'zhihu',
      'zhihu-article',
      header,
      `zhihu-column:${cleanInlineUrl(url)}`,
      mount,
      header,
    );
    return;
  }
  const answerId = kind === 'answer' ? zhihuAnswerIdFromUrl(url) : null;
  const rawItems = Array.from(
    document.querySelectorAll('.List-item.AnswerItem, .AnswerItem, [itemid]'),
  ).filter((item) => {
    if (
      item.closest(
        '.QuestionRichText, .Comments-container, .Comment, .Recommendations, .Recommendation, .Question-sideColumn, .Pc-feedAd',
      )
    ) {
      return false;
    }
    return Boolean(item.querySelector('.RichText'));
  });
  const items = rawItems.filter(
    (item) =>
      !rawItems.some(
        (other) =>
          other !== item &&
          other.contains(item) &&
          other.matches('.List-item.AnswerItem, .AnswerItem'),
      ),
  );
  for (const item of items) {
    const itemId = zhihuAnswerItemId(item);
    if (answerId && itemId !== answerId && (itemId !== null || items.length > 1)) continue;
    const actionBar = item.querySelector('.ContentItem-actions, .RichContent-actions');
    const mount = (host: HTMLSpanElement): void => {
      if (actionBar) {
        actionBar.append(host);
        return;
      }
      const author = item.querySelector('.AuthorInfo');
      if (author?.parentElement) author.parentElement.insertBefore(host, author.nextSibling);
      else item.append(host);
    };
    syncActionHandle(
      'zhihu',
      'zhihu-article',
      item,
      `zhihu-answer:${itemId ?? cleanInlineUrl(url)}`,
      mount,
      item,
    );
  }
}

/* ------------------------------------------------------------------ */
/* 即刻公开分享页                                                       */
/* ------------------------------------------------------------------ */

function scanJike(): void {
  const url = currentUrl();
  if (!isJikePostUrl(url)) {
    disposeSiteHandles('jike');
    return;
  }
  const root = jikeInlineRoot(document, url);
  if (!root) {
    disposeSiteHandles('jike');
    return;
  }
  const kind: InlineCaptureKind = isJikeLongArticleDocument(document)
    ? 'jike-article'
    : 'jike-post';
  const article = kind === 'jike-article';
  const container = article
    ? root.querySelector('.post-wrap > .wrap .info')?.parentElement ??
      root.querySelector('.info')?.parentElement ??
      null
    : root.querySelector('.like-count, .comment-count, .repost-count')?.parentElement ?? null;
  if (!container) {
    disposeSiteHandles('jike');
    return;
  }
  const key = `jike:${url.split(/[?#]/)[0]}:${kind}`;
  const mount = (host: HTMLSpanElement): void => {
    if (!article) {
      if (host.parentElement !== container || host.nextElementSibling) container.append(host);
      return;
    }
    if (host.parentElement !== container) container.append(host);
  };
  const existing = targetHandles.get(root);
  if (existing && existing.kind !== kind) disposeHandle(existing);
  syncActionHandle('jike', kind, root, key, mount, container);
}

/* ------------------------------------------------------------------ */
/* Telegram 公开频道预览 / 公开单帖                                      */
/* ------------------------------------------------------------------ */

function scanTelegram(): void {
  const url = currentUrl();
  if (!isTelegramPublicMessageUrl(url)) {
    disposeSiteHandles('telegram');
    return;
  }
  const messages = telegramMessageElements(document, url);
  if (messages.length === 0) {
    disposeSiteHandles('telegram');
    return;
  }
  for (const message of messages) {
    const footer =
      message.querySelector('.tgme_widget_message_footer') ??
      message.querySelector('.tgme_widget_message_bubble') ??
      message;
    const parsed = parseTelegramDataPost(message.getAttribute('data-post'));
    const key = `telegram:${parsed?.channel ?? ''}/${parsed?.id ?? ''}`;
    const mount = (host: HTMLSpanElement): void => {
      if (host.parentElement !== footer || footer.firstElementChild !== host) {
        footer.insertBefore(host, footer.firstChild);
      }
    };
    syncActionHandle('telegram', 'telegram-post', message, key, mount, footer);
  }
}

/* ------------------------------------------------------------------ */
/* Substack 文章                                                        */
/* ------------------------------------------------------------------ */

function isSubstackInlineDocument(doc: Document, url: string): boolean {
  return isSubstackHostPostUrl(url) || isSubstackCustomDomainArticle(doc, url);
}

function findSubstackShareButton(scope: Element): Element | null {
  for (const el of Array.from(scope.querySelectorAll('button, [role="button"]'))) {
    const label = `${(el.textContent ?? '').replace(/\s+/g, ' ').trim()} ${(el.getAttribute('aria-label') ?? '')
      .replace(/\s+/g, ' ')
      .trim()}`.trim();
    if (!label) continue;
    if (
      /^(?:share|分享|share post|share this post|分享文章|分享这条|分享此文章)$/i.test(label) ||
      /^share\b/i.test(label) ||
      /^分享/.test(label)
    ) {
      return el;
    }
  }
  return null;
}

function scanSubstack(): void {
  const url = currentUrl();
  if (!isSubstackInlineDocument(document, url) || isSubstackRestrictedDocument(document)) {
    disposeSiteHandles('substack');
    return;
  }
  const article =
    document.querySelector('.single-post article.post, article.post, .single-post, .post-header');
  const header = document.querySelector('.post-header');
  const ufi = header?.querySelector('.post-ufi') ?? document.querySelector('.post-ufi');
  const share = ufi ? findSubstackShareButton(ufi) : null;
  const parent = share?.parentElement ?? null;
  if (!article || !share || !parent) {
    disposeSiteHandles('substack');
    return;
  }
  const key = `substack:${url.split(/[?#]/)[0]}`;
  const mount = (host: HTMLSpanElement): void => mountBeforeControl(host, parent, share);
  syncActionHandle('substack', 'substack-article', article, key, mount, parent);
}

/* ------------------------------------------------------------------ */
/* 扫描 / 安装生命周期                                                   */
/* ------------------------------------------------------------------ */

function scanNow(): void {
  if (!installed) return;
  const site = currentSite();
  if (!site || !inlineSiteEnabled(settings, site)) {
    removeAllHandles();
    return;
  }
  pruneHandles();
  if (site === 'x') scanX();
  else if (site === 'unsplash') scanUnsplash();
  else if (site === 'xiaohongshu') scanXhs();
  else if (site === 'github') scanGithub();
  else if (site === 'pinterest') scanPinterest();
  else if (site === 'bilibili') scanBilibili();
  else if (site === 'wechat') scanWechat();
  else if (site === 'zhihu') scanZhihu();
  else if (site === 'jike') scanJike();
  else if (site === 'telegram') scanTelegram();
  else if (site === 'substack') scanSubstack();
}

/** 立即同步扫描（供测试/设置变更/SPA 地址切换时调用，不等待 rAF）。 */
export function scanInlineButtons(urlOverride?: string): void {
  if (!installed) return;
  if (typeof urlOverride === 'string' && urlOverride) initialUrl = urlOverride;
  scanNow();
}

export async function installInlineButtons(options: InstallInlineOptions = {}): Promise<void> {
  if (installed) return;
  installed = true;
  initialUrl = typeof options.url === 'string' ? options.url : null;
  try {
    installLocationHref = typeof location !== 'undefined' ? location.href : '';
  } catch {
    installLocationHref = '';
  }
  // pushState 可能晚于弹层挂载，浏览器提交导航后按新 URL 复核，不改写页面 history。
  window.addEventListener('popstate', scheduleScan);
  window.navigation?.addEventListener('currententrychange', scheduleScan);
  listeningStorage = options.listenStorage !== false;
  if (listeningStorage) {
    try {
      chrome.storage.onChanged?.addListener?.(onStorageChanged);
    } catch {
      // 旧上下文失效时忽略监听失败。
    }
  }
  rawSettings = {};
  try {
    const keys = Array.from(INLINE_SETTING_KEYS);
    const got = await chrome.storage?.local?.get?.(keys);
    if (got && typeof got === 'object') rawSettings = { ...(got as Record<string, unknown>) };
  } catch {
    rawSettings = {};
  }
  if (!installed) return;
  settings = inlineSettingsFrom(rawSettings);
  applySettingsSync();
}

export function uninstallInlineButtons(): void {
  if (!installed) {
    removeOrphanHosts();
    return;
  }
  installed = false;
  window.removeEventListener('popstate', scheduleScan);
  window.navigation?.removeEventListener('currententrychange', scheduleScan);
  if (listeningStorage) {
    try {
      chrome.storage.onChanged?.removeListener?.(onStorageChanged);
    } catch {
      // ignore
    }
    listeningStorage = false;
  }
  stopObservers();
  removeAllHandles();
  initialUrl = null;
  installLocationHref = '';
  rawSettings = {};
  settings = inlineSettingsFrom({});
  tokenSeq = 0;
}

/** 测试/排查：当前是否有有效按钮句柄。 */
export function inlineHandleStateFor(target: Element): InlineButtonState | null {
  return targetHandles.get(target)?.state() ?? null;
}
