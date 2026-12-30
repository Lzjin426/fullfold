import { t, tf } from './i18n';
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
import { adaptPayloadForReceiver, fallbackDegradedNote } from './imageFeedback';
import {
  articleImageOverflowNotice,
  articleImageQueuedNotice,
  articleImageStats,
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  sourceFromPage,
} from './payload';
import {
  applyImageTaskSourceMeta,
  imagesFromExtractedArticle,
  isImageSiteSource,
  sourceFromExtractedArticle,
  type ImageTaskSourceMeta,
} from './imageSite';
import type { CaptureOptions } from './payload';
import type { CollectedPageImage } from './collect';
import { captureBestSiteIcon, defaultSiteIconUrl } from './siteIcon';
import { captureAuthorAvatar, captureQuoteAvatars } from './authorAvatar';
import {
  clearToken,
  createCaptureRequestId,
  enqueueOffline,
  loadToken,
  loadVideoCookieConsent,
  saveVideoCookieConsent,
  VIDEO_AUTO_SESSION_KEY,
} from './session';
import { extractArticleFromTab, extractInlineArticleFromTab, extractXArticleInBackground } from './tabExtract';
import type { InlineCaptureKind, InlineSite } from './inlineClip';
import type { CapturePayload, CaptureReport, VideoCapturePayload, VideoPlatform } from './types';
import { VIDEO_SESSION_PLATFORMS } from './types';
import { editionOf } from './edition';
import {
  buildPrioritizedCookieHeader,
  buildStructuredCookies,
  buildVideoPayload,
  checkVideoPayloadSize,
  collectPageVideo,
  collectPlatformCookies,
  isHttpUrl,
  platformFromUrl,
  showVideoCookieConsent,
  videoCookieConsentCopy,
  videoSessionSourceAllowedForTab,
} from './video';
import type { PageVideoInfo } from './video';
import {
  captureFailureNotice,
  captureSuccessNotice,
  offlineQueuedNotice,
  unpairedNotice,
} from './notify';
import type { Notice } from './notify';
import { captureReportCounts, classifyCaptureReport } from './report';
import {
  partialSaveDetail,
  planImagesSaveResult,
  type PartialSaveInfo,
} from './partialSave';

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
  /** 页面内调用方已自行展示保存中/结果提示（如挑图画廊），后台不再重复注入通知。 */
  silentNotice?: boolean;
}

export interface ArticleSaveTask extends SaveTaskBase {
  kind: 'article';
  expandThread: boolean;
  prefs: Record<string, boolean>;
  /** 页内一键按钮定向提取目标（只解析当前推文/卡片/笔记，不扫整页）。 */
  inline?: {
    site: InlineSite;
    kind: InlineCaptureKind;
    selector: string;
    xArticleUrl?: string;
  };
}

export interface ImagesSaveTask extends SaveTaskBase {
  kind: 'images';
  images: CollectedPageImage[];
  /** 页内一键定向收图：只解析被点作品节点并转成图像载荷，绝不回退文章。 */
  inline?: {
    site: InlineSite;
    kind: InlineCaptureKind;
    selector: string;
  };
  /** 站点识别出的规范来源元数据（作者 / 原页 / 发布时间 / 摘要）。 */
  source?: ImageTaskSourceMeta;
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
  outcome: 'saved' | 'queued' | 'partial' | 'failed' | 'unknown' | 'cancelled';
  title: string;
  detail: string;
  /** 图片批量保存部分失败：明确区分已保存/未保存，并携带可重试的原始图片项。 */
  partial?: PartialSaveInfo;
  suggestImages?: boolean;
  duplicate?: boolean;
  /** 是否发生原图降级或旧桌面端格式转换。 */
  degraded?: boolean;
  /** 面向用户的降级/转换说明。 */
  note?: string;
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

function reportWarningsNote(report: CaptureReport | null | undefined): string {
  const warnings = Array.isArray(report?.warnings)
    ? report.warnings.map((item) => (typeof item === 'string' ? item.trim() : '')).filter(Boolean)
    : [];
  return Array.from(new Set(warnings)).join('；');
}

function finish(hooks: SaveTaskHooks, task: SaveTask, result: Omit<SaveFinish, 'type' | 'taskId'>): SaveFinish {
  const message: SaveFinish = { type: 'save-finish', taskId: task.taskId, ...result };
  hooks.send(message);
  return message;
}

interface Delivered {
  outcome: 'saved' | 'exists' | 'queued' | 'failed' | 'unknown' | 'cancelled';
  report?: CaptureReport;
  error?: string;
  /** 离线暂存的条数（queued 时）。 */
  queuedCount?: number;
  /** 成功投递使用的端口与令牌（后续一次性登录态转交直接复用，不再二次探活）。 */
  port?: number;
  token?: string;
  /** 目标旧桌面端不支持独立预览时转码保存产生的降级提示。 */
  conversionNotes?: string[];
  converted?: number;
  /** 是否需要提示重新配对 / 打开软件等（由 announce 已发）。 */
}

async function safeEnqueue(
  task: SaveTask,
  payload: CapturePayload | VideoCapturePayload,
  hooks: SaveTaskHooks,
  route: 'capture' | 'video',
  options: { requestId?: string; videoSessionAllowed?: boolean } = {},
): Promise<{ ok: true; count: number } | { ok: false; reason: string }> {
  try {
    const count = await enqueueOffline(payload, task.label, route, options);
    await hooks.afterQueue();
    return { ok: true, count };
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    const reason =
      detail || t('离线暂存失败：本地存储空间不足，请先打开桌面端或清理空间后重试。');
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return { ok: false, reason };
  }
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
  const requestId = createCaptureRequestId();

  const probe = await probeBridge();
  if (!probe.ok) {
    const anyToken = await loadToken();
    if (!anyToken) {
      const notice = unpairedNotice();
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return { outcome: 'failed', error: notice.sub };
    }
    const queued = await safeEnqueue(task, payload, hooks, 'capture', { requestId });
    if (!queued.ok) return { outcome: 'failed', error: queued.reason };
    const notice = offlineQueuedNotice(queued.count);
    if (queuedNote) notice.sub = `${notice.sub} ${queuedNote}`;
    await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
    return { outcome: 'queued', queuedCount: queued.count };
  }

  const edition = editionOf(probe.health);
  const token = await loadToken(edition);
  if (!token) {
    const notice = unpairedNotice();
    await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
    return { outcome: 'failed', error: notice.sub };
  }

  if (hooks.isCancelled()) return { outcome: 'cancelled' };
  progress(hooks, task, t('正在发送到 Fullfold…'), t('内容正在写入本地图库。'), 0.9);
  const adapted = adaptPayloadForReceiver(payload, probe.health);
  const result = await sendCapture(probe.port, token, adapted.payload, requestId);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const queued = await safeEnqueue(task, payload, hooks, 'capture', { requestId });
      if (!queued.ok) return { outcome: 'failed', error: queued.reason };
      const notice = offlineQueuedNotice(queued.count);
      if (queuedNote) notice.sub = `${notice.sub} ${queuedNote}`;
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return { outcome: 'queued', queuedCount: queued.count };
    }
    if (result.code === 'unauthorized') {
      await clearToken(edition, token);
      const notice = unpairedNotice();
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return { outcome: 'failed', error: notice.sub };
    }
    const reason = describeFailure(result.message).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return { outcome: 'failed', error: reason };
  }
  const reportOutcome = classifyCaptureReport(result.report);
  if (reportOutcome === 'failed') {
    const rawReason =
      Array.isArray(result.report?.failed) ?
        result.report.failed.find(
          (item) => typeof item?.reason === 'string' && item.reason.trim().length > 0,
        )?.reason.trim()
      : '';
    const reason = rawReason ? describeFailure(rawReason).message : t('保存失败，请重试');
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return { outcome: 'failed', report: result.report, error: reason };
  }
  if (reportOutcome === 'unknown') {
    const reason = t('桌面端没有确认保存结果，请稍后重试。');
    await hooks.announce(
      { kind: 'warn', title: t('保存结果未确认'), sub: reason },
      reason,
      false,
      task.tabId,
    );
    return { outcome: 'unknown', report: result.report, error: reason };
  }
  // 只有真正新增入库才发生了格式转换落盘；旧端返回重复条目时不能声称已转换保存。
  const actuallySaved = reportOutcome === 'saved';
  return {
    outcome: reportOutcome === 'exists' ? 'exists' : 'saved',
    report: result.report,
    port: probe.port,
    token,
    conversionNotes: actuallySaved ? adapted.notes : [],
    converted: actuallySaved ? adapted.converted : 0,
  };
}

/* ------------------------------------------------------------------ */
/* 文章                                                                */
/* ------------------------------------------------------------------ */

async function runArticleTask(task: ArticleSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  const xArticleUrl = task.inline?.xArticleUrl;
  const fullXArticle = xArticleUrl !== undefined;
  progress(
    hooks,
    task,
    fullXArticle ? t('正在剪藏全文') : t('正在提取正文与高保真快照…'),
    t('整页内容会先在本机解析，不会上传到任何服务器。'),
  );
  // 视频采集与正文提取合二为一：不再在提取前盲跑全页 collectPageVideo，
  // 视频（含纯视频推文）由各站点在正文作用域内原位产出 `extracted.videos`。
  const page = fullXArticle
    ? await extractXArticleInBackground(task.tabId, task.pageUrl, xArticleUrl)
    : task.inline
    ? await extractInlineArticleFromTab(task.tabId, {
        site: task.inline.site,
        kind: task.inline.kind,
        selector: task.inline.selector,
        pageUrl: task.pageUrl,
        pageTitle: task.pageTitle,
      })
    : await extractArticleFromTab(
        task.tabId,
        { expandThread: task.expandThread, pageUrl: task.pageUrl, prefs: task.prefs },
        (stage) => {
          if (stage.stage === 'expand') {
            progress(hooks, task, t('正在展开折叠的长帖…'), t('只在本机解析页面，滚完会自动回到原来的阅读位置。'));
          } else if (stage.stage === 'collect') {
            progress(hooks, task, tf('正在补齐同作者长串…已收 {0} 条', stage.count));
          }
        },
      );
  if (!page.extraction.ok) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: t('没能提取这篇文章'),
      detail: page.extraction.error,
      suggestImages: !fullXArticle,
    });
  }
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });

  const article = page.extraction.article;
  const siteUrl = page.url || task.pageUrl;
  const siteIcon = await captureBestSiteIcon(
    [...(page.iconCandidates ?? []), defaultSiteIconUrl(siteUrl)],
    {},
    siteUrl,
  );
  // 作者头像独立采集：同源带 Cookie、跨源 omit，失败静默，不阻断文章保存，也不占正文配图名额。
  const [authorAvatar, quoteAvatars] = await Promise.all([
    captureAuthorAvatar(article.authorAvatarUrl, {}, siteUrl),
    captureQuoteAvatars(article.quoteAvatarUrls ?? [], siteUrl),
  ]);
  const rawPayload = buildExtractedArticlePayload(article, page, { url: task.pageUrl, title: task.pageTitle }, {
    ...task.options,
    siteIcon,
    authorAvatar,
  });
  if (task.refresh) rawPayload.refresh = true;
  if (quoteAvatars.length > 0) rawPayload.article.quote_avatars = quoteAvatars;
  if (fullXArticle) rawPayload.article.require_all_images = true;
  const stats = articleImageStats(article);
  const overflow = articleImageOverflowNotice(stats.total, rawPayload.images.length);
  if (fullXArticle && overflow) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: t('没能保存全文'),
      detail: t('这篇长文章的配图超出单次保存上限，全文未入库。'),
    });
  }

  let payload = rawPayload;
  let fallbackNote = '';
  if (payload.images.length > 0) {
    const detail = '';

    progress(hooks, task, tf('正在本地化配图 0 / {0}…', payload.images.length), detail, 0);
    const enriched = await enrichPayloadWithImageBytes(payload, payload.source.url, (done, total) => {
      progress(
        hooks,
        task,
        tf('正在本地化配图 {0} / {1}…', done, total),
        detail,
        total > 0 ? done / total : null,
      );
    });
    payload = enriched.payload;
    fallbackNote = fallbackDegradedNote(enriched.fallbackCount);
  }
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });

  const queuedNote = articleImageQueuedNotice(stats.total, payload.images.length) || undefined;
  const delivered = await deliverCapture(task, payload, hooks, queuedNote);
  if (delivered.outcome === 'cancelled') {
    return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });
  }
  if (delivered.outcome === 'queued') {
    const detail =
      tf('共 {0} 条待同步，桌面端恢复后会自动补存。', delivered.queuedCount ?? 0) +
      (queuedNote ? ` ${queuedNote}` : '') +
      (fallbackNote ? ` ${fallbackNote}` : '');
    return finish(hooks, task, {
      outcome: 'queued',
      title: t('连接中断，已先暂存到离线队列'),
      detail,
      ...(fallbackNote ? { degraded: true, note: fallbackNote } : {}),
    });
  }
  if (delivered.outcome === 'failed' || delivered.outcome === 'unknown' || !delivered.report) {
    const unconfirmed = delivered.outcome === 'unknown';
    return finish(hooks, task, {
      outcome: 'failed',
      title: unconfirmed ? t('保存结果未确认') : t('保存失败'),
      detail:
        delivered.error ??
        (unconfirmed ? t('桌面端没有确认保存结果，请稍后重试。') : t('内容没有发出去，请稍后重试。')),
      suggestImages: !unconfirmed && !fullXArticle,
    });
  }

  const report = delivered.report;
  if (fullXArticle && report.failed.length > 0) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: t('没能保存全文'),
      detail: t('文章配图未保存完整，请重试。'),
    });
  }
  const warningNote = reportWarningsNote(delivered.report);
  const degradationNote = [fallbackNote, warningNote, ...(delivered.conversionNotes ?? [])]
    .filter(Boolean)
    .join(' ');
  const degradedFields = degradationNote ? { degraded: true, note: degradationNote } : {};
  // 直接复用刚成功投递的端口与令牌：剪藏成功后不再二次 probeBridge。
  // 一篇文章可能混排多个平台的视频（例如 B 站 + YouTube），按平台去重后逐个转交登录态。
  const videoPlatforms = new Set<VideoPlatform>();
  for (const video of payload.videos ?? []) {
    if (video.platform) videoPlatforms.add(video.platform);
  }
  if (payload.video?.platform) videoPlatforms.add(payload.video.platform);
  const sessionPlatforms = [...videoPlatforms].filter((platform) =>
    VIDEO_SESSION_PLATFORMS.includes(platform),
  );
  if (sessionPlatforms.length > 0 && delivered.port && delivered.token) {
    const settings = await chrome.storage.local.get(VIDEO_AUTO_SESSION_KEY).catch(() => ({}));
    if ((settings as Record<string, unknown>)[VIDEO_AUTO_SESSION_KEY] !== false) {
      for (const platform of sessionPlatforms) {
        await transferVideoSession(delivered.port, delivered.token, task.pageUrl, platform);
      }
    }
  }
  const duplicate = report.accepted === 0 && report.duplicates > 0;
  if (duplicate) {
    const detail = `${t('文章已存在。可以「更新标签/文件夹」，或「强制重新抓取」覆盖正文。')}${degradationNote ? ` ${degradationNote}` : ''}`;
    await hooks.announce(captureSuccessNotice(task.label, detail), tf('{0}：文章已存在', task.label), true, task.tabId);
    return finish(hooks, task, {
      outcome: 'saved',
      title: task.label,
      detail,
      duplicate: true,
      savedIds: report.items,
      report,
      ...degradedFields,
    });
  }
  const imagesFailed = report.failed.length;
  const imagesSaved = Math.max(0, payload.images.length - imagesFailed);
  const parts = [tf('新增 {0}', report.accepted)];
  if (report.duplicates > 0) parts.push(tf('重复 {0}', report.duplicates));
  if (imagesSaved > 0) parts.push(tf('图片 {0}', imagesSaved));
  if (imagesFailed > 0) parts.push(tf('图片失败 {0}', imagesFailed));
  if (overflow) parts.push(overflow);
  const videoNote =
    (payload.videos?.length ?? 0) > 0
      ? t('视频文件尚未下载，暂不能离线播放；可在桌面端按需下载。')
      : '';
  const detail =
    tf('{0}，已写入 Fullfold。', parts.join(t('，'))) +
    (degradationNote ? ` ${degradationNote}` : '') +
    (videoNote ? ` ${videoNote}` : '');
  const announceText =
    (degradationNote
      ? tf('{0}：{1}', task.label, `${parts.join(t('，'))}；${degradationNote}`)
      : tf('{0}：{1}', task.label, parts.join(t('，')))) +
    (videoNote ? `；${videoNote}` : '');
  await hooks.announce(captureSuccessNotice(task.label, detail), announceText, true, task.tabId);
  return finish(hooks, task, {
    outcome: 'saved',
    title: task.label,
    detail,
    savedIds: report.items,
    report,
    ...degradedFields,
  });
}

/* ------------------------------------------------------------------ */
/* 图片                                                                */
/* ------------------------------------------------------------------ */

async function runImagesTask(task: ImagesSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  let source = sourceFromPage(task.pageUrl, task.pageTitle);
  let images = task.images;
  if (task.inline) {
    progress(hooks, task, t('正在提取当前作品原图…'), t('只解析被点击的这一个作品，不会扫描整页。'));
    const page = await extractInlineArticleFromTab(task.tabId, {
      site: task.inline.site,
      kind: task.inline.kind,
      selector: task.inline.selector,
      pageUrl: task.pageUrl,
      pageTitle: task.pageTitle,
    });
    if (!page.extraction.ok) {
      return finish(hooks, task, {
        outcome: 'failed',
        title: t('没能提取这张作品'),
        detail: page.extraction.error,
        suggestImages: false,
      });
    }
    if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });
    const article = page.extraction.article;
    source = sourceFromExtractedArticle(article, task.pageUrl, task.pageTitle);
    images = imagesFromExtractedArticle(article, task.pageUrl);
    if (images.length === 0) {
      return finish(hooks, task, {
        outcome: 'failed',
        title: t('没能提取这张作品'),
        detail: t('没有找到可保存的作品原图，请刷新页面后重试。'),
        suggestImages: false,
      });
    }
  } else {
    source = applyImageTaskSourceMeta(source, task.source);
  }
  const rawPayload = buildImagesPayload(source, images, 'cover', task.options);
  if (task.refresh) rawPayload.refresh = true;
  progress(
    hooks,
    task,
    tf('正在准备图片 0 / {0}…', images.length),
    t('在本机内直接读取原图，需要时沿用当前的登录状态。'),
    0,
  );
  const originalOnly = isImageSiteSource(source.url);
  const enriched = await enrichPayloadWithImageBytes(rawPayload, source.url || task.pageUrl, (done, total) => {
    progress(
      hooks,
      task,
      tf('正在准备图片 {0} / {1}…', done, total),
      t('在本机内直接读取原图，需要时沿用当前的登录状态。'),
      total > 0 ? done / total : null,
    );
  }, { originalOnly });
  const rejected = originalOnly ? enriched.failed.filter((entry) => entry.reason === 'not_original') : [];
  if (originalOnly && enriched.payload.images.length === 0) {
    return finish(hooks, task, {
      outcome: 'failed',
      title: t('没能提取这张作品'),
      detail: t('没有找到可保存的作品原图，请刷新页面后重试。'),
      suggestImages: false,
    });
  }
  const fallbackNote = fallbackDegradedNote(enriched.fallbackCount);
  // buildImagesPayload 会按 MAX_PAGE_IMAGES 截断；这里与真正发出的图片一一对应，
  // 失败项从原始已选模型里挑回，重试时沿用同一 pageUrl / options 与单图元数据。
  const attemptedImages = images.slice(0, rawPayload.images.length);
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });

  const delivered = await deliverCapture(task, enriched.payload, hooks, task.truncationNote);
  if (delivered.outcome === 'cancelled') {
    return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });
  }
  if (delivered.outcome === 'queued') {
    const detail =
      tf('共 {0} 条待同步，桌面端恢复后会自动补存。', delivered.queuedCount ?? 0) +
      (task.truncationNote ? ` ${task.truncationNote}` : '') +
      (rejected.length ? ` ${t('没有找到可保存的作品原图，请刷新页面后重试。')}` : '') +
      (fallbackNote ? ` ${fallbackNote}` : '');
    return finish(hooks, task, {
      outcome: 'queued',
      title: t('已先暂存到离线队列'),
      detail,
      ...(fallbackNote ? { degraded: true, note: fallbackNote } : {}),
    });
  }
  if (delivered.outcome === 'failed' || delivered.outcome === 'unknown' || !delivered.report) {
    const unconfirmed = delivered.outcome === 'unknown';
    return finish(hooks, task, {
      outcome: 'failed',
      title: unconfirmed ? t('保存结果未确认') : t('保存失败'),
      detail:
        delivered.error ??
        (unconfirmed ? t('桌面端没有确认保存结果，请稍后重试。') : t('内容没有发出去，请稍后重试。')),
      suggestImages: !unconfirmed,
    });
  }
  const report = rejected.length
    ? { ...delivered.report, failed: [...delivered.report.failed, ...rejected] }
    : delivered.report;
  const warningNote = reportWarningsNote(report);
  const degradationNote = [fallbackNote, warningNote, ...(delivered.conversionNotes ?? [])]
    .filter(Boolean)
    .join(' ');
  const degradedFields = degradationNote ? { degraded: true, note: degradationNote } : {};
  const plan = planImagesSaveResult(attemptedImages, report);
  if (plan.kind === 'partial') {
    const baseDetail = partialSaveDetail(
      plan.savedCount,
      plan.unsavedCount,
      plan.reason,
      plan.retryable,
    );
    const detail = [baseDetail, task.truncationNote, degradationNote].filter(Boolean).join(' ');
    const info: PartialSaveInfo = {
      savedCount: plan.savedCount,
      unsavedCount: plan.unsavedCount,
      accepted: plan.accepted,
      duplicates: plan.duplicates,
      failedCount: plan.failedCount,
      retryable: plan.retryable,
      retryImages: plan.retryImages,
      reason: plan.reason,
      failures: plan.failures,
    };
    // 部分成功绝不能用绿色成功态：后台角标/通知与弹窗都只给警告态。
    await hooks.announce(
      { kind: 'warn', title: t('部分图片未保存'), sub: detail },
      detail,
      false,
      task.tabId,
    );
    return finish(hooks, task, {
      outcome: 'partial',
      title: t('图片保存结果'),
      detail,
      savedIds: report.items,
      report,
      partial: info,
      ...degradedFields,
    });
  }
  if (plan.kind !== 'complete') {
    const reason = t('桌面端没有确认保存结果，请稍后重试。');
    await hooks.announce(
      { kind: 'warn', title: t('保存结果未确认'), sub: reason },
      reason,
      false,
      task.tabId,
    );
    return finish(hooks, task, {
      outcome: 'unknown',
      title: t('保存结果未确认'),
      detail: reason,
      ...degradedFields,
    });
  }
  const hasNew = delivered.outcome === 'saved' && report.accepted > 0;
  const counts = captureReportCounts(report);
  const mergedOptions = Boolean(
    (task.options.tags?.length ?? 0) > 0 ||
      (task.options.folders?.length ?? 0) > 0 ||
      Boolean(task.options.note?.trim()),
  );
  const duplicateOnly = report.accepted === 0 && report.duplicates > 0;
  const duplicateCount = tf('重复 {0}', report.duplicates);
  const skippedDuplicates = Math.min(
    report.duplicates,
    Math.max(0, Math.trunc(report.duplicate_skipped ?? 0)),
  );
  const appliedDuplicates = Math.max(0, report.duplicates - skippedDuplicates);
  const mergedNote = `${t('这些图片已经在库里；已合并所选标签、文件夹或备注。')} ${duplicateCount}`;
  const skippedNote = `${t('这些图片在回收站或不可合并，未应用本次所选标签、文件夹或备注；请先恢复后重试。')} ${duplicateCount}`;
  const partialMergedNote = `${tf('已在 {0} 条重复图片上应用所选标签、文件夹或备注；{1} 条未应用。', appliedDuplicates, skippedDuplicates)} ${duplicateCount}`;
  const duplicateDetailNote =
    skippedDuplicates <= 0
      ? mergedOptions
        ? mergedNote
        : `${t('这些图片已经在库里；本次未新增条目，现有信息保持不变。')} ${duplicateCount}`
      : appliedDuplicates > 0
        ? partialMergedNote
        : skippedNote;
  const detailBase = hasNew
    ? tf(
        '已写入 Fullfold。{0}',
        [
          report.failed.length > 0 || report.duplicates > 0 ? counts : '',
          task.truncationNote ?? '',
        ]
          .filter(Boolean)
          .join(' '),
      ).trim()
    : duplicateOnly
      ? `${task.truncationNote ?? duplicateDetailNote}`
      : `${task.truncationNote ?? t('桌面端没有新增内容。')}`;
  const detail = `${detailBase}${degradationNote ? ` ${degradationNote}` : ''}`;
  const noticeBase = hasNew
    ? report.failed.length > 0 || report.duplicates > 0
      ? counts
      : t('图片已写入 Fullfold。')
    : duplicateOnly
      ? skippedDuplicates > 0
        ? appliedDuplicates > 0
          ? partialMergedNote
          : t('这些图片已经在库里；本次未应用所选修改。')
        : `${mergedOptions ? mergedNote : t('这些图片已经在库里。')}`
      : task.truncationNote ?? t('桌面端没有新增内容。');
  const noticeDetail = degradationNote ? `${noticeBase} ${degradationNote}` : noticeBase;
  await hooks.announce(
    captureSuccessNotice(task.label, noticeDetail),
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
    ...(delivered.outcome === 'exists' ? { duplicate: true } : {}),
    ...degradedFields,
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

async function askVideoCookieConsent(
  tabId: number,
  pageUrl: string,
  platform: VideoPlatform,
): Promise<boolean> {
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId },
      func: showVideoCookieConsent,
      args: [videoCookieConsentCopy(pageUrl, platform)],
    });
    const agreed = injection?.result === true;
    if (agreed) await saveVideoCookieConsent();
    return agreed;
  } catch {
    return false;
  }
}

/**
 * 读取当前网站登录标记并一次性交给桌面端：
 * - `cookie_header` 兼容老桥，白名单优先、≤ 8 KiB；
 * - `cookies` 是结构化清单（≤ 128 条、序列化 ≤ 56 KiB），新桥按 domain/path 精确回放。
 */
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
    expires_at: new Date(Date.now() + VIDEO_SESSION_TTL_MS).toISOString(),
  });
  return result.ok;
}

async function runVideoTask(task: VideoSaveTask, hooks: SaveTaskHooks): Promise<SaveFinish> {
  progress(hooks, task, t('正在登记视频…'), t('只存视频信息和封面，视频下载由桌面端完成。'));
  const details = await collectVideo(task.tabId);
  if (hooks.isCancelled()) return finish(hooks, task, { outcome: 'cancelled', title: t('已取消保存'), detail: '' });

  const payload = buildVideoPayload({
    pageUrl: task.pageUrl,
    privateUrl: task.pageUrl,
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
    return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: reason });
  }
  const sessionSourceAllowed =
    VIDEO_SESSION_PLATFORMS.includes(payload.platform) &&
    (await videoSessionSourceAllowedForTab(task.tabId, payload.page_url, payload.platform));

  const probe = await probeBridge();
  if (!probe.ok) {
    const anyToken = await loadToken();
    if (!anyToken) {
      const notice = unpairedNotice();
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: notice.sub ?? '' });
    }
    const queued = await safeEnqueue(task, payload, hooks, 'video', { videoSessionAllowed: sessionSourceAllowed });
    if (!queued.ok) {
      return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: queued.reason });
    }
    const notice = offlineQueuedNotice(queued.count);
    notice.sub = tf('{0} 视频只暂存信息，打开桌面端后自动登记。', notice.sub);
    await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
    return finish(hooks, task, {
      outcome: 'queued',
      title: t('已先暂存到离线队列'),
      detail: tf('共 {0} 条待同步，桌面端恢复后会自动登记视频。', queued.count),
    });
  }

  const edition = editionOf(probe.health);
  const token = await loadToken(edition);
  if (!token) {
    const notice = unpairedNotice();
    await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
    return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: notice.sub ?? '' });
  }

  progress(hooks, task, t('正在发送到 Fullfold…'), t('视频会出现在剪藏栏，可随时下载或播放。'), 0.9);
  const result = await sendVideoCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const queued = await safeEnqueue(task, payload, hooks, 'video', { videoSessionAllowed: sessionSourceAllowed });
      if (!queued.ok) {
        return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: queued.reason });
      }
      const notice = offlineQueuedNotice(queued.count);
      notice.sub = tf('{0} 视频只暂存信息，打开桌面端后自动登记。', notice.sub);
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return finish(hooks, task, {
        outcome: 'queued',
        title: t('连接中断，已先暂存到离线队列'),
        detail: tf('共 {0} 条待同步，桌面端恢复后会自动登记视频。', queued.count),
      });
    }
    if (result.code === 'unauthorized') {
      await clearToken(edition, token);
      const notice = unpairedNotice();
      await hooks.announce(notice, tf('{0}：{1}', notice.title, notice.sub ?? ''), false, task.tabId);
      return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: notice.sub ?? '' });
    }
    const reason = describeFailure(result.message).message;
    await hooks.announce(captureFailureNotice(reason), reason, false, task.tabId);
    return finish(hooks, task, { outcome: 'failed', title: t('保存视频失败'), detail: reason });
  }

  let sessionNote = '';
  if (result.needSession && result.needSession === payload.platform) {
    const agreed =
      sessionSourceAllowed &&
      ((await loadVideoCookieConsent()) ||
        (await askVideoCookieConsent(task.tabId, payload.page_url, payload.platform)));
    if (agreed) {
      const transferred = await transferVideoSession(probe.port, token, payload.page_url, payload.platform);
      if (transferred) sessionNote = t('登录状态已一次性转交，可以下载了。');
    } else if (!sessionSourceAllowed) {
      sessionNote = t('视频来源与当前网站不一致，未转交登录状态，仅提交视频条目信息，未开始下载');
    } else {
      sessionNote = t('没有转交登录状态，部分视频可能下载失败。');
    }
  }
  // 桥只在桌面端完成登记落盘后才回 202；失败会返回可重试错误并保留离线队列。
  const submittedTitle = t('视频信息已提交到 Fullfold');
  const detailText =
    sessionNote || t('正在写入剪藏栏；完成情况以桌面端提示为准，写入后可下载或本地播放。');
  await hooks.announce(
    captureSuccessNotice(submittedTitle, detailText),
    tf('视频信息已提交 {0}', result.jobId),
    true,
    task.tabId,
  );
  return finish(hooks, task, { outcome: 'saved', title: submittedTitle, detail: detailText });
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
      title: task.kind === 'article' ? t('没能提取这篇文章') : t('保存失败'),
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
