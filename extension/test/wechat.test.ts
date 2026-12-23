// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  cleanWechatUrl,
  isWechatUrl,
  normalizeWechatImageUrl,
  wechatArticleKey,
  wechatArticleMeta,
  wechatIdentityMismatch,
  wechatLongContent,
  wechatMarkdownExcerpt,
  wechatPageKind,
  wechatPicturePost,
  wechatPublishedDate,
  wechatSiteAdapter,
} from '../src/lib/sites/wechat';
import { buildSnapshotDocument } from '../src/lib/snapshot';
import { upgradeImageUrl } from '../src/lib/imageFetch';
import { findAdapter } from '../src/lib/sites/registry';
import { readMainWorldState } from '../src/lib/sites/mainWorld';
import { stripWechatHiddenStyle } from '../src/lib/sites/wechatSnapshot';

const LONG_URL =
  'https://mp.weixin.qq.com/s?__biz=MzA5&mid=2650000001&idx=1&sn=abc&chksm=deadbeef&scene=21&mpshare=1&from=timeline#rd';

const LONG_HTML = `<!doctype html><html lang="zh"><head><meta charset="utf-8">
<title>长文标题 - 微信公众平台</title>
<meta property="og:title" content="长文标题">
<meta name="author" content="张三">
<meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_jpg/cover/0?wx_fmt=jpeg&tp=webp">
</head><body>
<div id="img-content"><div id="js_article">
  <div class="rich_media_meta_list">
    <span id="js_name">测试公众号</span>
    <a id="js_author_name">张三</a>
    <em id="publish_time">2026-12-01 10:20</em>
  </div>
  <div id="js_content" style="visibility: hidden; opacity: 0;">
    <p>第一段正文<span>\u200b</span>。</p>
    <p><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&amp;tp=webp" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E"></p>
    <div class="code-snippet__fix code-snippet__js">
      <ul class="code-snippet__line-index code-snippet__js"><li>1</li><li>2</li></ul>
      <pre data-lang="js"><code>const a = 1;<br>const b = 2;</code></pre>
    </div>
    <iframe class="video_iframe" data-src="https://mp.weixin.qq.com/mp/videoplayer?vid=1" data-title="浪花" data-duration="12"></iframe>
    <mpvoice data-title="朗读" data-duration="30"></mpvoice>
    <p>结尾。</p>
  </div>
</div>
<div id="js_bottom_ad_area">广告区</div>
<div class="rich_media_tool">点赞 在看</div>
<div class="more_read_box">推荐阅读</div>
<div id="js_cmt_container">留言区</div>
<div id="js_pc_qr_code">二维码</div>
</div>
</body></html>`;

function writePage(html: string): void {
  document.open();
  document.write(html);
  document.close();
}

describe('微信公众号 URL 识别', () => {
  it('只认内容页，后台与其它子域一律不匹配', () => {
    expect(isWechatUrl('https://mp.weixin.qq.com/s/AbCdEf123')).toBe(true);
    expect(isWechatUrl('https://mp.weixin.qq.com/s?__biz=MzA1&mid=1&idx=1&sn=x')).toBe(true);
    expect(isWechatUrl('https://mp.weixin.qq.com/cgi-bin/home?t=home')).toBe(false);
    expect(isWechatUrl('https://mp.weixin.qq.com/mp/profile_ext?action=home')).toBe(false);
    expect(isWechatUrl('https://open.weixin.qq.com/connect/oauth2/authorize')).toBe(false);
    expect(isWechatUrl('https://developers.weixin.qq.com/doc/')).toBe(false);
    expect(isWechatUrl('https://evil-mp.weixin.qq.com/s/abc')).toBe(false);
    expect(isWechatUrl('https://mp.weixin.qq.com/')).toBe(false);
    expect(findAdapter('https://mp.weixin.qq.com/s/abc')?.id).toBe('wechat');
    expect(findAdapter('https://open.weixin.qq.com/x')).toBeNull();
  });

  it('身份键与串篇保护', () => {
    expect(wechatArticleKey('https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3')).toBe(
      'long:MzA1:2:3',
    );
    expect(wechatArticleKey('https://mp.weixin.qq.com/s/AbCdEf')).toBe('short:AbCdEf');
    // 同一篇：不误判
    expect(
      wechatIdentityMismatch(
        'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3&sn=x',
        'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3&sn=y',
      ),
    ).toBe(false);
    // 不同篇：降级 DOM
    expect(
      wechatIdentityMismatch(
        'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3',
        'https://mp.weixin.qq.com/s?__biz=MzA1&mid=999&idx=3',
      ),
    ).toBe(true);
    // 短链页面 + 长参 msg_link 是常态：不能直接判串篇
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3'),
    ).toBe(false);
    // `&amp;` 转义的 msg_link 先还原再比对
    expect(
      wechatIdentityMismatch(
        'https://mp.weixin.qq.com/s/AbCdEf',
        'https://mp.weixin.qq.com/s?__biz=MzA1&amp;mid=2&amp;idx=3',
        { canonicalUrl: 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3&sn=x' },
      ),
    ).toBe(false);
    // canonical 长参与 msg_link 一致：同一篇
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3', {
        canonicalUrl: 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3&sn=x',
      }),
    ).toBe(false);
    // canonical 长参与 msg_link 不一致：真串篇
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3', {
        canonicalUrl: 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=999&idx=3',
      }),
    ).toBe(true);
    // 没有 canonical 时退回标题冲突判定
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3', {
        title: '周末的浪花',
        worldTitle: '完全不同的另一篇',
      }),
    ).toBe(true);
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3', {
        title: '周末的浪花',
        worldTitle: '周末的浪花 - 海边公众号',
      }),
    ).toBe(false);
    expect(wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', '')).toBe(false);
  });

  it('发布时间：publish_time 文本、ct 秒级时间戳与字符串日期都能识别', () => {
    expect(wechatPublishedDate('2026-12-01 10:20', null)).toBe('2026-12-01');
    expect(wechatPublishedDate('', 1586599200)).toBe('2020-04-11');
    // 部分模板只挂 oriCreateTime（秒级时间戳字符串）
    expect(wechatPublishedDate('', '1586599200')).toBe('2020-04-11');
    expect(wechatPublishedDate('', '2020-04-11 18:00')).toBe('2020-04-11');
    expect(wechatPublishedDate('', null)).toBeNull();
  });

  it('规范链接只清一次性追踪参数', () => {
    const cleaned = cleanWechatUrl(LONG_URL);
    expect(cleaned).toContain('__biz=MzA5');
    expect(cleaned).toContain('mid=2650000001');
    expect(cleaned).toContain('idx=1');
    expect(cleaned).toContain('sn=abc');
    expect(cleaned).not.toContain('chksm');
    expect(cleaned).not.toContain('scene=');
    expect(cleaned).not.toContain('mpshare');
    expect(cleaned).not.toContain('from=');
    expect(cleaned).not.toContain('#rd');
    expect(cleanWechatUrl('https://mp.weixin.qq.com/s/AbCdEf')).toBe('https://mp.weixin.qq.com/s/AbCdEf');
  });

  it('图片升级只在有明确 wx_fmt 时去掉强制 webp', () => {
    expect(
      upgradeImageUrl(
        'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&tp=webp&wxfrom=5',
      ),
    ).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&wxfrom=5');
    // 没有 wx_fmt 的签名链接原样保留，避免 404。
    const signed = 'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?tp=webp&wxfrom=5';
    expect(upgradeImageUrl(signed)).toBe(signed);
    // 其它图床不动
    expect(upgradeImageUrl('https://cdn.example.com/a.jpg?tp=webp')).toBe(
      'https://cdn.example.com/a.jpg?tp=webp',
    );
    expect(upgradeImageUrl('//mmbiz.qpic.cn/a/0?wx_fmt=png&tp=webp')).toBe(
      'https://mmbiz.qpic.cn/a/0?wx_fmt=png',
    );
  });
});

describe('公众号长文提取', () => {
  beforeEach(() => {
    writePage(LONG_HTML);
  });

  it('元信息：标题/公众号/作者/日期/封面/规范链接', () => {
    const meta = wechatArticleMeta(document, LONG_URL, {
      nickname: '主世界公众号',
      author: '张三',
      ct: 1764560000,
      msg_cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/cover2/0?wx_fmt=jpeg',
    });
    expect(meta.title).toBe('长文标题');
    expect(meta.account).toBe('测试公众号');
    // 作者与公众号不同：按「作者 · 公众号」呈现
    expect(meta.author).toBe('张三 · 测试公众号');
    expect(meta.publishedAt).toBe('2026-12-01');
    expect(meta.cover).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/cover2/0?wx_fmt=jpeg');
    expect(meta.sourceUrl).not.toContain('chksm');
  });

  it('正文：懒加载图还原、行号列剥离、底部杂项与占位卡', async () => {
    const result = await wechatSiteAdapter.extractArticle(document, window, LONG_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('长文标题');
    expect(article.markdown).toContain('第一段正文');
    expect(article.markdown).toContain('结尾。');
    // 高清图（去掉 tp=webp）
    expect(article.markdown).toContain('mmbiz_jpg/abc/640?wx_fmt=jpeg');
    expect(article.markdown).not.toContain('tp=webp');
    expect(article.markdown).not.toContain('data:image/svg');
    // 行号列不得混进代码
    expect(article.markdown).not.toMatch(/^1\s*$/m);
    expect(article.markdown).not.toMatch(/^2\s*$/m);
    expect(article.markdown).toContain('const a = 1;');
    // 占位卡片
    expect(article.markdown).toContain('微信视频号');
    expect(article.markdown).toContain('浪花');
    expect(article.markdown).toContain('微信音频');
    expect(article.markdown).toContain('在原网页查看');
    // 占位卡外链用规范链接，不带 chksm/scene 等一次性参数
    expect(article.markdown).not.toContain('chksm');
    // 底部杂项不进正文
    expect(article.markdown).not.toContain('广告区');
    expect(article.markdown).not.toContain('推荐阅读');
    expect(article.markdown).not.toContain('留言区');
    expect(article.markdown).not.toContain('二维码');
    // 零宽字符清理
    expect(article.markdown).not.toContain('\u200b');
    // 快照必须保留原排版
    expect(article.snapshotHtml).toContain('data-fullfold-wechat');
    expect(article.snapshotHtml).toContain('id="js_content"');
    expect(article.inlineImages).toContain('https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg');
    // 同一张图只出现一次，且正文与快照使用完全相同的地址（不重复下载）
    const bodyImage = article.inlineImages.filter((url) => url.includes('mmbiz_jpg/abc/640'));
    expect(bodyImage).toHaveLength(1);
    expect(article.snapshotHtml).toContain(`src="${bodyImage[0]}"`);
  });

  it('正文图收集：只收 #js_content 且升级高清', async () => {
    const result = await wechatSiteAdapter.collectImages?.(document, window, LONG_URL, {});
    expect(result?.images.map((image) => image.url)).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg',
    ]);
    expect(result?.images[0]?.previewUrl).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg');
  });

  it('识别条：长文默认「文章」页签', () => {
    const probe = wechatSiteAdapter.probe(document, LONG_URL, null);
    expect(probe?.pageKind).toBe('article');
    expect(probe?.badgeText).toContain('长文');
    expect(probe?.preferredTab).toBe('article');
  });
});

describe('普通长文带图片清单（真页回归：不得误判小绿书）', () => {
  const URL = 'https://mp.weixin.qq.com/s/NormalLongWithPictureList';
  const paragraphs = Array.from(
    { length: 6 },
    (_, index) =>
      `<p>第 ${index + 1} 段：这是一篇普通公众号长文的正文，页面数据里同样会带 picture_page_info_list 用于相册预览，但它不是小绿书图片帖，必须完整提取全文并生成离线快照。</p>`,
  ).join('');
  const HTML = `<!doctype html><html><head><meta charset="utf-8">
    <title>普通长文 - 微信公众平台</title>
    <meta property="og:title" content="普通长文">
    <meta name="author" content="张三">
    <meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_jpg/cover/0?wx_fmt=jpeg">
  </head><body>
  <div id="img-content"><div id="js_article">
    <h1 id="activity-name">普通长文</h1>
    <span id="js_name">测试公众号</span>
    <em id="publish_time">2026-12-01 10:20</em>
    <div id="js_content">
      ${paragraphs}
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/body/640?wx_fmt=jpeg&amp;tp=webp" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E"></p>
      <p>最后一段：全文到这里结束。</p>
    </div>
  </div></div></body></html>`;

  const WORLD = {
    item_show_type: '0',
    msg_title: '普通长文',
    msg_desc: '一句很短的摘要，不能当正文。',
    nickname: '测试公众号',
    msg_link: URL,
    picture_page_info_list: [{ cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/preview/0?wx_fmt=jpeg' }],
  };

  beforeEach(() => {
    writePage(HTML);
  });

  it('item_show_type=0 且有长正文时按长文识别，不因图片清单判成图片帖', () => {
    expect(wechatPageKind(document, WORLD)).toBe('article');
    const probe = wechatSiteAdapter.probe(document, URL, WORLD);
    expect(probe?.pageKind).toBe('article');
    expect(probe?.badgeText).toContain('长文');
  });

  it('完整提取全文并生成离线快照，正文不再被截断', async () => {
    const result = await wechatSiteAdapter.extractArticle(document, window, URL, { mainWorld: WORLD });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.markdown).toContain('第 1 段');
    expect(article.markdown).toContain('第 6 段');
    expect(article.markdown).toContain('最后一段：全文到这里结束。');
    expect(article.markdown.length).toBeGreaterThan(400);
    expect(article.snapshotHtml).toContain('data-fullfold-wechat');
    expect(article.snapshotHtml).toContain('id="js_content"');
    // 页面数据里的相册预览图不是正文配图
    expect(article.markdown).not.toContain('mmbiz_jpg/preview');
    expect(article.markdown).toContain('mmbiz_jpg/body/640?wx_fmt=jpeg');
  });

  it('只有类型缺失时才允许图片清单兜底；短图文仍按图片帖处理', () => {
    writePage('<!doctype html><html><body><div id="js_content"><p>短短一句</p></div></body></html>');
    expect(wechatPageKind(document, { ...WORLD, item_show_type: null })).toBe('picture');
    // 明确是普通图文（"0"）且没有长正文：也不凭图片清单改判
    expect(wechatPageKind(document, WORLD)).toBe('article');
  });
});

describe('公众号整页快照', () => {
  it('解除隐藏、占位图回退 data-src、剔除底部杂项', () => {
    writePage(LONG_HTML);
    const snapshot = buildSnapshotDocument(document, LONG_URL);
    // 反隐身：内联隐藏被清掉，并补了强制可见样式
    expect(snapshot.html).toContain('data-fullfold-wechat');
    expect(snapshot.html).toMatch(/#js_content,#img-content\{visibility:visible!important/);
    expect(snapshot.html).not.toMatch(/id="js_content"[^>]*visibility:\s*hidden/i);
    // 占位图必须换成真实 data-src，并进入 images 下载清单
    expect(snapshot.html).toContain('mmbiz_jpg/abc/640?wx_fmt=jpeg');
    expect(snapshot.html).not.toContain('data:image/svg');
    // 快照与正文共用同一升级地址（去掉强制 webp），同一张图只下载一次。
    expect(snapshot.images).toEqual(['https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg']);
    expect(snapshot.html).toContain(
      'src="https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg"',
    );
    // 正文 img 与快照 img 完全同址（meta og:image 不参与下载，保留原样）
    const parsed = new DOMParser().parseFromString(snapshot.html, 'text/html');
    const contentImage = parsed.querySelector('#js_content img');
    expect(contentImage?.getAttribute('src')).toBe(
      'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg',
    );
    // 底部杂项全部剔除
    for (const junk of ['js_bottom_ad_area', 'rich_media_tool', 'more_read_box', 'js_cmt_container', 'js_pc_qr_code']) {
      expect(snapshot.html).not.toContain(junk);
    }
    expect(snapshot.html).not.toContain('<script');
  });
});

describe('公众号排版器假标题', () => {
  it('「01 现状」横排装饰块合并为单行二级标题', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <section class="fake-title"><span>01</span><span>现状</span></section>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/FakeTitle');
    expect(content.markdown).toContain('## 01 现状');
    expect(content.markdown).not.toContain('01\n现状');
  });

  it('大字号加粗独立短行还原为二级标题', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p style="font-size:24px;font-weight:700">更大的标题</p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/LargeTitle');
    expect(content.markdown).toContain('## 更大的标题');
  });

  it('带图、长句、句号结尾、列表与正规标题都不误伤', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <section><span>02</span><span><img src="https://mmbiz.qpic.cn/a.jpg"></span></section>
      <section><span>03</span><span>这是一段很长的正文内容，不应该被改成标题，因为它还在继续说明问题</span></section>
      <section><span>04</span><span>句号结尾。</span></section>
      <ul><li>05</li><li>列表项</li></ul>
      <h2>正规标题</h2>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/NoFakeHeading');
    expect(content.markdown).toContain('## 正规标题');
    expect(content.markdown).not.toContain('## 02');
    expect(content.markdown).not.toContain('## 03');
    expect(content.markdown).not.toContain('## 04');
    expect(content.markdown).not.toContain('## 05');
  });
});

describe('公众号非加粗大字小节标题', () => {
  it('20px 非加粗短行还原为二级标题', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p style="margin-top: 32px; margin-bottom: 16px;"><span style="font-size: 20px;">一、爬虫更新</span></p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/PlainLargeTitle');
    expect(content.markdown).toContain('## 一、爬虫更新');
    expect(content.html).toContain('<h2>一、爬虫更新</h2>');
  });

  it('17px 加粗正文不升级为标题', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p><span style="font-size: 17px; font-weight: 700;">这是一段加粗的普通正文</span></p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/BoldBody');
    expect(content.markdown).not.toContain('## 这是一段加粗的普通正文');
    expect(content.html).not.toContain('<h2>这是一段加粗的普通正文</h2>');
  });

  it('20px 长句或带句号的正文不升级', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p style="font-size: 20px;">这是一段很长的正文内容，不应该被改成标题，因为它还在继续说明问题</p>
      <p style="font-size: 20px;">这句话以句号结尾。</p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/LargeBody');
    expect(content.markdown).not.toContain('## 这是一段很长的正文内容');
    expect(content.markdown).not.toContain('## 这句话以句号结尾');
    expect(content.html).not.toContain('<h2>这句话以句号结尾。</h2>');
  });

  it('img-title 24px 图注不升级', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p class="img-title" style="font-size: 24px;">海边日落</p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/ImgTitleLarge');
    expect(content.markdown).not.toContain('## 海边日落');
    expect(content.html).not.toContain('<h2>海边日落</h2>');
  });
});

describe('公众号图片地址归一化', () => {
  it('去掉 #imgIndex 锚点与 wxfrom / wx_lazy 追踪参数，保留 wx_fmt', () => {
    expect(
      normalizeWechatImageUrl(
        'https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1#imgIndex=0',
      ),
    ).toBe('https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png');
    expect(
      normalizeWechatImageUrl('https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png&wxtype=webp'),
    ).toBe('https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png');
    expect(normalizeWechatImageUrl('https://cdn.example.com/a.jpg?wxfrom=5#x')).toBe(
      'https://cdn.example.com/a.jpg?wxfrom=5#x',
    );
  });

  it('Markdown 与 inlineImages 使用同一份归一化地址（封面 /0 与正文 /640 同源变体）', () => {
    writePage(`<!doctype html><html><head><meta charset="utf-8">
      <title>图片归一化</title>
      <meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png&wxfrom=5">
      </head><body><div id="img-content"><div id="js_article">
      <h1 id="activity-name">图片归一化</h1><span id="js_name">测试公众号</span>
      <div id="js_content">
        <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
        <img data-src="https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1#imgIndex=0" alt="正文图">
        <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
      </div></div></div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/NormalizeImage');
    const meta = wechatArticleMeta(document, 'https://mp.weixin.qq.com/s/NormalizeImage');
    const bodyUrl = 'https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png';
    expect(meta.cover).toBe('https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png');
    expect(content.images).toEqual([bodyUrl]);
    expect(content.markdown).toContain(`(${bodyUrl})`);
    expect(content.markdown).not.toContain('wxfrom');
    expect(content.markdown).not.toContain('imgIndex');
  });
});

describe('公众号小绿书图片帖', () => {
  const PICTURE_HTML = `<!doctype html><html><head><meta charset="utf-8"><title>图片帖</title></head><body>
  <div id="img-content"><div id="js_article">
    <h1 id="activity-name">周末的浪花</h1>
    <span id="js_name">海边公众号</span>
    <div id="js_content"><p>今天去了海边，风很大。</p>
      <div id="js_image_content">
        <div class="swiper_item" style="background-image:url('https://mmbiz.qpic.cn/mmbiz_jpg/dom1/0?wx_fmt=jpeg')"></div>
        <div class="swiper_item"><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/dom2/0?wx_fmt=jpeg" src="data:image/gif;base64,R0lGOD"></div>
      </div>
      <a class="js_tag">#海边</a>
    </div>
  </div>
  <div id="js_cmt_container">评论区图片 <img src="https://mmbiz.qpic.cn/mmbiz_jpg/comment/0?wx_fmt=jpeg"></div>
  <div class="more_read_box">推荐 <img src="https://mmbiz.qpic.cn/mmbiz_jpg/recommend/0?wx_fmt=jpeg"></div>
  </div></body></html>`;

  const WORLD = {
    item_show_type: 8,
    msg_title: '周末的浪花',
    nickname: '海边公众号',
    msg_link: 'https://mp.weixin.qq.com/s/PicTuRe1',
    picture_page_info_list: [
      { cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/hi1/0?wx_fmt=jpeg&tp=webp', width: 1080, height: 1440 },
      { cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/hi2/0?wx_fmt=jpeg', width: 1080, height: 1440 },
    ],
  };

  beforeEach(() => {
    writePage(PICTURE_HTML);
  });

  it('主世界高清轮播图保序优先，评论/推荐图不进入', () => {
    const post = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/PicTuRe1', WORLD);
    expect(post.images).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_jpg/hi1/0?wx_fmt=jpeg',
      'https://mmbiz.qpic.cn/mmbiz_jpg/hi2/0?wx_fmt=jpeg',
    ]);
    expect(post.title).toBe('周末的浪花');
    expect(post.desc).toContain('今天去了海边');
    expect(post.tags).toContain('海边');
  });

  it('DOM 兜底：swiper 背景图与懒加载图按轮播顺序', () => {
    const post = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/PicTuRe1', null);
    expect(post.images).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_jpg/dom1/0?wx_fmt=jpeg',
      'https://mmbiz.qpic.cn/mmbiz_jpg/dom2/0?wx_fmt=jpeg',
    ]);
  });

  it('图片帖不保存空白快照，collectImages 返回全套高清图', async () => {
    const url = 'https://mp.weixin.qq.com/s/PicTuRe1';
    const result = await wechatSiteAdapter.extractArticle(document, window, url, { mainWorld: WORLD });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.html).toBe('');
    expect(result.article.snapshotHtml).toBeUndefined();
    expect(result.article.markdown).toContain('mmbiz_jpg/hi1');
    expect(result.article.markdown).toContain('mmbiz_jpg/hi2');
    expect(result.article.markdown).not.toContain('comment');
    expect(result.article.markdown).not.toContain('recommend');
    expect(result.article.markdown).toContain('#海边');

    const collected = await wechatSiteAdapter.collectImages?.(document, window, url, {
      mainWorld: WORLD,
    });
    expect(collected?.images).toHaveLength(2);
    expect(collected?.images[0]?.url).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/hi1/0?wx_fmt=jpeg');
  });

  it('真实结构：图集在 #js_content 之外，清单嵌在 JSON 脚本里', () => {
    writePage(`<!doctype html><html><head><meta charset="utf-8">
      <meta property="og:title" content="真实图片帖">
      </head><body><div id="js_article">
      <div class="img_swiper_area"><div id="img_list">
        <div class="swiper_item"><img id="img_item_placeholder" src="https://mmbiz.qpic.cn/mmbiz_jpg/place/0?wx_fmt=jpeg"></div>
      </div></div>
      <div id="js_content"><div id="js_image_content"><h1 class="rich_media_title">真实图片帖</h1>
        <p id="js_image_desc">描述文字</p></div></div>
      </div>
      <script type="application/json" id="wechat-picture-state">{"picture_page_info_list":[
        {"cdn_url":"https://mmbiz.qpic.cn/mmbiz_jpg/real1/0?wx_fmt=jpeg"},
        {"cdn_url":"https://mmbiz.qpic.cn/mmbiz_jpg/real2/0?wx_fmt=jpeg"}]}</script>
      </body></html>`);
    const post = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/RealPic', null);
    expect(post.title).toBe('真实图片帖');
    expect(post.desc).toBe('描述文字');
    expect(post.images).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_jpg/real1/0?wx_fmt=jpeg',
      'https://mmbiz.qpic.cn/mmbiz_jpg/real2/0?wx_fmt=jpeg',
    ]);
  });

  it('识别条标注图片帖张数并默认「图片」页签', () => {
    const probe = wechatSiteAdapter.probe(document, 'https://mp.weixin.qq.com/s/PicTuRe1', WORLD);
    expect(probe?.pageKind).toBe('picture');
    expect(probe?.badgeText).toContain('图片帖（2 张）');
    expect(probe?.imageCountHint).toBe(2);
    expect(probe?.preferredTab).toBe('images');
    expect(wechatPageKind(document, WORLD)).toBe('picture');
  });

  it('页面 URL 与主世界 msg_link 明显不匹配时降级 DOM', async () => {
    // 两侧都是长参、且 __biz/mid 不同：确定是串篇
    const other = { ...WORLD, msg_link: 'https://mp.weixin.qq.com/s?__biz=MzA5&mid=2650000001&idx=1' };
    const result = await wechatSiteAdapter.extractArticle(
      document,
      window,
      'https://mp.weixin.qq.com/s?__biz=Other&mid=1&idx=1',
      { mainWorld: other },
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    // 用 DOM 兜底图（dom1/dom2），不串用主世界 hi1/hi2
    expect(result.article.markdown).toContain('mmbiz_jpg/dom1');
    expect(result.article.markdown).not.toContain('mmbiz_jpg/hi1');
  });

  it('短链页面 + 长参 msg_link 视为同一篇，主世界数据正常生效', async () => {
    // 真实地址栏多为 /s/<slug>，而 msg_link 是长参：不能误判串篇
    const world = {
      ...WORLD,
      msg_link: 'https://mp.weixin.qq.com/s?__biz=MzA5&mid=2650000001&idx=1&amp;sn=abc',
    };
    const probe = wechatSiteAdapter.probe(document, 'https://mp.weixin.qq.com/s/PicTuRe1', world);
    expect(probe?.badgeText).toContain('图片帖（2 张）');
    const post = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/PicTuRe1', world);
    expect(post.images[0]).toContain('mmbiz_jpg/hi1');
  });
});

describe('微信快照的隐藏样式处理', () => {
  it('只去掉值为 0 的 opacity，0.5 / 0.05 原样保留', () => {
    expect(stripWechatHiddenStyle('visibility: hidden; opacity: 0;')).toBe('');
    expect(stripWechatHiddenStyle('opacity: 0.5; color: red')).toBe('opacity: 0.5; color: red');
    expect(stripWechatHiddenStyle('opacity:0.05')).toBe('opacity:0.05');
    expect(stripWechatHiddenStyle('display: none !important; height: 10px')).toBe('height: 10px');
  });

  it('只解除正文容器自身，内部本来隐藏的浮层保持原样', () => {
    writePage(`<!doctype html><html><head><meta charset="utf-8"><title>隐藏样式</title></head><body>
      <div id="img-content"><div id="js_article">
        <div id="js_content" style="visibility: hidden; opacity: 0; opacity: 0.5;">
          <p>正文</p>
          <div class="hidden-layer" style="visibility: hidden; opacity: 0; display: none;">浮层</div>
        </div>
      </div></div></body></html>`);
    const snapshot = buildSnapshotDocument(document, 'https://mp.weixin.qq.com/s/HiddenStyle');
    const parsed = new DOMParser().parseFromString(snapshot.html, 'text/html');
    const content = parsed.querySelector('#js_content');
    expect(content?.getAttribute('style') ?? '').not.toMatch(/visibility:\s*hidden/);
    expect(content?.getAttribute('style') ?? '').toContain('opacity: 0.5');
    const layer = parsed.querySelector('.hidden-layer');
    expect(layer?.getAttribute('style')).toBe('visibility: hidden; opacity: 0; display: none;');
  });

  it('未滚入视口的 1×1 data: 占位图不会误删真实正文图', () => {
    writePage(`<!doctype html><html><head><meta charset="utf-8"><title>懒加载</title></head><body>
      <div id="js_content"><p><img id="lazy" src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP" data-src="https://mmbiz.qpic.cn/mmbiz_jpg/lazy/0?wx_fmt=jpeg"></p></div>
      </body></html>`);
    const live = document.querySelector('#lazy') as HTMLImageElement;
    Object.defineProperty(live, 'currentSrc', { value: 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP' });
    Object.defineProperty(live, 'naturalWidth', { value: 1 });
    Object.defineProperty(live, 'naturalHeight', { value: 1 });
    const snapshot = buildSnapshotDocument(document, 'https://mp.weixin.qq.com/s/Lazy');
    expect(snapshot.html).toContain('mmbiz_jpg/lazy/0?wx_fmt=jpeg');
    expect(snapshot.images).toEqual(['https://mmbiz.qpic.cn/mmbiz_jpg/lazy/0?wx_fmt=jpeg']);
  });
});

describe('小修回归', () => {
  it('cgiDataNew 也能读到新版小绿书清单', () => {
    const win = window as unknown as Record<string, unknown>;
    win.cgiDataNew = {
      item_show_type: 8,
      picture_page_info_list: [
        { cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/new1/0?wx_fmt=jpeg' },
      ],
    };
    try {
      const state = readMainWorldState('wechat');
      expect(state?.item_show_type).toBe(8);
      expect(state?.picture_page_info_list).toEqual([
        { cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/new1/0?wx_fmt=jpeg' },
      ]);
    } finally {
      delete win.cgiDataNew;
    }
  });

  it('清单里的 &amp; 转义先解码再升级，占位背景图过滤 data:', () => {
    writePage(`<!doctype html><html><body><div id="js_content"><div id="js_image_content">
      <div class="swiper_item" style="background-image:url('data:image/gif;base64,R0lGOD')"></div>
      <div class="swiper_item" style="background-image:url('https://mmbiz.qpic.cn/mmbiz_jpg/bg1/0?wx_fmt=jpeg')"></div>
      </div></div></body></html>`);
    const world = {
      item_show_type: 8,
      picture_page_info_list: [
        { cdn_url: 'https://mmbiz.qpic.cn/mmbiz_jpg/esc/0?wx_fmt=jpeg&amp;wxfrom=5' },
      ],
    };
    const post = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/Esc', world);
    expect(post.images).toEqual(['https://mmbiz.qpic.cn/mmbiz_jpg/esc/0?wx_fmt=jpeg']);
    // 没有清单时 DOM 兜底，data: 背景图不算一张
    const dom = wechatPicturePost(document, 'https://mp.weixin.qq.com/s/Esc', null);
    expect(dom.images).toEqual(['https://mmbiz.qpic.cn/mmbiz_jpg/bg1/0?wx_fmt=jpeg']);
  });

  it('后台页不是内容页，不做微信快照净化', () => {
    writePage(`<!doctype html><html><body><div id="js_content" style="visibility: hidden;">后台</div></body></html>`);
    const snapshot = buildSnapshotDocument(document, 'https://mp.weixin.qq.com/cgi-bin/home');
    expect(snapshot.html).not.toContain('data-fullfold-wechat');
    expect(snapshot.html).toMatch(/visibility:\s*hidden/);
  });
});

describe('公众号排版器假标题：B5 防误伤', () => {
  it('秀米「序号 + 空分隔线 + 标题」模板仍合并成单行 h2', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <section class="fake-row"><span>01</span><span class="line" style="height:2px;background:linear-gradient(#000,#fff)"></span><span>现状</span></section>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/FakeSeparator');
    expect(content.markdown).toContain('## 01 现状');
    expect(content.html).toContain('<h2>01 现状</h2>');
  });

  it('普通段落内的数字 span、引用、列表、表格、双列卡和既有标题都不改', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p>今年发布了<span>12</span><span>个版本</span></p>
      <blockquote><p>01</p><p>引用标题</p></blockquote>
      <ul><li>02</li><li>列表标题</li></ul>
      <table><tr><td>03</td><td>表格标题</td></tr></table>
      <div class="two-col"><div>04</div><div>数据卡标题</div></div>
      <h2>正规标题</h2>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/NoFakeHeading2');
    expect(content.markdown).toContain('## 正规标题');
    for (const text of ['## 01 引用标题', '## 02 列表标题', '## 03 表格标题', '## 04 数据卡标题']) {
      expect(content.markdown).not.toContain(text);
    }
    expect(content.markdown).not.toContain('## 12 个版本');
  });

  it('只认 1–2 位序号，年份与大数字数据卡不升级', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <section><span>2025</span><span>年度总结</span></section>
      <section><span>500</span><span>数据卡</span></section>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/NumberLimit');
    expect(content.markdown).not.toContain('## 2025');
    expect(content.markdown).not.toContain('## 500');
  });

  it('img-title / card-subtitle 图注不升级，内层单 span 字号仍可识别', () => {
    writePage(`<!doctype html><html><body><div id="js_content">
      <p class="img-title" style="font-size:24px;font-weight:700">海边日落</p>
      <p class="card-subtitle" style="font-size:24px;font-weight:700">数据来源说明</p>
      <p><span style="font-size:22px;font-weight:700">内层大标题</span></p>
      <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
      <p>这是正文第二段，继续补充足够长的文字用于稳定解析。</p>
    </div></body></html>`);
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/HintLimit');
    expect(content.markdown).not.toContain('## 海边日落');
    expect(content.markdown).not.toContain('## 数据来源说明');
    expect(content.markdown).toContain('## 内层大标题');
  });
});

describe('公众号快照里的隐藏表情雪碧图', () => {
  it('评论表情面板的 128×128 雪碧图不进入快照下载清单，正文配图照常保留', () => {
    writePage(`<!doctype html><html><head><meta charset="utf-8">
      <style>
        .we-emoji__Smile { background-image: url("https://res.wx.qq.com/t/wx_fed/we-emoji/res/assets/Expression/Expression_1@2x.png"); }
        .we-emoji__Grimace { background-image: url("https://res.wx.qq.com/t/wx_fed/we-emoji/res/assets/Expression/Expression_2@2x.png"); }
      </style>
      </head><body><div id="img-content"><div id="js_article"><div id="js_content">
        <p>这是正文第一段，长度足够让提取器识别为文章内容。</p>
        <img src="https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png" alt="正文图">
      </div></div></div></body></html>`);
    const snapshot = buildSnapshotDocument(document, 'https://mp.weixin.qq.com/s/EmojiSprite');
    expect(snapshot.images).toContain('https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png');
    expect(snapshot.images.some((url) => /Expression_\d+/.test(url))).toBe(false);
    expect(snapshot.images.some((url) => url.includes('/we-emoji/'))).toBe(false);
  });
});

describe('微信公众号作者头像', () => {
  it('只从作者信息区读取头像地址并归一化，不把头像混进正文配图', () => {
    const html = `<!doctype html><html><head><meta charset="utf-8"><title>标题 - 微信公众平台</title></head><body>
      <div id="img-content">
        <div class="rich_media_meta_list">
          <span id="js_name">测试公众号</span>
          <div id="js_author_avatar"><img data-src="http://wx.qlogo.cn/mmhead/abc/0"></div>
        </div>
        <div id="js_content"><p>正文。</p></div>
      </div></body></html>`;
    writePage(html);
    const meta = wechatArticleMeta(
      document,
      'https://mp.weixin.qq.com/s?__biz=MzA5&mid=1&idx=1',
      null,
    );
    expect(meta.authorAvatarUrl).toBe('https://wx.qlogo.cn/mmhead/abc/0');
  });
});

describe('公众号摘要噪音回归', () => {
  it('摘要剥离图片/链接 URL 与 Markdown 标记', () => {
    const text = wechatMarkdownExcerpt(
      '![图片](https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg)\n\n**第一节** [链接](https://example.com/a) 正文内容。',
    );
    expect(text).toContain('第一节');
    expect(text).toContain('链接');
    expect(text).toContain('正文内容');
    expect(text).not.toContain('http');
    expect(text).not.toContain('mmbiz.qpic.cn');
    expect(text).not.toContain('![');
  });
});

describe('公众号正文图片过滤与顺序（真页回归）', () => {
  const BODY_IMAGES = [
    'https://mmbiz.qpic.cn/mmbiz_gif/body1/640?wx_fmt=gif',
    'https://mmbiz.qpic.cn/mmbiz_png/body2/640?wx_fmt=png',
    'https://mmbiz.qpic.cn/mmbiz_png/body3/640?wx_fmt=png',
    'https://mmbiz.qpic.cn/mmbiz_png/body4/640?wx_fmt=png',
    'https://mmbiz.qpic.cn/mmbiz_png/body5/640?wx_fmt=png',
    'https://mmbiz.qpic.cn/mmbiz_jpg/body6/640?wx_fmt=jpeg',
    'https://mmbiz.qpic.cn/mmbiz_gif/body7/640?wx_fmt=gif',
  ];
  const COVER = 'https://mmbiz.qpic.cn/mmbiz_jpg/cover-hidden/0?wx_fmt=jpeg';
  const HTML = `<!doctype html><html><head><meta charset="utf-8">
    <title>图片过滤 - 微信公众平台</title>
    <meta property="og:title" content="图片过滤">
    <meta name="author" content="张三">
    <meta property="og:image" content="${COVER}">
    <style>.rich_media_content{padding:12px}</style>
    </head><body><div id="img-content"><div id="js_article">
    <h1 id="activity-name">图片过滤</h1>
    <span id="js_name">测试公众号</span>
    <a id="js_author_name">张三</a>
    <em id="publish_time">2026-12-01 10:20</em>
    <div id="js_content" style="visibility: hidden; opacity: 0;">
      <p>第一段正文内容，足够长以便稳定提取。</p>
      <div style="display:none"><img data-src="https://mmbiz.qpic.cn/mmbiz_png/avatar-hidden/0?wx_fmt=png"></div>
      <p><a href="https://mp.weixin.qq.com/s/demo"><img data-src="https://mmbiz.qpic.cn/mmbiz_gif/body1/640?wx_fmt=gif&amp;wxfrom=5&amp;wx_lazy=1#imgIndex=0" data-w="640"></a></p>
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_png/body2/640?wx_fmt=png&amp;wxfrom=5" data-w="640"></p>
      <section style="visibility: hidden"><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/guide-hidden/640?wx_fmt=jpeg"></section>
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_png/body3/640?wx_fmt=png"></p>
      <span aria-hidden="true"><img data-src="https://mmbiz.qpic.cn/mmbiz_png/guide2-hidden/0?wx_fmt=png"></span>
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_png/body4/640?wx_fmt=png"></p>
      <div hidden><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/guide3-hidden/0?wx_fmt=jpeg"></div>
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_png/body5/640?wx_fmt=png"></p>
      <img data-src="https://mmbiz.qpic.cn/mmbiz_gif/spacer/0?wx_fmt=gif" data-w="8" data-h="80" style="display:none">
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_jpg/body6/640?wx_fmt=jpeg"></p>
      <p><img data-src="https://mmbiz.qpic.cn/mmbiz_gif/body7/640?wx_fmt=gif"></p>
      <p>最后一段正文。</p>
    </div>
  </div></div></body></html>`;

  beforeEach(() => {
    writePage(HTML);
  });

  it('inlineImages 只含 Markdown 实际引用的 7 张正文图，顺序与格式保留，封面与隐藏 UI 图不入列', async () => {
    const content = wechatLongContent(document, 'https://mp.weixin.qq.com/s/BodyImages');
    expect(content.images).toEqual(BODY_IMAGES);
    expect(content.markdown).not.toContain('avatar-hidden');
    expect(content.markdown).not.toContain('guide-hidden');
    expect(content.markdown).not.toContain('guide2-hidden');
    expect(content.markdown).not.toContain('guide3-hidden');
    expect(content.markdown).not.toContain('spacer');
    expect(content.markdown).not.toContain('cover-hidden');

    const result = await wechatSiteAdapter.extractArticle(
      document,
      window,
      'https://mp.weixin.qq.com/s/BodyImages',
      {},
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.inlineImages).toEqual(BODY_IMAGES);
    expect(article.inlineImages).toHaveLength(7);
    expect(article.inlineImages).not.toContain(COVER);
    // GIF/PNG/JPEG 三格式都保留，顺序与正文一致。
    expect(article.markdown.indexOf(BODY_IMAGES[0]!)).toBeLessThan(article.markdown.indexOf(BODY_IMAGES[6]!));
    for (const url of BODY_IMAGES) expect(article.markdown).toContain(url);
    // 快照仍保留页面样式与正文呈现。
    expect(article.snapshotHtml).toContain('data-fullfold-wechat');
    expect(article.snapshotHtml).toContain('id="js_content"');
    expect(article.snapshotHtml).toContain('rich_media_content');
    expect(article.snapshotHtml).toContain(BODY_IMAGES[0]);
  });

  it('页面图片清单同样排除隐藏 UI 图与封面', async () => {
    const collected = await wechatSiteAdapter.collectImages?.(
      document,
      window,
      'https://mp.weixin.qq.com/s/BodyImages',
      {},
    );
    expect(collected?.images.map((image) => image.url)).toEqual(BODY_IMAGES);
  });
});
