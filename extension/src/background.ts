import { extractArticleFromTab } from './lib/tabExtract';
import { probeBridge, sendCapture } from './lib/bridge';
import { enrichPayloadWithImageBytes, upgradeImageUrl } from './lib/imageFetch';
import {
  buildArticlePayload,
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
import {
  captureFailureNotice,
  captureSuccessNotice,
  noticeBadge,
  notifyCapture,
  offlineQueuedNotice,
  savingNotice,
  unpairedNotice,
} from './lib/notify';
import type { Notice } from './lib/notify';
import { describeFailure } from './lib/errors';

const MENU_SAVE_IMAGE = 'fullfold-save-image';
const MENU_SAVE_ARTICLE = 'fullfold-save-article';
const MENU_SAVE_SELECTION = 'fullfold-save-selection';
const OFFLINE_ALARM = 'fullfold-flush-offline';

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
  void scheduleOfflineAlarmIfNeeded();
});
chrome.runtime.onStartup.addListener(() => {
  ensureMenus();
  void flushOfflineQueue();
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab?.id) return;
  if (info.menuItemId === MENU_SAVE_IMAGE && info.srcUrl) {
    void handleSaveImage(info.srcUrl, tab);
  } else if (info.menuItemId === MENU_SAVE_ARTICLE) {
    void handleSaveArticle(tab);
  } else if (info.menuItemId === MENU_SAVE_SELECTION && info.selectionText) {
    void handleSaveSelection(info.selectionText, tab);
  }
});

chrome.commands.onCommand.addListener((command) => {
  if (command !== 'save-article') return;
  void chrome.tabs.query({ active: true, currentWindow: true }).then((tabs) => {
    const tab = tabs[0];
    if (tab?.id) void handleSaveArticle(tab);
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
  const limitIssue = checkPayloadLimits(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    await fail(captureFailureNotice(reason), reason, tabId);
    return;
  }
  const token = await loadToken();
  if (!token) {
    await remainUnpaired(tabId);
    return;
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, label);
    await scheduleOfflineAlarmIfNeeded();
    await queueNotice(count, tabId);
    return;
  }

  const result = await sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, label);
      await scheduleOfflineAlarmIfNeeded();
      await queueNotice(count, tabId);
      return;
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      await remainUnpaired(tabId);
      return;
    }
    const reason = describeFailure(result.message).message;
    await fail(captureFailureNotice(reason), reason, tabId);
    return;
  }

  const report = result.report;
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  const detail = `${label}：${parts.join('，')}。`;
  await succeed(captureSuccessNotice(label, `${parts.join(' · ')}，可在桌面端收件箱查看。`), detail);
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

async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    if (!tab.id || !tab.url || !/^https?:\/\//i.test(tab.url)) {
      const reason = '当前页面不支持剪藏（仅支持 http/https 网页）。';
      await fail(captureFailureNotice(reason), reason, null);
      return;
    }
    await showSaving('正在提取正文与高保真快照…', tabId);
    const page = await extractArticleFromTab(tab.id);
    if (!page.extraction.ok) {
      const reason = describeFailure(page.extraction.error).message;
      await fail(captureFailureNotice(reason), reason, tabId);
      return;
    }
    const article = page.extraction.article;
    const pageUrl = page.url || tab.url;
    const pageTitle = page.title || tab.title || '';
    const source = sourceFromPage(pageUrl, pageTitle);
    source.title = article.title || source.title;
    source.site = article.site || source.site;
    source.author = article.author;
    source.published_at = article.published_at;
    source.excerpt = article.excerpt;

    const rawPayload = buildArticlePayload(source, {
      markdown: article.markdown,
      // 优先使用整页高保真快照；旧页面或快照失败时退回正文片段。
      html: article.snapshotHtml || article.html,
      text: article.text,
      cover: article.cover,
      inlineImages: article.inlineImages,
    });
    await showSaving(`正在本地化 ${rawPayload.images.length} 张配图与快照…`, tabId);
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, pageUrl);
    await sendOrQueue(payload, '已保存文章', tabId);
  } catch (error) {
    const reason = describeFailure(error).message;
    await fail(captureFailureNotice(reason), `保存文章失败：${reason}`, tabId);
  }
}

async function handleSaveSelection(selectionText: string, tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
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
    await sendOrQueue(payload, '已保存片段', tabId);
  } catch (error) {
    const reason = describeFailure(error).message;
    await fail(captureFailureNotice(reason), `保存片段失败：${reason}`, tabId);
  }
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

/** 桌面端未开 / 连接中断：琥珀色警告角标 + 警告提示，绝不能显示绿色 ✓ */
async function queueNotice(count: number, tabId: number | null): Promise<void> {
  const notice = offlineQueuedNotice(count);
  await announce(notice, notice.title + '：' + (notice.sub ?? ''), false, tabId);
}

async function remainUnpaired(tabId: number | null): Promise<void> {
  const notice = unpairedNotice();
  await announce(notice, notice.title + '：' + (notice.sub ?? ''), false, tabId);
}

async function showSaving(sub: string, tabId: number | null): Promise<void> {
  const notice = savingNotice(sub);
  const badge = noticeBadge(notice.kind);
  setBadge(badge.text, badge.color);
  await notifyCapture(notice, { tabId });
}
