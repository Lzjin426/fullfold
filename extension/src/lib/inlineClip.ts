/**
 * 页内一键按钮共享真相源（X / Unsplash / 小红书共用）：
 * - Fullfold 正式品牌折角标志单色线稿 SVG（与 1:1 原型一致，viewBox 56 56 400 400）；
 * - 三站 URL 识别、按钮态文案、X 浅色 / Dim / 纯黑与普通明暗主题判定；
 * - 纯函数无 DOM 写入，供 content script、弹窗与单测共用。
 */
import { t } from './i18n';
import { unsplashPageKind } from './sites/unsplashUrl';
import { githubPageKind } from './sites/githubUrl';
import { isWechatUrl } from './sites/wechatUrl';
import { isJikePostUrl } from './sites/jikeDetect';
import { isTelegramPublicMessageUrl } from './sites/telegramDetect';
import { isSubstackCustomDomainArticle, isSubstackHostPostUrl } from './sites/substackDetect';

export type InlineSite =
  | 'x'
  | 'unsplash'
  | 'xiaohongshu'
  | 'github'
  | 'pinterest'
  | 'bilibili'
  | 'wechat'
  | 'zhihu'
  | 'jike'
  | 'telegram'
  | 'substack';
export type InlineCaptureKind =
  | 'x-tweet'
  | 'unsplash-photo'
  | 'unsplash-card'
  | 'xhs-note'
  | 'xhs-card'
  | 'github-repo'
  | 'github-issue'
  | 'github-pr'
  | 'pinterest-pin'
  | 'pinterest-card'
  | 'bili-video'
  | 'wechat-article'
  | 'zhihu-article'
  | 'jike-post'
  | 'jike-article'
  | 'telegram-post'
  | 'substack-article';
export type InlineButtonVariant =
  | 'x-action'
  | 'corner'
  | 'detail'
  | 'xhs-toolbar'
  | 'github-action'
  | 'bili-action'
  | 'wechat-meta'
  | 'zhihu-action';
export type InlineButtonState = 'idle' | 'busy' | 'saved';
export type InlineTheme = 'light' | 'dim' | 'black' | 'dark';

/** Fullfold 正式品牌折角标志：外轮廓（sheet）与折痕（crease）。 */
export const INLINE_BRAND_SHEET_D =
  'M94 350V163C94 120 130 87 174 91L340 108Q358 109 370 125L410 182Q417 192 406 202C398 214 394 232 395 245C395 255 416 264 418 281V351C418 390 387 421 349 421H163C124 421 94 390 94 350Z';
export const INLINE_BRAND_CREASE_D =
  'M97 369C110 338 158 326 196 311C269 283 346 237 406 202C398 214 394 232 395 245C395 255 410 261 416 273C342 285 260 295 196 311';
/** 轻加载态旋转弧线（与原型 wait 图标同路径）。 */
export const INLINE_SPINNER_D = 'M21 12a9 9 0 1 1-9-9';

export const INLINE_SITE_ORDER: readonly InlineSite[] = [
  'x',
  'unsplash',
  'xiaohongshu',
  'github',
  'pinterest',
  'bilibili',
  'wechat',
  'zhihu',
  'jike',
  'telegram',
  'substack',
];

export function inlineSiteOfKind(kind: InlineCaptureKind): InlineSite {
  if (kind === 'x-tweet') return 'x';
  if (kind === 'unsplash-photo' || kind === 'unsplash-card') return 'unsplash';
  if (kind === 'github-repo' || kind === 'github-issue' || kind === 'github-pr') return 'github';
  if (kind === 'pinterest-pin' || kind === 'pinterest-card') return 'pinterest';
  if (kind === 'bili-video') return 'bilibili';
  if (kind === 'wechat-article') return 'wechat';
  if (kind === 'zhihu-article') return 'zhihu';
  if (kind === 'jike-post' || kind === 'jike-article') return 'jike';
  if (kind === 'telegram-post') return 'telegram';
  if (kind === 'substack-article') return 'substack';
  return 'xiaohongshu';
}

export function isInlineKindForSite(kind: InlineCaptureKind, site: InlineSite): boolean {
  return inlineSiteOfKind(kind) === site;
}

export function inlineVariantFor(site: InlineSite, kind: InlineCaptureKind): InlineButtonVariant {
  if (site === 'x') return 'x-action';
  if (site === 'unsplash') return kind === 'unsplash-card' ? 'corner' : 'detail';
  if (site === 'github') return 'github-action';
  if (site === 'pinterest') return 'corner';
  if (site === 'bilibili') return 'bili-action';
  if (site === 'wechat') return 'wechat-meta';
  if (site === 'zhihu') return 'zhihu-action';
  if (site === 'jike' || site === 'telegram' || site === 'substack') return 'x-action';
  return kind === 'xhs-card' ? 'corner' : 'xhs-toolbar';
}

function isXHost(hostname: string): boolean {
  return /^(?:www\.|mobile\.|pro\.)?(?:x|twitter)\.com$/i.test(hostname);
}

/** 轻量知乎内容页判定：与 zhihu.ts 的 zhihuPageKind 同口径，避免 content 包拖入提取器。 */
function isZhihuInlineContentUrl(u: URL): boolean {
  const host = u.hostname.toLowerCase();
  if (host === 'zhuanlan.zhihu.com') return /^\/p\/\d+/.test(u.pathname);
  if (host !== 'www.zhihu.com') return false;
  return /^\/question\/\d+/.test(u.pathname);
}

/** 轻量 B 站视频页判定：只认 /video/BV* 或 /video/av*，专栏/动态/番剧不注入。 */
function isBilibiliVideoUrl(u: URL): boolean {
  return (
    /(?:^|\.)bilibili\.com$/i.test(u.hostname) &&
    /^\/video\/(?:BV[0-9A-Za-z]+|av\d+)/i.test(u.pathname)
  );
}

/**
 * 全站 URL 识别（与站点适配器同口径，但保持 content script 轻量无需引入提取模块）。
 * 传入 doc 时额外识别 Substack 自定义域名（文章结构 + 平台资源特征）。
 */
export function detectInlineSite(url: string, doc?: Document): InlineSite | null {
  try {
    const u = new URL(url);
    if (isXHost(u.hostname)) return 'x';
    if (/(?:^|\.)unsplash\.com$/i.test(u.hostname)) {
      return unsplashPageKind(url) ? 'unsplash' : null;
    }
    if (/(^|\.)xiaohongshu\.com$/i.test(u.hostname)) return 'xiaohongshu';
    if (githubPageKind(url)) return 'github';
    if (/(^|\.)pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?$/i.test(u.hostname)) return 'pinterest';
    if (isBilibiliVideoUrl(u)) return 'bilibili';
    if (isWechatUrl(url)) return 'wechat';
    if (isZhihuInlineContentUrl(u)) return 'zhihu';
    if (isJikePostUrl(url)) return 'jike';
    if (isTelegramPublicMessageUrl(url)) return 'telegram';
    if (isSubstackHostPostUrl(url)) return 'substack';
  } catch {
    // 非法 URL 不属于任何站点。
  }
  if (doc && isSubstackCustomDomainArticle(doc, url)) return 'substack';
  return null;
}

export function isXArticleOrStatusUrl(url: string): boolean {
  try {
    const u = new URL(url);
    if (!isXHost(u.hostname)) return false;
    return /\/status\/\d+/.test(u.pathname) || /\/article(?:s)?\//.test(u.pathname);
  } catch {
    return false;
  }
}

/** 生成 Fullfold 折角标志线稿 SVG 字符串；CSS 在 Shadow DOM 内按状态切换描边/填色。 */
export function inlineBrandMarkSvg(): string {
  return (
    '<svg class="ff-mark" viewBox="56 56 400 400" aria-hidden="true" focusable="false">' +
    `<path class="ff-sheet" d="${INLINE_BRAND_SHEET_D}"/>` +
    `<path class="ff-crease" d="${INLINE_BRAND_CREASE_D}"/>` +
    '</svg>'
  );
}

export function inlineSpinnerSvg(): string {
  return (
    '<svg class="ff-spinner" viewBox="0 0 24 24" aria-hidden="true" focusable="false">' +
    `<path d="${INLINE_SPINNER_D}"/>` +
    '</svg>'
  );
}

export function inlineButtonLabel(
  site: InlineSite,
  kind: InlineCaptureKind,
  state: InlineButtonState,
): string {
  if (state === 'saved') {
    return site === 'bilibili' ? t('已登记到 Fullfold') : t('已保存到 Fullfold');
  }
  if (state === 'busy') return t('正在保存到 Fullfold…');
  if (site === 'x') return t('剪藏到 Fullfold');
  if (site === 'unsplash' || site === 'pinterest') return t('保存原图到 Fullfold');
  if (site === 'github') {
    if (kind === 'github-repo') return t('剪藏仓库到 Fullfold');
    if (kind === 'github-pr') return t('剪藏 PR 到 Fullfold');
    return t('剪藏 Issue 到 Fullfold');
  }
  if (site === 'bilibili') return t('剪藏视频到 Fullfold');
  if (site === 'wechat') return t('剪藏公众号文章到 Fullfold');
  if (site === 'zhihu') return t('剪藏知乎内容到 Fullfold');
  return kind === 'xhs-card' ? t('剪藏笔记到 Fullfold') : t('剪藏到 Fullfold');
}

/** 详情页按钮可见文字（与原型 `.tools .save` 的「收原图 / 已保存」一致；B 站操作栏显示「剪藏」）。 */
export function inlineButtonTextLabel(state: InlineButtonState, variant?: InlineButtonVariant): string {
  if (state === 'saved') return variant === 'bili-action' ? t('已登记') : t('已保存');
  if (state === 'busy') return t('保存中…');
  if (variant === 'bili-action') return t('剪藏');
  return t('收原图');
}

/** 只有横向胶囊按钮（Unsplash 详情 / B 站操作栏）显示文字标签，悬停角标与图标按钮仅图标。 */
export function inlineVariantShowsLabel(variant: InlineButtonVariant): boolean {
  return variant === 'detail' || variant === 'bili-action';
}

function parseRgb(raw: string): { r: number; g: number; b: number; a: number } | null {
  const value = raw.trim().toLowerCase();
  if (!value || value === 'transparent') return null;
  const rgb = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+))?\s*\)$/i.exec(
    value,
  );
  if (rgb) {
    const a = rgb[4] === undefined ? 1 : Number(rgb[4]);
    if (a <= 0) return null;
    return { r: Number(rgb[1]), g: Number(rgb[2]), b: Number(rgb[3]), a };
  }
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/.exec(value);
  if (hex) {
    const h = hex[1]!;
    const full =
      h.length === 3
        ? h
            .split('')
            .map((ch) => ch + ch)
            .join('')
        : h;
    return {
      r: Number.parseInt(full.slice(0, 2), 16),
      g: Number.parseInt(full.slice(2, 4), 16),
      b: Number.parseInt(full.slice(4, 6), 16),
      a: 1,
    };
  }
  return null;
}

function luminance(color: { r: number; g: number; b: number }): number {
  const channel = (value: number): number => {
    const s = Math.min(255, Math.max(0, value)) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
}

function documentBackground(doc: Document, win?: Window): string {
  const candidates = [doc.body, doc.documentElement].filter(
    (el): el is HTMLElement => Boolean(el),
  );
  for (const el of candidates) {
    const inline = (el.style?.backgroundColor ?? '').trim();
    if (inline && inline !== 'transparent' && inline !== 'rgba(0, 0, 0, 0)') return inline;
    try {
      const computed = win?.getComputedStyle?.(el)?.backgroundColor ?? '';
      if (computed && computed !== 'transparent' && computed !== 'rgba(0, 0, 0, 0)') {
        return computed;
      }
    } catch {
      // 某些环境不支持 getComputedStyle，退回 class / inline style。
    }
  }
  return '';
}

const X_BLACK_CLASS_RE = /(?:^|\s)(?:lights-out|lightsout|black|theme-black|dark-black)(?:\s|$)/i;
const X_DIM_CLASS_RE = /(?:^|\s)(?:dim|dark-dim|theme-dim|dim-mode)(?:\s|$)/i;
const X_LIGHT_CLASS_RE = /(?:^|\s)(?:light|theme-light|light-mode)(?:\s|$)/i;

/** X 浅色 / Dim / 纯黑：优先 body/html 明示 class，其次实际背景亮度（兼容主题切换）。 */
export function detectXTheme(doc: Document, win?: Window): 'light' | 'dim' | 'black' {
  const classes = `${doc.documentElement?.className ?? ''} ${doc.body?.className ?? ''}`;
  if (X_BLACK_CLASS_RE.test(classes)) return 'black';
  if (X_DIM_CLASS_RE.test(classes)) return 'dim';
  const bg = documentBackground(doc, win);
  const color = parseRgb(bg);
  if (color) {
    const lum = luminance(color);
    if (lum < 0.005) return 'black';
    if (lum < 0.08) return 'dim';
    if (lum >= 0.5) return 'light';
  }
  if (X_LIGHT_CLASS_RE.test(classes)) return 'light';
  return 'light';
}

/** Unsplash / 小红书明暗主题。 */
export function detectPageDark(doc: Document, win?: Window): boolean {
  const classes = `${doc.documentElement?.className ?? ''} ${doc.body?.className ?? ''}`;
  if (/(?:^|\s)(?:dark|theme-dark|dark-mode)(?:\s|$)/i.test(classes)) return true;
  if (doc.documentElement?.dataset?.theme === 'dark' || doc.body?.dataset?.theme === 'dark') {
    return true;
  }
  const color = parseRgb(documentBackground(doc, win));
  if (color && luminance(color) < 0.08) return true;
  try {
    if (win?.matchMedia?.('(prefers-color-scheme: dark)').matches) return true;
  } catch {
    // 忽略 matchMedia 不可用。
  }
  return false;
}

export function detectInlineTheme(site: InlineSite, doc: Document, win?: Window): InlineTheme {
  if (site === 'x') return detectXTheme(doc, win);
  return detectPageDark(doc, win) ? 'dark' : 'light';
}

/** X 推文按钮 key：优先 statusId，缺失时退化为作者 + 文本指纹（虚拟列表复用节点时重查）。 */
export function xTweetDomKey(article: Element, baseUrl: string): string {
  const quote = article.querySelector('[data-testid="quoteTweet"], [data-testid*="quote" i]');
  for (const anchor of Array.from(article.querySelectorAll('a[href*="/status/"]'))) {
    if (quote && quote.contains(anchor)) continue;
    if (anchor.closest('[data-testid="analytics"], a[href$="/analytics"]')) continue;
    const raw = anchor.getAttribute('href') ?? '';
    try {
      const url = new URL(raw, baseUrl);
      const match = url.pathname.match(/\/status(?:es)?\/(\d+)/);
      if (match) return `id:${match[1]}`;
    } catch {
      // ignore
    }
  }
  const text = (article.querySelector('[data-testid="tweetText"]')?.textContent ?? '')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 40);
  const handle = (article.querySelector('[data-testid="User-Name"]')?.textContent ?? '')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 40);
  return `fp:${handle}:${text}`;
}

/** Unsplash / 小红书卡片 key：优先作品/笔记链接，缺失时退化为主图 + 标题。 */
export function cardDomKey(card: Element, baseUrl: string): string {
  const anchor = card.querySelector(
    'a[href*="/photos/"], a[href*="/pin/"], a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"]',
  );
  const raw = anchor?.getAttribute('href');
  if (raw) {
    try {
      const url = new URL(raw, baseUrl);
      return `url:${url.origin}${url.pathname}`;
    } catch {
      // ignore
    }
  }
  const img = card.querySelector('img[src], img[data-src]');
  const src = img?.getAttribute('src') ?? img?.getAttribute('data-src') ?? '';
  const title = (card.querySelector('.title, .note-title')?.textContent ?? '').trim();
  return `card:${src}:${title}`;
}
