import { describe, expect, it } from 'vitest';
import {
  articleImageOverflowNotice,
  articleImageQueuedNotice,
  articleImageStats,
  buildArticlePayload,
  buildExtractedArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_ARTICLE_IMAGES,
  MAX_PAGE_IMAGES,
  readMinutes,
  sourceFromPage,
} from '../src/lib/payload';
import type { CollectedPageImage } from '../src/lib/collect';
import { MAX_ARTICLE_VIDEOS } from '../src/lib/inlineVideo';

describe('capture 载荷构建', () => {
  it('sourceFromPage 提取站点域名并保留空元数据', () => {
    const source = sourceFromPage('https://example.com/post?a=1', '页面标题');
    expect(source).toEqual({
      url: 'https://example.com/post?a=1',
      title: '页面标题',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    });
  });

  it('buildImagesPayload 映射字段并限制图片数量', () => {
    const images: CollectedPageImage[] = Array.from({ length: 250 }, (_, i) => ({
      url: `https://example.com/${i}.jpg`,
      alt: '',
      caption: '',
      width: 10,
      height: 20,
    }));
    const payload = buildImagesPayload(sourceFromPage('https://example.com', 't'), images);
    expect(payload.kind).toBe('images');
    expect(MAX_PAGE_IMAGES).toBe(50);
    expect(payload.images).toHaveLength(MAX_PAGE_IMAGES);
    expect(payload.images[0]).toEqual({
      url: 'https://example.com/0.jpg',
      alt: '',
      caption: '',
      width: 10,
      height: 20,
      role: 'cover',
    });
  });

  it('readMinutes 至少 1 分钟', () => {
    expect(readMinutes('')).toBe(1);
    expect(readMinutes('word '.repeat(440))).toBe(2);
    expect(readMinutes('中'.repeat(800))).toBe(2);
  });

  it('buildArticlePayload 把封面放首位并对内联图去重', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: 'https://example.com/cover.jpg',
      inlineImages: [
        'https://example.com/inline.jpg',
        'https://example.com/cover.jpg',
        'https://example.com/inline.jpg#frag',
      ],
    });
    expect(payload.kind).toBe('article');
    expect(payload.images).toEqual([
      { url: 'https://example.com/cover.jpg', role: 'cover' },
      { url: 'https://example.com/inline.jpg', role: 'inline' },
    ]);
    expect(payload.article.reading_min).toBe(1);
  });

  it('正文配图优先占满 500 张，超出部分截断', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: 'https://example.com/cover.jpg',
      inlineImages: Array.from(
        { length: MAX_ARTICLE_IMAGES + 1 },
        (_, i) => `https://example.com/i-${i}.jpg`,
      ),
    });
    expect(payload.images).toHaveLength(MAX_ARTICLE_IMAGES);
    expect(payload.images[0]).toEqual({ url: 'https://example.com/cover.jpg', role: 'cover' });
    expect(payload.images[1]).toEqual({ url: 'https://example.com/i-0.jpg', role: 'inline' });
    expect(payload.images.at(-1)?.url).toBe(
      `https://example.com/i-${MAX_ARTICLE_IMAGES - 2}.jpg`,
    );
  });

  it('页面批量存图仍严格限制 50 张，文章图片单独放宽到 500 张', () => {
    const pageImages = Array.from({ length: 51 }, (_, i) => ({
      url: `https://example.com/p-${i}.jpg`,
      alt: '',
      caption: '',
      width: 1,
      height: 1,
    }));
    const page = buildImagesPayload(sourceFromPage('https://example.com', 't'), pageImages);
    expect(page.images).toHaveLength(MAX_PAGE_IMAGES);
    const article = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: null,
      inlineImages: Array.from(
        { length: MAX_ARTICLE_IMAGES + 1 },
        (_, i) => `https://example.com/a-${i}.jpg`,
      ),
    });
    expect(article.images).toHaveLength(MAX_ARTICLE_IMAGES);
  });

  it('checkPayloadLimits 按载荷类型分别拦 51 张页面图与 501 张文章图', () => {
    const source = sourceFromPage('https://example.com', 't');
    const page = buildImagesPayload(source, []);
    page.images = Array.from({ length: 51 }, (_, i) => ({ url: `https://example.com/p-${i}.jpg`, alt: '', caption: '', width: 1, height: 1, role: 'cover' }));
    expect(checkPayloadLimits(page)).toContain('50');
    const article = buildArticlePayload(source, {
      markdown: '# x', html: '<p>x</p>', text: 'x', cover: null, inlineImages: [],
    });
    article.images = Array.from({ length: MAX_ARTICLE_IMAGES + 1 }, (_, i) => ({ url: `https://example.com/a-${i}.jpg`, role: 'inline' }));
    expect(checkPayloadLimits(article)).toContain('500');
  });

  it('checkPayloadLimits 拦住超过 1MB 的 markdown', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: 'a'.repeat(1024 * 1024 + 1),
      html: '<p>a</p>',
      text: 'a',
      cover: null,
      inlineImages: [],
    });
    expect(checkPayloadLimits(payload)).toContain('1MB');
  });

  it('checkPayloadLimits 对正常内容返回 null', () => {
    const payload = buildImagesPayload(sourceFromPage('https://example.com', 't'), [
      { url: 'https://example.com/a.jpg', alt: '', caption: '', width: 1, height: 1 },
    ]);
    expect(checkPayloadLimits(payload)).toBeNull();
  });

  it('文章图片上限固定为 500，页面批量仍为 50', () => {
    // 字面量断言：换回旧值 200 时必须失败，不能只靠常量互相引用。
    expect(MAX_ARTICLE_IMAGES).toBe(500);
    expect(MAX_PAGE_IMAGES).toBe(50);
  });

  it('离线队列的超限文案与成功文案区分', () => {
    expect(articleImageQueuedNotice(644, 500)).toBe(
      '本页共 644 张图片，超出单篇 500 张上限，仅前 500 张进入待同步队列',
    );
    expect(articleImageQueuedNotice(10, 10)).toBe('');
  });

  it('候选图片超限时给出「总数 / 上限 / 已保存」文案，未超限为空', () => {
    const extracted = {
      markdown: '# x',
      html: '<p>x</p>',
      text: 'x',
      cover: 'https://example.com/cover.jpg',
      inlineImages: Array.from(
        { length: MAX_ARTICLE_IMAGES + 143 },
        (_, i) => `https://example.com/over-${i}.jpg`,
      ),
    };
    const stats = articleImageStats(extracted);
    expect(stats.total).toBe(MAX_ARTICLE_IMAGES + 144);
    expect(stats.kept).toBe(MAX_ARTICLE_IMAGES);
    expect(articleImageOverflowNotice(stats.total, stats.kept)).toBe(
      `本页共 ${MAX_ARTICLE_IMAGES + 144} 张图片，超出单篇 ${MAX_ARTICLE_IMAGES} 张上限，已保存 ${MAX_ARTICLE_IMAGES} 张`,
    );
    expect(articleImageOverflowNotice(12, 12)).toBe('');
  });

  it('文章载荷带上站点图标，未提供时不留字段', () => {
    const article = {
      title: '示例文章',
      author: null,
      published_at: null,
      excerpt: null,
      site: 'example.com',
      cover: null,
      markdown: '# 示例文章',
      html: '<p>正文</p>',
      text: '正文',
      inlineImages: [],
      wordCount: 2,
    };
    const withIcon = buildExtractedArticlePayload(
      article,
      { url: 'https://example.com/post', title: '示例文章' },
      {},
      { siteIcon: 'data:image/png;base64,iVBORw==' },
    );
    expect(withIcon.site_icon).toBe('data:image/png;base64,iVBORw==');
    const plain = buildExtractedArticlePayload(
      article,
      { url: 'https://example.com/post', title: '示例文章' },
      {},
      { siteIcon: null },
    );
    expect(plain.site_icon).toBeUndefined();
  });

  it('文章载荷独立携带作者头像，不占正文配图清单，未提供时不留字段', () => {
    const article = {
      title: '示例文章',
      author: 'Alice',
      published_at: null,
      excerpt: null,
      site: 'x.com',
      cover: 'https://pbs.twimg.com/media/pic.jpg',
      markdown: '正文',
      html: '',
      text: '正文',
      inlineImages: ['https://pbs.twimg.com/media/pic.jpg'],
      wordCount: 2,
      authorAvatarUrl: 'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
    };
    const withAvatar = buildExtractedArticlePayload(
      article,
      { url: 'https://x.com/alice/status/1', title: '示例文章' },
      {},
      { authorAvatar: 'data:image/png;base64,iVBORw==' },
    );
    expect(withAvatar.author_avatar).toBe('data:image/png;base64,iVBORw==');
    expect(withAvatar.images.map((image) => image.url)).toEqual(['https://pbs.twimg.com/media/pic.jpg']);
    const plain = buildExtractedArticlePayload(
      article,
      { url: 'https://x.com/alice/status/1', title: '示例文章' },
      {},
      { authorAvatar: null },
    );
    expect(plain.author_avatar).toBeUndefined();
  });
});

describe('正文原位视频载荷（契约 #78）', () => {
  const source = sourceFromPage('https://x.com/alice/status/1', 'X 推文');

  it('videos[] 与 Markdown 一一对应，封面并入 images 的 inline 角色', () => {
    const payload = buildArticlePayload(source, {
      markdown: '正文\n\n<video data-ff-id="v1" poster="https://pbs.twimg.com/poster.jpg"></video>',
      html: '',
      text: '正文',
      cover: null,
      inlineImages: [],
      videos: [
        {
          id: 'v1',
          pageUrl: 'https://x.com/alice/status/1',
          mediaUrl: 'https://video.twimg.com/tweet_video/a.mp4',
          poster: 'https://pbs.twimg.com/poster.jpg',
          platform: 'x',
          durationMs: 12000,
          isGif: true,
        },
      ],
    });
    expect(payload.videos).toEqual([
      {
        id: 'v1',
        source_key: 'x:https://video.twimg.com/tweet_video/a.mp4',
        page_url: 'https://x.com/alice/status/1',
        media_url: 'https://video.twimg.com/tweet_video/a.mp4',
        poster: 'https://pbs.twimg.com/poster.jpg',
        platform: 'x',
        duration_ms: 12000,
        is_gif: true,
      },
    ]);
    // 兼容旧桥：videos[0] 剥离 canvas 截帧后写进 video。
    expect(payload.video).toEqual({
      page_url: 'https://x.com/alice/status/1',
      media_url: 'https://video.twimg.com/tweet_video/a.mp4',
      poster: 'https://pbs.twimg.com/poster.jpg',
      platform: 'x',
      duration_ms: 12000,
    });
    expect(payload.images).toEqual([
      { url: 'https://pbs.twimg.com/poster.jpg', role: 'inline' },
    ]);
  });

  it('canvas 截帧封面只走 poster_data_base64，不混进 images 与兼容 video', () => {
    const payload = buildArticlePayload(source, {
      markdown: '正文\n\n<video data-ff-id="v1"></video>',
      html: '',
      text: '正文',
      cover: null,
      inlineImages: [],
      videos: [
        {
          id: 'v1',
          pageUrl: 'https://example.com/post',
          posterDataBase64: 'data:image/jpeg;base64,YQ==',
          platform: 'generic',
        },
      ],
    });
    expect(payload.videos?.[0]?.poster_data_base64).toBe('data:image/jpeg;base64,YQ==');
    expect(payload.video).toEqual({ page_url: 'https://example.com/post', platform: 'generic' });
    expect(payload.images).toEqual([]);
  });

  it('纯视频无配图时封面用视频封面兜底', () => {
    const payload = buildArticlePayload(source, {
      markdown: '<video data-ff-id="v1" poster="https://pbs.twimg.com/poster.jpg"></video>',
      html: '',
      text: '',
      cover: 'https://pbs.twimg.com/poster.jpg',
      inlineImages: [],
      videos: [
        {
          id: 'v1',
          pageUrl: 'https://x.com/alice/status/1',
          poster: 'https://pbs.twimg.com/poster.jpg',
          platform: 'x',
        },
      ],
    });
    expect(payload.images[0]).toEqual({ url: 'https://pbs.twimg.com/poster.jpg', role: 'cover' });
  });

  it('videos[] 上限 24：构建时截断，超限载荷被 checkPayloadLimits 拦下', () => {
    const videos = Array.from({ length: MAX_ARTICLE_VIDEOS + 1 }, (_, i) => ({
      id: `v${i + 1}`,
      pageUrl: 'https://example.com/post',
      platform: 'generic' as const,
    }));
    const payload = buildArticlePayload(source, {
      markdown: '正文',
      html: '',
      text: '正文',
      cover: null,
      inlineImages: [],
      videos,
    });
    expect(payload.videos).toHaveLength(MAX_ARTICLE_VIDEOS);
    // 手动构造越界载荷（旧代码没有这条预检，必须红）。
    payload.videos = Array.from({ length: MAX_ARTICLE_VIDEOS + 1 }, (_, i) => ({
      id: `v${i + 1}`,
      page_url: 'https://example.com/post',
    }));
    expect(checkPayloadLimits(payload)).toContain(String(MAX_ARTICLE_VIDEOS));
  });
});
