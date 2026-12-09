// @vitest-environment jsdom
// @vitest-environment-options {"url":"https://example.com/articles/1"}
import { afterEach, describe, expect, it } from 'vitest';
import { collectPageVideos } from '../src/lib/videoCollect';

function setVideo(
  video: HTMLVideoElement,
  props: { currentSrc?: string; duration?: number; videoWidth?: number; videoHeight?: number },
): void {
  Object.defineProperty(video, 'currentSrc', { configurable: true, value: props.currentSrc ?? '' });
  if (props.duration !== undefined) {
    Object.defineProperty(video, 'duration', { configurable: true, value: props.duration });
  }
  if (props.videoWidth !== undefined) {
    Object.defineProperty(video, 'videoWidth', { configurable: true, value: props.videoWidth });
  }
  if (props.videoHeight !== undefined) {
    Object.defineProperty(video, 'videoHeight', { configurable: true, value: props.videoHeight });
  }
}

afterEach(() => {
  document.body.innerHTML = '';
  document.title = '';
  window.getSelection()?.removeAllRanges();
});

describe('页面视频收集（videoCollect）', () => {
  it('收齐 currentSrc / src / source，去重、补全相对地址并丢掉 data:/javascript:', () => {
    document.title = '收集测试';
    document.body.innerHTML = `
      <video id="one" src="/v/relative.mp4#t=3" poster="/p/poster.jpg" width="640" height="360"></video>
      <video id="two"><source src="/v/source.mp4"><source src="/v/current.mp4"></video>
      <video id="data" src="data:video/mp4;base64,AAAA"></video>
      <video id="js" src="javascript:alert(1)"></video>
      <video id="blob" src="blob:https://example.com/stream-1"></video>
    `;
    const two = document.getElementById('two') as HTMLVideoElement;
    setVideo(two, { currentSrc: '/v/current.mp4', duration: 12.6, videoWidth: 1280, videoHeight: 720 });
    const one = document.getElementById('one') as HTMLVideoElement;
    setVideo(one, { duration: 0 });

    const result = collectPageVideos();
    expect(result.frameUrl).toBe('https://example.com/articles/1');
    expect(result.pageTitle).toBe('收集测试');
    expect(result.videos.map((video) => video.url)).toEqual([
      'https://example.com/v/relative.mp4',
      'https://example.com/v/current.mp4',
      'https://example.com/v/source.mp4',
      'blob:https://example.com/stream-1',
    ]);
    expect(result.videos[0]).toMatchObject({
      poster: 'https://example.com/p/poster.jpg',
      duration: 0,
      width: 640,
      height: 360,
    });
    // 时长四舍五入到秒；视频尺寸优先用 videoWidth/videoHeight。
    expect(result.videos[1]).toMatchObject({ duration: 13, width: 1280, height: 720 });
    expect(result.videos[2]).toMatchObject({ width: 1280, height: 720 });
    expect(result.xSpots).toEqual([]);
  });

  it('单个页面的视频数量上限为 50', () => {
    document.body.innerHTML = Array.from(
      { length: 60 },
      (_, index) => `<video src="/v/${index}.mp4"></video>`,
    ).join('');
    const result = collectPageVideos();
    expect(result.videos).toHaveLength(50);
    expect(result.videos.at(-1)?.url).toBe('https://example.com/v/49.mp4');
  });

  it('selectionOnly：没有选区时一个也不收', () => {
    document.body.innerHTML = '<video src="/v/a.mp4"></video>';
    expect(collectPageVideos({ selectionOnly: true }).videos).toEqual([]);
  });

  it('selectionOnly：只收与选区相交的视频', () => {
    document.body.innerHTML = `
      <p id="text">一段普通文字</p>
      <video id="inside" src="/v/inside.mp4"></video>
      <video id="outside" src="/v/outside.mp4"></video>
    `;
    const selection = window.getSelection()!;
    const range = document.createRange();
    range.selectNode(document.getElementById('inside')!);
    selection.addRange(range);

    const result = collectPageVideos({ selectionOnly: true });
    expect(result.videos.map((video) => video.url)).toEqual(['https://example.com/v/inside.mp4']);
  });

  it('selectionOnly：选区覆盖播放器容器时按「相交」收录', () => {
    document.body.innerHTML = `
      <div id="player"><video id="video" src="/v/controls.mp4"></video><button id="pause">暂停</button></div>
    `;
    const selection = window.getSelection()!;
    const range = document.createRange();
    range.selectNode(document.getElementById('player')!);
    selection.addRange(range);

    const result = collectPageVideos({ selectionOnly: true });
    expect(result.videos.map((video) => video.url)).toEqual([
      'https://example.com/v/controls.mp4',
    ]);
  });
});
