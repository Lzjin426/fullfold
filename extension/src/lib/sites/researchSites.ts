/**
 * 科研 / 数据 / 政府门户文章适配器：
 * - data.nlr.gov/submissions/<id>：政府数据提交详情；
 * - arXiv `/abs/`（真实摘要页：`h1.title`/`.authors`/`blockquote.abstract`/`.metatable`）
 *   与 `/html/`（ar5iv/LaTeXML `.ltx_document`）论文页；
 * - Nature 论文页；
 * - 维基百科条目页（Vector 2022）。
 *
 * 共用 articleSite 框架：正文 Markdown、原图与主栏快照走同一套清洗口径。
 * 注：arXiv/Nature/Wikipedia 的真实 DOM 选择器按公开页面结构与离线样本校正，
 * 尚未取得实网授权做逐站核对（见 real-network-authorized.json）。
 */
import { t } from '../i18n';
import {
  collectAuthorNames,
  collectMetaContents,
  isoDateFromText,
  jsonLdPublishedDate,
  makeArticleSiteAdapter,
  metaContent,
  textOf,
  type ArticleSiteConfig,
} from './articleSite';
import { removeSnapshotNodes } from './socialSnapshot';

function hostEndsWith(url: string, domain: string): URL | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    return host === domain || host.endsWith(`.${domain}`) ? u : null;
  } catch {
    return null;
  }
}

const ENGLISH_MONTHS: Record<string, number> = {
  jan: 1,
  feb: 2,
  mar: 3,
  apr: 4,
  may: 5,
  jun: 6,
  jul: 7,
  aug: 8,
  sep: 9,
  oct: 10,
  nov: 11,
  dec: 12,
};

/** 解析英文日期片段（如 `Submitted on 1 Dec 2026` / `last edited on 1 December 2026`）。 */
function englishDateToIso(raw: string): string | null {
  const match = /(\d{1,2})\s+([A-Za-z]{3,9})\.?\s+(\d{4})/.exec(raw ?? '');
  if (!match) return null;
  const month = ENGLISH_MONTHS[match[2]!.slice(0, 3).toLowerCase()];
  const day = Number(match[1]);
  if (!month || day < 1 || day > 31) return null;
  return `${match[3]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

/* ------------------------------------------------------------------ */
/* data.nlr.gov                                                        */
/* ------------------------------------------------------------------ */

export function isNlrSubmissionUrl(url: string): boolean {
  const u = hostEndsWith(url, 'nlr.gov');
  return !!u && /^\/submissions\/\d+\/?$/.test(u.pathname);
}

const nlrConfig: ArticleSiteConfig = {
  id: 'nlr',
  siteLabel: t('国家数据开放平台'),
  siteName: 'data.nlr.gov',
  contentSelectors: ['.submission-body', '.submission-detail'],
  titleSelectors: ['.submission-title', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*国家数据开放平台\s*$/],
  authorSelectors: ['.meta-author', '.submission-meta .meta-author'],
  authorFromDoc: (doc) =>
    textOf(doc.querySelector('.meta-author')).replace(/^作者[：:]\s*/, '') || null,
  avatarSelectors: [],
  dateSelector: '.meta-date',
  dateAttr: 'datetime',
  dateFromDoc: jsonLdPublishedDate,
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    // 轮播缩略图/控制条与推荐、评论都不是正文；保留 5 张幻灯片原图。
    removeSnapshotNodes(root, [
      '.carousel-thumbnails',
      '.carousel-controls',
      '.carousel-prev',
      '.carousel-next',
      '.carousel-status',
      '.submission-related',
      '.submission-comments',
      '.submission-toolbar',
      '.print-scope-marker',
    ]);
  },
  snapshotNoise: [
    // 只剔除评论/推荐/工具条与轮播缩略图；保留页头、侧栏与页脚以维持整页版面测量基线。
    '.submission-related',
    '.submission-comments',
    '.submission-toolbar',
    '.carousel-thumbnails',
    '.carousel-controls',
    '.carousel-prev',
    '.carousel-next',
    '.carousel-status',
  ],
};

export const nlrSiteAdapter = makeArticleSiteAdapter(nlrConfig, isNlrSubmissionUrl);

/* ------------------------------------------------------------------ */
/* arXiv                                                               */
/* ------------------------------------------------------------------ */

export type ArxivPageKind = 'abs' | 'html';

/** arXiv 摘要页 `/abs/<id>` 与 HTML 全文 `/html/<id>`；其它列表/搜索页回退通用路径。 */
export function arxivPageKind(url: string): ArxivPageKind | null {
  const u = hostEndsWith(url, 'arxiv.org');
  if (!u) return null;
  const id = '(?:\\d{4}\\.\\d{4,5}|[a-z-]+(?:\\.[A-Z]{2})?\\/\\d{7})(?:v\\d+)?';
  if (new RegExp(`^/abs/${id}/?$`, 'i').test(u.pathname)) return 'abs';
  if (new RegExp(`^/html/${id}(?:/.*)?$`, 'i').test(u.pathname)) return 'html';
  return null;
}

export function isArxivPaperUrl(url: string): boolean {
  return arxivPageKind(url) !== null;
}

function arxivTitle(doc: Document): string | null {
  for (const selector of [
    'h1.ltx_title_document',
    'h1.title.mathjax',
    'h1.title',
    'h1.ltx_title',
    'h1',
  ]) {
    const raw = textOf(doc.querySelector(selector))
      .replace(/^\s*Title\s*[:：]\s*/i, '')
      .trim();
    if (raw) return raw;
  }
  return metaContent(doc, 'meta[name="citation_title"]') || null;
}

function arxivAuthors(doc: Document): string | null {
  return (
    collectAuthorNames(doc, '.ltx_personname') ??
    collectAuthorNames(doc, '.authors a', ', ') ??
    collectMetaContents(doc, 'meta[name="citation_author"]', ', ') ??
    null
  );
}

function arxivDate(doc: Document): string | null {
  return (
    isoDateFromText(metaContent(doc, 'meta[name="citation_date"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="citation_online_date"]')) ??
    isoDateFromText(textOf(doc.querySelector('.ltx_dates'))) ??
    englishDateToIso(textOf(doc.querySelector('.dateline'))) ??
    englishDateToIso(textOf(doc.querySelector('.ltx_dates')))
  );
}

const arxivConfig: ArticleSiteConfig = {
  id: 'arxiv',
  siteLabel: 'arXiv',
  siteName: 'arxiv.org',
  contentSelectors: [
    '.ltx_document',
    '.leftcolumn',
    '#abs-outer',
    'blockquote.abstract',
    'div.abstract',
    'article',
  ],
  titleSelectors: ['h1.ltx_title_document', 'h1.title.mathjax', 'h1.title', 'h1.ltx_title', 'h1'],
  titleFromDoc: arxivTitle,
  authorSelectors: [],
  authorFromDoc: arxivAuthors,
  dateFromDoc: arxivDate,
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    // 标题/作者进入元数据；abs 页剔除下载服务/提交历史/描述符标签，ar5iv 页只留摘要、章节、图表与参考文献。
    removeSnapshotNodes(root, [
      '.ltx_title_document',
      '.ltx_authors',
      '.ltx_role_affiliation',
      'h1.title',
      '.authors',
      '.extra-services',
      '.submission-history',
    ]);
    for (const el of Array.from(root.querySelectorAll('.descriptor'))) el.remove();
    // arXiv abs 元数据表的 Comments 字段 class 恰为 `comments`，Defuddle 会误当评论区清空单元格文本。
    for (const el of Array.from(root.querySelectorAll('td.comments, .tablecell.comments'))) {
      el.classList.remove('comments');
    }
  },
  snapshotNoise: [
    '.arxiv-header',
    '.arxiv-banner',
    '.arxiv-footer',
    '.extra-services',
    '.submission-history',
  ],
};

export const arxivSiteAdapter = makeArticleSiteAdapter(arxivConfig, isArxivPaperUrl);

/* ------------------------------------------------------------------ */
/* Nature                                                              */
/* ------------------------------------------------------------------ */

export function isNatureArticleUrl(url: string): boolean {
  const u = hostEndsWith(url, 'nature.com');
  return !!u && /^\/articles\/[^/]+\/?$/.test(u.pathname);
}

function natureAuthors(doc: Document): string | null {
  return (
    collectAuthorNames(doc, '[data-test="author-name"]') ??
    collectMetaContents(doc, 'meta[name="citation_author"]', ', ') ??
    null
  );
}

function natureDate(doc: Document): string | null {
  return (
    isoDateFromText(metaContent(doc, 'meta[name="citation_publication_date"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="citation_online_date"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="dc.date"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="citation_date"]'))
  );
}

const natureConfig: ArticleSiteConfig = {
  id: 'nature',
  siteLabel: 'Nature',
  siteName: 'nature.com',
  contentSelectors: ['.c-article', '.c-article-body', 'article'],
  titleSelectors: ['h1.c-article-title', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*Nature\s*$/],
  authorSelectors: [],
  authorFromDoc: natureAuthors,
  dateSelector: '.c-article-info time, time[datetime]',
  dateAttr: 'datetime',
  dateFromDoc: natureDate,
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      '.c-article-title',
      '.c-article-author-list',
      '.c-article-share',
      '.c-article-related',
      '.c-article-recommendations',
    ]);
  },
  snapshotNoise: [
    '.c-header',
    '.c-article-share',
    '.c-article-sidebar',
    '.c-article-related',
    '.c-article-recommendations',
    '.c-footer',
  ],
};

export const natureSiteAdapter = makeArticleSiteAdapter(natureConfig, isNatureArticleUrl);

/* ------------------------------------------------------------------ */
/* Wikipedia                                                           */
/* ------------------------------------------------------------------ */

function wikipediaTitleFromPath(pathname: string): string | null {
  if (!/^\/wiki\//.test(pathname)) return null;
  try {
    return decodeURIComponent(pathname.slice('/wiki/'.length));
  } catch {
    // 畸形 percent 编码（如 %E0%A4%A）不能让路由/探测崩溃：返回 null 回退通用路径。
    return null;
  }
}

export function isWikipediaArticleUrl(url: string): boolean {
  const u = hostEndsWith(url, 'wikipedia.org');
  if (!u) return false;
  const title = wikipediaTitleFromPath(u.pathname);
  if (!title) return false;
  return !/^(?:Special|Wikipedia|Talk|User|File|Help|Portal|Template|Category|Module|MediaWiki):/i.test(
    title,
  );
}

function wikipediaDate(doc: Document): string | null {
  return (
    isoDateFromText(metaContent(doc, 'meta[property="article:modified_time"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="citation_date"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="dc.date"]')) ??
    englishDateToIso(textOf(doc.querySelector('#footer-info-lastmod')))
  );
}

const wikipediaConfig: ArticleSiteConfig = {
  id: 'wikipedia',
  siteLabel: t('维基百科'),
  siteName: 'wikipedia.org',
  contentSelectors: ['.mw-parser-output', '#mw-content-text'],
  titleSelectors: ['#firstHeading', 'h1.firstHeading'],
  titleSuffixes: [/\s*[-_–|]\s*维基百科.*$/],
  authorSelectors: [],
  dateFromDoc: wikipediaDate,
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      '.mw-editsection',
      '.navbox',
      '.navbox-styles',
      '.catlinks',
      '.printfooter',
      '.mw-indicators',
      '.mw-jump-link',
      'sup.reference',
      '.mw-authority-control',
      '.ambox',
      '.mw-empty-elt',
    ]);
  },
  snapshotNoise: [
    '.vector-header',
    '.vector-column-start',
    '.vector-column-end',
    '#footer',
    '#catlinks',
    '.mw-editsection',
    '.navbox',
    '.navbox-styles',
    '.printfooter',
    '.mw-indicators',
    '.mw-jump-link',
    '.mw-authority-control',
  ],
};

export const wikipediaSiteAdapter = makeArticleSiteAdapter(wikipediaConfig, isWikipediaArticleUrl);
