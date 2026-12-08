// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  cleanupBrokenMarkdownBreaks,
  extractArticleFromHtml,
  extractArticleFromLiveDocument,
  extractInlineImages,
  extractXPostFromHtml,
  htmlToText,
  hydrateLazyImagesInHtml,
} from '../src/lib/article';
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
    expect(urls).toEqual(['https://example.com/a.jpg', 'https://cdn.example.com/b.jpg']);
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
    expect(post!.inlineImages).toEqual(['https://pbs.twimg.com/media/Abc123?format=jpg&name=large']);
    expect(post!.cover).toBe('https://pbs.twimg.com/media/Abc123?format=jpg&name=large');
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
});
