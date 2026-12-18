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
  /** 捕获请求发出后、返回前调用（用于模拟发送中入队/重启与并发）。 */
  onCapture?: (body: Record<string, unknown>, count: number) => Promise<void> | void;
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
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({ app: 'fullfold', protocol: 4, library: '测试库', inbox: 0 });
    }
    if (url.includes('/v1/capture')) {
      const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
      control.captureBodies.push(body);
      await control.onCapture?.(body, control.captureBodies.length);
      const next = control.reports.length > 1 ? control.reports.shift()! : control.reports[0];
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

  it('HTTP 200 全零不清队列：保留待确认且不写入永久失败', async () => {
    const control: FlushControl = {
      reports: [{ accepted: 0, duplicates: 0, failed: [], items: [] }],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png']))]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    const queue = await readQueue();
    expect(queue).toHaveLength(1);
    expect(queue[0]!.pendingConfirmation).toBe(true);
    expect(queue[0]!.lastError).toContain('没有确认保存结果');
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

  it('混合结果只保留失败图片重试，不丢失败项也不重发已存图', async () => {
    const control: FlushControl = {
      reports: [
        {
          accepted: 1,
          duplicates: 0,
          failed: [{ url: 'https://example.com/b.png', reason: 'http_403' }],
          items: ['cap_good'],
        },
        { accepted: 1, duplicates: 0, failed: [], items: ['cap_retry'] },
      ],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png', 'https://example.com/b.png']))]);
    const first = await flush();
    expect(first).toMatchObject({ synced: 0, remaining: 1, failed: 0 });
    let queue = await readQueue();
    expect(queue).toHaveLength(1);
    expect((queue[0]!.payload as ImagesCapturePayload).images.map((img) => img.url)).toEqual([
      'https://example.com/b.png',
    ]);
    expect(queue[0]!.lastError).toContain('http_403');
    expect(control.captureBodies).toHaveLength(1);
    expect((control.captureBodies[0]!.images as Array<{ url: string }>).map((img) => img.url)).toEqual([
      'https://example.com/a.png',
      'https://example.com/b.png',
    ]);

    const second = await flush();
    expect(second).toMatchObject({ synced: 1, remaining: 0, failed: 0 });
    queue = await readQueue();
    expect(queue).toEqual([]);
    expect(control.captureBodies).toHaveLength(2);
    expect((control.captureBodies[1]!.images as Array<{ url: string }>).map((img) => img.url)).toEqual([
      'https://example.com/b.png',
    ]);
    expect(await loadOfflineFailures()).toEqual([]);
  });

  it('连续失败/未确认达到上限后停止自动重试，手动同步仍可重试且原因保留', async () => {
    const control: FlushControl = {
      reports: [
        {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://example.com/a.png', reason: 'network_error' }],
          items: [],
        },
      ],
      captureBodies: [],
    };
    installChrome(control, [queueItem('q1', imagesPayload(['https://example.com/a.png']))]);
    for (let i = 0; i < OFFLINE_REPORT_AUTO_RETRIES; i += 1) {
      await flush();
    }
    expect(control.captureBodies).toHaveLength(OFFLINE_REPORT_AUTO_RETRIES);
    let queue = await readQueue();
    expect(queue[0]!.retryCount).toBe(OFFLINE_REPORT_AUTO_RETRIES);
    expect(queue[0]!.manualRetryOnly).toBe(true);
    expect(queue[0]!.lastError).toContain('network_error');

    const blocked = await flush();
    expect(blocked).toMatchObject({ synced: 0, remaining: 1 });
    expect(control.captureBodies).toHaveLength(OFFLINE_REPORT_AUTO_RETRIES);

    await flush(true);
    expect(control.captureBodies).toHaveLength(OFFLINE_REPORT_AUTO_RETRIES + 1);
    queue = await readQueue();
    expect(queue).toHaveLength(1);
    expect(queue[0]!.lastError).toContain('network_error');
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
    installChrome(control, [queueItem('q1', articlePayload())]);
    const res = await flush();
    expect(res).toMatchObject({ synced: 1, remaining: 0, failed: 1 });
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
