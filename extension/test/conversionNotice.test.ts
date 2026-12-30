// @vitest-environment jsdom
/**
 * 回归：旧桌面端重复条目没有真正新增入库时，保存完成结果与提示不得声称已把原图转换保存；
 * 真正新增入库时仍如实给出格式转换降级说明。
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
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
  notices: Array<{ notice: { kind?: string; title?: string; sub?: string }; message: string; ok: boolean }>;
  finishes: SaveFinish[];
}

let report: Record<string, unknown> = { accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] };
const captureBodies: Array<Record<string, unknown>> = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(store: Record<string, unknown>): void {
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

function installFetch(): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      // 旧桌面端：缺 original_preview，AVIF/HEIF 只能降级成 WebP 预览字节。
      return json({ app: 'fullfold', protocol: 4, library: '测试库', inbox: 0 });
    }
    if (url.includes('/v1/capture')) {
      captureBodies.push(JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>);
      return json(report);
    }
    if (url.includes('favicon')) return new Response('', { status: 404 });
    return json({ ok: true });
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

function articleOutput() {
  return {
    url: 'https://example.com/post',
    title: '测试文章',
    iconCandidates: [],
    extraction: {
      ok: true as const,
      article: {
        title: '测试文章',
        author: null,
        published_at: null,
        excerpt: '摘要',
        site: 'example.com',
        cover: null,
        markdown: '# 测试文章\n\n正文\n\n![配图](https://example.com/art.avif)',
        html: '<h1>测试文章</h1><p>正文</p><img src="https://example.com/art.avif">',
        text: '测试文章 正文',
        inlineImages: ['https://example.com/art.avif'],
        wordCount: 4,
        snapshotHtml: '<!doctype html><html><body><h1>测试文章</h1><p>正文</p></body></html>',
      },
    },
  };
}

function setup(reportValue: Record<string, unknown>): void {
  report = reportValue;
  captureBodies.length = 0;
  installChrome({ 'Fullfold.bridgeToken': 'token-1' });
  installFetch();
  enrichMock.mockImplementation(async (payload: { images?: Array<Record<string, unknown>> }) => ({
    payload: {
      ...payload,
      images: (payload.images ?? []).map((image) => ({
        ...image,
        data_base64: 'data:image/avif;base64,AAAA',
        preview_data_base64: 'data:image/webp;base64,cHJldmlldw==',
      })),
    },
    localized: payload.images?.length ?? 0,
    total: payload.images?.length ?? 0,
    fallbackCount: 0,
    fallbacks: [],
    failed: [],
  }));
  extractArticleFromTab.mockResolvedValue(articleOutput());
  vi.resetModules();
}

const imageTask = {
  taskId: 'images-1',
  kind: 'images' as const,
  tabId: 1,
  pageUrl: 'https://example.com/post',
  pageTitle: '测试页',
  label: '已保存 1 张图片',
  options: {},
  images: [{ url: 'https://example.com/a.png', alt: 'A', caption: '', width: 1200, height: 800 }],
};

const articleTask = {
  taskId: 'article-1',
  kind: 'article' as const,
  tabId: 1,
  pageUrl: 'https://example.com/post',
  pageTitle: '测试文章',
  label: '已保存文章',
  options: {},
  expandThread: false,
  prefs: {},
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  enrichMock.mockReset();
  extractArticleFromTab.mockReset();
});

describe('旧桌面端格式转换提示只在真正入库时出现', () => {
  it('图片任务真正新增入库：旧端收到 WebP 预览，结果与通知如实说明格式转换降级', async () => {
    setup({ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(imageTask, hooks(observed));
    const sentImage = (captureBodies[0]!.images as Array<Record<string, unknown>>)[0]!;
    expect(sentImage.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    expect(sentImage).not.toHaveProperty('preview_data_base64');
    expect(finish.outcome).toBe('saved');
    expect(finish.degraded).toBe(true);
    expect(finish.note).toContain('格式已转换');
    expect(finish.detail).toContain('原图未保留');
    expect(
      observed.notices.some((entry) =>
        `${entry.notice.title ?? ''} ${entry.notice.sub ?? ''} ${entry.message}`.includes('格式已转换'),
      ),
    ).toBe(true);
  });

  it('图片任务旧端返回重复条目：不声称已转换原图或原图未保留', async () => {
    setup({ accepted: 0, duplicates: 1, failed: [], items: ['existing-1'] });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(imageTask, hooks(observed));
    // 旧端收到的仍是适配后的预览字节，但库中本来就有该条，本次没有新增保存。
    const sentImage = (captureBodies[0]!.images as Array<Record<string, unknown>>)[0]!;
    expect(sentImage.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    expect(finish.outcome).toBe('saved');
    expect(finish.duplicate).toBe(true);
    expect(finish.degraded).toBeUndefined();
    expect(finish.note).toBeUndefined();
    const allNoticeText = observed.notices
      .map((entry) => `${entry.notice.title ?? ''} ${entry.notice.sub ?? ''} ${entry.message}`)
      .join(' ');
    expect(finish.detail).not.toContain('格式已转换');
    expect(finish.detail).not.toContain('原图未保留');
    expect(allNoticeText).not.toContain('格式已转换');
    expect(allNoticeText).not.toContain('原图未保留');
  });

  it('文章任务旧端返回重复条目同样不提示格式转换', async () => {
    setup({ accepted: 0, duplicates: 1, failed: [], items: ['existing-article'] });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(articleTask, hooks(observed));
    expect(finish.duplicate).toBe(true);
    expect(finish.degraded).toBeUndefined();
    expect(finish.note).toBeUndefined();
    expect(finish.detail).not.toContain('格式已转换');
    expect(JSON.stringify(observed.notices)).not.toContain('格式已转换');
  });

  it('桌面端返回来源留空/列表页警告时，保存结果与通知都明确带出原因', async () => {
    setup({
      accepted: 1,
      duplicates: 0,
      failed: [],
      items: ['cap_1'],
      warnings: ['当前页面是站点首页或列表页，未找到该图片对应的作品页，来源已留空'],
    });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(imageTask, hooks(observed));
    expect(finish.degraded).toBe(true);
    expect(finish.detail).toContain('来源已留空');
    expect(finish.note).toContain('来源已留空');
    const allNoticeText = observed.notices
      .map((entry) => `${entry.notice.title ?? ''} ${entry.notice.sub ?? ''} ${entry.message}`)
      .join(' ');
    expect(allNoticeText).toContain('来源已留空');
  });

  it('图片重复但本次选了标签/文件夹/备注：明确说明已合并并保留准确重复数量', async () => {
    setup({ accepted: 0, duplicates: 1, failed: [], items: [] });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(
      { ...imageTask, options: { tags: ['新标签'], folders: ['fld-1'], note: '新备注' } },
      hooks(observed),
    );
    expect(finish).toMatchObject({ outcome: 'saved', duplicate: true });
    expect(finish.detail).toContain('已合并所选标签、文件夹或备注');
    expect(finish.detail).toContain('重复 1');
    const allNoticeText = observed.notices
      .map((entry) => `${entry.notice.title ?? ''} ${entry.notice.sub ?? ''} ${entry.message}`)
      .join(' ');
    expect(allNoticeText).toContain('已合并所选标签、文件夹或备注');
    expect(allNoticeText).toContain('重复 1');
  });

  it('图片重复命中回收站：明确说明未应用所选修改，绝不声称已合并', async () => {
    setup({
      accepted: 0,
      duplicates: 1,
      duplicate_skipped: 1,
      failed: [],
      items: [],
      warnings: ['相同图片已在回收站，未应用标签/文件夹/备注改动，请先恢复后再重试'],
    });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(
      { ...imageTask, options: { tags: ['新标签'], note: '新备注' } },
      hooks(observed),
    );
    expect(finish).toMatchObject({ outcome: 'saved', duplicate: true });
    expect(finish.detail).toContain('未应用');
    expect(finish.detail).toContain('回收站');
    expect(finish.detail).toContain('重复 1');
    expect(finish.detail).not.toContain('已合并所选标签');
    const allNoticeText = observed.notices
      .map((entry) => `${entry.notice.title ?? ''} ${entry.notice.sub ?? ''} ${entry.message}`)
      .join(' ');
    expect(allNoticeText).toContain('未应用');
    expect(allNoticeText).not.toContain('已合并所选标签');
  });

  it('图片重复且未选新元数据：明确说明未新增条目且现有信息不变', async () => {
    setup({ accepted: 0, duplicates: 2, failed: [], items: [] });
    const observed: Observed = { notices: [], finishes: [] };
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(
      {
        ...imageTask,
        images: [
          ...imageTask.images,
          { url: 'https://example.com/b.png', alt: 'B', caption: '', width: 1200, height: 800 },
        ],
      },
      hooks(observed),
    );
    expect(finish.duplicate).toBe(true);
    expect(finish.detail).toContain('现有信息保持不变');
    expect(finish.detail).toContain('重复 2');
  });
});
