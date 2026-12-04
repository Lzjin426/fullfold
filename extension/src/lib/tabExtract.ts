/**
 * 共用的标签页文章提取调用器：
 * 先把自包含 IIFE `extract-page.js` 注入目标标签页的隔离世界，
 * 再直接在活页面上下文运行 `Defuddle`（与 Obsidian Web Clipper 同架构），同时服务于 popup 与 background。
 */

import type { LivePageExtractOutput } from '../extract-page';

interface ExtractorGlobal {
  __FULLFOLD_EXTRACTOR__?: {
    extractCurrentPage: () => LivePageExtractOutput;
  };
}

export async function extractArticleFromTab(tabId: number): Promise<LivePageExtractOutput> {
  // 检查当前标签页隔离世界是否已注入提取器，避免重复注入
  const [check] = await chrome.scripting.executeScript({
    target: { tabId },
    func: () => Boolean((globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__),
  });

  if (!check?.result) {
    await chrome.scripting.executeScript({
      target: { tabId },
      files: ['extract-page.js'],
    });
  }

  const [run] = await chrome.scripting.executeScript({
    target: { tabId },
    func: () => {
      const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
      if (!api || typeof api.extractCurrentPage !== 'function') {
        return {
          url: location.href,
          title: document.title,
          extraction: { ok: false as const, error: '页面提取脚本未能初始化，请刷新页面后重试。' },
        };
      }
      return api.extractCurrentPage();
    },
  });

  if (!run?.result) {
    return {
      url: '',
      title: '',
      extraction: { ok: false, error: '无法在当前页面运行提取脚本（可能是受保护页面）。' },
    };
  }
  return run.result as LivePageExtractOutput;
}
