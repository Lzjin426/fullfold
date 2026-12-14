/**
 * 微博专项适配：weibo.com 与 m.weibo.cn 的单条微博详情页。
 *
 * - 图集统一升级到 sinaimg 的 `orj` 原图（缩略 / mw690 / orj360 等尺寸段都会替换）；
 * - 头像（tvax/tvx 主机与 crop 头像路径）与表情不进正文与下载清单；
 * - 视频帖保留文字和独立配图，播放器交由视频附件处理；
 * - 输出标准 Markdown + 可离线打开的主帖快照，评论区与推荐流永不读取。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildWeiboSnapshotDocument } from './weiboSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type WeiboPageKind = 'post' | 'video';

export function isWeiboUrl(url: string): boolean {
  try {
    return /(^|\.)(weibo\.com|weibo\.cn)$/i.test(new URL(url).hostname);
  } catch {
    return false;
  }
}

/** 只接管单条微博详情页：首页流、个人主页与话题页回退通用提取。 */
export function weiboDetailUrl(url: string): boolean {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 'm.weibo.cn') return /^\/(?:detail|status)\/\w+/.test(u.pathname);
    if (host === 'weibo.com' || host === 'www.weibo.com') {
      return /^\/detail\/\w+/.test(u.pathname) || /^\/\d+\/[0-9A-Za-z]+/.test(u.pathname);
    }
  } catch {
    // ignore
  }
  return false;
}

export function weiboStatusId(url: string): string | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 'm.weibo.cn') {
      const match = u.pathname.match(/^\/(?:detail|status)\/(\w+)/);
      return match ? match[1] ?? null : null;
    }
    const detail = u.pathname.match(/^\/detail\/(\w+)/);
    if (detail) return detail[1] ?? null;
    const bid = u.pathname.match(/^\/\d+\/([0-9A-Za-z]+)/);
    return bid ? bid[1] ?? null : null;
  } catch {
    return null;
  }
}

/** 微博图床尺寸段：命中这些 token 时替换为 `orj` 原图。 */
const WEIBO_SIZE_TOKEN_RE =
  /^(?:thumb(?:nail)?|square|small|bmiddle|mw\d{2,4}|orj\d{2,4}|waps?\d{3}|crop\.[\d.]+(?:\.\d+)?)$/i;

export function isWeiboImageHost(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl);
    return /(^|\.)sinaimg\.cn$/i.test(u.hostname);
  } catch {
    return false;
  }
}

/** 头像主机（tva1/tvax1 等）与 crop 头像路径：不是正文图集。 */
export function isWeiboAvatarUrl(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl);
    if (!/(^|\.)sinaimg\.cn$/i.test(u.hostname)) return false;
    if (/^tv[ax]*\d?\./i.test(u.hostname) || /^tvx\d*\./i.test(u.hostname)) return true;
    return /\/crop\.[\d.]+(?:\.\d+)?\//i.test(u.pathname);
  } catch {
    return false;
  }
}

/**
 * 微博图床升级：`/thumbnail/` `/orj360/` `/mw690/` 等尺寸段统一换成 `/orj/` 原图；
 * `large` / `original` 本身就是原图，保持不动。
 */
export function upgradeWeiboImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    if (!/(^|\.)sinaimg\.cn$/i.test(u.hostname)) return u.href;
    u.protocol = 'https:';
    const parts = u.pathname.split('/');
    if (parts.length >= 3) {
      const size = parts[1] ?? '';
      if (size && WEIBO_SIZE_TOKEN_RE.test(size)) parts[1] = 'orj';
      u.pathname = parts.join('/');
    }
    return u.href;
  } catch {
    return raw;
  }
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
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

function dedupe(values: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const value of values) {
    if (!value || seen.has(value)) continue;
    seen.add(value);
    out.push(value);
  }
  return out;
}

const WEIBO_TEXT_SELECTORS = [
  '[class*="detail_wbtext"]',
  '.wbpro-feed-content',
  '.weibo-text',
  '[class*="weibo-text"]',
  '.WB_text',
  '[node-type="feed_list_content_full"]',
  '[node-type="feed_list_content"]',
];

const WEIBO_SCOPE_SELECTORS = [
  '.card9',
  '[class*="woo-panel-main"]',
  'article',
  '.WB_feed_detail',
];

const WEIBO_AUTHOR_SELECTORS = [
  '.weibo-top .m-text-cut',
  '[class*="m-text-cut"]',
  '[class*="nick"]',
  '.W_f14',
];

const WEIBO_TIME_SELECTORS = [
  '[class*="m-detail-header"] .time',
  '.time',
  '[class*="time_"]',
  '.WB_from a',
];

const WEIBO_NOISE_SELECTORS = [
  '.m-comment',
  '.card-comment',
  '[class*="comment"]',
  '.m-detail-ft',
  '[class*="toolbar"]',
  '[class*="feed_action"]',
  '.woo-like',
  '[class*="recommend"]',
  '[class*="ad-"]',
  '.m-ad',
  '.follow-btn',
  '[class*="followBtn"]',
];

/** 视频容器：统一用视频帖判定与快照剔除，封面也一并拿掉。 */
const WEIBO_VIDEO_SELECTORS = [
  'video',
  '[class*="m-video"]',
  '[class*="videoPlayer"]',
  '[class*="video-container"]',
  '[class*="wbpro-video"]',
  '[class*="player-container"]',
];

function pickScope(doc: Document): Element | null {
  for (const selector of WEIBO_SCOPE_SELECTORS) {
    for (const node of Array.from(doc.querySelectorAll(selector))) {
      if (textOf(node)) return node;
    }
  }
  if (doc.body && textOf(doc.body)) return doc.body;
  return null;
}

function pickTextNode(scope: Element): Element | null {
  for (const selector of WEIBO_TEXT_SELECTORS) {
    const node = scope.querySelector(selector) ?? (scope.matches(selector) ? scope : null);
    if (node) return node;
  }
  return null;
}

function textWithBreaks(el: Element | null): string {
  if (!el) return '';
  const clone = el.cloneNode(true) as Element;
  for (const br of Array.from(clone.querySelectorAll('br'))) br.replaceWith('\n');
  return (clone.textContent ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/[ \t\u00a0]+/g, ' ').trim())
    .filter(Boolean)
    .join('\n');
}

/** 本地时区的 `YYYY-MM-DD`：`今天` 与 `5月1日` 都不能用 UTC（凌晨会串成前一天）。 */
function localDateString(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(
    date.getDate(),
  ).padStart(2, '0')}`;
}

/** `2024-05-01 12:00` / `2024年5月1日` / `5月1日` / `今天 12:00` → `YYYY-MM-DD`。 */
export function weiboDate(raw: string): string | null {
  const full = raw.match(/(\d{4})\s*(?:[-/.年])\s*(\d{1,2})\s*(?:[-/.月])\s*(\d{1,2})/);
  if (full) {
    const month = Number(full[2]);
    const day = Number(full[3]);
    if (month >= 1 && month <= 12 && day >= 1 && day <= 31) {
      return `${full[1]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
    }
  }
  const short = raw.match(/(\d{1,2})月(\d{1,2})日/);
  if (short) {
    const month = Number(short[1]);
    const day = Number(short[2]);
    if (month >= 1 && month <= 12 && day >= 1 && day <= 31) {
      const year = new Date().getFullYear();
      return `${year}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
    }
  }
  if (/今天/.test(raw)) return localDateString(new Date());
  return null;
}

/** 图集单图地址：data-src / data-original / src 逐个跳过 data:/blob 占位；头像与小图标返回 null。 */
export function weiboImageUrl(img: Element, base: string): string | null {
  let resolved = '';
  for (const attr of ['data-src', 'data-original', 'src']) {
    const value = (img.getAttribute(attr) ?? '').trim();
    if (!value || /^(data:|blob:)/i.test(value)) continue;
    resolved = absoluteUrl(value, base);
    if (resolved) break;
  }
  if (!resolved) return null;
  if (!isWeiboImageHost(resolved) || isWeiboAvatarUrl(resolved)) return null;
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  if (width > 0 && height > 0 && width <= 48 && height <= 48) return null;
  return upgradeWeiboImageUrl(resolved);
}

export interface WeiboPost {
  kind: WeiboPageKind;
  statusId: string | null;
  text: string;
  author: string | null;
  publishedAt: string | null;
  images: string[];
  /** 主帖容器（活 DOM 节点，快照克隆用）。 */
  scope: Element | null;
}

export function parseWeiboPost(doc: Document, pageUrl: string): WeiboPost | null {
  if (!weiboDetailUrl(pageUrl)) return null;
  const scope = pickScope(doc);
  const textNode = scope ? pickTextNode(scope) : null;
  const text = textWithBreaks(textNode);
  const isVideo = Boolean(
    scope &&
      Array.from(scope.querySelectorAll(WEIBO_VIDEO_SELECTORS.join(','))).some(
        (node) => !node.closest(WEIBO_NOISE_SELECTORS.join(',')),
      ),
  );
  const images: string[] = [];
  if (scope) {
    const base = doc.baseURI || pageUrl;
    for (const img of Array.from(scope.querySelectorAll('img'))) {
      if (img.closest(WEIBO_NOISE_SELECTORS.join(','))) continue;
      if (img.closest(WEIBO_VIDEO_SELECTORS.join(','))) continue;
      if (img.closest('[class*="avatar"], .m-auto, .woo-avatar')) continue;
      const url = weiboImageUrl(img, base);
      if (url) images.push(url);
    }
  }
  if (!text && images.length === 0) return null;
  const authorRaw =
    (scope ? textOf(scope.querySelector(WEIBO_AUTHOR_SELECTORS.join(', '))) : '') || '';
  const author = authorRaw.replace(/的微博$/, '').trim() || null;
  const timeRaw = scope ? textOf(scope.querySelector(WEIBO_TIME_SELECTORS.join(', '))) : '';
  return {
    kind: isVideo ? 'video' : 'post',
    statusId: weiboStatusId(pageUrl),
    text,
    author,
    publishedAt: weiboDate(timeRaw),
    images: dedupe(images),
    scope,
  };
}

export function cleanWeiboUrl(raw: string): string {
  try {
    const u = new URL(raw);
    for (const key of Array.from(u.searchParams.keys())) {
      if (/^(?:from|jumpfrom|refer_flag|sudaref|luicode|lfid|featurecode|type|mod)$/i.test(key)) {
        u.searchParams.delete(key);
      }
    }
    u.hash = '';
    return u.href;
  } catch {
    return raw;
  }
}

function renderWeiboPost(post: WeiboPost, pageUrl: string): ExtractedArticle {
  const parts: string[] = [];
  if (post.text) parts.push(post.text, '');
  for (const url of post.images) parts.push(`![](${url})`, '');
  const markdown = parts.join('\n').trim();
  const title = post.text.replace(/\s+/g, ' ').trim().slice(0, 40) || '微博';
  return {
    title,
    author: post.author,
    published_at: post.publishedAt,
    excerpt: post.text.replace(/\s+/g, ' ').slice(0, 120) || null,
    site: 'weibo.com',
    cover: post.images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: post.images,
    wordCount: markdown.length,
    sourceUrl: cleanWeiboUrl(pageUrl),
  };
}

export const weiboSiteAdapter: SiteAdapter = {
  id: 'weibo',
  siteLabel: '微博',
  matchUrl: (url) => weiboDetailUrl(url),
  probe: (doc, url): SiteProbeResult | null => {
    if (!weiboDetailUrl(url)) return null;
    const post = parseWeiboPost(doc, url);
    if (!post || (!post.text && post.images.length === 0)) {
      return {
        siteId: 'weibo',
        siteLabel: '微博',
        pageKind: 'post',
        badgeText: '已识别：微博',
        description: '还没读取到这条微博，请等页面加载完成后再剪藏。',
      };
    }
    return {
      siteId: 'weibo',
      siteLabel: '微博',
      pageKind: post.kind,
      badgeText: post.kind === 'video' ? '已识别：微博视频帖' : '已识别：微博',
      description:
        post.kind === 'video'
          ? '正文与图片会一起保存，视频在桌面端按需下载。'
          : `保存正文与 ${post.images.length} 张原图（评论与推荐不读取）。`,
      preferredTab: post.kind === 'video' ? 'article' : 'images',
      imageCountHint: post.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const post = parseWeiboPost(doc, url);
    if (!post) return { ok: false, error: '没能读取到这条微博，请等页面加载完成后再试。' };
    const article = renderWeiboPost(post, url);
    try {
      attachSiteSnapshot(article, buildWeiboSnapshotDocument(doc, url, post));
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(`[fullfold] 微博快照生成失败，仅保留纯净阅读：${detail}`);
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const post = parseWeiboPost(doc, url);
    if (!post || post.images.length === 0) return null;
    const images: CollectedPageImage[] = post.images.map((imageUrl) => ({
      url: imageUrl,
      alt: post.text.slice(0, 60),
      caption: post.author ? `作者：${post.author}` : '',
      width: 0,
      height: 0,
      author: post.author ?? undefined,
      sourceUrl: cleanWeiboUrl(url),
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: post.text.slice(0, 40) || doc.title,
      author: post.author,
      sourceUrl: cleanWeiboUrl(url),
      images,
    };
  },
};
