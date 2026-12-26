// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { planOfflineCapture, OFFLINE_REPORT_AUTO_RETRIES } from '../src/lib/offlinePolicy';
import { loadOfflineFailures, type OfflineQueueItem } from '../src/lib/session';
import type { ArticleCapturePayload, CapturePayload, CaptureReport, ImagesCapturePayload } from '../src/lib/types';

function imagesPayload(urls: string[]): ImagesCapturePayload {
  return {
    kind: 'images',
    source: {
      url: 'https://example.com/post',
      title: '测试页',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    },
    images: urls.map((url) => ({
      url,
      alt: '',
      caption: '',
      width: 100,
      height: 100,
      role: 'cover' as const,
    })),
  };
}

function articlePayload(): ArticleCapturePayload {
  return {
    kind: 'article',
    source: {
      url: 'https://example.com/post',
      title: '测试文章',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    },
    article: { markdown: '# 标题\n\n正文', html: '<h1>标题</h1>', text: '标题 正文', reading_min: 1 },
    images: [{ url: 'https://example.com/broken.png', role: 'inline' }],
  };
}

function queueItem(id: string, payload: CapturePayload): OfflineQueueItem {
  return { id, at: Date.now(), label: `记录 ${id}`, payload };
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

interface FlushControl {
  reports: Array<CaptureReport | { status: number; body: unknown }>;
  captureBodies: Array<Record<string, unknown>>;
  requestIds?: Array<string | null>;
  cacheReportsByRequestId?: boolean;
  /** 捕获请求发出后、返回前调用（用于模拟发送中入队/重启与并发）。 */
  onCapture?: (body: Record<string, unknown>, count: number, signal?: AbortSignal | null) => Promise<void> | void;
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function installChrome(control: FlushControl, queue: OfflineQueueItem[]): Record<string, unknown> {
  const store: Record<string, unknown> = {
    'Fullfold.bridgeToken': 'token-1',
    'Fullfold.offlineQueue': queue,
  };
  const noopEvent = { addListener: () => undefined, removeListener: () => undefined };
  vi.stubGlobal('chrome', {
    contextMenus: { removeAll: async () => undefined, update: () => undefined, create: () => undefined, onClicked: noopEvent },
    commands: { onCommand: noopEvent },
    alarms: { onAlarm: noopEvent, create: () => undefined, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: noopEvent,
      onStartup: noopEvent,
      onMessage: noopEvent,
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
      getManifest: () => ({ version: '0.2.7' }),
    },
    action: { setBadgeText: () => undefined, setBadgeBackgroundColor: () => undefined },
    notifications: { create: () => 'notice-id', onClicked: noopEvent },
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
    tabs: {
      query: async () => [],
      captureVisibleTab: async () => 'data:image/png;base64,AA==',
    },
    cookies: { getAll: async () => [] },
    scripting: { executeScript: async () => [{ result: null }] },
  });
  const captureCache = new Map<string, CaptureReport>();
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({ app: 'fullfold', protocol: 4, library: '测试库', inbox: 0 });
    }
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
      control.captureBodies.push(body);
      const requestId = new Headers(init?.headers).get('X-Fullfold-Capture-Id');
      control.requestIds?.push(requestId);
      const cached = requestId ? captureCache.get(requestId) : undefined;
      const next = cached ?? (control.reports.length > 1 ? control.reports.shift()! : control.reports[0]);
      if (control.cacheReportsByRequestId && requestId && next && !('status' in next)) {
        captureCache.set(requestId, next);
      }
      await control.onCapture?.(body, control.captureBodies.length, init?.signal);
      if (next && 'status' in next) return json(next.body, next.status);
      return json(
        next ?? { accepted: 1, duplicates: 0, failed: [], items: ['fallback'] },
      );
    }
    return json({ ok: true });
  });
  return store;
}

async function readQueue(): Promise<OfflineQueueItem[]> {
  const data = (await chrome.storage.local.get('Fullfold.offlineQueue')) as Record<string, unknown>;
  return (data['Fullfold.offlineQueue'] as OfflineQueueItem[] | undefined) ?? [];
}

async function flush(manual = false) {
  vi.resetModules();
  const { flushOfflineQueue } = await import('../src/background');
  return flushOfflineQueue(manual ? { manual: true } : {});
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('离线补存报告分类（纯函数）', () => {
  it('仅确认 saved/exists 且无失败才整体 resolved', () => {
    const payload = imagesPayload(['https://example.com/a.png']);
    expect(
      planOfflineCapture(payload, { accepted: 1, duplicates: 0, failed: [], items: ['id'] }),
    ).toMatchObject({ status: 'resolved', outcome: 'saved', failures: [] });
    expect(
      planOfflineCapture(payload, { accepted: 0, duplicates: 1, failed: [], items: [] }),
    ).toMatchObject({ status: 'resolved', outcome: 'exists', failures: [] });
  });

  it('全失败/全零混合结果分别保留残余载荷、失败原因与待确认标记', () => {
    const two = imagesPayload(['https://example.com/a.png', 'https://example.com/b.png']);
    const failedAll = planOfflineCapture(two, {
      accepted: 0,
      duplicates: 0,
      failed: [{ url: 'https://example.com/a.png', reason: 'http_403' }],
      items: [],
    });
    expect(failedAll.status).toBe('failed');
    if (failedAll.status !== 'failed') return;
    expect(failedAll.reason).toContain('http_403');
    // 全失败时没有任何子项确认入库：整条原样保留，不丢未在报告里单列的图片。
    expect((failedAll.residual as ImagesCapturePayload).images.map((img) => img.url)).toEqual([
      'https://example.com/a.png',
      'https://example.com/b.png',
    ]);

    const unknown = planOfflineCapture(two, { accepted: 0, duplicates: 0, failed: [], items: [] });
    expect(unknown.status).toBe('unknown');
    if (unknown.status !== 'unknown') return;
    expect(unknown.residual).toBe(two);

    const mixed = planOfflineCapture(two, {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: 'https://example.com/b.png', reason: 'unsupported_image' }],
      items: ['cap_1'],
    });
    expect(mixed.status).toBe('partial');
    if (mixed.status !== 'partial') return;
    expect((mixed.residual as ImagesCapturePayload).images.map((img) => img.url)).toEqual([
      'https://example.com/b.png',
    ]);
    expect(mixed.reason).toContain('unsupported_image');

    const articleMixed = planOfflineCapture(articlePayload(), {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: 'https://example.com/broken.png', reason: 'http_404' }],
      items: ['art_1'],
    });
    expect(articleMixed.status).toBe('resolved');
    if (articleMixed.status !== 'resolved') return;
    expect(articleMixed.failures).toEqual([
      { url: 'https://example.com/broken.png', reason: 'http_404' },
    ]);
  });
});

describe('flushOfflineQueue 按真实报告保留失败/未知/混合结果', () => {
  it('HTTP 200 全失败不清队列：保留载荷、原因与可重试记录，不当作已同步', async () => {
    const payload = imagesPayload(['https://example.com/a.png']);
    const control: FlushControl = {
      reports: [
        {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://example.com/a.png', reason: 'http_404' }],
          items: [],
        },
      ],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', payload)]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    const queue = await readQueue();
    expect(queue).toHaveLength(1);
    expect(queue[0]!.lastError).toContain('http_404');
    expect(queue[0]!.retryCount).toBe(1);
    expect(queue[0]!.pendingConfirmation).toBe(false);
    expect(queue[0]!.payload).toMatchObject({ kind: 'images' });
    expect(await loadOfflineFailures()).toEqual([]);
  });

  it('HTTP 200 全零后原载荷和请求号原样重试，保留待确认记录', async () => {
    const payload = imagesPayload(['https://example.com/a.png']);
    const requestId = 'cap_unknown_report';
    const control: FlushControl = {
      reports: [{ accepted: 0, duplicates: 0, failed: [], items: [] }],
      captureBodies: [],
      requestIds: [],
      cacheReportsByRequestId: true,
    };
    installChrome(control, [{ ...queueItem('q1', payload), requestId }]);

    expect(await flush()).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    expect(await flush(true)).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    expect(await readQueue()).toEqual([expect.objectContaining({
      requestId,
      payload,
      pendingConfirmation: true,
      lastError: expect.stringContaining('没有确认保存结果'),
    })]);
    expect(control.requestIds).toEqual([requestId, requestId]);
    expect(control.captureBodies).toEqual([payload, payload]);
    expect(await loadOfflineFailures()).toEqual([]);
  });

  it('已存在报告确认后才移除队列并计入已解决', async () => {
    const control: FlushControl = {
      reports: [{ accepted: 0, duplicates: 1, failed: [], items: [] }],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png']))]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    expect(await readQueue()).toEqual([]);
  });

  it.each([
    { mode: '自动', manual: false },
    { mode: '手动', manual: true },
  ])('混合报告被缓存时，重启后$mode补存只发送失败图片，并用同次落盘的新请求号', async ({ manual }) => {
    const requestId = 'cap_mixed';
    const firstUrl = 'https://example.com/a.png';
    const retryUrl = 'https://example.com/b.png';
    const control: FlushControl = {
      reports: [
        {
          accepted: 1,
          duplicates: 0,
          failed: [{ url: retryUrl, reason: 'http_403' }],
          items: ['cap_good'],
        },
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_retry'] },
      ],
      captureBodies: [],
      requestIds: [],
      cacheReportsByRequestId: true,
    };
    installChrome(control, [{ ...queueItem('q1', imagesPayload([firstUrl, retryUrl])), requestId }]);
    const storageSet = vi.spyOn(chrome.storage.local, 'set');

    expect(await flush()).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    const saved = (await readQueue())[0]!;
    expect(saved.payload).toEqual(imagesPayload([retryUrl]));
    expect(saved.lastError).toContain('http_403');
    const queueWrites = storageSet.mock.calls
      .map(([update]) => (update as Record<string, unknown>)['Fullfold.offlineQueue'])
      .filter((queue) => queue !== undefined);
    expect(queueWrites).toEqual([[saved]]);

    expect(await flush(manual)).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    expect(saved.requestId).toEqual(expect.any(String));
    expect(saved.requestId).not.toBe(requestId);
    expect(control.requestIds).toEqual([requestId, saved.requestId]);
    expect(control.captureBodies).toEqual([imagesPayload([firstUrl, retryUrl]), imagesPayload([retryUrl])]);
    expect(await readQueue()).toEqual([]);
    expect(await loadOfflineFailures()).toEqual([]);
  });

  it('连续确认失败时每次实际重试，达到上限停自动，手动可恢复', async () => {
    const payload = imagesPayload(['https://example.com/a.png']);
    const failedReport: CaptureReport = {
      accepted: 0,
      duplicates: 0,
      failed: [{ url: payload.images[0]!.url, reason: 'network_error' }],
      items: [],
    };
    const control: FlushControl = {
      reports: [
        ...Array<CaptureReport>(OFFLINE_REPORT_AUTO_RETRIES).fill(failedReport),
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_recovered'] },
      ],
      captureBodies: [],
      requestIds: [],
      cacheReportsByRequestId: true,
    };
    installChrome(control, [{ ...queueItem('q1', payload), requestId: 'cap_failures' }]);
    for (let i = 0; i < OFFLINE_REPORT_AUTO_RETRIES; i += 1) {
      await flush();
    }
    expect((await readQueue())[0]).toMatchObject({
      payload,
      retryCount: OFFLINE_REPORT_AUTO_RETRIES,
      manualRetryOnly: true,
      lastError: expect.stringContaining('network_error'),
    });

    expect(await flush()).toMatchObject({ synced: 0, remaining: 1 });
    expect(control.captureBodies).toHaveLength(OFFLINE_REPORT_AUTO_RETRIES);
    expect(await flush(true)).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    expect(control.captureBodies).toEqual(Array(OFFLINE_REPORT_AUTO_RETRIES + 1).fill(payload));
    expect(new Set(control.requestIds).size).toBe(OFFLINE_REPORT_AUTO_RETRIES + 1);
    expect(await readQueue()).toEqual([]);
  });

  it('混合结果写盘失败时保留原载荷和原请求号，之后可用旧报告重新裁剪', async () => {
    const retryUrl = 'https://example.com/b.png';
    const original = {
      ...queueItem('q1', imagesPayload(['https://example.com/a.png', retryUrl])),
      requestId: 'cap_before_failed_write',
    };
    const control: FlushControl = {
      reports: [
        { accepted: 1, duplicates: 0, failed: [{ url: retryUrl, reason: 'http_403' }], items: ['cap_good'] },
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_retry'] },
      ],
      captureBodies: [],
      requestIds: [],
      cacheReportsByRequestId: true,
    };
    installChrome(control, [original]);
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    vi.spyOn(chrome.storage.local, 'set').mockRejectedValueOnce(new Error('storage quota'));

    expect(await flush()).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    expect(warn).toHaveBeenCalled();
    expect(await readQueue()).toEqual([original]);
    expect(await flush()).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    const [residual] = await readQueue();
    expect(residual?.payload).toEqual(imagesPayload([retryUrl]));
    expect(await flush(true)).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    expect(control.requestIds).toEqual([original.requestId, original.requestId, residual?.requestId]);
    expect(residual?.requestId).not.toBe(original.requestId);
    expect(control.captureBodies).toEqual([original.payload, original.payload, imagesPayload([retryUrl])]);
  });

  it('响应超时后原载荷和请求号原样重试，取回已完成的缓存报告', async () => {
    const payload = imagesPayload(['https://example.com/a.png']);
    const requestId = 'cap_response_timeout';
    let begin!: () => void;
    const started = new Promise<void>((resolve) => { begin = resolve; });
    const control: FlushControl = {
      reports: [{ accepted: 1, duplicates: 0, failed: [], items: ['cap_saved_before_timeout'] }],
      captureBodies: [],
      requestIds: [],
      cacheReportsByRequestId: true,
      onCapture: (_body, count, signal) => {
        if (count !== 1) return;
        return new Promise<void>((_resolve, reject) => {
          signal!.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')), { once: true });
          begin();
        });
      },
    };
    installChrome(control, [{ ...queueItem('q1', payload), requestId }]);
    vi.resetModules();
    const { flushOfflineQueue } = await import('../src/background');
    vi.useFakeTimers();
    const pending = flushOfflineQueue();
    await started;
    await vi.advanceTimersByTimeAsync(45_000);

    expect(await pending).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    expect((await readQueue())[0]).toMatchObject({ requestId, payload });
    vi.useRealTimers();
    expect(await flush(true)).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    expect(control.requestIds).toEqual([requestId, requestId]);
    expect(control.captureBodies).toEqual([payload, payload]);
  });

  it('文章主体已入库但配图失败的混合结果：队列移除但失败原因进入失败记录', async () => {
    const control: FlushControl = {
      reports: [
        {
          accepted: 1,
          duplicates: 0,
          failed: [{ url: 'https://example.com/broken.png', reason: 'http_404' }],
          items: ['art_1'],
        },
      ],
      captureBodies: [],
    };
    const payload = articlePayload();
    installChrome(control, [{ ...queueItem('q1', payload), requestId: 'cap_article_mixed' }]);
    const storageSet = vi.spyOn(chrome.storage.local, 'set');
    const res = await flush(true);
    expect(res).toMatchObject({ synced: 1, remaining: 0, failed: 1 });
    expect(await flush()).toMatchObject({ synced: 0, remaining: 0, failed: 0 });
    expect(control.captureBodies).toEqual([payload]);
    const notices = storageSet.mock.calls
      .map(([update]) => (update as Record<string, unknown>)['Fullfold.lastResult'])
      .filter((notice) => notice !== undefined);
    expect(notices).toEqual([
      expect.objectContaining({ ok: false, message: '离线失败 1 条' }),
      expect.objectContaining({ ok: true, message: '离线队列已同步 1 条' }),
    ]);
    expect(await readQueue()).toEqual([]);
    const failures = await loadOfflineFailures();
    expect(failures).toHaveLength(1);
    expect(failures[0]!.reason).toBe('http_404');
    expect(failures[0]!.label).toContain('https://example.com/broken.png');
  });
});

describe('离线补存并发与持久化（回归）', () => {
  it('自动与手动同时触发只允许一次在途，不重复发送同一条记录', async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let started!: () => void;
    const startedAtCapture = new Promise<void>((resolve) => {
      started = resolve;
    });
    const payload = imagesPayload(['https://example.com/a.png']);
    const control: FlushControl = {
      reports: [{ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] }],
      captureBodies: [],
      onCapture: async (_body, count) => {
        if (count === 1) started();
        await gate;
      },
    };
    installChrome(control, [queueItem('q1', payload)]);
    vi.resetModules();
    const { flushOfflineQueue } = await import('../src/background');
    const first = flushOfflineQueue();
    await startedAtCapture;
    const second = flushOfflineQueue({ manual: true });
    const third = flushOfflineQueue();
    await sleep(30);
    expect(control.captureBodies).toHaveLength(1);
    release();
    const results = await Promise.all([first, second, third]);
    expect(control.captureBodies).toHaveLength(1);
    for (const result of results) expect(result).toMatchObject({ synced: 1, remaining: 0 });
    expect(await readQueue()).toEqual([]);
  });

  it('发送中入队的新任务不会被旧快照写回覆盖，结果剩余数包含新任务', async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let started!: () => void;
    const startedAtCapture = new Promise<void>((resolve) => {
      started = resolve;
    });
    const control: FlushControl = {
      reports: [{ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] }],
      captureBodies: [],
      onCapture: async (_body, count) => {
        if (count === 1) started();
        await gate;
      },
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png']))]);
    vi.resetModules();
    const { flushOfflineQueue } = await import('../src/background');
    const { enqueueOffline } = await import('../src/lib/session');
    const pending = flushOfflineQueue();
    await startedAtCapture;
    await enqueueOffline(imagesPayload(['https://example.com/new.png']), '发送中新增');
    expect((await readQueue()).map((item) => item.label)).toEqual(['记录 q1', '发送中新增']);
    release();
    const result = await pending;
    expect(result).toMatchObject({ synced: 1, remaining: 1 });
    expect((await readQueue()).map((item) => item.label)).toEqual(['发送中新增']);
  });

  it('发送中失败保留更新记录，同时保留期间新入队任务', async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let started!: () => void;
    const startedAtCapture = new Promise<void>((resolve) => {
      started = resolve;
    });
    const control: FlushControl = {
      reports: [
        {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://example.com/a.png', reason: 'http_403' }],
          items: [],
        },
      ],
      captureBodies: [],
      onCapture: async (_body, count) => {
        if (count === 1) started();
        await gate;
      },
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png']))]);
    vi.resetModules();
    const { flushOfflineQueue } = await import('../src/background');
    const { enqueueOffline } = await import('../src/lib/session');
    const pending = flushOfflineQueue();
    await startedAtCapture;
    await enqueueOffline(imagesPayload(['https://example.com/new.png']), '失败期间新增');
    release();
    const result = await pending;
    expect(result).toMatchObject({ synced: 0, remaining: 2, failed: 0 });
    const queue = await readQueue();
    expect(queue.map((item) => item.label)).toEqual(['记录 q1', '失败期间新增']);
    expect(queue[0]!.retryCount).toBe(1);
    expect(queue[0]!.lastError).toContain('http_403');
    expect(queue[1]!.retryCount).toBeUndefined();
    expect(await loadOfflineFailures()).toEqual([]);
  });

  it('逐条成功后立即落盘移除，处理下一条期间中断也不会重发已成功项', async () => {
    let queueAtSecond: string[] = [];
    const control: FlushControl = {
      reports: [
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] },
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_2'] },
      ],
      captureBodies: [],
      onCapture: async (_body, count) => {
        if (count === 1) return;
        const data = (await chrome.storage.local.get('Fullfold.offlineQueue')) as Record<string, unknown>;
        const stored = (data['Fullfold.offlineQueue'] as OfflineQueueItem[] | undefined) ?? [];
        queueAtSecond = stored.map((item) => item.id);
      },
    };
    installChrome(control, [
      queueItem('q1', imagesPayload(['https://example.com/a.png'])),
      queueItem('q2', imagesPayload(['https://example.com/b.png'])),
    ]);
    vi.resetModules();
    const { flushOfflineQueue } = await import('../src/background');
    const result = await flushOfflineQueue();
    expect(queueAtSecond).toEqual(['q2']);
    expect(result).toMatchObject({ synced: 2, remaining: 0, failed: 0 });
    expect(control.captureBodies).toHaveLength(2);
    expect(await readQueue()).toEqual([]);
  });
});

function avifQueuedPayload(): ImagesCapturePayload {
  return {
    ...imagesPayload(['https://example.com/photo.avif']),
    images: [
      {
        url: 'https://example.com/photo.avif',
        alt: '',
        caption: '',
        width: 10,
        height: 10,
        role: 'cover',
        data_base64: 'data:image/avif;base64,AAAA',
        preview_data_base64: 'data:image/webp;base64,cHJldmlldw==',
      },
    ],
  };
}

async function readLastResult(): Promise<{ message?: string }> {
  const data = (await chrome.storage.local.get('Fullfold.lastResult')) as Record<string, unknown>;
  return (data['Fullfold.lastResult'] as { message?: string } | undefined) ?? {};
}

describe('离线补存旧桌面端兼容', () => {
  it('旧桌面端离线补存把现代格式降级为预览字节，原队列载荷不被改写', async () => {
    const control: FlushControl = {
      reports: [{ accepted: 1, duplicates: 0, failed: [], items: ['cap_avif'] }],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', avifQueuedPayload())]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    const body = control.captureBodies[0]!;
    const sent = (body.images as Array<Record<string, unknown>>)[0]!;
    expect(sent.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    expect(sent).not.toHaveProperty('preview_data_base64');
    expect((await readLastResult()).message).toContain('格式已转换');
    expect(await readQueue()).toEqual([]);
  });

  it('旧桌面端离线补存返回重复条目时不提示已转换原图', async () => {
    const control: FlushControl = {
      reports: [{ accepted: 0, duplicates: 1, failed: [], items: [] }],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', avifQueuedPayload())]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    const body = control.captureBodies[0]!;
    const sent = (body.images as Array<Record<string, unknown>>)[0]!;
    expect(sent.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    const last = await readLastResult();
    expect(last.message).not.toContain('格式已转换');
    expect(last.message).not.toContain('原图未保留');
    expect(await readQueue()).toEqual([]);
  });
});

describe('图片载荷逐项对账（回归）', () => {
  it('回传缺失败项时保留未确认图片，不重发已确认图片', () => {
    const payload = imagesPayload([
      'https://example.com/a.png',
      'https://example.com/b.png',
      'https://example.com/c.png',
    ]);
    const plan = planOfflineCapture(payload, {
      accepted: 1,
      duplicates: 0,
      failed: [],
      items: ['cap_a'],
    });
    expect(plan.status).toBe('partial');
    if (plan.status !== 'partial') return;
    expect((plan.residual as ImagesCapturePayload).images.map((image) => image.url)).toEqual([
      'https://example.com/b.png',
      'https://example.com/c.png',
    ]);
    expect(plan.reason.length).toBeGreaterThan(0);
  });

  it('部分回传只列出中间失败图时，保留失败项与其后未确认项，移除已确认首图', () => {
    const payload = imagesPayload([
      'https://example.com/a.png',
      'https://example.com/b.png',
      'https://example.com/c.png',
    ]);
    const plan = planOfflineCapture(payload, {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: 'https://example.com/b.png', reason: 'http_403' }],
      items: ['cap_a'],
    });
    expect(plan.status).toBe('partial');
    if (plan.status !== 'partial') return;
    expect((plan.residual as ImagesCapturePayload).images.map((image) => image.url)).toEqual([
      'https://example.com/b.png',
      'https://example.com/c.png',
    ]);
    expect(plan.reason).toContain('http_403');
  });

  it('失败 URL 与载荷匹配不上时绝不当作完成，仍保留待重试图片', () => {
    const two = imagesPayload(['https://example.com/a.png', 'https://example.com/b.png']);
    const partial = planOfflineCapture(two, {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: 'https://example.com/redirected.png', reason: 'http_404' }],
      items: ['cap_a'],
    });
    expect(partial.status).not.toBe('resolved');
    if (partial.status !== 'partial') return;
    expect((partial.residual as ImagesCapturePayload).images.map((image) => image.url)).toEqual([
      'https://example.com/b.png',
    ]);
    expect(partial.reason).toContain('redirected.png');

    const single = imagesPayload(['https://example.com/a.png']);
    const ambiguous = planOfflineCapture(single, {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: 'https://example.com/redirected.png', reason: 'http_404' }],
      items: ['cap_a'],
    });
    expect(ambiguous.status).not.toBe('resolved');
    if (ambiguous.status !== 'unknown') return;
    expect((ambiguous.residual as ImagesCapturePayload).images.map((image) => image.url)).toEqual([
      'https://example.com/a.png',
    ]);
  });
});
