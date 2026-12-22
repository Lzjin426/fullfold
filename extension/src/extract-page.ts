/**
 * 注入目标标签页隔离世界执行的单文件提取脚本（由 vite.extract.config.ts 打包为独立 IIFE `extract-page.js`）。
 * 在活页面上下文直接运行 `defuddle/full`，完整保留 `getComputedStyle` 与 `styleSheets` 能力。
 *
 * 导出的函数通过 IIFE 全局 `__FULLFOLD_EXTRACTOR__` 暴露给 tabExtract.ts。
 * X 页面额外提供异步入口：先展开折叠长帖、轻滚补全长串，再输出标准 Markdown。
 */

import {
  extractArticleFromLiveDocument,
  extractArticleFromLiveDocumentAsync,
  type ArticleExtraction,
  type LiveXOptions,
} from './lib/article';
import { detectXPageKind, type XPageKind, type XProgress } from './lib/x';
import { collectPageImages, type CollectOptions, type CollectPageImagesResult } from './lib/collect';
import { findAdapter } from './lib/sites/registry';
import { runInlineExtraction, type InlineExtractionInput } from './lib/inlineExtract';
import type { SiteProbeResult } from './lib/sites/types';
import { collectIconCandidates } from './lib/siteIcon';

export interface LivePageExtractOutput {
  url: string;
  title: string;
  /** 页面声明的站点图标候选（apple-touch-icon / icon），供后台拼上 favIconUrl 与 /favicon.ico 兜底。 */
  iconCandidates: string[];
  extraction: ArticleExtraction;
}

interface ProgressHolder {
  __FULLFOLD_X_PROGRESS__?: XProgress;
}

export function extractCurrentPage(): LivePageExtractOutput {
  return {
    url: location.href,
    title: document.title,
    iconCandidates: collectIconCandidates(document, location.href),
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
    iconCandidates: collectIconCandidates(document, location.href),
    extraction,
  }));
}

/** 页内一键按钮定向提取：只解析被点目标（X 当前推文 / Unsplash 卡片或详情 / 小红书笔记或卡片）。 */
export async function extractInlineTarget(
  input: InlineExtractionInput,
): Promise<LivePageExtractOutput> {
  const pageUrl = input.pageUrl || location.href;
  const pageTitle = input.pageTitle || document.title;
  const result = await runInlineExtraction(document, window, {
    ...input,
    pageUrl,
    pageTitle,
  });
  if (!result.ok) {
    return {
      url: pageUrl,
      title: pageTitle,
      iconCandidates: [],
      extraction: { ok: false, error: result.error },
    };
  }
  return {
    url: result.url || pageUrl,
    title: result.title || pageTitle,
    iconCandidates: collectIconCandidates(document, location.href),
    extraction: { ok: true, article: result.article },
  };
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
 * 页面图片收集入口：站点适配器命中且实现了精准收图时优先走它，否则回退通用 collectPageImages。
 */
export async function collectCurrentPageImages(
  options: CollectOptions & { mainWorld?: Record<string, unknown> | null } = {},
): Promise<CollectPageImagesResult> {
  const url = location.href;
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
  return collectPageImages(options);
}

export function readXProgress(): XProgress | null {
  return (globalThis as unknown as ProgressHolder).__FULLFOLD_X_PROGRESS__ ?? null;
}

export function probeXPage(): { kind: XPageKind | null } {
  return { kind: detectXPageKind(document, location.href) };
}

