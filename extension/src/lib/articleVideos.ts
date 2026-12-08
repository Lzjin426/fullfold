/**
 * 「保存整页」附带视频：
 * 1. 桌面端 protocol >= 3 时，提取正文前把 `<video>` 换成独占一行的 `[▶ 视频](页面URL)` 占位；
 * 2. 先把每个视频下载并暂存在 offscreen；任何一个下载失败（如签名过期）就整篇不保存；
 * 3. 视频都下到了再 POST /v1/capture 保存文章，拿到文章 ID（report.items[0]）；
 * 4. 最后把暂存的视频 POST /v1/capture/video，meta 带 attach_to / slot / name，
 *    桌面端把视频存进文章目录并替换对应占位。
 * 下不了的视频（HLS、配不上地址的 blob:、体积超限）不算失败，保留占位并计入「N 个加密/流媒体视频已跳过」。
 */

import type { ArticleVideoSlot, ExtractedArticle } from './article';
import { DIAG_EVENTS, type DiagLogger } from './log';
import type { CaptureReport } from './types';
import { classifyVideoUrl, errorText, stripHash, type MergeResult, type VideoCandidate } from './video';
import type { CommittedVideosResult, VideoPrefetchResponse, VideoSaveRequest, VideoSaveResponse } from './videoJob';

/** 桌面端支持把视频附加进文章的最低协议版本 */
export const ARTICLE_VIDEO_MIN_PROTOCOL = 3;

const DEFAULT_VIDEO_NAME = '视频.mp4';

export function articleVideosEnabled(protocol: number | null | undefined): boolean {
  return typeof protocol === 'number' && protocol >= ARTICLE_VIDEO_MIN_PROTOCOL;
}

export interface PlannedArticleVideo {
  videoUrl: string;
  /** 文章中第几个占位；null 表示没有对应占位，追加到文末 */
  slot: number | null;
  name: string;
}

export type ArticleVideoSkipReason = 'hls' | 'blob_unmatched';

export interface SkippedArticleVideo {
  slot: number | null;
  url: string;
  reason: ArticleVideoSkipReason;
}

export interface ArticleVideoPlan {
  planned: PlannedArticleVideo[];
  skipped: SkippedArticleVideo[];
}

/** 从视频地址取文件名（去掉查询串，解码百分号）；取不到时用「视频.mp4」 */
export function videoNameFromUrl(url: string): string {
  try {
    const segments = new URL(url).pathname.split('/').filter((part) => part.length > 0);
    const last = segments[segments.length - 1];
    if (!last) return DEFAULT_VIDEO_NAME;
    try {
      return decodeURIComponent(last);
    } catch {
      return last;
    }
  } catch {
    return DEFAULT_VIDEO_NAME;
  }
}

/**
 * 把正文占位与页面上发现的视频配对：
 * - 占位本身是直链：精确对应自己的位置（m3u8 跳过）；
 * - `blob:` 或取不到地址的占位，依次尝试：
 *   1. 候选记着同一个 blob: 地址（X 视频）：精确放回该位置，用候选自己的地址（最高档）；
 *      X 视频位的 blob: 占位只走这一步，配不上就 blob_unmatched（X 上嗅探到的都是清单 / 分片）；
 *   2. 页面 blob: 视频数与「只来自嗅探、未被占用」的候选数相同：占位是页面第 k 个 blob: 视频就取第 k 个候选；
 *   3. 否则：整页（appendUnplaced）按 DOM 顺序取下一个未用的嗅探候选；保存选中部分时不猜，记 blob_unmatched。
 *   取到的候选为 m3u8 则跳过，没有候选则 blob_unmatched；
 * - 剩下没被占用的候选（含扫描到的正文外直链）：可保存的以空 slot 追加到文末，m3u8 跳过；
 *   `appendUnplaced: false`（保存选中部分）时这些候选一律不带，也不计入跳过。
 */
export function planArticleVideos(
  slots: ArticleVideoSlot[],
  merged: MergeResult,
  options: { appendUnplaced?: boolean } = {},
): ArticleVideoPlan {
  const appendUnplaced = options.appendUnplaced ?? true;
  const planned: PlannedArticleVideo[] = [];
  const skipped: SkippedArticleVideo[] = [];
  const used = new Set<string>();
  const pendingSlots: number[] = [];

  slots.forEach((slot, index) => {
    const url = stripHash(slot.src);
    const kind = classifyVideoUrl(url);
    if (kind === 'ok') {
      used.add(url);
      planned.push({ videoUrl: url, slot: index, name: videoNameFromUrl(url) });
      return;
    }
    if (kind === 'hls') {
      used.add(url);
      skipped.push({ slot: index, url, reason: 'hls' });
      return;
    }
    pendingSlots.push(index);
  });

  const unused = merged.candidates.filter((candidate) => !used.has(candidate.url));
  // 扫描到的剩余直链都不在正文里（侧栏、广告、iframe 播放器），只能追加到文末，不能顶替 blob 占位
  const sniffOnly = unused.filter((candidate) => {
    const isSniffed = candidate.sources.includes('sniff');
    const isScanned = candidate.sources.includes('scan');
    return isSniffed && !isScanned;
  });
  const pageBlobs = merged.pageBlobs ?? [];
  const xSpotBlobs = new Set(merged.xSpotBlobs ?? []);
  // 页面上每个 blob: 视频恰好对应一个嗅探地址时，才能按位置一一对上
  const canPairByPosition = pageBlobs.length > 0 && pageBlobs.length === sniffOnly.length;

  const place = (candidate: VideoCandidate, slot: number | null): void => {
    if (candidate.status === 'hls') {
      skipped.push({ slot, url: candidate.url, reason: 'hls' });
      return;
    }
    planned.push({ videoUrl: candidate.url, slot, name: videoNameFromUrl(candidate.url) });
  };

  const matched = new Set<string>();
  const isFree = (candidate: VideoCandidate | undefined): candidate is VideoCandidate =>
    candidate !== undefined && !matched.has(candidate.url);
  const pickFor = (src: string): VideoCandidate | undefined => {
    const sameBlob = src ? unused.find((candidate) => candidate.blobSrcs?.includes(src)) : undefined;
    if (isFree(sameBlob)) return sameBlob;
    if (xSpotBlobs.has(src)) return undefined;
    const position = pageBlobs.indexOf(src);
    if (canPairByPosition && position >= 0) {
      const byPosition = sniffOnly[position];
      return isFree(byPosition) ? byPosition : undefined;
    }
    if (!appendUnplaced) return undefined;
    return sniffOnly.find(isFree);
  };

  for (const index of pendingSlots) {
    const src = slots[index].src;
    const candidate = pickFor(stripHash(src));
    if (!candidate) {
      skipped.push({ slot: index, url: src, reason: 'blob_unmatched' });
      continue;
    }
    matched.add(candidate.url);
    place(candidate, index);
  }

  if (appendUnplaced) {
    for (const candidate of unused.filter((item) => !matched.has(item.url))) place(candidate, null);
  }

  return { planned, skipped };
}

export interface ArticleVideoOutcome {
  /** 文章去重命中（桌面端已有同一篇），视频一个也没写入 */
  articleExists: boolean;
  /** 已下载并交给后台写入文章的视频数 */
  dispatched: number;
  /** 跳过或没能写入的视频数（正文里保留占位） */
  unsaved: number;
  /** 等到上传结束后的结果；调用方不等（后台保存）时没有这一项 */
  settled?: CommittedVideosResult;
}

/** 文章连同交出去的视频是否都已落盘；还在写入或写入失败时不应显示「已保存」 */
export function articleFullySaved(videos: ArticleVideoOutcome | null): boolean {
  if (!videos || videos.dispatched === 0) return true;
  const settled = videos.settled;
  if (!settled) return false;
  return settled.failed === 0 && settled.unfinished === 0;
}

export interface ArticleVideoDeps {
  /** 发现页面上的视频（嗅探 + 扫描）；slots 是正文里的视频占位（X 页面据此保留配得上的推文视频） */
  discover(pageUrl: string, slots: ArticleVideoSlot[]): Promise<MergeResult>;
  /** 下载并暂存视频，全部有结果后返回；任何一个下载失败则整体失败 */
  prefetchVideos(requests: VideoSaveRequest[]): Promise<VideoPrefetchResponse>;
  /** 文章已保存：把暂存的视频上传并附加进文章 */
  commitVideos(jobIds: string[], articleId: string): Promise<VideoSaveResponse>;
  /** 文章没存成：丢弃暂存的视频 */
  discardVideos(jobIds: string[]): Promise<void>;
  /**
   * 正文里没有占位的页面视频是否追加到文末，默认 true（整页）。
   * 保存选中部分时传 false：只带选区内的视频。
   */
  appendUnplacedVideos?: boolean;
  /** 开始下载视频时回调（用于进度提示） */
  onVideoDownloadStart?(count: number): void;
  /** 等已提交的视频全部上传结束（弹窗用来显示最终状态）；不提供则提交后立即返回 */
  awaitVideosWritten?(jobIds: string[]): Promise<CommittedVideosResult>;
  logger: DiagLogger;
}

const EMPTY_MERGE: MergeResult = { candidates: [], blobs: [], hls: [] };

export interface PrefetchArticleVideosInput {
  slots: ArticleVideoSlot[];
  pageUrl: string;
  pageTitle: string;
}

export type PrefetchedArticleVideos =
  | { ok: true; jobIds: string[]; /** 跳过的视频数（HLS、配不上地址、体积超限） */ unsaved: number }
  | { ok: false; message: string };

/** 存文章之前先把页面视频下载并暂存；任何一个下载失败就返回失败，文章不应再保存 */
export async function prefetchArticleVideos(
  input: PrefetchArticleVideosInput,
  deps: ArticleVideoDeps,
): Promise<PrefetchedArticleVideos> {
  const appendUnplaced = deps.appendUnplacedVideos ?? true;
  const nothingToPlace = !appendUnplaced && input.slots.length === 0;
  if (nothingToPlace) return { ok: true, jobIds: [], unsaved: 0 };

  let merged = EMPTY_MERGE;
  try {
    merged = await deps.discover(input.pageUrl, input.slots);
  } catch (error) {
    deps.logger.warn(DIAG_EVENTS.articleVideoFailed, { stage: 'discover', message: errorText(error) });
  }

  const plan = planArticleVideos(input.slots, merged, { appendUnplaced });
  for (const skip of plan.skipped) {
    deps.logger.warn(DIAG_EVENTS.articleVideoSkipped, { slot: skip.slot, url: skip.url, reason: skip.reason });
  }
  if (plan.planned.length === 0) return { ok: true, jobIds: [], unsaved: plan.skipped.length };

  const requests: VideoSaveRequest[] = plan.planned.map((video) => ({
    videoUrl: video.videoUrl,
    pageUrl: input.pageUrl,
    pageTitle: input.pageTitle,
    slot: video.slot,
    name: video.name,
  }));

  deps.onVideoDownloadStart?.(requests.length);
  let response: VideoPrefetchResponse;
  try {
    response = await deps.prefetchVideos(requests);
  } catch (error) {
    response = { ok: false, message: errorText(error) };
  }
  if (!response.ok) {
    deps.logger.error(DIAG_EVENTS.articleVideoFailed, {
      stage: response.downloadFailed ? 'download' : 'dispatch',
      count: requests.length,
      message: response.message,
    });
    const hint = response.downloadFailed ? '（视频地址可能已过期，请刷新页面后重试）' : '';
    return { ok: false, message: `文章未保存：${response.message}${hint}` };
  }

  const total = plan.planned.length + plan.skipped.length;
  return { ok: true, jobIds: response.jobIds, unsaved: total - response.jobIds.length };
}

/** 文章保存成功后提交暂存的视频；返回值只用于提示文案，任何失败都不抛出 */
export async function commitArticleVideos(
  report: CaptureReport,
  prefetched: { jobIds: string[]; unsaved: number },
  deps: ArticleVideoDeps,
): Promise<ArticleVideoOutcome> {
  const articleId = report.items[0];
  if (!articleId) {
    await discardQuietly(prefetched.jobIds, deps);
    return { articleExists: report.duplicates > 0, dispatched: 0, unsaved: 0 };
  }
  const total = prefetched.jobIds.length + prefetched.unsaved;
  const outcome = (dispatched: number): ArticleVideoOutcome => ({
    articleExists: false,
    dispatched,
    unsaved: total - dispatched,
  });
  if (prefetched.jobIds.length === 0) return outcome(0);

  let response: VideoSaveResponse;
  try {
    response = await deps.commitVideos(prefetched.jobIds, articleId);
  } catch (error) {
    response = { ok: false, message: errorText(error) };
  }
  if (!response.ok) {
    deps.logger.error(DIAG_EVENTS.articleVideoFailed, {
      stage: 'commit',
      articleId,
      count: prefetched.jobIds.length,
      message: response.message,
    });
    await discardQuietly(prefetched.jobIds, deps);
    return outcome(0);
  }

  const dispatched = response.jobIds.length;
  deps.logger.info(DIAG_EVENTS.articleVideoDispatched, { articleId, count: dispatched });
  const canAwait = deps.awaitVideosWritten !== undefined && dispatched > 0;
  if (!canAwait) return outcome(dispatched);

  try {
    const settled = await deps.awaitVideosWritten!(response.jobIds);
    return { ...outcome(dispatched), settled };
  } catch (error) {
    deps.logger.warn(DIAG_EVENTS.articleVideoFailed, { stage: 'await_written', articleId, message: errorText(error) });
    return outcome(dispatched);
  }
}

async function discardQuietly(jobIds: string[], deps: ArticleVideoDeps): Promise<void> {
  if (jobIds.length === 0) return;
  await deps.discardVideos(jobIds).catch(() => {});
}

/** 各类保存结果开头共用的数量项：「新增 N」始终列出，「重复 N」非 0 才列 */
function acceptedCounts(report: CaptureReport): string[] {
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  return parts;
}

/** 保存结果的通用数量项（图片、选区、文章通用）：「新增 N」，非 0 时再加「重复 N」「失败 N」 */
export function captureReportCounts(report: CaptureReport, joiner = '，'): string {
  const parts = acceptedCounts(report);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  return parts.join(joiner);
}

/** 保存结果文案（图片、选区、文章通用）：「label：新增 N，重复 N，失败 N」 */
export function captureReportMessage(label: string, report: CaptureReport, joiner = '，'): string {
  return `${label}：${captureReportCounts(report, joiner)}`;
}

/** 发送文章后带回的结果：桌面端报告与发出的图片数（文章载荷 images 的长度） */
export interface SentArticle {
  report: CaptureReport;
  imagesSent: number;
}

/** 生成文章保存提示所需的全部信息 */
export interface ArticleSaveSummary extends SentArticle {
  videos: ArticleVideoOutcome | null;
  /** 没探测到桌面端协议版本，因此没有附带视频 */
  probeFailed: boolean;
}

/** 视频的数量项：「视频 N」「视频写入中 N」「视频失败 N」「N 个加密/流媒体视频已跳过」，为 0 的不列 */
function articleVideoCounts(outcome: ArticleVideoOutcome): string[] {
  const settled = outcome.settled;
  // 不等上传结果（后台保存）时，交出去的视频都还在写入
  const written = settled?.written ?? 0;
  const writing = settled ? settled.unfinished : outcome.dispatched;
  const failed = settled?.failed ?? 0;
  const parts: string[] = [];
  if (written > 0) parts.push(`视频 ${written}`);
  if (writing > 0) parts.push(`视频写入中 ${writing}`);
  if (failed > 0) parts.push(`视频失败 ${failed}`);
  if (outcome.unsaved > 0) parts.push(`（${outcome.unsaved} 个加密/流媒体视频已跳过）`);
  return parts;
}

/**
 * 文章的数量项：「新增 N」「重复 N」「图片 N」「图片失败 N」再接视频各项，为 0 的不列（「新增 N」始终列出）。
 * 文章场景里 report.failed 就是没存下来的图片；存下的图片数 = 发出的图片数 − 失败数。
 */
function articleCounts(summary: ArticleSaveSummary): string[] {
  const { report, videos } = summary;
  const imagesFailed = report.failed.length;
  // 去重命中时桌面端没有新建文章，发出的图片一张也没存
  const articleCreated = report.accepted > 0;
  const imagesSaved = articleCreated ? Math.max(0, summary.imagesSent - imagesFailed) : 0;
  const parts = acceptedCounts(report);
  if (imagesSaved > 0) parts.push(`图片 ${imagesSaved}`);
  if (imagesFailed > 0) parts.push(`图片失败 ${imagesFailed}`);
  if (videos) parts.push(...articleVideoCounts(videos));
  return parts;
}

/** 文章保存结果文案：「label：新增 1，图片 3，视频 2」；去重命中时只返回 label，避免「已保存文章：文章已存在」 */
export function articleResultMessage(label: string, summary: ArticleSaveSummary, joiner = '，'): string {
  if (summary.videos?.articleExists) return label;
  return `${label}：${articleResultDetail(summary, joiner)}`;
}

/** `articleResultMessage` 去掉「label：」前缀的部分，供标题与说明分开显示的提示卡使用 */
export function articleResultDetail(summary: ArticleSaveSummary, joiner = '，'): string {
  if (summary.videos?.articleExists) return '文章已存在';
  const counts = articleCounts(summary).join(joiner);
  const probeNote = summary.probeFailed ? '，未附带视频（没探测到桌面端版本，可重试）' : '';
  return `${counts}${probeNote}`;
}

/** 整页（LivePageExtractOutput）与选区（LiveSelectionExtractOutput）提取结果的共同形状 */
export interface ArticleFlowPage {
  url: string;
  title: string;
  extraction: { ok: true; article: ExtractedArticle } | { ok: false; error: string; noSelection?: boolean };
}

export interface ArticleFlowDeps extends ArticleVideoDeps {
  /** 探测桌面端协议版本；未运行返回 null */
  probeProtocol(): Promise<number | null>;
  /** 提取整页或选区；选区已失效时失败分支带 `noSelection: true` */
  extract(videoPlaceholders: boolean): Promise<ArticleFlowPage>;
  /** 发送文章；已送达返回报告与发出的图片数，进离线队列或失败返回 null（提示由实现自行给出） */
  sendArticle(article: ExtractedArticle, page: { url: string; title: string }): Promise<SentArticle | null>;
}

export type ArticleFlowResult =
  /** noSelection：要存选区但页面上已没有选中内容（调用方可退回整页） */
  | { kind: 'extract_failed'; error: string; noSelection: boolean }
  /** 视频没能下载完，文章也没有保存 */
  | { kind: 'video_failed'; message: string }
  | { kind: 'not_saved' }
  | ({ kind: 'saved' } & ArticleSaveSummary);

const PROBE_ATTEMPTS = 2;

/** 探测偶尔会超时（桌面端正忙），失败时再试一次，免得整篇悄悄不带视频 */
async function probeProtocolWithRetry(deps: ArticleFlowDeps): Promise<number | null> {
  for (let attempt = 0; attempt < PROBE_ATTEMPTS; attempt += 1) {
    const protocol = await deps.probeProtocol().catch(() => null);
    if (protocol !== null) return protocol;
  }
  return null;
}

/**
 * 「保存整页 / 保存选中部分」完整流程：探测协议 → 提取（按协议决定是否插占位）→ 下载并暂存视频 → 存文章 → 提交视频。
 * 桌面端不支持（protocol < 3 或未运行）时既不插占位也不发视频，videos 为 null。
 * 有视频下载失败时文章不保存（返回 video_failed），避免留下带死占位的半成品。
 */
export async function captureArticleWithVideos(deps: ArticleFlowDeps): Promise<ArticleFlowResult> {
  const protocol = await probeProtocolWithRetry(deps);
  const enabled = articleVideosEnabled(protocol);
  if (!enabled) {
    deps.logger.warn(DIAG_EVENTS.articleVideoSkipped, {
      reason: protocol === null ? 'probe_failed' : 'protocol_too_low',
      protocol,
    });
  }

  const page = await deps.extract(enabled);
  if (!page.extraction.ok) {
    return { kind: 'extract_failed', error: page.extraction.error, noSelection: page.extraction.noSelection === true };
  }
  const article = page.extraction.article;

  if (!enabled) {
    const sent = await deps.sendArticle(article, page);
    if (!sent) return { kind: 'not_saved' };
    const articleExists = sent.report.accepted === 0 && sent.report.duplicates > 0;
    return {
      kind: 'saved',
      ...sent,
      videos: articleExists ? { articleExists: true, dispatched: 0, unsaved: 0 } : null,
      probeFailed: protocol === null,
    };
  }

  const prefetched = await prefetchArticleVideos(
    {
      // X / Twitter 专用提取器不插占位：此时页面上发现的视频都追加到文末
      slots: article.videoSlots ?? [],
      pageUrl: page.url,
      pageTitle: page.title || article.title,
    },
    deps,
  );
  if (!prefetched.ok) return { kind: 'video_failed', message: prefetched.message };

  let sent: SentArticle | null;
  try {
    sent = await deps.sendArticle(article, page);
  } catch (error) {
    await discardQuietly(prefetched.jobIds, deps);
    throw error;
  }
  if (!sent) {
    await discardQuietly(prefetched.jobIds, deps);
    return { kind: 'not_saved' };
  }

  const videos = await commitArticleVideos(sent.report, prefetched, deps);
  return { kind: 'saved', ...sent, videos, probeFailed: false };
}
