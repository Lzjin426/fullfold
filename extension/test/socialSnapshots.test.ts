// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { extractArticleFromLiveDocumentAsync, type ExtractedArticle } from '../src/lib/article';
import { collectXThreadLive, xTweetKey } from '../src/lib/x';
import {
  buildXSnapshotDocument,
  captureXArticleSlice,
  captureXTweetSlice,
  orderXSnapshots,
  type XTweetSlice,
} from '../src/lib/sites/xSnapshot';
import { xiaohongshuSiteAdapter } from '../src/lib/sites/xiaohongshu';
import { buildXhsSnapshotDocument } from '../src/lib/sites/xhsSnapshot';
import { renderBiliArticle } from '../src/lib/sites/bilibili';
import { attachSiteSnapshot, SOCIAL_SNAPSHOT_FALLBACK_CSS } from '../src/lib/sites/socialSnapshot';
import { buildSnapshotDocument } from '../src/lib/snapshot';
import {
  MAX_ARTICLE_IMAGES,
  buildExtractedArticlePayload,
  sourceFromPage,
} from '../src/lib/payload';

const X_URL = 'https://x.com/alice/status/100';
const XHS_NOTE_ID = '64f1a2b3c4d5e6f708091a2b';
const XHS_URL = `https://www.xiaohongshu.com/explore/${XHS_NOTE_ID}`;

function loadPage(html: string): Document {
  document.open();
  document.write(html);
  document.close();
  return document;
}

function xPage(body: string): Document {
  return loadPage(`<!doctype html>
<html lang="zh"><head>
<meta charset="utf-8">
<title>测试页 / X</title>
<style>
  body { margin: 0; background: #ffffff; color: #0f1419; font-family: sans-serif; }
  [data-testid="tweetText"] { white-space: pre-wrap; }
</style>
</head><body>${body}</body></html>`);
}

function fakeXWindow(url: string): Window {
  return {
    location: { href: url },
    getSelection: () => window.getSelection(),
    scrollY: 0,
    scrollTo: () => undefined,
    innerHeight: 800,
  } as unknown as Window;
}

function httpImageSources(html: string): string[] {
  const parsed = new DOMParser().parseFromString(html, 'text/html');
  return Array.from(parsed.querySelectorAll('img'))
    .map((img) => img.getAttribute('src') ?? '')
    .filter((src) => /^https?:/i.test(src));
}

/** 快照里的每张 http 图片都必须出现在下载清单里，否则离线打开就是空图。 */
function expectImagesListed(html: string, images: string[]): void {
  for (const src of httpImageSources(html)) expect(images).toContain(src);
}

function tweetMarkup(input: {
  id: string;
  handle?: string;
  text: string;
  extra?: string;
  fold?: boolean;
}): string {
  const handle = input.handle ?? 'alice';
  return `<article data-testid="tweet">
    <div data-testid="User-Name"><span>${handle}</span><span>@${handle}</span></div>
    <a href="/${handle}/status/${input.id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
    <div data-testid="tweetText">${input.text}</div>
    ${input.fold ? `<a data-testid="tweet-text-show-more-link" href="/alice/status/${input.id}">显示更多</a>` : ''}
    ${input.extra ?? ''}
  </article>`;
}

describe('X 单帖离线快照', () => {
  it('只保留主推文主栏，导航 / 侧栏 / 评论 / 登录条全部不进快照', async () => {
    const doc = xPage(`
      <header role="banner"><span>X 顶栏导航</span></header>
      <div data-testid="sidebarColumn"><span>侧边栏推荐内容</span></div>
      <main>
        ${tweetMarkup({
          id: '100',
          text: '主帖正文，必须完整保留。',
          extra: `<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/Abc123?format=jpg&name=small" alt="配图"></div>
            <div role="group" id="id__actions"><button data-testid="reply">回复</button><button data-testid="like">喜欢</button><a href="/alice/status/100/analytics">1.2万</a></div>
            <button data-testid="alice-follow">关注</button>`,
        })}
        ${tweetMarkup({ id: '200', handle: 'bob', text: '网友评论不该进快照' })}
      </main>
      <div data-testid="loginButton"><span>登录 X</span></div>
    `);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(X_URL), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).toContain('<html');
    expect(html).toContain('data-fullfold-snapshot-shell="1"');
    expect(html).toContain('主帖正文，必须完整保留。');
    expect(html).toContain('data-fullfold-fallback="1"');
    expect(html).toContain('color-scheme:light dark');
    // 导航 / 侧栏 / 评论 / 登录 / 互动条与关注按钮都不该出现
    expect(html).not.toContain('X 顶栏导航');
    expect(html).not.toContain('侧边栏推荐内容');
    expect(html).not.toContain('网友评论不该进快照');
    expect(html).not.toContain('登录 X');
    expect(html).not.toContain('data-testid="like"');
    expect(html).not.toContain('alice-follow');
    // 图片升级成 orig 且落在下载清单里
    expect(html).toContain('https://pbs.twimg.com/media/Abc123?format=jpg&amp;name=orig');
    expect(page.article.inlineImages).toContain('https://pbs.twimg.com/media/Abc123?format=jpg&name=orig');
    expectImagesListed(html, page.article.inlineImages);
  });

  it('视频播放器换成封面占位卡，封面图进入下载清单，不把视频位置删成空白', async () => {
    const doc = xPage(`
      <main>${tweetMarkup({
        id: '100',
        text: '一条带视频的推文',
        extra: `<div style="padding-bottom: 56.25%"><div data-testid="videoPlayer"><div data-testid="videoComponent">
            <video poster="https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/poster.jpg"></video>
            <img src="https://pbs.twimg.com/amplify_video_thumb/9/img/cover.jpg" alt="视频封面">
          </div></div></div>`,
      })}</main>`);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(X_URL), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).toContain('一条带视频的推文');
    expect(html).toContain('data-fullfold-video="1"');
    expect(html).toContain('class="fullfold-video-poster"');
    expect(html).toContain('alt="视频封面"');
    expect(html).toContain('原网页视频（可在纯净阅读中下载播放）');
    expect(html).toContain('https://pbs.twimg.com/amplify_video_thumb/9/img/cover.jpg');
    expect(html).not.toContain('<video');
    expect(html).not.toContain('data-testid="videoPlayer"');
    // 播放器壳的 padding-bottom 撑高必须清掉，离线快照不留一条空白。
    expect(html).not.toContain('padding-bottom: 56.25%');
    expect(page.article.inlineImages).toContain(
      'https://pbs.twimg.com/amplify_video_thumb/9/img/cover.jpg',
    );
    // 新契约：视频原位输出 `<video data-ff-id>`，封面走 poster；不再伪装成普通配图。
    expect(page.article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/poster.jpg"></video>',
    );
    expect(page.article.markdown).not.toMatch(/!\[[^\]]*\]\([^)]*_video_thumb/);
    expect(page.article.videos).toHaveLength(1);
    expect(page.article.videos?.[0]?.pageUrl).toBe(X_URL);
    expectImagesListed(html, page.article.inlineImages);
  });

  it('作者头像不进入 inlineImages 与快照下载清单，正文与引用推配图不受影响', async () => {
    const doc = xPage(`
      <main>
        <article data-testid="tweet">
          <div data-testid="User-Name"><img src="https://pbs.twimg.com/profile_images/9/avatar_x96.jpg" alt=""><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/100"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
          <div data-testid="tweetText">一条带引用与配图的推文</div>
          <div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/Body1?format=jpg&name=small" alt="正文配图"></div>
          <div data-testid="quoteTweet" role="link">
            <div data-testid="User-Name"><img src="https://pbs.twimg.com/profile_images/8/quote_avatar.jpg" alt=""><span>Bob</span><span>@bob</span></div>
            <div data-testid="tweetText">被引用的推文</div>
            <div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/Quote1?format=png&name=small" alt="引用配图"></div>
          </div>
        </article>
      </main>`);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(X_URL), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const inline = page.article.inlineImages;
    expect(inline.some((url) => url.includes('profile_images'))).toBe(false);
    expect(inline).toContain('https://pbs.twimg.com/media/Body1?format=jpg&name=orig');
    expect(inline).toContain('https://pbs.twimg.com/media/Quote1?format=png&name=orig');
    const html = page.article.snapshotHtml ?? '';
    expect(html).not.toContain('profile_images');
    expect(html).toContain('被引用的推文');
    expectImagesListed(html, inline);
  });

  it('长文章读视图里的作者头像同样不进入下载清单', async () => {
    const doc = xPage(`
      <main>
        <div data-testid="twitterArticleReadView">
          <div data-testid="User-Name"><img src="https://pbs.twimg.com/profile_images/7/author.jpg" alt=""><span>Alice</span><span>@alice</span></div>
          <h1 data-testid="twitter-article-title">长文标题</h1>
          <div data-testid="longformRichTextComponent">
            <div data-block="true"><span>长文正文</span></div>
            <div data-block="true"><img src="https://pbs.twimg.com/media/Inner1?format=png&name=small" alt="插图"></div>
          </div>
        </div>
      </main>`);
    const page = await extractArticleFromLiveDocumentAsync(
      doc,
      fakeXWindow('https://x.com/alice/article/99'),
      { expandThread: false },
    );
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    expect(page.article.inlineImages.some((url) => url.includes('profile_images'))).toBe(false);
    expect(page.article.inlineImages).toContain(
      'https://pbs.twimg.com/media/Inner1?format=png&name=orig',
    );
    expect(page.article.snapshotHtml ?? '').not.toContain('profile_images');
    expectImagesListed(page.article.snapshotHtml ?? '', page.article.inlineImages);
  });

  it('跨域样式表读不到时保留 <link>，并带上浅/深色兜底排版', async () => {
    const doc = loadPage(`<!doctype html><html lang="zh"><head>
      <meta charset="utf-8"><title>样式兜底</title>
      <link rel="stylesheet" href="https://cdn.example.com/blocked.css">
      <link rel="stylesheet" href="https://cdn.example.com/async.css">
      </head><body><main>${tweetMarkup({ id: '100', text: '样式兜底测试' })}</main></body></html>`);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(X_URL), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).toContain('https://cdn.example.com/blocked.css');
    expect(html).toContain('data-fullfold-fallback="1"');
    expect(html).toContain('prefers-color-scheme:dark');
    expect(SOCIAL_SNAPSHOT_FALLBACK_CSS).toContain('--ff-fg');
  });
});

describe('X 长串跨虚拟卸载拼接', () => {
  it('先出现的推文被卸载后仍完整保留，按 statusId 去重且保持原序', async () => {
    const all = Array.from({ length: 8 }, (_, index) =>
      tweetMarkup({
        id: String(index + 1),
        text: `第 ${index + 1} 条正文`,
        extra:
          index === 0
            ? `<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/First?format=jpg&name=small" alt="首帖配图"></div>`
            : '',
      }),
    );
    const doc = loadPage(`<!doctype html><html><head><title>长串</title></head><body><main id="tl">${all
      .slice(0, 4)
      .join('')}</main></body></html>`);
    const timeline = doc.querySelector('#tl') as HTMLElement;
    let y = 0;
    const env = {
      scrollY: () => y,
      scrollTo: (next: number) => {
        y = next;
        // 虚拟列表：每次滚动把前一批卸载，只留后 4 条，最后滑到评论区
        if (next > 0 && timeline.dataset.replaced !== '1') {
          timeline.dataset.replaced = '1';
          timeline.innerHTML = all.slice(4).join('');
        } else if (next > 0) {
          timeline.innerHTML = tweetMarkup({ id: '90', handle: 'bob', text: '评论区回复' });
        }
      },
      viewportHeight: () => 800,
      sleep: async () => undefined,
    };

    const captured = new Map<string, XTweetSlice>();
    const collected = await collectXThreadLive(doc, X_URL, env, {
      expandThread: true,
      captureSlice: (element) => {
        const slice = captureXTweetSlice(element, X_URL);
        if (!slice) return null;
        const existing = captured.get(slice.key);
        if (!existing || slice.chars > existing.chars) captured.set(slice.key, slice);
        return { key: slice.key, chars: slice.chars };
      },
    });
    const slices = orderXSnapshots(
      collected.tweets.map((tweet) => xTweetKey(tweet)),
      [...captured.values()],
    );
    expect(collected.tweets.map((tweet) => tweet.id)).toEqual(['1', '2', '3', '4', '5', '6', '7', '8']);
    expect(slices).toHaveLength(8);

    const snapshot = buildXSnapshotDocument(doc, X_URL, {
      kind: 'thread',
      slices,
      title: '长串标题',
      author: 'Alice (@alice)',
      sourceUrl: X_URL,
    });
    expect(snapshot).not.toBeNull();
    const html = snapshot!.html;
    // 前 4 条已经被虚拟列表卸载，但快照必须一条不少
    for (const index of [1, 2, 3, 4, 5, 6, 7, 8]) {
      expect(html.split(`第 ${index} 条正文`).length - 1).toBe(1);
    }
    expect(html).not.toContain('评论区回复');
    expect(html).toContain('data-fullfold-snapshot-shell="1"');
    expect(html).toContain('https://pbs.twimg.com/media/First?format=jpg&amp;name=orig');
    expect(snapshot!.images).toContain('https://pbs.twimg.com/media/First?format=jpg&name=orig');
    expectImagesListed(html, snapshot!.images);
    // 原顺序：第 1 条必须排在第 8 条之前
    expect(html.indexOf('第 1 条正文')).toBeLessThan(html.indexOf('第 8 条正文'));
  });

  it('article.ts 活页面链路：滚动采集期间自动切片，最终文章带完整长串快照', async () => {
    const all = Array.from({ length: 8 }, (_, index) =>
      tweetMarkup({ id: String(index + 1), text: `第 ${index + 1} 条正文` }),
    );
    const doc = loadPage(`<!doctype html><html><head><title>长串</title></head><body><main id="tl">${all
      .slice(0, 4)
      .join('')}</main></body></html>`);
    const timeline = doc.querySelector('#tl') as HTMLElement;
    let y = 0;
    let stepped = false;
    const win = {
      location: { href: X_URL },
      getSelection: () => window.getSelection(),
      innerHeight: 800,
      get scrollY() {
        return y;
      },
      scrollTo: (target: { top?: number } | number) => {
        const top = typeof target === 'number' ? target : target.top ?? 0;
        if (top <= 0) {
          y = 0;
          return;
        }
        y = top;
        if (!stepped) {
          stepped = true;
          timeline.innerHTML = `${all.slice(4).join('')}${tweetMarkup({
            id: '90',
            handle: 'bob',
            text: '评论区回复',
          })}`;
        }
      },
    } as unknown as Window;

    const page = await extractArticleFromLiveDocumentAsync(doc, win, {});
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    // 前 4 条已被虚拟列表卸载，但最终快照一条不少，评论区不进快照
    for (const index of [1, 2, 3, 4, 5, 6, 7, 8]) {
      expect(html).toContain(`第 ${index} 条正文`);
    }
    expect(html).not.toContain('评论区回复');
    expect(html).toContain('data-fullfold-snapshot-shell="1"');
    expect(html).toContain('data-fullfold-tweet-index="8"');
  }, 15000);

  it('展开「显示更多」后正文变长，切片写回完整版本而不是折叠版', async () => {
    const doc = loadPage(`<!doctype html><html><head><title>长串</title></head><body><main id="tl">${tweetMarkup(
      { id: '1', text: '第一条开头…', fold: true },
    )}</main></body></html>`);
    const timeline = doc.querySelector('#tl') as HTMLElement;
    timeline
      .querySelector('[data-testid="tweet-text-show-more-link"]')!
      .addEventListener('click', () => {
        timeline.querySelector('[data-testid="tweetText"]')!.textContent =
          '第一条开头…展开后是完整正文，长到足够被判定为真的展开成功。';
      });
    const env = {
      scrollY: () => 0,
      scrollTo: () => undefined,
      viewportHeight: () => 800,
      sleep: async () => undefined,
    };
    const captured = new Map<string, XTweetSlice>();
    await collectXThreadLive(doc, X_URL, env, {
      expandThread: true,
      captureSlice: (element) => {
        const slice = captureXTweetSlice(element, X_URL);
        if (!slice) return null;
        const existing = captured.get(slice.key);
        if (!existing || slice.chars > existing.chars) captured.set(slice.key, slice);
        return { key: slice.key, chars: slice.chars };
      },
    });
    const html = [...captured.values()][0]?.html ?? '';
    expect(html).toContain('展开后是完整正文');
  });
});

describe('X 长文章离线快照', () => {
  it('保留读视图主栏与标题/插图，剔除脚本与导航', async () => {
    const doc = xPage(`
      <header role="banner">导航</header>
      <div data-testid="twitterArticleReadView" data-testid2="x">
        <h1 data-testid="twitter-article-title">离线快照的 6 条原则</h1>
        <div data-testid="longformRichTextComponent">
          <div data-block="true"><span>第一段正文</span></div>
          <div data-block="true"><img src="https://pbs.twimg.com/media/Inline1?format=png&name=small" alt="插图"></div>
          <script>window.evil = 1</script>
        </div>
      </div>`);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow('https://x.com/alice/article/99'), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).toContain('data-fullfold-snapshot-shell="1"');
    expect(html).toContain('twitterArticleReadView');
    expect(html).toContain('离线快照的 6 条原则');
    expect(html).toContain('第一段正文');
    expect(html).not.toContain('<script');
    expect(html).not.toContain('window.evil');
    expect(html).not.toContain('导航');
    // 读视图自带标题：外壳不再重复一次
    const parsed = new DOMParser().parseFromString(html, 'text/html');
    expect((parsed.body.textContent ?? '').split('离线快照的 6 条原则').length - 1).toBe(1);
    expect(page.article.inlineImages).toContain('https://pbs.twimg.com/media/Inline1?format=png&name=orig');
    expectImagesListed(html, page.article.inlineImages);
  });

  it('代码块快照剔除 Copy 按钮 UI，保留真实代码字面内容与缩进', async () => {
    const doc = xPage(`
      <div data-testid="twitterArticleReadView">
        <h1 data-testid="twitter-article-title">代码块清理回归</h1>
        <div data-testid="longformRichTextComponent">
          <pre><code class="language-bash">fullfold search "sample query" --limit 5
  echo "  keep indent"<span role="button">Copy</span></code></pre>
          <pre><code class="language-text">Copy of literal line</code></pre>
        </div>
      </div>`);
    const page = await extractArticleFromLiveDocumentAsync(
      doc,
      fakeXWindow('https://x.com/alice/article/100'),
      { expandThread: false },
    );
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).not.toMatch(/<span[^>]*role=["']button["'][^>]*>\s*Copy\s*<\/span>/i);
    expect(html).toContain('fullfold search "sample query" --limit 5');
    expect(html).toContain('  echo "  keep indent"');
    expect(html).toContain('Copy of literal line');
    expect(page.article.markdown).toContain('```bash\nfullfold search "sample query" --limit 5\n  echo "  keep indent"\n```');
    expect(page.article.markdown).toContain('Copy of literal line');
  });

  it('代码块快照保留 syntax highlight 中无控件语义的 Copy 字面 span，仅清明确控件与语言栏 UI', async () => {
    const doc = xPage(`
      <div data-testid="twitterArticleReadView">
        <h1 data-testid="twitter-article-title">代码块语义保护</h1>
        <div data-testid="longformRichTextComponent">
          <pre><span class="language-bar">Copy</span><code class="language-js"><span class="token keyword">const</span> <span class="token function">Copy</span> = <span class="token string">"Copy"</span><button data-testid="copy">Copy</button></code></pre>
        </div>
      </div>`);
    const page = await extractArticleFromLiveDocumentAsync(
      doc,
      fakeXWindow('https://x.com/alice/article/101'),
      { expandThread: false },
    );
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect(html).not.toMatch(/<span[^>]*class=["'][^"']*language-bar[^"']*["'][^>]*>\s*Copy\s*<\/span>/i);
    expect(html).not.toMatch(/<button[^>]*>\s*Copy\s*<\/button>/i);
    expect(html).toMatch(/<span[^>]*class=["'][^"']*token[^"']*["'][^>]*>\s*Copy\s*<\/span>/i);
    expect(html).toContain('const');
    expect(html).toContain('"Copy"');
  });

  it('读视图切片单独可用：没有读视图时返回 null', () => {
    const empty = xPage('<main>没有长文章</main>');
    expect(captureXArticleSlice(empty, 'https://x.com/alice/article/1')).toBeNull();
  });
});

interface XhsState {
  title: string;
  desc: string;
  images: string[];
  isVideo?: boolean;
}

function xhsPage(state: XhsState): Document {
  return loadPage(`<!doctype html>
<html lang="zh"><head><meta charset="utf-8"><title>小红书笔记</title>
<style>.note-container{max-width:960px;margin:0 auto} #detail-title{font-size:22px}</style>
</head><body>
<div id="app"><div class="side-bar">侧边导航</div>
  <div id="noteContainer"><div class="note-container">
    <div class="media-container" style="padding-bottom: 75%"><div class="swiper"><div class="swiper-wrapper">
      <div class="swiper-slide" data-swiper-slide-index="0"><img src="${state.images[0]}"></div>
      <div class="swiper-slide swiper-slide-duplicate"><img src="${state.images[0]}"></div>
      ${state.images[1] ? `<div class="swiper-slide" data-swiper-slide-index="1"><img src="${state.images[1]}"></div>` : ''}
      ${state.isVideo ? '<div class="player-container"><video src="blob:https://www.xiaohongshu.com/x"></video></div>' : ''}
    </div></div></div>
    <div class="author-wrapper"><img class="avatar" src="https://sns-avatar-qc.xhscdn.com/avatar.jpg"><span class="username">阿岚</span></div>
    <h1 id="detail-title">${state.title}</h1>
    <div id="detail-desc"><span class="note-text">${state.desc}</span></div>
    <a id="hash-tag" class="tag" href="#">#露营</a>
    <div class="bottom-container"><span class="date">2024-09-06</span><span class="count">1.2 万赞</span></div>
    <div class="interact-container"><span>点赞按钮</span></div>
    <div id="note-comments"><div class="comment-item"><span>评论区内容</span></div></div>
  </div></div>
  <div class="feeds-container">推荐流</div>
  <div class="login-modal">登录弹窗</div>
</div></body></html>`);
}

function xhsState(input: XhsState): Record<string, unknown> {
  return {
    noteId: XHS_NOTE_ID,
    entry: {
      title: input.title,
      desc: input.desc,
      user: { nickname: '阿岚' },
      time: 1725600000000,
      type: input.isVideo ? 'video' : 'normal',
      tagList: [{ name: '露营' }],
      imageList: input.images.map((url) => ({ urlDefault: url })),
    },
  };
}

describe('小红书离线快照', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('轮播按主世界全图竖排展开：去重、不落 duplicate、评论与登录框不进快照', async () => {
    const images = [
      'https://sns-webpic-qc.xhscdn.com/one.jpg',
      'https://sns-webpic-qc.xhscdn.com/two.jpg',
      'https://sns-webpic-qc.xhscdn.com/three.jpg',
    ];
    const doc = xhsPage({ title: '周末去山里', desc: '第一段正文', images });
    const result = await xiaohongshuSiteAdapter.extractArticle(doc, window, XHS_URL, {
      mainWorld: xhsState({ title: '周末去山里', desc: '第一段正文', images }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('fullfold-xhs-gallery');
    for (const image of images) expect(httpImageSources(html)).toContain(image);
    // 3 张图各出现一次：DOM 里只有 2 张 + 1 张 duplicate，快照必须补齐第 3 张且去重
    expect(httpImageSources(html).filter((src) => src.includes('one.jpg'))).toHaveLength(1);
    expect(html).not.toContain('swiper-slide-duplicate');
    expect(html).not.toContain('评论区内容');
    expect(html).not.toContain('登录弹窗');
    expect(html).not.toContain('侧边导航');
    expect(html).not.toContain('推荐流');
    expect(html).toContain('周末去山里');
    expect(html).toContain('第一段正文');
    expect(html).toContain('#露营');
    expect(html).toContain('阿岚');
    expect(html).toContain('2024-09-06');
    expect(html).not.toContain('1.2 万赞');
    expectImagesListed(html, result.article.inlineImages);
    const parsed = new DOMParser().parseFromString(html, 'text/html');
    expect(parsed.querySelectorAll('.fullfold-xhs-gallery img')).toHaveLength(3);
  });

  it('视频笔记：播放器换高清封面卡，原位输出 <video> 标签，正文照常保留', async () => {
    const doc = xhsPage({
      title: '视频笔记标题',
      desc: '视频笔记正文',
      images: ['https://sns-webpic-qc.xhscdn.com/cover.jpg'],
      isVideo: true,
    });
    const result = await xiaohongshuSiteAdapter.extractArticle(doc, window, XHS_URL, {
      mainWorld: xhsState({
        title: '视频笔记标题',
        desc: '视频笔记正文',
        images: ['https://sns-webpic-qc.xhscdn.com/cover.jpg'],
        isVideo: true,
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).not.toContain('<video');
    expect(html).not.toContain('player-container');
    expect(html).toContain('data-fullfold-video="1"');
    expect(html).toContain('fullfold-video-poster');
    // 视频位置 1:1 还原成高清封面卡：不留播放器、不留壳层撑高空白。
    expect(html).not.toContain('padding-bottom: 75%');
    expect(html).toContain('sns-webpic-qc.xhscdn.com/cover.jpg');
    expect(html).toContain('视频笔记标题');
    expect(html).toContain('视频笔记正文');
    // 正文原位标签：封面走 poster，不再冒充普通轮播图。
    expect(result.article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://sns-webpic-qc.xhscdn.com/cover.jpg"></video>',
    );
    expect(result.article.markdown).not.toContain('![](https://sns-webpic-qc.xhscdn.com/cover.jpg)');
    expect(result.article.cover).toContain('cover.jpg');
    expect(result.article.inlineImages).toContain('https://sns-webpic-qc.xhscdn.com/cover.jpg');
    expect(result.article.videos?.[0]?.poster).toContain('cover.jpg');
    expectImagesListed(html, result.article.inlineImages);
  });

  it('纯视频笔记（无标题 / 无正文 / 无配图）仍产出封面卡快照，不返回 null', () => {
    const doc = loadPage(`<!doctype html><html><head><title>小红书</title></head><body>
      <div id="noteContainer"><div class="note-container">
        <div class="media-container"><div class="player-container">
          <video poster="https://sns-webpic-qc.xhscdn.com/vcover.jpg"></video>
        </div></div>
      </div></div></body></html>`);
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '',
      desc: '',
      author: null,
      publishedAt: null,
      tags: [],
      images: [],
      isVideo: true,
      video: {
        mediaUrl: 'https://sns-video-hw.xhscdn.com/stream/1.mp4',
        poster: 'https://sns-webpic-qc.xhscdn.com/vcover.jpg',
        durationMs: null,
        width: null,
        height: null,
      },
    });
    // 旧代码把纯视频笔记当空内容直接返回 null，整篇没有快照。
    expect(snapshot).not.toBeNull();
    expect(snapshot!.html).toContain('data-fullfold-video="1"');
    expect(snapshot!.html).toContain('https://sns-webpic-qc.xhscdn.com/vcover.jpg');
  });

  it('标题被站点搬到容器外时逐块补齐，不重复也不丢正文', () => {
    const doc = loadPage(`<!doctype html><html><head><title>缺标题</title></head><body>
      <div id="noteContainer"><div class="note-container">
        <div class="media-container"><img src="https://sns-webpic-qc.xhscdn.com/one.jpg"></div>
        <div class="author-wrapper"><span class="username">阿岚</span></div>
        <div id="detail-desc"><span class="note-text">正文仍在</span></div>
      </div></div></body></html>`);
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '容器外的标题',
      desc: '正文仍在',
      author: '阿岚',
      publishedAt: '2024-09-06',
      tags: ['露营'],
      images: ['https://sns-webpic-qc.xhscdn.com/one.jpg'],
      isVideo: false,
      video: null,
    });
    expect(snapshot).not.toBeNull();
    const parsed = new DOMParser().parseFromString(snapshot!.html, 'text/html');
    expect((parsed.body.textContent ?? '').split('容器外的标题').length - 1).toBe(1);
    expect((parsed.body.textContent ?? '').split('阿岚').length - 1).toBe(1);
    expect(parsed.body.textContent).toContain('正文仍在');
    expect(parsed.body.textContent).toContain('#露营');
  });

  it('没有笔记主体容器时用结构化文本兜底，仍产出可读快照', () => {
    const doc = loadPage('<!doctype html><html><head><title>空壳</title></head><body><div id="app"></div></body></html>');
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '兜底标题',
      desc: '兜底正文',
      author: '阿岚',
      publishedAt: '2024-09-06',
      tags: ['露营'],
      images: ['https://sns-webpic-qc.xhscdn.com/a.jpg'],
      isVideo: false,
      video: null,
    });
    expect(snapshot).not.toBeNull();
    expect(snapshot!.html).toContain('兜底标题');
    expect(snapshot!.html).toContain('兜底正文');
    expect(snapshot!.html).toContain('https://sns-webpic-qc.xhscdn.com/a.jpg');
  });
});

describe('哔哩哔哩离线快照', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('专栏：保留正文与配图，顶栏 / 侧栏推荐 / 评论区 / 登录框全部剔除', () => {
    const doc = loadPage(`<!doctype html><html><head><meta charset="utf-8"><title>专栏</title>
      <style>#read-article-holder{max-width:900px;margin:0 auto}</style></head><body>
      <header id="bili-header-container" style="height:64px"><div class="bili-header">顶栏导航</div></header>
      <div class="right-container"><div class="recommend-list">侧栏推荐</div></div>
      <div class="article-container">
        <h1>专栏标题</h1>
        <div class="up-name">专栏作者</div>
        <div id="read-article-holder">
          <p>第一段正文</p><p>第二段正文</p>
          <img src="//i0.hdslb.com/bfs/article/a.jpg@800w_600h.webp" alt="正文图">
        </div>
      </div>
      <div class="comment-wrapper"><img src="//i0.hdslb.com/comment.jpg" alt="评论图"><p>评论内容</p></div>
      <div class="bili-login-card">登录后查看</div>
      </body></html>`);
    const result = renderBiliArticle(doc, 'https://www.bilibili.com/read/cv123', 'column', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('data-fullfold-snapshot="1"');
    expect(html).toContain('id="read-article-holder"');
    expect(html).toContain('第一段正文');
    expect(html).toContain('第二段正文');
    expect(html).toContain('https://i0.hdslb.com/bfs/article/a.jpg');
    expect(html).not.toContain('顶栏导航');
    expect(html).not.toContain('bili-header-container');
    expect(html).not.toContain('侧栏推荐');
    expect(html).not.toContain('评论内容');
    expect(html).not.toContain('i0.hdslb.com/comment.jpg');
    expect(html).not.toContain('登录后查看');
    expect(html).not.toContain('comment-wrapper');
    expect(result.article.inlineImages).toContain('https://i0.hdslb.com/bfs/article/a.jpg');
    expect(result.article.inlineImages).not.toContain('https://i0.hdslb.com/comment.jpg');
    expectImagesListed(html, result.article.inlineImages);
  });

  it('专栏：浮动目录 .opus-toc 直接剔除，正文 opus-module-content 完整保留', () => {
    const doc = loadPage(`<!doctype html><html><head><meta charset="utf-8"><title>阿戈尔摆法</title></head><body>
      <div class="bili-opus-view-wrap">
        <div class="opus-toc opus-toc--expanded" style="position:fixed;left:360px;top:72px;width:240px">
          <div class="opus-toc__panel">
            <span class="opus-toc__label">目录</span>
            <a class="opus-toc__entry" href="#h1">阿戈尔一图流</a>
            <a class="opus-toc__entry" href="#h2">食用建议</a>
          </div>
        </div>
        <div class="opus-module-content">
          <h1 class="opus-module-title">阿戈尔（带灵巧）摆法一图流</h1>
          <p>昆图斯阿戈尔一图流与食用建议</p>
          <p>正文第二段，保留原排版。</p>
          <img src="//i0.hdslb.com/bfs/new_dyn/body.jpg@1200w_800h.webp" alt="正文配图">
        </div>
      </div>
      </body></html>`);
    const result = renderBiliArticle(doc, 'https://www.bilibili.com/opus/123456789', 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('opus-module-content');
    expect(html).toContain('昆图斯阿戈尔一图流与食用建议');
    expect(html).toContain('正文第二段，保留原排版。');
    expect(html).toContain('https://i0.hdslb.com/bfs/new_dyn/body.jpg');
    expect(html).not.toContain('opus-toc');
    expectImagesListed(html, result.article.inlineImages);
  });

  it('动态：信息流只留当前这一条，其余动态与评论不进快照', () => {
    const doc = loadPage(`<!doctype html><html><head><meta charset="utf-8"><title>动态</title></head><body>
      <div class="bili-dyn-list">
        <div class="bili-dyn-list__item"><div class="bili-dyn-item__main">
          <div class="opus-module-title">主动态标题</div>
          <div class="bili-rich-text"><p>主动态正文</p></div>
          <div class="bili-album__preview"><img src="//i0.hdslb.com/bfs/new_dyn/a.jpg@1200w_800h.webp" alt="配图"></div>
        </div></div>
        <div class="bili-dyn-list__item"><div class="bili-rich-text"><p>信息流里别人的动态</p></div></div>
      </div>
      <bili-comments><span>评论区内容</span></bili-comments>
      </body></html>`);
    const result = renderBiliArticle(doc, 'https://t.bilibili.com/123456', 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('主动态正文');
    expect(html).toContain('https://i0.hdslb.com/bfs/new_dyn/a.jpg');
    expect(html).not.toContain('信息流里别人的动态');
    expect(html).not.toContain('评论区内容');
    expectImagesListed(html, result.article.inlineImages);
  });
});

describe('快照图片与 500 张上限的联动', () => {
  it('正文/主帖图优先，快照补充图排在后面且不重复', () => {
    const article: ExtractedArticle = {
      title: '文章',
      author: null,
      published_at: null,
      excerpt: null,
      site: 'example.com',
      cover: 'https://cdn.example.com/cover.jpg',
      markdown: '正文',
      html: '',
      text: '正文',
      inlineImages: ['https://cdn.example.com/a.jpg', 'https://cdn.example.com/b.jpg'],
      wordCount: 2,
    };
    attachSiteSnapshot(article, {
      html: '<!doctype html><html><body><img src="https://cdn.example.com/b.jpg"><img src="https://cdn.example.com/c.jpg"></body></html>',
      images: ['https://cdn.example.com/b.jpg', 'https://cdn.example.com/c.jpg'],
      backgroundImages: [],
      blockedStylesheets: [],
    });
    expect(article.snapshotHtml).toContain('cdn.example.com/c.jpg');
    expect(article.inlineImages).toEqual([
      'https://cdn.example.com/a.jpg',
      'https://cdn.example.com/b.jpg',
      'https://cdn.example.com/c.jpg',
    ]);

    const payload = buildExtractedArticlePayload(
      {
        ...article,
        inlineImages: Array.from({ length: MAX_ARTICLE_IMAGES + 20 }, (_, i) => `https://cdn.example.com/${i}.jpg`),
      },
      { url: 'https://example.com/post', title: '文章' },
      {},
    );
    expect(payload.images).toHaveLength(MAX_ARTICLE_IMAGES);
    expect(payload.article.html).toContain('<!doctype html>');
    expect(sourceFromPage('https://example.com/post', '文章').site).toBe('example.com');
  });
});

describe('普通网页 / 公众号快照回归', () => {
  it('不传平台选项时仍是整页克隆：导航、正文结构原样保留，不注入社交兜底样式', () => {
    const doc = loadPage(`<!doctype html><html lang="zh"><head><meta charset="utf-8">
      <title>普通网页</title><style>.post{max-width:720px}</style></head><body>
      <nav>站点导航</nav>
      <article class="post"><h1>普通文章标题</h1><p>普通文章正文</p>
        <img src="https://cdn.example.com/photo.jpg" alt="配图"></article>
      </body></html>`);
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).toContain('<nav>站点导航</nav>');
    expect(snapshot.html).toContain('<h1>普通文章标题</h1>');
    expect(snapshot.html).not.toContain('data-fullfold-snapshot-shell');
    expect(snapshot.html).not.toContain('data-fullfold-fallback');
    expect(snapshot.images).toContain('https://cdn.example.com/photo.jpg');
  });

  it('空的样式表链接不删：加载未完成时也要把 <link> 留给在线回退', () => {
    const doc = loadPage(`<!doctype html><html><head><title>空样式表</title>
      <link rel="stylesheet" href="https://cdn.example.com/pending.css"></head>
      <body><p>正文</p></body></html>`);
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).toContain('https://cdn.example.com/pending.css');
  });
});
