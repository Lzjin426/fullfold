// @vitest-environment jsdom
/**
 * 页内一键剪藏（X / Unsplash / 小红书）定向提取回归：
 * - X 只解析被点击的那条 article，不串相邻推文；
 * - 折叠长帖先尝试展开，无法展开或遇到 X Article 卡片时明确拒绝保存半截；
 * - Unsplash 复用无裁切原图、摄影师/原链与 EXIF；
 * - 小红书复用轮播原图、话题与实况/视频伴生直链；
 * - 提取出的单图元数据能进入文章载荷。
 */
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import {
  INLINE_X_COLLAPSED_MESSAGE,
  isXTweetCollapsed,
  runInlineExtraction,
} from '../src/lib/inlineExtract';
import { buildArticlePayload, buildExtractedArticlePayload, sourceFromPage } from '../src/lib/payload';
import { buildXArticleLongformPage, X_ARTICLE_TITLE } from './capture-quality/x-fixtures';

function parse(html: string): Document {
  return new DOMParser().parseFromString(
    `<!doctype html><html><head><title>测试</title></head><body>${html}</body></html>`,
    'text/html',
  );
}

function mark(doc: Document, selector: string): string {
  const target = doc.querySelector(selector);
  if (!target) throw new Error(`missing target ${selector}`);
  target.setAttribute('data-fullfold-inline-target', 'tok');
  return '[data-fullfold-inline-target="tok"]';
}

beforeEach(() => {
  document.head.innerHTML = '';
  document.body.innerHTML = '';
});

afterEach(() => {
  document.head.innerHTML = '';
  document.body.innerHTML = '';
});

describe('X 页内一键提取', () => {
  function homeDoc(): Document {
    return parse(`
      <main data-testid="primaryColumn">
        <article data-testid="tweet" id="first">
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/111"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
          <div data-testid="tweetText">第一条推文正文，不该被收进第二条。</div>
          <div data-testid="tweetPhoto">
            <img src="https://pbs.twimg.com/media/First?format=jpg&name=small" alt="第一张">
          </div>
        </article>
        <article data-testid="tweet" id="second">
          <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
          <a href="/alice/status/222"><time datetime="2026-12-06T10:00:00Z">12月6日</time></a>
          <div data-testid="tweetText">第二条推文正文，只收这一条。</div>
          <div data-testid="tweetPhoto">
            <img src="https://pbs.twimg.com/media/Second?format=jpg&name=small" alt="第二张">
            <img src="https://pbs.twimg.com/media/SecondB?format=png&name=small" alt="第二张B">
          </div>
          <img src="https://pbs.twimg.com/profile_images/1/avatar.jpg" alt="头像">
          <div role="link" data-testid="quoteTweet">
            <div data-testid="User-Name"><span>Bob</span><span>@bob</span><img src="https://pbs.twimg.com/profile_images/2/bob.jpg"></div>
            <div data-testid="tweetText">引用正文属于第二条。</div>
            <div data-testid="tweetPhoto">
              <img src="https://pbs.twimg.com/media/Quoted?format=jpg&name=small" alt="引用图">
            </div>
          </div>
          <span data-fullfold-inline-dev-host="dev"></span>
          <span data-fullfold-inline-host="x" data-fullfold-inline-kind="x-tweet"></span>
        </article>
        <div data-testid="sidebarColumn"><article data-testid="tweet"><div data-testid="tweetText">侧栏推荐</div></article></div>
      </main>`);
  }

  it('只提取点击的当前 article：正文、配图、引用、作者与原链接不串相邻推文', async () => {
    const doc = homeDoc();
    const selector = mark(doc, '#second');
    const result = await runInlineExtraction(doc, window, {
      site: 'x',
      kind: 'x-tweet',
      selector,
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.markdown).toContain('第二条推文正文，只收这一条。');
    expect(article.markdown).not.toContain('第一条推文正文');
    expect(article.markdown).not.toContain('侧栏推荐');
    expect(article.markdown).toContain('引用正文属于第二条。');
    expect(article.author).toBe('Alice (@alice)');
    expect(article.published_at).toBe('2026-12-06T10:00:00Z');
    expect(article.sourceUrl).toBe('https://x.com/alice/status/222');
    expect(article.inlineImages).toEqual(
      expect.arrayContaining([
        'https://pbs.twimg.com/media/Second?format=jpg&name=orig',
        'https://pbs.twimg.com/media/SecondB?format=png&name=orig',
        'https://pbs.twimg.com/media/Quoted?format=jpg&name=orig',
      ]),
    );
    expect(article.inlineImages.join(' ')).not.toContain('First');
    expect(article.inlineImages.join(' ')).not.toContain('profile_images');
    expect(article.quoteAvatarUrls).toEqual(['https://pbs.twimg.com/profile_images/2/bob.jpg']);
    expect(article.markdown).toContain('<!--fullfold-quote-avatar:files/quote-avatar-1.png-->');
    expect(article.snapshotHtml ?? '').toContain('第二条推文正文');
    expect(article.snapshotHtml ?? '').not.toContain('第一条推文正文');
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-host');
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-dev-host');
  });

  it('折叠长帖优先尝试展开；展开失败时明确提示且不返回半截正文', async () => {
    const expandable = parse(`
      <article data-testid="tweet" id="folded">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/333"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText"><span id="body">开头…</span></div>
        <button data-testid="tweet-text-show-more-link">显示更多</button>
      </article>`);
    expect(isXTweetCollapsed(expandable.querySelector('article')!)).toBe(true);
    const expandBtn = expandable.querySelector<HTMLButtonElement>(
      '[data-testid="tweet-text-show-more-link"]',
    )!;
    expandBtn.addEventListener('click', () => {
      expandable.querySelector('#body')!.textContent = '开头…这里是展开后的完整长文正文。';
      expandBtn.remove();
    });
    const selector = mark(expandable, '#folded');
    const expanded = await runInlineExtraction(expandable, window, {
      site: 'x',
      kind: 'x-tweet',
      selector,
      pageUrl: 'https://x.com/alice/status/333',
      pageTitle: 'X',
    });
    expect(expanded.ok).toBe(true);
    if (!expanded.ok) return;
    expect(expanded.article.markdown).toContain('展开后的完整长文正文');

    const stuck = parse(`
      <article data-testid="tweet" id="stuck">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/334"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">半截正文…</div>
        <button data-testid="tweet-text-show-more-link">显示更多</button>
      </article>`);
    const stuckSelector = mark(stuck, '#stuck');
    const failed = await runInlineExtraction(stuck, window, {
      site: 'x',
      kind: 'x-tweet',
      selector: stuckSelector,
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    });
    expect(failed.ok).toBe(false);
    if (failed.ok) return;
    expect(failed.error).toBe(INLINE_X_COLLAPSED_MESSAGE);
    expect(failed.error).toContain('内容已折叠，请点进原帖后一键收全');
  });

  it('x.com/home 上的长文章 DOM：来源留空并给明确警告，不回填列表页', async () => {
    const doc = parse(buildXArticleLongformPage());
    const selector = mark(doc, 'article[data-testid="tweet"]');
    const result = await runInlineExtraction(doc, window, {
      site: 'x',
      kind: 'x-tweet',
      selector,
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe(X_ARTICLE_TITLE);
    expect(result.article.sourceUrl).toBe('');
    expect(result.url).toBe('');
    expect(result.article.snapshotHtml ?? '').not.toContain('x.com/home');
    const payload = buildExtractedArticlePayload(
      result.article,
      { url: 'https://x.com/home', title: 'Home / X' },
      { url: 'https://x.com/home', title: 'Home / X' },
    );
    expect(payload.source.url).toBe('');
  });

  it('X Article 卡片不尝试保存半截并给出折叠提示', async () => {
    const doc = parse(`
      <article data-testid="tweet" id="card">
        <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
        <a href="/alice/status/555"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">长文卡片导语</div>
        <div data-testid="card.wrapper"><a href="https://x.com/i/article/999">阅读全文</a></div>
      </article>`);
    expect(isXTweetCollapsed(doc.querySelector('#card')!)).toBe(true);
    const selector = mark(doc, '#card');
    const result = await runInlineExtraction(doc, window, {
      site: 'x',
      kind: 'x-tweet',
      selector,
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    });
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.error).toBe(INLINE_X_COLLAPSED_MESSAGE);
  });
});

describe('Unsplash 页内一键提取', () => {
  it('照片详情页：无裁切原图 + 摄影师/原链 + EXIF 元数据', async () => {
    const url = 'https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ';
    const doc = parse(`
      <meta property="og:title" content="Photo by Sam Lee on Unsplash" />
      <main data-testid="photos-route">
        <img width="6200" height="4100" alt="snow capped mountains"
          src="https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?q=80&w=3200&crop=faces">
      </main>
      <script>window.__DATA__={"photo":{"id":"Bkci_8qcdvQ","exif":{\\"make\\":\\"Canon\\",\\"model\\":\\"Canon EOS 5D Mark III\\",\\"exposure_time\\":\\"1/200\\",\\"aperture\\":\\"22\\",\\"focal_length\\":\\"50.0\\",\\"iso\\":640}}};</script>`);
    doc.querySelector('meta[property="og:title"]')!.setAttribute('content', 'Photo by Sam Lee on Unsplash');
    const result = await runInlineExtraction(doc, window, {
      site: 'unsplash',
      kind: 'unsplash-photo',
      selector: 'main',
      pageUrl: url,
      pageTitle: 'Photo on Unsplash',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.author).toBe('Sam Lee');
    expect(article.sourceUrl).toBe(url);
    expect(article.markdown).toContain('摄影师：Sam Lee');
    const image = article.inlineImages[0]!;
    expect(image).toContain('images.unsplash.com/photo-1464822759023-fed622ff2c3b');
    expect(image).not.toContain('w=');
    expect(image).not.toContain('crop=');
    expect(article.imageMeta?.[image]).toMatchObject({
      author: 'Sam Lee',
      sourceUrl: url,
      exif: {
        camera: 'Canon EOS 5D Mark III',
        aperture: 'f/22',
        shutter: '1/200 s',
        iso: 640,
        focal: '50 mm',
      },
    });
    const payload = buildArticlePayload(
      sourceFromPage(article.sourceUrl ?? url, 'Photo'),
      article,
    );
    expect(payload.images[0]).toMatchObject({
      url: image,
      role: 'cover',
      author: 'Sam Lee',
      source_url: url,
      exif: { camera: 'Canon EOS 5D Mark III', iso: 640 },
    });
  });

  it('瀑布流卡片只收被点的那张 figure', async () => {
    const doc = parse(`
      <main>
        <figure id="card-a" data-testid="asset-grid-masonry-figure">
          <img src="https://images.unsplash.com/photo-a-9P5xjNzkoGU?ixid=ida&w=400&h=300&crop=faces&q=60" alt="山间清晨">
          <a href="/@alice">Alice</a>
          <a href="/photos/a-9P5xjNzkoGU">A</a>
        </figure>
        <figure id="card-b" data-testid="asset-grid-masonry-figure">
          <img src="https://images.unsplash.com/photo-b-ABCDEFGHIJK?w=400" alt="海边">
          <a href="/@bob">Bob</a>
          <a href="/photos/b-ABCDEFGHIJK">B</a>
        </figure>
      </main>`);
    const selector = mark(doc, '#card-a');
    const result = await runInlineExtraction(doc, window, {
      site: 'unsplash',
      kind: 'unsplash-card',
      selector,
      pageUrl: 'https://unsplash.com/s/photos/mountain',
      pageTitle: 'Mountain | Unsplash',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.author).toBe('Alice');
    expect(article.inlineImages).toEqual([
      expect.stringContaining('images.unsplash.com/photo-a-9P5xjNzkoGU'),
    ]);
    expect(article.inlineImages[0]).toContain('ixid=ida');
    expect(article.inlineImages[0]).not.toContain('w=');
    expect(article.inlineImages[0]).not.toContain('crop=');
    expect(article.inlineImages.join(' ')).not.toContain('photo-b');
    expect(article.sourceUrl).toBe('https://unsplash.com/photos/a-9P5xjNzkoGU');
    expect(article.markdown).toContain('摄影师：Alice');
  });
});

describe('小红书页内一键提取', () => {
  const NOTE_ID = '64f1a2b3c4d5e6f708091a2b';
  const NOTE_URL = `https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=tok`;
  const liveImage = 'https://sns-webpic-qc.xhscdn.com/photo/live.jpg';
  const liveVideo = 'https://sns-video-hw.xhscdn.com/stream/live-h264.mp4';

  it('笔记详情页：主世界状态提供正文/话题/轮播图，实况伴生直链进入单图元数据', async () => {
    const doc = parse(`
      <div class="note-detail-mask">
        <div class="note-container" id="note">
          <span data-fullfold-inline-dev-host="dev"></span>
          <span data-fullfold-inline-host="xiaohongshu" data-fullfold-inline-kind="xhs-note"></span>
          <div class="media-container">
            <div class="swiper-slide"><img src="https://sns-webpic-qc.xhscdn.com/low-wm.jpg?imageView2/2/w/800&watermark=1"></div>
          </div>
          <div id="detail-title">周末去山里</div>
          <div id="detail-desc"><span class="note-text">DOM 正文</span></div>
          <div class="interact-container">
            <button title="喜欢">喜欢</button><button title="收藏">收藏</button><button title="评论">评论</button>
          </div>
        </div>
      </div>`);
    const mainWorld = {
      noteId: NOTE_ID,
      entry: {
        noteId: NOTE_ID,
        title: '周末去山里',
        desc: '第一段\n#露营[话题]# 很好玩',
        user: { nickname: '阿岚' },
        time: 1725600000000,
        tagList: [{ name: '露营' }],
        imageList: [
          {
            urlDefault: liveImage,
            livePhoto: { stream: { h264: [{ masterUrl: liveVideo }] } },
          },
          { urlDefault: 'https://sns-webpic-qc.xhscdn.com/photo/second.jpg' },
        ],
      },
    };
    const result = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu',
      kind: 'xhs-note',
      selector: '#note',
      pageUrl: NOTE_URL,
      pageTitle: '周末去山里 - 小红书',
      siteMainWorld: mainWorld,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('周末去山里');
    expect(article.author).toBe('阿岚');
    expect(article.markdown).toContain('第一段');
    expect(article.markdown).toContain('#露营');
    expect(article.markdown).not.toContain('[话题]#');
    expect(article.inlineImages).toEqual([
      liveImage,
      'https://sns-webpic-qc.xhscdn.com/photo/second.jpg',
    ]);
    expect(article.imageMeta?.[liveImage]).toMatchObject({ liveVideoUrl: liveVideo });
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-host');
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-dev-host');
    const payload = buildArticlePayload(
      sourceFromPage(article.sourceUrl ?? NOTE_URL, '周末去山里'),
      article,
    );
    expect(payload.images.find((img) => img.url === liveImage)).toMatchObject({
      live_video_url: liveVideo,
    });
    expect(article.privateSourceUrl).toBe(`${NOTE_URL}`);
    expect(payload.source.private_url).toBe(NOTE_URL);
    expect(payload.source.url).not.toContain('xsec_token');
    expect(JSON.stringify(payload.article)).not.toContain('tok');
  });

  it('瀑布流卡片：只收被点卡片并复用标题/封面/作者/原笔记链接', async () => {
    const doc = parse(`
      <div class="feeds-container">
        <section class="note-item" id="xhs-a">
          <a class="cover" href="/explore/${NOTE_ID}?xsec_token=tok">
            <img src="https://sns-webpic-qc.xhscdn.com/card/cover.jpg?imageView2/2/w/800&watermark=1" alt="封面">
          </a>
          <div class="footer">
            <span class="title">京都的慢早晨</span>
            <span class="author"><img class="author-avatar" src="data:image/png;base64,AA" data-src="//sns-avatar-qc.xhscdn.com/avatar/a.jpg"><span class="name">阿梨在路上</span></span>
          </div>
        </section>
        <section class="note-item" id="xhs-b">
          <a class="cover" href="/explore/aaaaaaaaaaaaaaaaaaaaaaaa"><img src="https://sns-webpic-qc.xhscdn.com/card/other.jpg" alt="别的">x</a>
          <div class="title">别的笔记</div>
          <a class="author"><img class="author-avatar" src="https://sns-avatar-qc.xhscdn.com/avatar/b.jpg"><span class="name">第二作者</span></a>
        </section>
      </div>`);
    const selector = mark(doc, '#xhs-a');
    const result = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu',
      kind: 'xhs-card',
      selector,
      pageUrl: 'https://www.xiaohongshu.com/explore',
      pageTitle: '小红书 - 你的生活指南',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('京都的慢早晨');
    expect(article.author).toBe('阿梨在路上');
    expect(article.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/a.jpg');
    expect(article.inlineImages).toEqual(['https://sns-webpic-qc.xhscdn.com/card/cover.jpg']);
    expect(article.inlineImages[0]).not.toContain('watermark');
    expect(article.sourceUrl).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(article.privateSourceUrl).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=tok`);
    expect(article.markdown).not.toContain('xsec_token');
    expect(article.snapshotHtml ?? '').not.toContain('xsec_token');
    const cardPayload = buildArticlePayload(
      sourceFromPage(article.sourceUrl ?? '', '京都的慢早晨'),
      article,
    );
    expect(cardPayload.source.private_url).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=tok`);
    expect(cardPayload.source.url).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(article.markdown).toContain('京都的慢早晨');
    expect(article.markdown).toContain('阿梨在路上');
    expect(article.inlineImages.join(' ')).not.toContain('other.jpg');
    const second = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu', kind: 'xhs-card', selector: '#xhs-b',
      pageUrl: 'https://www.xiaohongshu.com/explore',
    });
    expect(second.ok && second.article.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/b.jpg');
  });

  it('瀑布流卡片：读到视频/实况直链时写入 videos 与 live_video_url，无直链标记不伪造', async () => {
    const videoCardUrl = `https://www.xiaohongshu.com/explore/${NOTE_ID}`;
    const doc = parse(`
      <div class="feeds-container">
        <section class="note-item" id="video-card">
          <a class="cover" href="/explore/${NOTE_ID}">
            <video src="https://sns-video-hw.xhscdn.com/stream/card-h264.mp4"
              poster="https://sns-webpic-qc.xhscdn.com/card/poster.jpg?imageView2/2/w/800&watermark=1"></video>
          </a>
          <div class="footer"><span class="title">视频卡片</span><span class="author"><span class="name">阿梨</span></span></div>
        </section>
        <section class="note-item" id="live-card">
          <a class="cover" href="/explore/${NOTE_ID}">
            <img data-live-video-url="https://sns-video-hw.xhscdn.com/stream/live-card.mp4"
              src="https://sns-webpic-qc.xhscdn.com/card/live.jpg?imageView2/2/w/800&watermark=1" alt="实况">
          </a>
          <div class="footer"><span class="title">实况卡片</span></div>
        </section>
        <section class="note-item" id="marker-only-card">
          <a class="cover" href="/explore/${NOTE_ID}">
            <img src="https://sns-webpic-qc.xhscdn.com/card/no-live.jpg" alt="仅标记">
          </a>
          <span class="live-photo"></span>
          <div class="footer"><span class="title">仅标记卡片</span></div>
        </section>
      </div>`);

    const videoResult = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu',
      kind: 'xhs-card',
      selector: '#video-card',
      pageUrl: 'https://www.xiaohongshu.com/explore',
      pageTitle: '小红书',
    });
    expect(videoResult.ok).toBe(true);
    if (!videoResult.ok) return;
    const videoArticle = videoResult.article;
    expect(videoArticle.videos).toHaveLength(1);
    expect(videoArticle.videos?.[0]).toMatchObject({
      id: 'v1',
      pageUrl: videoCardUrl,
      mediaUrl: 'https://sns-video-hw.xhscdn.com/stream/card-h264.mp4',
      poster: 'https://sns-webpic-qc.xhscdn.com/card/poster.jpg',
      platform: 'xiaohongshu',
    });
    expect(videoArticle.inlineImages).toEqual([
      'https://sns-webpic-qc.xhscdn.com/card/poster.jpg',
    ]);

    const liveResult = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu',
      kind: 'xhs-card',
      selector: '#live-card',
      pageUrl: 'https://www.xiaohongshu.com/explore',
      pageTitle: '小红书',
    });
    expect(liveResult.ok).toBe(true);
    if (!liveResult.ok) return;
    const liveArticle = liveResult.article;
    const liveImage = liveArticle.inlineImages[0]!;
    expect(liveArticle.imageMeta?.[liveImage]).toMatchObject({
      sourceUrl: videoCardUrl,
      liveVideoUrl: 'https://sns-video-hw.xhscdn.com/stream/live-card.mp4',
    });
    const livePayload = buildArticlePayload(
      sourceFromPage(liveArticle.sourceUrl ?? videoCardUrl, '实况卡片'),
      liveArticle,
    );
    expect(livePayload.images[0]).toMatchObject({
      url: liveImage,
      live_video_url: 'https://sns-video-hw.xhscdn.com/stream/live-card.mp4',
    });

    // 只有 live-photo 样式标记、DOM 没有直链时不能编造 live_video_url。
    const markerResult = await runInlineExtraction(doc, window, {
      site: 'xiaohongshu',
      kind: 'xhs-card',
      selector: '#marker-only-card',
      pageUrl: 'https://www.xiaohongshu.com/explore',
      pageTitle: '小红书',
    });
    expect(markerResult.ok).toBe(true);
    if (!markerResult.ok) return;
    const markerImage = markerResult.article.inlineImages[0]!;
    expect(markerResult.article.imageMeta?.[markerImage]?.liveVideoUrl).toBeUndefined();
    expect(markerResult.article.videos).toBeUndefined();
  });
});

describe('X 页内一键提取：新版回复完整标题、日期与内容/快照一致', () => {
  it('12月11日 回复：title 不截断，published_at 与 content.md / 快照一致', async () => {
    const id = (((BigInt(Date.parse('2026-12-11T09:44:17.899Z')) - 1288834974657n) << 22n) + 12345n).toString();
    const fullText =
      'It seem Duet build with native Swift and Webview instead of Electron like Claude Desktop, ' +
      'it just slow and buggy, even some text render blurry. Claude Desktop just so good, ' +
      'is this because of Electron or something else entirely ?';
    const doc = parse(`
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div role="article" data-navigation-stop id="reply-target"
            aria-labelledby="r-author r-time r-text">
            <article role="none">
              <div id="r-author"><a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a></div>
              <a id="r-time" href="/alice/status/${id}">12月11日</a>
              <div id="r-text"><span class="max-w-full text-[length:inherit]">${fullText}</span></div>
            </article>
            <div role="group" class="actions">
              <div class="slot"><button aria-label="回复">回复</button></div>
              <div class="slot"><button aria-label="0 次加入书签。加入书签">书签</button></div>
              <div class="slot"><button aria-label="分享">分享</button></div>
            </div>
          </div>
        </div>
      </main>`);
    const selector = mark(doc, '#reply-target');
    const url = `https://x.com/alice/status/${id}`;
    const result = await runInlineExtraction(doc, window, {
      site: 'x',
      kind: 'x-tweet',
      selector,
      pageUrl: url,
      pageTitle: 'X',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe(fullText);
    expect(article.title.length).toBeGreaterThan(80);
    expect(article.title).not.toContain('…');
    expect(article.published_at).toBe('2026-12-11');
    expect(article.markdown).toContain('发布：2026-12-11');
    expect(article.markdown).toContain(fullText);
    expect(article.snapshotHtml ?? '').toContain(fullText);
    expect(article.snapshotHtml ?? '').toContain('2026-12-11');
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-host');
    expect(article.snapshotHtml ?? '').not.toContain('data-fullfold-inline-dev-host');
    const payload = buildExtractedArticlePayload(article, { url, title: 'X' }, {});
    expect(payload.source.published_at).toBe('2026-12-11');
    expect(payload.source.title).toBe(fullText);
  });
});
