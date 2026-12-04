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
