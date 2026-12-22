/**
 * 海外通讯 / 长文平台适配器：Substack 与 Medium。
 * 正文取文章主体，订阅组件、评论、分享条与相关推荐隔离。
 */
import { t } from '../i18n';
import { makeArticleSiteAdapter, type ArticleSiteConfig } from './articleSite';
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
/* Substack                                                            */
/* ------------------------------------------------------------------ */

export function isSubstackPostUrl(url: string): boolean {
  const u = hostEndsWith(url, 'substack.com');
  return !!u && /^\/p\/[^/]+\/?$/.test(u.pathname);
}

const substackConfig: ArticleSiteConfig = {
  id: 'substack',
  siteLabel: 'Substack',
  siteName: 'substack.com',
  contentSelectors: ['.body.markup', '.available-content', '.post-content'],
  titleSelectors: ['.post-title', 'h1.post-title', 'h1'],
  authorSelectors: ['.post-author', '.byline .author'],
  avatarSelectors: ['.post-author-avatar img', '.byline img'],
  dateSelector: '.post-meta time, time[datetime]',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      '.subscribe-widget',
      '.post-footer',
      '.comments',
      '.subscription-benefits',
      '.share-dialog',
      '.digest-post-footer',
    ]);
  },
  snapshotNoise: [
    '.subscribe-widget',
    '.post-footer',
    '.comments',
    '.subscription-benefits',
    '.share-dialog',
    '.digest-post-footer',
    '.footer',
    '.header',
  ],
};

export const substackSiteAdapter = makeArticleSiteAdapter(substackConfig, isSubstackPostUrl);

/* ------------------------------------------------------------------ */
/* Medium                                                              */
/* ------------------------------------------------------------------ */

export function isMediumStoryUrl(url: string): boolean {
  const u = hostEndsWith(url, 'medium.com');
  if (!u) return false;
  return /^\/@[^/]+\/[^/]+\/?$/.test(u.pathname) || /^\/p\/[^/]+\/?$/.test(u.pathname);
}

const mediumConfig: ArticleSiteConfig = {
  id: 'medium',
  siteLabel: 'Medium',
  siteName: 'medium.com',
  contentSelectors: ['.story-body', 'article section', 'article'],
  titleSelectors: ['h1[data-testid="storyTitle"]', '.story-title', 'article h1', 'h1'],
  titleSuffixes: [/\s*[-_–|]\s*Medium\s*$/i],
  authorSelectors: ['.story-author', '.story-meta a[href^="/@"]', 'a[href^="/@"]'],
  avatarSelectors: ['.story-meta img', '.byline img'],
  dateSelector: '.story-meta time, time[datetime]',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      'header',
      'h1',
      'footer',
      '.story-footer',
      '.post-actions',
      '.related-stories',
      '.metabar',
      '.js-postActionsBar',
    ]);
  },
  snapshotNoise: [
    '.site-header',
    '.story-footer',
    '.post-actions',
    '.related-stories',
    '.metabar',
    '.js-postActionsBar',
    '.followButton',
    '.newsletter',
  ],
};

export const mediumSiteAdapter = makeArticleSiteAdapter(mediumConfig, isMediumStoryUrl);

export const PUBLISHING_SITE_LABELS = {
  substack: 'Substack',
  medium: t('Medium'),
} as const;
