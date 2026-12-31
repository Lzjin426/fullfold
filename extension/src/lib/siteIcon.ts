/**
 * 站点图标采集：把当前页 favIconUrl 转成 64×64 PNG data URL，随文章载荷上传。
 * 作者头像复用同一编码器：主头像 192×192、引用头像 96×96。
 * 任何失败（取不到、解码不动、体积超限）都返回 null，绝不阻断文章保存。
 */

import { blobToDataUrl } from './imageFetch';

const SITE_ICON_SIZE = 64;
const SITE_ICON_FETCH_TIMEOUT_MS = 8_000;
/** 页面可声明任意数量 icon：尝试链去重后最多 5 个候选、总时限 10s，避免拖慢保存。 */
const SITE_ICON_MAX_CANDIDATES = 5;
const SITE_ICON_CHAIN_TIMEOUT_MS = 10_000;
/** 上传图标的上限：base64 data URL 与编码后 PNG 都不得超过 256KB。 */
export const SITE_ICON_MAX_BYTES = 256 * 1024;
/** 远程原图下载上限：高清头像/苹果图标缩放到 64/96/192 之前可能超过 256KB，下载阶段允许最大 4MB。 */
const SITE_ICON_MAX_FETCH_BYTES = 4 * 1024 * 1024;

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

export interface IconDrawPlan {
  /** 最终 1:1 或缩小后的绘制尺寸（永远不超过源图像素，不插值放大）。 */
  targetWidth: number;
  targetHeight: number;
  offsetX: number;
  offsetY: number;
  /** 多步折半缩小的中间画布尺寸（从源图向目标逐级减半，不含最终画布）。 */
  intermediate: Array<{ width: number; height: number }>;
}

/**
 * 计算图标/头像绘制计划：保持透明底、居中、不拉伸；源图小于目标时按原像素 1:1
 * 居中到目标画布（不伪造细节），远大于目标时先逐级折半缩小避免单步严重锯齿/发软。
 */
export function planIconDraw(bitmapWidth: number, bitmapHeight: number, size: number): IconDrawPlan {
  const width = Math.max(1, Math.floor(bitmapWidth));
  const height = Math.max(1, Math.floor(bitmapHeight));
  const scale = Math.min(size / width, size / height, 1);
  const targetWidth = Math.max(1, Math.round(width * scale));
  const targetHeight = Math.max(1, Math.round(height * scale));
  const intermediate: Array<{ width: number; height: number }> = [];
  let currentWidth = width;
  let currentHeight = height;
  while (currentWidth > targetWidth * 2 || currentHeight > targetHeight * 2) {
    const nextWidth = Math.max(targetWidth, Math.round(currentWidth / 2));
    const nextHeight = Math.max(targetHeight, Math.round(currentHeight / 2));
    if (nextWidth >= currentWidth && nextHeight >= currentHeight) break;
    intermediate.push({ width: nextWidth, height: nextHeight });
    currentWidth = nextWidth;
    currentHeight = nextHeight;
  }
  return {
    targetWidth,
    targetHeight,
    offsetX: Math.floor((size - targetWidth) / 2),
    offsetY: Math.floor((size - targetHeight) / 2),
    intermediate,
  };
}

/** 把位图高质量编码成目标尺寸 PNG（透明底居中，源图小于目标不放大）。 */
export async function defaultEncodeIcon(bitmap: SiteIconBitmap, size: number): Promise<Blob | null> {
  if (typeof OffscreenCanvas !== 'function') return null;
  const plan = planIconDraw(bitmap.width, bitmap.height, size);
  let source = bitmap as unknown as CanvasImageSource;
  for (const step of plan.intermediate) {
    const stage = new OffscreenCanvas(step.width, step.height);
    const stageCtx = stage.getContext('2d');
    if (!stageCtx) return null;
    stageCtx.imageSmoothingEnabled = true;
    stageCtx.imageSmoothingQuality = 'high';
    stageCtx.clearRect(0, 0, step.width, step.height);
    stageCtx.drawImage(source, 0, 0, step.width, step.height);
    source = stage as unknown as CanvasImageSource;
  }
  const canvas = new OffscreenCanvas(size, size);
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = 'high';
  // 透明底居中缩放：非正方形图标不裁切、不拉伸；小图按原像素居中，不做无意义放大。
  ctx.clearRect(0, 0, size, size);
  ctx.drawImage(source, plan.offsetX, plan.offsetY, plan.targetWidth, plan.targetHeight);
  return await canvas.convertToBlob({ type: 'image/png' });
}

/**
 * 把远程图片采集为受控正方形 PNG data URL（居中缩放、透明底）。
 * 站点图标与作者头像共用同一套下载/解码/编码/体积防御，仅尺寸与字段不同。
 */
export async function captureIconDataUrl(
  rawUrl: string | null | undefined,
  size: number,
  maxBytes: number,
  deps: SiteIconDeps = {},
  credentials: RequestCredentials = 'include',
): Promise<string | null> {
  const url = (rawUrl ?? '').trim();
  if (!url || !/^(https?:|data:image\/)/i.test(url)) return null;
  const doFetch = deps.fetch ?? (typeof fetch === 'function' ? fetch : null);
  if (!doFetch) return null;
  const decode = deps.decode ?? defaultDecodeIcon;
  const encode = deps.encode ?? ((bitmap: SiteIconBitmap) => defaultEncodeIcon(bitmap, size));
  const toDataUrl = deps.toDataUrl ?? blobToDataUrl;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), SITE_ICON_FETCH_TIMEOUT_MS);
  let bitmap: SiteIconBitmap | null = null;
  try {
    const res = await doFetch(url, { credentials, signal: controller.signal });
    if (!res.ok) return null;
    const blob = await res.blob();
    if (blob.size === 0 || blob.size > SITE_ICON_MAX_FETCH_BYTES) return null;
    bitmap = await decode(blob);
    if (!bitmap || bitmap.width <= 0 || bitmap.height <= 0) return null;
    const png = await encode(bitmap);
    if (!png || png.size === 0 || png.size > maxBytes) return null;
    const dataUrl = await toDataUrl(png);
    if (!dataUrl.startsWith('data:image/png;base64,')) return null;
    if (dataUrl.length > maxBytes) return null;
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

/** 采集站点图标；返回 `data:image/png;base64,...`，失败返回 null。 */
export async function captureSiteIcon(
  favIconUrl: string | null | undefined,
  deps: SiteIconDeps = {},
  credentials: RequestCredentials = 'include',
): Promise<string | null> {
  return captureIconDataUrl(favIconUrl, SITE_ICON_SIZE, SITE_ICON_MAX_BYTES, deps, credentials);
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

/** 同源候选带 Cookie，跨源候选不带 Cookie，避免页面可控 URL 诱导跨站携带凭据。 */
export function credentialsForPageUrl(
  candidateUrl: string,
  pageUrl?: string | null,
): RequestCredentials {
  if (!pageUrl) return 'omit';
  try {
    return new URL(candidateUrl).origin === new URL(pageUrl).origin ? 'include' : 'omit';
  } catch {
    return 'omit';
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
  const seen = new Set<string>();
  let tried = 0;
  for (const raw of candidates) {
    const url = (raw ?? '').trim();
    if (!url || seen.has(url)) continue;
    seen.add(url);
    if (tried >= SITE_ICON_MAX_CANDIDATES) break;
    if (tried > 0 && now() - startedAt >= SITE_ICON_CHAIN_TIMEOUT_MS) break;
    tried += 1;
    const icon = await captureSiteIcon(url, deps, credentialsForPageUrl(url, pageUrl));
    if (icon) return icon;
  }
  return null;
}
