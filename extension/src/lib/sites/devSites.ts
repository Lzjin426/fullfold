/**
 * 技术 / 开发文档 / 组件灵感站适配器：GitHub README、MDN 文档、21st.dev 组件页。
 * 正文取真实语义容器，代码缩进、表格与图片顺序交给统一 articleSite 管线。
 */
import { t } from '../i18n';
import {
  isoDateFromText,
  makeArticleSiteAdapter,
  metaContent,
  type ArticleSiteConfig,
} from './articleSite';
import { removeSnapshotNodes } from './socialSnapshot';

function parsedUrl(url: string): URL | null {
  try {
    return new URL(url);
  } catch {
    return null;
  }
}

function hostEndsWith(url: string, domain: string): URL | null {
  const u = parsedUrl(url);
  if (!u) return null;
  const host = u.hostname.toLowerCase();
  return host === domain || host.endsWith(`.${domain}`) ? u : null;
}

/* ------------------------------------------------------------------ */
/* GitHub README / Markdown 文件页                                     */
/* ------------------------------------------------------------------ */

const GITHUB_RESERVED_ROOTS = new Set([
  'settings',
  'notifications',
  'explore',
  'marketplace',
  'pulls',
  'issues',
  'login',
  'join',
  'signup',
  'search',
  'topics',
  'trending',
  'collections',
  'events',
  'sponsors',
  'new',
  'organizations',
  'orgs',
  'users',
  'apps',
  'features',
  'enterprise',
  'pricing',
  'security',
  'customer-stories',
  'readme',
  'about',
  'site',
  'contact',
  'copilot',
  'codespaces',
  'account',
  'sessions',
]);

export function isGithubReadmeUrl(url: string): boolean {
  const u = hostEndsWith(url, 'github.com');
  if (!u) return false;
  const repoMatch = /^\/([^/]+)\/([^/]+)\/?$/.exec(u.pathname);
  if (repoMatch && !GITHUB_RESERVED_ROOTS.has(repoMatch[1]!.toLowerCase())) return true;
  // 只接管仓库首页（README）与 blob Markdown 文件；issue / PR / 搜索页回退通用路径。
  return /^\/[^/]+\/[^/]+\/blob\/[^/]+\/.+\.mdx?$/i.test(u.pathname);
}

const githubConfig: ArticleSiteConfig = {
  id: 'github',
  siteLabel: 'GitHub',
  siteName: 'github.com',
  contentSelectors: ['.markdown-body', 'article.markdown-body'],
  titleSelectors: ['.markdown-body h1', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*GitHub\s*$/i],
  authorSelectors: ['.repo-owner', '[itemprop="author"] a', '[data-hovercard-type="user"]'],
  avatarSelectors: ['.repo-owner img', '.author-avatar img'],
  dateSelector: 'relative-time',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-canonical-src', 'data-src'],
  cleanContent: (root) => {
    // README 标题锚点（# 链接）不是正文；保留代码、表格、引用与图片。
    for (const anchor of Array.from(root.querySelectorAll('a.anchor, a.octicon-link'))) anchor.remove();
  },
  snapshotNoise: ['.AppHeader', '.repo-header', '.Layout-sidebar', '.footer', '.file-navigation', '.Box-header'],
};

export const githubSiteAdapter = makeArticleSiteAdapter(githubConfig, isGithubReadmeUrl);

/* ------------------------------------------------------------------ */
/* MDN Web Docs                                                        */
/* ------------------------------------------------------------------ */

export function isMdnDocUrl(url: string): boolean {
  const u = hostEndsWith(url, 'developer.mozilla.org');
  return !!u && /^\/[a-z]{2}(?:-[A-Z]{2})?\/docs\//.test(u.pathname);
}

const mdnConfig: ArticleSiteConfig = {
  id: 'mdn',
  siteLabel: 'MDN',
  siteName: 'developer.mozilla.org',
  contentSelectors: ['.main-page-content', 'article.main-page-content', 'main#content article'],
  titleSelectors: ['.main-page-content h1', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*MDN Web Docs\s*$/i],
  authorSelectors: ['.page-meta .author'],
  avatarSelectors: [],
  dateSelector: '.page-meta time, time[datetime]',
  dateAttr: 'datetime',
  dateFromDoc: (doc) =>
    isoDateFromText(metaContent(doc, 'meta[name="modified"]')) ??
    isoDateFromText(metaContent(doc, 'meta[property="og:updated_time"]')),
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      '.prev-next',
      '.document-toc-container',
      '.page-meta .edit-this-page',
      '.mdn-cta-container',
    ]);
    for (const el of Array.from(root.querySelectorAll('h1'))) el.remove();
  },
  snapshotNoise: [
    '.page-header',
    '.main-nav',
    '.sidebar',
    '.document-toc-container',
    '.prev-next',
    '.page-footer',
    '.mdn-cta-container',
    '.ad',
    '.ads',
  ],
};

export const mdnSiteAdapter = makeArticleSiteAdapter(mdnConfig, isMdnDocUrl);

/* ------------------------------------------------------------------ */
/* 21st.dev 组件详情页                                                 */
/* ------------------------------------------------------------------ */

export function isTwentyFirstComponentUrl(url: string): boolean {
  const u = hostEndsWith(url, '21st.dev');
  return !!u && /^\/community\/components\/[^/]+\/[^/]+\/?$/.test(u.pathname);
}

const twentyFirstConfig: ArticleSiteConfig = {
  id: 'twentyfirst',
  siteLabel: '21st.dev',
  siteName: '21st.dev',
  contentSelectors: ['.component-detail', '.component-body'],
  titleSelectors: ['.component-title', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*21st\.dev\s*$/i],
  authorSelectors: ['.component-author a', '.component-author'],
  avatarSelectors: ['.component-author img'],
  dateSelector: 'time[datetime]',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-src', 'data-original'],
  isJunkImage: (img, url) =>
    img.closest('.component-author') !== null || /\/avatars?\//i.test(url),
  cleanContent: (root) => {
    // 标题与作者进入元数据；组件描述、标签、预览/代码/安装/提示留在正文。
    removeSnapshotNodes(root, ['.component-title', '.component-author']);
    // Defuddle 会剔除 <header> 与 class 含 hero 的落地页区块；组件页的 hero
    // 实际承载描述与关键词标签，改成中性摘要容器保留。
    const hero = root.querySelector('.component-hero');
    if (hero) {
      const summary = root.ownerDocument.createElement('div');
      summary.className = 'component-summary';
      while (hero.firstChild) summary.appendChild(hero.firstChild);
      hero.replaceWith(summary);
    }
  },
  snapshotNoise: ['.site-header', '.sidebar', '.related-components', '.site-footer', '.component-author'],
};

export const twentyFirstSiteAdapter = makeArticleSiteAdapter(
  twentyFirstConfig,
  isTwentyFirstComponentUrl,
);

/** 供其它模块复用的站点标签。 */
export const DEV_SITE_LABELS = {
  github: 'GitHub',
  mdn: t('MDN'),
  twentyfirst: '21st.dev',
} as const;
