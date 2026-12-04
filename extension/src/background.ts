import { extractArticleFromHtml } from './lib/article';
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
    await succeed(`离线队列已同步 ${synced} 条${remaining.length > 0 ? `（剩余 ${remaining.length} 条）` : ''}`);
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

async function sendOrQueue(payload: CapturePayload, label: string): Promise<void> {
  const limitIssue = checkPayloadLimits(payload);
  if (limitIssue) {
    await fail(limitIssue);
    return;
  }
  const token = await loadToken();
  if (!token) {
    await fail('尚未配对：点击工具栏的 Fullfold 图标，输入 6 位配对码后再保存。');
    return;
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, label);
    await scheduleOfflineAlarmIfNeeded();
    await succeed(`桌面端未运行，已暂存离线队列（共 ${count} 条），打开 Fullfold 后自动同步`);
    return;
  }

  const result = await sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, label);
      await scheduleOfflineAlarmIfNeeded();
      await succeed(`连接中断，已暂存离线队列（共 ${count} 条）`);
      return;
    }
    if (result.code === 'unauthorized') await clearToken();
    await fail(result.message);
    return;
  }

  const report = result.report;
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  await succeed(`${label}：${parts.join('，')}`);
}

async function handleSaveImage(srcUrl: string, tab: chrome.tabs.Tab): Promise<void> {
  try {
    setBadge('…', '#0a84ff');
    const details = await lookupImage(tab.id as number, srcUrl);
    const pageUrl = tab.url || details?.pageUrl || '';
    const pageTitle = tab.title || details?.pageTitle || '';
    if (!pageUrl) {
      await fail('存图失败：无法获取页面地址，请刷新页面后重试。');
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
    await sendOrQueue(payload, '已存入 Fullfold');
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    await fail(`存图失败：${detail}`);
  }
}

async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  try {
    if (!tab.id || !tab.url || !/^https?:\/\//i.test(tab.url)) {
      await fail('当前页面不支持保存文章（仅支持 http/https 网页）。');
      return;
    }
    setBadge('…', '#0a84ff');
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => {
        // 先克隆并还原懒加载图片属性（不改原页面 DOM）
        const clone = document.documentElement.cloneNode(true) as HTMLElement;
        const lazyAttrs = ['data-src', 'data-actualsrc', 'data-original', 'data-lazy-src', 'data-url'];
        for (const img of Array.from(clone.querySelectorAll('img'))) {
          const cur = (img.getAttribute('src') || '').trim();
          const placeholder =
            !cur ||
            cur.startsWith('data:image/svg') ||
            cur.startsWith('data:image/gif') ||
            cur.startsWith('blob:');
          if (placeholder) {
            for (const attr of lazyAttrs) {
              const v = (img.getAttribute(attr) || '').trim();
              if (v && !/^(data|blob|javascript):/i.test(v)) {
                try {
                  img.setAttribute('src', new URL(v, location.href).href);
                  break;
                } catch {
                  // ignore
                }
              }
            }
          }
        }
        return {
          html: '<!doctype html>\n' + clone.outerHTML,
          url: location.href,
          title: document.title,
        };
      },
    });
    const page = injection?.result;
    if (!page?.html) {
      await fail('无法读取页面内容。');
      return;
    }

    const extraction = await extractArticleFromHtml(page.url, page.title, page.html);
    if (!extraction.ok) {
      await fail(extraction.error);
      return;
    }
    const article = extraction.article;
    const source = sourceFromPage(page.url, page.title);
    source.title = article.title || source.title;
    source.site = article.site || source.site;
    source.author = article.author;
    source.published_at = article.published_at;
    source.excerpt = article.excerpt;

    const rawPayload = buildArticlePayload(source, {
      markdown: article.markdown,
      html: article.html,
      text: article.text,
      cover: article.cover,
      inlineImages: article.inlineImages,
    });
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, page.url);
    await sendOrQueue(payload, '已保存文章');
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    await fail(`保存文章失败：${detail}`);
  }
}

async function handleSaveSelection(selectionText: string, tab: chrome.tabs.Tab): Promise<void> {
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
    await sendOrQueue(payload, '已保存片段');
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    await fail(`保存片段失败：${detail}`);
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

async function succeed(message: string): Promise<void> {
  setBadge('✓', '#2e7d32');
  scheduleBadgeClear();
  await saveLastResult({ at: Date.now(), ok: true, message });
}

async function fail(message: string): Promise<void> {
  setBadge('!', '#c62828');
  scheduleBadgeClear();
  await saveLastResult({ at: Date.now(), ok: false, message });
}
