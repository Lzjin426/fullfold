import { t, tf } from './lib/i18n';
import { collectImagesFromTab, isCapturablePage, probeSiteInTab } from './lib/tabExtract';
import { X_THREAD_PREF_KEY } from './lib/x';
import { openItem, probeBridge, sendCapture, sendVideoCapture, sendVideoSession } from './lib/bridge';
import { enrichPayloadWithImageBytes, installPreviewRefererRules, upgradeImageUrl } from './lib/imageFetch';
import {
  collectOriginalImageCandidates,
  linkedOriginalFromHref,
  resolveOriginalImageUrl,
} from './lib/imageResolve';
import {
  adaptPayloadForReceiver,
  fallbackDegradedNote,
  formatConvertedDegradedNote,
} from './lib/imageFeedback';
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
  createCaptureRequestId,
  enqueueOffline,
  loadOfflineFailures,
  loadOfflineQueue,
  loadOfflineQueueState,
  loadToken,
  loadVideoCookieConsent,
  mutateOfflineQueue,
  completeOfflineQueueItem,
  failOfflineQueueItem,
  saveLastResult,
  saveOfflineQueue,
  saveVideoCookieConsent,
} from './lib/session';
import type { OfflineQueueItem } from './lib/session';
import type { CapturePayload, CaptureReport, VideoCapturePayload, VideoPlatform } from './lib/types';
import { imageSiteSaveMode, isImageSiteCaptureKind, isImageSiteSource, type ImageSiteSaveMode } from './lib/imageSite';
import { pinterestPageKind } from './lib/sites/pinterest';
import { unsplashPageKind, unsplashPhotoToken } from './lib/sites/unsplashUrl';
import { SESSION_TTL_SECONDS, runSaveTask } from './lib/saveTasks';
import type { ArticleSaveTask, ImagesSaveTask, SaveFinish, SaveTask } from './lib/saveTasks';
import { captureFailureNotice, captureSuccessNotice, noticeBadge, notifyCapture, offlineQueuedNotice, savingNotice, unpairedNotice } from './lib/notify';
import type { Notice } from './lib/notify';
import { withHardTimeout } from './lib/timeout';
import { canonicalXDetailUrl, isXCanonicalHost, normalizeShareUrl, TRACKING_PARAM_RE } from './lib/canonicalUrl';
import { xhsPrivateOpenUrl } from './lib/sites/xhsUrl';
import { deliverCaptureWithReport } from './lib/captureFlow';
import { buildAiChatImagePayload, buildAiChatPayload } from './lib/aiChat/payload';
import { detectAiChatSite, normalizeAiChatUrl } from './lib/aiChat/sites';
import type { AiChatCaptureMessage } from './lib/contentMessages';
import type { DeliverResult } from './lib/captureFlow';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_CONTENT_PING,
  MSG_GALLERY_SAVE,
  MSG_AI_CHAT_CAPTURE,
  MSG_INLINE_CAPTURE,
  MSG_OPEN_GALLERY,
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_PAGE_VIDEO,
  MSG_SAVE_SCREENSHOT,
  type ActionResult,
  type GallerySaveMessage,
  type InlineCaptureMessage,
  type SavePageImageMessage,
  type SavePageVideoMessage,
  type SaveScreenshotMessage,
} from './lib/contentMessages';
import {
  INLINE_SETTING_KEYS,
  inlineSettingsFrom,
  inlineSiteEnabled,
} from './lib/contentSettings';
import { detectInlineSite, isInlineKindForSite } from './lib/inlineClip';
import { describeFailure } from './lib/errors';
import { editionOf } from './lib/edition';
import { SWEEP_OVERLAY_MESSAGE } from './lib/snapshotSweep';
import {
  MENU_SAVE_ARTICLE,
  MENU_SAVE_IMAGE, MENU_SAVE_SELECTION,
  MENU_SAVE_VIDEO,
  installMenus,
} from './lib/menus';
import { buildPrioritizedCookieHeader, buildStructuredCookies, buildVideoPayload, checkVideoPayloadSize, collectPlatformCookies, isHttpUrl, platformFromUrl, samePlatformVideoSource, showVideoCookieConsent, videoCookieConsentCopy } from './lib/video';
import { OFFLINE_REPORT_AUTO_RETRIES, isPermanentFailure, isRetryLater, planOfflineCapture } from './lib/offlinePolicy';
import { VIDEO_SESSION_PLATFORMS } from './lib/types';

const OFFLINE_ALARM = 'fullfold-flush-offline';
const UNSUPPORTED_PAGE_ERROR = t('当前页面不支持保存文章（仅支持 http/https 网页）。');
/** 登录态说明注入框自身 30s 自动取消，外层再加 1s 兜底防止页面脚本阻塞永不回包。 */
const CONSENT_INJECT_TIMEOUT_MS = 31_000;
/** Cookie 读取通常毫秒级；异常挂起时按未读取到登录态继续登记。 */
const COOKIE_COLLECT_TIMEOUT_MS = 5_000;

/** 保证每个消息只回一次包，且通道已断时不抛异常。 */
function respondOnce(sendResponse: (value: unknown) => void): (value: unknown) => void {
  let responded = false;
  return (value) => {
    if (responded) return;
    responded = true;
    try {
      sendResponse(value);
    } catch {
      // 发起页已关闭或消息通道已断开：忽略。
    }
  };
}

/** 异步处理器无论成功失败都必须稳定回包一次。 */
function respondWhenSettled(
  work: Promise<unknown>,
  sendResponse: (value: unknown) => void,
): void {
  const reply = respondOnce(sendResponse);
  void work.then(
    (result) => reply(result),
    () => reply({ ok: false }),
  );
}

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
  } else if (info.menuItemId === MENU_SAVE_SELECTION) {
    const clip = (info.selectionText ?? '').trim();
    if (clip) {
      void chrome.tabs.sendMessage(tab.id, { type: 'fullfold-ai-chat-save', action: 'clip', clip }).catch(() => undefined);
    }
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
    const documentToken =
      typeof (msg as { documentToken?: unknown }).documentToken === 'string' &&
      (msg as { documentToken: string }).documentToken
        ? (msg as { documentToken: string }).documentToken
        : undefined;
    respondWhenSettled(captureVisibleFrame(sender, documentToken), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_SAVE_PAGE_IMAGE
  ) {
    respondWhenSettled(handleSavePageImageMessage(msg as SavePageImageMessage, sender), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_SAVE_PAGE_VIDEO
  ) {
    respondWhenSettled(handleSavePageVideoMessage(msg as SavePageVideoMessage, sender), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_GALLERY_SAVE
  ) {
    respondWhenSettled(handleGallerySave(msg as GallerySaveMessage, sender), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_SAVE_SCREENSHOT
  ) {
    respondWhenSettled(handleSaveScreenshot(msg as SaveScreenshotMessage, sender), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_AI_CHAT_CAPTURE
  ) {
    respondWhenSettled(handleAiChatCaptureMessage(msg as AiChatCaptureMessage, sender), sendResponse);
    return true;
  }
  if (
    typeof msg === 'object' &&
    msg !== null &&
    (msg as { type?: string }).type === MSG_INLINE_CAPTURE
  ) {
    respondWhenSettled(
      handleInlineCaptureMessage(msg as InlineCaptureMessage, sender),
      sendResponse,
    );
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
  const silentNotice = task.silentNotice === true;
  if (!silentNotice) void notifyCapture(saving, { tabId: task.tabId });
  const hooks = {
    send: (message: SaveFinish | { type: 'save-progress' }) => {
      // 弹窗关闭时没有接收者，sendMessage 会 reject：忽略即可，任务不受影响。
      void chrome.runtime.sendMessage(message).catch(() => undefined);
    },
    announce: silentNotice ? announceQuiet : announce,
    afterQueue: scheduleOfflineAlarmIfNeeded,
    isCancelled: () => state?.cancelled === true,
  };
  try {
    const result = await runSaveTask(task, hooks);
    const savedId = result?.savedIds?.[0];
    if (result?.outcome === 'saved' && savedId) {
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

/**
 * 快照/区域截图前抓当前可见画面；只靠既有 activeTab 权限，不新增 manifest 权限。
 *
 * captureVisibleTab 只能指定窗口、不能指定标签页。必须把结果和发起请求的
 * 来源标签 / 窗口 / 文档实例绑定：采集前先挂上标签与窗口事件监听，采集期间
 * 只要出现同窗切签（含 A→B→A）、同网址重载/导航、切窗、标签移除或替换，就记录
 * 失效并在返回前丢弃整帧；采集前后再核对活动标签、URL、窗口焦点与内容脚本
 * 的文档令牌（令牌不同的新文档会答不上来）。无论成功失败都在 finally 清理监听，
 * 绝不把不确定的画面交给内容页、剪贴板或图库。
 */
interface CaptureVisibleFrameResult {
  ok: boolean;
  dataUrl?: string;
  error?: string;
  code?: string;
}

function sameDocumentUrl(a: string, b: string): boolean {
  return a.split('#')[0] === b.split('#')[0];
}

async function pingSourceDocument(
  tabId: number,
  frameId: number | undefined,
  expectedToken: string,
): Promise<boolean> {
  try {
    const send = chrome.tabs?.sendMessage;
    if (typeof send !== 'function') return false;
    const response = await send(
      tabId,
      { type: MSG_CONTENT_PING },
      typeof frameId === 'number' ? { frameId } : undefined,
    );
    return (
      typeof response === 'object' &&
      response !== null &&
      (response as { token?: unknown }).token === expectedToken
    );
  } catch {
    return false;
  }
}

async function captureVisibleFrame(
  sender: chrome.runtime.MessageSender,
  sourceDocumentToken?: string,
): Promise<CaptureVisibleFrameResult> {
  const tab = sender.tab;
  const tabId = tab?.id;
  const windowId = tab?.windowId;
  const hasEvent = (event: unknown): boolean => {
    const candidate = event as { addListener?: unknown; removeListener?: unknown } | undefined;
    return (
      typeof candidate?.addListener === 'function' &&
      typeof candidate?.removeListener === 'function'
    );
  };
  if (
    typeof tabId !== 'number' ||
    typeof windowId !== 'number' ||
    typeof chrome.tabs?.captureVisibleTab !== 'function'
  ) {
    return { ok: false, code: 'unsupported', error: 'capture-unavailable' };
  }
  // 缺少核验来源所需的 API 时禁止猜测性截图（宁可不截，也不误截别的页面）。
  if (
    typeof chrome.tabs?.get !== 'function' ||
    !hasEvent(chrome.tabs?.onActivated) ||
    !hasEvent(chrome.tabs?.onUpdated) ||
    typeof chrome.windows?.get !== 'function' ||
    !hasEvent(chrome.windows?.onFocusChanged)
  ) {
    return { ok: false, code: 'unsupported', error: 'source-verification-unavailable' };
  }
  // 只允许当前活跃标签截图：后台标签/跨标签请求直接拒绝，避免截到别的页面。
  if (tab?.active !== true) {
    return { ok: false, code: 'inactive-tab', error: 'tab-not-active' };
  }

  const frameId = typeof sender.frameId === 'number' ? sender.frameId : undefined;
  const sourceUrl =
    (typeof sender.url === 'string' && sender.url ? sender.url : '') ||
    (typeof tab.url === 'string' ? tab.url : '');
  let invalidated: string | null = null;
  const invalidate = (reason: string): void => {
    if (!invalidated) invalidated = reason;
  };
  const disposers: Array<() => void> = [];
  const subscribe = (
    event:
      | {
          addListener?: (listener: (...args: any[]) => void) => void;
          removeListener?: (listener: (...args: any[]) => void) => void;
        }
      | undefined,
    handler: (...args: any[]) => void,
  ): void => {
    if (!event?.addListener) return;
    const guarded = (...args: any[]): void => {
      try {
        handler(...args);
      } catch {
        invalidate('capture event check failed');
      }
    };
    try {
      event.addListener(guarded);
      disposers.push(() => {
        try {
          event.removeListener?.(guarded);
        } catch {
          // 旧浏览器/失效上下文无法解绑时忽略，避免盖住真正的截图结果。
        }
      });
    } catch {
      // 关键事件监听挂不上时按“来源不确定”处理，后续会丢弃这次采集。
      invalidate('capture guard unavailable');
    }
  };

  try {
    subscribe(chrome.tabs?.onActivated, (info: { tabId?: number; windowId?: number } | undefined) => {
      // 同窗切签即使又切回 A 也已经失活过，结果可能来自 B，必须丢弃。
      if (!info || info.windowId === undefined || info.windowId === windowId) {
        invalidate('tab activated');
      }
    });
    subscribe(
      chrome.tabs?.onUpdated,
      (
        updatedTabId: number,
        changeInfo: { status?: string; url?: string; discarded?: boolean } | undefined,
      ) => {
        if (updatedTabId !== tabId) return;
        if (
          changeInfo?.status === 'loading' ||
          typeof changeInfo?.url === 'string' ||
          changeInfo?.discarded === true
        ) {
          invalidate('tab navigated or reloaded');
        }
      },
    );
    subscribe(chrome.tabs?.onRemoved, (removedTabId: number) => {
      if (removedTabId === tabId) invalidate('tab removed');
    });
    subscribe(chrome.tabs?.onReplaced, (addedTabId: number, removedTabId: number) => {
      if (addedTabId === tabId || removedTabId === tabId) invalidate('tab replaced');
    });
    subscribe(chrome.tabs?.onDetached, (detachedTabId: number) => {
      if (detachedTabId === tabId) invalidate('tab detached');
    });
    subscribe(chrome.tabs?.onAttached, (attachedTabId: number) => {
      if (attachedTabId === tabId) invalidate('tab attached');
    });
    subscribe(chrome.windows?.onFocusChanged, (focusedWindowId: number) => {
      if (focusedWindowId !== windowId) invalidate('window focus changed');
    });
    subscribe(chrome.windows?.onRemoved, (removedWindowId: number) => {
      if (removedWindowId === windowId) invalidate('window removed');
    });

    const invalidatedResult = (): CaptureVisibleFrameResult | null =>
      invalidated
        ? { ok: false, code: 'tab-switched', error: `${invalidated} during capture` }
        : null;

    const readTab = async (): Promise<chrome.tabs.Tab | null> => {
      try {
        return await chrome.tabs.get(tabId);
      } catch {
        return null;
      }
    };
    const readWindowFocused = async (): Promise<boolean | null> => {
      try {
        const win = await chrome.windows.get(windowId);
        const focused = (win as { focused?: unknown } | undefined)?.focused;
        return typeof focused === 'boolean' ? focused : null;
      } catch {
        return false;
      }
    };
    const checkTab = (current: chrome.tabs.Tab | null, phase: 'before' | 'after'): CaptureVisibleFrameResult | null => {
      if (!current || current.active !== true || current.windowId !== windowId) {
        return phase === 'before'
          ? { ok: false, code: 'inactive-tab', error: 'tab-changed' }
          : { ok: false, code: 'tab-switched', error: 'tab switched during capture' };
      }
      const currentUrl = typeof current.url === 'string' ? current.url : '';
      if (sourceUrl && currentUrl && !sameDocumentUrl(sourceUrl, currentUrl)) {
        return {
          ok: false,
          code: 'tab-switched',
          error:
            phase === 'before'
              ? 'source document changed before capture'
              : 'page url changed during capture',
        };
      }
      return null;
    };

    const before = await readTab();
    const beforeInvalid = invalidatedResult();
    if (beforeInvalid) return beforeInvalid;
    const beforeProblem = checkTab(before, 'before');
    if (beforeProblem) return beforeProblem;
    const beforeFocus = await readWindowFocused();
    if (beforeFocus !== true) {
      return beforeFocus === false
        ? { ok: false, code: 'inactive-tab', error: 'window-not-focused' }
        : { ok: false, code: 'unsupported', error: 'window-focus-unavailable' };
    }
    if (
      sourceDocumentToken &&
      !(await pingSourceDocument(tabId, frameId, sourceDocumentToken))
    ) {
      return { ok: false, code: 'tab-switched', error: 'source document changed before capture' };
    }
    const readyInvalid = invalidatedResult();
    if (readyInvalid) return readyInvalid;

    try {
      const dataUrl = await chrome.tabs.captureVisibleTab(windowId, { format: 'png' });
      // 采集期间只要发生过切签、重载、切窗等事件就丢弃，不拿“切回原样”当安全。
      const duringInvalid = invalidatedResult();
      if (duringInvalid) return duringInvalid;
      const after = await readTab();
      const afterInvalid = invalidatedResult();
      if (afterInvalid) return afterInvalid;
      const afterProblem = checkTab(after, 'after');
      if (afterProblem) return afterProblem;
      const afterFocus = await readWindowFocused();
      if (afterFocus !== true) {
        return afterFocus === false
          ? { ok: false, code: 'tab-switched', error: 'window changed during capture' }
          : { ok: false, code: 'unsupported', error: 'window-focus-unavailable' };
      }
      if (
        sourceDocumentToken &&
        !(await pingSourceDocument(tabId, frameId, sourceDocumentToken))
      ) {
        return { ok: false, code: 'tab-switched', error: 'source document changed during capture' };
      }
      const lateInvalid = invalidatedResult();
      if (lateInvalid) return lateInvalid;
      return dataUrl ? { ok: true, dataUrl } : { ok: false, code: 'unknown', error: 'empty capture' };
    } catch (error) {
      const changed = invalidatedResult();
      if (changed) return changed;
      // 把 Chrome 原始错误文案透传给 content script，供权限/上下文/限频识别。
      return {
        ok: false,
        code: 'capture-error',
        error: error instanceof Error ? error.message : String(error),
      };
    }
  } finally {
    for (const dispose of disposers) dispose();
  }
}

async function scheduleOfflineAlarmIfNeeded(): Promise<void> {
  const state = await loadOfflineQueueState();
  if (!state.ok) {
    console.warn(`offline queue load failed; keep alarm and stored data: ${state.error}`);
    return;
  }
  if (state.items.length > 0) {
    chrome.alarms.create(OFFLINE_ALARM, { periodInMinutes: 1 });
  } else {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
}

async function removeOfflineQueueItem(id: string): Promise<void> {
  await mutateOfflineQueue(async (queue) => {
    const next = queue.filter((item) => item.id !== id);
    if (next.length === queue.length) return;
    await saveOfflineQueue(next);
  });
}

async function updateOfflineQueueItem(updated: OfflineQueueItem): Promise<void> {
  await mutateOfflineQueue(async (queue) => {
    const index = queue.findIndex((item) => item.id === updated.id);
    if (index < 0) return;
    queue[index] = updated;
    await saveOfflineQueue(queue);
  });
}

interface FlushResult {
  synced: number;
  remaining: number;
  failed: number;
}

interface OfflineFlushGlobal {
  __fullfoldOfflineFlushInFlight?: Promise<FlushResult>;
}

/**
 * 同步离线队列。
 *
 * 保留策略：桌面端未开（`not_running` / `network_error`）、未选库（`no_library`）
 * 与桌面端内部错误（`unavailable` / `server_error` 等 5xx）一律原地保留并继续等下次；
 * 真正不可恢复的（请求格式错误、内容超限、不再支持的捕获类型）移入可见失败列表，
 * 绝不悄悄消失。`manual` 由弹窗手动触发，只有手动同步才提示「尚未打开储存库」。
 *
 * 并发语义：
 * - 自动/手动触发共享同一次在途补存，绝不并发重发；
 * - 每条结果立即按 ID 串行落盘，发送期间新入队的任务不会被旧快照写回覆盖；
 * - 成功/永久失败逐条移除，Service Worker 中断重启后不会重发已确认条目。
 */
export function flushOfflineQueue(options: { manual?: boolean } = {}): Promise<FlushResult> {
  const holder = globalThis as unknown as OfflineFlushGlobal;
  if (holder.__fullfoldOfflineFlushInFlight) {
    return holder.__fullfoldOfflineFlushInFlight;
  }
  let run: Promise<FlushResult>;
  run = runFlushOfflineQueue(options).finally(() => {
    if (holder.__fullfoldOfflineFlushInFlight === run) {
      delete holder.__fullfoldOfflineFlushInFlight;
    }
  });
  holder.__fullfoldOfflineFlushInFlight = run;
  return run;
}

async function runFlushOfflineQueue(options: { manual?: boolean }): Promise<FlushResult> {
  const initial = await loadOfflineQueueState();
  if (!initial.ok) {
    console.warn(`offline queue load failed; skip flush without mutating storage: ${initial.error}`);
    return { synced: 0, remaining: 0, failed: 0 };
  }
  const queue = initial.items;
  if (queue.length === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
    return { synced: 0, remaining: 0, failed: 0 };
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    const remaining = (await loadOfflineQueue()).length;
    if (options.manual) {
      const notice = offlineQueuedNotice(remaining);
      notice.title = t('暂时还连不上 Fullfold 桌面端');
      await announce(notice, tf('{0}：内容会继续留在离线队列。', notice.title), false, null);
    }
    return { synced: 0, remaining, failed: 0 };
  }
  const edition = editionOf(probe.health);
  const token = await loadToken(edition);
  if (!token) return { synced: 0, remaining: (await loadOfflineQueue()).length, failed: 0 };

  const permanent: Array<{ label: string; reason: string }> = [];
  let synced = 0;
  let needsLibrary = false;
  let convertedTotal = 0;
  const convertedFormats = new Set<string>();
  for (const item of queue) {
    // 达到自动重试上限的失败/未确认记录只供手动同步重试，避免后台闹钟无限循环。
    if (!options.manual && item.manualRetryOnly) {
      continue;
    }
    // 视频条目只投递元数据请求；会话转交只在用户已同意时补做（不弹窗打扰）。
    let res;
    if (item.route === 'video') {
      res = await flushVideoItem(
        probe.port,
        token,
        item.payload as VideoCapturePayload,
        item.videoSessionAllowed === true,
      );
    } else {
      // 离线期间可能换了桌面端版本：按当前健康能力适配，旧端转码并如实提示降级。
      const adapted = adaptPayloadForReceiver(item.payload as CapturePayload, probe.health);
      res = await sendCapture(probe.port, token, adapted.payload, item.requestId);
      // 旧端返回重复条目时并未实际写入转换后的文件，不能提示已转换保存。
      const acceptedNew =
        'report' in res && ((res as { report?: CaptureReport }).report?.accepted ?? 0) > 0;
      if (res.ok && adapted.converted > 0 && acceptedNew) {
        convertedTotal += adapted.converted;
        for (const format of adapted.formats.split('/')) {
          if (format.trim()) convertedFormats.add(format.trim());
        }
      }
    }
    if (res.ok) {
      if (item.route !== 'video' && 'report' in res) {
        const plan = planOfflineCapture(item.payload as CapturePayload, (res as { report?: CaptureReport }).report);
        if (plan.status === 'resolved') {
          // 先确认主体已入库；移除队列项与记录残余失败摘要必须在同一存储事务里完成。
          const entries = plan.failures.map((failure) => ({
            label: failure.url ? `${item.label} · ${failure.url}` : item.label,
            reason: failure.reason,
          }));
          try {
            await completeOfflineQueueItem(item.id, entries);
          } catch (error) {
            console.warn(`offline complete persist failed id=${item.id}: ${String(error)}`);
            break;
          }
          synced += 1;
          if (entries.length > 0) permanent.push(...entries);
          continue;
        }
        // HTTP 200 不等于已入库：失败/未确认/混合结果都不能清掉整条记录。
        const previousRetries =
          typeof item.retryCount === 'number' && Number.isFinite(item.retryCount) && item.retryCount > 0
            ? item.retryCount
            : 0;
        const retryCount = previousRetries + 1;
        const reason =
          plan.reason ||
          (plan.status === 'unknown'
            ? t('桌面端没有确认保存结果，请稍后重试。')
            : t('保存失败，请重试'));
        // 桥会按请求号缓存 HTTP 200 报告。图片子集或已确认失败的新尝试需要新号，
        // 和载荷一并落盘。待确认时沿用旧号，才能取回同一次请求的结果。
        const newImageAttempt = plan.residual.kind === 'images' && plan.status !== 'unknown';
        try {
          await updateOfflineQueueItem({
            ...item,
            payload: plan.residual,
            ...(newImageAttempt ? { requestId: createCaptureRequestId() } : {}),
            retryCount,
            lastError: reason,
            manualRetryOnly: retryCount >= OFFLINE_REPORT_AUTO_RETRIES,
            pendingConfirmation: plan.status === 'unknown',
          });
        } catch (error) {
          console.warn(`offline retry persist failed id=${item.id}: ${String(error)}`);
          break;
        }
        continue;
      }
      await removeOfflineQueueItem(item.id);
      synced += 1;
      continue;
    }
    if (res.code === 'unauthorized') {
      await clearToken(edition, token);
      break;
    }
    if (res.code === 'no_library') {
      // 桌面端还没选库：保留整批，等用户打开库后自动补存。
      needsLibrary = true;
      break;
    }
    if (isRetryLater(res.code)) {
      break;
    }
    // 真正不可恢复：原子移入失败状态并保留可恢复载荷；写盘失败时保留原队列项。
    if (isPermanentFailure(res.code)) {
      const entry = { label: item.label, reason: res.message };
      try {
        await failOfflineQueueItem(item, res.message);
      } catch (error) {
        console.warn(`offline failure persist failed id=${item.id}: ${String(error)}`);
        break;
      }
      permanent.push(entry);
    }
  }
  const remaining = (await loadOfflineQueue()).length;
  if (permanent.length > 0) {
    const total = (await loadOfflineFailures()).length;
    const notice = captureFailureNotice(
      tf('有 {0} 条内容无法自动同步，已移到离线失败列表（共 {1} 条）。', permanent.length, total),
    );
    notice.title = t('部分内容需要重新保存');
    await announce(notice, tf('离线失败 {0} 条', permanent.length), false, null);
  }
  if (remaining === 0) {
    await chrome.alarms.clear(OFFLINE_ALARM);
  }
  if (needsLibrary) {
    await chrome.action.setBadgeBackgroundColor({ color: '#D97706' });
    await chrome.action.setBadgeText({ text: '!' });
    if (options.manual) {
      const notice = offlineQueuedNotice(remaining);
      notice.title = t('桌面端尚未打开储存库');
      notice.sub = tf('桌面端还没有选择储存库，这 {0} 条继续安全暂存；打开库后会自动补存。', remaining);
      await announce(notice, `${notice.title}：${notice.sub}`, false, null);
    }
  }
  if (synced > 0) {
    const baseDetail = tf('{0} 条{1}', synced, remaining > 0 ? tf('（剩余 {0} 条待同步）', remaining) : '');
    const conversionNote =
      convertedTotal > 0
        ? formatConvertedDegradedNote(convertedTotal, Array.from(convertedFormats).join('/'))
        : '';
    const detail = `${baseDetail}${conversionNote ? ` ${conversionNote}` : ''}`;
    await succeed(
      captureSuccessNotice(t('离线队列已同步'), tf('已补存入 Fullfold {0}。', detail)),
      tf('离线队列已同步 {0} 条', synced) + (conversionNote ? ` ${conversionNote}` : ''),
    );
  }
  return { synced, remaining, failed: permanent.length };
}

interface ImageLookup {
  alt: string;
  caption: string;
  width: number;
  height: number;
  pageUrl: string;
  pageTitle: string;
  baseUrl: string;
  currentSrc: string;
  src: string | null;
  srcset: string | null;
  pictureSrcsets: Array<string | null>;
  lazySources: string[];
  linkedHref: string;
  /** 图片所属作品页（X 推文 / Unsplash 作品 / Pinterest pin）；拿不到时缺省。 */
  sourceUrl?: string;
  author?: string;
  publishedAt?: string;
}

/**
 * 右键菜单（`info.srcUrl`）只给当前渲染地址；回页面查同一张 `<img>` 的 srcset/懒加载/
 * 链接原图候选，再用共享规则解析原图。函数由 executeScript 序列化执行，必须自包含。
 */
async function lookupImage(tabId: number, srcUrl: string): Promise<ImageLookup | null> {
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId },
      args: [srcUrl, TRACKING_PARAM_RE.source],
      func: (targetSrc: string, trackingPattern: string) => {
        const TRACKING_RE = new RegExp(trackingPattern, 'i');
        const cleanShareUrl = (raw: string, base?: string): string => {
          try {
            const url = new URL(raw, base || location.href);
            if (url.protocol !== 'http:' && url.protocol !== 'https:') return '';
            url.hash = '';
            const kept: Array<[string, string]> = [];
            for (const [key, value] of Array.from(url.searchParams.entries())) {
              if (!TRACKING_RE.test(key)) kept.push([key, value]);
            }
            kept.sort((a, b) => (a[0] === b[0] ? a[1].localeCompare(b[1]) : a[0].localeCompare(b[0])));
            url.search = '';
            for (const [key, value] of kept) url.searchParams.append(key, value);
            return url.href;
          } catch {
            return '';
          }
        };
        const canonicalPage = (): string => {
          for (const raw of [
            document.querySelector('link[rel="canonical"]')?.getAttribute('href') ?? '',
            document.querySelector('meta[property="og:url"]')?.getAttribute('content') ?? '',
          ]) {
            const candidate = cleanShareUrl(raw, location.href);
            if (!candidate) continue;
            try {
              const url = new URL(candidate);
              const current = new URL(location.href);
              if (url.pathname === '/' && url.search === '' && current.pathname !== '/') continue;
              return candidate;
            } catch {
              // next
            }
          }
          return cleanShareUrl(location.href) || location.href;
        };
        const nearestWorkSource = (el: Element): { sourceUrl?: string; author?: string; publishedAt?: string } => {
          try {
            const host = location.hostname.toLowerCase();
            if (/(?:^|\.)(?:x\.com|twitter\.com)$/i.test(host)) {
              const article = el.closest('article[data-testid="tweet"], [data-testid="tweet"], [role="article"]');
              if (!article) return {};
              const links = Array.from(article.querySelectorAll('a[href*="/status/"], a[href*="/statuses/"]'));
              const timeLink = links.find((anchor) => anchor.querySelector('time[datetime]'));
              const link = timeLink ?? links[0];
              // 只回传原始作品链接，由后台用共享 canonical 实现统一规范化，
              // 不再在注入脚本里复制第二套 X handle/status 正则。
              const rawHref = link?.getAttribute('href') ?? '';
              if (!rawHref) return {};
              const authorText = (article.querySelector('[data-testid="User-Name"]')?.textContent ?? '').replace(/\s+/g, ' ').trim();
              const publishedAt = link?.querySelector('time[datetime]')?.getAttribute('datetime') ?? undefined;
              return {
                sourceUrl: rawHref,
                ...(authorText ? { author: authorText } : {}),
                ...(publishedAt ? { publishedAt } : {}),
              };
            }
            if (/(?:^|\.)unsplash\.com$/i.test(host)) {
              const path = location.pathname;
              const workPath = /^\/(?:[a-z]{2}(?:-[a-z]{2})?\/)?(?:photos|premium_photos?|premium_vectors?)\/[^/]+/i.test(path);
              if (workPath) {
                const url = new URL(location.href);
                url.search = '';
                url.hash = '';
                return { sourceUrl: url.href };
              }
              const card = el.closest('figure, [data-testid="asset-grid-masonry-figure"], [data-grid-item]');
              const anchor = card?.querySelector('a[href*="/photos/"], a[href*="/premium_photo"], a[href*="/premium_vector"]');
              const raw = anchor?.getAttribute('href');
              if (!raw) return {};
              const url = new URL(raw, location.href);
              url.search = '';
              url.hash = '';
              return { sourceUrl: url.href };
            }
            if (/(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(host)) {
              if (/^\/pin\/\d+/i.test(location.pathname)) {
                const url = new URL(location.href);
                url.search = '';
                url.hash = '';
                return { sourceUrl: url.href };
              }
              const anchor =
                el.closest('a[href*="/pin/"]') ??
                el.closest('[data-testid="pin"], [data-testid="pin-card"], .PinCard, [data-grid-item]')?.querySelector('a[href*="/pin/"]');
              const raw = anchor?.getAttribute('href');
              if (!raw) return {};
              const url = new URL(raw, location.href);
              if (!/^\/pin\/\d+/i.test(url.pathname)) return {};
              url.search = '';
              url.hash = '';
              return { sourceUrl: url.href };
            }
          } catch {
            // ignore malformed DOM/URL
          }
          return {};
        };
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
        const picture = found.closest('picture');
        const pictureSrcsets = picture
          ? Array.from(picture.querySelectorAll('source')).map((source) => source.getAttribute('srcset'))
          : [];
        const lazyAttrs = [
          'data-src',
          'data-actualsrc',
          'data-original',
          'data-lazy-src',
          'data-url',
          'data-echo',
          'data-lazyload',
          'data-original-src',
          'data-full-src',
          'data-hi-res-src',
        ];
        const lazySources: string[] = [];
        for (const attr of lazyAttrs) {
          const value = found.getAttribute(attr);
          if (value && value.trim()) lazySources.push(value.trim());
        }
        const anchor = found.closest('a');
        const work = nearestWorkSource(found);
        return {
          alt: (found.alt || '').trim(),
          caption: (captionNode?.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 500),
          width: Math.round(found.naturalWidth || rect.width || 0),
          height: Math.round(found.naturalHeight || rect.height || 0),
          pageUrl: canonicalPage(),
          pageTitle: document.title,
          baseUrl: document.baseURI || location.href,
          currentSrc: found.currentSrc || '',
          src: found.getAttribute('src'),
          srcset: found.getAttribute('srcset'),
          pictureSrcsets,
          lazySources,
          linkedHref: anchor?.getAttribute('href') ?? '',
          ...work,
        };
      },
    });
    const result = (injection?.result as ImageLookup | null) ?? null;
    if (!result) return null;
    if (result.sourceUrl) {
      const base = result.baseUrl || result.pageUrl || '';
      let absolute = result.sourceUrl;
      try {
        absolute = base ? new URL(result.sourceUrl, base).href : new URL(result.sourceUrl).href;
      } catch {
        // 保留原始值交给共享规范化兜底。
      }
      if (isXCanonicalHost(absolute)) {
        const canonical = canonicalXDetailUrl(absolute);
        if (canonical) {
          result.sourceUrl = canonical;
          if (!result.author) {
            const handle = /^https:\/\/x\.com\/([^/]+)\/(?:status|article|articles)\//i.exec(canonical)?.[1];
            if (handle && handle.toLowerCase() !== 'i') result.author = `@${handle}`;
          }
        } else {
          delete result.sourceUrl;
        }
      } else {
        result.sourceUrl = normalizeShareUrl(absolute) || absolute;
      }
    }
    return result;
  } catch {
    return null;
  }
}

/** AI 对话归档：内容脚本已抽好结构化归档与浏览器侧图片字节，后台只做载荷组装、本地化与投递。 */
async function handleAiChatCaptureMessage(
  msg: AiChatCaptureMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const tabId = typeof sender.tab?.id === 'number' ? sender.tab.id : null;
  const pageUrl = sender.tab?.url || msg.pageUrl || '';
  const site = detectAiChatSite(pageUrl);
  if (!site) return { ok: false, outcome: 'failed', message: t('当前页面不是 AI 对话页') };
  const archive = msg.archive;
  if (!archive || archive.platform !== site.id || !Array.isArray(archive.rounds) || archive.rounds.length === 0) {
    return { ok: false, outcome: 'failed', message: t('没有识别到可保存的 AI 对话') };
  }
  if (
    archive.source_url &&
    normalizeAiChatUrl(archive.source_url) !== normalizeAiChatUrl(pageUrl)
  ) {
    return { ok: false, outcome: 'failed', message: t('对话地址已变化，请刷新页面后重试') };
  }
  const options = msg.options ?? {};
  const imageData: Record<string, string> =
    msg.imageData && typeof msg.imageData === 'object' ? msg.imageData : {};
  let payload: CapturePayload;
  if (msg.action === 'image') {
    if (!msg.image?.url) return { ok: false, outcome: 'failed', message: t('没有可保存的图片') };
    payload = buildAiChatImagePayload(archive, msg.image, options);
  } else {
    payload = buildAiChatPayload(archive, options).payload;
  }
  const pending: Array<import('./lib/types').ArticlePayloadImage | import('./lib/types').CaptureImage> = [];
  const withResolved = payload.images.map((image) => {
    const resolved = imageData[image.url] ?? (/^data:image\//i.test(image.url) ? image.url : '');
    if (resolved) return { ...image, data_base64: resolved };
    if (/^https?:\/\//i.test(image.url)) pending.push(image);
    return image;
  });
  payload = { ...payload, images: withResolved } as CapturePayload;
  if (pending.length > 0) {
    const probePayload = { ...payload, images: pending } as CapturePayload;
    const enriched = await enrichPayloadWithImageBytes(probePayload, payload.source.url);
    const byUrl = new Map(enriched.payload.images.map((image) => [image.url, image]));
    payload = {
      ...payload,
      images: payload.images.map((image) => byUrl.get(image.url) ?? image),
    } as CapturePayload;
  }
  const label =
    msg.action === 'image' ? t('AI 对话图片') : `${archive.platform_label} · ${archive.title || t('AI 对话')}`;
  const delivered = await deliverPayload(payload, label, tabId);
  const base = { title: archive.title, detail: archive.source_url };
  if (delivered.outcome === 'saved') return { ok: true, outcome: 'saved', ...base };
  if (delivered.outcome === 'exists') return { ok: true, outcome: 'exists', ...base };
  if (delivered.outcome === 'queued') return { ok: true, outcome: 'queued', ...base };
  if (delivered.outcome === 'unknown') {
    return { ok: false, outcome: 'unknown', detail: delivered.error || t('桌面端没有确认保存结果，请稍后重试。') };
  }
  return { ok: false, outcome: 'failed', detail: delivered.error || t('保存失败，请重试') };
}

async function deliverPayload(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  options: { deferSuccess?: boolean; note?: string; degradationNotes?: string[] } = {},
): Promise<DeliverResult> {
  return deliverCaptureWithReport(payload, label, tabId, {
    loadToken,
    probeBridge,
    sendCapture,
    enqueueOffline: (payload, label, requestId) =>
      enqueueOffline(payload, label, 'capture', { requestId }),
    afterQueue: scheduleOfflineAlarmIfNeeded,
    clearToken,
    checkLimits: checkPayloadLimits,
    announce,
  }, options);
}

/** 单图/截图结果严格按桌面端报告区分：已存、已有、排队、失败、未知。 */
function singleSaveActionResult(delivered: DeliverResult): ActionResult {
  const degraded = delivered.degraded
    ? { degraded: true as const, ...(delivered.note ? { note: delivered.note } : {}) }
    : {};
  switch (delivered.outcome) {
    case 'saved':
      return { ok: true, outcome: 'saved', ...degraded };
    case 'queued':
      return { ok: true, outcome: 'queued', ...degraded };
    case 'exists':
      return { ok: true, outcome: 'exists', ...degraded };
    case 'unknown':
      return {
        ok: false,
        outcome: 'unknown',
        detail: delivered.error || t('桌面端没有确认保存结果，请稍后重试。'),
      };
    default:
      return { ok: false, outcome: 'failed', detail: delivered.error || t('保存失败，请重试') };
  }
}

async function sendOrQueue(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  options: { deferSuccess?: boolean; note?: string; degradationNotes?: string[] } = {},
): Promise<CaptureReport | null> {
  const delivered = await deliverPayload(payload, label, tabId, options);
  return delivered.report ?? null;
}

const pendingVideoSaves = new Set<string>();

async function askVideoCookieConsent(
  tabId: number | null | undefined,
  pageUrl: string,
  platform: VideoPlatform,
): Promise<boolean> {
  if (typeof tabId !== 'number') return false;
  try {
    const injected = await withHardTimeout(
      () =>
        chrome.scripting.executeScript({
          target: { tabId },
          func: showVideoCookieConsent,
          args: [videoCookieConsentCopy(pageUrl, platform)],
        }),
      CONSENT_INJECT_TIMEOUT_MS,
    );
    if (injected.timedOut) return false;
    const agreed = injected.value[0]?.result === true;
    if (agreed) await saveVideoCookieConsent();
    return agreed;
  } catch {
    return false;
  }
}

function videoOfflineQueued(
  payload: VideoCapturePayload,
  label: string,
  videoSessionAllowed: boolean,
): Promise<ActionResult> {
  // 离线只保留元数据用于之后登记：去掉 auto_download，恢复联网后不擅自启动下载或安装。
  const queued: VideoCapturePayload = { ...payload };
  delete queued.auto_download;
  return enqueueOffline(queued, label, 'video', { videoSessionAllowed }).then(
    () => ({
      ok: true,
      outcome: 'queued' as const,
      message: t('已暂存，打开 Fullfold 后自动登记（不自动下载）'),
    }),
    (error) => {
      const detail = error instanceof Error ? error.message : String(error);
      return {
        ok: false,
        outcome: 'failed' as const,
        message: detail || t('离线暂存失败：本地存储空间不足，请先打开桌面端或清理空间后重试。'),
      };
    },
  );
}

/** content script 拖拽视频松手：只提交被拖动的单个视频，登记后请求桌面端立即下载。 */
async function handleSavePageVideoMessage(
  msg: SavePageVideoMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const candidate = isHttpUrl(msg.pageUrl) ? msg.pageUrl.trim() : '';
  const pageUrl = candidate || (isHttpUrl(sender.tab?.url) ? sender.tab!.url! : '');
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存视频') };
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  const platform = platformFromUrl(pageUrl);
  const sessionPlatform = VIDEO_SESSION_PLATFORMS.includes(platform);
  const sessionSourceAllowed =
    sessionPlatform && samePlatformVideoSource(sender.tab?.url, pageUrl, platform);
  const title = (msg.title || pageTitle || '').trim();
  const mediaUrl = isHttpUrl(msg.mediaUrl) ? msg.mediaUrl.trim() : undefined;
  const poster = isHttpUrl(msg.poster) ? msg.poster.trim() : undefined;
  const key = `${pageUrl}|${mediaUrl ?? poster ?? ''}`;
  if (pendingVideoSaves.has(key)) {
    return { ok: false, outcome: 'failed', message: t('这条视频正在提交，请稍候。') };
  }
  pendingVideoSaves.add(key);
  const tabId = sender.tab?.id ?? null;
  try {
    const payload = buildVideoPayload({
      pageUrl,
      privateUrl: sender.tab?.url || pageUrl,
      mediaUrl,
      poster,
      title,
      platform,
    });
    const limitIssue = checkVideoPayloadSize(payload);
    if (limitIssue) return { ok: false, outcome: 'failed', message: describeFailure(limitIssue).message };

    const probe = await probeBridge();
    if (!probe.ok) {
      const anyToken = await loadToken();
      if (!anyToken) {
        const notice = unpairedNotice();
        return { ok: false, outcome: 'failed', message: notice.sub ? `${notice.title}：${notice.sub}` : notice.title };
      }
      return await videoOfflineQueued(payload, t('已存视频'), sessionSourceAllowed);
    }
    const edition = editionOf(probe.health);
    const token = await loadToken(edition);
    if (!token) {
      const notice = unpairedNotice();
      return { ok: false, outcome: 'failed', message: notice.sub ? `${notice.title}：${notice.sub}` : notice.title };
    }
    const autoCapable =
      probe.health.capabilities?.video_capture === true &&
      probe.health.capabilities?.video_drag_download === true;
    let autoDownload = autoCapable;
    let note = '';
    if (autoDownload && sessionPlatform) {
      if (!sessionSourceAllowed) {
        // 跨站链接绝不借用第三方平台登录态：不弹窗、不读 Cookie、不自动下载。
        autoDownload = false;
        note = t('视频来源与当前网站不一致，未转交登录状态，仅提交视频条目信息，未开始下载');
      } else {
        const agreed =
          (await loadVideoCookieConsent()) || (await askVideoCookieConsent(tabId, pageUrl, platform));
        if (!agreed) {
          // 未授权转交登录态：保留条目登记，但不发起下载，不新增读取权限。
          autoDownload = false;
          note = t('未授权转交登录状态，仅提交视频条目信息，未开始下载');
        } else {
          const transferred = await transferVideoSession(probe.port, token, pageUrl, platform);
          if (!transferred) note = t('未读取到登录状态，下载可能需要登录');
        }
      }
    }
    if (autoDownload) {
      payload.auto_download = true;
      const sizeIssue = checkVideoPayloadSize(payload);
      if (sizeIssue) return { ok: false, outcome: 'failed', message: describeFailure(sizeIssue).message };
    }
    const result = await sendVideoCapture(probe.port, token, payload);
    if (!result.ok) {
      if (result.code === 'network_error' || result.code === 'not_running') {
        return await videoOfflineQueued(payload, t('已存视频'), sessionSourceAllowed);
      }
      if (result.code === 'unauthorized') {
        await clearToken(edition, token);
        const notice = unpairedNotice();
        return { ok: false, outcome: 'failed', message: notice.sub ? `${notice.title}：${notice.sub}` : notice.title };
      }
      return { ok: false, outcome: 'failed', message: describeFailure(result.message).message };
    }
    if (!autoCapable) {
      note = t('桌面端版本不支持拖拽自动下载，仅提交视频条目信息');
    }
    return {
      ok: true,
      outcome: 'saved',
      ...(note ? { degraded: true, note } : {}),
    };
  } catch (error) {
    return { ok: false, outcome: 'failed', message: describeFailure(error).message };
  } finally {
    pendingVideoSaves.delete(key);
  }
}

function equivalentSiteImageUrl(a: string, b: string): boolean {
  if (a === b) return true;
  try {
    const ua = new URL(a);
    const ub = new URL(b);
    if (
      (ua.hostname === 'images.unsplash.com' || ua.hostname === 'plus.unsplash.com') &&
      (ub.hostname === 'images.unsplash.com' || ub.hostname === 'plus.unsplash.com')
    ) {
      const ta = unsplashPhotoToken(a);
      return Boolean(ta && ta === unsplashPhotoToken(b));
    }
    if (/(^|\.)pinimg\.com$/i.test(ua.hostname) && /(^|\.)pinimg\.com$/i.test(ub.hostname)) {
      return ua.pathname === ub.pathname;
    }
  } catch {
    // 非法 URL 按不匹配处理
  }
  return false;
}

/** 拖图 / 右键 / 挑图同口径：图片素材站按当前页精确收图补齐作者、原页与 EXIF。 */
async function siteImageImageMeta(
  tabId: number | null | undefined,
  pageUrl: string,
  candidates: string[],
): Promise<{
  image?: import('./lib/collect').CollectedPageImage;
  sourceUrl?: string;
  author?: string | null;
  excerpt?: string | null;
  privateUrl?: string | null;
  title?: string;
} | null> {
  if (typeof tabId !== 'number') return null;
  try {
    const host = new URL(pageUrl).hostname;
    if (
      !/(?:^|\.)unsplash\.com$/i.test(host) &&
      !/(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(host)
    ) {
      return null;
    }
  } catch {
    return null;
  }
  const collected = await collectImagesFromTab(tabId, pageUrl, { scroll: false });
  if (!collected || collected.images.length === 0) return null;
  const matched =
    collected.images.find((image) =>
      candidates.some((candidate) => equivalentSiteImageUrl(candidate, image.url)),
    ) ?? null;
  return {
    ...(matched ? { image: matched } : {}),
    ...(collected.sourceUrl ? { sourceUrl: collected.sourceUrl } : {}),
    ...(collected.author ? { author: collected.author } : {}),
    ...(collected.excerpt ? { excerpt: collected.excerpt } : {}),
    ...(collected.privateUrl ? { privateUrl: collected.privateUrl } : {}),
    ...(collected.pageTitle ? { title: collected.pageTitle } : {}),
  };
}

/** content script 拖拽 / Alt+右键：解析原图并经统一反防盗链链路保存。 */
async function handleSavePageImageMessage(
  msg: SavePageImageMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const tabUrl = sender.tab?.url || '';
  // content script 传来的 pageUrl 是 canonical / 去追踪参数后的规范地址；优先使用。
  const pageUrl = (typeof msg.pageUrl === 'string' && /^https?:\/\//i.test(msg.pageUrl) ? msg.pageUrl : '') || tabUrl;
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存图片') };
  const rawUrl = typeof msg.url === 'string' ? msg.url.trim() : '';
  const upgraded = resolveOriginalImageUrl(rawUrl, pageUrl);
  if (!/^https?:\/\//i.test(upgraded)) return { ok: false, message: t('没有找到可保存的图片地址') };
  const tabId = sender.tab?.id ?? null;
  try {
    const fallbackUrls = Array.isArray(msg.fallbackUrls)
      ? Array.from(
          new Set(
            msg.fallbackUrls
              .filter((url): url is string => typeof url === 'string' && /^https?:\/\//i.test(url.trim()))
              .map((url) => url.trim()),
          ),
        ).slice(0, 16)
      : [];
    const siteMeta = await siteImageImageMeta(tabId, pageUrl, [upgraded, rawUrl]);
    const inlineSource = typeof msg.sourceUrl === 'string' && /^https?:\/\//i.test(msg.sourceUrl.trim())
      ? msg.sourceUrl.trim()
      : '';
    const matched = siteMeta?.image;
    const sourceUrl = inlineSource || siteMeta?.sourceUrl || pageUrl;
    const source = sourceFromPage(
      sourceUrl,
      siteMeta?.title || pageTitle,
      [siteMeta?.privateUrl, tabUrl, msg.pageUrl].find(Boolean),
    );
    const author = matched?.author || msg.author || siteMeta?.author;
    if (author) source.author = author;
    const publishedAt = (matched?.publishedAt || msg.publishedAt || '').trim();
    if (publishedAt) source.published_at = publishedAt;
    const excerpt = (siteMeta?.excerpt ?? '').trim();
    if (excerpt) source.excerpt = excerpt;
    const imageSourceUrl = matched?.sourceUrl || inlineSource;
    const rawPayload = buildImagesPayload(
      source,
      [
        {
          url: matched?.url || upgraded,
          ...(fallbackUrls.length > 0 ? { fallbackUrls } : {}),
          ...(fallbackUrls.length === 0 && matched?.fallbackUrls?.length
            ? { fallbackUrls: matched.fallbackUrls }
            : {}),
          alt: cleanText(matched?.alt || msg.alt, 300),
          caption: cleanText(matched?.caption || msg.caption, 500),
          width: cleanDimension(matched?.width || msg.width),
          height: cleanDimension(matched?.height || msg.height),
          ...(author ? { author } : {}),
          ...(imageSourceUrl ? { sourceUrl: imageSourceUrl } : {}),
          ...(publishedAt ? { publishedAt } : {}),
          ...(matched?.exif ? { exif: matched.exif } : {}),
        },
      ],
      'cover',
    );
    const originalOnly = Boolean(siteMeta) || (
      isImageSiteSource(pageUrl) && Boolean(sender.tab && await imageSiteRouteForTab(sender.tab, pageUrl))
    );
    const enriched = await enrichPayloadWithImageBytes(rawPayload, pageUrl, undefined, { originalOnly });
    if (originalOnly && enriched.payload.images.length === 0) {
      return { ok: false, outcome: 'failed', message: t('没有找到可保存的作品原图，请刷新页面后重试。') };
    }
    const fallbackNote = fallbackDegradedNote(enriched.fallbackCount);
    const delivered = await deliverPayload(enriched.payload, t('已存入 Fullfold'), tabId, {
      ...(fallbackNote ? { degradationNotes: [fallbackNote] } : {}),
    });
    return singleSaveActionResult(delivered);
  } catch (error) {
    const reason = describeFailure(error).message;
    // 失败提示旁路发出，绝不阻塞结果回包给浮条。
    void fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId).catch(() => undefined);
    return { ok: false, outcome: 'failed', message: reason };
  }
}

/** 页内一键按钮：只提取被点击的目标节点，页面内自行展示 loading/结果提示。 */
const INLINE_TOKEN_RE = /^[A-Za-z0-9_-]{1,64}$/;

async function handleInlineCaptureMessage(
  msg: InlineCaptureMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  const tabId = sender.tab?.id;
  const pageUrl = sender.tab?.url || msg.pageUrl || '';
  if (typeof tabId !== 'number' || !isCapturablePage(pageUrl)) {
    return { ok: false, outcome: 'failed', message: t('当前页面不支持剪藏') };
  }
  const detectedSite = detectInlineSite(pageUrl);
  const customSubstack =
    !detectedSite && msg.site === 'substack' && /^https?:\/\//i.test(pageUrl);
  if (
    (!detectedSite && !customSubstack) ||
    (detectedSite && detectedSite !== msg.site) ||
    !isInlineKindForSite(msg.kind, msg.site)
  ) {
    return { ok: false, outcome: 'failed', message: t('当前页面不支持剪藏') };
  }
  const site = detectedSite ?? msg.site;
  if (typeof msg.token !== 'string' || !INLINE_TOKEN_RE.test(msg.token)) {
    return { ok: false, outcome: 'failed', message: t('页面内容已变化，请刷新页面后重试。') };
  }
  const stored = await chrome.storage.local
    .get(Array.from(INLINE_SETTING_KEYS))
    .catch(() => ({}) as Record<string, unknown>);
  const settings = inlineSettingsFrom(stored as Record<string, unknown>);
  if (!inlineSiteEnabled(settings, site)) {
    return { ok: false, outcome: 'failed', message: t('页内一键按钮已关闭') };
  }
  const label =
    site === 'x'
      ? t('已保存推文')
      : site === 'unsplash'
        ? t('已保存 Unsplash 作品')
        : site === 'xiaohongshu'
          ? t('已保存小红书笔记')
          : site === 'github'
            ? t('已保存 GitHub 页面')
            : site === 'pinterest'
              ? t('已保存 Pinterest 图片')
              : site === 'bilibili'
                ? t('已登记 B 站视频信息')
                : site === 'wechat'
                  ? t('已保存公众号文章')
                  : site === 'jike'
                    ? t('已保存即刻帖子')
                    : site === 'telegram'
                      ? t('已保存 Telegram 消息')
                      : site === 'substack'
                        ? t('已保存 Substack 文章')
                        : t('已保存知乎内容');
  const inline = {
    site,
    kind: msg.kind,
    selector: `[data-fullfold-inline-target="${msg.token}"]`,
    ...(site === 'x' && typeof msg.xArticleUrl === 'string' ? { xArticleUrl: msg.xArticleUrl } : {}),
  };
  const task: ImagesSaveTask | ArticleSaveTask = isImageSiteCaptureKind(msg.kind)
    ? {
        taskId: `inline-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
        kind: 'images',
        tabId,
        pageUrl,
        pageTitle: sender.tab?.title || msg.pageTitle || '',
        label,
        options: {},
        images: [],
        inline,
        silentNotice: true,
      }
    : {
        taskId: `inline-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
        kind: 'article',
        tabId,
        pageUrl,
        pageTitle: sender.tab?.title || msg.pageTitle || '',
        label,
        options: {},
        expandThread: false,
        prefs: {},
        inline,
        silentNotice: true,
      };
  runningTasks.set(task.taskId, { cancelled: false });
  const finish = await executeSaveTask(task);
  if (!finish) return { ok: false, outcome: 'failed', message: t('保存失败，请重试') };
  const degradedFields = finish.degraded
    ? { degraded: true as const, ...(finish.note ? { note: finish.note } : {}) }
    : {};
  if (finish.outcome === 'saved') {
    const duplicate = finish.duplicate === true;
    return {
      ok: true,
      outcome: duplicate ? 'exists' : 'saved',
      title: finish.title,
      detail: finish.detail,
      ...degradedFields,
    };
  }
  if (finish.outcome === 'queued') {
    return {
      ok: true,
      outcome: 'queued',
      title: finish.title,
      detail: finish.detail,
      ...degradedFields,
    };
  }
  if (finish.outcome === 'unknown') {
    return {
      ok: false,
      outcome: 'unknown',
      detail: finish.detail || t('桌面端没有确认保存结果，请稍后重试。'),
      ...degradedFields,
    };
  }
  if (finish.outcome === 'cancelled') {
    return { ok: false, outcome: 'cancelled', detail: finish.detail || t('已取消保存') };
  }
  return {
    ok: false,
    outcome: 'failed',
    detail: finish.detail || t('保存失败，请重试'),
    ...degradedFields,
  };
}

/** content script 画廊：把用户勾选的原图批量交给统一后台图片任务。 */
async function handleGallerySave(
  msg: GallerySaveMessage,
  sender: chrome.runtime.MessageSender,
): Promise<ActionResult> {
  // 优先采用页面 canonical 规范地址，避免从带 utm 的标签页 URL 保存出不同来源。
  const pageUrl = (msg.pageUrl && /^https?:\/\//i.test(msg.pageUrl) ? msg.pageUrl : '') || sender.tab?.url || '';
  const pageTitle = sender.tab?.title || msg.pageTitle || '';
  if (!isCapturablePage(pageUrl)) return { ok: false, message: t('当前页面不支持保存图片') };
  let images = collectGalleryImages(Array.isArray(msg.images) ? msg.images : [], pageUrl);
  if (images.length === 0) return { ok: false, message: t('还没有选中可保存的图片') };
  let truncationNote: string | undefined;
  if (images.length > MAX_PAGE_IMAGES) {
    images = images.slice(0, MAX_PAGE_IMAGES);
    truncationNote = tf('单次最多 {0} 张，超出的图片未发送。', MAX_PAGE_IMAGES);
  }
  const gallerySource = sourceFromPage(
    pageUrl,
    pageTitle,
    sender.tab?.url || pageUrl,
  );
  if (typeof msg.excerpt === 'string' && msg.excerpt.trim()) {
    gallerySource.excerpt = msg.excerpt.trim();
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
    source: gallerySource,
    truncationNote,
    // 画廊自身在页面内展示保存中和最终结果，后台不再注入第二份页内/系统提示。
    silentNotice: true,
  };
  runningTasks.set(task.taskId, { cancelled: false });
  const finish = await executeSaveTask(task);
  if (!finish) return { ok: false, message: t('保存失败，请重试') };
  // partial 不是完全成功：ok 保持 false，页面内画廊按 outcome 与计数自行展示结果；
  // retryImages 沿用原始已选图片模型（仅失败项），不新增桥协议或重试票。
  const partialFields = finish.partial
    ? {
        savedCount: finish.partial.savedCount,
        unsavedCount: finish.partial.unsavedCount,
        retryable: finish.partial.retryable,
        retryImages: finish.partial.retryImages,
        reason: finish.partial.reason,
      }
    : {};
  return {
    ok: finish.outcome === 'saved' || finish.outcome === 'queued',
    outcome: finish.outcome,
    title: finish.title,
    detail: finish.detail,
    ...partialFields,
    ...(finish.degraded ? { degraded: true } : {}),
    ...(finish.note ? { note: finish.note } : {}),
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
  return singleSaveActionResult(delivered);
}

async function handleSaveImage(srcUrl: string, tab: chrome.tabs.Tab): Promise<void> {
  const tabId = tab.id ?? null;
  try {
    await showSaving(t('正在下载这张图片并写入 Fullfold…'), tabId);
    const details = await lookupImage(tab.id as number, srcUrl);
    const pageUrl = (details?.pageUrl && /^https?:\/\//i.test(details.pageUrl) ? details.pageUrl : '') || tab.url || '';
    const pageTitle = tab.title || details?.pageTitle || '';
    if (!pageUrl) {
      const reason = t('无法获取页面地址，请刷新网页后再试。');
      await fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId);
      return;
    }

    const candidates = details
      ? collectOriginalImageCandidates({
          baseUrl: details.baseUrl || pageUrl,
          currentSrc: details.currentSrc,
          src: details.src,
          srcset: details.srcset,
          pictureSrcsets: details.pictureSrcsets,
          lazySources: details.lazySources,
          preferred: linkedOriginalFromHref(
            details.linkedHref,
            details.baseUrl || pageUrl,
            details.currentSrc,
            details.src || '',
          ),
        })
      : [];
    const upgraded =
      candidates[0] || resolveOriginalImageUrl(srcUrl, pageUrl) || upgradeImageUrl(srcUrl);
    const fallbackUrls = candidates.slice(1);
    const siteMeta = await siteImageImageMeta(tab.id, pageUrl, [upgraded, srcUrl]);
    const matched = siteMeta?.image;
    const sourceUrl = details?.sourceUrl || siteMeta?.sourceUrl || pageUrl;
    const source = sourceFromPage(
      sourceUrl,
      siteMeta?.title || pageTitle,
      [siteMeta?.privateUrl, tab.url, pageUrl].find(Boolean),
    );
    const author = matched?.author || details?.author || siteMeta?.author;
    if (author) source.author = author;
    const publishedAt = (matched?.publishedAt || details?.publishedAt || '').trim();
    if (publishedAt) source.published_at = publishedAt;
    const excerpt = (siteMeta?.excerpt ?? '').trim();
    if (excerpt) source.excerpt = excerpt;
    const imageSourceUrl = matched?.sourceUrl || details?.sourceUrl;
    const rawPayload = buildImagesPayload(
      source,
      [
        {
          url: matched?.url || upgraded,
          ...(fallbackUrls.length > 0
            ? { fallbackUrls }
            : matched?.fallbackUrls?.length
              ? { fallbackUrls: matched.fallbackUrls }
              : {}),
          alt: matched?.alt || details?.alt || '',
          caption: matched?.caption || details?.caption || '',
          width: matched?.width || details?.width || 0,
          height: matched?.height || details?.height || 0,
          ...(author ? { author } : {}),
          ...(imageSourceUrl ? { sourceUrl: imageSourceUrl } : {}),
          ...(publishedAt ? { publishedAt } : {}),
          ...(matched?.exif ? { exif: matched.exif } : {}),
        },
      ],
      'cover',
    );
    const originalOnly = Boolean(siteMeta) || (
      isImageSiteSource(pageUrl) && Boolean(await imageSiteRouteForTab(tab, pageUrl))
    );
    const enriched = await enrichPayloadWithImageBytes(rawPayload, pageUrl, undefined, { originalOnly });
    if (originalOnly && enriched.payload.images.length === 0) {
      const reason = t('没有找到可保存的作品原图，请刷新页面后重试。');
      await fail(captureFailureNotice(reason), tf('存图失败：{0}', reason), tabId);
      return;
    }
    const fallbackNote = fallbackDegradedNote(enriched.fallbackCount);
    await sendOrQueue(
      enriched.payload,
      t('已存入 Fullfold'),
      tabId,
      fallbackNote ? { degradationNotes: [fallbackNote] } : {},
    );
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

/** 识别图片来源站页面模式；Pinterest pin 需读 DOM 区分图片/视频作品。 */
async function imageSiteRouteForTab(
  tab: chrome.tabs.Tab,
  pageUrl: string,
): Promise<{ site: 'unsplash' | 'pinterest'; mode: ImageSiteSaveMode } | null> {
  let imageHost = false;
  try {
    const host = new URL(pageUrl).hostname;
    imageHost =
      /(?:^|\.)unsplash\.com$/i.test(host) ||
      /(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(host);
  } catch {
    return null;
  }
  if (!imageHost) return null;
  if (typeof tab.id === 'number') {
    const probe = await probeSiteInTab(tab.id, pageUrl);
    if (probe && (probe.siteId === 'unsplash' || probe.siteId === 'pinterest')) {
      const mode = imageSiteSaveMode(probe.siteId, probe.pageKind, probe.mediaKind);
      if (mode) return { site: probe.siteId, mode };
      if (probe.siteId === 'pinterest' && probe.mediaKind === 'video') return null;
    }
  }
  const unsplashMode = imageSiteSaveMode('unsplash', unsplashPageKind(pageUrl));
  if (unsplashMode) return { site: 'unsplash', mode: unsplashMode };
  const pinterestMode = imageSiteSaveMode('pinterest', pinterestPageKind(pageUrl));
  if (pinterestMode) return { site: 'pinterest', mode: pinterestMode };
  return null;
}

/** 图片来源站详情：把当前单张作品作为「图像」保存，绝不生成文章。 */
async function saveImageSiteDetail(tab: chrome.tabs.Tab, pageUrl: string): Promise<void> {
  const tabId = tab.id ?? null;
  if (typeof tab.id !== 'number') {
    await failWith(t('当前页面不支持保存图片'), null);
    return;
  }
  const result = await collectImagesFromTab(tab.id, pageUrl, { scroll: false });
  if (!result || result.images.length === 0) {
    const reason = t('没有找到可保存的作品原图，请刷新页面后重试。');
    await fail(captureFailureNotice(reason), reason, tabId);
    return;
  }
  const label = t('已保存原图');
  const rawSourceUrl = result.sourceUrl || result.pageUrl || pageUrl;
  const sourceUrl = normalizeShareUrl(rawSourceUrl) || rawSourceUrl;
  const pageTitle = result.pageTitle || tab.title || '';
  const privateUrl =
    xhsPrivateOpenUrl(result.privateUrl || '') || xhsPrivateOpenUrl(tab.url || '');
  const task: ImagesSaveTask = {
    taskId: `menu-image-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    kind: 'images',
    tabId: tab.id,
    pageUrl: sourceUrl,
    pageTitle,
    label,
    options: {},
    images: result.images,
    source: {
      url: sourceUrl,
      title: pageTitle,
      ...(result.author ? { author: result.author } : {}),
      ...(result.excerpt ? { excerpt: result.excerpt } : {}),
      ...(privateUrl ? { private_url: privateUrl } : {}),
      ...(result.images.find((image) => image.publishedAt)?.publishedAt
        ? { published_at: result.images.find((image) => image.publishedAt)!.publishedAt }
        : {}),
    },
  };
  runningTasks.set(task.taskId, { cancelled: false });
  void executeSaveTask(task).catch((error) => failWith(error, tabId, t('保存失败：')));
}

/** 图片来源站列表：无明确目标，打开挑图画廊，只保存用户勾选的作品。 */
async function openImageSitePicker(tab: chrome.tabs.Tab, pageUrl: string): Promise<void> {
  const tabId = tab.id ?? null;
  if (typeof tab.id !== 'number') {
    await failWith(t('当前页面不支持保存图片'), null);
    return;
  }
  const result = await collectImagesFromTab(tab.id, pageUrl, { scroll: false });
  if (!result) {
    const reason = t('无法读取页面图片，请刷新后重试。');
    await fail(captureFailureNotice(reason), reason, tabId);
    return;
  }
  if (result.images.length === 0) {
    const reason = t('没有找到可保存的图片');
    await fail(captureFailureNotice(reason), reason, tabId);
    return;
  }
  try {
    await chrome.tabs.sendMessage(tab.id, {
      type: MSG_OPEN_GALLERY,
      images: result.images,
      pageUrl: result.pageUrl || pageUrl,
      pageTitle: result.pageTitle || tab.title || '',
    });
  } catch {
    const reason = t('没能打开挑图画廊');
    await fail(captureFailureNotice(reason), reason, tabId);
  }
}

/** 右键 / 快捷键剪藏：图片来源站走单图入库/挑图，其余与弹窗共用文章任务。
 *  统一附带页面视频元数据，并按 VIDEO_AUTO_SESSION_KEY 自动转交内存 Cookie。 */
async function handleSaveArticle(tab: chrome.tabs.Tab): Promise<void> {
  const pageUrl = tab.url || '';
  if (!tab.id || !isCapturablePage(pageUrl)) {
    await failWith(UNSUPPORTED_PAGE_ERROR, null);
    return;
  }
  const imageRoute = await imageSiteRouteForTab(tab, pageUrl);
  if (imageRoute) {
    if (imageRoute.mode === 'detail') {
      await saveImageSiteDetail(tab, pageUrl);
    } else {
      await openImageSitePicker(tab, pageUrl);
    }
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

/** 离线队列里的视频条目：投递元数据；仅入队时已确认同平台来源且已同意时补做会话转交。 */
async function flushVideoItem(
  port: number,
  token: string,
  payload: VideoCapturePayload,
  videoSessionAllowed: boolean,
) {
  const result = await sendVideoCapture(port, token, payload);
  if (!result.ok) return result;
  if (
    videoSessionAllowed &&
    result.needSession &&
    result.needSession === payload.platform
  ) {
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
  const collected = await withHardTimeout(
    () => collectPlatformCookies(platform, pageUrl),
    COOKIE_COLLECT_TIMEOUT_MS,
  );
  if (collected.timedOut) return false;
  const cookies = collected.value;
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

async function recordNotice(notice: Notice, message: string, ok: boolean): Promise<void> {
  const badge = noticeBadge(notice.kind);
  setBadge(badge.text, badge.color);
  scheduleBadgeClear();
  await saveLastResult({ at: Date.now(), ok, message, kind: notice.kind });
}

async function announce(notice: Notice, message: string, ok: boolean, tabId?: number | null): Promise<void> {
  await recordNotice(notice, message, ok);
  await notifyCapture(notice, { tabId });
}

/** 页面内调用方已自行提示时的后台状态更新：只记角标/最近结果，不重复弹通知。 */
async function announceQuiet(
  notice: Notice,
  message: string,
  ok: boolean,
  _tabId?: number | null,
): Promise<void> {
  await recordNotice(notice, message, ok);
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
