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
  scanCalls: number;
  scanFails: number;
  captureCalls: number;
  captureStatus: number;
  healthCalls: number;
  healthOffline: boolean;
  healthDelay: number;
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
          url: 'https://example.com/post',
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
      // 视频面板读取嗅探记录与后台任务进度
      session: {
        get: async () => ({}),
        set: async () => {},
        remove: async () => {},
      },
      onChanged: { addListener: () => {} },
    },
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async () => ({ synced: 0, remaining: 0 }),
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
      }): Promise<Array<{ result?: unknown }>> => {
        const source = String(opts.func ?? '');
        const first = opts.args?.[0];
        if (first && typeof first === 'object' && 'scroll' in first) {
          control.scanCalls += 1;
          if (control.scanFails > 0) {
            control.scanFails -= 1;
            throw new Error('Cannot access contents of the page');
          }
          return [
            {
              result: {
                pageUrl: 'https://example.com/post',
                pageTitle: '示例文章',
                images: control.images,
              },
            },
          ];
        }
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
      return json({ app: 'fullfold', protocol: 1, library: '灵感剪藏库', inbox: 2 });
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
