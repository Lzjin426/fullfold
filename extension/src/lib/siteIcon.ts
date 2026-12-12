/**
 * 站点图标采集：把当前页 favIconUrl 转成 64×64 PNG data URL，随文章载荷上传。
 * 任何失败（取不到、解码不动、体积超限）都返回 null，绝不阻断文章保存。
 */

import { blobToDataUrl } from './imageFetch';

const SITE_ICON_SIZE = 64;
const SITE_ICON_FETCH_TIMEOUT_MS = 8_000;
/** 页面可声明任意数量 icon：尝试链去重后最多 5 个候选、总时限 10s，避免拖慢保存。 */
const SITE_ICON_MAX_CANDIDATES = 5;
const SITE_ICON_CHAIN_TIMEOUT_MS = 10_000;
/** 上传图标的上限：base64 data URL 与原始 PNG 都不得超过 256KB。 */
export const SITE_ICON_MAX_BYTES = 256 * 1024;

export interface SiteIconBitmap {
  width: number;
  height: number;
  close?: () => void;
}

/** 图标转换依赖；Node/jsdom 单测通过注入假解码器覆盖完整路径。 */
export interface SiteIconDeps {
  fetch?: typeof fetch;
  decode?: (blob: Blob) => Promise<SiteIconBitmap>;
  encode?: (bitmap: SiteIconBitmap) => Promise<Blob | null>;
  toDataUrl?: (blob: Blob) => Promise<string>;
  now?: () => number;
}

async function defaultDecodeIcon(blob: Blob): Promise<SiteIconBitmap> {
  if (typeof createImageBitmap !== 'function') {
    throw new Error('createImageBitmap unavailable');
  }
  return await createImageBitmap(blob);
}

async function defaultEncodeIcon(bitmap: SiteIconBitmap): Promise<Blob | null> {
  if (typeof OffscreenCanvas !== 'function') return null;
  const canvas = new OffscreenCanvas(SITE_ICON_SIZE, SITE_ICON_SIZE);
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  // 透明底居中缩放：非正方形图标不裁切、不拉伸。
  const scale = Math.min(SITE_ICON_SIZE / bitmap.width, SITE_ICON_SIZE / bitmap.height);
  const width = Math.max(1, Math.round(bitmap.width * scale));
  const height = Math.max(1, Math.round(bitmap.height * scale));
  ctx.clearRect(0, 0, SITE_ICON_SIZE, SITE_ICON_SIZE);
  ctx.drawImage(
    bitmap as unknown as CanvasImageSource,
    Math.floor((SITE_ICON_SIZE - width) / 2),
    Math.floor((SITE_ICON_SIZE - height) / 2),
    width,
    height,
  );
  return await canvas.convertToBlob({ type: 'image/png' });
}

/** 采集站点图标；返回 `data:image/png;base64,...`，失败返回 null。 */
export async function captureSiteIcon(
  favIconUrl: string | null | undefined,
  deps: SiteIconDeps = {},
  credentials: RequestCredentials = 'include',
): Promise<string | null> {
  const url = (favIconUrl ?? '').trim();
  if (!url || !/^(https?:|data:image\/)/i.test(url)) return null;
  const doFetch = deps.fetch ?? (typeof fetch === 'function' ? fetch : null);
  if (!doFetch) return null;
  const decode = deps.decode ?? defaultDecodeIcon;
  const encode = deps.encode ?? defaultEncodeIcon;
  const toDataUrl = deps.toDataUrl ?? blobToDataUrl;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), SITE_ICON_FETCH_TIMEOUT_MS);
  let bitmap: SiteIconBitmap | null = null;
  try {
    const res = await doFetch(url, { credentials, signal: controller.signal });
    if (!res.ok) return null;
    const blob = await res.blob();
    if (blob.size === 0 || blob.size > SITE_ICON_MAX_BYTES) return null;
    bitmap = await decode(blob);
    if (!bitmap || bitmap.width <= 0 || bitmap.height <= 0) return null;
    const png = await encode(bitmap);
    if (!png || png.size === 0 || png.size > SITE_ICON_MAX_BYTES) return null;
    const dataUrl = await toDataUrl(png);
    if (!dataUrl.startsWith('data:image/png;base64,')) return null;
    if (dataUrl.length > SITE_ICON_MAX_BYTES) return null;
    return dataUrl;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
    try {
      bitmap?.close?.();
    } catch {
      // ignore
    }
  }
}

/**
 * 从页面 `<head>` 收集图标候选：优先 apple-touch-icon（尺寸大、缩到 64 最清晰），
 * 其次普通 icon / shortcut icon。只返回 http(s) 绝对地址，顺序即尝试顺序。
 */
export function collectIconCandidates(doc: Document, baseUrl: string): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  const push = (raw: string | null | undefined): void => {
    const value = (raw ?? '').trim();
    if (!value) return;
    try {
      const url = new URL(value, baseUrl);
      if (url.protocol !== 'http:' && url.protocol !== 'https:') return;
      if (seen.has(url.href)) return;
      seen.add(url.href);
      out.push(url.href);
    } catch {
      // 非法 href 直接跳过
    }
  };
  const links = Array.from(doc.querySelectorAll('link[rel]'));
  for (const link of links) {
    if (/(^|\s)apple-touch-icon(-precomposed)?(\s|$)/i.test(link.getAttribute('rel') ?? '')) {
      push(link.getAttribute('href'));
    }
  }
  for (const link of links) {
    if (/(^|\s)(shortcut\s+)?icon(\s|$)/i.test(link.getAttribute('rel') ?? '')) {
      push(link.getAttribute('href'));
    }
  }
  return out;
}

/** 站点根 favicon 兜底：绝大多数站点都会在根路径提供 /favicon.ico。 */
export function defaultSiteIconUrl(pageUrl: string): string | null {
  try {
    const url = new URL(pageUrl);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    return `${url.origin}/favicon.ico`;
  } catch {
    return null;
  }
}

/**
 * 依次尝试候选图标，第一个成功转成 64×64 PNG 的胜出。
 * 典型顺序：页面声明的 icon → 浏览器 favIconUrl → 站点根 /favicon.ico。
 * 页面可控的跨源候选不带 Cookie 请求；同源候选与根兜底保持 include。
 */
export async function captureBestSiteIcon(
  candidates: Array<string | null | undefined>,
  deps: SiteIconDeps = {},
  pageUrl?: string | null,
): Promise<string | null> {
  const now = deps.now ?? Date.now;
  const startedAt = now();
  let pageOrigin: string | null = null;
  try {
    pageOrigin = pageUrl ? new URL(pageUrl).origin : null;
  } catch {
    pageOrigin = null;
  }
  const credentialsFor = (url: string): RequestCredentials => {
    try {
      return pageOrigin !== null && new URL(url).origin === pageOrigin ? 'include' : 'omit';
    } catch {
      return 'omit';
    }
  };
  const seen = new Set<string>();
  let tried = 0;
  for (const raw of candidates) {
    const url = (raw ?? '').trim();
    if (!url || seen.has(url)) continue;
    seen.add(url);
    if (tried >= SITE_ICON_MAX_CANDIDATES) break;
    if (tried > 0 && now() - startedAt >= SITE_ICON_CHAIN_TIMEOUT_MS) break;
    tried += 1;
    const icon = await captureSiteIcon(url, deps, credentialsFor(url));
    if (icon) return icon;
  }
  return null;
}
