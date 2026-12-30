/**
 * Substack 轻量页面特征识别（不依赖 Defuddle，content script 与提取器共用）。
 *
 * 平台子域（*.substack.com）仍按 URL 命中；自定义域名只认「文章结构 + Substack 资源/预载特征」
 * 的组合，绝不新增主机权限，也不把只提到 Substack 的普通博客误判成 Substack。
 */

function hostOf(url: string): string | null {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return null;
  }
}

/** 平台子域上的公开文章 URL（/p/<slug>）。 */
export function isSubstackHostPostUrl(url: string): boolean {
  const host = hostOf(url);
  if (!host) return false;
  if (host !== 'substack.com' && !host.endsWith('.substack.com')) return false;
  try {
    return /^\/p\/[^/]+\/?$/.test(new URL(url).pathname);
  } catch {
    return false;
  }
}

/** 仅平台子域（不包含自定义域名）。 */
export function isSubstackPlatformHost(url: string): boolean {
  const host = hostOf(url);
  return !!host && (host === 'substack.com' || host.endsWith('.substack.com'));
}

/** 页面是否具备 Substack 文章主体结构（详情页，不是首页/列表页）。 */
export function hasSubstackArticleStructure(doc: Document): boolean {
  const title = doc.querySelector(
    '.post-header .post-title, .single-post .post-title, article.post .post-title, h1.post-title',
  );
  const body = doc.querySelector('.body.markup, .available-content .body, .available-content');
  return Boolean(title && body && (body.textContent ?? '').trim().length > 0);
}

/** 页面是否带 Substack 平台资源或预载特征。 */
export function hasSubstackPlatformSignal(doc: Document): boolean {
  if (
    doc.querySelector(
      'script[src*="substackcdn.com"], link[href*="substackcdn.com"], img[src*="substackcdn.com"], ' +
        'script[src*="substack.com"], link[href*="substack.com"]',
    )
  ) {
    return true;
  }
  const scripts = Array.from(doc.querySelectorAll('script:not([src])'));
  for (const script of scripts.slice(0, 40)) {
    const text = script.textContent ?? '';
    if (text.includes('window._preloads') || /"substack(?:\.com|cdn\.com)"/i.test(text)) {
      return true;
    }
    if (text.length > 200_000) break;
  }
  return false;
}

/** 自定义域名页面是否是 Substack 文章：文章结构 + 平台资源双信号。 */
export function isSubstackCustomDomainArticle(doc: Document, url: string): boolean {
  if (isSubstackPlatformHost(url)) return false;
  return hasSubstackArticleStructure(doc) && hasSubstackPlatformSignal(doc);
}

/** 付费墙 / 仅订阅可见 / 登录外壳：不挂载按钮、不保存。 */
export function isSubstackRestrictedDocument(doc: Document): boolean {
  for (const selector of [
    '.paywall',
    '.paywall-jump',
    '.paywall-cta',
    '[data-testid="paywall"]',
    '[class*="paywall-cta"]',
    '.subscription-wall',
    '.paywall-overlay',
  ]) {
    if (doc.querySelector(selector)) return true;
  }
  const bodyText = (doc.body?.textContent ?? '').slice(0, 20_000);
  if (
    /(?:this post is for (?:paid|paying) subscribers|upgrade to (?:paid|continue reading)|订阅后继续阅读|付费订阅后查看全文)/i.test(
      bodyText,
    ) &&
    !doc.querySelector('.body.markup')
  ) {
    return true;
  }
  const title = doc.querySelector('.post-title, .post-header');
  if (title && !doc.querySelector('.body.markup, .available-content')) return true;
  return false;
}
