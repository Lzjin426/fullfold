// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  buildPayload,
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  extractXLive,
  httpImageSources,
  markdownImageTargets,
} from './helpers';
import {
  X_ARTICLE_CODE,
  X_ARTICLE_COVER,
  X_ARTICLE_IMAGES,
  X_ARTICLE_PAGE_TITLE,
  X_ARTICLE_PUBLISHED,
  X_ARTICLE_QUOTE_HEADER,
  X_ARTICLE_SNAPSHOT_IMAGES,
  X_ARTICLE_TITLE,
  X_ARTICLE_URL,
  X_NEW_FOCAL_AUTHOR,
  X_NEW_FOCAL_FORBIDDEN,
  X_NEW_FOCAL_IMAGES,
  X_NEW_FOCAL_MAIN_IMAGES,
  X_NEW_FOCAL_PAGE_TITLE,
  X_NEW_FOCAL_QUOTE_HEADER,
  X_NEW_FOCAL_QUOTE_IMAGE,
  X_NEW_FOCAL_REPLY_IMAGE,
  X_NEW_FOCAL_TEXT_MARKER,
  X_NEW_FOCAL_URL,
  X_QUOTE_AUTHOR,
  X_QUOTE_HEADER,
  X_QUOTE_IMAGES,
  X_QUOTE_MAIN_IMAGES,
  X_QUOTE_PAGE_TITLE,
  X_QUOTE_PUBLISHED,
  X_QUOTE_QUOTED_IMAGES,
  X_QUOTE_TEXT,
  X_QUOTE_URL,
  X_SINGLE_AUTHOR,
  X_SINGLE_IMAGES,
  X_SINGLE_PAGE_TITLE,
  X_SINGLE_PUBLISHED,
  X_SINGLE_TEXT,
  X_SINGLE_URL,
  X_THREAD_AUTHOR,
  X_THREAD_FORBIDDEN,
  X_THREAD_IMAGES,
  X_THREAD_MAX,
  X_THREAD_PAGE_TITLE,
  X_THREAD_PUBLISHED,
  X_THREAD_TITLE,
  X_THREAD_URL,
  buildXArticleLongformPage,
  buildXNewLayoutFocalPage,
  buildXQuoteAttributionPage,
  buildXSingleMultiImagePage,
  buildXThreadTruncationPage,
} from './x-fixtures';

const X_CHROME_TOKENS = [
  'X 顶栏导航',
  '侧栏推荐内容',
  '登录 X',
  'profile_images',
  'emoji',
  'data-testid="like"',
];

describe('X 剪藏质量：单帖多图', () => {
  it('四张原图保持顺序，头像/表情/评论不进正文与快照，载荷封面优先', async () => {
    const article = expectArticle(
      await extractXLive(buildXSingleMultiImagePage(), X_SINGLE_URL),
    );

    expect(article.title).toBe(X_SINGLE_TEXT);
    expect(article.author).toBe(X_SINGLE_AUTHOR);
    expect(article.published_at).toBe(X_SINGLE_PUBLISHED);
    expect(article.site).toBe('x.com');
    expect(article.xMeta).toMatchObject({ kind: 'post', count: 1, truncated: false });

    expect(article.markdown).toContain(X_SINGLE_TEXT);
    expect(markdownImageTargets(article.markdown)).toEqual([...X_SINGLE_IMAGES]);
    expectOrder(article.markdown, [
      X_SINGLE_TEXT,
      'SingleA',
      'SingleB',
      'SingleC',
      'SingleD',
    ]);
    expectAbsent(article.markdown, [
      ...X_CHROME_TOKENS,
      'single_avatar',
      '单帖下的网友评论不应进入正文',
    ]);

    expect(article.cover).toBe(X_SINGLE_IMAGES[0]);
    expect(article.inlineImages).toEqual([...X_SINGLE_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain(X_SINGLE_TEXT);
    expect(httpImageSources(snapshot)).toEqual([...X_SINGLE_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, [...X_CHROME_TOKENS, 'single_avatar', '单帖下的网友评论不应进入正文']);

    const payload = buildPayload(article, X_SINGLE_URL, X_SINGLE_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: X_SINGLE_URL,
      title: X_SINGLE_TEXT,
      site: 'x.com',
      author: X_SINGLE_AUTHOR,
      published_at: X_SINGLE_PUBLISHED,
    });
    expect(payload.article.markdown).toBe(article.markdown);
    expect(payload.article.html).toBe(snapshot);
    expect(payload.article.text).toBe(article.text);
    expect(payload.article.reading_min).toBeGreaterThanOrEqual(1);
    expect(payload.images.map((image) => image.url)).toEqual([...X_SINGLE_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
    ]);
    expect(payload.videos).toBeUndefined();
  });
});

describe('X 剪藏质量：长串与截断', () => {
  it('31 条同作者长串只收前 30 条，混合媒体与引用顺序稳定，评论和超限项不混入', async () => {
    const article = expectArticle(
      await extractXLive(buildXThreadTruncationPage(), X_THREAD_URL),
    );

    expect(article.title).toBe(X_THREAD_TITLE);
    expect(article.author).toBe(X_THREAD_AUTHOR);
    expect(article.published_at).toBe(X_THREAD_PUBLISHED);
    expect(article.xMeta).toMatchObject({
      kind: 'thread',
      count: X_THREAD_MAX,
      truncated: true,
      handle: '@alice',
    });
    expect(article.xMeta?.notice).toContain('30 条上限');
    expect(article.xMeta?.notice).toContain('前 30 条');

    // 元信息行位于标题下方（Markdown 顶部），序号正文紧随其后。
    const metaAt = article.markdown.indexOf('作者：Alice (@alice)');
    expect(metaAt).toBeGreaterThanOrEqual(0);
    expect(article.markdown.indexOf('**1 / 30**')).toBeGreaterThan(metaAt);
    expect(article.markdown).toContain('**30 / 30**');
    expect(article.markdown.split('\n\n---\n\n')).toHaveLength(X_THREAD_MAX);
    expectOrder(article.markdown, [
      '**1 / 30**',
      'Thread1A',
      'Thread1B',
      '**10 / 30**',
      'Thread10',
      '**15 / 30**',
      '引用正文：只属于第 15 条。',
      'ThreadQuote15',
      '**30 / 30**',
      'Thread30',
    ]);
    expect(markdownImageTargets(article.markdown)).toEqual([...X_THREAD_IMAGES]);
    expectAbsent(article.markdown, [...X_THREAD_FORBIDDEN, 'profile_images', 'thread_avatar']);
    expect(article.cover).toBe(X_THREAD_IMAGES[0]);
    expect(article.inlineImages).toEqual([...X_THREAD_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot.match(/data-fullfold-tweet-index="/g) ?? []).toHaveLength(X_THREAD_MAX);
    expect(snapshot).toContain(`data-fullfold-tweet-index="${X_THREAD_MAX}"`);
    expect(snapshot).not.toContain('data-fullfold-tweet-index="31"');
    expect(snapshot).toContain('30 条上限');
    expectOrder(snapshot, [
      X_THREAD_TITLE,
      'Thread1A',
      'Thread1B',
      '第 10 条：长串正文第 10 段',
      'Thread10',
      '第 15 条：引用一条带图的帖子',
      '引用正文：只属于第 15 条。',
      'ThreadQuote15',
      '第 30 条：长串正文第 30 段',
      'Thread30',
    ]);
    expect(httpImageSources(snapshot)).toEqual([...X_THREAD_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, [...X_THREAD_FORBIDDEN, ...X_CHROME_TOKENS, 'thread_avatar']);

    const payload = buildPayload(article, X_THREAD_URL, X_THREAD_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: X_THREAD_URL,
      title: X_THREAD_TITLE,
      author: X_THREAD_AUTHOR,
      published_at: X_THREAD_PUBLISHED,
    });
    expect(payload.article.html).toBe(snapshot);
    expect(payload.images.map((image) => image.url)).toEqual([...X_THREAD_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
      'inline',
    ]);
  });
});

describe('X 剪藏质量：引用图文归属', () => {
  it('主帖与引用各两张图，文字/图片/作者/原帖链接各归各家', async () => {
    const article = expectArticle(
      await extractXLive(buildXQuoteAttributionPage(), X_QUOTE_URL),
    );

    expect(article.title).toBe(X_QUOTE_TEXT);
    expect(article.author).toBe(X_QUOTE_AUTHOR);
    expect(article.published_at).toBe(X_QUOTE_PUBLISHED);
    expect(article.xMeta).toMatchObject({ kind: 'post', count: 1, truncated: false });

    expect(markdownImageTargets(article.markdown)).toEqual([...X_QUOTE_IMAGES]);
    expectOrder(article.markdown, [
      X_QUOTE_TEXT,
      'MainA',
      'MainB',
      X_QUOTE_HEADER,
      '引用正文：两张引用图跟着引用块走。',
      'QuoteA',
      'QuoteB',
    ]);
    const quoteAt = article.markdown.indexOf(X_QUOTE_HEADER);
    expect(quoteAt).toBeGreaterThan(0);
    const beforeQuote = article.markdown.slice(0, quoteAt);
    const quoteBlock = article.markdown.slice(quoteAt);
    expect(beforeQuote).toContain(X_QUOTE_MAIN_IMAGES[0]);
    expect(beforeQuote).toContain(X_QUOTE_MAIN_IMAGES[1]);
    expect(beforeQuote).not.toContain('QuoteA');
    expect(beforeQuote).not.toContain('QuoteB');
    expect(quoteBlock).toContain(`> ![引用图A](${X_QUOTE_QUOTED_IMAGES[0]})`);
    expect(quoteBlock).toContain(`> ![引用图B](${X_QUOTE_QUOTED_IMAGES[1]})`);
    expect(quoteBlock).not.toContain('MainA');
    expect(quoteBlock).not.toContain('MainB');
    expectAbsent(article.markdown, [
      ...X_CHROME_TOKENS,
      'quote_avatar',
      'main_avatar',
      '网友评论不应进入引用或正文',
    ]);
    expect(article.cover).toBe(X_QUOTE_MAIN_IMAGES[0]);
    expect(article.inlineImages).toEqual([...X_QUOTE_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(httpImageSources(snapshot)).toEqual([...X_QUOTE_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    const parsed = new DOMParser().parseFromString(snapshot, 'text/html');
    const quote = parsed.querySelector('[data-testid="quoteTweet"]');
    expect(quote).not.toBeNull();
    expect(quote?.textContent ?? '').toContain('引用正文：两张引用图跟着引用块走。');
    expect(quote?.textContent ?? '').not.toContain('主帖正文');
    const quoteImages = Array.from(quote?.querySelectorAll('img') ?? []).map(
      (img) => img.getAttribute('src') ?? '',
    );
    const mainImages = Array.from(parsed.querySelectorAll('img'))
      .filter((img) => !img.closest('[data-testid="quoteTweet"]'))
      .map((img) => img.getAttribute('src') ?? '');
    expect(mainImages).toEqual([...X_QUOTE_MAIN_IMAGES]);
    expect(quoteImages).toEqual([...X_QUOTE_QUOTED_IMAGES]);
    expectAbsent(snapshot, [
      ...X_CHROME_TOKENS,
      'quote_avatar',
      'main_avatar',
      '网友评论不应进入引用或正文',
    ]);

    const payload = buildPayload(article, X_QUOTE_URL, X_QUOTE_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: X_QUOTE_URL,
      title: X_QUOTE_TEXT,
      author: X_QUOTE_AUTHOR,
      published_at: X_QUOTE_PUBLISHED,
    });
    expect(payload.images.map((image) => image.url)).toEqual([...X_QUOTE_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
    ]);
  });
});

describe('X 剪藏质量：长文章', () => {
  it('元数据 title 与可见唯一 h1 分离、正文不重复标题，代码缩进、行内图与引用图按原位还原', async () => {
    const article = expectArticle(
      await extractXLive(buildXArticleLongformPage(), X_ARTICLE_URL),
    );

    expect(article.title).toBe(X_ARTICLE_TITLE);
    expect(article.author).toBe('Alice (@alice)');
    expect(article.published_at).toBe(X_ARTICLE_PUBLISHED);
    expect(article.site).toBe('x.com');
    expect(article.xMeta).toMatchObject({ kind: 'article', count: 1, truncated: false });

    const markdown = article.markdown;
    // 元信息由阅读器头部展示，正文从封面起，不重复合成作者行。
    expect(markdown).toMatch(/^<!--fullfold-x-article-->/);
    expect(markdown).not.toContain('作者：Alice (@alice)');
    const coverAt = markdown.indexOf(`![](${X_ARTICLE_COVER})`);
    expect(coverAt).toBeGreaterThan(0);
    expect(coverAt).toBeLessThan(markdown.indexOf('开篇段落：把长文章完整收进本地。'));
    expect(markdownImageTargets(markdown)).toEqual([
      X_ARTICLE_COVER,
      ...X_ARTICLE_IMAGES,
    ]);
    expect(markdown).toContain(X_ARTICLE_CODE);
    expect(markdown).toContain('pbs.twimg.com/media/NotAnImage?format=jpg');
    expect(markdown).toContain('## 一、保留结构');
    expect(markdown).toContain('- 列表项一：标题只出现一次');
    expect(markdown).toContain(X_ARTICLE_QUOTE_HEADER);
    expect(markdown).toContain('> ![引用图](');
    expectOrder(markdown, [
      '开篇段落：把长文章完整收进本地。',
      '## 一、保留结构',
      '- 列表项一：标题只出现一次',
      '```bash',
      'pbs.twimg.com/media/NotAnImage?format=jpg',
      'InnerA',
      'InnerB',
      X_ARTICLE_QUOTE_HEADER,
      '文内引用的观点：保留引用块。',
      'QuotePost',
    ]);
    expectAbsent(markdown, [
      `# ${X_ARTICLE_TITLE}`,
      'Copy',
      'window.evil',
      'article_avatar',
      'quote_avatar',
      'X 顶栏导航',
      '侧栏推荐内容',
      '评论区噪音',
      '登录 X',
    ]);

    expect(article.cover).toBe(X_ARTICLE_COVER);
    expect(article.inlineImages).toHaveLength(X_ARTICLE_SNAPSHOT_IMAGES.length);
    for (const url of X_ARTICLE_SNAPSHOT_IMAGES) expect(article.inlineImages).toContain(url);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot).toContain('twitterArticleReadView');
    expect(snapshot).toContain('fullfold search "sample query" --limit 5');
    expect(snapshot).toContain('  echo "  keep indent"');
    expect(snapshot).not.toContain('<script');
    expectAbsent(snapshot, [
      'window.evil',
      'article_avatar',
      'quote_avatar',
      'X 顶栏导航',
      '侧栏推荐内容',
      '评论区噪音',
      '登录 X',
    ]);
    const parsed = new DOMParser().parseFromString(snapshot, 'text/html');
    // 元数据 title（article.title / 载荷 source.title）与用户可见标题分开断言：
    // 可见标题只能是正文里唯一的 h1；<head><title> 不参与可见 h1 计数，正文也不重复标题。
    const visibleH1 = Array.from(parsed.querySelectorAll('h1'));
    expect(visibleH1).toHaveLength(1);
    expect(visibleH1[0]?.textContent?.trim()).toBe(X_ARTICLE_TITLE);
    expect((parsed.body.textContent ?? '').split(X_ARTICLE_TITLE)).toHaveLength(2);
    expect(httpImageSources(snapshot)).toEqual([...X_ARTICLE_SNAPSHOT_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    const articleQuote = parsed.querySelector('[data-testid="quoteTweet"]');
    expect(articleQuote).not.toBeNull();
    expect(articleQuote?.closest('.fullfold-snapshot__body, main, body')).not.toBeNull();
    expect(articleQuote?.textContent ?? '').toContain('文内引用的观点：保留引用块。');
    expect(articleQuote?.textContent ?? '').not.toContain('InnerA');
    const articleQuoteImages = Array.from(articleQuote?.querySelectorAll('img') ?? []).map(
      (img) => img.getAttribute('src') ?? '',
    );
    expect(articleQuoteImages).toEqual([X_ARTICLE_IMAGES[2]]);
    const articleImagesOutsideQuote = Array.from(parsed.querySelectorAll('img'))
      .filter((img) => !img.closest('[data-testid="quoteTweet"]'))
      .map((img) => img.getAttribute('src') ?? '');
    expect(articleImagesOutsideQuote).toEqual([
      X_ARTICLE_COVER,
      X_ARTICLE_IMAGES[0],
      X_ARTICLE_IMAGES[1],
    ]);

    const payload = buildPayload(article, X_ARTICLE_URL, X_ARTICLE_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: X_ARTICLE_URL,
      title: X_ARTICLE_TITLE,
      site: 'x.com',
      author: 'Alice (@alice)',
      published_at: X_ARTICLE_PUBLISHED,
    });
    expect(payload.article.markdown).toBe(markdown);
    expect(payload.article.html).toBe(snapshot);
    expect(payload.images.map((image) => image.url)).toEqual([...X_ARTICLE_SNAPSHOT_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
    ]);
  });
});

describe('X 剪藏质量：已知产品缺口（长文章快照 Copy 噪音）', () => {
  it('[已知产品缺口] 快照不应保留代码块内 role=button 的 Copy 按钮文本（修复后此用例应转绿）', async () => {
    const article = expectArticle(
      await extractXLive(buildXArticleLongformPage(), X_ARTICLE_URL),
    );
    const markdown = article.markdown;
    // 正文 Markdown 已剔除 Copy；这里独立锁定快照仍泄漏按钮文案的可重复失败场景，供生产提取批次修复后验收。
    expectAbsent(markdown, ['Copy']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).not.toMatch(
      /<span[^>]*role=["']button["'][^>]*>\s*Copy\s*<\/span>/i,
    );
  });
});

describe('X 剪藏质量：新版 xds-layout focal 详情页', () => {
  it('无 role=article 的主帖、同作者续帖、引用与侧栏去噪在 Markdown/快照/载荷中一致', async () => {
    const article = expectArticle(
      await extractXLive(buildXNewLayoutFocalPage(), X_NEW_FOCAL_URL),
    );
    const focalPublished = new Date(2026, 11, 20, 13, 47, 0, 0).toISOString();

    expect(article.title).toContain('新版详情页正文');
    expect(article.author).toBe(X_NEW_FOCAL_AUTHOR);
    expect(article.published_at).toBe(focalPublished);
    expect(article.xMeta).toMatchObject({
      kind: 'thread',
      count: 2,
      truncated: false,
      handle: '@alice',
    });
    expect(article.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/1/alice_avatar.jpg');

    const markdown = article.markdown;
    expect(markdown).toContain(X_NEW_FOCAL_TEXT_MARKER);
    expect(markdown).toContain('**1 / 2**');
    expect(markdown).toContain('**2 / 2**');
    expect(markdown).toContain(X_NEW_FOCAL_QUOTE_HEADER);
    expect(markdown).toContain('引用正文：只属于引用块。');
    expect(markdown).toContain('同作者续帖：只属于续帖的正文。');
    expect(markdownImageTargets(markdown)).toEqual([...X_NEW_FOCAL_IMAGES]);
    expectOrder(markdown, [
      '新版详情页正文',
      X_NEW_FOCAL_MAIN_IMAGES[0],
      X_NEW_FOCAL_MAIN_IMAGES[1],
      X_NEW_FOCAL_QUOTE_HEADER,
      '引用正文：只属于引用块。',
      X_NEW_FOCAL_QUOTE_IMAGE,
      '**2 / 2**',
      '同作者续帖：只属于续帖的正文。',
      X_NEW_FOCAL_REPLY_IMAGE,
    ]);
    expectAbsent(markdown, [
      ...X_NEW_FOCAL_FORBIDDEN,
      'profile_images',
      'Promoted',
      'Bob liked this',
      'Replying to',
      'Show translation',
    ]);

    expect(article.cover).toBe(X_NEW_FOCAL_IMAGES[0]);
    expect(article.inlineImages).toEqual([...X_NEW_FOCAL_IMAGES]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell="1"');
    expect(snapshot.match(/data-fullfold-tweet-index="/g) ?? []).toHaveLength(2);
    expect(snapshot).toContain('data-fullfold-tweet-index="1"');
    expect(snapshot).toContain('data-fullfold-tweet-index="2"');
    expect(snapshot).toContain('新版详情页正文');
    expect(snapshot).toContain('引用正文：只属于引用块。');
    expect(snapshot).toContain('同作者续帖：只属于续帖的正文。');
    expect(httpImageSources(snapshot)).toEqual([...X_NEW_FOCAL_IMAGES]);
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshot, [
      ...X_NEW_FOCAL_FORBIDDEN,
      ...X_CHROME_TOKENS,
      'profile_images',
      'Replying to',
      'Show translation',
    ]);
    const parsed = new DOMParser().parseFromString(snapshot, 'text/html');
    expect(parsed.querySelector('[id="id__main-counts"]')).toBeNull();
    expect(parsed.querySelector('[id="id__reply-counts"]')).toBeNull();

    const payload = buildPayload(article, X_NEW_FOCAL_URL, X_NEW_FOCAL_PAGE_TITLE);
    expect(payload.source).toMatchObject({
      url: X_NEW_FOCAL_URL,
      author: X_NEW_FOCAL_AUTHOR,
      published_at: focalPublished,
    });
    expect(payload.article.markdown).toBe(markdown);
    expect(payload.article.html).toBe(snapshot);
    expect(payload.images.map((image) => image.url)).toEqual([...X_NEW_FOCAL_IMAGES]);
    expect(payload.images.map((image) => image.role)).toEqual([
      'cover',
      'inline',
      'inline',
      'inline',
    ]);
  });
});
