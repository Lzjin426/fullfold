// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { xiaohongshuSiteAdapter } from '../../src/lib/sites/xiaohongshu';
import {
  buildPayload,
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  extractXhs,
  httpImageSources,
  loadPage,
  markdownImageTargets,
} from './helpers';
import {
  XHS_DOM_FALLBACK_IMAGES,
  XHS_LOGIN_ERROR,
  XHS_LOGIN_PROBE_HINT,
  XHS_LOGIN_URL,
  XHS_MULTI_CLEAN_DESC,
  XHS_MULTI_IMAGES,
  XHS_MULTI_PAGE_TITLE,
  XHS_MULTI_SKIPPED_TOKENS,
  XHS_MULTI_TITLE,
  XHS_MULTI_SOURCE_URL,
  XHS_MULTI_URL,
  XHS_SINGLE_CLEAN_DESC,
  XHS_SINGLE_IMAGES,
  XHS_SINGLE_PAGE_TITLE,
  XHS_SINGLE_SOURCE_URL,
  XHS_SINGLE_TITLE,
  XHS_SINGLE_URL,
  XHS_STALE_IMAGE,
  XHS_STALE_TITLE,
  XHS_UNTITLED_CLEAN_DESC,
  XHS_UNTITLED_IMAGE,
  XHS_UNTITLED_TITLE_FALLBACK,
  XHS_UNTITLED_SOURCE_URL,
  XHS_UNTITLED_URL,
  XHS_VIDEO_BLOB,
  XHS_VIDEO_DESC,
  XHS_VIDEO_PAGE_TITLE,
  XHS_VIDEO_POSTER,
  XHS_VIDEO_SOURCE_URL,
  XHS_VIDEO_TITLE,
  XHS_VIDEO_URL,
  buildXhsLoginWallPage,
  buildXhsMultiDomFallbackPage,
  buildXhsMultiMainWorld,
  buildXhsMultiMainWorldPage,
  buildXhsSingleMainWorld,
  buildXhsSinglePage,
  buildXhsStaleMainWorld,
  buildXhsUntitledMainWorld,
  buildXhsUntitledPage,
  buildXhsVideoPage,
} from './xhs-fixtures';

const XHS_NOISE_TOKENS = [
  '评论区噪音',
  '推荐流噪音',
  '登录弹窗噪音',
  '侧边导航噪音',
  'comment-noise',
  '1.2 万赞',
  '点赞按钮',
];

function hardBreaks(text: string): string {
  return text
    .split('\n')
    .map((line, index, lines) => (index === lines.length - 1 ? line : line ? `${line}  ` : ''))
    .join('\n');
}

function snapshotGallerySources(html: string): string[] {
  const parsed = new DOMParser().parseFromString(html, 'text/html');
  return Array.from(parsed.querySelectorAll('.fullfold-xhs-gallery img')).map(
    (img) => img.getAttribute('src') ?? '',
  );
}

describe('小红书剪藏质量：单图', () => {
  it('正文、作者、日期、标签与单图封面一致，快照只保留笔记主体', async () => {
    const article = expectArticle(
      await extractXhs(buildXhsSinglePage(), XHS_SINGLE_URL, buildXhsSingleMainWorld()),
    );

    expect(article.title).toBe(XHS_SINGLE_TITLE);
    expect(article.author).toBe('Alice');
    expect(article.published_at).toBe('2024-09-06');
    expect(article.site).toBe('xiaohongshu.com');
    expect(article.sourceUrl).toBe(XHS_SINGLE_SOURCE_URL);
    expect(article.excerpt).toContain('第一段正文');

    expect(article.markdown).toContain(hardBreaks(XHS_SINGLE_CLEAN_DESC));
    expect(article.markdown.trimEnd().endsWith('#散步')).toBe(true);
    expect(markdownImageTargets(article.markdown)).toEqual([...XHS_SINGLE_IMAGES]);
    expectOrder(article.markdown, ['第一段正文', XHS_SINGLE_IMAGES[0]]);
    expectAbsent(article.markdown, [...XHS_NOISE_TOKENS, 'avatar-sample']);
    expect(article.cover).toBe(XHS_SINGLE_IMAGES[0]);
    expect(article.inlineImages).toEqual([...XHS_SINGLE_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain(XHS_SINGLE_TITLE);
    expect(snapshot).toContain('第一段正文');
    expect(snapshot).toContain('Alice');
    expect(snapshot).toContain('2024-09-06');
    expect(snapshotGallerySources(snapshot)).toEqual([...XHS_SINGLE_IMAGES]);
    expect(httpImageSources(snapshot)).toEqual([...XHS_SINGLE_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, XHS_NOISE_TOKENS);

    const payload = buildPayload(article, XHS_SINGLE_URL, XHS_SINGLE_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: XHS_SINGLE_SOURCE_URL,
      title: XHS_SINGLE_TITLE,
      site: 'xiaohongshu.com',
      author: 'Alice',
      published_at: '2024-09-06',
    });
    expect(payload.article.markdown).toBe(article.markdown);
    expect(payload.article.html).toBe(snapshot);
    expect(payload.images.map((image) => image.url)).toEqual([...XHS_SINGLE_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual(['cover']);
    expect(payload.videos).toBeUndefined();
  });
});

describe('小红书剪藏质量：多图顺序与缺图', () => {
  it('主世界全图按序输出：缺图跳过、重复去重、WB_DFT 优先、水印参数清理，快照竖排补齐缺图', async () => {
    const article = expectArticle(
      await extractXhs(
        buildXhsMultiMainWorldPage(),
        XHS_MULTI_URL,
        buildXhsMultiMainWorld(),
      ),
    );

    expect(article.title).toBe(XHS_MULTI_TITLE);
    expect(article.author).toBe('Alice');
    expect(article.published_at).toBe('2024-09-06');
    expect(article.markdown).toContain(hardBreaks(XHS_MULTI_CLEAN_DESC));
    expect(article.markdown.trimEnd().endsWith('#样例')).toBe(true);
    expect(markdownImageTargets(article.markdown)).toEqual([...XHS_MULTI_IMAGES]);
    expectOrder(article.markdown, [...XHS_MULTI_IMAGES]);
    expectAbsent(article.markdown, [...XHS_MULTI_SKIPPED_TOKENS, ...XHS_NOISE_TOKENS]);
    expect(article.cover).toBe(XHS_MULTI_IMAGES[0]);
    expect(article.inlineImages).toEqual([...XHS_MULTI_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain(XHS_MULTI_TITLE);
    expect(snapshot).toContain('四张有效图按序保留');
    expect(snapshot).toContain('Alice');
    expect(snapshot).toContain('2024-09-06');
    expect(snapshotGallerySources(snapshot)).toEqual([...XHS_MULTI_IMAGES]);
    expect(httpImageSources(snapshot)).toEqual([...XHS_MULTI_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, [
      ...XHS_MULTI_SKIPPED_TOKENS,
      ...XHS_NOISE_TOKENS,
      'swiper-slide-duplicate',
    ]);

    const payload = buildPayload(article, XHS_MULTI_URL, XHS_MULTI_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: XHS_MULTI_SOURCE_URL,
      title: XHS_MULTI_TITLE,
      author: 'Alice',
      published_at: '2024-09-06',
    });
    expect(payload.images.map((image) => image.url)).toEqual([...XHS_MULTI_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
    ]);
  });

  it('没有主世界状态时按 slide 索引保序：乱序 DOM、空 src 缺图、复制 slide 与评论图都不混入', async () => {
    const article = expectArticle(
      await extractXhs(buildXhsMultiDomFallbackPage(), XHS_MULTI_URL, null),
    );

    expect(article.title).toBe('DOM 降级多图');
    expect(article.author).toBe('Alice');
    expect(article.published_at).toBe('2024-09-06');
    expect(markdownImageTargets(article.markdown)).toEqual([...XHS_DOM_FALLBACK_IMAGES]);
    expect(article.cover).toBe(XHS_DOM_FALLBACK_IMAGES[0]);
    expect(article.inlineImages).toEqual([...XHS_DOM_FALLBACK_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshotGallerySources(snapshot)).toEqual([...XHS_DOM_FALLBACK_IMAGES]);
    expect(httpImageSources(snapshot)).toEqual([...XHS_DOM_FALLBACK_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, [...XHS_NOISE_TOKENS, 'swiper-slide-duplicate']);
    expectAbsent(article.markdown, [...XHS_NOISE_TOKENS, 'swiper-slide-duplicate']);

    const payload = buildPayload(article, XHS_MULTI_URL, XHS_MULTI_PAGE_TITLE);
    expect(payload.images.map((image) => image.url)).toEqual([...XHS_DOM_FALLBACK_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual(['cover', 'inline']);
  });
});

describe('小红书剪藏质量：无标题', () => {
  it('标题缺省时用正文前 40 字作为条目标题，正文/配图/快照仍完整', async () => {
    const article = expectArticle(
      await extractXhs(
        buildXhsUntitledPage(),
        XHS_UNTITLED_URL,
        buildXhsUntitledMainWorld(),
      ),
    );

    expect(article.title).toBe(XHS_UNTITLED_TITLE_FALLBACK);
    expect(article.author).toBe('Alice');
    expect(article.published_at).toBe('2024-09-06');
    expect(article.excerpt).toContain('没有标题的笔记');
    expect(article.markdown).toContain(hardBreaks(XHS_UNTITLED_CLEAN_DESC));
    expect(article.markdown.trimEnd().endsWith('#无题')).toBe(true);
    expect(markdownImageTargets(article.markdown)).toEqual([XHS_UNTITLED_IMAGE]);
    expectAbsent(article.markdown, XHS_NOISE_TOKENS);
    expect(article.cover).toBe(XHS_UNTITLED_IMAGE);
    expect(article.inlineImages).toEqual([XHS_UNTITLED_IMAGE]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain('没有标题的笔记');
    expect(snapshot).toContain('第二段补充细节');
    expect(snapshot).toContain('Alice');
    expect(snapshotGallerySources(snapshot)).toEqual([XHS_UNTITLED_IMAGE]);
    expect(httpImageSources(snapshot)).toEqual([XHS_UNTITLED_IMAGE]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, XHS_NOISE_TOKENS);

    const payload = buildPayload(article, XHS_UNTITLED_URL, '无标题笔记 / 小红书');
    expect(payload.source).toMatchObject({
      url: XHS_UNTITLED_SOURCE_URL,
      title: XHS_UNTITLED_TITLE_FALLBACK,
      author: 'Alice',
      published_at: '2024-09-06',
    });
    expect(payload.article.html).toBe(snapshot);
    expect(payload.images.map((image) => image.url)).toEqual([XHS_UNTITLED_IMAGE]);
    expect(payload.images.map((image) => image.role)).toEqual(['cover']);
  });
});

describe('小红书剪藏质量：视频（DOM 降级）', () => {
  it('无主世界状态也能识别视频：blob 直链丢弃、封面走 poster、快照换封面卡', async () => {
    const article = expectArticle(
      await extractXhs(buildXhsVideoPage(), XHS_VIDEO_URL, null),
    );

    expect(article.title).toBe(XHS_VIDEO_TITLE);
    expect(article.author).toBe('Alice');
    expect(article.published_at).toBe('2024-09-07');
    expect(article.site).toBe('xiaohongshu.com');
    expect(article.sourceUrl).toBe(XHS_VIDEO_SOURCE_URL);
    expect(article.markdown).toContain(XHS_VIDEO_DESC);
    expect(article.markdown).toContain(
      `<video data-ff-id="v1" poster="${XHS_VIDEO_POSTER}"></video>`,
    );
    expectOrder(article.markdown, [
      `<video data-ff-id="v1" poster="${XHS_VIDEO_POSTER}"></video>`,
      XHS_VIDEO_DESC,
      '#视频',
    ]);
    expect(article.markdown).not.toContain(`![](${XHS_VIDEO_POSTER})`);
    expect(article.markdown.trimEnd().endsWith('#视频')).toBe(true);
    expect(markdownImageTargets(article.markdown)).toEqual([]);
    expectAbsent(article.markdown, [...XHS_NOISE_TOKENS, 'blob:', XHS_VIDEO_BLOB]);
    expect(article.cover).toBe(XHS_VIDEO_POSTER);
    expect(article.inlineImages).toEqual([XHS_VIDEO_POSTER]);
    expect(article.videos).toEqual([
      expect.objectContaining({
        id: 'v1',
        pageUrl: XHS_VIDEO_SOURCE_URL,
        poster: XHS_VIDEO_POSTER,
        platform: 'xiaohongshu',
      }),
    ]);
    expect(article.videos?.[0]?.mediaUrl).toBeUndefined();

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain('data-fullfold-video="1"');
    expect(snapshot).toContain('fullfold-video-poster');
    expect(snapshot).toContain(XHS_VIDEO_TITLE);
    expect(snapshot).toContain(XHS_VIDEO_DESC);
    expect(snapshot).toContain(XHS_VIDEO_POSTER);
    expect(snapshot).not.toContain('<video');
    expect(snapshot).not.toContain('player-container');
    expect(snapshot).not.toContain('padding-bottom: 75%');
    expectAbsent(snapshot, [
      ...XHS_NOISE_TOKENS,
      'blob:',
      XHS_VIDEO_BLOB,
    ]);
    expect(httpImageSources(snapshot)).toEqual([XHS_VIDEO_POSTER]);
    expectImagesListed(snapshot, article.inlineImages);

    const payload = buildPayload(article, XHS_VIDEO_URL, XHS_VIDEO_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: XHS_VIDEO_SOURCE_URL,
      title: XHS_VIDEO_TITLE,
      author: 'Alice',
      published_at: '2024-09-07',
    });
    expect(payload.videos).toEqual([
      expect.objectContaining({
        id: 'v1',
        page_url: XHS_VIDEO_SOURCE_URL,
        poster: XHS_VIDEO_POSTER,
        platform: 'xiaohongshu',
      }),
    ]);
    expect(payload.videos?.[0]?.media_url).toBeUndefined();
    expect(payload.video).toMatchObject({
      page_url: XHS_VIDEO_SOURCE_URL,
      poster: XHS_VIDEO_POSTER,
      platform: 'xiaohongshu',
    });
    expect(payload.images.map((image) => image.url)).toEqual([XHS_VIDEO_POSTER]);
    expect(payload.images.map((image) => image.role)).toEqual(['cover']);
  });
});

describe('小红书剪藏质量：登录受限', () => {
  it('登录墙且无笔记内容时给出明确登录提示，不泄露陈旧主世界状态，也不产出图片或快照', async () => {
    const doc = loadPage(buildXhsLoginWallPage());
    const stale = buildXhsStaleMainWorld();

    const probe = xiaohongshuSiteAdapter.probe(doc, XHS_LOGIN_URL, stale);
    expect(probe).toMatchObject({ siteId: 'xiaohongshu', pageKind: 'note' });
    expect(probe?.description).toBe(XHS_LOGIN_PROBE_HINT);

    const result = await xiaohongshuSiteAdapter.extractArticle(doc, window, XHS_LOGIN_URL, {
      mainWorld: stale,
    });
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.error).toBe(XHS_LOGIN_ERROR);
    expect(JSON.stringify(result)).not.toContain(XHS_STALE_TITLE);
    expect(JSON.stringify(result)).not.toContain(XHS_STALE_IMAGE);

    const collected = await xiaohongshuSiteAdapter.collectImages?.(doc, window, XHS_LOGIN_URL, {
      mainWorld: stale,
    });
    expect(collected).toBeNull();
  });
});
