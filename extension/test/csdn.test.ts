// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  csdnImageUrl,
  csdnSiteAdapter,
  isCsdnArticleUrl,
  isCsdnUiImage,
  normalizeCsdnCodeBlock,
  normalizeCsdnContentStructure,
} from '../src/lib/sites/csdn';

const ARTICLE_URL = 'https://blog.csdn.net/alice/article/details/123456789';
const CONTENT_IMAGE = 'https://i-blog.csdnimg.cn/direct/0000000000000000000000000000abcd.png';

function articleFixture(): string {
  return `
    <div id="csdn-toolbar"><a href="/">示例站首页</a> 登录</div>
    <article>
      <h1 class="title-article" id="articleContentId">示例文章：CSV 读写的两个参数</h1>
      <div class="article-info-box simple-article-info">
        <div class="simple-author-row"><div class="simple-author-main">
          <a class="simple-author-profile" href="https://example.blog.csdn.net">
            <span class="simple-author-avatar-wrap"><img class="simple-author-avatar" src="https://i-avatar.csdnimg.cn/example-avatar.jpg!1" alt="alice"></span>
            <span class="simple-author-name" id="uid" title="alice">alice</span>
          </a>
        </div></div>
        <span class="simple-meta-entry simple-meta-text blog-postTime" data-time="2026-12-03 14:09:33" data-time-only="true">2026-12-03 14:09:33</span>
      </div>
      <div id="content_views" class="markdown_views">
        <p>CSV 是常见的数据交换格式，这里是一段示例说明。</p>
        <h3>一、csv 模块基础</h3>
        <pre data-index="0" class="new-version hljs set-code-hide" name="code"><code class="hljs language-python"><ol class="hljs-ln" style="width:100%"><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="1"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">import</span> csv</div></div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="2"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"> </div></div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="3"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">with</span> open(<span class="hljs-string">"example.csv"</span>) <span class="hljs-keyword">as</span> f:</div></div></li></ol><div class="hide-preCode-bt" style="display: block;"><img class="look-more-preCode contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png" alt=""></div></code></pre>
        <div class="hide-preCode-box" style="display: block;"></div>
        <p><img src="${CONTENT_IMAGE}" alt="" width="1400" height="780"></p>
        <h3>二、编码参数</h3>
        <p>用 utf-8-sig 保存可以解决乱码。</p>
      </div>
      <div class="recommend-box insert-baidu-box"><div class="recommend-item-box">推荐文章示例</div></div>
      <div class="comment-box comment-box-new2"><div class="comment-content">示例评论内容</div></div>
      <div class="article-header-badge column-badge"><img class="badge-icon" src="https://i-blog.csdnimg.cn/direct/1111111111111111111111111111beef.png?x-oss-process=image/resize,m_fixed,h_224,w_224" alt=""></div>
      <img src="https://csdnimg.cn/identity/blog7.png" alt="">
    </article>
    <div class="blog_container_aside">侧栏示例内容</div>
    <div class="csdn-side-toolbar">工具栏示例</div>
    <div class="blog-footer-bottom">示例站页脚</div>`;
}

describe('CSDN 适配', () => {
  beforeEach(() => {
    document.head.innerHTML = `
      <title>示例文章：CSV 读写的两个参数-CSDN博客</title>
      <link rel="canonical" href="${ARTICLE_URL}">`;
    document.body.innerHTML = '';
  });

  it('只接管 blog.csdn.net 的文章详情页，列表/下载/移动站回退通用路径', () => {
    expect(isCsdnArticleUrl(ARTICLE_URL)).toBe(true);
    expect(isCsdnArticleUrl('https://blog.csdn.net/alice/article/details/123456789?spm=1001.2014.3001.5501')).toBe(true);
    expect(isCsdnArticleUrl('https://blog.csdn.net/')).toBe(false);
    expect(isCsdnArticleUrl('https://blog.csdn.net/alice/article/list/1')).toBe(false);
    expect(isCsdnArticleUrl('https://blog.csdn.net/alice/category_1.html')).toBe(false);
    expect(isCsdnArticleUrl('https://download.csdn.net/download/a/1')).toBe(false);
    expect(isCsdnArticleUrl('https://m.blog.csdn.net/article/details/1')).toBe(false);
    expect(isCsdnArticleUrl('https://evil-csdn.net/a/article/details/1')).toBe(false);
    expect(findAdapter(ARTICLE_URL)?.id).toBe('csdn');
    expect(findAdapter('https://blog.csdn.net/alice/article/list/1')).toBeNull();
  });

  it('代码块按行重建：行号列不再与代码粘连，展开按钮与图标图剔除', () => {
    document.body.innerHTML = `
      <pre id="pre"><code class="hljs language-python"><ol class="hljs-ln"><li><div class="hljs-ln-numbers"><div class="hljs-ln-n" data-line-number="1"></div></div><div class="hljs-ln-code">import csv</div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-n" data-line-number="2"></div></div><div class="hljs-ln-code">with open("example.csv") as f:</div></li></ol><div class="hide-preCode-bt"><img class="look-more-preCode contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png"></div></code></pre>`;
    const pre = document.querySelector('#pre')!;
    normalizeCsdnCodeBlock(pre);
    const code = pre.querySelector('code')!;
    expect(code.className).toBe('hljs language-python');
    expect(code.textContent).toBe('import csv\nwith open("example.csv") as f:');
    expect(pre.textContent).not.toMatch(/^1/);
  });

  it('站内 UI 图标识别：release 资源与 contentImg-no-view 类都是图标', () => {
    document.body.innerHTML = `<img id="icon" class="contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png">`;
    const icon = document.querySelector('#icon')!;
    expect(isCsdnUiImage(icon, icon.getAttribute('src')!)).toBe(true);
    expect(csdnImageUrl(icon, ARTICLE_URL)).not.toBeNull();
  });

  it('正文顺序、元数据与噪音剔除：行号/图标/推荐/评论/侧栏都不进正文或快照', async () => {
    document.body.innerHTML = articleFixture();
    const probe = csdnSiteAdapter.probe(document, ARTICLE_URL);
    expect(probe?.badgeText).toBe('已识别：CSDN文章');
    expect(probe?.imageCountHint).toBe(1);

    const result = await csdnSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    expect(article.title).toBe('示例文章：CSV 读写的两个参数');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-03');
    expect(article.site).toBe('blog.csdn.net');
    expect(article.sourceUrl).toBe(ARTICLE_URL);
    expect(article.authorAvatarUrl).toBe('https://i-avatar.csdnimg.cn/example-avatar.jpg!1');

    const intro = article.markdown.indexOf('CSV 是常见的数据交换格式');
    const h3 = article.markdown.indexOf('### 一、csv 模块基础');
    const fence = article.markdown.indexOf('```python');
    const code = article.markdown.indexOf('import csv');
    const image = article.markdown.indexOf(CONTENT_IMAGE);
    const h3b = article.markdown.indexOf('### 二、编码参数');
    expect(intro).toBeGreaterThanOrEqual(0);
    expect(h3).toBeGreaterThan(intro);
    expect(fence).toBeGreaterThan(h3);
    expect(code).toBeGreaterThan(fence);
    expect(image).toBeGreaterThan(code);
    expect(h3b).toBeGreaterThan(image);
    // 行号不与代码粘连；展开按钮图标与推荐/评论不混入
    expect(article.markdown).toMatch(/import csv[ \t]*\n/);
    expect(article.markdown).toContain('with open("example.csv") as f:');
    expect(article.markdown).not.toMatch(/1import csv/);
    expect(article.markdown).not.toContain('icon-arrowwhite');
    expect(article.markdown).not.toContain('推荐文章示例');
    expect(article.markdown).not.toContain('示例评论内容');
    expect(article.inlineImages).toContain(CONTENT_IMAGE);

    // 快照保留站点原始高亮结构（行号列 + hljs span），代码语言类名必须还在
    expect(article.snapshotHtml).toContain('hljs language-python');
    expect(article.snapshotHtml).toContain('hljs-ln-code');
    // 折叠代码离线状态下没有「展开」按钮：高度钳制必须解除、渐变遮罩必须摘掉
    expect(article.snapshotHtml).not.toContain('set-code-hide');
    expect(article.snapshotHtml).not.toContain('hide-preCode-box');
    expect(article.snapshotHtml).toContain('max-height:none!important');
    expect(article.snapshotHtml).toContain(CONTENT_IMAGE);
    expect(article.snapshotHtml).not.toContain('csdn-toolbar');
    expect(article.snapshotHtml).not.toContain('recommend-box');
    expect(article.snapshotHtml).not.toContain('comment-box');
    expect(article.snapshotHtml).not.toContain('示例评论内容');
    expect(article.snapshotHtml).not.toContain('blog_container_aside');
    expect(article.snapshotHtml).not.toContain('csdn-side-toolbar');
    expect(article.snapshotHtml).not.toContain('blog-footer-bottom');
    // 专栏收录徽章与身份图标是站内 UI，不进快照与下载清单
    expect(article.snapshotHtml).not.toContain('h_224');
    expect(article.snapshotHtml).not.toContain('identity/blog7');

    const collected = await csdnSiteAdapter.collectImages?.(document, window, ARTICLE_URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual([CONTENT_IMAGE]);
    expect(collected?.author).toBe('alice');
  });
});

describe('CSDN 真页回归（官方博客布局 / 结构清洗 / 隐藏弹层）', () => {
  it('章节标题引用壳与嵌套加粗被整理成干净 Markdown', () => {
    document.body.innerHTML = `
      <div id="wrap">
        <blockquote><h2><a name="t0"></a><strong><strong>第一章、概述</strong></strong></h2></blockquote>
        <blockquote><p>真正的引用段落</p></blockquote>
      </div>`;
    const root = document.querySelector('#wrap')!;
    normalizeCsdnContentStructure(root);
    expect(root.querySelector('blockquote h2')).toBeNull();
    expect(root.querySelector('h2 strong strong')).toBeNull();
    expect(root.querySelector('h2')?.textContent).toBe('第一章、概述');
    expect(root.querySelector('blockquote p')?.textContent).toBe('真正的引用段落');
  });

  it('新版作者头像/时间/固定作者条与红包弹层：元数据命中且噪音不进快照或下载清单', async () => {
    document.body.innerHTML = `
      <div class="simple-sticky-userbar">
        <img class="simple-sticky-userbar__avatar" src="https://profile-avatar.csdnimg.cn/alice.jpg!1">
        <img class="simple-sticky-userbar__badge" src="https://img-bss.csdnimg.cn/badge.png">
      </div>
      <article>
        <h1 id="articleContentId">示例文章</h1>
        <div class="article-info-box">
          <div class="income-author">
            <a class="income-author__ava"><img src="https://profile-avatar.csdnimg.cn/alice.jpg!1" alt="alice"></a>
            <a class="income-author__name" id="uid">alice</a>
            <span class="income-author__time">2025-11-05 11:20:02</span>
          </div>
        </div>
        <div id="content_views">
          <blockquote><h2><strong><strong>第一章、概述</strong></strong></h2></blockquote>
          <p>示例正文段落。</p>
        </div>
      </article>
      <div class="redEnvolope" id="redEnvolope">
        <div class="top" style="background-image: url(https://img-home.csdnimg.cn/images/red-envelope.png);"></div>
        <img src="https://img-home.csdnimg.cn/images/red-avatar.png">
      </div>`;
    const result = await csdnSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2025-11-05');
    expect(article.authorAvatarUrl).toBe('https://profile-avatar.csdnimg.cn/alice.jpg!1');
    expect(article.markdown).toContain('## 第一章、概述');
    expect(article.markdown).not.toContain('> ##');
    expect(article.markdown).not.toContain('****');
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).not.toContain('simple-sticky-userbar');
    expect(snapshot).not.toContain('redEnvolope');
    expect(snapshot).not.toContain('badge.png');
    expect(article.inlineImages.some((url) => url.includes('badge.png') || url.includes('red-avatar'))).toBe(false);
  });
});
