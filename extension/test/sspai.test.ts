// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import { isSspaiArticleUrl, sspaiImageUrl, sspaiSiteAdapter } from '../src/lib/sites/sspai';

const ARTICLE_URL = 'https://sspai.com/post/123456';

function articleFixture(): string {
  return `
    <div class="ss__custom__header__wrapper"><a href="/">首页</a><a href="/matrix">Matrix</a></div>
    <div id="app" class="app_post">
      <div class="article__header">
        <h1 id="article-title" class="article__header__title">示例文章：冬季穿衣的分层思路</h1>
        <img class="article__header__badge" src="https://cdn-static.sspai.com/ui/badge/author_180x180.png" alt="作者">
        <div class="ss__user__nickname__wrapper nickname"><div class="ss__user__nickname"><span>alice</span></div></div>
      </div>
      <div class="article-body">
        <div class="article__update__wrapper">
          <a href="#update-0" class="article__update__item">示例更新条目：补充了更低温度的场景</a>
        </div>
        <div class="article__main__wrapper">
          <div class="article__main__content wangEditor-txt">
            <p>入冬以后天气转凉，出门穿搭开始需要考虑保暖与排汗的平衡。</p>
            <h2 id="ss-hId-1">保暖原理</h2>
            <p>身体的热量主要通过传导、辐射与对流三种方式流失。</p>
            <figure class="image ss-img-wrapper">
              <img src="https://cdnfile.sspai.com/2024/11/06/article/example-cover.jpeg?imageView2/2/w/1120/q/90/interlace/1/ignore-error/1/format/webp" data-original="https://cdnfile.sspai.com/2024/11/06/article/example-cover.jpeg?imageView2/2/format/webp" alt="">
            </figure>
            <h3>内层材质</h3>
            <p>内层负责排汗，保持皮肤干燥。</p>
          </div>
        </div>
      </div>
      <div class="related__read__wrapper"><h2>延伸阅读</h2><a href="/post/1">另一篇文章</a></div>
      <div class="comments__feed"><div class="comments__feed__main">示例评论内容</div></div>
    </div>
    <div class="ss__custom__footer__wrapper">版权所有示例站</div>
    <div class="app_toolbar">联系客服</div>`;
}

const CONTENT_IMAGE =
  'https://cdnfile.sspai.com/2024/11/06/article/example-cover.jpeg?imageView2/2/w/1120/q/90/interlace/1/ignore-error/1/format/webp';

describe('少数派适配', () => {
  beforeEach(() => {
    document.head.innerHTML = `
      <title>示例文章：冬季穿衣的分层思路 - 少数派</title>
      <script type="application/ld+json">{"@context":"https://schema.org","@type":"Article","headline":"示例文章","datePublished":"2024-11-07T03:30:00.000Z"}</script>`;
    document.body.innerHTML = '';
  });

  it('只接管 /post/<id> 文章页，首页与矩阵列表回退通用路径', () => {
    expect(isSspaiArticleUrl(ARTICLE_URL)).toBe(true);
    expect(isSspaiArticleUrl('https://sspai.com/post/123456/')).toBe(true);
    expect(isSspaiArticleUrl('https://sspai.com/')).toBe(false);
    expect(isSspaiArticleUrl('https://sspai.com/matrix')).toBe(false);
    expect(isSspaiArticleUrl('https://sspai.com/series/1')).toBe(false);
    expect(isSspaiArticleUrl('https://evil-sspai.com/post/1')).toBe(false);
    expect(findAdapter(ARTICLE_URL)?.id).toBe('sspai');
    expect(findAdapter('https://sspai.com/matrix')).toBeNull();
  });

  it('图片取 src 高清版，未加载时回退 data-original', () => {
    document.body.innerHTML = `<figure><img id="loaded" src="${CONTENT_IMAGE}" data-original="https://cdnfile.sspai.com/example-original.jpeg"></figure>`;
    expect(sspaiImageUrl(document.querySelector('#loaded')!, ARTICLE_URL)).toBe(CONTENT_IMAGE);
    document.body.innerHTML = `<figure><img id="lazy" src="data:image/svg+xml;base64,AA" data-original="https://cdnfile.sspai.com/2024/11/06/article/example-lazy.jpeg?imageView2/2/format/webp"></figure>`;
    expect(sspaiImageUrl(document.querySelector('#lazy')!, ARTICLE_URL)).toBe(
      'https://cdnfile.sspai.com/2024/11/06/article/example-lazy.jpeg?imageView2/2/format/webp',
    );
  });

  it('正文顺序、元数据与噪音剔除：更新目录/延伸阅读/评论区都不进 Markdown', async () => {
    document.body.innerHTML = articleFixture();
    const probe = sspaiSiteAdapter.probe(document, ARTICLE_URL);
    expect(probe?.badgeText).toBe('已识别：少数派文章');
    expect(probe?.imageCountHint).toBe(1);

    const result = await sspaiSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    expect(article.title).toBe('示例文章：冬季穿衣的分层思路');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2024-11-07');
    expect(article.site).toBe('sspai.com');
    expect(article.sourceUrl).toBe(ARTICLE_URL);
    // 站点 UI 徽章（article__header__badge）绝不误抓为作者头像
    expect(article.authorAvatarUrl).toBeUndefined();
    // 标题 + 段落/标题/图片/段落的文档顺序
    const intro = article.markdown.indexOf('入冬以后天气转凉');
    const h2 = article.markdown.indexOf('## 保暖原理');
    const image = article.markdown.indexOf(CONTENT_IMAGE);
    const h3 = article.markdown.indexOf('### 内层材质');
    const tail = article.markdown.indexOf('内层负责排汗');
    expect(intro).toBeGreaterThanOrEqual(0);
    expect(h2).toBeGreaterThan(intro);
    expect(image).toBeGreaterThan(h2);
    expect(h3).toBeGreaterThan(image);
    expect(tail).toBeGreaterThan(h3);
    expect(article.markdown).not.toContain('示例更新条目');
    expect(article.markdown).not.toContain('示例评论内容');
    expect(article.markdown).not.toContain('另一篇文章');
    expect(article.inlineImages).toEqual([CONTENT_IMAGE]);
    // 站点 UI 资源图（cdn-static logo/徽章）不进图片清单
    expect(article.inlineImages.some((url) => url.includes('cdn-static.sspai.com'))).toBe(false);
    expect(article.snapshotHtml).not.toContain('cdn-static.sspai.com');

    // 快照保留正文与图片，导航/延伸阅读/评论区/工具条整段剔除
    expect(article.snapshotHtml).toContain(CONTENT_IMAGE);
    expect(article.snapshotHtml).toContain('入冬以后天气转凉');
    expect(article.snapshotHtml).not.toContain('comments__feed');
    expect(article.snapshotHtml).not.toContain('示例评论内容');
    expect(article.snapshotHtml).not.toContain('related__read__wrapper');
    expect(article.snapshotHtml).not.toContain('ss__custom__header__wrapper');
    expect(article.snapshotHtml).not.toContain('app_toolbar');

    const collected = await sspaiSiteAdapter.collectImages?.(document, window, ARTICLE_URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual([CONTENT_IMAGE]);
    expect(collected?.author).toBe('alice');
  });

  it('作者头像优先取 .ss__user__avatar img，不误取站点 UI 徽章', async () => {
    document.head.innerHTML =
      '<script type="application/ld+json">{"@type":"Article","datePublished":"2024-11-07T08:00:00+08:00"}</script>';
    document.body.innerHTML = articleFixture().replace(
      '<div class="ss__user__nickname__wrapper',
      '<div class="ss__user__avatar"><img src="https://cdnfile.sspai.com/avatar/alice.png" alt="alice"></div><div class="ss__user__nickname__wrapper',
    );
    const result = await sspaiSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.authorAvatarUrl).toBe('https://cdnfile.sspai.com/avatar/alice.png');
  });
});

describe('少数派真页回归（头像节点形态 / 充电卡片噪音）', () => {
  it('现网 img.ss__user__avatar 直接作为头像节点也能提取', async () => {
    document.head.innerHTML =
      '<script type="application/ld+json">{"@type":"Article","datePublished":"2026-12-19T08:00:00+08:00"}</script>';
    document.body.innerHTML = articleFixture().replace(
      '<div class="ss__user__nickname__wrapper',
      '<img class="ss__user__avatar" src="https://cdnfile.sspai.com/article/alice.jpeg?imageMogr2/thumbnail/!100x100r" alt="alice"><div class="ss__user__nickname__wrapper',
    );
    const result = await sspaiSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.authorAvatarUrl).toBe(
      'https://cdnfile.sspai.com/article/alice.jpeg?imageMogr2/thumbnail/!100x100r',
    );
  });

  it('文末充电卡片头像不进入快照与下载清单', async () => {
    document.head.innerHTML =
      '<script type="application/ld+json">{"@type":"Article","datePublished":"2026-12-19T08:00:00+08:00"}</script>';
    document.body.innerHTML = articleFixture().replace(
      '</div></article>',
      '</div><div class="article__charge__card"><div class="article__charge__card__users"><img class="article__charge__card__avatar" src="https://cdnfile.sspai.com/article/supporter-avatar.jpeg"></div></div></article>',
    );
    const result = await sspaiSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.inlineImages.some((url) => url.includes('supporter-avatar'))).toBe(false);
    expect(result.article.snapshotHtml ?? '').not.toContain('article__charge__card');
    expect(result.article.snapshotHtml ?? '').not.toContain('supporter-avatar');
  });
});
