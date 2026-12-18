// @vitest-environment jsdom
/**
 * 回归：右键「存入 Fullfold（剪藏网页）」与快捷键和弹窗共用统一剪藏任务。
 *
 * 触发 background 的真实 contextMenus 监听后：文章载荷必须带上 payload.video；
 * 会话转交严格服从 storage 里的 VIDEO_AUTO_SESSION_KEY（默认开启，关闭则不转交）。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MENU_SAVE_ARTICLE, MENU_SAVE_IMAGE } from '../src/lib/menus';

const X_URL = 'https://x.com/alice/status/1876345801234567890';

const videoItem = {
  id: 'v1',
  pageUrl: X_URL,
  mediaUrl: 'https://video.twimg.com/ext_tw_video/1876345801234567890/pu/vid/1280x720/example.mp4',
  poster: 'https://pbs.twimg.com/cover.jpg',
  platform: 'x',
  durationMs: 33000,
};

const articleOutput = {
  url: X_URL,
  title: '带视频的帖子',
  iconCandidates: [],
  extraction: {
    ok: true as const,
    article: {
      title: '带视频的帖子',
      site: 'x.com',
      author: 'alice',
      published_at: null,
      excerpt: '带视频的正文',
      markdown: '# 带视频的帖子\n\n正文。\n\n<video data-ff-id="v1" poster="https://pbs.twimg.com/cover.jpg"></video>',
      html: '<h1>带视频的帖子</h1><p>正文。</p>',
      snapshotHtml: '<!doctype html><html><body><p>正文。</p></body></html>',
      text: '带视频的帖子 正文。',
      cover: null,
      inlineImages: [],
      videos: [videoItem],
    },
  },
};

const videoInfo = {
  hasVideo: true,
  durationMs: 33000,
  mediaUrl: 'https://video.twimg.com/ext_tw_video/1876345801234567890/pu/vid/1280x720/example.mp4',
  poster: 'https://pbs.twimg.com/cover.jpg',
  pageUrl: X_URL,
};

interface Control {
  autoSession: boolean;
  captureBodies: Array<Record<string, unknown>>;
  sessionBodies: Array<Record<string, unknown>>;
  imageLookup?: Record<string, unknown> | null;
  failImageUrls?: string[];
  fetchedImageUrls?: string[];
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

interface BackgroundBridge {
  clickArticleMenu: () => void;
  clickImageMenu: (srcUrl: string) => void;
}

function installChrome(control: Control): BackgroundBridge {
  const contextMenuListeners: Array<
    (info: { menuItemId: string; srcUrl?: string }, tab: chrome.tabs.Tab) => void
  > = [];
  const noopEvent = { addListener: () => undefined, removeListener: () => undefined };
  const store: Record<string, unknown> = {
    'Fullfold.bridgeToken': 'token-1',
    'Fullfold.videoAutoSession': control.autoSession,
  };
  const tab = {
    id: 7,
    url: X_URL,
    title: '带视频的帖子',
    favIconUrl: 'https://abs.twimg.com/favicon.ico',
    active: true,
  };
  const profile = {
    contextMenus: {
      removeAll: async () => undefined,
      update: () => undefined,
      create: () => undefined,
      onClicked: {
        addListener: (fn: (info: { menuItemId: string; srcUrl?: string }, tab: chrome.tabs.Tab) => void) => {
          contextMenuListeners.push(fn);
        },
      },
    },
    commands: { onCommand: noopEvent },
    alarms: { onAlarm: noopEvent, create: () => undefined, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: noopEvent,
      onStartup: noopEvent,
      onMessage: noopEvent,
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
    },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: { create: () => 'notice-id', onClicked: noopEvent },
    storage: {
      local: {
        get: async (keys: string | string[]) => {
          const list = Array.isArray(keys) ? keys : [keys];
          const out: Record<string, unknown> = {};
          for (const key of list) {
            if (key in store) out[key] = store[key];
          }
          return out;
        },
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string | string[]) => {
          for (const item of Array.isArray(key) ? key : [key]) delete store[item];
        },
      },
    },
    tabs: {
      query: async () => [tab],
      captureVisibleTab: async () => 'data:image/png;base64,AA==',
    },
    cookies: {
      getAll: async () => [{ name: 'auth_token', value: 'cookie-value' }],
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        if (opts.files) return [{ result: true }];
        const source = String(opts.func ?? '');
        if (source.includes('document.images')) return [{ result: control.imageLookup ?? null }];
        if (source.includes('probeSitePage')) return [{ result: null }];
        if (source.includes('collectCurrentPageImages')) return [{ result: null }];
        if (source.includes('collectPageVideo')) return [{ result: videoInfo }];
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('extractCurrentPage')) return [{ result: articleOutput }];
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: true }];
      },
    },
  };
  vi.stubGlobal('chrome', profile);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (!url.includes('/v1/')) control.fetchedImageUrls?.push(url);
    if (control.failImageUrls?.includes(url)) return new Response('', { status: 403 });
    if (url.includes('/v1/health')) {
      return json({ app: 'fullfold', protocol: 4, library: '演示库', inbox: 0 });
    }
    if (url.includes('/v1/status')) {
      return json({ library: '演示库', inbox: 0, version: '0.2.6', folders: [], tags: [] });
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/video/session-cookies')) {
      control.sessionBodies.push(
        JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}')),
      );
      return json({ ok: true });
    }
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.captureBodies.push(body as Record<string, unknown>);
      return json({ accepted: 1, duplicates: 0, failed: [], items: ['cap_menu_1'] });
    }
    // 配图抓取：极小的合法 PNG 头。
    return new Response(new Uint8Array([137, 80, 78, 71]), {
      status: 200,
      headers: { 'content-type': 'image/png' },
    });
  });

  return {
    clickArticleMenu: () => {
      for (const listener of contextMenuListeners) {
        listener({ menuItemId: MENU_SAVE_ARTICLE }, tab as unknown as chrome.tabs.Tab);
      }
    },
    clickImageMenu: (srcUrl: string) => {
      for (const listener of contextMenuListeners) {
        listener({ menuItemId: MENU_SAVE_IMAGE, srcUrl }, tab as unknown as chrome.tabs.Tab);
      }
    },
  };
}

async function triggerMenu(control: Control): Promise<Record<string, unknown>> {
  const bridge = installChrome(control);
  vi.resetModules();
  await import('../src/background');
  expect(bridge).toBeDefined();
  bridge.clickArticleMenu();
  await vi.waitFor(() => expect(control.captureBodies.length).toBeGreaterThan(0), {
    timeout: 5000,
  });
  return control.captureBodies[0]!;
}

function newControl(overrides: Partial<Control> = {}): Control {
  return {
    autoSession: true,
    captureBodies: [],
    sessionBodies: [],
    ...overrides,
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('后台右键菜单：文章剪藏走统一任务', () => {
  it('右键剪藏会附带 payload.video 并默认转交内存 Cookie', async () => {
    const control = newControl();
    const body = await triggerMenu(control);

    expect(body.kind).toBe('article');
    const videos = body.videos as Array<Record<string, unknown>>;
    expect(videos).toHaveLength(1);
    expect(videos[0]!.id).toBe('v1');
    const video = body.video as Record<string, unknown>;
    expect(video).toBeDefined();
    expect(video.page_url).toBe(X_URL);
    expect(video.media_url).toBe(videoInfo.mediaUrl);
    expect(video.poster).toBe(videoInfo.poster);
    expect(video.platform).toBe('x');
    expect(video.duration_ms).toBe(33000);

    await vi.waitFor(() => expect(control.sessionBodies.length).toBe(1), { timeout: 5000 });
    expect(control.sessionBodies[0]!.platform).toBe('x');
    expect(String(control.sessionBodies[0]!.cookie_header)).toContain('auth_token=cookie-value');
  });

  it('关闭 VIDEO_AUTO_SESSION_KEY 后仍附带视频，但不转交登录态', async () => {
    const control = newControl({ autoSession: false });
    const body = await triggerMenu(control);

    expect(body.video).toBeDefined();
    expect((body.video as Record<string, unknown>).media_url).toBe(videoInfo.mediaUrl);
    // 给会话转交留出时间窗：关闭后必须一次都不发。
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(control.sessionBodies).toHaveLength(0);
  });

describe('后台右键菜单：存图优先原图与降级候选', () => {
  it('按页面真实候选选择链接原图，主原图 403 时降级到下一候选', async () => {
    const control = newControl({
      imageLookup: {
        alt: '右键原图',
        caption: '',
        width: 800,
        height: 600,
        pageUrl: 'https://example.com/post',
        pageTitle: '示例页',
        baseUrl: 'https://example.com/post',
        currentSrc: 'https://example.com/small-800.jpg',
        src: 'https://example.com/small-800.jpg',
        srcset: 'https://example.com/small-800.jpg 800w, https://example.com/mid-1600.jpg 1600w',
        pictureSrcsets: [],
        lazySources: [],
        linkedHref: 'https://example.com/original-4000.jpg',
      },
      failImageUrls: ['https://example.com/original-4000.jpg'],
      fetchedImageUrls: [],
    });
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    bridge.clickImageMenu('https://example.com/small-800.jpg');
    await vi.waitFor(() => expect(control.captureBodies.length).toBeGreaterThan(0), {
      timeout: 5000,
    });
    const body = control.captureBodies[0]!;
    const images = body.images as Array<Record<string, unknown>>;
    expect(images).toHaveLength(1);
    expect(images[0]!.url).toBe('https://example.com/original-4000.jpg');
    expect(images[0]!.fallback_urls).toEqual(
      expect.arrayContaining([
        'https://example.com/mid-1600.jpg',
        'https://example.com/small-800.jpg',
      ]),
    );
    // 主原图 403 后按候选顺序试到 mid-1600，把可用字节保存并记录降级候选。
    expect(control.fetchedImageUrls).toEqual([
      'https://example.com/original-4000.jpg',
      'https://example.com/mid-1600.jpg',
    ]);
    expect(String(images[0]!.data_base64)).toMatch(/^data:image\/png;base64,/);
  });
});

});
