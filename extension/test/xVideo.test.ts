import { describe, expect, it } from 'vitest';
import { createDiagLogger, DIAG_EVENTS, storeSink, type DiagEntry } from '../src/lib/diagLog';
import { formatBytes, type FrameScan, type XVideoSpot } from '../src/lib/video';
import { discoverVideos } from '../src/lib/videoDiscover';
import {
  fetchTweetVideos,
  isXPage,
  matchSpotVideos,
  mediaIdFromUrl,
  parseTweetResult,
  resolveXSpots,
  scopeXCandidatesToPage,
  syndicationToken,
  syndicationUrl,
  tweetIdFromUrl,
  variantLabel,
  type XTweetVideos,
} from '../src/lib/xVideo';
import fixtures from './fixtures/xTweets.json';

const SINGLE_ID = '719944021058060289';
const MIXED_ID = '1577855540407197696';
const SINGLE_POSTER = 'https://pbs.twimg.com/ext_tw_video_thumb/717462543795523584/pu/img/UzE7ECvE6Y8tbfwd.jpg';

function okTweet(id: string, json: unknown): Extract<XTweetVideos, { ok: true }> {
  const parsed = parseTweetResult(id, json);
  if (!parsed.ok) throw new Error(`expected a tweet, got ${parsed.reason}`);
  return parsed;
}

function variant(width: number, height: number, bitrate: number, mediaId = '100') {
  return {
    bitrate,
    content_type: 'video/mp4',
    url: `https://video.twimg.com/ext_tw_video/${mediaId}/pu/vid/avc1/${width}x${height}/f.mp4?tag=12`,
  };
}

function videoMedia(mediaId: string, variants: unknown[]) {
  return {
    type: 'video',
    media_url_https: `https://pbs.twimg.com/ext_tw_video_thumb/${mediaId}/pu/img/p.jpg`,
    video_info: { duration_millis: 10_000, variants },
  };
}

describe('X 页面与推文 ID', () => {
  it('识别 x.com / twitter.com 及其子域名', () => {
    expect(isXPage('https://x.com/home')).toBe(true);
    expect(isXPage('https://mobile.twitter.com/a/status/1')).toBe(true);
    expect(isXPage('https://notx.com/')).toBe(false);
    expect(isXPage('not a url')).toBe(false);
  });

  it('只从推文详情页地址里取推文 ID', () => {
    expect(tweetIdFromUrl('https://x.com/user/status/1577855540407197696?s=20')).toBe(MIXED_ID);
    expect(tweetIdFromUrl('https://x.com/home')).toBe('');
    expect(tweetIdFromUrl('https://example.com/user/status/123')).toBe('');
  });

  it('token 与真实接口接受的值一致', () => {
    expect(syndicationToken(SINGLE_ID)).toBe('1qtrrnvqpw');
    expect(syndicationToken(MIXED_ID)).toBe('3toz99oivuy');
    expect(syndicationUrl(SINGLE_ID)).toBe(
      'https://cdn.syndication.twimg.com/tweet-result?id=719944021058060289&token=1qtrrnvqpw&lang=en',
    );
  });

  it('从视频与封面地址里取媒体 ID', () => {
    expect(mediaIdFromUrl(SINGLE_POSTER)).toBe('717462543795523584');
    expect(mediaIdFromUrl('https://video.twimg.com/amplify_video/42/vid/avc1/1280x720/a.mp4')).toBe('42');
    expect(mediaIdFromUrl('https://video.twimg.com/tweet_video/FooBar.mp4')).toBe('');
  });
});

describe('parseTweetResult', () => {
  it('只留 MP4 档位，清晰度从高到低，分辨率取自地址', () => {
    const tweet = okTweet(SINGLE_ID, fixtures.single);
    expect(tweet.author).toBe('CaptainAmerica');
    expect(tweet.videos).toHaveLength(1);
    const video = tweet.videos[0]!;
    expect(video.mediaId).toBe('717462543795523584');
    expect(video.poster).toBe(SINGLE_POSTER);
    expect(video.duration).toBe(3);
    expect(video.variants.map((v) => [v.width, v.height, v.bitrate])).toEqual([
      [1280, 720, 2176000],
      [640, 360, 832000],
      [320, 180, 320000],
    ]);
    expect(video.variants.every((v) => v.url.endsWith('.mp4'))).toBe(true);
  });

  it('图片不算视频', () => {
    const tweet = okTweet(MIXED_ID, fixtures.photoAndVideo);
    expect(tweet.videos).toHaveLength(1);
    expect(tweet.videos[0]!.variants[0]).toMatchObject({ width: 720, height: 900, bitrate: 2176000 });
  });

  it('分辨率相同时码率高的在前；地址里没有分辨率的排最后', () => {
    const tweet = okTweet('1', {
      __typename: 'Tweet',
      text: '',
      user: { screen_name: 'a' },
      mediaDetails: [
        videoMedia('100', [
          { bitrate: 0, content_type: 'video/mp4', url: 'https://video.twimg.com/tweet_video/x.mp4' },
          variant(1280, 720, 2_000_000),
          variant(1280, 720, 5_000_000),
          { content_type: 'application/x-mpegURL', url: 'https://video.twimg.com/ext_tw_video/100/pu/pl/a.m3u8' },
        ]),
      ],
    });
    expect(tweet.videos[0]!.variants.map((v) => v.bitrate)).toEqual([5_000_000, 2_000_000, 0]);
  });

  it('带出引用推文里的视频', () => {
    const tweet = okTweet('1', {
      __typename: 'Tweet',
      text: '看这个',
      user: { screen_name: 'outer' },
      quoted_tweet: { mediaDetails: [videoMedia('200', [variant(640, 360, 800_000, '200')])] },
    });
    expect(tweet.videos.map((v) => v.mediaId)).toEqual(['200']);
  });

  it('已删除 / 不可见的推文与非预期的返回都算不可用', () => {
    expect(parseTweetResult('1', fixtures.tombstone)).toMatchObject({ ok: false, reason: 'unavailable' });
    expect(parseTweetResult('1', {})).toMatchObject({ ok: false, reason: 'unavailable' });
    expect(parseTweetResult('1', null)).toMatchObject({ ok: false, reason: 'unavailable' });
  });

  it('没有视频的推文返回空列表', () => {
    expect(okTweet('1', { __typename: 'Tweet', text: 'hi', user: {} }).videos).toEqual([]);
  });
});

describe('fetchTweetVideos', () => {
  const respond = (body: string, status = 200) => (async () => new Response(body, { status })) as typeof fetch;

  it('请求 syndication 接口且不带 cookie', async () => {
    const calls: Array<{ url: string; init?: RequestInit }> = [];
    const fetchImpl = (async (input: RequestInfo | URL, init?: RequestInit) => {
      calls.push({ url: String(input), init });
      return new Response(JSON.stringify(fixtures.single));
    }) as typeof fetch;
    const result = await fetchTweetVideos(SINGLE_ID, fetchImpl);
    expect(result.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(syndicationUrl(SINGLE_ID));
    expect(calls[0]!.init?.credentials).toBe('omit');
  });

  it('404 算不可用，其他状态码、断网、非 JSON 各自报错', async () => {
    expect(await fetchTweetVideos('1', respond('', 404))).toMatchObject({ ok: false, reason: 'unavailable' });
    expect(await fetchTweetVideos('1', respond('', 429))).toMatchObject({ ok: false, reason: 'http', message: 'HTTP 429' });
    expect(await fetchTweetVideos('1', respond('<html>'))).toMatchObject({ ok: false, reason: 'invalid' });
    const offline = (async () => {
      throw new TypeError('Failed to fetch');
    }) as typeof fetch;
    expect(await fetchTweetVideos('1', offline)).toMatchObject({ ok: false, reason: 'network', message: 'Failed to fetch' });
  });
});

describe('页面视频位 → 可保存的视频', () => {
  const twoVideos = okTweet('9', {
    __typename: 'Tweet',
    text: '两个视频',
    user: { screen_name: 'multi' },
    mediaDetails: [
      videoMedia('100', [variant(1280, 720, 2_000_000, '100')]),
      videoMedia('200', [variant(640, 360, 800_000, '200')]),
    ],
  });
  const spot = (tweetId: string, poster = '', src = ''): XVideoSpot => ({ tweetId, poster, src });
  const posterOf = (mediaId: string) => `https://pbs.twimg.com/ext_tw_video_thumb/${mediaId}/pu/img/p.jpg`;

  it('按封面的媒体 ID 认出是推文里的哪个视频', () => {
    expect(matchSpotVideos(twoVideos.videos, spot('9', posterOf('200'))).map((v) => v.mediaId)).toEqual(['200']);
  });

  it('封面配不上：只有一个视频就是它，有多个就不猜', () => {
    const one = okTweet(SINGLE_ID, fixtures.single).videos;
    expect(matchSpotVideos(one, spot(SINGLE_ID, posterOf('999')))).toHaveLength(1);
    expect(matchSpotVideos(twoVideos.videos, spot('9', posterOf('999')))).toEqual([]);
  });

  it('页面上没给封面时列出这条推文的全部视频', () => {
    expect(matchSpotVideos(twoVideos.videos, spot('9'))).toHaveLength(2);
  });

  it('候选默认是最高清晰度，带全部档位、推文标题与推文地址', async () => {
    const result = await resolveXSpots([spot(SINGLE_ID, SINGLE_POSTER)], async (id) => parseTweetResult(id, fixtures.single));
    expect(result.unavailable).toBe(0);
    expect(result.candidates).toHaveLength(1);
    const candidate = result.candidates[0]!;
    expect(candidate.url).toContain('/1280x720/');
    expect(candidate).toMatchObject({
      status: 'ok',
      width: 1280,
      height: 720,
      duration: 3,
      poster: SINGLE_POSTER,
      tweetId: SINGLE_ID,
      sourceUrl: `https://x.com/CaptainAmerica/status/${SINGLE_ID}`,
      title: '@CaptainAmerica：@King0fNerd Are you sure you made the ri…',
    });
    expect(candidate.variants?.map((v) => v.height)).toEqual([720, 360, 180]);
  });

  it('记下页面上播放这个视频的 blob: 地址；分不清是哪个视频时不记', async () => {
    const result = await resolveXSpots(
      [
        { tweetId: SINGLE_ID, poster: SINGLE_POSTER, src: 'blob:https://x.com/1' },
        { tweetId: '9', poster: '', src: 'blob:https://x.com/9' },
      ],
      async (id) => (id === '9' ? twoVideos : parseTweetResult(id, fixtures.single)),
    );
    expect(result.candidates.map((c) => c.blobSrcs)).toEqual([['blob:https://x.com/1'], undefined, undefined]);
  });

  it('同一个视频出现在多个视频位时记下全部 blob: 地址', async () => {
    const result = await resolveXSpots(
      [
        { tweetId: '9', poster: posterOf('100'), src: 'blob:https://x.com/a' },
        { tweetId: '8', poster: posterOf('100'), src: 'blob:https://x.com/b' },
      ],
      async () => twoVideos,
    );
    expect(result.candidates).toHaveLength(1);
    expect(result.candidates[0]!.blobSrcs).toEqual(['blob:https://x.com/a', 'blob:https://x.com/b']);
  });

  it('同一条推文只请求一次，同一个视频只列一次', async () => {
    let calls = 0;
    const result = await resolveXSpots(
      [spot('9', posterOf('100')), spot('9', posterOf('200')), spot('9')],
      async () => {
        calls += 1;
        return twoVideos;
      },
    );
    expect(calls).toBe(1);
    expect(result.candidates.map((c) => mediaIdFromUrl(c.url))).toEqual(['100', '200']);
  });

  it('取不到的推文计入 unavailable 并记下原因，不影响其他推文', async () => {
    const result = await resolveXSpots([spot('1'), spot(SINGLE_ID)], async (id) =>
      id === '1' ? parseTweetResult(id, fixtures.tombstone) : parseTweetResult(id, fixtures.single),
    );
    expect(result.candidates).toHaveLength(1);
    expect(result.unavailable).toBe(1);
    expect(result.failures).toEqual([expect.objectContaining({ tweetId: '1', reason: 'unavailable' })]);
  });
});

describe('discoverVideos：X 页面', () => {
  const quietConsole = { info() {}, warn() {}, error() {} };
  function memoryLogger() {
    const entries: DiagEntry[] = [];
    const store = { load: async () => entries, save: async (next: DiagEntry[]) => void entries.splice(0, entries.length, ...next) };
    return { entries, logger: createDiagLogger(storeSink(store), quietConsole) };
  }
  const blob = 'blob:https://x.com/1111';
  const frames: FrameScan[] = [
    {
      frameId: 0,
      frameUrl: 'https://x.com/home',
      videos: [{ url: blob, poster: SINGLE_POSTER, duration: 0, width: 0, height: 0 }],
      xSpots: [
        { tweetId: SINGLE_ID, poster: SINGLE_POSTER, src: blob },
        { tweetId: '1', poster: '', src: '' },
      ],
    },
  ];
  const sniffed = [
    { url: 'https://video.twimg.com/ext_tw_video/717462543795523584/pu/pl/S.m3u8', type: 'xmlhttprequest', at: 1 },
    { url: 'https://video.twimg.com/ext_tw_video/717462543795523584/pu/vid/avc1/0/0/1280x720/init.mp4', type: 'xmlhttprequest', at: 2 },
    { url: 'https://cdn.example.com/other.mp4', type: 'media', at: 3 },
  ];
  const fetchTweet = async (id: string) =>
    id === '1' ? parseTweetResult(id, fixtures.tombstone) : parseTweetResult(id, fixtures.single);

  it('blob: 与嗅探到的清单 / 分片换成直链 MP4，取不到的另外计数', async () => {
    const { entries, logger } = memoryLogger();
    const result = await discoverVideos(7, 'https://x.com/home', {
      loadSniffed: async () => sniffed,
      scanFrames: async () => frames,
      fetchTweetVideos: fetchTweet,
      logger,
    });
    await logger.flushed();
    expect(result.candidates.map((c) => c.url)).toEqual([
      expect.stringContaining('/1280x720/'),
      'https://cdn.example.com/other.mp4',
    ]);
    expect(result.candidates[0]!.variants).toHaveLength(3);
    expect(result.blobs).toEqual([]);
    expect(result.hls).toEqual([]);
    expect(result.xUnavailable).toBe(1);
    expect(result.pageBlobs).toEqual([]);
    expect(result.xSpotBlobs).toEqual([blob]);
    expect(entries.some((e) => e.event === DIAG_EVENTS.xVideoUnavailable)).toBe(true);
    expect(entries.some((e) => e.event === DIAG_EVENTS.noVideo)).toBe(false);
  });

  it('其他网站不请求推文接口，blob: 与 HLS 照旧标记', async () => {
    const { logger } = memoryLogger();
    let calls = 0;
    const result = await discoverVideos(7, 'https://example.com/', {
      loadSniffed: async () => sniffed,
      scanFrames: async () => frames,
      fetchTweetVideos: async (id) => {
        calls += 1;
        return fetchTweet(id);
      },
      logger,
    });
    expect(calls).toBe(0);
    expect(result.blobs).toEqual([blob]);
    expect(result.hls).toHaveLength(1);
    expect(result.xUnavailable).toBeUndefined();
  });
});

describe('scopeXCandidatesToPage', () => {
  const candidate = (url: string, tweetId?: string) => ({
    url,
    poster: '',
    duration: 0,
    width: 0,
    height: 0,
    sources: ['scan' as const],
    status: 'ok' as const,
    ...(tweetId ? { tweetId } : {}),
  });
  const merged = { candidates: [candidate('a', '1'), candidate('b', '2'), candidate('c')], blobs: [], hls: [] };
  const urls = (pageUrl: string) => scopeXCandidatesToPage(merged, pageUrl).candidates.map((c) => c.url);

  it('推文详情页只留这条推文的视频', () => {
    expect(urls('https://x.com/u/status/1')).toEqual(['a', 'c']);
  });

  it('信息流不带任何推文视频', () => {
    expect(urls('https://x.com/home')).toEqual(['c']);
  });

  it('其他网站原样返回', () => {
    expect(urls('https://example.com/')).toEqual(['a', 'b', 'c']);
  });

  it('配上正文占位（blob: 地址相同）的推文视频无论在哪个页面都保留', () => {
    const withBlobs = {
      ...merged,
      candidates: [
        { ...candidate('a', '1'), blobSrcs: ['blob:https://x.com/a'] },
        { ...candidate('b', '2'), blobSrcs: ['blob:https://x.com/b'] },
        candidate('c'),
      ],
    };
    const slots = [{ src: 'blob:https://x.com/b' }];
    const kept = (pageUrl: string) => scopeXCandidatesToPage(withBlobs, pageUrl, slots).candidates.map((c) => c.url);
    expect(kept('https://x.com/home')).toEqual(['b', 'c']);
    expect(kept('https://x.com/u/status/1')).toEqual(['a', 'b', 'c']);
  });
});

describe('variantLabel', () => {
  it('分辨率 · 码率 · 预估大小', () => {
    const label = variantLabel({ url: 'u', width: 1280, height: 720, bitrate: 2_176_000 }, 30, formatBytes);
    expect(label).toBe('1280×720 · 2176 kbps · 约 7.8 MB');
  });

  it('缺什么就省略什么', () => {
    expect(variantLabel({ url: 'u', width: 1280, height: 720, bitrate: 0 }, 30, formatBytes)).toBe('1280×720');
    expect(variantLabel({ url: 'u', width: 0, height: 0, bitrate: 832_000 }, 0, formatBytes)).toBe('832 kbps');
    expect(variantLabel({ url: 'u', width: 0, height: 0, bitrate: 0 }, 0, formatBytes)).toBe('默认清晰度');
  });
});
