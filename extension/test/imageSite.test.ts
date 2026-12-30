// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  imageSiteSaveMode,
  imagesFromExtractedArticle,
  isImageSiteOriginalUrl,
  sourceFromExtractedArticle,
} from '../src/lib/imageSite';
import type { ExtractedArticle } from '../src/lib/article';

vi.mock('../src/lib/tabExtract', () => ({
  extractInlineArticleFromTab: vi.fn(),
  extractArticleFromTab: vi.fn(),
  readSiteMainWorld: vi.fn(async () => null),
}));

const bridge = vi.hoisted(() => ({
  probeBridge: vi.fn(),
  sendCapture: vi.fn(),
  sendVideoCapture: vi.fn(),
  sendVideoSession: vi.fn(),
}));

const session = vi.hoisted(() => ({
  loadToken: vi.fn(),
  clearToken: vi.fn(),
  createCaptureRequestId: vi.fn(() => 'req-1'),
  enqueueOffline: vi.fn(),
  loadVideoCookieConsent: vi.fn(),
  saveVideoCookieConsent: vi.fn(),
  VIDEO_AUTO_SESSION_KEY: 'Fullfold.videoAutoSession',
}));

vi.mock('../src/lib/bridge', () => bridge);
vi.mock('../src/lib/session', () => session);
vi.mock('../src/lib/imageFetch', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/imageFetch')>();
  return {
    ...actual,
    enrichPayloadWithImageBytes: vi.fn(async (payload: unknown) => ({
      payload,
      localized: 1,
      total: 1,
      fallbackCount: 0,
      fallbacks: [],
      failed: [],
    })),
  };
});

import { extractInlineArticleFromTab } from '../src/lib/tabExtract';
import { noopHooks, runSaveTask, type ImagesSaveTask } from '../src/lib/saveTasks';

const inlineImageTask = (): ImagesSaveTask => ({
  taskId: 'inline-image-1',
  kind: 'images',
  tabId: 7,
  pageUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
  pageTitle: 'Canal at night',
  label: '已保存 Unsplash 作品',
  options: { folders: ['folder-1'], tags: ['风景'] },
  images: [],
  inline: {
    site: 'unsplash',
    kind: 'unsplash-photo',
    selector: '[data-fullfold-inline-target="ff-1"]',
  },
  silentNotice: true,
});

function unsplashArticle(): ExtractedArticle {
  const url =
    'https://images.unsplash.com/photo-123?ixid=abc&q=95';
  return {
    title: 'Canal at night',
    author: 'Alice',
    published_at: '2026-01-02',
    excerpt: 'Evening canal',
    site: 'unsplash.com',
    cover: url,
    markdown: `![Canal at night](${url})`,
    html: '',
    text: '',
    inlineImages: [url],
    wordCount: 0,
    sourceUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
    imageMeta: {
      [url]: {
        author: 'Alice',
        sourceUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
        publishedAt: '2026-01-02',
        exif: { camera: 'Canon EOS R5', aperture: 'f/2.8', iso: 100 },
      },
    },
  };
}

afterEach(() => {
  vi.clearAllMocks();
});

describe('图片来源站统一策略', () => {
  it('Unsplash/Pinterest 页面模式：详情单图、列表挑图、视频 pin 不归图片', () => {
    expect(imageSiteSaveMode('unsplash', 'photo')).toBe('detail');
    expect(imageSiteSaveMode('unsplash', 'gallery')).toBe('list');
    expect(imageSiteSaveMode('unsplash', 'collection')).toBe('list');
    expect(imageSiteSaveMode('pinterest', 'pin')).toBe('detail');
    expect(imageSiteSaveMode('pinterest', 'pin', 'video')).toBeNull();
    expect(imageSiteSaveMode('pinterest', 'board')).toBe('list');
    expect(imageSiteSaveMode('pinterest', 'list')).toBe('list');
    expect(imageSiteSaveMode('x', 'post')).toBeNull();
  });

  it('提取结果转图像模型：保留标题/作者/原页/EXIF，不携带正文', () => {
    const article = unsplashArticle();
    const images = imagesFromExtractedArticle(article, 'https://unsplash.com/photos/fallback');
    expect(images).toEqual([
      expect.objectContaining({
        url: expect.stringContaining('images.unsplash.com/photo-123'),
        alt: 'Canal at night',
        author: 'Alice',
        sourceUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
        publishedAt: '2026-01-02',
        exif: { camera: 'Canon EOS R5', aperture: 'f/2.8', iso: 100 },
      }),
    ]);
    const source = sourceFromExtractedArticle(article, 'https://unsplash.com/photos/fallback');
    expect(source).toMatchObject({
      url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      title: 'Canal at night',
      author: 'Alice',
      published_at: '2026-01-02',
      excerpt: 'Evening canal',
    });
  });

  it('页内图片任务走定向提取并以 kind:images 投递：带文件夹/标签/来源/EXIF，不生成文章', async () => {
    vi.mocked(extractInlineArticleFromTab).mockResolvedValue({
      url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      title: 'Canal at night',
      iconCandidates: [],
      extraction: { ok: true, article: unsplashArticle() },
    });
    bridge.probeBridge.mockResolvedValue({
      ok: true,
      port: 47800,
      health: { app: 'fullfold', protocol: 4, library: '测试库', capabilities: { original_preview: true } },
    });
    session.loadToken.mockResolvedValue('token-1');
    bridge.sendCapture.mockResolvedValue({
      ok: true,
      report: { accepted: 1, duplicates: 0, failed: [], items: ['cap-1'] },
    });

    const result = await runSaveTask(inlineImageTask(), noopHooks());
    expect(extractInlineArticleFromTab).toHaveBeenCalledWith(7, {
      site: 'unsplash',
      kind: 'unsplash-photo',
      selector: '[data-fullfold-inline-target="ff-1"]',
      pageUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      pageTitle: 'Canal at night',
    });
    expect(result).toMatchObject({ outcome: 'saved', savedIds: ['cap-1'] });
    const payload = bridge.sendCapture.mock.calls[0]?.[2] as {
      kind: string;
      article?: unknown;
      folders?: string[];
      tags?: string[];
      source: { url: string; title: string; author: string };
      images: Array<Record<string, unknown>>;
    };
    expect(payload.kind).toBe('images');
    expect(payload.article).toBeUndefined();
    expect(payload.folders).toEqual(['folder-1']);
    expect(payload.tags).toEqual(['风景']);
    expect(payload.source).toMatchObject({
      url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      title: 'Canal at night',
      author: 'Alice',
      excerpt: 'Evening canal',
    });
    expect(payload.images).toHaveLength(1);
    expect(payload.images[0]).toMatchObject({
      alt: 'Canal at night',
      author: 'Alice',
      source_url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      published_at: '2026-01-02',
      exif: { camera: 'Canon EOS R5', aperture: 'f/2.8', iso: 100 },
    });
  });

  it('Unsplash+ 与插画签名链接不被当成裁剪图过滤；普通裁剪链接仍拒绝', () => {
    expect(
      isImageSiteOriginalUrl(
        'https://plus.unsplash.com/premium_photo-1661962296434-9d5f0f2f0d1a?ixlib=rb-4.0.3&auto=format&fit=crop&w=2400&q=90&fm=webp&signed=abc',
      ),
    ).toBe(true);
    expect(
      isImageSiteOriginalUrl(
        'https://plus.unsplash.com/premium_vector-1720000000000-abcdef?w=1200&fit=max&s=xyz',
      ),
    ).toBe(true);
    expect(
      isImageSiteOriginalUrl(
        'https://images.unsplash.com/premium_photo-1661962296434',
      ),
    ).toBe(true);
    expect(
      isImageSiteOriginalUrl(
        'https://images.unsplash.com/premium_vector-1720000000000-abcdef?auto=format&fit=max&w=1200',
      ),
    ).toBe(false);
    expect(
      isImageSiteOriginalUrl(
        'https://images.unsplash.com/premium_photo-1661962296434?auto=format&fit=max&w=2000',
      ),
    ).toBe(false);
    expect(
      isImageSiteOriginalUrl('https://images.unsplash.com/photo-123?w=400&fit=crop'),
    ).toBe(false);
    expect(isImageSiteOriginalUrl('https://unsplash.com/s/photos/canal')).toBe(false);
  });

  it('非内联图片任务（右键/拖拽/快选取图）透传来源摘要到载荷', async () => {
    bridge.probeBridge.mockResolvedValue({
      ok: true,
      port: 47800,
      health: { app: 'fullfold', protocol: 4, library: '测试库', capabilities: { original_preview: true } },
    });
    session.loadToken.mockResolvedValue('token-1');
    bridge.sendCapture.mockResolvedValue({
      ok: true,
      report: { accepted: 1, duplicates: 0, failed: [], items: ['cap-2'] },
    });
    const result = await runSaveTask(
      {
        taskId: 'plain-image-1',
        kind: 'images',
        tabId: 7,
        pageUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
        pageTitle: 'Canal at night',
        label: '已保存原图',
        options: {},
        images: [
          {
            url: 'https://images.unsplash.com/photo-123?ixid=abc',
            alt: 'Canal',
            caption: '',
            width: 1200,
            height: 800,
            sourceUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
            author: 'Alice',
            publishedAt: '2026-01-02',
          },
        ],
        source: {
          url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
          title: 'Canal at night',
          author: 'Alice',
          published_at: '2026-01-02',
          excerpt: 'Evening canal',
        },
      } as ImagesSaveTask,
      noopHooks(),
    );
    expect(result).toMatchObject({ outcome: 'saved', savedIds: ['cap-2'] });
    const payload = bridge.sendCapture.mock.calls[0]?.[2] as {
      source: { excerpt?: string | null; author?: string | null };
    };
    expect(payload.source.excerpt).toBe('Evening canal');
  });

  it('页内图片提取失败时明确失败，绝不降级发送文章', async () => {
    vi.mocked(extractInlineArticleFromTab).mockResolvedValue({
      url: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      title: 'Canal at night',
      iconCandidates: [],
      extraction: { ok: false, error: '没有找到可保存的 Unsplash 作品图，请重试。' },
    });
    const result = await runSaveTask(inlineImageTask(), noopHooks());
    expect(result).toMatchObject({
      outcome: 'failed',
      title: '没能提取这张作品',
      detail: '没有找到可保存的 Unsplash 作品图，请重试。',
      suggestImages: false,
    });
    expect(bridge.sendCapture).not.toHaveBeenCalled();
    expect(session.enqueueOffline).not.toHaveBeenCalled();
  });
});
