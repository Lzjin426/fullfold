// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { extractArticleFromLiveDocumentAsync } from '../src/lib/article';
import {
  buildXThreadArticle,
  collectXThreadLive,
  detectXPageKind,
  expandXShowMore,
  extractXArticleFromDocument,
  extractXFromDocument,
  hasXContent,
  isXArticleDocument,
  isXArticleUrl,
  isXDetailUrl,
  isXUrl,
  mergeXThread,
  orderXThread,
  parseXArticle,
  parseXDisplayTime,
  parseXTweet,
  renderXThread,
  shouldStopXScroll,
  stripNakedXMediaUrls,
  xEmptyStateMessage,
  xArticlePreview,
  xTweetKey,
  xTweetRoot,
  xTweetArticles,
  type XTweet,
} from '../src/lib/x';
import {
  buildXSnapshotDocument,
  captureXArticleSlice,
  captureXTweetSlice,
} from '../src/lib/sites/xSnapshot';

function parse(html: string): Document {
  return new DOMParser().parseFromString(`<!doctype html><html><body>${html}</body></html>`, 'text/html');
}

function tweetHtml(options: {
  id: string;
  handle: string;
  display?: string;
  text: string;
  datetime?: string;
  extra?: string;
}): string {
  const display = options.display ?? options.handle.replace('@', '');
  return `<article data-testid="tweet">
    <div data-testid="User-Name"><span>${display}</span><span>${options.handle}</span></div>
    <a href="/${options.handle.replace('@', '')}/status/${options.id}"><time datetime="${options.datetime ?? '2026-12-06T09:12:33.000Z'}">12月6日</time></a>
    <div data-testid="tweetText">${options.text}</div>
    ${options.extra ?? ''}
  </article>`;
}

describe('X 页面识别', () => {
  it('识别 x.com / twitter.com 与其移动端子域', () => {
    expect(isXUrl('https://x.com/a/status/1')).toBe(true);
    expect(isXUrl('https://mobile.twitter.com/a/status/1')).toBe(true);
    expect(isXUrl('https://example.com/a')).toBe(false);
  });

  it('区分长文章、长串与单帖', () => {
    const articleDoc = parse('<div data-testid="twitterArticleReadView"><h1>标题</h1></div>');
    expect(isXArticleDocument(articleDoc)).toBe(true);
    expect(detectXPageKind(articleDoc, 'https://x.com/a/article/1')).toBe('article');

    const threadDoc = parse(
      tweetHtml({ id: '1', handle: '@a', text: '一' }) + tweetHtml({ id: '2', handle: '@a', text: '二' }),
    );
    expect(detectXPageKind(threadDoc, 'https://x.com/a/status/1')).toBe('thread');
  });
});

describe('单条图文推文', () => {
  const doc = parse(`
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>Leyang</span><span>@leyang</span></div>
      <a href="/leyang/status/12345"><time datetime="2026-11-22T10:00:00Z">Nov 22</time></a>
      <div data-testid="tweetText">我照着 <strong>Vibe Design</strong> 做了 74 项改进：<a href="https://vibedesign.tips">https://vibedesign.tips</a></div>
      <img src="https://pbs.twimg.com/profile_images/1/avatar.jpg" alt="avatar">
      <img src="https://abs.twimg.com/emoji/v2/svg/1f600.svg" alt="😀">
      <img src="https://pbs.twimg.com/media/Abc123?format=jpg&amp;name=small" alt="对比图">
      <img src="https://pbs.twimg.com/media/Def456?format=png" alt="细节图">
    </article>`);

  const article = extractXFromDocument('https://x.com/leyang/status/12345', 'Leyang on X', doc)!;

  it('只保留正文原图并升级成 orig，头像与表情不混进图集', () => {
    expect(article.inlineImages).toEqual([
      'https://pbs.twimg.com/media/Abc123?format=jpg&name=orig',
      'https://pbs.twimg.com/media/Def456?format=png&name=orig',
    ]);
    expect(article.markdown).not.toContain('profile_images');
    expect(article.markdown).not.toContain('emoji');
  });

  it('保留加粗与可读链接，单帖不加序号', () => {
    expect(article.markdown).toContain('**Vibe Design**');
    expect(article.markdown).toContain('[https://vibedesign.tips](https://vibedesign.tips/)');
    expect(article.markdown).not.toContain('1 / 1');
    expect(article.markdown).not.toContain('---');
    expect(article.author).toBe('Leyang (@leyang)');
    expect(article.published_at).toBe('2026-11-22T10:00:00Z');
    expect(article.xMeta).toMatchObject({ kind: 'post', count: 1, truncated: false });
  });
});

describe('X 动态节点兼容', () => {
  it('原帖使用 role=article 而没有 data-testid 时仍能识别和提取', () => {
    const doc = parse(`
      <main data-testid="primaryColumn">
        <article role="article">
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/987"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText">这是动态正文</div>
        </article>
      </main>`);
    expect(xTweetArticles(doc)).toHaveLength(1);
    expect(hasXContent(doc)).toBe(true);
    expect(detectXPageKind(doc, 'https://x.com/stopslopai/status/2134237364851740680')).toBe('post');
    const article = extractXFromDocument('https://x.com/alice/status/987', 'Alice / X', doc);
    expect(article?.markdown).toContain('这是动态正文');
  });

  it('真实原帖的 div[role=article] 外壳含正文和多张配图时仍能提取', () => {
    const doc = parse(`
      <main data-testid="primaryColumn">
        <div role="article">
          <div data-testid="User-Name"><span>stopslopai</span><span>@stopslopai</span></div>
          <a href="/stopslopai/status/2134237364851740680"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText">This is the level of detail we bring to AI products</div>
          <img src="https://pbs.twimg.com/media/one?format=jpg&amp;name=small" alt="第一张图">
          <img src="https://pbs.twimg.com/media/two?format=jpg&amp;name=small" alt="第二张图">
          <img src="https://pbs.twimg.com/media/three?format=jpg&amp;name=small" alt="第三张图">
        </div>
      </main>`);
    expect(xTweetArticles(doc)).toHaveLength(1);
    const extracted = extractXFromDocument(
      'https://x.com/stopslopai/status/2134237364851740680',
      'stopslopai on X',
      doc,
    );
    expect(extracted?.markdown).toContain('This is the level of detail we bring to AI products');
    expect(extracted?.inlineImages).toHaveLength(3);
  });
});

describe('同作者连续长串', () => {
  const doc = parse(
    [
      tweetHtml({ id: '1', handle: '@alice', text: '第一条：起因' }),
      tweetHtml({ id: '2', handle: '@alice', text: '第二条：主帖' }),
      tweetHtml({ id: '3', handle: '@alice', text: '第三条：展开' }),
      tweetHtml({ id: '4', handle: '@alice', text: '第四条：收尾' }),
      tweetHtml({ id: '9', handle: '@bob', text: '别人的回复不该混进来' }),
    ].join(''),
  );

  it('向上回溯 + 向下收集，遇到他人回复即止', () => {
    const { entries } = orderXThread(Array.from(doc.querySelectorAll('article[data-testid="tweet"]')), '2');
    expect(entries).toHaveLength(4);
  });

  it('多条之间用 --- 分隔并带克制序号', () => {
    const article = extractXFromDocument('https://x.com/alice/status/2', 'alice on X', doc)!;
    expect(article.markdown).toContain('**1 / 4**');
    expect(article.markdown).toContain('**4 / 4**');
    expect(article.markdown.split('\n---\n')).toHaveLength(4);
    expect(article.markdown).not.toContain('别人的回复');
    expect(article.xMeta).toMatchObject({ kind: 'thread', count: 4 });
  });
});

describe('虚拟滚动累积与上限', () => {
  const tweet = (id: number): XTweet => ({
    id: String(id),
    displayName: 'Alice',
    handle: '@alice',
    publishedAt: null,
    text: `第 ${id} 条`,
    images: [],
    videos: [],
    quote: null,
    card: null,
  });

  it('按 statusId 去重，重复出现不会重复累计', () => {
    const first = mergeXThread([], [tweet(1), tweet(2)]);
    expect(first.added).toBe(2);
    const second = mergeXThread(first.list, [tweet(2), tweet(3)]);
    expect(second.added).toBe(1);
    expect(second.list.map((item) => item.id)).toEqual(['1', '2', '3']);
  });

  it('指纹兜底：拿不到 statusId 时按作者 + 正文去重', () => {
    const a: XTweet = { ...tweet(0), id: null, text: '同一段话' };
    const b: XTweet = { ...tweet(0), id: null, text: '同一段话' };
    expect(xTweetKey(a)).toBe(xTweetKey(b));
    expect(mergeXThread([a], [b]).added).toBe(0);
  });

  it('到上限或连续两轮无新增就停止轻滚', () => {
    expect(shouldStopXScroll({ count: 30, max: 30, idleRounds: 0 })).toBe(true);
    expect(shouldStopXScroll({ count: 3, max: 30, idleRounds: 2 })).toBe(true);
    expect(shouldStopXScroll({ count: 3, max: 30, idleRounds: 1 })).toBe(false);
  });

  it('活页面边滚边累积，去重后截断到 30 条并给出温和提示', async () => {
    const doc = parse(tweetHtml({ id: '1', handle: '@alice', text: '第 1 条' }));
    let appended = 1;
    const env = {
      y: 0,
      scrollY() {
        return this.y;
      },
      scrollTo(next: number) {
        this.y = next;
      },
      viewportHeight: () => 800,
      sleep: async () => {
        // 每轮模拟 X 懒加载出一批新推文，并重复带上已经出现过的旧推文
        if (appended >= 40) return;
        const fresh: string[] = [];
        for (let i = 0; i < 3 && appended < 40; i += 1) {
          appended += 1;
          fresh.push(tweetHtml({ id: String(appended), handle: '@alice', text: `第 ${appended} 条` }));
        }
        doc.body.insertAdjacentHTML(
          'beforeend',
          fresh.join('') + tweetHtml({ id: '1', handle: '@alice', text: '第 1 条' }),
        );
      },
    };

    const result = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, {
      expandThread: true,
      maxThread: 30,
    });
    expect(result.tweets).toHaveLength(30);
    expect(result.meta.truncated).toBe(true);
    expect(result.meta.notice).toContain('30 条上限');
    // 采集完必须把用户送回原来的滚动位置
    expect(env.y).toBe(0);
    expect(result.tweets[0].text).toBe('第 1 条');
  });

  it('不足上限时不报截断，长串序号总数与实际条数一致', async () => {
    const doc = parse(
      tweetHtml({ id: '1', handle: '@alice', text: '一' }) + tweetHtml({ id: '2', handle: '@alice', text: '二' }),
    );
    const env = { y: 120, scrollY() { return this.y; }, scrollTo(next: number) { this.y = next; }, viewportHeight: () => 800, sleep: async () => undefined };
    const result = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, { expandThread: false });
    expect(result.meta.truncated).toBe(false);
    expect(renderXThread(result.tweets)).toContain('**1 / 2**');
    expect(env.y).toBe(120);
  });
});

describe('引用推文与主帖彻底分离', () => {
  const doc = parse(`
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
      <a href="/alex_notes/status/7"><time datetime="2026-12-08T02:00:00Z">12月8日</time></a>
      <div data-testid="tweetText">非常同意这个判断，离线快照太省心了。</div>
      <div role="link" tabindex="0" data-testid="quoteTweet">
        <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
        <div data-testid="tweetText">很多书签工具过半年打开全是 404 和裂图。</div>
        <img src="https://pbs.twimg.com/media/QuotePic?format=jpg&amp;name=small" alt="引用配图">
      </div>
      <img src="https://pbs.twimg.com/media/MainPic?format=jpg&amp;name=small" alt="主帖配图">
    </article>`);

  it('引用文字收进独立引用块，配图各归各家', () => {
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/7')!;
    expect(tweet.text).toBe('非常同意这个判断，离线快照太省心了。');
    expect(tweet.quote?.author).toBe('Design Weekly (@design_weekly)');
    expect(tweet.quote?.text).toContain('404');
    expect(tweet.quote?.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/QuotePic?format=jpg&name=orig',
    ]);
    expect(tweet.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/MainPic?format=jpg&name=orig',
    ]);

    const article = extractXFromDocument('https://x.com/alex_notes/status/7', 'Alex on X', doc)!;
    expect(article.markdown).toContain('> **引用 Design Weekly (@design_weekly)**');
    expect(article.markdown).toContain('> 很多书签工具过半年打开全是 404 和裂图。');
    expect(article.markdown.indexOf('非常同意这个判断')).toBeLessThan(article.markdown.indexOf('引用 Design Weekly'));
  });
});

describe('外链卡片', () => {
  const doc = parse(`
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
      <a href="/alex_notes/status/8"><time datetime="2026-12-08T03:00:00Z">12月8日</time></a>
      <div data-testid="tweetText">整理了一下这个工具。</div>
      <a href="https://github.com/fullfold/app" data-testid="card.wrapper">
        <div data-testid="card.layoutLarge.media">
          <img src="https://pbs.twimg.com/card_img/123/cover?format=jpg&amp;name=small" alt="">
        </div>
        <div>github.com</div>
        <div>Fullfold — 本地优先的网页剪藏与视觉图库</div>
        <div>外链卡片现在会完整保留标题、站点与简介。</div>
      </a>
    </article>`);

  it('域名、标题、简介、链接与封面都留在干净的引用块里', () => {
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/8')!;
    expect(tweet.card).toMatchObject({
      url: 'https://github.com/fullfold/app',
      domain: 'github.com',
      title: 'Fullfold — 本地优先的网页剪藏与视觉图库',
      description: '外链卡片现在会完整保留标题、站点与简介。',
    });
    const article = extractXFromDocument('https://x.com/alex_notes/status/8', 'Alex on X', doc)!;
    expect(article.markdown).toContain('> **github.com**');
    expect(article.markdown).toContain('> **[Fullfold — 本地优先的网页剪藏与视觉图库](https://github.com/fullfold/app)**');
    expect(article.markdown).toContain('> 外链卡片现在会完整保留标题、站点与简介。');
    // 卡片封面算卡片自己的，不重复挤进正文图集
    expect(article.inlineImages).toEqual([
      'https://pbs.twimg.com/card_img/123/cover?format=jpg&name=orig',
    ]);
  });
});

describe('X 头像与 UI 图标过滤', () => {
  it('外链卡片里混入的作者头像不进入卡片图、Markdown 与 inlineImages', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Elon</span><span>@elonmusk</span></div>
        <a href="/elonmusk/status/2125797463047258119"><time datetime="2026-11-26T03:43:05Z">11月26日</time></a>
        <div data-testid="tweetText">正文只有文字。</div>
        <a href="https://example.com/post" data-testid="card.wrapper">
          <div data-testid="card.layoutLarge.media">
            <img src="https://pbs.twimg.com/profile_images/1/author_bigger.jpg" alt="">
          </div>
          <div>example.com</div>
          <div>卡片标题</div>
        </a>
      </article>`);
    const article = extractXFromDocument(
      'https://x.com/elonmusk/status/2125797463047258119',
      'Elon Musk on X',
      doc,
    )!;
    expect(article.inlineImages).toEqual([]);
    expect(article.cover).toBeNull();
    expect(article.markdown).not.toContain('profile_images');
    expect(article.markdown).not.toContain('author_bigger');
  });

  it('上游漏进 XTweet.images 的作者头像不进入 inlineImages 与 Markdown，正文配图不受影响', () => {
    const media = 'https://pbs.twimg.com/media/BodyImage?format=jpg&name=orig';
    const tweets: XTweet[] = [
      {
        id: '2125797463047258119',
        displayName: 'Elon Musk',
        handle: '@elonmusk',
        publishedAt: '2026-11-26T03:43:05Z',
        text: '正文只有文字和一张配图。',
        images: [
          { url: 'https://pbs.twimg.com/profile_images/1/author_bigger.jpg', alt: '' },
          { url: 'https://pbs.twimg.com/profile_images/1/author_x96.jpg', alt: '' },
          { url: media, alt: '正文配图' },
        ],
        videos: [],
        quote: null,
        card: null,
      },
    ];
    const article = buildXThreadArticle('https://x.com/elonmusk/status/2125797463047258119', 'Elon Musk on X', tweets, {
      kind: 'post',
      count: 1,
      truncated: false,
    })!;
    expect(article.inlineImages).toEqual([media]);
    expect(article.cover).toBe(media);
    expect(article.markdown).not.toContain('profile_images');
    expect(article.markdown).toContain(`![正文配图](${media})`);
  });

  it('头像 data-src、引用头像与背景图分支都升级到 _400x400，无后缀原图保持', () => {
    const doc = parse(`
      <main>
        <article data-testid="tweet">
          <div data-testid="Tweet-User-Avatar">
            <img data-src="https://pbs.twimg.com/profile_images/11/main_x96.jpg" alt="">
          </div>
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/6001"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText">主帖正文。</div>
          <div data-testid="quoteTweet">
            <div data-testid="Tweet-User-Avatar">
              <img src="https://pbs.twimg.com/profile_images/12/quote_normal.jpg" alt="">
            </div>
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
            <a href="/bob/status/6002"><time datetime="2026-12-20T00:30:00Z">30分钟前</time></a>
            <div data-testid="tweetText">引用正文。</div>
          </div>
        </article>
        <article data-testid="tweet">
          <div data-testid="Tweet-User-Avatar" style="background-image: url('https://pbs.twimg.com/profile_images/13/bg_bigger.jpg?format=jpg&amp;name=small')"></div>
          <div data-testid="User-Name"><span>Carol</span><span>@carol</span></div>
          <a href="/carol/status/6003"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText">背景头像正文。</div>
        </article>
        <article data-testid="tweet">
          <div data-testid="Tweet-User-Avatar">
            <img src="https://pbs.twimg.com/profile_images/14/plain.jpg" alt="">
          </div>
          <div data-testid="User-Name"><span>Dave</span><span>@dave</span></div>
          <a href="/dave/status/6004"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText">无后缀头像正文。</div>
        </article>
      </main>`);
    const articles = Array.from(doc.querySelectorAll('article'));
    const main = parseXTweet(articles[0]!, 'https://x.com/alice/status/6001')!;
    expect(main.avatarUrl).toBe('https://pbs.twimg.com/profile_images/11/main_400x400.jpg');
    expect(main.quote?.avatarUrl).toBe('https://pbs.twimg.com/profile_images/12/quote_400x400.jpg');
    const bg = parseXTweet(articles[1]!, 'https://x.com/carol/status/6003')!;
    expect(bg.avatarUrl).toBe(
      'https://pbs.twimg.com/profile_images/13/bg_400x400.jpg?format=jpg&name=small',
    );
    const plain = parseXTweet(articles[2]!, 'https://x.com/dave/status/6004')!;
    expect(plain.avatarUrl).toBe('https://pbs.twimg.com/profile_images/14/plain.jpg');
  });
});

describe('X 长文章', () => {
  const doc = parse(`
    <div data-testid="twitterArticleReadView">
      <div data-testid="User-Name"><span>sida</span><span>@s1dashu</span></div>
      <time datetime="2026-12-06T09:12:33.000Z">12月6日</time>
      <h1 data-testid="twitter-article-title">本地优先桌面软件的 6 条克制原则</h1>
      <img src="https://pbs.twimg.com/media/Cover?format=jpg&amp;name=small" alt="封面">
      <div data-testid="longformRichTextComponent">
        <div data-block="true"><span>以前把 X 长文章剪藏下来，标题与代码块全会丢失。</span></div>
        <h2>1. 文件归用户，不绑云端账号</h2>
        <ul><li>正文直接落盘为标准 Markdown</li><li>所有配图升级为原图存进本地目录</li></ul>
        <pre><code class="language-bash">fullfold search "液态玻璃" --limit 10</code></pre>
        <div data-block="true"><img src="https://pbs.twimg.com/media/Inline?format=jpg&amp;name=small" alt="行内图"></div>
        <div role="link" data-testid="quoteTweet">
          <div data-testid="User-Name"><span>Fullfold</span><span>@fullfold_dev</span></div>
          <div data-testid="tweetText">文内嵌入的其他推文也会收成干净的引用块。</div>
        </div>
      </div>
    </div>`);

  const article = extractXFromDocument('https://x.com/s1dashu/article/99', '长文章 / X', doc)!;

  it('标题、作者、日期与封面原图', () => {
    expect(article.title).toBe('本地优先桌面软件的 6 条克制原则');
    expect(article.author).toBe('sida (@s1dashu)');
    expect(article.published_at).toBe('2026-12-06T09:12:33.000Z');
    expect(article.cover).toBe('https://pbs.twimg.com/media/Cover?format=jpg&name=orig');
    expect(article.markdown).toMatch(/^<!--fullfold-x-article-->/);
    expect(article.markdown).not.toContain('作者：sida (@s1dashu)');
    expect(article.markdown).toContain('![](https://pbs.twimg.com/media/Cover?format=jpg&name=orig)');
    expect(article.markdown.indexOf('![](')).toBeLessThan(article.markdown.indexOf('以前把 X 长文章剪藏下来'));
  });

  it('小标题、列表、代码块、行内图与文内嵌推按原位置还原', () => {
    const md = article.markdown;
    expect(md).toContain('## 1. 文件归用户，不绑云端账号');
    expect(md).toContain('- 正文直接落盘为标准 Markdown');
    expect(md).toContain('- 所有配图升级为原图存进本地目录');
    expect(md).toContain('```bash\nfullfold search "液态玻璃" --limit 10\n```');
    expect(md).toContain('![行内图](https://pbs.twimg.com/media/Inline?format=jpg&name=orig)');
    expect(md).toContain('> **引用 Fullfold (@fullfold_dev)**');
    expect(md).toContain('> 文内嵌入的其他推文也会收成干净的引用块。');
    expect(md.indexOf('## 1. 文件归用户')).toBeLessThan(md.indexOf('```bash'));
    expect(md.indexOf('```bash')).toBeLessThan(md.indexOf('![行内图]'));
  });

  it('识别为长文章，不按推文编号', () => {
    expect(article.xMeta).toMatchObject({ kind: 'article', count: 1 });
    expect(article.markdown).not.toContain('1 / 1');
  });

  it('登录态长文章：作者头像在 User-Name 兄弟节点且正文含嵌入推时仍能提取', () => {
    const doc = parse(`
      <main>
        <article>
          <div data-testid="Tweet-User-Avatar">
            <img src="https://pbs.twimg.com/profile_images/9001/author_normal.jpg" alt="Alice 头像">
          </div>
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <div data-testid="twitterArticleReadView">
            <h1 data-testid="twitter-article-title">登录态长文章提取回归</h1>
            <div data-testid="longformRichTextComponent">
              <div data-block="true"><span>正文第一段，登录态下长文章也必须完整提取。</span></div>
              <div data-navigation-stop="true">
                <div role="article" data-testid="tweet">
                  <div data-testid="Tweet-User-Avatar">
                    <img src="https://pbs.twimg.com/profile_images/8001/embedded_normal.jpg" alt="嵌入作者头像">
                  </div>
                  <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
                  <a href="/bob/status/123"><time datetime="2026-12-20T08:00:00Z">12月20日</time></a>
                  <div data-testid="tweetText">文内嵌入的推文应收成引用块。</div>
                </div>
              </div>
            </div>
          </div>
        </article>
      </main>`);
    const url = 'https://x.com/alice/article/2026';

    // 作者头像不在 User-Name 内，xAuthorAvatar 必须走 articleHeaderScope + embeddedTweetSelector 的 closest 分支。
    const parsed = parseXArticle(doc, url)!;
    expect(parsed.title).toBe('登录态长文章提取回归');
    expect(parsed.author).toEqual({ displayName: 'Alice', handle: '@alice' });
    expect(parsed.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/9001/author_400x400.jpg');
    expect(parsed.markdown).toContain('正文第一段，登录态下长文章也必须完整提取。');
    expect(parsed.markdown).toContain('> **引用 Bob (@bob)**');
    expect(parsed.markdown).toContain('> 文内嵌入的推文应收成引用块。');

    const extracted = extractXFromDocument(url, '登录态长文章提取回归 / X', doc)!;
    expect(extracted.title).toBe('登录态长文章提取回归');
    expect(extracted.author).toBe('Alice (@alice)');
    expect(extracted.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/9001/author_400x400.jpg');
    expect(extracted.markdown).toContain('正文第一段，登录态下长文章也必须完整提取。');
    expect(extracted.markdown).not.toContain('profile_images');
  });
});

describe('从新版 X 信息流保存独立全文', () => {
  const feedUrl = 'https://x.com/home';
  const detailUrl = 'https://x.com/alice/status/2137605067582923055';
  const card = '<a class="group/article-card" href="/alice/status/2137605067582923055"><img src="https://pbs.twimg.com/media/Cover.jpg" alt="Article cover image"><strong>独立标题</strong><div>预览摘要。</div></a>';

  it('保存点中的规范详情地址，引用卡片与跨域跳转不当作主帖长文', () => {
    const feed = parse(`<article>${card}</article><article><div data-testid="tweetText">原帖正文</div><div data-testid="quoteTweet"><div data-testid="User-Name">Alice @alice</div>${card}</div></article>`);
    const [main, quote] = Array.from(feed.querySelectorAll('article'));
    expect(xArticlePreview(main, feedUrl)).toEqual({ url: detailUrl });
    expect(extractXArticleFromDocument(detailUrl, feed, true)).toBeNull();
    expect(xArticlePreview(quote, feedUrl)).toBeNull();
    const post = parse(tweetHtml({ id: '42', handle: '@alice', text: '推荐这篇文章：<a href="https://x.com/i/article/123456">原文链接</a>' }));
    expect(xArticlePreview(post.querySelector('article')!, feedUrl)).toBeNull();
    expect(extractXFromDocument('https://x.com/alice/status/42', '', post)?.xMeta?.kind).toBe('post');
    const foreign = parse('<article><a class="group/article-card" href="https://example.com/alice/status/123">不可用</a></article>');
    expect(xArticlePreview(foreign.querySelector('article')!, feedUrl)).toEqual({ url: null });
  });

  it('只认详情的正文区域，拒绝仅封面，收齐所有正文段及配图且去掉通用图注', () => {
    const view = (body: string) => parse(`<header><h1>Home</h1></header><main><article>
      <div data-article-part="author"><a href="/alice">Alice</a><a href="/alice">@alice</a></div>
      <img src="https://pbs.twimg.com/media/Cover.jpg" alt="Article cover image">
      <h1 data-article-part="title">独立标题</h1>
      <div data-article-part="body">${body}</div>
      <p>回复不属于正文</p></article></main>`);
    expect(extractXArticleFromDocument(detailUrl, view(''), true)).toBeNull();
    const doc = view(`<div class="x-article-body">
      <div data-article-body-html><p>第一段正文。</p></div>
      <div data-article-body-html><figure><img src="https://pbs.twimg.com/media/Middle.png"><figcaption>有意义的说明</figcaption></figure><p>中间段正文。</p></div>
      <div data-article-body-html><p>最后一段正文。</p></div>
    </div>`);
    const article = extractXArticleFromDocument(detailUrl, doc, true)!;
    expect(article.title).toBe('独立标题');
    expect(article.author).toBe('Alice (@alice)');
    expect(article.markdown).toMatch(/第一段正文[\s\S]*有意义的说明[\s\S]*中间段正文[\s\S]*最后一段正文/);
    expect(article.markdown).not.toMatch(/Home|Article cover image|回复不属于正文/);
    expect(article.inlineImages).toHaveLength(1);
  });
});

it('新版引用卡片保留自己的头像、昵称、账号、日期和原帖链接', () => {
  const doc = parse(tweetHtml({
    id: '2136750081756086401', handle: '@alice', text: '主帖。',
    extra: `<img src="https://pbs.twimg.com/profile_images/1/main.jpg">
      <div data-slot="embedded-tweet-frame" role="link" data-href="/bob/status/2136730646139842960">
        <a href="/bob/status/2136730646139842960"></a><article>
          <div class="x-middot-group"><div><img src="https://pbs.twimg.com/profile_images/2/quote.jpg"><span>Bob</span><span>@bob</span></div><span>Dec 26</span></div>
          <div data-testid="tweetText">引用正文。</div>
        </article>
      </div>
      <div data-composer="v2"><span dir="ltr">Replying to</span> <span dir="ltr">@alice</span></div>`,
  }));
  const url = 'https://x.com/alice/status/2136750081756086401';
  const article = extractXFromDocument(url, '', doc)!;
  expect(article.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/1/main.jpg');
  expect(article.quoteAvatarUrls).toEqual(['https://pbs.twimg.com/profile_images/2/quote.jpg']);
  expect(article.markdown).toContain('引用 Bob (@bob)** · 2026-12-26 · [查看原帖](https://x.com/bob/status/2136730646139842960)');
  expect(article.markdown).toContain('引用正文。');
  expect(article.markdown).not.toContain('Replying to');
  expect(article.markdown).not.toMatch(/^@alice$/m);
  expect(article.inlineImages).toEqual([]);
});

describe('X 选择器静态守卫', () => {
  it('源码中不存在属性名后紧跟引号再闭合的非法 CSS 选择器', async () => {
    const { existsSync, readFileSync, readdirSync } = await import('node:fs');
    const { join, resolve } = await import('node:path');
    const root = existsSync(resolve(process.cwd(), 'public/_locales'))
      ? process.cwd()
      : resolve(process.cwd(), 'extension');
    const files: string[] = [];
    const walk = (dir: string): void => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) walk(path);
        else if (entry.name.endsWith('.ts')) files.push(path);
      }
    };
    walk(resolve(root, 'src'));
    const malformed: string[] = [];
    const bad = /\[[A-Za-z0-9_-]+["']\]/g;
    for (const file of files) {
      const source = readFileSync(file, 'utf8');
      for (const match of source.matchAll(bad)) {
        const line = source.slice(0, match.index).split('\n').length;
        malformed.push(`${file}:${line}: ${match[0]}`);
      }
    }
    expect(malformed).toEqual([]);
  });
});

describe('折叠长帖展开', () => {
  it('点开「显示更多」并跳过会跳走的外链', async () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="tweetText"><span id="body">很长很长的长帖开头…</span></div>
        <button data-testid="tweet-text-show-more-link">显示更多</button>
        <a href="https://example.com/paywall"><button id="external">显示更多</button></a>
      </article>`);
    doc.querySelector('[data-testid="tweet-text-show-more-link"]')!.addEventListener('click', () => {
      doc.querySelector('#body')!.textContent = '很长很长的长帖开头…这里是展开后的完整正文。';
    });
    let externalClicked = false;
    doc.querySelector('#external')!.addEventListener('click', () => {
      externalClicked = true;
    });

    const env = { scrollY: () => 0, scrollTo: () => undefined, viewportHeight: () => 800, sleep: async () => undefined };
    const opened = await expandXShowMore([doc.querySelector('article')!], env);
    expect(opened).toBe(1);
    expect(doc.querySelector('#body')!.textContent).toContain('展开后的完整正文');
    expect(externalClicked).toBe(false);
  });

  it('绝不点击锚点「显示更多」，包括指向本推文的站内链接与无 role 的普通 div', async () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="tweetText"><span id="body">短…</span></div>
        <a id="self" href="/alice/status/1">显示更多</a>
        <a id="self-role" role="button" href="/alice/status/1">显示更多</a>
        <a id="external" href="https://example.com/paywall"><button id="nested">显示更多</button></a>
        <div id="plain" data-testid="tweet-text-show-more-link">显示更多</div>
      </article>`);
    const clicks: string[] = [];
    for (const id of ['self', 'self-role', 'external', 'nested', 'plain']) {
      doc.querySelector(`#${id}`)!.addEventListener('click', () => clicks.push(id));
    }

    const env = { scrollY: () => 0, scrollTo: () => undefined, viewportHeight: () => 800, sleep: async () => undefined };
    const opened = await expandXShowMore([doc.querySelector('article')!], env);
    expect(opened).toBe(0);
    expect(clicks).toEqual([]);
  });

  it('只点击非锚点的 button / [role=button] 展开控件', async () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="tweetText"><span id="body">短…</span></div>
        <div id="role" role="button" data-testid="tweet-text-show-more-link">显示更多</div>
        <button id="btn">显示更多</button>
      </article>`);
    doc.querySelector('#role')!.addEventListener('click', () => {
      doc.querySelector('#body')!.textContent = '短…展开后更长的正文内容';
    });
    let buttonClicks = 0;
    doc.querySelector('#btn')!.addEventListener('click', () => {
      buttonClicks += 1;
    });

    const env = { scrollY: () => 0, scrollTo: () => undefined, viewportHeight: () => 800, sleep: async () => undefined };
    const opened = await expandXShowMore([doc.querySelector('article')!], env);
    expect(opened).toBe(1);
    expect(buttonClicks).toBe(1);
  });
});

describe('未登录 / 空页面兜底', () => {
  it('没有推文时静态解析返回 null，并给出中文提示', () => {
    const doc = parse('<main><div>正在加载…</div></main>');
    expect(extractXFromDocument('https://x.com/alice/status/1', 'X', doc)).toBeNull();
    expect(xEmptyStateMessage(doc, 'https://x.com/alice/status/1')).toContain('未加载完整推文');
  });

  it('命中登录墙时提示先登录', () => {
    const doc = parse('<div data-testid="loginButton">登录</div>');
    expect(xEmptyStateMessage(doc, 'https://x.com/alice/status/1')).toContain('登录 X');
  });

  it('长文章页空态给出对应提示', () => {
    const doc = parse('<div>加载中</div>');
    expect(xEmptyStateMessage(doc, 'https://x.com/s1dashu/article/99')).toContain('X 长文章');
  });
});

/* ================================================================== */
/* 真实 X 活页回归：8 项 Blocker 对应的真实 DOM 结构                     */
/* ================================================================== */

function fakeWindow(url: string, scroll = { y: 0, calls: 0 as number }): Window {
  return {
    location: { href: url },
    innerHeight: 800,
    scrollY: scroll.y,
    scrollTo: () => {
      scroll.calls += 1;
    },
  } as unknown as Window;
}

describe('B1 长文章不被评论区带走', () => {
  it('页面外层挂着推文、内部是长文章时，默认开启长串增强也只走长文解析', async () => {
    const headings = Array.from({ length: 12 }, (_, i) => `<h2>第 ${i + 1} 条原则</h2><div data-block="true"><span>正文段落 ${i + 1}</span></div>`).join('');
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>sida</span><span>@s1dashu</span></div>
        <a href="/s1dashu/status/99"><time datetime="2026-12-06T09:12:33.000Z">12月6日</time></a>
        <div data-testid="twitterArticleReadView">
          <h1 data-testid="twitter-article-title">本地优先桌面软件的 6 条克制原则</h1>
          <img src="https://pbs.twimg.com/media/ArticleCover?format=jpg&name=small" alt="封面">
          <div data-testid="longformRichTextComponent">${headings}</div>
        </div>
      </article>
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>路人</span><span>@random</span></div>
        <div data-testid="tweetText">评论区的无关回复</div>
      </article>`);
    doc.title = '本地优先桌面软件的 6 条克制原则 / X';
    const scroll = { y: 0, calls: 0 };
    const result = await extractArticleFromLiveDocumentAsync(doc, fakeWindow('https://x.com/s1dashu/status/99', scroll), {
      expandThread: true,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.xMeta?.kind).toBe('article');
    expect(article.title).toBe('本地优先桌面软件的 6 条克制原则');
    expect(article.markdown.match(/^## /gm) ?? []).toHaveLength(12);
    expect(article.markdown).not.toContain('评论区的无关回复');
    expect(article.markdown).not.toContain('第 13 条原则');
    // 长文章绝不触发滚动
    expect(scroll.calls).toBe(0);
  });

  it('静态解析不产出替身 HTML（快照只由活页面链路生成）', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <h1 data-testid="twitter-article-title">标题</h1>
        <div data-testid="longformRichTextComponent"><div data-block="true"><span>正文</span></div></div>
      </div>`);
    const article = extractXFromDocument('https://x.com/s1dashu/article/99', '标题 / X', doc)!;
    expect(article.html).toBe('');
    // 纯解析不生成快照：快照由活页面链路用真实 DOM 切片生成，避免半截替身页。
    expect(article.snapshotHtml).toBeUndefined();
    expect(article.markdown).toContain('正文');
  });
});

describe('B2 展开后的完整正文必须保留', () => {
  it('先展开再建 seed：展开的完整长文不会被同 key 去重丢弃', async () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/1"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText"><span id="folded">开头…</span></div>
        <button type="button" data-testid="tweet-text-show-more-link">显示更多</button>
      </article>`);
    doc.querySelector('[data-testid="tweet-text-show-more-link"]')!.addEventListener('click', () => {
      doc.querySelector('#folded')!.textContent = '开头…这里是展开之后才有的完整正文，后面还有很长一段说明。';
    });
    const env = { scrollY: () => 0, scrollTo: () => undefined, viewportHeight: () => 800, sleep: async () => undefined };
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, { expandThread: true });
    expect(collected.tweets).toHaveLength(1);
    expect(collected.tweets[0].text).toContain('展开之后才有的完整正文');
    expect(collected.expanded).toBe(1);
  });

  it('滚动中新出现的折叠长帖也会被展开并替换成完整正文', () => {
    const short: XTweet = {
      id: '2',
      displayName: 'Alice',
      handle: '@alice',
      publishedAt: null,
      text: '第二条开头…',
      images: [],
      videos: [],
      quote: null,
      card: null,
    };
    const full: XTweet = { ...short, text: '第二条开头…展开后的完整正文，比之前长很多很多很多。' };
    const merged = mergeXThread([short], [full]);
    expect(merged.updated).toBe(1);
    expect(merged.list).toHaveLength(1);
    expect(merged.list[0].text).toContain('展开后的完整正文');
  });
});

describe('B3 长串边界：不跨区拼评论与推荐', () => {
  it('静态：同作者连续段之后的第一条他人推文即边界，作者之后的散帖也不算进来', () => {
    const doc = parse(
      [
        tweetHtml({ id: '1', handle: '@alice', text: '一' }),
        tweetHtml({ id: '2', handle: '@alice', text: '二' }),
        tweetHtml({ id: '9', handle: '@bob', text: '网友评论' }),
        tweetHtml({ id: '3', handle: '@alice', text: '作者回网友的话（不该拼进正文）' }),
        tweetHtml({ id: '10', handle: '@sponsor', text: '广告推荐' }),
      ].join(''),
    );
    const article = extractXFromDocument('https://x.com/alice/status/1', 'alice / X', doc)!;
    expect(article.markdown).toContain('**1 / 2**');
    expect(article.markdown).not.toContain('作者回网友');
    expect(article.markdown).not.toContain('广告推荐');
    expect(article.markdown).not.toContain('网友评论');
  });

  it('活页面：初始 DOM 尾部已见他人推文时零盲滚，直接收束', async () => {
    const doc = parse(
      tweetHtml({ id: '1', handle: '@alice', text: '主帖' }) +
        tweetHtml({ id: '2', handle: '@alice', text: '续帖' }) +
        tweetHtml({ id: '9', handle: '@bob', text: '评论' }),
    );
    const env = { y: 0, scrollY() { return this.y; }, scrollTo(next: number) { this.y = next; }, viewportHeight: () => 800, sleep: async () => undefined };
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, { expandThread: true });
    expect(collected.tweets).toHaveLength(2);
    expect(collected.scrolled).toBe(false);
    expect(env.y).toBe(0);
  });
});

describe('B4 显示更多只在本串内安全点击', () => {
  it('跳过站外锚点按钮，父子重复命中只点一次', async () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <div data-testid="tweetText"><span id="t">短…</span></div>
        <a data-testid="tweet-text-show-more-link" href="https://example.com/paywall">显示更多</a>
      </article>
      <aside><a href="https://example.com/list"><button id="nav">Show more</button></a></aside>`);
    let externalClicks = 0;
    doc.querySelector('a[data-testid="tweet-text-show-more-link"]')!.addEventListener('click', () => {
      externalClicks += 1;
    });
    let asideClicks = 0;
    doc.querySelector('#nav')!.addEventListener('click', () => {
      asideClicks += 1;
    });
    const env = { scrollY: () => 0, scrollTo: () => undefined, viewportHeight: () => 800, sleep: async () => undefined };
    const opened = await expandXShowMore([doc.querySelector('article')!], env);
    expect(opened).toBe(0);
    expect(externalClicks).toBe(0);
    expect(asideClicks).toBe(0);
  });
});

describe('B5 引用推文（含 time[datetime] 与纯图）', () => {
  it('带被引用作者时间戳的引用推仍能被拆出来', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <a href="/alex_notes/status/7"><time datetime="2026-12-08T02:00:00Z">12月8日</time></a>
        <div data-testid="tweetText">主帖正文。</div>
        <div role="link" tabindex="0">
          <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
          <a href="/design_weekly/status/3"><time datetime="2026-12-07T01:00:00Z">12月7日</time></a>
          <div data-testid="tweetText">被引用的正文。</div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/7')!;
    expect(tweet.text).toBe('主帖正文。');
    expect(tweet.quote?.author).toBe('Design Weekly (@design_weekly)');
    expect(tweet.quote?.text).toBe('被引用的正文。');
  });

  it('纯图引用推（无 tweetText）也单独成引用块', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <div data-testid="tweetText">看图。</div>
        <div role="link" tabindex="0">
          <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
          <img src="https://pbs.twimg.com/media/OnlyPic?format=jpg&amp;name=small" alt="引用图">
        </div>
      </article>`);
    const article = extractXFromDocument('https://x.com/alex_notes/status/8', 'Alex / X', doc)!;
    expect(article.markdown).toContain('> **引用 Design Weekly (@design_weekly)**');
    expect(article.markdown).toContain('> ![引用图](https://pbs.twimg.com/media/OnlyPic?format=jpg&name=orig)');
  });
});

describe('B6 Draft.js 语义块与行内图', () => {
  const doc = parse(`
    <div data-testid="twitterArticleReadView">
      <h1 data-testid="twitter-article-title">Draft.js 长文章</h1>
      <div data-testid="longformRichTextComponent">
        <ul><li><div data-block="true"><span>第一条列表</span></div></li><li><div data-block="true"><span>第二条列表</span></div></li></ul>
        <blockquote><div data-block="true"><span>引用的一段话</span></div></blockquote>
        <div data-block="true"><img src="https://pbs.twimg.com/media/Inline?format=jpg&amp;name=small" alt="Image"></div>
        <pre><code class="language-ts">const a = 1;</code></pre>
      </div>
    </div>`);

  it('ul/li/data-block 与 blockquote 整体收拢，不被内部块过滤掉', () => {
    const article = extractXFromDocument('https://x.com/a/article/1', 'Draft.js / X', doc)!;
    expect(article.markdown).toContain('- 第一条列表');
    expect(article.markdown).toContain('- 第二条列表');
    expect(article.markdown).toContain('> 引用的一段话');
    expect(article.markdown).toContain('```ts\nconst a = 1;\n```');
  });

  it('行内媒体图不会在上方多出一行 Image 文字', () => {
    const article = extractXFromDocument('https://x.com/a/article/1', 'Draft.js / X', doc)!;
    expect(article.markdown).toContain('![Image](https://pbs.twimg.com/media/Inline?format=jpg&name=orig)');
    expect(article.markdown.split('\n')).not.toContain('Image');
  });
});

describe('B7 外链卡片（t.co / 无换行 / 引用内卡片）', () => {
  it('t.co 链接回退到卡片展示的真实域名，React 无换行也能拆出标题与简介', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <div data-testid="tweetText">整理了一下。</div>
        <a href="https://t.co/abc123" data-testid="card.wrapper">
          <div data-testid="card.layoutLarge.media"><img src="https://pbs.twimg.com/card_img/1/c?format=jpg&amp;name=small" alt=""></div>
          <div data-testid="card.layoutLarge.detail">
            <div><div><span>github.com</span></div></div>
            <div><div><span>Fullfold — 本地优先的网页剪藏与视觉图库</span></div></div>
            <div><div><span>外链卡片现在会完整保留标题、站点与简介。</span></div></div>
          </div>
        </a>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/8')!;
    expect(tweet.card).toMatchObject({
      url: 'https://t.co/abc123',
      domain: 'github.com',
      title: 'Fullfold — 本地优先的网页剪藏与视觉图库',
      description: '外链卡片现在会完整保留标题、站点与简介。',
    });
    const article = extractXFromDocument('https://x.com/alex_notes/status/8', 'Alex / X', doc)!;
    expect(article.markdown).not.toContain('> **t.co**');
    expect(article.markdown).toContain('> **github.com**');
  });

  it('引用推内部的外链卡片归引用块，不进主帖卡片', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <div data-testid="tweetText">主帖。</div>
        <div role="link" tabindex="0">
          <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
          <div data-testid="tweetText">引用正文。</div>
          <a href="https://github.com/x/y" data-testid="card.wrapper"><div><span>github.com</span></div><div><span>引用里的卡片</span></div></a>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/9')!;
    expect(tweet.card).toBeNull();
  });
});

describe('B8 与其余收紧项', () => {
  it('严格主机白名单：developer.x.com / help.x.com 不算 X 页面', () => {
    expect(isXUrl('https://x.com/a/status/1')).toBe(true);
    expect(isXUrl('https://pro.x.com/a/status/1')).toBe(true);
    expect(isXUrl('https://www.twitter.com/a/status/1')).toBe(true);
    expect(isXUrl('https://developer.x.com/docs/1')).toBe(false);
    expect(isXUrl('https://help.x.com/rules')).toBe(false);
    expect(isXUrl('https://blog.x.com/post')).toBe(false);
    expect(extractXFromDocument('https://developer.x.com/docs/1', 'Docs', parse('<article data-testid="tweet"></article>'))).toBeNull();
  });

  it('详情页判断：/home、搜索、个人主页都不算', () => {
    expect(isXDetailUrl('https://x.com/alice/status/1')).toBe(true);
    expect(isXDetailUrl('https://x.com/alice/article/1')).toBe(true);
    expect(isXDetailUrl('https://x.com/home')).toBe(false);
    expect(isXDetailUrl('https://x.com/search?q=rust')).toBe(false);
    expect(isXDetailUrl('https://x.com/alice')).toBe(false);
  });

  it('列表页不拼假长串，并给出点进具体帖子的提示', async () => {
    const doc = parse(
      tweetHtml({ id: '1', handle: '@alice', text: '时间线里的帖子一' }) +
        tweetHtml({ id: '2', handle: '@alice', text: '时间线里的帖子二' }) +
        tweetHtml({ id: '3', handle: '@alice', text: '时间线里的帖子三' }),
    );
    const article = extractXFromDocument('https://x.com/home', 'Home / X', doc)!;
    expect(article.xMeta).toMatchObject({ kind: 'post', count: 1 });
    expect(article.markdown).not.toContain('$$');

    const env = { y: 0, scrollY() { return this.y; }, scrollTo(next: number) { this.y = next; }, viewportHeight: () => 800, sleep: async () => undefined };
    const collected = await collectXThreadLive(doc, 'https://x.com/home', env, { expandThread: true });
    expect(collected.tweets).toHaveLength(1);
    expect(collected.scrolled).toBe(false);

    expect(xEmptyStateMessage(parse('<main>空</main>'), 'https://x.com/home')).toContain('点进具体帖子');
  });

  it('恰好 30 条不误报截断，31 条才提示', () => {
    const make = (n: number): Document =>
      parse(Array.from({ length: n }, (_, i) => tweetHtml({ id: String(i + 1), handle: '@alice', text: `第 ${i + 1} 条` })).join(''));
    const thirty = extractXFromDocument('https://x.com/alice/status/1', 'alice / X', make(30))!;
    expect(thirty.xMeta?.truncated).toBe(false);
    expect(thirty.xMeta?.notice).toBeUndefined();

    const thirtyOne = extractXFromDocument('https://x.com/alice/status/1', 'alice / X', make(31))!;
    expect(thirtyOne.xMeta?.truncated).toBe(true);
    expect(thirtyOne.xMeta?.notice).toContain('30 条上限');
  });

  it('主帖 statusId 优先取时间戳链接，不被引用推的 status 抢走', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <a href="/alex_notes/status/70"><time datetime="2026-12-08T02:00:00Z">12月8日</time></a>
        <div data-testid="tweetText">主帖。</div>
        <div role="link" tabindex="0">
          <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
          <a href="/design_weekly/status/30"><time datetime="2026-12-07T01:00:00Z">12月7日</time></a>
          <div data-testid="tweetText">引用。</div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/70')!;
    expect(tweet.id).toBe('70');
  });

  it('显示名不会把 @handle 当名字拼回去', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>@only_handle</span></div>
        <div data-testid="tweetText">只有 handle 的账号。</div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/only_handle/status/1')!;
    expect(tweet.displayName).toBeNull();
    expect(tweet.handle).toBe('@only_handle');
  });

  it('非 http(s) 链接一律丢弃', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <div data-testid="tweetText">看这里 <a href="javascript:alert(1)">伪链接</a> 与 <a href="mailto:a@b.c">邮箱</a>。</div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/1')!;
    expect(tweet.text).toContain('伪链接');
    expect(tweet.text).not.toContain('javascript:');
    expect(tweet.text).not.toContain('mailto:');
  });
});

/* ================================================================== */
/* 二轮：真实虚拟滚动（会卸载旧节点）与卡片域名                           */
/* ================================================================== */

describe('R2 虚拟滚动下的长串采集', () => {
  const articleHtml = (opts: { id: string; handle?: string; text: string; fold?: boolean; extra?: string }): string => `
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>${opts.handle ?? 'alice'}</span><span>@${(opts.handle ?? 'alice').replace(/^@/, '')}</span></div>
      <a href="/${(opts.handle ?? 'alice').replace(/^@/, '')}/status/${opts.id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
      <div data-testid="tweetText"><span id="t-${opts.id}">${opts.text}</span></div>
      ${opts.fold ? `<button type="button" data-testid="tweet-text-show-more-link">显示更多</button>` : ''}
      ${opts.extra ?? ''}
    </article>`;

  function scrollEnv(doc: Document, onScroll: (round: number) => void, startY = 100) {
    let y = startY;
    let round = 0;
    return {
      scrollY: () => y,
      scrollTo: (next: number) => {
        y = next;
        if (next !== startY) {
          round += 1;
          onScroll(round);
        }
      },
      viewportHeight: () => 800,
      sleep: async () => undefined,
      get y() {
        return y;
      },
      get round() {
        return round;
      },
      doc,
    };
  }

  it('主帖被卸载、只剩评论区时绝不偷换作者', async () => {
    const doc = parse(
      `<main id="tl">${articleHtml({ id: '1', text: '主帖' })}${articleHtml({ id: '2', text: '续帖' })}</main>`,
    );
    const tl = doc.querySelector('#tl')!;
    const env = scrollEnv(doc, (round) => {
      if (round === 1) tl.innerHTML = articleHtml({ id: '2', text: '续帖' });
      if (round === 2) {
        tl.innerHTML = articleHtml({ id: '9', handle: 'bob', text: '网友评论' }) + articleHtml({ id: '10', handle: 'bob', text: '另一条评论' });
      }
    });
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, { expandThread: true });
    expect(collected.tweets.map((tweet) => tweet.id)).toEqual(['1', '2']);
    expect(collected.meta.handle).toBe('@alice');
    expect(collected.meta.count).toBe(2);
    expect(collected.tweets.some((tweet) => tweet.text.includes('网友评论'))).toBe(false);
  });

  it('滚动末屏出现的折叠长帖当轮就地展开并写回完整正文', async () => {
    const doc = parse(`<main id="tl">${articleHtml({ id: '1', text: '第一条' })}</main>`);
    const tl = doc.querySelector('#tl')!;
    const env = scrollEnv(doc, (round) => {
      if (round !== 1) return;
      tl.innerHTML = articleHtml({ id: '2', text: '第二条开头…', fold: true });
      tl.querySelector('[data-testid="tweet-text-show-more-link"]')!.addEventListener('click', () => {
        tl.querySelector('#t-2')!.textContent = '第二条开头…展开后完整的正文，长到足以被判定为真的展开成功。';
      });
    });
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, { expandThread: true });
    expect(collected.expanded).toBe(1);
    expect(collected.tweets).toHaveLength(2);
    expect(collected.tweets[1].text).toContain('展开后完整的正文');
  });

  it('单屏只有 8 条、实际 31 条时仍准确报截断', async () => {
    const all = Array.from({ length: 31 }, (_, index) =>
      articleHtml({ id: String(index + 1), text: `第 ${index + 1} 条` }),
    );
    const doc = parse(`<main id="tl">${all.slice(0, 8).join('')}</main>`);
    const tl = doc.querySelector('#tl')!;
    let start = 0;
    const env = scrollEnv(doc, () => {
      start = Math.min(start + 6, all.length - 8);
      tl.innerHTML = all.slice(start, start + 8).join('');
    });
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, {
      expandThread: true,
      maxThread: 30,
    });
    expect(collected.tweets).toHaveLength(30);
    expect(collected.truncated).toBe(true);
    expect(collected.meta.notice).toContain('30 条上限');
    expect(collected.tweets[29].text).toBe('第 30 条');
    expect(collected.tweets.some((tweet) => tweet.text === '第 31 条')).toBe(false);
  });

  it('恰好 30 条、单屏 8 条时不误报截断', async () => {
    const all = Array.from({ length: 30 }, (_, index) =>
      articleHtml({ id: String(index + 1), text: `第 ${index + 1} 条` }),
    );
    const doc = parse(`<main id="tl">${all.slice(0, 8).join('')}</main>`);
    const tl = doc.querySelector('#tl')!;
    let start = 0;
    const env = scrollEnv(doc, () => {
      start = Math.min(start + 6, all.length - 8);
      tl.innerHTML = all.slice(start, start + 8).join('');
    });
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, {
      expandThread: true,
      maxThread: 30,
    });
    expect(collected.tweets).toHaveLength(30);
    expect(collected.truncated).toBe(false);
  });

  it('主帖卸载后首条是同作者回复网友时立即截断，绝不跳进评论区拼接', async () => {
    const doc = parse(
      `<main id="tl">${articleHtml({ id: '1', text: '主帖' })}${articleHtml({ id: '2', text: '续帖' })}</main>`,
    );
    const tl = doc.querySelector('#tl')!;
    const env = scrollEnv(doc, (round) => {
      if (round !== 1) return;
      // 主帖已被虚拟滚动卸载；首条虽仍是 @alice，但正文是在回复 @bob（评论区散帖）。
      tl.innerHTML =
        articleHtml({ id: '9', text: '回复 @bob 你说得对' }) +
        articleHtml({ id: '10', text: '另一条回复' });
    });
    const collected = await collectXThreadLive(doc, 'https://x.com/alice/status/1', env, {
      expandThread: true,
    });
    // 旧代码会把 articles[0] 当新主帖继续收，正文被评论区污染。
    expect(collected.tweets.map((tweet) => tweet.id)).toEqual(['1', '2']);
    expect(collected.tweets.some((tweet) => tweet.text.includes('你说得对'))).toBe(false);
  });
});

describe('R2 卡片域名与引用内卡片', () => {
  it('layoutLarge.media 卡片从 aria-label 取真实域名', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Lonely</span><span>@Lonely__MH</span></div>
        <a href="/Lonely__MH/status/2129102074310955359"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">2/6 本地跑起来很省显存。</div>
        <div data-testid="card.wrapper">
          <div data-testid="card.layoutLarge.media">
            <a href="https://t.co/junHnI1xgS" aria-label="huggingface.co AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF · Hugging Face">
              <img src="https://pbs.twimg.com/card_img/1/abc?format=jpg&amp;name=small" alt="">
            </a>
          </div>
          <div data-testid="card.layoutLarge.detail">
            <div><div><span>AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF · Hugging Face</span></div></div>
            <div><div><span>本地就能跑的量化版本。</span></div></div>
          </div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/Lonely__MH/status/2129102074310955359')!;
    expect(tweet.card).toMatchObject({
      domain: 'huggingface.co',
      title: 'AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF · Hugging Face',
      description: '本地就能跑的量化版本。',
    });
    const article = extractXFromDocument('https://x.com/Lonely__MH/status/2129102074310955359', 'Lonely / X', doc)!;
    expect(article.markdown).not.toContain('> **t.co**');
    expect(article.markdown).toContain('> **huggingface.co**');
  });

  it('引用推内的外链卡片留在引用块里，且封面不重复', () => {
    const cover = 'https://pbs.twimg.com/card_img/2/quote?format=jpg&name=small';
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alex</span><span>@alex_notes</span></div>
        <a href="/alex_notes/status/9"><time datetime="2026-12-08T02:00:00Z">12月8日</time></a>
        <div data-testid="tweetText">主帖正文。</div>
        <div role="link" tabindex="0">
          <div data-testid="User-Name"><span>Design Weekly</span><span>@design_weekly</span></div>
          <a href="/design_weekly/status/31"><time datetime="2026-12-07T01:00:00Z">12月7日</time></a>
          <div data-testid="tweetText">引用正文。</div>
          <a href="https://github.com/x/y" data-testid="card.wrapper">
            <div><div><span>github.com</span></div></div>
            <div><div><span>引用里的卡片</span></div></div>
            <img src="${cover}" alt="">
          </a>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alex_notes/status/9')!;
    expect(tweet.card).toBeNull();
    expect(tweet.quote?.card).toMatchObject({ domain: 'github.com', title: '引用里的卡片' });
    expect(tweet.quote?.images.some((image) => image.url.includes('card_img/2/quote'))).toBe(false);

    const article = extractXFromDocument('https://x.com/alex_notes/status/9', 'Alex / X', doc)!;
    const lines = article.markdown.split('\n');
    const quoteStart = lines.findIndex((line) => line.startsWith('> **引用 Design Weekly'));
    expect(quoteStart).toBeGreaterThanOrEqual(0);
    expect(lines.slice(quoteStart).join('\n')).toContain('> **github.com**');
    expect(lines.slice(quoteStart).join('\n')).toContain('引用里的卡片');
  });

  it('长文章地址判定不再被 query 误伤', () => {
    expect(isXArticleUrl('https://x.com/alice/article/1')).toBe(true);
    expect(isXArticleUrl('https://x.com/i/article/1')).toBe(true);
    expect(isXArticleUrl('https://x.com/alice/status/1?ref=/article/2')).toBe(false);
  });
});


describe('X 长文章裸媒体链接', () => {
  it('删掉裸图 URL 与重复媒体链接，保留外链和真实插图', () => {
    const input = [
      '## 01 现状',
      '',
      'https://pbs.twimg.com/media/cover.jpg',
      '',
      '正文 [外链](https://example.com/a) ![插图](https://pbs.twimg.com/media/pic.jpg)',
      '',
      '[https://pbs.twimg.com/media/dup.jpg](https://pbs.twimg.com/media/dup.jpg)',
      '',
      'pbs.twimg.com/media/dup2.jpg',
    ].join('\n');
    const cleaned = stripNakedXMediaUrls(input);
    expect(cleaned).toContain('## 01 现状');
    expect(cleaned).toContain('[外链](https://example.com/a)');
    expect(cleaned).toContain('![插图](https://pbs.twimg.com/media/pic.jpg)');
    expect(cleaned).not.toContain('cover.jpg');
    expect(cleaned).not.toContain('dup.jpg');
    expect(cleaned).not.toContain('dup2.jpg');
  });

  it('正文原位视频标签整块保护：poster 的 twimg 封面绝不被当裸媒体 URL 清空', () => {
    const input = [
      '第一段',
      '',
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/1/pu/img/q.jpg"></video>',
      '',
      'https://pbs.twimg.com/ext_tw_video_thumb/2/pu/img/naked.jpg',
    ].join('\n');
    const cleaned = stripNakedXMediaUrls(input);
    // 旧代码先把 poster 地址删成空串，视频封面因此丢失。
    expect(cleaned).toContain(
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/1/pu/img/q.jpg"></video>',
    );
    expect(cleaned).not.toContain('naked.jpg');
  });

  it('parseXArticle 文内视频块保留 poster 并写入 videos[]', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <h1 data-testid="twitter-article-title">带视频的长文</h1>
        <div data-testid="longformRichTextComponent">
          <div data-block="true"><p>正文第一段，讲讲这个视频。</p></div>
          <div data-block="true">
            <div data-testid="videoPlayer">
              <video src="https://video.twimg.com/ext_tw_video/7/pu/vid/p.mp4" poster="https://pbs.twimg.com/ext_tw_video_thumb/7/pu/img/p.jpg"></video>
            </div>
          </div>
        </div>
      </div>`);
    const article = parseXArticle(doc, 'https://x.com/alice/article/42')!;
    expect(article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/7/pu/img/p.jpg"></video>',
    );
    expect(article.videos).toHaveLength(1);
    expect(article.videos?.[0]?.poster).toBe(
      'https://pbs.twimg.com/ext_tw_video_thumb/7/pu/img/p.jpg',
    );
  });
});

describe('X 长文章：裸媒体链接清理的 B6 回归', () => {
  it('保护围栏代码块与行内代码的缩进和示例媒体 URL', () => {
    const input = [
      '```bash',
      '  fullfold image https://pbs.twimg.com/media/Example?format=jpg',
      '  echo "  keep indent"',
      '```',
      '',
      '正文里的裸链：https://pbs.twimg.com/media/Naked?format=jpg',
      '',
      '行内示例 `https://pbs.twimg.com/media/InlineCode?format=jpg` 应保留。',
    ].join('\n');
    const out = stripNakedXMediaUrls(input);
    expect(out).toContain('  fullfold image https://pbs.twimg.com/media/Example?format=jpg');
    expect(out).toContain('  echo "  keep indent"');
    expect(out).toContain('`https://pbs.twimg.com/media/InlineCode?format=jpg`');
    expect(out).not.toContain('Naked?format=jpg');
  });

  it('parseXArticle 不把 <a><img></a> 媒体壳写成重复链接，并保留代码缩进', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <h1 data-testid="twitter-article-title">代码与图片</h1>
        <div data-testid="longformRichTextComponent">
          <pre><code class="language-ts">function demo() {
    const url = "https://pbs.twimg.com/media/CodeExample?format=jpg";
    return url;
  }</code></pre>
          <div data-block="true">
            <a href="/alice/article/42/media/1"><img src="https://pbs.twimg.com/media/Real?format=jpg&amp;name=small" alt="正文图"></a>
          </div>
          <div data-block="true">
            <a href="https://x.com/alice/status/123/photo/1"><img src="https://pbs.twimg.com/media/Second?format=jpg&amp;name=small" alt="第二张"></a>
          </div>
        </div>
      </div>`);
    const article = parseXArticle(doc, 'https://x.com/alice/article/42')!;
    expect(article.markdown).toContain('    const url = "https://pbs.twimg.com/media/CodeExample?format=jpg";');
    expect(article.markdown).toContain('![正文图](https://pbs.twimg.com/media/Real?format=jpg&name=orig)');
    expect(article.markdown).toContain('![第二张](https://pbs.twimg.com/media/Second?format=jpg&name=orig)');
    expect(article.markdown).not.toContain('](https://x.com/alice/article/42/media/1)');
    expect(article.markdown).not.toContain('](https://x.com/alice/status/123/photo/1)');
    expect(article.images).toHaveLength(2);
  });
});

describe('R9 图片查看页（/photo/1）', () => {
  const photoPage = () =>
    parse(`
      <div aria-modal="true">
        <div data-testid="swipe-to-dismiss">
          <img src="https://pbs.twimg.com/media/HERO1?format=jpg&name=4096x4096" alt="Image">
        </div>
        ${tweetHtml({
          id: '2131321616160411902',
          handle: '@hieudinh_',
          text: 'Claude Duet on macOS feels unoptimized. The iOS app is way smoother.',
        })}
        ${tweetHtml({
          id: '2131321616160411999',
          handle: '@reply',
          text: '回复配图',
          extra: '<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/REPLY1?format=jpg&name=small" alt="Image"></div>',
        })}
      </div>
    `);

  it('从媒体弹层取当前大图，并排除回复卡里的配图', () => {
    const doc = photoPage();
    const article = extractXFromDocument(
      'https://x.com/hieudinh_/status/2131321616160411902/photo/1',
      'Claude Duet on macOS',
      doc,
    );
    expect(article).not.toBeNull();
    expect(article!.inlineImages).toEqual(['https://pbs.twimg.com/media/HERO1?format=jpg&name=orig']);
    expect(article!.cover).toBe('https://pbs.twimg.com/media/HERO1?format=jpg&name=orig');
    expect(article!.markdown).toContain('![Image](https://pbs.twimg.com/media/HERO1?format=jpg&name=orig)');
    expect(article!.markdown).not.toContain('REPLY1');
  });

  it('非图片查看页完全不触碰弹层图片', () => {
    const doc = photoPage();
    const article = extractXFromDocument(
      'https://x.com/hieudinh_/status/2131321616160411902',
      'Claude Duet on macOS',
      doc,
    );
    expect(article).not.toBeNull();
    expect(article!.inlineImages).toEqual([]);
    expect(article!.markdown).not.toContain('HERO1');
  });
});

/* ================================================================== */
/* 工单 #79：正文原位视频、纯视频推文、长串硬边界与长文章 UI 清理          */
/* ================================================================== */

describe('X 原位视频采集', () => {
  const videoPlayer = (input: {
    src?: string;
    poster?: string;
    cover?: string;
    badge?: string;
  }): string => `
    <div data-testid="videoPlayer"><div data-testid="videoComponent">
      <video${input.src ? ` src="${input.src}"` : ''}${input.poster ? ` poster="${input.poster}"` : ''}></video>
      ${input.cover ? `<img src="${input.cover}" alt="视频封面">` : ''}
      ${input.badge ? `<span>${input.badge}</span>` : ''}
    </div></div>`;

  it('单条视频：封面优先 <video poster>，GIF 直链保留，原位输出 <video data-ff-id>', () => {
    const doc = parse(
      tweetHtml({
        id: '100',
        handle: '@alice',
        text: '带 GIF 的推文',
        extra: videoPlayer({
          src: 'https://video.twimg.com/tweet_video/abc123.mp4',
          poster: 'https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/poster.jpg',
          cover: 'https://pbs.twimg.com/amplify_video_thumb/9/img/cover.jpg',
        }),
      }),
    );
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/100')!;
    expect(tweet.videos).toHaveLength(1);
    expect(tweet.videos[0]?.mediaUrl).toBe('https://video.twimg.com/tweet_video/abc123.mp4');
    expect(tweet.videos[0]?.posterUrl).toBe('https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/poster.jpg');
    expect(tweet.videos[0]?.isGif).toBe(true);
    // 视频封面绝不当普通正文配图。
    expect(tweet.images).toEqual([]);

    const article = extractXFromDocument('https://x.com/alice/status/100', 'Alice / X', doc)!;
    expect(article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/poster.jpg"></video>',
    );
    expect(article.markdown).not.toContain('amplify_video_thumb');
    expect(article.videos).toEqual([
      expect.objectContaining({
        id: 'v1',
        pageUrl: 'https://x.com/alice/status/100',
        mediaUrl: 'https://video.twimg.com/tweet_video/abc123.mp4',
        platform: 'x',
        isGif: true,
      }),
    ]);
  });

  it('纯视频推文（没有正文）绝不返回 null，按单帖保存', () => {
    const doc = parse(
      tweetHtml({
        id: '101',
        handle: '@alice',
        text: '',
        extra: videoPlayer({ src: 'https://video.twimg.com/ext_tw_video/1/pu/vid/a.mp4' }),
      }),
    );
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/101');
    expect(tweet).not.toBeNull();
    expect(tweet?.videos).toHaveLength(1);
    const article = extractXFromDocument('https://x.com/alice/status/101', 'Alice / X', doc);
    expect(article).not.toBeNull();
    expect(article!.markdown).toContain('<video data-ff-id="v1"></video>');
    expect(article!.videos?.[0]?.mediaUrl).toBe('https://video.twimg.com/ext_tw_video/1/pu/vid/a.mp4');
  });

  it('长串多条视频按推文顺序编号，page_url 精确到各自子推文', () => {
    const doc = parse(`<main>
      ${tweetHtml({
        id: '201',
        handle: '@alice',
        text: '第一条',
        extra: videoPlayer({ src: 'https://video.twimg.com/ext_tw_video/2/pu/vid/one.mp4' }),
      })}
      ${tweetHtml({
        id: '202',
        handle: '@alice',
        text: '第二条',
        extra: videoPlayer({ src: 'https://video.twimg.com/ext_tw_video/2/pu/vid/two.mp4' }),
      })}
    </main>`);
    const article = extractXFromDocument('https://x.com/alice/status/201', 'Alice / X', doc)!;
    expect(article.markdown).toContain('<video data-ff-id="v1"></video>');
    expect(article.markdown).toContain('<video data-ff-id="v2"></video>');
    expect(article.videos?.map((video) => [video.id, video.pageUrl, video.mediaUrl])).toEqual([
      ['v1', 'https://x.com/alice/status/201', 'https://video.twimg.com/ext_tw_video/2/pu/vid/one.mp4'],
      ['v2', 'https://x.com/alice/status/202', 'https://video.twimg.com/ext_tw_video/2/pu/vid/two.mp4'],
    ]);
  });

  it('GIF 角标（非 tweet_video 直链）同样标记 is_gif', () => {
    const doc = parse(
      tweetHtml({
        id: '102',
        handle: '@alice',
        text: '看这个动图',
        extra: videoPlayer({ src: 'https://video.twimg.com/amplify_video/9/vid/a.mp4', badge: 'GIF' }),
      }),
    );
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/102')!;
    expect(tweet.videos[0]?.isGif).toBe(true);
  });

  it('纯视频引用推保留，并带原帖链接与时间', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/300"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">看这条引用</div>
        <div role="link" data-testid="quoteTweet">
          <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
          <a href="/bob/status/299"><time datetime="2026-12-05T08:00:00Z">12月5日</time></a>
          <div data-testid="videoPlayer"><video src="https://video.twimg.com/ext_tw_video/3/pu/vid/q.mp4" poster="https://pbs.twimg.com/ext_tw_video_thumb/3/pu/img/q.jpg"></video></div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/300')!;
    expect(tweet.quote).not.toBeNull();
    expect(tweet.quote?.videos).toHaveLength(1);
    expect(tweet.quote?.url).toBe('https://x.com/bob/status/299');
    expect(tweet.quote?.publishedAt).toBe('2026-12-05T08:00:00Z');

    const article = extractXFromDocument('https://x.com/alice/status/300', 'Alice / X', doc)!;
    expect(article.markdown).toContain(
      '> **引用 Bob (@bob)** · 2026-12-05 · [查看原帖](https://x.com/bob/status/299)',
    );
    expect(article.markdown).toContain(
      '> <video data-ff-id="v1" poster="https://pbs.twimg.com/ext_tw_video_thumb/3/pu/img/q.jpg"></video>',
    );
    expect(article.videos?.[0]?.pageUrl).toBe('https://x.com/bob/status/299');
  });
});

describe('X 长串硬边界', () => {
  const articleHtml = (id: string, handle: string, text: string, extra = ''): string => `
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>${handle}</span><span>@${handle}</span></div>
      <a href="/${handle}/status/${id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
      <div data-testid="tweetText">${text}</div>
      ${extra}
    </article>`;

  it('推文查询严格限定 primaryColumn：侧栏同作者推文绝不拼进长串', () => {
    const doc = parse(`
      <div data-testid="primaryColumn">${articleHtml('1', 'alice', '主栏正文')}</div>
      <div data-testid="sidebarColumn">${articleHtml('2', 'alice', '侧栏推荐长串')}</div>`);
    const article = extractXFromDocument('https://x.com/alice/status/1', 'Alice / X', doc)!;
    expect(article.markdown).toContain('主栏正文');
    expect(article.markdown).not.toContain('侧栏推荐长串');
    expect(article.videos ?? []).toHaveLength(0);
  });

  it('Discover more 分隔块立即截断，不把推荐流拼进长串', () => {
    const doc = parse(`<main>
      ${articleHtml('1', 'alice', '第一段')}
      ${articleHtml('2', 'alice', '第二段')}
      <div role="heading">Discover more</div>
      ${articleHtml('3', 'alice', '推荐流里的同作者帖')}
    </main>`);
    const article = extractXFromDocument('https://x.com/alice/status/1', 'Alice / X', doc)!;
    expect(article.markdown).toContain('第一段');
    expect(article.markdown).toContain('第二段');
    expect(article.markdown).not.toContain('推荐流里的同作者帖');
  });

  it('作者在评论区回复别人（Replying to @other）时不越界', () => {
    const doc = parse(`<main>
      ${articleHtml('1', 'alice', '主帖')}
      ${articleHtml('2', 'alice', '自回复续帖', '<div>Replying to @alice</div>')}
      ${articleHtml('9', 'alice', '评论区回复网友', '<div>Replying to @bob</div>')}
    </main>`);
    const article = extractXFromDocument('https://x.com/alice/status/1', 'Alice / X', doc)!;
    expect(article.markdown).toContain('自回复续帖');
    expect(article.markdown).not.toContain('评论区回复网友');
  });

  it('相关推文分隔块同样硬停止', () => {
    const doc = parse(`<main>
      ${articleHtml('1', 'alice', '正文段落')}
      <section><h2>相关推文</h2></section>
      ${articleHtml('3', 'alice', '相关推荐帖')}
    </main>`);
    const article = extractXFromDocument('https://x.com/alice/status/1', 'Alice / X', doc)!;
    expect(article.markdown).not.toContain('相关推荐帖');
  });
});

describe('X 长文章 UI 清理', () => {
  it('标题只作为条目元信息，正文不重复 h1', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <h1>文章标题</h1>
        <div data-block="true"><p>正文第一段。</p></div>
      </div>`);
    const body = parseXArticle(doc, 'https://x.com/i/articles/1')!;
    expect(body.title).toBe('文章标题');
    expect(body.markdown).not.toContain('# 文章标题');
    expect(body.markdown).toContain('正文第一段。');
  });

  it('标题容器只包住 h1 时也不重复输出', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <div data-testid="twitter-article-title"><h1>文章标题</h1></div>
        <div data-block="true"><p>正文第二段。</p></div>
      </div>`);
    const body = parseXArticle(doc, 'https://x.com/i/articles/3')!;
    expect(body.title).toBe('文章标题');
    expect(body.markdown).not.toContain('# 文章标题');
    expect(body.markdown).toContain('正文第二段。');
  });

  it('代码块剥离 Copy 按钮文字', () => {
    const doc = parse(`
      <div data-testid="twitterArticleReadView">
        <div data-testid="longformRichTextComponent">
          <div data-block="true"><pre><code class="language-js">const a = 1;<span role="button">Copy</span></code></pre></div>
        </div>
      </div>`);
    const body = parseXArticle(doc, 'https://x.com/i/articles/2')!;
    expect(body.markdown).toContain('```js');
    expect(body.markdown).toContain('const a = 1;');
    expect(body.markdown).not.toContain('Copy');
  });
});

describe('X 外链卡片：无 <a> 的 div[role=link] 回退', () => {
  it('用展示域名兜底成原站链接，并过滤 From domain 角标噪音', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/400"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">看这个项目</div>
        <div data-testid="card.wrapper" role="link">
          <div>From github.com</div>
          <div>github.com</div>
          <div>Fullfold — 本地优先的网页剪藏</div>
          <div>项目简介。</div>
          <div><img src="https://pbs.twimg.com/card_img/9/cover?format=jpg&amp;name=small" alt=""></div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/400')!;
    expect(tweet.card).toMatchObject({
      url: 'https://github.com',
      domain: 'github.com',
      title: 'Fullfold — 本地优先的网页剪藏',
      description: '项目简介。',
    });
    expect(tweet.card?.title).not.toContain('From');
    const article = extractXFromDocument('https://x.com/alice/status/400', 'Alice / X', doc)!;
    expect(article.markdown).toContain('> **[Fullfold — 本地优先的网页剪藏](https://github.com)**');
    expect(article.markdown).not.toContain('From github.com');
  });
});

describe('X 真实缺陷回归（去隐私合成）', () => {
  it('页面机器翻译注入的译文节点绝不混进正文 Markdown 与文本', () => {
    const doc = parse(`
      <main data-testid="primaryColumn">
        <article data-testid="tweet">
          <div data-testid="Tweet-User-Avatar">
            <img src="https://pbs.twimg.com/profile_images/1/alice_normal.jpg" alt="">
          </div>
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/5001"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
          <div data-testid="tweetText"><span>Original English post.</span><a href="https://t.co/abc"><span>https://</span>example.com</a><font class="notranslate immersive-translate-target-wrapper" lang="zh-CN"><br><font class="notranslate immersive-translate-target-inner" data-immersive-translate-translation-element-mark="1">机器译文重复段落 <a href="https://t.co/abc">https://example.com</a></font></font></div>
          <div data-testid="tweetPhoto">
            <img src="https://pbs.twimg.com/media/PicOne?format=jpg&amp;name=small" alt="图一">
          </div>
        </article>
      </main>`);
    const article = extractXFromDocument('https://x.com/alice/status/5001', 'Alice on X', doc)!;
    expect(article.markdown).toContain('Original English post.');
    expect(article.markdown).toContain('![图一](https://pbs.twimg.com/media/PicOne?format=jpg&name=orig)');
    expect(article.markdown).not.toContain('机器译文');
    expect(article.markdown).not.toContain('重复段落');
    expect(article.text).not.toContain('机器译文');
    expect(article.inlineImages).toEqual(['https://pbs.twimg.com/media/PicOne?format=jpg&name=orig']);
  });

  it('大图外链卡片描述只在媒体 aria-label / img alt 时也能提取，作者头像独立给出', () => {
    const doc = parse(`
      <article data-testid="tweet">
        <div data-testid="Tweet-User-Avatar">
          <img src="https://pbs.twimg.com/profile_images/2/alice_normal.jpg" alt="">
        </div>
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/5002"><time datetime="2026-12-20T01:00:00Z">刚刚</time></a>
        <div data-testid="tweetText">推荐一个本地文献工具。</div>
        <div data-testid="card.wrapper">
          <div data-testid="card.layoutLarge.media">
            <a href="https://papers.example.com/tool" rel="noopener" aria-label="Example title. Example description." role="link">
              <img src="https://pbs.twimg.com/card_img/123/cover?format=jpg&amp;name=small" alt="Example title. Example description.">
            </a>
            <div><span>Example title.</span></div>
          </div>
        </div>
      </article>`);
    const tweet = parseXTweet(doc.querySelector('article')!, 'https://x.com/alice/status/5002')!;
    expect(tweet.card).toMatchObject({
      url: 'https://papers.example.com/tool',
      domain: 'papers.example.com',
      title: 'Example title.',
      description: 'Example description.',
      image: 'https://pbs.twimg.com/card_img/123/cover?format=jpg&name=orig',
    });
    expect(tweet.avatarUrl).toBe('https://pbs.twimg.com/profile_images/2/alice_400x400.jpg');
    const article = extractXFromDocument('https://x.com/alice/status/5002', 'Alice on X', doc)!;
    expect(article.markdown).toContain('> Example description.');
    expect(article.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/2/alice_400x400.jpg');
  });
});

/* ================================================================== */
/* 新版 X xds-layout（无 data-testid / xds aria-labelledby / focal 无 role） */
/* ================================================================== */

function localIso(year: number, month: number, day: number, hour: number, minute: number): string {
  return new Date(year, month - 1, day, hour, minute, 0, 0).toISOString();
}

function newTimelineTweet(options: {
  prefix: string;
  id: string;
  handle?: string;
  name?: string;
  textHtml: string;
  timeText: string;
  extra?: string;
  withAvatar?: boolean;
  replyText?: string;
}): string {
  const handle = options.handle ?? 'alice';
  const name = options.name ?? 'Alice';
  const replyText = options.replyText ?? 'Replying to @bob';
  const avatar = options.withAvatar === false
    ? ''
    : `<a href="/${handle}"><img src="https://pbs.twimg.com/profile_images/9/${handle}_new.jpg" alt=""></a>`;
  return `
    <div role="article" aria-labelledby="id__${options.prefix}-promoted id__${options.prefix}-social id__${options.prefix}-author id__${options.prefix}-time id__${options.prefix}-tombstone id__${options.prefix}-reply id__${options.prefix}-text id__${options.prefix}-attachments id__${options.prefix}-exclusivity id__${options.prefix}-counts">
      <div id="id__${options.prefix}-promoted">Promoted</div>
      <div id="id__${options.prefix}-social">Bob liked this</div>
      <article role="none">
        <div id="id__${options.prefix}-author">
          ${avatar}
          <a href="/${handle}"><span>${name}</span></a>
          <a href="/${handle}"><span>@${handle}</span></a>
          <button aria-label="Follow @${handle}"><span>Follow</span></button>
        </div>
        <a id="id__${options.prefix}-time" href="/${handle}/status/${options.id}">${options.timeText}</a>
        <div id="id__${options.prefix}-reply">${replyText}</div>
        <div id="id__${options.prefix}-text"><span class="css-146c3p1 r-1nao33i max-w-full text-[length:inherit]">${options.textHtml}</span></div>
        <div id="id__${options.prefix}-attachments">${options.extra ?? ''}</div>
        <div id="id__${options.prefix}-exclusivity"></div>
        <div id="id__${options.prefix}-counts">
          <span>12</span><span>3</span><span>45</span>
          <button data-testid="like" aria-label="45 Likes. Like">Like</button>
        </div>
      </article>
    </div>`;
}

describe('新版 X DOM：aria-labelledby 与 xds-layout', () => {
  const doc = parse(`
    <header role="banner"><span>X</span></header>
    <main>
      <div class="css-175oi2r max-w-[var(--x-timeline-max-width,600px)]">
        <section role="region" aria-labelledby="accessible-list-0">
          <h1 id="accessible-list-0" class="sr-only">Conversation</h1>
          ${newTimelineTweet({
            prefix: 't1',
            id: '2001',
            timeText: '1:47 PM · Dec 20, 2026',
            textHtml:
              'New layout body with <a href="https://example.com/post">example.com/post</a>, ' +
              '<a href="/bob">@bob</a>, <a href="/search?q=%23rust">#rust</a> 😀<br>second line',
            extra: `
              <img src="https://pbs.twimg.com/media/NewA?format=jpg&amp;name=large" alt="图A">
              <img src="https://abs.twimg.com/emoji/v2/svg/1f600.svg" alt="😀">
              <img src="https://pbs.twimg.com/media/NewB?format=png&amp;name=large" alt="图B">`,
          })}
        </section>
      </div>
      <aside aria-label="推荐">
        ${newTimelineTweet({
          prefix: 'side',
          id: '2999',
          handle: 'carol',
          name: 'Carol',
          timeText: '2:00 PM · Dec 20, 2026',
          textHtml: '侧栏推荐推文不应被扫入',
        })}
      </aside>
    </main>`);

  it('主栏容器与侧栏严格隔离，aria-labelledby 语义区正确映射', () => {
    const root = xTweetRoot(doc);
    expect(root).not.toBe(doc.querySelector('main'));
    expect(root.textContent).not.toContain('侧栏推荐推文');
    const articles = xTweetArticles(doc);
    expect(articles).toHaveLength(1);
    expect(hasXContent(doc)).toBe(true);
    expect(detectXPageKind(doc, 'https://x.com/alice/status/2001')).toBe('post');
  });

  it('作者、头像、时间、正文、配图与 statusId 完整提取，互动/推广/回复噪音不混入', () => {
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/2001')!;
    expect(tweet.id).toBe('2001');
    expect(tweet.displayName).toBe('Alice');
    expect(tweet.handle).toBe('@alice');
    expect(tweet.avatarUrl).toBe('https://pbs.twimg.com/profile_images/9/alice_new.jpg');
    expect(tweet.publishedAt).toBe(localIso(2026, 12, 20, 13, 47));
    expect(tweet.text).toContain('New layout body with');
    expect(tweet.text).toContain('[example.com/post](https://example.com/post)');
    expect(tweet.text).toContain('[@bob](https://x.com/bob)');
    expect(tweet.text).toContain('[#rust](https://x.com/search?q=%23rust)');
    expect(tweet.text).toContain('😀');
    expect(tweet.text).toContain('\nsecond line');
    for (const noise of ['Promoted', 'Bob liked this', 'Replying to @bob', 'Follow', 'Like', '12', '45']) {
      expect(tweet.text).not.toContain(noise);
    }
    expect(tweet.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/NewA?format=jpg&name=orig',
      'https://pbs.twimg.com/media/NewB?format=png&name=orig',
    ]);

    const article = extractXFromDocument('https://x.com/alice/status/2001', 'Alice on X', doc)!;
    expect(article.author).toBe('Alice (@alice)');
    expect(article.published_at).toBe(localIso(2026, 12, 20, 13, 47));
    expect(article.inlineImages).toEqual([
      'https://pbs.twimg.com/media/NewA?format=jpg&name=orig',
      'https://pbs.twimg.com/media/NewB?format=png&name=orig',
    ]);
    expect(article.authorAvatarUrl).toBe('https://pbs.twimg.com/profile_images/9/alice_new.jpg');
    expect(article.markdown).not.toContain('侧栏推荐推文');
    expect(article.markdown).not.toContain('Replying to @bob');
    expect(article.markdown).not.toContain('Bob liked this');
  });

  it('中文时间与无 <time> 的时间链接都能解析；无法解析时回退 null', () => {
    expect(parseXDisplayTime('1:47 PM · Dec 20, 2026')).toBe(localIso(2026, 12, 20, 13, 47));
    expect(parseXDisplayTime('2026年12月20日 下午1:47')).toBe(localIso(2026, 12, 20, 13, 47));
    expect(parseXDisplayTime('2026年12月20日 上午9:05')).toBe(localIso(2026, 12, 20, 9, 5));
    expect(parseXDisplayTime('20 Dec 2026 · 13:47')).toBe(localIso(2026, 12, 20, 13, 47));
    expect(parseXDisplayTime('2026-12-20T09:12:33.000Z')).toBe('2026-12-20T09:12:33.000Z');
    expect(parseXDisplayTime('3h')).toBeNull();
    expect(parseXDisplayTime('')).toBeNull();
  });
});

describe('新版 X DOM：详情页 focal（无 role=article）与长串/引用/视频', () => {
  const focalDoc = parse(`
    <main>
      <div class="max-w-[var(--x-timeline-max-width,600px)]">
        <div data-navigation-stop>
          <article>
            <div class="author-header">
              <div><img src="https://pbs.twimg.com/profile_images/2/alice_focal.jpg" alt=""></div>
              <div><span>Alice</span><span>@alice</span></div>
              <button>Follow</button>
            </div>
            <div><span class="css-g5y9jx max-w-full text-[length:inherit]">Focal body: <strong>OS</strong> news <a href="https://example.com/a">https://example.com/a</a> 🎉<br>next line</span></div>
            <div>
              <img src="https://pbs.twimg.com/media/FocalA?format=jpg&amp;name=large" alt="主图A">
              <video src="https://video.twimg.com/ext_tw_video/9/pu/vid/f.mp4" poster="https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/f.jpg"></video>
            </div>
            <div role="link" tabindex="0">
              <div>
                <img src="https://pbs.twimg.com/profile_images/3/bob_quote.jpg" alt="">
                <span>Bob</span><span>@bob</span>
              </div>
              <a href="/bob/status/3000">8:00 AM · Dec 19, 2026</a>
              <div><span class="max-w-full text-[length:inherit]">Quoted body text</span></div>
              <img src="https://pbs.twimg.com/media/QuoteA?format=jpg&amp;name=large" alt="引用图">
            </div>
            <div>
              <a href="/alice/status/3001">1:47 PM · Dec 20, 2026</a>
              <button aria-label="Show translation"><span>Show translation</span></button>
            </div>
            <div data-testid="counts"><span>99</span><button data-testid="like">Like</button></div>
            <h1 class="sr-only">Focal body: OS news https://example.com/a 🎉 next line</h1>
          </article>
        </div>
        ${newTimelineTweet({
          prefix: 'r2',
          id: '3002',
          textHtml: '同作者续帖 second part',
          timeText: '1:48 PM · Dec 20, 2026',
          replyText: 'Replying to @alice',
          extra: '<img src="https://pbs.twimg.com/media/Reply2?format=jpg&amp;name=large" alt="续帖图">',
        })}
        ${newTimelineTweet({
          prefix: 'r3',
          id: '3003',
          handle: 'bob',
          name: 'Bob',
          textHtml: '网友回复不应进入长串',
          timeText: '1:49 PM · Dec 20, 2026',
        })}
      </div>
      <aside>${newTimelineTweet({
        prefix: 'rec',
        id: '3009',
        handle: 'carol',
        name: 'Carol',
        textHtml: '侧栏推荐不进入正文',
        timeText: '2:00 PM · Dec 20, 2026',
      })}</aside>
    </main>`);

  it('focal 无 role 主帖被定位，作者/头像/正文/时间/视频/引用归属正确', () => {
    const articles = xTweetArticles(focalDoc);
    expect(articles).toHaveLength(3);
    expect(articles.some((article) => article.hasAttribute('data-navigation-stop'))).toBe(true);
    const tweet = parseXTweet(articles[0]!, 'https://x.com/alice/status/3001')!;
    expect(tweet.id).toBe('3001');
    expect(tweet.displayName).toBe('Alice');
    expect(tweet.handle).toBe('@alice');
    expect(tweet.avatarUrl).toBe('https://pbs.twimg.com/profile_images/2/alice_focal.jpg');
    expect(tweet.publishedAt).toBe(localIso(2026, 12, 20, 13, 47));
    expect(tweet.text).toContain('Focal body: **OS** news');
    expect(tweet.text).toContain('[https://example.com/a](https://example.com/a)');
    expect(tweet.text).not.toContain('Quoted body text');
    expect(tweet.text).not.toContain('Show translation');
    expect(tweet.text).not.toContain('99');
    expect(tweet.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/FocalA?format=jpg&name=orig',
    ]);
    expect(tweet.videos).toHaveLength(1);
    expect(tweet.videos[0]).toMatchObject({
      mediaUrl: 'https://video.twimg.com/ext_tw_video/9/pu/vid/f.mp4',
      posterUrl: 'https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/f.jpg',
      tweetUrl: 'https://x.com/alice/status/3001',
    });
    expect(tweet.quote).toMatchObject({
      author: 'Bob (@bob)',
      text: 'Quoted body text',
      url: 'https://x.com/bob/status/3000',
      publishedAt: localIso(2026, 12, 19, 8, 0),
    });
    expect(tweet.quote?.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/QuoteA?format=jpg&name=orig',
    ]);
  });

  it('长串只收 focal + 同作者续帖，他人回复/侧栏/引用正文不混入；快照去噪并保留配图', async () => {
    const article = extractXFromDocument('https://x.com/alice/status/3001', 'Alice on X', focalDoc)!;
    expect(article.xMeta).toMatchObject({ kind: 'thread', count: 2, truncated: false, handle: '@alice' });
    expect(article.markdown).toContain('**1 / 2**');
    expect(article.markdown).toContain('**2 / 2**');
    expect(article.markdown).toContain('Focal body');
    expect(article.markdown).toContain('> **引用 Bob (@bob)**');
    expect(article.markdown).toContain('> Quoted body text');
    expect(article.markdown).toContain('同作者续帖 second part');
    expect(article.markdown).not.toContain('网友回复不应进入长串');
    expect(article.markdown).not.toContain('侧栏推荐不进入正文');
    expect(article.markdown).not.toContain('Show translation');
    expect(article.inlineImages).toContain('https://pbs.twimg.com/media/QuoteA?format=jpg&name=orig');
    expect(article.inlineImages).toContain('https://pbs.twimg.com/media/Reply2?format=jpg&name=orig');
    expect(article.videos?.[0]).toMatchObject({
      pageUrl: 'https://x.com/alice/status/3001',
      poster: 'https://pbs.twimg.com/ext_tw_video_thumb/9/pu/img/f.jpg',
    });

    const slice = captureXTweetSlice(xTweetArticles(focalDoc)[0]!, 'https://x.com/alice/status/3001');
    expect(slice).not.toBeNull();
    expect(slice!.statusId).toBe('3001');
    expect(slice!.html).not.toContain('Show translation');
    expect(slice!.html).not.toContain('data-testid="like"');
    const snapshot = buildXSnapshotDocument(focalDoc, 'https://x.com/alice/status/3001', {
      kind: 'thread',
      slices: [slice!.html],
      title: article.title,
      author: article.author,
      publishedAt: article.published_at,
      sourceUrl: 'https://x.com/alice/status/3001',
    });
    expect(snapshot?.html).toContain('Focal body');
    expect(snapshot?.html).toContain('Quoted body text');
    expect(snapshot?.html).not.toContain('alice_focal.jpg');
    expect(snapshot?.html).not.toContain('Show translation');
  });

  it('正文 span 缺失时才用 h1.sr-only 兜底，避免重复正文或纯朗读标签污染', () => {
    const fallbackDoc = parse(`
      <main>
        <div data-navigation-stop>
          <article>
            <div><img src="https://pbs.twimg.com/profile_images/5/alice_fallback.jpg" alt=""><span>Alice</span><span>@alice</span></div>
            <a href="/alice/status/5001">2:30 PM · Dec 20, 2026</a>
            <h1 class="sr-only">Fallback spoken-only body text</h1>
          </article>
        </div>
      </main>`);
    const fallback = parseXTweet(xTweetArticles(fallbackDoc)[0]!, 'https://x.com/alice/status/5001')!;
    expect(fallback.text).toContain('Fallback spoken-only body text');
    expect(fallback.displayName).toBe('Alice');
    expect(fallback.handle).toBe('@alice');
    const article = extractXFromDocument('https://x.com/alice/status/5001', 'Alice on X', fallbackDoc)!;
    expect(article.markdown.split('Fallback spoken-only body text')).toHaveLength(2);

    const withBodyDoc = parse(`
      <main>
        <div data-navigation-stop>
          <article>
            <div><span>Alice</span><span>@alice</span></div>
            <a href="/alice/status/5002">2:30 PM · Dec 20, 2026</a>
            <div><span class="max-w-full text-[length:inherit]">Real visible body text</span></div>
            <h1 class="sr-only">Real visible body text</h1>
          </article>
        </div>
      </main>`);
    const articleWithBody = extractXFromDocument('https://x.com/alice/status/5002', 'Alice on X', withBodyDoc)!;
    expect(articleWithBody.markdown.split('Real visible body text')).toHaveLength(2);
  });

  it('无主栏 class 时回退 main 并仍然排除 aside 推荐', () => {
    const docNoClass = parse(`
      <main>
        ${newTimelineTweet({ prefix: 'm1', id: '6001', timeText: '1:47 PM · Dec 20, 2026', textHtml: '主栏正文' })}
        <aside>${newTimelineTweet({ prefix: 'm2', id: '6002', handle: 'bob', name: 'Bob', timeText: '1:47 PM · Dec 20, 2026', textHtml: '侧栏推荐正文' })}</aside>
      </main>`);
    expect(xTweetRoot(docNoClass)).toBe(docNoClass.querySelector('main'));
    expect(xTweetArticles(docNoClass)).toHaveLength(1);
    const article = extractXFromDocument('https://x.com/alice/status/6001', 'Alice on X', docNoClass)!;
    expect(article.markdown).toContain('主栏正文');
    expect(article.markdown).not.toContain('侧栏推荐正文');
  });
});

describe('新版 X DOM：外链卡片、GIF 与无 <time> 的中文时间', () => {
  const cardDoc = parse(`
    <main>
      ${newTimelineTweet({
        prefix: 'card',
        id: '4001',
        timeText: '2026年12月20日 下午1:47',
        textHtml: '看这个新项目',
        extra: `
          <a href="https://t.co/CardShort" aria-label="example.com Card title. Card description.">
            <img src="https://pbs.twimg.com/card_img/55/cover?format=jpg&amp;name=small" alt="">
            <span>From example.com</span>
            <span>example.com</span>
            <span>Card title</span>
            <span>Card description</span>
          </a>`,
      })}
    </main>`);

  it('新版 span 卡片提取域名/标题/描述/封面，卡片封面不重复进正文图集', () => {
    const tweet = parseXTweet(xTweetArticles(cardDoc)[0]!, 'https://x.com/alice/status/4001')!;
    expect(tweet.publishedAt).toBe(localIso(2026, 12, 20, 13, 47));
    expect(tweet.card).toEqual({
      url: 'https://t.co/CardShort',
      domain: 'example.com',
      title: 'Card title',
      description: 'Card description',
      image: 'https://pbs.twimg.com/card_img/55/cover?format=jpg&name=orig',
    });
    expect(tweet.images).toEqual([]);
    const article = extractXFromDocument('https://x.com/alice/status/4001', 'Alice on X', cardDoc)!;
    expect(article.markdown).toContain('> **example.com**');
    expect(article.markdown).toContain('> **[Card title](https://t.co/CardShort)**');
    expect(article.markdown).toContain('> Card description');
    expect(article.inlineImages).toEqual(['https://pbs.twimg.com/card_img/55/cover?format=jpg&name=orig']);
  });

  it('新版 GIF 角标（非 tweet_video 直链）也能标记 isGif', () => {
    const gifDoc = parse(`
      <main>
        ${newTimelineTweet({
          prefix: 'gifbadge',
          id: '4003',
          timeText: '1:47 PM · Dec 20, 2026',
          textHtml: '看这个动图',
          extra: `
            <div>
              <video src="https://video.twimg.com/amplify_video/5/vid/g.mp4" poster="https://pbs.twimg.com/amplify_video_thumb/5/img/g.jpg"></video>
              <span>GIF</span>
            </div>`,
        })}
      </main>`);
    const tweet = parseXTweet(xTweetArticles(gifDoc)[0]!, 'https://x.com/alice/status/4003')!;
    expect(tweet.videos).toHaveLength(1);
    expect(tweet.videos[0]).toMatchObject({
      mediaUrl: 'https://video.twimg.com/amplify_video/5/vid/g.mp4',
      posterUrl: 'https://pbs.twimg.com/amplify_video_thumb/5/img/g.jpg',
      isGif: true,
    });
    expect(tweet.images).toEqual([]);
  });

  it('新版纯 <video> GIF 在无 videoPlayer testid 时仍识别为视频条目不混入配图', () => {
    const gifDoc = parse(`
      <main>
        ${newTimelineTweet({
          prefix: 'gif',
          id: '4002',
          timeText: '1:47 PM · Dec 20, 2026',
          textHtml: '看这个动图',
          extra: `
            <video src="https://video.twimg.com/tweet_video/gif1.mp4" poster="https://pbs.twimg.com/tweet_video_thumb/gif1.jpg"></video>
            <span>GIF</span>`,
        })}
      </main>`);
    const tweet = parseXTweet(xTweetArticles(gifDoc)[0]!, 'https://x.com/alice/status/4002')!;
    expect(tweet.images).toEqual([]);
    expect(tweet.videos).toHaveLength(1);
    expect(tweet.videos[0]).toMatchObject({
      mediaUrl: 'https://video.twimg.com/tweet_video/gif1.mp4',
      posterUrl: 'https://pbs.twimg.com/tweet_video_thumb/gif1.jpg',
      isGif: true,
      tweetUrl: 'https://x.com/alice/status/4002',
    });
    const article = extractXFromDocument('https://x.com/alice/status/4002', 'Alice on X', gifDoc)!;
    expect(article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://pbs.twimg.com/tweet_video_thumb/gif1.jpg"></video>',
    );
    expect(article.videos?.[0]).toMatchObject({ id: 'v1', isGif: true, platform: 'x' });
    expect(article.inlineImages).toEqual([]);
  });
});

describe('新版 X 快照：背景头像与控件清理', () => {
  it('background-image 头像、互动区与 Show translation 不进入快照切片', () => {
    const doc = parse(`
      <main>
        <div role="article" aria-labelledby="id__bg-promoted id__bg-author id__bg-time id__bg-reply id__bg-text id__bg-counts">
          <div id="id__bg-promoted">Promoted</div>
          <article role="none">
            <div id="id__bg-author">
              <div style="background-image:url('https://pbs.twimg.com/profile_images/1/bg_avatar.jpg')"></div>
              <a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a>
            </div>
            <a id="id__bg-time" href="/alice/status/7001">1:47 PM · Dec 20, 2026</a>
            <div id="id__bg-reply">Replying to @bob</div>
            <div id="id__bg-text"><span class="max-w-full text-[length:inherit]">Snapshot body</span></div>
            <button aria-label="Show translation"><span>Show translation</span></button>
            <div id="id__bg-counts"><span>5</span><button data-testid="like">Like</button></div>
          </article>
        </div>
      </main>`);
    const slice = captureXTweetSlice(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/7001')!;
    expect(slice).not.toBeNull();
    expect(slice.html).toContain('Snapshot body');
    expect(slice.html).not.toContain('profile_images');
    expect(slice.html).not.toContain('bg_avatar');
    expect(slice.html).not.toContain('Show translation');
    expect(slice.html).not.toContain('id__bg-counts');
    expect(slice.html).not.toContain('Replying to @bob');
    expect(slice.html).not.toContain('Promoted');
  });
});


/* ================================================================== */
/* 独立复核修复回归：sr-only 不跨推文 / 时间不串主帖 / 时分边界 / 快照去朗读 */
/* ================================================================== */

describe('复核回归：sr-only 兜底只限当前推文自身', () => {
  it('纯图/纯视频推文不被页面 sr-only h1（Conversation 等）或其他推文文本污染', () => {
    const doc = parse(`
      <main>
        <h1 class="sr-only">Conversation</h1>
        <h1 class="sr-only">别条推文的朗读全文不应串台</h1>
        <div role="article" aria-labelledby="id__m-author id__m-time id__m-text id__m-attachments id__m-counts">
          <article role="none">
            <div id="id__m-author"><a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a></div>
            <a id="id__m-time" href="/alice/status/9101">1:47 PM · Dec 20, 2026</a>
            <div id="id__m-text"></div>
            <div id="id__m-attachments"><img src="https://pbs.twimg.com/media/MediaA?format=jpg&amp;name=large" alt="图"></div>
          </article>
        </div>
        <div role="article" aria-labelledby="id__v-author id__v-time id__v-text id__v-attachments">
          <article role="none">
            <div id="id__v-author"><span>Bob</span><span>@bob</span></div>
            <a id="id__v-time" href="/bob/status/9102">1:48 PM · Dec 20, 2026</a>
            <div id="id__v-text"></div>
            <div id="id__v-attachments"><video src="https://video.twimg.com/ext_tw_video/1/pu/vid/a.mp4" poster="https://pbs.twimg.com/ext_tw_video_thumb/1/pu/img/a.jpg"></video></div>
          </article>
        </div>
      </main>`);
    const [imageArticle, videoArticle] = xTweetArticles(doc);
    const imageTweet = parseXTweet(imageArticle!, 'https://x.com/alice/status/9101')!;
    expect(imageTweet.text).toBe('');
    expect(imageTweet.images.map((image) => image.url)).toEqual([
      'https://pbs.twimg.com/media/MediaA?format=jpg&name=orig',
    ]);
    const videoTweet = parseXTweet(videoArticle!, 'https://x.com/bob/status/9102')!;
    expect(videoTweet.text).toBe('');
    expect(videoTweet.videos).toHaveLength(1);

    const article = extractXFromDocument('https://x.com/alice/status/9101', 'Alice / X', doc)!;
    expect(article.markdown).toContain('MediaA');
    expect(article.markdown).not.toContain('Conversation');
    expect(article.markdown).not.toContain('朗读全文');
  });

  it('引用推的 sr-only 只归引用自己；主帖缺正文时不被页面 h1 或引用朗读文本重复填充', () => {
    const doc = parse(`
      <main>
        <div data-navigation-stop>
          <article>
            <div><img src="https://pbs.twimg.com/profile_images/1/alice.jpg" alt=""><span>Alice</span><span>@alice</span></div>
            <div role="link">
              <div><img src="https://pbs.twimg.com/profile_images/2/bob.jpg" alt=""><span>Bob</span><span>@bob</span></div>
              <a href="/bob/status/9200">8:00 AM · Dec 19, 2026</a>
              <div><span class="max-w-full text-[length:inherit]">引用正文</span></div>
              <h1 class="sr-only">引用朗读全文</h1>
            </div>
            <a href="/alice/status/9201">1:47 PM · Dec 20, 2026</a>
          </article>
        </div>
        <h1 class="sr-only">主帖朗读全文不应被页面兜底</h1>
      </main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/9201')!;
    expect(tweet.text).toBe('');
    expect(tweet.quote?.text).toContain('引用正文');
    expect(tweet.quote?.text).not.toContain('引用朗读全文');
    expect(tweet.quote?.text).not.toContain('主帖朗读全文');
    const article = extractXFromDocument('https://x.com/alice/status/9201', 'Alice / X', doc)!;
    expect(article.markdown).toContain('引用正文');
    expect(article.markdown).not.toContain('引用朗读全文');
    expect(article.markdown).not.toContain('主帖朗读全文');
  });
});

describe('复核回归：时间链接只认当前推文自身 status', () => {
  it('长串子帖即使含主帖 status 链接，也取自己的 statusId/时间/URL', () => {
    const doc = parse(`
      <main>
        ${newTimelineTweet({ prefix: 't0', id: '9300', textHtml: '主帖正文', timeText: '1:47 PM · Dec 20, 2026', replyText: '' })}
        <div role="article" aria-labelledby="id__c-author id__c-reply id__c-time id__c-text id__c-counts">
          <article role="none">
            <div id="id__c-author"><a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a></div>
            <div id="id__c-reply">Replying to <a href="/alice/status/9300">@alice</a></div>
            <a id="id__c-time" href="/alice/status/9301">1:48 PM · Dec 20, 2026</a>
            <div id="id__c-text"><span class="max-w-full text-[length:inherit]">续帖正文</span></div>
          </article>
        </div>
      </main>`);
    const child = xTweetArticles(doc)[1]!;
    const childTweet = parseXTweet(child, 'https://x.com/alice/status/9300')!;
    expect(childTweet.id).toBe('9301');
    expect(childTweet.publishedAt).toBe(localIso(2026, 12, 20, 13, 48));
    const article = extractXFromDocument('https://x.com/alice/status/9300', 'Alice / X', doc)!;
    expect(article.xMeta).toMatchObject({ kind: 'thread', count: 2, handle: '@alice' });
    expect(article.markdown).toContain('**1 / 2**');
    expect(article.markdown).toContain('**2 / 2**');
    expect(article.markdown).toContain('续帖正文');
  });

  it('引用推内出现主帖 status 链接时，引用 URL/时间仍取引用自身链接', () => {
    const doc = parse(`
      <main>
        <div data-navigation-stop>
          <article>
            <div><img src="https://pbs.twimg.com/profile_images/1/alice.jpg" alt=""><span>Alice</span><span>@alice</span></div>
            <div><span class="max-w-full text-[length:inherit]">主帖正文</span></div>
            <div role="link">
              <div><img src="https://pbs.twimg.com/profile_images/2/bob.jpg" alt=""><span>Bob</span><span>@bob</span></div>
              <div><span class="max-w-full text-[length:inherit]">引用正文 <a href="/alice/status/9310">https://x.com/alice/status/9310</a></span></div>
              <a href="/bob/status/9399">8:00 AM · Dec 19, 2026</a>
            </div>
            <a href="/alice/status/9310">1:47 PM · Dec 20, 2026</a>
          </article>
        </div>
      </main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/9310')!;
    expect(tweet.id).toBe('9310');
    expect(tweet.publishedAt).toBe(localIso(2026, 12, 20, 13, 47));
    expect(tweet.quote?.url).toBe('https://x.com/bob/status/9399');
    expect(tweet.quote?.publishedAt).toBe(localIso(2026, 12, 19, 8, 0));
    const article = extractXFromDocument('https://x.com/alice/status/9310', 'Alice / X', doc)!;
    expect(article.markdown).toContain('[查看原帖](https://x.com/bob/status/9399)');
    expect(article.markdown).not.toContain('[查看原帖](https://x.com/alice/status/9310)');
  });
});

describe('复核回归：时间格式边界（日/韩/中 12 小时制与无年份/非法文本）', () => {
  it('上午/下午/午前/午後/오전/오후 的 12 点边界都正确，非法文本与无年份返回 null', () => {
    expect(parseXDisplayTime('2026年12月20日 上午12:15')).toBe(localIso(2026, 12, 20, 0, 15));
    expect(parseXDisplayTime('2026年12月20日 下午12:15')).toBe(localIso(2026, 12, 20, 12, 15));
    expect(parseXDisplayTime('2026年12月20日 午前12:15')).toBe(localIso(2026, 12, 20, 0, 15));
    expect(parseXDisplayTime('2026年12月20日 午後12:15')).toBe(localIso(2026, 12, 20, 12, 15));
    expect(parseXDisplayTime('2026年12月20日 午後1:47')).toBe(localIso(2026, 12, 20, 13, 47));
    expect(parseXDisplayTime('오후 1:47 · 2026년 12월 20일')).toBe(localIso(2026, 12, 20, 13, 47));
    expect(parseXDisplayTime('2026년 12월 20일 오전 12:15')).toBe(localIso(2026, 12, 20, 0, 15));
    expect(parseXDisplayTime('2026년 12월 20일 오후 12:15')).toBe(localIso(2026, 12, 20, 12, 15));
    expect(parseXDisplayTime('2026년 12월 20일 오후 11:59')).toBe(localIso(2026, 12, 20, 23, 59));
    expect(parseXDisplayTime('2026年12月20日 下午13:47')).toBeNull();
    expect(parseXDisplayTime('25:00 PM')).toBeNull();
    expect(parseXDisplayTime('12月20日')).toBeNull();
    expect(parseXDisplayTime('12月20日 下午1:47')).toBeNull();
    expect(parseXDisplayTime('Dec 20')).toBeNull();
    expect(parseXDisplayTime('2026년 12월 20일')).not.toBeNull();
    expect(parseXDisplayTime('2026年2月30日')).toBeNull();
    expect(parseXDisplayTime('2026-02-30')).toBeNull();
    expect(parseXDisplayTime('2026年13月1日')).toBeNull();
    expect(parseXDisplayTime('2026-12-20T25:00:00Z')).toBeNull();
  });
});

describe('复核回归：快照移除朗读标题与长文章切片回退', () => {
  it('快照切片移除 h1.sr-only，且仅有 longformRichTextComponent 时保住外层 article 标题与封面', () => {
    const tweetDoc = parse(`
      <main>
        <div role="article" aria-labelledby="id__s-author id__s-time id__s-text id__s-counts">
          <article role="none">
            <div id="id__s-author"><a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a></div>
            <a id="id__s-time" href="/alice/status/9401">1:47 PM · Dec 20, 2026</a>
            <div id="id__s-text"><span class="max-w-full text-[length:inherit]">真实正文</span></div>
            <h1 class="sr-only">真实正文 朗读重复一遍</h1>
          </article>
        </div>
      </main>`);
    const slice = captureXTweetSlice(xTweetArticles(tweetDoc)[0]!, 'https://x.com/alice/status/9401')!;
    expect(slice.html).toContain('真实正文');
    expect(slice.html).not.toContain('sr-only');
    expect(slice.html).not.toContain('朗读重复一遍');

    const articleDoc = parse(`
      <article data-testid="tweet">
        <h1 data-testid="twitter-article-title">外层文章标题</h1>
        <img src="https://pbs.twimg.com/media/CoverOnly?format=jpg&amp;name=small" alt="封面">
        <div data-testid="longformRichTextComponent">
          <h1 class="sr-only">朗读全文不应留在快照</h1>
          <div data-block="true"><p>长文第一段</p></div>
        </div>
      </article>`);
    const articleSlice = captureXArticleSlice(articleDoc, 'https://x.com/alice/article/77');
    expect(articleSlice).not.toBeNull();
    expect(articleSlice).toContain('外层文章标题');
    expect(articleSlice).toContain('CoverOnly');
    expect(articleSlice).toContain('长文第一段');
    expect(articleSlice).not.toContain('sr-only');
    expect(articleSlice).not.toContain('朗读全文不应留在快照');
  });
});

describe('复核回归：长文章识别收紧与 CSS 背景图头像', () => {
  it('普通新版推文不会误判为长文章，新版长文结构或文章路径才命中', () => {
    const tweetDoc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div role="article" aria-labelledby="id__n-author id__n-time id__n-text">
            <article role="none">
              <div id="id__n-author"><a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a></div>
              <a id="id__n-time" href="/alice/status/9001">1:47 PM · Dec 20, 2026</a>
              <div id="id__n-text"><span class="max-w-full text-[length:inherit]">普通推文，不是长文章</span></div>
              <h1 class="sr-only">朗读重复</h1>
            </article>
          </div>
        </div>
      </main>`);
    expect(isXArticleDocument(tweetDoc)).toBe(false);
    expect(parseXArticle(tweetDoc, 'https://x.com/alice/status/9001')).toBeNull();
    expect(detectXPageKind(tweetDoc, 'https://x.com/alice/status/9001')).toBe('post');

    const structuredDoc = parse(`
      <main>
        <div class="longformRichTextComponent">
          <h1>新版长文标题</h1>
          <p>新版长文第一段</p>
          <div data-block="true"><p>新版长文第二段</p></div>
        </div>
      </main>`);
    expect(isXArticleDocument(structuredDoc)).toBe(true);
    const structured = parseXArticle(structuredDoc, 'https://x.com/alice/status/9001')!;
    expect(structured.title).toBe('新版长文标题');
    expect(structured.markdown).toContain('新版长文第一段');
    expect(structured.markdown).toContain('新版长文第二段');
    expect(detectXPageKind(structuredDoc, 'https://x.com/alice/status/9001')).toBe('article');

    const pathDoc = parse('<main><article><h1>路径长文</h1><p>路径正文</p></article></main>');
    expect(parseXArticle(pathDoc, 'https://x.com/alice/article/9002')).not.toBeNull();
    expect(detectXPageKind(pathDoc, 'https://x.com/alice/article/9002')).toBe('article');
  });

  it('新版 div background-image 头像可用于主帖头像与引用作者识别', () => {
    const doc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div data-navigation-stop>
            <article>
              <div id="id__bg-author">
                <div style="background-image: url(&quot;https://pbs.twimg.com/profile_images/31/alice_bg.jpg&quot;)"></div>
                <a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a>
              </div>
              <a id="id__bg-time" href="/alice/status/9003">1:47 PM · Dec 20, 2026</a>
              <div id="id__bg-text"><span class="max-w-full text-[length:inherit]">主帖正文</span></div>
              <div role="link">
                <div class="quote-author">
                  <div style="background-image: url('https://pbs.twimg.com/profile_images/32/bob_bg.jpg')"></div>
                  <span>Bob</span><span>@bob</span>
                </div>
                <a href="/bob/status/9004">8:00 AM · Dec 19, 2026</a>
                <div><span class="max-w-full text-[length:inherit]">引用正文</span></div>
              </div>
            </article>
          </div>
        </div>
      </main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/9003')!;
    expect(tweet.avatarUrl).toBe('https://pbs.twimg.com/profile_images/31/alice_bg.jpg');
    expect(tweet.quote).not.toBeNull();
    expect(tweet.quote?.author).toBe('Bob (@bob)');
    expect(tweet.quote?.text).toContain('引用正文');
    expect(tweet.quote?.url).toBe('https://x.com/bob/status/9004');
  });
});

describe('X 剪藏：回复区与推荐卡片不得误判为引用推文', () => {
  it('新 xds 详情页把当前账号回复框挂在主帖容器内时，不产生伪引用块', () => {
    const doc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div role="article" aria-labelledby="id__m-author id__m-time id__m-reply id__m-text id__m-counts">
            <article role="none">
              <div id="id__m-author">
                <a href="/alp"><img src="https://pbs.twimg.com/profile_images/11/alp.jpg" alt=""></a>
                <a href="/alp"><span>Alp</span></a><a href="/alp"><span>@alp</span></a>
              </div>
              <a id="id__m-time" href="/alp/status/4101">1:47 PM · Dec 20, 2026</a>
              <div id="id__m-reply"></div>
              <div id="id__m-text"><span class="max-w-full text-[length:inherit]">SOOTY Windows 版即将上线，专业的灵感集合地。</span></div>
              <div><img src="https://pbs.twimg.com/media/SootyBanner?format=jpg&amp;name=large" alt=""></div>
            </article>
            <div data-testid="inline_reply_composer">
              <a href="/viewer"><img src="https://pbs.twimg.com/profile_images/12/viewer.jpg" alt=""></a>
              <div role="link">
                <div id="id__r-author"><a href="/viewer"><span>Viewer</span></a><a href="/viewer"><span>@viewer</span></a></div>
                <div id="id__r-reply">回复 <a href="/alp"><span class="max-w-full text-[length:inherit]">@alp</span></a></div>
                <div data-testid="tweetTextarea_0" role="textbox" contenteditable="true" aria-label="Post your reply"></div>
                <button data-testid="tweetButtonInline">回复</button>
              </div>
            </div>
          </div>
        </div>
      </main>`);
    const articles = xTweetArticles(doc);
    expect(articles.length).toBeGreaterThan(0);
    const tweet = parseXTweet(articles[0]!, 'https://x.com/alp/status/4101')!;
    expect(tweet.handle).toBe('@alp');
    expect(tweet.displayName).toBe('Alp');
    expect(tweet.quote).toBeNull();
    expect(tweet.text).toContain('SOOTY Windows 版即将上线');
    const article = extractXFromDocument('https://x.com/alp/status/4101', 'Alp / X', doc)!;
    expect(article.markdown).not.toContain('> **引用');
    expect(article.markdown).not.toContain('@viewer');
    expect(article.markdown).not.toContain('Post your reply');
  });

  it('英文界面下回复框（含 Replying to / Post your reply）与推荐账号卡片都不冒充引用', () => {
    const doc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div data-navigation-stop>
            <article>
              <div class="author-row">
                <img src="https://pbs.twimg.com/profile_images/21/alice_en.jpg" alt="">
                <span>Alice</span><span>@alice</span>
              </div>
              <a href="/alice/status/4201">1:47 PM · Dec 20, 2026</a>
              <div><span class="max-w-full text-[length:inherit]">Launch day thread, first post.</span></div>
              <div role="link" class="reply-box">
                <div><img src="https://pbs.twimg.com/profile_images/22/viewer_en.jpg" alt=""><span>Viewer</span><span>@viewer</span></div>
                <div class="reply-hint">Replying to <a href="/alice"><span class="max-w-full text-[length:inherit]">@alice</span></a></div>
                <div><span class="max-w-full text-[length:inherit]">Post your reply</span></div>
                <div contenteditable="true" role="textbox" aria-placeholder="Post your reply"></div>
              </div>
              <div data-testid="placementTracking">
                <div data-testid="UserCell">
                  <a href="/viewer"><img src="https://pbs.twimg.com/profile_images/22/viewer_en.jpg" alt=""></a>
                  <div><span>Viewer</span><span>@viewer</span><span class="max-w-full text-[length:inherit]">Suggested for you</span></div>
                </div>
              </div>
            </article>
          </div>
        </div>
      </main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/4201')!;
    expect(tweet.handle).toBe('@alice');
    expect(tweet.quote).toBeNull();
    expect(tweet.text).toBe('Launch day thread, first post.');
    const article = extractXFromDocument('https://x.com/alice/status/4201', 'Alice / X', doc)!;
    expect(article.markdown).toContain('Launch day thread, first post.');
    expect(article.markdown).not.toContain('> **引用');
    expect(article.markdown).not.toContain('@viewer');
    expect(article.markdown).not.toContain('Post your reply');
    expect(article.markdown).not.toContain('Suggested for you');
  });

  it('同一容器里有回复框与推荐卡片时，真实引用仍完整识别且只归属引用作者', () => {
    const doc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div data-navigation-stop>
            <article>
              <div class="author-row">
                <img src="https://pbs.twimg.com/profile_images/31/alice.jpg" alt="">
                <span>Alice</span><span>@alice</span>
              </div>
              <a href="/alice/status/4301">1:47 PM · Dec 20, 2026</a>
              <div><span class="max-w-full text-[length:inherit]">主帖正文，旁边是真实引用。</span></div>
              <div role="link" class="reply-box">
                <div><img src="https://pbs.twimg.com/profile_images/33/viewer.jpg" alt=""><span>Viewer</span><span>@viewer</span></div>
                <div id="id__reply-hint">回复 <a href="/alice"><span class="max-w-full text-[length:inherit]">@alice</span></a></div>
                <div data-testid="tweetTextarea_0" role="textbox" contenteditable="true" aria-label="Post your reply"></div>
              </div>
              <div role="link" data-testid="quoteTweet">
                <div><img src="https://pbs.twimg.com/profile_images/32/bob.jpg" alt=""><span>Bob</span><span>@bob</span></div>
                <a href="/bob/status/4399">8:00 AM · Dec 19, 2026</a>
                <div><span class="max-w-full text-[length:inherit]">真正被引用的正文。</span></div>
                <img src="https://pbs.twimg.com/media/RealQuote?format=jpg&amp;name=large" alt="引用配图">
              </div>
            </article>
          </div>
        </div>
      </main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/4301')!;
    expect(tweet.quote).toMatchObject({
      author: 'Bob (@bob)',
      text: '真正被引用的正文。',
      url: 'https://x.com/bob/status/4399',
    });
    expect(tweet.text).toContain('主帖正文，旁边是真实引用。');
    expect(tweet.text).not.toContain('@viewer');
    const article = extractXFromDocument('https://x.com/alice/status/4301', 'Alice / X', doc)!;
    expect(article.markdown).toContain('> **引用 Bob (@bob)**');
    expect(article.markdown).toContain('> 真正被引用的正文。');
    expect(article.markdown).not.toContain('@viewer');
    expect(article.markdown.match(/引用 Bob/g)).toHaveLength(1);
  });

  it('article 嵌套的引用结构在回复框噪声存在时仍识别；移动端 data-testid 变体同样成立', () => {
    const desktopDoc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <article data-testid="tweet" role="article">
            <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
            <a href="/alice/status/4401"><time datetime="2026-12-20T05:47:00Z">12月20日</time></a>
            <div data-testid="tweetText">主帖正文</div>
            <article data-testid="tweet" role="article">
              <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
              <a href="/bob/status/4499"><time datetime="2026-12-19T00:00:00Z">12月19日</time></a>
              <div data-testid="tweetText">嵌套引用正文</div>
            </article>
            <div data-testid="inline_reply_composer">
              <a href="/viewer"><img src="https://pbs.twimg.com/profile_images/41/viewer.jpg" alt=""></a>
              <div role="link">
                <div id="id__mob-author"><a href="/viewer"><span>Viewer</span><span>@viewer</span></a></div>
                <div id="id__mob-reply"><span class="max-w-full text-[length:inherit]">@alice</span></div>
                <div contenteditable="true" role="textbox" aria-label="发布回复"></div>
              </div>
            </div>
          </article>
        </div>
      </main>`);
    const desktop = parseXTweet(xTweetArticles(desktopDoc)[0]!, 'https://x.com/alice/status/4401')!;
    expect(desktop.text).toBe('主帖正文');
    expect(desktop.quote).toMatchObject({ author: 'Bob (@bob)', text: '嵌套引用正文' });

    const mobileDoc = parse(`
      <main data-testid="primaryColumn">
        <article data-testid="tweet" role="article">
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/4501"><time datetime="2026-12-20T05:47:00Z">12月20日</time></a>
          <div data-testid="tweetText">移动端主帖正文</div>
          <div data-testid="quoteTweet" role="link">
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span></div>
            <a href="/bob/status/4599"><time datetime="2026-12-19T00:00:00Z">12月19日</time></a>
            <div data-testid="tweetText">移动端引用正文</div>
          </div>
          <div data-testid="inline_reply_composer">
            <div role="link">
              <div id="id__mb-author"><a href="/viewer"><span>Viewer</span><span>@viewer</span></a></div>
              <div><span class="max-w-full text-[length:inherit]">回复 @alice</span></div>
              <div role="textbox" contenteditable="true"></div>
            </div>
          </div>
        </article>
      </main>`);
    const mobile = parseXTweet(xTweetArticles(mobileDoc)[0]!, 'https://x.com/alice/status/4501')!;
    expect(mobile.handle).toBe('@alice');
    expect(mobile.text).toBe('移动端主帖正文');
    expect(mobile.quote).toMatchObject({ author: 'Bob (@bob)', text: '移动端引用正文' });
    expect(mobile.quote?.text).not.toContain('Viewer');
  });
});

describe('复核回归：X 新版 focal / 回复完整标题、日期与快照一致', () => {
  function snowflake(statusIdTimeIso: string): string {
    const ms = BigInt(Date.parse(statusIdTimeIso)) - 1288834974657n;
    return ((ms << 22n) + 12345n).toString();
  }
  const fullReplyText =
    'It seem Duet build with native Swift and Webview instead of Electron like Claude Desktop, ' +
    'it just slow and buggy, even some text render blurry. Claude Desktop just so good, ' +
    'is this because of Electron or something else entirely ?';
  const mainId = snowflake('2026-12-11T09:34:05.000Z');
  const replyId = snowflake('2026-12-11T09:44:17.899Z');

  it('页面无年份的 12月11日 按推文 Snowflake 年份补全，英文 Dec 11 同样稳健', () => {
    expect(parseXDisplayTime('12月11日')).toBeNull();
    expect(parseXDisplayTime('12月11日', { referenceYear: 2026 })).toBe('2026-12-11');
    expect(parseXDisplayTime('Dec 11', { referenceYear: 2026 })).toBe('2026-12-11');
    expect(parseXDisplayTime('11 Dec', { referenceYear: 2026 })).toBe('2026-12-11');
    expect(parseXDisplayTime('2026年12月11日')).toBe('2026-12-11');
    const doc = parse(`
      <main><div class="max-w-[var(--x-timeline-max-width,600px)]">
        ${newTimelineTweet({
          prefix: 'older',
          id: snowflake('2025-03-05T12:00:00.000Z'),
          textHtml: '旧年份回复正文',
          timeText: '3月5日',
          replyText: 'Replying to @alice',
        })}
      </div></main>`);
    const tweet = parseXTweet(xTweetArticles(doc)[0]!, 'https://x.com/alice/status/1')!;
    expect(tweet.publishedAt).toBe('2025-03-05');
  });

  it('主帖带时间时完整解析，标题超过 78 字不再截断加省略号，正文/快照日期一致', () => {
    const doc = parse(`
      <main><div class="max-w-[var(--x-timeline-max-width,600px)]">
        ${newTimelineTweet({
          prefix: 'main',
          id: mainId,
          textHtml: fullReplyText,
          timeText: '17:34 · 2026年12月11日',
          replyText: '',
        })}
      </div></main>`);
    const article = extractXFromDocument(`https://x.com/alice/status/${mainId}`, 'X', doc)!;
    const expectedAt = localIso(2026, 12, 11, 17, 34);
    expect(article.published_at).toBe(expectedAt);
    expect(article.title).toBe(fullReplyText);
    expect(article.title.length).toBeGreaterThan(80);
    expect(article.title).not.toContain('…');
    expect(article.markdown).toContain(fullReplyText);
    expect(article.markdown).not.toContain('发布：null');
    const date = expectedAt.slice(0, 10);
    expect(article.markdown).toContain(`发布：${date}`);
    const slice = captureXTweetSlice(xTweetArticles(doc)[0]!, `https://x.com/alice/status/${mainId}`)!;
    const snapshot = buildXSnapshotDocument(doc, `https://x.com/alice/status/${mainId}`, {
      kind: 'post',
      slices: [slice.html],
      title: article.title,
      author: article.author,
      publishedAt: article.published_at,
      sourceUrl: `https://x.com/alice/status/${mainId}`,
    })!;
    expect(snapshot.html).toContain(fullReplyText);
    expect(snapshot.html).toContain(date);
    expect(snapshot.html).not.toContain('…');
  });

  it('回复的 12月11日 / Dec 11 解析为 2026-12-11，content.md 与快照标题/日期和 item 一致', () => {
    for (const timeText of ['12月11日', 'Dec 11']) {
      const doc = parse(`
        <main><div class="max-w-[var(--x-timeline-max-width,600px)]">
          ${newTimelineTweet({
            prefix: 'reply',
            id: replyId,
            textHtml: fullReplyText,
            timeText,
            replyText: 'Replying to @alice',
          })}
        </div></main>`);
      const url = `https://x.com/alice/status/${replyId}`;
      const article = extractXFromDocument(url, 'X', doc)!;
      expect(article.published_at).toBe('2026-12-11');
      expect(article.title).toBe(fullReplyText);
      expect(article.title).not.toContain('…');
      expect(article.markdown).toContain('发布：2026-12-11');
      expect(article.markdown).toContain(fullReplyText);
      const slice = captureXTweetSlice(xTweetArticles(doc)[0]!, url)!;
      const snapshot = buildXSnapshotDocument(doc, url, {
        kind: 'post',
        slices: [slice.html],
        title: article.title,
        author: article.author,
        publishedAt: article.published_at,
        sourceUrl: url,
      })!;
      expect(snapshot.html).toContain(fullReplyText);
      expect(snapshot.html).toContain('2026-12-11');
    }
  });
});
