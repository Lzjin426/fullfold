/**
 * 视频拖拽识别：只认拖拽源明确指向的单个视频，绝不按全页最大/第一个视频兜底。
 *
 * - 拖拽目标是 <video> 本身，或已识别播放器容器内的封面/画面；
 * - 视频归属容器内必须只有单个视频单元；
 * - 多视频页面只有在拖拽目标所在卡片能解析出唯一的单条详情页地址时才允许；
 * - 无法唯一确认时返回 `unique: false`，由接收区明确提示且不提交任何请求；
 * - 封面只取同一播放器/视频自身的 poster 或封面图，不取页面级 og:image。
 */

export interface VideoDragInfo {
  kind: 'video';
  /** 提交给桌面端的来源页地址；多视频页必须是该视频所属条目的规范详情页。 */
  pageUrl: string;
  title: string;
  mediaUrl?: string;
  poster?: string;
  /** 接收区拖影/悬停图标用的缩略图（可空）。 */
  thumbUrl: string;
  width?: number;
  height?: number;
  unique: boolean;
  reason?: string;
  /** 在途去重键（与接收区状态机里的 url 对应）。 */
  key: string;
}

const HTTP_URL = /^https?:\/\//i;

const PLAYER_ROOT_SELECTOR = [
  '[data-testid="videoPlayer"]',
  '[data-testid="videoComponent"]',
  '[data-testid="video-player"]',
  '[aria-label*="Embedded video" i]',
  '[aria-label*="嵌入的视频"]',
  '[class*="videoPlayer"]',
  '[class*="video-player"]',
  '[class*="video_player"]',
  '[class*="player-container"]',
  '[class*="playerContainer"]',
  '.player-container',
  '.xg-video-container',
  '.bpx-player-container',
  '.vjs-player',
  '[data-video-player]',
].join(',');

const SEMANTIC_SCOPE_SELECTOR = [
  'article',
  '[data-testid="tweet"]',
  '[role="article"]',
  'figure',
  'li',
].join(',');

function isHttpUrl(value: unknown): value is string {
  return typeof value === 'string' && HTTP_URL.test(value.trim());
}

function cleanUrl(value: string | null | undefined, base?: string): string | undefined {
  if (!value) return undefined;
  const raw = value.trim();
  if (!raw) return undefined;
  try {
    const resolved = base ? new URL(raw, base) : new URL(raw);
    if (resolved.protocol !== 'http:' && resolved.protocol !== 'https:') return undefined;
    return resolved.href;
  } catch {
    return isHttpUrl(raw) ? raw : undefined;
  }
}

/** 已知站点的单条详情页规范地址；用于多视频页区分来源与去重身份。 */
export function canonicalDetailUrl(raw: string, base: string = location.href): string | null {
  let url: URL;
  try {
    url = new URL(raw, base);
  } catch {
    return null;
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
  const host = url.hostname.toLowerCase();
  const path = url.pathname;
  const x = path.match(/^\/([^/]+)\/status\/(\d+)(?:\/|$)/i);
  if ((host === 'x.com' || host.endsWith('.x.com') || host === 'twitter.com' || host.endsWith('.twitter.com')) && x) {
    return `https://${host.replace(/^mobile\./i, '')}${path.slice(0, x[0].length).replace(/\/$/, '')}`;
  }
  if ((host === 'weibo.com' || host.endsWith('.weibo.com') || host === 'weibo.cn' || host.endsWith('.weibo.cn'))) {
    const detail = path.match(/^\/(?:detail|status)\/([A-Za-z0-9]+)/i);
    if (detail) return `https://${host}${detail[0]}`;
  }
  if (host === 'xiaohongshu.com' || host.endsWith('.xiaohongshu.com')) {
    const note = path.match(/^\/(?:explore|discovery\/item)\/([A-Za-z0-9]+)/i);
    if (note) return `https://${host}${note[0]}`;
  }
  if (host === 'bilibili.com' || host.endsWith('.bilibili.com')) {
    const video = path.match(/^\/video\/(?:BV[0-9A-Za-z]+|av\d+)/i);
    if (video) return `https://${host}${video[0]}`;
  }
  if (host === 'youtube.com' || host.endsWith('.youtube.com') || host === 'youtu.be') {
    if (path === '/watch' && url.searchParams.get('v')) {
      return `https://${host}/watch?v=${url.searchParams.get('v')}`;
    }
    const short = path.match(/^\/(?:shorts|live)\/([\w-]+)/i);
    if (short) return `https://${host}/shorts/${short[1]}`;
    if (host === 'youtu.be' && path.length > 1) return `https://${host}${path}`;
  }
  return null;
}

function semanticScope(el: Element | null): Element | null {
  return el?.closest(SEMANTIC_SCOPE_SELECTOR) ?? null;
}

function topLevelPlayerRoots(scope: ParentNode): Element[] {
  const all = Array.from(scope.querySelectorAll(PLAYER_ROOT_SELECTOR));
  return all.filter((root) => {
    let parent = root.parentElement;
    while (parent) {
      if (parent.matches(PLAYER_ROOT_SELECTOR)) return false;
      parent = parent.parentElement;
    }
    return true;
  });
}

/** 统计容器里的独立视频单元（<video> 归入其播放器根；尚无 <video> 的播放器根也算一个）。 */
function collectUnits(scope: ParentNode): Element[] {
  const units = new Set<Element>();
  for (const video of Array.from(scope.querySelectorAll('video'))) {
    const root = video.closest(PLAYER_ROOT_SELECTOR);
    units.add(root && scope.contains(root) ? root : video);
  }
  for (const root of topLevelPlayerRoots(scope)) {
    if (root.querySelector('video')) continue;
    if (root.querySelector('img, canvas, [role="button"], [data-testid*="poster" i]')) units.add(root);
  }
  return Array.from(units);
}

function playerRootOf(el: Element | null): Element | null {
  return el ? el.closest(PLAYER_ROOT_SELECTOR) : null;
}

const QUOTE_HINT_SELECTOR =
  '[data-testid="quoteTweet"], [data-testid*="quote" i], [id*="-quote" i], [aria-labelledby*="-quote" i], [class*="quoteTweet"], [class*="quote-tweet"]';

/**
 * 新版 X 引用推常常只是主帖内的 `[role="link"]`（没有 quote id/class）：
 * 以「含另一作者头像/作者区 + 状态链接或媒体」且不包住主帖作者区来识别。
 */
function looksLikeQuoteContainer(el: Element, scope: Element | null): boolean {
  const hasAuthor =
    Boolean(el.querySelector('[data-testid="User-Name"], [id$="-author"]')) ||
    Boolean(el.querySelector('img[src*="/profile_images/"], img[data-src*="/profile_images/"]')) ||
    Array.from(el.querySelectorAll('[style]')).some((node) =>
      /url\([^)]*\/profile_images\//i.test(node.getAttribute('style') ?? ''),
    );
  if (!hasAuthor) return false;
  const hasBody = Boolean(
    el.querySelector(
      'a[href*="/status/"], [data-testid="tweetText"], [id$="-text"], video, ' +
        '[data-testid="videoPlayer"], [data-testid="videoComponent"], [aria-label*="Embedded video" i], ' +
        'img[src*="/media/"], img[data-src*="/media/"], img[src*="card_img"], img[data-src*="card_img"]',
    ),
  );
  if (!hasBody) return false;
  if (scope) {
    const mainAuthor =
      Array.from(scope.querySelectorAll('[data-testid="User-Name"], [id$="-author"]')).find((node) => {
        const quoteMark = node.closest(
          '[data-testid="quoteTweet"], [data-testid*="quote" i], [role="link"], [id*="-quote" i], [aria-labelledby*="-quote" i]',
        );
        return !quoteMark || quoteMark === scope;
      }) ?? null;
    if (mainAuthor && el.contains(mainAuthor)) return false;
  }
  return true;
}

/** 返回 el 所在引用推容器（新版 role="link" 引用、旧版 testid/属性提示）；不在引用内返回 null。 */
function quoteTweetRootOf(el: Element): Element | null {
  const hinted = el.closest(QUOTE_HINT_SELECTOR);
  if (hinted) return hinted;
  const scope = semanticScope(el);
  let node: Element | null = el;
  let candidate: Element | null = null;
  while (node && (!scope || node !== scope)) {
    if (node.matches('[role="link"], [role="article"]') && looksLikeQuoteContainer(node, scope)) {
      candidate = node;
    }
    node = node.parentElement;
  }
  return candidate;
}

function isInsideQuoteTweet(el: Element): boolean {
  return quoteTweetRootOf(el) !== null;
}

/**
 * 从拖拽目标所在卡片解析唯一详情页地址；多视频页缺它就无法区分单条来源。
 * 只认可信站点详情链接，避免把普通链接误当来源页。
 */
function resolveTargetDetailUrl(
  target: Element,
  searchRoot: Element,
  allowQuoteRoot: Element | null = null,
): string | null {
  const candidates = new Set<string>();
  const roots: Element[] = allowQuoteRoot ? [allowQuoteRoot] : [searchRoot];
  if (!allowQuoteRoot) {
    const scope = semanticScope(target) ?? semanticScope(searchRoot);
    if (scope && scope !== searchRoot) roots.push(scope);
    const player = playerRootOf(target) ?? playerRootOf(searchRoot);
    if (player && !roots.includes(player)) roots.push(player);
  }
  for (const root of roots) {
    for (const anchor of Array.from(root.querySelectorAll('a[href]'))) {
      // 主帖解析来源时跳过引用推内的链接；拖拽目标本身在引用推里时只允许引用容器内链接。
      if (isInsideQuoteTweet(anchor) && !(allowQuoteRoot && allowQuoteRoot.contains(anchor))) continue;
      // 嵌套 article 里的链接属于另一条内容，不拿来当本条来源。
      const nested = anchor.closest(SEMANTIC_SCOPE_SELECTOR);
      if (nested && nested !== root && root.contains(nested) && root.matches(SEMANTIC_SCOPE_SELECTOR)) continue;
      const href = anchor.getAttribute('href') ?? '';
      const canonical = canonicalDetailUrl(href, location.href);
      if (canonical) candidates.add(canonical);
    }
    if (candidates.size > 0) break;
  }
  if (candidates.size === 1) return Array.from(candidates)[0]!;
  return null;
}

function resolvePoster(
  video: HTMLVideoElement | null,
  playerRoot: Element | null,
): { poster?: string; thumbUrl: string } {
  let poster: string | undefined;
  if (video) {
    poster = cleanUrl(video.getAttribute('poster'), location.href) ?? cleanUrl(video.poster, location.href);
  }
  let thumb = poster ?? '';
  if (!poster && playerRoot) {
    const img = playerRoot.querySelector('img');
    if (img) {
      const src = cleanUrl(img.currentSrc || img.getAttribute('src') || img.getAttribute('data-src'), location.href);
      if (src) {
        poster = src;
        thumb = src;
      }
    }
  }
  if (!thumb && playerRoot) {
    const img = playerRoot.querySelector('img');
    const src = img ? cleanUrl(img.currentSrc || img.getAttribute('src'), location.href) : undefined;
    if (src) thumb = src;
  }
  return { poster, thumbUrl: thumb };
}

function resolveMediaUrl(video: HTMLVideoElement | null): string | undefined {
  if (!video) return undefined;
  const current = video.currentSrc || video.getAttribute('src') || '';
  return cleanUrl(current, location.href);
}

/**
 * 从 dragstart 的 event.target 解析拖拽的视频。
 * 返回 null 表示这不是视频拖拽（普通图片/文字/链接保持原行为）。
 */
export function extractVideoDrag(target: EventTarget | null): VideoDragInfo | null {
  const el = target instanceof Element ? target : null;
  if (!el) return null;

  const directVideo = el instanceof HTMLVideoElement ? el : (el.closest('video') as HTMLVideoElement | null);
  const rootCandidate = playerRootOf(el) ?? playerRootOf(directVideo);
  if (!directVideo && !rootCandidate) return null;

  let video: HTMLVideoElement | null = directVideo;
  if (!video && rootCandidate) {
    const videos = Array.from(rootCandidate.querySelectorAll('video'));
    if (videos.length === 1) video = videos[0] as HTMLVideoElement;
    if (videos.length > 1) {
      return {
        kind: 'video',
        pageUrl: location.href,
        title: document.title || '',
        thumbUrl: '',
        unique: false,
        reason: '无法唯一确认这条视频，未保存',
        key: `ambiguous:${location.href}`,
      };
    }
    // 播放器根里没有 <video> 也没有封面图时，不是可确认的视频表面，按普通拖拽处理。
    if (!rootCandidate.querySelector('img, canvas, video, [role="button"], [data-testid*="poster" i]')) {
      return null;
    }
  }

  const playerRoot = video ? (video.closest(PLAYER_ROOT_SELECTOR) ?? rootCandidate) : rootCandidate;
  const anchor = video ?? playerRoot ?? el;

  const quoteRoot = quoteTweetRootOf(anchor);
  const baseScope = semanticScope(anchor) ?? playerRoot ?? video?.parentElement ?? el;
  const scope = quoteRoot ?? baseScope;
  // 同一主帖 article 里可能同时含主视频和引用推视频：解析主帖视频时忽略引用容器里的单元，
  // 解析引用内视频时只保留该引用容器自己的单元。
  const scopeUnits = collectUnits(scope).filter((unit) => {
    const unitQuote = quoteTweetRootOf(unit);
    return !unitQuote || unitQuote === quoteRoot;
  });
  if (scopeUnits.length > 1) {
    return {
      kind: 'video',
      pageUrl: location.href,
      title: document.title || '',
      thumbUrl: '',
      unique: false,
      reason: '同一区域有多条视频，无法唯一确认，未保存',
      key: `ambiguous:${location.href}`,
    };
  }

  const docUnits = collectUnits(document);
  let pageUrl: string;
  if (docUnits.length <= 1) {
    pageUrl =
      resolveTargetDetailUrl(anchor, scope, quoteRoot) ??
      (quoteRoot ? location.href : cleanUrl(location.href) ?? location.href);
  } else {
    // 多视频页：必须能从拖拽目标所在卡片拿到唯一的单条详情页地址。
    const cardRoot = quoteRoot ?? semanticScope(anchor) ?? scope;
    const detail = resolveTargetDetailUrl(anchor, cardRoot, quoteRoot);
    if (!detail) {
      return {
        kind: 'video',
        pageUrl: location.href,
        title: document.title || '',
        thumbUrl: '',
        unique: false,
        reason: '页面有多条视频，无法唯一确认来源，未保存',
        key: `ambiguous:${location.href}`,
      };
    }
    pageUrl = detail;
  }

  const { poster, thumbUrl } = resolvePoster(video, playerRoot);
  const mediaUrl = resolveMediaUrl(video);
  const rect = video?.getBoundingClientRect();
  const width = Math.round(video?.videoWidth || rect?.width || 0) || undefined;
  const height = Math.round(video?.videoHeight || rect?.height || 0) || undefined;
  const title = (document.title || '').trim();
  const keyParts = [pageUrl, mediaUrl ?? poster ?? ''];
  return {
    kind: 'video',
    pageUrl,
    title,
    ...(mediaUrl ? { mediaUrl } : {}),
    ...(poster ? { poster } : {}),
    thumbUrl,
    ...(width ? { width } : {}),
    ...(height ? { height } : {}),
    unique: true,
    key: keyParts.join('|'),
  };
}

/** 供拖拽前临时打开视频可拖性：只在视频画面区域启用，避开原生控制条。 */
export function videoForDragSurface(target: EventTarget | null, clientY?: number): HTMLVideoElement | null {
  const el = target instanceof Element ? target : null;
  if (!el) return null;
  const video = el instanceof HTMLVideoElement ? el : (el.closest('video') as HTMLVideoElement | null);
  if (!video) return null;
  if (video.controls && typeof clientY === 'number') {
    const rect = video.getBoundingClientRect();
    // 原生 controls 位于底部约 48px；点进度条、音量、全屏等不改 draggable，保留原有交互。
    if (rect.height > 0 && clientY >= rect.bottom - 48) return null;
  }
  if (el instanceof HTMLVideoElement) return video;
  return null;
}
