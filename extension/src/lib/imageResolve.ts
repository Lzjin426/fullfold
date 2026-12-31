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

/** 小红书真实图床域名（含子域）；其它站点绝不套用小红书去水印规则。 */
export function isXiaohongshuImageHost(host: string): boolean {
  const value = host.toLowerCase();
  return (
    value === 'xhscdn.com' ||
    value.endsWith('.xhscdn.com') ||
    value === 'xiaohongshu.com' ||
    value.endsWith('.xiaohongshu.com')
  );
}

/**
 * 小红书图床升级：保留 WB_DFT 签名路径，只清洗明确的水印/缩略图处理参数；
 * 其它查询参数（如签名/防盗链参数）原样保留；非小红书域名原样返回。
 */
export function upgradeXiaohongshuImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    if (!isXiaohongshuImageHost(u.hostname)) return raw;
    u.protocol = 'https:';
    if (u.search) {
      const kept: string[] = [];
      for (const part of u.search.slice(1).split('&')) {
        const lower = part.toLowerCase();
        const key = lower.split('=', 1)[0] ?? '';
        // imageView2 与 watermark/wm 是已确认的水印/缩放参数，整段剥离。
        if (key === 'imageview2' || key === 'watermark' || key === 'wm' || lower.startsWith('imageview2/')) continue;
        // imageMogr2：只去掉含缩略/缩放/裁切指令的处理段，保留 auto-orient 等无害处理与签名参数。
        if (
          (key === 'imagemogr2' || lower.startsWith('imagemogr2/')) &&
          /(?:thumbnail|resize|crop)/.test(lower)
        ) {
          continue;
        }
        kept.push(part);
      }
      u.search = kept.length > 0 ? `?${kept.join('&')}` : '';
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

function isSrcsetWhitespace(ch: string): boolean {
  return ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r' || ch === '\f';
}

/**
 * 按 HTML srcset 语法解析候选列表：
 * URL 可包含逗号（如 Cloudinary 的 `c_fill,f_auto,q_auto,w_800`），
 * URL 与可选描述符之间由空白分隔，候选之间由逗号分隔（描述符后的逗号或 URL 结尾逗号）。
 * 绝不简单 `split(',')`，否则会切碎含逗号的真实 URL。
 */
export function parseSrcset(srcset: string | null | undefined, baseUrl = ''): SrcsetPick[] {
  if (!srcset) return [];
  const input = srcset;
  const len = input.length;
  const out: SrcsetPick[] = [];
  let pos = 0;
  while (pos < len) {
    while (pos < len && (isSrcsetWhitespace(input[pos]!) || input[pos] === ',')) pos += 1;
    if (pos >= len) break;

    const urlStart = pos;
    while (pos < len && !isSrcsetWhitespace(input[pos]!)) pos += 1;
    let urlToken = input.slice(urlStart, pos);
    let descriptor = '';

    if (urlToken.endsWith(',')) {
      // 无描述符候选：URL 末尾的逗号属于分隔符。
      urlToken = urlToken.replace(/,+$/, '');
    } else {
      while (pos < len && isSrcsetWhitespace(input[pos]!)) pos += 1;
      if (pos < len && input[pos] !== ',') {
        const descStart = pos;
        let depth = 0;
        while (pos < len) {
          const ch = input[pos]!;
          if (ch === '(') depth += 1;
          else if (ch === ')' && depth > 0) depth -= 1;
          else if (ch === ',' && depth === 0) break;
          pos += 1;
        }
        descriptor = input.slice(descStart, pos).trim();
      }
      if (pos < len && input[pos] === ',') pos += 1;
    }

    if (!urlToken) continue;
    let url = urlToken;
    if (!/^https?:/i.test(url) && !/^(data|blob):/i.test(url)) {
      try {
        url = new URL(url, baseUrl || undefined).href;
      } catch {
        continue;
      }
    }
    if (!/^https?:/i.test(url)) continue;

    let width = 0;
    let density = 0;
    for (const token of descriptor ? descriptor.split(/\s+/) : []) {
      if (/^\d+w$/i.test(token)) width = parseFloat(token);
      else if (/^\d+(?:\.\d+)?x$/i.test(token)) density = parseFloat(token);
    }
    out.push({
      url,
      score: width > 0 ? width : density > 0 ? density : 0,
      unit: width > 0 ? 'w' : density > 0 ? 'x' : 'none',
    });
  }
  return out;
}

/** 从 `srcset` 字符串里挑出分辨率最高的候选。 */
export function largestFromSrcset(
  srcset: string | null | undefined,
  baseUrl = '',
): SrcsetPick | null {
  const candidates = parseSrcset(srcset, baseUrl);
  if (candidates.length === 0) return null;
  const withWidth = candidates.filter((c) => c.unit === 'w' && c.score > 0);
  const withDensity = candidates.filter((c) => c.unit === 'x' && c.score > 0);
  const pool = withWidth.length > 0 ? withWidth : withDensity.length > 0 ? withDensity : candidates;
  const unit: SrcsetPick['unit'] = withWidth.length > 0 ? 'w' : withDensity.length > 0 ? 'x' : 'none';
  let best = pool[0]!;
  for (const cand of pool) {
    if (cand.score > best.score) best = cand;
  }
  return {
    url: best.url,
    score: unit === 'none' ? 0 : best.score,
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

/** 图片直链扩展名（含现代格式）；用于识别「链接包裹图片」里的原图地址。 */
const LINKED_IMAGE_PATH_RE = /\.(?:png|jpe?g|webp|gif|avif|heic|heif|bmp|tiff?|svg|ico)(?:[?#]|$)/i;

/**
 * 链接包裹图片（`<a href="原图"><img src="缩略图"></a>`）的原图候选。
 * MediaWiki 的 `/wiki/File:xxx.jpg` 是文件描述 HTML 页，不当图片直链。
 */
export function linkedOriginalFromHref(
  href: string | null | undefined,
  baseUrl = '',
  currentSrc = '',
  src = '',
): string | null {
  const raw = (href ?? '').trim();
  if (!raw || !LINKED_IMAGE_PATH_RE.test(raw)) return null;
  if (/\/wiki\/File:/i.test(raw)) return null;
  try {
    const base = baseUrl || undefined;
    const url = new URL(raw, base).href;
    if (url === currentSrc) return null;
    if (url === src) return null;
    if (src) {
      try {
        if (new URL(src, base).href === url) return null;
      } catch {
        // 相对地址解析失败时保留链接候选
      }
    }
    return url;
  } catch {
    return null;
  }
}

export function linkedOriginalUrl(img: Element, baseUrl = ''): string | null {
  const anchor = img.closest('a');
  const image = img as HTMLImageElement;
  return linkedOriginalFromHref(
    anchor?.getAttribute('href'),
    baseUrl,
    image.currentSrc || '',
    image.src || img.getAttribute('src') || '',
  );
}

/**
 * 同一元素上按质量从高到低排好的全部候选（首项就是 `chooseOriginalImageUrl` 的结果）：
 * preferred > picture/srcset 最大候选及其余候选 > 懒加载原图 > currentSrc/src。
 * 下载原图失败时按此顺序尝试下一候选，确保四种入口共享同一套原图/降级规则。
 */
export function collectOriginalImageCandidates(input: ImageCandidateInput): string[] {
  const baseUrl = input.baseUrl ?? '';
  const urls: string[] = [];
  const push = (raw: string | null | undefined): void => {
    const value = (raw ?? '').trim();
    if (!value) return;
    const resolved = resolveOriginalImageUrl(value, baseUrl);
    if (resolved && !urls.includes(resolved)) urls.push(resolved);
  };
  if (input.preferred) push(input.preferred);
  const srcsetPicks: SrcsetPick[] = [];
  for (const srcset of input.pictureSrcsets ?? []) {
    srcsetPicks.push(...parseSrcset(srcset, baseUrl));
  }
  srcsetPicks.push(...parseSrcset(input.srcset, baseUrl));
  srcsetPicks.sort((a, b) => {
    if (a.unit === b.unit) return b.score - a.score;
    if (a.unit === 'w') return -1;
    if (b.unit === 'w') return 1;
    if (a.unit === 'x') return -1;
    if (b.unit === 'x') return 1;
    return 0;
  });
  for (const pick of srcsetPicks) push(pick.url);
  for (const lazy of input.lazySources ?? []) push(lazy);
  push(input.currentSrc);
  push(input.src);
  return urls;
}

/**
 * 从元素读到的候选里挑一张最可能的高清原图：
 * preferred > picture/srcset 最大候选 > 懒加载原图 > currentSrc/src。
 */
export function chooseOriginalImageUrl(input: ImageCandidateInput): string {
  return collectOriginalImageCandidates(input)[0] ?? '';
}
