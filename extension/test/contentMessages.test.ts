/**
 * 回归：content script 新增的四条消息（截图可视区 / 拖拽存原图 / 画廊批量 / 截图入库）
 * 经后台真实处理函数走统一桥与载荷路径。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_CONTENT_PING,
  MSG_GALLERY_SAVE,
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_SCREENSHOT,
} from '../src/lib/contentMessages';

type Listener = (
  msg: unknown,
  sender: chrome.runtime.MessageSender,
  sendResponse: (value: unknown) => void,
) => boolean | void;

type CaptureEventName =
  | 'activated'
  | 'updated'
  | 'removed'
  | 'replaced'
  | 'detached'
  | 'attached'
  | 'focusChanged'
  | 'windowRemoved';

interface Control {
  captures: Array<Record<string, unknown>>;
  token?: string;
  tabActive?: boolean;
  captureError?: string;
  captureStatus?: number;
  afterCaptureActive?: boolean;
  afterCaptureUrl?: string;
  afterCaptureWindowId?: number;
  captureReport?: Record<string, unknown>;
  documentToken?: string;
  pingToken?: string | null;
  windowFocused?: boolean;
  afterCaptureFocused?: boolean;
  captureCount?: number;
  duringCapture?: (ctx: {
    emit: (event: CaptureEventName, ...args: unknown[]) => void;
    listenerCount: (event?: CaptureEventName) => number;
  }) => void | Promise<void>;
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(control: Control): {
  send: (msg: unknown, sender: chrome.runtime.MessageSender) => Promise<any>;
  emit: (event: CaptureEventName, ...args: unknown[]) => void;
  listenerCount: (event?: CaptureEventName) => number;
} {
  const listeners: Listener[] = [];
  let captured = false;
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': control.token ?? 'token-1' };
  const noopEvent = { addListener: () => undefined, removeListener: () => undefined };
  const eventListeners = new Map<CaptureEventName, Set<(...args: unknown[]) => void>>();
  const eventFor = (name: CaptureEventName) => ({
    addListener: (fn: (...args: unknown[]) => void) => {
      let set = eventListeners.get(name);
      if (!set) {
        set = new Set();
        eventListeners.set(name, set);
      }
      set.add(fn);
    },
    removeListener: (fn: (...args: unknown[]) => void) => {
      eventListeners.get(name)?.delete(fn);
    },
  });
  const emit = (name: CaptureEventName, ...args: unknown[]): void => {
    for (const fn of [...(eventListeners.get(name) ?? [])]) fn(...args);
  };
  const listenerCount = (name?: CaptureEventName): number => {
    if (name) return eventListeners.get(name)?.size ?? 0;
    let total = 0;
    for (const set of eventListeners.values()) total += set.size;
    return total;
  };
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
      onActivated: eventFor('activated'),
      onUpdated: eventFor('updated'),
      onRemoved: eventFor('removed'),
      onReplaced: eventFor('replaced'),
      onDetached: eventFor('detached'),
      onAttached: eventFor('attached'),
      get: async (id: number) => {
        const after = captured;
        const active = after && control.afterCaptureActive !== undefined ? control.afterCaptureActive : control.tabActive ?? true;
        return {
          id,
          active,
          windowId: after && control.afterCaptureWindowId !== undefined ? control.afterCaptureWindowId : 3,
          url: after && control.afterCaptureUrl !== undefined ? control.afterCaptureUrl : 'https://x.com/alice/status/1',
          title: 'X 帖子',
        };
      },
      sendMessage: async (_tabId: number, message: unknown) => {
        if (typeof message === 'object' && message !== null && (message as { type?: string }).type === MSG_CONTENT_PING) {
          const token = control.pingToken === undefined ? control.documentToken : control.pingToken;
          if (token === null) throw new Error('Could not establish connection. Receiving end does not exist.');
          return { ok: true, ready: true, token };
        }
        return undefined;
      },
      captureVisibleTab: async () => {
        captured = true;
        control.captureCount = (control.captureCount ?? 0) + 1;
        await control.duringCapture?.({ emit, listenerCount });
        if (control.captureError) throw new Error(control.captureError);
        return 'data:image/png;base64,QUJD';
      },
    },
    windows: {
      onFocusChanged: eventFor('focusChanged'),
      onRemoved: eventFor('windowRemoved'),
      get: async () => ({
        id: 3,
        focused:
          captured && control.afterCaptureFocused !== undefined
            ? control.afterCaptureFocused
            : control.windowFocused ?? true,
      }),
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
      if (control.captureStatus && control.captureStatus >= 400) {
        return json({ error: control.captureStatus === 409 ? 'no_library' : 'error' }, control.captureStatus);
      }
      return json(control.captureReport ?? { accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] });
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
    emit,
    listenerCount,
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
    const control: Control = {
      captures: [],
      captureReport: { accepted: 2, duplicates: 0, failed: [], items: ['cap_1', 'cap_2'] },
    };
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
    expect(denied).toEqual({ ok: false, code: 'inactive-tab', error: 'tab-not-active' });
  });

  it('截图期间标签页被切走或换页时丢弃结果，绝不返回别的页面画面', async () => {
    const switched: Control = { captures: [], tabActive: true, afterCaptureActive: false };
    let bridge = installChrome(switched);
    vi.resetModules();
    await import('../src/background');
    const offTab = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(offTab.ok).toBe(false);
    expect(offTab.code).toBe('tab-switched');
    expect(offTab.dataUrl).toBeUndefined();

    const navigated: Control = {
      captures: [],
      tabActive: true,
      afterCaptureUrl: 'https://example.com/other',
    };
    bridge = installChrome(navigated);
    vi.resetModules();
    await import('../src/background');
    const changed = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(changed.ok).toBe(false);
    expect(changed.code).toBe('tab-switched');
    expect(changed.dataUrl).toBeUndefined();
  });

  it('无 activeTab 授权时透传权限错误供内容脚本分类，不伪报前台问题', async () => {
    const control: Control = {
      captures: [],
      tabActive: true,
      captureError: "Either the '<all_urls>' or 'activeTab' permission is required.",
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(res.ok).toBe(false);
    expect(res.code).toBe('capture-error');
    expect(String(res.error)).toContain('activeTab');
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

  it('采集期间同窗 A→B→A 切签也丢弃结果，并清理全部事件监听', async () => {
    const control: Control = {
      captures: [],
      tabActive: true,
      documentToken: 'doc-a',
      duringCapture: ({ emit }) => {
        emit('activated', { tabId: 99, windowId: 3 });
        emit('activated', { tabId: 7, windowId: 3 });
      },
    };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE, documentToken: 'doc-a' },
      tabSender,
    );
    expect(res.ok).toBe(false);
    expect(res.code).toBe('tab-switched');
    expect(res.dataUrl).toBeUndefined();
    expect(res.error).toContain('tab activated');
    expect(bridge.listenerCount()).toBe(0);
  });

  it('同网址重载：导航事件或文档令牌变化都会丢弃结果，绝不截新页面', async () => {
    const byEvent: Control = {
      captures: [],
      tabActive: true,
      documentToken: 'doc-a',
      duringCapture: ({ emit }) => {
        emit('updated', 7, {
          status: 'loading',
          url: 'https://x.com/alice/status/1',
        });
      },
    };
    let bridge = installChrome(byEvent);
    vi.resetModules();
    await import('../src/background');
    const eventRes = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE, documentToken: 'doc-a' },
      tabSender,
    );
    expect(eventRes.ok).toBe(false);
    expect(eventRes.code).toBe('tab-switched');
    expect(eventRes.dataUrl).toBeUndefined();
    expect(bridge.listenerCount()).toBe(0);

    const byToken: Control = {
      captures: [],
      tabActive: true,
      documentToken: 'doc-a',
      duringCapture: () => {
        byToken.pingToken = 'doc-b';
      },
    };
    bridge = installChrome(byToken);
    vi.resetModules();
    await import('../src/background');
    const tokenRes = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE, documentToken: 'doc-a' },
      tabSender,
    );
    expect(tokenRes.ok).toBe(false);
    expect(tokenRes.code).toBe('tab-switched');
    expect(tokenRes.error).toContain('source document');
    expect(tokenRes.dataUrl).toBeUndefined();
    expect(bridge.listenerCount()).toBe(0);
  });

  it('采集前文档已换实例或窗口失焦时直接拒绝，不发起捕获且不留监听', async () => {
    const reloaded: Control = {
      captures: [],
      tabActive: true,
      documentToken: 'doc-a',
      pingToken: 'doc-b',
    };
    let bridge = installChrome(reloaded);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE, documentToken: 'doc-a' },
      tabSender,
    );
    expect(res.ok).toBe(false);
    expect(res.code).toBe('tab-switched');
    expect(reloaded.captureCount ?? 0).toBe(0);
    expect(bridge.listenerCount()).toBe(0);

    const unfocused: Control = { captures: [], tabActive: true, windowFocused: false };
    bridge = installChrome(unfocused);
    vi.resetModules();
    await import('../src/background');
    const focusRes = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(focusRes).toMatchObject({ ok: false, code: 'inactive-tab', error: 'window-not-focused' });
    expect(unfocused.captureCount ?? 0).toBe(0);
    expect(bridge.listenerCount()).toBe(0);
  });

  it('采集期间切窗（含切走又切回）丢弃结果；正常采集结束也清空监听', async () => {
    const switched: Control = {
      captures: [],
      tabActive: true,
      duringCapture: ({ emit }) => {
        emit('focusChanged', 99);
        emit('focusChanged', 3);
      },
    };
    let bridge = installChrome(switched);
    vi.resetModules();
    await import('../src/background');
    const res = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(res.ok).toBe(false);
    expect(res.code).toBe('tab-switched');
    expect(res.error).toContain('window focus changed');
    expect(bridge.listenerCount()).toBe(0);

    const okControl: Control = { captures: [], tabActive: true, documentToken: 'doc-a', pingToken: 'doc-a' };
    bridge = installChrome(okControl);
    vi.resetModules();
    await import('../src/background');
    const ok = await bridge.send(
      { type: MSG_CAPTURE_VISIBLE, documentToken: 'doc-a' },
      tabSender,
    );
    expect(ok).toEqual({ ok: true, dataUrl: 'data:image/png;base64,QUJD' });
    expect(bridge.listenerCount()).toBe(0);
  });

  it('单图结果严格按后端报告区分已存/已有/失败/未知', async () => {
    const input = {
      type: MSG_SAVE_PAGE_IMAGE,
      url: 'https://pbs.twimg.com/media/Abc?format=jpg&name=small',
      pageUrl: 'https://x.com/alice/status/1',
      pageTitle: 'X 帖子',
      alt: '配图',
      caption: '',
      width: 1600,
      height: 1200,
    };
    const cases: Array<{
      report: Record<string, unknown>;
      ok: boolean;
      outcome: string;
      detail?: string;
    }> = [
      {
        report: { accepted: 1, duplicates: 0, failed: [], items: ['a'] },
        ok: true,
        outcome: 'saved',
      },
      {
        report: { accepted: 0, duplicates: 1, failed: [], items: [] },
        ok: true,
        outcome: 'exists',
      },
      {
        report: {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://x.com/a.jpg', reason: '原网页拒绝访问' }],
          items: [],
        },
        ok: false,
        outcome: 'failed',
        detail: '原网页拒绝访问',
      },
      {
        report: { accepted: 0, duplicates: 0, failed: [], items: [] },
        ok: false,
        outcome: 'unknown',
        detail: '桌面端没有确认保存结果，请稍后重试。',
      },
    ];
    for (const item of cases) {
      const control: Control = { captures: [], captureReport: item.report };
      const bridge = installChrome(control);
      vi.resetModules();
      await import('../src/background');
      const res = await bridge.send(input, tabSender);
      expect(res.ok, JSON.stringify(item.report)).toBe(item.ok);
      expect(res.outcome, JSON.stringify(item.report)).toBe(item.outcome);
      if (item.detail) expect(res.detail).toBe(item.detail);
      else expect(res.detail).toBeUndefined();
    }
  });

  it('截图入库 HTTP 200 但报告已有/全 0 时如实返回 exists/unknown', async () => {
    const input = {
      type: MSG_SAVE_SCREENSHOT,
      dataUrl: 'data:image/png;base64,iVBORw0KGgo=',
      pageUrl: 'https://x.com/alice/status/1',
      pageTitle: 'X 帖子',
      alt: 'X 帖子 · 区域截图',
      width: 880,
      height: 392,
    };
    let control: Control = {
      captures: [],
      captureReport: { accepted: 0, duplicates: 1, failed: [], items: [] },
    };
    let bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const exists = await bridge.send(input, tabSender);
    expect(exists).toMatchObject({ ok: true, outcome: 'exists' });

    control = {
      captures: [],
      captureReport: { accepted: 0, duplicates: 0, failed: [], items: [] },
    };
    bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    const unknown = await bridge.send(input, tabSender);
    expect(unknown).toMatchObject({
      ok: false,
      outcome: 'unknown',
      detail: '桌面端没有确认保存结果，请稍后重试。',
    });
  });

  it('缺少核验来源所需的浏览器 API 时拒绝截图且不调用 captureVisibleTab', async () => {
    const control: Control = { captures: [], tabActive: true };
    const bridge = installChrome(control);
    vi.resetModules();
    await import('../src/background');
    (chrome.tabs as unknown as Record<string, unknown>).get = undefined;
    const noGet = await bridge.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(noGet).toMatchObject({
      ok: false,
      code: 'unsupported',
      error: 'source-verification-unavailable',
    });
    expect(noGet.dataUrl).toBeUndefined();
    expect(control.captureCount ?? 0).toBe(0);

    const controlWin: Control = { captures: [], tabActive: true };
    const bridgeWin = installChrome(controlWin);
    vi.resetModules();
    await import('../src/background');
    (chrome as unknown as Record<string, unknown>).windows = undefined;
    const noWin = await bridgeWin.send({ type: MSG_CAPTURE_VISIBLE }, tabSender);
    expect(noWin).toMatchObject({
      ok: false,
      code: 'unsupported',
      error: 'source-verification-unavailable',
    });
    expect(noWin.dataUrl).toBeUndefined();
    expect(controlWin.captureCount ?? 0).toBe(0);
  });

  it('截图保存仍校验配对权限与有效库：未配对/未选库都返回失败而不报已存入', async () => {
    const input = {
      type: MSG_SAVE_SCREENSHOT,
      dataUrl: 'data:image/png;base64,iVBORw0KGgo=',
      pageUrl: 'https://x.com/alice/status/1',
      pageTitle: 'X 帖子',
      alt: 'X 帖子 · 区域截图',
      width: 880,
      height: 392,
    };
    const unpairedControl: Control = { captures: [], token: '' };
    let bridge = installChrome(unpairedControl);
    vi.resetModules();
    await import('../src/background');
    const unpaired = await bridge.send(input, tabSender);
    expect(unpaired.ok).toBe(false);
    expect(unpaired.outcome).toBe('failed');
    expect(String(unpaired.detail)).toContain('配对');
    expect(unpairedControl.captures).toHaveLength(0);

    const noLibraryControl: Control = { captures: [], captureStatus: 409 };
    bridge = installChrome(noLibraryControl);
    vi.resetModules();
    await import('../src/background');
    const noLibrary = await bridge.send(input, tabSender);
    expect(noLibrary.ok).toBe(false);
    expect(noLibrary.outcome).toBe('failed');
    expect(String(noLibrary.detail)).toContain('储存库');
  });
});
