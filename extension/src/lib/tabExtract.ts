/**
 * 共用的标签页文章提取调用器：
 * 先把自包含 IIFE `extract-page.js` 注入目标标签页的隔离世界，
 * 再直接在活页面上下文运行 `Defuddle`（与 Obsidian Web Clipper 同架构），同时服务于 popup 与 background。
 */

import type { LivePageExtractOutput, LiveSelectionExtractOutput } from '../extract-page';
import type { ArticleExtractOptions } from './article';
import { detectPageSelection, type PageSelectionInfo } from './selection';

type ExtractorMethod = 'extractCurrentPage' | 'extractSelection';

interface ExtractorGlobal {
  __FULLFOLD_EXTRACTOR__?: {
    extractCurrentPage: (options?: ArticleExtractOptions) => LivePageExtractOutput;
    extractSelection: (options?: ArticleExtractOptions) => LiveSelectionExtractOutput;
  };
}

const EXTRACTOR_NOT_READY_ERROR = '页面提取脚本未能初始化，请刷新页面后重试。';
const PROTECTED_PAGE_ERROR = '无法在当前页面运行提取脚本（可能是受保护页面）。';

/**
 * 每次提取前都重新注入提取器（IIFE 以 `var` 声明全局，重复注入只是覆盖）。
 * 不能「已有就跳过」：扩展更新或重新加载后，没刷新的页面里还留着旧版提取器，
 * 它不认识新选项（如选区视频占位），会悄悄按旧行为提取。
 */
async function injectExtractor(tabId: number): Promise<void> {
  await chrome.scripting.executeScript({
    target: { tabId },
    files: ['extract-page.js'],
  });
}

/**
 * 在页面里调用提取器的指定方法；提取器缺失或注入失败时返回 null，由调用方给出各自形状的失败结果。
 * 注入函数只通过参数拿到方法名，不引用模块作用域变量。
 */
async function runExtractor(
  tabId: number,
  method: ExtractorMethod,
  options: ArticleExtractOptions = {},
): Promise<unknown> {
  await injectExtractor(tabId);

  const [run] = await chrome.scripting.executeScript({
    target: { tabId },
    args: [method, options],
    func: (name: ExtractorMethod, opts: ArticleExtractOptions) => {
      const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
      if (!api || typeof api[name] !== 'function') {
        return { url: location.href, title: document.title, notReady: true as const };
      }
      return name === 'extractCurrentPage' ? api.extractCurrentPage(opts) : api.extractSelection(opts);
    },
  });
  return run?.result ?? null;
}

function isNotReady(result: unknown): result is { url: string; title: string; notReady: true } {
  return typeof result === 'object' && result !== null && (result as { notReady?: boolean }).notReady === true;
}

/** 可剪藏的页面：仅 http/https 网页 */
export function isCapturablePage(url: string | undefined): url is string {
  return typeof url === 'string' && /^https?:\/\//i.test(url);
}

export async function extractArticleFromTab(
  tabId: number,
  options: ArticleExtractOptions = {},
): Promise<LivePageExtractOutput> {
  const result = await runExtractor(tabId, 'extractCurrentPage', options);
  if (!result) return { url: '', title: '', extraction: { ok: false, error: PROTECTED_PAGE_ERROR } };
  if (isNotReady(result)) {
    return { url: result.url, title: result.title, extraction: { ok: false, error: EXTRACTOR_NOT_READY_ERROR } };
  }
  return result as LivePageExtractOutput;
}

/**
 * 只提取当前标签页的选中部分。`extraction.noSelection === true` 表示页面没有选区
 * （含选区位于 iframe / input / textarea 内的情况），调用方应退回整页。
 */
export async function extractSelectionFromTab(
  tabId: number,
  options: ArticleExtractOptions = {},
): Promise<LiveSelectionExtractOutput> {
  const result = await runExtractor(tabId, 'extractSelection', options);
  if (!result) {
    return { url: '', title: '', extraction: { ok: false, noSelection: false, error: PROTECTED_PAGE_ERROR } };
  }
  if (isNotReady(result)) {
    return {
      url: result.url,
      title: result.title,
      extraction: { ok: false, noSelection: false, error: EXTRACTOR_NOT_READY_ERROR },
    };
  }
  return result as LiveSelectionExtractOutput;
}

/**
 * 轻量检测当前标签页是否有选区及字数（不注入完整提取脚本），供弹窗判断模式。
 * 任何注入失败都按"无选区"处理。
 */
export async function detectSelectionInTab(tabId: number): Promise<PageSelectionInfo> {
  const none: PageSelectionInfo = { hasSelection: false, chars: 0 };
  try {
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: detectPageSelection,
    });
    return (run?.result as PageSelectionInfo | undefined) ?? none;
  } catch {
    return none;
  }
}
