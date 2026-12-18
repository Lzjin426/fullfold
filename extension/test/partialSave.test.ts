// @vitest-environment jsdom
/**
 * 图片批量保存部分失败：逐项对账、已保存 N / 未保存 M、仅重试失败项，
 * 旧桥缺明细时不假装可重试、不重提已成功图片。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CollectedPageImage } from '../src/lib/collect';
import type { SaveFinish, SaveTaskHooks } from '../src/lib/saveTasks';

const enrichMock = vi.hoisted(() => vi.fn());
const extractArticleFromTab = vi.hoisted(() => vi.fn());

vi.mock('../src/lib/imageFetch', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/imageFetch')>();
  return { ...actual, enrichPayloadWithImageBytes: enrichMock };
});
vi.mock('../src/lib/tabExtract', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/tabExtract')>();
  return { ...actual, extractArticleFromTab };
});

interface Observed {
  notices: Array<{
    notice: { kind?: string; title?: string; sub?: string };
    message: string;
    ok: boolean;
  }>;
  finishes: SaveFinish[];
}

function image(url: string, alt: string, width = 1200, height = 800): CollectedPageImage {
  return { url, alt, caption: `${alt} caption`, width, height };
}

const IMG_A = image('https://example.com/a.jpg', 'A');
const IMG_B = image('https://example.com/b.jpg', 'B');
const IMG_C = image('https://example.com/c.jpg', 'C', 500, 500);

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(): void {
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
      onMessage: noopEvent,
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
      getManifest: () => ({ version: '0.2.10' }),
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
    scripting: { executeScript: async () => [{ result: null }] },
  });
}

function hooks(observed: Observed): SaveTaskHooks {
  return {
    send: (message) => {
      if (message.type === 'save-finish') observed.finishes.push(message);
    },
    announce: async (notice, message, ok) => {
      observed.notices.push({
        notice: { kind: notice.kind, title: notice.title, sub: notice.sub },
        message,
        ok,
      });
    },
    afterQueue: async () => undefined,
    isCancelled: () => false,
  };
}

let captureReports: unknown[] = [];
const captures: Array<Record<string, unknown>> = [];

function installFetch(): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({
        app: 'fullfold',
        protocol: 4,
        library: '测试库',
        inbox: 0,
        capabilities: { original_preview: true },
      });
    }
    if (url.includes('/v1/capture')) {
      captures.push(JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>);
      const next = captureReports.shift();
      return json(next ?? { accepted: 0, duplicates: 0, failed: [], items: [] });
    }
    return json({ ok: true });
  });
}

function setup(reports: unknown[]): void {
  captureReports = [...reports];
  captures.length = 0;
  installChrome();
  installFetch();
  enrichMock.mockImplementation(async (payload: { images?: unknown[] }) => ({
    payload,
    localized: payload.images?.length ?? 0,
    total: payload.images?.length ?? 0,
    fallbackCount: 0,
    fallbacks: [],
    failed: [],
  }));
  vi.resetModules();
}

function imageTask(images: CollectedPageImage[]) {
  return {
    taskId: 'images-1',
    kind: 'images' as const,
    tabId: 1,
    pageUrl: 'https://example.com/post',
    pageTitle: '测试页',
    label: '已保存 3 张图片',
    options: { folders: ['收件箱'], tags: ['设计'], note: '来源页备注' },
    images,
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  enrichMock.mockReset();
  extractArticleFromTab.mockReset();
});

describe('planImagesSaveResult 逐项对账（纯函数）', () => {
  it('完整成功要求所有图片确认入库且无失败；全失败单独识别', async () => {
    const { planImagesSaveResult } = await import('../src/lib/partialSave');
    const complete = planImagesSaveResult([IMG_A, IMG_B], {
      accepted: 1,
      duplicates: 1,
      failed: [],
      items: ['a'],
    });
    expect(complete).toMatchObject({
      kind: 'complete',
      savedCount: 2,
      unsavedCount: 0,
      retryable: false,
    });
    const failed = planImagesSaveResult([IMG_A, IMG_B], {
      accepted: 0,
      duplicates: 0,
      failed: [
        { url: IMG_A.url, reason: 'http_404' },
        { url: IMG_B.url, reason: 'http_403' },
      ],
      items: [],
    });
    expect(failed.kind).toBe('failed');
    expect(failed.reason).toContain('图片地址无效或已失效');
  });

  it('部分失败只在失败 URL 唯一对应原图时给 retryImages，顺序与原选择一致', async () => {
    const { planImagesSaveResult } = await import('../src/lib/partialSave');
    const partial = planImagesSaveResult([IMG_A, IMG_B, IMG_C], {
      accepted: 2,
      duplicates: 0,
      failed: [{ url: IMG_C.url, reason: 'http_404' }],
      items: ['a', 'b'],
    });
    expect(partial).toMatchObject({
      kind: 'partial',
      savedCount: 2,
      unsavedCount: 1,
      retryable: true,
    });
    expect(partial.retryImages).toEqual([IMG_C]);
    expect(partial.reason).toContain('图片地址无效或已失效');

    // 旧桥没有逐项失败：仍如实说不完全成功，但不提供任何重试集合。
    const missing = planImagesSaveResult([IMG_A, IMG_B, IMG_C], {
      accepted: 2,
      duplicates: 0,
      failed: [],
      items: ['a', 'b'],
    });
    expect(missing).toMatchObject({
      kind: 'partial',
      savedCount: 2,
      unsavedCount: 1,
      retryable: false,
      retryImages: [],
    });
    expect(missing.reason).toBe('桌面端没有返回未保存图片的明细');

    // 失败 URL 对不上原选图 / 重复 URL 无法确认是哪一张 → 禁止自动重试。
    const unmatched = planImagesSaveResult([IMG_A, IMG_B, IMG_C], {
      accepted: 2,
      duplicates: 0,
      failed: [{ url: 'https://example.com/other.jpg', reason: 'http_403' }],
      items: ['a', 'b'],
    });
    expect(unmatched).toMatchObject({ kind: 'partial', retryable: false, retryImages: [] });

    const duplicateUrl = planImagesSaveResult(
      [image('https://example.com/same.jpg', 'A'), image('https://example.com/same.jpg', 'A2'), IMG_B],
      { accepted: 2, duplicates: 0, failed: [{ url: 'https://example.com/same.jpg', reason: 'http_404' }], items: ['a', 'b'] },
    );
    expect(duplicateUrl).toMatchObject({ kind: 'partial', retryable: false, retryImages: [] });
  });

  it('计数矛盾或失败项多于未确认名额时按未确认处理，不误报成功', async () => {
    const { planImagesSaveResult } = await import('../src/lib/partialSave');
    const allSavedWithFailure = planImagesSaveResult([IMG_A], {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: IMG_A.url, reason: 'http_404' }],
      items: ['a'],
    });
    expect(allSavedWithFailure.kind).toBe('unknown');

    const tooManyFailures = planImagesSaveResult([IMG_A, IMG_B, IMG_C], {
      accepted: 2,
      duplicates: 0,
      failed: [
        { url: IMG_A.url, reason: 'http_404' },
        { url: IMG_B.url, reason: 'http_404' },
      ],
      items: ['a', 'b'],
    });
    expect(tooManyFailures.kind).toBe('unknown');

    const undercountNoFailures = planImagesSaveResult([IMG_A, IMG_B], {
      accepted: 1,
      duplicates: 0,
      failed: [],
      items: ['a'],
    });
    expect(undercountNoFailures).toMatchObject({
      kind: 'partial',
      savedCount: 1,
      unsavedCount: 1,
      retryable: false,
    });
  });
});

describe('runImagesTask：部分保存失败与仅失败重试', () => {
  it('部分失败返回 partial + 已保存/未保存计数，重试只发失败项且保留原选项', async () => {
    setup([
      {
        accepted: 2,
        duplicates: 0,
        failed: [{ url: IMG_C.url, reason: 'http_404' }],
        items: ['id-a', 'id-b'],
      },
      { accepted: 1, duplicates: 0, failed: [], items: ['id-c'] },
    ]);
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const first = await runSaveTask(imageTask([IMG_A, IMG_B, IMG_C]), hooks(observed));
    expect(first.outcome).toBe('partial');
    expect(first.title).toBe('图片保存结果');
    expect(first.detail).toContain('已保存 2 张，未保存 1 张');
    expect(first.detail).toContain('图片地址无效或已失效');
    expect(first.detail).toContain('重试未保存的 1 张');
    expect(first.savedIds).toEqual(['id-a', 'id-b']);
    expect(first.partial).toMatchObject({
      savedCount: 2,
      unsavedCount: 1,
      retryable: true,
      retryImages: [IMG_C],
    });
    expect(observed.notices).toHaveLength(1);
    expect(observed.notices[0]!.ok).toBe(false);
    expect(observed.notices[0]!.notice.kind).toBe('warn');
    expect(observed.notices[0]!.notice.title).toBe('部分图片未保存');
    expect(captures).toHaveLength(1);
    expect((captures[0]!.images as Array<{ url: string }>).map((item) => item.url)).toEqual([
      IMG_A.url,
      IMG_B.url,
      IMG_C.url,
    ]);

    // 仅拿失败项重建下一次保存请求：新 taskId，沿用同一页面/文件夹/标签/备注与单图元数据。
    const retryImages = first.partial!.retryImages;
    const retryObserved: Observed = { notices: [], finishes: [] };
    const second = await runSaveTask(
      { ...imageTask(retryImages), taskId: 'images-2', label: '已保存 1 张图片' },
      hooks(retryObserved),
    );
    expect(second.outcome).toBe('saved');
    expect(captures).toHaveLength(2);
    const retriedImages = captures[1]!.images as Array<Record<string, unknown>>;
    expect(retriedImages).toHaveLength(1);
    expect(retriedImages[0]).toMatchObject({
      url: IMG_C.url,
      alt: IMG_C.alt,
      caption: IMG_C.caption,
      width: IMG_C.width,
      height: IMG_C.height,
    });
    expect(captures[1]!.source).toMatchObject({
      url: 'https://example.com/post',
      title: '测试页',
    });
    expect(captures[1]!.folders).toEqual(['收件箱']);
    expect(captures[1]!.tags).toEqual(['设计']);
    expect(captures[1]!.note).toBe('来源页备注');
    expect(retryObserved.notices.some((entry) => entry.ok)).toBe(true);
    // 第一次成功的两张绝不进入重试请求。
    expect(retriedImages.map((item) => item.url)).not.toContain(IMG_A.url);
    expect(retriedImages.map((item) => item.url)).not.toContain(IMG_B.url);
  });

  it('旧桥不返回逐项失败明细：明确已保存/未保存但禁止自动重试，不假装全成功', async () => {
    setup([{ accepted: 2, duplicates: 0, items: ['id-a', 'id-b'] }]);
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(imageTask([IMG_A, IMG_B, IMG_C]), hooks(observed));
    expect(finish.outcome).toBe('partial');
    expect(finish.detail).toContain('已保存 2 张，未保存 1 张');
    expect(finish.detail).toContain('重新选择未保存的图片');
    expect(finish.partial).toMatchObject({
      savedCount: 2,
      unsavedCount: 1,
      retryable: false,
      retryImages: [],
    });
    expect(observed.notices.some((entry) => entry.ok)).toBe(false);
    expect(observed.notices.some((entry) => entry.message.includes('图片已写入'))).toBe(false);
    expect(captures).toHaveLength(1);
  });

  it('报告计数矛盾（全部确认却仍列失败）按未确认处理，不报成功', async () => {
    setup([
      {
        accepted: 3,
        duplicates: 0,
        failed: [{ url: IMG_C.url, reason: 'http_404' }],
        items: ['a', 'b', 'c'],
      },
    ]);
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(imageTask([IMG_A, IMG_B, IMG_C]), hooks(observed));
    expect(finish.outcome).toBe('unknown');
    expect(finish.title).toBe('保存结果未确认');
    expect(finish.partial).toBeUndefined();
    expect(observed.notices).toHaveLength(1);
    expect(observed.notices[0]!.ok).toBe(false);
    expect(observed.notices[0]!.notice.title).toBe('保存结果未确认');
  });
});
