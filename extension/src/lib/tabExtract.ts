/**
 * 共用的标签页文章提取调用器：
 * 先把自包含 IIFE `extract-page.js` 注入目标标签页的隔离世界，
 * 再直接在活页面上下文运行 `Defuddle`（与 Obsidian Web Clipper 同架构），同时服务于 popup 与 background。
 *
 * 每次调用都会重新注入脚本：扩展重载后，旧标签页里残留的是旧版本提取器，
 * 不重新注入就会一直跑旧缓存逻辑（X 专项更新尤其容易踩这个坑）。
 */

import type { LivePageExtractOutput } from '../extract-page';
import type { XPageKind, XProgress } from './x';

interface ExtractorGlobal {
  __FULLFOLD_EXTRACTOR__?: {
    extractCurrentPage?: () => LivePageExtractOutput;
    extractCurrentPageAsync?: (options: XExtractArgs) => Promise<LivePageExtractOutput>;
    readXProgress?: () => XProgress | null;
    probeXPage?: () => { kind: XPageKind | null };
  };
}

export interface XExtractArgs {
  expandThread?: boolean;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function injectExtractor(tabId: number): Promise<void> {
  await chrome.scripting.executeScript({
    target: { tabId },
    files: ['extract-page.js'],
  });
}

/** 轻量探测：当前页是不是 X 长文章 / 连续长串 / 单帖（不滚动、不点击、不提取正文）。 */
export async function probeXPage(tabId: number): Promise<XPageKind | null> {
  try {
    await injectExtractor(tabId);
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => {
        const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
        return api?.probeXPage?.().kind ?? null;
      },
    });
    return (run?.result as XPageKind | null) ?? null;
  } catch {
    return null;
  }
}

/**
 * 提取当前标签页正文。
 * `onProgress` 在 X 页面上会收到「展开长帖 → 补全长串 → 保存原图与快照 → 完成」四段过程状态。
 */
export async function extractArticleFromTab(
  tabId: number,
  options: XExtractArgs = {},
  onProgress?: (progress: XProgress) => void,
): Promise<LivePageExtractOutput> {
  await injectExtractor(tabId);

  const pending = chrome.scripting.executeScript({
    target: { tabId },
    func: (args: XExtractArgs) => {
      const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
      if (!api) {
        return {
          url: location.href,
          title: document.title,
          extraction: { ok: false as const, error: '页面提取脚本未能初始化，请刷新页面后重试。' },
        };
      }
      if (api.extractCurrentPageAsync) return api.extractCurrentPageAsync(args);
      return api.extractCurrentPage
        ? api.extractCurrentPage()
        : {
            url: location.href,
            title: document.title,
            extraction: { ok: false as const, error: '页面提取脚本未能初始化，请刷新页面后重试。' },
          };
    },
    args: [options],
  });

  if (onProgress) {
    let finished = false;
    void pending.then(
      () => {
        finished = true;
      },
      () => {
        finished = true;
      },
    );
    while (!finished) {
      await sleep(350);
      // 非 X 页面提取往往几十毫秒就结束，醒来先确认，避免白等一轮
      if (finished) break;
      try {
        const [snapshot] = await chrome.scripting.executeScript({
          target: { tabId },
          func: () => (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__?.readXProgress?.() ?? null,
        });
        if (snapshot?.result) onProgress(snapshot.result as XProgress);
      } catch {
        // 页面跳转或关闭时轮询会失败，直接交给主调用去报错
        break;
      }
    }
  }

  const [run] = await pending;
  if (!run?.result) {
    return {
      url: '',
      title: '',
      extraction: { ok: false, error: '无法在当前页面运行提取脚本（可能是受保护页面）。' },
    };
  }
  return run.result as LivePageExtractOutput;
}
