// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  cleanWechatUrl,
  isWechatUrl,
  upgradeWechatImageUrl,
  wechatArticleKey,
  wechatArticleMeta,
  wechatIdentityMismatch,
  wechatPageKind,
  wechatPicturePost,
  wechatPublishedDate,
  wechatSiteAdapter,
} from '../src/lib/sites/wechat';
import { buildSnapshotDocument } from '../src/lib/snapshot';
import { isStreamingSite } from '../src/lib/videoUi';
import { findAdapter } from '../src/lib/sites/registry';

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
    // 短链与长参无法互证：宁可降级
    expect(
      wechatIdentityMismatch('https://mp.weixin.qq.com/s/AbCdEf', 'https://mp.weixin.qq.com/s?__biz=MzA1&mid=2&idx=3'),
    ).toBe(true);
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
      upgradeWechatImageUrl(
        'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&tp=webp&wxfrom=5',
      ),
    ).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&wxfrom=5');
    // 没有 wx_fmt 的签名链接原样保留，避免 404。
    const signed = 'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?tp=webp&wxfrom=5';
    expect(upgradeWechatImageUrl(signed)).toBe(signed);
    // 其它图床不动
    expect(upgradeWechatImageUrl('https://cdn.example.com/a.jpg?tp=webp')).toBe(
      'https://cdn.example.com/a.jpg?tp=webp',
    );
    expect(upgradeWechatImageUrl('//mmbiz.qpic.cn/a/0?wx_fmt=png&tp=webp')).toBe(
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
    // 快照保持原图地址（含签名参数），由桌面端下载并改写成 files/ 本地路径。
    expect(snapshot.images).toContain(
      'https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&tp=webp',
    );
    // 底部杂项全部剔除
    for (const junk of ['js_bottom_ad_area', 'rich_media_tool', 'more_read_box', 'js_cmt_container', 'js_pc_qr_code']) {
      expect(snapshot.html).not.toContain(junk);
    }
    expect(snapshot.html).not.toContain('<script');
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
    const other = { ...WORLD, msg_link: 'https://mp.weixin.qq.com/s?__biz=Other&mid=1&idx=1' };
    const result = await wechatSiteAdapter.extractArticle(
      document,
      window,
      'https://mp.weixin.qq.com/s/PicTuRe1',
      { mainWorld: other },
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    // 用 DOM 兜底图（dom1/dom2），不串用主世界 hi1/hi2
    expect(result.article.markdown).toContain('mmbiz_jpg/dom1');
    expect(result.article.markdown).not.toContain('mmbiz_jpg/hi1');
  });
});

describe('视频开关与公众号', () => {
  it('公众号页面不被流媒体规则阻断，腾讯视频仍按流媒体处理', () => {
    expect(isStreamingSite('https://mp.weixin.qq.com/s/AbCdEf')).toBe(false);
    expect(isStreamingSite('https://v.qq.com/x/cover/abc.html')).toBe(true);
  });
});
