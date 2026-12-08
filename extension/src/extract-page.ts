/**
 * 注入目标标签页隔离世界执行的单文件提取脚本（由 vite.extract.config.ts 打包为独立 IIFE `extract-page.js`）。
 * 在活页面上下文直接运行 `defuddle/full`，完整保留 `getComputedStyle` 与 `styleSheets` 能力。
 *
 * X 页面额外提供异步入口：先展开折叠长帖、轻滚补全长串，再输出标准 Markdown。
 */

import {
  extractArticleFromLiveDocument,
  extractArticleFromLiveDocumentAsync,
  type ArticleExtraction,
  type LiveXOptions,
} from './lib/article';
import { detectXPageKind, type XPageKind, type XProgress } from './lib/x';

export interface LivePageExtractOutput {
  url: string;
  title: string;
  extraction: ArticleExtraction;
}

interface ProgressHolder {
  __FULLFOLD_X_PROGRESS__?: XProgress;
}

export function extractCurrentPage(): LivePageExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractArticleFromLiveDocument(document, window),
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

export function readXProgress(): XProgress | null {
  return (globalThis as unknown as ProgressHolder).__FULLFOLD_X_PROGRESS__ ?? null;
}

export function probeXPage(): { kind: XPageKind | null } {
  return { kind: detectXPageKind(document, location.href) };
}
