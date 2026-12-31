/**
 * 即刻公开分享页轻量识别（提取器与页内按钮共用，不引入 Defuddle）。
 *
 * 只接管公开手机分享页 `m.okjike.com/originalPosts/<id>`；
 * `web.okjike.com` 未登录会落登录外壳，不当作正文、不挂按钮、不保存。
 */

function parse(url: string): URL | null {
  try {
    return new URL(url);
  } catch {
    return null;
  }
}

export function isJikePostUrl(url: string): boolean {
  const u = parse(url);
  if (!u) return false;
  const host = u.hostname.toLowerCase();
  if (host !== 'm.okjike.com' && host !== 'web.okjike.com') return false;
  return /^\/originalPosts?\/[0-9A-Za-z]+/.test(u.pathname);
}

/** 唯一可准确读取公开正文的 URL 形态：手机公开分享页。 */
export function isJikePublicPostUrl(url: string): boolean {
  const u = parse(url);
  if (!u) return false;
  return u.hostname.toLowerCase() === 'm.okjike.com' && /^\/originalPosts\/[0-9A-Za-z]+/.test(u.pathname);
}

export function jikePostId(url: string): string | null {
  const u = parse(url);
  if (!u) return null;
  const match = u.pathname.match(/^\/originalPosts?\/([0-9A-Za-z]+)/);
  return match?.[1] ?? null;
}

export function jikePostRoot(doc: Document): Element | null {
  return doc.querySelector('.post-page .post-wrap') ?? doc.querySelector('.post-page');
}

/** 页面是登录壳或尚未渲染出公开帖子（web.okjike.com 与登录页）。 */
export function jikeIsLoginShell(doc: Document, url: string): boolean {
  if (jikePostRoot(doc)) return false;
  if ((parse(url)?.hostname ?? '').toLowerCase() === 'web.okjike.com') return true;
  if (
    doc.querySelector(
      'input[type="password"], input[autocomplete="current-password"], input[name="phone"], ' +
        '.login-page, .login-container, [class*="loginPage"], [class*="LoginPage"]',
    )
  ) {
    return true;
  }
  const text = (doc.body?.textContent ?? '').slice(0, 4000);
  return /(?:扫码登录|手机号登录|验证码登录|登录即刻)/.test(text);
}

/** 长文判定：正文以 Markdown 标题开头（即刻长文用 `# 标题` 起笔）。 */
export function isJikeLongArticleDocument(doc: Document): boolean {
  const textEl =
    doc.querySelector('.post-page .text') ?? doc.querySelector('.post-page .post-wrap');
  const raw = (textEl?.textContent ?? '').replace(/\r\n?/g, '\n').trimStart();
  return /^#{1,3}\s+\S/.test(raw);
}

/** 页内按钮的公开帖子容器：只认已渲染且不是登录壳的公开分享页。 */
export function jikeInlineRoot(doc: Document, url: string): Element | null {
  if (!isJikePublicPostUrl(url)) return null;
  if (jikeIsLoginShell(doc, url)) return null;
  const root = jikePostRoot(doc);
  if (!root) return null;
  return (root.textContent ?? '').trim().length > 0 ? root : null;
}
