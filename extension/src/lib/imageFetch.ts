import type { CapturePayload } from './types';

const MAX_INLINE_IMAGE_BYTES = 12 * 1024 * 1024;
const MAX_TOTAL_BASE64_BYTES = 36 * 1024 * 1024;
const FETCH_TIMEOUT_MS = 15_000;
const CONCURRENCY = 4;
const DNR_RULE_BASE_ID = 47800;

/**
 * 为已知防盗链图床/视频 CDN 选择正确的 Referer，其余默认使用当前页面 URL。
 */
export function refererForImage(imageUrl: string, pageUrl: string): string {
  try {
    const host = new URL(imageUrl).hostname.toLowerCase();
    if (host.endsWith('qpic.cn') || host.endsWith('qlogo.cn')) {
      return 'https://mp.weixin.qq.com/';
    }
    if (host.endsWith('twimg.com')) {
      return 'https://x.com/';
    }
    if (host.endsWith('zhimg.com') || host.endsWith('vzuu.com')) {
      return 'https://www.zhihu.com/';
    }
    if (host.endsWith('xhscdn.com')) {
      return 'https://www.xiaohongshu.com/';
    }
  } catch {
    // fall through
  }
  return pageUrl;
}

/**
 * 对已知站点的缩略图 URL 升级为原图/大图地址（如 X 的 pbs.twimg.com）。
 */
export function upgradeImageUrl(rawUrl: string): string {
  try {
    const u = new URL(rawUrl);
    if (u.hostname.endsWith('twimg.com') && u.pathname.startsWith('/media/')) {
      const name = u.searchParams.get('name');
      if (!name || name !== 'orig') {
        u.searchParams.set('name', 'large');
      }
      return u.href;
    }
  } catch {
    // ignore
  }
  return rawUrl;
}

async function installRefererRules(
  urls: string[],
  pageUrl: string,
): Promise<number[]> {
  if (typeof chrome === 'undefined' || !chrome.declarativeNetRequest?.updateSessionRules) {
    return [];
  }
  const hostReferer = new Map<string, string>();
  for (const raw of urls) {
    try {
      const host = new URL(raw).hostname.toLowerCase();
      if (!host || host === '127.0.0.1' || host === 'localhost') continue;
      if (!hostReferer.has(host)) {
        hostReferer.set(host, refererForImage(raw, pageUrl));
      }
    } catch {
      // ignore invalid URL
    }
  }
  if (hostReferer.size === 0) return [];

  const rules: chrome.declarativeNetRequest.Rule[] = [];
  const ruleIds: number[] = [];
  let idx = 0;
  for (const [host, referer] of hostReferer.entries()) {
    const id = DNR_RULE_BASE_ID + idx;
    idx += 1;
    ruleIds.push(id);
    rules.push({
      id,
      priority: 1,
      action: {
        type: chrome.declarativeNetRequest.RuleActionType.MODIFY_HEADERS,
        requestHeaders: [
          {
            header: 'Referer',
            operation: chrome.declarativeNetRequest.HeaderOperation.SET,
            value: referer,
          },
        ],
      },
      condition: {
        requestDomains: [host],
        resourceTypes: [
          chrome.declarativeNetRequest.ResourceType.XMLHTTPREQUEST,
          chrome.declarativeNetRequest.ResourceType.IMAGE,
          chrome.declarativeNetRequest.ResourceType.OTHER,
        ],
      },
    });
  }

  try {
    await chrome.declarativeNetRequest.updateSessionRules({
      removeRuleIds: ruleIds,
      addRules: rules,
    });
    return ruleIds;
  } catch {
    return [];
  }
}

async function clearRefererRules(ruleIds: number[]): Promise<void> {
  if (
    ruleIds.length === 0 ||
    typeof chrome === 'undefined' ||
    !chrome.declarativeNetRequest?.updateSessionRules
  ) {
    return;
  }
  try {
    await chrome.declarativeNetRequest.updateSessionRules({ removeRuleIds: ruleIds });
  } catch {
    // ignore
  }
}

function needsTranscode(mime: string): boolean {
  const lower = mime.toLowerCase();
  return (
    lower.includes('avif') ||
    lower.includes('heic') ||
    lower.includes('heif') ||
    lower.includes('svg')
  );
}

async function transcodeToPng(blob: Blob): Promise<Blob | null> {
  if (typeof createImageBitmap !== 'function' || typeof OffscreenCanvas !== 'function') {
    return null;
  }
  try {
    const bitmap = await createImageBitmap(blob);
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      bitmap.close();
      return null;
    }
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close();
    return await canvas.convertToBlob({ type: 'image/png' });
  } catch {
    return null;
  }
}

async function blobToDataUrl(blob: Blob): Promise<string> {
  const buf = await blob.arrayBuffer();
  const bytes = new Uint8Array(buf);
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  const mime = blob.type && blob.type.startsWith('image/') ? blob.type : 'image/png';
  return `data:${mime};base64,${btoa(binary)}`;
}

async function fetchOneImageDataUrl(url: string): Promise<string | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  try {
    const res = await fetch(url, {
      credentials: 'include',
      signal: controller.signal,
    });
    if (!res.ok) return null;
    let blob = await res.blob();
    if (blob.size === 0 || blob.size > MAX_INLINE_IMAGE_BYTES) return null;
    const mime = (blob.type || res.headers.get('content-type') || '').toLowerCase();
    if (mime.includes('text/html') || mime.includes('application/json')) {
      return null;
    }
    if (needsTranscode(mime)) {
      const converted = await transcodeToPng(blob);
      if (converted && converted.size <= MAX_INLINE_IMAGE_BYTES) {
        blob = converted;
      }
    }
    return await blobToDataUrl(blob);
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/**
 * 在浏览器上下文内（继承代理、登录 Cookie 与动态 Referer）抓取载荷中的全部图片，
 * 填进 `data_base64` 交给本地 Fullfold 直接落盘，彻底规避桌面端 403/防盗链/代理超时。
 */
export async function enrichPayloadWithImageBytes<T extends CapturePayload>(
  payload: T,
  pageUrl: string,
  onProgress?: (done: number, total: number) => void,
): Promise<{ payload: T; localized: number; total: number }> {
  const images = payload.images;
  const total = images.length;
  if (total === 0) {
    return { payload, localized: 0, total: 0 };
  }

  const urls = images.map((img) => img.url);
  const ruleIds = await installRefererRules(urls, pageUrl);
  const cache = new Map<string, string | null>();
  let totalBytes = 0;
  let localized = 0;
  let done = 0;
  let cursor = 0;

  const uniqueUrls = Array.from(new Set(urls));

  async function worker(): Promise<void> {
    while (cursor < uniqueUrls.length) {
      const index = cursor;
      cursor += 1;
      const url = uniqueUrls[index];
      if (totalBytes < MAX_TOTAL_BASE64_BYTES) {
        const dataUrl = await fetchOneImageDataUrl(url);
        if (dataUrl && totalBytes + dataUrl.length <= MAX_TOTAL_BASE64_BYTES) {
          cache.set(url, dataUrl);
          totalBytes += dataUrl.length;
        } else {
          cache.set(url, null);
        }
      } else {
        cache.set(url, null);
      }
      done += 1;
      onProgress?.(done, uniqueUrls.length);
    }
  }

  try {
    const runners = Array.from({ length: Math.min(CONCURRENCY, uniqueUrls.length) }, () => worker());
    await Promise.all(runners);
  } finally {
    await clearRefererRules(ruleIds);
  }

  const nextImages = images.map((img) => {
    const dataUrl = cache.get(img.url);
    if (dataUrl) {
      localized += 1;
      return { ...img, data_base64: dataUrl };
    }
    return img;
  });

  return {
    payload: { ...payload, images: nextImages } as T,
    localized,
    total,
  };
}
