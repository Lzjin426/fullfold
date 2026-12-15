import { t, tf } from './lib/i18n';
import { isCapturablePage } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import { openItem, probeBridge, sendCapture, sendVideoCapture, sendVideoSession } from './lib/bridge';
import { enrichPayloadWithImageBytes, installPreviewRefererRules, upgradeImageUrl } from './lib/imageFetch';
import { resolveOriginalImageUrl } from './lib/imageResolve';
import {
  buildImagesPayload,
  checkPayloadLimits,
  sourceFromPage,
} from './lib/payload';
import { MAX_PAGE_IMAGES } from './lib/payload';
import {
  buildScreenshotPayload,
  cleanDimension,
  cleanText,
  collectGalleryImages,
  sanitizeCaptureOptions,
} from './lib/contentPayload';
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
import { SESSION_TTL_SECONDS, runSaveTask } from './lib/saveTasks';
import type { ArticleSaveTask, ImagesSaveTask, SaveFinish, SaveTask } from './lib/saveTasks';
import { captureFailureNotice, captureSuccessNotice, noticeBadge, notifyCapture, offlineQueuedNotice, savingNotice, unpairedNotice } from './lib/notify';
import type { Notice } from './lib/notify';
import { deliverCaptureWithReport } from './lib/captureFlow';
import type { DeliverResult } from './lib/captureFlow';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_GALLERY_SAVE,
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_SCREENSHOT,
  type ActionResult,
  type GallerySaveMessage,
  type SavePageImageMessage,
  type SaveScreenshotMessage,
} from './lib/contentMessages';
import { describeFailure } from './lib/errors';
import { editionOf } from './lib/edition';
import { SWEEP_OVERLAY_MESSAGE } from './lib/snapshotSweep';
import {
  MENU_SAVE_ARTICLE,
  MENU_SAVE_IMAGE,
  MENU_SAVE_VIDEO,
  installMenus,
} from './lib/menus';
import { buildPrioritizedCookieHeader, buildStructuredCookies, collectPlatformCookies, isHttpUrl, platformFromUrl } from './lib/video';
import { isPermanentFailure, isRetryLater } from './lib/offlinePolicy';

const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = t('当前页面不支持保存文章（仅支持 http/https 网页）。');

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
    ((msg as { type?: string }).type === SWEEP_OVERLAY_MESSAGE ||
      (msg as { type?: string }).type === MSG_CAPTURE_VISIBLE)
  ) {
    void captureVisibleFrame(sender)
      .then((res) => sendResponse(res))
      .catch(() => sendResponse({ ok: false }));
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_SAVE_PAGE_IMAGE
  ) {
    void handleSavePageImageMessage(msg as SavePageImageMessage, sender)
      .then((res) => sendResponse(res))
      .catch(() => sendResponse({ ok: false }));
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_GALLERY_SAVE
  ) {
    void handleGallerySave(msg as GallerySaveMessage, sender)
      .then((res) => sendResponse(res))
      .catch(() => sendResponse({ ok: false }));
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_SAVE_SCREENSHOT
  ) {
    void handleSaveScreenshot(msg as SaveScreenshotMessage, sender)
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
async function executeSaveTask(task: SaveTask): Promise<SaveFinish | null> {
  const state = runningTasks.get(task.taskId);
  const saving = savingNotice(task.kind === 'video' ? t('正在登记视频…') : t('正在保存到 Fullfold…'));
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
    return result;
  } finally {
    runningTasks.delete(task.taskId);
  }
}

/** 通知点击 / 弹窗「在 Fullfold 中打开」：让桌面端定位到刚保存或已存在的条目。 */
async function openSavedItem(id: string): Promise<void> {
  const probe = await probeBridge();
  if (!probe.ok) {
    const notice = offlineQueuedNotice(1);
    notice.title = t('暂时连不上 Fullfold 桌面端');
    notice.sub = t('请先打开软件，再回来点一次「在 Fullfold 中打开」。');
    await announce(notice, `${notice.title}：${notice.sub}`, false, null);
    return;
  }
  const edition = editionOf(probe.health);
  const token = await loadToken(edition);
  if (!token) {
    const notice = unpairedNotice();
    await announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, null);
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
  error?: string;
}> {
  const windowId = sender.tab?.windowId;
  // 只允许当前活跃标签截图：后台标签/跨标签请求直接拒绝，避免截到别的页面。
  if (sender.tab?.active !== true || typeof windowId !== 'number' || !chrome.tabs?.captureVisibleTab) {
    return { ok: false };
  }
  try {
    const dataUrl = await chrome.tabs.captureVisibleTab(windowId, { format: 'png' });
    return dataUrl ? { ok: true, dataUrl } : { ok: false };
  } catch (error) {
    // 把 Chrome 原始错误文案透传给 content script，供限频识别与退避重试。
    return { ok: false, error: error instanceof Error ? error.message : String(error) };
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
  const probe = await probeBridge();
  if (!probe.ok) {
    if (options.manual) {
      const notice = offlineQueuedNotice(queue.length);
      notice.title = t('暂时还连不上 Fullfold 桌面端');
      await announce(notice, tf('{0}：内容会继续留在离线队列。', notice.title), false, null);
    }
    return { synced: 0, remaining: queue.length, failed: 0 };
  }
  const edition = editionOf(probe.health);
  const token = await loadToken(edition);
  if (!token) return { synced: 0, remaining: queue.length, failed: 0 };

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
      await clearToken(edition);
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
      tf('有 {0} 条内容无法自动同步，已移到离线失败列表（共 {1} 条）。', permanent.length, total),
    );
    notice.title = t('部分内容需要重新保存');
    await announce(notice, tf('离线失败 {0} 条', permanent.length), false, null);
  }
  if (remaining.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
  if (needsLibrary) {
    await chrome.action.setBadgeBackgroundColor({ color: '#D97706' });
    await chrome.action.setBadgeText({ text: '!' });
    if (options.manual) {
      const notice = offlineQueuedNotice(remaining.length);
      notice.title = t('桌面端尚未打开储存库');
      notice.sub = tf('桌面端还没有选择储存库，这 {0} 条继续安全暂存；打开库后会自动补存。', remaining.length);
      await announce(notice, `${notice.title}：${notice.sub}`, false, null);
    }
  }
  if (synced > 0) {
    const detail = tf('{0} 条{1}', synced, remaining.length > 0 ? tf('（剩余 {0} 条待同步）', remaining.length) : '');
    await succeed(captureSuccessNotice(t('离线队列已同步'), tf('已补存入 Fullfold {0}。', detail)), tf('离线队列已同步 {0} 条', synced));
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

async function deliverPayload(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  options: { deferSuccess?: boolean; note?: string } = {},
): Promise<DeliverResult> {
  return deliverCaptureWithReport(payload, label, tabId, {
    loadToken,
    probeBridge,
    sendCapture,
    enqueueOffline,
    afterQueue: scheduleOfflineAlarmIfNeeded,
    clearToken,
    checkLimits: checkPayloadLimits,
    announce,
  }, options);
}

async function sendOrQueue(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  options: { deferSuccess?: boolean; note?: string } = {},
): Promise<CaptureReport | null> {
  const delivered = await deliverPayload(payload, label, tabId, options);
  return delivered.report ?? null;
}

/** content script 拖拽 / Alt+右键：解析原图并经统一反防盗链链路保存。 */
async function handleSavePageImageMessage(
  msg: SavePageImageMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const pageUrl = sender.tab?.url || msg.pageUrl || '';
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存图片') };
  const rawUrl = typeof msg.url === 'string' ? msg.url.trim() : '';
  const upgraded = resolveOriginalImageUrl(rawUrl, pageUrl);
  if (!/^https?:\/\//i.test(upgraded)) return { ok: false, message: t('没有找到可保存的图片地址') };
  const tabId = sender.tab?.id ?? null;
  try {
    const rawPayload = buildImagesPayload(
      sourceFromPage(pageUrl, pageTitle),
      [
        {
          url: upgraded,
          alt: cleanText(msg.alt, 300),
          caption: cleanText(msg.caption, 500),
          width: cleanDimension(msg.width),
          height: cleanDimension(msg.height),
        },
      ],
      'cover',
    );
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, pageUrl);
    const delivered = await deliverPayload(payload, t('已存入 Fullfold'), tabId);
    return {
      ok: delivered.outcome === 'saved' || delivered.outcome === 'queued',
      outcome: delivered.outcome,
      detail: delivered.outcome === 'failed' ? t('保存失败，请重试') : undefined,
    };
  } catch (error) {
    const reason = describeFailure(error).message;
    await fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId);
    return { ok: false, outcome: 'failed', message: reason };
  }
}

/** content script 画廊：把用户勾选的原图批量交给统一后台图片任务。 */
async function handleGallerySave(
  msg: GallerySaveMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const pageUrl = sender.tab?.url || msg.pageUrl || '';
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存图片') };
  let images = collectGalleryImages(Array.isArray(msg.images) ? msg.images : [], pageUrl);
  if (images.length === 0) return { ok: false, message: t('还没有选中可保存的图片') };
  let truncationNote: string | undefined;
  if (images.length > MAX_PAGE_IMAGES) {
    images = images.slice(0, MAX_PAGE_IMAGES);
    truncationNote = tf('单次最多 {0} 张，超出的图片未发送。', MAX_PAGE_IMAGES);
  }
  const task: ImagesSaveTask = {
    taskId: `gallery-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    kind: 'images',
    tabId: sender.tab?.id ?? 0,
    pageUrl,
    pageTitle,
    label: tf('已保存 {0} 张图片', images.length),
    options: sanitizeCaptureOptions(msg.options),
    images,
    truncationNote,
  };
  runningTasks.set(task.taskId, { cancelled: false });
  const finish = await executeSaveTask(task);
  if (!finish) return { ok: false, message: t('保存失败，请重试') };
  return {
    ok: finish.outcome === 'saved' || finish.outcome === 'queued',
    outcome: finish.outcome,
    title: finish.title,
    detail: finish.detail,
  };
}

/** content script 截图：把 data URL 直接写入图像库（走同一桥与离线队列）。 */
async function handleSaveScreenshot(
  msg: SaveScreenshotMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const pageUrl = sender.tab?.url || msg.pageUrl || '';
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存图片') };
  const built = buildScreenshotPayload({
    dataUrl: msg.dataUrl,
    pageUrl,
    pageTitle,
    alt: msg.alt,
    width: msg.width,
    height: msg.height,
  });
  if (!built.payload) return { ok: false, message: built.error };
  const limitIssue = checkPayloadLimits(built.payload);
  if (limitIssue) return { ok: false, message: describeFailure(limitIssue).message };
  const delivered = await deliverPayload(built.payload, t('已存入截图'), sender.tab?.id ?? null);
  return {
    ok: delivered.outcome === 'saved' || delivered.outcome === 'queued',
    outcome: delivered.outcome,
    detail: delivered.outcome === 'failed' ? t('保存失败，请重试') : undefined,
  };
}

async function handleSaveImage(srcUrl: string, tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    await showSaving(t('正在下载这张图片并写入 Fullfold…'), tabId);
    const details = await lookupImage(tab.id as number, srcUrl);
    const pageUrl = tab.url || details?.pageUrl || '';
    const pageTitle = tab.title || details?.pageTitle || '';
    if (!pageUrl) {
      const reason = t('无法获取页面地址，请刷新网页后再试。');
      await fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId);
      return;
    }

    const source = sourceFromPage(pageUrl, pageTitle);
    const upgraded = resolveOriginalImageUrl(srcUrl, pageUrl) || upgradeImageUrl(srcUrl);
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
    await sendOrQueue(payload, t('已存入 Fullfold'), tabId);
  } catch (error) {
    const reason = describeFailure(error).message;
    await fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId);
  }
}

/** 把失败原因转成用户可读文案并发出失败提示。 */
async function failWith(raw: unknown, tabId: number | null, prefix = ''): Promise<void> {
  const reason = describeFailure(raw).message;
  await fail(captureFailureNotice(reason), `${prefix}${reason}`, tabId);
}

/** 右键 / 快捷键剪藏：与弹窗「剪藏网页」共用同一套后台文章任务。
 *  统一附带页面视频元数据，并按 VIDEO_AUTO_SESSION_KEY 自动转交内存 Cookie。 */
async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  const pageUrl = tab.url || '';
  if (!tab.id || !isCapturablePage(pageUrl)) {
    await failWith(UNSUPPORTED_PAGE_ERROR, null);
    return;
  }
  const stored = await chrome.storage.local
    .get([X_THREAD_PREF_KEY])
    .catch(() => ({}) as Record<string, unknown>);
  const expandThread = stored[X_THREAD_PREF_KEY] !== false;
  const task: ArticleSaveTask = {
    taskId: `menu-article-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    kind: 'article',
    tabId: tab.id,
    pageUrl,
    pageTitle: tab.title || '',
    label: t('已保存文章'),
    options: {},
    expandThread,
    prefs: { [X_THREAD_PREF_KEY]: expandThread },
  };
  runningTasks.set(task.taskId, { cancelled: false });
  void executeSaveTask(task).catch((error) => failWith(error, tab.id ?? null, t('保存文章失败：')));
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
    label: t('已存视频'),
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

/** 一次性登录态转交：结构化 Cookie + 白名单优先的兼容 header，内容不进日志、不落盘。 */
async function transferVideoSession(
  port: number,
  token: string,
  pageUrl: string,
  platform: VideoPlatform,
): Promise<boolean> {
  if (!isHttpUrl(pageUrl)) return false;
  const cookies = await collectPlatformCookies(platform, pageUrl);
  const header = buildPrioritizedCookieHeader(cookies, platform);
  const structured = buildStructuredCookies(cookies, platform);
  if (!header && structured.length === 0) return false;
  const result = await sendVideoSession(port, token, {
    platform,
    ...(header ? { cookie_header: header } : {}),
    ...(structured.length > 0 ? { cookies: structured } : {}),
    expires_at: new Date(Date.now() + SESSION_TTL_SECONDS * 1000).toISOString(),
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
