/**
 * 跨入口共享的来源 URL 规范化（单一真相源）：
 * - 去掉 utm / 分享令牌等追踪参数与 fragment，保留有语义的查询参数；
 * - 普通网页优先 canonical / og:url（排除站点首页兜底）；
 * - X 推文与长文章一律规范到 `https://x.com/<handle>/status/<id>` / `/article/<id>`；
 * - 与 `crates/core/src/article.rs` 的 `normalize_url` 保持同一口径（防重复保存）。
 */

/** 追踪/分享参数（大小写不敏感）；与核心库 normalize_url 的列表保持一致。 */
export const TRACKING_PARAM_RE =
  /^(?:utm_.*|fbclid|gclid|dclid|msclkid|yclid|gbraid|wbraid|mc_cid|mc_eid|igshid|_hsenc|_hsmi|mkt_tok|vero_id|oly_enc_id|oly_anon_id|spm|spm_id_from|scm|vd_source|share|share_.*|ref_src|ref_url|xsec(?:_[a-z0-9]+)?|xhsshare|appuid|apptime|app_share.*|author_share|red_?id|track_id)$/i;

const X_HOSTS = new Set([
  'x.com',
  'www.x.com',
  'mobile.x.com',
  'twitter.com',
  'www.twitter.com',
  'mobile.twitter.com',
]);

function isXHost(host: string): boolean {
  return X_HOSTS.has(host.toLowerCase());
}

/** 判断 raw 是否为 X 的主机。 */
export function isXCanonicalHost(raw: string): boolean {
  try {
    return isXHost(new URL(raw).hostname);
  } catch {
    return false;
  }
}

/**
 * 普通网页与图片来源规范 URL：
 * - 删除 fragment 与追踪参数；剩余查询参数按键/值排序，保证分享参数顺序不同也能命中同一来源；
 * - 保留路径尾斜杠（去重时由核心库统一归一化）。
 */
export function normalizeShareUrl(raw: string, base?: string): string {
  const value = (raw ?? '').trim();
  if (!value) return '';
  let url: URL;
  try {
    url = base ? new URL(value, base) : new URL(value);
  } catch {
    return value;
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return '';
  url.hash = '';
  const kept: Array<[string, string]> = [];
  for (const [key, val] of Array.from(url.searchParams.entries())) {
    if (TRACKING_PARAM_RE.test(key)) continue;
    kept.push([key, val]);
  }
  kept.sort((a, b) => (a[0] === b[0] ? a[1].localeCompare(b[1]) : a[0].localeCompare(b[0])));
  url.search = '';
  for (const [key, val] of kept) url.searchParams.append(key, val);
  return url.href;
}

function isSiteRoot(url: URL): boolean {
  return (url.pathname === '/' || url.pathname === '') && url.search === '';
}

/**
 * 当前页面的规范来源地址：`link[rel=canonical]` → `og:url` → 当前地址。
 * 某些 SPA 的 canonical/og:url 仍指向站点首页；页面本身更深时跳过首页兜底，避免把文章写成首页。
 */
export function canonicalPageUrl(doc: Document | null | undefined, pageUrl: string): string {
  const fallback = normalizeShareUrl(pageUrl);
  if (!doc) return fallback;
  const rawCandidates = [
    doc.querySelector('link[rel="canonical"]')?.getAttribute('href') ?? '',
    doc.querySelector('meta[property="og:url"]')?.getAttribute('content') ?? '',
  ];
  let current: URL | null = null;
  try {
    current = pageUrl ? new URL(pageUrl) : null;
  } catch {
    current = null;
  }
  for (const raw of rawCandidates) {
    const candidate = normalizeShareUrl(raw, pageUrl);
    if (!candidate) continue;
    try {
      const url = new URL(candidate);
      if (current && isSiteRoot(url) && !isSiteRoot(current) && url.origin === current.origin) {
        continue;
      }
      return candidate;
    } catch {
      continue;
    }
  }
  return fallback;
}

/** X 长文章规范地址（去掉 `/media/N`、query、hash 与尾斜杠）；非 X 文章返回 null。 */
export function canonicalXArticleUrl(raw: string): string | null {
  try {
    const url = new URL(raw, 'https://x.com');
    if (!isXHost(url.hostname)) return null;
    const path = url.pathname.replace(/\/media\/\d+\/?$/i, '').replace(/\/+$/, '');
    if (!/^\/(?:(?:i|[A-Za-z0-9_]{1,20})\/)?articles?\/\d+$/i.test(path)) return null;
    return `https://x.com${path}`;
  } catch {
    return null;
  }
}

/**
 * X 推文规范地址：`https://x.com/<handle>/status/<id>`。
 * 支持首页/搜索/个人页的推文链接、`/photo/1` 媒体查看页、`/i/web/status/<id>`、
 * `twitter.com` 域名与任意 query/hash；拿不到 status id 返回 null（绝不回退列表页）。
 */
export function canonicalXStatusUrl(
  raw: string,
  fallbackHandle?: string | null,
): string | null {
  try {
    const url = new URL(raw, 'https://x.com');
    if (!isXHost(url.hostname)) return null;
    const match = url.pathname.match(
      /^\/(?:(i)\/web|([A-Za-z0-9_]{1,20}))?\/?status(?:es)?\/(\d+)/i,
    );
    if (!match) return null;
    const [, iWeb, pathHandle, id] = match;
    const fallback = (fallbackHandle ?? '').replace(/^@/, '').trim();
    // `/web/status/<id>` 不是合法 handle，统一归到未知 handle 的 i/web 形式。
    if (pathHandle?.toLowerCase() === 'web') {
      return `https://x.com/i/web/status/${id}`;
    }
    const handle = pathHandle || (iWeb ? '' : fallback) || fallback || 'i';
    if (iWeb && !fallback) {
      return `https://x.com/i/web/status/${id}`;
    }
    return `https://x.com/${handle}/status/${id}`;
  } catch {
    return null;
  }
}

/** 把任意 X 详情链接规范到推文 status 或长文章 URL；列表/首页返回 null。 */
export function canonicalXDetailUrl(
  raw: string,
  fallbackHandle?: string | null,
): string | null {
  return canonicalXStatusUrl(raw, fallbackHandle) ?? canonicalXArticleUrl(raw);
}

/** X 的首页/搜索/个人页等列表地址（不能作为来源落库）。 */
export function isXListingUrl(raw: string): boolean {
  try {
    const url = new URL(raw);
    if (!isXHost(url.hostname)) return false;
    return canonicalXDetailUrl(raw) === null;
  } catch {
    return false;
  }
}

const UNSPLASH_WORK_PATH_RE = /^\/(?:[a-z]{2}(?:-[a-z]{2})?\/)?(?:photos|premium_photos?|premium_vectors?)\/[^/]+/i;
const UNSPLASH_PREMIUM_FLAT_RE = /^\/(?:premium_photos?|premium_vectors?)[-_][^/]+/i;

/** Unsplash 作品详情路径（照片/plus/插画），不是首页/搜索/作者/合集/图板列表。 */
export function isUnsplashWorkUrl(raw: string): boolean {
  try {
    const url = new URL(raw);
    if (!/(?:^|\.)unsplash\.com$/i.test(url.hostname)) return false;
    const path = url.pathname;
    if (
      /(?:^|\/)s\/photos(?:\/|$)/i.test(path) ||
      /(?:^|\/)t(?:\/|$)/i.test(path) ||
      /(?:^|\/)@[^/]+/.test(path) ||
      /(?:^|\/)collections(?:\/|$)/i.test(path) ||
      /^\/(?:[a-z]{2}(?:-[a-z]{2})?)?\/?$/i.test(path)
    ) {
      return false;
    }
    return UNSPLASH_WORK_PATH_RE.test(path) || UNSPLASH_PREMIUM_FLAT_RE.test(path);
  } catch {
    return false;
  }
}

/** Pinterest pin 详情地址（`/pin/<id>`），图板/列表/作者页不是单图来源。 */
export function isPinterestPinUrl(raw: string): boolean {
  try {
    const url = new URL(raw);
    if (!/(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(url.hostname)) return false;
    return /^\/pin\/\d+/i.test(url.pathname);
  } catch {
    return false;
  }
}

/** 单图来源必须是该图片自己的作品页：图片站的列表/首页/板页一律拒绝。 */
export function isUsablePerImageSourceUrl(raw: string): boolean {
  const value = (raw ?? '').trim();
  if (!/^https?:\/\//i.test(value)) return false;
  try {
    const host = new URL(value).hostname.toLowerCase();
    if (/(?:^|\.)unsplash\.com$/i.test(host)) return isUnsplashWorkUrl(value);
    if (/(?:^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(host)) return isPinterestPinUrl(value);
    if (isXHost(host)) return canonicalXDetailUrl(value) !== null;
    return true;
  } catch {
    return false;
  }
}
