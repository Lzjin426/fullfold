/**
 * 注入目标标签页隔离世界执行的单文件提取脚本（由 vite.extract.config.ts 打包为独立 IIFE `extract-page.js`）。
 * 在活页面上下文直接运行 `defuddle/full`，完整保留 `getComputedStyle` 与 `styleSheets` 能力。
 *
 * 导出的函数通过 IIFE 全局 `__FULLFOLD_EXTRACTOR__` 暴露给 tabExtract.ts。
 * X 页面额外提供异步入口：先展开折叠长帖、轻滚补全长串，再输出标准 Markdown；
 * 选区剪藏只读当前选区，不触发任何滚动。
 */

import {
  extractArticleFromLiveDocument,
  extractArticleFromLiveDocumentAsync,
  extractSelectionFromLiveDocument,
  type ArticleExtraction,
  type LiveXOptions,
  type SelectionExtraction,
} from './lib/article';
import { detectXPageKind, type XPageKind, type XProgress } from './lib/x';
import { collectPageImages, type CollectOptions, type CollectPageImagesResult } from './lib/collect';
import { findAdapter } from './lib/sites/registry';
import type { SiteProbeResult } from './lib/sites/types';

export interface LivePageExtractOutput {
  url: string;
  title: string;
  extraction: ArticleExtraction;
}

export interface LiveSelectionExtractOutput {
  url: string;
  title: string;
  extraction: SelectionExtraction;
}

interface ProgressHolder {
  __FULLFOLD_X_PROGRESS__?: XProgress;
}

export function extractCurrentPage(options: LiveXOptions = {}): LivePageExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractArticleFromLiveDocument(document, window, {
      videoPlaceholders: options.videoPlaceholders,
    }),
  };
}

/** 带 X 长串增强的异步提取；过程状态写给插件弹窗轮询。 */
export function extractCurrentPageAsync(options: LiveXOptions = {}): Promise<LivePageExtractOutput> {
  // 每次开始前先清掉上一轮的过程状态，弹窗不会读到上一次的 100%。
  (globalThis as unknown as ProgressHolder).__FULLFOLD_X_PROGRESS__ = undefined;
  return extractArticleFromLiveDocumentAsync(document, window, options, (progress) => {
    (globalThis as unknown as ProgressHolder).__FULLFOLD_X_PROGRESS__ = progress;
  }).then((extraction) => ({
    url: location.href,
    title: document.title,
    extraction,
  }));
}

/** 统一站点探测：不滚动、不点击，优先用主世界只读快照辅助识别。 */
export function probeSitePage(mainWorld?: Record<string, unknown> | null): SiteProbeResult | null {
  const url = location.href;
  const adapter = findAdapter(url);
  if (!adapter) return null;
  try {
    return adapter.probe(document, url, mainWorld ?? null);
  } catch {
    return null;
  }
}

/**
 * 页面图片收集入口：站点适配器命中且实现了精准收图时优先走它；
 * 选区模式与普通页面直接回退通用 collectPageImages，绝不混入站点逻辑。
 */
export async function collectCurrentPageImages(
  options: CollectOptions & { mainWorld?: Record<string, unknown> | null } = {},
): Promise<CollectPageImagesResult> {
  const url = location.href;
  if (!options.selectionOnly) {
    const adapter = findAdapter(url);
    if (adapter?.collectImages) {
      try {
        const result = await adapter.collectImages(document, window, url, options);
        if (result && result.images.length > 0) {
          return {
            pageUrl: result.pageUrl || url,
            pageTitle: result.pageTitle || document.title,
            images: result.images,
          };
        }
      } catch {
        // 站点解析失败安静回退通用扫图
      }
    }
  }
  return collectPageImages(options);
}

export function readXProgress(): XProgress | null {
  return (globalThis as unknown as ProgressHolder).__FULLFOLD_X_PROGRESS__ ?? null;
}

export function probeXPage(): { kind: XPageKind | null } {
  return { kind: detectXPageKind(document, location.href) };
}

/**
 * 只提取当前页面选中的部分；无选区时返回 `noSelection: true`，由调用方决定是否退回整页。
 * 这里绝不调用 X 长串采集，所以划选剪藏不会滚动或改动用户的页面。
 */
export function extractSelection(options: LiveXOptions = {}): LiveSelectionExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractSelectionFromLiveDocument(document, window, {
      videoPlaceholders: options.videoPlaceholders,
    }),
  };
}
