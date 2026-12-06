// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { collectPageVideos } from '../src/lib/videoCollect';

const resolveUrl = (path: string): string => new URL(path, document.baseURI).href;

function fakeMedia(video: HTMLVideoElement, props: { duration?: number; videoWidth?: number; videoHeight?: number }) {
  // jsdom 不解码媒体，按需伪造只读属性
  for (const [key, value] of Object.entries(props)) {
    Object.defineProperty(video, key, { configurable: true, get: () => value });
  }
}

beforeEach(() => {
  document.body.innerHTML = '';
  document.title = '视频页面';
});

describe('collectPageVideos', () => {
  it('读取 <video src>、poster、时长与分辨率', () => {
    document.body.innerHTML = `<video src="/v/a.mp4?auth_key=1" poster="/p/a.jpg"></video>`;
    const video = document.querySelector('video') as HTMLVideoElement;
    fakeMedia(video, { duration: 125.6, videoWidth: 1280, videoHeight: 720 });

    const result = collectPageVideos();
    expect(result.pageTitle).toBe('视频页面');
    expect(result.frameUrl).toBe(location.href);
    expect(result.videos).toEqual([
      {
        url: resolveUrl('/v/a.mp4?auth_key=1'),
        poster: resolveUrl('/p/a.jpg'),
        duration: 126,
        width: 1280,
        height: 720,
      },
    ]);
  });

  it('读取 <source src>，并按 URL 去重', () => {
    document.body.innerHTML = `
      <video poster="/p/b.jpg">
        <source src="/v/b.mp4" type="video/mp4">
        <source src="/v/b.webm" type="video/webm">
      </video>
      <video src="/v/b.mp4"></video>
    `;
    const result = collectPageVideos();
    expect(result.videos.map((v) => v.url)).toEqual([resolveUrl('/v/b.mp4'), resolveUrl('/v/b.webm')]);
    expect(result.videos[0]!.poster).toBe(resolveUrl('/p/b.jpg'));
  });

  it('保留 blob: 地址原样返回（交由合并阶段标记不支持），忽略 data:', () => {
    document.body.innerHTML = `
      <video src="blob:https://www.zhihu.com/1234-5678"></video>
      <video src="data:video/mp4;base64,AAAA"></video>
    `;
    const result = collectPageVideos();
    expect(result.videos.map((v) => v.url)).toEqual(['blob:https://www.zhihu.com/1234-5678']);
  });

  it('没有视频时返回空列表；直播流时长为 Infinity 记为 0', () => {
    expect(collectPageVideos().videos).toEqual([]);

    document.body.innerHTML = `<video src="/live.mp4"></video>`;
    fakeMedia(document.querySelector('video') as HTMLVideoElement, { duration: Infinity });
    expect(collectPageVideos().videos[0]!.duration).toBe(0);
  });
});
