// @vitest-environment jsdom
// @vitest-environment-options { "url": "https://x.com/alice/status/9000000000000000001" }
import { beforeEach, describe, expect, it } from 'vitest';
import { collectPageVideo } from '../src/lib/video';

const rect = (width: number, height: number): DOMRect =>
  ({
    width,
    height,
    top: 0,
    left: 0,
    right: width,
    bottom: height,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  }) as DOMRect;

const STATUS_ID = '9000000000000000001';

function setDuration(video: Element, seconds: number): void {
  Object.defineProperty(video, 'duration', { value: seconds, configurable: true });
}

function tweet(input: {
  id: string;
  handle: string;
  text: string;
  extra?: string;
}): string {
  return `<article data-testid="tweet">
    <div data-testid="User-Name"><span>${input.handle}</span><span>@${input.handle}</span></div>
    <a href="/${input.handle}/status/${input.id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
    <div data-testid="tweetText">${input.text}</div>
    ${input.extra ?? ''}
  </article>`;
}

function video(attrs: { width: number; height: number; src: string; poster?: string }): string {
  return `<video data-test-width="${attrs.width}" data-test-height="${attrs.height}"
    src="${attrs.src}"${attrs.poster ? ` poster="${attrs.poster}"` : ''}></video>`;
}

beforeEach(() => {
  document.body.innerHTML = '';
  document.head.innerHTML = '';
  (window.Element.prototype as unknown as { getBoundingClientRect: () => DOMRect }).getBoundingClientRect =
    function (this: HTMLElement) {
      return rect(Number(this.dataset?.testWidth ?? 0), Number(this.dataset?.testHeight ?? 0));
    };
});

describe('collectPageVideo 在 X 推文详情页只认主推文', () => {
  it('主推文小横屏视频优先于上方父帖与下方更大的方屏推荐视频', () => {
    document.body.innerHTML = `
      ${tweet({
        id: '500',
        handle: 'bob',
        text: '上方的父帖',
        extra: video({
          width: 800,
          height: 500,
          src: 'https://video.example.com/parent.mp4',
          poster: 'https://img.example.com/parent.jpg',
        }),
      })}
      ${tweet({
        id: STATUS_ID,
        handle: 'alice',
        text: '主推文正文',
        extra: video({
          width: 640,
          height: 360,
          src: 'https://video.example.com/main.mp4',
          poster: 'https://img.example.com/main.jpg',
        }),
      })}
      ${tweet({
        id: '999',
        handle: 'carol',
        text: '下方的推荐视频',
        extra: video({
          width: 800,
          height: 800,
          src: 'https://video.example.com/recommended.mp4',
          poster: 'https://img.example.com/recommended.jpg',
        }),
      })}
    `;
    const [parent, main, recommended] = Array.from(document.querySelectorAll('video'));
    setDuration(parent, 90);
    setDuration(main, 12);
    setDuration(recommended, 47);

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.mediaUrl).toBe('https://video.example.com/main.mp4');
    expect(info.poster).toBe('https://img.example.com/main.jpg');
    expect(info.durationMs).toBe(12000);
    expect(info.pageUrl).toBe(`https://x.com/alice/status/${STATUS_ID}`);
  });

  it('主推文没有视频时判 hasVideo=false，下方推荐视频与页面 og 元数据都不兜底', () => {
    document.head.innerHTML = `
      <meta property="og:video" content="https://video.example.com/other.mp4">
      <meta property="og:image" content="https://img.example.com/other.jpg">
    `;
    document.body.innerHTML = `
      ${tweet({
        id: STATUS_ID,
        handle: 'alice',
        text: '纯文字主推文',
        extra: '<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/photo.jpg" alt="配图"></div>',
      })}
      ${tweet({
        id: '999',
        handle: 'carol',
        text: '下方的推荐视频',
        extra: video({
          width: 800,
          height: 1000,
          src: 'https://video.example.com/recommended.mp4',
          poster: 'https://img.example.com/recommended.jpg',
        }),
      })}
    `;
    const recommended = document.querySelectorAll('video')[0];
    setDuration(recommended, 47);

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(false);
    expect(info.mediaUrl).toBeNull();
    expect(info.poster).toBeNull();
    expect(info.durationMs).toBeNull();
  });

  it('主推文没有视频但同作者长串后续推文有视频时，仍按长串范围收集', () => {
    document.body.innerHTML = `
      ${tweet({ id: STATUS_ID, handle: 'alice', text: '主推文第一段' })}
      ${tweet({
        id: '9000000000000000003',
        handle: 'alice',
        text: '同作者长串第二段',
        extra: video({
          width: 640,
          height: 360,
          src: 'https://video.example.com/thread.mp4',
          poster: 'https://img.example.com/thread.jpg',
        }),
      })}
      ${tweet({
        id: '888',
        handle: 'carol',
        text: '无关推荐',
        extra: video({
          width: 900,
          height: 900,
          src: 'https://video.example.com/recommended.mp4',
          poster: 'https://img.example.com/recommended.jpg',
        }),
      })}
    `;
    const [thread, recommended] = Array.from(document.querySelectorAll('video'));
    setDuration(thread, 8);
    setDuration(recommended, 60);

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.mediaUrl).toBe('https://video.example.com/thread.mp4');
    expect(info.poster).toBe('https://img.example.com/thread.jpg');
    expect(info.durationMs).toBe(8000);
  });
});

describe('collectPageVideo 新版 xds-layout X 详情页', () => {
  it('focal 外层 div[data-navigation-stop] > 无 role article 的视频被识别，推荐区不串入', () => {
    document.body.innerHTML = `
      <header role="banner">X</header>
      <main>
        <div class="css-175oi2r max-w-[var(--x-timeline-max-width,600px)]">
          <div data-navigation-stop>
            <article>
              <div>
                <img src="https://pbs.twimg.com/profile_images/1/alice_new.jpg" alt="">
                <span>Alice</span><span>@alice</span>
              </div>
              <a href="/alice/status/${STATUS_ID}">1:47 PM · Dec 20, 2026</a>
              <div><span class="css-146c3p1 max-w-full text-[length:inherit]">新版详情页的视频</span></div>
              <div>${video({
                width: 640,
                height: 360,
                src: 'https://video.example.com/new-main.mp4',
                poster: 'https://img.example.com/new-main.jpg',
              })}</div>
              <div><button aria-label="Show translation">Show translation</button></div>
            </article>
          </div>
          <div role="article" aria-labelledby="id__reply-author id__reply-time id__reply-text">
            <article role="none">
              <div id="id__reply-author"><span>Bob</span><span>@bob</span></div>
              <a id="id__reply-time" href="/bob/status/777">1:49 PM · Dec 20, 2026</a>
              <div id="id__reply-text"><span class="max-w-full text-[length:inherit]">他人评论</span></div>
              ${video({
                width: 900,
                height: 900,
                src: 'https://video.example.com/recommended.mp4',
                poster: 'https://img.example.com/recommended.jpg',
              })}
            </article>
          </div>
        </div>
        <aside aria-label="推荐">
          <div role="article" aria-labelledby="id__rec-author id__rec-text">
            <article role="none">
              <div id="id__rec-author"><span>Carol</span><span>@carol</span></div>
              <a href="/carol/status/888">2:00 PM · Dec 20, 2026</a>
              <div id="id__rec-text"><span class="max-w-full text-[length:inherit]">侧栏推荐</span></div>
              ${video({
                width: 1000,
                height: 1000,
                src: 'https://video.example.com/sidebar.mp4',
                poster: 'https://img.example.com/sidebar.jpg',
              })}
            </article>
          </div>
        </aside>
      </main>`;
    const allVideos = Array.from(document.querySelectorAll('video'));
    setDuration(allVideos[0], 18);
    setDuration(allVideos[1], 90);
    setDuration(allVideos[2], 30);

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.mediaUrl).toBe('https://video.example.com/new-main.mp4');
    expect(info.poster).toBe('https://img.example.com/new-main.jpg');
    expect(info.durationMs).toBe(18000);
    expect(info.pageUrl).toBe(`https://x.com/alice/status/${STATUS_ID}`);
  });
});

describe('collectPageVideo 新版 X DOM：主帖与引用视频隔离', () => {
  const newFocal = (mainExtra: string): string => `
    <main>
      <div class="max-w-[var(--x-timeline-max-width,600px)]">
        <div data-navigation-stop>
          <article>
            <div>
              <img src="https://pbs.twimg.com/profile_images/1/alice_quote.jpg" alt="">
              <span>Alice</span><span>@alice</span>
            </div>
            <a href="/alice/status/${STATUS_ID}">1:47 PM · Dec 20, 2026</a>
            <div><span class="css-146c3p1 max-w-full text-[length:inherit]">新版详情页正文</span></div>
            ${mainExtra}
            <div role="link">
              <div>
                <img src="https://pbs.twimg.com/profile_images/2/bob_quote.jpg" alt="">
                <span>Bob</span><span>@bob</span>
              </div>
              <a href="/bob/status/9000000000000000002">8:00 AM · Dec 19, 2026</a>
              <div><span class="css-146c3p1 max-w-full text-[length:inherit]">引用正文</span></div>
              <div>${video({
                width: 900,
                height: 900,
                src: 'https://video.example.com/quote.mp4',
                poster: 'https://img.example.com/quote.jpg',
              })}</div>
            </div>
          </article>
        </div>
      </div>
    </main>`;

  it('主帖视频小于引用视频时仍只取主帖自身视频', () => {
    document.body.innerHTML = newFocal(`
      <div>${video({
        width: 640,
        height: 360,
        src: 'https://video.example.com/main.mp4',
        poster: 'https://img.example.com/main.jpg',
      })}</div>`);
    const videos = Array.from(document.querySelectorAll('video'));
    setDuration(videos[0], 12);
    setDuration(videos[1], 90);
    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.mediaUrl).toBe('https://video.example.com/main.mp4');
    expect(info.poster).toBe('https://img.example.com/main.jpg');
    expect(info.durationMs).toBe(12000);
  });

  it('主帖没有视频但引用推有视频时判 hasVideo=false，不把引用视频/海报当主帖', () => {
    document.head.innerHTML = `
      <meta property="og:video" content="https://video.example.com/og-other.mp4">
      <meta property="og:image" content="https://img.example.com/og-other.jpg">
    `;
    document.body.innerHTML = newFocal('');
    const quoteVideo = document.querySelector('video')!;
    setDuration(quoteVideo, 47);
    const info = collectPageVideo();
    expect(info.hasVideo).toBe(false);
    expect(info.mediaUrl).toBeNull();
    expect(info.poster).toBeNull();
    expect(info.durationMs).toBeNull();
  });
});

describe('复核回归：主栏优先级与无 video 引用海报隔离', () => {
  it('同时存在新版时间线列与旧版 primaryColumn 时优先取旧版主栏', () => {
    document.body.innerHTML = `
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          ${tweet({
            id: '999',
            handle: 'carol',
            text: '新版列里的推荐视频',
            extra: video({
              width: 1200,
              height: 1200,
              src: 'https://video.example.com/new-column.mp4',
              poster: 'https://img.example.com/new-column.jpg',
            }),
          })}
        </div>
        <div data-testid="primaryColumn">
          ${tweet({
            id: STATUS_ID,
            handle: 'alice',
            text: '旧版主栏主帖',
            extra: video({
              width: 640,
              height: 360,
              src: 'https://video.example.com/legacy-main.mp4',
              poster: 'https://img.example.com/legacy-main.jpg',
            }),
          })}
        </div>
      </main>`;
    const [newColumn, legacyMain] = Array.from(document.querySelectorAll('video'));
    setDuration(newColumn, 90);
    setDuration(legacyMain, 12);

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.mediaUrl).toBe('https://video.example.com/legacy-main.mp4');
    expect(info.poster).toBe('https://img.example.com/legacy-main.jpg');
    expect(info.durationMs).toBe(12000);
    expect(info.pageUrl).toBe(`https://x.com/alice/status/${STATUS_ID}`);
  });

  it('引用块内只有无 video 的播放器海报壳时，主帖仍判 hasVideo=false 且不取引用海报', () => {
    document.head.innerHTML = `
      <meta property="og:video" content="https://video.example.com/og-other.mp4">
      <meta property="og:image" content="https://img.example.com/og-other.jpg">`;
    document.body.innerHTML = `
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]">
          <div data-navigation-stop>
            <article>
              <div>
                <img src="https://pbs.twimg.com/profile_images/1/alice_video.jpg" alt="">
                <span>Alice</span><span>@alice</span>
              </div>
              <a href="/alice/status/${STATUS_ID}">1:47 PM · Dec 20, 2026</a>
              <div><span class="css-146c3p1 max-w-full text-[length:inherit]">主帖没有视频，只引用了带海报壳的推文</span></div>
              <div role="link">
                <div>
                  <img src="https://pbs.twimg.com/profile_images/2/bob_poster.jpg" alt="">
                  <span>Bob</span><span>@bob</span>
                </div>
                <a href="/bob/status/9000000000000000002">8:00 AM · Dec 19, 2026</a>
                <div data-testid="videoPlayer">
                  <img src="https://pbs.twimg.com/amplify_video_thumb/77/img/quote_cover.jpg" alt="">
                </div>
              </div>
            </article>
          </div>
        </div>
      </main>`;

    const info = collectPageVideo();
    expect(info.hasVideo).toBe(false);
    expect(info.mediaUrl).toBeNull();
    expect(info.poster).toBeNull();
    expect(info.durationMs).toBeNull();
  });
});
