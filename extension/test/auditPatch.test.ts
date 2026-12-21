// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CapturePayload } from '../src/lib/types';

function installStorage(
  initial: Record<string, unknown> = {},
  opts: { failSet?: boolean; failGet?: boolean } = {},
) {
  const store: Record<string, unknown> = { ...initial };
  const state = { failSet: opts.failSet === true, failGet: opts.failGet === true };
  vi.stubGlobal('chrome', {
    runtime: { getManifest: () => ({ version: '0.2.12', version_name: '0.2.12' }) },
    storage: {
      local: {
        get: async (key: string | string[]) => {
          if (state.failGet) throw new Error('storage read failed');
          if (Array.isArray(key)) {
            const out: Record<string, unknown> = {};
            for (const k of key) if (k in store) out[k] = store[k];
            return out;
          }
          return key in store ? { [key]: store[key] } : {};
        },
        set: async (payload: Record<string, unknown>) => {
          if (state.failSet) throw new Error('quota exceeded');
          Object.assign(store, payload);
        },
        remove: async (key: string | string[]) => {
          for (const k of Array.isArray(key) ? key : [key]) delete store[k];
        },
      },
    },
  });
  return { store, state };
}

/** 最小内存 IndexedDB：满足 offlineIdb 的 open/transaction/objectStore 调用形状。 */
function installFakeIdb(): {
  failPut: boolean;
  failGet: boolean;
  payloads: () => Map<string, unknown>;
} {
  const stores = new Map<string, Map<string, unknown>>();
  const control = {
    failPut: false,
    failGet: false,
    payloads: () => stores.get('payloads') ?? new Map<string, unknown>(),
  };
  const db = {
    objectStoreNames: { contains: (name: string) => stores.has(name) },
    createObjectStore: (name: string) => {
      if (!stores.has(name)) stores.set(name, new Map());
      return {};
    },
    transaction: (name: string) => {
      const map = stores.get(name) ?? new Map<string, unknown>();
      const tx: Record<string, unknown> = {};
      tx.objectStore = () => ({
        put: (value: unknown, key: string) => {
          if (control.failPut) throw new Error('idb put failed');
          map.set(key, value);
          return { result: key };
        },
        get: (key: string) => {
          if (control.failGet) throw new Error('idb read failed');
          return { result: map.get(key) };
        },
        delete: (key: string) => {
          map.delete(key);
          return { result: undefined };
        },
        getAllKeys: () => ({ result: Array.from(map.keys()) }),
      });
      queueMicrotask(() => (tx.oncomplete as (() => void) | undefined)?.());
      return tx;
    },
    close: () => undefined,
  };
  vi.stubGlobal('indexedDB', {
    open: () => {
      const req: Record<string, unknown> = {};
      queueMicrotask(() => {
        req.result = db;
        if (!stores.has('payloads')) {
          (req.onupgradeneeded as (() => void) | undefined)?.();
        }
        (req.onsuccess as (() => void) | undefined)?.();
      });
      return req;
    },
  });
  return control;
}

const basePayload: CapturePayload = {
  kind: 'images',
  source: {
    url: 'https://example.com/post',
    title: '示例',
    site: 'example.com',
    author: null,
    published_at: null,
    excerpt: null,
  },
  images: [],
};

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('R6 阻断 #1 离线队列读取失败 fail-closed', () => {
  const bigPayload = (): CapturePayload => ({
    ...basePayload,
    images: [
      {
        url: 'https://example.com/keep.png',
        alt: '',
        caption: '',
        width: 10,
        height: 10,
        role: 'cover',
        data_base64: `data:image/png;base64,${'B'.repeat(300 * 1024)}`,
      },
    ],
  });

  it('storage 读取失败时拒绝写入且不覆盖队列、不清理 IDB 载荷，恢复后可完整加载', async () => {
    const { store, state } = installStorage();
    const idb = installFakeIdb();
    const { enqueueOffline, loadOfflineQueue, loadOfflineQueueState } = await import(
      '../src/lib/session'
    );
    const original = bigPayload();
    await enqueueOffline(original, '原大截图');
    const rawBefore = JSON.parse(JSON.stringify(store['Fullfold.offlineQueue.release']));
    const keysBefore = Array.from(idb.payloads().keys());
    expect(keysBefore.length).toBe(1);

    state.failGet = true;
    await expect(loadOfflineQueue()).rejects.toThrow(/离线队列读取失败/);
    const failed = await loadOfflineQueueState();
    expect(failed.ok).toBe(false);
    if (!failed.ok) expect(failed.error).toMatch(/离线队列读取失败/);
    await expect(enqueueOffline(bigPayload(), '不应写入')).rejects.toThrow(/离线队列加载失败/);
    expect(store['Fullfold.offlineQueue.release']).toEqual(rawBefore);
    expect(Array.from(idb.payloads().keys())).toEqual(keysBefore);

    state.failGet = false;
    const restored = await loadOfflineQueue();
    expect(restored).toHaveLength(1);
    expect((restored[0]!.payload as CapturePayload).images[0]!.data_base64).toBe(
      original.images[0]!.data_base64,
    );
  });

  it('IDB 载荷读取失败时拒绝写入/完成操作且保留队列与载荷，恢复后可重试', async () => {
    installStorage();
    const idb = installFakeIdb();
    const {
      enqueueOffline,
      completeOfflineQueueItem,
      loadOfflineQueue,
      loadOfflineQueueState,
    } = await import('../src/lib/session');
    const original = bigPayload();
    await enqueueOffline(original, '待同步');
    const [queued] = await loadOfflineQueue();
    const storeQueue = (await chrome.storage.local.get('Fullfold.offlineQueue.release'))[
      'Fullfold.offlineQueue.release'
    ];
    const rawBefore = JSON.parse(JSON.stringify(storeQueue));
    const keysBefore = Array.from(idb.payloads().keys());

    idb.failGet = true;
    await expect(loadOfflineQueue()).rejects.toThrow(/离线载荷读取失败/);
    const failed = await loadOfflineQueueState();
    expect(failed.ok).toBe(false);
    if (!failed.ok) expect(failed.error).toMatch(/离线载荷读取失败/);
    await expect(enqueueOffline(bigPayload(), '不应写入')).rejects.toThrow(/离线队列加载失败/);
    await expect(completeOfflineQueueItem(queued!.id)).rejects.toThrow(/离线队列加载失败/);
    expect(
      (await chrome.storage.local.get('Fullfold.offlineQueue.release'))[
        'Fullfold.offlineQueue.release'
      ],
    ).toEqual(rawBefore);
    expect(Array.from(idb.payloads().keys())).toEqual(keysBefore);

    idb.failGet = false;
    const restored = await loadOfflineQueue();
    expect(restored).toHaveLength(1);
    expect((restored[0]!.payload as CapturePayload).images[0]!.data_base64).toBe(
      original.images[0]!.data_base64,
    );
  });
});

describe('审计 #05/#19 离线队列大载荷与失败原子性', () => {
  it('大截图完整存入 IndexedDB，队列元数据不携带/不剥离 data_base64', async () => {
    const { store } = installStorage();
    installFakeIdb();
    const { enqueueOffline, loadOfflineQueue } = await import('../src/lib/session');
    const big = `data:image/png;base64,${'A'.repeat(300 * 1024)}`;
    const payload: CapturePayload = {
      ...basePayload,
      images: [{ url: 'https://example.com/shot.png', alt: '', caption: '', width: 10, height: 10, role: 'cover', data_base64: big }],
    };
    await enqueueOffline(payload, '大截图');
    const raw = store['Fullfold.offlineQueue.release'] as Array<Record<string, unknown>>;
    expect(raw).toHaveLength(1);
    expect(raw[0]!.payloadRef).toBe('idb');
    expect(raw[0]!.payload).toBeUndefined();
    expect(String(raw[0]!.payloadKey)).toMatch(/^q:release:/);
    const loaded = await loadOfflineQueue();
    expect((loaded[0]!.payload as CapturePayload).images[0]!.data_base64).toBe(big);
  });

  it('本地存储写失败时 enqueueOffline 明确报错且不改动队列', async () => {
    const { store, state } = installStorage();
    installFakeIdb();
    const { enqueueOffline, loadOfflineQueue } = await import('../src/lib/session');
    state.failSet = true;
    await expect(enqueueOffline(basePayload, '失败项')).rejects.toThrow(/离线暂存失败/);
    expect(store['Fullfold.offlineQueue.release']).toBeUndefined();
    expect(await loadOfflineQueue()).toEqual([]);
  });

  it('永久失败原子移出队列并保留可恢复载荷；写失败时队列保持原样', async () => {
    installFakeIdb();
    const { store, state } = installStorage();
    const { enqueueOffline, failOfflineQueueItem, loadOfflineFailures, loadOfflineQueue } =
      await import('../src/lib/session');
    const payload: CapturePayload = {
      ...basePayload,
      images: [{ url: 'https://example.com/a.png', alt: '', caption: '', width: 1, height: 1, role: 'cover', data_base64: 'data:image/png;base64,QUJD' }],
    };
    await enqueueOffline(payload, '可恢复任务');
    const [item] = await loadOfflineQueue();
    state.failSet = true;
    await expect(failOfflineQueueItem(item!, '永久错误')).rejects.toThrow();
    expect(await loadOfflineQueue()).toHaveLength(1);
    expect(await loadOfflineFailures()).toEqual([]);
    state.failSet = false;
    await failOfflineQueueItem(item!, '永久错误');
    expect(await loadOfflineQueue()).toHaveLength(0);
    const failures = await loadOfflineFailures();
    expect(failures).toHaveLength(1);
    expect(failures[0]!.payloadKey).toMatch(/^f:release:/);
    const { getOfflinePayload } = await import('../src/lib/offlineIdb');
    expect(await getOfflinePayload(failures[0]!.payloadKey!)).toEqual(payload);
    void store;
  });
});

describe('审计 #20 旧请求 401 不得清除新配对 token', () => {
  it('clearToken 带 expectedToken 只清除匹配的当前 token', async () => {
    const { store } = installStorage();
    const { loadToken, saveToken, clearToken } = await import('../src/lib/session');
    await saveToken('old-token', 'release');
    await Promise.all([saveToken('new-token', 'release'), clearToken('release', 'old-token')]);
    expect(await loadToken('release')).toBe('new-token');
    await clearToken('release', 'old-token');
    expect(await loadToken('release')).toBe('new-token');
    await clearToken('release', 'new-token');
    expect(store['Fullfold.bridgeToken.release']).toBeUndefined();
  });
});

describe('审计 #13 稳定捕获请求号', () => {
  it('sendCapture 把请求号写入 X-Fullfold-Capture-Id 头', async () => {
    installStorage();
    let headers: Record<string, string> = {};
    vi.stubGlobal('fetch', async (_url: string, init?: RequestInit) => {
      headers = (init?.headers ?? {}) as Record<string, string>;
      return new Response(JSON.stringify({ accepted: 1, duplicates: 0, failed: [], items: ['i'] }), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    });
    const { sendCapture } = await import('../src/lib/bridge');
    const result = await sendCapture(47800, 'token', basePayload, 'cap_stable_123');
    expect(result.ok).toBe(true);
    expect(headers['X-Fullfold-Capture-Id']).toBe('cap_stable_123');
  });

  it('deliverCapture 发送失败转离线时复用同一请求号，401 时带旧 token 清理', async () => {
    const { deliverCaptureWithReport } = await import('../src/lib/captureFlow');
    const enqueueOffline = vi.fn(async () => 1);
    let sentId = '';
    const deps = {
      loadToken: async () => 'token-1',
      probeBridge: async () => ({ ok: true as const, port: 47800 }),
      sendCapture: async (_p: number, _t: string, _payload: CapturePayload, requestId?: string) => {
        sentId = requestId ?? '';
        return { ok: false as const, code: 'network_error' as const, message: 'down' };
      },
      enqueueOffline,
      afterQueue: async () => undefined,
      clearToken: vi.fn(async () => undefined),
      checkLimits: () => null,
      announce: vi.fn(async () => undefined),
    };
    const result = await deliverCaptureWithReport(basePayload, '暂存', 3, deps);
    expect(result.outcome).toBe('queued');
    expect(sentId).toMatch(/^cap_/);
    expect(enqueueOffline).toHaveBeenCalledWith(basePayload, '暂存', sentId);

    let requestId = '';
    const unauthorizedDeps = {
      ...deps,
      loadToken: async () => 'old-token',
      probeBridge: async () => ({ ok: true as const, port: 47800, health: { app: 'fullfold', protocol: 4, library: '测试库', inbox: 0, edition: 'release' } }),
      sendCapture: async (_p: number, _t: string, _payload: CapturePayload, rid?: string) => {
        requestId = rid ?? '';
        return { ok: false as const, code: 'unauthorized' as const, message: '401' };
      },
    };
    const failed = await deliverCaptureWithReport(basePayload, '保存', 3, unauthorizedDeps);
    expect(failed.outcome).toBe('failed');
    expect(requestId).toMatch(/^cap_/);
    expect(unauthorizedDeps.clearToken).toHaveBeenCalledWith('release', 'old-token');
  });
});

describe('审计 #18 图片流式读取与在途预算', () => {
  it('预算按 base64 放大预占，settle 超限会释放预占', async () => {
    const { InFlightByteBudget } = await import('../src/lib/imageFetch');
    const budget = new InFlightByteBudget(10);
    expect(budget.reserveEncoded(9)).toBe(false);
    expect(budget.reserveEncoded(6)).toBe(true);
    expect(budget.inFlight).toBe(8);
    expect(budget.settle(8, 11)).toBe(false);
    expect(budget.inFlight).toBe(0);
    expect(budget.used).toBe(0);
  });

  it('缺少 content-length 的超大响应边读边累计，超限立即 cancel 流且不读完', async () => {
    const { enrichPayloadWithImageBytes } = await import('../src/lib/imageFetch');
    let reads = 0;
    let cancelled = false;
    const body = {
      getReader() {
        return {
          async read() {
            reads += 1;
            if (reads <= 4) return { done: false, value: new Uint8Array(4 * 1024 * 1024) };
            return { done: true, value: undefined };
          },
          async cancel() {
            cancelled = true;
          },
          releaseLock() {},
        };
      },
    };
    const fakeResponse = {
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'image/png' }),
      body,
      arrayBuffer: async () => new ArrayBuffer(0),
    } as unknown as Response;
    const fakeFetch = (async () => fakeResponse) as unknown as typeof fetch;
    const result = await enrichPayloadWithImageBytes(
      {
        ...basePayload,
        images: [{ url: 'https://example.com/huge.png', alt: '', caption: '', width: 1, height: 1, role: 'cover' }],
      },
      'https://example.com/post',
      undefined,
      { fetch: fakeFetch },
    );
    expect(cancelled).toBe(true);
    expect(reads).toBeLessThanOrEqual(4);
    expect(result.localized).toBe(0);
    expect(result.failed[0]?.reason).toBe('too_large');
  });
});

describe('审计 #07 视频 202 只在桌面端落盘后返回', () => {
  it('503 明确失败可重试；只有 202 带 job_id 才算受理成功', async () => {
    installStorage();
    const { sendVideoCapture } = await import('../src/lib/bridge');
    const { isRetryLater } = await import('../src/lib/offlinePolicy');
    const payload = {
      platform: 'x' as const,
      page_url: 'https://x.com/alice/status/1',
      title: '示例视频',
      captured_at: '2026-12-22T00:00:00.000Z',
      tags: [],
      folders: [],
    };
    vi.stubGlobal('fetch', async () =>
      new Response(JSON.stringify({ error: 'video_unavailable' }), {
        status: 503,
        headers: { 'content-type': 'application/json' },
      }),
    );
    const failed = await sendVideoCapture(47800, 'token', payload);
    expect(failed.ok).toBe(false);
    if (!failed.ok) {
      expect(failed.code).toBe('unavailable');
      expect(isRetryLater(failed.code)).toBe(true);
    }
    vi.stubGlobal('fetch', async () =>
      new Response(JSON.stringify({ job_id: 'vjob-1' }), {
        status: 202,
        headers: { 'content-type': 'application/json' },
      }),
    );
    const accepted = await sendVideoCapture(47800, 'token', payload);
    expect(accepted.ok).toBe(true);
    if (accepted.ok) expect(accepted.jobId).toBe('vjob-1');
  });
});

describe('审计 #19 完成回包原子移除队列项', () => {
  it('写失败时队列项保留且不追加额外失败摘要', async () => {
    installFakeIdb();
    const { state } = installStorage();
    const { enqueueOffline, completeOfflineQueueItem, loadOfflineQueue } =
      await import('../src/lib/session');
    await enqueueOffline(basePayload, '待完成');
    const [item] = await loadOfflineQueue();
    state.failSet = true;
    await expect(
      completeOfflineQueueItem(item!.id, [{ label: '残项', reason: '部分失败' }]),
    ).rejects.toThrow();
    expect(await loadOfflineQueue()).toHaveLength(1);
  });
});
