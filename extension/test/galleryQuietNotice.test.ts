// @vitest-environment jsdom
/**
 * 回归：挑图画廊保存由页面内自身展示保存中/结果提示，后台不再重复注入第二份页内/系统通知；
 * 普通后台任务仍保留原有通知行为。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MSG_GALLERY_SAVE } from '../src/lib/contentMessages';

interface StubState {
  messageListeners: Array<(msg: unknown, sender: unknown, sendResponse: (value: unknown) => void) => unknown>;
  executeScriptCalls: Array<Record<string, unknown>>;
  notifications: Array<{ id: string; options: Record<string, unknown> }>;
  badgeTexts: string[];
  captureBodies: Array<Record<string, unknown>>;
  captureReports: unknown[];
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(state: StubState): void {
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': 'token-1' };
  const noopEvent = { addListener: () => undefined, removeListener: () => undefined };
  vi.stubGlobal('chrome', {
    contextMenus: { removeAll: async () => undefined, update: () => undefined, create: () => undefined, onClicked: noopEvent },
    commands: { onCommand: noopEvent },
    alarms: { onAlarm: noopEvent, create: () => undefined, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: noopEvent,
      onStartup: noopEvent,
      onMessage: {
        addListener: (fn: StubState['messageListeners'][number]) => {
          state.messageListeners.push(fn);
        },
        removeListener: noopEvent.removeListener,
      },
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
      getManifest: () => ({ version: '0.2.10' }),
    },
    action: {
      setBadgeText: (opts: { text?: string }) => {
        state.badgeTexts.push(opts?.text ?? '');
      },
      setBadgeBackgroundColor: () => undefined,
    },
    notifications: {
      create: (id: string, options: Record<string, unknown>) => {
        state.notifications.push({ id, options });
        return id;
      },
      clear: async () => true,
      onClicked: noopEvent,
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
    },
    tabs: { query: async () => [] },
    scripting: {
      executeScript: async (opts: Record<string, unknown>) => {
        state.executeScriptCalls.push(opts);
        return [{ result: null }];
      },
    },
  });
}

function installFetch(state: StubState): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({
        app: 'fullfold',
        protocol: 4,
        library: '测试库',
        inbox: 0,
        capabilities: { video_capture: true, video_drag_download: true, original_preview: true },
      });
    }
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
      state.captureBodies.push(body);
      const queued = state.captureReports.shift();
      if (queued) return json(queued);
      const count = Array.isArray(body.images) ? body.images.length : 1;
      return json({ accepted: count, duplicates: 0, failed: [], items: ['cap_1'] });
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
}

function newState(): StubState {
  return {
    messageListeners: [],
    executeScriptCalls: [],
    notifications: [],
    badgeTexts: [],
    captureBodies: [],
    captureReports: [],
  };
}

async function boot(state: StubState): Promise<void> {
  installChrome(state);
  installFetch(state);
  vi.resetModules();
  await import('../src/background');
}

const galleryImage = {
  url: 'https://example.com/a.png',
  alt: 'A',
  caption: '',
  width: 1200,
  height: 800,
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('批量画廊页面内提示不重复弹后台通知', () => {
  it('画廊保存全过程不注入页内 Toast 或系统通知，仅由画廊自身提示；普通任务仍照常通知', async () => {
    const state = newState();
    await boot(state);
    expect(state.messageListeners).toHaveLength(1);
    const listener = state.messageListeners[0]!;
    const sender = { tab: { id: 7, url: 'https://example.com/post', title: '测试页' } };

    const response = await new Promise<Record<string, unknown>>((resolve) => {
      listener(
        {
          type: MSG_GALLERY_SAVE,
          pageUrl: 'https://example.com/post',
          pageTitle: '测试页',
          images: [galleryImage],
        },
        sender,
        (value) => resolve(value as Record<string, unknown>),
      );
    });
    expect(response).toMatchObject({ ok: true, outcome: 'saved' });
    expect(state.captureBodies).toHaveLength(1);
    // 保存中的 sticky 通知与最终成功通知都不能再弹出：否则与画廊页内提示重复。
    expect(state.executeScriptCalls).toHaveLength(0);
    expect(state.notifications).toHaveLength(0);
    // 角标仍由后台静默更新为成功勾。
    expect(state.badgeTexts).toContain('✓');

    // 对照：弹窗发出的普通保存任务不走 silentNotice，仍会在页面内注入通知。
    const second = await new Promise<{ ok: boolean }>((resolve) => {
      listener(
        {
          type: 'save-task',
          task: {
            taskId: 'popup-task-1',
            kind: 'images',
            tabId: 7,
            pageUrl: 'https://example.com/post',
            pageTitle: '测试页',
            label: '已保存 1 张图片',
            options: {},
            images: [{ ...galleryImage, url: 'https://example.com/b.png' }],
          },
        },
        sender,
        (value) => resolve(value as { ok: boolean }),
      );
    });
    expect(second.ok).toBe(true);
    await vi.waitFor(() => expect(state.captureBodies.length).toBeGreaterThanOrEqual(2), {
      timeout: 5000,
    });
    await vi.waitFor(() => expect(state.executeScriptCalls.length).toBeGreaterThan(0), {
      timeout: 5000,
    });
  });

  it('真实后台把部分失败映射为 partial 计数与 retryImages；第二次仅发送失败项，不产生重复成功项', async () => {
    const state = newState();
    const failedUrl = 'https://example.com/c.png';
    state.captureReports = [
      {
        accepted: 2,
        duplicates: 0,
        failed: [{ url: failedUrl, reason: 'http_404' }],
        items: ['id-a', 'id-b'],
      },
      { accepted: 1, duplicates: 0, failed: [], items: ['id-c'] },
    ];
    await boot(state);
    const listener = state.messageListeners[0]!;
    const sender = { tab: { id: 7, url: 'https://example.com/post', title: '测试页' } };
    const sendGallery = (images: unknown[]) =>
      new Promise<Record<string, unknown>>((resolve) => {
        listener(
          {
            type: MSG_GALLERY_SAVE,
            pageUrl: 'https://example.com/post',
            pageTitle: '测试页',
            images,
          },
          sender,
          (value) => resolve(value as Record<string, unknown>),
        );
      });

    const first = await sendGallery([
      galleryImage,
      { ...galleryImage, url: 'https://example.com/b.png' },
      { ...galleryImage, url: failedUrl },
    ]);
    expect(first).toMatchObject({
      ok: false,
      outcome: 'partial',
      savedCount: 2,
      unsavedCount: 1,
      retryable: true,
      reason: '图片地址无效或已失效（可能需要登录或稍后再试）',
    });
    const retryImages = first.retryImages as Array<{ url: string }>;
    expect(retryImages).toHaveLength(1);
    expect(retryImages[0]!.url).toBe(failedUrl);
    expect((state.captureBodies[0]!.images as unknown[]).length).toBe(3);
    // 画廊自行展示结果，后台不再重复弹通知；角标为警告态而非成功 ✓。
    expect(state.notifications).toHaveLength(0);
    expect(state.badgeTexts).toContain('!');

    const second = await sendGallery(retryImages);
    expect(second).toMatchObject({ ok: true, outcome: 'saved' });
    const retried = state.captureBodies[1]!.images as Array<{ url: string }>;
    expect(retried.map((item) => item.url)).toEqual([failedUrl]);
    expect(state.captureBodies[1]!.source).toMatchObject({
      url: 'https://example.com/post',
      title: '测试页',
    });
  });
});
