/**
 * 海外通讯 / 长文平台适配器：Substack 与 Medium。
 * 正文取文章主体，订阅组件、评论、分享条与相关推荐隔离。
 */
import { t } from '../i18n';
import type { ArticleExtraction } from '../article';
import { makeArticleSiteAdapter, metaContent, textOf, type ArticleSiteConfig } from './articleSite';
import { removeSnapshotNodes } from './socialSnapshot';
import {
  isSubstackCustomDomainArticle,
  isSubstackHostPostUrl,
  isSubstackRestrictedDocument,
} from './substackDetect';
import type { SiteAdapter, SiteProbeResult } from './types';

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
  return isSubstackHostPostUrl(url);
}

/** 从 JSON-LD 的 `author` 字段取作者名（支持字符串、对象与数组）。 */
function jsonLdAuthor(doc: Document): string | null {
  const nameOf = (value: unknown): string | null => {
    if (typeof value === 'string') return value.trim() || null;
    if (Array.isArray(value)) {
      for (const item of value) {
        const name = nameOf(item);
        if (name) return name;
      }
      return null;
    }
    if (value && typeof value === 'object') {
      const name = (value as Record<string, unknown>).name;
      if (typeof name === 'string') return name.trim() || null;
    }
    return null;
  };
  for (const el of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    const raw = (el.textContent ?? '').trim();
    if (!raw || !/author/i.test(raw)) continue;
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
        const author = nameOf(record.author);
        if (author) return author;
        for (const key of ['@graph', 'mainEntity', 'article']) {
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

/**
 * Substack 作者：旧版可见 `.post-author` 优先保持兼容；真实页面类名经哈希处理，
 * 作者主要在 `<meta name="author">` / `article:author` 与 JSON-LD 中。
 */
function substackAuthor(doc: Document): string | null {
  const visible = textOf(doc.querySelector('.post-author')) || textOf(doc.querySelector('.byline .author'));
  if (visible) return visible;
  for (const selector of [
    'meta[name="author"]',
    'meta[property="article:author"]',
    'meta[name="article:author"]',
    'meta[property="og:article:author"]',
  ]) {
    const value = metaContent(doc, selector);
    if (value && !/^https?:\/\//i.test(value)) return value;
  }
  return jsonLdAuthor(doc);
}

const substackConfig: ArticleSiteConfig = {
  id: 'substack',
  siteLabel: 'Substack',
  siteName: 'substack.com',
  matchesDocument: (doc, url) => isSubstackCustomDomainArticle(doc, url),
  contentSelectors: ['.body.markup', '.available-content .body', '.available-content', '.post-content'],
  titleSelectors: ['.post-header .post-title', '.post-title', 'h1.post-title', 'h1'],
  subtitleSelectors: ['.post-header .subtitle', '.subtitle', '.post-subtitle'],
  authorSelectors: ['.post-author', '.byline .author'],
  authorFromDoc: substackAuthor,
  avatarSelectors: ['.post-author-avatar img', '.byline img'],
  dateSelector: '.post-meta time, time[datetime]',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, [
      '.subscription-widget-wrap',
      '.subscription-widget',
      '.subscribe-widget',
      '.post-footer',
      '.post-ufi',
      '.comments',
      '.subscription-benefits',
      '.share-dialog',
      '.digest-post-footer',
      '.paywall',
      '.paywall-jump',
      '.paywall-cta',
      '[data-testid="paywall"]',
    ]);
  },
  snapshotNoise: [
    '.subscription-widget-wrap',
    '.subscription-widget',
    '.subscribe-widget',
    '.post-footer',
    '.post-ufi',
    '.comments',
    '.subscription-benefits',
    '.share-dialog',
    '.digest-post-footer',
    '.paywall',
    '.paywall-jump',
    '.paywall-cta',
    '[data-testid="paywall"]',
    '.footer',
    '.header',
    '.site-header',
    '.site-footer',
    'nav',
  ],
};

const baseSubstackAdapter = makeArticleSiteAdapter(substackConfig, isSubstackPostUrl);

export const substackSiteAdapter: SiteAdapter = {
  ...baseSubstackAdapter,
  probe: (doc, url, mainWorld): SiteProbeResult | null => {
    if (!isSubstackPostUrl(url) && !isSubstackCustomDomainArticle(doc, url)) return null;
    if (isSubstackRestrictedDocument(doc)) {
      return {
        siteId: 'substack',
        siteLabel: 'Substack',
        pageKind: 'restricted',
        badgeText: t('已识别：Substack'),
        description: t('付费墙或仅订阅可见的内容不保存；请打开公开文章后再试。'),
        preferredTab: 'article',
      };
    }
    return baseSubstackAdapter.probe(doc, url, mainWorld);
  },
  extractArticle: async (doc, win, url, options, onProgress): Promise<ArticleExtraction> => {
    if (isSubstackRestrictedDocument(doc)) {
      return { ok: false, error: t('付费墙或仅订阅可见的内容不保存；请打开公开文章后再试。') };
    }
    if (!isSubstackPostUrl(url) && !isSubstackCustomDomainArticle(doc, url)) {
      return { ok: false, error: t('不是可识别的 Substack 公开文章。') };
    }
    return baseSubstackAdapter.extractArticle(doc, win, url, options, onProgress);
  },
};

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
