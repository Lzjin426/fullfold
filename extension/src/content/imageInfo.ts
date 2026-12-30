/** 从页面元素提取可保存的高清原图信息（供拖拽 / Alt+右键 / Alt 菜单共用）。 */
import {
  canonicalXStatusUrl,
  isPinterestPinUrl,
  isUnsplashWorkUrl,
} from '../lib/canonicalUrl';
import {
  collectOriginalImageCandidates,
  LAZY_IMAGE_ATTRS,
  linkedOriginalUrl,
  resolveOriginalImageUrl,
} from '../lib/imageResolve';

export interface ExtractedImageInfo {
  url: string;
  /** 原图不可用时按质量顺序继续尝试的候选（仍只允许 http/https）。 */
  fallbackUrls?: string[];
  alt: string;
  caption: string;
  width: number;
  height: number;
  /** 图片所属作品页（X 推文 / Unsplash 作品 / Pinterest pin）；拿不到时缺省。 */
  sourceUrl?: string;
  author?: string;
  publishedAt?: string;
  element: Element;
}

function cleanPageUrlWithoutQuery(raw: string): string {
  try {
    const url = new URL(raw, location.href);
    url.search = '';
    url.hash = '';
    return url.href;
  } catch {
    return '';
  }
}

/** 拖拽 / Alt+右键目标所在作品的最小来源上下文（取不到则不返回，绝不回退站点首页/列表页）。 */
function nearestWorkSource(el: Element): {
  sourceUrl?: string;
  author?: string;
  publishedAt?: string;
} {
  try {
    const host = location.hostname.toLowerCase();
    if (/(?:^|\.)(?:x\.com|twitter\.com)$/i.test(host)) {
      const article = el.closest(
        'article[data-testid="tweet"], [data-testid="tweet"], [role="article"]',
      );
      if (!article) return {};
      const links = Array.from(article.querySelectorAll('a[href*="/status/"]'));
      const timeLink = links.find((anchor) => anchor.querySelector('time[datetime]'));
      const link =
        timeLink ??
        links.find((anchor) =>
          /\/(?:i\/web|[A-Za-z0-9_]{1,20})\/status(?:es)?\/\d+/i.test(
            anchor.getAttribute('href') ?? '',
          ),
        );
      if (!link) return {};
      const rawHref = link.getAttribute('href') ?? '';
      const statusUrl = canonicalXStatusUrl(new URL(rawHref, location.origin).href);
      if (!statusUrl) return {};
      const authorText = (article.querySelector('[data-testid="User-Name"]')?.textContent ?? '')
        .replace(/\s+/g, ' ')
        .trim();
      const handle = statusUrl.match(/x\.com\/([^/]+)\/status/)?.[1] ?? '';
      const author = authorText || (handle ? `@${handle}` : undefined);
      const publishedAt = link.querySelector('time[datetime]')?.getAttribute('datetime') ?? undefined;
      return {
        sourceUrl: statusUrl,
        ...(author ? { author } : {}),
        ...(publishedAt ? { publishedAt } : {}),
      };
    }
    if (/(?:^|\.)unsplash\.com$/i.test(host)) {
      if (isUnsplashWorkUrl(location.href)) {
        const clean = cleanPageUrlWithoutQuery(location.href);
        if (clean) return { sourceUrl: clean };
      }
      const card = el.closest(
        'figure, [data-testid="asset-grid-masonry-figure"], [data-grid-item]',
      );
      const anchor = card?.querySelector(
        'a[href*="/photos/"], a[href*="/premium_photo"], a[href*="/premium_vector"]',
      );
      const raw = anchor?.getAttribute('href');
      if (raw) {
        const clean = cleanPageUrlWithoutQuery(new URL(raw, location.href).href);
        if (clean && isUnsplashWorkUrl(clean)) return { sourceUrl: clean };
      }
      return {};
    }
    if (/(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(host)) {
      if (isPinterestPinUrl(location.href)) {
        const clean = cleanPageUrlWithoutQuery(location.href);
        if (clean) return { sourceUrl: clean };
      }
      const anchor =
        el.closest('a[href*="/pin/"]') ??
        el.closest('[data-testid="pin"], [data-testid="pin-card"], .PinCard, [data-grid-item]')?.querySelector(
          'a[href*="/pin/"]',
        );
      const raw = anchor?.getAttribute('href');
      if (raw) {
        const clean = cleanPageUrlWithoutQuery(new URL(raw, location.href).href);
        if (clean && isPinterestPinUrl(clean)) return { sourceUrl: clean };
      }
      return {};
    }
  } catch {
    // ignore malformed DOM/URL
  }
  return {};
}

function captionOf(element: Element): string {
  const figure = element.closest('figure');
  const node = figure ? figure.querySelector('figcaption') : null;
  return (node?.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 500);
}

/** 从事件目标（图片、图片内子节点或带背景图的元素）解析原图信息。 */
export function extractImageInfo(target: EventTarget | null): ExtractedImageInfo | null {
  const el = target instanceof Element ? target : null;
  if (!el) return null;
  const baseUrl = document.baseURI || location.href;
  const img =
    el instanceof HTMLImageElement
      ? el
      : (el.closest('img') as HTMLImageElement | null) ??
        // 链接包裹图片（<a><img></a>）在部分浏览器会以 <a> 作为 dragstart target。
        (el.querySelector('img') as HTMLImageElement | null);
  if (img) {
    const picture = img.closest('picture');
    const pictureSrcsets = picture
      ? Array.from(picture.querySelectorAll('source')).map((source) => source.getAttribute('srcset'))
      : [];
    const lazySources: string[] = [];
    for (const attr of LAZY_IMAGE_ATTRS) {
      const value = img.getAttribute(attr);
      if (value && value.trim()) lazySources.push(value.trim());
    }
    const candidates = collectOriginalImageCandidates({
      baseUrl,
      currentSrc: img.currentSrc,
      src: img.getAttribute('src'),
      srcset: img.getAttribute('srcset'),
      pictureSrcsets,
      lazySources,
      preferred: linkedOriginalUrl(img, baseUrl),
    });
    const url = candidates[0] ?? '';
    if (!url) return null;
    const rect = img.getBoundingClientRect();
    const width = Math.round(img.naturalWidth || rect.width || 0);
    const height = Math.round(img.naturalHeight || rect.height || 0);
    const work = nearestWorkSource(img);
    return {
      url,
      ...(candidates.length > 1 ? { fallbackUrls: candidates.slice(1) } : {}),
      alt: (img.alt || img.getAttribute('aria-label') || '').trim(),
      caption: captionOf(img),
      width,
      height,
      ...work,
      element: img,
    };
  }
  // 背景图元素：CSS background-image 也允许拖拽/Alt+右键保存。
  const style = getComputedStyle(el);
  const bg = style.backgroundImage || '';
  const match = bg.match(/url\((['"]?)(.*?)\1\)/i);
  if (!match?.[2]) return null;
  const raw = match[2].trim();
  if (!raw) return null;
  const url = resolveOriginalImageUrl(raw, baseUrl);
  if (!url) return null;
  const rect = el.getBoundingClientRect();
  if (rect.width < 24 && rect.height < 24) return null;
  const work = nearestWorkSource(el);
  return {
    url,
    alt: (el.getAttribute('aria-label') || el.getAttribute('title') || '').trim(),
    caption: captionOf(el),
    width: Math.round(rect.width || 0),
    height: Math.round(rect.height || 0),
    ...work,
    element: el,
  };
}
