// @vitest-environment jsdom
// @vitest-environment-options {"url":"https://x.com/alice/status/123"}
import { afterEach, describe, expect, it } from 'vitest';
import { collectPageVideos } from '../src/lib/videoCollect';

function setVideo(video: HTMLVideoElement, props: { currentSrc?: string }): void {
  Object.defineProperty(video, 'currentSrc', { configurable: true, value: props.currentSrc ?? '' });
}

afterEach(() => {
  document.body.innerHTML = '';
  window.getSelection()?.removeAllRanges();
});

describe('X 页面视频位收集（videoCollect）', () => {
  it('推文里的 blob: 播放器记成视频位：推文 ID、封面、blob 地址', () => {
    document.body.innerHTML = `
      <article>
        <a href="/alice/status/123"><time datetime="2026-12-10">2小时</time></a>
        <div data-testid="videoPlayer">
          <video poster="https://pbs.twimg.com/amplify_video_thumb/999/img/poster.jpg" src="blob:https://x.com/spot-1"></video>
        </div>
      </article>
    `;
    const video = document.querySelector('video')!;
    setVideo(video, { currentSrc: 'blob:https://x.com/spot-1' });

    const result = collectPageVideos();
    expect(result.xSpots).toEqual([
      {
        tweetId: '123',
        poster: 'https://pbs.twimg.com/amplify_video_thumb/999/img/poster.jpg',
        src: 'blob:https://x.com/spot-1',
      },
    ]);
    // blob 仍会进入通用视频列表（合并阶段再按不支持过滤）。
    expect(result.videos.map((entry) => entry.url)).toContain('blob:https://x.com/spot-1');
  });

  it('直链 MP4 不算视频位，仍按普通视频收录', () => {
    document.body.innerHTML = `
      <article>
        <a href="/alice/status/123"><time>2小时</time></a>
        <div data-testid="videoPlayer"><video src="https://cdn.example.com/direct.mp4"></video></div>
      </article>
    `;
    const video = document.querySelector('video')!;
    setVideo(video, { currentSrc: 'https://cdn.example.com/direct.mp4' });

    const result = collectPageVideos();
    expect(result.xSpots).toEqual([]);
    expect(result.videos.map((entry) => entry.url)).toEqual(['https://cdn.example.com/direct.mp4']);
  });

  it('自动播放关闭时只有播放器外壳和封面图，也要记成视频位（src 为空）', () => {
    document.body.innerHTML = `
      <article>
        <a href="/alice/status/456"><time>1小时</time></a>
        <div data-testid="videoPlayer">
          <img src="https://pbs.twimg.com/amplify_video_thumb/777/img/thumb.jpg">
        </div>
      </article>
    `;
    const result = collectPageVideos();
    expect(result.xSpots).toEqual([
      {
        tweetId: '456',
        poster: 'https://pbs.twimg.com/amplify_video_thumb/777/img/thumb.jpg',
        src: '',
      },
    ]);
  });

  it('不在 article 里的播放器按地址栏推文 ID 归属', () => {
    document.body.innerHTML = `
      <div data-testid="videoPlayer"><video src="blob:https://x.com/fullscreen"></video></div>
    `;
    const video = document.querySelector('video')!;
    setVideo(video, { currentSrc: 'blob:https://x.com/fullscreen' });

    const result = collectPageVideos();
    expect(result.xSpots).toHaveLength(1);
    expect(result.xSpots[0]?.tweetId).toBe('123');
  });

  it('广告等没有推文链接的 article 直接跳过', () => {
    document.body.innerHTML = `
      <article>
        <div data-testid="videoPlayer"><video src="blob:https://x.com/ad"></video></div>
      </article>
    `;
    const video = document.querySelector('video')!;
    setVideo(video, { currentSrc: 'blob:https://x.com/ad' });

    expect(collectPageVideos().xSpots).toEqual([]);
  });

  it('selectionOnly：选中播放器外壳（封面/控件）就算选中视频', () => {
    document.body.innerHTML = `
      <article>
        <a href="/alice/status/123"><time>2小时</time></a>
        <p id="other">无关文字</p>
        <div id="player" data-testid="videoPlayer">
          <video src="blob:https://x.com/spot-1"></video>
          <img src="https://pbs.twimg.com/amplify_video_thumb/999/img/thumb.jpg">
        </div>
      </article>
    `;
    const video = document.querySelector('video')!;
    setVideo(video, { currentSrc: 'blob:https://x.com/spot-1' });

    const selection = window.getSelection()!;
    const range = document.createRange();
    range.selectNode(document.getElementById('player')!);
    selection.addRange(range);

    const selected = collectPageVideos({ selectionOnly: true });
    expect(selected.xSpots).toHaveLength(1);
    expect(selected.xSpots[0]?.tweetId).toBe('123');

    selection.removeAllRanges();
    const other = document.createRange();
    other.selectNode(document.getElementById('other')!);
    selection.addRange(other);
    expect(collectPageVideos({ selectionOnly: true }).xSpots).toEqual([]);
  });
});
