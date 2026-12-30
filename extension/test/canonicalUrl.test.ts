// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  canonicalPageUrl,
  canonicalXArticleUrl,
  canonicalXStatusUrl,
  normalizeShareUrl,
} from '../src/lib/canonicalUrl';
import { extractArticleFromHtml, type ExtractedArticle } from '../src/lib/article';
import { buildExtractedArticlePayload } from '../src/lib/payload';
import { parseUnsplash, unsplashSiteAdapter } from '../src/lib/sites/unsplash';
import {
  buildPinterestPinArticle,
  parsePinterestCard,
  pinterestSiteAdapter,
} from '../src/lib/sites/pinterest';
import { extractXFromDocument } from '../src/lib/x';
import { extractXArticleFromDocument } from '../src/lib/x';
import { buildXArticleLongformPage, X_ARTICLE_TITLE } from './capture-quality/x-fixtures';

function parse(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

describe('来源 URL 规范化（事项 296 P0）', () => {
  it('剥离 utm/分享参数与 fragment，保留有语义的 query 并排序', () => {
    expect(
      normalizeShareUrl('https://example.com/post/?utm_source=x&b=2&a=1&fbclid=z#top'),
    ).toBe('https://example.com/post/?a=1&b=2');
    expect(normalizeShareUrl('https://xhs.example.com/a?foo=1&utm_medium=share#x')).toBe(
      'https://xhs.example.com/a?foo=1',
    );
  });

  it('canonicalPageUrl 优先 canonical/og:url，跳过站点首页兜底', () => {
    const doc = parse(`<!doctype html><html><head>
      <link rel="canonical" href="https://example.com/article/42?utm_source=canon">
      <meta property="og:url" content="https://example.com/other">
    </head><body></body></html>`);
    expect(canonicalPageUrl(doc, 'https://example.com/article/42?utm_source=x')).toBe(
      'https://example.com/article/42',
    );

    const rootOnly = parse(`<!doctype html><html><head>
      <link rel="canonical" href="https://example.com/">
    </head><body></body></html>`);
    expect(canonicalPageUrl(rootOnly, 'https://example.com/article/42?utm_source=x')).toBe(
      'https://example.com/article/42',
    );
  });

  it('X 状态/文章链接规范到对应帖子或文章，列表页返回 null', () => {
    expect(canonicalXStatusUrl('https://x.com/alice/status/123?s=20&t=abc')).toBe(
      'https://x.com/alice/status/123',
    );
    expect(canonicalXStatusUrl('https://twitter.com/alice/status/123/photo/1')).toBe(
      'https://x.com/alice/status/123',
    );
    expect(canonicalXStatusUrl('https://x.com/i/web/status/456', '@bob')).toBe(
      'https://x.com/bob/status/456',
    );
    expect(canonicalXStatusUrl('https://x.com/i/web/status/20')).toBe(
      'https://x.com/i/web/status/20',
    );
    expect(canonicalXStatusUrl('https://x.com/web/status/20')).toBe(
      'https://x.com/i/web/status/20',
    );
    expect(canonicalXStatusUrl('https://x.com/alice/status/20?s=20&t=abc')).not.toContain('/web/status/');
    expect(canonicalXStatusUrl('https://x.com/home')).toBeNull();
    expect(canonicalXArticleUrl('https://x.com/alice/article/9100?s=20')).toBe(
      'https://x.com/alice/article/9100',
    );
    expect(canonicalXArticleUrl('https://x.com/alice/article/9100/media/1?x=1')).toBe(
      'https://x.com/alice/article/9100',
    );
  });

  it('普通网页从不同分享链接提取：来源规范到 canonical/og:url 去追踪参数', async () => {
    const html = `<!doctype html><html><head>
      <title>分享页标题</title>
      <link rel="canonical" href="https://example.com/posts/share-target?utm_source=canonical">
      <meta property="og:url" content="https://example.com/posts/share-target?utm_source=og">
    </head><body><article>
      <h1>分享页标题</h1>
      <p>一段足够长的正文用于让提取器识别文章内容并保留来源地址字段。</p>
      <p>第二段正文继续补充内容，确保不会因为过短被过滤掉。</p>
      <p><img src="/pic.png" alt="配图"></p>
    </article></body></html>`;
    const result = await extractArticleFromHtml(
      'https://example.com/posts/share-target?utm_source=weibo&utm_medium=share',
      '分享页标题',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.sourceUrl).toBe('https://example.com/posts/share-target');
    const payload = buildExtractedArticlePayload(
      result.article,
      { url: 'https://example.com/posts/share-target?utm_source=weibo', title: '分享页标题' },
      { url: 'https://example.com/posts/share-target?utm_source=weibo' },
    );
    expect(payload.source.url).toBe('https://example.com/posts/share-target');
  });
});

describe('X 来源规范（事项 296 P0）', () => {
  const tweet = (id: string, handle: string, text: string, time = '2026-12-06T10:00:00Z') => `
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>Alice</span><span>@${handle}</span></div>
      <a href="/${handle}/status/${id}"><time datetime="${time}">12月6日</time></a>
      <div data-testid="tweetText">${text}</div>
    </article>`;

  it('首页列表页剪藏某条推文：来源是该推文 status，不写 x.com/home 或列表页', () => {
    const doc = parse(`<main>${tweet('222', 'alice', '首页推文正文')}</main>`);
    const article = extractXFromDocument('https://x.com/home', 'Home / X', doc)!;
    expect(article.sourceUrl).toBe('https://x.com/alice/status/222');
  });

  it('图片查看页、带 query 链接与线程中间回复：规范到对应推文的 status', () => {
    const photoDoc = parse(`<main>${tweet('333', 'alice', '图片查看页正文')}</main>`);
    const photo = extractXFromDocument(
      'https://x.com/alice/status/333/photo/1?s=20&t=abc',
      'X',
      photoDoc,
    )!;
    expect(photo.sourceUrl).toBe('https://x.com/alice/status/333');

    const threadDoc = parse(`<main>
      ${tweet('3001', 'alice', '线程第一条正文', '2026-12-06T09:00:00Z')}
      ${tweet('3002', 'alice', '线程中间回复正文', '2026-12-06T10:00:00Z')}
    </main>`);
    const thread = extractXFromDocument(
      'https://x.com/alice/status/3002?s=20',
      'X',
      threadDoc,
    )!;
    expect(thread.xMeta?.kind).toBe('thread');
    expect(thread.sourceUrl).toBe('https://x.com/alice/status/3002');

    const dupDoc = parse(`<main>${tweet('333', 'alice', '图片查看页正文')}</main>`);
    const otherQuery = extractXFromDocument(
      'https://x.com/alice/status/333?ref_src=twsrc%5Etfw',
      'X',
      dupDoc,
    )!;
    expect(otherQuery.sourceUrl).toBe('https://x.com/alice/status/333');
  });

  it('X 长文章带 query / media 路径：来源规范到文章地址', () => {
    const doc = parse(buildXArticleLongformPage());
    const article = extractXArticleFromDocument(
      'https://x.com/alice/article/9100/media/1?s=20',
      doc,
      true,
    )!;
    expect(article.title).toBe(X_ARTICLE_TITLE);
    expect(article.sourceUrl).toBe('https://x.com/alice/article/9100');
  });
});

describe('Unsplash / Pinterest 缺单图来源不回退列表页（事项 296 P0）', () => {
  it('Unsplash 卡片缺少作品链接：图片保留但 sourceUrl 为空，不写首页/搜索页', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = `
      <main>
        <figure data-testid="asset-grid-masonry-figure">
          <img src="https://images.unsplash.com/photo-missing?w=1200" alt="缺链接作品">
          <a href="/@alice">Alice</a>
        </figure>
      </main>`;
    const parsed = parseUnsplash(document, 'https://unsplash.com/s/photos/mountain');
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.sourceUrl).toBeNull();
    const collected = await unsplashSiteAdapter.collectImages?.(
      document,
      window,
      'https://unsplash.com/s/photos/mountain',
      {},
    );
    expect(collected?.images[0]?.sourceUrl).toBeUndefined();
    expect(collected?.images[0]?.author).toBe('Alice');
  });

  it('Pinterest 图板卡片未命中 pin 链接：来源和作者留空，不写板页/板主', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = `
      <h1>家居装饰</h1>
      <div data-testid="grid">
        <div data-testid="pin">
          <img src="https://i.pinimg.com/236x/aa/bb/cc/pin-a.jpg" alt="客厅 A">
        </div>
      </div>`;
    const card = document.querySelector('[data-testid="pin"]')!;
    const candidate = parsePinterestCard(card, 'https://www.pinterest.com/alice/home-decor/');
    expect(candidate?.sourceUrl).toBeNull();
    const article = buildPinterestPinArticle(candidate!);
    expect(article.sourceUrl).toBeUndefined();
    expect(article.markdown).not.toContain('pinterest.com/alice/home-decor');

    const collected = await pinterestSiteAdapter.collectImages?.(
      document,
      window,
      'https://www.pinterest.com/alice/home-decor/',
      {},
    );
    expect(collected?.images).toHaveLength(1);
    expect(collected?.images[0]?.sourceUrl).toBeUndefined();
    expect(collected?.images[0]?.author).toBeUndefined();
    expect(collected?.author).toBeUndefined();
    expect(collected?.sourceUrl).toBeUndefined();
  });

  it('Pinterest 降级图板页：有板主作者节点也不写板页来源/板主作者；正文/收图作者为空', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = `
      <h1>家居装饰</h1>
      <div class="board-owner"><a class="creator">Alice BoardOwner</a></div>
      <div data-testid="grid">
        <div data-testid="pin">
          <img src="https://i.pinimg.com/236x/aa/bb/cc/pin-a.jpg" alt="客厅 A">
          <a class="creator" href="/alice/">Alice BoardOwner</a>
        </div>
      </div>`;
    const url = 'https://www.pinterest.com/alice/home-decor/';
    const article = await pinterestSiteAdapter.extractArticle(document, window, url, {});
    expect(article.ok).toBe(true);
    if (!article.ok) return;
    expect(article.article.author).toBeNull();
    expect(article.article.sourceUrl).toBe('');
    expect(article.article.markdown).not.toContain('pinterest.com/alice/home-decor');
    const collected = await pinterestSiteAdapter.collectImages?.(document, window, url, {});
    expect(collected?.author).toBeUndefined();
    expect(collected?.sourceUrl).toBeUndefined();
    expect(collected?.images[0]?.author).toBeUndefined();
    expect(collected?.images[0]?.sourceUrl).toBeUndefined();
  });

  it('Unsplash 列表文章不把搜索页写进来源/链接；未知或空 DOM 明确报错不静默存默认值', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = `
      <main>
        <figure data-testid="asset-grid-masonry-figure">
          <img src="https://images.unsplash.com/photo-missing?w=1200" alt="缺链接作品">
          <a href="/@alice">Alice</a>
        </figure>
      </main>`;
    const ok = await unsplashSiteAdapter.extractArticle(
      document,
      window,
      'https://unsplash.com/s/photos/mountain',
      {},
    );
    expect(ok.ok).toBe(true);
    if (!ok.ok) return;
    expect(ok.article.sourceUrl).toBe('');
    expect(ok.article.markdown).not.toContain('unsplash.com/s/photos/mountain');
    expect(ok.article.markdown).not.toContain('[在 Unsplash 查看原页]');
    expect(ok.article.imageMeta?.['https://images.unsplash.com/photo-missing']?.sourceUrl).toBeUndefined();

    document.body.innerHTML = '<main><p>站点改版后没有可识别的作品卡片</p></main>';
    const failed = await unsplashSiteAdapter.extractArticle(
      document,
      window,
      'https://unsplash.com/s/photos/mountain',
      {},
    );
    expect(failed.ok).toBe(false);
    if (!failed.ok) expect(failed.error).toContain('没有找到 Unsplash 作品图');
  });

  it('imageSite 转换：来源站列表页不兜底为每张图的 sourceUrl', async () => {
    const { imagesFromExtractedArticle } = await import('../src/lib/imageSite');
    const article: ExtractedArticle = {
      title: '图集页',
      author: null,
      published_at: null,
      excerpt: null,
      site: 'unsplash.com',
      cover: 'https://images.unsplash.com/photo-x',
      markdown: '',
      html: '',
      text: '',
      inlineImages: ['https://images.unsplash.com/photo-x'],
      wordCount: 0,
      sourceUrl: 'https://unsplash.com/s/photos/mountain',
      imageMeta: {},
    };
    const images = imagesFromExtractedArticle(article, 'https://unsplash.com/s/photos/mountain');
    expect(images[0]?.sourceUrl).toBeUndefined();
  });
});
