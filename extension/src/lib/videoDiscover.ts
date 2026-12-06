import { DIAG_EVENTS, type DiagLogger } from './diagLog';
import { errorText, mergeVideoCandidates, type FrameScan, type MergeResult, type SniffedVideo } from './video';
import { collectPageVideos, type CollectPageVideosResult } from './videoCollect';
import { loadSniffedVideos } from './videoSniff';

export interface DiscoverDeps {
  loadSniffed(tabId: number): Promise<SniffedVideo[]>;
  scanFrames(tabId: number): Promise<FrameScan[]>;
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

  const merged = mergeVideoCandidates(sniffed, frames);
  const hasFiltered = merged.blobs.length > 0 || merged.hls.length > 0;
  if (hasFiltered) {
    logger.warn(DIAG_EVENTS.filtered, { tabId, blob: merged.blobs, hls: merged.hls });
  }

  const nothingFound = sniffed.length === 0 && frames.every((f) => f.videos.length === 0);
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

/** chrome 包装：在标签页所有 frame 内注入 collectPageVideos */
/** 发现标签页上的视频：被动嗅探 + 主动扫描，用扩展运行时的默认依赖 */
export function discoverTabVideos(tabId: number, pageUrl: string, logger: DiagLogger): Promise<DiscoverResult> {
  return discoverVideos(tabId, pageUrl, { loadSniffed: loadSniffedVideos, scanFrames: chromeScanFrames, logger });
}

export async function chromeScanFrames(tabId: number): Promise<FrameScan[]> {
  const injections = await chrome.scripting.executeScript({
    target: { tabId, allFrames: true },
    func: collectPageVideos,
  });
  return injections
    .filter((injection) => injection.result)
    .map((injection) => {
      const result = injection.result as CollectPageVideosResult;
      return { frameId: injection.frameId, frameUrl: result.frameUrl, videos: result.videos };
    });
}
