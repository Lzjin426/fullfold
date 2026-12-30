import { currentLang, t, tf } from './i18n';
/**
 * 视频封面登记（M1）：纯函数 + 注入页面执行的采集/隐私说明。
 *
 * 只做元数据：视频字节一律不经过扩展；`blob:` / `data:` 直链直接丢弃，
 * 由桌面端（video-core）在用户手动下载时自行解析。
 */

import type { StructuredCookie, VideoCapturePayload, VideoPlatform } from './types';
import { normalizeShareUrl } from './canonicalUrl';
import { xhsPrivateOpenUrl } from './sites/xhsUrl';

/**
 * 视频元数据请求体上限 16KB。
 * 与 `crates/bridge/src/video.rs` 的 `MAX_VIDEO_BYTES` 保持一致；
 * 不属于 `scripts/payload_limits.py` 的五组共享限额（那五组一律不动）。
 */
export const MAX_VIDEO_BYTES = 16 * 1024;
/** 一次性 Cookie header 上限，与桥侧一致。 */
export const MAX_COOKIE_HEADER_BYTES = 8 * 1024;
/** 结构化 Cookie 条数与序列化字节上限（契约 #78）。 */
export const MAX_SESSION_COOKIES = 128;
export const MAX_SESSION_COOKIES_BYTES = 56 * 1024;
/** 同意一次性转交小红书登录态的本地标记（chrome.storage.local）。 */
export const VIDEO_COOKIE_CONSENT_KEY = 'Fullfold.videoCookieConsent';

const PLATFORM_DOMAINS: ReadonlyArray<readonly [VideoPlatform, readonly string[]]> = [
  ['x', ['x.com', 'twitter.com']],
  ['weibo', ['weibo.com', 'weibo.cn']],
  ['xiaohongshu', ['xiaohongshu.com', 'xhslink.com']],
  ['bilibili', ['bilibili.com', 'b23.tv']],
];

/**
 * 结构化 Cookie 采集用的平台主域集合（契约 #78）。
 * `chrome.cookies.getAll({ domain })` 会连同子域一起返回，避免逐个 host 猜测。
 */
export const PLATFORM_COOKIE_DOMAINS: Readonly<Record<VideoPlatform, readonly string[]>> = {
  x: ['x.com', 'twitter.com'],
  weibo: ['weibo.com', 'weibo.cn'],
  xiaohongshu: ['xiaohongshu.com'],
  bilibili: ['bilibili.com'],
  generic: [],
};

/**
 * 核心鉴权 Cookie 白名单：排序时永远排在前面，截断时绝不切掉登录态。
 * 名字大小写按站点真实下发为准（如小红书的 `webId`）。
 */
export const PLATFORM_AUTH_COOKIE_NAMES: Readonly<Record<VideoPlatform, readonly string[]>> = {
  x: ['auth_token', 'ct0', 'twid', 'kdt'],
  weibo: ['SUB', 'SUBP', 'XSRF-TOKEN', 'ALF', 'SSOLoginState'],
  xiaohongshu: ['web_session', 'a1', 'webId', 'gid', 'xsecappid'],
  bilibili: [
    'SESSDATA',
    'bili_jct',
    'DedeUserID',
    'DedeUserID__ckMd5',
    'buvid3',
    'buvid4',
    'b_nut',
  ],
  generic: [],
};

/** 按页面 hostname 判别平台；未列出的域名归 `generic`。 */
export function platformFromUrl(rawUrl: string): VideoPlatform {
  let host = '';
  try {
    host = new URL(rawUrl).hostname.toLowerCase();
  } catch {
    return 'generic';
  }
  for (const [platform, domains] of PLATFORM_DOMAINS) {
    if (domains.some((domain) => host === domain || host.endsWith(`.${domain}`))) {
      return platform;
    }
  }
  return 'generic';
}

/** 只认 http/https；页面临时地址与相对地址一律不算视频直链。 */
export function isHttpUrl(value: unknown): value is string {
  return typeof value === 'string' && /^https?:\/\//i.test(value.trim());
}

/** 该平台的可信域名族（单一真相源 PLATFORM_DOMAINS 的只读视图）。 */
export function platformDomains(platform: VideoPlatform): readonly string[] {
  const entry = PLATFORM_DOMAINS.find(([candidate]) => candidate === platform);
  return entry ? entry[1] : [];
}

function urlHostInDomains(rawUrl: string, domains: readonly string[]): boolean {
  if (domains.length === 0) return false;
  let url: URL;
  try {
    url = new URL(rawUrl);
  } catch {
    return false;
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return false;
  const host = url.hostname.toLowerCase();
  return domains.some((domain) => host === domain || host.endsWith(`.${domain}`));
}

/**
 * 登录态来源一致性：当前标签页与视频来源页必须同属该平台的可信域名族。
 * 禁止在自建站/第三方页面经由跨站链接借用该平台的登录态。
 */
export function samePlatformVideoSource(
  tabUrl: string | undefined,
  sourceUrl: string,
  platform: VideoPlatform,
): boolean {
  const domains = platformDomains(platform);
  if (domains.length === 0) return false;
  return urlHostInDomains(tabUrl ?? '', domains) && urlHostInDomains(sourceUrl, domains);
}

/** 读取标签页真实地址并校验来源一致性；拿不到标签页地址时保守拒绝。 */
export async function videoSessionSourceAllowedForTab(
  tabId: number,
  sourceUrl: string,
  platform: VideoPlatform,
): Promise<boolean> {
  try {
    const tab = await chrome.tabs.get(tabId);
    return samePlatformVideoSource(tab?.url, sourceUrl, platform);
  } catch {
    return false;
  }
}

export interface VideoInput {
  pageUrl: string;
  /** 原始分享页 URL（可含小红书最小 token）；仅提取最小私有参数。 */
  privateUrl?: string | null;
  mediaUrl?: string | null;
  poster?: string | null;
  title?: string | null;
  platform: VideoPlatform;
  capturedAt?: Date;
  folders?: string[];
  tags?: string[];
}

/** 组装视频元数据载荷：非 http(s) 直链与封面被丢弃，标题为空时退回站点名。 */
export function buildVideoPayload(input: VideoInput): VideoCapturePayload {
  const rawPageUrl = input.pageUrl.trim();
  const pageUrl = normalizeShareUrl(rawPageUrl) || rawPageUrl;
  const media = isHttpUrl(input.mediaUrl) ? input.mediaUrl.trim() : '';
  const poster = isHttpUrl(input.poster) ? input.poster.trim() : '';
  let title = (input.title ?? '').trim();
  if (!title) {
    try {
      title = new URL(pageUrl).hostname;
    } catch {
      title = '';
    }
  }
  const privateUrl =
    xhsPrivateOpenUrl(input.privateUrl ?? '') || xhsPrivateOpenUrl(rawPageUrl);
  return {
    page_url: pageUrl,
    title,
    platform: input.platform,
    captured_at: (input.capturedAt ?? new Date()).toISOString(),
    ...(privateUrl ? { private_url: privateUrl } : {}),
    ...(media ? { media_url: media } : {}),
    ...(poster ? { poster } : {}),
    ...(input.folders && input.folders.length > 0 ? { folders: input.folders } : {}),
    ...(input.tags && input.tags.length > 0 ? { tags: input.tags } : {}),
  };
}

/** 本地预检：请求体超过 16KB 返回中文说明，通过返回 null。 */
export function checkVideoPayloadSize(payload: VideoCapturePayload): string | null {
  if (new TextEncoder().encode(JSON.stringify(payload)).byteLength > MAX_VIDEO_BYTES) {
    return tf('视频元数据超过 {0}KB，已停止发送。', MAX_VIDEO_BYTES / 1024);
  }
  return null;
}

/** 去掉 CR/LF/NUL：Cookie 名值混入这些字符会污染 header 与日志。 */
function stripCookieControlChars(value: string): string {
  return value.replace(/[\0\r\n]/g, '');
}

/** 当前站点 Cookie → `name=value; name=value`；超过上限即截断，空名跳过。 */
export function buildCookieHeader(cookies: Array<{ name?: string; value?: string }>): string {
  const parts: string[] = [];
  let bytes = 0;
  for (const cookie of cookies) {
    if (typeof cookie.name !== 'string' || cookie.name.length === 0) continue;
    if (typeof cookie.value !== 'string') continue;
    const name = stripCookieControlChars(cookie.name);
    if (name.length === 0) continue;
    const part = `${name}=${stripCookieControlChars(cookie.value)}`;
    const size = new TextEncoder().encode(part).byteLength + (parts.length > 0 ? 2 : 0);
    if (bytes + size > MAX_COOKIE_HEADER_BYTES) break;
    parts.push(part);
    bytes += size;
  }
  return parts.join('; ');
}

/** chrome.cookies.Cookie 的最小公共形状（单测可注入普通对象）。 */
export interface CookieLike {
  name?: string;
  value?: string;
  domain?: string;
  hostOnly?: boolean;
  path?: string;
  secure?: boolean;
  expirationDate?: number;
}

function authRank(platform: VideoPlatform, name: string): number {
  const index = PLATFORM_AUTH_COOKIE_NAMES[platform].indexOf(name);
  return index === -1 ? PLATFORM_AUTH_COOKIE_NAMES[platform].length : index;
}

/**
 * 去重（domain + path + name）后按核心鉴权白名单优先排序。
 * 使用稳定排序：同优先级保持 `chrome.cookies.getAll` 的原始顺序，行为可预测。
 */
export function sortCookiesForPlatform<T extends CookieLike>(
  cookies: readonly T[],
  platform: VideoPlatform,
): T[] {
  const seen = new Set<string>();
  const unique: T[] = [];
  for (const cookie of cookies) {
    if (typeof cookie.name !== 'string' || cookie.name.length === 0) continue;
    if (typeof cookie.value !== 'string') continue;
    const key = `${cookie.domain ?? ''}|${cookie.path ?? '/'}|${cookie.name}`;
    if (seen.has(key)) continue;
    seen.add(key);
    unique.push(cookie);
  }
  return unique
    .map((cookie, index) => ({ cookie, index, rank: authRank(platform, cookie.name as string) }))
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map((entry) => entry.cookie);
}

/**
 * 按平台主域族读取 Cookie（含子域）：`chrome.cookies.getAll({ domain })` 一次覆盖
 * `x.com` 与 `twitter.com` 等主域。非扩展环境或缺少 cookies 权限时返回空数组。
 */
export async function collectPlatformCookies(
  platform: VideoPlatform,
  pageUrl: string,
): Promise<CookieLike[]> {
  const cookieApi = typeof chrome !== 'undefined' ? chrome.cookies : undefined;
  if (!cookieApi?.getAll) return [];
  const domains = PLATFORM_COOKIE_DOMAINS[platform] ?? [];
  if (domains.length === 0) {
    return await cookieApi.getAll({ url: pageUrl }).catch(() => [] as CookieLike[]);
  }
  const groups = await Promise.all(
    domains.map((domain) => cookieApi.getAll({ domain }).catch(() => [] as CookieLike[])),
  );
  return groups.flat();
}

/** 白名单优先的 Cookie header：核心登录态永远排在最前，截断只切尾部普通 Cookie。 */
export function buildPrioritizedCookieHeader(
  cookies: readonly CookieLike[],
  platform: VideoPlatform,
): string {
  return buildCookieHeader(sortCookiesForPlatform(cookies, platform));
}

function toStructuredCookie(cookie: CookieLike): StructuredCookie {
  return {
    domain: stripCookieControlChars(cookie.domain ?? ''),
    host_only: cookie.hostOnly === true,
    path: stripCookieControlChars(cookie.path || '/'),
    secure: cookie.secure === true,
    ...(Number.isFinite(cookie.expirationDate)
      ? { expiration_date: cookie.expirationDate as number }
      : {}),
    name: stripCookieControlChars(cookie.name as string),
    value: stripCookieControlChars(cookie.value as string),
  };
}

/**
 * 结构化 Cookie 清单：白名单优先、最多 128 条、序列化 ≤ 56 KiB。
 * 单条超限时跳过该条继续装后面的小 Cookie；白名单永远在前，不会被截掉。
 */
export function buildStructuredCookies(
  cookies: readonly CookieLike[],
  platform: VideoPlatform,
): StructuredCookie[] {
  const sorted = sortCookiesForPlatform(cookies, platform);
  const out: StructuredCookie[] = [];
  let bytes = 2; // JSON 数组的 []
  for (const cookie of sorted) {
    if (out.length >= MAX_SESSION_COOKIES) break;
    const item = toStructuredCookie(cookie);
    // 限额按 UTF-8 字节算：JSON.stringify().length 只是 UTF-16 码元数，中文/emoji 会低估。
    const size =
      new TextEncoder().encode(JSON.stringify(item)).byteLength + (out.length > 0 ? 1 : 0);
    if (bytes + size > MAX_SESSION_COOKIES_BYTES) continue;
    out.push(item);
    bytes += size;
  }
  return out;
}

export interface PageVideoInfo {
  hasVideo: boolean;
  durationMs: number | null;
  mediaUrl: string | null;
  poster: string | null;
  pageUrl: string;
  pageTitle: string;
}

/**
 * 在页面里执行（chrome.scripting.executeScript）：挑面积最大的 `<video>`，
 * 直链只认 http(s)；封面依次取 video.poster → og:image / twitter:image。
 *
 * X 推文详情页例外：主帖下方紧跟评论与推荐推文，它们里的竖屏/方屏视频渲染面积
 * 常大于主帖横屏视频，按全页取最大会把封面与时长串到无关推文上。详情页只认
 * 「包含当前 /status/<id> 链接的主帖 + 紧邻的同作者长串」，主帖没有视频就判无视频。
 *
 * 必须自包含：函数体内不能引用模块作用域的运行时变量。
 */
export function collectPageVideo(): PageVideoInfo {
  const isHttp = (value: string | null | undefined): value is string =>
    typeof value === 'string' && /^https?:\/\//i.test(value.trim());
  const area = (video: HTMLVideoElement): number => {
    const rect = video.getBoundingClientRect();
    const rendered = Math.max(0, rect.width) * Math.max(0, rect.height);
    return rendered || (video.videoWidth || 0) * (video.videoHeight || 0);
  };
  const metaContent = (selector: string): string | null => {
    const content = document.querySelector(selector)?.getAttribute('content') ?? '';
    return isHttp(content) ? content.trim() : null;
  };

  const host = location.hostname.toLowerCase();
  const rootHost = host.split('.').slice(-2).join('.');
  const xHost = rootHost === 'x.com' || rootHost === 'twitter.com';
  const statusId = xHost ? location.pathname.match(/\/status\/(\d+)/)?.[1] ?? null : null;
  const xDetail = statusId !== null;
  let scopedVideos: HTMLVideoElement[] = [];
  let scopedPoster: string | null = null;
  let scopedPlayer = false;
  if (statusId) {
    // 推文查询严格限定在 X 主栏：侧栏/悬浮层里的推文绝不参与主帖范围推断。
    // 旧版主栏是 [data-testid=primaryColumn]；新版 xds-layout 是 class 带
    // x-timeline-max-width 的列（兜底 main），并且必须排除侧栏/推荐。
    const sidebarSelector =
      'aside, [role="complementary"], [data-testid="sidebarColumn"], [data-testid="Trends"]';
    const columnEls = Array.from(
      document.querySelectorAll('[class*="x-timeline-max-width"], [class*="timeline-max-width"]'),
    ).filter((el) => !el.closest(sidebarSelector));
    const root =
      document.querySelector('[data-testid="primaryColumn"]') ??
      columnEls[0] ??
      document.querySelector('main') ??
      document;
    const regionKind = (value: string | null): string => {
      if (!value) return '';
      const match = value.match(
        /(?:^|[-_:])(promoted|social|author|time|tombstone|reply|text|attachments|exclusivity|counts)(?:[-_:]|$)/i,
      );
      return match ? match[1].toLowerCase() : '';
    };
    const looksTweet = (el: Element): boolean => {
      if (el.closest(sidebarSelector)) return false;
      if (
        el.querySelector(
          '[data-testid="tweetText"], [data-testid="User-Name"], time[datetime], ' +
            'img[src*="pbs.twimg.com"], video',
        )
      ) {
        return true;
      }
      if (
        Array.from(el.querySelectorAll('[id], [aria-labelledby]')).some(
          (node) => regionKind(node.getAttribute('aria-labelledby')) || regionKind(node.id),
        )
      ) {
        return true;
      }
      return (
        Boolean(el.querySelector('a[href*="/status/"]')) &&
        Boolean(
          el.querySelector('span[class*="max-w-full"]') ||
            el.querySelector('h1.sr-only') ||
            (el.textContent ?? '').trim().length > 12,
        )
      );
    };
    const rawCandidates = Array.from(
      root.querySelectorAll('[data-testid="tweet"], [role="article"], article, [data-navigation-stop]'),
    );
    const articles = rawCandidates
      .filter(
        (el) =>
          looksTweet(el) &&
          (!el.matches('[data-navigation-stop]') || el.querySelectorAll('article').length <= 1),
      )
      .filter(
        (el) =>
          !rawCandidates.some(
            (other) =>
              other !== el &&
              looksTweet(other) &&
              other.contains(el) &&
              (!other.matches('[data-navigation-stop]') || other.querySelectorAll('article').length <= 1) &&
              !el.contains(other),
          ),
      );
    // 引用推也在主帖 article 里；匹配 status 链接/视频/海报时都先排除引用块。
    const quoteOf = (article: Element): Element | null => {
      const quoteSelector =
        '[data-testid="quoteTweet"], [data-testid*="quote" i], [role="link"], ' +
        '[role="article"], [id*="-quote" i], [aria-labelledby*="-quote" i]';
      // 主帖作者标记不能从引用块里借：新版 focal 主帖作者常无 id，引用块反而带 -author。
      const mainName =
        Array.from(article.querySelectorAll('[data-testid="User-Name"], [id$="-author"]')).find((el) => {
          const quoteMark = el.closest(quoteSelector);
          return !quoteMark || quoteMark === article;
        }) ?? null;
      for (const candidate of Array.from(article.querySelectorAll(quoteSelector))) {
        if (candidate === article || !article.contains(candidate)) continue;
        const hasAuthor =
          Boolean(candidate.querySelector('[data-testid="User-Name"], [id$="-author"]')) ||
          Array.from(candidate.querySelectorAll('img')).some((img) =>
            /\/profile_images\//i.test(img.getAttribute('src') ?? img.getAttribute('data-src') ?? ''),
          ) ||
          Array.from(candidate.querySelectorAll('[style]')).some((el) =>
            /url\([^)]*\/profile_images\//i.test(el.getAttribute('style') ?? ''),
          );
        if (!hasAuthor) continue;
        if (mainName && candidate.contains(mainName)) continue;
        if (candidate.querySelectorAll('[data-testid="User-Name"]').length > 1) continue;
        if (
          candidate.querySelector(
            '[data-testid="tweetText"], [id$="-text"], video, ' +
              '[data-testid="videoPlayer"], [data-testid="videoComponent"], ' +
              '[aria-label*="Embedded video" i], [aria-label*="嵌入的视频"], ' +
              'img[src*="pbs.twimg.com/media/"], img[data-src*="pbs.twimg.com/media/"], ' +
              'img[src*="_video_thumb"], img[data-src*="_video_thumb"], ' +
              'img[src*="card_img"], img[data-src*="card_img"]',
          )
        ) {
          return candidate;
        }
      }
      return null;
    };
    const statusPattern = new RegExp(`/status/${statusId}(?:[?#/]|$)`);
    const matchesStatus = (article: Element): boolean => {
      const quote = quoteOf(article);
      return Array.from(article.querySelectorAll('a[href*="/status/"]')).some((anchor) => {
        if (quote && quote.contains(anchor)) return false;
        return statusPattern.test(anchor.getAttribute('href') ?? '');
      });
    };
    // 主帖链接还没渲染时退回页面顶部焦点主帖；绝不向推荐区下探。
    let mainIndex = articles.findIndex(matchesStatus);
    if (mainIndex < 0) mainIndex = 0;
    const handleOf = (article: Element): string | null => {
      const statusHref =
        article.querySelector(`a[href*="/status/${statusId}"]`)?.getAttribute('href') ?? '';
      const fromStatus = statusHref.match(/\/([A-Za-z0-9_]{1,20})\/status\//);
      if (fromStatus) return fromStatus[1].toLowerCase();
      const raw =
        article.querySelector('[data-testid="User-Name"], [id$="-author"]')?.textContent ?? '';
      const match = raw.match(/@([A-Za-z0-9_]{1,20})/);
      if (match) return match[1].toLowerCase();
      for (const anchor of Array.from(article.querySelectorAll('a[href]'))) {
        const href = anchor.getAttribute('href') ?? '';
        const profile = href.match(/^\/([A-Za-z0-9_]{1,20})(?:[?#]|$)/);
        if (!profile) continue;
        const name = profile[1].toLowerCase();
        if (/^(?:i|home|search|explore|notifications|messages|settings|login|signup)$/.test(name)) {
          continue;
        }
        return name;
      }
      return null;
    };
    const main = articles[mainIndex];
    if (main) {
      const scope: Element[] = [main];
      const handle = handleOf(main);
      for (let i = mainIndex - 1; i >= 0; i -= 1) {
        if (!handle || handleOf(articles[i]) !== handle) break;
        scope.unshift(articles[i]);
      }
      for (let i = mainIndex + 1; i < articles.length; i += 1) {
        if (!handle || handleOf(articles[i]) !== handle) break;
        scope.push(articles[i]);
      }
      const quoteByArticle = new Map<Element, Element | null>();
      const quoteIn = (article: Element): Element | null => {
        if (!quoteByArticle.has(article)) quoteByArticle.set(article, quoteOf(article));
        return quoteByArticle.get(article) ?? null;
      };
      // 引用推里的视频/封面绝不算主帖（或长串）自己的视频：主帖没视频就判无视频。
      scopedVideos = scope
        .flatMap((article) => {
          const quote = quoteIn(article);
          return Array.from(article.querySelectorAll('video')).filter(
            (video) => !quote || !quote.contains(video),
          );
        })
        .sort((a, b) => area(b) - area(a));
      // 播放器还没起播时没有 <video>，封面仍挂在播放器内的缩略图 <img> 上。
      for (const article of scope) {
        const quote = quoteIn(article);
        const players = Array.from(
          article.querySelectorAll(
            '[data-testid="videoPlayer"], [data-testid="videoComponent"], ' +
              '[aria-label*="Embedded video" i], [aria-label*="嵌入的视频"]',
          ),
        ).filter((player) => !quote || !quote.contains(player));
        if (players.length > 0) scopedPlayer = true;
        for (const player of players) {
          const images = Array.from(player.querySelectorAll('img')).filter((img) =>
            isHttp(img.getAttribute('src')),
          );
          const thumb =
            images.find((img) => /(?:amplify|ext_tw)_video_thumb/i.test(img.getAttribute('src') ?? '')) ??
            images[0];
          const src = thumb?.getAttribute('src') ?? '';
          if (isHttp(src)) {
            scopedPoster = src.trim();
            break;
          }
        }
        if (scopedPoster) break;
      }
      if (!scopedPoster) {
        for (const article of scope) {
          const quote = quoteIn(article);
          const thumb = Array.from(article.querySelectorAll('img')).find(
            (img) =>
              (!quote || !quote.contains(img)) &&
              /_video_thumb/i.test(img.getAttribute('src') ?? img.getAttribute('data-src') ?? ''),
          );
          const src = thumb?.getAttribute('src') ?? thumb?.getAttribute('data-src') ?? '';
          if (isHttp(src)) {
            scopedPoster = src.trim();
            scopedPlayer = true;
            break;
          }
        }
      }
    }
  }

  const videos = xDetail
    ? scopedVideos
    : Array.from(document.querySelectorAll('video')).sort((a, b) => area(b) - area(a));
  let mediaUrl: string | null = null;
  let poster: string | null = scopedPoster;
  for (const video of videos) {
    const current = video.currentSrc || video.src || '';
    if (isHttp(current)) {
      mediaUrl = current.trim();
      if (isHttp(video.poster)) poster = video.poster.trim();
      break;
    }
  }
  if (!poster) {
    const withPoster = videos.find((video) => isHttp(video.poster));
    if (withPoster) poster = withPoster.poster.trim();
  }
  if (!poster) {
    for (const video of videos) {
      if (!video.videoWidth || !video.videoHeight || video.readyState < 2) continue;
      try {
        const canvas = document.createElement('canvas');
        const scale = Math.min(1, 1280 / video.videoWidth);
        canvas.width = Math.round(video.videoWidth * scale);
        canvas.height = Math.round(video.videoHeight * scale);
        const context = canvas.getContext('2d');
        if (!context) continue;
        context.drawImage(video, 0, 0, canvas.width, canvas.height);
        poster = canvas.toDataURL('image/jpeg', 0.8);
        break;
      } catch {
        // 跨域限制时继续尝试页面元数据。
      }
    }
  }
  // X 详情页没有视频时，页面级 og:video / og:image 属于别的推文或卡片，不能兜底。
  const pageFallback = !xDetail || videos.length > 0 || scopedPlayer;
  if (!mediaUrl && pageFallback) {
    mediaUrl = metaContent(
      'meta[property="og:video"],meta[property="og:video:url"],meta[property="og:video:secure_url"],meta[name="twitter:player:stream"]',
    );
  }
  if (!poster && pageFallback) {
    poster = metaContent('meta[property="og:image"],meta[name="twitter:image"]');
  }
  return {
    hasVideo: xDetail
      ? videos.length > 0 || scopedPlayer
      : videos.length > 0 || Boolean(mediaUrl) || Boolean(document.querySelector('[data-testid="videoPlayer"], [class*="video-player"], [class*="videoPlayer"], [aria-label*="Embedded video" i], [aria-label*="嵌入的视频"], meta[property="og:type"][content^="video"]')),
    durationMs: Number.isFinite(videos[0]?.duration) && videos[0].duration > 0
      ? Math.round(videos[0].duration * 1000) : null,
    mediaUrl,
    poster,
    pageUrl: location.href,
    pageTitle: document.title,
  };
}

export interface VideoCookieConsentCopy {
  ariaLabel: string;
  title: string;
  body: string;
  cancel: string;
  agree: string;
  /** 该平台可信主域列表；注入站点与来源页必须同时命中。 */
  allowedHosts: string[];
  /** 视频来源页地址（http/https）。 */
  sourceUrl: string;
}

/**
 * 在扩展侧完成全部翻译，再经 executeScript args 把纯文本传给注入函数。
 * 文案只来自扩展词典，不读取页面内容。
 */
export function videoCookieConsentCopy(
  sourceUrl: string,
  platform: VideoPlatform,
): VideoCookieConsentCopy {
  const bodyParts = [
    t('部分网站的视频只有趁登录状态才能下载。点「同意并继续」后，扩展只读取当前网站的登录标记，'),
    t('一次性交给桌面端并在内存中使用：不写入磁盘、不上传网络、不记录日志。'),
    t('你可以随时取消；桌面端仍会保存视频条目，但下载可能失败。'),
  ];
  return {
    ariaLabel: t('Fullfold 视频登录态说明'),
    title: t('把当前网站的登录状态借给 Fullfold？'),
    body: bodyParts.join(currentLang() === 'en' ? ' ' : ''),
    cancel: t('取消'),
    agree: t('同意并继续'),
    allowedHosts: [...platformDomains(platform)],
    sourceUrl,
  };
}

/**
 * 首次保存视频前的一次性隐私说明（注入页面执行）。
 * 用户点「同意并继续」resolve true；点「取消」、按 Esc、30 秒未操作、
 * 来源页与当前页面不属于同一平台域名族或注入参数异常时 resolve false。
 *
 * 必须完全自包含：函数体只能引用全局对象与传入的 copy 参数，不能引用任何
 * 模块作用域的运行时变量（executeScript 序列化后没有模块闭包）。
 */
export function showVideoCookieConsent(copy: VideoCookieConsentCopy): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    type ConsentInput = Partial<VideoCookieConsentCopy> | null | undefined;
    const input = (copy ?? null) as ConsentInput;
    const text = (value: unknown): string => (typeof value === 'string' ? value : '');
    const ariaLabel = text(input?.ariaLabel);
    const title = text(input?.title);
    const body = text(input?.body);
    const cancelLabel = text(input?.cancel);
    const agreeLabel = text(input?.agree);
    if (![ariaLabel, title, body, cancelLabel, agreeLabel].every((value) => value.trim().length > 0)) {
      resolve(false);
      return;
    }

    const hostOf = (raw: unknown): string | null => {
      if (typeof raw !== 'string' || raw.trim().length === 0) return null;
      try {
        const parsed = new URL(raw);
        if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
        const host = parsed.hostname.toLowerCase();
        return host.length > 0 ? host : null;
      } catch {
        return null;
      }
    };
    const rawHosts = input?.allowedHosts;
    const allowedHosts = Array.isArray(rawHosts)
      ? rawHosts
          .filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
          .map((item) => item.trim().toLowerCase())
      : [];
    const pageHost = hostOf(location.href);
    const sourceHost = hostOf(input?.sourceUrl);
    const matchesAllowed = (host: string): boolean =>
      allowedHosts.some((domain) => host === domain || host.endsWith(`.${domain}`));
    // 来源限制：只在当前页面与视频来源页同属该平台可信域名族时展示确认框。
    if (!pageHost || !sourceHost || !matchesAllowed(pageHost) || !matchesAllowed(sourceHost)) {
      resolve(false);
      return;
    }

    const hostId = 'fullfold-video-consent';
    document.getElementById(hostId)?.remove();
    const host = document.createElement('div');
    host.id = hostId;
    host.style.cssText =
      'all: initial; position: fixed; inset: 0; z-index: 2147483001; display: flex; align-items: center; justify-content: center; background: rgba(10,10,12,0.42);';
    const root = host.attachShadow({ mode: 'open' });
    const style = document.createElement('style');
    style.textContent =
      ':host{all:initial}' +
      '.ff-card{width:352px;max-width:calc(100vw - 48px);box-sizing:border-box;padding:18px 18px 14px;' +
      'border-radius:14px;background:#FFFFFF;color:#1D1D1F;border:1px solid rgba(0,0,0,0.08);' +
      'box-shadow:0 24px 60px rgba(0,0,0,0.28);font:13px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif}' +
      '@media (prefers-color-scheme: dark){.ff-card{background:#252528;color:#F5F5F7;border-color:rgba(255,255,255,0.14)}}' +
      '.ff-title{font-size:14px;font-weight:600;margin:0 0 8px}' +
      '.ff-body{margin:0;color:inherit;opacity:0.78;font-size:12.5px}' +
      '.ff-actions{display:flex;justify-content:flex-end;gap:8px;margin-top:14px}' +
      '.ff-btn{border:0;border-radius:8px;padding:7px 14px;font:inherit;font-size:12.5px;cursor:pointer}' +
      '.ff-cancel{background:rgba(127,127,127,0.14);color:inherit}' +
      '.ff-agree{background:#2F7CF6;color:#FFFFFF;font-weight:600}';
    const card = document.createElement('div');
    card.className = 'ff-card';
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    card.setAttribute('aria-label', ariaLabel);
    const titleEl = document.createElement('p');
    titleEl.className = 'ff-title';
    titleEl.textContent = title;
    const bodyEl = document.createElement('p');
    bodyEl.className = 'ff-body';
    bodyEl.textContent = body;
    const actions = document.createElement('div');
    actions.className = 'ff-actions';
    const cancelBtn = document.createElement('button');
    cancelBtn.type = 'button';
    cancelBtn.className = 'ff-btn ff-cancel';
    cancelBtn.setAttribute('data-action', 'cancel');
    cancelBtn.textContent = cancelLabel;
    const agreeBtn = document.createElement('button');
    agreeBtn.type = 'button';
    agreeBtn.className = 'ff-btn ff-agree';
    agreeBtn.setAttribute('data-action', 'agree');
    agreeBtn.textContent = agreeLabel;
    actions.appendChild(cancelBtn);
    actions.appendChild(agreeBtn);
    card.appendChild(titleEl);
    card.appendChild(bodyEl);
    card.appendChild(actions);
    root.appendChild(style);
    root.appendChild(card);

    let timer = 0;
    let done = false;
    const finish = (value: boolean): void => {
      if (done) return;
      done = true;
      window.clearTimeout(timer);
      document.removeEventListener('keydown', onKey, true);
      host.remove();
      resolve(value);
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') finish(false);
    };
    timer = window.setTimeout(() => finish(false), 30_000);
    agreeBtn.addEventListener('click', () => finish(true));
    cancelBtn.addEventListener('click', () => finish(false));
    card.addEventListener('click', (event) => event.stopPropagation());
    document.addEventListener('keydown', onKey, true);
    host.addEventListener('click', () => finish(false));
    document.documentElement.appendChild(host);
  });
}
