/**
 * X 剪藏质量最小样本（全部合成、去隐私化，不访问网络）。
 * 每个样本只保留复现场景必需的 DOM 结构，预期值集中导出供定向检查复用。
 */

function xDocument(title: string, body: string): string {
  return `<!doctype html>
<html lang="zh"><head>
<meta charset="utf-8">
<title>${title}</title>
<style>
  body { margin: 0; color: #0f1419; background: #ffffff; }
  [data-testid="tweetText"] { white-space: pre-wrap; }
</style>
</head><body>${body}</body></html>`;
}

const MEDIA_BASE = 'https://pbs.twimg.com/media/';

function mediaOrig(name: string, format: 'jpg' | 'png' | 'webp'): string {
  return `${MEDIA_BASE}${name}?format=${format}&name=orig`;
}

/* ------------------------------------------------------------------ */
/* 场景一：单帖多图                                                      */
/* ------------------------------------------------------------------ */

export const X_SINGLE_URL = 'https://x.com/alice/status/9001';
export const X_SINGLE_PAGE_TITLE = '四张图的单帖 / X';
export const X_SINGLE_TEXT = '四张图的单帖，按原顺序保存。';
export const X_SINGLE_AUTHOR = 'Alice (@alice)';
export const X_SINGLE_PUBLISHED = '2026-12-06T09:00:00Z';
export const X_SINGLE_IMAGES = [
  mediaOrig('SingleA', 'jpg'),
  mediaOrig('SingleB', 'png'),
  mediaOrig('SingleC', 'jpg'),
  mediaOrig('SingleD', 'webp'),
] as const;

export function buildXSingleMultiImagePage(): string {
  return xDocument(
    X_SINGLE_PAGE_TITLE,
    `
      <header role="banner">X 顶栏导航</header>
      <div data-testid="sidebarColumn"><span>侧栏推荐内容</span></div>
      <main>
        <div data-testid="primaryColumn">
          <article data-testid="tweet">
            <div data-testid="User-Name">
              <img src="https://pbs.twimg.com/profile_images/1/single_avatar.jpg" alt="">
              <span>Alice</span><span>@alice</span>
            </div>
            <a href="/alice/status/9001"><time datetime="${X_SINGLE_PUBLISHED}">12月6日</time></a>
            <div data-testid="tweetText">${X_SINGLE_TEXT}</div>
            <div data-testid="tweetPhoto">
              <img src="${MEDIA_BASE}SingleA?format=jpg&amp;name=small" alt="图A">
              <img src="${MEDIA_BASE}SingleB?format=png&amp;name=large" alt="图B">
              <img src="${MEDIA_BASE}SingleC?format=jpg&amp;name=small" alt="图C">
              <img src="${MEDIA_BASE}SingleD?format=webp&amp;name=small" alt="图D">
            </div>
            <img src="https://abs.twimg.com/emoji/v2/svg/1f600.svg" alt="😀">
            <div role="group">
              <button data-testid="like">喜欢</button>
              <a href="/alice/status/9001/analytics">1.2万</a>
            </div>
          </article>
          <article data-testid="tweet">
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
            <div data-testid="tweetText">单帖下的网友评论不应进入正文</div>
          </article>
        </div>
      </main>
      <div data-testid="loginButton">登录 X</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 场景二：长串与截断                                                    */
/* ------------------------------------------------------------------ */

export const X_THREAD_URL = 'https://x.com/alice/status/7001';
export const X_THREAD_PAGE_TITLE = '长串质量样本 / X';
export const X_THREAD_TITLE = '第 1 条：长串起点';
export const X_THREAD_AUTHOR = 'Alice (@alice)';
export const X_THREAD_PUBLISHED = '2026-12-06T09:00:00Z';
export const X_THREAD_MAX = 30;
export const X_THREAD_IMAGES = [
  mediaOrig('Thread1A', 'jpg'),
  mediaOrig('Thread1B', 'png'),
  mediaOrig('Thread10', 'jpg'),
  mediaOrig('ThreadQuote15', 'jpg'),
  mediaOrig('Thread30', 'webp'),
] as const;
export const X_THREAD_FORBIDDEN = [
  '第 31 条：超出上限不应进入正文或快照',
  'ThreadOverflow',
  '网友评论：不应拼进长串',
  '31 / 30',
] as const;

function xThreadTweet(index: number): string {
  const id = 7000 + index;
  let extra = '';
  if (index === 1) {
    extra = `
      <div data-testid="tweetPhoto">
        <img src="${MEDIA_BASE}Thread1A?format=jpg&amp;name=small" alt="首帖图A">
        <img src="${MEDIA_BASE}Thread1B?format=png&amp;name=small" alt="首帖图B">
      </div>`;
  } else if (index === 10) {
    extra = `<div data-testid="tweetPhoto"><img src="${MEDIA_BASE}Thread10?format=jpg&amp;name=small" alt="第10条图"></div>`;
  } else if (index === 15) {
    extra = `
      <div role="link" tabindex="0" data-testid="quoteTweet">
        <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
        <a href="/bob/status/1500"><time datetime="2026-12-05T08:00:00Z">12月5日</time></a>
        <div data-testid="tweetText">引用正文：只属于第 15 条。</div>
        <div data-testid="tweetPhoto">
          <img src="${MEDIA_BASE}ThreadQuote15?format=jpg&amp;name=small" alt="引用图">
        </div>
      </div>`;
  } else if (index === 30) {
    extra = `<div data-testid="tweetPhoto"><img src="${MEDIA_BASE}Thread30?format=webp&amp;name=small" alt="第30条图"></div>`;
  } else if (index === 31) {
    extra = `<div data-testid="tweetPhoto"><img src="${MEDIA_BASE}ThreadOverflow?format=jpg&amp;name=small" alt="超限图"></div>`;
  }
  const text =
    index === 1
      ? '第 1 条：长串起点'
      : index === 31
        ? '第 31 条：超出上限不应进入正文或快照'
        : index === 15
          ? '第 15 条：引用一条带图的帖子'
          : `第 ${index} 条：长串正文第 ${index} 段`;
  const avatar =
    index === 1
      ? '<img src="https://pbs.twimg.com/profile_images/7/thread_avatar.jpg" alt="">'
      : '';
  return `
    <article data-testid="tweet">
      <div data-testid="User-Name">${avatar}<span>Alice</span><span>@alice</span></div>
      <a href="/alice/status/${id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
      <div data-testid="tweetText">${text}</div>
      ${extra}
    </article>`;
}

export function buildXThreadTruncationPage(): string {
  const tweets = Array.from({ length: 31 }, (_, offset) => xThreadTweet(offset + 1)).join('');
  return xDocument(
    X_THREAD_PAGE_TITLE,
    `
      <header role="banner">X 顶栏导航</header>
      <div data-testid="sidebarColumn"><span>侧栏推荐内容</span></div>
      <main>
        <div data-testid="primaryColumn">
          ${tweets}
          <article data-testid="tweet">
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
            <div data-testid="tweetText">网友评论：不应拼进长串</div>
          </article>
        </div>
      </main>
      <div data-testid="loginButton">登录 X</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 场景三：引用图文归属                                                  */
/* ------------------------------------------------------------------ */

export const X_QUOTE_URL = 'https://x.com/alice/status/8001';
export const X_QUOTE_PAGE_TITLE = '引用图文归属 / X';
export const X_QUOTE_TEXT = '主帖正文：两张主帖图，再去引用另一条。';
export const X_QUOTE_AUTHOR = 'Alice (@alice)';
export const X_QUOTE_PUBLISHED = '2026-12-08T02:00:00Z';
export const X_QUOTE_HEADER =
  '> **引用 Bob (@bob)** · 2026-12-05 · [查看原帖](https://x.com/bob/status/8000)';
export const X_QUOTE_MAIN_IMAGES = [
  mediaOrig('MainA', 'jpg'),
  mediaOrig('MainB', 'png'),
] as const;
export const X_QUOTE_QUOTED_IMAGES = [
  mediaOrig('QuoteA', 'jpg'),
  mediaOrig('QuoteB', 'png'),
] as const;
export const X_QUOTE_IMAGES = [...X_QUOTE_MAIN_IMAGES, ...X_QUOTE_QUOTED_IMAGES] as const;

export function buildXQuoteAttributionPage(): string {
  return xDocument(
    X_QUOTE_PAGE_TITLE,
    `
      <header role="banner">X 顶栏导航</header>
      <div data-testid="sidebarColumn"><span>侧栏推荐内容</span></div>
      <main>
        <div data-testid="primaryColumn">
          <article data-testid="tweet">
            <div data-testid="User-Name">
              <img src="https://pbs.twimg.com/profile_images/3/main_avatar.jpg" alt="">
              <span>Alice</span><span>@alice</span>
            </div>
            <a href="/alice/status/8001"><time datetime="${X_QUOTE_PUBLISHED}">12月8日</time></a>
            <div data-testid="tweetText">${X_QUOTE_TEXT}</div>
            <div data-testid="tweetPhoto">
              <img src="${MEDIA_BASE}MainA?format=jpg&amp;name=small" alt="主帖图A">
              <img src="${MEDIA_BASE}MainB?format=png&amp;name=small" alt="主帖图B">
            </div>
            <div role="link" tabindex="0" data-testid="quoteTweet">
              <div data-testid="User-Name">
                <img src="https://pbs.twimg.com/profile_images/4/quote_avatar.jpg" alt="">
                <span>Bob</span><span>@bob</span>
              </div>
              <a href="/bob/status/8000"><time datetime="2026-12-05T08:00:00Z">12月5日</time></a>
              <div data-testid="tweetText">引用正文：两张引用图跟着引用块走。</div>
              <div data-testid="tweetPhoto">
                <img src="${MEDIA_BASE}QuoteA?format=jpg&amp;name=small" alt="引用图A">
                <img src="${MEDIA_BASE}QuoteB?format=png&amp;name=small" alt="引用图B">
              </div>
            </div>
            <div role="group"><button data-testid="like">喜欢</button></div>
          </article>
          <article data-testid="tweet">
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
            <div data-testid="tweetText">网友评论不应进入引用或正文</div>
          </article>
        </div>
      </main>`,
  );
}

/* ------------------------------------------------------------------ */
/* 场景四：长文章                                                        */
/* ------------------------------------------------------------------ */

export const X_ARTICLE_URL = 'https://x.com/alice/article/9100';
export const X_ARTICLE_PAGE_TITLE = '长文章质量样本 / X';
export const X_ARTICLE_TITLE = '长文章质量样本：本地优先剪藏';
export const X_ARTICLE_AUTHOR = 'Alice (@alice)';
export const X_ARTICLE_PUBLISHED = '2026-12-03T04:05:06.000Z';
export const X_ARTICLE_COVER = mediaOrig('ArticleCover', 'jpg');
export const X_ARTICLE_IMAGES = [
  mediaOrig('InnerA', 'jpg'),
  mediaOrig('InnerB', 'png'),
  mediaOrig('QuotePost', 'jpg'),
] as const;
export const X_ARTICLE_SNAPSHOT_IMAGES = [X_ARTICLE_COVER, ...X_ARTICLE_IMAGES] as const;
export const X_ARTICLE_CODE = [
  '```bash',
  'fullfold search "sample query" --limit 5',
  '  echo "  keep indent"',
  '```',
].join('\n');
export const X_ARTICLE_QUOTE_HEADER = '> **引用 Bob (@bob)**';

export function buildXArticleLongformPage(): string {
  return xDocument(
    X_ARTICLE_PAGE_TITLE,
    `
      <header role="banner">X 顶栏导航</header>
      <div data-testid="sidebarColumn"><span>侧栏推荐内容</span></div>
      <main>
        <article data-testid="tweet">
          <time datetime="${X_ARTICLE_PUBLISHED}">12月3日</time>
          <div data-testid="twitterArticleReadView">
            <div data-testid="User-Name">
              <img src="https://pbs.twimg.com/profile_images/5/article_avatar.jpg" alt="">
              <span>Alice</span><span>@alice</span>
            </div>
            <h1 data-testid="twitter-article-title">${X_ARTICLE_TITLE}</h1>
            <img src="${MEDIA_BASE}ArticleCover?format=jpg&amp;name=small" alt="封面">
            <div data-testid="longformRichTextComponent">
              <div data-block="true"><p>开篇段落：把长文章完整收进本地。</p></div>
              <h2>一、保留结构</h2>
              <ul>
                <li>列表项一：标题只出现一次</li>
                <li>列表项二：代码块保留缩进</li>
              </ul>
              <div data-block="true"><p>代码块里的地址不是配图：</p></div>
              <pre><code class="language-bash">fullfold search "sample query" --limit 5
  echo "  keep indent"<span role="button">Copy</span></code></pre>
              <div data-block="true"><p>代码块里的媒体地址保留原样：</p></div>
              <pre><code class="language-text">pbs.twimg.com/media/NotAnImage?format=jpg</code></pre>
              <div data-block="true"><img src="${MEDIA_BASE}InnerA?format=jpg&amp;name=small" alt="插图A"></div>
              <div data-block="true"><img src="${MEDIA_BASE}InnerB?format=png&amp;name=small" alt="插图B"></div>
              <div role="link" tabindex="0" data-testid="quoteTweet">
                <div data-testid="User-Name">
                  <img src="https://pbs.twimg.com/profile_images/6/quote_avatar.jpg" alt="">
                  <span>Bob</span><span>@bob</span>
                </div>
                <div data-testid="tweetText">文内引用的观点：保留引用块。</div>
                <div data-testid="tweetPhoto">
                  <img src="${MEDIA_BASE}QuotePost?format=jpg&amp;name=small" alt="引用图">
                </div>
              </div>
              <script>window.evil = 1</script>
            </div>
          </div>
          <div role="group"><button data-testid="like">喜欢</button></div>
        </article>
        <article data-testid="tweet">
          <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
          <div data-testid="tweetText">评论区噪音不应进入长文章快照</div>
        </article>
      </main>
      <div data-testid="loginButton">登录 X</div>`,
  );
}

/* ------------------------------------------------------------------ */
/* 场景五：新版 xds-layout（focal 无 role=article + aria-labelledby 回复）  */
/* ------------------------------------------------------------------ */

export const X_NEW_FOCAL_URL = 'https://x.com/alice/status/9201';
export const X_NEW_FOCAL_PAGE_TITLE = '新版 X 详情页样本 / X';
export const X_NEW_FOCAL_AUTHOR = 'Alice (@alice)';
export const X_NEW_FOCAL_TEXT_MARKER = '新版详情页正文：保留 **结构** 与外链';
export const X_NEW_FOCAL_MAIN_IMAGES = [
  mediaOrig('NewMainA', 'jpg'),
  mediaOrig('NewMainB', 'png'),
] as const;
export const X_NEW_FOCAL_QUOTE_IMAGE = mediaOrig('NewQuoteA', 'jpg');
export const X_NEW_FOCAL_REPLY_IMAGE = mediaOrig('NewReply1', 'jpg');
export const X_NEW_FOCAL_IMAGES = [
  ...X_NEW_FOCAL_MAIN_IMAGES,
  X_NEW_FOCAL_QUOTE_IMAGE,
  X_NEW_FOCAL_REPLY_IMAGE,
] as const;
export const X_NEW_FOCAL_QUOTE_HEADER = '> **引用 Bob (@bob)** · 2026-12-19 · [查看原帖](https://x.com/bob/status/9200)';
export const X_NEW_FOCAL_FORBIDDEN = [
  'Promoted',
  'Bob liked this',
  'Replying to @bob',
  'Show translation',
  '侧栏推荐正文',
  '网友回复不应进入长串',
  'alice_avatar',
  'bob_avatar',
  'carol_avatar',
] as const;

export function buildXNewLayoutFocalPage(): string {
  return xDocument(
    X_NEW_FOCAL_PAGE_TITLE,
    `
      <header role="banner">X 顶栏导航</header>
      <main>
        <div class="css-175oi2r max-w-[var(--x-timeline-max-width,600px)]">
          <section role="region" aria-labelledby="accessible-list-0">
            <h1 id="accessible-list-0" class="sr-only">Conversation</h1>
            <div data-navigation-stop>
              <article>
                <div class="author-header">
                  <div><img src="https://pbs.twimg.com/profile_images/1/alice_avatar.jpg" alt=""></div>
                  <div><span>Alice</span><span>@alice</span></div>
                  <button><span>Follow</span></button>
                </div>
                <div><span class="css-146c3p1 max-w-full text-[length:inherit]">新版详情页正文：保留 <strong>结构</strong> 与外链 <a href="https://example.com/new">https://example.com/new</a> 🎉<br>第二行</span></div>
                <div>
                  <img src="${MEDIA_BASE}NewMainA?format=jpg&amp;name=large" alt="主图A">
                  <img src="${MEDIA_BASE}NewMainB?format=png&amp;name=large" alt="主图B">
                </div>
                <div role="link" tabindex="0">
                  <div>
                    <img src="https://pbs.twimg.com/profile_images/2/bob_avatar.jpg" alt="">
                    <span>Bob</span><span>@bob</span>
                  </div>
                  <a href="/bob/status/9200">8:00 AM · Dec 19, 2026</a>
                  <div><span class="max-w-full text-[length:inherit]">引用正文：只属于引用块。</span></div>
                  <img src="${MEDIA_BASE}NewQuoteA?format=jpg&amp;name=large" alt="引用图">
                </div>
                <div>
                  <a href="/alice/status/9201">1:47 PM · Dec 20, 2026</a>
                  <button aria-label="Show translation"><span>Show translation</span></button>
                </div>
                <div id="id__main-counts">
                  <span>88</span><button data-testid="like" aria-label="88 Likes. Like">Like</button>
                </div>
                <h1 class="sr-only">新版详情页正文：保留 **结构** 与外链。 🎉 第二行</h1>
              </article>
            </div>
            <div role="article" aria-labelledby="id__reply-promoted id__reply-social id__reply-author id__reply-time id__reply-reply id__reply-text id__reply-attachments id__reply-counts">
              <div id="id__reply-promoted">Promoted</div>
              <div id="id__reply-social">Bob liked this</div>
              <article role="none">
                <div id="id__reply-author">
                  <img src="https://pbs.twimg.com/profile_images/1/alice_avatar.jpg" alt="">
                  <span>Alice</span><span>@alice</span>
                </div>
                <a id="id__reply-time" href="/alice/status/9202">1:48 PM · Dec 20, 2026</a>
                <div id="id__reply-reply">Replying to @alice</div>
                <div id="id__reply-text"><span class="max-w-full text-[length:inherit]">同作者续帖：只属于续帖的正文。</span></div>
                <div id="id__reply-attachments">
                  <img src="${MEDIA_BASE}NewReply1?format=jpg&amp;name=large" alt="续帖图">
                </div>
                <div id="id__reply-counts"><span>7</span><button data-testid="like">Like</button></div>
              </article>
            </div>
            <div role="article" aria-labelledby="id__other-author id__other-time id__other-text id__other-counts">
              <article role="none">
                <div id="id__other-author"><span>Bob</span><span>@bob</span></div>
                <a id="id__other-time" href="/bob/status/9203">1:49 PM · Dec 20, 2026</a>
                <div id="id__other-text"><span class="max-w-full text-[length:inherit]">网友回复不应进入长串</span></div>
              </article>
            </div>
          </section>
        </div>
        <aside aria-label="推荐">
          <div role="article" aria-labelledby="id__rec-author id__rec-time id__rec-text">
            <article role="none">
              <div id="id__rec-author">
                <img src="https://pbs.twimg.com/profile_images/3/carol_avatar.jpg" alt="">
                <span>Carol</span><span>@carol</span>
              </div>
              <a id="id__rec-time" href="/carol/status/9299">2:00 PM · Dec 20, 2026</a>
              <div id="id__rec-text"><span class="max-w-full text-[length:inherit]">侧栏推荐正文</span></div>
            </article>
          </div>
        </aside>
      </main>`,
  );
}
