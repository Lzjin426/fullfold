// @vitest-environment jsdom
// @vitest-environment-options { "url": "https://x.com/arui_kisi/status/2132307785992077574" }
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

const STATUS_ID = '2132307785992077574';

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
        handle: 'parent_user',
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
        handle: 'arui_kisi',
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
        handle: 'someone_else',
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
    expect(info.pageUrl).toBe(`https://x.com/arui_kisi/status/${STATUS_ID}`);
  });

  it('主推文没有视频时判 hasVideo=false，下方推荐视频与页面 og 元数据都不兜底', () => {
    document.head.innerHTML = `
      <meta property="og:video" content="https://video.example.com/other.mp4">
      <meta property="og:image" content="https://img.example.com/other.jpg">
    `;
    document.body.innerHTML = `
      ${tweet({
        id: STATUS_ID,
        handle: 'arui_kisi',
        text: '纯文字主推文',
        extra: '<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/photo.jpg" alt="配图"></div>',
      })}
      ${tweet({
        id: '999',
        handle: 'someone_else',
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
      ${tweet({ id: STATUS_ID, handle: 'arui_kisi', text: '主推文第一段' })}
      ${tweet({
        id: '2132307785992077999',
        handle: 'arui_kisi',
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
        handle: 'someone_else',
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
