// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://x.com/home"}
import { beforeEach, describe, expect, it } from 'vitest';
import { collectPageVideos } from '../src/lib/videoCollect';

const POSTER_A = 'https://pbs.twimg.com/ext_tw_video_thumb/100/pu/img/a.jpg';
const POSTER_B = 'https://pbs.twimg.com/amplify_video_thumb/200/img/b.jpg';

function tweet(id: string, media: string): string {
  return `
    <article>
      <a href="/someone/status/${id}"><time datetime="2026-01-01T00:00:00.000Z">1月1日</time></a>
      ${media}
    </article>`;
}

beforeEach(() => {
  document.body.innerHTML = '';
});

describe('collectPageVideos：X 信息流', () => {
  it('每个视频位记下所在推文的 ID、封面与 blob: 地址', () => {
    document.body.innerHTML =
      tweet('111', `<div data-testid="videoPlayer"><video src="blob:https://x.com/aaaa" poster="${POSTER_A}"></video></div>`) +
      tweet('222', `<div data-testid="videoPlayer"><video src="blob:https://x.com/bbbb" poster="${POSTER_B}"></video></div>`);
    expect(collectPageVideos().xSpots).toEqual([
      { tweetId: '111', poster: POSTER_A, src: 'blob:https://x.com/aaaa' },
      { tweetId: '222', poster: POSTER_B, src: 'blob:https://x.com/bbbb' },
    ]);
  });

  it('还没开始播放（只有封面图、没有 <video>）的播放器也算', () => {
    document.body.innerHTML = tweet('333', `<div data-testid="videoPlayer"><img src="${POSTER_A}"></div>`);
    expect(collectPageVideos().xSpots).toEqual([{ tweetId: '333', poster: POSTER_A, src: '' }]);
  });

  it('推文 ID 取时间戳链接，不取正文里引用的其他推文链接', () => {
    document.body.innerHTML = `
      <article>
        <a href="/other/status/999">引用</a>
        <a href="/someone/status/444/analytics">浏览量</a>
        <a href="/someone/status/444"><time datetime="2026-01-01T00:00:00.000Z">1月1日</time></a>
        <video src="blob:https://x.com/cccc"></video>
      </article>`;
    expect(collectPageVideos().xSpots.map((s) => s.tweetId)).toEqual(['444']);
  });

  it('跳过有直链的视频（GIF）和没有推文链接的广告', () => {
    document.body.innerHTML =
      tweet('555', `<video src="https://video.twimg.com/tweet_video/gif.mp4"></video>`) +
      `<article><video src="blob:https://x.com/dddd"></video></article>`;
    const result = collectPageVideos();
    expect(result.xSpots).toEqual([]);
    expect(result.videos.map((v) => v.url)).toEqual([
      'https://video.twimg.com/tweet_video/gif.mp4',
      'blob:https://x.com/dddd',
    ]);
  });

  it('同一条推文的同一个视频只记一次', () => {
    const player = `<div data-testid="videoPlayer"><video src="blob:https://x.com/eeee" poster="${POSTER_A}"></video></div>`;
    document.body.innerHTML = tweet('666', player) + tweet('666', player);
    expect(collectPageVideos().xSpots).toHaveLength(1);
  });
});

describe('collectPageVideos：只收选区内的视频', () => {
  const twoTweets = () => {
    document.body.innerHTML =
      tweet('111', `<div data-testid="videoPlayer"><video src="blob:https://x.com/aaaa" poster="${POSTER_A}"></video></div>`) +
      tweet('222', `<div data-testid="videoPlayer"><video src="blob:https://x.com/bbbb" poster="${POSTER_B}"></video></div>`) +
      tweet('333', `<div data-testid="videoPlayer"><img src="${POSTER_A}"></div>`);
    return Array.from(document.querySelectorAll('article'));
  };
  const select = (node: Node): void => {
    const range = document.createRange();
    range.selectNodeContents(node);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
  };

  it('选区只含第二条推文时，只返回它的视频位与视频', () => {
    const articles = twoTweets();
    select(articles[1]!);
    const result = collectPageVideos({ selectionOnly: true });
    expect(result.xSpots).toEqual([{ tweetId: '222', poster: POSTER_B, src: 'blob:https://x.com/bbbb' }]);
    expect(result.videos.map((v) => v.url)).toEqual(['blob:https://x.com/bbbb']);
  });

  it('选区跨两条推文时两条都算；还没有 <video> 的播放器按外壳判断', () => {
    const articles = twoTweets();
    const range = document.createRange();
    range.setStart(articles[1]!, 0);
    range.setEnd(articles[2]!, articles[2]!.childNodes.length);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    expect(collectPageVideos({ selectionOnly: true }).xSpots.map((s) => s.tweetId)).toEqual(['222', '333']);
  });

  it('没有选区时一个也不收；不传参数照旧收整页', () => {
    twoTweets();
    window.getSelection()!.removeAllRanges();
    expect(collectPageVideos({ selectionOnly: true })).toMatchObject({ videos: [], xSpots: [] });
    expect(collectPageVideos().xSpots).toHaveLength(3);
  });
});
