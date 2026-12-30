import { t } from './i18n';
/**
 * 共用的标签页文章提取调用器：
 * 先把自包含 IIFE `extract-page.js` 注入目标标签页的隔离世界，
 * 再直接在活页面上下文运行 `Defuddle`（与 Obsidian Web Clipper 同架构），同时服务于 popup 与 background。
 *
 * 每次调用都会重新注入脚本：扩展重载后，旧标签页里残留的是旧版本提取器，
 * 不重新注入就会一直跑旧缓存逻辑（X 专项等站点能力的更新都容易踩这个坑）。
 */

import type { LivePageExtractOutput } from '../extract-page';
import type { ExtractFailureKind } from './article';
import type { InlineExtractionInput } from './inlineExtract';
import type { InlineCaptureKind, InlineSite } from './inlineClip';
import { findAdapter } from './sites/registry';
import { substackSiteAdapter } from './sites/publishingSites';
import { readMainWorldState } from './sites/mainWorld';
import type { SiteProbeResult } from './sites/types';
import type { CollectOptions, CollectPageImagesResult } from './collect';
import { xArticleDetailUrl, type XPageKind, type XProgress } from './x';
import { withHardTimeout } from './timeout';

interface ExtractorGlobal {
  __FULLFOLD_EXTRACTOR__?: {
    extractCurrentPage?: (options?: XExtractArgs) => LivePageExtractOutput;
    extractCurrentPageAsync?: (options: XExtractArgs) => Promise<LivePageExtractOutput>;
    readXProgress?: () => XProgress | null;
    probeXPage?: () => { kind: XPageKind | null };
    probeSitePage?: (mainWorld?: Record<string, unknown> | null) => SiteProbeResult | null;
    collectCurrentPageImages?: (options: CollectOptions & { mainWorld?: Record<string, unknown> | null }) => Promise<CollectPageImagesResult>;
    extractInlineTarget?: (args: InlineExtractionInput) => Promise<LivePageExtractOutput>;
    extractXArticleDetail?: (expectedUrl: string) => Promise<LivePageExtractOutput>;
  };
}

export interface InlineExtractRequest {
  site: InlineSite;
  kind: InlineCaptureKind;
  selector: string;
  pageUrl: string;
  pageTitle?: string;
}

export interface XExtractArgs {
  expandThread?: boolean;
  /** 当前标签页 URL：用于决定是否需要主世界采样。 */
  pageUrl?: string;
  /** 站点开关（如 xAutoExpandThread）。 */
  prefs?: Record<string, boolean>;
  /** 主世界只读快照（由 tabExtract 自动注入）。 */
  siteMainWorld?: Record<string, unknown> | null;
}

const RESTRICTED_PAGE_ERROR = t('浏览器内置页、扩展商店、PDF 或空白页受系统限制无法读取，请切换到普通网页再试。');
const INJECT_REJECTED_ERROR = t('浏览器拒绝在当前页面注入提取脚本（权限不足或页面禁止扩展访问），请检查扩展权限或切换到普通网页后重试。');
const CONTEXT_LOST_ERROR = t('页面正在刷新或跳转，提取脚本执行被中断，请稍后点「立即重试」。');
const EMPTY_RESULT_ERROR = t('页面正在刷新或加载，提取脚本暂未拿到内容，请稍后点「立即重试」。');
const UNKNOWN_EXTRACT_ERROR = t('提取脚本运行异常，请刷新页面后点「立即重试」。');

/** 受限/浏览器禁止注入的站点（扩展商店等）。 */
const RESTRICTED_WEB_HOSTS = ['chromewebstore.google.com', 'addons.mozilla.org', 'addons.opera.com'];
const RESTRICTED_ERROR_RE = /(?:chrome:\/\/|chrome-extension:\/\/|edge:\/\/|about:|chromewebstore\.google\.com|addons\.mozilla\.org|extensions gallery|extensions page cannot be scripted)/i;
const CONTEXT_LOST_ERROR_RE = /(?:frame was removed|frame with id|no frame with id|tab was closed|no tab with id|document was unloaded|execution context|context invalidated|message port closed|receiving end does not exist|back\/forward cache|navigat|cancel(?:l)?ed|destroyed)/i;
const INJECT_REJECTED_ERROR_RE = /(?:cannot access|must request permission|missing host permission|permission|not allowed|forbidden|denied|cannot inject|cannot be scripted|blocked|activetab)/i;

/** 判断页面是否属于浏览器禁止扩展注入的受限页（非 http/https 或扩展商店）。 */
export function isRestrictedPageUrl(url: string | undefined): boolean {
  if (typeof url !== 'string' || url.trim() === '') return false;
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return true;
  const host = parsed.hostname.toLowerCase();
  if (RESTRICTED_WEB_HOSTS.includes(host)) return true;
  if (host === 'chrome.google.com' && parsed.pathname.toLowerCase().startsWith('/webstore')) return true;
  if (host === 'microsoftedge.microsoft.com' && parsed.pathname.toLowerCase().startsWith('/addons')) return true;
  return false;
}

interface ExtractAttemptFailure {
  kind: ExtractFailureKind;
  error: string;
}

/** 把注入/执行阶段抛出的异常归一成可展示的失败类型，不再一律说成受保护页面。 */
function classifyExtractError(err: unknown, pageUrl?: string): ExtractAttemptFailure {
  const raw =
    err instanceof Error
      ? err.message
      : typeof err === 'string'
        ? err
        : String((err as { message?: unknown } | null | undefined)?.message ?? '');
  if (isRestrictedPageUrl(pageUrl) || RESTRICTED_ERROR_RE.test(raw)) {
    return { kind: 'restricted-page', error: RESTRICTED_PAGE_ERROR };
  }
  if (CONTEXT_LOST_ERROR_RE.test(raw)) {
    return { kind: 'context-lost', error: CONTEXT_LOST_ERROR };
  }
  if (INJECT_REJECTED_ERROR_RE.test(raw)) {
    return { kind: 'injection-rejected', error: INJECT_REJECTED_ERROR };
  }
  return { kind: 'unknown-error', error: UNKNOWN_EXTRACT_ERROR };
}

function extractFailure(kind: ExtractFailureKind, error: string, fallback?: { url: string; title: string }): LivePageExtractOutput {
  return {
    url: fallback?.url ?? '',
    title: fallback?.title ?? '',
    iconCandidates: [],
    extraction: { ok: false, error, failureKind: kind },
  };
}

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

/** Read one authorized article in a separate inactive tab using the source tab's browser session. */
export async function extractXArticleInBackground(
  originTabId: number,
  pageUrl: string,
  rawDetailUrl: string,
): Promise<LivePageExtractOutput> {
  const detailUrl = xArticleDetailUrl(rawDetailUrl, pageUrl);
  if (!detailUrl) {
    return extractFailure('empty-result', t('未找到这篇 X 长文章的原文链接，请打开原文或重试。'));
  }
  const failure = (): LivePageExtractOutput => extractFailure(
    'empty-result',
    t('没能读取 X 长文章全文。请确认可以打开原文，稍后再重试。'),
    { url: detailUrl, title: '' },
  );
  let detailTabId: number | undefined;
  try {
    const originTab = await chrome.tabs.get(originTabId);
    const tab = await chrome.tabs.create({ url: detailUrl, active: false, windowId: originTab.windowId });
    detailTabId = tab.id;
    if (detailTabId === undefined) return failure();
    const id = detailTabId;
    const result = await withHardTimeout(async () => {
      for (let attempt = 0; attempt < 40; attempt += 1) {
        const current = await chrome.tabs.get(id);
        if (current.status === 'complete' && current.url && current.url !== 'about:blank') break;
        await sleep(250);
      }
      await injectExtractor(id);
      const [run] = await chrome.scripting.executeScript({
        target: { tabId: id },
        func: (expectedUrl: string) =>
          (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__?.extractXArticleDetail?.(expectedUrl),
        args: [detailUrl],
      });
      return run?.result as LivePageExtractOutput | undefined;
    }, 19_000);
    return result.timedOut ? failure() : result.value ?? failure();
  } catch {
    return failure();
  } finally {
    if (detailTabId !== undefined) await chrome.tabs.remove(detailTabId).catch(() => undefined);
  }
}

/** 按需读取主世界只读状态：只有小红书笔记 / B 站（专栏、动态）才执行，其余零开销。 */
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

/** 未命中 URL 适配器时，用最小 DOM 特征探测 Substack 自定义域名（不注入提取器）。 */
async function detectSubstackCustomDomainInTab(tabId: number): Promise<boolean> {
  try {
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: () => {
        const title = document.querySelector(
          '.post-header .post-title, .single-post .post-title, article.post .post-title, h1.post-title',
        );
        const body = document.querySelector('.body.markup, .available-content .body, .available-content');
        if (!(title && body && (body.textContent ?? '').trim().length > 0)) return false;
        if (
          document.querySelector(
            'script[src*="substackcdn.com"], link[href*="substackcdn.com"], img[src*="substackcdn.com"], ' +
              'script[src*="substack.com"], link[href*="substack.com"]',
          )
        ) {
          return true;
        }
        for (const script of Array.from(document.querySelectorAll('script:not([src])')).slice(0, 40)) {
          const text = script.textContent ?? '';
          if (text.includes('window._preloads') || /"substack(?:\.com|cdn\.com)"/i.test(text)) return true;
          if (text.length > 200_000) break;
        }
        return false;
      },
    });
    return run?.result === true;
  } catch {
    return false;
  }
}

/** 统一站点探测：不滚动、不点击，返回弹窗识别条所需信息。 */
export async function probeSiteInTab(tabId: number, tabUrl: string): Promise<SiteProbeResult | null> {
  let adapter = findAdapter(tabUrl);
  if (!adapter) {
    if (!(await detectSubstackCustomDomainInTab(tabId))) return null;
    adapter = substackSiteAdapter;
  }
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

/** 标签页图片收集：站点精准收图优先，未命中时回退通用扫图。 */
export async function collectImagesFromTab(
  tabId: number,
  tabUrl: string,
  options: CollectOptions = {},
): Promise<CollectPageImagesResult | null> {
  try {
    await injectExtractor(tabId);
    const mainWorld = await readSiteMainWorld(tabId, tabUrl);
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

/** 页内一键按钮定向提取：注入最新 extract-page.js 后只解析被点目标节点。 */
export async function extractInlineArticleFromTab(
  tabId: number,
  request: InlineExtractRequest,
): Promise<LivePageExtractOutput> {
  const fallback = { url: request.pageUrl, title: request.pageTitle ?? '' };
  try {
    await injectExtractor(tabId);
  } catch (err) {
    const failure = classifyExtractError(err, request.pageUrl);
    return extractFailure(failure.kind, failure.error, fallback);
  }
  const mainWorld = request.pageUrl
    ? await readSiteMainWorld(tabId, request.pageUrl)
    : null;
  let missingApi = false;
  try {
    // 注入函数会被序列化到页面上下文执行：不得引用外层 i18n/模块变量，只返回结果或 null。
    const [run] = await chrome.scripting.executeScript({
      target: { tabId },
      func: (args: InlineExtractionInput) => {
        const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
        if (!api?.extractInlineTarget) return null;
        return api.extractInlineTarget(args);
      },
      args: [{ ...request, siteMainWorld: mainWorld }],
    });
    if (run?.result) return run.result as LivePageExtractOutput;
    missingApi = run?.result === null;
  } catch (err) {
    const failure = classifyExtractError(err, request.pageUrl);
    if (failure.kind !== 'unknown-error') return extractFailure(failure.kind, failure.error, fallback);
  }
  return extractFailure(
    missingApi ? 'unknown-error' : 'empty-result',
    missingApi
      ? t('页面提取脚本未能初始化，请刷新页面后重试。')
      : t('页面内容已变化，请刷新页面后重试。'),
    fallback,
  );
}

interface ArticleAttemptResult {
  output?: LivePageExtractOutput;
  failure?: ExtractAttemptFailure;
}

async function extractArticleAttempt(
  tabId: number,
  options: XExtractArgs,
  onProgress?: (progress: XProgress) => void,
): Promise<ArticleAttemptResult> {
  try {
    await injectExtractor(tabId);
  } catch (err) {
    return { failure: classifyExtractError(err, options.pageUrl) };
  }
  const mainWorld = options.pageUrl
    ? await readSiteMainWorld(tabId, options.pageUrl)
    : null;
  const args: XExtractArgs = { ...options, siteMainWorld: mainWorld };

  let pending: Promise<Array<{ result?: unknown }>>;
  try {
    pending = chrome.scripting.executeScript({
      target: { tabId },
      func: (args: XExtractArgs) => {
        const api = (globalThis as unknown as ExtractorGlobal).__FULLFOLD_EXTRACTOR__;
        if (!api) {
          return {
            url: location.href,
            title: document.title,
            iconCandidates: [],
            extraction: { ok: false as const, error: t('页面提取脚本未能初始化，请刷新页面后重试。') },
          };
        }
        if (api.extractCurrentPageAsync) return api.extractCurrentPageAsync(args);
        return api.extractCurrentPage
          ? api.extractCurrentPage(args)
          : {
              url: location.href,
              title: document.title,
              iconCandidates: [],
              extraction: { ok: false as const, error: t('页面提取脚本未能初始化，请刷新页面后重试。') },
            };
      },
      args: [args],
    });
  } catch (err) {
    return { failure: classifyExtractError(err, options.pageUrl) };
  }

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

  try {
    const [run] = await pending;
    if (!run || run.result === undefined || run.result === null) {
      return { failure: { kind: 'empty-result', error: EMPTY_RESULT_ERROR } };
    }
    return { output: run.result as LivePageExtractOutput };
  } catch (err) {
    return { failure: classifyExtractError(err, options.pageUrl) };
  }
}

/**
 * 提取当前标签页正文。
 * `onProgress` 在 X 页面上会收到「展开长帖 → 补全长串 → 保存原图与快照 → 完成」四段过程状态。
 * 任何失败（受限页、注入被拒、刷新/跳转导致上下文销毁、空结果、未知异常）都 resolve 成带
 * `failureKind` 的结构化结果，不向上抛未处理异常。
 */
export async function extractArticleFromTab(
  tabId: number,
  options: XExtractArgs = {},
  onProgress?: (progress: XProgress) => void,
): Promise<LivePageExtractOutput> {
  if (isRestrictedPageUrl(options.pageUrl)) {
    return extractFailure('restricted-page', RESTRICTED_PAGE_ERROR);
  }

  let attempt = await extractArticleAttempt(tabId, options, onProgress);
  if (attempt.output) return attempt.output;

  // 页面刷新/跳转会销毁执行上下文（X 长帖展开时偶发），安全重试 1 次再定论。
  if (attempt.failure?.kind === 'empty-result' || attempt.failure?.kind === 'context-lost') {
    await sleep(250);
    attempt = await extractArticleAttempt(tabId, options, onProgress);
    if (attempt.output) return attempt.output;
  }

  const failure = attempt.failure ?? { kind: 'unknown-error' as const, error: UNKNOWN_EXTRACT_ERROR };
  return extractFailure(failure.kind, failure.error);
}

