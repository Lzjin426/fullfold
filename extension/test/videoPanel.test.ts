// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://x.com/home"}
import { afterEach, describe, expect, it, vi } from 'vitest';
import { VIDEO_MSG, type VideoSaveRequest } from '../src/lib/videoJob';
import { initVideoPanel } from '../src/popup/videos';
import fixtures from './fixtures/xTweets.json';

const TWEET_ID = '719944021058060289';
const POSTER = 'https://pbs.twimg.com/ext_tw_video_thumb/717462543795523584/pu/img/UzE7ECvE6Y8tbfwd.jpg';
const TAB = { id: 1, url: 'https://x.com/home', title: '主页 / X' } as chrome.tabs.Tab;

interface Harness {
  saved: VideoSaveRequest[];
  fetched: string[];
  scan(): Promise<void>;
}

function mountPanel(tweetJson: unknown, xSpots: unknown[]): Harness {
  document.body.innerHTML = `
    <span id="video-count"></span><span id="video-pill"></span>
    <div id="video-list"></div><div id="video-jobs"></div>
    <button id="video-rescan-btn"></button><button id="copy-diag-btn"></button><button id="save-videos-btn"></button>`;
  const harness: Harness = { saved: [], fetched: [], scan: async () => {} };
  const area = { get: async () => ({}), set: async () => {}, remove: async () => {} };
  vi.stubGlobal('chrome', {
    storage: { local: area, session: area, onChanged: { addListener: () => {} } },
    runtime: {
      sendMessage: async (message: { type: string; requests?: VideoSaveRequest[] }) => {
        if (message.type !== VIDEO_MSG.save) return undefined;
        harness.saved.push(...(message.requests ?? []));
        return { ok: true, jobIds: ['job-1'] };
      },
    },
    scripting: {
      executeScript: async () => [
        { frameId: 0, result: { frameUrl: TAB.url, pageTitle: TAB.title, videos: [], xSpots } },
      ],
    },
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL) => {
    harness.fetched.push(String(input));
    return new Response(JSON.stringify(tweetJson));
  });
  const panel = initVideoPanel({
    getTab: () => TAB,
    getOptions: () => ({}) as never,
    showMessage: () => {},
    isSelectionMode: () => false,
  });
  harness.scan = panel.scan;
  return harness;
}

const qualitySelect = () => document.querySelector<HTMLSelectElement>('select.video-quality');

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = '';
});

describe('弹窗视频面板：X 视频清晰度', () => {
  it('信息流里的视频列出全部档位，默认最高，保存时记到它自己的推文上', async () => {
    const harness = mountPanel(fixtures.single, [{ tweetId: TWEET_ID, poster: POSTER, src: 'blob:https://x.com/1' }]);
    await harness.scan();

    const select = qualitySelect()!;
    expect(Array.from(select.options).map((o) => o.textContent)).toEqual([
      expect.stringMatching(/^1280×720 · 2176 kbps/),
      expect.stringMatching(/^640×360 · 832 kbps/),
      expect.stringMatching(/^320×180 · 320 kbps/),
    ]);
    expect(select.selectedIndex).toBe(0);
    expect(document.querySelector('.video-name')?.textContent).toMatch(/^@CaptainAmerica：/);
    expect(document.getElementById('video-count')?.textContent).toBe('1/1 可保存');

    document.getElementById('save-videos-btn')!.click();
    await vi.waitFor(() => expect(harness.saved).toHaveLength(1));
    expect(harness.saved[0]!.videoUrl).toContain('/1280x720/');
    expect(harness.saved[0]!.pageUrl).toBe(`https://x.com/CaptainAmerica/status/${TWEET_ID}`);
  });

  it('改选低档位后按所选地址保存', async () => {
    const harness = mountPanel(fixtures.single, [{ tweetId: TWEET_ID, poster: POSTER, src: '' }]);
    await harness.scan();

    const select = qualitySelect()!;
    select.selectedIndex = 2;
    select.dispatchEvent(new Event('change'));
    document.getElementById('save-videos-btn')!.click();
    await vi.waitFor(() => expect(harness.saved).toHaveLength(1));
    expect(harness.saved[0]!.videoUrl).toContain('/320x180/');
  });

  it('拿不到下载地址时只提示，不列出不能保存的条目', async () => {
    const harness = mountPanel(fixtures.tombstone, [{ tweetId: '1', poster: '', src: 'blob:https://x.com/1' }]);
    await harness.scan();

    expect(harness.fetched).toHaveLength(1);
    expect(qualitySelect()).toBeNull();
    expect(document.querySelectorAll('.video-item')).toHaveLength(0);
    expect(document.getElementById('video-list')?.textContent).toContain('发现 1 个 X 视频，但无法获取下载地址');
    expect((document.getElementById('save-videos-btn') as HTMLButtonElement).disabled).toBe(true);
  });
});

/** 只含一个视频的推文接口返回，媒体 ID 与封面里的一致 */
function tweetJson(tweetId: string, mediaId: string): unknown {
  return {
    __typename: 'Tweet',
    id_str: tweetId,
    text: `推文 ${tweetId}`,
    user: { screen_name: `user${tweetId}` },
    mediaDetails: [
      {
        type: 'video',
        media_url_https: posterOf(mediaId),
        video_info: {
          duration_millis: 5000,
          variants: [
            { bitrate: 2_176_000, content_type: 'video/mp4', url: `https://video.twimg.com/ext_tw_video/${mediaId}/pu/vid/1280x720/v.mp4` },
          ],
        },
      },
    ],
  };
}

function posterOf(mediaId: string): string {
  return `https://pbs.twimg.com/ext_tw_video_thumb/${mediaId}/pu/img/p.jpg`;
}

function tweetHtml(tweetId: string, mediaId: string): string {
  return `
    <article>
      <a href="/user${tweetId}/status/${tweetId}"><time datetime="2026-01-01T00:00:00.000Z">1月1日</time></a>
      <div data-testid="videoPlayer"><video src="blob:https://x.com/${mediaId}" poster="${posterOf(mediaId)}"></video></div>
    </article>`;
}

interface PageHarness {
  selectionMode: boolean;
  scan(): Promise<void>;
}

/** 真实运行 collectPageVideos：页面上三条带视频的推文，另有一个嗅探到的地址 */
function mountPanelOnPage(): PageHarness {
  document.body.innerHTML = `
    <main id="page">${tweetHtml('111', '100')}${tweetHtml('222', '200')}${tweetHtml('333', '300')}</main>
    <span id="video-count"></span><span id="video-pill"></span>
    <div id="video-list"></div><div id="video-jobs"></div>
    <button id="video-rescan-btn"></button><button id="copy-diag-btn"></button><button id="save-videos-btn"></button>`;
  const harness: PageHarness = { selectionMode: true, scan: async () => {} };
  const session: Record<string, unknown> = {
    'Fullfold.sniff.1': { pageUrl: TAB.url, items: [{ url: 'https://cdn.example.com/sniffed.mp4', type: 'media', at: 1 }] },
  };
  const area = {
    get: async (key: string) => (key in session ? { [key]: session[key] } : {}),
    set: async () => {},
    remove: async () => {},
  };
  vi.stubGlobal('chrome', {
    storage: { local: area, session: area, onChanged: { addListener: () => {} } },
    runtime: { sendMessage: async () => undefined },
    scripting: {
      executeScript: async (injection: { func: (...args: unknown[]) => unknown; args?: unknown[] }) => [
        { frameId: 0, result: injection.func(...(injection.args ?? [])) },
      ],
    },
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL) => {
    const tweetId = new URL(String(input)).searchParams.get('id') ?? '';
    const mediaId = `${tweetId.slice(0, 1)}00`;
    return new Response(JSON.stringify(tweetJson(tweetId, mediaId)));
  });
  const panel = initVideoPanel({
    getTab: () => TAB,
    getOptions: () => ({}) as never,
    showMessage: () => {},
    isSelectionMode: () => harness.selectionMode,
  });
  harness.scan = panel.scan;
  return harness;
}

function selectNode(node: Node): void {
  const range = document.createRange();
  range.selectNodeContents(node);
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
}

const listedNames = () => Array.from(document.querySelectorAll('.video-name')).map((node) => node.textContent);
const checkedNames = () =>
  Array.from(document.querySelectorAll('.video-item'))
    .filter((item) => item.querySelector<HTMLInputElement>('input[type="checkbox"]')!.checked)
    .map((item) => item.querySelector('.video-name')!.textContent);

describe('弹窗视频面板：跟随选区 / 整页模式', () => {
  it('选区模式只列、只勾选区内的视频；切到整页后重扫为全部', async () => {
    const harness = mountPanelOnPage();
    selectNode(document.querySelectorAll('article')[1]!);
    await harness.scan();

    expect(listedNames()).toEqual(['@user222：推文 222']);
    expect(checkedNames()).toEqual(['@user222：推文 222']);

    harness.selectionMode = false;
    await harness.scan();
    expect(listedNames()).toEqual([
      '@user111：推文 111',
      '@user222：推文 222',
      '@user333：推文 333',
      'cdn.example.com/sniffed.mp4',
    ]);
    expect(checkedNames()).toHaveLength(4);
  });

  it('选区里没有视频时提示可切到整页', async () => {
    const harness = mountPanelOnPage();
    window.getSelection()!.removeAllRanges();
    await harness.scan();
    expect(document.querySelectorAll('.video-item')).toHaveLength(0);
    expect(document.getElementById('video-list')?.textContent).toContain('选区内没有发现视频');
  });

  it('扫描进行中切换模式：只显示最后一次扫描的结果', async () => {
    const harness = mountPanelOnPage();
    selectNode(document.querySelectorAll('article')[1]!);
    // 第一次（选区）扫描卡住，等第二次（整页）扫描结束后才返回
    const scripting = (globalThis as unknown as { chrome: { scripting: { executeScript: (i: never) => Promise<unknown> } } })
      .chrome.scripting;
    const realExecute = scripting.executeScript;
    let release = (): void => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    let calls = 0;
    scripting.executeScript = async (injection: never) => {
      calls += 1;
      const result = realExecute(injection);
      if (calls === 1) await held;
      return result;
    };

    const first = harness.scan();
    harness.selectionMode = false;
    await harness.scan();
    release();
    await first;
    expect(listedNames()).toHaveLength(4);
  });
});
