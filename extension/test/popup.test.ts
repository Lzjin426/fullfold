// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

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
  pageUrl?: string;
  hasSelection?: boolean;
  siteProbe?: Record<string, unknown> | null;
  xTweetBody?: unknown;
  /** 按推文 ID 返回不同的 syndication 响应 */
  xTweetBodies?: Record<string, unknown>;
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
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': 'token-1' };
  const profile = {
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
      sendMessage: async () => ({ synced: 0, remaining: 0 }),
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        const source = String(opts.func ?? '');
        if (opts.files) return [{ result: true }];
        if (source.includes('hasSelection')) {
          return [{ result: { hasSelection: Boolean(control.hasSelection), chars: 12 } }];
        }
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
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('extractCurrentPage')) return [{ result: articleOutput }];
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: null }];
      },
    },
  };
  vi.stubGlobal('chrome', profile);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL) => {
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
      });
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
    if (url.includes('/v1/capture')) {
      control.captureCalls += 1;
      if (control.captureStatus === 413) return json({ error: 'payload too large' }, 413);
      return json({ accepted: 1, duplicates: 0, failed: [], items: [] });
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
    xTweetBody: null,
    xTweetBodies: undefined,
    ...overrides,
  };
}

async function loadPopup(control: Control): Promise<void> {
  document.body.innerHTML = popupBody();
  document.body.className = '';
  installChrome(control);
  vi.resetModules();
  await import('../src/popup/main');
  await vi.waitFor(
    () => expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接'),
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
    expect(control.healthCalls).toBe(1);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
  });
});


describe('弹窗：三站点主动适配', () => {
  it('Unsplash 照片页无选区自动切「页面图片」并显示识别条', async () => {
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

  it('Unsplash 有选区时不切页签，保存选中部分优先且收起站点面板', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/photos/abc',
      hasSelection: true,
      siteProbe: {
        siteId: 'unsplash',
        siteLabel: 'Unsplash',
        pageKind: 'photo',
        badgeText: '已识别：Unsplash 照片',
        description: '已换取无裁切高清原图。',
        preferredTab: 'images',
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-panel')?.classList.contains('hidden')).toBe(true), { timeout: 4000 });
    expect(document.getElementById('tab-article')?.classList.contains('active')).toBe(true);
    expect(document.getElementById('save-selection-btn')?.classList.contains('hidden')).toBe(false);
    expect(control.scanCalls).toBe(0);
  });

  it('B 站视频页展示时间点开关并持久化 biliSaveTimestamp', async () => {
    const control = newControl({
      pageUrl: 'https://www.bilibili.com/video/BV1xx411c7mD',
      siteProbe: {
        siteId: 'bilibili',
        siteLabel: '哔哩哔哩',
        pageKind: 'video',
        badgeText: '已识别：哔哩哔哩视频',
        description: '保存高清封面、简介、分 P/章节与回跳链接（不下载视频文件）。',
        preferredTab: 'article',
        mediaTimestampSec: 323,
        toggle: {
          prefKey: 'biliSaveTimestamp',
          defaultValue: true,
          label: '记下当前播放时间点',
          hint: '生成一键回跳 05:23 的链接',
        },
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(document.getElementById('site-toggle-label')?.textContent).toBe('记下当前播放时间点');
    expect(document.getElementById('site-toggle-hint')?.textContent).toContain('05:23');
    click('site-toggle');
    await vi.waitFor(async () => {
      const stored = (await chrome.storage.local.get('biliSaveTimestamp')) as Record<string, unknown>;
      expect(stored.biliSaveTimestamp).toBe(false);
    });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存视频卡片');
    // 图片页签只看图，不应再显示「记下当前播放时间点」这类文章专用开关。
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

  it('选区字数在切页后保留', async () => {
    const control = newControl({ hasSelection: true });
    await loadPopup(control);
    expect(document.getElementById('save-selection-label')?.textContent).toBe('保存选中部分（约 12 字）');
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), { timeout: 4000 });
    click('tab-article');
    expect(document.getElementById('save-selection-label')?.textContent).toBe('保存选中部分（约 12 字）');
  });

});
