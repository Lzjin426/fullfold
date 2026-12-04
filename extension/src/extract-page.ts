/**
 * 注入目标标签页隔离世界执行的单文件提取脚本（由 vite.extract.config.ts 打包为独立 IIFE `extract-page.js`）。
 * 在活页面上下文直接运行 `defuddle/full`，完整保留 `getComputedStyle` 与 `styleSheets` 能力。
 */

import { extractArticleFromLiveDocument, type ArticleExtraction } from './lib/article';

export interface LivePageExtractOutput {
  url: string;
  title: string;
  extraction: ArticleExtraction;
}

export function extractCurrentPage(): LivePageExtractOutput {
  return {
    url: location.href,
    title: document.title,
    extraction: extractArticleFromLiveDocument(document, window),
  };
}
