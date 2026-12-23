/**
 * 技术文档 / 组件灵感站适配器：MDN 文档与 21st.dev 组件页。
 * 正文取真实语义容器，代码缩进、表格与图片顺序交给统一 articleSite 管线。
 * GitHub 由 `github.ts` 专项适配器统一接管（仓库 / Issue / PR 与页内按钮共用单一真相源）。
 */
import { t } from '../i18n';
import {
  isoDateFromText,
  makeArticleSiteAdapter,
  metaContent,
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
  // 旧版 `.main-page-content` 夹具兼容；真实 MDN 为 `main#content.layout__content`
  //（含 layout__header 首段与 layout__body 各 content-section，侧栏 TOC 在其内）。
  contentSelectors: ['.main-page-content', 'main#content', 'main.layout__content'],
  titleSelectors: ['.main-page-content h1', 'main#content h1', 'h1'],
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
      // 真实页面：右侧 TOC、调查条、懒加载兼容表与页脚反馈不进入正文。
      'mdn-survey',
      'mdn-placement-sidebar',
      'aside.layout__right-sidebar',
      '.layout__right-sidebar',
      'nav.reference-toc',
      '.reference-toc',
      'mdn-compat-table-lazy',
      '.article-footer',
    ]);
    for (const el of Array.from(root.querySelectorAll('h1'))) el.remove();
  },
  snapshotNoise: [
    // 旧版 MDN 夹具兼容
    '.page-header',
    '.main-nav',
    '.sidebar',
    '.page-footer',
    // 真实页现代外壳：顶部横幅、header 巨菜单、面包屑、左侧导航与站点页脚。
    '.page-layout__banner',
    'mdn-placement-top',
    '.page-layout__header',
    'nav.navigation',
    '.navigation__menu',
    'nav.menu',
    'mdn-search-modal',
    '.breadcrumbs-bar',
    'mdn-toggle-sidebar',
    'aside.layout__left-sidebar',
    '#main-sidebar',
    'nav.left-sidebar',
    '.page-layout__footer',
    'footer.footer',
    'mdn-placement-bottom',
    '.document-toc-container',
    '.prev-next',
    '.mdn-cta-container',
    '.ad',
    '.ads',
    'mdn-survey',
    'mdn-placement-sidebar',
    'aside.layout__right-sidebar',
    '.layout__right-sidebar',
    'nav.reference-toc',
    '.reference-toc',
    'mdn-compat-table-lazy',
    '.article-footer',
  ],
};

export const mdnSiteAdapter = makeArticleSiteAdapter(mdnConfig, isMdnDocUrl);

/* ------------------------------------------------------------------ */
/* 21st.dev 组件详情页                                                 */
/* ------------------------------------------------------------------ */

export function isTwentyFirstComponentUrl(url: string): boolean {
  const u = hostEndsWith(url, '21st.dev');
  // 组件详情路径可带第三段 variant（如 /community/components/<author>/<slug>/<variant>）。
  return !!u && /^\/community\/components\/[^/]+\/[^/]+(?:\/[^/]+)?\/?$/.test(u.pathname);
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
  mdn: t('MDN'),
  twentyfirst: '21st.dev',
} as const;
