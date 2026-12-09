import { extractArticleFromTab, extractSelectionFromTab, isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import { BILI_TIMESTAMP_PREF_KEY } from './lib/sites/bilibili';
import type { ExtractedArticle } from './lib/article';
import { probeBridge, sendCapture } from './lib/bridge';
import { enrichPayloadWithImageBytes, installPreviewRefererRules, upgradeImageUrl } from './lib/imageFetch';
import {
  buildArticlePayload,
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  sourceFromPage,
} from './lib/payload';
import {
  clearToken,
  enqueueOffline,
  loadOfflineQueue,
  loadToken,
  saveLastResult,
  saveOfflineQueue,
} from './lib/session';
import type { CapturePayload, CaptureReport } from './lib/types';
import { captureFailureNotice, captureSuccessNotice, noticeBadge, notifyCapture, savingNotice } from './lib/notify';
import type { Notice } from './lib/notify';
import { deliverCaptureWithReport } from './lib/captureFlow';
import { describeFailure } from './lib/errors';
import { VIDEO_CAPTURE_KEY, videoEnabledFromHealth } from './lib/videoGate';
import { SWEEP_OVERLAY_MESSAGE } from './lib/snapshotSweep';
import { skipsArticleVideos } from './lib/videoUi';
import { hasUsableSelectionText } from './lib/selection';
import {
  articleFullySaved,
  articleResultDetail,
  articleResultMessage,
  captureArticleWithVideos,
  type ArticleFlowDeps,
  type SentArticle,
  type ArticleFlowResult,
} from './lib/articleVideos';
import { discoverArticleVideos } from './lib/videoDiscover';
import {
  applyVideoGate,
  backgroundDiag,
  commitVideos,
  discardVideos,
  prefetchVideos,
  MENU_SAVE_VIDEO,
  handleSaveVideoMenu,
  handleVideoMessage,
  initializeVideoGate,
  registerVideoSniffing,
  setVideoMenuRebuilder,
  videoGateEnabled,
  type VideoStatusHooks,
} from './videoService';

const MENU_SAVE_IMAGE = 'fullfold-save-image';
const MENU_SAVE_ARTICLE = 'fullfold-save-article';
const MENU_SAVE_SELECTION = 'fullfold-save-selection';
const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = '当前页面不支持保存文章（仅支持 http/https 网页）。';

let menuChain: Promise<void> = Promise.resolve();

/** 所有菜单重建都走同一条串行链，避免 removeAll 与门控的视频菜单创建/删除交错。 */
function ensureMenus(): Promise<void> {
  menuChain = menuChain
    .then(
      () =>
        new Promise<void>((resolve) => {
          chrome.contextMenus.removeAll(() => {
            chrome.contextMenus.create({
              id: MENU_SAVE_IMAGE,
              title: '存入 Fullfold（保存图片）',
              contexts: ['image'],
            });
            chrome.contextMenus.create({
              id: MENU_SAVE_ARTICLE,
              title: '存入 Fullfold（保存整页文章）',
              contexts: ['page'],
            });
            chrome.contextMenus.create({
              id: MENU_SAVE_SELECTION,
              title: '存入 Fullfold（保存选中片段）',
              contexts: ['selection'],
            });
            if (videoGateEnabled()) {
              chrome.contextMenus.create({
                id: MENU_SAVE_VIDEO,
                title: '存入 Fullfold（保存视频）',
                contexts: ['video'],
              });
            }
            resolve();
          });
        }),
    )
    .catch(() => undefined);
  return menuChain;
}

let gateSyncSeq = 0;

async function syncVideoGateFromBridge(): Promise<void> {
  const seq = ++gateSyncSeq;
  const probe = await probeBridge().catch(() => null);
  // 迟到的旧探测不能覆盖更新的一次（例如用户刚在桌面端打开视频开关）
  if (seq !== gateSyncSeq) return;
  const enabled = probe?.ok ? videoEnabledFromHealth(probe.health) : false;
  await chrome.storage.local.set({ [VIDEO_CAPTURE_KEY]: enabled }).catch(() => undefined);
  await applyVideoGate(enabled).catch(() => undefined);
}

setVideoMenuRebuilder(ensureMenus);
registerVideoSniffing();
void initializeVideoGate().then(() => {
  ensureMenus();
});

chrome.runtime.onInstalled.addListener(() => {
  ensureMenus();
  void initializeVideoGate().then(() => syncVideoGateFromBridge());
  void installPreviewRefererRules();
  void scheduleOfflineAlarmIfNeeded();
});
chrome.runtime.onStartup.addListener(() => {
  ensureMenus();
  void installPreviewRefererRules();
  void initializeVideoGate().then(() => syncVideoGateFromBridge());
  void flushOfflineQueue();
});
// Service Worker 每次唤醒都补齐常驻预览规则：扩展重载后也不必等下一次安装/开机。
void installPreviewRefererRules();

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab?.id) return;
  if (info.menuItemId === MENU_SAVE_VIDEO) {
    void handleSaveVideoMenu(info, tab, videoHooks).catch((error: unknown) =>
      failWith(error, tab.id ?? null, '保存视频失败：'),
    );
    return;
  }
  if (info.menuItemId === MENU_SAVE_IMAGE && info.srcUrl) {
    void handleSaveImage(info.srcUrl, tab);
  } else if (info.menuItemId === MENU_SAVE_ARTICLE) {
    void handleSaveArticle(tab);
  } else if (info.menuItemId === MENU_SAVE_SELECTION && info.selectionText) {
    void handleSaveSelection(info.selectionText, tab, info.frameId);
  }
});

chrome.commands.onCommand.addListener((command) => {
  if (command !== 'save-article') return;
  void chrome.tabs.query({ active: true, currentWindow: true }).then((tabs) => {
    const tab = tabs[0];
    if (tab?.id) void handleSaveShortcut(tab);
  });
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === OFFLINE_ALARM) {
    void syncVideoGateFromBridge();
    void flushOfflineQueue();
  }
});

chrome.runtime.onMessage.addListener((msg: unknown, sender, sendResponse) => {
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'flush-offline') {
    void flushOfflineQueue().then((res) => sendResponse(res));
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === SWEEP_OVERLAY_MESSAGE
  ) {
    void captureVisibleFrame(sender)
      .then((res) => sendResponse(res))
      .catch(() => sendResponse({ ok: false }));
    return true;
  }
  return handleVideoMessage(msg, sendResponse, videoHooks);
});

/** 快照扫页前抓当前可见画面；只靠既有 activeTab/host 权限，不新增 manifest 权限。 */
async function captureVisibleFrame(sender: chrome.runtime.MessageSender): Promise<{
  ok: boolean;
  dataUrl?: string;
}> {
  const windowId = sender.tab?.windowId;
  // 只允许当前活跃标签截图：后台标签/跨标签请求直接拒绝，避免截到别的页面。
  if (sender.tab?.active !== true || typeof windowId !== 'number' || !chrome.tabs?.captureVisibleTab) {
    return { ok: false };
  }
  try {
    const dataUrl = await chrome.tabs.captureVisibleTab(windowId, { format: 'png' });
    return dataUrl ? { ok: true, dataUrl } : { ok: false };
  } catch {
    return { ok: false };
  }
}

async function scheduleOfflineAlarmIfNeeded(): Promise<void> {
  const queue = await loadOfflineQueue();
  if (queue.length > 0) {
    chrome.alarms.create(OFFLINE_ALARM, { periodInMinutes: 1 });
  } else {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
}

export async function flushOfflineQueue(): Promise<{ synced: number; remaining: number }> {
  const queue = await loadOfflineQueue();
  if (queue.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
    return { synced: 0, remaining: 0 };
  }
  const token = await loadToken();
  if (!token) return { synced: 0, remaining: queue.length };
  const probe = await probeBridge();
  if (!probe.ok) return { synced: 0, remaining: queue.length };

  const remaining = [];
  let synced = 0;
  for (let i = 0; i < queue.length; i += 1) {
    const item = queue[i];
    const res = await sendCapture(probe.port, token, item.payload);
    if (res.ok) {
      synced += 1;
    } else if (res.code === 'not_running' || res.code === 'network_error') {
      remaining.push(...queue.slice(i));
      break;
    } else if (res.code === 'unauthorized') {
      await clearToken();
      remaining.push(...queue.slice(i));
      break;
    }
    // 其他 4xx/去重类不可恢复错误不再无限重试，丢弃该条
  }
  await saveOfflineQueue(remaining);
  if (remaining.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
  if (synced > 0) {
    const detail = `${synced} 条${remaining.length > 0 ? `（剩余 ${remaining.length} 条待同步）` : ''}`;
    await succeed(captureSuccessNotice('离线队列已同步', `已补存入 Fullfold ${detail}。`), `离线队列已同步 ${synced} 条`);
  }
  return { synced, remaining: remaining.length };
}

interface ImageLookup {
  alt: string;
  caption: string;
  width: number;
  height: number;
  pageUrl: string;
  pageTitle: string;
}

async function lookupImage(tabId: number, srcUrl: string): Promise<ImageLookup | null> {
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId },
      args: [srcUrl],
      func: (targetSrc: string) => {
        let found: HTMLImageElement | null = null;
        for (const img of Array.from(document.images)) {
          const current = img.currentSrc || img.src || '';
          if (current === targetSrc || img.src === targetSrc) {
            found = img;
            break;
          }
        }
        if (!found) return null;
        const figure = found.closest('figure');
        const captionNode = figure ? figure.querySelector('figcaption') : null;
        const rect = found.getBoundingClientRect();
        return {
          alt: (found.alt || '').trim(),
          caption: (captionNode?.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 500),
          width: Math.round(found.naturalWidth || rect.width || 0),
          height: Math.round(found.naturalHeight || rect.height || 0),
          pageUrl: location.href,
          pageTitle: document.title,
        };
      },
    });
    return (injection?.result as ImageLookup | null) ?? null;
  } catch {
    return null;
  }
}

async function sendOrQueue(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  options: { deferSuccess?: boolean } = {},
): Promise<CaptureReport | null> {
  const delivered = await deliverCaptureWithReport(payload, label, tabId, {
    loadToken,
    probeBridge,
    sendCapture,
    enqueueOffline,
    afterQueue: scheduleOfflineAlarmIfNeeded,
    clearToken,
    checkLimits: checkPayloadLimits,
    announce,
  }, options);
  return delivered.report ?? null;
}

async function handleSaveImage(srcUrl: string, tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    await showSaving('正在下载这张图片并写入 Fullfold…', tabId);
    const details = await lookupImage(tab.id as number, srcUrl);
    const pageUrl = tab.url || details?.pageUrl || '';
    const pageTitle = tab.title || details?.pageTitle || '';
    if (!pageUrl) {
      const reason = '无法获取页面地址，请刷新网页后再试。';
      await fail(captureFailureNotice(reason), `存图失败：${reason}`, tabId);
      return;
    }

    const source = sourceFromPage(pageUrl, pageTitle);
    const upgraded = upgradeImageUrl(srcUrl);
    const rawPayload = buildImagesPayload(
      source,
      [
        {
          url: upgraded,
          alt: details?.alt ?? '',
          caption: details?.caption ?? '',
          width: details?.width ?? 0,
          height: details?.height ?? 0,
        },
      ],
      'cover',
    );
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, pageUrl);
    await sendOrQueue(payload, '已存入 Fullfold', tabId);
  } catch (error) {
    const reason = describeFailure(error).message;
    await fail(captureFailureNotice(reason), `存图失败：${reason}`, tabId);
  }
}

/** 把失败原因转成用户可读文案并发出失败提示。 */
async function failWith(raw: unknown, tabId: number | null, prefix = ''): Promise<void> {
  const reason = describeFailure(raw).message;
  await fail(captureFailureNotice(reason), `${prefix}${reason}`, tabId);
}

/**
 * 把提取好的文章（整页或选区）构建为载荷、本地化图片并发送。
 */
async function sendExtractedArticle(
  article: ExtractedArticle,
  page: { url: string; title: string },
  tab: chrome.tabs.Tab,
  label: string,
  options: { deferSuccess?: boolean } = {},
): Promise<SentArticle | null> {
  const tabId = tab.id ?? null;
  const rawPayload = buildExtractedArticlePayload(article, page, tab);
  await showSaving(`正在本地化 ${rawPayload.images.length} 张配图与快照…`, tabId);
  const { payload } = await enrichPayloadWithImageBytes(rawPayload, rawPayload.source.url);
  const report = await sendOrQueue(payload, label, tabId, options);
  return report ? { report, imagesSent: rawPayload.images.length } : null;
}

/** 整页 / 选区共用的保存流程：桌面端支持时连同视频一起存进文章。 */
async function saveArticleWithVideos(
  tab: chrome.tabs.Tab,
  tabId: number,
  label: string,
  extract: ArticleFlowDeps['extract'],
  scope: 'page' | 'selection' = 'page',
): Promise<ArticleFlowResult> {
  const streaming = skipsArticleVideos(tab.url || '');
  const result = await captureArticleWithVideos({
    probeProtocol: async () => {
      const probe = await probeBridge();
      if (!probe.ok) return null;
      // 实时读取门控，绝不信过期缓存；关闭时按“不支持视频”处理（不插占位）。
      // 门控关闭时返回一个已知但低于视频门槛的版本，避免被误判成“没探测到版本”。
      const enabled = videoEnabledFromHealth(probe.health);
      if (enabled !== videoGateEnabled()) {
        await chrome.storage.local.set({ [VIDEO_CAPTURE_KEY]: enabled }).catch(() => undefined);
        await applyVideoGate(enabled).catch(() => undefined);
      }
      // 流媒体站点（B 站、YouTube 等）按无视频保存，避免广告/分片嗅探阻塞卡片或文章。
      return enabled && !streaming ? probe.health.protocol : 2;
    },
    extract,
    appendUnplacedVideos: scope === 'page',
    sendArticle: (article, page) => sendExtractedArticle(article, page, tab, label, { deferSuccess: true }),
    discover: (pageUrl, slots) => discoverArticleVideos(tabId, pageUrl, backgroundDiag, slots),
    prefetchVideos,
    commitVideos: (jobIds, articleId) => commitVideos(jobIds, articleId, videoHooks),
    discardVideos,
    logger: backgroundDiag,
  });
  if (result.kind === 'video_failed') {
    await fail({ kind: 'err', title: '视频没有下载完，文章未保存', sub: result.message }, result.message, tabId);
    return result;
  }
  if (result.kind !== 'saved') return result;

  const message = articleResultMessage(label, result);
  const detail = articleResultDetail(result);
  const duplicate = result.videos?.articleExists === true;
  const fullySaved = articleFullySaved(result.videos) && !duplicate;
  const notice: Notice = fullySaved
    ? captureSuccessNotice(label, `${detail}，可在桌面端收件箱查看。`)
    : { kind: 'info', title: label, sub: `${detail}。` };
  await announce(notice, message, fullySaved, tabId);
  return result;
}

async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    if (!tab.id || !isCapturablePage(tab.url)) {
      await failWith(UNSUPPORTED_PAGE_ERROR, null);
      return;
    }
    const id = tab.id;
    await showSaving('正在提取正文与高保真快照…', tabId);
    const stored = await chrome.storage.local
      .get([X_THREAD_PREF_KEY, BILI_TIMESTAMP_PREF_KEY])
      .catch(() => ({}) as Record<string, unknown>);
    const prefs = {
      [X_THREAD_PREF_KEY]: stored[X_THREAD_PREF_KEY] !== false,
      [BILI_TIMESTAMP_PREF_KEY]: stored[BILI_TIMESTAMP_PREF_KEY] !== false,
    };
    const result = await saveArticleWithVideos(tab, id, '已保存文章', (videoPlaceholders) =>
      extractArticleFromTab(id, {
        videoPlaceholders,
        expandThread: prefs[X_THREAD_PREF_KEY],
        pageUrl: tab.url,
        prefs,
      }),
    );
    if (result.kind === 'extract_failed') await failWith(result.error, tabId);
  } catch (error) {
    await failWith(error, tabId, '保存文章失败：');
  }
}

/**
 * 快捷键：有选区存选区，否则存整页；有选区但提取失败时直接报错，不静默改存整页。
 */
async function handleSaveShortcut(tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    if (!tab.id || !isCapturablePage(tab.url)) {
      await failWith(UNSUPPORTED_PAGE_ERROR, null);
      return;
    }
    const id = tab.id;
    await showSaving('正在检查选中内容…', tabId);
    const result = await saveArticleWithVideos(
      tab,
      id,
      '已保存选中部分',
      (videoPlaceholders) => extractSelectionFromTab(id, { videoPlaceholders }),
      'selection',
    );
    if (result.kind !== 'extract_failed') return;
    if (!result.noSelection) {
      await failWith(result.error, tabId);
      return;
    }
    await handleSaveArticle(tab);
  } catch (error) {
    await failWith(error, tabId, '保存失败：');
  }
}

/**
 * 右键"保存选中片段"：优先走富文本选区提取（保留格式、链接、图片、选区内的视频），
 * 选区位于子 frame、无选区或提取失败时回退为纯文本引用块。
 */
async function handleSaveSelection(
  selectionText: string,
  tab: chrome.tabs.Tab,
  frameId: number | undefined,
): Promise<void> {
  if (!hasUsableSelectionText(selectionText)) return;
  const tabId = tab.id ?? null;
  try {
    const isSubframeSelection = frameId !== undefined && frameId !== 0;
    const savedRich = !isSubframeSelection && (await trySaveRichSelection(tab));
    if (savedRich) return;
    await savePlainSelection(selectionText, tab);
  } catch (error) {
    await failWith(error, tabId, '保存片段失败：');
  }
}

/** 返回 true 表示富文本选区流程已有结果；false 表示需要回退纯文本 */
async function trySaveRichSelection(tab: chrome.tabs.Tab): Promise<boolean> {
  const tabId = tab.id;
  if (!tabId || !isCapturablePage(tab.url)) return false;
  await showSaving('正在提取选中部分…', tabId);
  const extractSelection: ArticleFlowDeps['extract'] = async (videoPlaceholders) => {
    const page = await extractSelectionFromTab(tabId, { videoPlaceholders }).catch(() => null);
    return page ?? { url: '', title: '', extraction: { ok: false as const, error: '选区提取失败' } };
  };
  const result = await saveArticleWithVideos(tab, tabId, '已保存片段', extractSelection, 'selection');
  return result.kind !== 'extract_failed';
}

async function savePlainSelection(selectionText: string, tab: chrome.tabs.Tab): Promise<void> {
  const text = selectionText.trim();
  if (!text) return;
  const pageUrl = tab.url || '';
  const pageTitle = tab.title || '网页摘录';
  const source = sourceFromPage(pageUrl, pageTitle);
  source.excerpt = text.slice(0, 200);
  const md = `> ${text.replace(/\n/g, '\n> ')}\n`;
  const payload = buildArticlePayload(source, {
    markdown: md,
    html: `<blockquote><p>${text.replace(/</g, '&lt;')}</p></blockquote>`,
    text,
    cover: null,
    inlineImages: [],
  });
  await sendOrQueue(payload, '已保存片段', tab.id ?? null);
}

// 视频任务跨标签页、跨弹窗存活，没有固定来源标签页，提示交给系统通知兜底。
const videoHooks: VideoStatusHooks = {
  busy: () => {
    const badge = noticeBadge('info');
    setBadge(badge.text, badge.color);
  },
  succeed: (message) => succeed(captureSuccessNotice(message, '已写入 Fullfold。'), message, null),
  fail: (message) => fail(captureFailureNotice(message), message, null),
};

let badgeTimer: ReturnType<typeof setTimeout> | undefined;

function setBadge(text: string, color: string): void {
  void chrome.action.setBadgeBackgroundColor({ color });
  void chrome.action.setBadgeText({ text });
}

function scheduleBadgeClear(): void {
  if (badgeTimer !== undefined) clearTimeout(badgeTimer);
  badgeTimer = setTimeout(() => {
    void chrome.action.setBadgeText({ text: '' });
    badgeTimer = undefined;
  }, 5000);
}

async function announce(notice: Notice, message: string, ok: boolean, tabId?: number | null): Promise<void> {
  const badge = noticeBadge(notice.kind);
  setBadge(badge.text, badge.color);
  scheduleBadgeClear();
  await saveLastResult({ at: Date.now(), ok, message, kind: notice.kind });
  await notifyCapture(notice, { tabId });
}

async function succeed(notice: Notice, message: string, tabId?: number | null): Promise<void> {
  await announce(notice, message, true, tabId);
}

async function fail(notice: Notice, message: string, tabId: number | null): Promise<void> {
  await announce(notice, message, false, tabId);
}

async function showSaving(sub: string, tabId: number | null): Promise<void> {
  const notice = savingNotice(sub);
  const badge = noticeBadge(notice.kind);
  setBadge(badge.text, badge.color);
  await notifyCapture(notice, { tabId });
}
