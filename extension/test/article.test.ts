// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  attachSnapshotDocument,
  cleanupBrokenMarkdownBreaks,
  extractArticleFromHtml,
  extractArticleFromLiveDocument,
  extractInlineImages,
  extractXPostFromHtml,
  htmlToText,
  hydrateLazyImagesInHtml,
  normalizeMarkdownImageUrls,
  restoreInlineVideoPlaceholders,
  type ExtractedArticle,
} from '../src/lib/article';
import { MAX_ARTICLE_VIDEOS } from '../src/lib/inlineVideo';
import { refererForImage, upgradeImageUrl } from '../src/lib/imageFetch';

const ARTICLE_HTML = `<!doctype html>
<html>
<head>
  <title>测试文章 - 示例站</title>
  <meta property="og:image" content="https://example.com/cover.jpg">
  <meta name="author" content="张三">
</head>
<body>
  <nav>站点导航</nav>
  <article>
    <h1>测试文章</h1>
    <p>第一段：这是用于验证 Defuddle 正文提取的示例段落，包含 <strong>粗体</strong> 与 <a href="/related">链接</a>。</p>
    <p>第二段文字，用于凑足正文长度，让提取器认为这是真正的文章内容。第二段继续延长，确保内容分数足够高，不会被判定为空页面。</p>
    <p><img src="/inline.jpg" alt="正文图片"></p>
    <ul><li>列表一</li><li>列表二</li></ul>
    <blockquote>引用内容</blockquote>
  </article>
  <footer>版权信息</footer>
</body>
</html>`;

describe('文章提取（Defuddle）', () => {
  it('产出 markdown / html / text / 元数据 / 内联图片', async () => {
    const result = await extractArticleFromHtml('https://example.com/posts/test', '测试文章 - 示例站', ARTICLE_HTML);
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    const article = result.article;
    expect(article.title).toContain('测试文章');
    expect(article.markdown.length).toBeGreaterThan(0);
    expect(article.markdown).toContain('测试文章');
    expect(article.html).toContain('第一段');
    expect(article.text).toContain('第一段');
    expect(article.site).toBe('example.com');
    expect(article.inlineImages).toContain('https://example.com/inline.jpg');
    if (article.cover) {
      expect(article.cover.startsWith('https://example.com/')).toBe(true);
    }
    expect(article.wordCount).toBeGreaterThan(0);
  });

  it('htmlToText 丢弃脚本/样式并压缩空白', () => {
    const text = htmlToText('<p>第一段</p><script>alert(1)</script><style>.a{}</style><p>  第二段\n\n\n第三段 </p>');
    expect(text).toContain('第一段');
    expect(text).not.toContain('alert');
    expect(text).not.toContain('.a{}');
    expect(text).toContain('第二段');
    expect(text).not.toContain('\n\n\n');
  });

  it('extractInlineImages 解析相对地址并去重', () => {
    const urls = extractInlineImages(
      '<p><img src="/a.jpg"><img src="/a.jpg"><img src="https://cdn.example.com/b.jpg"><img src="data:image/png;base64,AAA="></p>',
      'https://example.com/posts/test',
    );
    // PNG data URL 是内联 <svg> 栅格化的产物，一并进入下载清单；
    // 其它 data: 类型（GIF/SVG 占位等）仍被跳过。
    expect(urls).toEqual([
      'https://example.com/a.jpg',
      'https://cdn.example.com/b.jpg',
      'data:image/png;base64,AAA=',
    ]);
  });

  it('hydrateLazyImagesInHtml 还原微信 data-src 与知乎 data-actualsrc', () => {
    const raw =
      '<html><body><img src="data:image/svg+xml;base64,PHN2Zz4=" data-src="https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png"><img data-actualsrc="https://pic1.zhimg.com/v2-123.jpg"></body></html>';
    const hydrated = hydrateLazyImagesInHtml(raw, 'https://mp.weixin.qq.com/s/xyz');
    expect(hydrated).toContain('src="https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png"');
    expect(hydrated).toContain('src="https://pic1.zhimg.com/v2-123.jpg"');
  });

  it('extractXPostFromHtml 提取 X 推文正文、外链与高清配图', () => {
    const xHtml = `<!doctype html><html><head><title>Leyang on X</title></head><body>
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Leyang</span><span>@leyang</span></div>
        <a href="/leyang/status/12345"><time datetime="2026-11-22T10:00:00Z">Nov 22</time></a>
        <div data-testid="tweetText">我照着 @kubai087 的 Vibe Design Tips 做了 74 项改进：<a href="https://vibedesign.tips">https://vibedesign.tips</a></div>
        <img src="https://pbs.twimg.com/profile_images/1/avatar.jpg" alt="avatar">
        <img src="https://pbs.twimg.com/media/Abc123?format=jpg&amp;name=small" alt="对比图">
      </article>
    </body></html>`;
    const post = extractXPostFromHtml('https://x.com/leyang/status/12345', 'Leyang on X', xHtml);
    expect(post).not.toBeNull();
    expect(post!.site).toBe('x.com');
    expect(post!.author).toContain('@leyang');
    expect(post!.markdown).toContain('Vibe Design Tips');
    expect(post!.markdown).toContain('[https://vibedesign.tips](https://vibedesign.tips/)');
    expect(post!.inlineImages).toEqual(['https://pbs.twimg.com/media/Abc123?format=jpg&name=orig']);
    expect(post!.cover).toBe('https://pbs.twimg.com/media/Abc123?format=jpg&name=orig');
  });

  it('refererForImage 与 upgradeImageUrl 正确处理防盗链图床', () => {
    expect(refererForImage('https://mmbiz.qpic.cn/a.png', 'https://other.com')).toBe(
      'https://mp.weixin.qq.com/',
    );
    expect(refererForImage('https://pbs.twimg.com/media/a.jpg', 'https://other.com')).toBe(
      'https://x.com/',
    );
    expect(upgradeImageUrl('https://pbs.twimg.com/media/a?format=jpg&name=small')).toBe(
      'https://pbs.twimg.com/media/a?format=jpg&name=large',
    );
  });

  it('extractArticleFromLiveDocument 还原 Flex 隐形 <br>、过滤隐藏节点且不修改原 DOM', () => {
    document.title = '动手学深度学习';
    document.body.innerHTML = `
      <main>
        <h1>动手学深度学习</h1>
        <p>我们不仅结合文字、公式和图示来阐明深度学习中常用的模型和算法，还详细说明如何从零开始实现它们，利用真实数据为用户提供交互式的学习体验。</p>
        <div class="hidden-banner" style="display: none">不应该出现的隐藏广告内容</div>
        <div class="collapsed" style="max-height: 0px; overflow: hidden">不应该出现的折叠隐藏区域</div>
        <div class="institute" style="display: flex; flex-flow: row wrap">
          阿巴辛大学伊斯兰堡校区、<br>
          亚历山大大学、<br>
          那<br>加雅典耀大学、<br>
          巴纳德<br>学院、<br>
          北京林业大学
        </div>
        <p>普通段落第一行<br>普通段落第二行，继续补充足够的长度确保正文评分稳定通过。</p>
      </main>
    `;

    const origBrCount = document.querySelectorAll('.institute br').length;
    expect(origBrCount).toBe(6);

    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    // 1. 不改动原页面 DOM
    expect(document.querySelectorAll('.institute br').length).toBe(6);

    // 2. Flex 内的 <br> 已还原为连贯流式文本，不再断行或腰斩词语
    expect(res.article.markdown).toContain('阿巴辛大学伊斯兰堡校区、亚历山大大学、那加雅典耀大学、巴纳德学院、北京林业大学');
    expect(res.article.markdown).not.toContain('不应该出现的隐藏广告内容');
    expect(res.article.markdown).not.toContain('不应该出现的折叠隐藏区域');
    expect(res.article.markdown).toContain('普通段落第一行');
    expect(res.article.markdown).toContain('普通段落第二行');
  });

  it('cleanupBrokenMarkdownBreaks 修复行首孤立中文标点硬换行并保护代码块', () => {
    const raw =
      '阿姆里塔大学  \n、安娜大学  \n，清华大学\n\n```text\n第一行  \n、代码里不合并\n```';
    const cleaned = cleanupBrokenMarkdownBreaks(raw);
    expect(cleaned).toBe('阿姆里塔大学、安娜大学，清华大学\n\n```text\n第一行  \n、代码里不合并\n```');
  });

  it('normalizeMarkdownImageUrls 与下载清单共用 B 站 @ 派生图归一化', () => {
    const md = [
      '![](https://i1.hdslb.com/bfs/new_dyn/a.jpg@1416w_798h_1c.avif)\n\n',
      '![配图](https://i1.hdslb.com/bfs/new_dyn/b.jpg@1192w.avif "标题")\n\n',
      '![](//i1.hdslb.com/bfs/new_dyn/c.jpg@800w.webp)\n\n',
      '行内代码 `![](https://i1.hdslb.com/x.jpg@800w)` 不动\n\n',
      '```md\n![](https://i1.hdslb.com/y.jpg@800w)\n```\n\n',
      '[普通链接](https://i1.hdslb.com/z.jpg@800w) 不动\n',
    ].join('');
    const got = normalizeMarkdownImageUrls(md, 'https://www.bilibili.com/read/cv53918931/');
    expect(got).toContain('![](https://i1.hdslb.com/bfs/new_dyn/a.jpg)');
    expect(got).toContain('![配图](https://i1.hdslb.com/bfs/new_dyn/b.jpg "标题")');
    expect(got).toContain('![](https://i1.hdslb.com/bfs/new_dyn/c.jpg)');
    expect(got).toContain('`![](https://i1.hdslb.com/x.jpg@800w)`');
    expect(got).toContain('```md\n![](https://i1.hdslb.com/y.jpg@800w)\n```');
    expect(got).toContain('[普通链接](https://i1.hdslb.com/z.jpg@800w)');
    // 与 inlineImages / 快照同一份归一化结果，确保核心本地化映射可以原样命中。
    expect(got).toContain(upgradeImageUrl('https://i1.hdslb.com/bfs/new_dyn/a.jpg@1416w_798h_1c.avif'));
  });

  it('normalizeMarkdownImageUrls 把相对图片地址补全为绝对地址', () => {
    const got = normalizeMarkdownImageUrls('![a](/inline.jpg) ![](//cdn.example.com/b.png)', 'https://example.com/posts/x');
    expect(got).toBe('![a](https://example.com/inline.jpg) ![](https://cdn.example.com/b.png)');
  });
});

const STEPHANGO_EN_HTML = `<!doctype html>
<html>
<head>
  <title>40 questions to ask yourself every year — Steph Ango</title>
</head>
<body>
  <header><nav><a href="/">Steph Ango</a></nav></header>
  <main>
    <article>
      <h1>40 questions to ask yourself every year</h1>
      <p>Every year I ask myself 40 questions to reflect on the past twelve months and think clearly about what I want to focus on next year.</p>
      <ol>
        <li>What did you do this year that you had never done before?</li>
        <li>Did you keep your new year resolutions?</li>
        <li>What quote sums up your year?</li>
      </ol>
      <hr>
      <p>Also available in <a href="/40-questions-fr">French</a> and <a href="/40-questions-zh">Chinese</a>.</p>
      <p>This list was inspired by a set of questions posted by coppermoss on Metafilter.</p>
    </article>
    <div class="wrap">
      <p class="muted font-ui">You might also enjoy</p>
      <ul>
        <li><a href="/40-questions-decade" class="internal-link">40 questions to ask yourself every decade</a></li>
        <li><a href="/concise" class="internal-link">Concise explanations accelerate progress</a></li>
        <li><a href="/buy-wisely" class="internal-link">Buy wisely</a></li>
      </ul>
    </div>
  </main>
  <footer>
    <div class="pn2 bt">
      <p><a href="/subscribe" class="muted internal-link font-ui">Receive my updates</a></p>
      <p>Follow me via email, RSS, X, Mastodon, Bluesky...</p>
      <form action="https://buttondown.com/kepano">
        <input type="email" name="email" placeholder="you@example.com">
        <button type="submit">Subscribe</button>
      </form>
    </div>
  </footer>
</body>
</html>`;

const STEPHANGO_TRANSLATED_ZH_HTML = `<!doctype html>
<html class="translated-ltr">
<head>
  <title>每年问自己 40 个问题 — Steph Ango</title>
</head>
<body>
  <main>
    <article>
      <h1><font dir="auto">每年问自己 40 个问题</font></h1>
      <p><font dir="auto">每年年底我都会问自己 40 个问题，用来复盘过去十二个月的收获、遗憾与成长，并帮助自己更清晰地思考下一年的方向。</font></p>
      <ol>
        <li><font dir="auto">今年你做了哪些以前从未做过的事？</font></li>
        <li><font dir="auto">你遵守了年初定下的计划吗？</font></li>
        <li><font dir="auto">哪句话最能总结你的这一年？</font></li>
      </ol>
      <hr>
      <p><font dir="auto">这份清单的灵感来自 coppermoss 在 Metafilter 上发布的一组问题。</font></p>
    </article>
    <div class="wrap">
      <p class="muted font-ui"><font style="vertical-align: inherit;"><font dir="auto">您可能也会喜欢</font></font></p>
      <ul>
        <li><a href="/40-questions-decade" class="internal-link"><font style="vertical-align: inherit;"><font dir="auto">每十年问自己 40 个问题</font></font></a></li>
        <li><font dir="auto"><a href="/concise" class="internal-link"><font dir="auto">简洁的解释能加速进步</font></a></font></li>
        <li><a href="/buy-wisely" class="internal-link"><font dir="auto">明智消费</font></a></li>
      </ul>
    </div>
  </main>
  <footer>
    <div class="pn2 bt">
      <p><a href="/subscribe" class="muted internal-link font-ui"><font dir="auto">接收我的更新</font></a></p>
      <p><font dir="auto">通过电子邮件、RSS、X、Mastodon、Bluesky 关注我</font></p>
      <form action="https://buttondown.com/kepano">
        <input type="email" name="email">
        <button type="submit"><font dir="auto">订阅</font></button>
      </form>
    </div>
  </footer>
</body>
</html>`;

describe('文末相关推荐块保留与防污染', () => {
  it('原版 stephango.com/40-questions 结构：保留 You might also enjoy 并绝对化链接，不混入 footer 订阅表单', async () => {
    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '40 questions to ask yourself every year — Steph Ango',
      STEPHANGO_EN_HTML,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    const { html, markdown, text } = res.article;

    // 1. 正文末尾仍完整保留
    expect(markdown).toContain('coppermoss on Metafilter');

    // 2. 文末相关推荐块在 markdown / html / text 三端一致保留且位于末尾
    expect(markdown).toContain('You might also enjoy');
    expect(markdown).toContain(
      '- [40 questions to ask yourself every decade](https://stephango.com/40-questions-decade)',
    );
    expect(markdown).toContain(
      '- [Concise explanations accelerate progress](https://stephango.com/concise)',
    );
    expect(markdown).toContain('- [Buy wisely](https://stephango.com/buy-wisely)');
    expect(markdown.indexOf('You might also enjoy')).toBeGreaterThan(
      markdown.indexOf('coppermoss on Metafilter'),
    );

    expect(html).toContain('You might also enjoy');
    expect(html).toContain('href="https://stephango.com/40-questions-decade"');
    expect(html).toContain('href="https://stephango.com/concise"');
    expect(html).toContain('href="https://stephango.com/buy-wisely"');

    expect(text).toContain('You might also enjoy');
    expect(text).toContain('40 questions to ask yourself every decade');
    expect(text).toContain('Concise explanations accelerate progress');

    // 3. <footer> 与订阅表单绝不混入
    for (const content of [html, markdown, text]) {
      expect(content).not.toContain('Receive my updates');
      expect(content).not.toContain('Follow me via email');
      expect(content).not.toContain('buttondown.com');
    }
    expect(html).not.toContain('<form');
  });

  it('浏览器翻译带 <font> 包裹的中文 DOM：完整保留“您可能也会喜欢”且无标签残留与乱码', async () => {
    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '每年问自己 40 个问题',
      STEPHANGO_TRANSLATED_ZH_HTML,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    const { html, markdown, text } = res.article;

    expect(markdown).toContain('您可能也会喜欢');
    expect(markdown).toContain(
      '- [每十年问自己 40 个问题](https://stephango.com/40-questions-decade)',
    );
    expect(markdown).toContain('- [简洁的解释能加速进步](https://stephango.com/concise)');
    expect(markdown).toContain('- [明智消费](https://stephango.com/buy-wisely)');

    expect(html).toContain('<p>您可能也会喜欢</p>');
    expect(html).toContain(
      '<a href="https://stephango.com/40-questions-decade">每十年问自己 40 个问题</a>',
    );
    expect(html).toContain('<a href="https://stephango.com/concise">简洁的解释能加速进步</a>');

    expect(text).toContain('您可能也会喜欢');
    expect(text).toContain('每十年问自己 40 个问题');
    expect(text).toContain('简洁的解释能加速进步');

    for (const content of [html, markdown, text]) {
      expect(content).not.toContain('接收我的更新');
      expect(content).not.toContain('buttondown.com');
    }
  });

  it('活 DOM 提取同样保留文末推荐块，且跳过 display:none 隐藏的推荐块', () => {
    document.title = '活页面测试';
    document.body.innerHTML = `
      <main>
        <article>
          <h1>活页面测试</h1>
          <p>这是一篇用于验证活 DOM 模式下文末相关推荐块提取的文章正文，包含足够长度让正文提取器稳定命中主文章内容。</p>
          <p>第二段继续说明文章主题，确保 Defuddle 正常提取主文章，不会把文章误判为空。</p>
        </article>
        <section class="related-posts">
          <h3>延伸阅读</h3>
          <ul>
            <li><a href="/posts/first-principles">第一性原理笔记</a></li>
            <li><a href="/posts/writing-clearly">如何清晰地写作</a></li>
          </ul>
        </section>
      </main>
    `;

    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    const origin = window.location.origin;
    expect(res.article.markdown).toContain('### 延伸阅读');
    expect(res.article.markdown).toContain(`- [第一性原理笔记](${origin}/posts/first-principles)`);
    expect(res.article.markdown).toContain(`- [如何清晰地写作](${origin}/posts/writing-clearly)`);
    expect(res.article.html).toContain('<h3>延伸阅读</h3>');
    expect(res.article.text).toContain('延伸阅读');
    expect(res.article.text).toContain('第一性原理笔记');

    // 隐藏态推荐块不应被追加
    const relatedEl = document.querySelector('.related-posts') as HTMLElement;
    relatedEl.style.display = 'none';
    const hiddenRes = extractArticleFromLiveDocument(document, window);
    expect(hiddenRes.ok).toBe(true);
    if (!hiddenRes.ok) return;
    expect(hiddenRes.article.markdown).not.toContain('延伸阅读');
    expect(hiddenRes.article.markdown).not.toContain('第一性原理笔记');
  });

  it('防重复：相关推荐已在 <article> 内被 Defuddle 提取时不重复追加', async () => {
    const insideArticleHtml = `<!doctype html>
    <html>
    <head><title>40 questions to ask yourself every year</title></head>
    <body>
      <main>
        <article>
          <h1>40 questions to ask yourself every year</h1>
          <p>Every year I ask myself 40 questions to reflect on the past twelve months and think clearly about what I want to focus on next year. Taking time to write honest answers makes a huge difference.</p>
          <p>The best part about keeping these answers in plain text files is that you can look back over five or ten years and see how your priorities, tastes, and beliefs have shifted over time.</p>
          <p>Here is the closing section of the essay with additional reading notes for anyone who wants to explore related essays on personal reflection and clear writing.</p>
          <h2>You might also enjoy</h2>
          <ul>
            <li><a href="/40-questions-decade">40 questions to ask yourself every decade</a></li>
            <li><a href="/concise">Concise explanations accelerate progress</a></li>
          </ul>
        </article>
        <div class="wrap">
          <p>You might also enjoy</p>
          <ul>
            <li><a href="/40-questions-decade">40 questions to ask yourself every decade</a></li>
            <li><a href="/concise">Concise explanations accelerate progress</a></li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '40 questions to ask yourself every year',
      insideArticleHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    const headingMatches = res.article.markdown.match(/You might also enjoy/g) ?? [];
    const linkMatches = res.article.markdown.match(/40-questions-decade/g) ?? [];
    expect(headingMatches.length).toBe(1);
    expect(linkMatches.length).toBe(1);
    expect(res.article.html).not.toContain('data-fullfold-related');
  });

  it('正文仅顺带引用 1 条链接时，不误判文末多条相关推荐为重复', async () => {
    const partialOverlapHtml = `<!doctype html>
    <html>
    <head><title>40 questions to ask yourself every year</title></head>
    <body>
      <main>
        <article>
          <h1>40 questions to ask yourself every year</h1>
          <p>Every year I ask myself 40 questions to reflect on the past twelve months. As I wrote in <a href="/concise">concise explanations</a>, writing clearly helps clarify thinking.</p>
          <p>This list was inspired by a set of questions posted by coppermoss on Metafilter and revised over many years.</p>
        </article>
        <div class="wrap">
          <p class="muted">You might also enjoy</p>
          <ul>
            <li><a href="/40-questions-decade">40 questions to ask yourself every decade</a></li>
            <li><a href="/concise">Concise explanations accelerate progress</a></li>
            <li><a href="/buy-wisely">Buy wisely</a></li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '40 questions to ask yourself every year',
      partialOverlapHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    expect(res.article.markdown).toContain('You might also enjoy');
    expect(res.article.markdown).toContain(
      '- [40 questions to ask yourself every decade](https://stephango.com/40-questions-decade)',
    );
    expect(res.article.markdown).toContain('- [Buy wisely](https://stephango.com/buy-wisely)');
    expect(res.article.html).toContain('data-fullfold-related="true"');
  });

  it('支持紧跟 </article> 的无外层包装标题 + 列表形式', async () => {
    const unwrappedHtml = `<!doctype html>
    <html>
    <head><title>简洁写作</title></head>
    <body>
      <main>
        <article>
          <h1>简洁写作</h1>
          <p>写作的目的是清晰地传递思考，删除多余的修饰语可以让核心观点更直接地呈现在读者面前。</p>
          <p>坚持复盘自己的文章结构，能够显著提升表达密度和阅读体验。</p>
        </article>
        <hr>
        <h2>相关文章</h2>
        <ul>
          <li><a href="/posts/note-taking">如何建立长期笔记系统</a></li>
          <li><a href="/posts/thinking-tools">思考工具与工作流</a></li>
        </ul>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://blog.example.com/posts/concise',
      '简洁写作',
      unwrappedHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    expect(res.article.markdown).toContain('## 相关文章');
    expect(res.article.markdown).toContain(
      '- [如何建立长期笔记系统](https://blog.example.com/posts/note-taking)',
    );
    expect(res.article.markdown).toContain(
      '- [思考工具与工作流](https://blog.example.com/posts/thinking-tools)',
    );
    expect(res.article.html).toContain('<h2>相关文章</h2>');
  });

  it('防污染：<footer>、<nav>、<aside>、含 <form> 订阅框、评论区紧跟 </article> 时绝不被追加', async () => {
    const buildPage = (trailingMarkup: string): string => `<!doctype html>
    <html>
    <head><title>防污染测试文章</title></head>
    <body>
      <main>
        <article>
          <h1>防污染测试文章</h1>
          <p>这是正文第一段，确保 Defuddle 正常提取主文章内容。我们将分别在 article 后面放置各类常见的非正文噪声区块。</p>
          <p>这是正文第二段，继续充实文章内容，验证纯净阅读结果绝对不会被 footer、nav、aside、表单或评论区污染。</p>
        </article>
        ${trailingMarkup}
      </main>
    </body>
    </html>`;

    const pollutedCases: Array<{ name: string; markup: string; forbidden: string }> = [
      {
        name: '<footer> 位于 <main> 内',
        markup: `<footer><p>More links</p><ul><li><a href="/post-a">Noise Footer A</a></li><li><a href="/post-b">Noise Footer B</a></li></ul></footer>`,
        forbidden: 'Noise Footer A',
      },
      {
        name: '<nav> 位于 <main> 内',
        markup: `<nav><p>Related navigation</p><ul><li><a href="/post-a">Noise Nav A</a></li><li><a href="/post-b">Noise Nav B</a></li></ul></nav>`,
        forbidden: 'Noise Nav A',
      },
      {
        name: '<aside> 位于 <main> 内',
        markup: `<aside><p>You might also enjoy</p><ul><li><a href="/post-a">Noise Aside A</a></li><li><a href="/post-b">Noise Aside B</a></li></ul></aside>`,
        forbidden: 'Noise Aside A',
      },
      {
        name: '含 <form> 的订阅框',
        markup: `<div class="wrap"><p>Updates</p><ul><li><a href="/post-a">Newsletter Link A</a></li><li><a href="/post-b">Newsletter Link B</a></li></ul><form action="/sub"><input type="email"><button type="submit">Go</button></form></div>`,
        forbidden: 'Newsletter Link A',
      },
      {
        name: 'class="comments" 评论区',
        markup: `<div class="comments"><p>Discussion</p><ul><li><a href="/u/alice">Alice Comment Link</a></li><li><a href="/u/bob">Bob Comment Link</a></li></ul></div>`,
        forbidden: 'Alice Comment Link',
      },
      {
        name: 'id="comments" 评论区',
        markup: `<section id="comments"><h3>Readers</h3><ul><li><a href="/u/c1">Commenter One</a></li><li><a href="/u/c2">Commenter Two</a></li></ul></section>`,
        forbidden: 'Commenter One',
      },
      {
        name: '无类名但正文是长评论的列表',
        markup: `<div class="wrap"><ul><li><a href="/u/alice">Alice</a>: This is a very long reader comment discussing every detail of the essay and sharing personal anecdotes that should never be treated as a related post link.</li><li><a href="/u/bob">Bob</a>: Another detailed reply from a reader adding follow-up thoughts and questions about the post above.</li></ul></div>`,
        forbidden: 'very long reader comment',
      },
      {
        name: '社交账号关注列表',
        markup: `<div class="wrap"><p>Elsewhere</p><ul><li><a href="https://x.com/kepano">Twitter / X</a></li><li><a href="https://mastodon.social/@kepano">Mastodon</a></li><li><a href="https://bsky.app/profile/kepano.bsky.social">Bluesky</a></li></ul></div>`,
        forbidden: 'Mastodon',
      },
    ];

    for (const tc of pollutedCases) {
      const res = await extractArticleFromHtml(
        'https://example.com/posts/main',
        '防污染测试文章',
        buildPage(tc.markup),
      );
      expect(res.ok, tc.name).toBe(true);
      if (!res.ok) continue;
      expect(res.article.markdown, `${tc.name} markdown`).not.toContain(tc.forbidden);
      expect(res.article.html, `${tc.name} html`).not.toContain(tc.forbidden);
      expect(res.article.text, `${tc.name} text`).not.toContain(tc.forbidden);
    }
  });

  it('B1：Google 翻译将同一 href 的 <a> 拆成 2 段/4 段（含空缩略图链接）时完整还原标题', async () => {
    const splitAnchorsHtml = `<!doctype html>
    <html>
    <head><title>翻译拆分链接测试</title></head>
    <body>
      <main>
        <article>
          <h1>翻译拆分链接测试</h1>
          <p>这是一篇正文内容足够完整的文章，用来验证浏览器翻译插件把单个超链接拆成多个同 href 的锚点标签时，仍然能够正确还原完整标题。</p>
          <p>第二段补充足够的正文内容，确保 Defuddle 正常提取文章主体而不回退到整页。</p>
        </article>
        <div class="wrap">
          <p class="muted"><font dir="auto">您可能也会喜欢</font></p>
          <ul>
            <li>
              <a href="/40-questions-decade"><img src="/thumb.png" alt=""></a>
              <a href="/40-questions-decade"><font dir="auto">每十年</font></a>
              <a href="/40-questions-decade"><font dir="auto">问自己</font></a>
              <a href="/40-questions-decade"><font dir="auto">40 个</font></a>
              <a href="/40-questions-decade"><font dir="auto">问题</font></a>
            </li>
            <li>
              <a href="/concise"><font dir="auto">Concise explanations</font></a>
              <a href="/concise"><font dir="auto">accelerate progress</font></a>
            </li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '翻译拆分链接测试',
      splitAnchorsHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    expect(res.article.markdown).toContain(
      '- [每十年问自己 40 个问题](https://stephango.com/40-questions-decade)',
    );
    expect(res.article.markdown).toContain(
      '- [Concise explanations accelerate progress](https://stephango.com/concise)',
    );
    expect(res.article.html).toContain(
      '<a href="https://stephango.com/40-questions-decade">每十年问自己 40 个问题</a>',
    );
  });

  it('B2：过滤 /category/、.category-list、rel=tag、hreflang、分页、rel=me 与自定义 Mastodon/GitHub 列表', async () => {
    const buildPage = (trailingMarkup: string): string => `<!doctype html>
    <html>
    <head><title>B2 噪声过滤测试</title></head>
    <body>
      <main>
        <article>
          <h1>B2 噪声过滤测试</h1>
          <p>这是主文章正文第一段，内容充实以确保 Defuddle 稳定选中 article 节点作为正文内容。</p>
          <p>这是主文章正文第二段，用于测试各类尾部非推荐链接列表被准确过滤。</p>
        </article>
        ${trailingMarkup}
      </main>
    </body>
    </html>`;

    const cases: Array<{ name: string; markup: string; forbidden: string }> = [
      {
        name: '/category/ 路径占比 >= 50%',
        markup: `<div class="wrap"><ul><li><a href="/category/engineering">Engineering Notes</a></li><li><a href="/category/design">Design Essays</a></li><li><a href="/posts/real-post">One Real Post</a></li></ul></div>`,
        forbidden: 'Engineering Notes',
      },
      {
        name: '.category-list 类名',
        markup: `<div class="category-list"><ul><li><a href="/topics-a">Topic Alpha</a></li><li><a href="/topics-b">Topic Beta</a></li></ul></div>`,
        forbidden: 'Topic Alpha',
      },
      {
        name: 'rel="tag" 标签列表',
        markup: `<div class="wrap"><ul><li><a href="/essays/craft" rel="tag">Craftsmanship</a></li><li><a href="/essays/tools" rel="tag">Thinking Tools</a></li></ul></div>`,
        forbidden: 'Craftsmanship',
      },
      {
        name: '多语言 hreflang 切换',
        markup: `<div class="wrap"><p>其他语言</p><ul><li><a href="/fr/post" hreflang="fr">Version française</a></li><li><a href="/ja/post" hreflang="ja">日本語版</a></li></ul></div>`,
        forbidden: 'Version française',
      },
      {
        name: '无标题纯 hreflang 切换',
        markup: `<div class="wrap"><ul><li><a href="/de/post" hreflang="de">Deutsch lesen</a></li><li><a href="/es/post" hreflang="es">Leer en español</a></li></ul></div>`,
        forbidden: 'Deutsch lesen',
      },
      {
        name: '分页 ?page=2 / ?page=3',
        markup: `<div class="wrap"><ul><li><a href="/posts/main?page=2">Page 2</a></li><li><a href="/posts/main?page=3">第 3 页</a></li></ul></div>`,
        forbidden: 'Page 2',
      },
      {
        name: '同路径 ?page=2 即使标题像文章',
        markup: `<div class="wrap"><ul><li><a href="/posts/main?page=2">Older Entries Part Two</a></li><li><a href="/posts/main?page=3">Older Entries Part Three</a></li></ul></div>`,
        forbidden: 'Older Entries Part Two',
      },
      {
        name: 'rel="me" 与自定义 Mastodon/@handle、子域社媒、纯平台名列表',
        markup: `<div class="wrap"><ul><li><a href="https://indieweb.social/@kepano" rel="me">IndieWeb Profile</a></li><li><a href="https://hachyderm.io/@alice">Custom Mastodon</a></li><li><a href="https://m.twitter.com/kepano">Mobile X</a></li><li><a href="https://github.com/kepano">GitHub</a></li><li><a href="https://kepano.substack.com">Substack</a></li></ul></div>`,
        forbidden: 'Custom Mastodon',
      },
    ];

    for (const tc of cases) {
      const res = await extractArticleFromHtml(
        'https://example.com/posts/main',
        'B2 噪声过滤测试',
        buildPage(tc.markup),
      );
      expect(res.ok, tc.name).toBe(true);
      if (!res.ok) continue;
      expect(res.article.markdown, `${tc.name} markdown`).not.toContain(tc.forbidden);
      expect(res.article.html, `${tc.name} html`).not.toContain(tc.forbidden);
    }
  });

  it('B3：<iframe>、空 #comments 容器与纯 <svg> 分享栏阻断向后穿透，绝不越界抓取后续块', async () => {
    const buildWithBlocker = (blocker: string): string => `<!doctype html>
    <html>
    <head><title>阻断穿透测试</title></head>
    <body>
      <main>
        <article>
          <h1>阻断穿透测试</h1>
          <p>这是主文章正文第一段，用来验证紧跟 article 后的 iframe、空评论挂载点或纯图标分享栏会阻断扫描。</p>
          <p>第二段继续充实正文长度，确保 Defuddle 正常提取主文章，而不越过阻断块抓取后面的链接列表。</p>
        </article>
        ${blocker}
        <div class="wrap">
          <p>You might also enjoy</p>
          <ul>
            <li><a href="/should-not-leap-a">Should Not Leap A</a></li>
            <li><a href="/should-not-leap-b">Should Not Leap B</a></li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const blockers = [
      { name: '广告/评论 iframe', markup: '<iframe src="https://giscus.app/embed"></iframe>' },
      { name: '空 #comments 挂载点', markup: '<div id="comments"></div>' },
      {
        name: '纯 SVG 分享栏（无文本）',
        markup: '<div><a href="/share-x"><svg viewBox="0 0 16 16"><path d="M0 0h16v16H0z"/></svg></a></div>',
      },
    ];

    for (const b of blockers) {
      const res = await extractArticleFromHtml(
        'https://example.com/posts/blocker',
        '阻断穿透测试',
        buildWithBlocker(b.markup),
      );
      expect(res.ok, b.name).toBe(true);
      if (!res.ok) continue;
      expect(res.article.markdown, `${b.name} markdown`).not.toContain('Should Not Leap A');
      expect(res.article.html, `${b.name} html`).not.toContain('Should Not Leap A');
    }
  });

  it('M1：转义 XSS、末尾反斜杠、方括号、URL 括号与段落标题块级语法触发字符', async () => {
    const nastyHtml = `<!doctype html>
    <html>
    <head><title>特殊字符安全测试</title></head>
    <body>
      <main>
        <article>
          <h1>特殊字符安全测试</h1>
          <p>这是一篇用于验证文末推荐块 HTML 与 Markdown 安全转义的测试文章，确保特殊字符不会破坏链接或注入原始标签。</p>
          <p>第二段继续充实正文内容，保证 Defuddle 稳定识别主文章。</p>
        </article>
        <div class="wrap">
          <p># Not a heading &lt;img src=x&gt; 'quote'</p>
          <ul>
            <li><a href="/post_(1)?q=a\\b">Title [demo] &lt;script&gt;alert(1)&lt;/script&gt; \\</a></li>
            <li><a href="/post_(2)">Second &gt; safe 'item'</a></li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://example.com/posts/security',
      '特殊字符安全测试',
      nastyHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    // 段落标题不触发 Markdown 标题语法且转义 HTML 标签
    expect(res.article.markdown).toContain("\\# Not a heading &lt;img src=x&gt; 'quote'");
    // 标题中先转义反斜杠再转义方括号，且转义 <script>
    expect(res.article.markdown).toContain(
      '- [Title \\[demo\\] &lt;script&gt;alert(1)&lt;/script&gt; \\\\](https://example.com/post_%281%29?q=a%5Cb)',
    );
    expect(res.article.markdown).not.toContain('<script>');
    expect(res.article.html).not.toContain('<script>');
    expect(res.article.html).toContain('&lt;script&gt;alert(1)&lt;/script&gt;');
    expect(res.article.html).toContain('&#39;quote&#39;');
    expect(res.article.html).toContain('&#39;item&#39;');

    // 验证 > / - / --- 段落标题均被安全转义，不误触发引用/列表/分隔线
    for (const [rawHeading, expectedLine] of [
      ['&gt; Related quote', '&gt; Related quote'],
      ['- Related dash', '\\- Related dash'],
      ['---', '\\---'],
    ] as const) {
      const hRes = await extractArticleFromHtml(
        'https://example.com/posts/heading-syntax',
        '标题语法转义',
        `<!doctype html><html><head><title>标题语法转义</title></head><body><main><article><h1>标题语法转义</h1><p>这是一篇正文长度充足的文章，用于测试不同块级前缀引导语的 Markdown 转义效果。</p><p>第二段继续充实正文长度。</p></article><div class="wrap"><p>${rawHeading}</p><ul><li><a href="/p1">Article One</a></li><li><a href="/p2">Article Two</a></li></ul></div></main></body></html>`,
      );
      expect(hRes.ok).toBe(true);
      if (hRes.ok) {
        expect(hRes.article.markdown).toContain(`\n\n${expectedLine}\n\n- [Article One]`);
      }
    }
  });

  it('M2：支持 <base href> 解析，且正文前部段落顺带引用 2/3 条链接时不误吞文末推荐块', async () => {
    const baseAndCitationsHtml = `<!doctype html>
    <html>
    <head>
      <title>正文多处顺带引用测试</title>
      <base href="https://stephango.com/essays/">
    </head>
    <body>
      <main>
        <article>
          <h1>40 questions to ask yourself every year</h1>
          <p>In my earlier note on <a href="40-questions-decade">thinking by decades</a> and another essay on <a href="concise">writing concisely</a>, I explored long-term reflection habits.</p>
          <p>Every year I sit down in December and go through all forty questions carefully to capture honest observations about work, health, friendships, and curiosity.</p>
          <p>Writing these answers down in plain text makes it effortless to revisit past years and notice how your priorities gradually evolve over time.</p>
        </article>
        <div class="wrap">
          <p>You might also enjoy</p>
          <ul>
            <li><a href="40-questions-decade">40 questions to ask yourself every decade</a></li>
            <li><a href="concise">Concise explanations accelerate progress</a></li>
            <li><a href="buy-wisely">Buy wisely</a></li>
          </ul>
        </div>
      </main>
    </body>
    </html>`;

    const res = await extractArticleFromHtml(
      'https://stephango.com/40-questions',
      '40 questions to ask yourself every year',
      baseAndCitationsHtml,
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;

    expect(res.article.html).toContain('data-fullfold-related="true"');
    expect(res.article.markdown).toContain('You might also enjoy');
    expect(res.article.markdown).toContain(
      '- [40 questions to ask yourself every decade](https://stephango.com/essays/40-questions-decade)',
    );
    expect(res.article.markdown).toContain(
      '- [Concise explanations accelerate progress](https://stephango.com/essays/concise)',
    );
    expect(res.article.markdown).toContain(
      '- [Buy wisely](https://stephango.com/essays/buy-wisely)',
    );
  });

  it('M3 与边界结构：块级子元素拼接不粘连、带属性 <hr> 不重复、无 <main>/空 <article>/多 <article> 不误触发、隐藏 <main> 回退 role=main', async () => {
    // 1. <li> 内块级子元素 <h3> + <p> 之间有空格不粘连，且正文末尾 <hr class="divider"> 不重复输出 <hr>
    const blockChildrenHtml = `<!doctype html>
    <html>
    <head><title>块级子元素测试</title></head>
    <body>
      <main hidden><article><p>隐藏的主区域不应该被选中。</p></article></main>
      <div role="main">
        <article>
          <h1>块级子元素测试</h1>
          <p>这是正文第一段，用来测试隐藏 main 回退到可见 role=main、块级子元素空格拼接以及带属性 hr 去重。</p>
          <p>第二段继续充实正文长度，确保 Defuddle 完整提取正文内容。</p>
          <hr class="divider">
        </article>
        <div class="wrap">
          <p>Further reading</p>
          <ul>
            <li><h3><a href="/posts/a">First Principles</a></h3><p>2026-01</p></li>
            <li><h3><a href="/posts/b">Clear Writing</a></h3><p>2026-02</p></li>
          </ul>
        </div>
      </div>
    </body>
    </html>`;

    const blockRes = await extractArticleFromHtml(
      'https://example.com/posts/current',
      '块级子元素测试',
      blockChildrenHtml,
    );
    expect(blockRes.ok).toBe(true);
    if (!blockRes.ok) return;
    expect(blockRes.article.markdown).toContain(
      '- [First Principles](https://example.com/posts/a) 2026-01',
    );
    expect(blockRes.article.markdown).toContain(
      '- [Clear Writing](https://example.com/posts/b) 2026-02',
    );
    expect(blockRes.article.html).not.toContain('First Principles2026-01');
    expect(blockRes.article.html).not.toMatch(/<hr[^>]*>\s*<\/article>\s*<hr>/i);

    // 2. 无 <main> 时不触发
    const noMainHtml = `<!doctype html><html><head><title>无 main</title></head><body>
      <article><h1>无 main 测试</h1><p>这是一篇没有 main 包裹的文章正文，长度足够让 Defuddle 正常提取主文章内容。</p><p>第二段补充正文长度。</p></article>
      <div class="wrap"><p>You might also enjoy</p><ul><li><a href="/a">No Main A</a></li><li><a href="/b">No Main B</a></li></ul></div>
    </body></html>`;
    const noMainRes = await extractArticleFromHtml('https://example.com/no-main', '无 main', noMainHtml);
    expect(noMainRes.ok).toBe(true);
    if (noMainRes.ok) {
      expect(noMainRes.article.markdown).not.toContain('No Main A');
    }

    // 3. 多 <article> 列表页不触发
    const multiArticleHtml = `<!doctype html><html><head><title>列表页</title></head><body>
      <main>
        <article><h2>文章一</h2><p>第一篇摘要内容足够长，模拟博客列表页中并列展示的多篇文章卡片。</p></article>
        <article><h2>文章二</h2><p>第二篇摘要内容足够长，模拟博客列表页中并列展示的多篇文章卡片。</p></article>
        <div class="wrap"><p>More</p><ul><li><a href="/a">Multi Article Trailing A</a></li><li><a href="/b">Multi Article Trailing B</a></li></ul></div>
      </main>
    </body></html>`;
    const multiRes = await extractArticleFromHtml('https://example.com/blog', '列表页', multiArticleHtml);
    expect(multiRes.ok).toBe(true);
    if (multiRes.ok) {
      expect(multiRes.article.html).not.toContain('data-fullfold-related');
    }

    // 4. 空 <article>（文本 < 20 字符）不触发
    const emptyArticleHtml = `<!doctype html><html><head><title>空 article</title></head><body>
      <main>
        <article><p>短</p></article>
        <div class="wrap"><p>You might also enjoy</p><ul><li><a href="/a">Empty Art A</a></li><li><a href="/b">Empty Art B</a></li></ul></div>
      </main>
    </body></html>`;
    const emptyRes = await extractArticleFromHtml('https://example.com/empty', '空 article', emptyArticleHtml);
    if (emptyRes.ok) {
      expect(emptyRes.article.html).not.toContain('data-fullfold-related');
    }
  });
});

describe('误报杂图过滤', () => {
  it('extractInlineImages 过滤追踪像素、追踪域名与小 SVG 图标，保留正常插图', () => {
    const urls = extractInlineImages(
      `<p>
        <img src="https://example.com/1x1.gif" width="1" height="1">
        <img src="https://www.google-analytics.com/collect.gif">
        <img src="https://example.com/pixel.gif">
        <img src="https://example.com/icon.svg" width="16" height="16">
        <img src="https://example.com/illustration.svg" width="800" height="600">
        <img src="https://example.com/photo.jpg">
        <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" data-src="https://example.com/real.png">
      </p>`,
      'https://example.com/article',
    );
    expect(urls).toEqual([
      'https://example.com/illustration.svg',
      'https://example.com/photo.jpg',
      'https://example.com/real.png',
    ]);
  });

  it('合并快照图片时再次剔除 X 头像 / 表情 / UI 资源与追踪像素', () => {
    const article: ExtractedArticle = {
      title: 'X 推文',
      author: null,
      published_at: null,
      excerpt: null,
      site: 'x.com',
      cover: null,
      markdown: '正文',
      html: '',
      text: '正文',
      inlineImages: ['https://pbs.twimg.com/media/Main.jpg?name=orig'],
      wordCount: 2,
    };
    attachSnapshotDocument(article, '<p>snapshot</p>', [
      'https://pbs.twimg.com/profile_images/1/avatar.jpg',
      'https://pbs.twimg.com/emoji/v2/svg/1f600.svg',
      'https://abs.twimg.com/favicon.ico',
      'https://www.google-analytics.com/collect.gif',
      'https://pbs.twimg.com/media/Quote.jpg?name=orig',
    ]);
    expect(article.inlineImages).toEqual([
      'https://pbs.twimg.com/media/Main.jpg?name=orig',
      'https://pbs.twimg.com/media/Quote.jpg?name=orig',
    ]);
  });
});

/* ================================================================== */
/* 工单 #79：普通网页正文原位视频（GitHub 无后缀直链 / canvas 截帧封面）    */
/* ================================================================== */

describe('普通网页正文视频', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    document.title = '';
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  const longText =
    '这是一段足够长的正文，用来确保 Defuddle 能稳定识别文章主体，不会把整页判定为空内容或导航页。';

  it('GitHub 无后缀 <video src> 保留直链并原位输出 <video data-ff-id>', () => {
    document.title = 'Issue #79';
    document.body.innerHTML = `
      <main><article>
        <h1>Issue #79</h1>
        <p>${longText}</p>
        <video src="https://github.com/user-attachments/assets/9f0c1e2a-aaaa-bbbb-cccc-ddddeeeeffff"></video>
        <p>${longText}</p>
      </article></main>`;
    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.article.markdown).toContain('<video data-ff-id="v1"></video>');
    expect(res.article.markdown).not.toContain('fullfold.invalid');
    expect(res.article.videos).toEqual([
      expect.objectContaining({
        id: 'v1',
        pageUrl: expect.any(String),
        mediaUrl: 'https://github.com/user-attachments/assets/9f0c1e2a-aaaa-bbbb-cccc-ddddeeeeffff',
        platform: 'generic',
      }),
    ]);
  });

  it('blob: 视频无 poster 时用 canvas 首帧作为 poster_data_base64', () => {
    document.title = 'Blob 视频页';
    document.body.innerHTML = `
      <main><article>
        <h1>Blob 视频页</h1>
        <p>${longText}</p>
        <video src="blob:https://example.com/stream/1"></video>
        <p>${longText}</p>
      </article></main>`;
    const video = document.querySelector('video')!;
    Object.defineProperties(video, {
      readyState: { value: 2, configurable: true },
      videoWidth: { value: 1280, configurable: true },
      videoHeight: { value: 720, configurable: true },
    });
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      drawImage,
    } as unknown as CanvasRenderingContext2D);
    vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockReturnValue(
      'data:image/jpeg;base64,YQ==',
    );

    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(drawImage).toHaveBeenCalledOnce();
    expect(res.article.markdown).toContain('<video data-ff-id="v1"></video>');
    expect(res.article.videos?.[0]).toEqual(
      expect.objectContaining({
        id: 'v1',
        posterDataBase64: 'data:image/jpeg;base64,YQ==',
        width: 1280,
        height: 720,
      }),
    );
    // blob: 是页面临时地址，绝不当作可下载直链写进载荷。
    expect(res.article.videos?.[0]?.mediaUrl).toBeUndefined();
  });

  it('侧栏/广告容器里的视频不进入正文', () => {
    document.title = '带侧栏视频的文章';
    document.body.innerHTML = `
      <aside class="sidebar"><video src="https://example.com/side.mp4"></video></aside>
      <main><article>
        <h1>带侧栏视频的文章</h1>
        <p>${longText}</p>
        <p>${longText}</p>
      </article></main>`;
    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.article.markdown).not.toContain('<video');
    expect(res.article.videos ?? []).toHaveLength(0);
  });

  it('相对 video src 按页面地址补全成 http(s) 直链', () => {
    document.title = '相对路径视频';
    document.body.innerHTML = `
      <main><article>
        <h1>相对路径视频</h1>
        <p>${longText}</p>
        <video src="/media/clip.mp4" poster="/img/cover.jpg"></video>
        <p>${longText}</p>
      </article></main>`;
    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const video = res.article.videos?.[0];
    // 旧实现直接读 src 属性，相对路径不是 http(s) 就被丢掉，视频变成「没有直链」。
    expect(video?.mediaUrl).toMatch(/^https?:\/\/.+\/media\/clip\.mp4$/);
    expect(res.article.markdown).toContain(`poster="${video?.poster}"`);
  });

  it('GitHub Issue 主帖的 .comment-body.markdown-body 是正文，视频绝不当评论区噪声误杀', () => {    document.title = 'Issue #79：主帖视频';
    document.body.innerHTML = `
      <main><article>
        <h1>Issue #79：主帖视频</h1>
        <div class="comment-body markdown-body">
          <p>${longText}</p>
          <video src="https://github.com/user-attachments/assets/1111-2222"></video>
          <p>${longText}</p>
        </div>
        <div class="timeline-comment"><div class="comment-body markdown-body">
          <video src="https://github.com/user-attachments/assets/3333-4444"></video>
        </div></div>
      </article></main>`;
    const res = extractArticleFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    // 主帖视频保留；.timeline-comment 里的评论区视频被精确剔除。
    expect(res.article.markdown).toContain(
      '<video data-ff-id="v1"></video>',
    );
    expect(res.article.videos?.map((video) => video.mediaUrl)).toEqual([
      'https://github.com/user-attachments/assets/1111-2222',
    ]);
  });
});

/* 工单 #79 复核对：正文视频还原的上限、$ 注入与独立成段                 */

describe('正文视频还原：上限、$ 注入与独立成段', () => {
  const candidate = (index: number, poster?: string) => ({
    placeholder: `https://fullfold.invalid/inline-video/${index}`,
    video: {
      pageUrl: 'https://example.com/post',
      ...(poster ? { poster } : {}),
      platform: 'generic' as const,
    },
  });

  it('超过 24 个视频时不再生成标签，Markdown 与 videos[] 严格对齐', () => {
    const candidates = Array.from({ length: MAX_ARTICLE_VIDEOS + 3 }, (_, i) =>
      candidate(i + 1, `https://example.com/poster-${i + 1}.jpg`),
    );
    const placeholderHtml = (value: { placeholder: string }): string =>
      `<video src="${value.placeholder}"></video>`;
    const restored = restoreInlineVideoPlaceholders(
      candidates.map(placeholderHtml).join(''),
      candidates.map(placeholderHtml).join('\n\n'),
      candidates,
    );
    expect(restored.videos).toHaveLength(MAX_ARTICLE_VIDEOS);
    expect(restored.markdown).toContain('data-ff-id="v24"');
    // 第 25 个占位必须彻底消失：绝不留没有 videos[] 条目的孤立标签。
    expect(restored.markdown).not.toContain('data-ff-id="v25"');
    expect(restored.html).not.toContain(candidates[MAX_ARTICLE_VIDEOS].placeholder);
    expect(restored.markdown).not.toContain(candidates[MAX_ARTICLE_VIDEOS].placeholder);
  });

  it('poster 含 $& / $$ / $\' 时按字面写回，绝不当替换模板展开', () => {
    const poster = "https://example.com/cover.jpg?x=$&y=$$z=$'";
    const placeholder = '<video src="https://fullfold.invalid/inline-video/1"></video>';
    const restored = restoreInlineVideoPlaceholders(placeholder, placeholder, [
      candidate(1, poster),
    ]);
    const expected = `<video data-ff-id="v1" poster="${poster}"></video>`;
    expect(restored.videos).toHaveLength(1);
    expect(restored.markdown).toContain(expected);
    expect(restored.html).toContain(expected);
  });

  it('<p>文字 <video> 文字</p> 拆出独立视频段落，前后严格空行', () => {
    const placeholder = '<video src="https://fullfold.invalid/inline-video/1"></video>';
    const restored = restoreInlineVideoPlaceholders(
      `<p>前文 ${placeholder} 后文</p>`,
      `<p>前文 ${placeholder} 后文</p>`,
      [candidate(1, 'https://example.com/p.jpg')],
    );
    const lines = restored.markdown.split('\n');
    const at = lines.findIndex((line) => line.includes('data-ff-id="v1"'));
    expect(at).toBeGreaterThan(0);
    expect(lines[at - 1]).toBe('');
    expect(lines[at + 1]).toBe('');
    expect(lines[at]).toBe(
      '<video data-ff-id="v1" poster="https://example.com/p.jpg"></video>',
    );
    expect(restored.markdown).toContain('前文');
    expect(restored.markdown).toContain('后文');
  });
});
