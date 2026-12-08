import { describe, expect, it, vi } from 'vitest';
import {
  articleResultDetail,
  articleResultMessage,
  captureArticleWithVideos,
  type ArticleFlowDeps,
} from '../src/lib/articleVideos';
import { silentDiag } from '../src/lib/log';
import type { CaptureReport } from '../src/lib/types';
import type { VideoSaveRequest } from '../src/lib/videoJob';

const report: CaptureReport = { accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] };

function deps(overrides: Partial<ArticleFlowDeps> = {}): ArticleFlowDeps {
  return {
    probeProtocol: async () => 3,
    extract: async () => ({
      url: 'https://x.com/a/status/1',
      title: '推文',
      extraction: {
        ok: true,
        article: {
          title: '推文',
          author: null,
          published_at: null,
          excerpt: null,
          site: 'x.com',
          cover: null,
          markdown: '正文',
          html: '',
          text: '正文',
          inlineImages: [],
          wordCount: 2,
          videoSlots: [{ src: 'blob:video-1' }],
        },
      },
    }),
    discover: async () => ({
      candidates: [
        {
          url: 'https://video.twimg.com/720.mp4',
          poster: '',
          duration: 42,
          width: 1280,
          height: 720,
          sources: ['sniff'],
          status: 'ok',
        },
      ],
      blobs: [],
      hls: [],
    }),
    prefetchVideos: async () => ({ ok: true, jobIds: ['job_1'], skipped: 0 }),
    commitVideos: async () => ({ ok: true, jobIds: ['job_1'] }),
    discardVideos: async () => {},
    sendArticle: async () => ({ report, imagesSent: 2 }),
    waitForVideosWritten: undefined,
    awaitVideosWritten: async () => ({ written: 1, failed: 0, unfinished: 0 }),
    logger: silentDiag,
    ...overrides,
  } as ArticleFlowDeps;
}

describe('文章内嵌视频', () => {
  it('完成态计数：新增 1，图片 3，视频 1；无视频不出现视频字样', () => {
    const summary = {
      report: { ...report, accepted: 1 },
      imagesSent: 3,
      probeFailed: false,
      videos: { articleExists: false, dispatched: 1, unsaved: 0, settled: { written: 1, failed: 0, unfinished: 0 } },
    };
    expect(articleResultDetail(summary)).toBe('新增 1，图片 3，视频 1');
    expect(articleResultDetail({ ...summary, videos: null })).toBe('新增 1，图片 3');
    expect(articleResultMessage('已保存文章', summary)).toBe('已保存文章：新增 1，图片 3，视频 1');
    expect(
      articleResultDetail({
        ...summary,
        report: { ...report, accepted: 0, duplicates: 1 },
        videos: { articleExists: true, dispatched: 0, unsaved: 0 },
      }),
    ).toBe('文章已存在');
  });

  it('文章预下载采用调用方选定的 720p 地址，而不是最高画质', async () => {
    let requests: VideoSaveRequest[] = [];
    const result = await captureArticleWithVideos(
      deps({
        prefetchVideos: async (reqs) => {
          requests = reqs;
          return { ok: true, jobIds: ['job_1'], skipped: 0 };
        },
      }),
    );
    expect(result.kind).toBe('saved');
    expect(requests).toHaveLength(1);
    expect(requests[0]?.videoUrl).toBe('https://video.twimg.com/720.mp4');
  });

  it('门控关闭（返回低协议）时不插占位、不探测、不预下载', async () => {
    const extract = vi.fn(async () => ({
      url: 'https://example.com/post',
      title: '文章',
      extraction: {
        ok: true as const,
        article: {
          title: '文章',
          author: null,
          published_at: null,
          excerpt: null,
          site: 'example.com',
          cover: null,
          markdown: '正文',
          html: '',
          text: '正文',
          inlineImages: [],
          wordCount: 2,
        },
      },
    }));
    const discover = vi.fn();
    const prefetch = vi.fn();
    const result = await captureArticleWithVideos(
      deps({ probeProtocol: async () => 2, extract, discover, prefetchVideos: prefetch }),
    );
    expect(result.kind).toBe('saved');
    expect(extract).toHaveBeenCalledWith(false);
    expect(discover).not.toHaveBeenCalled();
    expect(prefetch).not.toHaveBeenCalled();
  });
});


describe('文章完成态：审查回归文案', () => {
  const report = { accepted: 1, duplicates: 0, failed: [], items: ['a1'] };
  const base = {
    report,
    imagesSent: 0,
    probeFailed: false,
    videos: null,
  };

  it('去重命中时标题不拼成「已保存文章：文章已存在」', () => {
    const summary = {
      ...base,
      report: { ...report, accepted: 0, duplicates: 1, items: [] },
      videos: { articleExists: true, dispatched: 0, unsaved: 0 },
    };
    expect(articleResultMessage('已保存文章', summary)).toBe('已保存文章');
    expect(articleResultDetail(summary)).toBe('文章已存在');
  });

  it('跳过的加密/流媒体视频使用专门文案', () => {
    const detail = articleResultDetail({
      ...base,
      videos: { articleExists: false, dispatched: 0, unsaved: 2 },
    });
    expect(detail).toContain('（2 个加密/流媒体视频已跳过）');
    expect(detail).not.toContain('视频未保存');
  });
});
