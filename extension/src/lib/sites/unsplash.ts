import { t, tf } from '../i18n';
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

/** 照片页里的拍摄参数；字段形态与桌面端 EXIF 摘要一致。 */
export interface UnsplashExif {
  camera: string | null;
  lens: string | null;
  aperture: string | null;
  shutter: string | null;
  iso: number | null;
  focal: string | null;
}

const PHOTO_PATH_RE = /^\/photos\/[^/]+/;
const PROFILE_IMAGE_RE = /\/profile-|placeholder|avatar/i;
/// 照片页 Related 瀑布流/推荐位：即使没有 masonry 标记也不能当主图。
const RELATED_PHOTO_SELECTOR =
  '[data-testid="asset-grid-masonry-figure"], [data-testid="asset-grid-masonry-img"], [data-masonryposition], [data-testid*="related"], [data-testid*="sponsored"]';
const PHOTO_TOKEN_RE = /photo-[A-Za-z0-9]+-[A-Za-z0-9]+/;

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

/** 照片页路径最后一段里的作品 ID（slug-9P5xjNzkoGU 或裸 ID）。 */
function photoIdFromPage(url: string): string | null {
  try {
    const segs = new URL(url).pathname.split('/').filter(Boolean);
    const ix = segs.lastIndexOf('photos');
    if (ix < 0 || !segs[ix + 1]) return null;
    const seg = decodeURIComponent(segs[ix + 1]);
    const tail = seg.match(/-([A-Za-z0-9_-]{11})$/);
    return tail ? tail[1] : seg;
  } catch {
    return null;
  }
}

/** 当前照片页与 JSON-LD 指向的是否同一张作品（Modal 复用底页旧 JSON-LD 时必须排除）。 */
function samePhotoPage(pageUrl: string, candidate: string): boolean {
  const a = photoIdFromPage(pageUrl);
  const b = photoIdFromPage(candidate);
  if (a && b && a === b) return true;
  try {
    const pa = new URL(pageUrl).pathname.replace(/\/+$/, '');
    const pb = new URL(candidate).pathname.replace(/\/+$/, '');
    return pa === pb || pa.endsWith(pb) || pb.endsWith(pa);
  } catch {
    return false;
  }
}

function photoToken(url: string): string | null {
  return url.match(PHOTO_TOKEN_RE)?.[0] ?? null;
}

interface PhotoJsonLd {
  contentUrl: string | null;
  author: string | null;
}

/** 从页面 JSON-LD 的 ImageObject 取主图与摄影师；只认属于当前照片页的那一份。 */
function photoJsonLd(doc: Document, pageUrl: string): PhotoJsonLd | null {
  const nameOf = (value: unknown): string => {
    if (typeof value === 'string') return value.trim();
    if (value && typeof value === 'object') {
      const name = (value as Record<string, unknown>).name;
      if (typeof name === 'string') return name.trim();
    }
    return '';
  };
  for (const node of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    let data: unknown;
    try {
      data = JSON.parse(node.textContent ?? '');
    } catch {
      continue;
    }
    const roots: unknown[] = Array.isArray(data) ? data : [data];
    for (const root of roots) {
      const graph = (root as Record<string, unknown> | null)?.['@graph'];
      const entries: unknown[] = Array.isArray(graph) ? graph : [root];
      for (const entry of entries) {
        if (!entry || typeof entry !== 'object') continue;
        const obj = entry as Record<string, unknown>;
        if (obj['@type'] !== 'ImageObject') continue;
        const license = typeof obj.acquireLicensePage === 'string' ? obj.acquireLicensePage : '';
        const page = typeof obj.url === 'string' ? obj.url : '';
        // 有归属页就严格比对；Modal 里残留底页 JSON-LD 时直接丢弃。
        if (license && !samePhotoPage(pageUrl, license)) continue;
        if (!license && page && /\/photos\//.test(page) && !samePhotoPage(pageUrl, page)) continue;
        return {
          contentUrl: typeof obj.contentUrl === 'string' ? obj.contentUrl : null,
          author: nameOf(obj.author) || nameOf(obj.creator) || null,
        };
      }
    }
  }
  return null;
}

/** 主图所在 scope 的 header：作者名优先于 @handle，最后才看头像 alt。 */
function photoAuthorFromScope(scope: Element): string | null {
  const header = scope.querySelector('header');
  if (!header) return null;
  const named = header.querySelector('[data-testid="user-name"]');
  const namedText = textOf(named);
  if (namedText) return namedText;
  const links = Array.from(
    header.querySelectorAll('a[href^="/@"], a[href*="unsplash.com/@"]'),
  );
  for (const link of links) {
    const href = link.getAttribute('href') ?? '';
    const handle = (href.match(/\/@([^/?#]+)/)?.[1] ?? '').toLowerCase();
    const name = textOf(link);
    if (!name) continue;
    // 次级 @handle 与作者名同名时跳过，别把 handle 当摄影师姓名。
    if (handle && name.toLowerCase().replace(/^@/, '') === handle) continue;
    return name;
  }
  for (const img of Array.from(header.querySelectorAll('img[alt]'))) {
    const match = (img.getAttribute('alt') ?? '').match(/^Go to (.+?)'s profile$/i);
    if (match) return match[1].trim();
  }
  return null;
}

/** 非 Modal 兜底：og/twitter 标题里的 "Photo by X on Unsplash"。 */
function photoAuthorFromMeta(doc: Document): string | null {
  for (const sel of ['meta[property="og:title"]', 'meta[name="twitter:title"]']) {
    const value = doc.querySelector(sel)?.getAttribute('content')?.trim() ?? '';
    const match = value.match(/^Photo by (.+?) on Unsplash$/i);
    if (match) return match[1].trim();
  }
  return null;
}

/** 把页面内联状态里的 `exif` 对象（字段值为字符串）转成可展示的拍摄参数。 */
interface RawPhotoExif {
  make: string | null;
  model: string | null;
  exposureTime: string | null;
  aperture: string | null;
  focalLength: string | null;
  iso: number | null;
}

function unescapeJsonish(value: string): string {
  return value
    .replace(/\\"/g, '"')
    .replace(/\\\//g, '/')
    .replace(/\\\\/g, '\\')
    .trim();
}

function exifString(body: string, key: string): string | null {
  const match = body.match(new RegExp(`"${key}"\\s*:\\s*"((?:[^"\\\\]|\\\\.)*)"`));
  if (!match) return null;
  const text = unescapeJsonish(match[1]);
  return text && text.toLowerCase() !== 'null' ? text : null;
}

function exifNumber(body: string, key: string): number | null {
  const match = body.match(new RegExp(`"${key}"\\s*:\\s*(\\d+)`));
  return match ? Number(match[1]) : null;
}

function rawExifFromBody(body: string): RawPhotoExif {
  return {
    make: exifString(body, 'make'),
    model: exifString(body, 'model'),
    exposureTime: exifString(body, 'exposure_time'),
    aperture: exifString(body, 'aperture'),
    focalLength: exifString(body, 'focal_length'),
    iso: exifNumber(body, 'iso'),
  };
}

/**
 * 从页面内联状态（Next/RSC 里序列化的照片 JSON）读取当前照片的 exif。
 * Unsplash 把器材信息放在 `\"exif\":{\"make\":…}` 这类转义 JSON 里；
 * 相关推荐的照片对象可能带各自的 exif，用当前照片 ID 就近匹配主照片。
 */
function photoExifFromScripts(doc: Document, pageUrl: string): RawPhotoExif | null {
  const pageId = photoIdFromPage(pageUrl);
  let fallback: RawPhotoExif | null = null;
  for (const script of Array.from(doc.querySelectorAll('script'))) {
    const text = script.textContent ?? '';
    if (!text.includes('exif')) continue;
    const normalized = text.replace(/\\"/g, '"');
    const re = /"exif"\s*:\s*\{([^}]*)\}/g;
    let match: RegExpExecArray | null;
    while ((match = re.exec(normalized))) {
      const raw = rawExifFromBody(match[1]);
      const any = raw.make || raw.model || raw.exposureTime || raw.aperture || raw.focalLength || raw.iso;
      if (!any) continue;
      if (pageId) {
        const context = normalized.slice(Math.max(0, match.index - 20000), match.index);
        if (context.includes(pageId)) return raw;
      }
      fallback ??= raw;
    }
  }
  return fallback;
}

/** 照片详情里的相机行（图标 `<desc>Camera</desc>` 后的文字）作为兜底。 */
function photoCameraFromDom(scope: Element): string | null {
  for (const desc of Array.from(scope.querySelectorAll('desc'))) {
    if ((desc.textContent ?? '').trim().toLowerCase() !== 'camera') continue;
    const container = desc.closest('[class*="individualDetail"]') ?? desc.parentElement;
    // textContent 会带上 SVG 里的 `<desc>Camera</desc>` 无障碍文本，去掉后再用。
    const text = (container?.textContent ?? '')
      .replace(/\s+/g, ' ')
      .trim()
      .replace(/^camera\s+/i, '');
    if (text && text.length <= 80) return text;
  }
  return null;
}

function trimShot(value: string): string {
  return value.replace(/\.0+$/, '').trim();
}

function formatAperture(value: string | null): string | null {
  if (!value) return null;
  const text = value.trim();
  if (!text || text.toLowerCase() === 'null') return null;
  return text.toLowerCase().startsWith('f/') ? text : `f/${trimShot(text.replace(/^f\//i, ''))}`;
}

function formatShutter(value: string | null): string | null {
  if (!value) return null;
  const text = value.trim();
  if (!text) return null;
  if (text.includes('/')) return `${text.replace(/\s+/g, '')} s`;
  const seconds = Number(text);
  if (!Number.isFinite(seconds) || seconds <= 0) return text.endsWith('s') ? text : `${text} s`;
  if (seconds >= 1) return `${trimShot(String(seconds))} s`;
  return `1/${Math.round(1 / seconds)} s`;
}

function formatFocal(value: string | null): string | null {
  if (!value) return null;
  const text = value.trim();
  if (!text) return null;
  if (/mm$/i.test(text)) return text;
  return `${trimShot(text)} mm`;
}

function cameraFromMakeModel(make: string | null, model: string | null): string | null {
  const m = make?.trim() ?? '';
  const d = model?.trim() ?? '';
  if (!m) return d || null;
  if (!d) return m;
  if (d.toLowerCase().startsWith(m.toLowerCase())) return d;
  return `${m} ${d}`;
}

/** 照片页拍摄参数：优先内联状态，相机型号再回退详情行；全空时返回 null。 */
export function parseUnsplashExif(
  doc: Document,
  pageUrl: string,
  scope: Element,
): UnsplashExif | null {
  if (unsplashPageKind(pageUrl) !== 'photo') return null;
  const raw = photoExifFromScripts(doc, pageUrl);
  const camera = cameraFromMakeModel(raw?.make ?? null, raw?.model ?? null) ?? photoCameraFromDom(scope);
  const exif: UnsplashExif = {
    camera,
    lens: null,
    aperture: formatAperture(raw?.aperture ?? null),
    shutter: formatShutter(raw?.exposureTime ?? null),
    iso: raw?.iso ?? null,
    focal: formatFocal(raw?.focalLength ?? null),
  };
  return Object.values(exif).some((value) => value !== null && value !== '')
    ? exif
    : null;
}

/** 是否处于 Related 区域或指向其它照片页的链接里（含无 masonry 标记的推荐位）。 */
function isRelatedPhotoImage(img: Element, pageUrl: string): boolean {  if (img.closest(RELATED_PHOTO_SELECTOR)) return true;
  const link = img.closest('a[href*="/photos/"]');
  if (!link) return false;
  try {
    return !samePhotoPage(pageUrl, new URL(link.getAttribute('href') ?? '', pageUrl).href);
  } catch {
    return true;
  }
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

function authorAvatarFromScope(scope: Element, base: string): string | null {
  for (const img of Array.from(
    scope.querySelectorAll('a[href^="/@"] img, header img, img[src*="/profile-"]'),
  )) {
    const raw = (img.getAttribute('src') ?? '').trim();
    if (!raw || !/profile-|\/avatar/i.test(raw)) continue;
    try {
      const url = new URL(raw, base);
      if (url.protocol !== 'http:' && url.protocol !== 'https:') continue;
      return url.href;
    } catch {
      // ignore
    }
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

function toItem(
  img: Element,
  card: Element,
  base: string,
  authorOverride?: string | null,
): UnsplashItem | null {
  const raw = largestSrc(img, base);
  if (!raw || PROFILE_IMAGE_RE.test(raw)) return null;
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  if ((width && width < 160) || (height && height < 160)) return null;
  const author = authorOverride ?? authorOf(card);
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

/**
 * 瀑布流卡片单张作品提取（页内一键收图复用与图集整页提取同一套过滤/升级规则）：
 * 只要图中带作品页链接且不是广告/头像，就返回该卡片的无裁切原图、摄影师与原页。
 */
export function parseUnsplashCard(card: Element, pageUrl: string): UnsplashItem | null {
  if (card.closest('header, nav, footer')) return null;
  if (isAdCard(card)) return null;
  if (!card.querySelector('a[href*="/photos/"]')) return null;
  for (const img of Array.from(card.querySelectorAll('img'))) {
    const item = toItem(img, card, pageUrl);
    if (item) return item;
  }
  return null;
}

/** 解析页面上的作品图；照片页最多返回 1 张。 */
export function parseUnsplash(doc: Document, pageUrl: string): {
  kind: UnsplashPageKind;
  items: UnsplashItem[];
  title: string;
  author: string | null;
  authorAvatarUrl: string | null;
  description: string;
  exif: UnsplashExif | null;
} | null {
  const kind = unsplashPageKind(pageUrl);
  if (!kind) return null;
  const scope = mainScope(doc);
  if (kind === 'photo') {
    const ld = photoJsonLd(doc, pageUrl);
    const author =
      ld?.author ?? photoAuthorFromScope(scope) ?? photoAuthorFromMeta(doc);
    const candidates = Array.from(scope.querySelectorAll('img')).filter((img) => {
      if (img.closest('header, nav, a[href^="/@"]')) return false;
      if (isRelatedPhotoImage(img, pageUrl)) return false;
      if (isAdCard(img)) return false;
      return Boolean(largestSrc(img, pageUrl));
    });
    const ldToken = ld?.contentUrl ? photoToken(ld.contentUrl) : null;
    let best: UnsplashItem | null = null;
    let bestArea = -1;
    for (const img of candidates) {
      const raw = largestSrc(img, pageUrl);
      // JSON-LD 明确给出主图地址时，优先认同一张作品（拼接参数不同也认）。
      if (ldToken && raw && photoToken(raw) === ldToken) {
        const matched = toItem(img, scope, pageUrl, author);
        if (matched) {
          best = matched;
          break;
        }
      }
      const item = toItem(img, scope, pageUrl, author);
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
    const title = textOf(scope.querySelector('h1')) || best.alt || ogTitle || doc.title || t('Unsplash 照片');
    // Modal 弹层是 pushState 打开的，og:url 仍是搜索页/首页；照片原页以当前地址为准。
    const canonical = cleanPageUrl(pageUrl);
    // JSON-LD/header/og 都没有时退回主图卡片里的作者，三者对空值都不占位。
    const resolvedAuthor = author ?? best.author;
    return {
      kind,
      items: [{ ...best, author: resolvedAuthor, sourceUrl: canonical }],
      title,
      author: resolvedAuthor,
      authorAvatarUrl: authorAvatarFromScope(scope, pageUrl),
      description: textOf(scope.querySelector('figcaption, [data-testid="photo-description"]')),
      exif: parseUnsplashExif(doc, pageUrl, scope),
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
    authorAvatarUrl: null,
    description: '',
    exif: null,
  };
}

function renderArticle(parsed: NonNullable<ReturnType<typeof parseUnsplash>>, pageUrl: string): ExtractedArticle {
  const lines: string[] = [];
  for (const item of parsed.items) {
    lines.push(`![${item.alt || parsed.title}](${item.url})`, '');
  }
  if (parsed.author) lines.push(tf('> 摄影师：{0}', parsed.author), '');
  if (parsed.description) lines.push(parsed.description, '');
  lines.push(tf('[在 Unsplash 查看原页]({0})', parsed.items[0]?.sourceUrl ?? pageUrl));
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
    ...(parsed.authorAvatarUrl ? { authorAvatarUrl: parsed.authorAvatarUrl } : {}),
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
        badgeText: t('已识别：Unsplash 照片'),
        description: t('已换取无裁切高清原图，保留摄影师与原页链接。'),
        preferredTab: 'images',
        imageCountHint: 1,
      };
    }
    return {
      siteId: 'unsplash',
      siteLabel: 'Unsplash',
      pageKind: kind,
      badgeText: t('已识别：Unsplash 图集'),
      description: t('已过滤头像与推荐杂图，按无裁切原图保存。'),
      preferredTab: 'images',
      imageCountHint: parsed?.items.length ?? 0,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const parsed = parseUnsplash(doc, url);
    if (!parsed || parsed.items.length === 0) {
      return { ok: false, error: t('没有找到 Unsplash 作品图，请打开具体照片或图集后重试。') };
    }
    return { ok: true, article: renderArticle(parsed, url) };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const parsed = parseUnsplash(doc, url);
    if (!parsed) return null;
    const images: CollectedPageImage[] = parsed.items.map((item) => ({
      url: item.url,
      alt: item.alt,
      caption: item.author ? tf('摄影师：{0}', item.author) : '',
      width: 0,
      height: 0,
      author: item.author ?? undefined,
      sourceUrl: item.sourceUrl ?? undefined,
      previewUrl: item.previewUrl,
      // 照片页主图的拍摄参数（Unsplash 原图多为剥离 EXIF 的压缩图）。
      ...(parsed.kind === 'photo' && parsed.exif ? { exif: parsed.exif } : {}),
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
