import { t, tf } from './i18n';
import { canonicalXArticleUrl, canonicalXStatusUrl } from './canonicalUrl';
/**
 * X（x.com / twitter.com）专精提取模块。
 *
 * 设计要点：
 * - 所有解析函数只吃传入的 `Document` / `Element`，不读全局，方便 Vitest + jsdom 覆盖；
 * - 输出一律是**标准 Markdown**（标题、列表、代码块、引用块），桌面端划词高亮、批注与导出 Quiet 全部通用；
 * - 静态解析负责“屏幕里已经有的内容”，`collectXThreadLive` 负责“需要展开与轻滚才拿得到的后续推文”；
 * - 引用推文、外链卡片、配图各自成块，绝不和主帖文字混成平级段落；
 * - X 长文章与普通帖共用同一套推文解析，但长文章永远先走 `parseXArticle`，绝不去滚评论区。
 */
import type { ExtractedArticle } from './article';
import { MAX_QUOTE_AVATARS } from './authorAvatar';
import { upgradeXAuthorAvatarUrl } from './avatarUrl';
import { MAX_ARTICLE_VIDEOS, videoTag, type ExtractedVideo } from './inlineVideo';
import { X_MEDIA_HOSTS, upgradeXImageUrl } from './imageResolve';
import { applyArticleMeta } from './articleMetaFormat';
import { normalizeMetaDate } from './articleMeta';

/** 同作者长串一次最多收多少条（含主帖）。 */
export const X_MAX_THREAD = 30;
/** 「自动展开长帖并补全长串」开关在 chrome.storage.local 里的键。 */
export const X_THREAD_PREF_KEY = 'xAutoExpandThread';

/** 只有这些主机才是「X 页面」；developer.x.com / help.x.com / blog.x.com 走普通网页提取。 */
const X_HOSTS = new Set([
  'x.com',
  'www.x.com',
  'mobile.x.com',
  'pro.x.com',
  'twitter.com',
  'www.twitter.com',
  'mobile.twitter.com',
]);
// 视频缩略图（*_video_thumb）不算正文配图：视频内容一律留空，不生成占位图。
const X_IMAGE_PATH_RE = /^\/(?:media|card_img)\//;
/**
 * 视频封面专用路径：`ext_tw_video_thumb` / `amplify_video_thumb` / `tweet_video_thumb`。
 * 这些不是正文配图，但必须放行给视频条目的 `poster`（`tweet_video_thumb` 也以 `_video_thumb` 结尾）。
 */
const X_VIDEO_THUMB_RE = /_video_thumb/i;
/** 头像、表情、横幅与 UI 图标：即使从上游漏进图片清单，也绝不能进正文配图。 */
const X_NON_CONTENT_PATH_RE = /^\/(?:profile_images|profile_banners|emoji|hashflags|icons?)\//i;

/** 视频播放器容器：videoPlayer 通常包住 videoComponent 与 <video>；新版可能只有 aria 标记或裸 <video>。 */
const X_VIDEO_CONTAINER_SELECTOR =
  '[data-testid="videoPlayer"], [data-testid="videoComponent"], ' +
  '[aria-label*="Embedded video" i], [aria-label*="嵌入的视频"]';
/** X 对话/长串边界提示：出现任意一条即硬停止，绝不把评论区散帖拼进长串。 */
const X_CONVERSATION_BOUNDARY_RE =
  /(?:Discover more|发现更多|相关推文|More replies|更多回复|Who to follow|推荐关注)/i;
/** 非自回复提示：`Replying to @someone` / `回复 @someone`；与当前作者相同才允许继续。 */
const X_REPLY_TO_RE = /(?:Replying to|回复)\s*@([A-Za-z0-9_]{1,20})/i;

/**
 * 判断一个 X 图片地址是否属于头像 / UI 装饰而非正文配图。
 * `pbs.twimg.com/media/` 正文配图与 `card_img` 卡片图不受影响。
 */
export function isXNonContentImageUrl(raw: string): boolean {
  try {
    const url = new URL(raw, 'https://x.com');
    const host = url.hostname.toLowerCase();
    // abs / ton 是 X 的界面资源 CDN，不承载推文配图。
    if (host === 'abs.twimg.com' || host === 'ton.twimg.com') return true;
    if (!host.endsWith('twimg.com')) return false;
    return X_NON_CONTENT_PATH_RE.test(url.pathname);
  } catch {
    return false;
  }
}
const SHOW_MORE_TEXT_RE = /^(?:显示更多|展示更多|show\s+more|read\s+more)$/i;
/** 浏览器机器翻译插件（Immersive Translate 等）注入的译文节点：绝不能混进正文。 */
const X_TRANSLATION_SELECTOR =
  '.immersive-translate-target-wrapper, .immersive-translate-target-translation-block-wrapper, [data-immersive-translate-translation-element-mark="1"], [class*="immersive-translate-target-translation"]';

/**
 * 新版 X（xds-layout）不再使用旧 `data-testid`，而是把主帖/回复的各区段挂成
 * `aria-labelledby="…-promoted …-social …-author …-time …-tombstone …-reply …-text …-attachments …-exclusivity …-counts"`。
 * 这里按 id / aria-labelledby token 的语义后缀识别各区域，旧版随机 `id__…` 不会命中。
 */
type XRegionKind =
  | 'promoted'
  | 'social'
  | 'author'
  | 'time'
  | 'tombstone'
  | 'reply'
  | 'text'
  | 'attachments'
  | 'exclusivity'
  | 'counts';
const X_REGION_KIND_RE =
  /(?:^|[-_:])(promoted|social|author|time|tombstone|reply|text|attachments|exclusivity|counts)(?:[-_:]|$)/i;

/** X 站内保留的一级路径，不能当作用户 handle。 */
const X_RESERVED_PATHS = new Set([
  'home',
  'explore',
  'search',
  'notifications',
  'messages',
  'i',
  'settings',
  'compose',
  'login',
  'logout',
  'signup',
  'tos',
  'privacy',
  'intent',
  'share',
  'hashtag',
  'bookmarks',
  'lists',
  'communities',
  'premium',
  'jobs',
  'about',
  'download',
  'grok',
  'articles',
  'article',
  'status',
  'statuses',
  'account',
  'following',
  'followers',
]);

/** 新版评论区里的互动/推广等噪音区域，解析正文与生成快照时都要排除。 */
const X_NOISE_REGION_KINDS = new Set<XRegionKind>([
  'promoted',
  'social',
  'tombstone',
  'reply',
  'exclusivity',
  'counts',
]);

function xRegionKind(value: string | null | undefined): XRegionKind | null {
  if (!value) return null;
  const match = value.match(X_REGION_KIND_RE);
  return match ? (match[1].toLowerCase() as XRegionKind) : null;
}

/** 只读取元素自身 aria-labelledby 指向的语义区域（主帖的主要来源）。 */
function xOwnRegions(root: Element): Partial<Record<XRegionKind, Element>> {
  const out: Partial<Record<XRegionKind, Element>> = {};
  const tokens = (root.getAttribute('aria-labelledby') ?? '').split(/\s+/).filter(Boolean);
  for (const token of tokens) {
    const kind = xRegionKind(token);
    if (!kind || out[kind]) continue;
    const target = root.ownerDocument.getElementById(token);
    if (target && root.contains(target)) out[kind] = target;
  }
  return out;
}

/**
 * 读取作用域内的语义区域。优先根节点自己的 aria-labelledby（避免把引用推的
 * `-author` / `-text` 当成主帖）；没有时再扫子节点的语义 id / aria-labelledby。
 * `exclude` 用于已识别出的引用推根，绝不从引用块里借区域。
 */
function xRegions(
  root: Element,
  exclude?: Element | null,
): Partial<Record<XRegionKind, Element>> {
  const own = xOwnRegions(root);
  const out: Partial<Record<XRegionKind, Element>> = {};
  for (const [kind, el] of Object.entries(own) as Array<[XRegionKind, Element]>) {
    if (exclude && exclude.contains(el)) continue;
    out[kind] = el;
  }
  if (Object.keys(out).length > 0) return out;
  for (const el of Array.from(root.querySelectorAll('[id], [aria-labelledby]'))) {
    if (exclude && exclude.contains(el)) continue;
    const tokens: string[] = [];
    if (el.hasAttribute('aria-labelledby')) {
      tokens.push(...(el.getAttribute('aria-labelledby') ?? '').split(/\s+/).filter(Boolean));
    }
    if (el.id) tokens.push(el.id);
    for (const token of tokens) {
      const kind = xRegionKind(token);
      if (!kind || out[kind]) continue;
      const target = token === el.id ? el : root.ownerDocument.getElementById(token);
      if (target && root.contains(target) && (!exclude || !exclude.contains(target))) {
        out[kind] = target;
      }
    }
  }
  return out;
}
const NON_DETAIL_MESSAGE =
  t('当前是 X 的列表页（首页 / 搜索 / 个人主页），请点进具体帖子或长文章后再剪藏，才能收齐正文与配图。');

export interface XImage {
  url: string;
  alt: string;
  /** 在推文媒体里的 DOM 出现顺序（仅用于图文原位混排）。 */
  order?: number;
}

/** 推文内的原位视频（GIF 也走这里，保留 `video.twimg.com/tweet_video/` 直链）。 */
export interface XVideo {
  posterUrl: string | null;
  mediaUrl: string | null;
  isGif: boolean;
  durationMs: number | null;
  width: number | null;
  height: number | null;
  /** 该视频所属推文的精确 status URL（引用推用自己的原帖地址）。 */
  tweetUrl: string | null;
  /** 在推文媒体里的 DOM 出现顺序（仅用于图文原位混排）。 */
  order?: number;
}

export interface XLinkCard {
  url: string;
  domain: string;
  title: string;
  description: string;
  image: string | null;
}

export interface XQuotedTweet {
  /** `显示名 (@handle)`，拿不到时退回文字说明。 */
  author: string | null;
  text: string;
  images: XImage[];
  videos: XVideo[];
  /** 被引用推文自己的原帖地址（`/status/<id>`）；拿不到时缺省。 */
  url: string | null;
  /** 被引用推文的发布时间（`time[datetime]`）；拿不到时缺省。 */
  publishedAt: string | null;
  /** 引用推自带的链接卡片，必须留在引用块里，不能混成主帖卡片。 */
  card?: XLinkCard | null;
  avatarUrl?: string | null;
}

export interface XTweet {
  /** 推文 statusId；活页面里偶尔拿不到，退化为指纹。 */
  id: string | null;
  displayName: string | null;
  handle: string | null;
  publishedAt: string | null;
  text: string;
  images: XImage[];
  videos: XVideo[];
  quote: XQuotedTweet | null;
  card: XLinkCard | null;
  /** 作者头像（profile_images）；拿不到时缺省。 */
  avatarUrl?: string | null;
}

export type XPageKind = 'article' | 'thread' | 'post';

export interface XMeta {
  kind: XPageKind;
  /** 长串条数（单帖为 1）。 */
  count: number;
  /** 是否因为 30 条上限截断。 */
  truncated: boolean;
  /** 给用户看的温和提示；没有就省略。 */
  notice?: string;
  handle?: string | null;
}

export interface XExtractOptions {
  /** 是否在活页面里展开长帖并轻滚补全长串，默认 false（静态解析不做任何滚动）。 */
  expandThread?: boolean;
  maxThread?: number;
  /**
   * 滚动采集时对被虚拟列表卸载前的推文节点做同步切片（离线快照用）。
   * 正文、配图或引用推任一变化时调用，避免每轮重复序列化同一批 DOM。
   */
  captureSlice?: (article: Element) => {
    key: string;
    chars: number;
    images?: number;
    quote?: boolean;
  } | null;
}

export interface XProgress {
  stage: 'expand' | 'collect' | 'save' | 'done';
  count: number;
  truncated: boolean;
  message?: string;
}

/* ------------------------------------------------------------------ */
/* URL 与页面识别                                                       */
/* ------------------------------------------------------------------ */

function hostOf(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return '';
  }
}

/** 严格白名单：只有 X 自己的正文域名才算 X 页面。 */
export function isXUrl(url: string): boolean {
  return X_HOSTS.has(hostOf(url));
}

export function xStatusIdFromUrl(url: string): string | null {
  const match = url.match(/\/(?:status|statuses|i\/web\/status)\/(\d+)/);
  return match ? match[1] : null;
}

/** 详情页：单帖 /status/{id} 或长文章 /article(s)/；列表页一律不算。 */
export function isXDetailUrl(url: string): boolean {
  if (!isXUrl(url)) return false;
  if (xStatusIdFromUrl(url)) return true;
  return isXArticleUrl(url);
}

export function xHandleFromUrl(url: string): string | null {
  try {
    const parts = new URL(url).pathname.split('/').filter(Boolean);
    if (parts.length === 0) return null;
    if (parts[0] === 'i' || parts[0] === 'home' || parts[0] === 'search') return null;
    return /^[A-Za-z0-9_]{1,20}$/.test(parts[0]) ? `@${parts[0]}` : null;
  } catch {
    return null;
  }
}

export function isXArticleUrl(url: string): boolean {
  try {
    return /\/(?:i\/)?articles?\//.test(new URL(url).pathname);
  } catch {
    return false;
  }
}

const X_ARTICLE_PREVIEW = '[data-testid="articleCard"], [data-testid*="article-card" i], [data-testid*="x-article" i], [class~="group/article-card"]';
const X_ARTICLE_TITLE = '[data-article-part="title"], [data-testid="twitter-article-title"]';
const X_ARTICLE_BODY = '[data-article-part="body"], [data-testid="longformRichTextComponent"]';

/** Normalize an X article detail URL without accepting any other origin or route. */
export function xArticleDetailUrl(raw: string, pageUrl: string): string | null {
  if (!raw || !isXUrl(pageUrl)) return null;
  try {
    const base = new URL(pageUrl);
    const url = new URL(raw, base);
    if (url.origin !== base.origin || url.username || url.password) return null;
    if (!/^\/(?:[\w]{1,20}\/status|(?:[\w]{1,20}\/)?articles?)\/\d+\/?$/i.test(url.pathname)) return null;
    return `${url.origin}${url.pathname.replace(/\/$/, '')}`;
  } catch {
    return null;
  }
}

/** A longer article quoted by the selected post does not replace the selected post. */
export function xArticlePreview(article: Element, pageUrl: string): { url: string | null } | null {
  if (article.querySelector(X_ARTICLE_BODY)) return null;
  const quote = findQuoteRoot(article);
  const insideQuote = (el: Element): boolean => {
    const explicit = el.closest('[data-testid*="quote" i], [data-slot="embedded-tweet-frame"], [id$="-quote"], [aria-labelledby$="-quote"]');
    return Boolean(quote?.contains(el) || (explicit && explicit !== article && article.contains(explicit)));
  };
  for (const block of article.querySelectorAll(X_ARTICLE_PREVIEW)) {
    if (insideQuote(block)) continue;
    const anchor = block.closest('a[href]') ?? block.querySelector('a[href]');
    const direct = anchor && article.contains(anchor)
      ? xArticleDetailUrl(anchor.getAttribute('href') ?? '', pageUrl)
      : null;
    const status = xTimeInfo(article, quote, xRegions(article, quote)).timeLink;
    return { url: direct ?? (status ? xArticleDetailUrl(status.getAttribute('href') ?? '', pageUrl) : null) };
  }
  for (const anchor of article.querySelectorAll('a[href]')) {
    if (insideQuote(anchor)) continue;
    const card = anchor.closest('[data-testid="card.wrapper"], [data-testid*="card.layout"], [data-slot="article-card"]');
    if (!card || !article.contains(card)) continue;
    const url = xArticleDetailUrl(anchor.getAttribute('href') ?? '', pageUrl);
    if (url && isXArticleUrl(url)) return { url };
  }
  return null;
}

/**
 * 新版长文章正文结构：没有旧 testid 时，只认「长文标记容器 + 标题/段落/文本块」，
 * 或主栏里成组的 Draft 文本块配标题，绝不把普通推文的外层 <article> 当成长文章。
 */
function xNewLongformRoot(doc: Document): Element | null {
  const currentBody = doc.querySelector('[data-article-part="body"]');
  if (currentBody) return currentBody;
  for (const el of Array.from(
    doc.querySelectorAll('[class*="longform" i], [class*="articleReadView" i], [class*="article-read-view" i]'),
  )) {
    if (el.closest('[data-testid="tweet"]')) continue;
    if (!el.querySelector('h1, h2, p, [data-block="true"]')) continue;
    return el;
  }
  const main = doc.querySelector('main');
  if (
    main &&
    Boolean(main.querySelector('[data-block="true"]')) &&
    Boolean(main.querySelector('h1:not([class*="sr-only"]), h2'))
  ) {
    return main;
  }
  return null;
}

/** 页面本体是不是 X 长文章（X Articles）。 */
export function isXArticleDocument(doc: Document): boolean {
  if (
    doc.querySelector(
      '[data-testid="twitterArticleReadView"], [data-testid="longformRichTextComponent"], [data-testid="twitter-article-title"]',
    )
  ) {
    return true;
  }
  return xNewLongformRoot(doc) !== null;
}

/** 页面里是否有可解析的推文 / 长文章。 */
export function hasXContent(doc: Document): boolean {
  return Boolean(
    xTweetArticles(doc).length > 0 ||
      isXArticleDocument(doc) ||
      doc.querySelector('[data-testid="twitterArticleReadView"], [data-testid="twitter-article-title"]'),
  );
}

/* ------------------------------------------------------------------ */
/* 基础工具                                                             */
/* ------------------------------------------------------------------ */

function text(el: Element | null | undefined): string {
  return (el?.textContent ?? '').replace(/\r\n?/g, '\n').trim();
}

function collapse(value: string): string {
  return value.replace(/[ \t\u00a0]+\n/g, '\n').replace(/\n{3,}/g, '\n\n').trim();
}

/** 只接受 http(s)；`javascript:`、`data:`、`mailto:` 一律丢弃。 */
function absolutize(raw: string | null | undefined, base: string): string | null {
  if (!raw) return null;
  const value = raw.trim();
  if (!value) return null;
  try {
    const url = new URL(value, base);
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

/** X 配图统一升级成原图（`name=orig`）；实现位于 `imageResolve` 供多上下文共用。 */
export { upgradeXImageUrl };

/** 只认推文正文里的媒体图：滤掉头像、纯表情与站点图标。 */
function isTweetMediaImage(img: Element): boolean {
  const raw = img.getAttribute('src') ?? img.getAttribute('data-src') ?? '';
  if (!raw) return false;
  let url: URL;
  try {
    url = new URL(raw, 'https://x.com');
  } catch {
    return false;
  }
  if (isXNonContentImageUrl(raw)) return false;
  if (!X_MEDIA_HOSTS.has(url.hostname)) return false;
  if (!X_IMAGE_PATH_RE.test(url.pathname)) return false;
  return true;
}

function imageFromElement(img: Element, baseUrl: string): XImage | null {
  if (!isTweetMediaImage(img)) return null;
  const raw = img.getAttribute('src') ?? img.getAttribute('data-src') ?? '';
  const absolute = absolutize(raw, baseUrl);
  if (!absolute) return null;
  const alt = (img.getAttribute('alt') ?? '').replace(/\s+/g, ' ').trim();
  return { url: upgradeXImageUrl(absolute), alt };
}

function collectImages(
  root: Element,
  baseUrl: string,
  options: { skip?: (img: Element) => boolean; orderOf?: (img: Element) => number } = {},
): XImage[] {
  const out: XImage[] = [];
  const seen = new Set<string>();
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (options.skip?.(img)) continue;
    const parsed = imageFromElement(img, baseUrl);
    if (!parsed) continue;
    if (seen.has(parsed.url)) continue;
    seen.add(parsed.url);
    out.push(options.orderOf ? { ...parsed, order: options.orderOf(img) } : parsed);
  }
  return out;
}

/** 侧栏 / 推荐 / 趋势 / 登录条：无论旧版还是新版都绝不扫描。 */
const X_SIDEBAR_SELECTOR =
  'aside, header, footer, [role="complementary"], [role="navigation"], ' +
  '[data-testid="sidebarColumn"], [data-testid="Trends"], [data-testid*="sidebar" i], ' +
  '[aria-label="Trending now"], [aria-label="What\'s happening"], [aria-label="Who to follow"], ' +
  '[aria-label="Relevant people"], [aria-label="推荐"], [aria-label*="推荐内容"], [aria-label*="推荐关注"]';

/** 新版主栏容器：`max-w-[var(--x-timeline-max-width,600px)]`（class 可能带转义/引号）。 */
function findXTimelineColumn(doc: Document): Element | null {
  const matches = Array.from(
    doc.querySelectorAll('[class*="x-timeline-max-width"], [class*="timeline-max-width"]'),
  ).filter((el) => !el.closest(X_SIDEBAR_SELECTOR));
  if (matches.length === 0) return null;
  // 取最外层主栏容器，避免嵌在里面的子列。
  return matches.find((el) => !matches.some((other) => other !== el && other.contains(el))) ?? matches[0];
}

/** 推文查询统一作用域：严格限定在 X 主栏，绝不扫侧栏、悬浮层与推荐列。 */
export function xTweetRoot(doc: Document): ParentNode {
  const legacy = doc.querySelector('[data-testid="primaryColumn"]');
  if (legacy) return legacy;
  const column = findXTimelineColumn(doc);
  if (column) return column;
  return doc.querySelector('main') ?? doc;
}

/** 旧版 data-testid / role=article / 新版 focal 无 role <article> 的内容判定。 */
function looksLikeXTweetContent(el: Element): boolean {
  if (
    el.querySelector(
      '[data-testid="tweetText"], [data-testid="User-Name"], time[datetime], ' +
        'img[src*="pbs.twimg.com"], img[data-src*="pbs.twimg.com"], video',
    )
  ) {
    return true;
  }
  for (const node of [
    el,
    ...Array.from(el.querySelectorAll('[aria-labelledby], [id]')),
  ]) {
    if (xRegionKind(node.getAttribute('aria-labelledby'))) return true;
    if (node.id && xRegionKind(node.id)) return true;
  }
  // 新版 focal：没有 role/testid，只有普通 span + 状态链接；至少要有状态链接与可见正文候选。
  if (
    el.querySelector('a[href*="/status/"]') &&
    (el.querySelector('span[class*="max-w-full"]') ||
      el.querySelector('h1.sr-only') ||
      text(el).length > 12)
  ) {
    return true;
  }
  return false;
}

function isXTweetCandidate(el: Element): boolean {
  if (!looksLikeXTweetContent(el)) return false;
  if (el.matches('[data-navigation-stop]')) {
    const articles = Array.from(el.querySelectorAll('article'));
    // 只把「包住单条 focal <article>」的 data-navigation-stop 外壳当一条推文；
    // 包住多条推文 / 包住 timeline 外层 role=article 的大容器绝不冒充单帖。
    if (articles.length > 1) return false;
    if (articles.length === 1) {
      const articleEl = articles[0];
      const role = (articleEl.getAttribute('role') ?? '').toLowerCase();
      if (role && role !== 'none') return false;
      return !el.querySelector('[role="article"], [data-testid="tweet"]');
    }
  }
  return true;
}

/**
 * 收集主栏内所有推文节点（旧版 `article[data-testid="tweet"]` / `[role="article"]`
 * 与新版 `div[role="article"]`、focal `div[data-navigation-stop] > article`）。
 * 只保留最外层候选，避免一条推文被拆成多条或内层 `role=none` 重复命中。
 */
export function xTweetArticles(doc: Document): Element[] {
  const root = xTweetRoot(doc);
  const raw = Array.from(
    root.querySelectorAll('[data-testid="tweet"], [role="article"], article, [data-navigation-stop]'),
  );
  const candidates: Element[] = [];
  for (const el of raw) {
    if (el.closest(X_SIDEBAR_SELECTOR) || el.closest(X_TRANSLATION_SELECTOR)) continue;
    if (!isXTweetCandidate(el)) continue;
    candidates.push(el);
  }
  return candidates.filter(
    (el) => !candidates.some((other) => other !== el && other.contains(el)),
  );
}

/** 视频封面判定：放行 `*_video_thumb` 与 `tweet_video_thumb`，排除头像/UI 图标。 */
function isXVideoPosterUrl(raw: string): boolean {
  try {
    const url = new URL(raw, 'https://x.com');
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return false;
    if (isXNonContentImageUrl(url.href)) return false;
    return X_MEDIA_HOSTS.has(url.hostname);
  } catch {
    return false;
  }
}

/** 媒体元素的 DOM 顺序表：img 与视频容器同表排序，供图文原位混排。 */
function mediaOrderMap(root: Element): Map<Element, number> {
  const order = new Map<Element, number>();
  const selector = `img, video, ${X_VIDEO_CONTAINER_SELECTOR}`;
  let index = 0;
  for (const el of Array.from(root.querySelectorAll(selector))) {
    order.set(el, index);
    index += 1;
  }
  return order;
}

/** 新版裸 `<video>` 没有播放器 testid 时，最多向上收拢三层找到只含封面/GIF 角标的紧邻外壳。 */
function videoContainerFor(video: Element, root: Element): Element {
  const known = video.closest(X_VIDEO_CONTAINER_SELECTOR);
  if (known) return known;
  let parent: Element | null = video.parentElement;
  for (let depth = 0; depth < 3 && parent && parent !== root; depth += 1) {
    const videos = parent.querySelectorAll('video');
    const images = Array.from(parent.querySelectorAll('img'));
    const hasBodyImage = images.some((img) =>
      /pbs\.twimg\.com\/(?:media|card_img)\//i.test(
        img.getAttribute('src') ?? img.getAttribute('data-src') ?? '',
      ),
    );
    const hasPoster = images.some((img) =>
      /_video_thumb/i.test(img.getAttribute('src') ?? img.getAttribute('data-src') ?? ''),
    );
    const hasBadge = Boolean(parent.querySelector('[aria-label="GIF"], [data-testid="gif-badge"]'));
    const hasGifText = Array.from(parent.querySelectorAll('span, div')).some(
      (node) =>
        node.children.length === 0 && /^GIF$/i.test((node.textContent ?? '').replace(/\s+/g, '')),
    );
    const hasTweetBody = Boolean(
      parent.querySelector('[data-testid="tweetText"], [id$="-text"], span[class*="max-w-full"]'),
    );
    if (videos.length === 1 && !hasBodyImage && !hasTweetBody && (hasPoster || hasBadge || hasGifText)) {
      return parent;
    }
    parent = parent.parentElement;
  }
  return video;
}

/** 一条推文里最外层的视频容器（videoPlayer 包 videoComponent 包 video，只取最外层一次）。 */
function xVideoContainers(root: Element, exclude: Element | null): Element[] {
  const containers = new Set<Element>();
  for (const el of Array.from(root.querySelectorAll(`video, ${X_VIDEO_CONTAINER_SELECTOR}`))) {
    if (exclude && (el === exclude || exclude.contains(el))) continue;
    const container = el.matches('video')
      ? videoContainerFor(el, root)
      : el.closest(X_VIDEO_CONTAINER_SELECTOR) ?? el;
    if (exclude && (container === exclude || exclude.contains(container))) continue;
    containers.add(container);
  }
  const list = Array.from(containers);
  return list.filter((el) => !list.some((other) => other !== el && other.contains(el)));
}

function firstHttpMedia(video: Element | null, baseUrl: string): string | null {
  if (!video) return null;
  const videoEl = video as HTMLVideoElement;
  const candidates: Array<string | null | undefined> = [
    videoEl.currentSrc,
    video.getAttribute('src'),
    ...Array.from(video.querySelectorAll('source')).map((source) => source.getAttribute('src')),
  ];
  for (const raw of candidates) {
    const absolute = absolutize(raw, baseUrl);
    if (absolute) return absolute;
  }
  return null;
}

function hasGifBadge(container: Element): boolean {
  if (container.querySelector('[data-testid="gif-badge"], [aria-label="GIF"]')) return true;
  return Array.from(container.querySelectorAll('span, div')).some(
    (node) =>
      node.children.length === 0 && /^GIF$/i.test((node.textContent ?? '').replace(/\s+/g, '')),
  );
}

function isGifVideo(container: Element, mediaUrl: string | null): boolean {
  if (mediaUrl && /video\.twimg\.com\/tweet_video\//i.test(mediaUrl)) return true;
  return hasGifBadge(container);
}

/**
 * 视频封面优先级：
 * `<video poster>` → 同容器 `img[src*="_video_thumb"]` / `previewInterstitial img`
 * → 容器内兜底 `img`。
 */
function xVideoPoster(container: Element, video: Element | null, baseUrl: string): string | null {
  const own = absolutize(video?.getAttribute('poster'), baseUrl);
  if (own && isXVideoPosterUrl(own)) return own;
  const images: Array<{ img: HTMLImageElement; url: string }> = [];
  for (const img of Array.from(container.querySelectorAll('img'))) {
    const url = absolutize(img.getAttribute('src') ?? img.getAttribute('data-src'), baseUrl);
    if (url && isXVideoPosterUrl(url)) images.push({ img, url });
  }
  const preferred =
    images.find((entry) => X_VIDEO_THUMB_RE.test(entry.url)) ??
    images.find((entry) => entry.img.closest('[data-testid="previewInterstitial"]') !== null) ??
    images[0];
  return preferred ? preferred.url : null;
}

/** 解析一个视频容器；播放器壳（还没起播、没有 <video>）也保留，绝不当成没视频。 */
function parseXVideo(container: Element, baseUrl: string, order: number): XVideo {
  const video = container.matches('video') ? container : container.querySelector('video');
  const mediaUrl = firstHttpMedia(video, baseUrl);
  const posterUrl = xVideoPoster(container, video, baseUrl);
  const width = video ? Math.round((video as HTMLVideoElement).videoWidth || 0) : 0;
  const height = video ? Math.round((video as HTMLVideoElement).videoHeight || 0) : 0;
  const seconds = video ? Number((video as HTMLVideoElement).duration) : NaN;
  return {
    posterUrl,
    mediaUrl,
    isGif: isGifVideo(container, mediaUrl),
    durationMs: Number.isFinite(seconds) && seconds > 0 ? Math.round(seconds * 1000) : null,
    width: width > 0 ? width : null,
    height: height > 0 ? height : null,
    tweetUrl: null,
    order,
  };
}

/** 推文自己的精确 status URL；拿不到 id 时返回 null。 */
function xStatusUrl(baseUrl: string, handle: string | null, statusId: string | null): string | null {
  if (!statusId) return null;
  try {
    const origin = new URL(baseUrl).origin;
    const user = (handle ?? 'i').replace(/^@/, '');
    return `${origin}/${user}/status/${statusId}`;
  } catch {
    return null;
  }
}

/** X 的媒体查看页：/…/status/123/photo/1、/…/article/.../media/1。 */
function isXMediaViewerUrl(raw: string | null | undefined): boolean {
  if (!raw) return false;
  try {
    const url = new URL(raw, 'https://x.com');
    const host = url.hostname.toLowerCase();
    if (!X_HOSTS.has(host)) return false;
    return /\/status\/\d+\/photo\/\d+/.test(url.pathname) || /\/articles?\/[^/]+\/media\/\d+/.test(url.pathname);
  } catch {
    return false;
  }
}

/**
 * 图片查看页的大图在顶层媒体弹层里，正文 `article` 内没有 `<img>`：
 * 只按推文解析会只剩文字。这里只收弹层里、不属于任何推文卡片的媒体图；
 * 有真实布局时过滤掉小缩略图，没有布局信息（jsdom / 隐藏节点）时保留，
 * 避免单测与真机路径分叉。
 */
export function collectXMediaViewerImages(doc: Document, pageUrl: string): XImage[] {
  if (!isXMediaViewerUrl(pageUrl)) return [];
  const root = doc.querySelector('[aria-modal="true"]');
  if (!root) return [];
  const out: XImage[] = [];
  const seen = new Set<string>();
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (img.closest('article[data-testid="tweet"]')) continue;
    const parsed = imageFromElement(img, pageUrl);
    if (!parsed || seen.has(parsed.url)) continue;
    const rect = img.getBoundingClientRect();
    const measured = rect.width > 0 && rect.height > 0;
    if (measured && Math.min(rect.width, rect.height) < 120) continue;
    seen.add(parsed.url);
    out.push(parsed);
  }
  return out;
}

/** 把图片查看页弹层里的大图并入剪藏结果：正文末尾补 Markdown、下载清单与封面同步。 */
export function attachXMediaViewerImages(
  article: ExtractedArticle,
  doc: Document,
  pageUrl: string,
): void {
  const heroes = collectXMediaViewerImages(doc, pageUrl).filter(
    (image) => !article.inlineImages.includes(image.url),
  );
  if (heroes.length === 0) return;
  const blocks = heroes.map((image) => `![${image.alt}](${image.url})`).join('\n\n');
  article.markdown = article.markdown ? `${article.markdown.trimEnd()}\n\n${blocks}` : blocks;
  for (const image of heroes) article.inlineImages.push(image.url);
  if (!article.cover) article.cover = heroes[0].url;
}

function anchorWrapsMediaImage(anchor: Element): boolean {
  return Array.from(anchor.querySelectorAll('img')).some(isTweetMediaImage);
}

/**
 * 把一段富文本节点转成行内 Markdown（保留加粗、斜体、代码、删除线与链接）。
 * 正文媒体图由块级逻辑单独输出，这里返回空串，避免每张图上方多出一段 `Image` 文字。
 */
export function inlineMarkdown(root: Element, baseUrl: string): string {
  const walk = (node: Node): string => {
    if (node.nodeType === 3 /* TEXT_NODE */) return node.textContent ?? '';
    if (node.nodeType !== 1 /* ELEMENT_NODE */) return '';
    const el = node as Element;
    if (el.matches(X_TRANSLATION_SELECTOR) || el.closest(X_TRANSLATION_SELECTOR)) return '';
    if (el.matches('[data-testid="tweet-text-show-more-link"], [data-testid*="show-more" i], [id$="-more"]')) {
      return '';
    }
    if (el.matches('button, [role="button"]')) {
      const label = text(el).replace(/\s+/g, ' ').trim();
      if (
        !label ||
        /^(?:show more|show translation|translate post|display more|grok actions|share post|显示更多|展示更多|显示翻译|翻译推文)$/i.test(
          label,
        )
      ) {
        return '';
      }
    }
    const tag = el.tagName.toLowerCase();
    if (tag === 'br') return '\n';
    if (tag === 'img') {
      // 正文媒体图由块级逻辑单独输出；视频封面归 `<video>` 条目，都不留 alt 文本。
      if (el.closest(X_VIDEO_CONTAINER_SELECTOR)) return '';
      return isTweetMediaImage(el) ? '' : (el.getAttribute('alt') ?? '').trim();
    }
    const inner = Array.from(el.childNodes).map(walk).join('');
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
      case 'code': {
        const value = inner.trim();
        return value ? `\`${value}\`` : '';
      }
      case 's':
      case 'del': {
        const value = inner.trim();
        return value ? `~~${value}~~` : '';
      }
      case 'a': {
        const href = absolutize(el.getAttribute('href'), baseUrl);
        if (!href) return inner;
        const hasText = (el.textContent ?? '').trim().length > 0;
        // X 的 `<a><img></a>` 媒体壳与 /photo、/media 查看页不能生成 `[href](href)`。
        if (!hasText && (isXMediaViewerUrl(href) || anchorWrapsMediaImage(el))) return '';
        const label = inner.trim() || href;
        // X 会把长链接截断成 `t.co/…` 或 `example.com/…`，这里用真实地址做标签更可读。
        const display = /…$/.test(label) || label === '…' ? href : label;
        return `[${display}](${href})`;
      }
      default:
        return inner;
    }
  };
  return collapse(Array.from(root.childNodes).map(walk).join(''));
}

/* ------------------------------------------------------------------ */
/* 推文解析                                                             */
/* ------------------------------------------------------------------ */

function firstOutside(root: Element, selector: string, exclude: Element | null): Element | null {
  for (const el of Array.from(root.querySelectorAll(selector))) {
    if (exclude && (el === exclude || exclude.contains(el))) continue;
    return el;
  }
  return null;
}

/** 引用块之外的 status 链接：定位主帖时用，避免把引用里的帖子当成主帖。 */
function statusLinksOutsideQuote(article: Element): string[] {
  const quoteRoot = findQuoteRoot(article);
  return Array.from(article.querySelectorAll('a[href*="/status/"]'))
    .filter((anchor) => !quoteRoot || !quoteRoot.contains(anchor))
    .map((anchor) => anchor.getAttribute('href') ?? '');
}

const X_AUTHOR_UI_NOISE_RE =
  /^(?:follow|following|subscribe|subscribed|super follow|show translation|translate post|grok actions|more|share|ad|promoted|verified account|已关注|关注|订阅|翻译推文|显示翻译|广告|推广|·|\d+[smhd]|\d+(?:\.\d+)?[kKmM万]?)$/i;

function isProfileImageSrc(raw: string | null | undefined): boolean {
  return Boolean(raw && /\/profile_images\//i.test(raw));
}

function isXProfileImage(img: Element): boolean {
  return isProfileImageSrc(img.getAttribute('src') ?? img.getAttribute('data-src') ?? '');
}

/** 新版 X 常用 div 的 style="background-image: url(...profile_images...)" 承载头像。 */
function styleProfileImageUrl(el: Element): string | null {
  const style = el.getAttribute('style') ?? '';
  if (!style || !/profile_images/i.test(style)) return null;
  for (const match of style.matchAll(/url\(\s*(['"]?)([^'")]+)\1\s*\)/gi)) {
    const raw = (match[2] ?? '').trim();
    if (/\/profile_images\//i.test(raw)) return raw;
  }
  return null;
}

function profileBackgroundElements(root: Element): Element[] {
  const found: Element[] = [];
  if (styleProfileImageUrl(root)) found.push(root);
  for (const el of Array.from(root.querySelectorAll('[style]'))) {
    if (styleProfileImageUrl(el)) found.push(el);
  }
  return found;
}

/** `/handle/status/123` → `{ handle: '@handle', statusId: '123' }`。 */
function statusHrefInfo(raw: string | null | undefined): { handle: string | null; statusId: string | null } {
  if (!raw) return { handle: null, statusId: null };
  const match = raw.match(/\/([A-Za-z0-9_]{1,20})\/status\/(\d+)/);
  if (!match) return { handle: null, statusId: null };
  const handle = match[1].toLowerCase();
  return {
    handle: X_RESERVED_PATHS.has(handle) ? null : `@${match[1]}`,
    statusId: match[2],
  };
}

/** 只认 X 站内 `/handle` 一级路径（个人主页链接）；外链、状态、文章、设置等一律不算。 */
function profilePathHandle(raw: string | null | undefined): string | null {
  if (!raw) return null;
  let path = raw.split(/[?#]/)[0];
  if (/^https?:\/\//i.test(raw)) {
    try {
      const url = new URL(raw);
      if (!X_HOSTS.has(url.hostname.toLowerCase())) return null;
      path = url.pathname;
    } catch {
      return null;
    }
  } else if (!path.startsWith('/') || path.startsWith('//')) {
    return null;
  }
  const parts = path.split('/').filter(Boolean);
  if (parts.length !== 1) return null;
  if (!/^[A-Za-z0-9_]{1,20}$/.test(parts[0])) return null;
  if (X_RESERVED_PATHS.has(parts[0].toLowerCase())) return null;
  return `@${parts[0]}`;
}

function xProfileAnchors(root: Element): Element[] {
  return Array.from(root.querySelectorAll('a[href]')).filter((anchor) => {
    if (anchor.closest(X_TRANSLATION_SELECTOR)) return false;
    return profilePathHandle(anchor.getAttribute('href')) !== null;
  });
}

/**
 * 新版 focal 详情页没有 aria-labelledby / data-testid：从主头像与个人主页链接
 * 反推作者区（作者区在主帖顶部，引用推与正文都在其后）。
 */
function focalAuthorScope(article: Element): Element | null {
  const anchors = xProfileAnchors(article);
  const textAnchor = anchors.find((anchor) => {
    const value = text(anchor).replace(/\s+/g, ' ').trim();
    return Boolean(
      value &&
        value.length <= 80 &&
        !value.startsWith('@') &&
        !/^https?:\/\//i.test(value) &&
        !value.includes('://') &&
        !X_AUTHOR_UI_NOISE_RE.test(value),
    );
  });
  const avatar = Array.from(article.querySelectorAll('img')).find(isXProfileImage);
  const bgAvatar = profileBackgroundElements(article).find((el) => el !== article);
  const initialScope: Element | null =
    textAnchor ?? anchors[0] ?? avatar?.parentElement ?? bgAvatar?.parentElement ?? bgAvatar ?? null;
  if (!initialScope) return null;
  let current: Element = initialScope;
  // 作者名/头像/@handle 常分散在同级链接里：在不会吞进正文/时间的前提下向上收拢一两层。
  for (let depth = 0; depth < 3 && current.parentElement && current.parentElement !== article; depth += 1) {
    const parent: Element = current.parentElement;
    if (parent.querySelector('a[href*="/status/"]')) break;
    if (parent.querySelector('[data-testid="tweetText"], [id$="-text"], span[class*="max-w-full"]')) break;
    if (parent.querySelector('video')) break;
    if (text(parent).replace(/\s+/g, ' ').trim().length > 140) break;
    const parentImages = Array.from(parent.querySelectorAll('img'));
    const hasAvatar =
      parentImages.some((img: Element) => isXProfileImage(img)) ||
      profileBackgroundElements(parent).length > 0;
    const hasName = xProfileAnchors(parent).some((anchor) => {
      const value = text(anchor).trim();
      return Boolean(value && !value.startsWith('@') && !X_AUTHOR_UI_NOISE_RE.test(value));
    });
    const hasHandle = Boolean(text(parent).match(/@[A-Za-z0-9_]{1,20}/));
    if (hasAvatar && (hasName || hasHandle)) {
      current = parent;
      continue;
    }
    // 已经拿到可读名字的锚点就不必再向上吞并。
    if (text(current).replace(/\s+/g, ' ').trim()) break;
    current = parent;
  }
  return current;
}

/** 没有头像/个人主页链接时，从作者栏里的 `@handle` span 反推作者区。 */
function handleSpanAuthorScope(article: Element): Element | null {
  const handleSpan = Array.from(article.querySelectorAll('span')).find((span) => {
    const value = text(span).replace(/\s+/g, ' ').trim();
    if (!/^@[A-Za-z0-9_]{1,20}$/.test(value)) return false;
    if (span.closest(X_TRANSLATION_SELECTOR)) return false;
    if (span.closest('a[href*="/status/"]')) return false;
    return !span.closest(
      '[data-testid="tweetText"], [id$="-text"], [id$="-counts"], [id$="-reply"], [id$="-social"], [id$="-promoted"]',
    );
  });
  if (!handleSpan) return null;
  let scope: Element = handleSpan.parentElement ?? handleSpan;
  for (let depth = 0; depth < 3 && scope.parentElement && scope.parentElement !== article; depth += 1) {
    const parent: Element = scope.parentElement;
    if (parent.querySelector('a[href*="/status/"]')) break;
    if (parent.querySelector('[data-testid="tweetText"], [id$="-text"], span[class*="max-w-full"], video')) break;
    if (text(parent).replace(/\s+/g, ' ').trim().length > 120) break;
    scope = parent;
  }
  return scope;
}

/** 主帖作者区：旧版 User-Name → 新版根节点 aria-labelledby author → focal 反推 → 后代语义 id。 */
function findMainAuthorElement(article: Element): Element | null {
  const legacy = article.querySelector('[data-testid="User-Name"]');
  if (legacy) return legacy;
  const own = xOwnRegions(article).author;
  if (own) return own;
  const focal = focalAuthorScope(article);
  if (focal) {
    const readable = text(focal)
      .replace(/@[A-Za-z0-9_]{1,20}/g, '')
      .replace(X_AUTHOR_UI_NOISE_RE, '')
      .trim();
    if (readable || /@[A-Za-z0-9_]{1,20}/.test(text(focal))) return focal;
  }
  const handleScope = handleSpanAuthorScope(article);
  if (handleScope) return handleScope;
  if (focal) return focal;
  const regions = xRegions(article);
  if (regions.author) return regions.author;
  return null;
}

function parseAuthor(scope: Element | null): { displayName: string | null; handle: string | null } {
  if (!scope) return { displayName: null, handle: null };
  const raw = text(scope).replace(/\s+/g, ' ');
  const spans = Array.from(scope.querySelectorAll('span'));
  // 真实 X 的 User-Name 是「显示名 span + @handle span」，textContent 之间可能完全没有空格，
  // 所以优先找内容就是 @handle 的那个 span，再退回正则。
  const spanTexts = spans.map((span) => text(span));
  const handleSpan = spanTexts.find((value) => /^@[A-Za-z0-9_]{1,20}$/.test(value)) ?? null;
  const handleMatch = raw.match(/@([A-Za-z0-9_]{1,20})/);
  let linkHandle: string | null = null;
  for (const anchor of xProfileAnchors(scope)) {
    linkHandle = profilePathHandle(anchor.getAttribute('href'));
    if (linkHandle) break;
  }
  const handle = handleSpan ?? (handleMatch ? `@${handleMatch[1]}` : null) ?? linkHandle;

  const candidates: string[] = [];
  for (const el of Array.from(scope.querySelectorAll('span, a'))) {
    // 有嵌套 span/a 的容器会重复拼出整段作者栏文字。
    if (el.querySelector('span, a')) continue;
    let value = text(el).replace(/\s+/g, ' ').trim();
    if (!value) continue;
    if (handleSpan && value === handleSpan) continue;
    if (handle && value === handle) continue;
    if (X_AUTHOR_UI_NOISE_RE.test(value)) continue;
    if (handle) value = value.replace(handle, '').trim();
    if (!value || value.startsWith('@')) continue;
    if (handle && value === handle) continue;
    if (!candidates.includes(value)) candidates.push(value);
  }
  if (candidates.length === 0) {
    // 作者区没有 span（纯文本 div / 单个 <a> 文本节点）时退回整体文本。
    let value = raw;
    if (handle) value = value.replace(handle, '').trim();
    value = value.replace(X_AUTHOR_UI_NOISE_RE, '').trim();
    if (value && !value.startsWith('@') && !X_AUTHOR_UI_NOISE_RE.test(value)) candidates.push(value);
  }
  let displayName: string | null = candidates[0] ?? null;
  if (displayName && handle) displayName = displayName.replace(handle, '').trim();
  if (!displayName || /^@/.test(displayName) || displayName === handle) displayName = null;
  return { displayName, handle };
}

function containsMainAuthor(candidate: Element, mainAuthor: Element | null): boolean {
  if (!mainAuthor) return false;
  return candidate === mainAuthor || candidate.contains(mainAuthor) || mainAuthor.contains(candidate);
}

function authorMarkersIn(root: Element): Element[] {
  const markers: Element[] = [];
  const seen = new Set<Element>();
  const push = (el: Element | null): void => {
    if (!el || seen.has(el) || !root.contains(el)) return;
    seen.add(el);
    markers.push(el);
  };
  for (const el of Array.from(root.querySelectorAll('[data-testid="User-Name"]'))) push(el);
  for (const el of Array.from(root.querySelectorAll('[id], [aria-labelledby]'))) {
    if (xRegionKind(el.getAttribute('aria-labelledby'))) {
      const tokens = (el.getAttribute('aria-labelledby') ?? '').split(/\s+/);
      for (const token of tokens) {
        if (xRegionKind(token) === 'author') {
          const target = root.ownerDocument.getElementById(token);
          if (target && root.contains(target)) push(target);
        }
      }
    }
    if (xRegionKind(el.id) === 'author') push(el);
  }
  return markers;
}

function hasQuoteAuthorMarker(el: Element): boolean {
  if (authorMarkersIn(el).length > 0) return true;
  if (Array.from(el.querySelectorAll('img')).some(isXProfileImage)) return true;
  return profileBackgroundElements(el).length > 0;
}

function hasQuoteContent(el: Element): boolean {
  if (
    el.querySelector(
      '[data-testid="tweetText"], [data-testid="card.wrapper"], video, ' +
        'span[class*="max-w-full"], [id$="-text"], [id$="-attachments"]',
    )
  ) {
    return true;
  }
  if (Array.from(el.querySelectorAll('[id]')).some((node) => {
    const kind = xRegionKind(node.id);
    return kind === 'text' || kind === 'attachments';
  })) {
    return true;
  }
  return Array.from(el.querySelectorAll('img')).some(isTweetMediaImage);
}

/**
 * 回复输入框 / 编辑器 / 推荐卡片等非引用上下文：其中常出现当前登录账号的头像、
 * 主页链接或「回复 @原作者」提示，绝不能把它们误收成引用推文。
 */
const X_REPLY_COMPOSER_SELECTOR = [
  '[data-composer]',
  '[data-testid*="tweetTextarea" i]',
  '[data-testid*="replyComposer" i]',
  '[data-testid*="inlineReply" i]',
  '[data-testid*="inline_reply" i]',
  '[contenteditable="true"]',
  '[role="textbox"]',
  'textarea',
  '[data-testid="tweetButton"]',
  '[data-testid="tweetButtonInline"]',
  '[aria-label*="Post your reply" i]',
  '[aria-label*="Post a reply" i]',
  '[aria-label*="Reply to" i]',
  '[aria-label*="回复 @"]',
  '[aria-label*="回复@"]',
  '[aria-label*="回复帖子"]',
  '[aria-label*="发布回复"]',
  '[placeholder*="Post your reply" i]',
  '[placeholder*="回复" i]',
  '[data-placeholder*="Post your reply" i]',
  '[data-placeholder*="回复" i]',
].join(', ');
const X_RECOMMENDATION_SELECTOR = [
  'aside',
  '[role="complementary"]',
  '[data-testid="sidebarColumn"]',
  '[data-testid="UserCell"]',
  '[data-testid="placementTracking"]',
  '[data-testid*="suggestion" i]',
  '[aria-label*="Who to follow" i]',
  '[aria-label*="Relevant people" i]',
  '[aria-label*="推荐关注"]',
  '[aria-label*="推荐内容"]',
  '[aria-label*="推荐"]',
].join(', ');
const X_REPLY_UI_LABEL_RE =
  /(?:post your reply|tweet your reply|add another post|reply to @|发布回复|回复帖子|回复\s*@)/i;

function inQuoteNoiseContext(el: Element): boolean {
  return Boolean(el.closest(`${X_REPLY_COMPOSER_SELECTOR}, ${X_RECOMMENDATION_SELECTOR}`));
}

function hasReplyComposerMarkers(root: Element): boolean {
  if (root.matches(X_REPLY_COMPOSER_SELECTOR) || root.closest(X_REPLY_COMPOSER_SELECTOR)) return true;
  if (root.querySelector(X_REPLY_COMPOSER_SELECTOR)) return true;
  for (const node of [root, ...Array.from(root.querySelectorAll('[aria-label], [placeholder], [data-placeholder]'))]) {
    for (const attr of ['aria-label', 'placeholder', 'data-placeholder']) {
      if (X_REPLY_UI_LABEL_RE.test(node.getAttribute(attr) ?? '')) return true;
    }
  }
  return false;
}

/** 元素是否位于回复输入框或推荐卡片区域内（其中的正文/图片不属于当前推文）。 */
function inReplyOrSuggestionRegion(el: Element): boolean {
  if (el.closest(X_RECOMMENDATION_SELECTOR) || el.closest(X_REPLY_COMPOSER_SELECTOR)) return true;
  let node: Element | null = el;
  for (let depth = 0; depth < 6 && node; depth += 1) {
    if (node.matches(X_RECOMMENDATION_SELECTOR) || node.matches(X_REPLY_COMPOSER_SELECTOR)) {
      return true;
    }
    if (
      node.matches(
        '[role="link"], form, [data-testid*="composer" i], [data-testid*="inline_reply" i], [data-testid*="inlineReply" i]',
      ) &&
      hasReplyComposerMarkers(node)
    ) {
      return true;
    }
    node = node.parentElement;
  }
  return false;
}

/** 引用块自身是否有可信的作者/时间/状态链接；纯图或旧版正文控件是明确引用结构。 */
function hasQuotedPostEvidence(
  candidate: Element,
  mainHandle: string | null,
  quoteAuthorHandle: string | null,
): boolean {
  if (
    candidate.matches(
      '[data-testid*="quote" i], [id*="-quote" i], [aria-labelledby*="-quote" i], article, [role="article"]',
    )
  ) {
    return true;
  }
  const hasOwnTime = Boolean(
    candidate.querySelector('time[datetime], [id$="-time"], a[href*="/status/"] time'),
  );
  for (const anchor of Array.from(candidate.querySelectorAll('a[href*="/status/"]'))) {
    const info = statusHrefInfo(anchor.getAttribute('href'));
    if (!info.statusId) continue;
    const handle = info.handle?.toLowerCase() ?? null;
    if (quoteAuthorHandle && handle === quoteAuthorHandle) return true;
    if (handle && handle !== mainHandle) return true;
    // 自引用：主帖 status 链接不算；只有带独立时间控件的引用结构才保留。
    if (hasOwnTime && handle && handle === mainHandle && handle !== quoteAuthorHandle) continue;
  }
  if (candidate.matches('[role="link"]')) {
    // 纯图 / 旧版正文控件的引用卡片：不含回复框，必须有明确的推文正文或媒体。
    if (
      candidate.querySelector(
        '[data-testid="tweetText"], [id$="-text"], video, [data-testid="videoPlayer"], [data-testid*="card" i]',
      )
    ) {
      return true;
    }
    if (Array.from(candidate.querySelectorAll('img')).some(isTweetMediaImage)) return true;
  }
  return false;
}

function quoteAuthorHandleOf(candidate: Element): string | null {
  const scope =
    candidate.querySelector('[data-testid="User-Name"]') ??
    xRegions(candidate).author ??
    focalAuthorScope(candidate);
  return parseAuthor(scope).handle?.toLowerCase() ?? null;
}

/**
 * 引用推文的容器。
 *
 * 只认真实引用结构：`data-testid=quoteTweet` 等显式引用标记、嵌套 article、
 * 引用卡片/引用链接且带有独立作者与引用内容。回复输入框、当前登录账号回复区、
 * 推荐/关注卡片一律排除，绝不把其中的头像或「回复 @原作者」当成引用。
 */
function findQuoteRoot(article: Element): Element | null {
  const mainAuthor = findMainAuthorElement(article);
  const mainHandle = parseAuthor(mainAuthor).handle?.toLowerCase() ?? null;
  const ownText = xOwnRegions(article).text;
  const mainOwnTextRoots: Element[] = [];
  if (ownText) mainOwnTextRoots.push(ownText);
  // 判断某段正文是否属于独立引用块（祖先里出现非主帖作者标记），
  // 避免把引用推自己的正文误算成主帖正文而反过来否决引用。
  const isQuoteOwnedContent = (el: Element): boolean => {
    let node = el.parentElement;
    while (node && node !== article) {
      if (authorMarkersIn(node).length > 0) return !containsMainAuthor(node, mainAuthor);
      if (hasQuoteAuthorMarker(node) && !containsMainAuthor(node, mainAuthor)) return true;
      node = node.parentElement;
    }
    return false;
  };
  for (const el of Array.from(article.querySelectorAll('[data-testid="tweetText"]'))) {
    if (
      !containsMainAuthor(el, mainAuthor) &&
      !isQuoteOwnedContent(el) &&
      !mainOwnTextRoots.includes(el)
    ) {
      mainOwnTextRoots.push(el);
    }
  }
  if (mainOwnTextRoots.length === 0) {
    const bodySpan = Array.from(article.querySelectorAll('span')).find(
      (span) =>
        /max-w-full/.test(span.getAttribute('class') ?? '') &&
        !containsMainAuthor(span, mainAuthor) &&
        !isQuoteOwnedContent(span),
    );
    if (bodySpan) mainOwnTextRoots.push(bodySpan);
  }
  const containsOwnText = (el: Element): boolean =>
    mainOwnTextRoots.some((root) => el === root || el.contains(root));
  const quoteCandidateOk = (candidate: Element): boolean => {
    if (candidate === article || !article.contains(candidate)) return false;
    if (containsMainAuthor(candidate, mainAuthor) || containsOwnText(candidate)) return false;
    if (inQuoteNoiseContext(candidate) || hasReplyComposerMarkers(candidate)) return false;
    if (authorMarkersIn(candidate).length > 1) return false;
    if (!hasQuoteAuthorMarker(candidate) || !hasQuoteContent(candidate)) return false;
    return hasQuotedPostEvidence(candidate, mainHandle, quoteAuthorHandleOf(candidate));
  };

  const explicitSelectors = [
    '[data-testid="quoteTweet"], [data-testid*="quote" i], [id*="-quote" i], [aria-labelledby*="-quote" i]',
    'article, [role="article"]',
    '[role="link"]',
  ];
  for (const selector of explicitSelectors) {
    for (const candidate of Array.from(article.querySelectorAll(selector))) {
      if (quoteCandidateOk(candidate)) return candidate;
    }
  }

  // 新版 focal/引用缺少 role=link 时：仅从非主帖作者标记/头像向上收拢，
  // 且必须落在通过结构性校验的引用块上（回复区与推荐卡片已在各层排除）。
  const markers = authorMarkersIn(article).filter(
    (marker) => !containsMainAuthor(marker, mainAuthor) && !inQuoteNoiseContext(marker),
  );
  if (mainAuthor) {
    const avatarNodes: Element[] = [
      ...Array.from(article.querySelectorAll('img')).filter(isXProfileImage),
      ...profileBackgroundElements(article).filter((el) => el !== article),
    ];
    for (const avatarNode of avatarNodes) {
      if (inQuoteNoiseContext(avatarNode)) continue;
      if (mainAuthor.contains(avatarNode) || avatarNode.contains(mainAuthor)) continue;
      if (markers.some((marker) => marker === avatarNode || marker.contains(avatarNode))) continue;
      markers.push(avatarNode);
    }
  }
  for (const marker of markers) {
    let node: Element | null = marker;
    let best: Element | null = null;
    for (let depth = 0; depth < 8 && node && node !== article; depth += 1) {
      if (inQuoteNoiseContext(node) || hasReplyComposerMarkers(node)) break;
      if (containsMainAuthor(node, mainAuthor) || containsOwnText(node)) break;
      if (node !== marker && quoteCandidateOk(node)) {
        if (
          node.matches(
            '[role="link"], [role="article"], article, [data-testid*="quote" i], [id*="-quote" i], [aria-labelledby*="-quote" i]',
          )
        ) {
          return node;
        }
        best = node;
      }
      node = node.parentElement;
    }
    if (best && best !== article && quoteCandidateOk(best)) return best;
  }
  return null;
}

const X_MONTHS: Record<string, number> = {
  jan: 1,
  feb: 2,
  mar: 3,
  apr: 4,
  may: 5,
  jun: 6,
  jul: 7,
  aug: 8,
  sep: 9,
  sept: 9,
  oct: 10,
  nov: 11,
  dec: 12,
};

function isValidYmd(year: number, month: number, day: number): boolean {
  if (!Number.isInteger(year) || !Number.isInteger(month) || !Number.isInteger(day)) return false;
  if (month < 1 || month > 12 || day < 1 || day > 31) return false;
  const check = new Date(Date.UTC(year, month - 1, day));
  return (
    check.getUTCFullYear() === year &&
    check.getUTCMonth() === month - 1 &&
    check.getUTCDate() === day
  );
}

const X_SNOWFLAKE_EPOCH_MS = 1288834974657n;

/** X status ID 是 Snowflake：解码出精确 UTC 时间；非现代数字 ID 或越界返回 null。 */
function xSnowflakeTime(statusId: string | null | undefined): Date | null {
  const digits = (statusId ?? '').trim();
  if (!/^\d{15,20}$/.test(digits)) return null;
  try {
    const ms = Number((BigInt(digits) >> 22n) + X_SNOWFLAKE_EPOCH_MS);
    if (!Number.isFinite(ms)) return null;
    const date = new Date(ms);
    if (Number.isNaN(date.getTime())) return null;
    const year = date.getUTCFullYear();
    if (year < 2010 || year > new Date().getUTCFullYear() + 1) return null;
    return date;
  } catch {
    return null;
  }
}

/** 展示日期缺年份时（同一年回复只显示「12月11日」/「Dec 11」），用推文自身 Snowflake 的本地年份补齐。 */
function xSnowflakeReferenceYear(statusId: string | null | undefined): number | null {
  const date = xSnowflakeTime(statusId);
  return date ? date.getFullYear() : null;
}

export interface XDisplayTimeOptions {
  /** 展示文本未含年份时的参考年份（由推文 statusId 的 Snowflake 本地时间推导）。 */
  referenceYear?: number | null;
}

/**
 * 把新版 X 展示时间（如 `1:47 PM · Dec 20, 2026`、`2026年12月20日 下午1:47`、
 * `2026年12月20日 午後1:47`、`2026년 12월 20일 오후 1:47`）解析成 ISO 字符串；
 * 已带 `datetime` 的标准 ISO 原样返回。页面只显示日期（无时间）时返回 `YYYY-MM-DD`。
 * 年缺失时可借助 `referenceYear`（Snowflake 解码）补齐，否则稳妥返回 null。
 * 展示时间按浏览器本地时区解释（X 正是按观众本地时区显示）。
 */
export function parseXDisplayTime(
  raw: string | null | undefined,
  options: XDisplayTimeOptions = {},
): string | null {
  if (!raw) return null;
  const value = raw.replace(/[\u00a0\u202f]/g, ' ').replace(/\s+/g, ' ').trim();
  if (!value) return null;
  const ref = options.referenceYear;
  const referenceYear =
    typeof ref === 'number' && Number.isInteger(ref) && ref >= 2006 && ref <= 2100 ? ref : null;
  // `<time datetime>` / 已有 ISO 时间：校验真实日期后原样保留，避免无故改写毫秒与 Z 格式。
  const isoDateTime = value.match(/^(\d{4})-(\d{2})-(\d{2})T\d{2}:\d{2}/);
  if (isoDateTime) {
    if (!isValidYmd(Number(isoDateTime[1]), Number(isoDateTime[2]), Number(isoDateTime[3]))) return null;
    return Number.isNaN(new Date(value).getTime()) ? null : value;
  }
  const isoDate = value.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  if (isoDate) {
    if (!isValidYmd(Number(isoDate[1]), Number(isoDate[2]), Number(isoDate[3]))) return null;
    return `${value}T00:00:00.000Z`;
  }
  let year: number | null = null;
  let month: number | null = null;
  let day: number | null = null;
  const english = value.match(
    /\b(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\.?\s+(\d{1,2})(?:,?\s+(\d{4}))?\b/i,
  );
  if (english) {
    month = X_MONTHS[english[1].slice(0, 3).toLowerCase()] ?? X_MONTHS[english[1].toLowerCase()] ?? null;
    day = Number(english[2]);
    year = english[3] ? Number(english[3]) : referenceYear;
  } else {
    const dayFirst = value.match(
      /\b(\d{1,2})\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\.?(?:,?\s+(\d{4}))?\b/i,
    );
    if (dayFirst) {
      day = Number(dayFirst[1]);
      month = X_MONTHS[dayFirst[2].slice(0, 3).toLowerCase()] ?? X_MONTHS[dayFirst[2].toLowerCase()] ?? null;
      year = dayFirst[3] ? Number(dayFirst[3]) : referenceYear;
    } else {
      // 中/日/韩日期缺年份时（同一年回复只显示「12月11日」）用推文自身 Snowflake 年份补齐，绝不瞎猜当前年。
      const cjk = value.match(
        /(?:(\d{4})\s*(?:年|년)\s*)?(\d{1,2})\s*(?:月|월)\s*(\d{1,2})\s*(?:日|일)/,
      );
      if (cjk) {
        year = cjk[1] ? Number(cjk[1]) : referenceYear;
        month = Number(cjk[2]);
        day = Number(cjk[3]);
      }
    }
  }
  if (year === null || month === null || day === null) return null;
  if (!isValidYmd(year, month, day)) return null;
  let hour = 0;
  let minute = 0;
  let hasTime = false;
  const timeMatch = value.match(/(?<!\d)(\d{1,2}):(\d{2})(?:\s*([AaPp]\.?[Mm]\.?))?/);
  if (timeMatch) {
    const rawHour = Number(timeMatch[1]);
    const rawMinute = Number(timeMatch[2]);
    if (rawMinute > 59) return null;
    hour = rawHour;
    minute = rawMinute;
    hasTime = true;
    const meridiem = timeMatch[3]?.replace(/\./g, '').toUpperCase() ?? null;
    const before = value.slice(0, timeMatch.index ?? 0);
    const period = meridiem ? null : before.match(/(上午|下午|晚上|凌晨|中午|早上|傍晚|午前|午後|오전|오후)\s*$/)?.[1] ?? null;
    if (meridiem) {
      if (rawHour < 1 || rawHour > 12) return null;
      if (meridiem === 'PM') hour = rawHour === 12 ? 12 : rawHour + 12;
      else hour = rawHour === 12 ? 0 : rawHour;
    } else if (period) {
      if (rawHour < 1 || rawHour > 12) return null;
      if (/^(?:上午|凌晨|早上|午前|오전)$/.test(period)) {
        hour = rawHour === 12 ? 0 : rawHour;
      } else if (/^(?:下午|晚上|傍晚|午後|오후)$/.test(period)) {
        hour = rawHour === 12 ? 12 : rawHour + 12;
      } else {
        // 中午：12 点保持 12；1..10 点按下午顺延；11 点保持 11。
        hour = rawHour === 12 ? 12 : rawHour < 11 ? rawHour + 12 : rawHour;
      }
    } else {
      if (rawHour > 23) return null;
      hour = rawHour;
    }
  }
  const pad = (n: number): string => String(n).padStart(2, '0');
  if (!hasTime) {
    // 页面只给日期时写纯日期，避免本地午夜转 UTC 后跨天导致 content.md / item.json 日期错位。
    return `${year}-${pad(month)}-${pad(day)}`;
  }
  const date = new Date(year, month - 1, day, hour, minute, 0, 0);
  if (
    Number.isNaN(date.getTime()) ||
    date.getFullYear() !== year ||
    date.getMonth() !== month - 1 ||
    date.getDate() !== day
  ) {
    return null;
  }
  return date.toISOString();
}

const X_TEXT_CONTROL_SELECTOR =
  '[data-testid="User-Name"], [data-testid="tweet-text-show-more-link"], [id$="-author"], ' +
  '[id$="-time"], [id$="-counts"], [id$="-reply"], [id$="-social"], [id$="-promoted"], ' +
  '[id$="-exclusivity"], [id$="-tombstone"], button, [role="button"]';

/**
 * 新版/旧版正文根：旧版 tweetText → 新版 `-text` 语义区 → 正文 span
 * （`max-w-full text-[length:inherit]`）。调用方再叠加 h1.sr-only 兜底。
 */
function xTextRoots(
  root: Element,
  exclude: Element | null,
  regions: Partial<Record<XRegionKind, Element>>,
): Element[] {
  const allowed = (el: Element): boolean =>
    (!exclude || !exclude.contains(el)) && !inReplyOrSuggestionRegion(el);
  const legacy = Array.from(root.querySelectorAll('[data-testid="tweetText"]')).filter(allowed);
  if (legacy.length > 0) return legacy;
  const region = regions.text;
  if (region && allowed(region) && !inReplyOrSuggestionRegion(region)) {
    // 新版正文 span 可能被 aria-labelledby 指向的容器包住：优先取里面真正的正文 span，
    // 避免把同一区段里的翻译/展开按钮文字混进正文。
    const innerSpans = Array.from(region.querySelectorAll('span')).filter((span) => {
      const cls = span.getAttribute('class') ?? '';
      if (!/max-w-full/.test(cls) || !/text-\[length:inherit\]/i.test(cls)) return false;
      if (span.closest(X_TRANSLATION_SELECTOR) || span.closest(X_TEXT_CONTROL_SELECTOR)) return false;
      return text(span).length > 0;
    });
    const outerSpans = innerSpans.filter(
      (span) => !innerSpans.some((other) => other !== span && other.contains(span)),
    );
    if (outerSpans.length > 0) return outerSpans;
    return [region];
  }
  const spans = Array.from(root.querySelectorAll('span')).filter((span) => {
    if (!allowed(span)) return false;
    if (span.closest(X_TRANSLATION_SELECTOR) || inReplyOrSuggestionRegion(span)) return false;
    const cls = span.getAttribute('class') ?? '';
    if (!/max-w-full/.test(cls) || !/text-\[length:inherit\]/i.test(cls)) return false;
    if (span.closest(X_TEXT_CONTROL_SELECTOR)) return false;
    if (span.closest('a[href]')) return false;
    if (span.closest(X_VIDEO_CONTAINER_SELECTOR)) return false;
    return text(span).length > 0;
  });
  // 只取最外层正文 span，避免嵌套 span 重复输出。
  return spans.filter((span) => !spans.some((other) => other !== span && other.contains(span)));
}

const X_SR_ONLY_CHROME_RE =
  /^(?:conversation|timeline|home timeline|trending now|who to follow|what'?s happening|relevant people|live on x|对话|会话|时间线|趋势|正在发生|推荐|推荐关注|相关人物)$/i;

/**
 * 新版 focal 页面可能在 `<h1 class="sr-only">` 里放完整推文文本，作为最后兜底。
 * 只能在当前推文节点自身范围内查找：绝不回退到整页 h1（否则纯图/纯视频/引用推文
 * 会把 Conversation 等页面朗读标题或别的推文文字串进来），并严格排除引用块。
 */
function xSrOnlyTextRoot(root: Element, exclude: Element | null): Element | null {
  const allowed = (el: Element): boolean => {
    if (exclude && (el === exclude || exclude.contains(el))) return false;
    if (!root.contains(el)) return false;
    if (el.closest(X_TRANSLATION_SELECTOR) || inReplyOrSuggestionRegion(el)) return false;
    const value = text(el).replace(/\s+/g, ' ').trim();
    if (!value || X_SR_ONLY_CHROME_RE.test(value)) return false;
    return true;
  };
  const candidates = [
    ...(root.matches('h1.sr-only, h1[class*="sr-only"]') ? [root] : []),
    ...Array.from(root.querySelectorAll('h1.sr-only, h1[class*="sr-only"]')),
  ];
  return candidates.find(allowed) ?? null;
}

interface XTimeInfo {
  publishedAt: string | null;
  statusId: string | null;
  handleFromTime: string | null;
  timeLink: Element | null;
}

function anchorTimeValue(anchor: Element): string {
  const attr = anchor.querySelector('time[datetime]')?.getAttribute('datetime') ?? '';
  if (attr) return attr;
  const label = anchor.getAttribute('aria-label') ?? '';
  if (label) return label;
  return text(anchor);
}

function xTimeInfo(
  root: Element,
  exclude: Element | null,
  regions: Partial<Record<XRegionKind, Element>>,
  preferredHandle: string | null = null,
): XTimeInfo {
  const allowed = (el: Element): boolean => !exclude || !exclude.contains(el);
  const timeRegion = regions.time && allowed(regions.time) ? regions.time : null;
  const inTimeRegion = (el: Element): boolean =>
    Boolean(timeRegion && (timeRegion === el || timeRegion.contains(el)));
  const preferred = preferredHandle?.replace(/^@/, '').toLowerCase() ?? null;
  const publishedAtFor = (raw: string, statusId: string | null): string | null =>
    parseXDisplayTime(raw, { referenceYear: xSnowflakeReferenceYear(statusId) });
  const statusIdOf = (el: Element | null): string | null => {
    if (!el) return null;
    const link =
      (el.matches('a[href*="/status/"]') ? el : el.closest('a[href*="/status/"]')) ??
      el.querySelector('a[href*="/status/"]');
    return statusHrefInfo(link?.getAttribute('href')).statusId;
  };
  const anchorInfos = Array.from(root.querySelectorAll('a[href*="/status/"]'))
    .filter(allowed)
    .map((anchor) => {
      const href = anchor.getAttribute('href') ?? '';
      const parsed = statusHrefInfo(href);
      const rawTime = anchorTimeValue(anchor);
      const publishedAt = publishedAtFor(rawTime, parsed.statusId);
      return { anchor, statusId: parsed.statusId, handle: parsed.handle, publishedAt };
    });
  // 只按当前推文节点自身的 status 链接排序：绝不拿 baseUrl 的主帖 statusId 计分，
  // 否则长串第 2..N 条或引用推会被错串到主帖时间/URL 上。
  const score = (entry: (typeof anchorInfos)[number]): number => {
    let value = 0;
    if (inTimeRegion(entry.anchor)) value += 8;
    if (entry.anchor.querySelector('time[datetime]')) value += 6;
    if (entry.publishedAt) value += 4;
    if (entry.statusId) value += 1;
    if (
      preferred &&
      entry.handle &&
      entry.handle.replace(/^@/, '').toLowerCase() === preferred
    ) {
      value += 5;
    }
    return value;
  };
  const ranked = anchorInfos
    .map((entry, index) => ({ entry, index }))
    .sort((a, b) => score(b.entry) - score(a.entry) || a.index - b.index)
    .map((item) => item.entry);
  const timeEl = Array.from(root.querySelectorAll('time[datetime]')).find(allowed) ?? null;
  if (timeEl) {
    const attr = timeEl.getAttribute('datetime') ?? '';
    const ownAnchor = timeEl.closest('a[href*="/status/"]');
    const ownAllowed = ownAnchor && root.contains(ownAnchor) && allowed(ownAnchor) ? ownAnchor : null;
    const linked = ownAllowed
      ? anchorInfos.find((entry) => entry.anchor === ownAllowed)
      : undefined;
    const fallback =
      ranked.find((entry) => entry.anchor.contains(timeEl) || timeEl.contains(entry.anchor)) ??
      ranked[0] ??
      null;
    const chosen = linked ?? fallback;
    const ownStatus = statusHrefInfo(ownAllowed?.getAttribute('href'));
    const publishedAt = attr
      ? parseXDisplayTime(attr)
      : publishedAtFor(text(timeEl), chosen?.statusId ?? ownStatus.statusId ?? statusIdOf(timeEl));
    return {
      publishedAt,
      statusId: chosen?.statusId ?? ownStatus.statusId,
      handleFromTime: chosen?.handle ?? ownStatus.handle,
      timeLink: chosen?.anchor ?? ownAllowed ?? timeEl,
    };
  }
  const chosen = ranked[0] ?? null;
  let publishedAt = chosen?.publishedAt ?? null;
  if (!publishedAt && timeRegion) {
    const label = timeRegion.getAttribute('aria-label') ?? text(timeRegion);
    publishedAt = publishedAtFor(label, statusIdOf(timeRegion) ?? chosen?.statusId ?? null);
  }
  return {
    publishedAt,
    statusId: chosen?.statusId ?? null,
    handleFromTime: chosen?.handle ?? null,
    timeLink: chosen?.anchor ?? null,
  };
}

function parseQuotedTweet(quoteRoot: Element, baseUrl: string): XQuotedTweet {
  const regions = xRegions(quoteRoot);
  const frame = quoteRoot.closest('[data-slot="embedded-tweet-frame"][data-href]');
  const attribution = frame ? quoteRoot.querySelector('.x-middot-group') : null;
  const authorScope = quoteRoot.querySelector('[data-testid="User-Name"]') ?? regions.author ??
    attribution?.firstElementChild ?? findMainAuthorElement(quoteRoot);
  const { displayName, handle: parsedHandle } = parseAuthor(authorScope);
  // 引用推自身的时间/URL 只从其节点内部（排除外层引用容器之外）的 status 链接取，
  // 并优先匹配引用作者自己的 handle，绝不借用主帖 statusId。
  const trailing = xTimeInfo(quoteRoot, null, regions, parsedHandle);
  const frameUrl = frame ? xArticleDetailUrl(frame.getAttribute('data-href') ?? '', baseUrl) : null;
  const frameStatus = statusHrefInfo(frameUrl);
  const handle = parsedHandle ?? trailing.handleFromTime ?? frameStatus.handle;
  const author = displayName && handle ? `${displayName} (${handle})` : handle ?? displayName;
  const textRoots = xTextRoots(quoteRoot, null, regions);
  let body = collapse(textRoots.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));
  if (!body) {
    const sr = xSrOnlyTextRoot(quoteRoot, null);
    if (sr) body = collapse(inlineMarkdown(sr, baseUrl));
  }
  const card = parseLinkCard(quoteRoot, null, baseUrl);
  const statusId = frameStatus.statusId ?? trailing.statusId;
  const url = frameStatus.statusId ? frameUrl : statusId
    ? absolutize(`/${(handle ?? 'i').replace(/^@/, '')}/status/${statusId}`, baseUrl)
    : null;
  const publishedAt = parseXDisplayTime(text(attribution?.children[1]), { referenceYear: xSnowflakeReferenceYear(statusId) }) ??
    trailing.publishedAt ?? xSnowflakeTime(frameStatus.statusId)?.toISOString() ?? null;
  const orderMap = mediaOrderMap(quoteRoot);
  const videoContainers = xVideoContainers(quoteRoot, null);
  const videos = videoContainers.map((container) => {
    const video = parseXVideo(
      container,
      baseUrl,
      orderMap.get(container) ?? orderMap.get(container.querySelector('video') ?? container) ?? 0,
    );
    video.tweetUrl = url;
    return video;
  });
  // 卡片封面已经由卡片自己渲染，别再当普通配图重复塞一遍；视频封面归视频条目。
  const images = collectImages(quoteRoot, baseUrl, {
    skip: (img) => Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)),
    orderOf: (img) => orderMap.get(img) ?? 0,
  }).filter((image) => image.url !== card?.image);
  const avatarUrl = xAuthorAvatar(authorScope, baseUrl, null) ??
    xAuthorAvatar(quoteRoot, baseUrl, findQuoteRoot(quoteRoot));
  return { author, text: body, images, videos, url, publishedAt, card, avatarUrl };
}

/** 取纯净文本：先剔除沉浸式翻译等机器翻译插件注入节点，避免标题与卡片混入译文。 */
function cleanText(el: Element | null): string {
  if (!el) return '';
  if (!el.querySelector(X_TRANSLATION_SELECTOR)) return text(el);
  const clone = el.cloneNode(true) as Element;
  clone.querySelectorAll(X_TRANSLATION_SELECTOR).forEach((node) => node.remove());
  return text(clone);
}

/** 按「块」而不是源码换行取文本：React 渲染的真实卡片里经常全是 span，没有 \n。 */
function cardTextLines(root: Element): string[] {
  const blocks = Array.from(root.querySelectorAll('div')).filter(
    (div) =>
      div.querySelector('div') === null &&
      !div.matches(X_TRANSLATION_SELECTOR) &&
      !div.closest(X_TRANSLATION_SELECTOR),
  );
  const lines = blocks
    .map((block) => cleanText(block).replace(/\s+/g, ' '))
    .filter(Boolean);
  const unique: string[] = [];
  for (const line of lines) {
    if (unique[unique.length - 1] === line) continue;
    unique.push(line);
  }
  if (unique.length > 0) return unique;
  // 新版卡片不再用嵌套 div，而是 span/p 平铺：取最内层文本块，避免整段拼成一行。
  const selected = Array.from(root.querySelectorAll('span, p, a')).filter(
    (el) =>
      !el.matches(X_TRANSLATION_SELECTOR) &&
      !el.closest(X_TRANSLATION_SELECTOR) &&
      cleanText(el).replace(/\s+/g, ' ').trim().length > 0,
  );
  const leafLines = selected
    .filter((el) => !selected.some((other) => other !== el && el.contains(other)))
    .map((el) => cleanText(el).replace(/\s+/g, ' ').trim())
    .filter(Boolean);
  const leafUnique: string[] = [];
  for (const line of leafLines) {
    if (leafUnique[leafUnique.length - 1] === line) continue;
    leafUnique.push(line);
  }
  if (leafUnique.length > 0) return leafUnique;
  return cleanText(root)
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
}

/** 从卡片链接的 `aria-label`（如「huggingface.co Repo · Hugging Face」）里取真实展示域名。 */
function domainFromAriaLabel(root: Element): string | null {
  const anchor = root.closest('a[aria-label]') ?? root.querySelector('a[aria-label]');
  const label = anchor?.getAttribute('aria-label') ?? '';
  for (const token of label.split(/\s+/)) {
    const host = token
      .replace(/^https?:\/\//i, '')
      .replace(/\/.*$/, '')
      .replace(/^www\./i, '')
      .toLowerCase();
    if (/^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/.test(host) && host !== 't.co') return host;
  }
  return null;
}

/** 大图卡片把描述只写在媒体区的 aria-label / img alt 里，正文没有独立描述节点。 */
function cardDescriptionFromLabels(root: Element, title: string, domain: string): string {
  const outerLabel = root.closest('a[aria-label]')?.getAttribute('aria-label') ?? '';
  const labels: string[] = [
    ...(outerLabel ? [outerLabel] : []),
    ...Array.from(root.querySelectorAll('[aria-label]')).map(
      (el) => el.getAttribute('aria-label') ?? '',
    ),
    ...Array.from(root.querySelectorAll('img[alt]')).map((el) => el.getAttribute('alt') ?? ''),
  ];
  const lowerTitle = title.trim().toLowerCase();
  const lowerDomain = domain.trim().toLowerCase();
  for (const raw of labels) {
    let value = raw.replace(/\s+/g, ' ').trim();
    if (!value) continue;
    if (lowerDomain && value.toLowerCase().startsWith(`${lowerDomain} `)) {
      value = value.slice(lowerDomain.length).trim();
    }
    if (lowerTitle && value.toLowerCase().startsWith(lowerTitle)) {
      const rest = value.slice(title.trim().length).replace(/^[\s|·:—–-]+/, '').trim();
      if (rest) return rest;
    }
  }
  return '';
}

function isExternalCardHref(href: string): boolean {
  try {
    const url = new URL(href);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return false;
    const host = url.hostname.toLowerCase();
    if (host === 'x.com' || host.endsWith('.x.com') || host === 'twitter.com' || host.endsWith('.twitter.com')) {
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

function insideAny(el: Element, roots: Element[]): boolean {
  return roots.some((root) => root === el || root.contains(el));
}

/**
 * 新版 xds-layout 没有 `data-testid="card.wrapper"`：在正文/作者/时间/视频之外找
 * 指向站外（或 t.co）的卡片链接；纯正文外链在正文区内，已被排除。
 */
function findGenericCardRoot(article: Element, quoteRoot: Element | null, baseUrl: string): Element | null {
  const regions = xRegions(article, quoteRoot);
  const author = findMainAuthorElement(article);
  const excluded = [
    ...(quoteRoot ? [quoteRoot] : []),
    ...(author ? [author] : []),
    ...xTextRoots(article, quoteRoot, regions),
    ...(regions.time ? [regions.time] : []),
  ];
  const isUsableRoot = (el: Element): boolean =>
    el !== article &&
    article.contains(el) &&
    !(quoteRoot && (quoteRoot === el || quoteRoot.contains(el))) &&
    !el.closest(X_TRANSLATION_SELECTOR);

  const hinted = Array.from(
    article.querySelectorAll('[id*="-card" i], [aria-labelledby*="-card" i], [data-testid*="card" i]'),
  ).filter(isUsableRoot);
  for (const root of hinted) {
    if (insideAny(root, excluded)) continue;
    const anchor = root.matches('a[href]') ? root : root.querySelector('a[href], [role="link"][href]');
    const href = absolutize(anchor?.getAttribute('href'), baseUrl);
    if (href && isExternalCardHref(href)) return root;
    // 无 <a> 的卡片（旧版 div[role=link] 或新版纯 div）：有封面图或可读域名行即可交给
    // parseLinkCard 用展示域名合成 `https://domain` 链接。
    const lines = cardTextLines(root);
    const looksCard =
      Boolean(root.querySelector('img, picture')) ||
      lines.some(
        (line) =>
          /^(?:From|来自)\s+[a-z0-9.-]+\.[a-z]{2,}/i.test(line) ||
          /^[a-z0-9.-]+\.[a-z]{2,}(?:\/.*)?$/i.test(line),
      );
    if (looksCard) return root;
  }

  const anchors = Array.from(article.querySelectorAll('a[href], [role="link"][href]')).filter(isUsableRoot);
  for (const anchor of anchors) {
    if (insideAny(anchor, excluded)) continue;
    if (anchor.closest(X_VIDEO_CONTAINER_SELECTOR)) continue;
    const href = absolutize(anchor.getAttribute('href'), baseUrl);
    if (!href || !isExternalCardHref(href)) continue;
    // 卡片至少要有缩略图 / aria-label / 多段文字之一，避免把普通 UI 按钮外链误当卡片。
    const hasShape = Boolean(
      anchor.querySelector('img, picture, video') ||
        anchor.hasAttribute('aria-label') ||
        cardTextLines(anchor).length >= 1,
    );
    if (!hasShape) continue;
    const hintedRoot = anchor.closest('[id*="-card" i], [aria-labelledby*="-card" i], [data-testid*="card" i]');
    if (hintedRoot && isUsableRoot(hintedRoot) && !insideAny(hintedRoot, excluded)) return hintedRoot;
    return anchor;
  }
  return null;
}

function parseLinkCard(article: Element, quoteRoot: Element | null, baseUrl: string): XLinkCard | null {
  const root =
    firstOutside(article, '[data-testid="card.wrapper"]', quoteRoot) ??
    firstOutside(article, '[data-testid="card.layoutLarge.media"]', quoteRoot)?.closest('[data-testid="card.wrapper"]') ??
    findGenericCardRoot(article, quoteRoot, baseUrl);
  if (!root) return null;
  // 引用推文自己的卡片归引用块，绝不混进主帖
  if (quoteRoot && quoteRoot.contains(root)) return null;
  const linkEl =
    root.closest('a[href]') ??
    root.closest('[role="link"][href]') ??
    root.querySelector('a[href], [role="link"][href]');
  // 卡片的「From example.com」角标既是噪音，也是无 <a> 卡片唯一可靠的域名来源。
  let badgeDomain: string | null = null;
  const lines = cardTextLines(root).filter((line) => {
    const badge = line.match(/^(?:From|来自)\s+([a-z0-9.-]+\.[a-z]{2,})(?:\/.*)?$/i);
    if (!badge) return true;
    badgeDomain = badgeDomain ?? badge[1].toLowerCase();
    return false;
  });
  let href = absolutize(linkEl?.getAttribute('href'), baseUrl);
  let domain = '';
  try {
    domain = href ? new URL(href).hostname.replace(/^www\./, '') : '';
  } catch {
    domain = '';
  }
  const looksLikeHost = (line: string): boolean => /^[a-z0-9.-]+\.[a-z]{2,}(?:\/.*)?$/i.test(line);
  // 真实卡片链接常被包成 t.co，展示出来的站点域名才是用户想看的。
  // layoutLarge.media 卡片连域名节点都没有，只能从链接的 aria-label 里取第一个域名。
  if (!domain || domain === 't.co') {
    domain = lines.find(looksLikeHost) ?? domainFromAriaLabel(root) ?? badgeDomain ?? domain;
  }
  domain = domain || badgeDomain || '';
  // 无 <a> 的 div[role="link"] 卡片：用展示域名兜底成一个可点击的原站地址。
  if (!href && domain) href = `https://${domain}`;
  if (!href) return null;
  if (lines.length > 0 && looksLikeHost(lines[0])) lines.shift();
  if (domain && lines[0] === domain) lines.shift();
  const title = lines.shift() ?? domain;
  let description = lines.filter((line) => line !== title && line !== domain).join(' ');
  if (!description) description = cardDescriptionFromLabels(root, title, domain);
  const imageEl = root.querySelector('img');
  const rawImage = imageEl ? absolutize(imageEl.getAttribute('src'), baseUrl) : null;
  const image =
    rawImage && !isXNonContentImageUrl(rawImage) ? upgradeXImageUrl(rawImage) : null;
  return { url: href, domain, title, description, image };
}

/** 作者头像：按精准选择器优先分层查找 profile_images，跳过占位图，不把引用/嵌推头像算进来。 */
function xAuthorAvatar(
  root: Element | null,
  baseUrl: string,
  exclude: Element | null,
  excludeSelector?: string,
): string | null {
  if (!root) return null;
  const tiers = [
    '[data-testid="Tweet-User-Avatar"] img',
    '[data-testid="User-Name"] img',
    '[id$="-author"] img',
    'img[src*="profile_images"], img[data-src*="profile_images"]',
  ];
  for (const selector of tiers) {
    for (const img of Array.from(root.querySelectorAll<HTMLImageElement>(selector))) {
      if (exclude && (img === exclude || exclude.contains(img))) continue;
      const excluded: Element | null = excludeSelector ? img.closest(excludeSelector) : null;
      if (excluded && excluded !== root && root.contains(excluded)) continue;
      if (img.closest(X_VIDEO_CONTAINER_SELECTOR) || img.closest(X_TRANSLATION_SELECTOR)) continue;
      for (const attr of ['src', 'data-src']) {
        const raw = (img.getAttribute(attr) ?? '').trim();
        if (!raw || /^(data:|blob:)/i.test(raw)) continue;
        const absolute = absolutize(raw, baseUrl);
        if (!absolute) continue;
        try {
          if (!new URL(absolute).pathname.includes('/profile_images/')) continue;
        } catch {
          continue;
        }
        return upgradeXAuthorAvatarUrl(absolute);
      }
    }
  }
  // 新版 X 以 div 背景图承载头像（无 <img>）。
  for (const el of profileBackgroundElements(root)) {
    if (exclude && (el === exclude || exclude.contains(el))) continue;
    const excluded: Element | null = excludeSelector ? el.closest(excludeSelector) : null;
    if (excluded && excluded !== root && root.contains(excluded)) continue;
    if (el.closest(X_VIDEO_CONTAINER_SELECTOR) || el.closest(X_TRANSLATION_SELECTOR)) continue;
    const raw = styleProfileImageUrl(el);
    if (!raw) continue;
    const absolute = absolutize(raw, baseUrl);
    if (!absolute) continue;
    try {
      if (!new URL(absolute).pathname.includes('/profile_images/')) continue;
    } catch {
      continue;
    }
    return upgradeXAuthorAvatarUrl(absolute);
  }
  return null;
}

/** 解析一条推文（主帖、长串中的一条、文内嵌推都用它）。 */
export function parseXTweet(article: Element, baseUrl: string): XTweet | null {
  const quoteRoot = findQuoteRoot(article);
  const regions = xRegions(article, quoteRoot);
  const authorScope = findMainAuthorElement(article);
  const parsedAuthor = parseAuthor(authorScope);

  const textRoots = xTextRoots(article, quoteRoot, regions);
  let body = collapse(textRoots.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));
  if (!body) {
    // 新版 focal 的 h1.sr-only 含完整推文文本；只在正文区缺失时兜底，绝不与正文重复。
    const srRoot = xSrOnlyTextRoot(article, quoteRoot);
    if (srRoot) body = collapse(inlineMarkdown(srRoot, baseUrl));
  }
  const card = parseLinkCard(article, quoteRoot, baseUrl);
  const timeInfo = xTimeInfo(article, quoteRoot, regions, parsedAuthor.handle);
  const handle = parsedAuthor.handle ?? timeInfo.handleFromTime;
  const displayName = parsedAuthor.displayName;
  const publishedAt = timeInfo.publishedAt;
  const statusId = timeInfo.statusId;
  const tweetUrl = xStatusUrl(baseUrl, handle, statusId);

  const orderMap = mediaOrderMap(article);
  const videoContainers = xVideoContainers(article, quoteRoot);
  const videos = videoContainers.map((container) => {
    const video = parseXVideo(
      container,
      baseUrl,
      orderMap.get(container) ?? orderMap.get(container.querySelector('video') ?? container) ?? 0,
    );
    video.tweetUrl = tweetUrl;
    return video;
  });

  const noiseRegions = (Object.entries(regions) as Array<[XRegionKind, Element]>)
    .filter(([kind]) => X_NOISE_REGION_KINDS.has(kind))
    .map(([, el]) => el);
  const mainImages = collectImages(article, baseUrl, {
    // 引用推配图、视频封面各归各家，绝不重复进主帖图集；互动/推广区图片也不算正文配图。
    skip: (img) =>
      Boolean(quoteRoot?.contains(img)) ||
      Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)) ||
      insideAny(img, noiseRegions),
    orderOf: (img) => orderMap.get(img) ?? 0,
  }).filter((image) => !card?.image || image.url !== card.image);

  const tweet: XTweet = {
    id: statusId,
    displayName,
    handle,
    publishedAt,
    text: body,
    images: mainImages,
    videos,
    quote: quoteRoot ? parseQuotedTweet(quoteRoot, baseUrl) : null,
    card,
    avatarUrl: xAuthorAvatar(article, baseUrl, quoteRoot),
  };
  // 纯视频 / 纯 GIF 推文也是完整内容，绝不返回 null 降级成裸链接。
  if (
    !tweet.text &&
    tweet.images.length === 0 &&
    tweet.videos.length === 0 &&
    !tweet.quote &&
    !tweet.card
  ) {
    return null;
  }
  return tweet;
}

/** 去重指纹：优先 statusId，退化为稳定特征（作者 + 时间 + 首图 + 正文开头）。 */
export function xTweetKey(tweet: XTweet): string {
  if (tweet.id) return `id:${tweet.id}`;
  const prefix = tweet.text.replace(/\s+/g, ' ').slice(0, 24);
  const media =
    tweet.images[0]?.url ?? tweet.videos[0]?.posterUrl ?? tweet.videos[0]?.mediaUrl ?? '';
  return `fp:${tweet.handle ?? ''}:${tweet.publishedAt ?? ''}:${media}:${prefix}`;
}

function sameAuthor(a: string | null, b: string | null): boolean {
  if (!a || !b) return false;
  return a.toLowerCase() === b.toLowerCase();
}

/** 取两个节点之间的 DOM 文本（虚拟列表分隔块、回复提示都在这里）。 */
function textBetween(start: Element, end: Element): string {
  try {
    const doc = start.ownerDocument;
    const range = doc.createRange();
    range.setStartAfter(start);
    range.setEndBefore(end);
    const holder = doc.createElement('div');
    holder.appendChild(range.cloneContents());
    return (holder.textContent ?? '').replace(/\s+/g, ' ').trim();
  } catch {
    return '';
  }
}

/**
 * 长串硬边界哨兵：
 * - 分隔块（Discover more / 发现更多 / 相关推文 / More replies / Who to follow）出现即停止；
 * - 候选推文是「回复别人」而不是自回复（Replying to @other）时停止；
 * - 两条推文之间夹着任何一条他人推文时停止。
 */
function xBoundaryBetween(previous: Element, next: Element, expectedHandle: string | null): boolean {
  const between = textBetween(previous, next);
  if (X_CONVERSATION_BOUNDARY_RE.test(between)) return true;
  const ownText = text(next);
  for (const segment of [between, ownText]) {
    const reply = segment.match(X_REPLY_TO_RE);
    if (reply && !sameAuthor(`@${reply[1]}`, expectedHandle)) return true;
  }
  return false;
}


/* ------------------------------------------------------------------ */
/* 长串：排序、累积、停止规则                                            */
/* ------------------------------------------------------------------ */

/**
 * 从定位到的主帖出发，向上回溯同作者父推文、向下收集同作者连续后续推文。
 * 一旦遇到其他作者（含广告、网友评论）立即视为长串边界，绝不跨区继续拼。
 */
export function orderXThread(
  articles: Element[],
  statusId: string | null,
  max = X_MAX_THREAD,
): { mainIndex: number; entries: Element[] } {
  if (articles.length === 0) return { mainIndex: -1, entries: [] };
  let mainIndex = 0;
  if (statusId) {
    // 只认引用块之外的 status 链接：否则引用别人的帖子可能被误当成主帖
    const found = articles.findIndex((article) =>
      statusLinksOutsideQuote(article).some((href) =>
        new RegExp(`/status/${statusId}(?:[?#/]|$)`).test(href),
      ),
    );
    if (found >= 0) mainIndex = found;
  }
  const handle = authorOfArticle(articles[mainIndex]);
  const entries: Element[] = [articles[mainIndex]];
  for (let i = mainIndex - 1; i >= 0 && entries.length < max; i -= 1) {
    const candidate = authorOfArticle(articles[i]);
    if (!sameAuthor(candidate, handle)) break;
    entries.unshift(articles[i]);
  }
  for (let i = mainIndex + 1; i < articles.length && entries.length < max; i += 1) {
    if (xBoundaryBetween(articles[i - 1], articles[i], handle)) break;
    const candidate = authorOfArticle(articles[i]);
    if (!sameAuthor(candidate, handle)) break;
    entries.push(articles[i]);
  }
  return { mainIndex, entries };
}

/**
 * 把新一批（可能因虚拟滚动重复出现的）推文并进已收集列表。
 * 同 key 的新版本正文更长/图片更多时原地替换，保证「展开显示更多」后的完整正文不被丢弃。
 */
export function mergeXThread(
  collected: XTweet[],
  batch: XTweet[],
  max = X_MAX_THREAD,
): { list: XTweet[]; added: number; updated: number; overflow: boolean } {
  const list = collected.slice();
  const indexByKey = new Map(list.map((tweet, index) => [xTweetKey(tweet), index]));
  let added = 0;
  let updated = 0;
  let overflow = false;
  for (const tweet of batch) {
    const key = xTweetKey(tweet);
    const at = indexByKey.get(key);
    if (at !== undefined) {
      const current = list[at];
      const richer =
        tweet.text.length > current.text.length ||
        tweet.images.length > current.images.length ||
        tweet.videos.length > current.videos.length ||
        (!current.quote && Boolean(tweet.quote));
      if (richer) {
        list[at] = tweet;
        updated += 1;
      }
      continue;
    }
    if (list.length >= max) {
      // 还有没收录的新推文放不下：这就是真正的截断，不能只看单屏 DOM 条数
      overflow = true;
      break;
    }
    indexByKey.set(key, list.length);
    list.push(tweet);
    added += 1;
  }
  return { list, added, updated, overflow };
}

/** 轻滚采集的停止条件：到上限，或连续两轮没有新增同作者推文。 */
export function shouldStopXScroll(state: {
  count: number;
  max: number;
  idleRounds: number;
}): boolean {
  if (state.count >= state.max) return true;
  return state.idleRounds >= 2;
}

/* ------------------------------------------------------------------ */
/* Markdown 渲染                                                        */
/* ------------------------------------------------------------------ */

function authorLabel(displayName: string | null, handle: string | null): string | null {
  if (displayName && handle) return `${displayName} (${handle})`;
  return displayName ?? handle;
}

/**
 * 视频编号与收集状态：渲染时按正文出现顺序分配 v1..vN，
 * Markdown 标签与载荷 `videos[]` 因此天然一一对应。
 */
export interface XVideoRenderState {
  next: number;
  videos: ExtractedVideo[];
  quoteAvatarUrls: string[];
}

export function createXVideoRenderState(): XVideoRenderState {
  return { next: 1, videos: [], quoteAvatarUrls: [] };
}

function renderXVideo(video: XVideo, state: XVideoRenderState): string {
  // 超过单篇上限的视频不再生成标签：Markdown 与 videos[] 必须一一对应，绝不留孤立 v25。
  if (state.videos.length >= MAX_ARTICLE_VIDEOS) return '';
  const id = `v${state.next}`;
  state.next += 1;
  state.videos.push({
    id,
    pageUrl: video.tweetUrl ?? '',
    ...(video.mediaUrl ? { mediaUrl: video.mediaUrl } : {}),
    ...(video.posterUrl ? { poster: video.posterUrl } : {}),
    platform: 'x',
    ...(video.durationMs ? { durationMs: video.durationMs } : {}),
    ...(video.width ? { width: video.width } : {}),
    ...(video.height ? { height: video.height } : {}),
    ...(video.isGif ? { isGif: true } : {}),
  });
  return videoTag({ id, poster: video.posterUrl });
}

/** 正文媒体原位混排：图片与视频按 DOM 顺序输出，视频用独立 `<video>` 段落。 */
function renderTweetMedia(
  images: XImage[],
  videos: XVideo[],
  state: XVideoRenderState,
): string[] {
  const items: Array<{ order: number; index: number; kind: 'image' | 'video'; md: string }> = [];
  images.forEach((image, index) => {
    items.push({ order: image.order ?? index, index, kind: 'image', md: `![${image.alt}](${image.url})` });
  });
  videos.forEach((video, index) => {
    items.push({
      order: video.order ?? images.length + index,
      index,
      kind: 'video',
      md: renderXVideo(video, state),
    });
  });
  return items
    .sort((a, b) => a.order - b.order || a.index - b.index)
    .map((item) => item.md)
    .filter(Boolean);
}

/** 把 ISO 时间格式化成读者可读的日期（拿不到或非法时返回空串）。 */
function formatQuoteTime(raw: string | null): string {
  if (!raw) return '';
  const date = new Date(raw);
  if (Number.isNaN(date.getTime())) return raw.slice(0, 10);
  return date.toISOString().slice(0, 10);
}

function renderQuote(quote: XQuotedTweet, state: XVideoRenderState): string {
  const lines: string[] = [];
  const meta = [formatQuoteTime(quote.publishedAt), quote.url ? tf('[查看原帖]({0})', quote.url) : '']
    .filter(Boolean)
    .join(' · ');
  const original = meta ? ` · ${meta}` : '';
  const header = tf('> **引用{0}**{1}', quote.author ? ` ${quote.author}` : t('推文'), original);
  let avatarMarker = '';
  if (quote.avatarUrl) {
    let index = state.quoteAvatarUrls.indexOf(quote.avatarUrl);
    if (index < 0 && state.quoteAvatarUrls.length < MAX_QUOTE_AVATARS) {
      index = state.quoteAvatarUrls.length;
      state.quoteAvatarUrls.push(quote.avatarUrl);
    }
    if (index >= 0) avatarMarker = ` <!--fullfold-quote-avatar:files/quote-avatar-${index + 1}.png-->`;
  }
  lines.push(header + avatarMarker);
  if (quote.text) {
    lines.push('>');
    for (const line of quote.text.split('\n')) lines.push(`> ${line}`.trimEnd());
  }
  if (quote.card) {
    lines.push('>');
    for (const line of renderCard(quote.card).split('\n')) {
      lines.push(`> ${line.replace(/^> ?/, '')}`.trimEnd());
    }
  }
  for (const md of renderTweetMedia(quote.images, quote.videos, state)) {
    lines.push('>');
    lines.push(`> ${md}`);
  }
  return lines.join('\n');
}

function renderCard(card: XLinkCard): string {
  const lines: string[] = [];
  if (card.domain) lines.push(`> **${card.domain}**`);
  const title = card.title || card.url;
  lines.push(`> **[${title}](${card.url})**`);
  if (card.description) lines.push(`> ${card.description}`);
  if (card.image) lines.push(`> [![${card.title}](${card.image})](${card.url})`);
  return lines.join('\n');
}

/** 一条推文的正文块：文字 → 图文原位媒体 → 引用 → 外链卡片。 */
export function renderXTweetBody(tweet: XTweet, state?: XVideoRenderState): string {
  const renderState = state ?? createXVideoRenderState();
  const blocks: string[] = [];
  if (tweet.text) blocks.push(tweet.text);
  blocks.push(...renderTweetMedia(tweet.images, tweet.videos, renderState));
  if (tweet.quote) blocks.push(renderQuote(tweet.quote, renderState));
  if (tweet.card) blocks.push(renderCard(tweet.card));
  return blocks.join('\n\n');
}

/** 长串：每条之间 `---` 分隔，多条时带克制序号；单帖不加序号。 */
export function renderXThread(
  tweets: XTweet[],
  max = X_MAX_THREAD,
  state?: XVideoRenderState,
): string {
  const renderState = state ?? createXVideoRenderState();
  const visible = tweets.slice(0, max);
  const total = visible.length;
  const parts = visible.map((tweet, index) => {
    const body = renderXTweetBody(tweet, renderState);
    if (total <= 1) return body;
    return `**${index + 1} / ${total}**\n\n${body}`.trim();
  });
  return parts.filter(Boolean).join('\n\n---\n\n');
}

/* ------------------------------------------------------------------ */
/* X 长文章（X Articles）                                                */
/* ------------------------------------------------------------------ */

interface XArticleBody {
  title: string;
  markdown: string;
  images: XImage[];
  videos: ExtractedVideo[];
  cover: string | null;
  publishedAt: string | null;
  author: { displayName: string | null; handle: string | null };
  authorAvatarUrl: string | null;
  quoteAvatarUrls: string[];
}

function headingLevel(el: Element): number {
  const tag = el.tagName.toLowerCase();
  if (/^h[1-6]$/.test(tag)) return Number(tag.slice(1));
  const role = el.getAttribute('role');
  if (role === 'heading') {
    const level = Number(el.getAttribute('aria-level') ?? '2');
    return Number.isFinite(level) && level >= 1 && level <= 6 ? level : 2;
  }
  return 0;
}

function listMarkdown(list: Element, baseUrl: string): string {
  const ordered = list.tagName.toLowerCase() === 'ol';
  return Array.from(list.querySelectorAll(':scope > li'))
    .map((item, index) => {
      const body = inlineMarkdown(item, baseUrl).replace(/\n+/g, ' ').trim();
      return body ? `${ordered ? `${index + 1}.` : '-'} ${body}` : '';
    })
    .filter(Boolean)
    .join('\n');
}

const X_CODE_UI_CONTROL_SELECTOR =
  'button, [role="button"], [data-testid*="copy"], [aria-label*="Copy"], [aria-label*="copy"], [aria-label*="复制"]';
// 语言栏常是无语义的 div/span：只有纯 UI 文案（Copy / 复制 / 语言名）时整块删掉。
const X_CODE_UI_TEXT_RE = /^(?:copy|复制|copy code|复制代码)$/i;
/** 与正文块解析同一判断：`pre` 或类名含 code-block / codeblock 的代码容器。 */
const X_CODE_BLOCK_CLASS_RE = /code-?block|\bx-article-code\b/i;

/**
 * 清理代码块内部的 UI 子节点（Copy 按钮 / 语言栏），只删交互控件与纯 UI 文案，
 * 不碰代码文本节点与缩进；Markdown 解析与离线快照切片共用这一套判断。
 */
function stripXCodeBlockUi(root: ParentNode): void {
  for (const ui of Array.from(root.querySelectorAll(X_CODE_UI_CONTROL_SELECTOR))) {
    ui.remove();
  }
  for (const node of Array.from(root.querySelectorAll('div, span'))) {
    if (node.querySelector('code, pre')) continue;
    // 真实代码内的无语义高亮 span（如 <span>Copy</span>）是代码字面内容，不是控件；
    // 只有位于代码外或无控件语义的 UI 文案才清理。
    if (node.closest('code')) continue;
    if (X_CODE_UI_TEXT_RE.test((node.textContent ?? '').replace(/\s+/g, ''))) {
      node.remove();
    }
  }
}

/** 在快照切片里按代码块作用域清理 UI，绝不做全快照文本删除。 */
export function stripXCodeBlockUiIn(root: ParentNode): void {
  for (const block of Array.from(root.querySelectorAll('pre, [class]'))) {
    if (block.tagName !== 'PRE' && !X_CODE_BLOCK_CLASS_RE.test(block.getAttribute('class') ?? '')) {
      continue;
    }
    stripXCodeBlockUi(block);
  }
}

/** 代码块：剥离语言栏 / Copy 按钮等 UI 子节点，绝不把 "Copy" 混进代码。 */
function codeBlock(el: Element): string {
  const codeEl = el.querySelector('code') ?? el;
  const clone = codeEl.cloneNode(true) as Element;
  stripXCodeBlockUi(clone);
  const code = (clone.textContent ?? '').replace(/\r\n?/g, '\n').replace(/\n+$/, '');
  const lang = (codeEl.getAttribute('class') ?? '').match(/language-([A-Za-z0-9+#-]+)/)?.[1] ?? '';
  return `\`\`\`${lang}\n${code}\n\`\`\``;
}

const SEMANTIC_BLOCK_TAGS = new Set(['UL', 'OL', 'BLOCKQUOTE', 'PRE', 'FIGURE']);

function isEmbeddedQuoteBlock(el: Element): boolean {
  if (el.matches('[data-testid="quoteTweet"]')) return true;
  if (!el.matches('[role="link"]')) return false;
  if (el.querySelector('[data-testid="tweetText"]')) return true;
  const regions = xRegions(el);
  if (regions.text || regions.author) return true;
  return Array.from(el.querySelectorAll('[id]')).some((node) => {
    const kind = xRegionKind(node.id);
    return kind === 'text' || kind === 'author';
  });
}

function isSemanticBlock(el: Element): boolean {
  if (SEMANTIC_BLOCK_TAGS.has(el.tagName)) return true;
  if (/^H[1-6]$/.test(el.tagName)) return true;
  if (el.matches('article[data-testid="tweet"], [role="article"], [data-navigation-stop]')) {
    return looksLikeXTweetContent(el);
  }
  if (isEmbeddedQuoteBlock(el)) return true;
  return el.tagName === 'P';
}

/**
 * 取出正文块。
 * Draft.js 的真实结构是 `<ul><li><div data-block="true">…`、`<blockquote><div data-block>`，
 * 因此遇到 ul/ol/blockquote/pre 或文内嵌推时必须整体收拢，不能展开到内部 `[data-block]`。
 */
function articleBlocks(root: Element): Element[] {
  const out: Element[] = [];
  const visit = (parent: Element): void => {
    for (const child of Array.from(parent.children)) {
      if (isSemanticBlock(child)) {
        out.push(child);
        continue;
      }
      if (child.matches('[data-block="true"]')) {
        out.push(child);
        continue;
      }
      visit(child);
    }
  };
  visit(root);
  if (out.length > 0) return out;
  // 新版 xds-layout 长文章不再带 data-block：按可见文本块/媒体块收拢。
  const fallback: Element[] = [];
  const visitLeaf = (parent: Element): void => {
    for (const child of Array.from(parent.children)) {
      if (isSemanticBlock(child)) {
        fallback.push(child);
        continue;
      }
      const hasBlockishChild = Array.from(child.children).some((grand) =>
        /^(?:DIV|P|SECTION|ARTICLE|UL|OL|PRE|BLOCKQUOTE|FIGURE|H[1-6]|IMG|VIDEO)$/.test(grand.tagName),
      );
      if (hasBlockishChild) {
        visitLeaf(child);
        continue;
      }
      if (text(child).trim() || child.querySelector('img, video')) fallback.push(child);
    }
  };
  visitLeaf(root);
  return fallback;
}

function articleBlockMarkdown(
  block: Element,
  baseUrl: string,
  state: XVideoRenderState,
): string {
  if (block.matches('article[data-testid="tweet"], [role="article"], [data-navigation-stop]')) {
    const embedded = parseXTweet(block, baseUrl);
    if (!embedded) return '';
    return renderQuote(
      {
        author: authorLabel(embedded.displayName, embedded.handle),
        text: embedded.text,
        images: embedded.images,
        videos: embedded.videos,
        url: embedded.id ? xStatusUrl(baseUrl, embedded.handle, embedded.id) : null,
        publishedAt: embedded.publishedAt,
        avatarUrl: embedded.avatarUrl,
      },
      state,
    );
  }
  // 文内嵌入的另一条推文：整块收成引用块，绝不和正文混成平级段落。
  if (isEmbeddedQuoteBlock(block)) {
    return renderQuote(parseQuotedTweet(block, baseUrl), state);
  }
  const tag = block.tagName.toLowerCase();
  const level = headingLevel(block);
  if (level > 0) {
    const body = inlineMarkdown(block, baseUrl).replace(/\n+/g, ' ');
    return body ? `${'#'.repeat(Math.min(level, 6))} ${body}` : '';
  }
  if (tag === 'ul' || tag === 'ol') return listMarkdown(block, baseUrl);
  if (tag === 'blockquote') {
    return inlineMarkdown(block, baseUrl)
      .split('\n')
      .map((line) => `> ${line}`.trimEnd())
      .join('\n');
  }
  if (tag === 'pre' || /code-?block/i.test(block.getAttribute('class') ?? '')) {
    return codeBlock(block);
  }
  // Draft.js 的代码块常写成 `<div data-block><pre>…`：整块按代码输出，别退化成行内代码。
  const nestedPre = block.querySelector('pre');
  if (nestedPre) return codeBlock(nestedPre);
  const orderMap = mediaOrderMap(block);
  const videoContainers = xVideoContainers(block, null);
  const videos = videoContainers.map((container) => {
    const video = parseXVideo(
      container,
      baseUrl,
      orderMap.get(container) ?? orderMap.get(container.querySelector('video') ?? container) ?? 0,
    );
    video.tweetUrl = xStatusUrl(baseUrl, null, xStatusIdFromUrl(baseUrl));
    return video;
  });
  const images = collectImages(block, baseUrl, {
    skip: (img) => Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)),
    orderOf: (img) => orderMap.get(img) ?? 0,
  });
  const body = inlineMarkdown(block, baseUrl);
  const parts: string[] = [];
  if (body) parts.push(body);
  parts.push(...renderTweetMedia(images, videos, state));
  return parts.join('\n\n');
}

const X_MEDIA_TEXT_RE =
  /(?:https?:\/\/)?(?:(?:pbs|video)\.twimg\.com\/(?:media|card_img|ext_tw_video_thumb|amplify_video_thumb|tweet_video_thumb)\/|pic\.(?:x|twitter)\.com\/)[^\s<>"')\]]+/gi;
const X_MEDIA_VIEW_TEXT_RE =
  /(?:https?:\/\/)?(?:(?:www|mobile)\.)?(?:x|twitter)\.com\/[^\s<>"')\]]+\/(?:status\/\d+\/photo\/\d+|articles?\/[^/\s]+\/media\/\d+)[^\s<>"')\]]*/gi;

function isXMediaText(value: string): boolean {
  const text = value.trim();
  X_MEDIA_TEXT_RE.lastIndex = 0;
  return text.length > 0 && (X_MEDIA_TEXT_RE.test(text) || /^(?:https?:\/\/)?(?:pbs|video)\.twimg\.com\//i.test(text) || /^(?:https?:\/\/)?pic\.(?:x|twitter)\.com\//i.test(text));
}

function restorePlaceholders(text: string, parts: string[]): string {
  return text.replace(/\u0000(\d+)\u0000/g, (_, index: string) => parts[Number(index)] ?? '');
}

/**
 * 清理 X 长文章里混入的裸媒体 URL 文本。
 *
 * 只删 pbs/video.twimg.com 的 media / 头图 / 视频封面路径；正文真实插图
 * (`![...](...)`) 与正常外链先替换成占位符，不会被误删。重复的媒体链接
 * （链接文字本身就是媒体 URL）整条移除，普通外链保持原样。
 */
export function stripNakedXMediaUrls(markdown: string): string {
  if (!markdown) return markdown;
  const protectedParts: string[] = [];
  const protect = (value: string): string => {
    const token = `\u0000${protectedParts.length}\u0000`;
    protectedParts.push(value);
    return token;
  };

  // 代码块与行内代码优先保护：里面缩进/示例 URL 必须逐字保留。
  let text = markdown.replace(/```[\s\S]*?```|`[^`\n]*`/g, (match) => protect(match));
  // 正文原位视频标签整块保护：poster 就是 twimg 视频封面地址，
  // 不先保护会被 X_MEDIA_TEXT_RE 当成裸媒体 URL 删成 poster=""。
  text = text.replace(
    /<video\b[^>]*\/>|<video\b[^>]*>[\s\S]*?<\/video>/gi,
    (match) => protect(match),
  );
  // 真实插图优先保护，避免把图片地址当裸文本删掉。
  text = text.replace(/!\[[^\]]*\]\((?:[^()]|\([^)]*\))*\)/g, (match) => protect(match));
  // 普通链接：媒体 URL 作为链接文字时视为重复媒体链接，整条删除；其它链接保护。
  text = text.replace(/\[([^\]]*)\]\(([^)\s]+)\)/g, (match, label: string, href: string) => {
    const mediaHref = isXMediaText(href) || isXMediaViewerUrl(href);
    if (mediaHref && (!label.trim() || isXMediaText(label) || /^(?:image|图片)$/i.test(label.trim()))) {
      return '';
    }
    return protect(match);
  });
  text = text.replace(X_MEDIA_TEXT_RE, '').replace(X_MEDIA_VIEW_TEXT_RE, '');
  text = restorePlaceholders(text, protectedParts);
  return text
    // 只清理删除 URL 后留下的行尾空白；绝不删除行首缩进（代码块/引用可能依赖）。
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** 解析 X 长文章正文（标题、小标题、列表、代码块、行内原图、文内嵌推）。 */
export function parseXArticle(doc: Document, pageUrl: string, requireReadView = false): XArticleBody | null {
  const legacyRead = doc.querySelector('[data-testid="twitterArticleReadView"]');
  const legacyBody = doc.querySelector('[data-testid="longformRichTextComponent"]');
  const legacyTitle = doc.querySelector('[data-testid="twitter-article-title"]');
  let articleRoot: Element | null = legacyRead ?? legacyBody;
  let bodyRoot: Element | null = legacyBody ?? legacyRead;
  if (!articleRoot) {
    const main = doc.querySelector('main');
    const longform = xNewLongformRoot(doc);
    if (legacyTitle || (!longform && isXArticleUrl(pageUrl))) {
      // 旧版（含仅 twitter-article-title）与没有新版结构标记的 /article/ 路径按原有回退保持兼容。
      const articleEl = main?.querySelector('article') ?? doc.querySelector('article');
      if (articleEl) {
        articleRoot = articleEl;
        bodyRoot = articleEl;
      } else if (main?.querySelector('h1')) {
        articleRoot = main;
        bodyRoot = main;
      } else {
        return null;
      }
    } else if (longform) {
      // 新版 xds-layout 长文章：必须存在长文正文结构或路径特征，普通推文 <article> 不命中。
      articleRoot = longform.closest('article') ?? main ?? longform;
      bodyRoot = longform;
    } else {
      return null;
    }
  }
  const resolvedBodyRoot: Element = bodyRoot ?? articleRoot;

  const titleEl =
    articleRoot.querySelector(X_ARTICLE_TITLE) ??
    doc.querySelector(X_ARTICLE_TITLE) ??
    articleRoot.querySelector('h1:not([class*="sr-only"])') ??
    articleRoot.querySelector('h1') ??
    doc.querySelector('article h1');
  if (requireReadView && (!titleEl || !cleanText(titleEl) || (!legacyRead && !xNewLongformRoot(doc) && !legacyBody))) {
    return null;
  }
  const title =
    cleanText(titleEl) ||
    cleanText(doc.querySelector('h1:not([class*="sr-only"])')) ||
    cleanText(doc.querySelector('h1')) ||
    (doc.title ?? '').replace(/\s*\/\s*X\s*$/i, '').trim();

  const headerRoot = articleRoot.closest('article') ?? articleRoot;
  const oldAuthorScope = Array.from(headerRoot.querySelectorAll('[data-testid="User-Name"], [data-testid="UserName"]')).find(
    (el) => resolvedBodyRoot === headerRoot || !resolvedBodyRoot.contains(el),
  ) ?? null;
  const authorScope = headerRoot.querySelector('[data-article-part="author"]') ?? oldAuthorScope ?? findMainAuthorElement(headerRoot);
  const author = parseAuthor(authorScope);
  // 长文章作者头像位于 User-Name 兄弟节点 Tweet-User-Avatar，查找外层作者区/article 时排除文内嵌推与引用推。
  const articleHeaderScope =
    oldAuthorScope?.closest('article') ?? authorScope?.closest('article') ?? authorScope?.parentElement ?? articleRoot;
  const embeddedTweetSelector =
    '[data-testid="quoteTweet"], [data-testid*="quote" i], [role="article"], [data-navigation-stop], ' +
    '[data-testid="longformRichTextComponent"] [data-testid="tweet"]';
  const authorAvatarUrl =
    xAuthorAvatar(authorScope, pageUrl, null) ??
    xAuthorAvatar(articleHeaderScope, pageUrl, resolvedBodyRoot === articleHeaderScope ? null : resolvedBodyRoot, embeddedTweetSelector) ??
    xAuthorAvatar(articleRoot, pageUrl, resolvedBodyRoot === articleRoot ? null : resolvedBodyRoot, embeddedTweetSelector);

  const parts: string[] = [];
  const images: XImage[] = [];
  const seen = new Set<string>();
  const videoState = createXVideoRenderState();
  for (const block of articleBlocks(resolvedBodyRoot)) {
    // 主标题已经作为文章标题用于条目元信息，正文里绝不再重复一遍 h1
    //（标题容器既可能是整块，也可能是只包住 h1 的外壳）。
    if (titleEl && (block === titleEl || block.contains(titleEl) || titleEl.contains(block))) {
      continue;
    }
    // 新版长文章以整篇 article 为正文根时，跳过作者栏/时间栏，别把作者名与日期写进正文。
    if (
      authorScope &&
      (block === authorScope || block.contains(authorScope) || authorScope.contains(block))
    ) {
      continue;
    }
    const md = stripNakedXMediaUrls(articleBlockMarkdown(block, pageUrl, videoState)).trim();
    if (!md) continue;
    if (parts[parts.length - 1] === md) continue;
    parts.push(md);
    for (const image of collectImages(block, pageUrl, {
      skip: (img) => Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)),
    })) {
      if (seen.has(image.url)) continue;
      seen.add(image.url);
      images.push(image);
    }
  }
  // A cover-only view can have a title and header before the article body arrives.
  if (parts.length === 0 || (requireReadView && !parts.some((part) => !/^!\[[^\]]*\]\([^)]*\)$/.test(part)))) return null;

  // 封面：位于正文容器之外的媒体图（X Articles 头图）；正文已收录同一张时不重复。
  const coverImg = Array.from(articleRoot.querySelectorAll('img')).find(
    (img) =>
      isTweetMediaImage(img) &&
      !resolvedBodyRoot.contains(img) &&
      !img.closest(X_VIDEO_CONTAINER_SELECTOR),
  );
  const cover = coverImg ? imageFromElement(coverImg, pageUrl)?.url ?? null : null;
  const includeCover = Boolean(cover) && !seen.has(cover as string);
  // 头图只是条目封面，正文里不再写无意义的 `![封面](...)`；真需要时用空 alt。
  const markdown = stripNakedXMediaUrls(
    (includeCover ? `![](${cover})\n\n` : '') + parts.filter(Boolean).join('\n\n'),
  );

  const timeEl = Array.from(headerRoot.querySelectorAll('time[datetime]')).find(
    (el) => resolvedBodyRoot === headerRoot || !resolvedBodyRoot.contains(el),
  );
  let publishedAt = timeEl?.getAttribute('datetime') ?? null;
  if (!publishedAt) {
    publishedAt = xTimeInfo(headerRoot, resolvedBodyRoot === headerRoot ? null : resolvedBodyRoot, xRegions(headerRoot)).publishedAt ??
      xSnowflakeTime(xStatusIdFromUrl(pageUrl))?.toISOString() ?? null;
  }

  return {
    title: title || t('X 长文章'),
    markdown: markdown.trim(),
    images,
    videos: videoState.videos,
    cover,
    publishedAt,
    author,
    authorAvatarUrl,
    quoteAvatarUrls: videoState.quoteAvatarUrls,
  };
}

/* ------------------------------------------------------------------ */
/* 组装成 ExtractedArticle                                              */
/* ------------------------------------------------------------------ */

function markdownToPlain(markdown: string): string {
  return markdown
    .replace(/!\[[^\]]*\]\([^)]+\)/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/^#{1,6}\s+/gm, '')
    .replace(/^>\s?/gm, '')
    .replace(/^---+$/gm, '')
    .replace(/\*\*|__|\*|`/g, '')
    .replace(/[ \t]+/g, ' ')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function titleFromTweets(tweets: XTweet[], pageTitle: string): string {
  const first = tweets.find((tweet) => tweet.text)?.text ?? '';
  const line = first.split('\n').find((item) => item.trim()) ?? '';
  const plain = markdownToPlain(line).replace(/\s+/g, ' ').trim();
  if (plain) return plain;
  const fallback = pageTitle.replace(/\s*\/\s*X\s*$/i, '').trim();
  return fallback || t('X 推文');
}

/** 正文 Markdown 里残留的非内容图片（头像 / 表情）也一并删掉，绝不写进剪藏。 */
function stripXNonContentImageMarkdown(markdown: string): string {
  return markdown
    .replace(/!\[[^\]]*\]\((https?:\/\/[^)\s]+)\)/g, (match, url: string) =>
      isXNonContentImageUrl(url) ? '' : match,
    )
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/**
 * 把正文里的 #hashtag（链接化或纯文本）移到文末话题行，避免同一话题重复两遍。
 * 代码块 / 行内代码 / 图片 / 普通链接先保护，绝不误删。
 */
function stripXInlineHashtags(markdown: string): string {
  if (!markdown) return markdown;
  const protectedParts: string[] = [];
  const protect = (value: string): string => {
    const token = `\u0000${protectedParts.length}\u0000`;
    protectedParts.push(value);
    return token;
  };
  let text = markdown.replace(/```[\s\S]*?```|`[^`\n]*`/g, (match) => protect(match));
  text = text.replace(/!\[[^\]]*\]\((?:[^()]|\([^)]*\))*\)/g, (match) => protect(match));
  text = text.replace(/\[([^\]]*)\]\(([^)\s]+)\)/g, (match, label: string, href: string) => {
    if (/^#/.test(label) && /hashtag|%23/i.test(href)) return '';
    return protect(match);
  });
  text = text.replace(/(^|[\s(（【>])#[\p{L}\p{N}_]{1,50}/gu, '$1');
  text = restorePlaceholders(text, protectedParts);
  return text
    .replace(/[ \t]{2,}/g, ' ')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function xTweetCanonicalStatus(tweet: XTweet | null | undefined): string | null {
  if (!tweet?.id) return null;
  const handle = (tweet.handle ?? '').replace(/^@/, '').trim() || 'i';
  return `https://x.com/${handle}/status/${tweet.id}`;
}

/**
 * X 剪藏来源规范：详情页按当前 URL 的 status/文章标识定位对应帖子/文章；
 * 首页/搜索/个人页等列表地址一律取被保存推文自己的 `x.com/<handle>/status/<id>`，
 * 绝不把 `/home`、搜索页或带 query 的分享链接落成来源。
 */
function xCanonicalSourceUrl(
  pageUrl: string,
  tweets: XTweet[],
  options: { article?: boolean; fallbackHandle?: string | null } = {},
): string | null {
  if (options.article || isXArticleUrl(pageUrl)) {
    const article = canonicalXArticleUrl(pageUrl);
    if (article) return article;
  }
  const statusId = xStatusIdFromUrl(pageUrl);
  if (statusId) {
    const matched = tweets.find((tweet) => tweet.id === statusId);
    if (matched) return xTweetCanonicalStatus(matched);
    const direct = canonicalXStatusUrl(pageUrl, options.fallbackHandle ?? tweets[0]?.handle);
    if (direct) return direct;
  }
  // 列表页/单帖：只认实际被保存的那条推文的 status URL。
  for (const tweet of tweets) {
    const url = xTweetCanonicalStatus(tweet);
    if (url) return url;
  }
  return null;
}

function toExtracted(input: {
  title: string;
  author: string | null;
  publishedAt: string | null;
  markdown: string;
  cover: string | null;
  images: XImage[];
  videos?: ExtractedVideo[];
  meta: XMeta;
  pageUrl: string;
  sourceUrl: string | null;
  authorAvatarUrl?: string | null;
  quoteAvatarUrls?: string[];
}): ExtractedArticle {
  // 最终闸门：任何上游路径漏进来的头像 / UI 图标都不进入 Markdown 与下载清单。
  const images = input.images.filter((image) => !isXNonContentImageUrl(image.url));
  const baseMarkdown = stripXNonContentImageMarkdown(input.markdown);
  const hashtags = extractXHashtags(baseMarkdown);
  const bodyMarkdown = hashtags.length > 0 ? stripXInlineHashtags(baseMarkdown) : baseMarkdown;
  // 元信息行排在标题下方（Markdown 顶部）；话题只保留文末唯一一行。
  const holder = { markdown: bodyMarkdown, text: '' };
  applyArticleMeta(
    holder,
    {
      authors: input.author ? [input.author] : [],
      organizations: [],
      columnName: null,
      publishedAt: normalizeMetaDate(input.publishedAt) ?? input.publishedAt,
      submittedAt: null,
      modifiedAt: null,
      keywords: [],
      topics: hashtags,
      doi: null,
      citation: null,
    },
    { metaPosition: input.meta.kind === 'article' ? 'none' : 'prepend', includeKeywords: false, includeCitation: false, includeTags: true },
  );
  const markdown = input.meta.kind === 'article' ? `<!--fullfold-x-article-->\n\n${holder.markdown}` : holder.markdown;
  const plain = markdownToPlain(bodyMarkdown).replace(/ *<!--fullfold-quote-avatar:[^\n]*?-->/g, '');
  const metaPlain = holder.text;
  const excerptSource = plain || markdownToPlain(baseMarkdown);
  const inlineImages = images.map((image) => image.url);
  const videos = (input.videos ?? []).map((video) => ({
    ...video,
    pageUrl: video.pageUrl || input.pageUrl,
  }));
  // 纯视频无配图时，条目封面用视频封面兜底。
  const cover =
    input.cover && !isXNonContentImageUrl(input.cover)
      ? input.cover
      : inlineImages[0] ?? videos.find((video) => video.poster)?.poster ?? null;
  return {
    title: input.title,
    author: input.author,
    published_at: input.publishedAt,
    excerpt: excerptSource.slice(0, 200) || null,
    site: 'x.com',
    cover,
    markdown,
    // 静态 Markdown 结果不写正文 HTML：桌面端「网页快照」由活页面链路生成的
    // `snapshotHtml`（主栏切片 + CSSOM）提供；这里留空，避免后台把 Markdown
    // 临时转成的替身页冒充网页快照。
    html: '',
    text: metaPlain ? `${plain}\n${metaPlain}`.trim() : plain,
    inlineImages,
    videos,
    wordCount: plain.length,
    // X 必须显式给规范来源（拿不到时为空串），绝不让载荷回退到 x.com/home 或列表页。
    sourceUrl: input.sourceUrl ?? '',
    xMeta: input.meta,
    ...(input.authorAvatarUrl ? { authorAvatarUrl: input.authorAvatarUrl } : {}),
    ...(input.quoteAvatarUrls?.length ? { quoteAvatarUrls: input.quoteAvatarUrls } : {}),
  };
}

/**
 * 从 X 推文 Markdown 提取 `#hashtag`（链接化话题 + 纯文本话题），按出现顺序去重。
 * 代码块 / 行内代码里的 `#` 注释不是话题，先剥离再匹配。
 */
export function extractXHashtags(markdown: string): string[] {
  if (!markdown) return [];
  const withoutCode = markdown
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`[^`\n]*`/g, ' ');
  const seen = new Set<string>();
  const out: string[] = [];
  const add = (raw: string): void => {
    const tag = raw
      .replace(/^#+/, '')
      .replace(/[.,;:!?，。；：！？)）\]】}"'”’]+$/g, '')
      .trim()
      .slice(0, 50);
    if (!tag) return;
    const key = tag.toLowerCase();
    if (seen.has(key)) return;
    seen.add(key);
    out.push(tag);
  };
  for (const match of withoutCode.matchAll(/\[#([^\]]{1,60})\]\(([^)]*)\)/g)) {
    const href = match[2] ?? '';
    if (/hashtag|%23/i.test(href)) add(match[1] ?? '');
  }
  for (const match of withoutCode.matchAll(/(?:^|[\s(（【>])#([\p{L}\p{N}_]{1,50})/gu)) {
    add(match[1] ?? '');
  }
  return out.slice(0, 30);
}

/* ------------------------------------------------------------------ */
/* 静态入口（屏幕里已有的内容）                                          */
/* ------------------------------------------------------------------ */

function threadMeta(
  tweets: XTweet[],
  kind: XPageKind,
  truncated: boolean,
  max = X_MAX_THREAD,
): XMeta {
  return {
    kind,
    count: tweets.length,
    truncated,
    notice: truncated
      ? tf('该长串超过 {0} 条上限，已保存前 {1} 条同作者推文，其余可在原帖继续查看。', max, max)
      : undefined,
    handle: tweets[0]?.handle ?? null,
  };
}

/** 把已收齐的推文（静态或活页面采集）组装成最终剪藏结果。 */
export function buildXThreadArticle(
  pageUrl: string,
  pageTitle: string,
  tweets: XTweet[],
  meta: XMeta,
): ExtractedArticle | null {
  if (tweets.length === 0) return null;
  const videoState = createXVideoRenderState();
  const markdown = renderXThread(tweets, meta.count, videoState);
  const images: XImage[] = [];
  const seen = new Set<string>();
  for (const tweet of tweets) {
    for (const image of [...tweet.images, ...(tweet.quote?.images ?? [])]) {
      if (seen.has(image.url)) continue;
      seen.add(image.url);
      images.push(image);
    }
    for (const card of [tweet.card, tweet.quote?.card]) {
      const cardImage = card?.image;
      if (!cardImage || seen.has(cardImage)) continue;
      seen.add(cardImage);
      images.push({ url: cardImage, alt: card?.title ?? '' });
    }
  }

  return toExtracted({
    title: titleFromTweets(tweets, pageTitle),
    author: authorLabel(tweets[0].displayName, tweets[0].handle) ?? xHandleFromUrl(pageUrl),
    publishedAt: tweets[0].publishedAt,
    markdown,
    cover: images[0]?.url ?? null,
    images,
    videos: videoState.videos,
    meta,
    pageUrl,
    sourceUrl: xCanonicalSourceUrl(pageUrl, tweets),
    authorAvatarUrl: tweets[0]?.avatarUrl ?? null,
    quoteAvatarUrls: videoState.quoteAvatarUrls,
  });
}

/** Dedicated long-article extraction used by background detail tabs. Never falls back to a post. */
export function extractXArticleFromDocument(
  pageUrl: string,
  doc: Document,
  requireReadView = false,
): ExtractedArticle | null {
  if (!isXUrl(pageUrl)) return null;
  const article = parseXArticle(doc, pageUrl, requireReadView);
  if (!article?.markdown) return null;
  const extracted = toExtracted({
    title: article.title,
    author: authorLabel(article.author.displayName, article.author.handle ?? xHandleFromUrl(pageUrl)),
    publishedAt: article.publishedAt,
    markdown: article.markdown,
    cover: article.cover,
    images: article.images,
    videos: article.videos,
    meta: { kind: 'article', count: 1, truncated: false },
    pageUrl,
    sourceUrl:
      xCanonicalSourceUrl(pageUrl, [], {
        article: true,
        fallbackHandle: article.author.handle ?? xHandleFromUrl(pageUrl),
      }) ?? canonicalXArticleUrl(pageUrl),
    authorAvatarUrl: article.authorAvatarUrl,
    quoteAvatarUrls: article.quoteAvatarUrls,
  });
  attachXMediaViewerImages(extracted, doc, pageUrl);
  return extracted;
}

/** 静态解析整页：长文章 → 长串 → 单帖。拿不到内容返回 null，由调用方给兜底提示。 */
export function extractXFromDocument(
  pageUrl: string,
  pageTitle: string,
  doc: Document,
  options: XExtractOptions = {},
): ExtractedArticle | null {
  if (!isXUrl(pageUrl)) return null;

  if (isXArticleDocument(doc) || isXArticleUrl(pageUrl)) {
    const extracted = extractXArticleFromDocument(pageUrl, doc);
    if (extracted) return extracted;
  }

  const max = Math.max(1, options.maxThread ?? X_MAX_THREAD);
  // 所有推文查询严格限定在 X 主栏，侧栏/悬浮层里的推文永不参与长串拼接。
  const articles = xTweetArticles(doc);
  if (articles.length === 0) return null;

  // 列表页（首页 / 搜索 / 个人主页）绝不去拼假长串，只按单帖处理。
  const detail = isXDetailUrl(pageUrl);
  const statusId = xStatusIdFromUrl(pageUrl);
  const { entries, mainIndex } = orderXThread(articles, statusId, Number.MAX_SAFE_INTEGER);
  const ordered = detail ? entries : [articles[Math.max(mainIndex, 0)]];
  const total = ordered.length;
  const visible = ordered.slice(0, max);
  const tweets = visible
    .map((entry) => parseXTweet(entry, pageUrl))
    .filter((tweet): tweet is XTweet => tweet !== null);
  if (tweets.length === 0) return null;

  const truncated = total > max;
  const kind: XPageKind = total > 1 ? 'thread' : 'post';
  const article = buildXThreadArticle(pageUrl, pageTitle, tweets, threadMeta(tweets, kind, truncated, max));
  if (article) attachXMediaViewerImages(article, doc, pageUrl);
  return article;
}

/** X 页面找不到正文时的中文兜底提示（未登录 / 登录墙 / 列表页 / 还没渲染出来）。 */
export function xEmptyStateMessage(doc: Document, pageUrl: string): string {
  const loginWall = Boolean(
    doc.querySelector(
      '[data-testid="loginButton"], [data-testid="LoginForm_Login_Button"], ' +
        'a[href="/login"], a[href*="/i/flow/login"], [aria-label="Sign in"], [aria-label="登录"]',
    ),
  );
  if (loginWall) {
    return t('当前页面需要先登录 X 才能读取完整推文，登录后再点一次剪藏即可。');
  }
  if (isXUrl(pageUrl) && !isXDetailUrl(pageUrl)) {
    return NON_DETAIL_MESSAGE;
  }
  if (isXArticleUrl(pageUrl)) {
    return t('当前页面未加载完整 X 长文章，请先在浏览器打开原文并等正文出现后重试。');
  }
  return t('当前页面未加载完整推文，请先在浏览器打开原帖或登录 X 后重试。');
}

/* ------------------------------------------------------------------ */
/* 活页面：展开长帖 + 轻滚补全长串                                       */
/* ------------------------------------------------------------------ */

export interface XScrollEnv {
  scrollY(): number;
  scrollTo(y: number): void;
  viewportHeight(): number;
  sleep(ms: number): Promise<void>;
}

function authorOfArticle(article: Element): string | null {
  const quoteRoot = findQuoteRoot(article);
  const author = parseAuthor(findMainAuthorElement(article));
  if (author.handle) return author.handle;
  const timeInfo = xTimeInfo(article, quoteRoot, xRegions(article, quoteRoot));
  return timeInfo.handleFromTime;
}

/**
 * 安全展开控件判定：只允许非锚点的 `button` / `[role="button"]`。
 * 绝不点击任何 `a[href]`（X 部分「显示更多」本身就是指向本推文的链接，
 * 点击会触发整页导航/重载并销毁 executeScript 执行上下文，导致提取结果丢失）。
 */
export function isSafeShowMoreControl(el: Element): boolean {
  const html = el as HTMLElement;
  if (!html.matches('button, [role="button"]')) return false;
  // 自身或祖先是带 href 的链接，点击可能触发页面导航。
  if (html.closest('a[href]')) return false;
  // 后代里包着链接的控件同样不点，避免事件冒泡/默认行为跳走。
  if (html.querySelector('a[href]')) return false;
  return SHOW_MORE_TEXT_RE.test(text(html).replace(/\s+/g, ' '));
}

/**
 * 「显示更多」只在指定推文内部找，绝不点击任何锚点或含锚点的控件。
 */
function showMoreLinks(article: Element): HTMLElement[] {
  const quoteRoot = findQuoteRoot(article);
  const out: HTMLElement[] = [];
  for (const el of Array.from(
    article.querySelectorAll(
      'button, [role="button"], [data-testid="tweet-text-show-more-link"], ' +
        '[data-testid*="show-more" i], [id$="-more"], [aria-label*="Show more" i], [aria-label*="显示更多"]',
    ),
  )) {
    if (quoteRoot && quoteRoot.contains(el)) continue;
    if (out.some((parent) => parent.contains(el))) continue;
    if (!isSafeShowMoreControl(el)) continue;
    out.push(el as HTMLElement);
  }
  return out;
}

/**
 * 安全展开同作者推文里未跳页的「显示更多」：只在传入的长串推文里点，
 * 只有展开前后文本确实变长才计入 opened。
 */
export async function expandXShowMore(
  articles: Element[],
  env: XScrollEnv,
  pauseMs = 220,
): Promise<number> {
  let opened = 0;
  for (const article of articles) {
    for (const button of showMoreLinks(article)) {
      // 双重保险：任何锚点（含祖先是 a[href]）都绝不点击。
      if (!isSafeShowMoreControl(button) || button.closest('a[href]')) continue;
      const scope = button.closest('article') ?? article;
      const before = text(scope).length;
      try {
        button.click();
      } catch {
        continue;
      }
      await env.sleep(pauseMs);
      if (text(scope).length > before) opened += 1;
    }
  }
  return opened;
}

/** 从当前 DOM 取出「锁定作者」的连续长串节点：主帖上方同作者父推文 + 主帖 + 下方连续同作者。 */
function threadSlice(
  doc: Document,
  statusId: string | null,
  expectedHandle: string | null,
): { elements: Element[]; boundary: boolean } {
  const articles = xTweetArticles(doc);
  if (articles.length === 0 || !expectedHandle) return { elements: [], boundary: true };

  let mainIndex = -1;
  if (statusId) {
    mainIndex = articles.findIndex((article) =>
      statusLinksOutsideQuote(article).some((href) =>
        new RegExp(`/status/${statusId}(?:[?#/]|$)`).test(href),
      ),
    );
  }
  if (mainIndex < 0) {
    // 主帖已被虚拟滚动卸载：只信外层锁定的作者，绝不按 articles[0] 重新推断。
    // 如果连当前首条都不是同作者，说明已经滑进评论区，立刻收束。
    const first = articles[0];
    if (!sameAuthor(authorOfArticle(first), expectedHandle)) {
      return { elements: [], boundary: true };
    }
    // 同作者也可能是在评论区回复网友：非自回复提示同样立即截断，绝不越界拼接。
    const firstReply = text(first).match(X_REPLY_TO_RE);
    if (firstReply && !sameAuthor(`@${firstReply[1]}`, expectedHandle)) {
      return { elements: [], boundary: true };
    }
    mainIndex = 0;
  }

  const elements: Element[] = [articles[mainIndex]];
  for (let i = mainIndex - 1; i >= 0; i -= 1) {
    if (!sameAuthor(authorOfArticle(articles[i]), expectedHandle)) break;
    elements.unshift(articles[i]);
  }
  for (let i = mainIndex + 1; i < articles.length; i += 1) {
    if (xBoundaryBetween(articles[i - 1], articles[i], expectedHandle)) {
      return { elements, boundary: true };
    }
    if (!sameAuthor(authorOfArticle(articles[i]), expectedHandle)) {
      return { elements, boundary: true };
    }
    elements.push(articles[i]);
  }
  return { elements, boundary: false };
}

/** 主帖下方第一条非同作者推文即长串边界；作者句柄由调用方锁定。 */
function contiguousThread(
  doc: Document,
  baseUrl: string,
  statusId: string | null,
  expectedHandle: string | null,
): { tweets: XTweet[]; elements: Element[]; boundary: boolean } {
  const slice = threadSlice(doc, statusId, expectedHandle);
  const tweets: XTweet[] = [];
  const elements: Element[] = [];
  for (const element of slice.elements) {
    const parsed = parseXTweet(element, baseUrl);
    if (parsed) {
      tweets.push(parsed);
      elements.push(element);
    }
  }
  return { tweets, elements, boundary: slice.boundary };
}

/**
 * 活页面长串采集：先展开当前同作者推文，再边轻滚边按 statusId 累积去重。
 *
 * X 时间线是虚拟滚动，滚出视口的推文会从 DOM 卸载，所以必须每一轮把**从主帖开始的
 * 连续同作者**推文抓出来累积；一旦出现非同作者（评论、广告、推荐）立刻判定到边界，
 * 不再继续下滚，避免把作者在评论区回复网友的散帖拼进正文。
 * 结束后用 `try/finally` 把用户送回原位置（即时滚动，不用 smooth，防止被断在半路）。
 */
export async function collectXThreadLive(
  doc: Document,
  baseUrl: string,
  env: XScrollEnv,
  options: XExtractOptions = {},
  onProgress?: (progress: XProgress) => void,
): Promise<{ tweets: XTweet[]; meta: XMeta; expanded: number; scrolled: boolean; truncated: boolean }> {
  const max = Math.max(1, options.maxThread ?? X_MAX_THREAD);
  const startY = env.scrollY();
  const statusId = xStatusIdFromUrl(baseUrl);
  const detail = isXDetailUrl(baseUrl);
  const canExpand = options.expandThread !== false;

  const articles = xTweetArticles(doc);
  const ordered = orderXThread(articles, statusId, Number.MAX_SAFE_INTEGER);
  // 外层锁定一次作者：之后无论 DOM 怎么回收，都不再重新推断
  const handle = ordered.entries.length > 0 ? authorOfArticle(ordered.entries[0]) : null;

  let list: XTweet[] = [];
  let expanded = 0;
  let scrolled = false;
  let truncated = false;
  let boundary = false;
  // 已收集链尾的去重键：下一轮只接受 DOM 中紧接在它之后的续帖，避免跳步越界拼接。
  let chainTailKey: string | null = null;
  // 已切片推文的签名（正文长度 + 配图数 + 引用有无）：任一变化都重新序列化。
  const capturedSignatures = new Map<string, string>();

  const seedFromDom = (): { tweets: XTweet[]; elements: Element[]; boundary: boolean } => {
    if (!handle) return { tweets: [], elements: [], boundary: true };
    return contiguousThread(doc, baseUrl, statusId, handle);
  };

  /** 在节点被虚拟列表卸载前同步切片；签名不变时跳过，避免重复开销。 */
  const captureSlicesFrom = (tweets: XTweet[], elements: Element[]): void => {
    const capture = options.captureSlice;
    if (!capture) return;
    for (let i = 0; i < tweets.length; i += 1) {
      const element = elements[i];
      if (!element) continue;
      const key = xTweetKey(tweets[i]);
      const signature = `${tweets[i].text.length}|${tweets[i].images.length}|${tweets[i].quote ? 1 : 0}`;
      if (capturedSignatures.get(key) === signature) continue;
      const result = capture(element);
      // 以当前 DOM 的签名记账：外部回调哪怕不回报配图/引用，也不会每轮重复切片。
      if (result) capturedSignatures.set(key, signature);
    }
  };

  const applyBatch = (batch: XTweet[]): { added: number; updated: number; overflow: boolean } => {
    // 链尾仍在视窗里时，只接受它之后的续帖（更早的同作者推文已经收过或是游离片段）。
    let accepted = batch;
    if (chainTailKey) {
      const tailAt = batch.findIndex((tweet) => xTweetKey(tweet) === chainTailKey);
      if (tailAt >= 0) accepted = batch.slice(tailAt);
    }
    const merged = mergeXThread(list, accepted, max);
    list = merged.list;
    chainTailKey = list.length > 0 ? xTweetKey(list[list.length - 1]) : null;
    return { added: merged.added, updated: merged.updated, overflow: merged.overflow };
  };

  try {
    // 列表页：只取当前主帖单条，绝不下滚
    if (!detail) {
      const single = ordered.entries[0] ? parseXTweet(ordered.entries[0], baseUrl) : null;
      if (single) list = [single];
      onProgress?.({ stage: 'done', count: list.length, truncated: false });
      return {
        tweets: list,
        meta: threadMeta(list, 'post', false, max),
        expanded: 0,
        scrolled: false,
        truncated: false,
      };
    }

    // 先展开屏幕里已有的同作者推文，再建 seed，避免「展开后正文被去重丢弃」
    if (canExpand && handle) {
      onProgress?.({ stage: 'expand', count: ordered.entries.length, truncated: false });
      expanded = await expandXShowMore(
        ordered.entries.filter((entry) => sameAuthor(authorOfArticle(entry), handle)),
        env,
      );
    }

    const seed = seedFromDom();
    const first = applyBatch(seed.tweets);
    captureSlicesFrom(seed.tweets, seed.elements);
    truncated = first.overflow || seed.tweets.length > max;
    boundary = seed.boundary;
    let idleRounds = 0;
    // 已经收满 30 条时再给一次探查机会，用来区分「恰好 30 条」和「超过 30 条」
    let probeUsed = false;

    for (let round = 0; round < 18 && canExpand; round += 1) {
      if (boundary) break;
      if (list.length >= max) {
        if (truncated || probeUsed) break;
        probeUsed = true;
      } else if (shouldStopXScroll({ count: list.length, max, idleRounds })) {
        break;
      }

      const step = Math.max(240, Math.round(env.viewportHeight() * 0.85));
      env.scrollTo(env.scrollY() + step);
      scrolled = true;
      await env.sleep(420);

      // 先按锁定作者取出当前连续长串范围内的节点，只在这批节点里展开，绝不点评论区
      const fresh = threadSlice(doc, statusId, handle);
      boundary = fresh.boundary;
      let roundExpanded = 0;
      if (fresh.elements.length > 0 && fresh.elements.length <= max) {
        roundExpanded = await expandXShowMore(fresh.elements, env);
      }
      if (roundExpanded > 0) {
        expanded += roundExpanded;
        // 展开后重新解析，完整正文这一轮就写回，而不是等下一轮甚至丢掉
        const reseeded = seedFromDom();
        boundary = reseeded.boundary;
        captureSlicesFrom(reseeded.tweets, reseeded.elements);
        const merged = applyBatch(reseeded.tweets);
        truncated = truncated || merged.overflow || reseeded.tweets.length > max;
        idleRounds = merged.added === 0 && merged.updated === 0 ? idleRounds + 1 : 0;
      } else {
        const reseeded = seedFromDom();
        captureSlicesFrom(reseeded.tweets, reseeded.elements);
        const merged = applyBatch(reseeded.tweets);
        truncated = truncated || merged.overflow;
        idleRounds = merged.added === 0 && merged.updated === 0 ? idleRounds + 1 : 0;
      }
      const current = seedFromDom();
      if (current.tweets.length > max) truncated = true;
      onProgress?.({ stage: 'collect', count: list.length, truncated });
    }
  } finally {
    // 即时滚动恢复，smooth 会在回程半路被打断
    env.scrollTo(startY);
  }

  if (detail && threadSlice(doc, statusId, handle).elements.length > max) truncated = true;
  const visible = list.slice(0, max);
  onProgress?.({ stage: 'done', count: visible.length, truncated });
  return {
    tweets: visible,
    meta: threadMeta(visible, visible.length > 1 ? 'thread' : 'post', truncated, max),
    expanded,
    scrolled,
    truncated,
  };
}

/** 活页面的「轻量探测」：只判断页面类型，不滚动、不点击。 */
export function detectXPageKind(doc: Document, pageUrl: string): XPageKind | null {
  if (!isXUrl(pageUrl)) return null;
  if (isXArticleDocument(doc) || isXArticleUrl(pageUrl)) return 'article';
  const articles = xTweetArticles(doc);
  if (articles.length === 0) return null;
  if (!isXDetailUrl(pageUrl)) return 'post';
  const statusId = xStatusIdFromUrl(pageUrl);
  const { entries } = orderXThread(articles, statusId, Number.MAX_SAFE_INTEGER);
  return entries.length > 1 ? 'thread' : 'post';
}

export const X_KIND_LABELS: Record<XPageKind, string> = {
  article: t('X 长文章'),
  thread: t('X 连续长串'),
  post: t('X 推文'),
};
