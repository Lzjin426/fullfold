import type { CapturePayload } from './types';

const MAX_INLINE_IMAGE_BYTES = 12 * 1024 * 1024;
const MAX_TOTAL_BASE64_BYTES = 36 * 1024 * 1024;
const FETCH_TIMEOUT_MS = 15_000;
const CONCURRENCY = 4;
const DNR_RULE_BASE_ID = 47800;
/** 常驻会话规则段：仅供扩展自身（tabIds [-1]）预览 B 站/小红书图床，绝不碰普通网页。 */
export const PREVIEW_RULE_BASE_ID = 47900;
export const PREVIEW_RULE_MAX_ID = 47949;

/** 后缀必须落在点边界上，`evil-hdslb.com` 不能被当成 B 站图床。 */
export function hostMatches(host: string, domain: string): boolean {
  const value = host.toLowerCase();
  const suffix = domain.toLowerCase();
  return value === suffix || value.endsWith(`.${suffix}`);
}

/** 微信图床/头像白名单：只认明确子域，`evil-mmbiz.qpic.cn` 之类冒名域名一律不放行。 */
export const WECHAT_IMAGE_HOSTS = [
  'mmbiz.qpic.cn',
  'mmecoa.qpic.cn',
  'mmsns.qpic.cn',
  'mmbiz.qlogo.cn',
  'wx.qlogo.cn',
  'res.wx.qq.com',
] as const;

export function isWechatImageHost(host: string): boolean {
  const value = host.toLowerCase();
  return WECHAT_IMAGE_HOSTS.some((domain) => value === domain);
}

/**
 * 为已知防盗链图床选择正确的 Referer，其余默认使用当前页面 URL。
 */
export function refererForImage(imageUrl: string, pageUrl: string): string {
  try {
    const host = new URL(imageUrl).hostname.toLowerCase();
    if (isWechatImageHost(host)) {
      return 'https://mp.weixin.qq.com/';
    }
    if (hostMatches(host, 'twimg.com')) {
      return 'https://x.com/';
    }
    if (hostMatches(host, 'zhimg.com')) {
      return 'https://www.zhihu.com/';
    }
    if (hostMatches(host, 'xhscdn.com') || hostMatches(host, 'xiaohongshu.com')) {
      return 'https://www.xiaohongshu.com/';
    }
    if (
      hostMatches(host, 'hdslb.com') ||
      hostMatches(host, 'biliimg.com') ||
      hostMatches(host, 'bilivideo.com')
    ) {
      return 'https://www.bilibili.com/';
    }
    if (hostMatches(host, 'unsplash.com')) {
      return 'https://unsplash.com/';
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
    const normalized = rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl;
    const u = new URL(normalized);
    // 微信图床：只在有明确非 webp 的 wx_fmt 时去掉强制 webp；签名参数原样保留。
    // 正文、快照与下载映射共用这一个入口，同一张图只下载一次。
    if (isWechatImageHost(u.hostname)) {
      u.protocol = 'https:';
      const format = (u.searchParams.get('wx_fmt') ?? '').toLowerCase();
      if (format === 'jpeg' || format === 'jpg' || format === 'png' || format === 'gif') {
        u.searchParams.delete('tp');
      }
      return u.href;
    }
    if (u.hostname.endsWith('twimg.com') && u.pathname.startsWith('/media/')) {
      const name = u.searchParams.get('name');
      if (!name || name !== 'orig') {
        u.searchParams.set('name', 'large');
      }
      return u.href;
    }
    // B 站图床：去掉 @...w_...h / @...q / @progressive 压缩后缀，拿回原图。
    if (/(^|\.)(hdslb\.com|biliimg\.com)$/i.test(u.hostname)) {
      u.protocol = 'https:';
      u.pathname = u.pathname.replace(/@[^/]*$/, '');
      return u.href;
    }
    // Unsplash Imgix：签名链接（plus 域或含 s=）绝不动；普通图去掉裁切参数、保留 ixid。
    if (u.hostname === 'images.unsplash.com' && !u.searchParams.has('s')) {
      const keep: Array<[string, string]> = [];
      for (const key of ['ixid', 'ixlib']) {
        const value = u.searchParams.get(key);
        if (value) keep.push([key, value]);
      }
      const next = new URLSearchParams();
      for (const [key, value] of keep) next.set(key, value);
      next.set('q', '95');
      u.search = next.toString();
      return u.href;
    }
  } catch {
    // ignore
  }
  return rawUrl;
}

/**
 * 微信图床：升级时只去掉了强制 webp；若原图 404，退回带 `tp=webp` 的地址。
 * 反过来不加参数，避免给签名链接引入新参数。
 */
export function wechatFallbackUrls(rawUrl: string): string[] {
  try {
    const u = new URL(rawUrl);
    if (!isWechatImageHost(u.hostname)) return [];
    const format = (u.searchParams.get('wx_fmt') ?? '').toLowerCase();
    if (format !== 'jpeg' && format !== 'jpg' && format !== 'png' && format !== 'gif') return [];
    if (u.searchParams.has('tp')) return [];
    const next = new URL(u.href);
    next.searchParams.set('tp', 'webp');
    return [next.href];
  } catch {
    return [];
  }
}

/** Unsplash 普通图（无签名）超 12MB / 403 / 413 时的无裁切 4K 重试候选。 */
export function unsplashFallbackUrls(rawUrl: string): string[] {
  try {
    const u = new URL(rawUrl);
    if (u.hostname !== 'images.unsplash.com' || u.searchParams.has('s')) return [];
    const out: string[] = [];
    const fourK = new URL(u.href);
    fourK.searchParams.set('w', '3840');
    fourK.searchParams.set('q', '90');
    fourK.searchParams.set('fm', 'jpg');
    out.push(fourK.href);
    if (fourK.href !== u.href) out.push(u.href);
    return Array.from(new Set(out)).filter((url) => url !== rawUrl);
  } catch {
    return [];
  }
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
        // -1：仅扩展页面与 Service Worker 自身，零干扰普通网页。
        tabIds: [-1],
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

async function fetchOneImageDataUrlOnce(url: string): Promise<string | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  try {
    const res = await fetch(url, {
      credentials: 'include',
      signal: controller.signal,
    });
    if (!res.ok) return null;
    // 超 12MB 直接走 4K 降级，不把整张原图读进内存再丢弃。
    const declared = Number(res.headers.get('content-length') ?? 0);
    if (Number.isFinite(declared) && declared > MAX_INLINE_IMAGE_BYTES) return null;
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

async function fetchOneImageDataUrl(url: string): Promise<string | null> {
  const first = await fetchOneImageDataUrlOnce(url);
  if (first) return first;
  for (const fallback of [...wechatFallbackUrls(url), ...unsplashFallbackUrls(url)]) {
    const retry = await fetchOneImageDataUrlOnce(fallback);
    if (retry) return retry;
  }
  return null;
}

/** 弹窗预览用的常驻 Referer 规则：仅扩展自身请求（tabIds [-1]），普通网页零影响。 */
export async function installPreviewRefererRules(): Promise<void> {
  if (typeof chrome === 'undefined' || !chrome.declarativeNetRequest?.updateSessionRules) return;
  const targets: Array<[string, string]> = [
    ['hdslb.com', 'https://www.bilibili.com/'],
    ['biliimg.com', 'https://www.bilibili.com/'],
    ['xhscdn.com', 'https://www.xiaohongshu.com/'],
    ['xiaohongshu.com', 'https://www.xiaohongshu.com/'],
    ...WECHAT_IMAGE_HOSTS.map(
      (domain): [string, string] => [domain, 'https://mp.weixin.qq.com/'],
    ),
  ];
  const removeRuleIds = Array.from(
    { length: PREVIEW_RULE_MAX_ID - PREVIEW_RULE_BASE_ID + 1 },
    (_, index) => PREVIEW_RULE_BASE_ID + index,
  );
  const rules: chrome.declarativeNetRequest.Rule[] = targets.map(([domain, referer], index) => ({
    id: PREVIEW_RULE_BASE_ID + index,
    priority: 2,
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
      requestDomains: [domain],
      tabIds: [-1],
      resourceTypes: [
        chrome.declarativeNetRequest.ResourceType.IMAGE,
        chrome.declarativeNetRequest.ResourceType.XMLHTTPREQUEST,
      ],
    },
  }));
  try {
    await chrome.declarativeNetRequest.updateSessionRules({ removeRuleIds, addRules: rules });
  } catch {
    // 规则注册失败不影响正常保存，只是预览可能裂图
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
