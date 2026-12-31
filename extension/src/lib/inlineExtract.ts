/**
 * 页内一键按钮的定向提取（在 extract-page.js 隔离世界执行，后台也可单测引用）：
 * - X：只解析被点击的那条 `article`，折叠长帖先安全尝试展开，拒绝保存半截；
 * - Unsplash：详情页/瀑布流卡片复用无裁切原图升级、摄影师与原链、EXIF；
 * - 小红书：详情页复用主世界轮播图/视频/话题，卡片按当前卡片元数据收一份干净条目。
 * 所有分支都只读目标节点，不碰相邻推文、推荐流与评论区。
 */
import { t, tf } from './i18n';
import { canonicalXArticleUrl, canonicalXStatusUrl } from './canonicalUrl';
import { attachSnapshotDocument, type ExtractedArticle } from './article';
import type { InlineCaptureKind, InlineSite } from './inlineClip';
import {
  attachXMediaViewerImages,
  buildXThreadArticle,
  extractXArticleFromDocument,
  isXArticleDocument,
  isXArticleUrl,
  isXUrl,
  parseXTweet,
  xArticlePreview,
  xEmptyStateMessage,
  type XMeta,
  type XTweet,
} from './x';
import {
  buildXSnapshotDocument,
  captureXArticleSlice,
  captureXTweetSlice,
} from './sites/xSnapshot';
import {
  parseUnsplash,
  parseUnsplashCard,
  type UnsplashExif,
  type UnsplashItem,
} from './sites/unsplash';
import { attachUnsplashSnapshot } from './sites/unsplashSnapshot';
import { isHttpMediaUrl, type ExtractedVideo } from './inlineVideo';
import {
  parseXhsNote,
  upgradeXiaohongshuImageUrl,
  xhsAuthorAvatar,
  xiaohongshuSiteAdapter,
} from './sites/xiaohongshu';
import { cleanXhsUrl, xhsPrivateOpenUrl } from './sites/xhsUrl';
import { renderGithubArticle } from './sites/github';
import {
  buildPinterestPinArticle,
  isPinterestUrl,
  parsePinterestCard,
  parsePinterestPinDetail,
} from './sites/pinterest';
import { bilibiliSiteAdapter, biliPageKind } from './sites/bilibili';
import { wechatSiteAdapter } from './sites/wechat';
import {
  parseZhihuInlineContent,
  renderZhihuArticle,
  zhihuLoginRestricted,
  zhihuPageKind,
} from './sites/zhihu';
import { buildZhihuSnapshotDocument } from './sites/zhihuSnapshot';
import { attachSiteSnapshot } from './sites/socialSnapshot';
import { parseJikePost, renderJikeArticle } from './sites/jike';
import { parseTelegramInlineMessage, renderTelegramArticle } from './sites/telegram';
import { substackSiteAdapter } from './sites/publishingSites';

export const INLINE_X_COLLAPSED_MESSAGE = t('内容已折叠，请点进原帖后一键收全');

export interface InlineExtractionInput {
  site: InlineSite;
  kind: InlineCaptureKind;
  selector: string;
  pageUrl: string;
  pageTitle?: string;
  siteMainWorld?: Record<string, unknown> | null;
}

export type InlineExtractionResult =
  | { ok: true; article: ExtractedArticle; url: string; title: string }
  | { ok: false; error: string };

const X_QUOTE_SELECTOR = '[data-testid="quoteTweet"], [data-testid*="quote" i], [role="link"][data-testid*="quote" i]';
const X_SHOW_MORE_TEXT_RE =
  /^(?:show more|display more|read more|显示更多|展示更多|展开全文|展开|阅读全文)$/i;

function textOf(el: Element | null | undefined): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function absoluteHttpUrl(raw: string | null | undefined, base: string): string | null {
  const value = (raw ?? '').trim();
  if (!value) return null;
  try {
    const url = new URL(value, base);
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/* ------------------------------------------------------------------ */
/* X                                                                   */
/* ------------------------------------------------------------------ */

function insideXQuote(el: Element, article: Element): boolean {
  const quote = el.closest(X_QUOTE_SELECTOR);
  return Boolean(quote && article.contains(quote));
}

function xMainTextLength(article: Element): number {
  let total = 0;
  for (const el of Array.from(
    article.querySelectorAll('[data-testid="tweetText"], [id$="-text"]'),
  )) {
    if (insideXQuote(el, article)) continue;
    total += (el.textContent ?? '').replace(/\s+/g, ' ').trim().length;
  }
  return total;
}

function isXArticleCard(article: Element): boolean {
  const pageUrl = article.ownerDocument.URL;
  return xArticlePreview(article, isXUrl(pageUrl) ? pageUrl : 'https://x.com/') !== null;
}

/** 主推文是否处于折叠态：含「显示更多」控件或 X Article 卡片，绝不默默保存半截。 */
export function isXTweetCollapsed(article: Element): boolean {
  if (isXArticleCard(article)) return true;
  const candidates = article.querySelectorAll(
    '[data-testid="tweet-text-show-more-link"], [data-testid*="show-more" i], [id$="-more"], ' +
      'button, [role="button"], a',
  );
  for (const el of Array.from(candidates)) {
    if (insideXQuote(el, article)) continue;
    if (
      el.matches(
        '[data-testid="tweet-text-show-more-link"], [data-testid*="show-more" i], [id$="-more"]',
      )
    ) {
      return true;
    }
    const isAnchor = el.matches('a');
    if (isAnchor) {
      const href = absoluteHttpUrl(el.getAttribute('href'), 'https://x.com');
      if (!href || !isXUrl(href)) continue;
    }
    const label = `${textOf(el)} ${(el.getAttribute('aria-label') ?? '').replace(/\s+/g, ' ').trim()}`.trim();
    if (X_SHOW_MORE_TEXT_RE.test(label)) return true;
    const aria = (el.getAttribute('aria-label') ?? '').replace(/\s+/g, '');
    if (X_SHOW_MORE_TEXT_RE.test(aria)) return true;
  }
  return false;
}

/** 找出可在当前页安全触发（非外链跳转）的展开控件；已展开/卡片返回空数组。 */
function findXExpandControls(article: Element): HTMLElement[] {
  const out: HTMLElement[] = [];
  const candidates = article.querySelectorAll(
    '[data-testid="tweet-text-show-more-link"], [data-testid*="show-more" i], [id$="-more"], ' +
      'button, [role="button"], a',
  );
  for (const raw of Array.from(candidates)) {
    const el = raw as HTMLElement;
    if (insideXQuote(el, article)) continue;
    if (out.some((parent) => parent.contains(el))) continue;
    if (el.matches('a') && el.querySelector('button')) continue;
    if (!el.matches('a') && el.querySelector('a[href]')) continue;
    const designated = el.matches(
      '[data-testid="tweet-text-show-more-link"], [data-testid*="show-more" i], [id$="-more"]',
    );
    const label = `${textOf(el)} ${(el.getAttribute('aria-label') ?? '').replace(/\s+/g, ' ').trim()}`.trim();
    if (!designated && !X_SHOW_MORE_TEXT_RE.test(label)) continue;
    if (el.matches('a')) {
      const href = absoluteHttpUrl(el.getAttribute('href'), 'https://x.com');
      if (!href || !isXUrl(href)) continue;
    }
    out.push(el);
  }
  return out;
}

function currentHrefWin(win: Window | undefined): string {
  try {
    return win?.location?.href ?? '';
  } catch {
    return '';
  }
}

/**
 * 优先尝试在页内展开折叠长帖（阻止链接默认跳转，展开失败绝不保存半截）。
 * 返回 true 表示展开成功或本来就完整；false 表示折叠无法展开。
 */
export async function expandXTweetInline(
  article: Element,
  win?: Window,
  pauseMs = 220,
): Promise<boolean> {
  if (!isXTweetCollapsed(article)) return true;
  if (isXArticleCard(article)) return false;
  const controls = findXExpandControls(article);
  if (controls.length === 0) return false;
  const doc = article.ownerDocument;
  const beforeLen = xMainTextLength(article);
  const beforeHref = currentHrefWin(win);
  for (const control of controls.slice(0, 3)) {
    if (!article.isConnected || !control.isConnected) return false;
    const blockNavigation = (event: Event): void => {
      const target = event.target;
      if (target === control || (target instanceof Node && control.contains(target))) {
        event.preventDefault();
      }
    };
    doc.addEventListener('click', blockNavigation, true);
    try {
      control.click();
    } catch {
      // 单个控件点击异常继续尝试下一个。
    } finally {
      doc.removeEventListener('click', blockNavigation, true);
    }
    await sleep(pauseMs);
    if (!article.isConnected) return false;
    if (beforeHref && currentHrefWin(win) && currentHrefWin(win) !== beforeHref) return false;
    if (!isXTweetCollapsed(article)) {
      return xMainTextLength(article) > beforeLen || beforeLen === 0;
    }
  }
  return !isXTweetCollapsed(article);
}

function xInlineStatusUrl(pageUrl: string, tweet: XTweet): string | null {
  const handle = (tweet.handle ?? '').replace(/^@/, '').trim() || 'i';
  const direct = tweet.id ? `https://x.com/${handle}/status/${tweet.id}` : null;
  return direct ?? canonicalXStatusUrl(pageUrl, tweet.handle);
}

function attachXInlineSnapshot(
  article: ExtractedArticle,
  liveDoc: Document,
  sourceUrl: string,
  slices: string[],
  kind: 'post' | 'article',
): void {
  if (slices.length === 0) return;
  try {
    const snapshot = buildXSnapshotDocument(liveDoc, sourceUrl, {
      kind,
      slices,
      title: article.title,
      author: article.author,
      publishedAt: article.published_at,
      sourceUrl: article.sourceUrl ?? '',
      notice: article.xMeta?.notice ?? null,
      truncated: article.xMeta?.truncated ?? false,
    });
    if (snapshot) {
      attachSnapshotDocument(article, snapshot.html, snapshot.images, snapshot.backgroundImages);
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] X 页内快照生成失败，仅保留纯净阅读：{0}', detail));
  }
}

async function extractXInline(
  target: Element | null,
  doc: Document,
  pageUrl: string,
  pageTitle: string,
  win?: Window,
): Promise<InlineExtractionResult> {
  if (!isXUrl(pageUrl)) return { ok: false, error: t('当前页面不支持剪藏') };
  const articleEl = target;
  if (!articleEl) return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };

  // 长文章详情页：按钮挂在主文章容器时复用整篇长文解析（只读长文主栏）。
  if (
    (isXArticleDocument(doc) || isXArticleUrl(pageUrl)) &&
    articleEl.querySelector('[data-article-part="body"], [data-testid="twitterArticleReadView"], [data-testid="longformRichTextComponent"]')
  ) {
    const extracted = extractXArticleFromDocument(pageUrl, doc, true);
    if (!extracted) return { ok: false, error: xEmptyStateMessage(doc, pageUrl) };
    attachXMediaViewerImages(extracted, doc, pageUrl);
    // 只有规范长文章/推文内容 URL 才能作为来源；x.com/home、搜索、个人页或
    // 列表弹层里的文章 DOM 一律留空（由桌面端回传明确警告），绝不回退 pageUrl。
    if (!extracted.sourceUrl) {
      extracted.sourceUrl = canonicalXArticleUrl(pageUrl) ?? canonicalXStatusUrl(pageUrl) ?? '';
    }
    const slice = captureXArticleSlice(doc, pageUrl);
    attachXInlineSnapshot(extracted, doc, pageUrl, slice ? [slice] : [], 'article');
    return {
      ok: true,
      article: extracted,
      url: extracted.sourceUrl,
      title: extracted.title,
    };
  }

  const expanded = await expandXTweetInline(articleEl, win);
  if (!expanded || isXTweetCollapsed(articleEl)) {
    return { ok: false, error: INLINE_X_COLLAPSED_MESSAGE };
  }
  const tweet = parseXTweet(articleEl, pageUrl);
  if (!tweet) {
    return { ok: false, error: t('没有找到可保存的推文内容，请刷新页面后重试。') };
  }
  const meta: XMeta = { kind: 'post', count: 1, truncated: false, handle: tweet.handle };
  const article = buildXThreadArticle(pageUrl, pageTitle, [tweet], meta);
  if (!article) {
    return { ok: false, error: t('没有找到可保存的推文内容，请刷新页面后重试。') };
  }
  const statusUrl = xInlineStatusUrl(pageUrl, tweet);
  // 规范来源只写该推文自己的 status URL；拿不到就留空，绝不回退 x.com/home 或列表页。
  article.sourceUrl = statusUrl ?? '';
  article.site = 'x.com';
  const slice = captureXTweetSlice(articleEl, pageUrl);
  attachXInlineSnapshot(article, doc, statusUrl ?? pageUrl, slice ? [slice.html] : [], 'post');
  return { ok: true, article, url: statusUrl ?? pageUrl, title: article.title };
}

/* ------------------------------------------------------------------ */
/* Unsplash                                                            */
/* ------------------------------------------------------------------ */

function buildUnsplashArticle(input: {
  item: UnsplashItem;
  title: string;
  author: string | null;
  description: string;
  publishedAt: string | null;
  exif: UnsplashExif | null;
  /** 单图作品原页；缺失时为 null（绝不回退列表/首页）。 */
  sourceUrl: string | null;
  /** 任务级来源页（列表/详情页上下文，仅用于请求 Referer 与图片站原图策略）。 */
  articleSourceUrl?: string;
  authorAvatarUrl?: string | null;
}): ExtractedArticle {
  const { item, title, author, description, publishedAt, exif, sourceUrl } = input;
  const lines: string[] = [];
  lines.push(`![${item.alt || title}](${item.url})`, '');
  if (author) lines.push(tf('> 摄影师：{0}', author), '');
  if (description) lines.push(description, '');
  if (sourceUrl) lines.push(tf('[在 Unsplash 查看原页]({0})', sourceUrl));
  const markdown = lines.join('\n').trim();
  const imageMeta: ExtractedArticle['imageMeta'] = {
    [item.url]: {
      ...(author ? { author } : {}),
      ...(sourceUrl ? { sourceUrl } : {}),
      ...(publishedAt ? { publishedAt } : {}),
      ...(exif ? { exif } : {}),
    },
  };
  return {
    title,
    author,
    published_at: publishedAt,
    excerpt: description || null,
    site: 'unsplash.com',
    cover: item.url,
    markdown,
    html: '',
    text: markdown,
    inlineImages: [item.url],
    wordCount: markdown.length,
    sourceUrl: input.articleSourceUrl ?? sourceUrl ?? '',
    imageMeta,
    ...(input.authorAvatarUrl ? { authorAvatarUrl: input.authorAvatarUrl } : {}),
  };
}

function extractUnsplashDetail(doc: Document, pageUrl: string): InlineExtractionResult {
  const parsed = parseUnsplash(doc, pageUrl);
  if (!parsed || parsed.items.length === 0) {
    return { ok: false, error: t('没有找到可保存的 Unsplash 作品图，请重试。') };
  }
  const item = parsed.items[0]!;
  const sourceUrl = item.sourceUrl;
  const title = parsed.title || item.alt || t('Unsplash 照片');
  const article = buildUnsplashArticle({
    item,
    title,
    author: parsed.author ?? item.author,
    description: parsed.description,
    publishedAt: parsed.publishedAt,
    exif: parsed.exif,
    sourceUrl,
    articleSourceUrl: sourceUrl ?? pageUrl,
    authorAvatarUrl: parsed.authorAvatarUrl,
  });
  attachUnsplashSnapshot(article, doc, pageUrl, item.url);
  return { ok: true, article, url: sourceUrl ?? pageUrl, title };
}

function extractUnsplashCard(
  target: Element | null,
  pageUrl: string,
): InlineExtractionResult {
  if (!target) return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };
  const item = parseUnsplashCard(target, pageUrl);
  if (!item) return { ok: false, error: t('没有找到可保存的 Unsplash 作品图，请重试。') };
  const sourceUrl = item.sourceUrl;
  const title = item.alt || t('Unsplash 照片');
  const article = buildUnsplashArticle({
    item,
    title,
    author: item.author,
    description: '',
    publishedAt: item.publishedAt,
    exif: null,
    sourceUrl,
    articleSourceUrl: sourceUrl ?? pageUrl,
  });
  return { ok: true, article, url: sourceUrl ?? pageUrl, title };
}

/* ------------------------------------------------------------------ */
/* 小红书                                                               */
/* ------------------------------------------------------------------ */

function cleanXhsCardSourceUrl(raw: string, base: string): string | null {
  const absolute = absoluteHttpUrl(raw, base);
  return absolute ? cleanXhsUrl(absolute) : null;
}

function extractXhsCard(target: Element | null, pageUrl: string): InlineExtractionResult {
  if (!target) return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };
  const link =
    (target.matches('a[href]') ? target : null) ??
    target.querySelector(
      'a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"], a[href]',
    );
  const rawCardLink = absoluteHttpUrl(link?.getAttribute('href') ?? '', pageUrl);
  const sourceUrl =
    cleanXhsCardSourceUrl(link?.getAttribute('href') ?? '', pageUrl) ?? cleanXhsUrl(pageUrl);
  const privateSourceUrl =
    (rawCardLink ? xhsPrivateOpenUrl(rawCardLink) : '') || xhsPrivateOpenUrl(pageUrl);
  const titleEl = target.querySelector(
    '.title, .note-title, .footer .title, .caption, [class*="note-title"], [class*="title"]',
  );
  const firstImg = target.querySelector('img[src], img[data-src]');
  const imgAlt = (firstImg?.getAttribute('alt') ?? '').trim();
  const title = (textOf(titleEl) || imgAlt).slice(0, 200) || t('小红书笔记');
  const authorEl = target.querySelector(
    '.author-wrapper .name, .author-wrapper .username, .author .name, .author .nickname, ' +
      '.author-name, .username, .nickname, .user-name, .author',
  );
  const author = textOf(authorEl).replace(/^@+/, '').slice(0, 80) || null;
  const authorAvatarUrl = xhsAuthorAvatar(target, true);
  const descEl = target.querySelector('.desc, .note-text, .summary');
  const desc = textOf(descEl) === title ? '' : textOf(descEl).slice(0, 1000);

  const images: string[] = [];
  const seen = new Set<string>();
  const liveVideoByImage: Record<string, string> = {};
  for (const rawImg of Array.from(target.querySelectorAll('img'))) {
    const img = rawImg as HTMLImageElement;
    if (img.matches('.author-avatar') || img.closest('.author-wrapper, .author, .author-container, .avatar-wrapper')) continue;
    const raw =
      img.getAttribute('data-src') ||
      img.getAttribute('data-original') ||
      img.currentSrc ||
      img.getAttribute('src') ||
      '';
    if (!raw || /avatar|profile/i.test(raw)) continue;
    const absolute = absoluteHttpUrl(raw, pageUrl);
    if (!absolute) continue;
    const upgraded = upgradeXiaohongshuImageUrl(absolute);
    if (!/^https?:\/\//i.test(upgraded) || seen.has(upgraded)) continue;
    seen.add(upgraded);
    images.push(upgraded);
    const liveRaw =
      img.getAttribute('data-live-video-url') ||
      img.getAttribute('data-live-video') ||
      img.closest('[data-live-video-url]')?.getAttribute('data-live-video-url') ||
      '';
    const liveUrl = liveRaw ? absoluteHttpUrl(liveRaw, pageUrl) : null;
    if (liveUrl && isHttpMediaUrl(liveUrl)) liveVideoByImage[upgraded] = liveUrl.trim();
  }

  // 卡片若直接带视频/实况标记：能从 DOM 读到直链就记录；只有标记没有直链时不伪造。
  const videoEl = target.querySelector('video');
  const videoUrlEl = target.querySelector('[data-video-url], [data-video-src]');
  const rawVideo =
    videoEl?.getAttribute('src') ||
    videoEl?.currentSrc ||
    videoEl?.querySelector('source')?.getAttribute('src') ||
    videoUrlEl?.getAttribute('data-video-url') ||
    videoUrlEl?.getAttribute('data-video-src') ||
    '';
  const videoMediaUrl = isHttpMediaUrl(rawVideo) ? rawVideo.trim() : undefined;
  const rawPoster = videoEl?.getAttribute('poster') ?? '';
  const videoPoster = isHttpMediaUrl(rawPoster)
    ? upgradeXiaohongshuImageUrl(rawPoster.trim())
    : null;
  if (videoPoster && !seen.has(videoPoster)) {
    seen.add(videoPoster);
    images.push(videoPoster);
  }
  const hasVideoMarker = Boolean(
    videoEl ||
      videoMediaUrl ||
      target.querySelector(
        '.play-icon, .video-icon, [class*="video-icon"], [class*="play-icon"], [data-note-type="video"], [data-type="video"]',
      ),
  );
  const videos: ExtractedVideo[] | undefined = hasVideoMarker
    ? [
        {
          id: 'v1',
          pageUrl: sourceUrl,
          ...(videoMediaUrl ? { mediaUrl: videoMediaUrl } : {}),
          ...(videoPoster ? { poster: videoPoster } : images[0] ? { poster: images[0] } : {}),
          platform: 'xiaohongshu',
        },
      ]
    : undefined;

  const tags: string[] = [];
  for (const tagEl of Array.from(target.querySelectorAll('.tag, #hash-tag, [class*="tag"]'))) {
    const name = textOf(tagEl).replace(/^#+/, '').trim();
    if (name && !tags.includes(name)) tags.push(name);
  }
  if (!title && images.length === 0 && !desc && !videos) {
    return { ok: false, error: t('没有找到可保存的笔记内容，请重试。') };
  }

  const lines: string[] = [];
  if (title) lines.push(title, '');
  if (author) lines.push(tf('作者：{0}', author), '');
  if (desc) lines.push(desc, '');
  for (const image of images) lines.push(`![](${image})`, '');
  if (tags.length > 0) lines.push(tags.map((tag) => `#${tag}`).join(' '));
  lines.push(tf('[在小红书查看原笔记]({0})', sourceUrl));
  const markdown = lines.join('\n').replace(/\n{3,}/g, '\n\n').trim();
  const imageMeta: ExtractedArticle['imageMeta'] = {};
  for (const image of images) {
    imageMeta[image] = {
      sourceUrl,
      ...(author ? { author } : {}),
      ...(liveVideoByImage[image] ? { liveVideoUrl: liveVideoByImage[image] } : {}),
    };
  }
  const article: ExtractedArticle = {
    title,
    author,
    published_at: null,
    excerpt: desc.slice(0, 120) || null,
    site: 'xiaohongshu.com',
    cover: images[0] ?? videoPoster ?? null,
    ...(authorAvatarUrl ? { authorAvatarUrl } : {}),
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    ...(videos ? { videos } : {}),
    wordCount: markdown.length,
    sourceUrl,
    ...(privateSourceUrl ? { privateSourceUrl } : {}),
    ...(images.length > 0 ? { imageMeta } : {}),
  };
  return { ok: true, article, url: sourceUrl, title };
}

async function extractXhsDetail(
  doc: Document,
  win: Window,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): Promise<InlineExtractionResult> {
  const extraction = await xiaohongshuSiteAdapter.extractArticle(doc, win, pageUrl, {
    mainWorld: mainWorld ?? null,
  });
  if (!extraction.ok) return { ok: false, error: extraction.error };
  const article = extraction.article;
  const note = parseXhsNote(doc, pageUrl, mainWorld ?? null);
  const sourceUrl = article.sourceUrl ?? pageUrl;
  const images = article.inlineImages ?? [];
  if (images.length > 0 || (note?.liveVideos && Object.keys(note.liveVideos).length > 0)) {
    const meta: ExtractedArticle['imageMeta'] = { ...(article.imageMeta ?? {}) };
    for (const imageUrl of images) {
      meta[imageUrl] = {
        ...(meta[imageUrl] ?? {}),
        sourceUrl,
        ...(article.author ? { author: article.author } : {}),
      };
    }
    if (note?.liveVideos) {
      for (const [url, liveVideoUrl] of Object.entries(note.liveVideos)) {
        if (!liveVideoUrl) continue;
        meta[url] = {
          ...(meta[url] ?? {}),
          sourceUrl,
          ...(article.author ? { author: article.author } : {}),
          liveVideoUrl,
        };
      }
    }
    article.imageMeta = meta;
  }
  const url = article.sourceUrl ?? pageUrl;
  return { ok: true, article, url, title: article.title };
}

/* ------------------------------------------------------------------ */
/* GitHub / Pinterest / B 站 / 公众号 / 知乎                            */
/* ------------------------------------------------------------------ */

function extractGithubInline(doc: Document, pageUrl: string): InlineExtractionResult {
  const extraction = renderGithubArticle(doc, pageUrl);
  if (!extraction.ok) return { ok: false, error: extraction.error };
  const article = extraction.article;
  return {
    ok: true,
    article,
    url: article.sourceUrl ?? pageUrl,
    title: article.title,
  };
}

function extractPinterestInline(
  target: Element | null,
  doc: Document,
  pageUrl: string,
  kind: 'pinterest-pin' | 'pinterest-card',
): InlineExtractionResult {
  if (!isPinterestUrl(pageUrl)) return { ok: false, error: t('当前页面不支持保存图片') };
  const candidate =
    kind === 'pinterest-card'
      ? target
        ? parsePinterestCard(target, pageUrl)
        : null
      : parsePinterestPinDetail(doc, pageUrl);
  if (!candidate) {
    return { ok: false, error: t('没有找到可保存的 Pinterest 图片，请重试。') };
  }
  const article = buildPinterestPinArticle(candidate);
  return { ok: true, article, url: article.sourceUrl ?? pageUrl, title: article.title };
}

async function extractBilibiliInline(
  doc: Document,
  win: Window,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): Promise<InlineExtractionResult> {
  if (biliPageKind(pageUrl) !== 'video') {
    return { ok: false, error: t('当前页面不是 B 站视频页。') };
  }
  const extraction = await bilibiliSiteAdapter.extractArticle(doc, win, pageUrl, {
    mainWorld: mainWorld ?? null,
  });
  if (!extraction.ok) return { ok: false, error: extraction.error };
  const article = extraction.article;
  return {
    ok: true,
    article,
    url: article.sourceUrl ?? pageUrl,
    title: article.title,
  };
}

async function extractWechatInline(
  doc: Document,
  win: Window,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): Promise<InlineExtractionResult> {
  const extraction = await wechatSiteAdapter.extractArticle(doc, win, pageUrl, {
    mainWorld: mainWorld ?? null,
  });
  if (!extraction.ok) return { ok: false, error: extraction.error };
  const article = extraction.article;
  return {
    ok: true,
    article,
    url: article.sourceUrl ?? pageUrl,
    title: article.title,
  };
}

function extractZhihuInline(
  target: Element | null,
  doc: Document,
  pageUrl: string,
): InlineExtractionResult {
  if (!zhihuPageKind(pageUrl)) return { ok: false, error: t('当前页面不支持剪藏') };
  const content = parseZhihuInlineContent(doc, pageUrl, target);
  if (!content) {
    return {
      ok: false,
      error: zhihuLoginRestricted(doc)
        ? t('请先登录知乎并打开具体问题或回答后再剪藏。')
        : t('没能读取到知乎正文，请等页面加载完成后再试。'),
    };
  }
  const article = renderZhihuArticle(doc, pageUrl, content);
  try {
    attachSiteSnapshot(article, buildZhihuSnapshotDocument(doc, pageUrl, content));
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] 知乎快照生成失败，仅保留纯净阅读：{0}', detail));
  }
  return {
    ok: true,
    article,
    url: article.sourceUrl ?? pageUrl,
    title: article.title,
  };
}

/* ------------------------------------------------------------------ */
/* 即刻 / Telegram / Substack 页内定向剪藏                              */
/* ------------------------------------------------------------------ */

function extractJikeInline(target: Element | null, doc: Document, pageUrl: string): InlineExtractionResult {
  if (!target || !target.isConnected) {
    return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };
  }
  const post = parseJikePost(doc, pageUrl);
  if (!post) {
    return { ok: false, error: t('还没读取到即刻公开帖子，请等页面加载完成后再试。') };
  }
  const article = renderJikeArticle(doc, pageUrl, post);
  return { ok: true, article, url: article.sourceUrl ?? pageUrl, title: article.title };
}

function extractTelegramInline(
  target: Element | null,
  doc: Document,
  pageUrl: string,
): InlineExtractionResult {
  if (!target || !target.isConnected) {
    return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };
  }
  const message = parseTelegramInlineMessage(doc, pageUrl, target);
  if (!message) {
    return { ok: false, error: t('没有找到可保存的 Telegram 公开消息，请刷新页面后重试。') };
  }
  const article = renderTelegramArticle(doc, pageUrl, message);
  return { ok: true, article, url: article.sourceUrl ?? pageUrl, title: article.title };
}

async function extractSubstackInline(
  target: Element | null,
  doc: Document,
  win: Window,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): Promise<InlineExtractionResult> {
  if (!target || !target.isConnected) {
    return { ok: false, error: t('页面内容已变化，请刷新页面后重试。') };
  }
  const extraction = await substackSiteAdapter.extractArticle(doc, win, pageUrl, {
    mainWorld: mainWorld ?? null,
  });
  if (!extraction.ok) return { ok: false, error: extraction.error };
  const article = extraction.article;
  return { ok: true, article, url: article.sourceUrl ?? pageUrl, title: article.title };
}

/* ------------------------------------------------------------------ */
/* 入口                                                                 */
/* ------------------------------------------------------------------ */

function findTarget(doc: Document, selector: string): Element | null {
  if (!selector.trim()) return null;
  try {
    return doc.querySelector(selector);
  } catch {
    return null;
  }
}

export async function runInlineExtraction(
  doc: Document,
  win: Window,
  input: InlineExtractionInput,
): Promise<InlineExtractionResult> {
  const pageUrl = input.pageUrl || doc.URL || '';
  const pageTitle = input.pageTitle || doc.title || '';
  const target = findTarget(doc, input.selector);
  switch (input.kind) {
    case 'x-tweet':
      if (input.site !== 'x') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractXInline(target, doc, pageUrl, pageTitle, win);
    case 'unsplash-photo':
      if (input.site !== 'unsplash') return { ok: false, error: t('当前页面不支持保存图片') };
      return extractUnsplashDetail(doc, pageUrl);
    case 'unsplash-card':
      if (input.site !== 'unsplash') return { ok: false, error: t('当前页面不支持保存图片') };
      return extractUnsplashCard(target, pageUrl);
    case 'xhs-note':
      if (input.site !== 'xiaohongshu') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractXhsDetail(doc, win, pageUrl, input.siteMainWorld);
    case 'xhs-card':
      if (input.site !== 'xiaohongshu') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractXhsCard(target, pageUrl);
    case 'github-repo':
    case 'github-issue':
    case 'github-pr':
      if (input.site !== 'github') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractGithubInline(doc, pageUrl);
    case 'pinterest-pin':
    case 'pinterest-card':
      if (input.site !== 'pinterest') return { ok: false, error: t('当前页面不支持保存图片') };
      return extractPinterestInline(target, doc, pageUrl, input.kind);
    case 'bili-video':
      if (input.site !== 'bilibili') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractBilibiliInline(doc, win, pageUrl, input.siteMainWorld);
    case 'wechat-article':
      if (input.site !== 'wechat') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractWechatInline(doc, win, pageUrl, input.siteMainWorld);
    case 'zhihu-article':
      if (input.site !== 'zhihu') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractZhihuInline(target, doc, pageUrl);
    case 'jike-post':
    case 'jike-article':
      if (input.site !== 'jike') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractJikeInline(target, doc, pageUrl);
    case 'telegram-post':
      if (input.site !== 'telegram') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractTelegramInline(target, doc, pageUrl);
    case 'substack-article':
      if (input.site !== 'substack') return { ok: false, error: t('当前页面不支持剪藏') };
      return extractSubstackInline(target, doc, win, pageUrl, input.siteMainWorld);
    default:
      return { ok: false, error: t('当前页面不支持剪藏') };
  }
}
