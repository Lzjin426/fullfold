/** 既有 X 专精模块的薄适配包装：保留原导出与行为，仅让注册表能统一探测。 */
import type { ArticleExtraction } from '../article';
import { detectXPageKind, extractXFromDocument, xEmptyStateMessage, X_THREAD_PREF_KEY, X_KIND_LABELS, isXUrl } from '../x';
import type { SiteAdapter } from './types';

export const xSiteAdapter: SiteAdapter = {
  id: 'x',
  siteLabel: 'X',
  matchUrl: (url) => isXUrl(url),
  probe: (doc, url) => {
    const kind = detectXPageKind(doc, url);
    if (!kind) return null;
    return {
      siteId: 'x',
      siteLabel: 'X',
      pageKind: kind,
      badgeText: `已识别：${X_KIND_LABELS[kind]}`,
      description:
        kind === 'thread'
          ? '自动展开长帖并补全长串，保存为标准 Markdown 与高清配图。'
          : '保存为标准 Markdown，正文、引用、卡片与配图完整保留。',
      preferredTab: 'article',
      toggle: {
        prefKey: X_THREAD_PREF_KEY,
        defaultValue: true,
        label: '自动展开长串（最多 30 条）',
        hint: '剪藏时顺手轻滚到底（上限 30 条）',
      },
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const article = extractXFromDocument(url, doc.title || '', doc);
    return article ? { ok: true, article } : { ok: false, error: xEmptyStateMessage(doc, url) };
  },
};
