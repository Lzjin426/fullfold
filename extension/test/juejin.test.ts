// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  isJuejinArticleUrl,
  juejinImageUrl,
  juejinSiteAdapter,
  normalizeJuejinCodeBlock,
} from '../src/lib/sites/juejin';

const ARTICLE_URL = 'https://juejin.cn/post/7123456789012345678';

const SIGNED_IMAGE =
  'https://p9-xtjj-sign.byteimg.com/tos-cn-i-example/example-image~tplv-example.awebp?rk3s=example&x-expires=4102444800&x-signature=EXAMPLESIGNATURE%3D';

function articleFixture(): string {
  return `
    <div class="main-header main-header unauthorized visible">首页 沸点 课程</div>
    <div class="view-container">
      <div class="main-area article-area">
        <article>
          <h1 class="article-title">示例文章：网关重试的三种取舍</h1>
          <div class="author-info-block"><div class="author-name"><a class="jj-link username" href="/user/1/posts">alice</a></div></div>
          <time datetime="2026-11-10T08:00:00.000Z" class="time">2026-11-10</time>
          <div class="article-viewer markdown-body">
            <p>大家好，这是一段示例正文。</p>
            <h2>问题背景</h2>
            <p><img src="${SIGNED_IMAGE}" alt="图片" loading="lazy" class="medium-zoom-image"></p>
            <pre><div class="code-block-extension-header"><div class="code-block-extension-headerLeft"><div class="code-block-extension-foldBtn"><svg viewBox="0 0 24 24"><path d="M0 0"></path></svg></div><span class="code-block-extension-lang">bash</span></div><div class="code-block-extension-headerRight"><div class="render">复制</div></div></div><code>curl https://api.example.com/v1/chat \\
  -H "Authorization: Bearer $KEY"</code></pre>
            <p>再看一段结论。</p>
            <div class="article-end">本文已结束</div>
          </div>
        </article>
      </div>
      <div class="sidebar article-sidebar">
        <div class="sidebar-block author-block author-block-container pure">作者名片</div>
        <div class="article-catalog catalog-block">目录</div>
      </div>
    </div>
    <div class="comment-list-box"><div class="comment-item">示例评论内容</div></div>
    <div class="main-footer">示例站页脚</div>`;
}

describe('掘金适配', () => {
  beforeEach(() => {
    document.head.innerHTML = `
      <title>示例文章：网关重试的三种取舍 大家好，这是一段示例正文 - 掘金</title>
      <link rel="canonical" href="${ARTICLE_URL}">`;
    document.body.innerHTML = '';
  });

  it('只接管 /post/<id> 文章页，沸点/小册/课程列表回退通用路径', () => {
    expect(isJuejinArticleUrl(ARTICLE_URL)).toBe(true);
    expect(isJuejinArticleUrl('https://juejin.cn/post/7123456789012345678/')).toBe(true);
    expect(isJuejinArticleUrl('https://juejin.cn/')).toBe(false);
    expect(isJuejinArticleUrl('https://juejin.cn/pins/1')).toBe(false);
    expect(isJuejinArticleUrl('https://juejin.cn/book/1')).toBe(false);
    expect(isJuejinArticleUrl('https://juejin.cn/course/1')).toBe(false);
    expect(isJuejinArticleUrl('https://evil-juejin.cn/post/1')).toBe(false);
    expect(findAdapter(ARTICLE_URL)?.id).toBe('juejin');
    expect(findAdapter('https://juejin.cn/pins/1')).toBeNull();
  });

  it('代码块重建：丢弃折叠/复制 UI，语言标签转成 fenced code 语言', () => {
    document.body.innerHTML = `
      <pre id="pre"><div class="code-block-extension-header"><span class="code-block-extension-lang">typescript</span><div class="render">复制</div></div><code>const a = 1;\nconsole.log(a);</code></pre>`;
    const pre = document.querySelector('#pre')!;
    normalizeJuejinCodeBlock(pre);
    expect(pre.querySelector('.code-block-extension-header')).toBeNull();
    const code = pre.querySelector('code')!;
    expect(code.className).toBe('language-typescript');
    expect(code.textContent).toBe('const a = 1;\nconsole.log(a);');
  });

  it('没有编辑器 UI 的原生 pre>code 原样保留语言类（旧行为会把语言类清掉）', () => {
    document.body.innerHTML = `<pre id="plain"><code class="language-bash">npm test</code></pre>`;
    const pre = document.querySelector('#plain')!;
    normalizeJuejinCodeBlock(pre);
    const code = pre.querySelector('code')!;
    expect(code.className).toBe('language-bash');
    expect(code.textContent).toBe('npm test');
  });

  it('有编辑器 UI 但没有语言标签时，回退沿用 code 上的 language 类', () => {
    document.body.innerHTML = `
      <pre id="pre"><div class="code-block-extension-header"><div class="render">复制</div></div><code class="language-js">console.log(1);</code></pre>`;
    const pre = document.querySelector('#pre')!;
    normalizeJuejinCodeBlock(pre);
    expect(pre.querySelector('.code-block-extension-header')).toBeNull();
    const code = pre.querySelector('code')!;
    expect(code.className).toBe('language-js');
    expect(code.textContent).toBe('console.log(1);');
  });

  it('懒加载图片回退 data-src，签名参数原样保留', () => {
    document.body.innerHTML = `<img id="lazy" src="data:image/gif;base64,AA" data-src="${SIGNED_IMAGE}">`;
    expect(juejinImageUrl(document.querySelector('#lazy')!, ARTICLE_URL)).toBe(SIGNED_IMAGE);
  });

  it('正文顺序、元数据与噪音剔除：代码可读、侧栏/评论/文末标记不进正文', async () => {
    document.body.innerHTML = articleFixture();
    const probe = juejinSiteAdapter.probe(document, ARTICLE_URL);
    expect(probe?.badgeText).toBe('已识别：掘金文章');
    expect(probe?.imageCountHint).toBe(1);

    const result = await juejinSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    // 标题取 h1，不能用被正文摘要污染的 document.title
    expect(article.title).toBe('示例文章：网关重试的三种取舍');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-11-10');
    expect(article.site).toBe('juejin.cn');

    const intro = article.markdown.indexOf('大家好，这是一段示例正文');
    const h2 = article.markdown.indexOf('## 问题背景');
    const image = article.markdown.indexOf(SIGNED_IMAGE);
    const fence = article.markdown.indexOf('```bash');
    const code = article.markdown.indexOf('curl https://api.example.com/v1/chat');
    const tail = article.markdown.indexOf('再看一段结论');
    expect(intro).toBeGreaterThanOrEqual(0);
    expect(h2).toBeGreaterThan(intro);
    expect(image).toBeGreaterThan(h2);
    expect(fence).toBeGreaterThan(image);
    expect(code).toBeGreaterThan(fence);
    expect(tail).toBeGreaterThan(code);
    // 代码续行不能丢，代码块 UI 文本不能混进正文
    expect(article.markdown).toContain('-H "Authorization: Bearer $KEY"');
    expect(article.markdown).not.toContain('code-block-extension');
    expect(article.markdown).not.toContain('复制');
    expect(article.markdown).not.toContain('作者名片');
    expect(article.markdown).not.toContain('目录');
    expect(article.markdown).not.toContain('示例评论内容');
    expect(article.markdown).not.toContain('本文已结束');
    expect(article.inlineImages).toEqual([SIGNED_IMAGE]);

    // 快照 HTML 序列化会把查询串里的 & 写成 &amp;，按关键参数断言
    expect(article.snapshotHtml).toContain('x-expires=4102444800');
    expect(article.snapshotHtml).toContain('x-signature=EXAMPLESIGNATURE%3D');
    expect(article.snapshotHtml).toContain('大家好，这是一段示例正文');
    expect(article.snapshotHtml).toContain('curl https://api.example.com/v1/chat');
    expect(article.snapshotHtml).not.toContain('main-header');
    expect(article.snapshotHtml).not.toContain('article-sidebar');
    expect(article.snapshotHtml).not.toContain('示例评论内容');
    expect(article.snapshotHtml).not.toContain('code-block-extension-header');

    const collected = await juejinSiteAdapter.collectImages?.(document, window, ARTICLE_URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual([SIGNED_IMAGE]);
    expect(collected?.author).toBe('alice');
  });
});

describe('掘金真页噪音回归（现网评论类名 / 文末操作条）', () => {
  it('jj-comment-list-container、comment-list 与 action-bar 不进入快照或下载清单', async () => {
    document.body.innerHTML = `
      <article>
        <h1 class="article-title">示例标题</h1>
        <div class="article-viewer markdown-body">
          <p>正文段落。</p>
          <p><img src="${SIGNED_IMAGE}"></p>
        </div>
      </article>
      <div class="action-box-wrap action-bar">
        <div class="action-left"><span class="action-title-box"><img src="https://lf-web-assets.juejin.cn/action-like.svg"></span></div>
        <div class="action-user"><div class="avatar"><img src="https://p9-passport.byteacctimg.com/img/user-avatar/alice~50x50.awebp"></div></div>
      </div>
      <div class="jj-comment-list-container comment-box-common">
        <div class="comment-form comment-editor"><div class="avatar"><img src="https://lf-web-assets.juejin.cn/avatar.svg"></div></div>
        <div class="comment-list">
          <div class="comment-card comment-item">
            <div class="comment-avatar"><img src="https://p26-passport.byteacctimg.com/img/user-avatar/bob~160x160.awebp"></div>
            <div class="comment-wrapper"><p>评论正文不应进入快照</p><img src="https://lf-web-assets.juejin.cn/emoji.png"></div>
          </div>
        </div>
      </div>`;
    const result = await juejinSiteAdapter.extractArticle(document, window, ARTICLE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { article } = result;
    expect(article.inlineImages).toEqual([SIGNED_IMAGE]);
    expect(article.markdown).not.toContain('评论正文不应进入快照');
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).not.toContain('评论正文不应进入快照');
    expect(snapshot).not.toContain('action-like.svg');
    expect(snapshot).not.toContain('alice~50x50');
    expect(snapshot).not.toContain('bob~160x160');
  });
});
