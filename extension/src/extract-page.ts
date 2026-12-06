/**
 * 注入目标标签页隔离世界执行的单文件提取脚本（由 vite.extract.config.ts 打包为独立 IIFE `extract-page.js`）。
 * 在活页面上下文直接运行 `defuddle/full`，完整保留 `getComputedStyle` 与 `styleSheets` 能力。
 * 导出的函数通过 IIFE 全局 `__FULLFOLD_EXTRACTOR__` 暴露给 tabExtract.ts。
 */

import {
  extractArticleFromLiveDocument,
  extractSelectionFromLiveDocument,
  type ArticleExtraction,
  type ArticleExtractOptions,
  type SelectionExtraction,
} from './lib/article';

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

export function extractCurrentPage(options: ArticleExtractOptions = {}): LivePageExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractArticleFromLiveDocument(document, window, options),
  };
}

/**
 * 只提取当前页面选中的部分；无选区时返回 `noSelection: true`，由调用方决定是否退回整页。
 */
export function extractSelection(options: ArticleExtractOptions = {}): LiveSelectionExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractSelectionFromLiveDocument(document, window, options),
  };
}
