// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SaveFinish, SaveTaskHooks } from '../src/lib/saveTasks';

const extractArticleFromTab = vi.hoisted(() => vi.fn());
vi.mock('../src/lib/tabExtract', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/tabExtract')>();
  return { ...actual, extractArticleFromTab };
});

interface Observed {
  notices: Array<{ notice: { kind?: string; title?: string; sub?: string }; message: string; ok: boolean }>;
  finishes: SaveFinish[];
}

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
    scripting: { executeScript: async () => [{ result: null }] },
  });
}

function installFetch(report: unknown, captures: Array<Record<string, unknown>>): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      return json({ app: 'fullfold', protocol: 4, library: '测试库', inbox: 0 });
    }
    if (url.includes('/v1/capture')) {
      captures.push(JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>);
      return json(report);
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
        markdown: '# 测试文章\n\n正文\n\n![配图](https://example.com/art.png)',
        html: '<h1>测试文章</h1><p>正文</p><img src="https://example.com/art.png">',
        text: '测试文章 正文',
        inlineImages: ['https://example.com/art.png'],
        wordCount: 4,
        snapshotHtml: '<!doctype html><html><body><h1>测试文章</h1><p>正文</p></body></html>',
      },
    },
  };
}

async function runImagesCase(report: unknown, observed: Observed, captures: Array<Record<string, unknown>>) {
  installChrome();
  installFetch(report, captures);
  const { runSaveTask } = await import('../src/lib/saveTasks');
  return runSaveTask(
    {
      taskId: 'task-images',
      kind: 'images',
      tabId: 1,
      pageUrl: 'https://example.com/post',
      pageTitle: '测试页',
      label: '已保存 1 张图片',
      options: {},
      images: [
        {
          url: 'https://example.com/a.png',
          alt: 'A',
          caption: '',
          width: 1200,
          height: 800,
        },
      ],
    },
    hooks(observed),
  );
}

async function runArticleCase(report: unknown, observed: Observed, captures: Array<Record<string, unknown>>) {
  installChrome();
  extractArticleFromTab.mockResolvedValue(articleOutput());
  installFetch(report, captures);
  const { runSaveTask } = await import('../src/lib/saveTasks');
  return runSaveTask(
    {
      taskId: 'task-article',
      kind: 'article',
      tabId: 1,
      pageUrl: 'https://example.com/post',
      pageTitle: '测试文章',
      label: '已保存文章',
      options: {},
      expandThread: false,
      prefs: {},
    },
    hooks(observed),
  );
}

describe('弹窗保存任务统一按真实入库报告判定（回归）', () => {
  it('图片保存 HTTP 200 但全部失败：不算成功，不显示绿色成功提示或已在库中', async () => {
    const observed: Observed = { notices: [], finishes: [] };
    const captures: Array<Record<string, unknown>> = [];
    const finish = await runImagesCase(
      {
        accepted: 0,
        duplicates: 0,
        failed: [{ url: 'https://example.com/a.png', reason: '原网页拒绝访问' }],
        items: [],
      },
      observed,
      captures,
    );
    expect(captures).toHaveLength(1);
    expect(finish.outcome).toBe('failed');
    expect(finish.detail).toContain('原网页拒绝访问');
    expect(observed.notices.some((entry) => entry.ok || entry.notice.kind === 'ok')).toBe(false);
    expect(observed.notices.some((entry) => entry.message.includes('这些图片已经在库里'))).toBe(false);
    expect(observed.notices.some((entry) => entry.message.includes('已保存 1 张图片'))).toBe(false);
  });

  it('图片保存 HTTP 200 全零/未知：不算成功也不算已存在，提示结果未确认', async () => {
    const observed: Observed = { notices: [], finishes: [] };
    const captures: Array<Record<string, unknown>> = [];
    const finish = await runImagesCase(
      { accepted: 0, duplicates: 0, failed: [], items: [] },
      observed,
      captures,
    );
    expect(captures).toHaveLength(1);
    expect(finish.outcome).toBe('failed');
    expect(finish.detail).toContain('没有确认保存结果');
    expect(observed.notices.some((entry) => entry.ok || entry.notice.kind === 'ok')).toBe(false);
    expect(observed.notices.some((entry) => entry.message.includes('这些图片已经在库里'))).toBe(false);
  });

  it('文章保存 HTTP 200 全失败/全零同样按失败处理，不报已写入或已存在', async () => {
    for (const [report, expected] of [
      [
        {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://example.com/art.png', reason: '原网页拒绝访问' }],
          items: [],
        },
        '原网页拒绝访问',
      ],
      [{ accepted: 0, duplicates: 0, failed: [], items: [] }, '没有确认保存结果'],
    ] as Array<[Record<string, unknown>, string]>) {
      const observed: Observed = { notices: [], finishes: [] };
      const captures: Array<Record<string, unknown>> = [];
      const finish = await runArticleCase(report, observed, captures);
      expect(captures).toHaveLength(1);
      expect(finish.outcome).toBe('failed');
      expect(finish.detail).toContain(expected);
      expect(observed.notices.some((entry) => entry.ok || entry.notice.kind === 'ok')).toBe(false);
      expect(observed.notices.some((entry) => entry.message.includes('已存在'))).toBe(false);
      expect(observed.notices.some((entry) => entry.message.includes('已写入'))).toBe(false);
    }
  });

  it('Cloudflare 拦截页提取失败：不投递 capture、不排队、不报成功', async () => {
    installChrome();
    const captures: Array<Record<string, unknown>> = [];
    installFetch({ accepted: 1, duplicates: 0, failed: [], items: ['cap_x'] }, captures);
    const observed: Observed = { notices: [], finishes: [] };
    let afterQueueCalls = 0;
    extractArticleFromTab.mockResolvedValue({
      url: 'https://medium.com/about',
      title: 'Attention Required! | Cloudflare',
      iconCandidates: [],
      extraction: {
        ok: false as const,
        error: '当前页面被网站的反爬/安全验证（Cloudflare）拦截，没有保存任何内容；请在浏览器中完成验证或稍后重试。',
      },
    });
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(
      {
        taskId: 'task-blocked',
        kind: 'article',
        tabId: 1,
        pageUrl: 'https://medium.com/about',
        pageTitle: 'Attention Required! | Cloudflare',
        label: '已保存文章',
        options: {},
        expandThread: false,
        prefs: {},
      },
      {
        ...hooks(observed),
        afterQueue: async () => {
          afterQueueCalls += 1;
        },
      },
    );
    expect(finish.outcome).toBe('failed');
    expect(finish.title).toBe('没能提取这篇文章');
    expect(finish.detail).toContain('Cloudflare');
    expect(finish.savedIds).toBeUndefined();
    expect(captures).toHaveLength(0);
    expect(afterQueueCalls).toBe(0);
    expect(observed.finishes.every((entry) => entry.outcome === 'failed')).toBe(true);
    expect(observed.notices.some((entry) => entry.ok || entry.notice.kind === 'ok')).toBe(false);
    expect(observed.notices.some((entry) => entry.notice.kind === 'warn' && entry.message.includes('离线'))).toBe(false);
  });

  it('视频登记 202 仅表示受理：提示已提交，不提前宣称已保存或已登记', async () => {
    const observed: Observed = { notices: [], finishes: [] };
    const captures: Array<Record<string, unknown>> = [];
    installChrome();
    installFetch({ job_id: 'video-job-1' }, captures);
    const { runSaveTask } = await import('../src/lib/saveTasks');
    const finish = await runSaveTask(
      {
        taskId: 'task-video',
        kind: 'video',
        tabId: 1,
        pageUrl: 'https://x.com/alice/status/1',
        pageTitle: '示例视频',
        label: '已存视频',
        options: {},
        platform: 'x',
      },
      hooks(observed),
    );
    expect(captures).toHaveLength(1);
    expect(finish.outcome).toBe('saved');
    expect(finish.title).toBe('视频信息已提交到 Fullfold');
    expect(finish.detail).toContain('桌面端提示为准');
    expect(finish.detail).not.toContain('已保存');
    const success = observed.notices.find((entry) => entry.ok);
    expect(success?.notice.title).toBe('视频信息已提交到 Fullfold');
    expect(success?.message).not.toContain('已存视频');
    expect(success?.message).not.toContain('已登记');
    expect(success?.message).not.toContain('已保存');
  });

  it('有效报告仍按真实类型展示：已存在与部分图片成功不误报全失败', async () => {
    const existsObserved: Observed = { notices: [], finishes: [] };
    const existsFinish = await runImagesCase(
      { accepted: 0, duplicates: 1, failed: [], items: [] },
      existsObserved,
      [],
    );
    expect(existsFinish.outcome).toBe('saved');
    expect(existsObserved.notices.some((entry) => entry.notice.kind === 'ok')).toBe(true);
    expect(
      existsObserved.notices.some((entry) =>
        `${entry.message} ${entry.notice.sub ?? ''}`.includes('已经在库里'),
      ),
    ).toBe(true);

    const partialObserved: Observed = { notices: [], finishes: [] };
    const partialFinish = await runArticleCase(
      {
        accepted: 1,
        duplicates: 0,
        failed: [{ url: 'https://example.com/art.png', reason: 'http_404' }],
        items: ['art_1'],
      },
      partialObserved,
      [],
    );
    expect(partialFinish.outcome).toBe('saved');
    expect(partialObserved.notices.some((entry) => entry.notice.kind === 'ok')).toBe(true);
    expect(partialObserved.notices.some((entry) => entry.message.includes('图片失败 1'))).toBe(true);
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  extractArticleFromTab.mockReset();
});
