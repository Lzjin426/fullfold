import { t, tf } from '../i18n';
/**
 * Pinterest 专项适配：pin 详情页与图板（board）页。
 *
 * - 图片统一升级到 pinimg 的 `/originals/` 原图（236x / 474x / 736x 等尺寸目录替换）；
 * - 视觉库主力来源：图板页按网格顺序收齐全部 pin 图，pin 页取大图与描述；
 * - 原图超过单图 12MB 或未生成时由桥抓取层退回 736x（`pinterestFallbackUrls`），
 *   单图 12MB / 总 36MB 预算不变；
 * - 头像（/avatars/）与 75×75 图标不进清单；输出 Markdown + 可离线打开的快照。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildPinterestSnapshotDocument } from './pinterestSnapshot';
import {
  PINTEREST_CLOSEUP_SELECTOR,
  pinterestCardIsVideo,
  pinterestCloseupElement,
  pinterestHasNewCloseupStructure,
  pinterestPinId,
  pinterestPinIsVideo,
  type PinterestMediaKind,
} from './pinterestMedia';
export { pinterestPinId } from './pinterestMedia';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type PinterestPageKind = 'pin' | 'board' | 'list';

/** 保留路径段：这些不是用户名/图板名，不能当 board 页接管。 */
const RESERVED_SEGMENTS = new Set([
  'pin',
  'ideas',
  'search',
  'explore',
  'settings',
  'business',
  'today',
  'following',
  'categories',
  'topics',
  'resource',
  'login',
  'signup',
  'password',
  'notifications',
  'messages',
  'news',
  'reports',
  'jobs',
  'about',
  'v3',
  'csrf',
  '_',
  '_saved',
  'pins',
  'followers',
]);

export function isPinterestHost(host: string): boolean {
  const value = host.toLowerCase();
  return (
    value === 'pinterest.com' ||
    /(^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/.test(value)
  );
}

export function isPinterestUrl(url: string): boolean {
  try {
    return isPinterestHost(new URL(url).hostname);
  } catch {
    return false;
  }
}

const PINTEREST_FEED_ROOTS = new Set([
  'search',
  'ideas',
  'today',
  'following',
  'categories',
  'topics',
  'explore',
]);

export function pinterestPageKind(url: string): PinterestPageKind | null {
  try {
    const u = new URL(url);
    if (!isPinterestHost(u.hostname)) return null;
    if (/^\/pin\/\d+/.test(u.pathname)) return 'pin';
    const segments = u.pathname.split('/').filter(Boolean);
    if (segments.length === 0) return 'list';
    const first = (segments[0] ?? '').toLowerCase();
    if (PINTEREST_FEED_ROOTS.has(first)) return 'list';
    if (segments.length === 1) {
      // 作者主页 /alice/ 也是作品列表；保留路径（登录/设置等）不接管。
      if (!RESERVED_SEGMENTS.has(first)) return 'list';
      return null;
    }
    if (segments.length === 2) {
      const user = first;
      const board = (segments[1] ?? '').toLowerCase();
      if (!RESERVED_SEGMENTS.has(user) && !RESERVED_SEGMENTS.has(board)) return 'board';
    }
    return null;
  } catch {
    return null;
  }
}

/** 缩略尺寸目录：236x / 474x / 736x / 75x75_RS 等；替换为 originals。 */
const PIN_SIZE_DIR_RE = /^(?:\d+x\d*(?:_RS)?|\d+x)$/i;

export function upgradePinterestImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    if (!/(^|\.)pinimg\.com$/i.test(u.hostname)) return u.href;
    u.protocol = 'https:';
    const parts = u.pathname.split('/');
    if (parts.length >= 3 && PIN_SIZE_DIR_RE.test(parts[1] ?? '')) {
      parts[1] = 'originals';
      u.pathname = parts.join('/');
    }
    return u.href;
  } catch {
    return raw;
  }
}

function isPinterestJunkUrl(raw: string): boolean {
  try {
    const u = new URL(raw);
    if (!/(^|\.)pinimg\.com$/i.test(u.hostname)) return true;
    // 头像（/avatars/）与 75×75 小图（_RS 图标）不是 pin 素材。
    if (/\/avatars?\//i.test(u.pathname)) return true;
    if (/^\/75x75(?:_RS)?\//i.test(u.pathname)) return true;
    return false;
  } catch {
    return true;
  }
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function metaContent(doc: Document, selector: string): string {
  return (doc.querySelector(selector)?.getAttribute('content') ?? '').trim();
}

function absoluteUrl(raw: string, base: string): string {
  const value = raw.trim();
  if (!value) return value;
  if (/^(data:|blob:|javascript:)/i.test(value)) return value;
  try {
    return new URL(value, base).href;
  } catch {
    return value;
  }
}

/** 单张 pin 图的真实地址：src / srcset 首选，升级 originals；垃圾图返回 null。 */
function pinImageUrl(img: Element, base: string): string | null {
  const candidates = [
    img.getAttribute('src'),
    img.getAttribute('data-src'),
  ];
  const srcset = img.getAttribute('srcset');
  if (srcset) {
    for (const part of srcset.split(',')) {
      const url = part.trim().split(/\s+/)[0];
      if (url) candidates.push(url);
    }
  }
  for (const raw of candidates) {
    const value = (raw ?? '').trim();
    if (!value || /^(data:|blob:)/i.test(value)) continue;
    const resolved = absoluteUrl(value, base);
    if (isPinterestJunkUrl(resolved)) continue;
    return upgradePinterestImageUrl(resolved);
  }
  return null;
}

export interface PinterestContent {
  kind: PinterestPageKind;
  /** 作品媒体类型：视频 pin 沿用原有视频/文章类型，不进入图片收原图。 */
  mediaKind: PinterestMediaKind;
  title: string;
  description: string;
  author: string | null;
  authorAvatarUrl?: string | null;
  images: string[];
  pinId: string | null;
}

/** 作者头像：优先创作者区域，再退回头像目录图；绝不进正文配图或下载清单。 */
function pinterestAuthorAvatar(doc: Document, base: string): string | null {
  const pick = (img: Element): string | null => {
    for (const attr of ['src', 'data-src']) {
      const raw = (img.getAttribute(attr) ?? '').trim();
      if (!raw || /^(data:|blob:)/i.test(raw)) continue;
      const resolved = absoluteUrl(raw, base);
      if (!/^https?:/i.test(resolved)) continue;
      try {
        const url = new URL(resolved);
        url.protocol = 'https:';
        return url.href;
      } catch {
        return resolved;
      }
    }
    return null;
  };
  for (const img of Array.from(
    doc.querySelectorAll(
      '[data-testid="creator-avatar"] img, [data-test-id="creator-avatar"] img, [data-testid="creator-profile"] img, [data-test-id="creator-profile"] img, [data-testid="pin-author"] img, [class*="creator"] img[src*="/avatars/"], [class*="creator"] img[src*="/75x75"]',
    ),
  )) {
    const url = pick(img);
    if (url) return url;
  }
  for (const img of Array.from(doc.querySelectorAll('img'))) {
    if (
      img.closest(
        `header, nav, [role="banner"], [data-testid*="header"], [data-test-id*="header"], [data-testid="related-pins"], [data-testid*="related"], ${PINTEREST_CLOSEUP_SELECTOR}`,
      )
    ) {
      continue;
    }
    const raw = img.getAttribute('src') ?? img.getAttribute('data-src') ?? '';
    if (!/\/avatars?\/|75x75/i.test(raw)) continue;
    const url = pick(img);
    if (url) return url;
  }
  return null;
}

/** pin 页：大图 + 描述 + 作者；图板页：网格里的全部 pin 图（按 DOM 顺序）。 */
export function parsePinterestContent(doc: Document, pageUrl: string): PinterestContent | null {
  const kind = pinterestPageKind(pageUrl);
  if (!kind) return null;
  const base = doc.baseURI || pageUrl;
  const images: string[] = [];
  const pushImage = (img: Element): void => {
    const url = pinImageUrl(img, base);
    if (url && !images.includes(url)) images.push(url);
  };
  if (kind === 'pin') {
    // 主图容器优先（含新版 section#closeup-image-container）；只有主容器拿不到时才退回
    // og:image，最后才整页兜底扫描，避免把相关推荐/更多灵感里的无关 pin 收进视觉库。
    const closeup = pinterestCloseupElement(doc, pageUrl);
    if (closeup) {
      const picked = pickPinterestImage(closeup, base);
      if (picked) images.push(picked);
    }
    // 新版页面当前 Pin 容器尚未装载时，不拿 og:image 或整页旧作品/相关推荐顶替。
    if (!closeup && pinterestHasNewCloseupStructure(doc)) {
      return null;
    }
    if (images.length === 0) {
      const og = metaContent(doc, 'meta[property="og:image"]');
      if (og) {
        const resolved = absoluteUrl(og, base);
        if (!isPinterestJunkUrl(resolved)) {
          const upgraded = upgradePinterestImageUrl(resolved);
          if (!images.includes(upgraded)) images.push(upgraded);
        }
      }
    }
    if (images.length === 0) {
      for (const img of Array.from(doc.querySelectorAll('img'))) pushImage(img);
    }
  } else {
    const grid = Array.from(
      doc.querySelectorAll(
        '[data-testid="board-feed"] img, [data-testid="grid"] img, [data-testid="pin"] img, [data-testid="pin-card"] img, .PinCard img',
      ),
    );
    let scope = grid;
    if (scope.length === 0) {
      scope = Array.from(
        doc.querySelectorAll(
          'a[href*="/pin/"] img',
        ),
      ).filter((img) => !img.closest('header, nav, footer, [data-testid*="related" i]'));
    }
    if (scope.length === 0) scope = Array.from(doc.querySelectorAll('img'));
    for (const img of scope) {
      if (isPinterestRelatedImage(img)) continue;
      const card = img.closest(
        '[data-testid="pin"], [data-testid="pin-card"], .PinCard, [data-grid-item]',
      );
      if (card && pinterestCardIsVideo(card)) continue;
      pushImage(img);
    }
  }
  if (images.length === 0) return null;

  const title =
    textOf(doc.querySelector('h1')) ||
    metaContent(doc, 'meta[property="og:title"]') ||
    doc.title.replace(/\s*[-|]\s*Pinterest\s*$/i, '').trim();
  const description =
    textOf(
      doc.querySelector(
        '[data-testid="truncated-description"], [data-testid="pin-closeup-description"], [data-testid="closeup-description"]',
      ),
    ) || metaContent(doc, 'meta[property="og:description"]');
  const author =
    textOf(
      doc.querySelector(
        '[data-testid="creator-profile-name"], [data-testid="creator-profile-link"] span, [data-testid="pin-author"]',
      ),
    ) || null;
  return {
    kind,
    mediaKind: kind === 'pin' && pinterestPinIsVideo(doc, pageUrl) ? 'video' : 'image',
    title: title || description.slice(0, 40) || (kind === 'pin' ? t('Pinterest 图片') : t('Pinterest 图板')),
    description,
    author,
    authorAvatarUrl: pinterestAuthorAvatar(doc, base),
    images,
    pinId: kind === 'pin' ? pinterestPinId(pageUrl) : null,
  };
}

export function cleanPinterestUrl(raw: string): string {
  try {
    const u = new URL(raw);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return raw.split('#')[0]!.split('?')[0]!;
  }
}

function renderPinterest(content: PinterestContent, pageUrl: string): ExtractedArticle {
  const kind = pinterestPageKind(pageUrl);
  const isPin = kind === 'pin' && content.mediaKind !== 'video';
  const parts: string[] = [];
  if (isPin && content.description) parts.push(content.description, '');
  for (const url of content.images) parts.push(`![](${url})`, '');
  const markdown = parts.join('\n').trim();
  return {
    title: content.title,
    author: isPin ? content.author : null,
    ...(isPin && content.authorAvatarUrl ? { authorAvatarUrl: content.authorAvatarUrl } : {}),
    published_at: null,
    excerpt: isPin ? content.description.slice(0, 120) || null : null,
    site: 'pinterest.com',
    cover: content.images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: content.images,
    wordCount: markdown.length,
    // 图板/列表页不是单作品页：禁止写板页来源或板主作者。
    sourceUrl: isPin ? cleanPinterestUrl(pageUrl) : '',
  };
}

export const pinterestSiteAdapter: SiteAdapter = {
  id: 'pinterest',
  siteLabel: 'Pinterest',
  matchUrl: (url) => pinterestPageKind(url) !== null,
  probe: (doc, url): SiteProbeResult | null => {
    const kind = pinterestPageKind(url);
    if (!kind) return null;
    const content = parsePinterestContent(doc, url);
    const mediaKind: PinterestMediaKind =
      kind === 'pin' && pinterestPinIsVideo(doc, url) ? 'video' : 'image';
    if (!content) {
      return {
        siteId: 'pinterest',
        siteLabel: 'Pinterest',
        pageKind: kind,
        mediaKind,
        badgeText: t('已识别：Pinterest'),
        description: t('还没读取到图片，请等待页面加载完成后再剪藏。'),
        preferredTab: 'images',
      };
    }
    return {
      siteId: 'pinterest',
      siteLabel: 'Pinterest',
      pageKind: kind,
      mediaKind,
      badgeText:
        kind === 'pin'
          ? t('已识别：Pinterest 图片')
          : kind === 'list'
            ? tf('已识别：Pinterest 图片列表（{0} 张）', content.images.length)
            : tf('已识别：Pinterest 图板（{0} 张）', content.images.length),
      description:
        kind === 'pin'
          ? t('保存原图与描述；切到「页面图片」可单独收图。')
          : kind === 'list'
            ? t('列表没有唯一目标，进入挑图只保存选中的原图。')
            : t('按图板顺序收齐全部 pin 原图，适合批量入库视觉素材。'),
      preferredTab: 'images',
      imageCountHint: content.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const content = parsePinterestContent(doc, url);
    if (!content) return { ok: false, error: t('没能读取到 Pinterest 图片，请等页面加载完成后再试。') };
    const article = renderPinterest(content, url);
    try {
      attachSiteSnapshot(article, buildPinterestSnapshotDocument(doc, url, content));
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] Pinterest 快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const kind = pinterestPageKind(url);
    if (!kind) return null;
    const content = parsePinterestContent(doc, url);
    if (!content) return null;
    if (kind === 'pin' && content.mediaKind === 'video') {
      return {
        pageUrl: url,
        pageTitle: content.title,
        author: content.author,
        sourceUrl: cleanPinterestUrl(url),
        excerpt: content.description.slice(0, 120) || null,
        images: [],
      };
    }
    let images: CollectedPageImage[];
    if (kind === 'pin') {
      images = content.images.map((imageUrl) => ({
        url: imageUrl,
        alt: content.title,
        caption: content.description,
        width: 0,
        height: 0,
        author: content.author ?? undefined,
        sourceUrl: cleanPinterestUrl(url),
        previewUrl: imageUrl,
      }));
    } else {
      // 图板页逐卡解析，保留每张作品自己的标题、作者、原 pin 链接；视频卡不混入图片收图。
      const cards = Array.from(
        doc.querySelectorAll(
          '[data-testid="pin"], [data-testid="pin-card"], .PinCard, [data-grid-item]',
        ),
      );
      const seen = new Set<string>();
      const fromCards: CollectedPageImage[] = [];
      for (const card of cards) {
        if (pinterestCardIsVideo(card)) continue;
        const candidate = parsePinterestCard(card, url);
        if (!candidate || seen.has(candidate.image)) continue;
        seen.add(candidate.image);
        fromCards.push({
          url: candidate.image,
          alt: candidate.title || candidate.alt || content.title,
          caption: candidate.description,
          width: 0,
          height: 0,
          ...(candidate.author ? { author: candidate.author } : {}),
          ...(candidate.sourceUrl ? { sourceUrl: candidate.sourceUrl } : {}),
          previewUrl: candidate.image,
        });
      }
      // 卡片选择器未命中时绝不把图板页/板主当成每张 pin 的来源和作者：
      // 仅保留图片，来源与作者留空（后续保存会明确提示缺少作品原页）。
      images =
        fromCards.length > 0
          ? fromCards
          : content.images
              .filter((imageUrl) => !seen.has(imageUrl))
              .map((imageUrl) => ({
                url: imageUrl,
                alt: content.title,
                caption: '',
                width: 0,
                height: 0,
                previewUrl: imageUrl,
              }));
    }
    return {
      pageUrl: url,
      pageTitle: content.title,
      ...(kind === 'pin' && content.author ? { author: content.author } : {}),
      ...(kind === 'pin' ? { sourceUrl: cleanPinterestUrl(url) } : {}),
      ...(kind === 'pin' ? { excerpt: content.description.slice(0, 120) || null } : {}),
      images,
    };
  },
};

/* ------------------------------------------------------------------ */
/* 页内一键收原图（单张 pin，严禁整板批量）                              */
/* ------------------------------------------------------------------ */

export interface PinterestPinCandidate {
  image: string;
  /** 该 pin 自己的作品页；卡片未识别到 pin 链接时为 null（绝不回退板页/列表页）。 */
  sourceUrl: string | null;
  title: string;
  description: string;
  author: string | null;
  alt: string;
}

interface PinterestImageCandidate {
  url: string;
  score: number;
  order: number;
}

function pinterestImageScore(raw: string, upgraded: string, descriptor = ''): number {
  let score = 100;
  if (/\/originals\//i.test(raw) || /\/originals\//i.test(upgraded)) score = 1_000_000;
  else {
    const match = raw.match(/\/(\d+)x(?:_RS)?\//i);
    if (match?.[1]) score = Number.parseInt(match[1], 10) || 100;
  }
  const width = descriptor.match(/(\d+)w/i);
  const density = descriptor.match(/([\d.]+)x/i);
  if (width?.[1]) score += Number.parseInt(width[1], 10);
  else if (density?.[1]) score += Math.round(Number.parseFloat(density[1]) * 1000);
  return score;
}

function isPinterestRelatedImage(img: Element): boolean {
  return Boolean(
    img.closest(
      '[data-testid="related-pins"], [data-testid*="related" i], [data-testid*="recommend" i], [data-testid*="sponsored" i], [data-testid*="promoted" i], [class*="related" i], [class*="sponsored" i], header, nav, footer',
    ),
  );
}

function collectPinterestImageCandidates(root: ParentNode, base: string): PinterestImageCandidate[] {
  const out: PinterestImageCandidate[] = [];
  let order = 0;
  const push = (raw: string | null | undefined, descriptor = ''): void => {
    const value = (raw ?? '').trim();
    if (!value || /^(data:|blob:|javascript:)/i.test(value)) return;
    const resolved = absoluteUrl(value, base);
    if (!/^https?:/i.test(resolved)) return;
    if (isPinterestJunkUrl(resolved)) return;
    const upgraded = upgradePinterestImageUrl(resolved);
    out.push({
      url: upgraded,
      score: pinterestImageScore(resolved, upgraded, descriptor),
      order: order++,
    });
  };
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (isPinterestRelatedImage(img)) continue;
    for (const attr of ['src', 'data-src', 'data-original', 'data-lazy-src']) {
      push(img.getAttribute(attr));
    }
    for (const attr of ['srcset', 'data-srcset']) {
      const srcset = img.getAttribute(attr);
      if (!srcset) continue;
      for (const part of srcset.split(',')) {
        const pieces = part.trim().split(/\s+/);
        if (pieces[0]) push(pieces[0], pieces[1] ?? '');
      }
    }
  }
  for (const source of Array.from(root.querySelectorAll('source[srcset], source[data-srcset]'))) {
    if (isPinterestRelatedImage(source)) continue;
    const srcset = source.getAttribute('srcset') ?? source.getAttribute('data-srcset') ?? '';
    for (const part of srcset.split(',')) {
      const pieces = part.trim().split(/\s+/);
      if (pieces[0]) push(pieces[0], pieces[1] ?? '');
    }
  }
  return out;
}

/** 在候选里挑最高清原图：显式 /originals/ 优先，其次按尺寸目录/srcset 描述符，最后按 DOM 顺序。 */
function pickPinterestImage(root: ParentNode, base: string): string | null {
  const candidates = collectPinterestImageCandidates(root, base);
  if (candidates.length === 0) return null;
  candidates.sort((a, b) => b.score - a.score || a.order - b.order);
  return candidates[0]!.url;
}

function pinterestPinLink(root: Element, base: string): string | null {
  const anchor = root.matches('a[href*="/pin/"]')
    ? root
    : root.querySelector('a[href*="/pin/"]');
  const raw = anchor?.getAttribute('href') ?? '';
  if (raw) {
    const resolved = absoluteUrl(raw, base);
    if (/^https?:\/\//i.test(resolved) && /\/pin\/\d+/i.test(resolved)) {
      return cleanPinterestUrl(resolved);
    }
  }
  const holder = root.matches('[data-pin-id]') ? root : root.querySelector('[data-pin-id]');
  const pinId = holder?.getAttribute('data-pin-id')?.trim();
  if (pinId && /^\d+$/.test(pinId)) return `https://www.pinterest.com/pin/${pinId}/`;
  return null;
}

function pinterestCardText(root: Element, selectors: string[]): string {
  for (const selector of selectors) {
    for (const el of Array.from(root.querySelectorAll(selector))) {
      if (isPinterestRelatedImage(el)) continue;
      const value = textOf(el);
      if (value) return value;
    }
  }
  return '';
}

/** 单张卡片（列表 / 图板 / 首页）解析：只读传入的那张卡片节点。 */
export function parsePinterestCard(card: Element, pageUrl: string): PinterestPinCandidate | null {
  if (pinterestCardIsVideo(card)) return null;
  if (
    card.closest(
      '[data-testid="related-pins"], [data-testid*="related" i], [data-testid*="recommend" i], [data-testid*="sponsored" i], [data-testid*="promoted" i], [class*="sponsored" i], [class*="promoted" i], [aria-label*="sponsored" i], [aria-label*="promoted" i]',
    )
  ) {
    return null;
  }
  // 相对 pin 链接与图片一律按来源页地址补全，不能落到 jsdom/空白文档的 baseURI。
  const base = pageUrl || 'https://www.pinterest.com/';
  const image = pickPinterestImage(card, base);
  if (!image) return null;
  const sourceUrl = pinterestPinLink(card, base);
  const firstImg = Array.from(card.querySelectorAll('img')).find((img) => !isPinterestRelatedImage(img));
  const alt = (firstImg?.getAttribute('alt') ?? '').trim();
  const title =
    pinterestCardText(card, [
      '[data-testid="pin-title"]',
      '.pin-title',
      '[data-testid*="title" i]',
      '[aria-label]',
    ]) || alt;
  const description = pinterestCardText(card, [
    '[data-testid="pin-description"]',
    '[data-testid*="description" i]',
    '.pin-description',
    '.richPinDescription',
  ]);
  // 卡片没有独立 pin 链接时不读取作者，避免把图板板主当成每张作品作者。
  const author = sourceUrl
    ? pinterestCardText(card, [
        '[data-testid="creator-profile-name"]',
        '[data-testid="pin-author"]',
        '.creator',
        '[class*="creator" i]',
      ]).replace(/^@+/, '') || null
    : null;
  return {
    image,
    sourceUrl,
    title: title || t('Pinterest 图片'),
    description,
    author,
    alt,
  };
}

/** pin 详情页：只读主图容器，排除相关推荐与头像。 */
export function parsePinterestPinDetail(doc: Document, pageUrl: string): PinterestPinCandidate | null {
  if (pinterestPinIsVideo(doc, pageUrl)) return null;
  const base = doc.baseURI && doc.baseURI !== 'about:blank' ? doc.baseURI : pageUrl;
  const closeup = pinterestCloseupElement(doc, pageUrl);
  if (!closeup && pinterestHasNewCloseupStructure(doc)) return null;
  const scope = closeup ?? doc.querySelector('main') ?? doc;
  let image = pickPinterestImage(scope, base);
  if (!image) {
    const og = metaContent(doc, 'meta[property="og:image"]');
    if (og) {
      const resolved = absoluteUrl(og, base);
      if (!isPinterestJunkUrl(resolved)) image = upgradePinterestImageUrl(resolved);
    }
  }
  if (!image) return null;
  const title =
    textOf(doc.querySelector('h1')) ||
    metaContent(doc, 'meta[property="og:title"]') ||
    doc.title.replace(/\s*[-|]\s*Pinterest\s*$/i, '').trim() ||
    t('Pinterest 图片');
  const description =
    textOf(
      doc.querySelector(
        '[data-testid="truncated-description"], [data-testid="pin-closeup-description"], [data-testid="closeup-description"], [data-testid*="description" i]',
      ),
    ) || metaContent(doc, 'meta[property="og:description"]');
  const author =
    textOf(
      doc.querySelector(
        '[data-testid="creator-profile-name"], [data-testid="creator-profile-link"] span, [data-testid="pin-author"]',
      ),
    ).replace(/^@+/, '') || null;
  const firstImg = scope.querySelector('img');
  const alt = (firstImg?.getAttribute('alt') ?? '').trim();
  return {
    image,
    sourceUrl: cleanPinterestUrl(pageUrl),
    title,
    description,
    author,
    alt,
  };
}

/** 把单张 pin 候选组装成标准文章条目：原图 + 来源链接 + 单图元数据。 */
export function buildPinterestPinArticle(candidate: PinterestPinCandidate): ExtractedArticle {
  const title = candidate.title || candidate.alt || t('Pinterest 图片');
  const lines: string[] = [];
  if (candidate.description) lines.push(candidate.description, '');
  lines.push(`![${candidate.alt || title}](${candidate.image})`, '');
  if (candidate.author) lines.push(tf('作者：{0}', candidate.author), '');
  if (candidate.sourceUrl) lines.push(tf('[在 Pinterest 查看原图]({0})', candidate.sourceUrl));
  const markdown = lines.join('\n').replace(/\n{3,}/g, '\n\n').trim();
  return {
    title,
    author: candidate.author,
    published_at: null,
    excerpt: candidate.description.slice(0, 120) || null,
    site: 'pinterest.com',
    cover: candidate.image,
    markdown,
    html: '',
    text: markdown,
    inlineImages: [candidate.image],
    wordCount: markdown.length,
    ...(candidate.sourceUrl ? { sourceUrl: candidate.sourceUrl } : {}),
    imageMeta: {
      [candidate.image]: {
        ...(candidate.sourceUrl ? { sourceUrl: candidate.sourceUrl } : {}),
        ...(candidate.author ? { author: candidate.author } : {}),
      },
    },
  };
}
