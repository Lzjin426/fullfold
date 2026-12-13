import { extractArticleFromTab, isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import type { ExtractedArticle } from './lib/article';
import { openItem, probeBridge, sendCapture, sendVideoCapture, sendVideoSession } from './lib/bridge';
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
  recordOfflineFailures,
  saveLastResult,
  saveOfflineQueue,
} from './lib/session';
import type { CapturePayload, CaptureReport, VideoCapturePayload, VideoPlatform } from './lib/types';
import { runSaveTask } from './lib/saveTasks';
import type { SaveFinish, SaveTask } from './lib/saveTasks';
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
import { buildCookieHeader, isHttpUrl, platformFromUrl } from './lib/video';
import { isPermanentFailure, isRetryLater } from './lib/offlinePolicy';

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
    void flushOfflineQueue({ manual: true }).then((res) => sendResponse(res));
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
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'save-task') {
    const task = (msg as { task?: SaveTask }).task;
    if (isSaveTask(task) && !runningTasks.has(task.taskId)) {
      runningTasks.set(task.taskId, { cancelled: false });
      void executeSaveTask(task);
      sendResponse({ ok: true });
    } else {
      sendResponse({ ok: false });
    }
    return true;
  }
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'cancel-save-task') {
    const taskId = (msg as { taskId?: unknown }).taskId;
    const state = typeof taskId === 'string' ? runningTasks.get(taskId) : undefined;
    if (state) state.cancelled = true;
    sendResponse({ ok: Boolean(state) });
    return true;
  }
  if (typeof msg === 'object' && msg !== null && (msg as { type?: string }).type === 'open-item') {
    const id = (msg as { id?: unknown }).id;
    if (typeof id === 'string' && id.length > 0) {
      void openSavedItem(id);
      sendResponse({ ok: true });
    } else {
      sendResponse({ ok: false });
    }
    return true;
  }
  return false;
});

const LAST_SAVED_KEY = 'Fullfold.lastSavedItem';

interface RunningTask {
  cancelled: boolean;
}

/** 正在后台运行的保存任务：弹窗关掉后仍在这里继续，只按 ID 记取消位。 */
const runningTasks = new Map<string, RunningTask>();

function isSaveTask(value: unknown): value is SaveTask {
  if (typeof value !== 'object' || value === null) return false;
  const task = value as Partial<SaveTask>;
  return (
    typeof task.taskId === 'string' &&
    (task.kind === 'article' || task.kind === 'images' || task.kind === 'video') &&
    typeof task.tabId === 'number' &&
    typeof task.pageUrl === 'string' &&
    typeof task.label === 'string'
  );
}

/** 后台执行保存任务：进度/结果回传弹窗（关着就丢弃），角标与通知始终更新。 */
async function executeSaveTask(task: SaveTask): Promise<void> {
  const state = runningTasks.get(task.taskId);
  const saving = savingNotice(task.kind === 'video' ? '正在登记视频…' : '正在保存到 Fullfold…');
  const savingBadge = noticeBadge(saving.kind);
  setBadge(savingBadge.text, savingBadge.color);
  void notifyCapture(saving, { tabId: task.tabId });
  const hooks = {
    send: (message: SaveFinish | { type: 'save-progress' }) => {
      // 弹窗关闭时没有接收者，sendMessage 会 reject：忽略即可，任务不受影响。
      void chrome.runtime.sendMessage(message).catch(() => undefined);
    },
    announce,
    afterQueue: scheduleOfflineAlarmIfNeeded,
    isCancelled: () => state?.cancelled === true,
  };
  try {
    const result = await runSaveTask(task, hooks);
    const savedId = result.savedIds?.[0];
    if (result.outcome === 'saved' && savedId) {
      await chrome.storage.local
        .set({ [LAST_SAVED_KEY]: { id: savedId, at: Date.now(), label: task.label } })
        .catch(() => undefined);
    }
  } finally {
    runningTasks.delete(task.taskId);
  }
}

/** 通知点击 / 弹窗「在 Fullfold 中打开」：让桌面端定位到刚保存或已存在的条目。 */
async function openSavedItem(id: string): Promise<void> {
  const token = await loadToken();
  if (!token) {
    const notice = unpairedNotice();
    await announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, null);
    return;
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    const notice = offlineQueuedNotice(1);
    notice.title = '暂时连不上 Fullfold 桌面端';
    notice.sub = '请先打开软件，再回来点一次「在 Fullfold 中打开」。';
    await announce(notice, `${notice.title}：${notice.sub}`, false, null);
    return;
  }
  const result = await openItem(probe.port, token, id);
  if (!result.ok) {
    const reason = describeFailure(result.message).message;
    await announce(captureFailureNotice(reason), reason, false, null);
  }
}

chrome.notifications.onClicked.addListener(() => {
  void chrome.storage.local.get(LAST_SAVED_KEY).then((data) => {
    const saved = (data as Record<string, unknown>)[LAST_SAVED_KEY];
    const id =
      typeof saved === 'object' && saved !== null && typeof (saved as { id?: unknown }).id === 'string'
        ? (saved as { id: string }).id
        : null;
    if (id) void openSavedItem(id);
  });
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

/**
 * 同步离线队列。
 *
 * 保留策略：桌面端未开（`not_running` / `network_error`）、未选库（`no_library`）
 * 与桌面端内部错误（`unavailable` / `server_error` 等 5xx）一律原地保留并继续等下次；
 * 真正不可恢复的（请求格式错误、内容超限、不再支持的捕获类型）移入可见失败列表，
 * 绝不悄悄消失。`manual` 由弹窗手动触发，只有手动同步才提示「尚未打开储存库」。
 */
export async function flushOfflineQueue(
  options: { manual?: boolean } = {},
): Promise<{ synced: number; remaining: number; failed: number }> {
  const queue = await loadOfflineQueue();
  if (queue.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
    return { synced: 0, remaining: 0, failed: 0 };
  }
  const token = await loadToken();
  if (!token) return { synced: 0, remaining: queue.length, failed: 0 };
  const probe = await probeBridge();
  if (!probe.ok) {
    if (options.manual) {
      const notice = offlineQueuedNotice(queue.length);
      notice.title = '暂时还连不上 Fullfold 桌面端';
      await announce(notice, `${notice.title}：内容会继续留在离线队列。`, false, null);
    }
    return { synced: 0, remaining: queue.length, failed: 0 };
  }

  const remaining: typeof queue = [];
  const permanent: Array<{ label: string; reason: string }> = [];
  let synced = 0;
  let needsLibrary = false;
  for (let i = 0; i < queue.length; i += 1) {
    const item = queue[i];
    // 视频条目只投递元数据请求；会话转交只在用户已同意时补做（不弹窗打扰）。
    const res =
      item.route === 'video'
        ? await flushVideoItem(probe.port, token, item.payload as VideoCapturePayload)
        : await sendCapture(probe.port, token, item.payload as CapturePayload);
    if (res.ok) {
      synced += 1;
      continue;
    }
    if (res.code === 'unauthorized') {
      await clearToken();
      remaining.push(...queue.slice(i));
      break;
    }
    if (res.code === 'no_library') {
      // 桌面端还没选库：保留整批，等用户打开库后自动补存。
      needsLibrary = true;
      remaining.push(...queue.slice(i));
      break;
    }
    if (isRetryLater(res.code)) {
      remaining.push(...queue.slice(i));
      break;
    }
    // 真正不可恢复：进失败列表，用户仍能看到标签并手动重存。
    if (isPermanentFailure(res.code)) {
      permanent.push({ label: item.label, reason: res.message });
    }
  }
  await saveOfflineQueue(remaining);
  if (permanent.length > 0) {
    const total = await recordOfflineFailures(permanent);
    const notice = captureFailureNotice(
      `有 ${permanent.length} 条内容无法自动同步，已移到离线失败列表（共 ${total} 条）。`,
    );
    notice.title = '部分内容需要重新保存';
    await announce(notice, `离线失败 ${permanent.length} 条`, false, null);
  }
  if (remaining.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
  if (needsLibrary) {
    await chrome.action.setBadgeBackgroundColor({ color: '#D97706' });
    await chrome.action.setBadgeText({ text: '!' });
    if (options.manual) {
      const notice = offlineQueuedNotice(remaining.length);
      notice.title = '桌面端尚未打开储存库';
      notice.sub = `桌面端还没有选择储存库，这 ${remaining.length} 条继续安全暂存；打开库后会自动补存。`;
      await announce(notice, `${notice.title}：${notice.sub}`, false, null);
    }
  }
  if (synced > 0) {
    const detail = `${synced} 条${remaining.length > 0 ? `（剩余 ${remaining.length} 条待同步）` : ''}`;
    await succeed(captureSuccessNotice('离线队列已同步', `已补存入 Fullfold ${detail}。`), `离线队列已同步 ${synced} 条`);
  }
  return { synced, remaining: remaining.length, failed: permanent.length };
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

// ---------- 视频登记（后台任务：只存信息与封面，视频字节由桌面端下载） ----------

/** 右键「存视频」：交给后台任务，右键点击者立刻返回。 */
async function handleSaveVideo(
  info: chrome.contextMenus.OnClickData,
  tab: chrome.tabs.Tab,
): Promise<void> {
  const pageUrl = tab.url || '';
  if (!tab.id || !isCapturablePage(pageUrl)) {
    await failWith(UNSUPPORTED_PAGE_ERROR, null);
    return;
  }
  const task: SaveTask = {
    taskId: `menu-video-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    kind: 'video',
    tabId: tab.id,
    pageUrl,
    pageTitle: tab.title || '',
    label: '已存视频',
    options: {},
    platform: platformFromUrl(pageUrl),
    mediaUrl: info.srcUrl,
  };
  runningTasks.set(task.taskId, { cancelled: false });
  void executeSaveTask(task);
}

/** 离线队列里的视频条目：投递元数据；已同意且桌面端要求时补做会话转交。 */
async function flushVideoItem(
  port: number,
  token: string,
  payload: VideoCapturePayload,
) {
  const result = await sendVideoCapture(port, token, payload);
  if (!result.ok) return result;
  if (result.needSession && result.needSession === payload.platform) {
    if (await loadVideoCookieConsent()) {
      await transferVideoSession(port, token, payload.page_url, payload.platform);
    }
  }
  return { ok: true as const };
}

/**
 * 读取当前站点的 Cookie 并一次性交给桌面端。
 * `chrome.cookies.getAll({url})` 天然限定在该页面所属站点；Cookie 内容不进日志、不落盘。
 */
async function transferVideoSession(
  port: number,
  token: string,
  pageUrl: string,
  platform: VideoPlatform,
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
