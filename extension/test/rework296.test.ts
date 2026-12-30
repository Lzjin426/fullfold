// @vitest-environment jsdom
/**
 * 事项 296 返修回归：右键/拖拽/画廊入口摘要透传、X /i/web 与 /web 链接 canonical 统一。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MENU_SAVE_IMAGE } from '../src/lib/menus';
import {
  MSG_GALLERY_SAVE,
  MSG_SAVE_PAGE_IMAGE,
} from '../src/lib/contentMessages';

interface Control {
  tabUrl: string;
  tabTitle: string;
  imageLookup?: Record<string, unknown> | null;
  collectImages?: Record<string, unknown> | null;
  captureBodies: Array<Record<string, unknown>>;
  contentMessages: Array<Record<string, unknown>>;
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function pngResponse(): Response {
  return new Response(new Uint8Array([137, 80, 78, 71]), {
    status: 200,
    headers: { 'content-type': 'image/png' },
  });
}

function installChrome(control: Control): {
  clickImageMenu: (srcUrl: string) => void;
  sendMessage: (message: Record<string, unknown>, tab?: { id: number; url: string; title: string }) => Promise<Record<string, unknown>>;
} {
  const contextMenuListeners: Array<
    (info: { menuItemId: string; srcUrl?: string }, tab: chrome.tabs.Tab) => void
  > = [];
  let messageListener:
    | ((
        msg: unknown,
        sender: chrome.runtime.MessageSender,
        sendResponse: (value: unknown) => void,
      ) => boolean | void)
    | null = null;
  const noop = { addListener: () => undefined, removeListener: () => undefined };
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': 'token-1' };
  const tab = {
    id: 7,
    url: control.tabUrl,
    title: control.tabTitle,
    favIconUrl: 'https://example.com/favicon.ico',
    active: true,
  };
  vi.stubGlobal('chrome', {
    contextMenus: {
      removeAll: (cb?: () => void) => cb?.(),
      update: () => undefined,
      create: () => undefined,
      onClicked: {
        addListener: (
          fn: (info: { menuItemId: string; srcUrl?: string }, tab: chrome.tabs.Tab) => void,
        ) => {
          contextMenuListeners.push(fn);
        },
      },
    },
    commands: { onCommand: noop },
    alarms: { onAlarm: noop, create: () => undefined, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: noop,
      onStartup: noop,
      onMessage: {
        addListener: (fn: typeof messageListener) => {
          messageListener = fn;
        },
      },
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
      getManifest: () => ({ version: '0.2.15' }),
    },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: { create: () => 'notice-id', clear: () => undefined, onClicked: noop },
    storage: {
      local: {
        get: async (keys: string | string[]) => {
          const list = Array.isArray(keys) ? keys : [keys];
          const out: Record<string, unknown> = {};
          for (const key of list) if (key in store) out[key] = store[key];
          return out;
        },
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string | string[]) => {
          for (const item of Array.isArray(key) ? key : [key]) delete store[item];
        },
      },
      onChanged: noop,
    },
    tabs: {
      query: async () => [tab],
      captureVisibleTab: async () => 'data:image/png;base64,AA==',
      sendMessage: async (_tabId: number, message: Record<string, unknown>) => {
        control.contentMessages.push(message);
        return { ok: true };
      },
    },
    cookies: { getAll: async () => [] },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        if (opts.files) return [{ result: true }];
        const source = String(opts.func ?? '');
        if (source.includes('document.images')) return [{ result: control.imageLookup ?? null }];
        if (source.includes('collectCurrentPageImages')) {
          return [{ result: control.collectImages ?? null }];
        }
        if (source.includes('probeSitePage')) return [{ result: null }];
        if (source.includes('collectPageVideo')) return [{ result: null }];
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: true }];
      },
    },
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({
        app: 'fullfold',
        protocol: 4,
        library: '演示库',
        inbox: 0,
        capabilities: { original_preview: true },
      });
    }
    if (url.includes('/v1/status')) {
      return json({ library: '演示库', inbox: 0, version: '0.2.15', folders: [], tags: [] });
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.captureBodies.push(body as Record<string, unknown>);
      return json({ accepted: 1, duplicates: 0, failed: [], items: ['cap_rework'] });
    }
    if (/^https?:\/\//.test(url)) return pngResponse();
    return new Response('', { status: 404 });
  });
  return {
    clickImageMenu: (srcUrl: string) => {
      for (const listener of contextMenuListeners) {
        listener({ menuItemId: MENU_SAVE_IMAGE, srcUrl }, tab as unknown as chrome.tabs.Tab);
      }
    },
    sendMessage: (message, senderTab = tab) =>
      new Promise((resolve) => {
        if (!messageListener) throw new Error('message listener missing');
        let called = 0;
        messageListener(
          message,
          { tab: senderTab } as chrome.runtime.MessageSender,
          (value) => {
            called += 1;
            if (called > 1) throw new Error('sendResponse called twice');
            resolve(value as Record<string, unknown>);
          },
        );
      }),
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  // 后台通知会延迟 5s 清角标；测试结束后保留最小 chrome stub，避免计时器晚到报错。
  vi.stubGlobal('chrome', {
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
  });
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('事项 296 返修：图片入口摘要与 X canonical 唯一实现', () => {
  const unsplashPhoto = 'https://unsplash.com/photos/canal-MR5PWA0d8Ic';
  const unsplashImage = 'https://images.unsplash.com/photo-123-abc';

  it('右键收图：站点 collectImages 的 excerpt 进入载荷来源', async () => {
    const control: Control = {
      tabUrl: unsplashPhoto,
      tabTitle: 'Canal at night',
      imageLookup: {
        alt: 'Canal',
        caption: '',
        width: 1200,
        height: 800,
        pageUrl: unsplashPhoto,
        pageTitle: 'Canal at night',
        baseUrl: unsplashPhoto,
        currentSrc: unsplashImage,
        src: unsplashImage,
        srcset: '',
        pictureSrcsets: [],
        lazySources: [],
        linkedHref: '',
      },
      collectImages: {
        pageUrl: unsplashPhoto,
        pageTitle: 'Canal at night',
        author: 'Alice',
        sourceUrl: unsplashPhoto,
        excerpt: 'Evening canal',
        images: [
          {
            url: unsplashImage,
            alt: 'Canal',
            caption: '',
            width: 1200,
            height: 800,
            author: 'Alice',
            sourceUrl: unsplashPhoto,
          },
        ],
      },
      captureBodies: [],
      contentMessages: [],
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    if (bridge) bridge.clickImageMenu(unsplashImage);
    await vi.waitFor(() => expect(control.captureBodies.length).toBeGreaterThan(0), {
      timeout: 5000,
    });
    const body = control.captureBodies[0]!;
    expect((body.source as Record<string, unknown>).excerpt).toBe('Evening canal');
    expect((body.source as Record<string, unknown>).author).toBe('Alice');
    const images = body.images as Array<Record<string, unknown>>;
    expect(images[0]!.source_url).toBe(unsplashPhoto);
  });

  it('拖拽 / Alt+右键消息：collectImages excerpt 同口径进入载荷', async () => {
    const control: Control = {
      tabUrl: unsplashPhoto,
      tabTitle: 'Canal at night',
      collectImages: {
        pageUrl: unsplashPhoto,
        pageTitle: 'Canal at night',
        author: 'Alice',
        sourceUrl: unsplashPhoto,
        excerpt: 'Evening canal',
        images: [
          {
            url: unsplashImage,
            alt: 'Canal',
            caption: '',
            width: 1200,
            height: 800,
            author: 'Alice',
            sourceUrl: unsplashPhoto,
          },
        ],
      },
      captureBodies: [],
      contentMessages: [],
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const result = await bridge.sendMessage({
      type: MSG_SAVE_PAGE_IMAGE,
      url: unsplashImage,
      pageUrl: unsplashPhoto,
      pageTitle: 'Canal at night',
      alt: 'Canal',
      caption: '',
      width: 1200,
      height: 800,
    });
    expect(result).toMatchObject({ ok: true, outcome: 'saved' });
    expect(control.captureBodies).toHaveLength(1);
    const body = control.captureBodies[0]!;
    expect((body.source as Record<string, unknown>).excerpt).toBe('Evening canal');
    expect(((body.images as Array<Record<string, unknown>>)[0]!).source_url).toBe(unsplashPhoto);
  });

  it('挑图画廊 GALLERY_SAVE：excerpt 经 source 进入载荷', async () => {
    const galleryUrl = 'https://unsplash.com/s/photos/canal';
    const control: Control = {
      tabUrl: galleryUrl,
      tabTitle: 'Canal photos',
      captureBodies: [],
      contentMessages: [],
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const result = await bridge.sendMessage(
      {
        type: MSG_GALLERY_SAVE,
        pageUrl: galleryUrl,
        pageTitle: 'Canal photos',
        excerpt: 'List description',
        images: [{ url: 'https://images.unsplash.com/photo-canvas-123', alt: 'Canal', caption: '', width: 1200, height: 800 }],
      },
      { id: 7, url: galleryUrl, title: 'Canal photos' },
    );
    expect(result).toMatchObject({ ok: true });
    expect(control.captureBodies).toHaveLength(1);
    expect((control.captureBodies[0]!.source as Record<string, unknown>).excerpt).toBe('List description');
  });

  it('小红书拖拽/右键：公开来源清洁，私有打开地址仅保留最小 xsec_token', async () => {
    const noteId = '6b2a736d000000000902d745';
    const token = 'SECRET_TOKEN_ABC123';
    const clean = `https://www.xiaohongshu.com/explore/${noteId}`;
    const rawPage = `${clean}?xsec_token=${token}&xsec_source=pc_feed&utm_source=share&share_from_user_hidden=true`;
    const control: Control = {
      tabUrl: rawPage,
      tabTitle: '小红书笔记',
      collectImages: {
        pageUrl: rawPage,
        pageTitle: '小红书笔记',
        author: '作者',
        sourceUrl: clean,
        privateUrl: `${clean}?xsec_token=${token}`,
        images: [
          {
            url: 'https://sns-webpic-qc.xhscdn.com/a.jpg',
            alt: '图',
            caption: '',
            width: 1200,
            height: 800,
          },
        ],
      },
      captureBodies: [],
      contentMessages: [],
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const result = await bridge.sendMessage({
      type: MSG_SAVE_PAGE_IMAGE,
      url: 'https://sns-webpic-qc.xhscdn.com/a.jpg',
      pageUrl: clean,
      pageTitle: '小红书笔记',
      alt: '图',
      caption: '',
      width: 1200,
      height: 800,
    });
    expect(result).toMatchObject({ ok: true, outcome: 'saved' });
    const body = control.captureBodies[0]!;
    const source = body.source as Record<string, unknown>;
    expect(source.url).toBe(clean);
    expect(source.private_url).toBe(`${clean}?xsec_token=${token}`);
    expect(JSON.stringify(source.url)).not.toContain(token);
    expect(JSON.stringify(body.images)).not.toContain(token);
    expect(JSON.stringify(body)).not.toContain('xsec_source');
    expect(JSON.stringify(body)).not.toContain('utm_source');
  });

  it.each([
    ['/i/web/status/20', 'https://x.com/i/web/status/20'],
    ['/alice/status/20/photo/1?x=1', 'https://x.com/alice/status/20'],
    ['/web/status/20', 'https://x.com/i/web/status/20'],
  ])('X 右键 lookup %s 统一经共享 canonical 规范为 %s', async (rawHref, expected) => {
    const control: Control = {
      tabUrl: 'https://x.com/home',
      tabTitle: 'Home / X',
      imageLookup: {
        alt: 'Tweet image',
        caption: '',
        width: 800,
        height: 600,
        pageUrl: 'https://x.com/home',
        pageTitle: 'Home / X',
        baseUrl: 'https://x.com/home',
        currentSrc: 'https://pbs.twimg.com/media/A?format=jpg&name=orig',
        src: 'https://pbs.twimg.com/media/A?format=jpg&name=orig',
        srcset: '',
        pictureSrcsets: [],
        lazySources: [],
        linkedHref: '',
        sourceUrl: rawHref,
      },
      captureBodies: [],
      contentMessages: [],
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    bridge.clickImageMenu('https://pbs.twimg.com/media/A?format=jpg&name=orig');
    await vi.waitFor(() => expect(control.captureBodies.length).toBeGreaterThan(0), {
      timeout: 5000,
    });
    const body = control.captureBodies[0]!;
    expect((body.source as Record<string, unknown>).url).toBe(expected);
    expect(((body.images as Array<Record<string, unknown>>)[0]!).source_url).toBe(expected);
    expect(JSON.stringify(body)).not.toContain('x.com/web/status/');
  });
});
