import { describe, expect, it, vi } from 'vitest';
import {
  articleResultDetail,
  articleResultMessage,
  captureArticleWithVideos,
  type ArticleFlowDeps,
  type ArticleSaveSummary,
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

describe('文章保存结果文案：统一为「名称 数量」', () => {
  function reportOf(items: string[], duplicates = 0): CaptureReport {
    return { accepted: items.length, duplicates, failed: [], items };
  }

  function summary(overrides: Partial<ArticleSaveSummary> = {}): ArticleSaveSummary {
    return { report: reportOf(['cap_new']), imagesSent: 0, videos: null, probeFailed: false, ...overrides };
  }

  function failedImages(count: number): CaptureReport['failed'] {
    return Array.from({ length: count }, (_, i) => ({ url: `https://example.com/${i}.jpg`, reason: 'http_404' }));
  }

  it('各项为 0 时只显示「新增 N」', () => {
    expect(articleResultMessage('已保存文章', summary())).toBe('已保存文章：新增 1');
    const noVideos = summary({ videos: { articleExists: false, dispatched: 0, unsaved: 0 } });
    expect(articleResultDetail(noVideos)).toBe('新增 1');
  });

  it('纯文章（没有图片、没有视频）只有「新增 N」', () => {
    const plain = summary({ report: reportOf(['cap_a', 'cap_b']) });
    expect(articleResultMessage('已保存文章', plain)).toBe('已保存文章：新增 2');
  });

  it('图片数 = 发出的图片数 − 失败数，失败的单列「图片失败 N」', () => {
    expect(articleResultDetail(summary({ imagesSent: 3 }))).toBe('新增 1，图片 3');
    const partial = summary({ imagesSent: 3, report: { ...reportOf(['cap_new']), failed: failedImages(1) } });
    expect(articleResultDetail(partial)).toBe('新增 1，图片 2，图片失败 1');
    const allFailed = summary({ imagesSent: 2, report: { ...reportOf(['cap_new']), failed: failedImages(2) } });
    expect(articleResultDetail(allFailed)).toBe('新增 1，图片失败 2');
  });

  it('失败数多于发出数时图片数不为负', () => {
    const odd = summary({ imagesSent: 1, report: { ...reportOf(['cap_new']), failed: failedImages(2) } });
    expect(articleResultDetail(odd)).toBe('新增 1，图片失败 2');
  });

  it('文章没有新建（去重且未带视频）时不计图片', () => {
    expect(articleResultDetail(summary({ report: reportOf([], 1), imagesSent: 3 }))).toBe('新增 0，重复 1');
  });

  it('文章已存在时只说「文章已存在」，不列任何数量', () => {
    const duplicate = summary({
      report: reportOf([], 1),
      imagesSent: 3,
      videos: { articleExists: true, dispatched: 0, unsaved: 0 },
    });
    expect(articleResultMessage('已保存文章', duplicate)).toBe('已保存文章');
    expect(articleResultDetail(duplicate, ' · ')).toBe('文章已存在');
  });

  it('有 settled：写入、写入中、失败、跳过依次列出', () => {
    const videos = {
      articleExists: false,
      dispatched: 4,
      unsaved: 1,
      settled: { written: 2, failed: 1, unfinished: 1 },
    };
    const partial = summary({ imagesSent: 3, report: { ...reportOf(['cap_new']), failed: failedImages(1) }, videos });
    expect(articleResultMessage('已保存文章', partial)).toBe(
      '已保存文章：新增 1，图片 2，图片失败 1，视频 2，视频写入中 1，视频失败 1，（1 个加密/流媒体视频已跳过）',
    );
  });

  it('有 settled 时「视频写入中」取 unfinished，不看 dispatched', () => {
    const videos = { articleExists: false, dispatched: 2, unsaved: 0, settled: { written: 2, failed: 0, unfinished: 0 } };
    expect(articleResultDetail(summary({ imagesSent: 3, videos }))).toBe('新增 1，图片 3，视频 2');
  });

  it('没有 settled（后台不等结果）时交出去的视频都算「视频写入中」', () => {
    const videos = { articleExists: false, dispatched: 2, unsaved: 1 };
    expect(articleResultDetail(summary({ imagesSent: 1, videos }))).toBe(
      '新增 1，图片 1，视频写入中 2，（1 个加密/流媒体视频已跳过）',
    );
  });

  it('joiner 用「 · 」时各项都用它连接', () => {
    const videos = { articleExists: false, dispatched: 1, unsaved: 1, settled: { written: 1, failed: 0, unfinished: 0 } };
    const partial = summary({ imagesSent: 2, report: { ...reportOf(['cap_new']), failed: failedImages(1) }, videos });
    expect(articleResultDetail(partial, ' · ')).toBe(
      '新增 1 · 图片 1 · 图片失败 1 · 视频 1 · （1 个加密/流媒体视频已跳过）',
    );
  });

  it('不再出现「N 个视频已写入 / 正在写入 / 写入失败 / 仍在写入 / 未保存」的写法', () => {
    const videos = { articleExists: false, dispatched: 3, unsaved: 2, settled: { written: 1, failed: 1, unfinished: 1 } };
    const detail = articleResultDetail(summary({ imagesSent: 2, videos }));
    expect(detail).not.toMatch(/\d+ 个视频(已写入|正在写入|写入失败|仍在写入|未保存)/);
  });

  it('没探测到桌面端版本：说明接在数量项之后（两种 joiner 都用「，」接）', () => {
    const probe = summary({ imagesSent: 2, probeFailed: true });
    expect(articleResultDetail(probe)).toBe('新增 1，图片 2，未附带视频（没探测到桌面端版本，可重试）');
    expect(articleResultDetail(probe, ' · ')).toBe('新增 1 · 图片 2，未附带视频（没探测到桌面端版本，可重试）');
  });

  it('流程把 sendArticle 带回的图片数传到结果里', async () => {
    const withImages = deps({
      sendArticle: vi.fn(async () => ({ report: { ...report, failed: failedImages(1) }, imagesSent: 4 })),
      awaitVideosWritten: vi.fn(async () => ({ written: 1, failed: 0, unfinished: 0 })),
    });
    const result = await captureArticleWithVideos(withImages);
    if (result.kind !== 'saved') throw new Error('应为 saved');
    expect(result.imagesSent).toBe(4);
    expect(articleResultMessage('已保存文章', result)).toBe('已保存文章：新增 1，图片 3，图片失败 1，视频 1');
  });

  it('选区剪藏：只带选区内的视频，数量照常列出', async () => {
    const selectionDeps = deps({
      appendUnplacedVideos: false,
      extract: async () => ({
        url: 'https://example.com/post',
        title: '文章',
        extraction: {
          ok: true,
          article: {
            title: '文章',
            author: null,
            published_at: null,
            excerpt: null,
            site: 'example.com',
            cover: null,
            markdown: '选中正文',
            html: '',
            text: '选中正文',
            inlineImages: [],
            wordCount: 4,
            videoSlots: [{ src: 'https://cdn.example.com/a.mp4' }],
          },
        },
      }),
      sendArticle: vi.fn(async () => ({ report: reportOf(['cap_sel']), imagesSent: 2 })),
    });
    const result = await captureArticleWithVideos(selectionDeps);
    if (result.kind !== 'saved') throw new Error('应为 saved');
    expect(articleResultMessage('已保存选中部分', result)).toBe('已保存选中部分：新增 1，图片 2，视频 1');
  });
});
