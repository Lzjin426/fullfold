/**
 * 回归：content script 新增的四条消息（截图可视区 / 拖拽存原图 / 画廊批量 / 截图入库）
 * 经后台真实处理函数走统一桥与载荷路径。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_GALLERY_SAVE,
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_SCREENSHOT,
} from '../src/lib/contentMessages';

type Listener = (
  msg: unknown,
  sender: chrome.runtime.MessageSender,
  sendResponse: (value: unknown) => void,
) => boolean | void;

interface Control {
  captures: Array<Record<string, unknown>>;
  token?: string;
  tabActive?: boolean;
  captureError?: string;
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(control: Control): {
  send: (msg: unknown, sender: chrome.runtime.MessageSender) => Promise<any>;
} {
  const listeners: Listener[] = [];
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': control.token ?? 'token-1' };
  const noopEvent = { addListener: () => undefined, removeListener: () => undefined };
  vi.stubGlobal('chrome', {
    contextMenus: {
      removeAll: (cb: () => void) => cb(),
      create: () => undefined,
      onClicked: noopEvent,
    },
    commands: { onCommand: noopEvent },
    alarms: { onAlarm: noopEvent, create: () => undefined, clear: async () => true },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: { create: () => 'id', onClicked: noopEvent },
    runtime: {
      onInstalled: noopEvent,
      onStartup: noopEvent,
      onMessage: {
        addListener: (fn: Listener) => {
          listeners.push(fn);
        },
      },
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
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
        remove: async (keys: string | string[]) => {
          for (const key of Array.isArray(keys) ? keys : [keys]) delete store[key];
        },
      },
    },
    tabs: {
      captureVisibleTab: async () => {
        if (control.captureError) throw new Error(control.captureError);
        return 'data:image/png;base64,QUJD';
      },
    },
    scripting: { executeScript: async () => [{ result: null }] },
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({ app: 'fullfold', protocol: 4, library: '演示库', inbox: 0 });
    }
    if (url.includes('/v1/status')) {
      return json({ library: '演示库', inbox: 0, version: '0.2.8', folders: [], tags: [] });
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.captures.push(body as Record<string, unknown>);
      return json({ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] });
    }
    return new Response(new Uint8Array([137, 80, 78, 71]), {
      status: 200,
      headers: { 'content-type': 'image/png' },
    });
  });
  return {
    send: (msg, sender) =>
      new Promise((resolve) => {
        for (const listener of listeners) {
          const handled = listener(msg, sender, (value) => resolve(value));
          if (handled === true) return;
        }
        resolve(undefined);
      }),
  };
}

const tabSender = {
  tab: { id: 7, url: 'https://x.com/alice/status/1', title: 'X 帖子', active: true, windowId: 3 },
} as unknown as chrome.runtime.MessageSender;

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('content script ↔ background 消息链路', () => {
  it('拖拽 / Alt+右键：解析高清原图、本地化字节并写入 /v1/capture', async () => {
    const control: Control = { captures: [] };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send(
      {
        type: MSG_SAVE_PAGE_IMAGE,
        url: 'https://pbs.twimg.com/media/Abc?format=jpg&name=small',
        pageUrl: 'https://x.com/alice/status/1',
        pageTitle: 'X 帖子',
        alt: '配图',
        caption: '',
        width: 1600,
        height: 1200,
      },
      tabSender,
    );
    expect(res.ok).toBe(true);
    expect(res.outcome).toBe('saved');
    expect(control.captures).toHaveLength(1);
    const body = control.captures[0]!;
    expect(body.kind).toBe('images');
    const images = body.images as Array<Record<string, unknown>>;
    expect(images[0]!.url).toBe('https://pbs.twimg.com/media/Abc?format=jpg&name=orig');
    expect(String(images[0]!.data_base64)).toContain('data:image/png;base64,');
    expect(images[0]!.alt).toBe('配图');
  });

  it('画廊批量保存：勾选原图升级站点原图规则并带上文件夹标签', async () => {
    const control: Control = { captures: [] };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send(
      {
        type: MSG_GALLERY_SAVE,
        pageUrl: 'https://weibo.com/detail/1',
        pageTitle: '微博',
        images: [
          { url: 'https://wx2.sinaimg.cn/mw690/a.jpg', alt: '图1', caption: '', width: 1200, height: 800 },
          { url: 'https://wx2.sinaimg.cn/mw690/b.jpg', alt: '图2', caption: '', width: 900, height: 1200 },
        ],
        options: { folders: ['inbox'], tags: ['设计'] },
      },
      { ...tabSender, tab: { ...tabSender.tab!, url: 'https://weibo.com/detail/1' } },
    );
    expect(res.ok).toBe(true);
    expect(res.outcome).toBe('saved');
    const body = control.captures[0]!;
    expect(body.kind).toBe('images');
    expect(body.folders).toEqual(['inbox']);
    expect(body.tags).toEqual(['设计']);
    const images = body.images as Array<Record<string, unknown>>;
    expect(images.map((img) => img.url)).toEqual([
      'https://wx2.sinaimg.cn/orj/a.jpg',
      'https://wx2.sinaimg.cn/orj/b.jpg',
    ]);
  });

  it('截图入库：data URL 作为 data_base64 一次发送，文件名可读且保留来源页', async () => {
    const control: Control = { captures: [] };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const dataUrl = 'data:image/png;base64,iVBORw0KGgo=';
    const res = await bridge.send(
      {
        type: MSG_SAVE_SCREENSHOT,
        dataUrl,
        pageUrl: 'https://x.com/alice/status/1',
        pageTitle: 'X 帖子',
        alt: 'X 帖子 · 区域截图',
        width: 880,
        height: 392,
      },
      tabSender,
    );
    expect(res.ok).toBe(true);
    expect(res.outcome).toBe('saved');
    const body = control.captures[0]!;
    const images = body.images as Array<Record<string, unknown>>;
    expect(images).toHaveLength(1);
    expect(images[0]!.data_base64).toBe(dataUrl);
    expect(String(images[0]!.url)).toBe('https://fullfold.local/screenshots/' + String(images[0]!.url).split('/').pop());
    expect(String(images[0]!.url)).toMatch(/\.png$/);
    expect(images[0]!.alt).toBe('X 帖子 · 区域截图');
    expect(images[0]!.width).toBe(880);
    expect(images[0]!.height).toBe(392);
    expect((body.source as Record<string, unknown>).url).toBe('https://x.com/alice/status/1');
  });

  it('截图可视区只允许当前活跃标签页，非活跃请求被拒绝', async () => {
    const control: Control = { captures: [], tabActive: true };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const ok = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(ok).toEqual({ ok: true, dataUrl: 'data:image/png;base64,QUJD' });
    const denied = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE },
      { tab: { ...tabSender.tab!, active: false } } as unknown as chrome.runtime.MessageSender,
    );
    expect(denied).toEqual({ ok: false });
  });

  it('captureVisibleTab 限频异常原文透传给 content script 用于退避重试', async () => {
    const control: Control = {
      captures: [],
      tabActive: true,
      captureError:
        "Failed to execute 'captureVisibleTab' on 'Tabs': This request exceeds the MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND quota.",
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(res.ok).toBe(false);
    expect(String(res.error)).toContain('MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND');
  });
});
