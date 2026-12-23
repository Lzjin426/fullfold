/**
 * 页内一键按钮三站注入引擎（X / Unsplash / 小红书共用底座）：
 * - 每个站点按 URL 路由，MutationObserver + 弱映射标记保证每条推文/每张卡片只有一个按钮；
 * - X 注入到书签按钮左侧，Unsplash/小红书注入详情操作区与瀑布流悬停角标；
 * - 设置总开关 + 分站开关变更后立即移除/恢复 DOM，无需刷新页面；
 * - 点击只标记当前目标节点并交后台定向提取，超时/失败/折叠提示可关闭不卡死。
 */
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
import { showToast } from './ui';
import { unsplashPageKind } from '../lib/sites/unsplashUrl';
import { githubPageKind } from '../lib/sites/githubUrl';
import { isWechatUrl } from '../lib/sites/wechatUrl';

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
  return detectInlineSite(currentUrl());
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

function removeOrphanHosts(): void {
  for (const host of Array.from(document.querySelectorAll('[data-fullfold-inline-host]'))) {
    host.remove();
  }
  for (const card of Array.from(
    document.querySelectorAll<HTMLElement>('[data-fullfold-inline-card]'),
  )) {
    card.style.position = card.getAttribute('data-fullfold-inline-prev-pos') ?? '';
    card.removeAttribute('data-fullfold-inline-card');
    card.removeAttribute('data-fullfold-inline-prev-pos');
  }
}

function removeAllHandles(): void {
  for (const handle of Array.from(liveHandles)) disposeHandle(handle);
  removeOrphanHosts();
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
  if (record.type !== 'childList') return false;
  const added = Array.from(record.addedNodes);
  const removed = Array.from(record.removedNodes);
  const nodes = [...added, ...removed];
  if (nodes.length === 0) return false;
  const isHostNode = (node: Node): boolean =>
    node.nodeType === 1 &&
    ((node as Element).matches('[data-fullfold-inline-host]') ||
      Boolean((node as Element).querySelector('[data-fullfold-inline-host]')));
  // 自己的按钮插入不触发重扫；按钮被页面移除时必须重扫补回。
  if (removed.some(isHostNode)) return true;
  const external = nodes.filter((node) => node.nodeType === 1 && !isHostNode(node));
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
          'figure, main, [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
        ) ||
        el.querySelector(
          'figure, [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
        ) ||
        targetEl?.closest(
          'figure, main, [role="dialog"], .photo-modal, [data-testid="photo-modal"], [data-testid="photos-route"]',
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
      if (
        el.matches(
          '[data-testid="pin"], [data-testid="pin-card"], [data-testid="pin-closeup"], [data-testid="closeup"], [data-testid="grid"], .PinCard, main',
        ) ||
        el.querySelector(
          '[data-testid="pin"], [data-testid="pin-card"], [data-testid="pin-closeup"], [data-testid="closeup"], [data-testid="grid"]',
        ) ||
        targetEl?.closest('[data-testid="pin"], [data-testid="pin-closeup"], [data-testid="closeup"], [data-testid="grid"], main')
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
  for (const host of Array.from(root.querySelectorAll('[data-fullfold-inline-host]'))) {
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
    document.querySelectorAll(`[data-fullfold-inline-host][data-fullfold-inline-kind="${kind}"]`),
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
          pageUrl: currentUrl(),
          pageTitle: document.title,
        }) as Promise<ActionResult | undefined>,
      SAVE_REQUEST_TIMEOUT_MS,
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

function xBookmarkSlot(group: Element | null, article: Element, bookmark: Element): Element {
  if (group && article.contains(group) && bookmark !== group) {
    let slot: Element = bookmark;
    while (slot.parentElement && slot.parentElement !== group) slot = slot.parentElement;
    if (slot.parentElement === group) return slot;
  }
  return bookmark;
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
  const group = bookmark.closest('[role="group"]');
  const slot = xBookmarkSlot(group, article, bookmark);
  const parent = slot.parentElement;
  if (parent) parent.insertBefore(handle.host, slot);
  else article.append(handle.host);
  registerHandle(handle, xTweetDomKey(article, currentUrl()));
}

function scanX(): void {
  const theme = currentTheme('x');
  for (const article of findXTweetElements(document)) {
    const bookmark = findXBookmark(article);
    if (!bookmark) continue;
    const existing = targetHandles.get(article);
    if (existing && existing.host.isConnected) {
      removeStrayHostsIn(article, existing.host);
      const slot = xBookmarkSlot(bookmark.closest('[role="group"]'), article, bookmark);
      if (slot.parentElement && existing.host.nextElementSibling !== slot) {
        slot.parentElement.insertBefore(existing.host, slot);
      } else if (!slot.parentElement && existing.host.parentElement !== article) {
        article.append(existing.host);
      }
      const key = xTweetDomKey(article, currentUrl());
      resetHandleKey(existing, article, key);
      existing.setTheme(theme);
      continue;
    }
    if (existing) disposeHandle(existing);
    removeStrayHostsIn(article);
    createXHandle(article, bookmark);
  }
}

/* ------------------------------------------------------------------ */
/* Unsplash                                                            */
/* ------------------------------------------------------------------ */

/** 取 URL 里的照片 ID（兼容 slug 尾缀与 /zh/、/premium_photo/ 前缀）。 */
function unsplashPhotoIdFromUrl(raw: string, base = 'https://unsplash.com'): string | null {
  try {
    const u = new URL(raw, base);
    const match =
      u.pathname.match(/\/(?:photos|premium_photos?)\/([^/?#]+)/i) ??
      u.pathname.match(/(?:^|\/)premium_photo(?:s)?[-_]([^/?#]+)/i);
    if (!match?.[1]) return null;
    const segment = decodeURIComponent(match[1]);
    const tail = segment.match(/-([A-Za-z0-9_-]{6,})$/);
    return (tail?.[1] ?? segment).toLowerCase();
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
  const raw = `${img.getAttribute('src') ?? ''} ${img.getAttribute('srcset') ?? ''} ${img.getAttribute('data-src') ?? ''}`;
  if (!/(images\.unsplash\.com|plus\.unsplash\.com)/i.test(raw)) return false;
  if (/profile-|placeholder|avatar/i.test(raw)) return false;
  const link = img.closest('a[href*="/photos/"], a[href*="/premium_photo"]');
  if (link) {
    const href = link.getAttribute('href') ?? '';
    const linkedId = unsplashPhotoIdFromUrl(href, pageUrl);
    const currentId = unsplashPhotoIdFromUrl(pageUrl);
    if (linkedId && currentId ? linkedId !== currentId : /\/(?:photos|premium_photo)/i.test(href)) return false;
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
    doc.querySelectorAll('[data-testid="photo-modal"], [role="dialog"], .photo-modal'),
  )) {
    if (hasUnsplashWorkImage(modal, pageUrl)) return modal;
  }
  for (const route of Array.from(doc.querySelectorAll('[data-testid="photos-route"]'))) {
    if (hasUnsplashWorkImage(route, pageUrl)) return route;
  }
  const main = doc.querySelector('main');
  if (main && hasUnsplashWorkImage(main, pageUrl)) return main;
  return null;
}

function findUnsplashDownloadAnchor(scope: Element): Element | null {
  const selectors = [
    'button[data-act="down"]',
    'button.download',
    'button[title*="Download" i]',
    'a[href*="/download"]',
    '[data-testid*="download" i]',
  ];
  for (const selector of selectors) {
    const found = Array.from(scope.querySelectorAll(selector)).find(
      (el) => !el.closest('header [role="navigation"]'),
    );
    if (found) return found;
  }
  return null;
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
  if (card.hasAttribute('data-fullfold-inline-card')) {
    // React 重写 style 后属性仍在：按原记录恢复 relative，不覆盖原位置值。
    el.style.position = 'relative';
    return;
  }
  card.setAttribute('data-fullfold-inline-card', '1');
  card.setAttribute('data-fullfold-inline-prev-pos', el.style.position || '');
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
    if (card.hasAttribute('data-fullfold-inline-card')) {
      (card as HTMLElement).style.position =
        card.getAttribute('data-fullfold-inline-prev-pos') ?? '';
      card.removeAttribute('data-fullfold-inline-card');
      card.removeAttribute('data-fullfold-inline-prev-pos');
    }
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

function createUnsplashDetailHandle(scope: Element, anchor: Element | null, key: string): void {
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
  if (anchor?.parentElement) {
    anchor.parentElement.insertBefore(handle.host, anchor);
  } else {
    const container = scope.querySelector('.tools, [data-testid="photo-actions"], header');
    if (container) container.append(handle.host);
    else if (scope.firstChild) scope.insertBefore(handle.host, scope.firstChild);
    else scope.append(handle.host);
  }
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
    const scope = unsplashPhotoScope(document, currentUrl());
    if (!scope) {
      // 真实照片容器尚未出现：不向 body/header/搜索列表兜底注入。
      removeDetailHandles('unsplash-photo');
      return;
    }
    const key = unsplashPhotoKey();
    const existing = targetHandles.get(scope);
    if (existing && existing.kind === 'unsplash-photo' && existing.host.isConnected) {
      removeDetailHandles('unsplash-photo', existing);
      removeStrayHostsIn(scope, existing.host);
      resetHandleKey(existing, scope, key);
      existing.setTheme(theme);
    } else {
      if (existing) disposeHandle(existing);
      removeDetailHandles('unsplash-photo');
      removeStrayHostsIn(scope);
      createUnsplashDetailHandle(scope, findUnsplashDownloadAnchor(scope), key);
    }
    return;
  }
  // 图集 / 合集：详情按钮不应残留；逐卡注入并复核 relative 定位。
  removeDetailHandles('unsplash-photo');
  for (const fig of Array.from(document.querySelectorAll(X_UNSPLASH_CARD_SELECTOR))) {
    if (!isUnsplashCardFigure(fig)) continue;
    const existing = targetHandles.get(fig);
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
      'header, nav, footer, [data-testid="related-pins"], [data-testid*="related" i], [data-testid="pin-closeup"], [data-testid="closeup"]',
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
  const closeup = document.querySelector('[data-testid="pin-closeup"], [data-testid="closeup"]');
  if (closeup) {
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
    if (!isPinterestInlineCard(card, rawCards)) continue;
    const existing = targetHandles.get(card);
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
  else scanZhihu();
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
