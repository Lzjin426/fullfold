/**
 * CSDN 专项适配：`blog.csdn.net/<user>/article/details/<id>` 文章页。
 *
 * - 正文取 `#content_views`；
 * - 代码块是 hljs 行号结构（`ol.hljs-ln > li > .hljs-ln-numbers + .hljs-ln-code`），
 *   行号文本会和代码粘连，重建为 `<pre><code>`（语言类名原样保留）；
 *   `pre` 里的「展开代码」按钮（`.hide-preCode-bt` 与 `contentImg-no-view` 图标）一并剔除；
 * - 图片走 `i-blog.csdnimg.cn`，`csdnimg.cn/release/` 的站内 UI 资源不进正文与下载清单；
 * - 列表页、专栏页、下载页不接管。
 */
import { makeArticleSiteAdapter, pickImageSource, type ArticleSiteConfig } from './articleSite';

export function isCsdnArticleUrl(url: string): boolean {
  try {
    const u = new URL(url);
    return (
      u.hostname.toLowerCase() === 'blog.csdn.net' &&
      /^\/[^/]+\/article\/details\/\d+\/?$/.test(u.pathname)
    );
  } catch {
    return false;
  }
}

/** CSDN 代码块：行号列会让文本粘连（`import csv` 直接拼下一行），按行重建。 */
export function normalizeCsdnCodeBlock(pre: Element): void {
  const lines = Array.from(pre.querySelectorAll('.hljs-ln-code'));
  if (lines.length === 0) return;
  const languageClass = pre.querySelector('code')?.getAttribute('class') ?? '';
  const text = lines
    .map((line) => (line.textContent ?? '').replace(/\u00a0/g, ' '))
    .join('\n')
    .replace(/\n+$/, '');
  const doc = pre.ownerDocument;
  pre.textContent = '';
  const code = doc.createElement('code');
  if (languageClass) code.setAttribute('class', languageClass);
  code.textContent = text;
  pre.appendChild(code);
}

/** 站内 UI 图标（展开代码箭头等）不是正文配图。 */
export function isCsdnUiImage(img: Element, url: string): boolean {
  if (img.classList.contains('contentImg-no-view')) return true;
  return /\/\/csdnimg\.cn\/release\//i.test(url);
}

/**
 * 整理 CSDN 编辑器的结构噪音：
 * - 章节标题被误套在 `<blockquote>` 里（`> ## ...`），仅包裹标题的引用还原成标题；
 * - 标题里常见的 `<strong><strong>文字</strong></strong>` 会输出 `****文字****`，折叠成一层。
 */
export function normalizeCsdnContentStructure(root: Element): void {
  for (const quote of Array.from(root.querySelectorAll('blockquote'))) {
    const children = Array.from(quote.children).filter((el) => el.tagName !== 'BR');
    if (children.length === 0 || !children.every((el) => /^H[1-6]$/.test(el.tagName))) continue;
    // 引用前后如果有直接文本节点，就不是纯标题壳，保留原样。
    if ((quote.textContent ?? '').trim() !== children.map((el) => el.textContent ?? '').join('').trim()) continue;
    quote.replaceWith(...children);
  }
  for (const inner of Array.from(root.querySelectorAll('strong strong'))) {
    const outer = inner.parentElement;
    if (!outer || outer.tagName.toLowerCase() !== 'strong') continue;
    const outerText = (outer.textContent ?? '').trim();
    const innerText = (inner.textContent ?? '').trim();
    if (!outerText || outerText !== innerText) continue;
    outer.replaceWith(...Array.from(inner.childNodes));
  }
}

const csdnConfig: ArticleSiteConfig = {
  id: 'csdn',
  siteLabel: 'CSDN',
  siteName: 'blog.csdn.net',
  contentSelectors: ['#content_views'],
  titleSelectors: ['#articleContentId', 'h1.title-article'],
  titleSuffixes: [/\s*[-_–|]\s*CSDN博客\s*$/i, /_CSDN博客$/i],
  authorSelectors: ['.simple-author-name', '.income-author__name', '.profile-intro-name', '#uid'],
  avatarSelectors: [
    '.simple-author-avatar',
    '.avatar_pic',
    '.income-author__ava img',
    '.income-author__ava',
    '.profile-intro .avatar',
    '.user-info img[class*="avatar" i]',
  ],
  dateSelector: '.blog-postTime',
  dateAttr: 'data-time',
  dateFallbackSelectors: [
    '.bar-content .time',
    '.article-info-box .time',
    '.income-author__time',
  ],
  imageSources: ['src', 'data-src'],
  isJunkImage: isCsdnUiImage,
  cleanContent: (root) => {
    normalizeCsdnContentStructure(root);
    for (const el of Array.from(root.querySelectorAll('.hide-preCode-bt, .contentImg-no-view'))) {
      el.remove();
    }
    for (const pre of Array.from(root.querySelectorAll('pre'))) normalizeCsdnCodeBlock(pre);
    for (const img of Array.from(root.querySelectorAll('pre img'))) img.remove();
  },
  snapshotNoise: [
    '#csdn-toolbar',
    '.csdn-toolbar',
    '#toolbarBox',
    '#csdn-blog-sidebar',
    '.blog_container_aside',
    '.csdn-side-toolbar',
    '.article-aside-container',
    '.layout-sidebar-aside',
    '.recommend-box',
    '.simple-recommend',
    '.recommend-item-box',
    '#commentBox',
    '.comment-box',
    '.comment-list-container',
    '.comment-list-box',
    '.hide-preCode-bt',
    '.article-footer-categories-wrap',
    '.article-header-categories-wrap',
    '.article-header-badge',
    '.blog-footer-bottom',
    // 新版固定作者信息条与未登录默认头像占位：不是文章正文。
    '.simple-sticky-userbar',
    '.simple-sticky-userbar-wrap',
    '.creatorUrl',
    // 付费/红包隐藏弹层（余额支付、红包封面背景图等）不属于文章。
    '#redEnvolope',
    '.redEnvolope',
  ],
  sanitizeSnapshot: (clone) => {
    // 文内关键词搜索高亮的小图标（background-image 指向 i-operation）不是正文配图。
    for (const el of Array.from(clone.querySelectorAll('i.words-blog-icon, .new-words-blog i'))) {
      el.remove();
    }
    // 折叠代码（set-code-hide + hide-preCode-box 渐变遮罩）离线状态下点不了「展开」：
    // 直接解除高度钳制并摘掉遮罩，整段代码进快照。
    for (const el of Array.from(clone.querySelectorAll('.hide-preCode-box'))) el.remove();
    for (const pre of Array.from(clone.querySelectorAll('pre.set-code-hide'))) {
      pre.classList.remove('set-code-hide');
      pre.setAttribute('style', `${pre.getAttribute('style') ?? ''};max-height:none!important`);
    }
    // 站内 UI 图标 / 广告像素：release 资源、身份徽章、运营图、统计像素与默认头像。
    for (const img of Array.from(clone.querySelectorAll('img'))) {
      const src = img.getAttribute('src') ?? '';
      if (
        /\/\/(?:[\w-]+\.)*csdnimg\.cn\/(?:release|identity)\//i.test(src) ||
        /\/\/i-operation\.csdnimg\.cn\//i.test(src) ||
        /\/\/profile-avatar\.csdnimg\.cn\//i.test(src) ||
        /\/\/kunyu\.csdn\.net\//i.test(src)
      ) {
        img.remove();
      }
    }
  },
};

export const csdnSiteAdapter = makeArticleSiteAdapter(csdnConfig, isCsdnArticleUrl);

/** 单图真实地址：src 优先，懒加载壳回退 data-src（导出便于单测）。 */
export function csdnImageUrl(img: Element, base: string): string | null {
  return pickImageSource(img, ['src', 'data-src'], base);
}
