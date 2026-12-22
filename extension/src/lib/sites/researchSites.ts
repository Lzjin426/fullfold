/**
 * 科研 / 数据 / 政府门户文章适配器：
 * - data.nlr.gov/submissions/<id>：政府数据提交详情；
 * - arXiv abs/html 论文页；
 * - Nature 论文页；
 * - 维基百科条目页（Vector 2022）。
 *
 * 共用 articleSite 框架：正文 Markdown、原图与主栏快照走同一套清洗口径。
 */
import { t } from '../i18n';
import {
  collectAuthorNames,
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

export function isArxivPaperUrl(url: string): boolean {
  const u = hostEndsWith(url, 'arxiv.org');
  if (!u) return false;
  return (
    /^\/abs\/\d{4}\.\d{4,5}(?:v\d+)?\/?$/.test(u.pathname) ||
    /^\/html\/\d{4}\.\d{4,5}(?:v\d+)?/.test(u.pathname)
  );
}

function arxivAuthors(doc: Document): string | null {
  return (
    collectAuthorNames(doc, '.ltx_personname') ??
    collectAuthorNames(doc, 'meta[name="citation_author"]', ', ') ??
    metaContent(doc, 'meta[name="citation_author"]') ??
    null
  );
}

const arxivConfig: ArticleSiteConfig = {
  id: 'arxiv',
  siteLabel: 'arXiv',
  siteName: 'arxiv.org',
  contentSelectors: ['.ltx_document', 'article'],
  titleSelectors: ['h1.ltx_title_document', 'h1.ltx_title', 'h1'],
  authorSelectors: [],
  authorFromDoc: arxivAuthors,
  dateFromDoc: (doc) =>
    isoDateFromText(metaContent(doc, 'meta[name="citation_date"]')) ??
    isoDateFromText(
      doc.querySelector('.ltx_dates')?.textContent ??
        doc.querySelector('meta[name="citation_date"]')?.getAttribute('content') ??
        '',
    ),
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    // 标题/作者进入元数据；正文保留摘要、日期/DOI、章节、图表与参考文献，避免标题重复。
    removeSnapshotNodes(root, [
      '.ltx_title_document',
      '.ltx_authors',
      '.ltx_role_affiliation',
    ]);
  },
  snapshotNoise: ['.arxiv-header', '.arxiv-banner', '.arxiv-footer'],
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
    collectAuthorNames(doc, 'meta[name="citation_author"]', ', ') ??
    metaContent(doc, 'meta[name="citation_author"]') ??
    null
  );
}

const natureConfig: ArticleSiteConfig = {
  id: 'nature',
  siteLabel: 'Nature',
  siteName: 'nature.com',
  contentSelectors: ['.c-article', '.c-article-body'],
  titleSelectors: ['h1.c-article-title', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*Nature\s*$/],
  authorSelectors: [],
  authorFromDoc: natureAuthors,
  dateSelector: '.c-article-info time, time[datetime]',
  dateAttr: 'datetime',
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

export function isWikipediaArticleUrl(url: string): boolean {
  const u = hostEndsWith(url, 'wikipedia.org');
  if (!u || !/^\/wiki\//.test(u.pathname)) return false;
  const title = decodeURIComponent(u.pathname.slice('/wiki/'.length));
  return Boolean(title) && !/^(?:Special|Wikipedia|Talk|User|File|Help|Portal|Template|Category|Module|MediaWiki):/i.test(title);
}

const wikipediaConfig: ArticleSiteConfig = {
  id: 'wikipedia',
  siteLabel: t('维基百科'),
  siteName: 'wikipedia.org',
  contentSelectors: ['.mw-parser-output', '#mw-content-text'],
  titleSelectors: ['#firstHeading', 'h1.firstHeading'],
  titleSuffixes: [/\s*[-_–|]\s*维基百科.*$/],
  authorSelectors: [],
  dateFromDoc: (doc) =>
    isoDateFromText(metaContent(doc, 'meta[property="article:modified_time"]')) ??
    isoDateFromText(metaContent(doc, 'meta[name="citation_date"]')),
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
