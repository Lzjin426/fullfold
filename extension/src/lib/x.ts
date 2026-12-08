/**
 * X（x.com / twitter.com）专精提取模块。
 *
 * 设计要点：
 * - 所有解析函数只吃传入的 `Document` / `Element`，不读全局，方便 Vitest + jsdom 覆盖；
 * - 输出一律是**标准 Markdown**（标题、列表、代码块、引用块），桌面端划词高亮、批注与导出 Quiet 全部通用；
 * - 静态解析负责“屏幕里已经有的内容”，`collectXThreadLive` 负责“需要展开与轻滚才拿得到的后续推文”；
 * - 引用推文、外链卡片、配图各自成块，绝不和主帖文字混成平级段落。
 */
import type { ExtractedArticle } from './article';

/** 同作者长串一次最多收多少条（含主帖）。 */
export const X_MAX_THREAD = 30;
/** 「自动展开长帖并补全长串」开关在 chrome.storage.local 里的键。 */
export const X_THREAD_PREF_KEY = 'xAutoExpandThread';

const X_HOSTS = new Set(['x.com', 'twitter.com', 'mobile.x.com', 'mobile.twitter.com']);
const X_MEDIA_HOSTS = new Set(['pbs.twimg.com', 'video.twimg.com']);
const X_IMAGE_PATH_RE = /^\/(?:media|card_img|ext_tw_video_thumb|amplify_video_thumb|tweet_video_thumb)\//;
const SHOW_MORE_TEXT_RE = /^(?:显示更多|展示更多|show\s+more|read\s+more)$/i;

export interface XImage {
  url: string;
  alt: string;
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
}

export interface XTweet {
  /** 推文 statusId；活页面里偶尔拿不到，退化为指纹。 */
  id: string | null;
  displayName: string | null;
  handle: string | null;
  publishedAt: string | null;
  text: string;
  images: XImage[];
  quote: XQuotedTweet | null;
  card: XLinkCard | null;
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

/** x.com / twitter.com 及其移动端子域。 */
export function isXUrl(url: string): boolean {
  const host = hostOf(url);
  if (!host) return false;
  if (X_HOSTS.has(host)) return true;
  return host.endsWith('.x.com') || host.endsWith('.twitter.com');
}

export function xStatusIdFromUrl(url: string): string | null {
  const match = url.match(/\/(?:status|statuses|i\/web\/status)\/(\d+)/);
  return match ? match[1] : null;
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
  return /\/(?:i\/)?articles?\//.test(url);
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
    doc.querySelector('article[data-testid="tweet"]') ||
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

function absolutize(raw: string | null | undefined, base: string): string | null {
  if (!raw) return null;
  const value = raw.trim();
  if (!value || /^(data|blob|javascript|about|mailto):/i.test(value)) return null;
  try {
    return new URL(value, base).href;
  } catch {
    return null;
  }
}

/** X 配图统一升级成原图（`name=orig`），下载层本来就会尊重已有的 orig 参数。 */
export function upgradeXImageUrl(raw: string): string {
  try {
    const url = new URL(raw);
    const upgradable = url.pathname.startsWith('/media/') || url.pathname.startsWith('/card_img/');
    if (!X_MEDIA_HOSTS.has(url.hostname) || !upgradable) return raw;
    if (url.searchParams.get('name') === 'orig') return raw;
    url.searchParams.set('name', 'orig');
    return url.href;
  } catch {
    return raw;
  }
}

/** 只保留推文正文里的媒体图：滤掉头像、纯表情与站点图标。 */
function isTweetMediaImage(img: Element): boolean {
  const raw = img.getAttribute('src') ?? img.getAttribute('data-src') ?? '';
  if (!raw) return false;
  let url: URL;
  try {
    url = new URL(raw, 'https://x.com');
  } catch {
    return false;
  }
  if (!X_MEDIA_HOSTS.has(url.hostname)) return false;
  if (!X_IMAGE_PATH_RE.test(url.pathname)) return false;
  if (url.pathname.startsWith('/profile_images/')) return false;
  if (url.pathname.startsWith('/emoji/')) return false;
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

function collectImages(root: Element, baseUrl: string): XImage[] {
  const out: XImage[] = [];
  const seen = new Set<string>();
  for (const img of Array.from(root.querySelectorAll('img'))) {
    const parsed = imageFromElement(img, baseUrl);
    if (!parsed) continue;
    if (seen.has(parsed.url)) continue;
    seen.add(parsed.url);
    out.push(parsed);
  }
  return out;
}

/** 把一段富文本节点转成行内 Markdown（保留加粗、斜体、代码、删除线与链接）。 */
export function inlineMarkdown(root: Element, baseUrl: string): string {
  const walk = (node: Node): string => {
    if (node.nodeType === 3 /* TEXT_NODE */) return node.textContent ?? '';
    if (node.nodeType !== 1 /* ELEMENT_NODE */) return '';
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (tag === 'br') return '\n';
    if (tag === 'img') return (el.getAttribute('alt') ?? '').trim();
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
        const label = inner.trim() || href;
        // X 会把长链接截断成 `t.co/…` 或 `example.com/…`，这里用真实地址做标签更可读。
        const display = /…$/.test(label) || label === '…' ? href : label;
        return `[${display}](${href})`;
      }
      case 'blockquote':
        return inner
          .split('\n')
          .map((line) => `> ${line.trim()}`)
          .join('\n');
      default:
        return inner;
    }
  };
  return collapse(Array.from(root.childNodes).map(walk).join(''));
}

/* ------------------------------------------------------------------ */
/* 推文解析                                                             */
/* ------------------------------------------------------------------ */

function userNameScope(article: Element, quoteRoot: Element | null): Element | null {
  for (const el of Array.from(article.querySelectorAll('[data-testid="User-Name"]'))) {
    if (quoteRoot && quoteRoot.contains(el)) continue;
    return el;
  }
  return null;
}

function parseAuthor(scope: Element | null): { displayName: string | null; handle: string | null } {
  if (!scope) return { displayName: null, handle: null };
  const raw = text(scope).replace(/\s+/g, ' ');
  const handleMatch = raw.match(/@([A-Za-z0-9_]{1,20})/);
  const handle = handleMatch ? `@${handleMatch[1]}` : null;
  const firstLine = raw.split('@')[0].trim();
  const displayName = firstLine && firstLine !== handle ? firstLine : null;
  return { displayName, handle };
}

/** 引用推文的容器：同时含作者行与正文，且不是主帖自己的时间戳链接。 */
function findQuoteRoot(article: Element): Element | null {
  const candidates = Array.from(article.querySelectorAll('[role="link"], [data-testid="quoteTweet"]'));
  for (const candidate of candidates) {
    if (!candidate.querySelector('[data-testid="User-Name"]')) continue;
    if (!candidate.querySelector('[data-testid="tweetText"]')) continue;
    if (candidate.querySelector('time[datetime]')) continue;
    return candidate;
  }
  return null;
}

function parseQuotedTweet(quoteRoot: Element, baseUrl: string): XQuotedTweet {
  const { displayName, handle } = parseAuthor(quoteRoot.querySelector('[data-testid="User-Name"]'));
  const author = displayName && handle ? `${displayName} (${handle})` : handle ?? displayName;
  const textNodes = Array.from(quoteRoot.querySelectorAll('[data-testid="tweetText"]'));
  const body = collapse(textNodes.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));
  return { author, text: body, images: collectImages(quoteRoot, baseUrl) };
}

function parseLinkCard(article: Element, baseUrl: string): XLinkCard | null {
  const root = article.querySelector('[data-testid="card.wrapper"], [data-testid="card.layoutLarge.media"]');
  if (!root) return null;
  const linkEl = root.closest('a[href]') ?? root.querySelector('a[href]');
  const href = absolutize(linkEl?.getAttribute('href'), baseUrl);
  if (!href) return null;
  let domain = '';
  try {
    domain = new URL(href).hostname.replace(/^www\./, '');
  } catch {
    domain = '';
  }
  const imageEl = root.querySelector('img');
  const rawImage = imageEl ? absolutize(imageEl.getAttribute('src'), baseUrl) : null;
  const image = rawImage ? upgradeXImageUrl(rawImage) : null;
  const lines = text(root)
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length > 0 && /^[a-z0-9.-]+\.[a-z]{2,}(?:\/.*)?$/i.test(lines[0])) {
    lines.shift();
  }
  const title = lines.shift() ?? domain;
  const description = lines.filter((line) => line !== title && line !== domain).join(' ');
  return { url: href, domain, title, description, image };
}

/** 解析一条推文（主帖、长串中的一条、文内嵌推都用它）。 */
export function parseXTweet(article: Element, baseUrl: string): XTweet | null {
  const quoteRoot = findQuoteRoot(article);
  const authorEl = userNameScope(article, quoteRoot);
  const { displayName, handle } = parseAuthor(authorEl);

  const textNodes = Array.from(article.querySelectorAll('[data-testid="tweetText"]')).filter(
    (node) => !quoteRoot || !quoteRoot.contains(node),
  );
  const body = collapse(textNodes.map((node) => inlineMarkdown(node, baseUrl)).join('\n\n'));

  const card = parseLinkCard(article, baseUrl);
  const cardImage = card?.image ?? null;
  // 引用推自己的配图归引用块、外链卡片封面归卡片，都不进主帖图集。
  const images = collectImages(article, baseUrl).filter((image) => {
    if (image.url === cardImage) return false;
    if (!quoteRoot) return true;
    return !Array.from(quoteRoot.querySelectorAll('img')).some((img) => {
      return imageFromElement(img, baseUrl)?.url === image.url;
    });
  });

  const timeEl =
    Array.from(article.querySelectorAll('time[datetime]')).find(
      (node) => !quoteRoot || !quoteRoot.contains(node),
    ) ?? null;
  const publishedAt = timeEl?.getAttribute('datetime') ?? null;

  const idMatch = (article.querySelector('a[href*="/status/"]')?.getAttribute('href') ?? '').match(
    /\/status\/(\d+)/,
  );

  const tweet: XTweet = {
    id: idMatch ? idMatch[1] : null,
    displayName,
    handle,
    publishedAt,
    text: body,
    images,
    quote: quoteRoot ? parseQuotedTweet(quoteRoot, baseUrl) : null,
    card,
  };
  if (!tweet.text && tweet.images.length === 0 && !tweet.quote && !tweet.card) return null;
  return tweet;
}

/** 去重指纹：优先 statusId，退化为「作者 + 正文前缀」。 */
export function xTweetKey(tweet: XTweet): string {
  if (tweet.id) return `id:${tweet.id}`;
  const prefix = tweet.text.replace(/\s+/g, ' ').slice(0, 80);
  return `fp:${tweet.handle ?? ''}:${prefix}:${tweet.images.length}`;
}

function sameAuthor(a: string | null, b: string | null): boolean {
  if (!a || !b) return false;
  return a.toLowerCase() === b.toLowerCase();
}

/* ------------------------------------------------------------------ */
/* 长串：排序、累积、停止规则                                            */
/* ------------------------------------------------------------------ */

/**
 * 从定位到的主帖出发，向上回溯同作者父推文、向下收集同作者连续后续推文。
 * 遇到其他作者的回复即视为长串边界（这就是 X 串的语义）。
 */
export function orderXThread(
  articles: Element[],
  statusId: string | null,
  max = X_MAX_THREAD,
): { mainIndex: number; entries: Element[] } {
  if (articles.length === 0) return { mainIndex: -1, entries: [] };
  let mainIndex = 0;
  if (statusId) {
    const found = articles.findIndex((article) =>
      Array.from(article.querySelectorAll('a[href*="/status/"]')).some((a) =>
        (a.getAttribute('href') ?? '').includes(`/status/${statusId}`),
      ),
    );
    if (found >= 0) mainIndex = found;
  }
  const handle = parseAuthor(userNameScope(articles[mainIndex], findQuoteRoot(articles[mainIndex]))).handle;
  const entries: Element[] = [articles[mainIndex]];
  for (let i = mainIndex - 1; i >= 0 && entries.length < max; i -= 1) {
    const candidate = parseAuthor(userNameScope(articles[i], findQuoteRoot(articles[i]))).handle;
    if (!sameAuthor(candidate, handle)) break;
    entries.unshift(articles[i]);
  }
  for (let i = mainIndex + 1; i < articles.length && entries.length < max; i += 1) {
    const candidate = parseAuthor(userNameScope(articles[i], findQuoteRoot(articles[i]))).handle;
    if (!sameAuthor(candidate, handle)) break;
    entries.push(articles[i]);
  }
  return { mainIndex, entries };
}

/** 把新一批（可能因虚拟滚动重复出现的）推文并进已收集列表，按 statusId/指纹去重。 */
export function mergeXThread(
  collected: XTweet[],
  batch: XTweet[],
  max = X_MAX_THREAD,
): { list: XTweet[]; added: number } {
  const list = collected.slice();
  const seen = new Set(list.map(xTweetKey));
  let added = 0;
  for (const tweet of batch) {
    if (list.length >= max) break;
    const key = xTweetKey(tweet);
    if (seen.has(key)) continue;
    seen.add(key);
    list.push(tweet);
    added += 1;
  }
  return { list, added };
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

function renderQuote(quote: XQuotedTweet): string {
  const lines: string[] = [];
  lines.push(`> **引用${quote.author ? ` ${quote.author}` : '推文'}**`);
  if (quote.text) {
    lines.push('>');
    for (const line of quote.text.split('\n')) lines.push(`> ${line}`.trimEnd());
  }
  for (const image of quote.images) {
    lines.push('>');
    lines.push(`> ![${image.alt}](${image.url})`);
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

/** 一条推文的正文块：文字 → 配图 → 引用 → 外链卡片。 */
export function renderXTweetBody(tweet: XTweet): string {
  const blocks: string[] = [];
  if (tweet.text) blocks.push(tweet.text);
  for (const image of tweet.images) blocks.push(`![${image.alt}](${image.url})`);
  if (tweet.quote) blocks.push(renderQuote(tweet.quote));
  if (tweet.card) blocks.push(renderCard(tweet.card));
  return blocks.join('\n\n');
}

/** 长串：每条之间 `---` 分隔，多条时带克制序号；单帖不加序号。 */
export function renderXThread(tweets: XTweet[], max = X_MAX_THREAD): string {
  const visible = tweets.slice(0, max);
  const total = visible.length;
  const parts = visible.map((tweet, index) => {
    const body = renderXTweetBody(tweet);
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
  cover: string | null;
  publishedAt: string | null;
  author: { displayName: string | null; handle: string | null };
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
  return Array.from(list.children)
    .filter((child) => child.tagName.toLowerCase() === 'li')
    .map((item, index) => {
      const body = inlineMarkdown(item, baseUrl).replace(/\n+/g, ' ');
      return `${ordered ? `${index + 1}.` : '-'} ${body}`.trimEnd();
    })
    .join('\n');
}

function codeBlock(el: Element): string {
  const codeEl = el.querySelector('code') ?? el;
  const code = (codeEl.textContent ?? '').replace(/\r\n?/g, '\n').replace(/\n+$/, '');
  const lang = (codeEl.getAttribute('class') ?? '').match(/language-([A-Za-z0-9+#-]+)/)?.[1] ?? '';
  return `\`\`\`${lang}\n${code}\n\`\`\``;
}

function articleBlockMarkdown(block: Element, baseUrl: string): string {
  // 文内嵌入的其他推文：收成干净的引用块，绝不和正文混成平级段落。
  if (block.matches('[data-testid="quoteTweet"]') || (block.matches('[role="link"]') && block.querySelector('[data-testid="tweetText"]'))) {
    return renderQuote(parseQuotedTweet(block, baseUrl));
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
  const images = collectImages(block, baseUrl);
  const body = inlineMarkdown(block, baseUrl);
  const parts: string[] = [];
  if (body) parts.push(body);
  for (const image of images) parts.push(`![${image.alt}](${image.url})`);
  return parts.join('\n\n');
}

function articleBlocks(root: Element): Element[] {
  const selector =
    '[data-block="true"], [data-testid="quoteTweet"], h1,h2,h3,h4,h5,h6,p,ul,ol,blockquote,pre,figure';
  // 只保留最内层的块，避免 `div[data-block] > pre` 这类嵌套被重复输出；顺序仍是文档顺序。
  return Array.from(root.querySelectorAll(selector)).filter((el) => el.querySelector(selector) === null);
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
    text(titleEl) ||
    text(doc.querySelector('h1')) ||
    (doc.title ?? '').replace(/\s*\/\s*X\s*$/i, '').trim();

  const authorScope =
    doc.querySelector('[data-testid="User-Name"]') ?? doc.querySelector('[data-testid="UserName"]');
  const author = parseAuthor(authorScope);

  const blocks = articleBlocks(bodyRoot);

  const parts: string[] = [];
  const images: XImage[] = [];
  const seen = new Set<string>();
  const pushImages = (list: XImage[]): void => {
    for (const image of list) {
      if (seen.has(image.url)) continue;
      seen.add(image.url);
      images.push(image);
    }
  };

  for (const block of blocks) {
    const md = articleBlockMarkdown(block, pageUrl).trim();
    if (!md) continue;
    if (parts[parts.length - 1] === md) continue;
    parts.push(md);
    pushImages(collectImages(block, pageUrl));
  }

  // 封面：位于正文容器之外的媒体图（X Articles 的头图）；放进正文最前面，位置不丢。
  const coverImg = Array.from(articleRoot.querySelectorAll('img')).find(
    (img) => isTweetMediaImage(img) && !bodyRoot.contains(img),
  );
  const cover = coverImg ? imageFromElement(coverImg, pageUrl)?.url ?? null : null;
  const markdown =
    (cover ? `![封面](${cover})\n\n` : '') + parts.filter(Boolean).join('\n\n');

  const timeEl = doc.querySelector('article time[datetime]') ?? doc.querySelector('time[datetime]');
  const publishedAt = timeEl?.getAttribute('datetime') ?? null;

  return {
    title: title || 'X 长文章',
    markdown: markdown.trim(),
    images,
    cover,
    publishedAt,
    author,
  };
}

/* ------------------------------------------------------------------ */
/* 组装成 ExtractedArticle                                              */
/* ------------------------------------------------------------------ */

function basicHtml(markdown: string, title: string): string {
  const escape = (value: string): string =>
    value
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  const blocks = markdown.split(/\n{2,}/);
  const rendered = blocks.map((block) => {
    const image = block.match(/^!\[([^\]]*)\]\(([^)]+)\)$/);
    if (image) {
      return `<p><img src="${escape(image[2])}" alt="${escape(image[1])}"></p>`;
    }
    const heading = block.match(/^(#{2,6})\s+(.*)$/);
    if (heading) {
      const level = heading[1].length;
      return `<h${level}>${escape(heading[2])}</h${level}>`;
    }
    if (block.startsWith('>')) {
      const body = block
        .split('\n')
        .map((line) => line.replace(/^>\s?/, ''))
        .join('\n');
      return `<blockquote>${escape(body)}</blockquote>`;
    }
    if (block.startsWith('```')) {
      const body = block.split('\n').slice(1, -1).join('\n');
      return `<pre><code>${escape(body)}</code></pre>`;
    }
    return `<p>${escape(block).replace(/\n/g, '<br>')}</p>`;
  });
  return `<article><h1>${escape(title)}</h1>${rendered.join('\n')}</article>`;
}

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

function authorLabel(displayName: string | null, handle: string | null): string | null {
  if (displayName && handle) return `${displayName} (${handle})`;
  return displayName ?? handle;
}

function titleFromTweets(tweets: XTweet[], pageTitle: string): string {
  const first = tweets.find((tweet) => tweet.text)?.text ?? '';
  const line = first.split('\n').find((item) => item.trim()) ?? '';
  const plain = markdownToPlain(line).replace(/\s+/g, ' ').trim();
  if (plain) return plain.length > 80 ? `${plain.slice(0, 78)}…` : plain;
  const fallback = pageTitle.replace(/\s*\/\s*X\s*$/i, '').trim();
  return fallback || 'X 推文';
}

function toExtracted(input: {
    title: string;
    author: string | null;
    publishedAt: string | null;
    markdown: string;
    cover: string | null;
    images: XImage[];
    meta: XMeta;
  },
): ExtractedArticle {
  const markdown = input.markdown.trim();
  const plain = markdownToPlain(markdown);
  const inlineImages = input.images.map((image) => image.url);
  return {
    title: input.title,
    author: input.author,
    published_at: input.publishedAt,
    excerpt: plain.slice(0, 200) || null,
    site: 'x.com',
    cover: input.cover ?? inlineImages[0] ?? null,
    markdown,
    html: basicHtml(markdown, input.title),
    text: plain,
    inlineImages,
    wordCount: plain.length,
    xMeta: input.meta,
  };
}

/* ------------------------------------------------------------------ */
/* 静态入口（屏幕里已有的内容）                                          */
/* ------------------------------------------------------------------ */

function buildThreadMeta(tweets: XTweet[], max: number, kindHint?: XPageKind): XMeta {
  const truncated = tweets.length >= max;
  const kind: XPageKind = kindHint ?? (tweets.length > 1 ? 'thread' : 'post');
  return {
    kind,
    count: tweets.length,
    truncated,
    notice: truncated
      ? `该长串超过 ${max} 条上限，已保存前 ${max} 条同作者推文，其余可在原帖继续查看。`
      : undefined,
    handle: tweets[0]?.handle ?? null,
  };
}

/** 静态解析整页：长文章 → 长串 → 单帖。拿不到内容返回 null，由调用方给兜底提示。 */
export function extractXFromDocument(
  pageUrl: string,
  pageTitle: string,
  doc: Document,
  options: XExtractOptions = {},
): ExtractedArticle | null {
  if (!isXUrl(pageUrl)) return null;
  const max = Math.max(1, options.maxThread ?? X_MAX_THREAD);

  if (isXArticleDocument(doc) || isXArticleUrl(pageUrl)) {
    const article = parseXArticle(doc, pageUrl);
    if (article && article.markdown) {
      return toExtracted({
        title: article.title,
        author: authorLabel(article.author.displayName, article.author.handle ?? xHandleFromUrl(pageUrl)),
        publishedAt: article.publishedAt,
        markdown: article.markdown,
        cover: article.cover,
        images: article.images,
        meta: { kind: 'article', count: 1, truncated: false },
      });
    }
  }

  const articles = Array.from(doc.querySelectorAll('article[data-testid="tweet"]'));
  if (articles.length === 0) return null;

  const statusId = xStatusIdFromUrl(pageUrl);
  const { entries } = orderXThread(articles, statusId, max);
  const tweets = entries
    .map((entry) => parseXTweet(entry, pageUrl))
    .filter((tweet): tweet is XTweet => tweet !== null);
  if (tweets.length === 0) return null;

  return buildXThreadArticle(pageUrl, pageTitle, tweets, buildThreadMeta(tweets, max));
}

/** 把已收齐的推文（静态或活页面采集）组装成最终剪藏结果。 */
export function buildXThreadArticle(
  pageUrl: string,
  pageTitle: string,
  tweets: XTweet[],
  meta: XMeta,
): ExtractedArticle | null {
  if (tweets.length === 0) return null;
  const markdown = renderXThread(tweets, meta.count);
  const images: XImage[] = [];
  const seen = new Set<string>();
  for (const tweet of tweets) {
    for (const image of [...tweet.images, ...(tweet.quote?.images ?? [])]) {
      if (seen.has(image.url)) continue;
      seen.add(image.url);
      images.push(image);
    }
    const cardImage = tweet.card?.image;
    if (cardImage && !seen.has(cardImage)) {
      seen.add(cardImage);
      images.push({ url: cardImage, alt: tweet.card?.title ?? '' });
    }
  }

  return toExtracted({
    title: titleFromTweets(tweets, pageTitle),
    author: authorLabel(tweets[0].displayName, tweets[0].handle) ?? xHandleFromUrl(pageUrl),
    publishedAt: tweets[0].publishedAt,
    markdown,
    cover: images[0]?.url ?? null,
    images,
    meta,
  });
}

/** X 页面找不到正文时的中文兜底提示（未登录 / 登录墙 / 还没渲染出来）。 */
export function xEmptyStateMessage(doc: Document, pageUrl: string): string {
  const loginWall = Boolean(
    doc.querySelector('[data-testid="loginButton"], [data-testid="LoginForm_Login_Button"]'),
  );
  if (loginWall) {
    return '当前页面需要先登录 X 才能读取完整推文，登录后再点一次剪藏即可。';
  }
  if (isXArticleUrl(pageUrl)) {
    return '当前页面未加载完整 X 长文章，请先在浏览器打开原文并等正文出现后重试。';
  }
  return '当前页面未加载完整推文，请先在浏览器打开原帖或登录 X 后重试。';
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

function showMoreLinks(doc: Document): HTMLElement[] {
  const nodes = Array.from(
    doc.querySelectorAll(
      '[data-testid="tweet-text-show-more-link"], [data-testid="tweet-text-show-more-link"] button, button[data-testid="tweet-text-show-more-link"]',
    ),
  );
  const fromText = Array.from(doc.querySelectorAll('button, [role="button"]')).filter((el) =>
    SHOW_MORE_TEXT_RE.test(text(el).replace(/\s+/g, ' ')),
  );
  const all = [...nodes, ...fromText];
  const out: HTMLElement[] = [];
  for (const el of all) {
    const html = el as HTMLElement;
    if (out.includes(html)) continue;
    // 跳过会跳走的外链（有些站点的「显示更多」是文章链接）
    const link = html.closest('a[href]');
    const href = link?.getAttribute('href') ?? '';
    if (href && /^https?:\/\//i.test(href) && !isXUrl(href)) continue;
    out.push(html);
  }
  return out;
}

/**
 * 安全展开同作者推文里未跳页的「显示更多」。
 * 返回实际点开的数量；任何一次点击失败都静默跳过，不影响整次剪藏。
 */
export async function expandXShowMore(doc: Document, env: XScrollEnv, pauseMs = 220): Promise<number> {
  let opened = 0;
  for (const button of showMoreLinks(doc)) {
    const before = text(button.closest('article') ?? button).length;
    try {
      button.click();
    } catch {
      continue;
    }
    opened += 1;
    await env.sleep(pauseMs);
    const after = text(button.closest('article') ?? button).length;
    if (after <= before) {
      // 没变化说明不是展开按钮，继续下一个即可
      continue;
    }
  }
  return opened;
}

function currentSameAuthorTweets(doc: Document, baseUrl: string, handle: string | null): XTweet[] {
  if (!handle) return [];
  return Array.from(doc.querySelectorAll('article[data-testid="tweet"]'))
    .map((article) => parseXTweet(article, baseUrl))
    .filter((tweet): tweet is XTweet => tweet !== null && sameAuthor(tweet.handle, handle));
}

/**
 * 活页面长串采集：先展开折叠长帖，再边轻滚边累积去重。
 *
 * X 时间线是虚拟滚动，滚出视口的推文会从 DOM 卸载，所以必须每一轮把 DOM 里
 * 同作者推文抓出来按 statusId 去重累积，而不是滚动结束再读一次。
 * 结束后恢复用户原来的滚动位置。
 */
export async function collectXThreadLive(
  doc: Document,
  baseUrl: string,
  env: XScrollEnv,
  options: XExtractOptions = {},
  onProgress?: (progress: XProgress) => void,
): Promise<{ tweets: XTweet[]; meta: XMeta; expanded: number; scrolled: boolean }> {
  const max = Math.max(1, options.maxThread ?? X_MAX_THREAD);
  const startY = env.scrollY();
  const statusId = xStatusIdFromUrl(baseUrl);
  const articles = Array.from(doc.querySelectorAll('article[data-testid="tweet"]'));
  const { entries } = orderXThread(articles, statusId, max);
  const handle =
    parseAuthor(entries[0] ? userNameScope(entries[0], findQuoteRoot(entries[0])) : null).handle ??
    null;

  const seed = entries
    .map((entry) => parseXTweet(entry, baseUrl))
    .filter((tweet): tweet is XTweet => tweet !== null);
  let list = seed;
  let expanded = 0;
  let scrolled = false;

  if (options.expandThread !== false && handle) {
    onProgress?.({ stage: 'expand', count: list.length, truncated: false });
    expanded = await expandXShowMore(doc, env);
    const refreshed = currentSameAuthorTweets(doc, baseUrl, handle);
    const merged = mergeXThread(list, refreshed, max);
    list = merged.list;
  }

  let idleRounds = 0;
  if (handle) {
    for (let round = 0; round < 18; round += 1) {
      if (list.length >= max) break;
      if (shouldStopXScroll({ count: list.length, max, idleRounds })) break;
      const before = env.scrollY();
      const step = Math.max(240, Math.round(env.viewportHeight() * 0.85));
      env.scrollTo(before + step);
      scrolled = true;
      // 等 X 完成懒加载与虚拟滚动补位；测试里传入的是可控假时钟。
      await env.sleep(420);
      const batch = currentSameAuthorTweets(doc, baseUrl, handle);
      const merged = mergeXThread(list, batch, max);
      idleRounds = merged.added === 0 ? idleRounds + 1 : 0;
      list = merged.list;
      onProgress?.({ stage: 'collect', count: list.length, truncated: list.length >= max });
      if (shouldStopXScroll({ count: list.length, max, idleRounds })) break;
    }
  }

  env.scrollTo(startY);

  const truncated = list.length >= max;
  const meta = buildThreadMeta(list, max, list.length > 1 ? 'thread' : 'post');
  meta.notice = truncated
    ? `该长串超过 ${max} 条上限，已保存前 ${max} 条同作者推文，其余可在原帖继续查看。`
    : meta.notice;
  onProgress?.({ stage: 'done', count: list.length, truncated });
  return { tweets: list, meta, expanded, scrolled };
}

/** 活页面的「轻量探测」：只判断页面类型，不滚动、不点击。 */
export function detectXPageKind(doc: Document, pageUrl: string): XPageKind | null {
  if (!isXUrl(pageUrl)) return null;
  if (isXArticleDocument(doc) || isXArticleUrl(pageUrl)) return 'article';
  const articles = Array.from(doc.querySelectorAll('article[data-testid="tweet"]'));
  if (articles.length === 0) return null;
  const statusId = xStatusIdFromUrl(pageUrl);
  const { entries } = orderXThread(articles, statusId);
  return entries.length > 1 ? 'thread' : 'post';
}

export const X_KIND_LABELS: Record<XPageKind, string> = {
  article: 'X 长文章',
  thread: 'X 连续长串',
  post: 'X 推文',
};
