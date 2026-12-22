/**
 * 特殊工况离线样本：翻译后 DOM、print 样式页、长表格 + 多图轮播、登录墙、
 * 防盗链部分失败（全部合成、去隐私化，不访问网络）。
 */

function doc(title: string, head: string, body: string, htmlAttrs = 'lang="zh-CN"'): string {
  return `<!doctype html>
<html ${htmlAttrs}><head>
<meta charset="utf-8">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const SPECIAL_URLS = {
  translate: 'https://alice.substack.com/p/translated-example-post',
  print: 'https://example.org/print-style-kitchen-sink',
  carousel: 'https://data.nlr.gov/submissions/47',
  zhihuLogin: 'https://www.zhihu.com/question/987654321',
  wechatHotlink: 'https://mp.weixin.qq.com/s/exampleHotlinkArticle',
} as const;

/* ------------------------------------------------------------------ */
/* 工况一：Chrome 网页翻译后的 DOM（font 壳 + flex 内 <br> + 译文标题）  */
/* ------------------------------------------------------------------ */

export const TRANSLATE_TITLE = '示例译文：离线剪藏仍保持完整段落';
export const TRANSLATE_P1 = '第一句译文，保留完整语义。';
export const TRANSLATE_P2 = '第二句译文，不能因为翻译节点而丢失。';
export const TRANSLATE_FLEX_P1 = '弹性布局中的第一句。';
export const TRANSLATE_FLEX_P2 = '弹性布局中的第二句。';
export const TRANSLATE_CODE_L1 = 'def translate_layout(width):';
export const TRANSLATE_CODE_L2 = '    return max(width, 320)';

export function buildTranslatedPage(): string {
  return doc(
    `${TRANSLATE_TITLE} - Alice's Substack`,
    `<meta name="author" content="alice">`,
    `<div id="entry"><div class="main">
  <article class="post">
    <header class="post-header">
      <h1 class="post-title"><font style="vertical-align: inherit;"><font style="vertical-align: inherit;">${TRANSLATE_TITLE}</font></font></h1>
      <div class="post-meta">
        <a class="post-author" href="/@alice"><font>alice</font></a>
        <time datetime="2026-12-01T08:00:00Z">2026年12月1日</time>
      </div>
    </header>
    <div class="available-content"><div class="body markup">
      <p><font style="vertical-align: inherit;"><font style="vertical-align: inherit;">${TRANSLATE_P1}</font></font></p>
      <div class="translated-flex" style="display: flex; flex-wrap: wrap;">
        <font style="vertical-align: inherit;">${TRANSLATE_FLEX_P1}</font><br><font style="vertical-align: inherit;">${TRANSLATE_FLEX_P2}</font>
      </div>
      <p><font style="vertical-align: inherit;">${TRANSLATE_P2}</font></p>
      <pre><code><font style="vertical-align: inherit;">${TRANSLATE_CODE_L1}\n${TRANSLATE_CODE_L2}</font></code></pre>
      <figure>
        <img src="https://substackcdn.com/image/fetch/w_1456,c_limit/https%3A%2F%2Fexample.com%2Ftranslated.png" alt="译文配图" width="720" height="360">
        <figcaption><font>图 1：翻译后图注。</font></figcaption>
      </figure>
    </div></div>
    <div class="subscribe-widget"><p>订阅示例</p></div>
    <div class="comments"><p>翻译后的评论噪音不应进入正文</p></div>
  </article>
</div></div>`,
    'lang="zh-CN" class="translated-ltr"',
  );
}

/* ------------------------------------------------------------------ */
/* 工况二：print 样式页（inline media=print + @media print + link）     */
/* ------------------------------------------------------------------ */

export const PRINT_SCREEN_MARKER = 'rgb(16, 185, 129)';
export const PRINT_ONLY_COLOR = 'rgb(220, 38, 38)';

export function buildPrintStyleKitchenSinkPage(): string {
  return doc(
    '打印样式隔离示例页',
    `<link rel="stylesheet" media="print" href="https://example.org/print-only.css">
<style id="print-screen">
  html, body { margin: 0; padding: 0; }
  body { font-family: "Noto Sans SC", sans-serif; color: #1f2328; background: #ffffff; }
  .layout { max-width: 1160px; margin: 0 auto; padding: 24px; display: flex; gap: 24px; align-items: flex-start; }
  .article-main { flex: 1 1 auto; min-width: 0; max-width: 820px; margin: 0 auto; padding: 32px; background: #ffffff; }
  .article-side { flex: 0 0 240px; width: 240px; }
  .print-scope-marker { background-color: ${PRINT_SCREEN_MARKER}; }
</style>
<style id="print-only-inline" media="print">
  /* 仅打印生效；网页快照屏幕态读到这里必须包在 @media print 中。 */
  body { width: 620px; background: #ffffff; }
  .layout { display: block; max-width: none; padding: 0; }
  .article-main { max-width: 420px; margin: 0; padding: 0; }
  .article-side { display: none; }
  .print-scope-marker { background-color: ${PRINT_ONLY_COLOR}; }
  .print-only-note { display: block; }
</style>
<style id="print-at-rule">
  @media print {
    .article-main { max-width: 460px; }
    .print-scope-marker { color: ${PRINT_ONLY_COLOR}; }
  }
  .screen-rule { color: #123456; }
</style>`,
    `<header class="site-header"><nav>示例站点导航</nav></header>
<div class="layout">
  <main class="article-main" id="main-content">
    <article>
      <h1>打印样式隔离示例页</h1>
      <p class="print-scope-marker">屏幕态应为绿色，打印态才变红。</p>
      <p class="screen-rule">正文段落：打印样式绝不能在屏幕态压窄主栏。</p>
      <table>
        <thead><tr><th>列一</th><th>列二</th></tr></thead>
        <tbody><tr><td>值 A</td><td>值 B</td></tr></tbody>
      </table>
    </article>
  </main>
  <aside class="article-side">侧栏信息</aside>
</div>
<footer class="site-footer">示例页脚</footer>`,
  );
}

/* ------------------------------------------------------------------ */
/* 工况三：长表格 + 多图轮播页                                          */
/* ------------------------------------------------------------------ */

export const CAROUSEL_TITLE = '示例数据报告：长表格与多图轮播';
export const CAROUSEL_IMAGES = [
  'https://cdn.data.nlr.gov/example/carousel/slide-1.jpg',
  'https://cdn.data.nlr.gov/example/carousel/slide-2.jpg',
  'https://cdn.data.nlr.gov/example/carousel/slide-3.jpg',
  'https://cdn.data.nlr.gov/example/carousel/slide-4.jpg',
  'https://cdn.data.nlr.gov/example/carousel/slide-5.jpg',
] as const;
export const CAROUSEL_THUMBS = CAROUSEL_IMAGES.map((_, index) =>
  `https://cdn.data.nlr.gov/example/carousel/thumb-${index + 1}.jpg`,
);
export const CAROUSEL_ROWS = Array.from({ length: 30 }, (_, index) => ({
  code: `R${String(index + 1).padStart(2, '0')}`,
  city: `示例城市${index + 1}`,
  value: String(100 + index),
  note: `第 ${index + 1} 行数据保持完整`,
}));

export function buildLongTableCarouselPage(): string {
  const slides = CAROUSEL_IMAGES.map(
    (url, index) =>
      `<figure class="carousel-slide" data-index="${index}"><img src="${url}" alt="轮播图 ${index + 1}" width="720" height="360" loading="lazy"><figcaption>图 ${index + 1}：示例轮播说明。</figcaption></figure>`,
  ).join('\n');
  const thumbs = CAROUSEL_THUMBS.map(
    (url, index) => `<img class="carousel-thumb" src="${url}" alt="缩略图 ${index + 1}" width="96" height="48">`,
  ).join('\n');
  const rows = CAROUSEL_ROWS.map(
    (row) => `<tr><td>${row.code}</td><td>${row.city}</td><td>${row.value}</td><td>${row.note}</td></tr>`,
  ).join('\n');
  return doc(
    `${CAROUSEL_TITLE} - 国家数据开放平台`,
    `<style>
      .submission-body { max-width: 860px; margin: 0 auto; }
      .carousel-track { display: flex; overflow: hidden; }
      .carousel-slide { flex: 0 0 100%; margin: 0; }
      .carousel-thumbnails { display: flex; gap: 8px; }
    </style>`,
    `<header class="site-header"><nav>首页 数据提交</nav></header>
<div class="submission-layout">
  <main class="submission-main">
    <article class="submission-detail">
      <h1 class="submission-title">${CAROUSEL_TITLE}</h1>
      <div class="submission-meta">
        <span class="meta-author">作者：alice</span>
        <time class="meta-date" datetime="2026-12-02">2026-12-02</time>
      </div>
      <div class="submission-body">
        <p>摘要：本页包含 5 张轮播原图与 30 行长表格，用于校验顺序与完整性。</p>
        <div class="carousel" data-carousel>
          <div class="carousel-track">
            ${slides}
          </div>
          <div class="carousel-controls"><button type="button" class="carousel-prev">上一张</button><button type="button" class="carousel-next">下一张</button><span class="carousel-status">1 / 5</span></div>
          <div class="carousel-thumbnails">${thumbs}</div>
        </div>
        <h2>明细表格</h2>
        <table class="data-table">
          <thead><tr><th>编号</th><th>城市</th><th>数值</th><th>备注</th></tr></thead>
          <tbody>${rows}</tbody>
        </table>
        <p class="table-end">表格结束标记：第 30 行之后仍保留这一句。</p>
      </div>
      <div class="submission-comments">评论区噪音</div>
    </article>
  </main>
</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 工况四：知乎登录墙（无正文 + 登录弹窗）                              */
/* ------------------------------------------------------------------ */

export const ZHIHU_LOGIN_ERROR = '请先登录知乎并打开具体问题或回答后再剪藏。';
export const ZHIHU_LOGIN_PROBE_HINT = '还没读取到知乎正文，请先登录并等待页面加载完成后再剪藏。';
export const ZHIHU_LOGIN_IMAGE = 'https://pic1.zhimg.com/v2-login-wall-noise_r.jpg';

export function buildZhihuLoginWallPage(): string {
  return doc(
    '(1 封私信 / 2 条消息) 示例问题标题 - 知乎',
    `<meta itemprop="name" content="示例问题标题">`,
    `<div class="AppHeader"><nav>首页 发现 等待回答</nav></div>
<div class="Modal-backdrop"><div class="signFlowModal"><div class="Modal-content">
  <h2>登录后查看全部内容</h2>
  <p>请先登录知乎，继续浏览问题与回答。</p>
  <img src="${ZHIHU_LOGIN_IMAGE}" alt="登录浮层插图">
</div></div></div>
<div class="Question-sideColumn"><img src="${ZHIHU_LOGIN_IMAGE}" alt="侧栏"><p>侧栏噪音</p></div>
<div class="LoginGuide">请先登录知乎</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 工况五：微信公众号防盗链图片（多图 + 部分失败反馈）                  */
/* ------------------------------------------------------------------ */

export const HOTLINK_PAGE_TITLE = '示例公众号文章：防盗链图片与部分失败';
export const HOTLINK_IMAGES = [
  'https://mmbiz.qpic.cn/mmbiz_jpg/example/hotlink-one.jpg',
  'https://mmbiz.qpic.cn/mmbiz_png/example/hotlink-two.png?wx_fmt=png',
  'https://mmbiz.qpic.cn/mmbiz_jpg/example/hotlink-three.jpg?wx_fmt=jpeg',
] as const;

export function buildWechatHotlinkPage(): string {
  return doc(
    `${HOTLINK_PAGE_TITLE} - 微信公众平台`,
    `<meta property="og:title" content="${HOTLINK_PAGE_TITLE}">
<meta name="author" content="alice">
<meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_png/example/cover.png">`,
    `<div id="img-content"><div id="js_article">
  <div class="rich_media_meta_list">
    <span id="js_name">示例公众号</span>
    <a id="js_author_name">alice</a>
    <em id="publish_time">2026-12-01 10:20</em>
  </div>
  <div id="js_content" style="visibility: hidden; opacity: 0;">
    <p>第一段示例正文：微信图床需要正确 Referer，原图失败时应给出清晰反馈。</p>
    <p><img data-src="${HOTLINK_IMAGES[0]}" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" alt="防盗链图一" width="720" height="360" data-ratio="0.5"></p>
    <p><img data-src="${HOTLINK_IMAGES[1]}" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" alt="防盗链图二" width="720" height="360" data-ratio="0.5"></p>
    <p><img data-src="${HOTLINK_IMAGES[2]}" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" alt="防盗链图三" width="720" height="360" data-ratio="0.5"></p>
    <p>第二段示例正文：结尾段落仍应完整。</p>
  </div>
</div></div>
<div id="js_bottom_ad_area">广告区</div>
<div class="rich_media_tool">点赞 在看</div>
<div class="wx_bottom_modal_group"><div class="weui-half-screen-dialog">隐藏引导噪音</div></div>`,
  );
}
