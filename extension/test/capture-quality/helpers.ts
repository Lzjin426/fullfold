import { expect } from 'vitest';
import {
  extractArticleFromLiveDocumentAsync,
  type ArticleExtraction,
  type ExtractedArticle,
} from '../../src/lib/article';
import { buildExtractedArticlePayload } from '../../src/lib/payload';
import { xiaohongshuSiteAdapter } from '../../src/lib/sites/xiaohongshu';

export function loadPage(html: string): Document {
  document.open();
  document.write(html);
  document.close();
  return document;
}

export function fakeXWindow(url: string): Window {
  return {
    location: { href: url },
    getSelection: () => window.getSelection(),
    scrollY: 0,
    scrollTo: () => undefined,
    innerHeight: 800,
  } as unknown as Window;
}

/** 只走静态分支的活页面提取：不滚动、不点击、不联网，自动附带快照。 */
export async function extractXLive(html: string, url: string): Promise<ArticleExtraction> {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false });
}

export async function extractXhs(
  html: string,
  url: string,
  mainWorld?: Record<string, unknown> | null,
): Promise<ArticleExtraction> {
  const doc = loadPage(html);
  return xiaohongshuSiteAdapter.extractArticle(doc, window, url, { mainWorld: mainWorld ?? null });
}

export function buildPayload(article: ExtractedArticle, pageUrl: string, pageTitle: string) {
  return buildExtractedArticlePayload(article, { url: pageUrl, title: pageTitle }, {});
}

export function markdownImageTargets(markdown: string): string[] {
  return Array.from(markdown.matchAll(/!\[[^\]]*\]\(([^)]+)\)/g), (match) => match[1] ?? '');
}

export function httpImageSources(html: string): string[] {
  const parsed = new DOMParser().parseFromString(html, 'text/html');
  return Array.from(parsed.querySelectorAll('img'))
    .map((img) => img.getAttribute('src') ?? '')
    .filter((src) => /^https?:/i.test(src));
}

/** 快照里出现的每张 http(s) 图片都必须在下载清单里，离线打开才不是裂图。 */
export function expectImagesListed(html: string, images: string[]): void {
  for (const src of httpImageSources(html)) expect(images).toContain(src);
}

/** 按出现顺序校验关键文本 / 媒体，避免只断言“存在”而漏掉顺序错乱。 */
export function expectOrder(text: string, tokens: string[]): void {
  let last = -1;
  for (const token of tokens) {
    const index = text.indexOf(token);
    expect(index, `缺少片段：${token}`).toBeGreaterThanOrEqual(0);
    expect(index, `顺序不正确：${token}`).toBeGreaterThan(last);
    last = index;
  }
}

export function expectAbsent(text: string | undefined, tokens: string[]): void {
  for (const token of tokens) expect(text ?? '').not.toContain(token);
}

export function expectArticle(result: ArticleExtraction): ExtractedArticle {
  expect(result.ok).toBe(true);
  if (!result.ok) throw new Error(result.error);
  return result.article;
}
