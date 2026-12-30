import { t, tf } from '../i18n';
/**
 * 中文文章站（少数派 / 掘金 / CSDN）共用的正文剪藏框架。
 *
 * 适配器在各自文件里声明选择器与站内清洗规则；正文 Markdown、精准收图与
 * 主栏离线快照共用这里的实现，避免三份同构代码漂移：
 * - 正文容器克隆后先做站内清洗（代码块 UI、行号列、评论卡），再绝对化图片；
 * - Markdown 走 Defuddle（与知乎专栏同一调用口径），失败时退回纯文本；
 * - 快照沿用 buildSnapshotDocument，sanitize 钩子只剔除导航/侧栏/评论/推荐流。
 */
import Defuddle from 'defuddle/full';
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { extractArticleMeta } from '../articleMeta';
import { applyArticleMeta, escapeMarkdownText } from '../articleMetaFormat';
import type { CollectedPageImage } from '../collect';
import { isJunkImageUrl } from '../imageJunk';
import { buildSnapshotDocument, type SnapshotDocument } from '../snapshot';
import { attachSiteSnapshot, removeSnapshotNodes } from './socialSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteId, SiteProbeResult } from './types';

export interface ArticleSiteConfig {
  id: SiteId;
  siteLabel: string;
  /** article.site 字段（域名口径，与微信一致）。 */
  siteName: string;
  /** 正文容器选择器，按优先级取第一个有文字的。 */
  contentSelectors: string[];
  titleSelectors: string[];
  /** 非标题标签结构（如 arXiv `Title:` 描述符）的自定义标题提取，优先于 titleSelectors。 */
  titleFromDoc?: (doc: Document) => string | null;
  /** 副标题选择器（Substack 等有副标题的文章站）。 */
  subtitleSelectors?: string[];
  /** 自定义域名的文档特征匹配（与 matchUrl 二选一命中即可）。 */
  matchesDocument?: (doc: Document, url: string) => boolean;
  /** 作者头像候选（img 或其容器）；只取 http(s) 头像地址。 */
  avatarSelectors?: string[];
  /** doc.title / og:title 兜底时剥掉的站点后缀。 */
  titleSuffixes?: RegExp[];
  authorSelectors: string[];
  /** 多作者等自定义作者提取（优先于 authorSelectors）。 */
  authorFromDoc?: (doc: Document) => string | null;
  /** 发布时间选择器；缺省取文本，给了 dateAttr 优先取属性。 */
  dateSelector?: string;
  dateAttr?: string;
  /** 旧模板等文本形态的时间兜底选择器（按顺序尝试）。 */
  dateFallbackSelectors?: string[];
  /** 结构化数据等自定义取时间方式（优先于 dateSelector）。 */
  dateFromDoc?: (doc: Document) => string | null;
  /** 站内话题/标签选择器（落到文末 #话题 行与快照微胶囊）。 */
  topicSelectors?: string[];
  /** 图片真实地址属性优先级（会跳过 data:/blob: 占位）。 */
  imageSources: string[];
  /** 站内正文清洗：在图片绝对化之前执行（代码块重建、行内 UI 剔除等）。 */
  cleanContent?: (root: Element) => void;
  isJunkImage?: (img: Element, url: string) => boolean;
  /** 快照净化：导航、侧栏、评论、推荐流、浮动操作条。 */
  snapshotNoise: string[];
  /** 快照净化之后的站内修补（如解除代码块折叠钳制）。 */
  sanitizeSnapshot?: (clone: Document) => void;
}

export interface ArticleSiteContent {
  title: string;
  subtitle: string | null;
  author: string | null;
  authorAvatarUrl: string | null;
  publishedAt: string | null;
  /** 已清洗、已绝对化图片的正文克隆（游离节点，交给调用方 adopt）。 */
  content: Element;
  images: string[];
}

const LAZY_ATTRS = [
  'data-src',
  'data-actualsrc',
  'data-original',
  'data-lazy-src',
  'data-srcset',
  'data-original-src',
];

export function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

export function metaContent(doc: Document, selector: string): string {
  return (doc.querySelector(selector)?.getAttribute('content') ?? '').trim();
}

export function absoluteHttpUrl(raw: string, base: string): string | null {
  const value = (raw ?? '').trim();
  if (!value || /^(data:|blob:|javascript:|about:)/i.test(value)) return null;
  try {
    const url = new URL(value, base);
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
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

/** `2024-05-01 12:00` / `2024年5月1日` / ISO 串 → `YYYY-MM-DD`；非法日期返回 null。 */
export function isoDateFromText(raw: string): string | null {
  const match = (raw ?? '').match(/(\d{4})\s*[-/.年]\s*(\d{1,2})\s*[-/.月]\s*(\d{1,2})/);
  if (!match) return null;
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  return `${match[1]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

/** 从 `script[type="application/ld+json"]` 的 Article 数据里取 datePublished。 */
export function jsonLdPublishedDate(doc: Document): string | null {
  for (const el of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    const raw = (el.textContent ?? '').trim();
    if (!raw || !/datePublished/i.test(raw)) continue;
    try {
      const parsed: unknown = JSON.parse(raw);
      const queue: unknown[] = [parsed];
      while (queue.length > 0) {
        const node = queue.shift();
        if (Array.isArray(node)) {
          queue.push(...node);
          continue;
        }
        if (!node || typeof node !== 'object') continue;
        const record = node as Record<string, unknown>;
        const value = record.datePublished;
        if (typeof value === 'string') {
          const iso = isoDateFromText(value);
          if (iso) return iso;
        }
        for (const key of ['@graph', 'mainEntity', 'article', 'itemListElement']) {
          const child = record[key];
          if (child) queue.push(child);
        }
      }
    } catch {
      // 单个 JSON-LD 块解析失败不影响其它块。
    }
  }
  return null;
}

/** 依次尝试图片属性，返回第一个可用的 http(s) 绝对地址。 */
export function pickImageSource(img: Element, attrs: string[], base: string): string | null {
  for (const attr of attrs) {
    const resolved = absoluteHttpUrl(img.getAttribute(attr) ?? '', base);
    if (resolved) return resolved;
  }
  return null;
}

/** 声明尺寸 ≤2px 的统计像素；未知尺寸一律保留。 */
export function isTinyImage(img: Element): boolean {
  const width = Number.parseInt(img.getAttribute('width') ?? '', 10);
  const height = Number.parseInt(img.getAttribute('height') ?? '', 10);
  return width > 0 && height > 0 && width <= 2 && height <= 2;
}

function stripTitleSuffix(title: string, suffixes?: RegExp[]): string {
  let value = title.trim();
  for (const suffix of suffixes ?? []) value = value.replace(suffix, '').trim();
  return value;
}

/** 多个 `<meta name="…">` 的 content 列表（citation_author 等多作者 meta 必须读属性而非 textContent）。 */
export function collectMetaContents(doc: Document, selector: string, joiner = ', '): string | null {
  const seen = new Set<string>();
  const values: string[] = [];
  for (const meta of Array.from(doc.querySelectorAll(selector))) {
    const value = (meta.getAttribute('content') ?? '').trim();
    if (!value || seen.has(value)) continue;
    seen.add(value);
    values.push(value);
  }
  return values.length > 0 ? values.join(joiner) : null;
}

/** 标题：自定义标题 > 页面内标题 > og:title > doc.title（剥站点后缀）。 */
export function pickArticleTitle(doc: Document, config: ArticleSiteConfig): string {
  const custom = config.titleFromDoc?.(doc)?.trim();
  if (custom) return stripTitleSuffix(custom, config.titleSuffixes);
  for (const selector of config.titleSelectors) {
    const value = textOf(doc.querySelector(selector));
    if (value) return stripTitleSuffix(value, config.titleSuffixes);
  }
  const og = metaContent(doc, 'meta[property="og:title"]');
  if (og) return stripTitleSuffix(og, config.titleSuffixes);
  return stripTitleSuffix(doc.title ?? '', config.titleSuffixes);
}

export function pickArticleAuthor(doc: Document, config: ArticleSiteConfig): string | null {
  const custom = config.authorFromDoc?.(doc)?.trim();
  if (custom) return custom;
  for (const selector of config.authorSelectors) {
    const value = textOf(doc.querySelector(selector));
    if (value) return value;
  }
  return null;
}

/** 多个作者节点按文档顺序去重拼接（期刊/预印本作者列表）。 */
export function collectAuthorNames(doc: Document, selector: string, joiner = ', '): string | null {
  const seen = new Set<string>();
  const names: string[] = [];
  for (const node of Array.from(doc.querySelectorAll(selector))) {
    const name = textOf(node);
    if (!name || seen.has(name)) continue;
    seen.add(name);
    names.push(name);
  }
  return names.length > 0 ? names.join(joiner) : null;
}

/** 作者头像：按配置选择器找 img，兼容懒加载属性，只接受 http(s)。 */
export function pickArticleAvatar(
  doc: Document,
  config: ArticleSiteConfig,
  base: string,
): string | null {
  for (const selector of config.avatarSelectors ?? []) {
    for (const node of Array.from(doc.querySelectorAll(selector))) {
      const img = node.tagName.toLowerCase() === 'img' ? node : node.querySelector('img');
      if (!img) continue;
      for (const attr of ['src', 'data-src', 'data-original']) {
        const value = img.getAttribute(attr) ?? '';
        if (!value || /^(data:|blob:)/i.test(value)) continue;
        const resolved = absoluteHttpUrl(value, base);
        if (resolved) return resolved;
      }
    }
  }
  return null;
}

export function pickArticleDate(doc: Document, config: ArticleSiteConfig): string | null {
  if (config.dateFromDoc) {
    const value = config.dateFromDoc(doc);
    if (value) return value;
  }
  if (config.dateSelector) {
    const el = doc.querySelector(config.dateSelector);
    if (el) {
      const attrValue = config.dateAttr ? (el.getAttribute(config.dateAttr) ?? '') : '';
      const parsed = isoDateFromText(attrValue || textOf(el));
      if (parsed) return parsed;
    }
  }
  for (const selector of config.dateFallbackSelectors ?? []) {
    const parsed = isoDateFromText(textOf(doc.querySelector(selector)));
    if (parsed) return parsed;
  }
  return null;
}

/** 正文图片绝对化 + 去噪；返回收集到的地址（文档顺序、去重）。 */
function hydrateArticleImages(
  root: Element,
  base: string,
  config: ArticleSiteConfig,
): string[] {
  const out: string[] = [];
  for (const img of Array.from(root.querySelectorAll('img'))) {
    const url = pickImageSource(img, config.imageSources, base);
    if (
      !url ||
      isJunkImageUrl(url) ||
      isTinyImage(img) ||
      (config.isJunkImage ? config.isJunkImage(img, url) : false)
    ) {
      img.remove();
      continue;
    }
    img.setAttribute('src', url);
    for (const attr of ['srcset', 'sizes', 'loading', ...LAZY_ATTRS]) img.removeAttribute(attr);
    if (!img.getAttribute('alt')) img.setAttribute('alt', '');
    out.push(url);
  }
  return dedupe(out);
}

/** 解析正文模型；找不到正文返回 null。 */
export function parseArticleSiteContent(
  doc: Document,
  pageUrl: string,
  config: ArticleSiteConfig,
): ArticleSiteContent | null {
  const base = doc.baseURI || pageUrl;
  let source: Element | null = null;
  for (const selector of config.contentSelectors) {
    const el = doc.querySelector(selector);
    if (el && textOf(el)) {
      source = el;
      break;
    }
  }
  if (!source) return null;
  const content = source.cloneNode(true) as Element;
  config.cleanContent?.(content);
  const images = hydrateArticleImages(content, base, config);
  const title = pickArticleTitle(doc, config);
  if (!title && images.length === 0) return null;
  let subtitle: string | null = null;
  for (const selector of config.subtitleSelectors ?? []) {
    const value = textOf(doc.querySelector(selector));
    if (value) {
      subtitle = value;
      break;
    }
  }
  return {
    title: title || config.siteLabel,
    subtitle,
    author: pickArticleAuthor(doc, config),
    authorAvatarUrl: pickArticleAvatar(doc, config, base),
    publishedAt: pickArticleDate(doc, config),
    content,
    images,
  };
}

/** 正文 → 干净 Markdown + HTML（Defuddle 与知乎专栏同一口径）。 */
function defuddleArticleContent(
  doc: Document,
  base: string,
  parsed: ArticleSiteContent,
): { markdown: string; html: string } {
  const holder = doc.implementation.createHTMLDocument(parsed.title);
  const baseEl = holder.createElement('base');
  baseEl.setAttribute('href', base);
  holder.head.appendChild(baseEl);
  const wrap = holder.createElement('div');
  wrap.setAttribute('id', 'fullfold-article-site-content');
  holder.body.appendChild(wrap);
  const h1 = holder.createElement('h1');
  h1.textContent = parsed.title;
  wrap.appendChild(h1);
  wrap.appendChild(holder.adoptNode(parsed.content));

  try {
    const defuddle = new Defuddle(holder, {
      url: base,
      contentSelector: '#fullfold-article-site-content',
      separateMarkdown: true,
      useAsync: false,
      removeHiddenElements: false,
      removeSmallImages: false,
      removeContentPatterns: false,
      // standardize 会把 CSDN 的公式/行内结构重建成精简 HTML，实测丢 30% 正文段落；
      // 三家正文本身就是结构化 HTML，关掉它直接走 turndown。
      standardize: false,
    });
    const result = defuddle.parse();
    return {
      markdown: (result.contentMarkdown ?? '').trim(),
      html: (result.content ?? '').trim(),
    };
  } catch {
    return { markdown: '', html: '' };
  }
}

export function cleanArticleSiteUrl(raw: string): string {
  try {
    const url = new URL(raw);
    url.search = '';
    url.hash = '';
    return url.href;
  } catch {
    return raw.split('#')[0]!.split('?')[0]!;
  }
}

function renderArticleSiteArticle(
  doc: Document,
  pageUrl: string,
  config: ArticleSiteConfig,
  parsed: ArticleSiteContent,
): ExtractedArticle {
  const base = doc.baseURI || pageUrl;
  const built = defuddleArticleContent(doc, base, parsed);
  let markdown = built.markdown;
  if (!markdown) markdown = [`# ${parsed.title}`, '', textOf(parsed.content)].join('\n').trim();
  if (parsed.subtitle) {
    markdown = `*${escapeMarkdownText(parsed.subtitle)}*\n\n${markdown}`.trim();
  }
  const text = markdown
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/[#>*_`]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  const article: ExtractedArticle = {
    title: parsed.title,
    author: parsed.author,
    published_at: parsed.publishedAt,
    excerpt: text.slice(0, 120) || null,
    site: config.siteName,
    cover: parsed.images[0] ?? null,
    markdown,
    html: built.html,
    text,
    inlineImages: parsed.images,
    wordCount: markdown.length,
    sourceUrl: cleanArticleSiteUrl(pageUrl),
    ...(parsed.authorAvatarUrl ? { authorAvatarUrl: parsed.authorAvatarUrl } : {}),
  };
  const meta = extractArticleMeta(doc, {
    title: parsed.title,
    site: config.siteName,
    author: parsed.author,
    publishedAt: parsed.publishedAt,
    topicSelectors: config.topicSelectors,
  });
  applyArticleMeta(article, meta, { metaPosition: 'prepend' });
  return article;
}

/** 主栏离线快照：沿用整页克隆与图片绝对化，只剔导航/侧栏/评论/推荐流。 */
export function buildArticleSiteSnapshot(
  doc: Document,
  pageUrl: string,
  config: ArticleSiteConfig,
): SnapshotDocument {
  return buildSnapshotDocument(doc, pageUrl, {
    sanitize: (clone) => {
      removeSnapshotNodes(clone, config.snapshotNoise);
      config.sanitizeSnapshot?.(clone);
    },
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}

/** 组装四个件（probe / 正文提取 / 收图 / 快照）的标准文章站适配器。 */
export function makeArticleSiteAdapter(
  config: ArticleSiteConfig,
  matchUrl: (url: string) => boolean,
): SiteAdapter {
  return {
    id: config.id,
    siteLabel: config.siteLabel,
    matchUrl,
    probe: (doc, url): SiteProbeResult | null => {
      if (!matchUrl(url) && !config.matchesDocument?.(doc, url)) return null;
      const parsed = parseArticleSiteContent(doc, url, config);
      if (!parsed) {
        return {
          siteId: config.id,
          siteLabel: config.siteLabel,
          pageKind: 'article',
          badgeText: tf('已识别：{0}', config.siteLabel),
          description: t('还没读取到正文，请等页面加载完成后再剪藏。'),
          preferredTab: 'article',
        };
      }
      return {
        siteId: config.id,
        siteLabel: config.siteLabel,
        pageKind: 'article',
        badgeText: tf('已识别：{0}文章', config.siteLabel),
        description: t('保存干净正文、原图与离线原排版快照；切到「页面图片」可单独收图。'),
        preferredTab: 'article',
        imageCountHint: parsed.images.length,
      };
    },
    extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
      const parsed = parseArticleSiteContent(doc, url, config);
      if (!parsed) {
        return { ok: false, error: tf('没能读取到{0}正文，请等页面加载完成后再试。', config.siteLabel) };
      }
      const article = renderArticleSiteArticle(doc, url, config, parsed);
      try {
        attachSiteSnapshot(article, buildArticleSiteSnapshot(doc, url, config));
      } catch (error) {
        // 快照失败只影响「网页快照」视图，纯净阅读与存图照旧。
        const detail = error instanceof Error ? error.message : String(error);
        console.warn(tf('[fullfold] {0}快照生成失败，仅保留纯净阅读：{1}', config.siteLabel, detail));
      }
      return { ok: true, article };
    },
    collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
      const parsed = parseArticleSiteContent(doc, url, config);
      if (!parsed || parsed.images.length === 0) return null;
      const images: CollectedPageImage[] = parsed.images.map((imageUrl) => ({
        url: imageUrl,
        alt: parsed.title,
        caption: parsed.author ? tf('作者：{0}', parsed.author) : '',
        width: 0,
        height: 0,
        author: parsed.author ?? undefined,
        sourceUrl: cleanArticleSiteUrl(url),
        previewUrl: imageUrl,
      }));
      return {
        pageUrl: url,
        pageTitle: parsed.title,
        author: parsed.author,
        sourceUrl: cleanArticleSiteUrl(url),
        images,
      };
    },
  };
}
