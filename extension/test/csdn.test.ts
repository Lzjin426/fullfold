// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  csdnImageUrl,
  csdnSiteAdapter,
  isCsdnArticleUrl,
  isCsdnUiImage,
  normalizeCsdnCodeBlock,
} from '../src/lib/sites/csdn';

const ARTICLE_URL = 'https://blog.csdn.net/xurileidian/article/details/170871183';
const CONTENT_IMAGE = 'https://i-blog.csdnimg.cn/direct/4e034d09d8fd4e018cb0f3dfa3af7f67.png';

function articleFixture(): string {
  return `
    <div id="csdn-toolbar"><a href="/">CSDN首页</a> 登录</div>
    <article>
      <h1 class="title-article" id="articleContentId">第 49 篇 · 边玩边学Python · CSV 读写 与 Excel 打开乱码</h1>
      <div class="article-info-box simple-article-info">
        <div class="simple-author-row"><div class="simple-author-main">
          <a class="simple-author-profile" href="https://example.blog.csdn.net">
            <span class="simple-author-avatar-wrap"><img class="simple-author-avatar" src="https://i-avatar.csdnimg.cn/fd2cda60397d4846.jpg!1" alt="IvanCodes"></span>
            <span class="simple-author-name" id="uid" title="IvanCodes">IvanCodes</span>
          </a>
        </div></div>
        <span class="simple-meta-entry simple-meta-text blog-postTime" data-time="2026-12-03 14:09:33" data-time-only="true">2026-12-03 14:09:33</span>
      </div>
      <div id="content_views" class="markdown_views">
        <p>CSV 是常见的数据交换格式。</p>
        <h3>一、csv 模块基础</h3>
        <pre data-index="0" class="new-version hljs set-code-hide" name="code"><code class="hljs language-python"><ol class="hljs-ln" style="width:100%"><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="1"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">import</span> csv</div></div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="2"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"> </div></div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="3"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">with</span> open(<span class="hljs-string">"a.csv"</span>) <span class="hljs-keyword">as</span> f:</div></div></li></ol><div class="hide-preCode-bt" style="display: block;"><img class="look-more-preCode contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png" alt=""></div></code></pre>
        <div class="hide-preCode-box" style="display: block;"></div>
        <p><img src="${CONTENT_IMAGE}" alt="" width="1400" height="780"></p>
        <h3>二、Excel 乱码</h3>
        <p>用 utf-8-sig 保存可以解决乱码。</p>
      </div>
      <div class="recommend-box insert-baidu-box"><div class="recommend-item-box">推荐文章示例</div></div>
      <div class="comment-box comment-box-new2"><div class="comment-content">评论区示例内容</div></div>
      <div class="article-header-badge column-badge"><img class="badge-icon" src="https://i-blog.csdnimg.cn/direct/70240bbde01148549b1dc2d1977f200b.png?x-oss-process=image/resize,m_fixed,h_224,w_224" alt=""></div>
      <img src="https://csdnimg.cn/identity/blog7.png" alt="">
    </article>
    <div class="blog-footer-bottom">© CSDN</div>`;
}

describe('CSDN 适配', () => {
  beforeEach(() => {
    document.head.innerHTML = `
      <title>第 49 篇 · 边玩边学Python · CSV 读写 与 Excel 打开乱码-CSDN博客</title>
      <link rel="canonical" href="${ARTICLE_URL}">`;
    document.body.innerHTML = '';
  });

  it('只接管 blog.csdn.net 的文章详情页，列表/下载/移动站回退通用路径', () => {
    expect(isCsdnArticleUrl(ARTICLE_URL)).toBe(true);
    expect(isCsdnArticleUrl(`${ARTICLE_URL}?spm=1001.2014.3001.5501`)).toBe(true);
    expect(isCsdnArticleUrl('https://blog.csdn.net/')).toBe(false);
    expect(isCsdnArticleUrl('https://blog.csdn.net/xurileidian/article/list/1')).toBe(false);
    expect(isCsdnArticleUrl('https://blog.csdn.net/xurileidian/category_1.html')).toBe(false);
    expect(isCsdnArticleUrl('https://download.csdn.net/download/a/1')).toBe(false);
    expect(isCsdnArticleUrl('https://m.blog.csdn.net/article/details/1')).toBe(false);
    expect(isCsdnArticleUrl('https://evil-csdn.net/a/article/details/1')).toBe(false);
    expect(findAdapter(ARTICLE_URL)?.id).toBe('csdn');
    expect(findAdapter('https://blog.csdn.net/xurileidian/article/list/1')).toBeNull();
  });

  it('代码块按行重建：行号列不再与代码粘连，展开按钮与图标图剔除', () => {
    document.body.innerHTML = `
      <pre id="pre"><code class="hljs language-python"><ol class="hljs-ln"><li><div class="hljs-ln-numbers"><div class="hljs-ln-n" data-line-number="1"></div></div><div class="hljs-ln-code">import csv</div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-n" data-line-number="2"></div></div><div class="hljs-ln-code">with open("a.csv") as f:</div></li></ol><div class="hide-preCode-bt"><img class="look-more-preCode contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png"></div></code></pre>`;
    const pre = document.querySelector('#pre')!;
    normalizeCsdnCodeBlock(pre);
    const code = pre.querySelector('code')!;
    expect(code.className).toBe('hljs language-python');
    expect(code.textContent).toBe('import csv\nwith open("a.csv") as f:');
    expect(pre.textContent).not.toMatch(/^1/);
  });

  it('站内 UI 图标识别：release 资源与 contentImg-no-view 类都是图标', () => {
    document.body.innerHTML = `<img id="icon" class="contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png">`;
    const icon = document.querySelector('#icon')!;
    expect(isCsdnUiImage(icon, icon.getAttribute('src')!)).toBe(true);
    expect(csdnImageUrl(icon, ARTICLE_URL)).not.toBeNull();
  });

  it('正文顺序、元数据与噪音剔除：行号/图标/推荐/评论都不进正文', async () => {
    document.body.innerHTML = articleFixture();
    const probe = csdnSiteAdapter.probe(document, ARTICLE_URL);
    expect(probe?.badgeText).toBe('已识别：CSDN文章');
    expect(probe?.imageCountHint).toBe(1);

    const result = await csdnSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    expect(article.title).toBe('第 49 篇 · 边玩边学Python · CSV 读写 与 Excel 打开乱码');
    expect(article.author).toBe('IvanCodes');
    expect(article.published_at).toBe('2026-12-03');
    expect(article.site).toBe('blog.csdn.net');
    expect(article.sourceUrl).toBe(ARTICLE_URL);

    const intro = article.markdown.indexOf('CSV 是常见的数据交换格式');
    const h3 = article.markdown.indexOf('### 一、csv 模块基础');
    const fence = article.markdown.indexOf('```python');
    const code = article.markdown.indexOf('import csv');
    const image = article.markdown.indexOf(CONTENT_IMAGE);
    const h3b = article.markdown.indexOf('### 二、Excel 乱码');
    expect(intro).toBeGreaterThanOrEqual(0);
    expect(h3).toBeGreaterThan(intro);
    expect(fence).toBeGreaterThan(h3);
    expect(code).toBeGreaterThan(fence);
    expect(image).toBeGreaterThan(code);
    expect(h3b).toBeGreaterThan(image);
    // 行号不与代码粘连；展开按钮图标与推荐/评论不混入
    expect(article.markdown).toMatch(/import csv[ \t]*\n/);
    expect(article.markdown).toContain('with open("a.csv") as f:');
    expect(article.markdown).not.toMatch(/1import csv/);
    expect(article.markdown).not.toContain('icon-arrowwhite');
    expect(article.markdown).not.toContain('推荐文章示例');
    expect(article.markdown).not.toContain('评论区示例内容');
    expect(article.inlineImages).toContain(CONTENT_IMAGE);

    expect(article.snapshotHtml).toContain(CONTENT_IMAGE);
    // 快照保留站点原始高亮结构（行号列 + hljs span），代码语言类名必须还在
    expect(article.snapshotHtml).toContain('hljs language-python');
    expect(article.snapshotHtml).toContain('hljs-ln-code');
    // 折叠代码离线状态下没有「展开」按钮：高度钳制必须解除、渐变遮罩必须摘掉
    expect(article.snapshotHtml).not.toContain('set-code-hide');
    expect(article.snapshotHtml).not.toContain('hide-preCode-box');
    expect(article.snapshotHtml).toContain('max-height:none!important');
    expect(article.snapshotHtml).not.toContain('csdn-toolbar');
    expect(article.snapshotHtml).not.toContain('recommend-box');
    expect(article.snapshotHtml).not.toContain('comment-box');
    expect(article.snapshotHtml).not.toContain('评论区示例内容');
    expect(article.snapshotHtml).not.toContain('blog-footer-bottom');
    // 专栏收录徽章与身份图标是站内 UI，不进快照与下载清单
    expect(article.snapshotHtml).not.toContain('h_224');
    expect(article.snapshotHtml).not.toContain('identity/blog7');

    const collected = await csdnSiteAdapter.collectImages?.(document, window, ARTICLE_URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual([CONTENT_IMAGE]);
    expect(collected?.author).toBe('IvanCodes');
  });
});
