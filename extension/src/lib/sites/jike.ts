/**
 * 即刻公开分享页适配器（m.okjike.com/originalPosts/<id>）。
 *
 * - 短帖：走 X 短帖阅读样式，作者/时间/正文/图片/圈子话题齐全，不额外造标题；
 * - 长文：正文以 Markdown 标题开头，按文章样式保留标题、正文结构、图片与话题；
 * - web.okjike.com 登录外壳与私密/不可见帖子拒绝保存，不绕过登录；
 * - 高保真快照用干净正文重组，不携带 App 下载条、推荐流与互动计数。
 */
import { t, tf } from '../i18n';
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { applyArticleMeta } from '../articleMetaFormat';
import type { ArticleMeta } from '../articleMeta';
import { buildSnapshotDocument } from '../snapshot';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  attachSiteSnapshot,
  buildSnapshotShell,
} from './socialSnapshot';
import {
  isJikePostUrl,
  isJikePublicPostUrl,
  jikeIsLoginShell as isJikeLoginShellDocument,
  jikePostId,
  jikePostRoot,
} from './jikeDetect';
import { absoluteHttpUrl, textOf } from './articleSite';
import { markdownPlainText, renderSimpleMarkdownHtml } from './socialMarkdown';
import type { SiteAdapter, SiteProbeResult } from './types';

export const JIKE_ARTICLE_MARKER = '<!--fullfold-jike-article-->';

export interface JikePost {
  id: string | null;
  kind: 'short' | 'article';
  author: string | null;
  authorAvatarUrl: string | null;
  publishedAt: string | null;
  title: string;
  markdown: string;
  text: string;
  excerpt: string | null;
  topics: string[];
  images: string[];
  sourceUrl: string;
  cover: string | null;
}

interface JikeNextData {
  props?: {
    pageProps?: {
      post?: Record<string, unknown>;
    };
  };
}

function readNextData(doc: Document): Record<string, unknown> | null {
  const script = doc.querySelector('script#__NEXT_DATA__');
  const raw = (script?.textContent ?? '').trim();
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as JikeNextData;
    const post = parsed.props?.pageProps?.post;
    return post && typeof post === 'object' ? post : null;
  } catch {
    return null;
  }
}

function cleanUrl(raw: string, base: string): string | null {
  return absoluteHttpUrl(raw, base);
}

function cssBackgroundUrl(el: Element | null): string | null {
  if (!el) return null;
  const raw = el.getAttribute('style') ?? '';
  const match = raw.match(/background-image\s*:\s*url\(\s*(['"]?)(.*?)\1\s*\)/i);
  return match?.[2]?.trim() || null;
}

function domTextWithMarkdown(root: Element, base: string): string {
  const walk = (node: Node): string => {
    if (node.nodeType === 3) return node.textContent ?? '';
    if (node.nodeType !== 1) return '';
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (tag === 'br') return '\n';
    if (tag === 'script' || tag === 'style' || tag === 'svg') return '';
    const inner = Array.from(el.childNodes).map(walk).join('');
    if (tag === 'a') {
      const href = cleanUrl(el.getAttribute('href') ?? '', base);
      const label = inner.trim();
      return href && label ? `[${label}](${href})` : inner;
    }
    if (tag === 'strong' || tag === 'b') return inner.trim() ? `**${inner.trim()}**` : '';
    if (tag === 'em' || tag === 'i') return inner.trim() ? `*${inner.trim()}*` : '';
    if (tag === 'code') return inner.trim() ? `\`${inner.trim()}\`` : '';
    return inner;
  };
  return Array.from(root.childNodes).map(walk).join('');
}

function normalizeContent(raw: string): string {
  return raw
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function parseLongTitle(content: string): { title: string; body: string } | null {
  const match = content.match(/^(#{1,3})\s+(.+?)\s*(?:\n|$)/);
  if (!match) return null;
  const title = match[2]!.replace(/\s+#+\s*$/, '').trim();
  if (!title) return null;
  const body = content.slice(match[0].length).replace(/^\n+/, '').trim();
  return { title, body };
}

function collectTopics(post: Record<string, unknown> | null, doc: Document): string[] {
  const out: string[] = [];
  const push = (raw: unknown): void => {
    if (typeof raw !== 'string') return;
    const value = raw.replace(/^#+/, '').trim();
    if (value && !out.includes(value)) out.push(value);
  };
  const topic = post?.topic as Record<string, unknown> | undefined;
  if (topic && typeof topic === 'object') push(topic.content);
  const related = post?.relatedHashtags;
  if (Array.isArray(related)) {
    for (const item of related) {
      if (typeof item === 'string') push(item);
      else if (item && typeof item === 'object') {
        const record = item as Record<string, unknown>;
        push(record.content ?? record.name ?? record.title);
      }
    }
  }
  for (const el of Array.from(
    doc.querySelectorAll('.post-page a[href*="/topics/"] h3, .post-page .circle h3'),
  )) {
    push(textOf(el));
  }
  return out.slice(0, 12);
}

function collectJsonImages(post: Record<string, unknown> | null, base: string): string[] {
  const out: string[] = [];
  const pictures = post?.pictures;
  if (Array.isArray(pictures)) {
    for (const item of pictures) {
      if (!item || typeof item !== 'object') continue;
      const record = item as Record<string, unknown>;
      for (const key of ['picUrl', 'middlePicUrl', 'smallPicUrl', 'thumbnailUrl']) {
        const url = cleanUrl(typeof record[key] === 'string' ? (record[key] as string) : '', base);
        if (url) {
          if (!out.includes(url)) out.push(url);
          break;
        }
      }
    }
  }
  return out;
}

function collectDomImages(doc: Document, base: string): string[] {
  const out: string[] = [];
  const root = jikePostRoot(doc);
  if (!root) return out;
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (img.closest('.avatar, [class*="avatar"]')) continue;
    const raw = img.getAttribute('src') || img.getAttribute('data-src') || '';
    const url = cleanUrl(raw, base);
    if (!url) continue;
    if (/avatar|profile/i.test(url)) continue;
    if (!out.includes(url)) out.push(url);
  }
  return out;
}

function collectAuthorAvatar(post: Record<string, unknown> | null, doc: Document, base: string): string | null {
  const user = post?.user as Record<string, unknown> | undefined;
  const avatar = user?.avatarImage as Record<string, unknown> | undefined;
  for (const key of ['picUrl', 'middlePicUrl', 'smallPicUrl', 'thumbnailUrl']) {
    const url = cleanUrl(typeof avatar?.[key] === 'string' ? (avatar[key] as string) : '', base);
    if (url) return url;
  }
  const profile = cleanUrl(typeof user?.profileImageUrl === 'string' ? (user.profileImageUrl as string) : '', base);
  if (profile) return profile;
  const styleUrl = cssBackgroundUrl(doc.querySelector('.post-page .avatar, .post-page [class*="avatar"]'));
  return cleanUrl(styleUrl ?? '', base);
}

function appendImages(markdown: string, images: string[]): string {
  const missing = images.filter((url) => !markdown.includes(url));
  if (missing.length === 0) return markdown;
  const blocks = missing.map((url, index) => `![图片 ${index + 1}](${url})`);
  return `${markdown.trim()}\n\n${blocks.join('\n\n')}`.trim();
}

function buildMeta(topics: string[]): ArticleMeta {
  return {
    authors: [],
    organizations: [],
    columnName: null,
    publishedAt: null,
    submittedAt: null,
    modifiedAt: null,
    keywords: [],
    topics,
    doi: null,
    citation: null,
  };
}

/** 从公开即刻页面解析帖子；登录壳 / 不可见 / 私密内容返回 null。 */
export function parseJikePost(doc: Document, pageUrl: string): JikePost | null {
  if (!isJikePostUrl(pageUrl)) return null;
  if (!isJikePublicPostUrl(pageUrl)) return null;
  if (isJikeLoginShellDocument(doc, pageUrl)) return null;
  const root = jikePostRoot(doc);
  if (!root) return null;
  const post = readNextData(doc);
  const status = typeof post?.status === 'string' ? post.status : '';
  if (status && status !== 'NORMAL') return null;
  if (post?.isValid === false) return null;

  const base = doc.baseURI || pageUrl;
  const id = (typeof post?.id === 'string' ? post.id : null) ?? jikePostId(pageUrl);
  const author =
    textOf(root.querySelector('.info .title, .post-wrap > .wrap .info .title')) ||
    (typeof (post?.user as Record<string, unknown> | undefined)?.screenName === 'string'
      ? ((post?.user as Record<string, unknown>).screenName as string)
      : null) ||
    null;
  const authorAvatarUrl = collectAuthorAvatar(post, doc, base);
  const createdAt = typeof post?.createdAt === 'string' ? post.createdAt.trim() : '';
  const publishedAt = createdAt || textOf(root.querySelector('.info .subtitle')) || null;

  let content = typeof post?.content === 'string' ? normalizeContent(post.content) : '';
  if (!content) {
    const textEl = root.querySelector('.text');
    if (textEl) content = normalizeContent(domTextWithMarkdown(textEl, base));
  }
  if (!content) return null;

  const images = (() => {
    const jsonImages = collectJsonImages(post, base);
    return jsonImages.length > 0 ? jsonImages : collectDomImages(doc, base);
  })();
  const topics = collectTopics(post, doc);
  const long = parseLongTitle(content);
  const kind: JikePost['kind'] = long ? 'article' : 'short';
  let title: string;
  let body: string;
  if (long) {
    title = long.title;
    body = long.body;
  } else {
    title = content.split('\n').map((line) => line.trim()).find(Boolean)?.slice(0, 120) ?? '';
    body = content;
  }
  if (!title) title = author ?? t('即刻');
  let markdown = body;
  markdown = appendImages(markdown, images);
  if (topics.length > 0) {
    const holder = { markdown, text: '' };
    applyArticleMeta(holder, buildMeta(topics), {
      metaPosition: 'none',
      includeMeta: false,
      includeKeywords: false,
      includeCitation: false,
      includeTags: true,
    });
    markdown = holder.markdown;
  }
  if (kind === 'article') markdown = `${JIKE_ARTICLE_MARKER}\n\n${markdown}`.trim();
  const plain = markdownPlainText(markdown);
  const sourceUrl = id ? `https://m.okjike.com/originalPosts/${id}` : pageUrl.split('#')[0]!;
  return {
    id,
    kind,
    author,
    authorAvatarUrl,
    publishedAt,
    title,
    markdown,
    text: plain,
    excerpt: plain.slice(0, 160) || null,
    topics,
    images,
    sourceUrl,
    cover: images[0] ?? null,
  };
}

export function buildJikeSnapshotDocument(
  doc: Document,
  pageUrl: string,
  post: JikePost,
): ReturnType<typeof buildSnapshotDocument> {
  const bodyHtml = renderSimpleMarkdownHtml(post.markdown);
  const shell = buildSnapshotShell({
    site: t('即刻'),
    title: post.title,
    author: post.author,
    publishedAt: post.publishedAt,
    sourceUrl: post.sourceUrl || pageUrl,
    bodyHtml: `<div class="fullfold-jike-post" data-fullfold-jike-kind="${post.kind}">${bodyHtml}</div>`,
    footNote: t('仅在公开分享页剪藏，原帖互动与推荐内容未收录。'),
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml: shell,
    fallbackCss: SOCIAL_SNAPSHOT_FALLBACK_CSS,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
    documentTitle: post.title,
  });
}

export function renderJikeArticle(doc: Document, pageUrl: string, post: JikePost): ExtractedArticle {
  const article: ExtractedArticle = {
    title: post.title,
    author: post.author,
    published_at: post.publishedAt,
    excerpt: post.excerpt,
    site: 'okjike.com',
    cover: post.cover,
    markdown: post.markdown,
    html: renderSimpleMarkdownHtml(post.markdown),
    text: post.text,
    inlineImages: post.images,
    wordCount: post.text.length,
    sourceUrl: post.sourceUrl,
    ...(post.authorAvatarUrl ? { authorAvatarUrl: post.authorAvatarUrl } : {}),
  };
  try {
    attachSiteSnapshot(article, buildJikeSnapshotDocument(doc, pageUrl, post));
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] 即刻快照生成失败，仅保留纯净阅读：{0}', detail));
  }
  return article;
}

export const jikeSiteAdapter: SiteAdapter = {
  id: 'jike',
  siteLabel: t('即刻'),
  matchUrl: isJikePostUrl,
  probe: (doc, url): SiteProbeResult | null => {
    if (!isJikePostUrl(url)) return null;
    if (!isJikePublicPostUrl(url) || isJikeLoginShellDocument(doc, url)) {
      return {
        siteId: 'jike',
        siteLabel: t('即刻'),
        pageKind: 'restricted',
        badgeText: t('已识别：即刻'),
        description: t('这是即刻登录页，请打开公开分享页后再剪藏。'),
        preferredTab: 'article',
      };
    }
    const post = parseJikePost(doc, url);
    if (!post) {
      return {
        siteId: 'jike',
        siteLabel: t('即刻'),
        pageKind: 'restricted',
        badgeText: t('已识别：即刻公开帖'),
        description: t('还没读取到即刻公开帖子，请等页面加载完成后再试。'),
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'jike',
      siteLabel: t('即刻'),
      pageKind: post.kind === 'article' ? 'article' : 'post',
      badgeText:
        post.kind === 'article' ? t('已识别：即刻长文') : t('已识别：即刻公开帖'),
      description: t('保存作者、正文、配图与圈子话题，页面导航与推荐流不进正文。'),
      preferredTab: 'article',
      imageCountHint: post.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    if (!isJikePostUrl(url)) return { ok: false, error: t('不是可识别的即刻页面。') };
    if (!isJikePublicPostUrl(url) || isJikeLoginShellDocument(doc, url)) {
      return { ok: false, error: t('这是即刻登录页，请打开公开分享页后再剪藏。') };
    }
    const post = parseJikePost(doc, url);
    if (!post) {
      return { ok: false, error: t('还没读取到即刻公开帖子，请等页面加载完成后再试。') };
    }
    return { ok: true, article: renderJikeArticle(doc, url, post) };
  },
};
