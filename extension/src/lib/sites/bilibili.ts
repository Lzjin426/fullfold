import { t, tf } from '../i18n';
/**
 * 哔哩哔哩适配：专栏（column）、图文动态（opus）与视频页（video）。
 * 视频页从主世界 `__INITIAL_STATE__.videoData` 精准取标题、UP 主、简介与高清封面，
 * 正文原位输出 `<video data-ff-id>` + 简介，绝不落入通用 Defuddle 抓出一堆脏导航。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { extractArticleMeta } from '../articleMeta';
import { applyArticleMeta } from '../articleMetaFormat';
import type { CollectedPageImage } from '../collect';
import type { ExtractedVideo } from '../inlineVideo';
import { isHttpMediaUrl, videoTag } from '../inlineVideo';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildBiliSnapshotDocument } from './biliSnapshot';

export type BiliPageKind = 'column' | 'opus' | 'video';

export function biliPageKind(url: string): BiliPageKind | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 't.bilibili.com') return 'opus';
    if (!/(^|\.)bilibili\.com$/.test(host)) return null;
    if (/^\/read\/cv\d+/i.test(u.pathname)) return 'column';
    if (/^\/opus\//.test(u.pathname)) return 'opus';
    if (/^\/video\/(?:BV[0-9A-Za-z]+|av\d+)/i.test(u.pathname)) return 'video';
  } catch {
    // ignore
  }
  return null;
}

/** 去掉 B 站 CDN 的 @...w_...h / @...q / @progressive 压缩后缀，补全 https。 */
export function cleanBiliImage(raw: string): string {
  if (!raw) return '';
  try {
    const u = new URL(raw, 'https://www.bilibili.com/');
    // 只接受网页图片协议：data:/blob:/javascript: 都不能写进快照或下载清单。
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return '';
    u.protocol = 'https:';
    u.pathname = u.pathname.replace(/@[^/]*$/, '');
    return u.href;
  } catch {
    return '';
  }
}

/** 从 `/video/BV…` 链接里取 bvid（小写归一）；非 BV 链接返回 null。 */
export function biliBvidFromUrl(url: string): string | null {
  try {
    const match = new URL(url).pathname.match(/^\/video\/(BV[0-9A-Za-z]+)/i);
    return match ? match[1].toLowerCase() : null;
  } catch {
    return null;
  }
}

/**
 * SPA 在站内切换视频时 `__INITIAL_STATE__.videoData` 可能仍是上一条：
 * URL 的 bvid 与主世界不一致就整包作废，退回活 DOM，绝不把旧视频写进新剪藏。
 */
function freshBiliVideoData(
  url: string,
  mainWorld?: Record<string, unknown> | null,
): Record<string, unknown> | undefined {
  const data = mainWorld?.video as Record<string, unknown> | undefined;
  if (!data) return undefined;
  const expected = biliBvidFromUrl(url);
  if (!expected) return data;
  const actual = String(data.bvid ?? '').trim().toLowerCase();
  return actual === expected ? data : undefined;
}

function unixDate(value: unknown): string | null {
  const sec = Number(value);
  if (!Number.isFinite(sec) || sec <= 0) return null;
  return new Date(sec * 1000).toISOString().slice(0, 10);
}

/** `2026年11月15日 09:40` / `2026-11-15` / ISO 时间串 → `YYYY-MM-DD`。 */
function normalizeBiliDate(raw: string): string | null {
  const match = raw.match(/(\d{4})\s*(?:[-/.]|年)\s*(\d{1,2})\s*(?:[-/.]|月)\s*(\d{1,2})\s*日?/);
  if (!match) return null;
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  return `${match[1]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

/**
 * 发布日期：优先页面上显示的日期文本（opus 作者模块等），主世界时间戳兜底。
 * 新 opus 布局把日期放在 `.opus-module-author__pub__text`，且用「年月日」中文格式。
 */
export function biliPublishedAt(
  doc: Document,
  mainWorld?: Record<string, unknown> | null,
): string | null {
  for (const selector of [
    '.opus-module-author__pub__text',
    '.opus-module-author__pubdate',
    '.opus-module-author__pub',
    '.pubdate-ip-text',
    '.pubdate',
    '.publish-text',
    '.read-info-pubdate',
  ]) {
    const date = normalizeBiliDate(textOf(doc.querySelector(selector)));
    if (date) return date;
  }
  // 模板类名会变：只在作者信息区整块文本里再找一次中文日期，避免标题里的日期被误当成发布时间。
  for (const selector of ['.opus-module-author', '.opus-module-info', '.read-info']) {
    const date = normalizeBiliDate(textOf(doc.querySelector(selector)));
    if (date) return date;
  }
  const metaDate = normalizeBiliDate(
    doc
      .querySelector('meta[property="article:published_time"], meta[itemprop="datePublished"]')
      ?.getAttribute('content') ?? '',
  );
  if (metaDate) return metaDate;
  return unixDate(mainWorld?.opusPubTs ?? mainWorld?.readPubTs);
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

/** 清掉 query/hash，用于专栏/动态规范地址。 */
function cleanCanonical(url: string): string {
  try {
    const u = new URL(url);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return url.split('#')[0].split('?')[0];
  }
}

/**
 * 视频页规范地址：保留业务参数 `p`（正整数分 P）作为稳定标识，剥离追踪/回跳参数与 hash。
 * 不再用通用的 cleanCanonical 把 p 一起删掉，否则不同分 P 会塌成同一来源地址。
 */
function cleanVideoCanonical(url: string): string {
  try {
    const u = new URL(url);
    const rawP = u.searchParams.get('p')?.trim() ?? '';
    const page = /^[1-9]\d{0,3}$/.test(rawP) ? rawP : null;
    u.search = '';
    u.hash = '';
    if (page) u.searchParams.set('p', page);
    return u.href;
  } catch {
    return url.split('#')[0];
  }
}

const BILI_EXCLUDED =
  'bili-comments, .comment, .comment-wrapper, #comment, #commentapp, .rec-list, .recommend-list-v1, ' +
  // 专栏浮动目录不是正文：即使新布局把它塞进正文容器，也不能进入纯净阅读。
  '.opus-toc, .opus-toc--expanded, .opus-toc__panel';

/** 话题标签：opus 的 `.opus-module-topic`、专栏/视频标签链接；逐链接优先，容器纯文本兜底。 */
function biliTopics(doc: Document): string[] {
  const out: string[] = [];
  const push = (raw: string): void => {
    const text = raw.replace(/^#+/, '').replace(/#+$/, '').trim();
    if (!text || text.length > 60) return;
    for (const part of text.split(/\s*#\s*|\s*·\s*/)) {
      const value = part.trim();
      if (value) out.push(value);
    }
  };
  for (const anchor of Array.from(
    doc.querySelectorAll('.opus-module-topic a, .tag-link, .video-tag a, .tag-list a'),
  )) {
    if (anchor.closest(BILI_EXCLUDED)) continue;
    push(textOf(anchor));
  }
  for (const el of Array.from(doc.querySelectorAll('.opus-module-topic, .video-tag'))) {
    if (el.closest(BILI_EXCLUDED)) continue;
    if (el.querySelector('a')) continue;
    push(textOf(el));
  }
  return out;
}

/** 按选择器优先级逐个查询：querySelector 逗号列表会按文档顺序命中，祖先外壳会抢先。 */
function firstInPriority(doc: Document, selectors: string[]): Element | null {
  for (const selector of selectors) {
    const found = doc.querySelector(selector);
    if (found) return found;
  }
  return null;
}

function articleScope(doc: Document, kind: BiliPageKind): Element | null {
  if (kind === 'column') {
    return firstInPriority(doc, ['#read-article-holder', '.article-content', '.opus-module-content']);
  }
  // 动态正文与 bili-album 是同级节点，必须拿外层容器，不能只取 .bili-rich-text。
  const dynamic = doc.querySelector('.bili-dyn-item__main');
  if (dynamic) return dynamic;
  // 新 opus 页 `.opus-detail` 是整页外壳（标题/作者/标签/分享条/评论区入口都在里面），
  // 真正正文只在 `.opus-module-content`；只有旧页面缺正文容器时才退回外壳。
  return firstInPriority(doc, ['.opus-module-content', '.bili-rich-text', '.opus-detail']);
}

/** 正文配图：头像、挂件、表情、评论与过小的装饰图一律不算。 */
function articleImageUrl(img: Element): string | null {
  if (
    img.closest(
      `.avatar, .bili-avatar, .up-info, .opus-module-author, .bili-dyn-item__avatar, ${BILI_EXCLUDED}`,
    )
  ) {
    return null;
  }
  const raw =
    img.getAttribute('data-src') ||
    (img as HTMLImageElement).currentSrc ||
    img.getAttribute('src') ||
    '';
  // `/bfs/face/` 是 B 站头像专用目录：opus 布局的头像类名对不上 `.avatar` 也能拦住。
  if (!raw || /avatar|emoji|\/bfs\/face\//i.test(raw)) return null;
  const width = Number(img.getAttribute('width') ?? 0);
  if (width && width < 120) return null;
  return cleanBiliImage(raw);
}

/** 作者区头像：只认作者模块，排除评论区、推荐流与顶栏登录用户头像，跳过 data/blob 占位图。 */
function biliAuthorAvatar(doc: Document): string | null {
  const excluded = `${BILI_EXCLUDED}, #biliMainHeader, .bili-header, .bili-header__bar, header, nav`;
  for (const selector of [
    '.opus-module-author__avatar img',
    '.opus-module-author__avatar',
    '.up-avatar img',
    '.upinfo-avatar img',
    '.up-info__avatar img',
    '.video-up-avatar img',
    '.bili-dyn-item__avatar img',
    '.bili-avatar img',
  ]) {
    for (const node of Array.from(doc.querySelectorAll(selector))) {
      if (node.closest(excluded)) continue;
      const img = node.tagName.toLowerCase() === 'img' ? node : node.querySelector('img');
      if (!img) continue;
      for (const attr of ['data-src', 'src']) {
        const raw = (img.getAttribute(attr) ?? '').trim();
        if (!raw || /^(data:|blob:)/i.test(raw)) continue;
        const url = cleanBiliImage(raw);
        if (url) return url;
      }
    }
  }
  return null;
}

export function articleImages(doc: Document, kind: BiliPageKind): string[] {
  const scope = articleScope(doc, kind);
  if (!scope) return [];
  const out: string[] = [];
  for (const img of Array.from(scope.querySelectorAll('img'))) {
    const url = articleImageUrl(img);
    if (url && !out.includes(url)) out.push(url);
  }
  return out;
}

function plainTextBlocks(scope: Element): string[] {
  // 老动态/opus 正文可能整体是 div + <br>，没有 p/li 可抓；此时按可见行兜底。
  const clone = scope.cloneNode(true) as Element;
  clone.querySelectorAll(BILI_EXCLUDED).forEach((node) => node.remove());
  clone.querySelectorAll('br').forEach((br) => br.replaceWith('\n'));
  // 没有 p/li 的老正文常是嵌套 div，补行尾换行，避免两段粘成一行。
  clone.querySelectorAll('div, section, article, figure, figcaption').forEach((node) => {
    node.append('\n');
  });
  return (clone.textContent ?? '')
    .split(/\n+/)
    .map((line) => line.replace(/\s+/g, ' ').trim())
    .filter(Boolean);
}

function isTextBlock(el: Element): boolean {
  return /^(?:h1|h2|h3|p|blockquote|li)$/i.test(el.tagName);
}

/** 行内 Markdown：保留加粗/斜体/删除线/行内代码/链接，正文媒体由块级逻辑单独输出。 */
function inlineBiliMarkdown(node: Node, base: string): string {
  if (node.nodeType === 3) return node.textContent ?? '';
  if (node.nodeType !== 1) return '';
  const el = node as Element;
  const tag = el.tagName.toLowerCase();
  if (tag === 'br') return ' ';
  if (tag === 'img') return '';
  const inner = Array.from(el.childNodes).map((child) => inlineBiliMarkdown(child, base)).join('');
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
      const href = el.getAttribute('href') ?? '';
      let absolute = '';
      try {
        const url = new URL(href, base || 'https://www.bilibili.com/');
        if (url.protocol === 'http:' || url.protocol === 'https:') absolute = url.href;
      } catch {
        // ignore
      }
      const label = inner.trim();
      if (!absolute) return label;
      return `[${label || absolute}](${absolute})`;
    }
    default:
      return inner;
  }
}

function textBlockMarkdown(el: Element, base: string): string {
  const text = textOf(el);
  if (!text) return '';
  const inline = inlineBiliMarkdown(el, base).replace(/\s+/g, ' ').trim() || text;
  switch (el.tagName.toLowerCase()) {
    case 'h1':
      return `# ${inline}`;
    case 'h2':
      return `## ${inline}`;
    case 'h3':
      return `### ${inline}`;
    // blockquote/li 的文本已由外层节点整体输出，内部 p/li 不能重复。
    case 'li':
      return `- ${inline}`;
    case 'blockquote':
      return `> ${inline}`;
    default:
      return inline;
  }
}

/**
 * 按 DOM 原始顺序输出正文与配图：段落、标题、引用、列表与图片交错，
 * 不再把所有配图抽出来堆到文末，图文对应关系不丢。
 */
function articleMarkdown(scope: Element): { markdown: string; images: string[] } {
  const blocks: string[] = [];
  const images: string[] = [];
  const base = scope.ownerDocument?.baseURI || 'https://www.bilibili.com/';
  let textBlocks = 0;
  const pushImage = (img: Element): void => {
    const url = articleImageUrl(img);
    if (!url || images.includes(url)) return;
    images.push(url);
    const alt = (img.getAttribute('alt') ?? '').replace(/\s+/g, ' ').trim();
    blocks.push(`![${alt}](${url})`);
  };
  const visit = (root: Element): void => {
    for (const child of Array.from(root.children)) {
      if (child.closest(BILI_EXCLUDED)) continue;
      const tag = child.tagName.toLowerCase();
      if (tag === 'img') {
        pushImage(child);
        continue;
      }
      // figure 里的说明文字保持原样丢弃，只取图片本身（与原行为一致）。
      if (tag === 'figure') {
        for (const img of Array.from(child.querySelectorAll('img'))) pushImage(img);
        continue;
      }
      if (isTextBlock(child)) {
        const block = textBlockMarkdown(child, base);
        if (block) {
          blocks.push(block);
          textBlocks += 1;
        }
        // 段落里内嵌的图紧跟在这一段之后。
        for (const img of Array.from(child.querySelectorAll('img'))) pushImage(img);
        continue;
      }
      visit(child);
    }
  };
  visit(scope);
  // 老动态/opus 正文可能整体是 div + <br>，没有 p/li 可抓；此时按可见行兜底，
  // 图片无法可靠定位，仍按收集顺序排在文字后面。
  if (textBlocks === 0) {
    return {
      markdown: [plainTextBlocks(scope).join('\n'), ...blocks].filter(Boolean).join('\n\n').trim(),
      images,
    };
  }
  return { markdown: blocks.join('\n\n').trim(), images };
}

/**
 * 视频页（/video/BV*、/video/av*）：主世界 `videoData` 优先，缺失时退回活 DOM 与 og 元数据。
 * 正文只放原位视频标签 + 简介，不把导航、推荐与弹幕抓进纯净阅读。
 */
function renderVideoPage(
  doc: Document,
  url: string,
  mainWorld?: Record<string, unknown> | null,
): ExtractedArticle | null {
  const data = freshBiliVideoData(url, mainWorld);
  // 兼容两种形状：mainWorld 精简后的扁平字段，或直接注入的原始 videoData。
  const owner = data?.owner as Record<string, unknown> | undefined;
  const dimension = data?.dimension as Record<string, unknown> | undefined;
  const title =
    String(data?.title ?? '').trim() ||
    textOf(doc.querySelector('h1.video-title, h1[title], .video-title, h1')) ||
    (doc.title ?? '').replace(/_哔哩哔哩_bilibili$/i, '').trim();
  const author =
    String(data?.author ?? owner?.name ?? '').trim() ||
    textOf(doc.querySelector('.up-name, .up-info--name, .username, .up-info__name')) ||
    null;
  const desc =
    String(data?.desc ?? '').trim() ||
    textOf(doc.querySelector('.desc-info-text, .video-desc, .basic-desc-info, .desc-info')) ||
    (doc.querySelector('meta[name="description"]')?.getAttribute('content') ?? '').trim();
  const rawPic =
    String(data?.pic ?? '').trim() ||
    (doc.querySelector('meta[property="og:image"]')?.getAttribute('content') ?? '').trim();
  const pic = cleanBiliImage(rawPic);
  const poster = isHttpMediaUrl(pic) ? pic : null;
  if (!title && !desc && !poster) return null;

  const durationSeconds = Number(data?.duration);
  const durationMs =
    Number.isFinite(durationSeconds) && durationSeconds > 0
      ? Math.round(durationSeconds * 1000)
      : null;
  const width = Number(data?.width ?? dimension?.width);
  const height = Number(data?.height ?? dimension?.height);
  const publishedAt =
    unixDate(data?.pubdate) ?? biliPublishedAt(doc, mainWorld);

  const video: ExtractedVideo = {
    id: 'v1',
    pageUrl: cleanVideoCanonical(url),
    platform: 'bilibili',
    ...(poster ? { poster } : {}),
    ...(durationMs ? { durationMs } : {}),
    ...(Number.isFinite(width) && width > 0 ? { width: Math.round(width) } : {}),
    ...(Number.isFinite(height) && height > 0 ? { height: Math.round(height) } : {}),
  };
  const markdown = [videoTag({ id: 'v1', poster }), desc].filter(Boolean).join('\n\n').trim();
  const authorAvatarUrl = biliAuthorAvatar(doc);
  const article: ExtractedArticle = {
    title: title || t('哔哩哔哩视频'),
    author,
    ...(authorAvatarUrl ? { authorAvatarUrl } : {}),
    published_at: publishedAt,
    excerpt: desc.slice(0, 120) || null,
    site: 'bilibili.com',
    cover: poster,
    markdown,
    html: '',
    text: markdown,
    inlineImages: [],
    videos: [video],
    wordCount: markdown.length,
    sourceUrl: cleanVideoCanonical(url),
  };
  const meta = extractArticleMeta(doc, {
    title: article.title,
    site: 'bilibili.com',
    author,
    publishedAt,
    includeKeywords: false,
    includeCitation: false,
    includeRelTags: false,
    topicSource: biliTopics,
  });
  applyArticleMeta(article, meta, {
    metaPosition: 'prepend',
    includeKeywords: false,
    includeCitation: false,
  });
  return article;
}

function renderArticlePage(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld?: Record<string, unknown> | null,
): ExtractedArticle | null {
  const scope = articleScope(doc, kind);
  if (!scope) return null;
  const title =
    textOf(doc.querySelector('.opus-module-title, .title-container h1, h1.article-title, h1')) || doc.title;
  const author = textOf(doc.querySelector('.opus-module-author__name, .up-name, .author-name')) || null;
  const { markdown, images } = articleMarkdown(scope);
  if (!markdown) return null;
  const excerpt = markdown.replace(/!\[[^\]]*\]\([^)]*\)/g, ' ').replace(/\s+/g, ' ').trim();
  const authorAvatarUrl = biliAuthorAvatar(doc);
  const publishedAt = biliPublishedAt(doc, mainWorld);
  const article: ExtractedArticle = {
    title,
    author,
    ...(authorAvatarUrl ? { authorAvatarUrl } : {}),
    published_at: publishedAt,
    excerpt: excerpt.slice(0, 120) || null,
    site: 'bilibili.com',
    cover: images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    wordCount: markdown.length,
    sourceUrl: cleanCanonical(url),
  };
  const meta = extractArticleMeta(doc, {
    title,
    site: 'bilibili.com',
    author,
    publishedAt,
    includeKeywords: false,
    includeCitation: false,
    includeRelTags: false,
    topicSource: biliTopics,
  });
  applyArticleMeta(article, meta, {
    metaPosition: 'prepend',
    includeKeywords: false,
    includeCitation: false,
  });
  return article;
}

export function renderBiliArticle(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld?: Record<string, unknown> | null,
): ArticleExtraction {
  const article =
    kind === 'video'
      ? renderVideoPage(doc, url, mainWorld)
      : renderArticlePage(doc, url, kind, mainWorld);
  if (!article) return { ok: false, error: t('没有找到正文，请等待页面加载完成后再保存。') };
  // 快照失败只影响「网页快照」视图，纯净阅读与封面图照旧保存。
  try {
    attachSiteSnapshot(article, buildBiliSnapshotDocument(doc, url));
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] B 站快照生成失败，仅保留纯净阅读：{0}', detail));
  }
  return { ok: true, article };
}

export const bilibiliSiteAdapter: SiteAdapter = {
  id: 'bilibili',
  siteLabel: t('哔哩哔哩'),
  matchUrl: (url) => biliPageKind(url) !== null,
  // 专栏/动态/视频页都取主世界状态（发布时间戳、videoData）。
  needsMainWorldState: (url) => biliPageKind(url) !== null,
  probe: (_doc, url): SiteProbeResult | null => {
    const kind = biliPageKind(url);
    if (!kind) return null;
    if (kind === 'video') {
      return {
        siteId: 'bilibili',
        siteLabel: t('哔哩哔哩'),
        pageKind: kind,
        badgeText: t('已识别：哔哩哔哩视频'),
        description: t('保存视频封面、标题与简介，视频在桌面端按需下载。'),
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'bilibili',
      siteLabel: t('哔哩哔哩'),
      pageKind: kind,
      badgeText: t('已识别：哔哩哔哩专栏 / 动态'),
      description: t('完整离线保存正文与高清配图，已屏蔽评论区与推荐。'),
      preferredTab: 'article',
    };
  },
  extractArticle: async (doc, _win, url, options): Promise<ArticleExtraction> => {
    const kind = biliPageKind(url);
    if (!kind) return { ok: false, error: t('不是可识别的哔哩哔哩页面。') };
    return renderBiliArticle(doc, url, kind, options.mainWorld);
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const kind = biliPageKind(url);
    if (!kind || kind === 'video') return null;
    const author =
      textOf(doc.querySelector('.up-name, .opus-module-author__name, .bili-dyn-item__author')) || null;
    const images: CollectedPageImage[] = articleImages(doc, kind).map((imageUrl) => ({
      url: imageUrl,
      alt: doc.title,
      caption: author ? tf('作者：{0}', author) : '',
      width: 0,
      height: 0,
      author: author ?? undefined,
      sourceUrl: cleanCanonical(url),
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: doc.title,
      author,
      sourceUrl: cleanCanonical(url),
      images,
    };
  },
};
