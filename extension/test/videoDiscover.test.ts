import { describe, expect, it, vi } from 'vitest';
import { DIAG_EVENTS, type DiagLogger } from '../src/lib/log';
import { discoverVideos } from '../src/lib/videoDiscover';
import type { FrameScan, ScannedVideo, SniffedVideo } from '../src/lib/video';
import type { FetchTweetVideos } from '../src/lib/xVideo';

function recorder(): DiagLogger & { events: Array<{ level: string; event: string }> } {
  const events: Array<{ level: string; event: string }> = [];
  return {
    events,
    info: (event) => events.push({ level: 'info', event }),
    warn: (event) => events.push({ level: 'warn', event }),
    error: (event) => events.push({ level: 'error', event }),
  };
}

function sniffed(url: string): SniffedVideo {
  return { url, type: 'media', at: 0 };
}

function scanned(url: string, extra: Partial<ScannedVideo> = {}): ScannedVideo {
  return { url, poster: '', duration: 0, width: 0, height: 0, ...extra };
}

function frame(videos: ScannedVideo[], xSpots?: FrameScan['xSpots']): FrameScan {
  return { frameId: 0, frameUrl: 'https://example.com/post', videos, ...(xSpots ? { xSpots } : {}) };
}

describe('视频发现（videoDiscover）', () => {
  it('合并嗅探与扫描：扫描优先、blob 过滤、HLS 标记不可存', async () => {
    const logger = recorder();
    const result = await discoverVideos(1, 'https://example.com/post', {
      loadSniffed: async () => [
        sniffed('https://cdn.example.com/sniffed.mp4'),
        sniffed('https://cdn.example.com/dupe.mp4'),
      ],
      scanFrames: async () => [
        frame([
          scanned('https://cdn.example.com/dupe.mp4', { poster: 'https://cdn.example.com/p.jpg' }),
          scanned('blob:https://example.com/stream-1'),
          scanned('https://cdn.example.com/live.m3u8'),
        ]),
      ],
      logger,
    });

    expect(result.frameCount).toBe(1);
    expect(result.candidates.map((candidate) => candidate.url)).toEqual([
      'https://cdn.example.com/dupe.mp4',
      'https://cdn.example.com/live.m3u8',
      'https://cdn.example.com/sniffed.mp4',
    ]);
    // 扫描与嗅探命中同一个地址时合并来源，保留扫描带来的封面。
    expect(result.candidates[0]).toMatchObject({
      sources: ['scan', 'sniff'],
      poster: 'https://cdn.example.com/p.jpg',
      status: 'ok',
    });
    expect(result.candidates[1]?.status).toBe('hls');
    expect(result.blobs).toEqual(['blob:https://example.com/stream-1']);
    expect(result.pageBlobs).toEqual(['blob:https://example.com/stream-1']);
    expect(result.hls).toEqual(['https://cdn.example.com/live.m3u8']);
    expect(logger.events.map((entry) => entry.event)).toEqual(
      expect.arrayContaining([DIAG_EVENTS.scanFrame, DIAG_EVENTS.filtered, DIAG_EVENTS.merged]),
    );
    expect(logger.events.some((entry) => entry.event === DIAG_EVENTS.noVideo)).toBe(false);
  });

  it('扫描失败只记日志，不丢嗅探结果', async () => {
    const logger = recorder();
    const result = await discoverVideos(1, 'https://example.com/post', {
      loadSniffed: async () => [sniffed('https://cdn.example.com/sniffed.mp4')],
      scanFrames: async () => {
        throw new Error('cannot inject');
      },
      logger,
    });
    expect(result.frameCount).toBe(0);
    expect(result.candidates.map((candidate) => candidate.url)).toEqual([
      'https://cdn.example.com/sniffed.mp4',
    ]);
    expect(logger.events).toContainEqual({ level: 'error', event: DIAG_EVENTS.scanFailed });
  });

  it('嗅探失败也只当没有嗅探结果，扫描照常', async () => {
    const result = await discoverVideos(1, 'https://example.com/post', {
      loadSniffed: async () => {
        throw new Error('storage broken');
      },
      scanFrames: async () => [frame([scanned('https://cdn.example.com/a.mp4')])],
      logger: recorder(),
    });
    expect(result.candidates.map((candidate) => candidate.url)).toEqual([
      'https://cdn.example.com/a.mp4',
    ]);
  });

  it('页面上完全没有视频时告警 no-video', async () => {
    const logger = recorder();
    const result = await discoverVideos(1, 'https://example.com/post', {
      loadSniffed: async () => [],
      scanFrames: async () => [frame([])],
      logger,
    });
    expect(result.candidates).toEqual([]);
    expect(logger.events).toContainEqual({ level: 'warn', event: DIAG_EVENTS.noVideo });
  });

  it('X 页面：用推文直链替换 blob/HLS，分片与清单不进候选', async () => {
    const logger = recorder();
    const spot = {
      tweetId: '123',
      poster: 'https://pbs.twimg.com/amplify_video_thumb/999/img/thumb.jpg',
      src: 'blob:https://x.com/spot-1',
    };
    const fetchTweetVideos: FetchTweetVideos = async (tweetId) => ({
      ok: true,
      tweetId,
      author: 'alice',
      text: '一条推文 https://t.co/abc',
      videos: [
        {
          mediaId: '999',
          poster: spot.poster,
          duration: 5,
          variants: [
            {
              url: 'https://video.twimg.com/ext_tw_video/999/pu/vid/1280x720/direct.mp4',
              width: 1280,
              height: 720,
              bitrate: 2_000_000,
            },
          ],
        },
      ],
    });

    const result = await discoverVideos(1, 'https://x.com/alice/status/123', {
      loadSniffed: async () => [
        sniffed('https://video.twimg.com/ext_tw_video/999/pr/1280x720/stream.mp4'),
        sniffed('https://video.twimg.com/ext_tw_video/999/pr/1280x720/playlist.m3u8'),
      ],
      scanFrames: async () => [
        frame([scanned('blob:https://x.com/spot-1')], [spot]),
      ],
      fetchTweetVideos,
      logger,
    });

    expect(result.candidates).toHaveLength(1);
    expect(result.candidates[0]).toMatchObject({
      url: 'https://video.twimg.com/ext_tw_video/999/pu/vid/1280x720/direct.mp4',
      tweetId: '123',
      sourceUrl: 'https://x.com/alice/status/123',
      title: '@alice：一条推文',
      sources: ['scan'],
      blobSrcs: ['blob:https://x.com/spot-1'],
      status: 'ok',
    });
    expect(result.xSpotBlobs).toEqual(['blob:https://x.com/spot-1']);
    expect(result.pageBlobs).toEqual([]);
    expect(result.blobs).toEqual([]);
    expect(result.hls).toEqual([]);
    expect(result.xUnavailable).toBe(0);
    expect(logger.events).toContainEqual({ level: 'info', event: DIAG_EVENTS.xVideoResolved });
  });

  it('X 页面取不到直链时计入 xUnavailable 并告警', async () => {
    const logger = recorder();
    const result = await discoverVideos(1, 'https://x.com/alice/status/123', {
      loadSniffed: async () => [],
      scanFrames: async () => [
        frame([], [{ tweetId: '123', poster: '', src: 'blob:https://x.com/spot-1' }]),
      ],
      fetchTweetVideos: async (tweetId) => ({
        ok: false,
        tweetId,
        reason: 'unavailable',
        message: '需要登录',
      }),
      logger,
    });
    expect(result.candidates).toEqual([]);
    expect(result.xUnavailable).toBe(1);
    expect(logger.events).toContainEqual({ level: 'warn', event: DIAG_EVENTS.xVideoUnavailable });
  });

  it('非 X 页面不做推文解析', async () => {
    const fetchTweetVideos = vi.fn();
    const result = await discoverVideos(1, 'https://example.com/post', {
      loadSniffed: async () => [],
      scanFrames: async () => [
        frame([], [{ tweetId: '123', poster: '', src: 'blob:https://x.com/spot-1' }]),
      ],
      fetchTweetVideos,
      logger: recorder(),
    });
    expect(fetchTweetVideos).not.toHaveBeenCalled();
    expect(result.xUnavailable).toBeUndefined();
    expect(result.candidates).toEqual([]);
  });
});
