/**
 * 多站点剪藏质量离线样本库（全部合成、去隐私化，不访问网络）。
 *
 * 结构、类名、懒加载字段、主世界状态与边界噪音来自真实公开页面采样，
 * 文本 / 作者 / 链接 / 头像一律替换为 alice / bob / example 占位。
 * 每个样本只保留复现提取规则所需的最小 DOM，不内嵌真实页面或私人数据。
 */

function page(title: string, head: string, body: string): string {
  return `<!doctype html>
<html lang="zh-CN"><head>
<meta charset="utf-8">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const MULTISITE_URLS = {
  sspai: 'https://sspai.com/post/900001',
  juejin: 'https://juejin.cn/post/7000000000000000001',
  csdn: 'https://blog.csdn.net/alice/article/details/100000001',
  bilibiliVideo: 'https://www.bilibili.com/video/BV1Example0001',
  bilibiliOpus: 'https://www.bilibili.com/opus/7000000000000000001',
  unsplash: 'https://unsplash.com/photos/example-photo-1',
  weibo: 'https://m.weibo.cn/status/5012345678901234',
  blog: 'https://blog.example.com/2026/12/01/example-post/',
  zhihu: 'https://www.zhihu.com/question/123456789',
  wechat: 'https://mp.weixin.qq.com/s/exampleArticleToken',
  youtube: 'https://www.youtube.com/watch?v=exampleVideo1',
} as const;

/* ------------------------------------------------------------------ */
/* 少数派                                                              */
/* ------------------------------------------------------------------ */

export const SSPAI_CONTENT_IMAGE =
  'https://cdnfile.sspai.com/example/2026/12/01/body-cover.png?imageView2/2/w/1120/q/90/format/webp';
export const SSPAI_AUTHOR_AVATAR =
  'https://cdnfile.sspai.com/example/2026/12/01/avatar-alice.jpeg?imageMogr2/thumbnail/!100x100r';
export const SSPAI_ORIGINAL_IMAGE = 'https://cdnfile.sspai.com/example/body-cover-original.png';

export function buildSspaiPage(): string {
  return page(
    '示例文章：离线笔记分层 - 少数派',
    `<script type="application/ld+json">{"@context":"https://schema.org","@type":"Article","headline":"示例文章：离线笔记分层","datePublished":"2026-12-01T08:00:00+08:00"}</script>`,
    `
    <div class="ss__custom__header__wrapper"><a href="/">首页</a><a href="/matrix">Matrix</a></div>
    <div class="page__post">
      <article class="normal-article">
        <div class="article__header">
          <h1 id="article-title" class="article__header__title">示例文章：离线笔记分层</h1>
          <img class="article__header__badge" src="https://cdn-static.sspai.com/ui/badge/author_180x180.png" alt="">
          <div class="ss__portrait avatar"><a class="ss__portrait__link"><img class="ss__user__avatar" src="${SSPAI_AUTHOR_AVATAR}" alt="alice"></a></div>
          <div class="ss__user__nickname__wrapper nickname"><div class="ss__user__nickname"><span>alice</span></div></div>
        </div>
        <div class="article-body">
          <div class="article__main__wrapper">
            <div class="article__main__content wangEditor-txt">
              <p>第一段示例正文，用于校验离线剪藏。</p>
              <h2 id="ss-hId-1">示例小节</h2>
              <figure class="image ss-img-wrapper">
                <img src="${SSPAI_CONTENT_IMAGE}" data-original="${SSPAI_ORIGINAL_IMAGE}" alt="">
              </figure>
              <p>第二段示例正文。</p>
            </div>
          </div>
          <div class="article__charge__card">
            <div class="article__charge__card__users"><img class="article__charge__card__avatar" src="https://cdnfile.sspai.com/example/supporter-avatar.jpeg"></div>
            <span>11 位派友已充电</span>
          </div>
          <div class="related__read__wrapper"><h2>延伸阅读</h2><a href="/post/900002">另一篇示例文章</a></div>
          <div class="comments__feed"><div class="comments__feed__main">示例评论内容不应进入正文</div></div>
        </div>
      </article>
    </div>
    <div class="app_toolbar">工具条噪音</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 掘金                                                                */
/* ------------------------------------------------------------------ */

export const JUEJIN_SIGNED_IMAGE =
  'https://p9-xtjj-sign.byteimg.com/example/body-image~tplv-example.awebp?x-signature=EXAMPLE';

export function buildJuejinPage(): string {
  return page(
    '示例文章：代码块与评论清洗 第一段示例正文 - 掘金',
    '',
    `
    <header class="main-header main-header unauthorized visible"><img class="logo-img" src="https://lf-web-assets.juejin.cn/example/logo.svg"></header>
    <main class="container main-container">
      <div class="view column-view post-view">
        <div class="main-area article-area">
          <article class="article">
            <h1 class="article-title">示例文章：代码块与评论清洗</h1>
            <div class="author-info-block"><div class="author-name"><a class="jj-link username">alice</a></div></div>
            <time datetime="2026-11-01T08:00:00.000Z" class="time">2026-11-01</time>
            <div class="article-viewer markdown-body result">
              <p>第一段示例正文。</p>
              <p><img class="medium-zoom-image" src="${JUEJIN_SIGNED_IMAGE}" alt=""></p>
              <pre><div class="code-block-extension-header"><div class="code-block-extension-headerLeft"><span class="code-block-extension-lang">bash</span></div><div class="render">复制</div></div><code>echo hello</code></pre>
              <p>结尾段落。</p>
              <div class="article-end">标签：示例</div>
            </div>
          </article>
          <div class="action-box-wrap action-bar">
            <div class="action-left"><span class="action-title-box"><img src="https://lf-web-assets.juejin.cn/example/action-like.svg"></span></div>
            <div class="action-user"><div class="avatar"><img src="https://p9-passport.example/avatar/action-user~50x50.awebp"></div></div>
          </div>
        </div>
        <aside class="sidebar article-sidebar"><div class="sidebar-block author-block author-block-container"><img src="https://p9-passport.example/avatar/sidebar-bob~160x160.awebp">作者名片</div></aside>
      </div>
      <div class="jj-comment-list-container comment-box-common">
        <div class="comment-form comment-editor"><div class="avatar"><img src="https://lf-web-assets.juejin.cn/example/comment-avatar.svg"></div></div>
        <div class="comment-list">
          <div class="comment-card comment-item">
            <div class="comment-avatar"><img src="https://p9-passport.example/avatar/bob~160x160.awebp"></div>
            <div class="comment-wrapper"><p>评论正文不应进入快照</p><img src="https://lf-web-assets.juejin.cn/example/emoji.png"></div>
          </div>
        </div>
      </div>
      <div class="recommended-area">为你推荐</div>
    </main>
    <div class="byte-modal byte-modal__wrapper"><img src="https://lf-web-assets.juejin.cn/example/modal-bg.png"></div>`,
  );
}

/* ------------------------------------------------------------------ */
/* CSDN                                                                */
/* ------------------------------------------------------------------ */

export const CSDN_CONTENT_IMAGE = 'https://i-blog.csdnimg.cn/direct/example-content.png';
export const CSDN_AUTHOR_AVATAR = 'https://profile-avatar.csdnimg.cn/example-alice.jpg!1';

export function buildCsdnPage(): string {
  return page(
    '示例文章：规范与代码-CSDN博客',
    `<link rel="canonical" href="${MULTISITE_URLS.csdn}">`,
    `
    <div id="csdn-toolbar"><img src="https://i-operation.csdnimg.cn/example/toolbar.png">工具栏噪音</div>
    <div class="simple-sticky-userbar">
      <img class="simple-sticky-userbar__avatar" src="${CSDN_AUTHOR_AVATAR}" alt="alice">
      <img class="simple-sticky-userbar__badge" src="https://img-bss.csdnimg.cn/example-badge.png">
      <span>固定作者条噪音</span>
    </div>
    <article>
      <h1 class="title-article" id="articleContentId">示例文章：规范与代码</h1>
      <div class="article-info-box simple-article-info">
        <div class="income-author">
          <a class="income-author__ava"><img src="${CSDN_AUTHOR_AVATAR}" alt="alice"></a>
          <div class="income-author__info">
            <a class="income-author__name" id="uid">alice</a>
            <span class="income-author__time">2025-11-05 11:20:02</span>
          </div>
        </div>
      </div>
      <div id="content_views" class="htmledit_views atom-one-dark">
        <blockquote><h2><a name="t0"></a><strong><strong>第一章、概述</strong></strong></h2></blockquote>
        <p>第一段示例正文，包含行内关键词。</p>
        <pre data-index="0" class="new-version hljs set-code-hide" name="code"><code class="hljs language-python"><ol class="hljs-ln" style="width:100%"><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="1"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">import</span> csv</div></div></li><li><div class="hljs-ln-numbers"><div class="hljs-ln-line hljs-ln-n" data-line-number="2"></div></div><div class="hljs-ln-code"><div class="hljs-ln-line"><span class="hljs-keyword">with</span> open(<span class="hljs-string">"example.csv"</span>) <span class="hljs-keyword">as</span> f:</div></div></li></ol><div class="hide-preCode-bt"><img class="look-more-preCode contentImg-no-view" src="https://csdnimg.cn/release/blogv2/dist/pc/img/runCode/icon-arrowwhite.png" alt=""></div></code></pre>
        <div class="hide-preCode-box"></div>
        <p><img src="${CSDN_CONTENT_IMAGE}" alt="" width="1400" height="780"></p>
        <h3><strong><strong>二、编码参数</strong></strong></h3>
        <p>第二段示例正文。</p>
      </div>
      <div class="recommend-box"><div class="recommend-item-box">推荐文章示例</div></div>
      <div class="comment-box comment-box-new2"><div class="comment-content">示例评论内容</div></div>
    </article>
    <div class="blog_container_aside">侧栏示例内容</div>
    <div class="redEnvolope" id="redEnvolope">
      <div class="top" style="background-image: url(https://img-home.csdnimg.cn/images/example-envelope.png);"></div>
      <img src="https://img-home.csdnimg.cn/images/example-red-avatar.png">
    </div>`,
  );
}

/* ------------------------------------------------------------------ */
/* B 站视频与 opus 图文                                                */
/* ------------------------------------------------------------------ */

export const BILI_VIDEO_COVER = 'https://i0.hdslb.com/bfs/archive/example-cover.jpg';
export const BILI_VIDEO_AVATAR = 'https://i0.hdslb.com/bfs/face/example-alice.jpg';
export const BILI_VIDEO_PUBDATE_SECONDS = Math.floor(Date.parse('2026-12-01T00:00:00Z') / 1000);

export const BILIBILI_VIDEO_MAIN_WORLD = {
  video: {
    bvid: 'BV1Example0001',
    title: '示例视频标题',
    desc: '示例视频简介正文。',
    pic: BILI_VIDEO_COVER,
    pubdate: BILI_VIDEO_PUBDATE_SECONDS,
    duration: 120,
    width: 1920,
    height: 1080,
    author: 'alice',
  },
};

export function buildBilibiliVideoPage(): string {
  return page(
    '示例视频标题_哔哩哔哩_bilibili',
    `<style>html,body{margin:0;padding:0}</style>
     <meta name="author" content="alice">
     <meta property="og:image" content="${BILI_VIDEO_COVER}">
     <meta property="og:title" content="示例视频标题_哔哩哔哩_bilibili">`,
    `
    <header id="biliMainHeader"><nav>首页 番剧 直播</nav></header>
    <div class="up-info">
      <div class="up-info__avatar"><img src="${BILI_VIDEO_AVATAR}" alt="alice"></div>
      <span class="up-name">alice</span>
    </div>
    <div class="left-container">
      <div id="bilibili-player">
        <div class="bpx-player-container">
          <div class="bpx-player-video-area">
            <div class="bpx-player-error-sign">
              <div class="bpx-player-error-sign-content">
                <img src="https://i0.hdslb.com/bfs/activity-plat/example-player-error.png">
              </div>
            </div>
            <video poster="${BILI_VIDEO_COVER}"></video>
          </div>
        </div>
      </div>
    </div>
    <div class="bili-comments">评论噪音</div>`,
  );
}

export const BILI_OPUS_CONTENT_IMAGE = 'https://i1.hdslb.com/bfs/new_dyn/example-body.jpg';
export const BILI_OPUS_COVER = 'https://i1.hdslb.com/bfs/new_dyn/example-cover.jpg';
export const BILI_OPUS_AVATAR = 'https://i1.hdslb.com/bfs/face/example-opus-alice.jpg';

export function buildBilibiliOpusPage(): string {
  return page(
    '示例 opus 标题 - 哔哩哔哩',
    `<style>html,body{margin:0;padding:0}</style>
     <meta property="og:title" content="示例 opus 标题 - 哔哩哔哩">`,
    `
    <div class="opus-detail">
      <div class="bili-opus-view">
        <div class="opus-module-top"><div class="opus-module-top__album__cover"><img src="${BILI_OPUS_COVER}@1416w"></div></div>
        <div class="opus-module-title"><span class="opus-module-title__text">示例 opus 标题</span></div>
        <div class="opus-module-author">
          <div class="opus-module-author__avatar"><img src="${BILI_OPUS_AVATAR}@96w"></div>
          <div class="opus-module-author__name">alice</div>
          <div class="opus-module-author__pub"><div class="opus-module-author__pub__text">2026年12月06日 12:00</div></div>
        </div>
        <div class="opus-module-topic">示例话题</div>
        <div class="opus-module-content">
          <p>示例 opus 正文段落。</p>
          <div class="opus-para-pic"><div class="bili-dyn-pic__img"><img src="${BILI_OPUS_CONTENT_IMAGE}@1192w"></div></div>
          <p>第二段示例正文。</p>
        </div>
        <div class="opus-module-copyright">本文为我原创，未经授权禁止转载</div>
      </div>
      <div class="bili-popup"><div class="coin-popup"><img src="https://i0.hdslb.com/bfs/static/example-coin.png"></div></div>
    </div>`,
  );
}

/* ------------------------------------------------------------------ */
/* Unsplash                                                            */
/* ------------------------------------------------------------------ */

export const UNSPLASH_PHOTO_URL = 'https://images.unsplash.com/photo-example-main?ixid=example&w=1200';
export const UNSPLASH_AVATAR = 'https://images.unsplash.com/profile-example-alice?w=64';

export function buildUnsplashPage(): string {
  return page(
    '示例照片标题 - Free Photo on Unsplash',
    `<script type="application/ld+json">{"@context":"https://schema.org","@type":"ImageObject","author":{"@type":"Person","name":"Alice"},"contentUrl":"${UNSPLASH_PHOTO_URL}","description":"山间清晨的示例照片"}</script>`,
    `
    <main>
      <a href="/@alice"><img src="${UNSPLASH_AVATAR}" alt="Go to Alice's profile"></a>
      <figure>
        <img alt="山间清晨的示例照片" src="${UNSPLASH_PHOTO_URL}">
        <figcaption>山间清晨的示例照片</figcaption>
      </figure>
      <section data-testid="related-photos">
        <figure><img src="https://images.unsplash.com/photo-example-related?w=800"><a href="/photos/related-1">相关推荐</a></figure>
      </section>
    </main>`,
  );
}

/* ------------------------------------------------------------------ */
/* 微博移动端视频帖                                                    */
/* ------------------------------------------------------------------ */

export const WEIBO_POSTER = 'https://wx3.sinaimg.cn/orj/example-poster.jpg';
export const WEIBO_AVATAR = 'https://tvax1.sinaimg.cn/crop.0.0.600.600.180/example-alice.jpg';

export function buildWeiboPage(): string {
  return page(
    '微博',
    '',
    `
    <div class="card m-panel card9 f-weibo">
      <div class="m-avatar-box"><img src="${WEIBO_AVATAR}"></div>
      <div class="weibo-top"><span class="m-text-cut">alice</span><span class="time">12-18 22:41</span><span class="m-text-cut">来自 示例客户端</span></div>
      <div class="weibo-text">示例视频文案
        <img class="m-icon vipicon" src="https://h5.sinaimg.cn/upload/108/1866/2022/11/02/example-vip.png">
        <span class="url-icon"><img src="https://h5.sinaimg.cn/upload/2015/09/25/3/example-video-default.png"></span>
      </div>
      <div class="card-video type-video">
        <div class="mwb-video mwbv-play mwbv-info">
          <div class="m-img-box"><img src="https://wx3.sinaimg.cn/orj480/example-poster.jpg"></div>
          <button class="mwbv-play-button"><span class="mwbv-icon"></span></button>
          <div class="mwbv-info-bar"><div class="m-box"><div class="m-box-col">1万次播放</div><div class="time">0:05</div></div></div>
        </div>
      </div>
      <div class="m-detail-ft">转发 1 评论 2 赞 3</div>
      <div class="card-comment">评论内容 <img src="https://wx3.sinaimg.cn/orj/comment-noise.jpg"></div>
    </div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 通用技术博客（长代码块）                                            */
/* ------------------------------------------------------------------ */

export function buildGenericBlogPage(): string {
  return page(
    '示例技术文章：缓存与分页 | Example Blog',
    `<meta property="og:title" content="示例技术文章：缓存与分页">
     <meta property="og:description" content="示例站点项目介绍。">
     <meta property="og:image" content="https://blog.example.com/static/social-wide.jpg">`,
    `
    <header class="site-header"><img src="https://blog.example.com/images/site-logo.svg" alt="logo"></header>
    <main>
      <article>
        <h1>示例技术文章：缓存与分页</h1>
        <h2>TL;DR</h2>
        <p>摘要段落：示例接口默认返回分页结果。</p>
        <h2>示例代码</h2>
        <pre><code class="language-js">const page = await loadPage({ limit: 10 });</code></pre>
        <h2>迁移建议</h2>
        <p>结尾段落：请客户端显式处理下一页游标。</p>
      </article>
    </main>
    <footer class="site-footer"><img src="https://blog.example.com/images/mastodon.svg" alt="mastodon"></footer>`,
  );
}

/* ------------------------------------------------------------------ */
/* 知乎问题页（新布局 + 登录态标题前缀）                               */
/* ------------------------------------------------------------------ */

export const ZHIHU_IMAGE_UPGRADED = 'https://pic1.zhimg.com/v2-example123_r.jpg';
export const ZHIHU_AVATAR = 'https://pic1.zhimg.com/v2-avatar-alice_xl.jpg';

export function buildZhihuPage(): string {
  return page(
    '(1 封私信 / 34 条消息) 示例问题标题 - 知乎',
    `<meta itemprop="name" content="示例问题标题">`,
    `
    <div class="QuestionRichText"><div class="RichText"><p>示例问题描述。</p></div></div>
    <div class="Question-sideColumn"><img src="https://pic1.zhimg.com/v2-side_s.jpg" alt=""></div>
    <div class="List-item AnswerItem" itemid="987654321">
      <div class="AuthorInfo">
        <img class="Avatar" src="${ZHIHU_AVATAR}" alt="">
        <span class="AuthorInfo-name">alice\u200b</span>
      </div>
      <div class="ContentItem-time">发布于 2026-12-01 12:00</div>
      <div class="RichText ztext">
        <p>示例回答正文内容，足够稳定以便提取。</p>
        <img src="data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3C%2Fsvg%3E" data-original="//pic1.zhimg.com/v2-example123_720w.jpg" data-actualsrc="//pic1.zhimg.com/v2-example123_720w.jpg" alt="配图">
      </div>
      <div class="ContentItem-actions">赞同 12 · 评论 3</div>
    </div>
    <div class="Comments-container"><div class="Comment"><img src="https://pic3.zhimg.com/v2-comment.jpg">评论噪音不应读取</div></div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 微信公众号长文                                                      */
/* ------------------------------------------------------------------ */

export const WECHAT_BODY_IMAGE = 'https://mmbiz.qpic.cn/mmbiz_png/example/640?wx_fmt=png';

export function buildWechatPage(): string {
  return page(
    '示例公众号文章标题 - 微信公众平台',
    `<meta property="og:title" content="示例公众号文章标题">
     <meta name="author" content="alice">
     <meta property="og:image" content="https://mmbiz.qpic.cn/mmbiz_png/example/0?wx_fmt=png">`,
    `
    <div id="img-content"><div id="js_article">
      <div class="rich_media_meta_list">
        <span id="js_name">示例公众号</span>
        <a id="js_author_name">alice</a>
        <em id="publish_time">2026-12-01 10:20</em>
      </div>
      <div id="js_content" style="visibility: hidden; opacity: 0;">
        <p>第一段示例正文。</p>
        <p><img data-src="https://mmbiz.qpic.cn/mmbiz_png/example/640?wx_fmt=png&amp;tp=webp" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" data-ratio="0.5"></p>
        <p>第二段示例正文，带链接说明。</p>
      </div>
    </div></div>
    <div id="js_bottom_ad_area">广告区</div>
    <div class="rich_media_tool">点赞 在看</div>
    <div class="wx_bottom_modal_group">
      <div class="weui-half-screen-dialog"><img src="https://res.wx.qq.com/op_res/example-hidden-guide"></div>
    </div>`,
  );
}

/* ------------------------------------------------------------------ */
/* YouTube 视频页（通用提取边界样本）                                  */
/* ------------------------------------------------------------------ */

export function buildYoutubePage(): string {
  return page(
    '示例视频标题 - YouTube',
    `<meta itemprop="name" content="示例视频标题">
     <meta property="og:title" content="示例视频标题">
     <meta property="og:type" content="video.other">
     <meta property="og:image" content="https://i.ytimg.com/vi/exampleVideo1/maxresdefault.jpg">
     <meta property="og:video:url" content="https://www.youtube.com/embed/exampleVideo1">
     <script type="application/ld+json">{"@context":"https://schema.org","@type":"VideoObject","name":"示例视频标题","author":"Alice","uploadDate":"2026-11-20T16:10:02-08:00","thumbnailUrl":"https://i.ytimg.com/vi/exampleVideo1/maxresdefault.jpg","embedUrl":"https://www.youtube.com/embed/exampleVideo1","description":""}</script>`,
    `
    <span itemprop="author" itemscope itemtype="http://schema.org/Person">
      <link itemprop="url" href="http://www.youtube.com/@alice">
      <link itemprop="name" content="Alice">
    </span>
    <div id="player"><iframe width="560" height="315" src="https://www.youtube.com/embed/exampleVideo1" title="YouTube video player" frameborder="0" allowfullscreen=""></iframe></div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 真实 `<link rel="stylesheet" media="print">` 打印样式样本            */
/* ------------------------------------------------------------------ */

export const PRINT_LINK_CSS = 'main.article{max-width:640px}.layout{max-width:640px;padding:0}';

export function buildPrintLinkPage(): string {
  const href = `data:text/css;charset=utf-8,${encodeURIComponent(PRINT_LINK_CSS)}`;
  return page(
    '真实 link media=print 布局样本',
    `<style>.layout{max-width:960px;margin:0 auto;padding:24px 16px}main.article{max-width:760px;margin:0 auto}body{margin:0}</style>
     <link rel="stylesheet" media="print" href="${href}">`,
    `<div class="layout"><main class="article"><h1>真实打印链接样本</h1><p>正文段落，用于同视口对照屏幕宽度与打印样式隔离。</p><p>第二段正文继续校验居中偏移与 body 宽度一致。</p></main></div>`,
  );
}
