// @vitest-environment jsdom
/**
 * 高频站话题/标签与作者信息落盘（v0.1.9）：
 * X #hashtag、小红书 #话题、知乎 / B 站 / 公众号 / 少数派标签，
 * 统一进入 Markdown 文本与快照微胶囊，且不把评论、推荐流混入正文。
 */
import { afterEach, describe, expect, it } from 'vitest';
import {
  extractArticleFromLiveDocumentAsync,
  type ExtractedArticle,
} from '../src/lib/article';
import { zhihuSiteAdapter } from '../src/lib/sites/zhihu';
import { renderBiliArticle } from '../src/lib/sites/bilibili';
import { wechatSiteAdapter } from '../src/lib/sites/wechat';
import { sspaiSiteAdapter } from '../src/lib/sites/sspai';
import { extractXhs, loadPage } from './capture-quality/helpers';
import {
  XHS_SINGLE_CLEAN_DESC,
  XHS_SINGLE_TITLE,
  XHS_SINGLE_URL,
  buildXhsSingleMainWorld,
  buildXhsSinglePage,
} from './capture-quality/xhs-fixtures';
import { buildBilibiliOpusPage } from './capture-quality/multisite-fixtures';
import { buildZhihuColumnPage } from './capture-quality/multisite2-fixtures';

afterEach(() => {
  document.head.innerHTML = '';
  document.body.innerHTML = '';
});

function tagTokens(markdown: string): string[] {
  return Array.from(markdown.matchAll(/(?:^|\s)(#[^\s#]+)/g), (match) => match[1] ?? '');
}

describe('X #hashtag', () => {
  it('推文内 #hashtag 保留并收敛为文末话题行，作者/日期与快照微胶囊同步落盘', async () => {
    const html = `<!doctype html><html><head><meta charset="utf-8"><title>示例推文 / X</title></head><body>
      <header role="banner">X 顶栏导航</header>
      <main>
        <article data-testid="tweet">
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/9001"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
          <div data-testid="tweetText">示例推文正文，带 <a href="/hashtag/rust">#rust</a> 与 <a href="/search?q=%23WebDev">#WebDev</a> 两个话题。</div>
        </article>
        <article data-testid="tweet">
          <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
          <div data-testid="tweetText">网友评论不应进入正文</div>
        </article>
      </main>
      <div data-testid="loginButton">登录 X</div>
    </body></html>`;
    const doc = loadPage(html);
    const windowObj = {
      location: { href: 'https://x.com/alice/status/9001' },
      getSelection: () => window.getSelection(),
      scrollY: 0,
      scrollTo: () => undefined,
      innerHeight: 800,
    } as unknown as Window;
    const result = await extractArticleFromLiveDocumentAsync(doc, windowObj, { expandThread: false });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    const md = article.markdown;
    expect(md).toContain('示例推文正文');
    expect(md).toContain('作者：Alice (@alice)');
    // 日期统一为年月日；元信息行位于标题下方、正文之前，而不是追加到文末。
    expect(md).toContain('发布：2026-12-06');
    expect(md).not.toContain('2026-12-06T09:00:00Z');
    expect(md.indexOf('作者：Alice (@alice)')).toBeLessThan(md.indexOf('示例推文正文'));
    // 原推内联 #hashtag 收敛为文末唯一话题行，不再重复两遍。
    expect(md).not.toContain('[#rust]');
    expect(md.match(/#rust/g) ?? []).toHaveLength(1);
    expect(md.match(/#WebDev/g) ?? []).toHaveLength(1);
    expect(md.trimEnd().endsWith('#rust #WebDev')).toBe(true);
    expect(article.author).toBe('Alice (@alice)');
    expect(md).not.toContain('网友评论不应进入正文');
    expect(md).not.toContain('X 顶栏导航');

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('#rust');
    expect(snapshot).toContain('#WebDev');
    expect(snapshot).not.toContain('fullfold-tag-pills');
    expect(snapshot).not.toContain('网友评论不应进入正文');
  });
});

describe('小红书 #话题', () => {
  it('文末 #话题 保留淡色胶囊，作者与发布日期同时落盘 Markdown 与快照', async () => {
    const article = await extractXhs(
      buildXhsSinglePage(),
      XHS_SINGLE_URL,
      buildXhsSingleMainWorld(),
    ).then((result) => {
      expect(result.ok).toBe(true);
      if (!result.ok) throw new Error(result.error);
      return result.article as ExtractedArticle;
    });
    const md = article.markdown;
    expect(article.title).toBe(XHS_SINGLE_TITLE);
    expect(md).toContain(XHS_SINGLE_CLEAN_DESC.split('\n')[0]!);
    expect(md).toContain('作者：Alice');
    expect(md).toContain('发布：2024-09-06');
    expect(md.trimEnd().endsWith('#散步')).toBe(true);
    expect(tagTokens(md)).toContain('#散步');
    expect(md).not.toContain('评论区噪音');

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-source-info="1"');
    expect(snapshot).toContain('note-tags');
    expect(snapshot).toContain('#散步');
    expect(snapshot).toContain('border-radius:999px');
    expect(snapshot).not.toContain('评论区噪音');
  });
});

describe('知乎 / B 站 / 公众号 / 少数派标签', () => {
  it('知乎话题进入文末 #话题 与快照微胶囊，评论与推荐流不混入', async () => {
    const html = `<!doctype html><html lang="zh"><head><meta charset="utf-8">
      <title>示例问题标题 - 知乎</title>
      <meta itemprop="name" content="示例问题标题">
    </head><body>
      <h1 class="QuestionHeader-title">示例问题标题</h1>
      <div class="QuestionHeader-topics">
        <a class="TopicLink" href="/topic/1">示例话题</a>
        <a class="TopicLink" href="/topic/2">另一话题</a>
      </div>
      <div class="QuestionRichText"><div class="RichText"><p>示例问题描述内容。</p></div></div>
      <div class="List-item AnswerItem" itemid="987654321">
        <div class="AuthorInfo"><span class="AuthorInfo-name">alice</span></div>
        <div class="ContentItem-time">发布于 2026-12-01 12:00</div>
        <div class="RichText ztext">
          <p>示例回答正文内容，足够稳定以便提取与验证。</p>
        </div>
        <div class="ContentItem-actions">赞同 12 · 评论 3</div>
      </div>
      <div class="Comments-container"><div class="Comment">评论噪音不应读取</div></div>
      <div class="Recommendations"><div class="Recommendation">推荐噪音不应读取</div></div>
    </body></html>`;
    const doc = loadPage(html);
    const result = await zhihuSiteAdapter.extractArticle(
      doc,
      window,
      'https://www.zhihu.com/question/123456789',
      {},
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：alice');
    expect(md).toContain('发布：2026-12-01');
    expect(md.trimEnd().endsWith('#示例话题 #另一话题')).toBe(true);
    expect(md).not.toContain('评论噪音不应读取');
    expect(md).not.toContain('推荐噪音不应读取');
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain('fullfold-tag-pills');
    expect(snapshot).toContain('#示例话题');
    expect(snapshot).toContain('#另一话题');
    expect(snapshot).not.toContain('评论噪音不应读取');
  });

  it('知乎专栏元信息只保留一处落盘排版：标题下元信息含专栏/作者/日期，文末话题只出现一次', async () => {
    const doc = loadPage(buildZhihuColumnPage());
    const result = await zhihuSiteAdapter.extractArticle(
      doc,
      window,
      'https://zhuanlan.zhihu.com/p/123456789',
      {},
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：alice');
    expect(md).toContain('专栏：示例专栏');
    expect(md).toContain('发布：2026-12-02');
    // 不再同时输出旧的引用块元信息（> 作者 / > 专栏 / > 话题）。
    expect(md).not.toContain('> 作者：');
    expect(md).not.toContain('> 专栏：');
    expect(md).not.toContain('> 话题：');
    expect(md).not.toContain('话题：剪藏工具');
    expect(md.match(/#剪藏工具/g) ?? []).toHaveLength(1);
    expect(md.match(/#知识管理/g) ?? []).toHaveLength(1);
    expect(md.trimEnd().endsWith('#剪藏工具 #知识管理')).toBe(true);
    expect(md.indexOf('作者：alice')).toBeLessThan(md.indexOf('专栏第一段正文内容'));
    expect(md).not.toContain('无关推荐流内容');
    expect(md).not.toContain('评论区噪音');
  });

  it('B 站 opus 话题进入文末 #话题、作者与日期落盘，版权条与弹窗仍隔离', () => {
    const html = buildBilibiliOpusPage();
    document.open();
    document.write(html);
    document.close();
    const result = renderBiliArticle(
      document,
      'https://www.bilibili.com/opus/7000000000000000001',
      'opus',
      null,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：alice');
    expect(md).toContain('发布：2026-12-06');
    expect(md.trimEnd().endsWith('#示例话题')).toBe(true);
    expect(md).toContain('示例 opus 正文段落。');
    expect(md).not.toContain('示例 opus 标题');
    expect(md).not.toContain('本文为我原创');
    expect(md).not.toContain('example-coin');
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain('fullfold-tag-pills');
    expect(snapshot).toContain('#示例话题');
  });

  it('公众号长文 #js_tags 标签进入文末 #话题 与快照微胶囊，广告与评论继续隔离', async () => {
    const html = `<!doctype html><html lang="zh"><head><meta charset="utf-8">
      <title>公众号示例标题 - 微信公众平台</title>
      <meta property="og:title" content="公众号示例标题">
      <meta name="author" content="张三">
      <meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_png/example/0?wx_fmt=png">
    </head><body>
      <div id="img-content"><div id="js_article">
        <div class="rich_media_meta_list">
          <span id="js_name">测试公众号</span>
          <a id="js_author_name">张三</a>
          <em id="publish_time">2026-12-01 10:20</em>
        </div>
        <div id="js_tags" class="article-tags">
          <a class="js_tag" href="#">#示例标签</a>
          <a class="js_tag" href="#">#深度阅读</a>
        </div>
        <div id="js_content">
          <p>第一段公众号示例正文。</p>
          <p>第二段公众号示例正文，继续补充足够长度确保提取稳定。</p>
        </div>
      </div></div>
      <div id="js_bottom_ad_area">广告区</div>
      <div id="js_cmt_container">留言区</div>
    </body></html>`;
    document.open();
    document.write(html);
    document.close();
    const result = await wechatSiteAdapter.extractArticle(
      document,
      window,
      'https://mp.weixin.qq.com/s/exampleArticleToken',
      {},
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：张三');
    expect(md).toContain('发布：2026-12-01');
    expect(md.trimEnd().endsWith('#示例标签 #深度阅读')).toBe(true);
    expect(md).not.toContain('广告区');
    expect(md).not.toContain('留言区');
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-source-info="1"');
    expect(snapshot).toContain('fullfold-tag-pills');
    expect(snapshot).toContain('#示例标签');
    expect(snapshot).not.toContain('广告区');
    expect(snapshot).not.toContain('留言区');
  });

  it('少数派标签链接进入文末 #话题 与快照微胶囊，评论与延伸阅读仍隔离', async () => {
    const html = `<!doctype html><html lang="zh"><head><meta charset="utf-8">
      <title>少数派示例文章 - 少数派</title>
      <script type="application/ld+json">{"@type":"Article","datePublished":"2026-12-01T08:00:00+08:00"}</script>
    </head><body>
      <div class="article__header">
        <h1 id="article-title">少数派示例文章</h1>
        <div class="ss__user__nickname"><span>alice</span></div>
        <div class="article__main__tags">
          <a class="article__main__tag" href="/tag/1">示例标签</a>
          <a class="article__main__tag" href="/tag/2">深度阅读</a>
        </div>
      </div>
      <div class="article-body">
        <div class="article__main__wrapper">
          <div class="article__main__content">
            <p>第一段少数派示例正文。</p>
            <p>第二段继续补充正文长度，确保正文提取稳定。</p>
          </div>
        </div>
        <div class="comments__feed">示例评论内容</div>
        <div class="related__read__wrapper">另一篇示例文章</div>
      </div>
    </body></html>`;
    const doc = loadPage(html);
    const result = await sspaiSiteAdapter.extractArticle(doc, window, 'https://sspai.com/post/900001', {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：alice');
    expect(md).toContain('发布：2026-12-01');
    expect(md.trimEnd().endsWith('#示例标签 #深度阅读')).toBe(true);
    expect(md).not.toContain('示例评论内容');
    expect(md).not.toContain('另一篇示例文章');
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain('fullfold-tag-pills');
    expect(snapshot).toContain('#示例标签');
    expect(snapshot).not.toContain('comments__feed');
  });
});
