// @vitest-environment jsdom
/**
 * 第97项后台：拖拽视频提交只按“用户明确松手”附带 auto_download；
 * 旧桌面端、登录授权拒绝与离线队列都不得擅自自动下载。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MSG_SAVE_PAGE_VIDEO } from '../src/lib/contentMessages';

interface Control {
  healthCapabilities: Record<string, boolean> | null;
  offline: boolean;
  consent: boolean;
  cookiesRead: number;
  videoBodies: Array<Record<string, unknown>>;
  sessionBodies: Array<Record<string, unknown>>;
  stored: Record<string, unknown>;
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

type Listener = (
  msg: unknown,
  sender: chrome.runtime.MessageSender,
  sendResponse: (value: unknown) => void,
) => boolean | void;

async function installChrome(control: Control): Promise<Listener> {
  let listener: Listener | null = null;
  const noop = { addListener: () => undefined, removeListener: () => undefined };
  const store: Record<string, unknown> = {
    'Fullfold.bridgeToken': 'token-1',
    ...(control.consent ? { 'Fullfold.videoCookieConsent': true } : {}),
    ...control.stored,
  };
  const tab = {
    id: 9,
    url: 'https://example.com/video-page',
    title: '示例视频页',
  };
  const chromeMock = {
    contextMenus: {
      removeAll: (cb?: () => void) => cb?.(),
      create: () => undefined,
      update: () => undefined,
      onClicked: noop,
    },
    commands: { onCommand: noop },
    alarms: { onAlarm: noop, create: () => undefined, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: noop,
      onStartup: noop,
      onMessage: {
        addListener: (fn: Listener) => {
          listener = fn;
        },
      },
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
    },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: { create: () => 'notice', onClicked: noop },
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
          Object.assign(control.stored, items);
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
    },
    cookies: {
      getAll: async () => {
        control.cookiesRead += 1;
        return [{ name: 'auth_token', value: 'cookie-value' }];
      },
    },
    scripting: {
      executeScript: async () => [{ result: control.consent }],
    },
  };
  vi.stubGlobal('chrome', chromeMock);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    if (control.offline) throw new TypeError('network down');
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({
        app: 'fullfold',
        protocol: 4,
        edition: 'release',
        library: '演示库',
        inbox: 0,
        ...(control.healthCapabilities ? { capabilities: control.healthCapabilities } : {}),
      });
    }
    if (url.includes('/v1/status')) {
      return json({ library: '演示库', inbox: 0, version: '0.2.8', folders: [], tags: [] });
    }
    if (url.includes('/v1/capture/video')) {
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.videoBodies.push(body as Record<string, unknown>);
      return json({ job_id: 'mock-vjob-1' }, 202);
    }
    if (url.includes('/v1/video/session-cookies')) {
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.sessionBodies.push(body as Record<string, unknown>);
      return json({ accepted: true }, 204);
    }
    return json({});
  });

  vi.resetModules();
  await import('../src/background');
  if (!listener) throw new Error('background message listener missing');
  return listener;
}

function sendVideo(listener: Listener, overrides: Record<string, unknown> = {}): Promise<Record<string, unknown>> {
  return new Promise((resolve) => {
    const message = {
      type: MSG_SAVE_PAGE_VIDEO,
      pageUrl: 'https://example.com/video-page',
      pageTitle: '示例视频页',
      title: '示例视频页',
      mediaUrl: 'https://cdn.example.com/v.mp4',
      poster: 'https://cdn.example.com/p.jpg',
      ...overrides,
    };
    listener(
      message,
      { tab: { id: 9, url: 'https://example.com/video-page', title: '示例视频页' } } as chrome.runtime.MessageSender,
      (value) => resolve(value as Record<string, unknown>),
    );
  });
}

function control(overrides: Partial<Control> = {}): Control {
  return {
    healthCapabilities: {
      video_capture: true,
      preview_images: true,
      video_drag_download: true,
    },
    offline: false,
    consent: false,
    cookiesRead: 0,
    videoBodies: [],
    sessionBodies: [],
    stored: {},
    ...overrides,
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('后台拖拽视频提交', () => {
  it('新桌面端：提交单条视频并携带 auto_download=true', async () => {
    const c = control();
    const listener = await installChrome(c);
    const result = await sendVideo(listener);
    expect(result.ok).toBe(true);
    expect(c.videoBodies).toHaveLength(1);
    expect(c.videoBodies[0]!.auto_download).toBe(true);
    expect(c.videoBodies[0]!.page_url).toBe('https://example.com/video-page');
    expect(c.videoBodies[0]!.media_url).toBe('https://cdn.example.com/v.mp4');
    expect(c.videoBodies[0]!.poster).toBe('https://cdn.example.com/p.jpg');
    expect(c.cookiesRead).toBe(0);
    expect(c.sessionBodies).toHaveLength(0);
  });

  it('旧桌面端无能力位：只登记条目，不发送 auto_download', async () => {
    const c = control({ healthCapabilities: { video_capture: true, preview_images: true } });
    const listener = await installChrome(c);
    const result = await sendVideo(listener);
    expect(result.ok).toBe(true);
    expect(c.videoBodies).toHaveLength(1);
    expect(c.videoBodies[0]!.auto_download).toBeUndefined();
    expect(result.degraded).toBe(true);
    expect(String(result.note)).toContain('仅登记');
  });

  it('需要登录态的平台未同意：不读取 Cookie、不自动下载，仅登记条目', async () => {
    const c = control({ consent: false });
    const listener = await installChrome(c);
    const result = await sendVideo(listener, {
      pageUrl: 'https://x.com/alice/status/123',
      mediaUrl: 'https://video.twimg.com/v.mp4',
    });
    expect(result.ok).toBe(true);
    expect(c.cookiesRead).toBe(0);
    expect(c.sessionBodies).toHaveLength(0);
    expect(c.videoBodies).toHaveLength(1);
    expect(c.videoBodies[0]!.auto_download).toBeUndefined();
    expect(String(result.note)).toContain('未授权');
  });

  it('需要登录态的平台已同意：先转交会话再提交自动下载', async () => {
    const c = control({ consent: true });
    const listener = await installChrome(c);
    const result = await sendVideo(listener, {
      pageUrl: 'https://x.com/alice/status/123',
      mediaUrl: 'https://video.twimg.com/v.mp4',
    });
    expect(result.ok).toBe(true);
    expect(c.sessionBodies).toHaveLength(1);
    expect(c.videoBodies).toHaveLength(1);
    expect(c.videoBodies[0]!.auto_download).toBe(true);
  });

  it('离线时只把不含 auto_download 的元数据入队，恢复后不擅自下载', async () => {
    const c = control({ offline: true });
    const listener = await installChrome(c);
    const result = await sendVideo(listener);
    expect(result.ok).toBe(true);
    expect(result.outcome).toBe('queued');
    const queue = (c.stored['Fullfold.offlineQueue'] ?? []) as Array<Record<string, unknown>>;
    expect(queue).toHaveLength(1);
    const payload = queue[0]!.payload as Record<string, unknown>;
    expect(payload.auto_download).toBeUndefined();
    expect(queue[0]!.route).toBe('video');
  });
});
