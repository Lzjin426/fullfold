import { t, tf } from './i18n';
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
import { MAX_ARTICLE_VIDEOS, videoTag, type ExtractedVideo } from './inlineVideo';
import { X_MEDIA_HOSTS, upgradeXImageUrl } from './imageResolve';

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

/** 视频播放器容器：videoPlayer 通常包住 videoComponent 与 <video>。 */
const X_VIDEO_CONTAINER_SELECTOR = '[data-testid="videoPlayer"], [data-testid="videoComponent"]';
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

/** 页面本体是不是 X 长文章（X Articles）。 */
export function isXArticleDocument(doc: Document): boolean {
  return Boolean(
    doc.querySelector('[data-testid="twitterArticleReadView"], [data-testid="longformRichTextComponent"]'),
  );
}

/** 页面里是否有可解析的推文 / 长文章。 */
export function hasXContent(doc: Document): boolean {
  return Boolean(
    xTweetArticles(doc).length > 0 ||
      doc.querySelector('[data-testid="twitterArticleReadView"]') ||
      doc.querySelector('[data-testid="twitter-article-title"]'),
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

/** 推文查询统一作用域：严格限定在 X 主栏，绝不扫侧栏、悬浮层与推荐列。 */
export function xTweetRoot(doc: Document): ParentNode {
  return doc.querySelector('[data-testid="primaryColumn"]') ?? doc;
}

/** X 在不同登录态和原帖视图里会交替使用 data-testid 或 ARIA 语义标记。 */
export function xTweetArticles(doc: Document): Element[] {
  const root = xTweetRoot(doc);
  const seen = new Set<Element>();
  const out: Element[] = [];
  for (const article of Array.from(root.querySelectorAll('[data-testid="tweet"], [role="article"]'))) {
    if (seen.has(article)) continue;
    // X 的无障碍树有时把 role=article 放在推文外壳上，里面还会嵌套带
    // data-testid 的节点。只保留最外层候选，避免一条推文被拆成两条。
    if (article.parentElement?.closest('[data-testid="tweet"], [role="article"]')) continue;
    if (!article.querySelector('[data-testid="tweetText"], time[datetime], [data-testid="User-Name"], img[src*="pbs.twimg.com"], video')) continue;
    seen.add(article);
    out.push(article);
  }
  return out;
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

/** 一条推文里最外层的视频容器（videoPlayer 包 videoComponent 包 video，只取最外层一次）。 */
function xVideoContainers(root: Element, exclude: Element | null): Element[] {
  const containers = new Set<Element>();
  for (const el of Array.from(root.querySelectorAll(`video, ${X_VIDEO_CONTAINER_SELECTOR}`))) {
    if (exclude && (el === exclude || exclude.contains(el))) continue;
    const container = el.closest(X_VIDEO_CONTAINER_SELECTOR) ?? el;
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

function parseAuthor(scope: Element | null): { displayName: string | null; handle: string | null } {
  if (!scope) return { displayName: null, handle: null };
  const raw = text(scope).replace(/\s+/g, ' ');
  // 真实 X 的 User-Name 是「显示名 span + @handle span」，textContent 之间可能完全没有空格，
  // 所以优先找内容就是 @handle 的那个 span，再退回正则。
  const spanTexts = Array.from(scope.querySelectorAll('span')).map((span) => text(span));
  const handleSpan = spanTexts.find((value) => /^@[A-Za-z0-9_]{1,20}$/.test(value)) ?? null;
  const handleMatch = raw.match(/@([A-Za-z0-9_]{1,20})/);
  const handle = handleSpan ?? (handleMatch ? `@${handleMatch[1]}` : null);
  // 显示名取第一段 span 的文本，去掉可能夹带的 @handle，别把头像旁的用户名拼进来。
  let displayName: string | null = (scope.querySelector('span')?.textContent ?? '').replace(/\s+/g, ' ').trim();
  if (handle) displayName = displayName.replace(handle, '').trim();
  displayName = displayName.replace(/^@\S+$/, '').trim();
  if (!displayName || /^@/.test(displayName) || displayName === handle) displayName = null;
  return { displayName, handle };
}

/**
 * 引用推文的容器。
 *
 * 真实 X DOM 里引用推一定含被引用作者的 `User-Name`、`time[datetime]` 与正文或媒体图，
 * 且它的作者行不是主帖自己的 `User-Name`。所以这里只排除「包住主帖作者行」的外壳，
 * 绝不再用 `time[datetime]` 一刀切（否则真实引用推几乎全部漏拆）。
 */
function findQuoteRoot(article: Element): Element | null {
  const mainUserName = article.querySelector('[data-testid="User-Name"]');
  const candidates = Array.from(
    article.querySelectorAll('[data-testid="quoteTweet"], [role="link"]'),
  );
  for (const candidate of candidates) {
    if (candidate === article) continue;
    const userName = candidate.querySelector('[data-testid="User-Name"]');
    if (!userName) continue;
    if (mainUserName && candidate.contains(mainUserName)) continue;
    // 一个引用容器里只应有一个作者行；出现两个说明它包住了主帖，跳过。
    if (candidate.querySelectorAll('[data-testid="User-Name"]').length > 1) continue;
    const hasText = Boolean(candidate.querySelector('[data-testid="tweetText"]'));
    const hasMedia = Boolean(
      candidate.querySelector('img[src*="pbs.twimg.com/media/"]') ??
        candidate.querySelector(X_VIDEO_CONTAINER_SELECTOR),
    );
    const hasCard = Boolean(candidate.querySelector('[data-testid="card.wrapper"]'));
    if (!hasText && !hasMedia && !hasCard) continue;
    return candidate;
  }
  return null;
}

function parseQuotedTweet(quoteRoot: Element, baseUrl: string): XQuotedTweet {
  const { displayName, handle } = parseAuthor(quoteRoot.querySelector('[data-testid="User-Name"]'));
  const author = displayName && handle ? `${displayName} (${handle})` : handle ?? displayName;
  const textNodes = Array.from(quoteRoot.querySelectorAll('[data-testid="tweetText"]'));
  const body = collapse(textNodes.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));
  const card = parseLinkCard(quoteRoot, null, baseUrl);
  const statusLink = quoteRoot.querySelector('a[href*="/status/"]');
  const statusId = statusLink?.getAttribute('href')?.match(/\/status\/(\d+)/)?.[1] ?? null;
  const url = statusId ? absolutize(`/${(handle ?? 'i').replace(/^@/, '')}/status/${statusId}`, baseUrl) : null;
  const publishedAt = quoteRoot.querySelector('time[datetime]')?.getAttribute('datetime') ?? null;
  const orderMap = mediaOrderMap(quoteRoot);
  const videoContainers = xVideoContainers(quoteRoot, null);
  const videos = videoContainers.map((container) => {
    const video = parseXVideo(container, baseUrl, orderMap.get(container) ?? 0);
    video.tweetUrl = url;
    return video;
  });
  // 卡片封面已经由卡片自己渲染，别再当普通配图重复塞一遍；视频封面归视频条目。
  const images = collectImages(quoteRoot, baseUrl, {
    skip: (img) => Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)),
    orderOf: (img) => orderMap.get(img) ?? 0,
  }).filter((image) => image.url !== card?.image);
  return { author, text: body, images, videos, url, publishedAt, card };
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

function parseLinkCard(article: Element, quoteRoot: Element | null, baseUrl: string): XLinkCard | null {
  const root =
    firstOutside(article, '[data-testid="card.wrapper"]', quoteRoot) ??
    firstOutside(article, '[data-testid="card.layoutLarge.media"]', quoteRoot)?.closest('[data-testid="card.wrapper"]') ??
    null;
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
    'img[src*="profile_images"], img[data-src*="profile_images"]',
  ];
  for (const selector of tiers) {
    for (const img of Array.from(root.querySelectorAll(selector))) {
      if (exclude && (img === exclude || exclude.contains(img))) continue;
      if (excludeSelector && img.closest(excludeSelector)) continue;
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
        return absolute;
      }
    }
  }
  return null;
}

/** 解析一条推文（主帖、长串中的一条、文内嵌推都用它）。 */
export function parseXTweet(article: Element, baseUrl: string): XTweet | null {
  const quoteRoot = findQuoteRoot(article);
  const { displayName, handle } = parseAuthor(firstOutside(article, '[data-testid="User-Name"]', quoteRoot));

  const textNodes = Array.from(article.querySelectorAll('[data-testid="tweetText"]')).filter(
    (node) => !quoteRoot || !quoteRoot.contains(node),
  );
  const body = collapse(textNodes.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));
  const card = parseLinkCard(article, quoteRoot, baseUrl);

  const timeEl =
    Array.from(article.querySelectorAll('time[datetime]')).find(
      (node) => !quoteRoot || !quoteRoot.contains(node),
    ) ?? null;
  const publishedAt = timeEl?.getAttribute('datetime') ?? null;
  const timeLink = timeEl?.closest('a[href*="/status/"]') ?? null;
  const fallbackLink = Array.from(article.querySelectorAll('a[href*="/status/"]')).find(
    (node) => !quoteRoot || !quoteRoot.contains(node),
  );
  const idMatch = (timeLink ?? fallbackLink)?.getAttribute('href')?.match(/\/status\/(\d+)/) ?? null;
  const statusId = idMatch ? idMatch[1] : null;
  const tweetUrl = xStatusUrl(baseUrl, handle, statusId);

  const orderMap = mediaOrderMap(article);
  const videoContainers = xVideoContainers(article, quoteRoot);
  const videos = videoContainers.map((container) => {
    const video = parseXVideo(container, baseUrl, orderMap.get(container) ?? 0);
    video.tweetUrl = tweetUrl;
    return video;
  });

  const mainImages = collectImages(article, baseUrl, {
    // 引用推配图、视频封面各归各家，绝不重复进主帖图集。
    skip: (img) =>
      Boolean(quoteRoot?.contains(img)) || Boolean(img.closest(X_VIDEO_CONTAINER_SELECTOR)),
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
  const handle = parseAuthor(firstOutside(articles[mainIndex], '[data-testid="User-Name"]', findQuoteRoot(articles[mainIndex]))).handle;
  const entries: Element[] = [articles[mainIndex]];
  for (let i = mainIndex - 1; i >= 0 && entries.length < max; i -= 1) {
    const candidate = parseAuthor(firstOutside(articles[i], '[data-testid="User-Name"]', findQuoteRoot(articles[i]))).handle;
    if (!sameAuthor(candidate, handle)) break;
    entries.unshift(articles[i]);
  }
  for (let i = mainIndex + 1; i < articles.length && entries.length < max; i += 1) {
    if (xBoundaryBetween(articles[i - 1], articles[i], handle)) break;
    const candidate = parseAuthor(firstOutside(articles[i], '[data-testid="User-Name"]', findQuoteRoot(articles[i]))).handle;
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
}

export function createXVideoRenderState(): XVideoRenderState {
  return { next: 1, videos: [] };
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
  lines.push(tf('> **引用{0}**{1}', quote.author ? ` ${quote.author}` : t('推文'), original));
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
const X_CODE_BLOCK_CLASS_RE = /code-?block/i;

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

function isSemanticBlock(el: Element): boolean {
  if (SEMANTIC_BLOCK_TAGS.has(el.tagName)) return true;
  if (/^H[1-6]$/.test(el.tagName)) return true;
  if (el.matches('article[data-testid="tweet"]')) return true;
  if (el.matches('[data-testid="quoteTweet"]')) return true;
  if (el.matches('[role="link"]') && el.querySelector('[data-testid="tweetText"]')) return true;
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
  return out;
}

function articleBlockMarkdown(
  block: Element,
  baseUrl: string,
  state: XVideoRenderState,
): string {
  if (block.matches('article[data-testid="tweet"]')) {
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
      },
      state,
    );
  }
  // 文内嵌入的另一条推文：整块收成引用块，绝不和正文混成平级段落。
  if (block.matches('[data-testid="quoteTweet"]') || (block.matches('[role="link"]') && block.querySelector('[data-testid="tweetText"]'))) {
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
    const video = parseXVideo(container, baseUrl, orderMap.get(container) ?? 0);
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
export function parseXArticle(doc: Document, pageUrl: string): XArticleBody | null {
  const articleRoot =
    doc.querySelector('[data-testid="twitterArticleReadView"]') ??
    doc.querySelector('[data-testid="longformRichTextComponent"]');
  if (!articleRoot) return null;
  const bodyRoot = doc.querySelector('[data-testid="longformRichTextComponent"]') ?? articleRoot;

  const titleEl =
    doc.querySelector('[data-testid="twitter-article-title"]') ??
    articleRoot.querySelector('h1') ??
    doc.querySelector('article h1');
  const title =
    cleanText(titleEl) ||
    cleanText(doc.querySelector('h1')) ||
    (doc.title ?? '').replace(/\s*\/\s*X\s*$/i, '').trim();

  const authorScope =
    doc.querySelector('[data-testid="User-Name"]') ?? doc.querySelector('[data-testid="UserName"]');
  const author = parseAuthor(authorScope);
  // 长文章作者头像位于 User-Name 兄弟节点 Tweet-User-Avatar，查找外层作者区/article 时排除文内嵌推与引用推。
  const articleHeaderScope =
    authorScope?.closest('article') ?? authorScope?.parentElement ?? articleRoot;
  const embeddedTweetSelector = '[data-testid="quoteTweet"], [data-testid="longformRichTextComponent"] [data-testid="tweet"]';
  const authorAvatarUrl =
    xAuthorAvatar(authorScope, pageUrl, null) ??
    xAuthorAvatar(articleHeaderScope, pageUrl, bodyRoot === articleHeaderScope ? null : bodyRoot, embeddedTweetSelector) ??
    xAuthorAvatar(articleRoot, pageUrl, bodyRoot === articleRoot ? null : bodyRoot, embeddedTweetSelector);

  const parts: string[] = [];
  const images: XImage[] = [];
  const seen = new Set<string>();
  const videoState = createXVideoRenderState();
  for (const block of articleBlocks(bodyRoot)) {
    // 主标题已经作为文章标题用于条目元信息，正文里绝不再重复一遍 h1
    //（标题容器既可能是整块，也可能是只包住 h1 的外壳）。
    if (titleEl && (block === titleEl || block.contains(titleEl) || titleEl.contains(block))) {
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

  // 封面：位于正文容器之外的媒体图（X Articles 头图）；正文已收录同一张时不重复。
  const coverImg = Array.from(articleRoot.querySelectorAll('img')).find(
    (img) =>
      isTweetMediaImage(img) &&
      !bodyRoot.contains(img) &&
      !img.closest(X_VIDEO_CONTAINER_SELECTOR),
  );
  const cover = coverImg ? imageFromElement(coverImg, pageUrl)?.url ?? null : null;
  const includeCover = Boolean(cover) && !seen.has(cover as string);
  // 头图只是条目封面，正文里不再写无意义的 `![封面](...)`；真需要时用空 alt。
  const markdown = stripNakedXMediaUrls(
    (includeCover ? `![](${cover})\n\n` : '') + parts.filter(Boolean).join('\n\n'),
  );

  const timeEl = doc.querySelector('article time[datetime]') ?? doc.querySelector('time[datetime]');
  const publishedAt = timeEl?.getAttribute('datetime') ?? null;

  return {
    title: title || t('X 长文章'),
    markdown: markdown.trim(),
    images,
    videos: videoState.videos,
    cover,
    publishedAt,
    author,
    authorAvatarUrl,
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
  if (plain) return plain.length > 80 ? `${plain.slice(0, 78)}…` : plain;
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
  authorAvatarUrl?: string | null;
}): ExtractedArticle {
  // 最终闸门：任何上游路径漏进来的头像 / UI 图标都不进入 Markdown 与下载清单。
  const images = input.images.filter((image) => !isXNonContentImageUrl(image.url));
  const markdown = stripXNonContentImageMarkdown(input.markdown);
  const plain = markdownToPlain(markdown);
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
    excerpt: plain.slice(0, 200) || null,
    site: 'x.com',
    cover,
    markdown,
    // 静态 Markdown 结果不写正文 HTML：桌面端「网页快照」由活页面链路生成的
    // `snapshotHtml`（主栏切片 + CSSOM）提供；这里留空，避免后台把 Markdown
    // 临时转成的替身页冒充网页快照。
    html: '',
    text: plain,
    inlineImages,
    videos,
    wordCount: plain.length,
    xMeta: input.meta,
    ...(input.authorAvatarUrl ? { authorAvatarUrl: input.authorAvatarUrl } : {}),
  };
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
    authorAvatarUrl: tweets[0]?.avatarUrl ?? null,
  });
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
    const article = parseXArticle(doc, pageUrl);
    if (article && article.markdown) {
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
        authorAvatarUrl: article.authorAvatarUrl,
      });
      attachXMediaViewerImages(extracted, doc, pageUrl);
      return extracted;
    }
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
    doc.querySelector('[data-testid="loginButton"], [data-testid="LoginForm_Login_Button"]'),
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
  return parseAuthor(firstOutside(article, '[data-testid="User-Name"]', findQuoteRoot(article))).handle;
}

/**
 * 「显示更多」只在指定推文内部找，并且跳过任何会导航走的链接
 * （站外链接、个人主页、以及后代带 `a[href]` 的按钮），避免误点侧栏跳走。
 */
function showMoreLinks(article: Element): HTMLElement[] {
  const quoteRoot = findQuoteRoot(article);
  const out: HTMLElement[] = [];
  for (const el of Array.from(
    article.querySelectorAll('[data-testid="tweet-text-show-more-link"], button, [role="button"]'),
  )) {
    if (quoteRoot && quoteRoot.contains(el)) continue;
    if (out.some((parent) => parent.contains(el))) continue;
    const html = el as HTMLElement;
    // 自身或后代带链接的按钮一律不点，避免把页面导航走
    if (html.querySelector('a[href]')) continue;
    if (html.matches('[data-testid="tweet-text-show-more-link"]')) {
      // 展开链接自身常常指向本推文（相对路径），允许；站外（含 //evil.com）或非 X 域名就跳过。
      const anchor = html.closest('a[href]');
      if (anchor) {
        const href = absolutize(anchor.getAttribute('href'), 'https://x.com');
        if (!href || !isXUrl(href)) continue;
      }
      out.push(html);
      continue;
    }
    if (!SHOW_MORE_TEXT_RE.test(text(html).replace(/\s+/g, ' '))) continue;
    if (html.closest('a[href]')) continue;
    out.push(html);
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
