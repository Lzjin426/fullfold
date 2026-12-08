/**
 * Unsplash 专项适配：
 * - 照片页（含 Modal 弹层）只取 1 张主作品图，屏蔽 Related / 头像 / 广告；
 * - 合集、搜索、作者页按 figure 卡片逐张取作品图并记录摄影师与原页；
 * - 普通图走无裁切参数清洗，保留 ixid；plus.unsplash.com 与含 s= 的签名链接绝不改参数。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import { upgradeImageUrl } from '../imageFetch';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type UnsplashPageKind = 'photo' | 'collection' | 'gallery';

export interface UnsplashItem {
  url: string;
  previewUrl: string;
  author: string | null;
  sourceUrl: string | null;
  alt: string;
}

const PHOTO_PATH_RE = /^\/photos\/[^/]+/;
const PROFILE_IMAGE_RE = /\/profile-|placeholder|avatar/i;

export function unsplashPageKind(url: string): UnsplashPageKind | null {
  try {
    const u = new URL(url);
    if (!/(^|\.)unsplash\.com$/i.test(u.hostname)) return null;
    // 多语言前缀：/zh/s/photos/mountain、/zh/@name 也要识别为图集。
    if (
      /\/s\/photos\//.test(u.pathname) ||
      /^\/t\//.test(u.pathname) ||
      /\/@[^/]+/.test(u.pathname)
    ) {
      return 'gallery';
    }
    if (/\/collections\//.test(u.pathname)) return 'collection';
    // 兼容 /zh/照片/ 一类本地化前缀：只要路径里出现 /photos/<id> 即照片详情。
    if (PHOTO_PATH_RE.test(u.pathname) || /\/photos\/[^/]+/i.test(u.pathname)) return 'photo';
  } catch {
    // ignore
  }
  return null;
}

function isUnsplashImage(raw: string): boolean {
  try {
    const host = new URL(raw).hostname.toLowerCase();
    return host === 'images.unsplash.com' || host === 'plus.unsplash.com';
  } catch {
    return false;
  }
}

/** srcset 里分辨率最高的绝对地址。 */
function largestSrc(img: Element, base: string): string {
  const srcset = img.getAttribute('srcset') ?? '';
  let best = '';
  let bestScore = -1;
  for (const part of srcset.split(',')) {
    const bits = part.trim().split(/\s+/);
    const raw = bits[0];
    if (!raw) continue;
    let url = raw;
    try {
      url = new URL(raw, base).href;
    } catch {
      continue;
    }
    const score = Number((bits[1] || '0').replace(/[^\d.]/g, '')) || 0;
    if (score >= bestScore) {
      best = url;
      bestScore = score;
    }
  }
  const current = img.getAttribute('src') ?? '';
  if (!best && current) {
    try {
      best = new URL(current, base).href;
    } catch {
      best = '';
    }
  }
  return isUnsplashImage(best) ? best : '';
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function authorOf(card: Element): string | null {
  for (const link of Array.from(
    card.querySelectorAll('a[href^="/@"], a[href*="unsplash.com/@"], [data-testid="user-name"]'),
  )) {
    const name = textOf(link);
    if (name) return name;
    const title = (link.getAttribute('title') ?? '').trim();
    if (title) return title;
    const alt = (link.querySelector('img')?.getAttribute('alt') ?? '').trim();
    const match = alt.match(/^Go to (.+?)'s profile$/i);
    if (match) return match[1].trim();
  }
  return null;
}

function sourceUrlOf(card: Element, base: string): string | null {
  const link = card.querySelector('a[href*="/photos/"]') as HTMLAnchorElement | null;
  const raw = link?.getAttribute('href');
  if (!raw) return null;
  try {
    const u = new URL(raw, base);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return null;
  }
}

function previewFor(url: string): string {
  try {
    const u = new URL(url);
    if (u.hostname === 'images.unsplash.com' && !u.searchParams.has('s')) {
      u.searchParams.set('w', '400');
      u.searchParams.set('q', '75');
      u.searchParams.set('fm', 'jpg');
      return u.href;
    }
  } catch {
    // ignore
  }
  return url;
}

function toItem(img: Element, card: Element, base: string): UnsplashItem | null {
  const raw = largestSrc(img, base);
  if (!raw || PROFILE_IMAGE_RE.test(raw)) return null;
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  if ((width && width < 160) || (height && height < 160)) return null;
  const author = authorOf(card);
  const sourceUrl = sourceUrlOf(card, base);
  const alt = (img.getAttribute('alt') ?? '').trim();
  return {
    url: upgradeImageUrl(raw),
    previewUrl: previewFor(upgradeImageUrl(raw)),
    author,
    sourceUrl,
    alt,
  };
}

function renderedArea(img: Element): number {
  const element = img as HTMLImageElement;
  const natural = (element.naturalWidth || 0) * (element.naturalHeight || 0);
  if (natural > 0) return natural;
  const rect = element.getBoundingClientRect?.();
  if (rect && rect.width > 0 && rect.height > 0) return rect.width * rect.height;
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  return width * height;
}

function cleanPageUrl(raw: string): string {
  try {
    const u = new URL(raw);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return raw;
  }
}

function isAdCard(card: Element): boolean {
  if (
    card.closest(
      '[data-testid*="sponsored"], [data-testid*="related"], [class*="sponsored"], a[href*="istockphoto.com"], a[href*="gettyimages"]',
    )
  ) {
    return true;
  }
  return Boolean(card.querySelector('a[href*="istockphoto.com"], a[href*="gettyimages"], [data-testid*="istock"]'));
}

function hasUnsplashImage(root: Element): boolean {
  return Boolean(root.querySelector('img[src*="unsplash.com"], img[srcset*="unsplash.com"]'));
}

function mainScope(doc: Document): Element {
  // Cookie 同意弹层也是 [role=dialog]，必须只认真正含作品图的照片弹层。
  for (const modal of Array.from(
    doc.querySelectorAll('[data-testid="photo-modal"], [role="dialog"]'),
  )) {
    if (hasUnsplashImage(modal)) return modal;
  }
  const route = doc.querySelector('[data-testid="photos-route"]');
  if (route) return route;
  const main = doc.querySelector('main');
  if (main && hasUnsplashImage(main)) return main;
  return doc.body;
}

/** 解析页面上的作品图；照片页最多返回 1 张。 */
export function parseUnsplash(doc: Document, pageUrl: string): {
  kind: UnsplashPageKind;
  items: UnsplashItem[];
  title: string;
  author: string | null;
  description: string;
} | null {
  const kind = unsplashPageKind(pageUrl);
  if (!kind) return null;
  const scope = mainScope(doc);
  if (kind === 'photo') {
    const candidates = Array.from(scope.querySelectorAll('img')).filter((img) => {
      if (
        img.closest(
          'header, nav, a[href^="/@"], [data-testid*="related"], [data-testid*="sponsored"]',
        )
      ) {
        return false;
      }
      if (isAdCard(img)) return false;
      return Boolean(largestSrc(img, pageUrl));
    });
    let best: UnsplashItem | null = null;
    let bestArea = -1;
    for (const img of candidates) {
      const item = toItem(img, scope, pageUrl);
      if (!item) continue;
      const area = renderedArea(img);
      // 严格大于：真实页面常无 width/height 属性，面积同为 0 时保留 DOM 里第一张主图。
      if (area > bestArea) {
        best = item;
        bestArea = area;
      }
    }
    if (!best) return null;
    const ogTitle = doc
      .querySelector('meta[property="og:title"]')
      ?.getAttribute('content')
      ?.trim();
    const title = textOf(scope.querySelector('h1')) || best.alt || ogTitle || doc.title || 'Unsplash 照片';
    // Modal 弹层是 pushState 打开的，og:url 仍是搜索页/首页；照片原页以当前地址为准。
    const canonical = cleanPageUrl(pageUrl);
    const author = best.author ?? authorOf(scope);
    return {
      kind,
      items: [{ ...best, sourceUrl: canonical }],
      title,
      author,
      description: textOf(scope.querySelector('figcaption, [data-testid="photo-description"]')),
    };
  }

  const items: UnsplashItem[] = [];
  const seen = new Set<string>();
  // 真实站点的瀑布流 figure 不在 <main> 内（data-testid=asset-grid-masonry-figure），
  // 合集/搜索页直接扫 body，再用卡片必须带 /photos/ 链接来排除导航与推荐。
  const galleryScope = doc.body;
  for (const card of Array.from(galleryScope.querySelectorAll('figure'))) {
    if (card.closest('header, nav, footer')) continue;
    if (isAdCard(card)) continue;
    if (!card.querySelector('a[href*="/photos/"]')) continue;
    // 卡片里第一张图可能是头像，逐张找第一张真正的作品图。
    let item: UnsplashItem | null = null;
    for (const img of Array.from(card.querySelectorAll('img'))) {
      item = toItem(img, card, pageUrl);
      if (item) break;
    }
    if (!item || seen.has(item.url)) continue;
    seen.add(item.url);
    items.push(item);
  }
  return {
    kind,
    items,
    title: textOf(scope.querySelector('h1')) || doc.title || 'Unsplash',
    author: null,
    description: '',
  };
}

function renderArticle(parsed: NonNullable<ReturnType<typeof parseUnsplash>>, pageUrl: string): ExtractedArticle {
  const lines: string[] = [];
  for (const item of parsed.items) {
    lines.push(`![${item.alt || parsed.title}](${item.url})`, '');
  }
  if (parsed.author) lines.push(`> 摄影师：${parsed.author}`, '');
  if (parsed.description) lines.push(parsed.description, '');
  lines.push(`[在 Unsplash 查看原页](${parsed.items[0]?.sourceUrl ?? pageUrl})`);
  const markdown = lines.join('\n').trim();
  return {
    title: parsed.title,
    author: parsed.author,
    published_at: null,
    excerpt: parsed.description || null,
    site: 'unsplash.com',
    cover: parsed.items[0]?.url ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: parsed.items.map((item) => item.url),
    wordCount: markdown.length,
    sourceUrl: parsed.items[0]?.sourceUrl ?? pageUrl,
  };
}

export const unsplashSiteAdapter: SiteAdapter = {
  id: 'unsplash',
  siteLabel: 'Unsplash',
  matchUrl: (url) => unsplashPageKind(url) !== null,
  probe: (doc, url): SiteProbeResult | null => {
    const parsed = parseUnsplash(doc, url);
    const kind = parsed?.kind ?? unsplashPageKind(url);
    if (!kind) return null;
    if (kind === 'photo') {
      return {
        siteId: 'unsplash',
        siteLabel: 'Unsplash',
        pageKind: 'photo',
        badgeText: '已识别：Unsplash 照片',
        description: '已换取无裁切高清原图，保留摄影师与原页链接。',
        preferredTab: 'images',
        imageCountHint: 1,
      };
    }
    return {
      siteId: 'unsplash',
      siteLabel: 'Unsplash',
      pageKind: kind,
      badgeText: '已识别：Unsplash 图集',
      description: '已过滤头像与推荐杂图，按无裁切原图保存。',
      preferredTab: 'images',
      imageCountHint: parsed?.items.length ?? 0,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const parsed = parseUnsplash(doc, url);
    if (!parsed || parsed.items.length === 0) {
      return { ok: false, error: '没有找到 Unsplash 作品图，请打开具体照片或图集后重试。' };
    }
    return { ok: true, article: renderArticle(parsed, url) };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const parsed = parseUnsplash(doc, url);
    if (!parsed) return null;
    const images: CollectedPageImage[] = parsed.items.map((item) => ({
      url: item.url,
      alt: item.alt,
      caption: item.author ? `摄影师：${item.author}` : '',
      width: 0,
      height: 0,
      author: item.author ?? undefined,
      sourceUrl: item.sourceUrl ?? undefined,
      previewUrl: item.previewUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: parsed.title,
      author: parsed.author,
      sourceUrl: parsed.items[0]?.sourceUrl ?? url,
      images,
    };
  },
};
