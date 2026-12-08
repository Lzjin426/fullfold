// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';

function event() {
  const listeners = new Set<(details: unknown) => void>();
  return {
    listeners,
    addListener: vi.fn((fn: (details: unknown) => void) => listeners.add(fn)),
    removeListener: vi.fn((fn: (details: unknown) => void) => listeners.delete(fn)),
    emit: (details: unknown) => listeners.forEach((fn) => fn(details)),
  };
}

function installChrome() {
  const onBeforeRequest = event();
  const onRemoved = event();
  const onUpdated = event();
  const sessionStore: Record<string, unknown> = { 'Fullfold.sniff.7': { pageUrl: '', items: [] } };
  const localStore: Record<string, unknown> = {};
  const menusCreate = vi.fn();
  const menusRemove = vi.fn();
  const closeDocument = vi.fn(async () => {});
  const chromeMock = {
    webRequest: { onBeforeRequest },
    tabs: { onRemoved, onUpdated, TAB_ID_NONE: -1 },
    contextMenus: { create: menusCreate, remove: menusRemove },
    runtime: {
      lastError: undefined,
      getURL: (path: string) => path,
      getContexts: vi.fn(async () => [{ contextType: 'OFFSCREEN_DOCUMENT' }]),
      sendMessage: vi.fn(async () => ({ accepted: true })),
    },
    offscreen: {
      createDocument: vi.fn(async () => {}),
      closeDocument,
      Reason: { BLOBS: 'BLOBS' },
    },
    storage: {
      local: {
        get: vi.fn(async (keys: string | string[]) => {
          if (Array.isArray(keys)) return Object.fromEntries(keys.map((k) => [k, localStore[k]]));
          return typeof keys === 'string' ? { [keys]: localStore[keys] } : { ...localStore };
        }),
        set: vi.fn(async (items: Record<string, unknown>) => Object.assign(localStore, items)),
      },
      session: {
        get: vi.fn(async (key: string | null) => (key === null ? { ...sessionStore } : { [key]: sessionStore[key] })),
        set: vi.fn(async (items: Record<string, unknown>) => Object.assign(sessionStore, items)),
        remove: vi.fn(async (keys: string | string[]) => {
          for (const key of Array.isArray(keys) ? keys : [keys]) delete sessionStore[key];
        }),
      },
    },
    declarativeNetRequest: {
      getSessionRules: vi.fn(async () => []),
      updateSessionRules: vi.fn(async () => {}),
      RuleActionType: { MODIFY_HEADERS: 'modifyHeaders' },
      HeaderOperation: { SET: 'set' },
      ResourceType: { XMLHTTPREQUEST: 'xmlhttprequest', MEDIA: 'media', OTHER: 'other' },
    },
  };
  vi.stubGlobal('chrome', chromeMock);
  return { chromeMock, onBeforeRequest, onRemoved, onUpdated, sessionStore, localStore, menusCreate, menusRemove, closeDocument };
}

describe('轻量视频 MV3 门控', () => {
  beforeEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it('关闭态卸载持久化监听、清 session、移除菜单并关闭 offscreen', async () => {
    const ctx = installChrome();
    const service = await import('../src/videoService');
    service.registerVideoSniffing();
    expect(ctx.onBeforeRequest.addListener).toHaveBeenCalledTimes(2);
    await service.applyVideoGate(false);
    expect(ctx.onBeforeRequest.removeListener).toHaveBeenCalledTimes(2);
    expect(ctx.onBeforeRequest.listeners.size).toBe(0);
    expect(ctx.sessionStore['Fullfold.sniff.7']).toBeUndefined();
    expect(ctx.menusRemove).toHaveBeenCalledWith('fullfold-save-video', expect.any(Function));
    expect(ctx.closeDocument).toHaveBeenCalled();
    expect(service.videoGateEnabled()).toBe(false);
  });

  it('开启态挂回监听、注册 video 菜单并落盘嗅探缓冲', async () => {
    const ctx = installChrome();
    const service = await import('../src/videoService');
    service.registerVideoSniffing();
    // pending 状态缓冲一条合法媒体请求
    for (const listener of ctx.onBeforeRequest.listeners) {
      listener({ type: 'media', url: 'https://cdn.example.com/a.mp4', tabId: 3 });
    }
    await service.applyVideoGate(true);
    expect(service.videoGateEnabled()).toBe(true);
    expect(ctx.menusCreate).toHaveBeenCalledWith(
      expect.objectContaining({ id: 'fullfold-save-video', contexts: ['video'] }),
      expect.any(Function),
    );
    await new Promise((resolve) => setTimeout(resolve, 10));
    const record = ctx.sessionStore['Fullfold.sniff.3'] as { items: Array<{ url: string }> };
    expect(record.items[0]?.url).toBe('https://cdn.example.com/a.mp4');
  });

  it('视频下载 DNR 规则落在 47950–47999 且带 tabIds [-1]', async () => {
    const ctx = installChrome();
    ctx.localStore['Fullfold.bridgeToken'] = 'token';
    vi.stubGlobal(
      'fetch',
      vi.fn(async () =>
        new Response(
          JSON.stringify({ app: 'fullfold', protocol: 3, library: 'lib', inbox: 0, video_capture_enabled: true }),
          { status: 200, headers: { 'content-type': 'application/json' } },
        ),
      ),
    );
    const service = await import('../src/videoService');
    await service.applyVideoGate(true);
    const result = await service.startVideoSave(
      [{ videoUrl: 'https://cdn.example.com/a.mp4', pageUrl: 'https://example.com/post', pageTitle: '文章' }],
      { busy: () => {}, succeed: async () => {}, fail: async () => {} },
    );
    expect(result.ok).toBe(true);
    const calls = ctx.chromeMock.declarativeNetRequest.updateSessionRules.mock.calls;
    const rule = calls.flatMap((call) => ((((call as unknown) as unknown[])[0] as { addRules?: Array<Record<string, unknown>> })).addRules ?? [])[0] as {
      id: number;
      condition: { tabIds: number[] };
    };
    expect(rule.id).toBeGreaterThanOrEqual(47950);
    expect(rule.id).toBeLessThanOrEqual(47999);
    expect(rule.condition.tabIds).toEqual([-1]);
  });
});

describe('轻量视频门控：审查回归', () => {
  beforeEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it('冷启动读镜像期间实时关闭生效后，迟到的 initialize 不再覆盖', async () => {
    const ctx = installChrome();
    ctx.localStore['Fullfold.videoCaptureEnabled'] = true;
    let release: (() => void) | undefined;
    const get = ctx.chromeMock.storage.local.get;
    ctx.chromeMock.storage.local.get = vi.fn(async (keys: string | string[]) => {
      await new Promise<void>((resolve) => { release = resolve; });
      return get(keys);
    });
    const service = await import('../src/videoService');
    const initializing = service.initializeVideoGate();
    await new Promise((resolve) => setTimeout(resolve, 10));
    await service.applyVideoGate(false);
    expect(service.videoGateEnabled()).toBe(false);
    release?.();
    await initializing;
    expect(service.videoGateEnabled()).toBe(false);
  });

  it('批量预下载第二个任务启动失败时丢弃已暂存任务，避免 held Blob 泄漏', async () => {
    const ctx = installChrome();
    ctx.localStore['Fullfold.bridgeToken'] = 'token';
    vi.stubGlobal('fetch', vi.fn(async () => new Response(
      JSON.stringify({ app: 'fullfold', protocol: 3, library: 'lib', inbox: 0, video_capture_enabled: true }),
      { status: 200, headers: { 'content-type': 'application/json' } },
    )));
    let runCount = 0;
    const messages: Array<Record<string, unknown>> = [];
    (ctx.chromeMock.runtime as unknown as { sendMessage: unknown }).sendMessage = vi.fn(async (message: Record<string, unknown>) => {
      messages.push(message);
      if (message.type === 'video-run') {
        runCount += 1;
        if (runCount === 1) return { accepted: true };
        throw new Error('offscreen unavailable');
      }
      if (message.type === 'video-discard') return { accepted: true };
      return { accepted: true };
    });
    const service = await import('../src/videoService');
    const result = await service.startVideoPrefetch([
      { videoUrl: 'https://cdn.example.com/a.mp4', pageUrl: 'https://example.com/a', pageTitle: 'A' },
      { videoUrl: 'https://cdn.example.com/b.mp4', pageUrl: 'https://example.com/a', pageTitle: 'A' },
    ]);
    expect(result.ok).toBe(false);
    const discard = messages.find((message) => message.type === 'video-discard');
    expect(discard?.jobIds).toHaveLength(1);
  }, 10000);

  it('关闭右键菜单前先核验总开关，关闭态不扫帧、不请求 X syndication', async () => {
    const ctx = installChrome();
    const executeScript = vi.fn(async () => []);
    (ctx.chromeMock as unknown as { scripting: { executeScript: typeof executeScript } }).scripting = { executeScript };
    const urls: string[] = [];
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
      urls.push(String(input));
      return new Response(
        JSON.stringify({ app: 'fullfold', protocol: 3, library: 'lib', inbox: 0, video_capture_enabled: false }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      );
    }));
    const service = await import('../src/videoService');
    const fail = vi.fn(async () => {});
    await service.handleSaveVideoMenu(
      { menuItemId: 'fullfold-save-video', editable: false, srcUrl: 'blob:https://x.com/mock', pageUrl: 'https://x.com/a/status/1' },
      { id: 4, url: 'https://x.com/a/status/1', title: 'X' } as chrome.tabs.Tab,
      { busy: () => {}, succeed: async () => {}, fail },
    );
    expect(fail).toHaveBeenCalled();
    expect(service.videoGateEnabled()).toBe(false);
    expect(executeScript).not.toHaveBeenCalled();
    expect(urls.some((url) => url.includes('syndication'))).toBe(false);
  });
});
