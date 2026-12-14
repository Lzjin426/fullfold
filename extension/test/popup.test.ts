// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BRIDGE_PORTS } from '../src/lib/bridge';

const popupPath = ['popup.html', 'extension/popup.html']
  .map((p) => resolve(process.cwd(), p))
  .find((p) => existsSync(p));
if (!popupPath) throw new Error('找不到 popup.html，请在 extension/ 目录运行测试');
const popupHtml = readFileSync(popupPath, 'utf8');

function popupBody(): string {
  const match = popupHtml.match(/<body>([\s\S]*?)<\/body>/);
  if (!match) throw new Error('popup.html 缺少 body');
  return match[1]!.replace(/<script[\s\S]*?<\/script>/g, '');
}

function pageImages(count: number) {
  return Array.from({ length: count }, (_, i) => ({
    url: `https://example.com/img-${i}.png`,
    alt: `图 ${i}`,
    caption: '',
    width: 1200,
    height: 800,
  }));
}

interface Control {
  images: ReturnType<typeof pageImages>;
  siteImages?: ReturnType<typeof pageImages>;
  scanCalls: number;
  scanFails: number;
  captureCalls: number;
  captureStatus: number;
  healthCalls: number;
  healthOffline: boolean;
  healthDelay: number;
  /** /v1/health 返回的 edition 字段；不设置表示老桌面端（没有该字段）。 */
  healthEdition?: string;
  /** /v1/health 返回的 extension_version；不设置表示老桌面端（没有该字段）。 */
  healthExtensionVersion?: string;
  /** 插件清单版本；默认 0.2.1。 */
  manifestVersion?: string;
  /** /v1/pair 返回的状态码；401 模拟配对码错误。 */
  pairStatus?: number;
  /** 是否预置已配对令牌，默认 true。 */
  hasToken?: boolean;
  /** 图片抓取（缩略图/本地化）返回的状态码；403 模拟防盗链拦截。 */
  imageStatus?: number;
  pageUrl?: string;
  siteProbe?: Record<string, unknown> | null;
  xTweetBody?: unknown;
  /** 按推文 ID 返回不同的 syndication 响应 */
  xTweetBodies?: Record<string, unknown>;
  /** 覆盖文章提取结果里的 inlineImages（用于验证超限提示）。 */
  articleInlineImages?: string[];
  /** collectPageVideo 的返回（视频页自动切换用）。 */
  videoInfo?: Record<string, unknown> | null;
  /** 最近一次 /v1/capture* 请求体（断言标签/文件夹/平台）。 */
  captureBodies?: Array<Record<string, unknown>>;
  sessionBodies?: Array<Record<string, unknown>>;
  disableAutoSession?: boolean;
}

const articleOutput = {
  url: 'https://example.com/post',
  title: '示例文章',
  extraction: {
    ok: true as const,
    article: {
      title: '示例文章',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: '摘要',
      markdown: '# 示例文章\n\n正文。',
      html: '<h1>示例文章</h1><p>正文。</p>',
      snapshotHtml: '<!doctype html><html><body><h1>示例文章</h1></body></html>',
      text: '示例文章 正文。',
      cover: null,
      inlineImages: [],
    },
  },
};

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function installChrome(control: Control): void {
  const messageListeners: Array<(msg: unknown) => void> = [];
  const store: Record<string, unknown> =
    control.hasToken === false ? {} : { 'Fullfold.bridgeToken': 'token-1' };
  if (control.disableAutoSession) store['Fullfold.videoAutoSession'] = false;
  const profile = {
    cookies: { getAll: async () => [{ name: 'session', value: 'example' }] },
    tabs: {
      query: async () => [
        {
          id: 1,
          url: control.pageUrl ?? 'https://example.com/post',
          title: '示例文章',
          favIconUrl: 'https://example.com/favicon.ico',
        },
      ],
    },
    storage: {
      local: {
        get: async (key: string) => ({ [key]: store[key] }),
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string) => {
          delete store[key];
        },
      },
    },
    runtime: {
      getURL: (path: string) => path,
      onMessage: {
        addListener: (fn: (msg: unknown) => void) => {
          messageListeners.push(fn);
        },
      },
      sendMessage: async (msg: { type?: string; task?: unknown }) => {
        // 模拟后台：save-task 真正跑 runner，进度/结果通过 onMessage 回传弹窗。
        if (msg.type === 'save-task' && msg.task) {
          const { runSaveTask } = await import('../src/lib/saveTasks');
          void runSaveTask(msg.task as never, {
            send: (message) => {
              for (const listener of messageListeners) listener(message);
            },
            announce: async () => undefined,
            afterQueue: async () => undefined,
            isCancelled: () => false,
          });
          return { ok: true };
        }
        if (msg.type === 'flush-offline') return { synced: 0, remaining: 0, failed: 0 };
        if (msg.type === 'open-item') return { ok: true };
        return { synced: 0, remaining: 0 };
      },
      getManifest: () => ({ version: control.manifestVersion ?? '0.2.1' }),
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        const source = String(opts.func ?? '');
        if (opts.files) return [{ result: true }];
        if (source.includes('probeSitePage')) {
          return [{ result: control.siteProbe ?? null }];
        }
        if (source.includes('collectCurrentPageImages')) {
          control.scanCalls += 1;
          if (control.scanFails > 0) {
            control.scanFails -= 1;
            throw new Error('Cannot access contents of the page');
          }
          return [
            {
              result: {
                pageUrl: control.pageUrl ?? 'https://example.com/post',
                pageTitle: '示例文章',
                images: control.siteImages ?? control.images,
              },
            },
          ];
        }
        if (source.includes('collectPageVideo')) {
          return [{ result: control.videoInfo ?? null }];
        }
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('extractCurrentPage')) {
          // 新链路：视频由正文提取原位产出（不再盲跑 collectPageVideo）。
          const videos = control.videoInfo?.hasVideo
            ? [
                {
                  id: 'v1',
                  pageUrl: control.videoInfo.pageUrl,
                  ...(control.videoInfo.mediaUrl ? { mediaUrl: control.videoInfo.mediaUrl } : {}),
                  ...(control.videoInfo.poster ? { poster: control.videoInfo.poster } : {}),
                  platform: 'x',
                  ...(control.videoInfo.durationMs ? { durationMs: control.videoInfo.durationMs } : {}),
                },
              ]
            : [];
          if (!control.articleInlineImages) {
            return [
              {
                result: {
                  ...articleOutput,
                  extraction: {
                    ok: true as const,
                    article: { ...articleOutput.extraction.article, videos },
                  },
                },
              },
            ];
          }
          return [
            {
              result: {
                ...articleOutput,
                extraction: {
                  ok: true as const,
                  article: {
                    ...articleOutput.extraction.article,
                    inlineImages: control.articleInlineImages,
                    videos,
                  },
                },
              },
            },
          ];
        }
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: null }];
      },
    },
  };
  vi.stubGlobal('chrome', profile);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      control.healthCalls += 1;
      if (control.healthDelay > 0) await sleep(control.healthDelay);
      if (control.healthOffline) throw new TypeError('Failed to fetch');
      return json({
        app: 'fullfold',
        protocol: 3,
        library: '灵感剪藏库',
        inbox: 2,
        ...(control.healthEdition ? { edition: control.healthEdition } : {}),
        ...(control.healthExtensionVersion
          ? { extension_version: control.healthExtensionVersion }
          : {}),
      });
    }
    if (url.includes('/v1/pair')) {
      if (control.pairStatus && control.pairStatus >= 400) {
        return json({ error: 'bad_code' }, control.pairStatus);
      }
      return json({ token: 'token-new' });
    }
    if (url.includes('/v1/status')) {
      return json({
        library: '灵感剪藏库',
        inbox: 2,
        version: '0.2.0',
        folders: [{ id: 'inbox', name: '收件箱', parent: null }],
        tags: ['设计系统'],
      });
    }
    if (url.includes('syndication')) {
      const id = new URL(url).searchParams.get('id') ?? '';
      const body = control.xTweetBodies?.[id] ?? control.xTweetBody;
      if (body) return json(body);
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/video/session-cookies')) {
      control.sessionBodies?.push(JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}')));
      return json({ ok: true });
    }
    if (url.includes('/v1/capture/video')) {
      control.captureCalls += 1;
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.captureBodies?.push(body as Record<string, unknown>);
      return json({ job_id: 'vjob-1', need_session: null });
    }
    if (url.includes('/v1/capture')) {
      control.captureCalls += 1;
      const body = JSON.parse(String((init as RequestInit | undefined)?.body ?? '{}'));
      control.captureBodies?.push(body as Record<string, unknown>);
      if (control.captureStatus === 413) return json({ error: 'payload too large' }, 413);
      return json({ accepted: 1, duplicates: 0, failed: [], items: [] });
    }
    if (control.imageStatus && control.imageStatus >= 400) {
      return new Response('forbidden', { status: control.imageStatus });
    }
    // 配图抓取：返回一个极小的 PNG
    return new Response(new Uint8Array([137, 80, 78, 71]), {
      status: 200,
      headers: { 'content-type': 'image/png' },
    });
  });
}

function newControl(overrides: Partial<Control> = {}): Control {
  return {
    images: pageImages(6),
    scanCalls: 0,
    scanFails: 0,
    captureCalls: 0,
    captureStatus: 200,
    healthCalls: 0,
    healthOffline: false,
    healthDelay: 0,
    pairStatus: 200,
    hasToken: true,
    xTweetBody: null,
    xTweetBodies: undefined,
    ...overrides,
  };
}

async function loadPopup(control: Control, expectedBadge = '已连接'): Promise<void> {
  document.body.innerHTML = popupBody();
  document.body.className = '';
  installChrome(control);
  vi.resetModules();
  await import('../src/popup/main');
  await vi.waitFor(
    () => expect(document.getElementById('bridge-badge-text')?.textContent).toBe(expectedBadge),
    { timeout: 5000 },
  );
}

function buttonByText(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find(
    (btn) => btn.textContent?.trim() === text,
  );
}

function click(id: string): void {
  const el = document.getElementById(id);
  if (!el) throw new Error(`missing #${id}`);
  el.click();
}

beforeEach(() => {
  document.body.innerHTML = '';
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.body.innerHTML = '';
});

describe('弹窗：页面图片扫描', () => {
  it('扫描失败可「立即重试」，成功后同一标签页不再重复扫描', async () => {
    const control = newControl({ scanFails: 1 });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 4000,
    });
    expect(document.querySelector('.alert-title')?.textContent).toBe('无法读取这个页面的图片');
    expect(document.querySelectorAll('.img-card')).toHaveLength(0);

    const retry = buttonByText('立即重试');
    expect(retry).toBeDefined();
    retry!.click();

    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), {
      timeout: 4000,
    });
    expect(control.scanCalls).toBe(2);
    expect(document.querySelector('.alert-card.err')).toBeNull();

    click('tab-article');
    click('tab-images');
    await sleep(30);
    expect(control.scanCalls).toBe(2);
  });

  it('保存失败时可「改存精选图片」；已经在图片页时不显示这个死按钮', async () => {
    const control = newControl({ captureStatus: 413 });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), {
      timeout: 4000,
    });
    click('save-images-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 5000,
    });
    expect(buttonByText('改存精选图片')).toBeUndefined();
    expect(buttonByText('立即重试')).toBeDefined();

    click('tab-article');
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.err')).not.toBeNull(),
      { timeout: 5000 },
    );
    const fallback = buttonByText('改存精选图片');
    expect(fallback).toBeDefined();

    fallback!.click();
    await vi.waitFor(
      () => expect(document.getElementById('images-pane')?.classList.contains('hidden')).toBe(false),
      { timeout: 4000 },
    );
    expect(document.querySelector('.alert-card.err')).toBeNull();
    expect(control.scanCalls).toBe(1);
  });
});

describe('弹窗：缩略图不直连原地址', () => {
  it('经扩展上下文 fetch 后转 objectURL 展示，不把原图地址塞进 img.src', async () => {
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:fullfold-preview');
    const control = newControl({ images: pageImages(2) });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(2), {
      timeout: 4000,
    });
    await vi.waitFor(
      () => {
        const thumb = document.querySelector<HTMLImageElement>('.media-thumb img');
        expect(thumb?.getAttribute('src')).toBe('blob:fullfold-preview');
      },
      { timeout: 4000 },
    );
    expect(document.querySelector('.media-thumb.failed')).toBeNull();
  });

  it('抓取被防盗链拦截时显示中性占位，而不是浏览器破图图标', async () => {
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:fullfold-preview');
    const control = newControl({ images: pageImages(1), imageStatus: 403 });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(1), {
      timeout: 4000,
    });
    await vi.waitFor(
      () => expect(document.querySelector('.media-thumb.failed')).not.toBeNull(),
      { timeout: 4000 },
    );
    const thumb = document.querySelector<HTMLImageElement>('.media-thumb img')!;
    expect(thumb.classList.contains('broken')).toBe(true);
    expect(thumb.getAttribute('src')).toBeNull();
  });
});

describe('弹窗：保存结果语义', () => {
  it('离线暂存 + 图片截断时保持琥珀警告，绝不覆写成绿色成功', async () => {
    const control = newControl({ images: pageImages(60) });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(60), {
      timeout: 5000,
    });

    // 第 51 张让 selected 超过单次上限 50
    const cards = document.querySelectorAll<HTMLButtonElement>('.img-card');
    cards[50]!.click();
    expect(buttonByText('保存所选图片（51）')).toBeDefined();

    control.healthOffline = true;
    click('save-images-btn');

    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.warn')).not.toBeNull(),
      { timeout: 8000 },
    );
    const warnText = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(warnText).toContain('离线队列');
    expect(warnText).toContain('单次最多 50 张');
    expect(document.querySelector('.alert-card.ok')).toBeNull();
  });

  it('文章候选图片超过单篇上限时，结果卡明确说明总数与已保存张数', async () => {
    const inline = Array.from(
      { length: 501 },
      (_, i) => `https://cdn.example.com/over-${i}.jpg`,
    );
    const control = newControl({ articleInlineImages: inline });
    await loadPopup(control);
    click('save-article-btn');
    await vi.waitFor(
      () => {
        const ok = document.querySelector('.alert-card.ok')?.textContent ?? '';
        expect(ok).toContain('本页共 501 张图片');
      },
      { timeout: 20000 },
    );
    const text = document.querySelector('.alert-card.ok')?.textContent ?? '';
    expect(text).toContain('超出单篇 500 张上限，已保存 500 张');
    expect(text).not.toContain('图片失败');
  });

  it('离线暂存时同样提示文章图片超限，且与下载失败区分', async () => {
    const inline = Array.from(
      { length: 501 },
      (_, i) => `https://cdn.example.com/queued-${i}.jpg`,
    );
    const control = newControl({ articleInlineImages: inline });
    await loadPopup(control);
    control.healthOffline = true;
    click('save-article-btn');
    await vi.waitFor(
      () => {
        const warn = document.querySelector('.alert-card.warn')?.textContent ?? '';
        expect(warn).toContain('本页共 501 张图片');
      },
      { timeout: 20000 },
    );
    const text = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(text).toContain('超出单篇 500 张上限，仅前 500 张进入待同步队列');
    expect(text).not.toContain('图片失败');
  });
});

describe('弹窗：重新检测竞态', () => {
  it('检测期间刷新按钮保持禁用，重复点击不会并发探测', async () => {
    const control = newControl({ healthDelay: 120 });
    await loadPopup(control);

    const recheck = document.getElementById('recheck-btn') as HTMLButtonElement;
    control.healthCalls = 0;
    recheck.click();
    expect(recheck.disabled).toBe(true);
    recheck.click();
    await sleep(30);
    expect(recheck.disabled).toBe(true);

    await vi.waitFor(() => expect(recheck.disabled).toBe(false), { timeout: 4000 });
    // 一轮探测 = 并行探活全部候选 + 选中端口的二次确认；若重复点击真的并发探测，
    // 这里会是两轮（2 倍），因此断言恰好一轮仍能抓住竞态回归。
    expect(control.healthCalls).toBe(BRIDGE_PORTS.length + 1);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
  });
});


describe('弹窗：显示连到的桌面端版本', () => {
  it('开发版桌面端在底栏显示「Fullfold Dev（开发版）」', async () => {
    const control = newControl({ healthEdition: 'dev' });
    await loadPopup(control);
    expect(document.getElementById('footer-lib')?.textContent).toContain('Fullfold Dev（开发版）');
  });

  it('正式版桌面端在底栏显示「Fullfold（正式版）」', async () => {
    const control = newControl({ healthEdition: 'release' });
    await loadPopup(control);
    expect(document.getElementById('footer-lib')?.textContent).toContain('Fullfold（正式版）');
  });

  it('老桌面端没有 edition 字段时只显示 Fullfold', async () => {
    const control = newControl();
    await loadPopup(control);
    const text = document.getElementById('footer-lib')?.textContent ?? '';
    expect(text).toContain('Fullfold');
    expect(text).not.toContain('正式版');
    expect(text).not.toContain('开发版');
  });

  it('未配对时先告诉用户已找到哪个版本', async () => {
    const control = newControl({ healthEdition: 'release', hasToken: false });
    await loadPopup(control, '未配对');
    expect(document.getElementById('footer-lib')?.textContent).toContain('已找到 Fullfold（正式版）');
    expect(document.querySelector('.alert-card.info')?.textContent).toContain('已找到 Fullfold（正式版）');
  });

  it('连到正式版时配对码错误会提示「先退出正式版再试」', async () => {
    const control = newControl({ healthEdition: 'release', pairStatus: 401, hasToken: false });
    await loadPopup(control, '未配对');
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '123456';
    click('pair-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), {
      timeout: 4000,
    });
    const text = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(text).toContain('现在连到的是正式版');
    expect(text).toContain('先退出正式版再试');
  });

  it('连到开发版时配对码错误会提示在开发版设置里重新生成', async () => {
    const control = newControl({ healthEdition: 'dev', pairStatus: 401, hasToken: false });
    await loadPopup(control, '未配对');
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '123456';
    click('pair-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), {
      timeout: 4000,
    });
    expect(document.querySelector('.alert-card.warn')?.textContent).toContain('开发版设置');
  });
});

describe('弹窗：三站点主动适配', () => {
  it('Unsplash 照片页自动切「页面图片」并显示识别条', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/photos/abc',
      images: pageImages(1),
      siteProbe: {
        siteId: 'unsplash',
        siteLabel: 'Unsplash',
        pageKind: 'photo',
        badgeText: '已识别：Unsplash 照片',
        description: '已换取无裁切高清原图，保留摄影师与原页链接。',
        preferredTab: 'images',
        imageCountHint: 1,
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('tab-images')?.classList.contains('active')).toBe(true), { timeout: 4000 });
    expect(document.getElementById('site-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('site-badge')?.textContent).toContain('Unsplash');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(1), { timeout: 4000 });
    expect(control.scanCalls).toBe(1);
  });

  it('X 长串页展示「自动展开长帖」开关并持久化 xAutoExpandThread', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/100',
      siteProbe: {
        siteId: 'x',
        siteLabel: 'X',
        pageKind: 'thread',
        badgeText: '已识别：X 连续长串',
        description: '自动展开长帖并补全长串，保存为标准 Markdown 与高清配图。',
        preferredTab: 'article',
        toggle: {
          prefKey: 'xAutoExpandThread',
          defaultValue: true,
          label: '自动展开长帖并补全长串',
          hint: '剪藏时顺手轻滚到底（上限 30 条）',
        },
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(document.getElementById('site-toggle-label')?.textContent).toBe('自动展开长帖并补全长串');
    expect(document.getElementById('site-toggle-hint')?.textContent).toContain('上限 30 条');
    click('site-toggle');
    await vi.waitFor(async () => {
      const stored = (await chrome.storage.local.get('xAutoExpandThread')) as Record<string, unknown>;
      expect(stored.xAutoExpandThread).toBe(false);
    });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存文章');
    // 图片页签只看图，不应再显示「自动展开长帖」这类文章专用开关。
    click('tab-images');
    await vi.waitFor(
      () => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(true),
      { timeout: 4000 },
    );
  });

  it('小红书切「页面图片」走站点精准收图，仅列全套轮播图', async () => {
    const control = newControl({
      pageUrl: 'https://www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b',
      images: pageImages(6),
      siteImages: pageImages(2),
      siteProbe: {
        siteId: 'xiaohongshu',
        siteLabel: '小红书',
        pageKind: 'note',
        badgeText: '已识别：小红书图文笔记',
        description: '正文、话题与全套无水印轮播图一起保存。',
        preferredTab: 'article',
        imageCountHint: 2,
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-badge')?.textContent).toContain('小红书'), { timeout: 4000 });
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(2), { timeout: 4000 });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存小红书笔记');
  });
});

describe('弹窗：轻量文章站', () => {
  it('少数派 / 掘金 / CSDN 识别条与保存按钮各用自己的文案', async () => {
    const cases = [
      {
        pageUrl: 'https://sspai.com/post/123456',
        siteId: 'sspai',
        siteLabel: '少数派',
        badge: '已识别：少数派文章',
        label: '保存少数派文章',
      },
      {
        pageUrl: 'https://juejin.cn/post/7123456789012345678',
        siteId: 'juejin',
        siteLabel: '掘金',
        badge: '已识别：掘金文章',
        label: '保存掘金文章',
      },
      {
        pageUrl: 'https://blog.csdn.net/alice/article/details/123456789',
        siteId: 'csdn',
        siteLabel: 'CSDN',
        badge: '已识别：CSDN文章',
        label: '保存 CSDN 文章',
      },
    ];
    for (const item of cases) {
      const control = newControl({
        pageUrl: item.pageUrl,
        siteProbe: {
          siteId: item.siteId,
          siteLabel: item.siteLabel,
          pageKind: 'article',
          badgeText: item.badge,
          description: '保存干净正文、原图与离线原排版快照。',
          preferredTab: 'article',
          imageCountHint: 2,
        },
      });
      await loadPopup(control);
      await vi.waitFor(
        () => expect(document.getElementById('site-badge')?.textContent).toBe(item.badge),
        { timeout: 4000 },
      );
      expect(document.getElementById('save-article-label')?.textContent).toBe(item.label);
      expect(document.getElementById('site-panel')?.classList.contains('hidden')).toBe(false);
    }
  });
});

describe('弹窗：配对入口优先级', () => {
  it('浏览器内置页未配对时仍优先显示配对输入框，而不是只说页面不支持', async () => {
    const control = newControl({ pageUrl: 'chrome://extensions', hasToken: false });
    await loadPopup(control, '未配对');
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('main-content')?.classList.contains('hidden')).toBe(true);
    const banner = document.querySelector('.alert-card.info')?.textContent ?? '';
    expect(banner).toContain('配对');
  });
});

describe('弹窗：网页附带视频', () => {
  it('两栏显示视频提示，保存网页时正文与视频一起发送', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/12',
      videoInfo: {
        hasVideo: true, durationMs: 12000,
        mediaUrl: 'https://video.twimg.com/amplify_video/1.mp4',
        poster: 'https://pbs.twimg.com/poster.jpg',
        pageUrl: 'https://x.com/alice/status/12', pageTitle: 'X 视频',
      },
      captureBodies: [],
      sessionBodies: [],
    });
    await loadPopup(control);
    expect(document.querySelectorAll('[role="tab"]')).toHaveLength(2);
    expect(document.getElementById('tab-video')).toBeNull();
    expect(document.getElementById('video-hint')?.classList.contains('hidden')).toBe(false);
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 5000 });
    const body = control.captureBodies?.[0] as any;
    expect(body.kind).toBe('article');
    expect(body.article.markdown).toContain('正文');
    expect(body.video.platform).toBe('x');
    expect(body.video.duration_ms).toBe(12000);
    await vi.waitFor(() => expect(control.sessionBodies).toHaveLength(1), { timeout: 5000 });
    expect(control.sessionBodies?.[0]?.platform).toBe('x');
  });

  it('关闭开关后仍可剪藏，但不会递交登录状态', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/12', disableAutoSession: true, sessionBodies: [],
      videoInfo: { hasVideo: true, durationMs: null, mediaUrl: null, poster: null, pageUrl: 'https://x.com/alice/status/12', pageTitle: '视频' },
    });
    await loadPopup(control);
    expect((document.getElementById('video-session-enabled') as HTMLInputElement).checked).toBe(false);
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 5000 });
    await vi.waitFor(() => expect(document.querySelector('.alert-card.ok')).not.toBeNull(), { timeout: 5000 });
    expect(control.sessionBodies).toHaveLength(0);
  });
});

describe('弹窗：审查回归', () => {
  it('纯图片页全选可以取消、再全选；关闭态也不失效', async () => {
    const control = newControl({ images: pageImages(2) });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(2), { timeout: 4000 });
    expect(document.getElementById('toggle-all')?.textContent).toBe('全不选');
    click('toggle-all');
    expect(document.querySelectorAll('.img-card.selected')).toHaveLength(0);
    expect(document.getElementById('toggle-all')?.textContent).toBe('全选');
    click('toggle-all');
    expect(document.querySelectorAll('.img-card.selected')).toHaveLength(2);
    expect(document.getElementById('toggle-all')?.textContent).toBe('全不选');
  });

});

describe('弹窗：插件新版提示', () => {
  it('桌面端内置版本更新时显示提示，可关闭且本次会话不再出现', async () => {
    const control = newControl({
      healthExtensionVersion: '0.2.2',
      manifestVersion: '0.2.1',
    });
    await loadPopup(control);
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '插件有新版本 v0.2.2',
        ),
      { timeout: 4000 },
    );
    const close = document.querySelector('#banner-slot .alert-close') as HTMLButtonElement | null;
    expect(close).not.toBeNull();
    close!.click();
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain(
          '插件有新版本',
        ),
      { timeout: 2000 },
    );
    // 重新检测也不会再冒出来（本次弹窗会话已关闭）。
    click('recheck-btn');
    await vi.waitFor(
      () => expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接'),
      { timeout: 4000 },
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件有新版本');
  });

  it('版本相同、插件更新或老桌面端没有版本字段都不提示', async () => {
    // 相同版本。
    await loadPopup(newControl({ healthExtensionVersion: '0.2.1' }));
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件有新版本');

    document.body.innerHTML = '';
    // 本地插件比桌面端内置版本还新。
    await loadPopup(newControl({ healthExtensionVersion: '0.2.0', manifestVersion: '0.2.1' }));
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件有新版本');

    document.body.innerHTML = '';
    // 老桌面端：health 没有 extension_version。
    await loadPopup(newControl());
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件有新版本');
  });
});
