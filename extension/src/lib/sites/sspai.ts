import { t } from '../i18n';
/**
 * 少数派专项适配：`sspai.com/post/<id>` 文章页。
 *
 * - 正文取 `.article__main__content`（回退 `.article-body` 并剔除更新时间目录）；
 * - 图片 `src` 已是 1120px 高清版，`data-original` 作为未加载兜底；
 * - 标题 / 作者 / 发布时间（JSON-LD datePublished）与离线快照一并输出；
 * - 首页、矩阵、专栏列表不接管，回退通用提取。
 */
import { jsonLdPublishedDate, makeArticleSiteAdapter, pickImageSource, type ArticleSiteConfig } from './articleSite';
import { removeSnapshotNodes } from './socialSnapshot';

export function isSspaiArticleUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return /(^|\.)sspai\.com$/i.test(u.hostname) && /^\/post\/\d+\/?$/.test(u.pathname);
  } catch {
    return false;
  }
}

const sspaiConfig: ArticleSiteConfig = {
  id: 'sspai',
  siteLabel: t('少数派'),
  siteName: 'sspai.com',
  contentSelectors: ['.article__main__content', '.article-body'],
  titleSelectors: ['#article-title', 'h1.article__header__title'],
  titleSuffixes: [/\s*[-_–|]\s*少数派\s*$/],
  authorSelectors: ['.ss__user__nickname'],
  avatarSelectors: [
    // 现网作者头像是 <img class="ss__user__avatar">，旧模板/测试样例则是
    // <div class="ss__user__avatar"><img ...></div>；两种形态都要能命中。
    '.ss__user__avatar',
    '.ss__user__avatar img',
    '.ss__portrait img',
    '.ss__user__nickname__wrapper img',
    '.author-avatar img',
  ],
  dateFromDoc: jsonLdPublishedDate,
  topicSelectors: [
    '.article__main__tag',
    '.article__main__tags a',
    '.article__tags a',
    '.article-header-tags a',
    '.tag-list a',
    'a[rel~="tag"]',
  ],
  imageSources: ['src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, ['.article__update__wrapper', '.article__main__header']);
  },
  snapshotNoise: [
    // cdn-static 是站点 UI 资源（logo、作者徽章），含内联背景图形态，不是正文配图。
    'img[src*="cdn-static.sspai.com"]',
    '[style*="cdn-static.sspai.com"]',
    '.ss__custom__header__wrapper',
    '.ss__custom__footer__wrapper',
    '.article__main__tags',
    '.article__main__tag',
    '.article__tags',
    '.app_toolbar',
    '.article__bar__wrapper',
    '.article__bar__actions',
    '.comments__feed',
    '#article-comment-box',
    '.common__comment__dialog',
    '.related__read__wrapper',
    '.recommend_container',
    // 文末「派友充电」支持者卡片：用户头像与数量不是正文，离线快照也不该抓取。
    '.article__charge__card',
    '.el-dialog__wrapper',
    '.el-popover',
    '.ss__login__dialog__wrapper',
  ],
};

export const sspaiSiteAdapter = makeArticleSiteAdapter(sspaiConfig, isSspaiArticleUrl);

/** 单图真实地址：src 优先，未加载时回退 data-original（导出便于单测）。 */
export function sspaiImageUrl(img: Element, base: string): string | null {
  return pickImageSource(img, ['src', 'data-original'], base);
}
