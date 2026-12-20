import { t } from '../i18n';
/**
 * 掘金专项适配：`juejin.cn/post/<id>` 文章页。
 *
 * - 正文取 `.article-viewer`（与 `.markdown-body` 同节点）；
 * - 代码块顶部是折叠/语言/复制 UI（`.code-block-extension-header`），重建为
 *   `<pre><code class="language-…">`，语言标签从 UI 里取回；
 * - 图片 `src` 是带 `x-signature` 的 byteimg 地址（p9-xtjj-sign 等），原样保留
 *   查询串，下载时按 byteimg → juejin.cn 的 Referer 规则放行；
 * - 首页、沸点、小册、课程列表不接管。
 */
import { makeArticleSiteAdapter, pickImageSource, type ArticleSiteConfig } from './articleSite';
import { removeSnapshotNodes } from './socialSnapshot';

export function isJuejinArticleUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return /(^|\.)juejin\.cn$/i.test(u.hostname) && /^\/post\/\d+\/?$/.test(u.pathname);
  } catch {
    return false;
  }
}

/** 掘金代码块：丢弃折叠/复制 UI，用语言标签重建 fenced code 的语言。 */
export function normalizeJuejinCodeBlock(pre: Element): void {
  const header = pre.querySelector('.code-block-extension-header');
  const codeEl = pre.querySelector('code');
  // 没有编辑器 UI 的原生 pre>code 交给 Defuddle，保留原有语言类。
  if (!header) return;
  if (!codeEl) {
    header.remove();
    return;
  }
  const language =
    (pre.querySelector('.code-block-extension-lang')?.textContent ?? '').trim() ||
    (/language-([\w+#.-]+)/.exec(codeEl.getAttribute('class') ?? '')?.[1] ?? '');
  const codeText = (codeEl.textContent ?? '')
    .replace(/\u00a0/g, ' ')
    .replace(/^\n+/, '')
    .replace(/\n+$/, '');
  const doc = pre.ownerDocument;
  pre.textContent = '';
  const code = doc.createElement('code');
  if (language && /^[\w+#.-]+$/.test(language)) code.setAttribute('class', `language-${language}`);
  code.textContent = codeText;
  pre.appendChild(code);
}

const juejinConfig: ArticleSiteConfig = {
  id: 'juejin',
  siteLabel: t('掘金'),
  siteName: 'juejin.cn',
  contentSelectors: ['.article-viewer', '.markdown-body'],
  titleSelectors: ['h1.article-title'],
  titleSuffixes: [/\s*[-_–|]\s*掘金\s*$/],
  authorSelectors: ['.author-name a', '.author-name'],
  avatarSelectors: [
    '.author-avatar img',
    '.author-info-block .avatar img',
    '.author-info-block .avatar',
    '.author-info-block .avatar-img',
    '.author-info-block img[class*="avatar" i]',
  ],
  dateSelector: 'time[datetime]',
  dateAttr: 'datetime',
  imageSources: ['src', 'data-src', 'data-original'],
  cleanContent: (root) => {
    removeSnapshotNodes(root, ['.article-end']);
    for (const pre of Array.from(root.querySelectorAll('pre'))) normalizeJuejinCodeBlock(pre);
  },
  snapshotNoise: [
    '.main-header',
    '.article-sidebar',
    '.sidebar-block',
    '.author-block-container',
    '.article-catalog',
    '.catalog-block',
    '.article-suspended-panel',
    '.action-bar',
    '.action-box-wrap',
    '.article-end',
    '.comment-list-box',
    '.comment-form',
    '.comment-box',
    // 现网评论容器改名后的类名（jj-comment-list-container / comment-list / comment-card）。
    '.jj-comment-list-container',
    '.comment-box-common',
    '.comment-list',
    '.comment-item',
    '.comment-card',
    '.reply-list',
    '.reply-card',
    '.comment-wrapper',
    '.comment-editor',
    '#comment',
    '.bottom-login-guide',
    '.main-footer',
    '.recommended-area',
    '.code-block-extension-header',
    // 挂到 body 的弹窗 / 气泡（客户端下载、二维码、提示框）不属于文章快照。
    '.byte-modal',
    '.byte-popover',
    '.byte-tooltip',
  ],
};

export const juejinSiteAdapter = makeArticleSiteAdapter(juejinConfig, isJuejinArticleUrl);

/** 单图真实地址：src 优先，懒加载壳回退 data-*（导出便于单测）。 */
export function juejinImageUrl(img: Element, base: string): string | null {
  return pickImageSource(img, ['src', 'data-src', 'data-original'], base);
}
