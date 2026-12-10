import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LivePageExtractOutput } from '../src/extract-page';
import {
  collectImagesFromTab,
  detectSelectionInTab,
  extractArticleFromTab,
  extractSelectionFromTab,
  isCapturablePage,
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

  it('collectImagesFromTab：选区模式不读主世界，普通模式在 B 站专栏读主世界', async () => {
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      if (options.world === 'MAIN') return [{ result: { view: 'bili' } }];
      return [{ result: { frameUrl: BILI_ARTICLE, pageTitle: '专栏', images: [], videos: [] } }];
    });
    await collectImagesFromTab(1, BILI_ARTICLE, { selectionOnly: true });
    expect(executeScript).toHaveBeenCalledTimes(2);
    expect(executeScript.mock.calls.some(([options]) => options.world === 'MAIN')).toBe(false);

    executeScript.mockClear();
    await collectImagesFromTab(2, BILI_ARTICLE);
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

  it('extractArticleFromTab：注入失败向上抛；页面脚本没结果时返回受保护页面错误', async () => {
    mockChrome(async () => {
      throw new Error('cannot inject');
    });
    await expect(extractArticleFromTab(1)).rejects.toThrow('cannot inject');

    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: undefined }];
    });
    const missing = await extractArticleFromTab(1);
    expect(missing.url).toBe('');
    expect(missing.extraction).toMatchObject({ ok: false });
  });

  it('extractSelectionFromTab：区分「注入失败」「提取器未就绪」「没有结果」', async () => {
    mockChrome(async () => {
      throw new Error('protected');
    });
    const protectedPage = await extractSelectionFromTab(1);
    expect(protectedPage.extraction).toMatchObject({ ok: false, noSelection: false });
    expect((protectedPage.extraction as { error: string }).error).toContain('无法在当前页面');

    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: { url: 'https://example.com', title: '旧标签页', notReady: true } }];
    });
    const notReady = await extractSelectionFromTab(1);
    expect(notReady.url).toBe('https://example.com');
    expect((notReady.extraction as { error: string }).error).toContain('刷新页面');

    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: undefined }];
    });
    expect((await extractSelectionFromTab(1)).extraction).toMatchObject({ ok: false });

    const selection = {
      url: 'https://example.com/post',
      title: '选区',
      extraction: { ok: true, article: { markdown: '选中文字' } },
    } as unknown as LivePageExtractOutput;
    mockChrome(async (options) => {
      if (isInject(options)) return [{ result: undefined }];
      return [{ result: selection }];
    });
    await expect(extractSelectionFromTab(1)).resolves.toEqual(selection);
  });

  it('detectSelectionInTab：注入失败按没有选区处理', async () => {
    mockChrome(async () => [{ result: { hasSelection: true, chars: 12 } }]);
    await expect(detectSelectionInTab(1)).resolves.toEqual({ hasSelection: true, chars: 12 });

    executeScript.mockRejectedValueOnce(new Error('protected'));
    await expect(detectSelectionInTab(1)).resolves.toEqual({ hasSelection: false, chars: 0 });
  });

  it('probeSiteInTab：非适配器零注入；适配器返回探测结果，异常按 null', async () => {
    mockChrome(async () => [{ result: { kind: 'column' } }]);
    expect(await probeSiteInTab(1, 'https://example.com/post')).toBeNull();
    expect(executeScript).not.toHaveBeenCalled();

    await expect(probeSiteInTab(2, BILI_ARTICLE)).resolves.toEqual({ kind: 'column' });
    expect(executeScript.mock.calls.some(([options]) => options.world === 'MAIN')).toBe(true);

    executeScript.mockRejectedValue(new Error('protected'));
    expect(await probeSiteInTab(2, BILI_ARTICLE)).toBeNull();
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
