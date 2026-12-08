// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://x.com/someone/status/777"}
import { describe, expect, it } from 'vitest';
import { collectPageVideos } from '../src/lib/videoCollect';

describe('collectPageVideos：X 推文详情页', () => {
  it('不在 article 里的播放器（全屏 / 沉浸式播放）用地址栏的推文 ID', () => {
    document.body.innerHTML = `<div data-testid="videoPlayer"><video src="blob:https://x.com/ffff"></video></div>`;
    expect(collectPageVideos().xSpots).toEqual([{ tweetId: '777', poster: '', src: 'blob:https://x.com/ffff' }]);
  });
});
