import { extractArticleFromTab, isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import type { ExtractedArticle } from './lib/article';
import { probeBridge, sendCapture } from './lib/bridge';
import { enrichPayloadWithImageBytes, installPreviewRefererRules, upgradeImageUrl } from './lib/imageFetch';
import { captureBestSiteIcon, defaultSiteIconUrl } from './lib/siteIcon';
import {
  articleImageOverflowNotice,
  articleImageQueuedNotice,
  articleImageStats,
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
import { SWEEP_OVERLAY_MESSAGE } from './lib/snapshotSweep';

const MENU_SAVE_IMAGE = 'fullfold-save-image';
const MENU_SAVE_ARTICLE = 'fullfold-save-article';
const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = '当前页面不支持保存文章（仅支持 http/https 网页）。';

let menuChain: Promise<void> = Promise.resolve();

/** 所有菜单重建都走同一条串行链，避免 removeAll 与创建交错。 */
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
            resolve();
          });
        }),
    )
    .catch(() => undefined);
  return menuChain;
}

ensureMenus();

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
  return false;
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
  options: { deferSuccess?: boolean; note?: string } = {},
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

/** 把提取好的整页文章构建为载荷、本地化图片并发送。 */
async function sendExtractedArticle(
  article: ExtractedArticle,
  page: { url: string; title: string; iconCandidates?: string[] },
  tab: chrome.tabs.Tab,
  label: string,
  options: { deferSuccess?: boolean; note?: string } = {},
): Promise<{ report: CaptureReport; imagesSent: number } | null> {
  const tabId = tab.id ?? null;
  // 站点图标：页面声明的 icon → 浏览器 favIconUrl → 站点根兜底；失败不影响保存。
  const siteUrl = page.url || tab.url || '';
  const siteIcon = await captureBestSiteIcon(
    [...(page.iconCandidates ?? []), tab.favIconUrl, defaultSiteIconUrl(siteUrl)],
    {},
    siteUrl,
  );
  const rawPayload = buildExtractedArticlePayload(article, page, tab, { siteIcon });
  await showSaving(`正在本地化 ${rawPayload.images.length} 张配图与快照…`, tabId);
  const { payload } = await enrichPayloadWithImageBytes(rawPayload, rawPayload.source.url);
  const report = await sendOrQueue(payload, label, tabId, options);
  return report ? { report, imagesSent: payload.images.length } : null;
}

/** 整页提取结果形状。 */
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

/** 整页文章保存流程：提取 → 本地化配图 → 发送并提示结果。 */
async function saveExtractedArticle(
  tab: chrome.tabs.Tab,
  tabId: number,
  label: string,
  extract: () => Promise<ExtractedPage>,
): Promise<SaveOutcome> {
  const page = await extract();
  if (!page.extraction.ok) {
    return { kind: 'extract_failed', error: page.extraction.error };
  }
  const stats = articleImageStats(page.extraction.article);
  const sent = await sendExtractedArticle(page.extraction.article, page, tab, label, {
    deferSuccess: true,
    // 离线队列同样要能看到超限信息，避免静默只暂存前 N 张。
    note: articleImageQueuedNotice(stats.total, stats.kept),
  });
  if (!sent) return { kind: 'not_saved' };

  const duplicate = sent.report.accepted === 0 && sent.report.duplicates > 0;
  if (duplicate) {
    await announce({ kind: 'info', title: label, sub: '文章已存在。' }, label, false, tabId);
    return { kind: 'saved', duplicate: true, detail: '文章已存在' };
  }
  const imagesFailed = sent.report.failed.length;
  const imagesSaved = Math.max(0, sent.imagesSent - imagesFailed);
  const parts = [`新增 ${sent.report.accepted}`];
  if (sent.report.duplicates > 0) parts.push(`重复 ${sent.report.duplicates}`);
  if (imagesSaved > 0) parts.push(`图片 ${imagesSaved}`);
  if (imagesFailed > 0) parts.push(`图片失败 ${imagesFailed}`);
  // 超限与下载失败分开说明：超出单篇上限的图片根本没进载荷。
  const overflow = articleImageOverflowNotice(stats.total, sent.imagesSent);
  if (overflow) parts.push(overflow);
  const detail = parts.join('，');
  await announce(
    captureSuccessNotice(label, `${detail}，可在桌面端收件箱查看。`),
    `${label}：${detail}`,
    true,
    tabId,
  );
  return { kind: 'saved', duplicate: false, detail };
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
      .get([X_THREAD_PREF_KEY])
      .catch(() => ({}) as Record<string, unknown>);
    const prefs = {
      [X_THREAD_PREF_KEY]: stored[X_THREAD_PREF_KEY] !== false,
    };
    const result = await saveExtractedArticle(tab, id, '已保存文章', () =>
      extractArticleFromTab(id, {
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
