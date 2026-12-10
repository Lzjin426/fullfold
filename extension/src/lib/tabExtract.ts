/**
 * 共用的标签页文章提取调用器：
 * 先把自包含 IIFE `extract-page.js` 注入目标标签页的隔离世界，
 * 再直接在活页面上下文运行 `Defuddle`（与 Obsidian Web Clipper 同架构），同时服务于 popup 与 background。
 *
 * 每次调用都会重新注入脚本：扩展重载后，旧标签页里残留的是旧版本提取器，
 * 不重新注入就会一直跑旧缓存逻辑（X 专项与选区剪藏的更新都容易踩这个坑）。
 */

import type { LivePageExtractOutput, LiveSelectionExtractOutput } from '../extract-page';
import { detectPageSelection, type PageSelectionInfo } from './selection';
import { findAdapter } from './sites/registry';
import { readMainWorldState } from './sites/mainWorld';
import type { SiteProbeResult } from './sites/types';
import type { CollectOptions, CollectPageImagesResult } from './collect';
import type { XPageKind, XProgress } from './x';

interface ExtractorGlobal {
  __FULLFOLD_EXTRACTOR__?: {
    extractCurrentPage?: (options?: XExtractArgs) => LivePageExtractOutput;
    extractCurrentPageAsync?: (options: XExtractArgs) => Promise<LivePageExtractOutput>;
    extractSelection?: (options?: XExtractArgs) => LiveSelectionExtractOutput;
    readXProgress?: () => XProgress | null;
    probeXPage?: () => { kind: XPageKind | null };
    probeSitePage?: (mainWorld?: Record<string, unknown> | null) => SiteProbeResult | null;
    collectCurrentPageImages?: (options: CollectOptions & { mainWorld?: Record<string, unknown> | null }) => Promise<CollectPageImagesResult>;
  };
}

export interface XExtractArgs {
  expandThread?: boolean;
  /** 是否把正文视频换成占位（需桌面端 protocol >= 3 且总开关开启）。 */
  videoPlaceholders?: boolean;
  /** 当前标签页 URL：用于决定是否需要主世界采样。 */
  pageUrl?: string;
  /** 站点开关（如 biliSaveTimestamp）。 */
  prefs?: Record<string, boolean>;
  /** 主世界只读快照（由 tabExtract 自动注入）。 */
  siteMainWorld?: Record<string, unknown> | null;
}

const EXTRACTOR_NOT_READY_ERROR = '页面提取脚本未能初始化，请刷新页面后重试。';
const PROTECTED_PAGE_ERROR = '无法在当前页面运行提取脚本（可能是受保护页面）。';

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** 每次调用都重新注入最新脚本，避免旧标签页残留旧提取器。 */
async function injectExtractor(tabId: number): Promise<void> {
  await chrome.scripting.executeScript({
    target: { tabId },
    files: ['extract-page.js'],
  });
}

/** 按需读取主世界只读状态：只有小红书笔记 / B 站（视频、番剧、专栏、动态）才执行，其余零开销。 */
export async function readSiteMainWorld(
  tabId: number,
  tabUrl: string,
): Promise<Record<string, unknown> | null> {
  const adapter = findAdapter(tabUrl);
  if (!adapter?.needsMainWorldState?.(tabUrl)) return null;
  try {
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      world: 'MAIN',
      func: readMainWorldState,
      args: [adapter.id],
    });
    return (run?.result as Record<string, unknown> | null) ?? null;
  } catch {
    return null;
  }
}

/** 统一站点探测：不滚动、不点击，返回弹窗识别条所需信息。 */
export async function probeSiteInTab(tabId: number, tabUrl: string): Promise<SiteProbeResult | null> {
  const adapter = findAdapter(tabUrl);
  if (!adapter) return null;
  try {
    await injectExtractor(tabId);
    const mainWorld = await readSiteMainWorld(tabId, tabUrl);
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: (state: Record<string, unknown> | null) => {
        const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
        return api?.probeSitePage?.(state) ?? null;
      },
      args: [mainWorld],
    });
    return (run?.result as SiteProbeResult | null) ?? null;
  } catch {
    return null;
  }
}

/** 标签页图片收集：站点精准收图优先，选区模式始终回退通用扫图。 */
export async function collectImagesFromTab(
  tabId: number,
  tabUrl: string,
  options: CollectOptions = {},
): Promise<CollectPageImagesResult | null> {
  try {
    await injectExtractor(tabId);
    const mainWorld = options.selectionOnly ? null : await readSiteMainWorld(tabId, tabUrl);
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: async (args: CollectOptions & { mainWorld?: Record<string, unknown> | null }) => {
        const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
        if (!api?.collectCurrentPageImages) return null;
        return api.collectCurrentPageImages(args);
      },
      args: [{ ...options, mainWorld }],
    });
    return (run?.result as CollectPageImagesResult | null) ?? null;
  } catch {
    return null;
  }
}

/** 可剪藏的页面：仅 http/https 网页 */
export function isCapturablePage(url: string | undefined): url is string {
  return typeof url === 'string' && /^https?:\/\//i.test(url);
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
  const mainWorld = options.pageUrl
    ? await readSiteMainWorld(tabId, options.pageUrl)
    : null;
  const args: XExtractArgs = { ...options, siteMainWorld: mainWorld };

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
        ? api.extractCurrentPage(args)
        : {
            url: location.href,
            title: document.title,
            extraction: { ok: false as const, error: '页面提取脚本未能初始化，请刷新页面后重试。' },
          };
    },
    args: [args],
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
      extraction: { ok: false, error: PROTECTED_PAGE_ERROR },
    };
  }
  return run.result as LivePageExtractOutput;
}

/**
 * 只提取当前标签页的选中部分。`extraction.noSelection === true` 表示页面没有选区
 * （含选区位于 iframe / input / textarea 内的情况），调用方应退回整页。
 * 选区路径不会走 X 长串采集，因此不会滚动或点击 X 页面。
 */
export async function extractSelectionFromTab(
  tabId: number,
  options: XExtractArgs = {},
): Promise<LiveSelectionExtractOutput> {
  try {
    await injectExtractor(tabId);
  } catch {
    return {
      url: '',
      title: '',
      extraction: { ok: false, noSelection: false, error: PROTECTED_PAGE_ERROR },
    };
  }

  const [run] = await chrome.scripting.executeScript({
    target: { tabId },
    func: (args: XExtractArgs) => {
      const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
      if (!api || typeof api.extractSelection !== 'function') {
        return { url: location.href, title: document.title, notReady: true as const };
      }
      return api.extractSelection(args);
    },
    args: [options],
  });

  const result = run?.result;
  if (!result) {
    return {
      url: '',
      title: '',
      extraction: { ok: false, noSelection: false, error: PROTECTED_PAGE_ERROR },
    };
  }
  const notReady = (result as { notReady?: boolean }).notReady === true;
  if (notReady) {
    const fallback = result as { url: string; title: string };
    return {
      url: fallback.url,
      title: fallback.title,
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
