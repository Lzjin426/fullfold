import { DIAG_EVENTS, type DiagLogger } from './log';
import {
  errorText,
  mergeVideoCandidates,
  type FrameScan,
  type MergeResult,
  type SniffedVideo,
  type VideoCandidate,
} from './video';
import type { ArticleVideoSlot } from './article';
import { collectPageVideos, type CollectPageVideosOptions, type CollectPageVideosResult } from './videoCollect';
import { loadSniffedVideos } from './videoSniff';
import {
  fetchTweetVideosCached,
  isXPage,
  isXVideoCdn,
  resolveXSpots,
  scopeXCandidatesToPage,
  xSpotsOf,
  type FetchTweetVideos,
} from './xVideo';

export interface DiscoverDeps {
  loadSniffed(tabId: number): Promise<SniffedVideo[]>;
  scanFrames(tabId: number): Promise<FrameScan[]>;
  /** 按推文 ID 取 X 视频的直链；不提供则用带缓存的默认实现 */
  fetchTweetVideos?: FetchTweetVideos;
  logger: DiagLogger;
}

export interface DiscoverResult extends MergeResult {
  frameCount: number;
}

/**
 * 合并被动嗅探与主动扫描的视频地址，并把每一步写入诊断日志。
 * 扫描失败（如受限页面）不影响嗅探结果。
 */
export async function discoverVideos(tabId: number, pageUrl: string, deps: DiscoverDeps): Promise<DiscoverResult> {
  const { logger } = deps;
  const sniffed = await deps.loadSniffed(tabId).catch(() => [] as SniffedVideo[]);

  let frames: FrameScan[] = [];
  try {
    frames = await deps.scanFrames(tabId);
  } catch (error) {
    logger.error(DIAG_EVENTS.scanFailed, { tabId, pageUrl, error: errorText(error) });
  }
  for (const frame of frames) {
    logger.info(DIAG_EVENTS.scanFrame, {
      tabId,
      frameId: frame.frameId,
      frameUrl: frame.frameUrl,
      count: frame.videos.length,
      urls: frame.videos.map((v) => v.url),
    });
  }

  const merged = await withXVideos(mergeVideoCandidates(sniffed, frames), frames, pageUrl, deps);
  const hasFiltered = merged.blobs.length > 0 || merged.hls.length > 0;
  if (hasFiltered) {
    logger.warn(DIAG_EVENTS.filtered, { tabId, blob: merged.blobs, hls: merged.hls });
  }

  const nothingFound = sniffed.length === 0 && frames.every((f) => f.videos.length === 0 && !f.xSpots?.length);
  if (nothingFound) {
    logger.warn(DIAG_EVENTS.noVideo, { tabId, pageUrl, frameCount: frames.length });
  }

  logger.info(DIAG_EVENTS.merged, {
    tabId,
    sniffed: sniffed.length,
    scanned: frames.reduce((sum, f) => sum + f.videos.length, 0),
    total: merged.candidates.length,
    saveable: merged.candidates.filter((c) => c.status === 'ok').length,
  });

  return { ...merged, frameCount: frames.length };
}

/**
 * X / Twitter 页面：播放器是 MSE 流，扫描只能看到 blob:，嗅探到的是 HLS 清单和分片。
 * 把这些换成按推文 ID 取到的直链 MP4（带各档清晰度）；取不到的计入 `xUnavailable`。
 */
async function withXVideos(
  merged: MergeResult,
  frames: FrameScan[],
  pageUrl: string,
  deps: DiscoverDeps,
): Promise<MergeResult> {
  if (!isXPage(pageUrl)) return merged;
  const spots = xSpotsOf(frames);
  const resolved = await resolveXSpots(spots, deps.fetchTweetVideos ?? fetchTweetVideosCached);
  for (const failure of resolved.failures) deps.logger.warn(DIAG_EVENTS.xVideoUnavailable, { ...failure });
  deps.logger.info(DIAG_EVENTS.xVideoResolved, {
    spots: spots.length,
    resolved: resolved.candidates.length,
    unavailable: resolved.unavailable,
  });

  const xUrls = new Set(resolved.candidates.map((c) => c.url));
  // 只被嗅探到的 video.twimg.com 地址是清单或分片，存下来也放不了
  const isStreamPiece = (c: VideoCandidate): boolean => isXVideoCdn(c.url) && !c.sources.includes('scan');
  const others = merged.candidates.filter((c) => !xUrls.has(c.url) && !isStreamPiece(c));
  const spotSrcs = new Set(spots.map((spot) => spot.src).filter(Boolean));
  return {
    candidates: [...resolved.candidates, ...others],
    blobs: merged.blobs.filter((url) => !spotSrcs.has(url)),
    hls: others.filter((c) => c.status === 'hls').map((c) => c.url),
    xUnavailable: resolved.unavailable,
    pageBlobs: (merged.pageBlobs ?? []).filter((url) => !spotSrcs.has(url)),
    xSpotBlobs: Array.from(spotSrcs),
  };
}

/** 发现标签页上的视频：被动嗅探 + 主动扫描，用扩展运行时的默认依赖 */
export function discoverTabVideos(
  tabId: number,
  pageUrl: string,
  logger: DiagLogger,
  options: CollectPageVideosOptions = {},
): Promise<DiscoverResult> {
  return discoverVideos(tabId, pageUrl, {
    loadSniffed: loadSniffedVideos,
    scanFrames: (id) => chromeScanFrames(id, options),
    logger,
  });
}

/**
 * 保存文章时要附带的视频（整页扫描）：X 页面上只算这篇推文自己的、以及与正文占位配得上的
 * （见 scopeXCandidatesToPage）
 */
export async function discoverArticleVideos(
  tabId: number,
  pageUrl: string,
  logger: DiagLogger,
  slots: ArticleVideoSlot[] = [],
): Promise<DiscoverResult> {
  return scopeXCandidatesToPage(await discoverTabVideos(tabId, pageUrl, logger), pageUrl, slots);
}

/** chrome 包装：在标签页所有 frame 内注入 collectPageVideos */
export async function chromeScanFrames(tabId: number, options: CollectPageVideosOptions = {}): Promise<FrameScan[]> {
  const injections = await chrome.scripting.executeScript({
    target: { tabId, allFrames: true },
    func: collectPageVideos,
    args: [options],
  });
  return injections
    .filter((injection) => injection.result)
    .map((injection) => {
      const result = injection.result as CollectPageVideosResult;
      return {
        frameId: injection.frameId,
        frameUrl: result.frameUrl,
        videos: result.videos,
        xSpots: result.xSpots ?? [],
      };
    });
}
