/**
 * X / Twitter 视频：网页播放器走 HLS + MSE（`<video>` 是 blob:，嗅探到的只有分片），
 * 所以改从推文的公开 syndication 接口取 `video_info.variants` 里的直链 MP4，并带出各档清晰度。
 * 接口不带登录态：受保护账号、需登录才能看的推文取不到，按「无法获取」处理。
 */
import { errorText, type FrameScan, type VideoCandidate, type VideoVariant, type XVideoSpot } from './video';

const SYNDICATION_ENDPOINT = 'https://cdn.syndication.twimg.com/tweet-result';
const CACHE_KEY_PREFIX = 'Fullfold.xVideo.';
const TITLE_TEXT_MAX = 40;

/** 取不到 X 视频直链时给用户看的原因（弹窗与右键菜单共用） */
export const X_UNAVAILABLE_REASON = '推文需要登录才能查看、已删除，或接口暂时不可用';

export interface XTweetVideo {
  /** 媒体 ID（variant 地址里 `_video/<id>/` 的那段）；GIF 没有，为空串 */
  mediaId: string;
  poster: string;
  /** 秒，未知为 0 */
  duration: number;
  /** 直链 MP4，清晰度从高到低 */
  variants: VideoVariant[];
}

export type XTweetFailure = 'unavailable' | 'http' | 'network' | 'invalid';

export type XTweetVideos =
  | { ok: true; tweetId: string; author: string; text: string; videos: XTweetVideo[] }
  | { ok: false; tweetId: string; reason: XTweetFailure; message: string };

export type FetchTweetVideos = (tweetId: string) => Promise<XTweetVideos>;

function hostOf(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return '';
  }
}

export function isXPage(url: string): boolean {
  const host = hostOf(url);
  return host === 'x.com' || host === 'twitter.com' || host.endsWith('.x.com') || host.endsWith('.twitter.com');
}

/** X 的视频 CDN：这里嗅探到的都是 HLS 清单或分片，不能当成可直接保存的地址 */
export function isXVideoCdn(url: string): boolean {
  return hostOf(url) === 'video.twimg.com';
}

/** 推文详情页地址里的推文 ID；不是详情页返回空串 */
export function tweetIdFromUrl(url: string): string {
  // isXPage 为真说明地址已能被 URL 解析，这里不会抛
  if (!isXPage(url)) return '';
  return /\/status(?:es)?\/(\d+)/.exec(new URL(url).pathname)?.[1] ?? '';
}

/** 与 X 嵌入组件相同的算法：`(id / 1e15 * π)` 转 36 进制后去掉 `0` 和 `.` */
export function syndicationToken(tweetId: string): string {
  return ((Number(tweetId) / 1e15) * Math.PI).toString(36).replace(/(0+|\.)/g, '');
}

export function syndicationUrl(tweetId: string): string {
  const params = new URLSearchParams({ id: tweetId, token: syndicationToken(tweetId), lang: 'en' });
  return `${SYNDICATION_ENDPOINT}?${params.toString()}`;
}

/** 从视频或封面地址里取媒体 ID：`…/ext_tw_video/<id>/…`、`…/amplify_video_thumb/<id>/…` */
export function mediaIdFromUrl(url: string): string {
  return /_video(?:_thumb)?\/(\d+)\//.exec(url)?.[1] ?? '';
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : null;
}

function asString(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function parseVariant(raw: unknown): VideoVariant | null {
  const variant = asRecord(raw);
  const url = asString(variant?.url);
  const isMp4 = asString(variant?.content_type).toLowerCase() === 'video/mp4';
  if (!variant || !url || !isMp4) return null;
  // 分辨率只出现在地址里，如 `/vid/1280x720/` 或 `/vid/avc1/1280x720/`
  const size = /\/(\d+)x(\d+)\//.exec(url);
  const bitrate = typeof variant.bitrate === 'number' && variant.bitrate > 0 ? variant.bitrate : 0;
  return { url, width: size ? Number(size[1]) : 0, height: size ? Number(size[2]) : 0, bitrate };
}

/** 清晰度从高到低：先比像素数，再比码率 */
function byQualityDesc(a: VideoVariant, b: VideoVariant): number {
  const pixels = b.width * b.height - a.width * a.height;
  return pixels !== 0 ? pixels : b.bitrate - a.bitrate;
}

function parseMedia(raw: unknown): XTweetVideo | null {
  const media = asRecord(raw);
  const info = asRecord(media?.video_info);
  if (!media || !info || !Array.isArray(info.variants)) return null;
  const variants = info.variants
    .map(parseVariant)
    .filter((variant): variant is VideoVariant => variant !== null)
    .sort(byQualityDesc);
  if (variants.length === 0) return null;
  const poster = asString(media.media_url_https);
  const millis = typeof info.duration_millis === 'number' ? info.duration_millis : 0;
  return {
    mediaId: mediaIdFromUrl(variants[0]!.url) || mediaIdFromUrl(poster),
    poster,
    duration: millis > 0 ? Math.round(millis / 1000) : 0,
    variants,
  };
}

function mediaVideos(tweet: Record<string, unknown> | null): XTweetVideo[] {
  const details = tweet?.mediaDetails;
  if (!Array.isArray(details)) return [];
  return details.map(parseMedia).filter((video): video is XTweetVideo => video !== null);
}

function tweetUnavailable(tweetId: string): XTweetVideos {
  return { ok: false, tweetId, reason: 'unavailable', message: '推文不可用（已删除、受保护或需要登录）' };
}

/** 解析 syndication 接口的返回；引用推文里的视频一并带出 */
export function parseTweetResult(tweetId: string, json: unknown): XTweetVideos {
  const tweet = asRecord(json);
  const isTweet = tweet !== null && tweet.__typename === 'Tweet';
  if (!isTweet) return tweetUnavailable(tweetId);
  const videos = [...mediaVideos(tweet), ...mediaVideos(asRecord(tweet.quoted_tweet))];
  const author = asString(asRecord(tweet.user)?.screen_name);
  return { ok: true, tweetId, author, text: asString(tweet.text), videos };
}

export async function fetchTweetVideos(
  tweetId: string,
  fetchImpl?: typeof fetch,
): Promise<XTweetVideos> {
  let response: Response;
  const impl = fetchImpl ?? ((input: RequestInfo | URL, init?: RequestInit) => globalThis.fetch(input, init));
  try {
    response = await impl(syndicationUrl(tweetId), { credentials: 'omit' });
  } catch (error) {
    return { ok: false, tweetId, reason: 'network', message: errorText(error) };
  }
  if (response.status === 404) return tweetUnavailable(tweetId);
  if (!response.ok) return { ok: false, tweetId, reason: 'http', message: `HTTP ${response.status}` };
  try {
    return parseTweetResult(tweetId, await response.json());
  } catch {
    return { ok: false, tweetId, reason: 'invalid', message: '接口返回的不是 JSON' };
  }
}

function sessionStore(): chrome.storage.StorageArea | null {
  return typeof chrome !== 'undefined' && chrome.storage?.session ? chrome.storage.session : null;
}

/** 成功的结果按推文 ID 缓存在 chrome.storage.session，重扫和重开弹窗不重复请求 */
export async function fetchTweetVideosCached(tweetId: string): Promise<XTweetVideos> {
  const store = sessionStore();
  const key = `${CACHE_KEY_PREFIX}${tweetId}`;
  if (store) {
    const stored: Record<string, unknown> = await store.get(key).catch(() => ({}));
    const cached = asRecord(stored[key]);
    if (cached?.ok === true && Array.isArray(cached.videos)) return cached as unknown as XTweetVideos;
  }
  const result = await fetchTweetVideos(tweetId);
  if (result.ok && store) await store.set({ [key]: result }).catch(() => {});
  return result;
}

/** 推文里与页面上这个视频位对应的视频：按封面的媒体 ID 配；配不上且推文只有一个视频时就是它 */
export function matchSpotVideos(videos: XTweetVideo[], spot: XVideoSpot): XTweetVideo[] {
  const mediaId = mediaIdFromUrl(spot.poster);
  const byId = mediaId ? videos.filter((video) => video.mediaId === mediaId) : [];
  if (byId.length > 0) return byId;
  // 页面上没给封面：分不清是哪一个，把这条推文的视频都列出来
  const canTell = spot.poster !== '' && videos.length > 1;
  return canTell ? [] : videos;
}

function tweetTitle(author: string, text: string): string {
  // 正文末尾的 t.co 短链是媒体自身的链接，不放进标题
  const body = text.replace(/\s*https:\/\/t\.co\/\w+\s*$/, '').replace(/\s+/g, ' ').trim();
  const clipped = body.length > TITLE_TEXT_MAX ? `${body.slice(0, TITLE_TEXT_MAX)}…` : body;
  const handle = author ? `@${author}` : '';
  return [handle, clipped].filter(Boolean).join('：') || 'X 视频';
}

function tweetUrl(author: string, tweetId: string): string {
  return `https://x.com/${author || 'i'}/status/${tweetId}`;
}

export interface XResolveResult {
  /** 可保存的 X 视频，`url` 是最高清晰度的直链，`variants` 是全部档位 */
  candidates: VideoCandidate[];
  /** 页面上有视频位、但没能取到直链的个数 */
  unavailable: number;
  failures: { tweetId: string; reason: XTweetFailure | 'no_match'; message: string }[];
}

/** 把页面上的 X 视频位解析成可保存的候选；同一个视频只出现一次 */
export async function resolveXSpots(spots: XVideoSpot[], fetchTweet: FetchTweetVideos): Promise<XResolveResult> {
  const result: XResolveResult = { candidates: [], unavailable: 0, failures: [] };
  const tweets = new Map<string, Promise<XTweetVideos>>();
  const byUrl = new Map<string, VideoCandidate>();
  const fail = (failure: XResolveResult['failures'][number]): void => {
    result.unavailable += 1;
    result.failures.push(failure);
  };

  for (const spot of spots) {
    if (!tweets.has(spot.tweetId)) tweets.set(spot.tweetId, fetchTweet(spot.tweetId));
    const tweet = await tweets.get(spot.tweetId)!;
    if (!tweet.ok) {
      fail({ tweetId: spot.tweetId, reason: tweet.reason, message: tweet.message });
      continue;
    }
    const matched = matchSpotVideos(tweet.videos, spot);
    if (matched.length === 0) {
      fail({ tweetId: spot.tweetId, reason: 'no_match', message: '推文数据里没有对应的视频' });
      continue;
    }
    // 只有认得出是哪一个视频时才记 blob: 地址，免得正文占位配到同一推文的另一个视频
    const knowsWhichVideo = spot.src !== '' && matched.length === 1;
    for (const video of matched) {
      const best = video.variants[0]!;
      const existing = byUrl.get(best.url);
      if (existing) {
        const isNewBlob = knowsWhichVideo && !existing.blobSrcs?.includes(spot.src);
        if (isNewBlob) existing.blobSrcs = [...(existing.blobSrcs ?? []), spot.src];
        continue;
      }
      const candidate: VideoCandidate = {
        url: best.url,
        poster: video.poster || spot.poster,
        duration: video.duration,
        width: best.width,
        height: best.height,
        sources: ['scan'],
        status: 'ok',
        variants: video.variants,
        title: tweetTitle(tweet.author, tweet.text),
        tweetId: spot.tweetId,
        sourceUrl: tweetUrl(tweet.author, spot.tweetId),
        ...(knowsWhichVideo ? { blobSrcs: [spot.src] } : {}),
      };
      byUrl.set(best.url, candidate);
      result.candidates.push(candidate);
    }
  }
  return result;
}

export function xSpotsOf(frames: FrameScan[]): XVideoSpot[] {
  const spots: XVideoSpot[] = [];
  const seen = new Set<string>();
  for (const frame of frames) {
    for (const spot of frame.xSpots ?? []) {
      const key = `${spot.tweetId}|${spot.poster}`;
      if (seen.has(key)) continue;
      seen.add(key);
      spots.push(spot);
    }
  }
  return spots;
}

/**
 * 保存文章时附带的视频范围：
 * - 与正文 blob: 占位配得上的推文视频（选区里、或正文里实际出现的播放器）一律保留，放回原位置；
 * - 其余推文视频：推文详情页只带这条推文（含它引用的推文）的，信息流等其他 X 页面一个不带——
 *   页面上别的推文的视频不属于这篇文章。
 */
export function scopeXCandidatesToPage<T extends { candidates: VideoCandidate[] }>(
  merged: T,
  pageUrl: string,
  slots: ReadonlyArray<{ src: string }> = [],
): T {
  if (!isXPage(pageUrl)) return merged;
  const pageTweetId = tweetIdFromUrl(pageUrl);
  const slotSrcs = new Set(slots.map((slot) => slot.src).filter(Boolean));
  const candidates = merged.candidates.filter((c) => {
    if (!c.tweetId) return true;
    const placedInArticle = c.blobSrcs?.some((src) => slotSrcs.has(src)) ?? false;
    if (placedInArticle) return true;
    return c.tweetId === pageTweetId;
  });
  return { ...merged, candidates };
}

/** 清晰度下拉里的一项，如 `1280×720 · 2176 kbps · 约 8.2 MB` */
export function variantLabel(variant: VideoVariant, duration: number, formatBytes: (bytes: number) => string): string {
  const hasSize = variant.width > 0 && variant.height > 0;
  const kbps = Math.round(variant.bitrate / 1000);
  const canEstimate = variant.bitrate > 0 && duration > 0;
  const bits = [
    hasSize ? `${variant.width}×${variant.height}` : '',
    kbps > 0 ? `${kbps} kbps` : '',
    canEstimate ? `约 ${formatBytes(Math.round((variant.bitrate * duration) / 8))}` : '',
  ].filter(Boolean);
  return bits.join(' · ') || '默认清晰度';
}
