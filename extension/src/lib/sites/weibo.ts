import { t, tf } from '../i18n';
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
import type { ExtractedVideo } from '../inlineVideo';
import { isHttpMediaUrl, videoTag } from '../inlineVideo';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildWeiboSnapshotDocument } from './weiboSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { upgradeWeiboImageUrl } from '../imageResolve';

export { upgradeWeiboImageUrl };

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

export function isWeiboImageHost(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl);
    return /(^|\.)sinaimg\.cn$/i.test(u.hostname);
  } catch {
    return false;
  }
}

/** 微博静态 UI 资源主机（徽章、播放器占位图标等）：不是正文图片。 */
export function isWeiboUiImageUrl(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl);
    return /^h5\.sinaimg\.cn$/i.test(u.hostname);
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
  '[class*="mwb-video"]',
  '.card-video',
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

/** 正文行内 Markdown：保留链接、加粗、斜体、删除线与行内代码；文本里的 @ 提及保持原样。 */
function textMarkdownWithBreaks(el: Element | null, base: string): string {
  if (!el) return '';
  const walk = (node: Node): string => {
    if (node.nodeType === 3) return node.textContent ?? '';
    if (node.nodeType !== 1) return '';
    const child = node as Element;
    const tag = child.tagName.toLowerCase();
    if (tag === 'br') return '\n';
    if (tag === 'img') return '';
    const inner = Array.from(child.childNodes).map(walk).join('');
    switch (tag) {
      case 'strong':
      case 'b': {
        const value = inner.trim();
        return value ? `**${value}**` : '';
      }
      case 'em':
      case 'i': {
        const value = inner.trim();
        return value ? `*${value}*` : '';
      }
      case 's':
      case 'del': {
        const value = inner.trim();
        return value ? `~~${value}~~` : '';
      }
      case 'code': {
        const value = inner.trim();
        return value ? `\`${value}\`` : '';
      }
      case 'a': {
        const label = inner.trim();
        const href = (child.getAttribute('href') ?? '').trim();
        let absolute = '';
        try {
          const url = new URL(href, base || 'https://m.weibo.cn/');
          if (url.protocol === 'http:' || url.protocol === 'https:') absolute = url.href;
        } catch {
          // ignore
        }
        if (!absolute || !label) return label;
        return `[${label}](${absolute})`;
      }
      default:
        return inner;
    }
  };
  return walk(el)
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
  // 移动端详情页常只显示「12-18 22:41」（当年省略年份）。
  const dash = raw.match(/(?:^|\s)(\d{1,2})-(\d{1,2})(?=\s|$)/);
  if (dash) {
    const month = Number(dash[1]);
    const day = Number(dash[2]);
    if (month >= 1 && month <= 12 && day >= 1 && day <= 31) {
      const year = new Date().getFullYear();
      return `${year}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
    }
  }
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
  if (img.classList.contains('m-icon') || img.closest('.url-icon')) return null;
  if (
    !isWeiboImageHost(resolved) ||
    isWeiboAvatarUrl(resolved) ||
    isWeiboUiImageUrl(resolved)
  ) {
    return null;
  }
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  if (width > 0 && height > 0 && width <= 48 && height <= 48) return null;
  return upgradeWeiboImageUrl(resolved);
}

export interface WeiboPost {
  kind: WeiboPageKind;
  statusId: string | null;
  text: string;
  /** 保留链接/强调语法的正文 Markdown；缺省退回纯文本 `text`。 */
  textMarkdown?: string;
  author: string | null;
  authorAvatarUrl?: string | null;
  publishedAt: string | null;
  images: string[];
  /** 主帖范围内的原位视频（评论区与推荐流永不读取）。 */
  videos: WeiboVideo[];
  /** 图片 / 视频在正文里的 DOM 出现顺序，用于原位混排。 */
  mediaOrder: WeiboMediaOrder[];
  /** 主帖容器（活 DOM 节点，快照克隆用）。 */
  scope: Element | null;
}

export interface WeiboVideo {
  mediaUrl: string | null;
  poster: string | null;
  durationMs: number | null;
  width: number | null;
  height: number | null;
}

export interface WeiboMediaOrder {
  kind: 'image' | 'video';
  index: number;
  order: number;
}

/** 媒体元素在容器里的 DOM 顺序（img / video 同表）。 */
function mediaOrderMap(root: Element): Map<Element, number> {
  const map = new Map<Element, number>();
  let index = 0;
  for (const el of Array.from(root.querySelectorAll('img, video'))) {
    map.set(el, index);
    index += 1;
  }
  return map;
}

function topmost(elements: Element[]): Element[] {
  return elements.filter((el) => !elements.some((other) => other !== el && other.contains(el)));
}

function containerOrder(container: Element, orderMap: Map<Element, number>): number {
  const self = orderMap.get(container);
  if (self !== undefined) return self;
  for (const media of Array.from(container.querySelectorAll('img, video'))) {
    const order = orderMap.get(media);
    if (order !== undefined) return order;
  }
  return Number.MAX_SAFE_INTEGER;
}

/**
 * 一条微博最多只有一个视频：把「播放器容器 + 裸 <video>」等散落节点合并成一条。
 * 封面优先级：任意 `<video poster>` → 容器内大图（orj 原图）。
 */
function weiboVideoFromContainers(containers: readonly Element[], base: string): WeiboVideo {
  const videoEl = containers
    .map((container) =>
      container.matches('video') ? container : container.querySelector('video'),
    )
    .find((video): video is HTMLVideoElement => Boolean(video));
  const ownPoster = videoEl?.getAttribute('poster') ?? '';
  const posterImage = containers
    .flatMap((container) => Array.from(container.querySelectorAll('img')))
    .map((img) => weiboImageUrl(img, base))
    .find((url): url is string => Boolean(url));
  const rawMedia = videoEl?.currentSrc || videoEl?.getAttribute('src') || '';
  const duration = Number(videoEl?.duration);
  const width = Math.round(Number(videoEl?.videoWidth ?? 0));
  const height = Math.round(Number(videoEl?.videoHeight ?? 0));
  return {
    mediaUrl: isHttpMediaUrl(rawMedia) ? rawMedia.trim() : null,
    poster: isHttpMediaUrl(ownPoster)
      ? upgradeWeiboImageUrl(ownPoster.trim())
      : posterImage ?? null,
    durationMs: Number.isFinite(duration) && duration > 0 ? Math.round(duration * 1000) : null,
    width: width > 0 ? width : null,
    height: height > 0 ? height : null,
  };
}

/** 作者头像：只认主帖范围里的头像节点/头像主机，绝不读评论与推荐流，跳过占位图与非 http(s) 协议。 */
function weiboAuthorAvatar(scope: Element | null, base: string): string | null {
  if (!scope) return null;
  const noise = WEIBO_NOISE_SELECTORS.join(',');
  for (const img of Array.from(scope.querySelectorAll('img'))) {
    if (img.closest(noise)) continue;
    for (const attr of ['data-src', 'src']) {
      const raw = (img.getAttribute(attr) ?? '').trim();
      if (!raw || /^(data:|blob:|javascript:)/i.test(raw)) continue;
      const resolved = absoluteUrl(raw, base);
      if (!/^https?:/i.test(resolved)) continue;
      const isAvatar = isWeiboAvatarUrl(resolved);
      if (!isAvatar) {
        if (img.closest('.m-img-box, .picture, [class*="video"]')) continue;
        const inAvatarBox = Boolean(
          img.closest('.avatar, [class*="avatar"], .woo-avatar, .m-avatar, .PHOTO, .head-pic'),
        );
        if (!inAvatarBox) continue;
      }
      try {
        const url = new URL(resolved);
        url.protocol = 'https:';
        return url.href;
      } catch {
        return resolved;
      }
    }
  }
  return null;
}

/** 正文单换行保留为 Markdown 硬换行（行尾两个空格）；空行前不附多余空格。 */
function weiboHardBreaks(text: string): string {
  const lines = text.split('\n');
  return lines
    .map((line, index) => {
      const trimmed = line.replace(/[ \t]+$/, '');
      if (!trimmed || index === lines.length - 1) return trimmed;
      return lines[index + 1].trim().length > 0 ? `${trimmed}  ` : trimmed;
    })
    .join('\n');
}

export function parseWeiboPost(doc: Document, pageUrl: string): WeiboPost | null {
  if (!weiboDetailUrl(pageUrl)) return null;
  const scope = pickScope(doc);
  const textNode = scope ? pickTextNode(scope) : null;
  const text = textWithBreaks(textNode);
  const textMarkdown = textMarkdownWithBreaks(textNode, doc.baseURI || pageUrl);
  const noiseSelector = WEIBO_NOISE_SELECTORS.join(',');
  const videoSelector = WEIBO_VIDEO_SELECTORS.join(',');
  const orderMap = scope ? mediaOrderMap(scope) : new Map<Element, number>();
  const videoContainers = scope
    ? topmost(
        Array.from(scope.querySelectorAll(videoSelector)).filter(
          (node) => !node.closest(noiseSelector),
        ),
      )
    : [];
  const videos =
    videoContainers.length > 0
      ? [weiboVideoFromContainers(videoContainers, doc.baseURI || pageUrl)]
      : [];
  const isVideo = videos.length > 0;
  const mediaOrder: WeiboMediaOrder[] = [];
  if (videos.length > 0) {
    const order = Math.min(...videoContainers.map((container) => containerOrder(container, orderMap)));
    mediaOrder.push({ kind: 'video', index: 0, order });
  }
  const images: string[] = [];
  const seenImages = new Set<string>();
  if (scope) {
    const base = doc.baseURI || pageUrl;
    for (const img of Array.from(scope.querySelectorAll('img'))) {
      if (img.closest(noiseSelector)) continue;
      if (img.closest(videoSelector)) continue;
      if (img.closest('[class*="avatar"], .m-auto, .woo-avatar')) continue;
      const url = weiboImageUrl(img, base);
      if (!url || seenImages.has(url)) continue;
      seenImages.add(url);
      const at = images.length;
      images.push(url);
      mediaOrder.push({ kind: 'image', index: at, order: orderMap.get(img) ?? Number.MAX_SAFE_INTEGER });
    }
  }
  if (!text && images.length === 0 && videos.length === 0) return null;
  const authorRaw =
    (scope ? textOf(scope.querySelector(WEIBO_AUTHOR_SELECTORS.join(', '))) : '') || '';
  const author = authorRaw.replace(/的微博$/, '').trim() || null;
  const timeRaw = scope ? textOf(scope.querySelector(WEIBO_TIME_SELECTORS.join(', '))) : '';
  return {
    kind: isVideo ? 'video' : 'post',
    statusId: weiboStatusId(pageUrl),
    text,
    textMarkdown,
    author,
    authorAvatarUrl: weiboAuthorAvatar(scope, doc.baseURI || pageUrl),
    publishedAt: weiboDate(timeRaw),
    images,
    videos,
    mediaOrder,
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
  const body = post.textMarkdown || post.text;
  if (body) parts.push(weiboHardBreaks(body), '');
  // 图文视频按 DOM 原位混排：视频输出 `<video data-ff-id>`，图片保持 Markdown 图。
  const media = [...post.mediaOrder].sort(
    (a, b) => a.order - b.order || (a.kind === b.kind ? a.index - b.index : a.kind === 'video' ? -1 : 1),
  );
  for (const entry of media) {
    if (entry.kind === 'video') {
      const video = post.videos[entry.index];
      if (video) parts.push(videoTag({ id: `v${entry.index + 1}`, poster: video.poster }), '');
    } else {
      const url = post.images[entry.index];
      if (url) parts.push(`![](${url})`, '');
    }
  }
  const markdown = parts.join('\n').trim();
  const videos: ExtractedVideo[] | undefined = post.videos.length
    ? post.videos.map((video, index) => ({
        id: `v${index + 1}`,
        pageUrl: cleanWeiboUrl(pageUrl),
        ...(video.mediaUrl ? { mediaUrl: video.mediaUrl } : {}),
        ...(video.poster ? { poster: video.poster } : {}),
        platform: 'weibo',
        ...(video.durationMs ? { durationMs: video.durationMs } : {}),
        ...(video.width ? { width: video.width } : {}),
        ...(video.height ? { height: video.height } : {}),
      }))
    : undefined;
  const title = post.text.replace(/\s+/g, ' ').trim().slice(0, 40) || t('微博');
  return {
    title,
    author: post.author,
    ...(post.authorAvatarUrl ? { authorAvatarUrl: post.authorAvatarUrl } : {}),
    published_at: post.publishedAt,
    excerpt: post.text.replace(/\s+/g, ' ').slice(0, 120) || null,
    site: 'weibo.com',
    cover: post.images[0] ?? post.videos[0]?.poster ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: post.images,
    ...(videos ? { videos } : {}),
    wordCount: markdown.length,
    sourceUrl: cleanWeiboUrl(pageUrl),
  };
}

export const weiboSiteAdapter: SiteAdapter = {
  id: 'weibo',
  siteLabel: t('微博'),
  matchUrl: (url) => weiboDetailUrl(url),
  probe: (doc, url): SiteProbeResult | null => {
    if (!weiboDetailUrl(url)) return null;
    const post = parseWeiboPost(doc, url);
    if (!post || (!post.text && post.images.length === 0 && post.videos.length === 0)) {
      return {
        siteId: 'weibo',
        siteLabel: t('微博'),
        pageKind: 'post',
        badgeText: t('已识别：微博'),
        description: t('还没读取到这条微博，请等页面加载完成后再剪藏。'),
      };
    }
    return {
      siteId: 'weibo',
      siteLabel: t('微博'),
      pageKind: post.kind,
      badgeText: post.kind === 'video' ? t('已识别：微博视频帖') : t('已识别：微博'),
      description:
        post.kind === 'video'
          ? t('正文与图片会一起保存，视频在桌面端按需下载。')
          : tf('保存正文与 {0} 张原图（评论与推荐不读取）。', post.images.length),
      preferredTab: post.kind === 'video' ? 'article' : 'images',
      imageCountHint: post.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const post = parseWeiboPost(doc, url);
    if (!post) return { ok: false, error: t('没能读取到这条微博，请等页面加载完成后再试。') };
    const article = renderWeiboPost(post, url);
    try {
      attachSiteSnapshot(article, buildWeiboSnapshotDocument(doc, url, post));
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] 微博快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const post = parseWeiboPost(doc, url);
    if (!post || post.images.length === 0) return null;
    const images: CollectedPageImage[] = post.images.map((imageUrl) => ({
      url: imageUrl,
      alt: post.text.slice(0, 60),
      caption: post.author ? tf('作者：{0}', post.author) : '',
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
