/**
 * 原图地址解析（纯函数，供 popup / background / content script 共用）。
 *
 * 合并三类来源：
 * 1. 页面元素上的候选：`picture > source[srcset]`、`img[srcset]`、懒加载属性、`currentSrc/src`；
 * 2. 站点原图规则：微信公众号、X、小红书、微博、B 站、Unsplash（`upgradeImageUrl` 等）；
 * 3. 绝对化与清理：协议相对地址补 https、去掉锚点。
 *
 * 这里不触碰 DOM，也不依赖 chrome API，便于单测与跨上下文复用。
 */
import { upgradeImageUrl } from './imageFetch';

/** X 的图片媒体主机；`video.twimg.com` 也在这里用于其它模块判断。 */
export const X_MEDIA_HOSTS = new Set(['pbs.twimg.com', 'video.twimg.com']);

/** 页面图片懒加载属性优先级（与 collect.ts 内联表保持同一顺序）。 */
export const LAZY_IMAGE_ATTRS = [
  'data-src',
  'data-actualsrc',
  'data-original',
  'data-lazy-src',
  'data-url',
  'data-echo',
  'data-lazyload',
  'data-original-src',
  'data-full-src',
  'data-hi-res-src',
] as const;

/** X 配图统一升级成原图（`name=orig`）。 */
export function upgradeXImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const url = new URL(normalized);
    const upgradable = url.pathname.startsWith('/media/') || url.pathname.startsWith('/card_img/');
    if (!X_MEDIA_HOSTS.has(url.hostname) || !upgradable) return raw;
    if (url.searchParams.get('name') === 'orig') return raw;
    url.searchParams.set('name', 'orig');
    return url.href;
  } catch {
    return raw;
  }
}

/** 微博图床尺寸段：命中这些 token 时替换为 `orj` 原图。 */
const WEIBO_SIZE_TOKEN_RE =
  /^(?:thumb(?:nail)?|square|small|bmiddle|mw\d{2,4}|orj\d{2,4}|waps?\d{3}|crop\.[\d.]+(?:\.\d+)?)$/i;

/**
 * 微博图床升级：`/thumbnail/` `/orj360/` `/mw690/` 等尺寸段统一换成 `/orj/` 原图；
 * `large` / `original` 本身就是原图，保持不动。
 */
export function upgradeWeiboImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    if (!/(^|\.)sinaimg\.cn$/i.test(u.hostname)) return u.href;
    u.protocol = 'https:';
    const parts = u.pathname.split('/');
    if (parts.length >= 3) {
      const size = parts[1] ?? '';
      if (size && WEIBO_SIZE_TOKEN_RE.test(size)) parts[1] = 'orj';
      u.pathname = parts.join('/');
    }
    return u.href;
  } catch {
    return raw;
  }
}

/** 小红书图床升级：保留 WB_DFT 签名路径，只清洗明确的水印参数。 */
export function upgradeXiaohongshuImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    u.protocol = 'https:';
    if (/imageView2|watermark|(?:^|[?&])wm=/i.test(u.href)) {
      u.search = '';
    }
    return u.href;
  } catch {
    return raw;
  }
}

/** 把任意页面读到的图片地址升级成能拿到的最佳原图地址。 */
export function resolveOriginalImageUrl(rawUrl: string, baseUrl = ''): string {
  const trimmed = rawUrl.trim();
  if (!trimmed) return '';
  if (/^(data|blob|javascript|about):/i.test(trimmed)) return '';
  let absolute = trimmed;
  if (!/^https?:/i.test(trimmed)) {
    try {
      absolute = new URL(trimmed, baseUrl || undefined).href;
    } catch {
      return '';
    }
  }
  const baseUpgraded = upgradeImageUrl(absolute);
  const xUpgraded = upgradeXImageUrl(baseUpgraded);
  const weiboUpgraded = upgradeWeiboImageUrl(xUpgraded);
  let finalUrl = upgradeXiaohongshuImageUrl(weiboUpgraded);
  try {
    const url = new URL(finalUrl);
    url.hash = '';
    finalUrl = url.href;
  } catch {
    // 保持原样
  }
  return finalUrl;
}

export interface SrcsetPick {
  url: string;
  /** 宽度描述符优先用 w；没有 w 时用 x；都没有为 0。 */
  score: number;
  unit: 'w' | 'x' | 'none';
}

/** 从 `srcset` 字符串里挑出分辨率最高的候选。 */
export function largestFromSrcset(
  srcset: string | null | undefined,
  baseUrl = '',
): SrcsetPick | null {
  if (!srcset) return null;
  const candidates: Array<{ url: string; w: number; x: number }> = [];
  for (const part of srcset.split(',')) {
    const bits = part.trim().split(/\s+/);
    if (!bits[0]) continue;
    let url = bits[0];
    if (!/^https?:/i.test(url) && !/^(data|blob):/i.test(url)) {
      try {
        url = new URL(url, baseUrl || undefined).href;
      } catch {
        continue;
      }
    }
    if (!/^https?:/i.test(url)) continue;
    const descriptor = bits[1] || '';
    if (/^\d+w$/i.test(descriptor)) {
      candidates.push({ url, w: parseFloat(descriptor), x: 0 });
    } else if (/^\d+(?:\.\d+)?x$/i.test(descriptor)) {
      candidates.push({ url, w: 0, x: parseFloat(descriptor) });
    } else {
      candidates.push({ url, w: 0, x: 0 });
    }
  }
  if (candidates.length === 0) return null;
  const withWidth = candidates.filter((c) => c.w > 0);
  const withDensity = candidates.filter((c) => c.x > 0);
  const pool = withWidth.length > 0 ? withWidth : withDensity.length > 0 ? withDensity : candidates;
  const unit: SrcsetPick['unit'] =
    withWidth.length > 0 ? 'w' : withDensity.length > 0 ? 'x' : 'none';
  let best = pool[0]!;
  for (const cand of pool) {
    const key = unit === 'w' ? 'w' : 'x';
    if (cand[key] > best[key]) best = cand;
  }
  return {
    url: best.url,
    score: unit === 'w' ? best.w : unit === 'x' ? best.x : 0,
    unit,
  };
}

export interface ImageCandidateInput {
  baseUrl?: string;
  currentSrc?: string;
  src?: string | null;
  srcset?: string | null;
  pictureSrcsets?: Array<string | null | undefined>;
  /** 按 LAZY_IMAGE_ATTRS 顺序读取到的非空懒加载属性值。 */
  lazySources?: Array<string | null | undefined>;
  /** 可选的站点精准候选（如站点适配器给出的原图）。 */
  preferred?: string | null;
}

/**
 * 从元素读到的候选里挑一张最可能的高清原图：
 * preferred > picture/srcset 最大候选 > 懒加载原图 > currentSrc/src。
 */
export function chooseOriginalImageUrl(input: ImageCandidateInput): string {
  const baseUrl = input.baseUrl ?? '';
  if (input.preferred) {
    const resolved = resolveOriginalImageUrl(input.preferred, baseUrl);
    if (resolved) return resolved;
  }
  const candidates: SrcsetPick[] = [];
  for (const srcset of input.pictureSrcsets ?? []) {
    const pick = largestFromSrcset(srcset, baseUrl);
    if (pick) candidates.push(pick);
  }
  const own = largestFromSrcset(input.srcset, baseUrl);
  if (own) candidates.push(own);
  if (candidates.length > 0) {
    let best = candidates[0]!;
    for (const cand of candidates) {
      if (cand.unit === best.unit ? cand.score > best.score : cand.unit === 'w') best = cand;
    }
    const resolved = resolveOriginalImageUrl(best.url, baseUrl);
    if (resolved) return resolved;
  }
  for (const lazy of input.lazySources ?? []) {
    if (!lazy) continue;
    const resolved = resolveOriginalImageUrl(lazy, baseUrl);
    if (resolved) return resolved;
  }
  const direct = input.currentSrc || input.src || '';
  if (direct) {
    const resolved = resolveOriginalImageUrl(direct, baseUrl);
    if (resolved) return resolved;
  }
  return '';
}
