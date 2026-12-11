/**
 * 站点图标采集：把当前页 favIconUrl 转成 64×64 PNG data URL，随文章载荷上传。
 * 任何失败（取不到、解码不动、体积超限）都返回 null，绝不阻断文章保存。
 */

import { blobToDataUrl } from './imageFetch';

const SITE_ICON_SIZE = 64;
const SITE_ICON_FETCH_TIMEOUT_MS = 8_000;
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
    const res = await doFetch(url, { credentials: 'include', signal: controller.signal });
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
