import { extractArticleFromTab, isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import type { ExtractedArticle } from './lib/article';
import { probeBridge, sendCapture, sendVideoCapture, sendVideoSession } from './lib/bridge';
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
  loadVideoCookieConsent,
  saveLastResult,
  saveOfflineQueue,
  saveVideoCookieConsent,
} from './lib/session';
import type { CapturePayload, CaptureReport, VideoCapturePayload } from './lib/types';
import { captureFailureNotice, captureSuccessNotice, noticeBadge, notifyCapture, offlineQueuedNotice, savingNotice, unpairedNotice } from './lib/notify';
import type { Notice } from './lib/notify';
import { deliverCaptureWithReport } from './lib/captureFlow';
import { describeFailure } from './lib/errors';
import { SWEEP_OVERLAY_MESSAGE } from './lib/snapshotSweep';
import {
  MENU_SAVE_ARTICLE,
  MENU_SAVE_IMAGE,
  MENU_SAVE_VIDEO,
  installMenus,
} from './lib/menus';
import {
  buildCookieHeader,
  buildVideoPayload,
  checkVideoPayloadSize,
  collectPageVideo,
  isHttpUrl,
  platformFromUrl,
  showVideoCookieConsent,
} from './lib/video';
import type { PageVideoInfo } from './lib/video';

const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = '当前页面不支持保存文章（仅支持 http/https 网页）。';
const VIDEO_SESSION_TTL_MS = 10 * 60 * 1000;

let menuChain: Promise<void> = Promise.resolve();

/**
 * 所有菜单重建都走同一条串行链，避免 removeAll 与创建交错。
 * 视频菜单依赖桌面端能力位：探测不到（未启动 / 旧版）时只注册存图与存文章。
 */
function ensureMenus(): Promise<void> {
  menuChain = menuChain
    .then(async () => {
      try {
        await installMenus(chrome.contextMenus, () => probeBridge());
      } catch {
        // 菜单注册失败不影响其它功能；下次 onInstalled / onStartup / 弹窗打开会重试。
      }
    })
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
  } else if (info.menuItemId === MENU_SAVE_VIDEO) {
    void handleSaveVideo(info, tab);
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
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'refresh-menus') {
    void ensureMenus().then(() => sendResponse({ ok: true }));
    return true;
  }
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
    // 视频条目只投递元数据请求；会话转交只在用户已同意时补做（不弹窗打扰）。
    const res =
      item.route === 'video'
        ? await flushVideoItem(probe.port, token, item.payload as VideoCapturePayload)
        : await sendCapture(probe.port, token, item.payload as CapturePayload);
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

// ---------- 视频封面登记（M1：只存元数据，视频字节由桌面端手动下载） ----------

/** 右键「存视频」：采集页面 / <video> 元数据 → 桌面端 202 受理 → 必要时转交一次性登录态。 */
async function handleSaveVideo(
  info: chrome.contextMenus.OnClickData,
  tab: chrome.tabs.Tab,
): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    const pageUrl = tab.url || '';
    if (!tab.id || !isCapturablePage(pageUrl)) {
      await failWith(UNSUPPORTED_PAGE_ERROR, null);
      return;
    }
    await showSaving('正在登记视频封面…', tabId);
    let details: PageVideoInfo | null = null;
    try {
      const [injection] = await chrome.scripting.executeScript({
        target: { tabId: tab.id },
        func: collectPageVideo,
      });
      details = (injection?.result as PageVideoInfo | null) ?? null;
    } catch {
      details = null;
    }
    // 右键点在 <video> 上时优先用它给的直链；blob:/data: 由 buildVideoPayload 丢弃。
    const payload = buildVideoPayload({
      pageUrl,
      mediaUrl: isHttpUrl(info.srcUrl) ? info.srcUrl : details?.mediaUrl ?? null,
      poster: details?.poster ?? null,
      title: tab.title || details?.pageTitle || '',
      platform: platformFromUrl(pageUrl),
    });
    const limitIssue = checkVideoPayloadSize(payload);
    if (limitIssue) {
      await failWith(limitIssue, tabId);
      return;
    }
    await deliverVideoPayload(payload, tabId);
  } catch (error) {
    await failWith(error, tabId, '保存视频失败：');
  }
}

/** 投递视频元数据；桥未开时只把元数据排入现有离线队列。 */
async function deliverVideoPayload(
  payload: VideoCapturePayload,
  tabId: number | null,
): Promise<void> {
  const token = await loadToken();
  if (!token) {
    const notice = unpairedNotice();
    await announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return;
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    await queueVideoPayload(payload, tabId);
    return;
  }
  const result = await sendVideoCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      await queueVideoPayload(payload, tabId);
      return;
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      const notice = unpairedNotice();
      await announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return;
    }
    const reason = describeFailure(result.message).message;
    await announce(captureFailureNotice(reason), reason, false, tabId);
    return;
  }
  // 桌面端判定需要登录态时，才读取并一次性转交当前站点 Cookie（首次弹隐私说明）。
  let sessionNote = '';
  if (result.needSession === 'xiaohongshu' && payload.platform === 'xiaohongshu') {
    const agreed = (await loadVideoCookieConsent()) || (await askVideoCookieConsent(tabId));
    if (agreed) {
      const transferred = await transferVideoSession(probe.port, token, payload.page_url, 'xiaohongshu');
      if (transferred) sessionNote = '，登录状态已一次性转交';
    } else {
      sessionNote = '；未转交登录状态，小红书视频可能下载失败';
    }
  }
  await announce(
    captureSuccessNotice('已存视频封面', `视频可在桌面端手动下载${sessionNote}。`),
    `已登记视频 ${result.jobId}${sessionNote}`,
    true,
    tabId,
  );
}

async function queueVideoPayload(payload: VideoCapturePayload, tabId: number | null): Promise<void> {
  const count = await enqueueOffline(payload, '已存视频封面', 'video');
  await scheduleOfflineAlarmIfNeeded();
  const notice = offlineQueuedNotice(count);
  notice.sub = `${notice.sub} 视频只暂存元数据，打开桌面端后自动登记。`;
  await announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
}

/** 离线队列里的视频条目：投递元数据；已同意且桌面端要求时补做会话转交。 */
async function flushVideoItem(
  port: number,
  token: string,
  payload: VideoCapturePayload,
) {
  const result = await sendVideoCapture(port, token, payload);
  if (!result.ok) return result;
  if (result.needSession === 'xiaohongshu' && payload.platform === 'xiaohongshu') {
    if (await loadVideoCookieConsent()) {
      await transferVideoSession(port, token, payload.page_url, 'xiaohongshu');
    }
  }
  return { ok: true as const };
}

/** 首次使用前弹一次隐私说明；同意后记住（只记布尔值）。 */
async function askVideoCookieConsent(tabId: number | null): Promise<boolean> {
  if (tabId === null) return false;
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId },
      func: showVideoCookieConsent,
    });
    const agreed = injection?.result === true;
    if (agreed) await saveVideoCookieConsent();
    return agreed;
  } catch {
    return false;
  }
}

/**
 * 读取当前站点的 Cookie 并一次性交给桌面端。
 * `chrome.cookies.getAll({url})` 天然限定在该页面所属站点；Cookie 内容不进日志、不落盘。
 */
async function transferVideoSession(
  port: number,
  token: string,
  pageUrl: string,
  platform: 'xiaohongshu',
): Promise<boolean> {
  if (!isHttpUrl(pageUrl)) return false;
  const cookieApi = chrome.cookies;
  if (!cookieApi?.getAll) return false;
  const cookies = await cookieApi.getAll({ url: pageUrl }).catch(() => []);
  const header = buildCookieHeader(cookies);
  if (!header) return false;
  const result = await sendVideoSession(port, token, {
    platform,
    cookie_header: header,
    expires_at: new Date(Date.now() + VIDEO_SESSION_TTL_MS).toISOString(),
  });
  return result.ok;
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
