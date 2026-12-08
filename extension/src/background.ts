import { extractArticleFromTab, extractSelectionFromTab, isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import { BILI_TIMESTAMP_PREF_KEY } from './lib/sites/bilibili';
import type { ExtractedArticle } from './lib/article';
import { hasUsableSelectionText } from './lib/selection';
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
import type { CapturePayload } from './lib/types';
import { captureFailureNotice, captureSuccessNotice, noticeBadge, notifyCapture, savingNotice } from './lib/notify';
import type { Notice } from './lib/notify';
import { deliverCapture } from './lib/captureFlow';
import { describeFailure } from './lib/errors';

const MENU_SAVE_IMAGE = 'fullfold-save-image';
const MENU_SAVE_ARTICLE = 'fullfold-save-article';
const MENU_SAVE_SELECTION = 'fullfold-save-selection';
const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = '当前页面不支持保存文章（仅支持 http/https 网页）。';

function ensureMenus(): void {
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
  });
}

chrome.runtime.onInstalled.addListener(() => {
  ensureMenus();
  void installPreviewRefererRules();
  void scheduleOfflineAlarmIfNeeded();
});
chrome.runtime.onStartup.addListener(() => {
  ensureMenus();
  void installPreviewRefererRules();
  void flushOfflineQueue();
});
// Service Worker 每次唤醒都补齐常驻预览规则：扩展重载后也不必等下一次安装/开机。
void installPreviewRefererRules();

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab?.id) return;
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
    void flushOfflineQueue();
  }
});

chrome.runtime.onMessage.addListener((msg: unknown, _sender, sendResponse) => {
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'flush-offline') {
    void flushOfflineQueue().then((res) => sendResponse(res));
    return true;
  }
  return false;
});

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

async function sendOrQueue(payload: CapturePayload, label: string, tabId: number | null): Promise<void> {
  await deliverCapture(payload, label, tabId, {
    loadToken,
    probeBridge,
    sendCapture,
    enqueueOffline,
    afterQueue: scheduleOfflineAlarmIfNeeded,
    clearToken,
    checkLimits: checkPayloadLimits,
    announce,
  });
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
): Promise<void> {
  const tabId = tab.id ?? null;
  const rawPayload = buildExtractedArticlePayload(article, page, tab);
  await showSaving(`正在本地化 ${rawPayload.images.length} 张配图与快照…`, tabId);
  const { payload } = await enrichPayloadWithImageBytes(rawPayload, rawPayload.source.url);
  await sendOrQueue(payload, label, tabId);
}

async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    if (!tab.id || !isCapturablePage(tab.url)) {
      await failWith(UNSUPPORTED_PAGE_ERROR, null);
      return;
    }
    await showSaving('正在提取正文与高保真快照…', tabId);
    // 右键菜单与快捷键没有弹窗可点，沿用弹窗里保存的站点开关（默认开启）。
    const stored = await chrome.storage.local
      .get([X_THREAD_PREF_KEY, BILI_TIMESTAMP_PREF_KEY])
      .catch(() => ({}) as Record<string, unknown>);
    const prefs = {
      [X_THREAD_PREF_KEY]: stored[X_THREAD_PREF_KEY] !== false,
      [BILI_TIMESTAMP_PREF_KEY]: stored[BILI_TIMESTAMP_PREF_KEY] !== false,
    };
    const page = await extractArticleFromTab(tab.id, {
      expandThread: prefs[X_THREAD_PREF_KEY],
      pageUrl: tab.url,
      prefs,
    });
    if (!page.extraction.ok) {
      await failWith(page.extraction.error, tabId);
      return;
    }
    await sendExtractedArticle(page.extraction.article, page, tab, '已保存文章');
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
    await showSaving('正在检查选中内容…', tabId);
    const page = await extractSelectionFromTab(tab.id);
    const extraction = page.extraction;
    if (extraction.ok) {
      await sendExtractedArticle(extraction.article, page, tab, '已保存选中部分');
      return;
    }
    if (!extraction.noSelection) {
      await failWith(extraction.error, tabId);
      return;
    }
    await handleSaveArticle(tab);
  } catch (error) {
    await failWith(error, tabId, '保存失败：');
  }
}

/**
 * 右键"保存选中片段"：优先走富文本选区提取（保留格式、链接、图片），
 * 选区位于子 frame、无选区或提取失败时回退为纯文本引用块。
 */
async function handleSaveSelection(
  selectionText: string,
  tab: chrome.tabs.Tab,
  frameId: number | undefined,
): Promise<void> {
  const tabId = tab.id ?? null;
  // 空白选区（如右键空白处）不走任何保存流程，避免留下转圈徽标
  if (!hasUsableSelectionText(selectionText)) return;
  try {
    // 选区在子 frame 内：顶层提取只能拿到残留旧选区，直接走纯文本
    const isSubframeSelection = frameId !== undefined && frameId !== 0;
    const savedRich = !isSubframeSelection && (await trySaveRichSelection(tab));
    if (savedRich) return;
    await savePlainSelection(selectionText, tab);
  } catch (error) {
    await failWith(error, tabId, '保存片段失败：');
  }
}

/** 返回 true 表示已用富文本选区完成保存流程；false 表示需要回退纯文本 */
async function trySaveRichSelection(tab: chrome.tabs.Tab): Promise<boolean> {
  if (!tab.id || !isCapturablePage(tab.url)) return false;
  await showSaving('正在提取选中部分…', tab.id);
  const page = await extractSelectionFromTab(tab.id).catch(() => null);
  if (!page || !page.extraction.ok) return false;
  await sendExtractedArticle(page.extraction.article, page, tab, '已保存片段');
  return true;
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
