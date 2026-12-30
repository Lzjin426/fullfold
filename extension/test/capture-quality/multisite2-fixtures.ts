/**
 * 第 5 批多网站深度适配离线夹具（全部合成、去隐私化，不访问网络）：
 * GitHub 仓库 / Issue、Pinterest 单图卡片与详情、B 站视频、微信公众号文章、知乎专栏与回答。
 * 结构、类名、懒加载字段来自公开页面形态，文本 / 作者 / 链接一律使用 alice / bob / example 占位。
 */

function page(title: string, head: string, body: string): string {
  return `<!doctype html>
<html lang="zh-CN"><head>
<meta charset="utf-8">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const MULTISITE2_URLS = {
  githubRepo: 'https://github.com/alice/fullfold-demo',
  githubIssue: 'https://github.com/alice/fullfold-demo/issues/42',
  pinterestPin: 'https://www.pinterest.com/pin/111222333/',
  pinterestBoard: 'https://www.pinterest.com/alice/home-decor/',
  pinterestCloseup: 'https://uk.pinterest.com/pin/900000000000000001/',
  bilibiliVideo: 'https://www.bilibili.com/video/BV1Example0001',
  wechatArticle: 'https://mp.weixin.qq.com/s/exampleArticleToken',
  zhihuColumn: 'https://zhuanlan.zhihu.com/p/654321',
  zhihuAnswer: 'https://www.zhihu.com/question/123456789/answer/987654321',
} as const;

/* ------------------------------------------------------------------ */
/* GitHub                                                              */
/* ------------------------------------------------------------------ */

export const GITHUB_README_IMAGE =
  'https://raw.githubusercontent.com/alice/fullfold-demo/main/docs/demo.png';
export const GITHUB_ISSUE_IMAGE =
  'https://user-images.githubusercontent.com/1/demo-repro.png';

export function buildGithubRepoPage(): string {
  return page(
    'alice/fullfold-demo: 本地优先的示例剪藏工具',
    `<meta property="og:title" content="alice/fullfold-demo: 本地优先的示例剪藏工具">`,
    `
    <header class="AppHeader">
      <nav aria-label="Global">
        <a href="/">顶部导航 首页</a>
        <a href="/explore">探索</a>
        <a href="/pulls">Pull requests</a>
      </nav>
    </header>
    <div id="repository-container-header">
      <div class="repo-title">
        <span itemprop="author"><a href="/alice">alice</a></span>
        <strong itemprop="name"><a href="/alice/fullfold-demo">fullfold-demo</a></strong>
      </div>
      <p itemprop="about">本地优先的示例剪藏工具</p>
      <div class="topics">
        <a class="topic-tag" data-testid="topic-tag">clipper</a>
        <a class="topic-tag" data-testid="topic-tag">rust</a>
      </div>
      <div class="repo-meta">
        <span itemprop="programmingLanguage">TypeScript</span>
        <span id="repo-stars-counter-star" title="12345">12.3k</span>
      </div>
      <ul class="pagehead-actions">
        <li><button type="button" data-testid="repository-watch-button">Watch</button></li>
        <li><button type="button" data-testid="repository-star-button">Star</button></li>
        <li><button type="button" data-testid="repository-fork-button">Fork</button></li>
      </ul>
    </div>
    <main>
      <div id="readme">
        <article class="markdown-body entry-content container-lg" itemprop="text">
          <h1>fullfold-demo</h1>
          <p>本地优先的<strong>示例</strong>剪藏工具，支持 <code>Rust</code> 与 GPUI。</p>
          <h2>安装</h2>
          <div class="highlight highlight-source-shell notranslate position-relative overflow-auto">
            <pre><span class="pl-c1">npm</span> install fullfold-demo</pre>
            <div class="zeroclipboard-container"><clipboard-copy aria-label="Copy">复制代码</clipboard-copy></div>
          </div>
          <h2>用法</h2>
          <pre lang="ts"><code class="language-ts">const app = createApp({ local: true });
console.log(app);</code></pre>
          <p><img src="${GITHUB_README_IMAGE}" alt="演示截图"></p>
          <ul>
            <li>本地优先</li>
            <li>可离线快照</li>
          </ul>
          <blockquote><p>不联网也能用。</p></blockquote>
          <table>
            <thead><tr><th>平台</th><th>支持</th></tr></thead>
            <tbody><tr><td>macOS</td><td>是</td></tr></tbody>
          </table>
          <a class="anchor" href="#安装" aria-label="Permalink">#</a>
        </article>
      </div>
    </main>
    <aside class="Layout-sidebar">
      <h2>About</h2>
      <p>侧栏推荐内容</p>
      <a href="/contact">Report repository</a>
    </aside>
    <div class="js-recommended-issues">相关推荐仓库</div>
    <footer class="footer">© 2026 GitHub, Inc. 页脚杂讯</footer>`,
  );
}

export function buildGithubIssuePage(): string {
  return page(
    '示例 Issue：离线快照丢失代码高亮 · Issue #42 · alice/fullfold-demo',
    `<meta property="og:title" content="示例 Issue：离线快照丢失代码高亮 · Issue #42">`,
    `
    <header class="AppHeader"><nav aria-label="Global"><a href="/">顶部导航</a></nav></header>
    <main>
      <div id="partial-discussion-header">
        <h1 class="gh-header-title">
          <bdi class="js-issue-title">示例 Issue：离线快照丢失代码高亮</bdi>
          <span class="f1-light">#42</span>
        </h1>
        <div class="gh-header-actions">
          <button type="button">New issue</button>
          <button type="button" data-testid="subscribe-button">Subscribe</button>
        </div>
      </div>
      <div id="discussion_bucket">
        <div class="js-discussion">
          <div class="timeline-comment js-comment-container" data-testid="issue-body">
            <div class="timeline-comment-header">
              <a class="author" href="/alice">alice</a>
              <relative-time datetime="2026-12-01T08:00:00Z">2026年12月1日</relative-time>
            </div>
            <div class="comment-body markdown-body">
              <p>主帖第一段：复现步骤。</p>
              <pre lang="bash"><code class="language-bash">fullfold-cli export --format md</code></pre>
              <p><img src="${GITHUB_ISSUE_IMAGE}" alt="复现截图"></p>
            </div>
          </div>
          <div class="timeline-comment js-comment-container" data-testid="issue-comment">
            <div class="timeline-comment-header">
              <a class="author" href="/bob">bob</a>
              <relative-time datetime="2026-12-01T09:00:00Z">2026年12月1日</relative-time>
            </div>
            <div class="comment-body markdown-body">
              <p>评论一：我这边也复现了，定位在 <code>snapshot.ts</code>。</p>
              <pre lang="ts"><code class="language-ts">const fixed = true;</code></pre>
            </div>
          </div>
          <div class="timeline-comment js-comment-container" data-testid="issue-comment">
            <div class="timeline-comment-header">
              <a class="author" href="/carol">carol</a>
              <relative-time datetime="2026-12-01T10:00:00Z">2026年12月1日</relative-time>
            </div>
            <div class="comment-body markdown-body">
              <p>评论二：修复已在 PR #43 合并。</p>
            </div>
          </div>
          <div class="timeline-comment-box">
            <textarea placeholder="Leave a comment"></textarea>
            <p>评论编辑器占位</p>
          </div>
        </div>
        <div id="partial-discussion-sidebar" class="Layout-sidebar">
          <h3>Assignees</h3>
          <p>侧栏指派信息</p>
          <div class="js-recommended-issues">相关推荐 Issue 噪声</div>
        </div>
      </div>
    </main>
    <footer class="footer">页脚噪声</footer>`,
  );
}

/* ------------------------------------------------------------------ */
/* Pinterest                                                           */
/* ------------------------------------------------------------------ */

export const PINTEREST_CARD_ORIGINAL = 'https://i.pinimg.com/originals/aa/bb/cc/pin-a.jpg';
export const PINTEREST_CARD_B_ORIGINAL = 'https://i.pinimg.com/originals/dd/ee/ff/pin-b.jpg';
export const PINTEREST_DETAIL_ORIGINAL = 'https://i.pinimg.com/originals/ab/cd/ef/closeup.jpg';

/** 卡片：主图缩略 236x + srcset 564x/736x，另含 data-src 原图候选与头像噪音。 */
export function buildPinterestCardsHtml(): string {
  return `
    <header data-testid="header"><a href="/">Pinterest 顶部导航</a></header>
    <div data-testid="grid" class="board-grid">
      <div data-testid="pin" id="pin-card-a">
        <a href="/pin/111222333/?utm_source=home">
          <img class="pin-thumb"
            src="https://i.pinimg.com/236x/aa/bb/cc/pin-a.jpg"
            srcset="https://i.pinimg.com/564x/aa/bb/cc/pin-a.jpg 1x, https://i.pinimg.com/736x/aa/bb/cc/pin-a.jpg 2x"
            alt="北欧客厅">
          <img class="pin-original" data-src="${PINTEREST_CARD_ORIGINAL}" alt="北欧客厅原图">
        </a>
        <img src="https://i.pinimg.com/75x75_RS/aa/bb/cc/avatar.jpg" alt="头像">
        <a class="creator" href="/alice/">Alice</a>
      </div>
      <div data-testid="pin" id="pin-card-b">
        <a href="/pin/444555666/">
          <img src="https://i.pinimg.com/564x/dd/ee/ff/pin-b.jpg" alt="海边">
        </a>
      </div>
    </div>`;
}

export const PINTEREST_CLOSEUP_ID = '900000000000000001';
export const PINTEREST_CLOSEUP_PREVIEW = 'https://i.pinimg.com/1200x/aa/bb/cc/example-main.jpg';
export const PINTEREST_CLOSEUP_ORIGINAL = 'https://i.pinimg.com/originals/aa/bb/cc/example-main.jpg';
export const PINTEREST_CLOSEUP_OG = 'https://i.pinimg.com/236x/ee/ff/11/example-og.jpg';
export const PINTEREST_CLOSEUP_RELATED = 'https://i.pinimg.com/originals/dd/ee/ff/example-related.jpg';
export const PINTEREST_CLOSEUP_AD = 'https://i.pinimg.com/originals/22/33/44/example-ad.jpg';
export const PINTEREST_CLOSEUP_VIDEO_POSTER = 'https://i.pinimg.com/originals/55/66/77/example-video.jpg';
export const PINTEREST_CLOSEUP_AVATAR = 'https://i.pinimg.com/75x75_RS/11/22/33/example-avatar.jpg';

/** 新版真实 Pinterest 图片作品页结构：旧 data-testid=closeup 已移除，主图容器是 section#closeup-image-container-<id>。 */
export function buildPinterestCloseupPage(): string {
  return page(
    '合成图片作品 | Pinterest',
    `<meta property="og:title" content="合成图片作品">
     <meta property="og:description" content="合成描述文本。">
     <meta property="og:image" content="${PINTEREST_CLOSEUP_OG}">`,
    `
    <header data-testid="header"><nav>Pinterest 顶部导航</nav></header>
    <main>
      <section id="closeup-image-container-${PINTEREST_CLOSEUP_ID}">
        <img src="${PINTEREST_CLOSEUP_PREVIEW}"
          srcset="${PINTEREST_CLOSEUP_PREVIEW} 2x" alt="合成主图">
      </section>
      <div data-testid="closeup-metadata-details-flex">
        <h1>合成图片作品</h1>
        <p>合成描述文本。</p>
        <img src="${PINTEREST_CLOSEUP_AVATAR}" alt="头像">
      </div>
      <div data-testid="related-pins">
        <div data-grid-item data-pin-id="900000000000000002">
          <a href="/pin/900000000000000002/"><img src="${PINTEREST_CLOSEUP_RELATED}" alt="相关推荐"></a>
        </div>
        <div data-grid-item aria-label="Sponsored">
          <a href="/pin/900000000000000003/"><img src="${PINTEREST_CLOSEUP_AD}" alt="广告"></a>
        </div>
        <div data-grid-item aria-label="Promoted">
          <a href="/pin/900000000000000004/"><img src="${PINTEREST_CLOSEUP_AD}" alt="推广"></a>
        </div>
        <div data-grid-item data-pin-id="900000000000000005">
          <a href="/pin/900000000000000005/">
            <video poster="${PINTEREST_CLOSEUP_VIDEO_POSTER}"></video>
            <img src="${PINTEREST_CLOSEUP_VIDEO_POSTER}" alt="视频推荐">
          </a>
        </div>
      </div>
    </main>
    <footer>Pinterest 页脚噪声</footer>`,
  );
}

export const PINTEREST_CLOSEUP_STALE_ID = '900000000000000000';
export const PINTEREST_CLOSEUP_STALE_PREVIEW = 'https://i.pinimg.com/1200x/11/11/11/example-stale.jpg';
export const PINTEREST_CLOSEUP_STALE_ORIGINAL = 'https://i.pinimg.com/originals/11/11/11/example-stale.jpg';

/** 多 closeup 容器/SPA 预载旧作品结构：当前 URL Pin 由 URL 决定，不能只取 DOM 首个 section。 */
export function buildPinterestMultiCloseupPage(options: {
  order?: 'stale-first' | 'current-first';
  includeCurrent?: boolean;
} = {}): string {
  const stale = `<section id="closeup-image-container-${PINTEREST_CLOSEUP_STALE_ID}">
    <img src="${PINTEREST_CLOSEUP_STALE_PREVIEW}" alt="旧作品">
  </section>`;
  const current = `<section id="closeup-image-container-${PINTEREST_CLOSEUP_ID}">
    <img src="${PINTEREST_CLOSEUP_PREVIEW}" alt="合成主图">
  </section>`;
  const includeCurrent = options.includeCurrent !== false;
  const order = options.order ?? 'stale-first';
  const sections = includeCurrent
    ? order === 'stale-first' ? `${stale}${current}` : `${current}${stale}`
    : stale;
  return page(
    '合成多容器作品 | Pinterest',
    `<meta property="og:title" content="合成多容器作品">
     <meta property="og:image" content="${PINTEREST_CLOSEUP_STALE_PREVIEW}">`,
    `<main>
      ${sections}
      <div data-testid="closeup-metadata-details-flex"><h1>合成多容器作品</h1></div>
    </main>`,
  );
}

/** 旧结构 data-testid=closeup-content 静态主图 + 相关推荐里的视频卡，不得把静态图误判为视频。 */
export function buildPinterestLegacyCloseupContentPage(): string {
  return page(
    '旧结构静态图片作品 | Pinterest',
    `<meta property="og:title" content="旧结构静态图片作品">
     <meta property="og:description" content="旧结构合成描述。">`,
    `<main>
      <div data-testid="closeup-content">
        <img src="${PINTEREST_CLOSEUP_PREVIEW}" alt="合成主图">
      </div>
      <div data-testid="related-pins">
        <div data-testid="pin">
          <a href="/pin/900000000000000006/">
            <video poster="${PINTEREST_CLOSEUP_VIDEO_POSTER}"></video>
            <img src="${PINTEREST_CLOSEUP_VIDEO_POSTER}" alt="相关推荐视频">
          </a>
        </div>
      </div>
    </main>`,
  );
}

/** 新版真实主图容器为视频：不能当图片作品注入或收封面。 */
export function buildPinterestCloseupVideoPage(): string {
  return page(
    '合成视频作品 | Pinterest',
    `<meta property="og:type" content="video.other">`,
    `
    <main>
      <section id="closeup-image-container-${PINTEREST_CLOSEUP_ID}">
        <video poster="${PINTEREST_CLOSEUP_VIDEO_POSTER}"></video>
        <img src="${PINTEREST_CLOSEUP_VIDEO_POSTER}" alt="视频封面">
      </section>
      <div data-testid="closeup-metadata-details-flex"><h1>合成视频作品</h1></div>
    </main>`,
  );
}

export function buildPinterestDetailHtml(): string {
  return page(
    '北欧风客厅灵感 | Pinterest',
    `<meta property="og:title" content="北欧风客厅灵感">
     <meta property="og:description" content="暖色木质与浅灰布艺的组合。">
     <meta property="og:image" content="https://i.pinimg.com/236x/ab/cd/ef/closeup.jpg">`,
    `
    <header data-testid="header"><nav>Pinterest 顶部导航</nav></header>
    <main>
      <h1>北欧风客厅灵感</h1>
      <div data-testid="pin-closeup">
        <div data-testid="pin-closeup-image">
          <img src="https://i.pinimg.com/236x/ab/cd/ef/closeup.jpg"
            srcset="https://i.pinimg.com/564x/ab/cd/ef/closeup.jpg 1x" alt="客厅">
        </div>
        <div data-testid="truncated-description">暖色木质与浅灰布艺的组合。</div>
        <div data-testid="creator-profile-name">Alice</div>
      </div>
      <div data-testid="related-pins">
        <div data-testid="pin">
          <a href="/pin/999000111/"><img src="https://i.pinimg.com/236x/99/99/99/related.jpg" alt="相关推荐"></a>
        </div>
      </div>
    </main>
    <footer>Pinterest 页脚噪声</footer>`,
  );
}

/* ------------------------------------------------------------------ */
/* B 站视频                                                            */
/* ------------------------------------------------------------------ */

export const BILI2_VIDEO_COVER = 'https://i0.hdslb.com/bfs/archive/example-video-cover.jpg';
export const BILI2_VIDEO_AVATAR = 'https://i0.hdslb.com/bfs/face/example-up-avatar.jpg';
export const BILI2_VIDEO_MAIN_WORLD = {
  video: {
    bvid: 'BV1Example0001',
    title: '示例视频标题',
    desc: '示例视频简介正文，用于校验一键剪藏。',
    pic: BILI2_VIDEO_COVER,
    pubdate: 1796083200,
    duration: 180,
    width: 1920,
    height: 1080,
    author: 'alice',
  },
};

export function buildBilibiliVideoPage(): string {
  return page(
    '示例视频标题_哔哩哔哩_bilibili',
    `<meta name="author" content="alice">
     <meta property="og:image" content="${BILI2_VIDEO_COVER}">`,
    `
    <header id="biliMainHeader"><nav>首页 番剧 直播</nav></header>
    <h1 class="video-title" title="示例视频标题">示例视频标题</h1>
    <div class="up-info">
      <div class="up-info__avatar"><img src="${BILI2_VIDEO_AVATAR}" alt="alice"></div>
      <span class="up-name">alice</span>
    </div>
    <div class="desc-info-text">示例视频简介正文，用于校验一键剪藏。</div>
    <div class="video-toolbar-left">
      <div class="toolbar-left-item-wrap"><span class="video-like">点赞 120</span></div>
      <div class="toolbar-left-item-wrap"><span id="video-favorite">收藏 30</span></div>
      <div class="toolbar-left-item-wrap"><span class="video-share">分享</span></div>
    </div>
    <div class="bili-comments">评论噪音</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 微信公众号文章                                                      */
/* ------------------------------------------------------------------ */

export const WECHAT2_BODY_IMAGE = 'https://mmbiz.qpic.cn/mmbiz_png/example-body/640?wx_fmt=png';
export const WECHAT2_COVER_IMAGE = 'https://mmbiz.qpic.cn/mmbiz_png/example-cover/0?wx_fmt=png';

export function buildWechatArticlePage(): string {
  return page(
    '示例公众号文章标题 - 微信公众平台',
    `<meta property="og:title" content="示例公众号文章标题">
     <meta name="author" content="alice">
     <meta property="og:image" content="${WECHAT2_COVER_IMAGE}">`,
    `
    <div id="img-content"><div id="js_article">
      <h1 id="activity-name">示例公众号文章标题</h1>
      <div class="rich_media_meta_list">
        <span id="js_name">示例公众号</span>
        <a id="js_author_name">alice</a>
        <em id="publish_time">2026-12-01 10:20</em>
      </div>
      <div id="js_content" style="visibility: hidden; opacity: 0;">
        <p>第一段示例正文，公众号长文内容。</p>
        <p><img data-src="${WECHAT2_BODY_IMAGE}&amp;tp=webp" src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" data-ratio="0.5"></p>
        <p>第二段示例正文，确保懒加载原图完整落盘。</p>
      </div>
    </div></div>
    <div id="js_bottom_ad_area">广告区</div>
    <div class="rich_media_tool">点赞 在看</div>
    <div id="js_cmt_container">留言区噪音</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 知乎专栏与回答                                                      */
/* ------------------------------------------------------------------ */

export const ZHIHU2_COLUMN_IMAGE = 'https://pic1.zhimg.com/v2-column-body_r.jpg';
export const ZHIHU2_ANSWER_IMAGE = 'https://pic2.zhimg.com/v2-answer-body_r.jpg';

export function buildZhihuColumnPage(): string {
  return page(
    '示例专栏文章标题 - 知乎',
    `<meta property="og:title" content="示例专栏文章标题">
     <meta itemprop="name" content="示例专栏文章标题">`,
    `
    <header class="AppHeader"><nav>知乎顶部导航</nav></header>
    <article class="Post-Main">
      <div class="Post-Header">
        <h1 class="Post-Title">示例专栏文章标题</h1>
        <div class="Post-Author">
          <div class="AuthorInfo">
            <span class="AuthorInfo-name">alice</span>
            <span class="ContentItem-time">发布于 2026-12-02 09:00</span>
          </div>
        </div>
        <div class="ColumnInfo">
          <a class="ColumnInfo-title" href="/example-column">示例专栏</a>
        </div>
        <div class="Post-Topics">
          <a class="Tag" href="/topic/1"><span class="Tag-content">剪藏工具</span></a>
          <a class="Tag" href="/topic/2"><span class="Tag-content">知识管理</span></a>
        </div>
      </div>
      <div class="Post-RichTextContainer">
        <div class="RichText ztext">
          <p>专栏第一段正文内容。</p>
          <img src="data:image/svg+xml;utf8,%3Csvg%3E%3C/svg%3E" data-original="${ZHIHU2_COLUMN_IMAGE}" alt="专栏配图">
          <p>专栏第二段正文内容。</p>
        </div>
      </div>
      <div class="ContentItem-actions">赞同 42 · 评论 5</div>
      <div class="Recommendations"><p>无关推荐流内容</p></div>
    </article>
    <div class="Comments-container"><p>评论区噪音</p></div>
    <footer>知乎页脚噪声</footer>`,
  );
}

export function buildZhihuAnswerPage(): string {
  return page(
    '如何评价示例产品？ - 知乎',
    `<meta itemprop="name" content="如何评价示例产品？">`,
    `
    <header class="AppHeader"><nav>知乎顶部导航</nav></header>
    <main>
      <h1 class="QuestionHeader-title">如何评价示例产品？</h1>
      <div class="QuestionHeader-topics">
        <a class="Tag" href="/topic/1"><span class="Tag-content">效率工具</span></a>
        <a class="Tag" href="/topic/2"><span class="Tag-content">本地优先</span></a>
      </div>
      <div class="QuestionRichText"><div class="RichText"><p>问题描述正文。</p></div></div>
      <div class="List-item AnswerItem" itemid="987654321" id="answer-target">
        <div class="AuthorInfo">
          <span class="AuthorInfo-name">bob</span>
          <span class="ContentItem-time">发布于 2026-12-03 11:30</span>
        </div>
        <div class="RichText ztext">
          <p>回答第一段正文内容，只应保存这条回答。</p>
          <img src="data:image/svg+xml;utf8,%3Csvg%3E%3C/svg%3E" data-original="${ZHIHU2_ANSWER_IMAGE}" alt="回答配图">
          <p>回答第二段正文内容。</p>
        </div>
        <div class="ContentItem-actions">
          <button type="button">赞同 12</button>
          <button type="button">评论 3</button>
        </div>
      </div>
      <div class="List-item AnswerItem" itemid="111111111" id="other-answer">
        <div class="AuthorInfo"><span class="AuthorInfo-name">carol</span></div>
        <div class="RichText ztext"><p>另一条无关回答内容。</p></div>
      </div>
      <div class="Recommendations"><p>无关推荐流内容</p></div>
    </main>
    <footer>知乎页脚噪声</footer>`,
  );
}
