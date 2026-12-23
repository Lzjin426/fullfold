/**
 * 技术 / 海外 / 灵感图库高频站离线样本（合成、去隐私化，不访问网络）。
 *
 * 覆盖 GitHub README、MDN 文档、Substack 通讯、Medium 长文与 21st.dev 组件页；
 * 站点结构、类名、懒加载属性来自公开页面，文本与链接全部使用 alice / bob / example 占位。
 */

function doc(title: string, head: string, body: string, lang = 'en'): string {
  return `<!doctype html>
<html lang="${lang}"><head>
<meta charset="utf-8">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const PUBLISHING_URLS = {
  mdn: 'https://developer.mozilla.org/en-US/docs/Web/API/Fetch_API',
  substack: 'https://alice.substack.com/p/example-post',
  medium: 'https://medium.com/@alice/example-story-1234567890ab',
  twentyfirst: 'https://21st.dev/community/components/alice/glow-card',
} as const;

/* ------------------------------------------------------------------ */
/* MDN 文档页                                                          */
/* ------------------------------------------------------------------ */

export const MDN_TITLE = 'Fetch API';
export const MDN_PUBLISHED = '2026-12-01';
export const MDN_IMAGE =
  'https://developer.mozilla.org/mdn/shared-assets/images/examples/fetch-diagram.png';

export function buildMdnPage(): string {
  return doc(
    `${MDN_TITLE} - MDN Web Docs`,
    `<meta name="modified" content="${MDN_PUBLISHED}">
<style>
  .main-page-content { max-width: 760px; }
</style>`,
    `<header class="page-header"><nav><a href="/en-US/">References</a><a href="/en-US/docs/Web/JavaScript">JavaScript</a></nav></header>
<div class="page-with-sidebars">
  <aside class="sidebar"><nav><h2>Fetch API</h2><a href="#syntax">Syntax</a></nav></aside>
  <main id="content">
    <article class="main-page-content" lang="en-US">
      <header>
        <h1>${MDN_TITLE}</h1>
        <div class="page-meta"><time datetime="${MDN_PUBLISHED}">Last modified: Dec 1, 2026</time></div>
      </header>
      <div class="section-content"><p>The Fetch API provides an interface for fetching resources across the network.</p></div>
      <section id="syntax">
        <h2>Syntax</h2>
        <pre class="brush: js"><code>const response = await fetch(url);
const data = await response.json();</code></pre>
      </section>
      <div class="notecard note"><p>Note: 示例提示，说明请求会返回 Promise。</p></div>
      <section id="examples">
        <h2>Examples</h2>
        <table class="standard-table">
          <thead><tr><th>Method</th><th>Description</th></tr></thead>
          <tbody><tr><td>GET</td><td>Request data</td></tr><tr><td>POST</td><td>Send data</td></tr></tbody>
        </table>
      </section>
      <figure>
        <img src="${MDN_IMAGE}" alt="Fetch diagram" width="680" height="320">
        <figcaption>请求与响应流程示意。</figcaption>
      </figure>
      <section id="specifications">
        <h2>Specifications</h2>
        <p>Fetch Standard</p>
      </section>
    </article>
    <div class="prev-next"><a href="/prev">Previous</a><a href="/next">Next</a></div>
  </main>
</div>
<div class="page-footer">Was this page helpful?</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* MDN 文档页（真实 `main#content.layout__content` 结构）                */
/* ------------------------------------------------------------------ */

export function buildMdnModernPage(): string {
  return doc(
    `${MDN_TITLE} - Web APIs | MDN`,
    `<meta name="modified" content="${MDN_PUBLISHED}">
<style>
  #content { max-width: 1440px; }
  .content-section { max-width: 760px; }
</style>`,
    `<div class="page-layout__banner" data-scheme="">
  <mdn-placement-top></mdn-placement-top>
</div>
<header class="page-layout__header">
  <nav class="navigation" data-scheme="" data-open="false">
    <div class="navigation__logo">MDN</div>
    <div class="navigation__menu">
      <nav class="menu">
        <div class="menu__tab" data-section="html"><span class="menu__panel">Get to know MDN better 站点菜单噪声</span></div>
        <div class="menu__tab" data-section="css"><span>HTML 站点菜单噪声</span></div>
      </nav>
    </div>
    <mdn-search-modal id="mdn-search"></mdn-search-modal>
  </nav>
</header>
<div class="breadcrumbs-bar" data-scheme="">
  <mdn-toggle-sidebar></mdn-toggle-sidebar>
  <span>面包屑导航噪声</span>
</div>
<div class="page-layout__main">
<div class="layout__2-sidebars-inline reference-layout">
<main id="content" tabindex="-1" class="layout__content">
  <div class="layout__header reference-layout__header">
    <mdn-survey>调查问卷噪声不应进入正文</mdn-survey>
    <h1>${MDN_TITLE}</h1>
    <section class="content-section">
      <p>The Fetch API provides an interface for fetching resources across the network.</p>
    </section>
  </div>
  <aside class="layout__right-sidebar reference-layout__toc">
    <nav class="reference-toc">
      <h2>In this article</h2>
      <ul><li><a href="#concepts_and_usage">目录噪声：Concepts and usage</a></li><li><a href="#interfaces">目录噪声：Interfaces</a></li></ul>
    </nav>
    <mdn-placement-sidebar>侧栏推广噪声</mdn-placement-sidebar>
  </aside>
  <div class="layout__body reference-layout__body">
    <section class="content-section" aria-labelledby="concepts_and_usage">
      <h2 id="concepts_and_usage" class="heading"><a class="heading-anchor" href="#concepts_and_usage">Concepts and usage</a></h2>
      <p>The Fetch API uses <a href="/en-US/docs/Web/API/Request"><code>Request</code></a> and <a href="/en-US/docs/Web/API/Response"><code>Response</code></a> objects.</p>
      <pre class="brush: js"><code>const response = await fetch(url);
const data = await response.json();</code></pre>
      <figure>
        <img src="${MDN_IMAGE}" alt="Fetch diagram" width="680" height="320">
        <figcaption>请求与响应流程示意。</figcaption>
      </figure>
    </section>
    <section class="content-section" aria-labelledby="interfaces">
      <h2 id="interfaces" class="heading"><a class="heading-anchor" href="#interfaces">Interfaces</a></h2>
      <dl><dt id="window.fetch">Window.fetch()</dt><dd>发起请求并返回 Promise。</dd></dl>
    </section>
    <section class="content-section" aria-labelledby="specifications">
      <h2 id="specifications" class="heading"><a class="heading-anchor" href="#specifications">Specifications</a></h2>
      <table class="standard-table">
        <thead><tr><th>Specification</th><th>Status</th></tr></thead>
        <tbody><tr><td><a href="https://fetch.spec.whatwg.org/">Fetch Standard</a></td><td>Living Standard</td></tr></tbody>
      </table>
    </section>
    <section class="content-section" aria-labelledby="browser_compatibility">
      <h2 id="browser_compatibility" class="heading"><a class="heading-anchor" href="#browser_compatibility">Browser compatibility</a></h2>
      <mdn-compat-table-lazy locale="en-US" query="api.fetch"><template shadowrootmode="open"><p><noscript>Enable JavaScript to view this browser compatibility table.</noscript></p></template></mdn-compat-table-lazy>
    </section>
    <section class="content-section article-footer">
      <div class="article-footer__inner">
        <h2 id="feedback">Feedback</h2>
        <mdn-content-feedback>Was this page helpful? 反馈噪声</mdn-content-feedback>
      </div>
    </section>
  </div>
</main>
<aside class="layout__left-sidebar" id="main-sidebar">
  <nav class="left-sidebar">
    <div class="left-sidebar__header"><h2>左侧导航噪声：Fetch API</h2></div>
    <div class="left-sidebar__content">
      <a href="/en-US/docs/Web/API/Fetch_API">Guides</a>
      <a href="/en-US/docs/Web/API/Using_Fetch">Using the Fetch API</a>
    </div>
  </nav>
</aside>
</div>
</div>
<div class="page-layout__footer">
  <footer class="footer">
    <div class="footer__mdn">Mozilla careers / Portions of this content 页脚噪声</div>
  </footer>
  <mdn-placement-bottom></mdn-placement-bottom>
</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* Substack 通讯文章                                                   */
/* ------------------------------------------------------------------ */

export const SUBSTACK_TITLE = '示例通讯：离线保存长文';
export const SUBSTACK_AUTHOR = 'alice';
export const SUBSTACK_PUBLISHED = '2026-12-01';
export const SUBSTACK_IMAGE =
  'https://substackcdn.com/image/fetch/w_1456,c_limit,f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fexample.com%2Fcover.png';

export function buildSubstackPage(): string {
  return doc(
    `${SUBSTACK_TITLE} - Alice's Substack`,
    `<meta name="author" content="${SUBSTACK_AUTHOR}">`,
    `<div id="entry"><div class="main">
  <article class="post">
    <header class="post-header">
      <h1 class="post-title">${SUBSTACK_TITLE}</h1>
      <div class="post-meta">
        <a class="post-author" href="/@alice">${SUBSTACK_AUTHOR}</a>
        <time datetime="${SUBSTACK_PUBLISHED}T08:00:00Z">Dec 1, 2026</time>
        <span class="post-subtitle">副标题示例</span>
      </div>
    </header>
    <div class="available-content"><div class="body markup">
      <p>第一段正文，含 <a href="https://example.com/ref">引用链接</a>。</p>
      <figure>
        <img src="${SUBSTACK_IMAGE}" alt="封面图" width="720" height="360">
        <figcaption>图 1：示例图注。</figcaption>
      </figure>
      <h2>小节标题</h2>
      <pre><code class="language-python">def greet(name):
    return f"hi {name}"</code></pre>
      <blockquote><p>引用段落：保留通讯原文。</p></blockquote>
      <table>
        <thead><tr><th>项</th><th>值</th></tr></thead>
        <tbody><tr><td>版本</td><td>1</td></tr></tbody>
      </table>
    </div></div>
    <div class="subscribe-widget"><p>Subscribe to Alice</p><button type="button">Subscribe</button></div>
    <div class="post-footer"><p>分享与点赞</p></div>
    <div class="comments"><p>评论噪音不应进入通讯正文</p></div>
  </article>
</div></div>
<div class="footer">Substack footer 示例</div>`,
  );
}

export const SUBSTACK_REAL_AUTHOR = 'bob';
export const SUBSTACK_REAL_TITLE = '真实结构通讯：作者字段在 meta';
export const SUBSTACK_REAL_PUBLISHED = '2026-12-04';

/**
 * 真实 Substack 文章页结构：pencraft 哈希类名，没有 `.post-author` 可见节点，
 * 作者来自 `<meta name="author">`（或 JSON-LD）。
 */
export function buildSubstackRealPage(variant: 'meta' | 'jsonld' = 'meta'): string {
  const authorHead =
    variant === 'meta'
      ? `<meta name="author" content="${SUBSTACK_REAL_AUTHOR}">`
      : `<script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle","author":{"@type":"Person","name":"${SUBSTACK_REAL_AUTHOR}"}}</script>`;
  return doc(
    SUBSTACK_REAL_TITLE,
    authorHead,
    `<div id="main">
  <article class="post">
    <div class="post-header">
      <h1 class="post-title">${SUBSTACK_REAL_TITLE}</h1>
      <div class="post-meta"><time datetime="${SUBSTACK_REAL_PUBLISHED}T10:00:00Z">Dec 4, 2026</time></div>
    </div>
    <div class="available-content"><div class="body markup">
      <p>真实 Substack 页面把作者放在 meta 标签，可见区只有哈希类名。</p>
      <p>第二段正文应保持可读。</p>
    </div></div>
    <div class="subscribe-widget"><p>Subscribe to On Substack</p></div>
    <div class="post-footer"><p>分享与点赞</p></div>
  </article>
</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* Medium 长文                                                         */
/* ------------------------------------------------------------------ */

export const MEDIUM_TITLE = '示例长文：从剪藏到离线阅读';
export const MEDIUM_AUTHOR = 'alice';
export const MEDIUM_PUBLISHED = '2026-12-01';
export const MEDIUM_IMAGE = 'https://miro.medium.com/v2/resize:fit:1400/1*example-feature.png';

export function buildMediumPage(): string {
  return doc(
    `${MEDIUM_TITLE} – Medium`,
    `<meta name="author" content="${MEDIUM_AUTHOR}">`,
    `<header class="site-header"><nav><a href="/">Medium</a><a href="/plans">Write</a></nav></header>
<article class="meteredContent">
  <header class="story-header">
    <h1 class="story-title" data-testid="storyTitle">${MEDIUM_TITLE}</h1>
    <div class="story-meta">
      <a class="story-author" href="/@alice">${MEDIUM_AUTHOR}</a>
      <time datetime="${MEDIUM_PUBLISHED}T08:00:00Z">Dec 1, 2026</time>
      <span class="reading-time">5 min read</span>
    </div>
  </header>
  <div class="story-body">
    <p>第一段正文：把网页保存为可离线阅读的条目。</p>
    <figure>
      <img src="${MEDIUM_IMAGE}" alt="特色图" width="720" height="360">
      <figcaption>图注：合成配图。</figcaption>
    </figure>
    <h2>示例小节</h2>
    <p>包含<em>强调</em>与<strong>加粗</strong>的段落。</p>
    <pre><code class="language-js">const cached = await cache.get(key);
return cached ?? null;</code></pre>
    <table>
      <thead><tr><th>字段</th><th>说明</th></tr></thead>
      <tbody><tr><td>cache</td><td>本地缓存</td></tr></tbody>
    </table>
  </div>
  <footer class="story-footer"><p>Claps 12</p></footer>
</article>
<div class="post-actions"><button type="button">Share</button></div>
<section class="related-stories"><h2>More from Alice</h2><p>相关推荐噪音</p></section>`,
  );
}

/* ------------------------------------------------------------------ */
/* 21st.dev 组件详情页                                                 */
/* ------------------------------------------------------------------ */

export const TWENTYFIRST_TITLE = 'Glow Card 示例组件';
export const TWENTYFIRST_AUTHOR = 'alice';
export const TWENTYFIRST_PUBLISHED = '2026-12-01';
export const TWENTYFIRST_AVATAR = 'https://cdn.21st.dev/avatars/alice.png';
export const TWENTYFIRST_PREVIEW = 'https://cdn.21st.dev/components/glow-card/preview.png';

export function buildTwentyFirstPage(): string {
  return doc(
    `${TWENTYFIRST_TITLE} | 21st.dev`,
    `<meta property="og:title" content="${TWENTYFIRST_TITLE}">`,
    `<div class="app-shell">
  <header class="site-header"><nav><a href="/">21st.dev</a><a href="/community/components">Components</a></nav></header>
  <aside class="sidebar"><p>Categories: Hero, Card, Button</p></aside>
  <main class="component-page">
    <article class="component-detail">
      <header class="component-hero">
        <h1 class="component-title">${TWENTYFIRST_TITLE}</h1>
        <p class="component-description">一个用于展示发光卡片效果的示例组件。</p>
        <div class="component-author">
          <img src="${TWENTYFIRST_AVATAR}" alt="alice" width="32" height="32">
          <a href="/alice">${TWENTYFIRST_AUTHOR}</a>
        </div>
        <div class="component-tags"><a href="/tags/react">React</a><a href="/tags/tailwind">Tailwind</a><a href="/tags/typescript">TypeScript</a></div>
        <time datetime="${TWENTYFIRST_PUBLISHED}">${TWENTYFIRST_PUBLISHED}</time>
      </header>
      <div class="component-body">
        <section class="component-preview">
          <h2>Preview</h2>
          <img src="${TWENTYFIRST_PREVIEW}" alt="Glow Card preview" width="720" height="360">
        </section>
        <section class="component-code">
          <h2>Code</h2>
          <pre><code class="language-tsx">export function GlowCard() {
  return &lt;div className="glow-card"&gt;Hello&lt;/div&gt;;
}</code></pre>
        </section>
        <section class="component-install">
          <h2>Installation</h2>
          <pre><code class="language-bash">npx shadcn@latest add glow-card</code></pre>
        </section>
        <section class="component-prompt">
          <h2>Prompt</h2>
          <p>使用提示：保留发光边框与暗色背景；关键词：React、Tailwind、TypeScript。</p>
        </section>
      </div>
    </article>
    <section class="related-components"><h2>Related</h2><p>相关组件推荐噪音</p></section>
  </main>
  <footer class="site-footer">21st.dev footer 示例</footer>
</div>`,
  );
}
