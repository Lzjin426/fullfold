/**
 * 整页文章提取：
 * 1. 先对懒加载图片（微信 data-src、知乎 data-actualsrc / data-original 等）做 DOM 预处理；
 * 2. 对 X / Twitter 推文与长推走专用提取器（完整保留正文、外链、引用推文与高清配图）；
 * 3. 其余网页交给 Defuddle（MIT）清洗提取 Markdown + HTML + 元数据。
 */

import { upgradeImageUrl } from './imageFetch';

export interface ExtractedArticle {
  title: string;
  author: string | null;
  published_at: string | null;
  excerpt: string | null;
  site: string;
  cover: string | null;
  markdown: string;
  html: string;
  text: string;
  inlineImages: string[];
  wordCount: number;
}

export type ArticleExtraction = { ok: true; article: ExtractedArticle } | { ok: false; error: string };

const LAZY_SRC_ATTRS = ['data-src', 'data-actualsrc', 'data-original', 'data-lazy-src', 'data-url'];

/**
 * 预处理页面 HTML：把微信/知乎等站点的懒加载属性还原到 `src`，
 * 避免 Defuddle 提取正文后丢图或保留空白 svg 占位。
 */
export function hydrateLazyImagesInHtml(pageHtml: string, pageUrl: string): string {
  if (typeof DOMParser === 'undefined') return pageHtml;
  try {
    const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
    for (const img of Array.from(doc.querySelectorAll('img'))) {
      const current = (img.getAttribute('src') ?? '').trim();
      const isPlaceholder =
        !current ||
        current.startsWith('data:image/svg') ||
        current.startsWith('data:image/gif') ||
        current.startsWith('blob:') ||
        current === 'about:blank';
      let chosen: string | null = null;
      if (isPlaceholder) {
        for (const attr of LAZY_SRC_ATTRS) {
          const cand = absolutize(img.getAttribute(attr), pageUrl);
          if (cand) {
            chosen = cand;
            break;
          }
        }
      } else {
        chosen = absolutize(current, pageUrl);
      }
      if (chosen) {
        img.setAttribute('src', upgradeImageUrl(chosen));
      }
    }
    return '<!doctype html>\n' + doc.documentElement.outerHTML;
  } catch {
    return pageHtml;
  }
}

/**
 * 专门针对 x.com / twitter.com 推文页提取主推文（及同作者连续长推）、链接与高清配图。
 */
export function extractXPostFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): ExtractedArticle | null {
  const host = hostnameOf(pageUrl).toLowerCase();
  if (
    typeof DOMParser === 'undefined' ||
    (host !== 'x.com' && host !== 'twitter.com' && !host.endsWith('.x.com'))
  ) {
    return null;
  }

  const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
  const articles = Array.from(doc.querySelectorAll('article[data-testid="tweet"]'));
  if (articles.length === 0) return null;

  const statusIdMatch = pageUrl.match(/\/status\/(\d+)/);
  const statusId = statusIdMatch?.[1] ?? null;

  // 找到主推文（匹配当前 URL 的 status id，否则取第一条）
  let mainIndex = 0;
  if (statusId) {
    const found = articles.findIndex((art) =>
      Array.from(art.querySelectorAll('a[href]')).some((a) =>
        (a.getAttribute('href') ?? '').includes(`/status/${statusId}`),
      ),
    );
    if (found >= 0) mainIndex = found;
  }

  const mainArt = articles[mainIndex];
  const mainAuthor = parseXAuthor(mainArt);

  // 收集主推文及紧随其后的同作者长推（thread）
  const thread: Element[] = [mainArt];
  if (mainAuthor.handle) {
    for (let i = mainIndex + 1; i < articles.length; i += 1) {
      const nextAuthor = parseXAuthor(articles[i]);
      if (nextAuthor.handle && nextAuthor.handle.toLowerCase() === mainAuthor.handle.toLowerCase()) {
        thread.push(articles[i]);
      } else {
        break;
      }
    }
  }

  const mdBlocks: string[] = [];
  const htmlBlocks: string[] = [];
  const allImages: string[] = [];
  const seenImages = new Set<string>();
  let publishedAt: string | null = null;

  for (const node of thread) {
    if (!publishedAt) {
      const timeEl = node.querySelector('time[datetime]');
      publishedAt = clean(timeEl?.getAttribute('datetime'));
    }

    const textNodes = Array.from(node.querySelectorAll('[data-testid="tweetText"]'));
    for (const tn of textNodes) {
      const { md, html } = serializeXTextNode(tn, pageUrl);
      if (md) mdBlocks.push(md);
      if (html) htmlBlocks.push(`<p>${html}</p>`);
    }

    // 收集推文图片（排除头像 profile_images 与 emoji）
    for (const img of Array.from(node.querySelectorAll('img[src]'))) {
      const raw = absolutize(img.getAttribute('src'), pageUrl);
      if (!raw) continue;
      if (!raw.includes('pbs.twimg.com/media/') && !raw.includes('pbs.twimg.com/card_img/')) {
        continue;
      }
      const upgraded = upgradeImageUrl(raw);
      if (seenImages.has(upgraded)) continue;
      seenImages.add(upgraded);
      allImages.push(upgraded);
      const alt = (img.getAttribute('alt') ?? '').replace(/[\r\n]+/g, ' ').trim();
      mdBlocks.push(`![${alt}](${upgraded})`);
      htmlBlocks.push(`<p><img src="${escapeHtml(upgraded)}" alt="${escapeHtml(alt)}"></p>`);
    }
  }

  if (mdBlocks.length === 0 && allImages.length === 0) {
    return null;
  }

  const firstText = mdBlocks.find((b) => !b.startsWith('![')) ?? '';
  const cleanFirstLine = firstText.split('\n')[0].replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').trim();
  const title =
    (cleanFirstLine.length > 0 ? cleanFirstLine.slice(0, 80) : '') ||
    pageTitle.replace(/\s*\/\s*X$/, '').trim() ||
    'X 推文';
  const markdown = mdBlocks.join('\n\n');
  const html = `<article>${htmlBlocks.join('\n')}</article>`;
  const text = htmlToText(html);
  const author = mainAuthor.display || mainAuthor.handle || null;

  return {
    title,
    author,
    published_at: publishedAt,
    excerpt: clean(text.slice(0, 200)),
    site: 'x.com',
    cover: allImages[0] ?? null,
    markdown,
    html,
    text,
    inlineImages: allImages,
    wordCount: text.length,
  };
}

function parseXAuthor(article: Element): { display: string | null; handle: string | null } {
  const userEl = article.querySelector('[data-testid="User-Name"]');
  if (!userEl) return { display: null, handle: null };
  const text = (userEl.textContent ?? '').replace(/\s+/g, ' ').trim();
  const handleMatch = text.match(/@([A-Za-z0-9_]+)/);
  const handle = handleMatch ? `@${handleMatch[1]}` : null;
  const firstSpan = userEl.querySelector('span')?.textContent?.trim() ?? '';
  const display = firstSpan && firstSpan !== handle ? `${firstSpan}${handle ? ` (${handle})` : ''}` : handle;
  return { display: clean(display), handle };
}

function serializeXTextNode(node: Element, baseUrl: string): { md: string; html: string } {
  let md = '';
  let html = '';
  for (const child of Array.from(node.childNodes)) {
    if (child.nodeType === Node.TEXT_NODE) {
      const value = child.textContent ?? '';
      md += value;
      html += escapeHtml(value);
    } else if (child.nodeType === Node.ELEMENT_NODE) {
      const el = child as Element;
      const tag = el.tagName.toLowerCase();
      if (tag === 'br') {
        md += '\n';
        html += '<br/>';
      } else if (tag === 'a') {
        const rawHref = el.getAttribute('href') ?? '';
        const href = absolutize(rawHref, baseUrl) ?? rawHref;
        const label = (el.textContent ?? '').trim() || href;
        if (href && /^https?:\/\//i.test(href)) {
          md += `[${label}](${href})`;
          html += `<a href="${escapeHtml(href)}">${escapeHtml(label)}</a>`;
        } else {
          md += label;
          html += escapeHtml(label);
        }
      } else if (tag === 'img') {
        const alt = el.getAttribute('alt') ?? '';
        md += alt;
        html += escapeHtml(alt);
      } else {
        const nested = serializeXTextNode(el, baseUrl);
        md += nested.md;
        html += nested.html;
      }
    }
  }
  return { md: md.trim(), html: html.trim() };
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export async function extractArticleFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): Promise<ArticleExtraction> {
  try {
    const normalizedHtml = hydrateLazyImagesInHtml(pageHtml, pageUrl);

    // X / Twitter 优先走专用提取器，避免 Defuddle 在 SPA 推文流上抓残
    const xPost = extractXPostFromHtml(pageUrl, pageTitle, normalizedHtml);
    if (xPost) {
      return { ok: true, article: xPost };
    }

    const { Defuddle } = await import('defuddle/node');
    const originalGetComputedStyle =
      typeof window !== 'undefined' ? window.getComputedStyle : undefined;
    if (typeof window !== 'undefined' && originalGetComputedStyle) {
      window.getComputedStyle = function (
        this: Window,
        element: Element,
        pseudoElement?: string | null,
      ): CSSStyleDeclaration {
        try {
          return originalGetComputedStyle.call(window, element, pseudoElement ?? undefined);
        } catch {
          return null as unknown as CSSStyleDeclaration;
        }
      } as typeof window.getComputedStyle;
    }

    try {
      const result = await Defuddle(normalizedHtml, pageUrl, {
        separateMarkdown: true,
        useAsync: false,
        removeSmallImages: true,
      });

      const html = (result.content ?? '').trim();
      if (!html) {
        return { ok: false, error: '未能提取正文（可能是动态页面或不受支持的页面类型）。' };
      }
      const text = htmlToText(html);
      const markdown = (result.contentMarkdown ?? '').trim() || text;
      const inlineImages = extractInlineImages(html, pageUrl);
      const cover = absolutize(result.image, pageUrl) ?? inlineImages[0] ?? null;
      return {
        ok: true,
        article: {
          title: (result.title || pageTitle || '').trim(),
          author: clean(result.author),
          published_at: clean(result.published),
          excerpt: clean(result.description),
          site: (result.domain || hostnameOf(pageUrl)).trim(),
          cover,
          markdown,
          html,
          text,
          inlineImages,
          wordCount: typeof result.wordCount === 'number' ? result.wordCount : 0,
        },
      };
    } finally {
      if (typeof window !== 'undefined' && originalGetComputedStyle) {
        window.getComputedStyle = originalGetComputedStyle;
      }
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: `正文提取失败：${detail}` };
  }
}

export function htmlToText(html: string): string {
  if (typeof DOMParser === 'undefined') {
    return html
      .replace(/<script[\s\S]*?<\/script>/gi, ' ')
      .replace(/<style[\s\S]*?<\/style>/gi, ' ')
      .replace(/<[^>]+>/g, ' ')
      .replace(/[ \t\u00a0]+/g, ' ')
      .replace(/\n{3,}/g, '\n\n')
      .trim();
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('script, style, noscript').forEach((node) => node.remove());
  const text = doc.body?.textContent ?? '';
  return text
    .replace(/\r\n/g, '\n')
    .replace(/[ \t\u00a0]+/g, ' ')
    .replace(/ *\n */g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function extractInlineImages(html: string, pageUrl: string): string[] {
  const urls: string[] = [];
  const seen = new Set<string>();
  if (typeof DOMParser === 'undefined') {
    const regex = /<img\b[^>]*\b(?:src|data-src|data-actualsrc|data-original)=["']([^"']+)["']/gi;
    let m: RegExpExecArray | null;
    while ((m = regex.exec(html)) !== null) {
      const resolved = absolutize(m[1], pageUrl);
      if (!resolved) continue;
      const upgraded = upgradeImageUrl(resolved);
      if (seen.has(upgraded)) continue;
      seen.add(upgraded);
      urls.push(upgraded);
    }
    return urls;
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const img of Array.from(doc.querySelectorAll('img'))) {
    let resolved = absolutize(img.getAttribute('src'), pageUrl);
    if (!resolved) {
      for (const attr of LAZY_SRC_ATTRS) {
        resolved = absolutize(img.getAttribute(attr), pageUrl);
        if (resolved) break;
      }
    }
    if (!resolved) continue;
    const upgraded = upgradeImageUrl(resolved);
    if (seen.has(upgraded)) continue;
    seen.add(upgraded);
    urls.push(upgraded);
  }
  return urls;
}

function absolutize(raw: string | null | undefined, base: string): string | null {
  if (!raw) return null;
  const value = raw.trim();
  if (!value || /^(data|blob|javascript|about):/i.test(value)) return null;
  try {
    return new URL(value, base).href;
  } catch {
    return null;
  }
}

function hostnameOf(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return '';
  }
}

function clean(value: string | null | undefined): string | null {
  const text = (value ?? '').trim();
  return text.length > 0 ? text : null;
}
