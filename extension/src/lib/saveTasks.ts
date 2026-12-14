/**
 * 后台保存任务编排（文章 / 图片 / 视频）。
 *
 * 由 background Service Worker 执行：popup 只发一条任务消息，随后可以关闭——
 * 提取、本地化配图、投递与离线暂存都在后台继续。进度与结果以消息回传，
 * 弹窗还开着时用于更新任务卡；关掉后角标与通知照样给出反馈。
 */

import { probeBridge, sendCapture, sendVideoCapture, sendVideoSession } from './bridge';
import { describeFailure } from './errors';
import { enrichPayloadWithImageBytes } from './imageFetch';
import {
  articleImageOverflowNotice,
  articleImageQueuedNotice,
  articleImageStats,
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  sourceFromPage,
} from './payload';
import type { CaptureOptions } from './payload';
import type { CollectedPageImage } from './collect';
import { captureBestSiteIcon, defaultSiteIconUrl } from './siteIcon';
import {
  clearToken,
  enqueueOffline,
  loadToken,
  loadVideoCookieConsent,
  saveVideoCookieConsent,
  VIDEO_AUTO_SESSION_KEY,
} from './session';
import { extractArticleFromTab } from './tabExtract';
import type { CapturePayload, CaptureReport, VideoPlatform } from './types';
import { VIDEO_SESSION_PLATFORMS } from './types';
import {
  buildCookieHeader,
  buildVideoPayload,
  checkVideoPayloadSize,
  collectPageVideo,
  isHttpUrl,
  platformFromUrl,
  showVideoCookieConsent,
} from './video';
import type { PageVideoInfo } from './video';
import {
  captureFailureNotice,
  captureSuccessNotice,
  offlineQueuedNotice,
  unpairedNotice,
} from './notify';
import type { Notice } from './notify';

export type SaveTaskKind = 'article' | 'images' | 'video';

export interface SaveTaskBase {
  taskId: string;
  kind: SaveTaskKind;
  tabId: number;
  pageUrl: string;
  pageTitle: string;
  label: string;
  options: CaptureOptions;
  /** 强制重新抓取（重复文章就地覆盖，不产生新条目）。 */
  refresh?: boolean;
}

export interface ArticleSaveTask extends SaveTaskBase {
  kind: 'article';
  expandThread: boolean;
  prefs: Record<string, boolean>;
}

export interface ImagesSaveTask extends SaveTaskBase {
  kind: 'images';
  images: CollectedPageImage[];
  /** 超限截断提示（如「单次最多 50 张」），随离线暂存提示一起展示。 */
  truncationNote?: string;
}

export interface VideoSaveTask extends SaveTaskBase {
  kind: 'video';
  platform: VideoPlatform;
  /** 右键点在 <video> 上时给出的直链。 */
  mediaUrl?: string | null;
}

export type SaveTask = ArticleSaveTask | ImagesSaveTask | VideoSaveTask;

/** 后台 → 弹窗：保存进度（弹窗关闭后消息自然丢弃，不影响任务）。 */
export interface SaveProgress {
  type: 'save-progress';
  taskId: string;
  title: string;
  detail?: string;
  progress: number | null;
}

/** 后台 → 弹窗：任务结束。 */
export interface SaveFinish {
  type: 'save-finish';
  taskId: string;
  outcome: 'saved' | 'queued' | 'failed' | 'cancelled';
  title: string;
  detail: string;
  suggestImages?: boolean;
  duplicate?: boolean;
  /** 桌面端条目 ID（用于「在 Fullfold 中打开」）。 */
  savedIds?: string[];
  report?: CaptureReport;
}

export interface SaveTaskHooks {
  send: (message: SaveProgress | SaveFinish) => void;
  announce: (notice: Notice, message: string, ok: boolean, tabId: number | null) => Promise<void>;
  afterQueue: () => Promise<void>;
  isCancelled: () => boolean;
}

export const SESSION_TTL_SECONDS = 30 * 60;
const VIDEO_SESSION_TTL_MS = SESSION_TTL_SECONDS * 1000;

function progress(
  hooks: SaveTaskHooks,
  task: SaveTask,
  title: string,
  detail?: string,
  percent: number | null = null,
): void {
  hooks.send({ type: 'save-progress', taskId: task.taskId, title, detail, progress: percent });
}

function finish(hooks: SaveTaskHooks, task: SaveTask, result: Omit<SaveFinish, 'type' | 'taskId'>): SaveFinish {
  const message: SaveFinish = { type: 'save-finish', taskId: task.taskId, ...result };
  hooks.send(message);
  return message;
}

interface Delivered {
  outcome: 'saved' | 'queued' | 'failed' | 'cancelled';
  report?: CaptureReport;
  error?: string;
  /** 离线暂存的条数（queued 时）。 */
  queuedCount?: number;
  /** 是否需要提示重新配对 / 打开软件等（由 announce 已发）。 */
}

/**
 * 统一投递：未配对 / 桥未开 / 网络中断时进离线队列；4xx 不可恢复错误原样返回。
 * 成功与失败的「系统级」提示也在这里发出，保证弹窗关闭时用户仍能看到反馈。
 */
async function deliverCapture(
  task: SaveTask,
  payload: CapturePayload,
  hooks: SaveTaskHooks,
  queuedNote?: string,
): Promise<Delivered> {
  const limitIssue = checkPayloadLimits(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return { outcome: 'failed', error: reason };
  }
  if (hooks.isCancelled()) return { outcome: 'cancelled' };

  const token = await loadToken();
  if (!token) {
    const notice = unpairedNotice();
    await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
    return { outcome: 'failed', error: notice.sub };
  }

  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, task.label);
    await hooks.afterQueue();
    const notice = offlineQueuedNotice(count);
    if (queuedNote) notice.sub = `${notice.sub} ${queuedNote}`;
    await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
    return { outcome: 'queued', queuedCount: count };
  }

  if (hooks.isCancelled()) return { outcome: 'cancelled' };
  progress(hooks, task, '正在发送到 Fullfold…', '内容正在写入本地图库。', 0.9);
  const result = await sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, task.label);
      await hooks.afterQueue();
      const notice = offlineQueuedNotice(count);
      if (queuedNote) notice.sub = `${notice.sub} ${queuedNote}`;
      await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
      return { outcome: 'queued', queuedCount: count };
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      const notice = unpairedNotice();
      await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
      return { outcome: 'failed', error: notice.sub };
    }
    const reason = describeFailure(result.message).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return { outcome: 'failed', error: reason };
  }
  return { outcome: 'saved', report: result.report };
}

/* ------------------------------------------------------------------ */
/* 文章                                                                */
/* ------------------------------------------------------------------ */

async function runArticleTask(task: ArticleSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  const video = await collectVideo(task.tabId);
  progress(
    hooks,
    task,
    '正在提取正文与高保真快照…',
    '整页内容会先在本机解析，不会上传到任何服务器。',
  );
  const page = await extractArticleFromTab(
    task.tabId,
    { expandThread: task.expandThread, pageUrl: task.pageUrl, prefs: task.prefs },
    (stage) => {
      if (stage.stage === 'expand') {
        progress(hooks, task, '正在展开折叠的长帖…', '只在本机解析页面，滚完会自动回到原来的阅读位置。');
      } else if (stage.stage === 'collect') {
        progress(hooks, task, `正在补齐同作者长串…已收 ${stage.count} 条`);
      }
    },
  );
  if (!page.extraction.ok && !video?.hasVideo) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: '没能提取这篇文章',
      detail: page.extraction.error,
      suggestImages: true,
    });
  }
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });

  const article = page.extraction.ok ? page.extraction.article : {
    title: page.title || task.pageTitle,
    author: null,
    published_at: null,
    excerpt: null,
    site: '',
    cover: video?.poster ?? null,
    markdown: `[查看原网页](${task.pageUrl})`,
    html: '',
    text: task.pageTitle,
    inlineImages: [],
    wordCount: 0,
  };
  if (!article.cover && video?.hasVideo) article.cover = video.poster;
  const siteUrl = page.url || task.pageUrl;
  const siteIcon = await captureBestSiteIcon(
    [...(page.iconCandidates ?? []), defaultSiteIconUrl(siteUrl)],
    {},
    siteUrl,
  );
  const rawPayload = buildExtractedArticlePayload(article, page, { url: task.pageUrl, title: task.pageTitle }, {
    ...task.options,
    siteIcon,
  });
  if (video?.hasVideo) {
    rawPayload.video = {
      page_url: task.pageUrl,
      platform: platformFromUrl(task.pageUrl),
      ...(video.mediaUrl ? { media_url: video.mediaUrl } : {}),
      ...(isHttpUrl(video.poster) ? { poster: video.poster } : {}),
      ...(video.durationMs ? { duration_ms: video.durationMs } : {}),
    };
  }
  if (task.refresh) rawPayload.refresh = true;
  const stats = articleImageStats(article);
  const overflow = articleImageOverflowNotice(stats.total, rawPayload.images.length);

  let payload = rawPayload;
  if (payload.images.length > 0) {
    const detail = '配图会和文章一起存进本地图库。';
    progress(hooks, task, `正在本地化配图 0 / ${payload.images.length}…`, detail, 0);
    const enriched = await enrichPayloadWithImageBytes(payload, payload.source.url, (done, total) => {
      progress(
        hooks,
        task,
        `正在本地化配图 ${done} / ${total}…`,
        detail,
        total > 0 ? done / total : null,
      );
    });
    payload = enriched.payload;
  }
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });

  const queuedNote = articleImageQueuedNotice(stats.total, payload.images.length) || undefined;
  const delivered = await deliverCapture(task, payload, hooks, queuedNote);
  if (delivered.outcome === 'cancelled') {
    return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });
  }
  if (delivered.outcome === 'queued') {
    const detail =
      `共 ${delivered.queuedCount ?? 0} 条待同步，桌面端恢复后会自动补存。` +
      (queuedNote ? ` ${queuedNote}` : '');
    return finish(hooks, task, { outcome: 'queued', title: '连接中断，已先暂存到离线队列', detail });
  }
  if (delivered.outcome === 'failed' || !delivered.report) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: '保存失败',
      detail: delivered.error ?? '内容没有发出去，请稍后重试。',
      suggestImages: true,
    });
  }

  const report = delivered.report;
  if (payload.video && VIDEO_SESSION_PLATFORMS.includes(payload.video.platform ?? 'generic')) {
    const settings = await chrome.storage.local.get(VIDEO_AUTO_SESSION_KEY).catch(() => ({}));
    const token = await loadToken();
    const probe = await probeBridge();
    if ((settings as Record<string, unknown>)[VIDEO_AUTO_SESSION_KEY] !== false && token && probe.ok) {
      await transferVideoSession(probe.port, token, task.pageUrl, payload.video.platform ?? 'generic');
    }
  }
  const duplicate = report.accepted === 0 && report.duplicates > 0;
  if (duplicate) {
    const detail = '文章已存在。可以「更新标签/文件夹」，或「强制重新抓取」覆盖正文。';
    await hooks.announce(captureSuccessNotice(task.label, detail), `${task.label}：文章已存在`, true, task.tabId);
    return finish(hooks, task, {
      outcome: 'saved',
      title: task.label,
      detail,
      duplicate: true,
      savedIds: report.items,
      report,
    });
  }
  const imagesFailed = report.failed.length;
  const imagesSaved = Math.max(0, payload.images.length - imagesFailed);
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (imagesSaved > 0) parts.push(`图片 ${imagesSaved}`);
  if (imagesFailed > 0) parts.push(`图片失败 ${imagesFailed}`);
  if (overflow) parts.push(overflow);
  const detail = `${parts.join('，')}，已写入 Fullfold。`;
  await hooks.announce(captureSuccessNotice(task.label, detail), `${task.label}：${parts.join('，')}`, true, task.tabId);
  return finish(hooks, task, {
    outcome: 'saved',
    title: task.label,
    detail,
    savedIds: report.items,
    report,
  });
}

/* ------------------------------------------------------------------ */
/* 图片                                                                */
/* ------------------------------------------------------------------ */

async function runImagesTask(task: ImagesSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  const source = sourceFromPage(task.pageUrl, task.pageTitle);
  const rawPayload = buildImagesPayload(source, task.images, 'cover', task.options);
  if (task.refresh) rawPayload.refresh = true;
  progress(
    hooks,
    task,
    `正在准备图片 0 / ${task.images.length}…`,
    '在本机内直接读取原图，需要时沿用当前的登录状态。',
    0,
  );
  const enriched = await enrichPayloadWithImageBytes(rawPayload, task.pageUrl, (done, total) => {
    progress(
      hooks,
      task,
      `正在准备图片 ${done} / ${total}…`,
      '在本机内直接读取原图，需要时沿用当前的登录状态。',
      total > 0 ? done / total : null,
    );
  });
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });

  const delivered = await deliverCapture(task, enriched.payload, hooks, task.truncationNote);
  if (delivered.outcome === 'cancelled') {
    return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });
  }
  if (delivered.outcome === 'queued') {
    const detail =
      `共 ${delivered.queuedCount ?? 0} 条待同步，桌面端恢复后会自动补存。` +
      (task.truncationNote ? ` ${task.truncationNote}` : '');
    return finish(hooks, task, { outcome: 'queued', title: '已先暂存到离线队列', detail });
  }
  if (delivered.outcome === 'failed' || !delivered.report) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: '保存失败',
      detail: delivered.error ?? '内容没有发出去，请稍后重试。',
      suggestImages: true,
    });
  }
  const report = delivered.report;
  const detail =
    report.accepted > 0
      ? `已写入 Fullfold。${task.truncationNote ? task.truncationNote : ''}`.trim()
      : `${task.truncationNote ?? '桌面端没有新增内容。'}`;
  await hooks.announce(
    captureSuccessNotice(task.label, report.accepted > 0 ? '图片已写入 Fullfold。' : '这些图片已经在库里。'),
    task.label,
    true,
    task.tabId,
  );
  return finish(hooks, task, {
    outcome: 'saved',
    title: task.label,
    detail,
    savedIds: report.items,
    report,
  });
}

/* ------------------------------------------------------------------ */
/* 视频                                                                */
/* ------------------------------------------------------------------ */

async function collectVideo(tabId: number): Promise<PageVideoInfo | null> {
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId },
      func: collectPageVideo,
    });
    return (injection?.result as PageVideoInfo | null) ?? null;
  } catch {
    return null;
  }
}

async function askVideoCookieConsent(tabId: number): Promise<boolean> {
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

/** 读取当前网站登录标记并一次性交给桌面端；内容不进日志、不落盘。 */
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

async function runVideoTask(task: VideoSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  progress(hooks, task, '正在登记视频…', '只存视频信息和封面，视频下载由桌面端完成。');
  const details = await collectVideo(task.tabId);
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: '已取消保存', detail: '' });

  const payload = buildVideoPayload({
    pageUrl: task.pageUrl,
    mediaUrl: isHttpUrl(task.mediaUrl) ? task.mediaUrl : details?.mediaUrl ?? null,
    poster: details?.poster ?? null,
    title: task.pageTitle || details?.pageTitle || '',
    platform: task.platform || platformFromUrl(task.pageUrl),
    folders: task.options.folders,
    tags: task.options.tags,
  });
  const limitIssue = checkVideoPayloadSize(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return finish(hooks, task, { outcome: 'failed', title: '保存视频失败', detail: reason });
  }

  const token = await loadToken();
  if (!token) {
    const notice = unpairedNotice();
    await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
    return finish(hooks, task, { outcome: 'failed', title: '保存视频失败', detail: notice.sub ?? '' });
  }
  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, task.label, 'video');
    await hooks.afterQueue();
    const notice = offlineQueuedNotice(count);
    notice.sub = `${notice.sub} 视频只暂存信息，打开桌面端后自动登记。`;
    await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
    return finish(hooks, task, {
      outcome: 'queued',
      title: '已先暂存到离线队列',
      detail: `共 ${count} 条待同步，桌面端恢复后会自动登记视频。`,
    });
  }

  progress(hooks, task, '正在发送到 Fullfold…', '视频会出现在剪藏栏，可随时下载或播放。', 0.9);
  const result = await sendVideoCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, task.label, 'video');
      await hooks.afterQueue();
      const notice = offlineQueuedNotice(count);
      notice.sub = `${notice.sub} 视频只暂存信息，打开桌面端后自动登记。`;
      await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
      return finish(hooks, task, {
        outcome: 'queued',
        title: '连接中断，已先暂存到离线队列',
        detail: `共 ${count} 条待同步，桌面端恢复后会自动登记视频。`,
      });
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      const notice = unpairedNotice();
      await hooks.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, task.tabId);
      return finish(hooks, task, { outcome: 'failed', title: '保存视频失败', detail: notice.sub ?? '' });
    }
    const reason = describeFailure(result.message).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return finish(hooks, task, { outcome: 'failed', title: '保存视频失败', detail: reason });
  }

  let sessionNote = '';
  if (result.needSession && result.needSession === payload.platform) {
    const agreed = (await loadVideoCookieConsent()) || (await askVideoCookieConsent(task.tabId));
    if (agreed) {
      const transferred = await transferVideoSession(probe.port, token, payload.page_url, payload.platform);
      if (transferred) sessionNote = '登录状态已一次性转交，可以下载了。';
    } else {
      sessionNote = '没有转交登录状态，部分视频可能下载失败。';
    }
  }
  const detailText = sessionNote || '已登记到剪藏栏，可在桌面端下载或播放。';
  await hooks.announce(
    captureSuccessNotice('已存视频', detailText),
    `已登记视频 ${result.jobId}`,
    true,
    task.tabId,
  );
  return finish(hooks, task, { outcome: 'saved', title: '已存视频', detail: detailText });
}

/** 统一入口：按任务类型跑完整流程并返回结束消息（同时已通过 hooks.send 发送过）。 */
export async function runSaveTask(task: SaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  try {
    if (task.kind === 'article') return await runArticleTask(task, hooks);
    if (task.kind === 'images') return await runImagesTask(task, hooks);
    return await runVideoTask(task, hooks);
  } catch (error) {
    const copy = describeFailure(error);
    await hooks.announce(captureFailureNotice(copy.message), copy.message, false, task.tabId);
    return finish(hooks, task, {
      outcome: 'failed',
      title: task.kind === 'article' ? '没能提取这篇文章' : '保存失败',
      detail: copy.message,
      suggestImages: copy.suggestImages,
    });
  }
}

/** 供弹窗/后台共用的空实现（单元测试用；真实后台会提供完整 hooks）。 */
export function noopHooks(): SaveTaskHooks {
  return {
    send: () => undefined,
    announce: async () => undefined,
    afterQueue: async () => undefined,
    isCancelled: () => false,
  };
}
