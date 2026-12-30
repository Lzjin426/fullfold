import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LivePageExtractOutput } from '../src/extract-page';
import {
  collectImagesFromTab,
  extractArticleFromTab,
  extractInlineArticleFromTab,
  isCapturablePage,
  isRestrictedPageUrl,
  probeSiteInTab,
  probeXPage,
  readSiteMainWorld,
} from '../src/lib/tabExtract';

const BILI_ARTICLE = 'https://www.bilibili.com/read/cv123';

type Injection = { result?: unknown; frameId?: number };

let executeScript: ReturnType<typeof vi.fn>;

function mockChrome(impl: (options: Record<string, unknown>) => Promise<Injection[]>): void {
  executeScript = vi.fn(impl);
  vi.stubGlobal('chrome', { scripting: { executeScript } });
}

function isInject(options: Record<string, unknown>): boolean {
  return Array.isArray(options.files);
}

const articleResult = {
  url: 'https://example.com/post',
  title: '示例文章',
  extraction: {
    ok: true,
    article: {
      title: '示例文章',
      markdown: '# 示例文章',
      html: '<h1>示例文章</h1>',
      text: '示例文章',
    },
  },
} as unknown as LivePageExtractOutput;

beforeEach(() => {
  vi.unstubAllGlobals();
});

afterEach(() => {
  vi.useRealTimers();
});

describe('标签页提取调用器（tabExtract）', () => {
  it('isCapturablePage 只接受 http/https', () => {
    expect(isCapturablePage('https://example.com/a')).toBe(true);
    expect(isCapturablePage('http://example.com/a')).toBe(true);
    expect(isCapturablePage('chrome://extensions')).toBe(false);
    expect(isCapturablePage('file:///tmp/a.html')).toBe(false);
    expect(isCapturablePage(undefined)).toBe(false);
  });

  it('readSiteMainWorld：非适配器站点零注入，适配器站点走 MAIN world', async () => {
    mockChrome(async (options) => {
      if (options.world === 'MAIN') return [{ result: { view: 'bili' } }];
      return [{ result: undefined }];
    });
    expect(await readSiteMainWorld(1, 'https://example.com/post')).toBeNull();
    expect(executeScript).not.toHaveBeenCalled();

    await expect(readSiteMainWorld(2, BILI_ARTICLE)).resolves.toEqual({ view: 'bili' });
    expect(executeScript).toHaveBeenCalledTimes(1);
    expect(executeScript.mock.calls[0]?.[0]).toMatchObject({ world: 'MAIN', target: { tabId: 2 } });

    executeScript.mockRejectedValueOnce(new Error('no access'));
    expect(await readSiteMainWorld(3, BILI_ARTICLE)).toBeNull();
  });

  it('probeXPage：注入后取 kind，失败按 null 处理', async () => {
    mockChrome(async () => [{ result: { kind: 'thread' } }]);
    await expect(probeXPage(1)).resolves.toEqual({ kind: 'thread' });
    expect(executeScript).toHaveBeenCalledTimes(2); // 注入提取器 + 探测

    executeScript.mockRejectedValue(new Error('protected'));
    await expect(probeXPage(1)).resolves.toBeNull();
  });

  it('collectImagesFromTab：注入 + 收集，异常时返回 null', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: { frameUrl: 'https://example.com/post', pageTitle: '标题', images: [{}], videos: [] } }];
    });
    const collected = await collectImagesFromTab(1, 'https://example.com/post');
    expect(collected?.pageTitle).toBe('标题');
    expect(executeScript).toHaveBeenCalledTimes(2);

    executeScript.mockRejectedValueOnce(new Error('cannot inject'));
    expect(await collectImagesFromTab(1, 'https://example.com/post')).toBeNull();
  });

  it('collectImagesFromTab：B 站专栏读取主世界快照并传入收图参数', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      if (options.world === 'MAIN') return [{ result: { view: 'bili' } }];
      return [{ result: { frameUrl: BILI_ARTICLE, pageTitle: '专栏', images: [], videos: [] } }];
    });
    await collectImagesFromTab(1, BILI_ARTICLE);
    expect(executeScript.mock.calls.some(([options]) => options.world === 'MAIN')).toBe(true);
    // 最后一次调用应带上主世界快照。
    const last = executeScript.mock.calls.at(-1)?.[0] as { args?: Array<Record<string, unknown>> };
    expect(last.args?.[0]?.mainWorld).toEqual({ view: 'bili' });
  });

  it('extractArticleFromTab：每次重新注入提取器，返回页面提取结果', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: articleResult }];
    });
    const result = await extractArticleFromTab(1);
    expect(result).toEqual(articleResult);
    expect(executeScript.mock.calls[0]?.[0]).toMatchObject({ files: ['extract-page.js'] });

    executeScript.mockClear();
    await extractArticleFromTab(1);
    expect(executeScript.mock.calls[0]?.[0]).toMatchObject({ files: ['extract-page.js'] });
  });

  it('extractArticleFromTab：带 pageUrl 时把站点主世界快照一起传给提取器', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      if (options.world === 'MAIN') return [{ result: { view: 'bili' } }];
      return [{ result: articleResult }];
    });
    await extractArticleFromTab(1, { pageUrl: BILI_ARTICLE });
    const extraction = executeScript.mock.calls.at(-1)?.[0] as {
      args?: Array<{ siteMainWorld?: unknown }>;
    };
    expect(extraction.args?.[0]?.siteMainWorld).toEqual({ view: 'bili' });
  });

  it('extractArticleFromTab：受限页直接返回 restricted-page，不调用注入', async () => {
    mockChrome(async () => [{ result: undefined }]);
    expect(isRestrictedPageUrl('chrome://extensions')).toBe(true);
    expect(isRestrictedPageUrl('https://chromewebstore.google.com/detail/abc')).toBe(true);
    expect(isRestrictedPageUrl('https://microsoftedge.microsoft.com/addons/detail/abc')).toBe(true);
    expect(isRestrictedPageUrl('https://example.com/post')).toBe(false);

    const chromePage = await extractArticleFromTab(1, { pageUrl: 'chrome://extensions/' });
    expect(chromePage.extraction).toMatchObject({
      ok: false,
      failureKind: 'restricted-page',
      error: '浏览器内置页、扩展商店、PDF 或空白页受系统限制无法读取，请切换到普通网页再试。',
    });
    const storePage = await extractArticleFromTab(1, { pageUrl: 'https://chromewebstore.google.com/detail/abc' });
    expect(storePage.extraction).toMatchObject({ ok: false, failureKind: 'restricted-page' });
    expect(executeScript).not.toHaveBeenCalled();
  });

  it('extractArticleFromTab：注入失败不向上抛，按拒绝/受限/异常分类返回结构化失败', async () => {
    mockChrome(async () => {
      throw new Error('Cannot access contents of the page. Extension manifest must request permission to access the respective host.');
    });
    const rejected = await extractArticleFromTab(1, { pageUrl: 'https://example.com/post' });
    expect(rejected.extraction).toMatchObject({
      ok: false,
      failureKind: 'injection-rejected',
      error: '浏览器拒绝在当前页面注入提取脚本（权限不足或页面禁止扩展访问），请检查扩展权限或切换到普通网页后重试。',
    });

    mockChrome(async () => {
      throw new Error('Cannot access a chrome:// URL');
    });
    const restricted = await extractArticleFromTab(1);
    expect(restricted.extraction).toMatchObject({ ok: false, failureKind: 'restricted-page' });

    mockChrome(async () => {
      throw new Error('boom');
    });
    const unknown = await extractArticleFromTab(1, { pageUrl: 'https://example.com/post' });
    expect(unknown.extraction).toMatchObject({
      ok: false,
      failureKind: 'unknown-error',
      error: '提取脚本运行异常，请刷新页面后点「立即重试」。',
    });
  });

  it('extractArticleFromTab：执行上下文销毁时安全重试 1 次，仍失败则报刷新/跳转中断', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      throw new Error('The tab was closed.');
    });
    const failed = await extractArticleFromTab(1, { pageUrl: 'https://x.com/alice/status/1' });
    expect(failed.extraction).toMatchObject({
      ok: false,
      failureKind: 'context-lost',
      error: '页面正在刷新或跳转，提取脚本执行被中断，请稍后点「立即重试」。',
    });
    expect(executeScript).toHaveBeenCalledTimes(4); // 2 次尝试 × (注入 + 提取)
  });

  it('extractArticleFromTab：结果为空时重试 1 次，重试成功直接返回正文', async () => {
    let extractionCalls = 0;
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      extractionCalls += 1;
      return [{ result: extractionCalls === 1 ? undefined : articleResult }];
    });
    const result = await extractArticleFromTab(1, { pageUrl: 'https://x.com/alice/status/1' });
    expect(result).toEqual(articleResult);
    expect(extractionCalls).toBe(2);
  });

  it('extractArticleFromTab：空结果不再说成受保护页面，提示页面正在刷新/加载', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: undefined }];
    });
    const missing = await extractArticleFromTab(1, { pageUrl: 'https://x.com/alice/status/1' });
    expect(missing.url).toBe('');
    expect(missing.extraction).toMatchObject({
      ok: false,
      failureKind: 'empty-result',
      error: '页面正在刷新或加载，提取脚本暂未拿到内容，请稍后点「立即重试」。',
    });
    expect(missing.extraction.ok === false && missing.extraction.error).not.toContain('受保护页面');
  });

  it('probeSiteInTab：非适配器只做轻量自定义域名特征探测，不注入提取器；适配器返回探测结果，异常按 null', async () => {
    mockChrome(async () => [{ result: { kind: 'column' } }]);
    expect(await probeSiteInTab(1, 'https://example.com/post')).toBeNull();
    expect(executeScript).toHaveBeenCalledTimes(1);
    expect(executeScript.mock.calls[0]?.[0]).not.toHaveProperty('files');

    executeScript.mockClear();
    await expect(probeSiteInTab(2, BILI_ARTICLE)).resolves.toEqual({ kind: 'column' });
    expect(executeScript.mock.calls.some(([options]) => options.world === 'MAIN')).toBe(true);

    executeScript.mockRejectedValue(new Error('protected'));
    expect(await probeSiteInTab(2, BILI_ARTICLE)).toBeNull();
  });

  it('extractInlineArticleFromTab：注入函数序列化后无外层依赖，缺失 API 时回包本地化错误文案', async () => {
    type FuncOptions = { files?: string[]; func?: (...args: unknown[]) => unknown; args?: unknown[] };
    const runSerialized = (options: FuncOptions): unknown => {
      // 模拟 executeScript 序列化：函数只保留自身源码，拿不到模块里的 t()/ExtractorGlobal。
      const runner = new Function(`return (${String(options.func)})(arguments[0]);`);
      return runner(options.args?.[0]);
    };
    const request = {
      site: 'x' as const,
      kind: 'x-tweet' as const,
      selector: '[data-fullfold-inline-target="ff-abc"]',
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    };

    const globals = globalThis as unknown as { __FULLFOLD_EXTRACTOR__?: unknown };
    const previous = globals.__FULLFOLD_EXTRACTOR__;
    try {
      delete globals.__FULLFOLD_EXTRACTOR__;
      mockChrome(async (options) => {
        const opts = options as FuncOptions;
        if (isInject(options)) return [{ result: undefined }];
        return [{ result: await runSerialized(opts) }];
      });
      const missing = await extractInlineArticleFromTab(1, request);
      expect(missing.extraction).toMatchObject({
        ok: false,
        error: '页面提取脚本未能初始化，请刷新页面后重试。',
      });

      const extracted = {
        url: 'https://x.com/alice/status/1',
        title: 'Alice',
        iconCandidates: [],
        extraction: { ok: true, article: { title: 'Alice', markdown: '正文', inlineImages: [] } },
      };
      globals.__FULLFOLD_EXTRACTOR__ = {
        extractInlineTarget: async (args: unknown) => {
          expect(args).toMatchObject({
            ...request,
            siteMainWorld: null,
          });
          return extracted;
        },
      };
      const ok = await extractInlineArticleFromTab(1, request);
      expect(ok).toEqual(extracted);
    } finally {
      if (previous === undefined) delete globals.__FULLFOLD_EXTRACTOR__;
      else globals.__FULLFOLD_EXTRACTOR__ = previous;
    }
  });

  it('extractArticleFromTab：onProgress 轮询页面状态，提取完成后停止', async () => {
    vi.useFakeTimers();
    let resolveExtraction!: (value: Injection[]) => void;
    const extractionPromise = new Promise<Injection[]>((resolve) => {
      resolveExtraction = resolve;
    });
    mockChrome((options) => {
      if (isInject(options)) return Promise.resolve([{ result: undefined }]);
      if (String(options.func).includes('readXProgress')) {
        return Promise.resolve([{ result: { stage: 'expand', count: 3, truncated: false } }]);
      }
      return extractionPromise;
    });

    const progress: unknown[] = [];
    const call = extractArticleFromTab(1, {}, (state) => progress.push(state));
    await vi.advanceTimersByTimeAsync(1);
    await vi.advanceTimersByTimeAsync(400);
    expect(progress).toEqual([{ stage: 'expand', count: 3, truncated: false }]);

    resolveExtraction([{ result: articleResult }]);
    await vi.advanceTimersByTimeAsync(400);
    await expect(call).resolves.toEqual(articleResult);
  });
});
