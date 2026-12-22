// @vitest-environment jsdom
/**
 * 回归：后台提示注入/系统通知悬空或抛错时，保存消息仍必须先稳定回包给浮条。
 * 图片成功、图片失败与视频登录态注入悬空三条路径各自只回一次包。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MSG_SAVE_PAGE_IMAGE, MSG_SAVE_PAGE_VIDEO } from '../src/lib/contentMessages';

interface Control {
  inject: 'hang' | 'throw';
  captureReport: Record<string, unknown>;
  calls: Array<Record<string, unknown>>;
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

async function boot(control: Control): Promise<Listener> {
  let listener: Listener | null = null;
  const noop = { addListener: () => undefined, removeListener: () => undefined };
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': 'token-1' };
  const never = <T,>() => new Promise<T>(() => undefined);
  const tab = { id: 9, url: 'https://example.com/post', title: '示例页' };
  vi.stubGlobal('chrome', {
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
      getManifest: () => ({ version: '0.2.12' }),
    },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: {
      create: () => never(),
      clear: () => never(),
      onClicked: noop,
    },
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
    tabs: { query: async () => [tab], captureVisibleTab: async () => 'data:image/png;base64,AA==' },
    cookies: { getAll: async () => [] },
    scripting: {
      executeScript: () => {
        control.calls.push({ kind: 'executeScript' });
        if (control.inject === 'throw') {
          return Promise.reject(new Error('Cannot access contents of the page'));
        }
        return never();
      },
    },
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({
        app: 'fullfold',
        protocol: 4,
        edition: 'release',
        library: '演示库',
        inbox: 0,
        capabilities: { video_capture: true, preview_images: true, video_drag_download: true },
      });
    }
    if (url.includes('/v1/capture/video')) {
      return json({ job_id: 'mock-vjob-1' }, 202);
    }
    if (url.includes('/v1/capture')) {
      return json(control.captureReport);
    }
    if (url.includes('favicon')) return new Response('', { status: 404 });
    if (url.startsWith('https://example.com/')) {
      return new Response(new Uint8Array([137, 80, 78, 71]), {
        status: 200,
        headers: { 'content-type': 'image/png' },
      });
    }
    return new Response('', { status: 404 });
  });
  vi.resetModules();
  await import('../src/background');
  if (!listener) throw new Error('background listener missing');
  return listener;
}

async function send(
  listener: Listener,
  message: Record<string, unknown>,
  senderTab: { id: number; url: string; title: string },
): Promise<Record<string, unknown>> {
  return new Promise((resolve) => {
    let count = 0;
    listener(
      message,
      { tab: senderTab } as chrome.runtime.MessageSender,
      (value) => {
        count += 1;
        if (count > 1) throw new Error('sendResponse called more than once');
        resolve(value as Record<string, unknown>);
      },
    );
  });
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('后台消息回包不被提示/注入阻塞', () => {
  it('图片成功路径：notifyCapture 注入永久悬空，仍立即回包 saved', async () => {
    const control: Control = { inject: 'hang', captureReport: { accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] }, calls: [] };
    const listener = await boot(control);
    vi.useFakeTimers();
    let settled: Record<string, unknown> | null = null;
    const pending = send(
      listener,
      {
        type: MSG_SAVE_PAGE_IMAGE,
        url: 'https://example.com/a.jpg',
        pageUrl: 'https://example.com/post',
        pageTitle: '示例页',
        alt: '',
        caption: '',
        width: 10,
        height: 10,
      },
      { id: 9, url: 'https://example.com/post', title: '示例页' },
    ).then((value) => {
      settled = value;
      return value;
    });
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).not.toBeNull();
    const result = await pending;
    expect(result).toMatchObject({ ok: true, outcome: 'saved' });
    // 清理旁路通知悬挂的超时计时器。
    await vi.advanceTimersByTimeAsync(5_000);
    expect(control.calls.some((call) => call.kind === 'executeScript')).toBe(true);
  });

  it('图片失败路径：注入抛错且系统通知悬空，仍立即回包 failed 与真实原因', async () => {
    const control: Control = {
      inject: 'throw',
      captureReport: {
        accepted: 0,
        duplicates: 0,
        failed: [{ url: 'https://example.com/a.jpg', reason: 'http_403' }],
        items: [],
      },
      calls: [],
    };
    const listener = await boot(control);
    vi.useFakeTimers();
    let settled: Record<string, unknown> | null = null;
    const pending = send(
      listener,
      {
        type: MSG_SAVE_PAGE_IMAGE,
        url: 'https://example.com/a.jpg',
        pageUrl: 'https://example.com/post',
        pageTitle: '示例页',
        alt: '',
        caption: '',
        width: 10,
        height: 10,
      },
      { id: 9, url: 'https://example.com/post', title: '示例页' },
    ).then((value) => {
      settled = value;
      return value;
    });
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).not.toBeNull();
    const result = await pending;
    expect(result).toMatchObject({ ok: false, outcome: 'failed' });
    expect(String(result.detail)).toContain('原网页拒绝');
    await vi.advanceTimersByTimeAsync(5_000);
    expect(control.calls.some((call) => call.kind === 'executeScript')).toBe(true);
  });

  it('视频路径：登录态说明注入永久悬空，超时按未授权继续登记并回包', async () => {
    const control: Control = { inject: 'hang', captureReport: { accepted: 1, duplicates: 0, failed: [], items: [] }, calls: [] };
    const listener = await boot(control);
    vi.useFakeTimers();
    let settled: Record<string, unknown> | null = null;
    const pending = send(
      listener,
      {
        type: MSG_SAVE_PAGE_VIDEO,
        pageUrl: 'https://x.com/alice/status/123',
        pageTitle: '示例视频',
        title: '示例视频',
        mediaUrl: 'https://video.twimg.com/v.mp4',
        poster: 'https://pbs.twimg.com/p.jpg',
      },
      { id: 9, url: 'https://x.com/alice/status/123', title: '示例视频' },
    ).then((value) => {
      settled = value;
      return value;
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).toBeNull();
    await vi.advanceTimersByTimeAsync(31_000);
    const result = await pending;
    expect(settled).not.toBeNull();
    expect(result).toMatchObject({ ok: true, outcome: 'saved' });
    expect(String(result.note)).toContain('未授权');
    expect(control.calls.some((call) => call.kind === 'executeScript')).toBe(true);
  });
});
