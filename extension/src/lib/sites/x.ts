import { t, tf } from '../i18n';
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
      badgeText: tf('已识别：{0}', X_KIND_LABELS[kind]),
      description:
        kind === 'thread'
          ? t('自动展开长帖并补全长串，保存为标准 Markdown 与高清配图。')
          : t('保存为标准 Markdown，正文、引用、卡片与配图完整保留。'),
      preferredTab: 'article',
      toggle: {
        prefKey: X_THREAD_PREF_KEY,
        defaultValue: true,
        label: t('自动展开长串（最多 30 条）'),
        hint: t('剪藏时顺手轻滚到底（上限 30 条）'),
      },
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    // X 是 SPA，点击扩展的瞬间可能正好处于原帖 DOM 重挂载窗口。
    // 只在首次没有正文时短暂重试，避免把瞬态空 DOM 误报成未登录或未加载完整。
    for (let attempt = 0; attempt < 3; attempt += 1) {
      const article = extractXFromDocument(url, doc.title || '', doc);
      if (article) return { ok: true, article };
      if (attempt < 2) await new Promise((resolve) => setTimeout(resolve, 220));
    }
    return { ok: false, error: xEmptyStateMessage(doc, url) };
  },
};
