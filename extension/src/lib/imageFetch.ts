import { isImageSiteOriginalUrl } from './imageSite';
import type { CapturePayload } from './types';

export const MAX_INLINE_IMAGE_BYTES = 12 * 1024 * 1024;
export const MAX_TOTAL_BASE64_BYTES = 36 * 1024 * 1024;
/** 实况照片伴生短视频字节上限；与核心库 MAX_LIVE_VIDEO_BYTES 保持一致。 */
export const MAX_LIVE_VIDEO_BYTES = 24 * 1024 * 1024;
const LIVE_VIDEO_FETCH_TIMEOUT_MS = 30_000;
const FETCH_TIMEOUT_MS = 15_000;
const CONCURRENCY = 4;
/**
 * 会话规则 ID 分配器：预览缩略图与保存期图片本地化会并发安装 Referer 规则，
 * 固定 `47800 + idx` 会让双方规则互相覆盖，并在先结束的一方 finally 里被误删。
 * 这里给每次安装分配全局唯一 ID，清除时只影响自己的规则。
 */
const DNR_RULE_ID_MIN = 100_000;
const DNR_RULE_ID_SPAN = 1_000_000;
// popup 与 service worker 是独立上下文，随机起点降低会话级规则 ID 撞号概率。
let nextDnrRuleId = DNR_RULE_ID_MIN + Math.floor(Math.random() * DNR_RULE_ID_SPAN);

function allocateDnrRuleIds(count: number): number[] {
  const ids: number[] = [];
  for (let i = 0; i < count; i += 1) {
    ids.push(nextDnrRuleId);
    nextDnrRuleId = DNR_RULE_ID_MIN + ((nextDnrRuleId - DNR_RULE_ID_MIN + 1) % DNR_RULE_ID_SPAN);
  }
  return ids;
}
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
    // 微博图床（含 orj 原图）走微博主站 Referer。
    if (hostMatches(host, 'sinaimg.cn')) {
      return 'https://weibo.com/';
    }
    // Pinterest 图床三级子域（i.pinimg.com 等）统一主站 Referer。
    if (hostMatches(host, 'pinimg.com')) {
      return 'https://www.pinterest.com/';
    }
    // 掘金正文图床（p3-juejin.byteimg.com 等字节 CDN）。
    if (hostMatches(host, 'juejin.cn') || hostMatches(host, 'byteimg.com')) {
      return 'https://juejin.cn/';
    }
    // CSDN 图床（img-blog.csdnimg.cn）与站内资源。
    if (hostMatches(host, 'csdn.net') || hostMatches(host, 'csdnimg.cn')) {
      return 'https://blog.csdn.net/';
    }
    // 少数派图床（cdn.sspai.com / cdnfile.sspai.com）。
    if (hostMatches(host, 'sspai.com')) {
      return 'https://sspai.com/';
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

/**
 * 微博图床：适配器已把缩略尺寸段升级成 `orj` 原图；个别老图 `orj` 不存在时
 * 退回 `large`（服务端存量大图）再试一次。
 */
export function weiboFallbackUrls(rawUrl: string): string[] {
  try {
    const u = new URL(rawUrl);
    if (!/(^|\.)sinaimg\.cn$/i.test(u.hostname)) return [];
    const parts = u.pathname.split('/');
    if (parts.length < 3) return [];
    if (parts[1].toLowerCase() !== 'orj') return [];
    const next = new URL(u.href);
    const nextParts = next.pathname.split('/');
    nextParts[1] = 'large';
    next.pathname = nextParts.join('/');
    return [next.href];
  } catch {
    return [];
  }
}

/**
 * Pinterest 图床：`/originals/` 原图可能超过单图 12MB 预算或未生成，
 * 失败时退回 736x 大图（宽 736，视觉库展示足够）。
 */
export function pinterestFallbackUrls(rawUrl: string): string[] {
  try {
    const u = new URL(rawUrl);
    if (!/(^|\.)pinimg\.com$/i.test(u.hostname)) return [];
    const segments = u.pathname.split('/').filter(Boolean);
    if (segments.length < 2 || segments[0].toLowerCase() !== 'originals') return [];
    const next = new URL(u.href);
    next.pathname = `/${['736x', ...segments.slice(1)].join('/')}`;
    return [next.href];
  } catch {
    return [];
  }
}

/**
 * X 图床：`name=orig` 原图不可访问（403/404/过期）时按质量从高到低退回可用规格；
 * 仅在页面没有更合适的 DOM 候选时兜底，绝不把缩略图当原图。
 */
export function xFallbackUrls(rawUrl: string): string[] {
  try {
    const normalized = rawUrl.startsWith('//') ? `https:${rawUrl}` : rawUrl;
    const u = new URL(normalized);
    if (!/(^|\.)twimg\.com$/i.test(u.hostname) || !u.pathname.startsWith('/media/')) return [];
    if (u.searchParams.get('name') !== 'orig') return [];
    return ['large', '4096x4096', 'medium']
      .map((name) => {
        const next = new URL(u.href);
        next.searchParams.set('name', name);
        return next.href;
      })
      .filter((url) => url !== rawUrl);
  } catch {
    return [];
  }
}

/** 汇总某张主图的全部降级候选：先页面 DOM 候选，再站点规则变体；只保留 http/https。 */
export function fallbackImageUrlCandidates(
  rawUrl: string,
  extra: readonly string[] = [],
): string[] {
  const out: string[] = [];
  const add = (value: string): void => {
    const trimmed = value.trim();
    if (!trimmed || !/^https?:\/\//i.test(trimmed) || trimmed === rawUrl || out.includes(trimmed)) {
      return;
    }
    out.push(trimmed);
  };
  for (const value of extra) add(value);
  for (const value of [
    ...wechatFallbackUrls(rawUrl),
    ...unsplashFallbackUrls(rawUrl),
    ...weiboFallbackUrls(rawUrl),
    ...pinterestFallbackUrls(rawUrl),
    ...xFallbackUrls(rawUrl),
  ]) {
    add(value);
  }
  return out;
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
  const ruleIds = allocateDnrRuleIds(hostReferer.size);
  let idx = 0;
  for (const [host, referer] of hostReferer.entries()) {
    const id = ruleIds[idx];
    idx += 1;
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
  // SVG 不转码：原文件交给桌面端保留，并由核心用 resvg 生成 PNG 派生图。
  return lower.includes('avif') || lower.includes('heic') || lower.includes('heif');
}

export type SniffedImageFormat = 'avif' | 'heic' | 'heif';

/**
 * 按文件头识别浏览器端解码支持参差的格式（AVIF/HEIC/HEIF 都是 ISO BMFF 容器）：
 * Content-Type 缺失或被服务端写成 application/octet-stream 时仍能识别。
 * 只有通用容器品牌（mif1/heif/hif1）时保守归为 heif，不凭容器猜具体编码。
 */
export function sniffImageFormat(
  bytes: Uint8Array | null | undefined,
): SniffedImageFormat | null {
  if (!bytes || bytes.length < 12) return null;
  const tag = String.fromCharCode(bytes[4], bytes[5], bytes[6], bytes[7]);
  if (tag !== 'ftyp') return null;
  const boxSize =
    ((bytes[0] << 24) | (bytes[1] << 16) | (bytes[2] << 8) | bytes[3]) >>> 0;
  const end = Math.min(bytes.length, boxSize > 8 && boxSize < 1024 ? boxSize : 64);
  let brands = '';
  for (let i = 8; i < end; i += 1) brands += String.fromCharCode(bytes[i]);
  if (brands.includes('avif') || brands.includes('avis')) return 'avif';
  if (/heic|heix|hevc|hevx|heim|heis/.test(brands)) return 'heic';
  if (brands.includes('heif') || brands.includes('hif1') || brands.includes('mif1')) {
    return 'heif';
  }
  return null;
}

/** MIME 或文件头任一命中需要转码的格式时返回 true。 */
export function shouldTranscodeImage(
  mime: string,
  head?: Uint8Array | null,
): boolean {
  return needsTranscode(mime) || sniffImageFormat(head) !== null;
}

/** 转码依赖；Node/jsdom 单测里通过注入假解码器覆盖完整路径。 */
export interface TranscodeDeps {
  decode?: (blob: Blob) => Promise<ImageBitmapLike>;
  encode?: (bitmap: ImageBitmapLike, type: 'image/webp' | 'image/png') => Promise<Blob | null>;
}

export interface ImageBitmapLike {
  width: number;
  height: number;
  close?: () => void;
}

async function defaultDecode(blob: Blob): Promise<ImageBitmapLike> {
  if (typeof createImageBitmap !== 'function') {
    throw new Error('createImageBitmap unavailable');
  }
  return await createImageBitmap(blob);
}

async function defaultEncode(
  bitmap: ImageBitmapLike,
  type: 'image/webp' | 'image/png',
): Promise<Blob | null> {
  if (typeof OffscreenCanvas !== 'function') return null;
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  ctx.drawImage(bitmap as CanvasImageSource, 0, 0);
  return await canvas.convertToBlob(
    type === 'image/webp' ? { type, quality: 0.92 } : { type },
  );
}

/**
 * 把 AVIF / HEIC 等桌面端可能解不动的格式重编码为 WebP（体积更小），
 * 浏览器不支持 WebP 编码时退回 PNG；环境缺少解码/编码能力时返回 null 优雅跳过。
 */
export async function transcodeImageBlob(
  blob: Blob,
  deps: TranscodeDeps = {},
): Promise<Blob | null> {
  const decode = deps.decode ?? defaultDecode;
  const encode = deps.encode ?? defaultEncode;
  let bitmap: ImageBitmapLike;
  try {
    bitmap = await decode(blob);
  } catch {
    return null;
  }
  try {
    const webp = await encode(bitmap, 'image/webp');
    if (webp && webp.type === 'image/webp' && webp.size > 0) return webp;
    const png = await encode(bitmap, 'image/png');
    if (png && png.size > 0) return png;
    return null;
  } catch {
    return null;
  } finally {
    try {
      bitmap.close?.();
    } catch {
      // ignore
    }
  }
}

async function readMagicBytes(blob: Blob): Promise<Uint8Array | null> {
  try {
    if (typeof blob.slice !== 'function') return null;
    const head = blob.slice(0, 64);
    if (typeof head.arrayBuffer !== 'function') return null;
    return new Uint8Array(await head.arrayBuffer());
  } catch {
    return null;
  }
}

async function blobToDataUrl(blob: Blob, mimeOverride?: string): Promise<string> {
  const buf = await blob.arrayBuffer();
  const bytes = new Uint8Array(buf);
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  const mime =
    mimeOverride ||
    (blob.type && blob.type.startsWith('image/') ? blob.type : 'image/png');
  return `data:${mime};base64,${btoa(binary)}`;
}

/** 暴露给站点图标等调用方：Blob → data URL（非图片 MIME 统一按 PNG）。 */
export { blobToDataUrl };

interface FetchedImageData {
  dataUrl: string;
  previewDataUrl?: string;
}

type FetchOutcome =
  | { kind: 'data'; data: FetchedImageData }
  | { kind: 'too_large' }
  | { kind: 'failed'; reason: string };

interface FetchWithFallbackOutcome {
  kind: 'data';
  data: FetchedImageData;
  usedFallbackUrl?: string;
  primaryReason?: string;
}

interface FetchFailureOutcome {
  kind: 'too_large' | 'failed';
  reason?: string;
}

type LocalizedOutcome = FetchWithFallbackOutcome | FetchFailureOutcome;

function modernMimeFor(mime: string, detected: SniffedImageFormat | null): string | null {
  if (detected === 'avif') return 'image/avif';
  if (detected === 'heic') return 'image/heic';
  if (detected === 'heif') return 'image/heif';
  if (/avif/.test(mime)) return 'image/avif';
  if (/heic/.test(mime)) return 'image/heic';
  if (/heif|hif/.test(mime)) return 'image/heif';
  return null;
}

/**
 * 下载 / 转码 / 编码共用的在途字节预算：按 base64 结果字符数计账。
 * 每读到一块响应字节就先按编码后体积预占，完成编码后再按真实结果结算；
 * 任何并发请求都不能让总内存越过上限。
 */
export class InFlightByteBudget {
  private committed = 0;
  private reserved = 0;

  constructor(private readonly limit: number = MAX_TOTAL_BASE64_BYTES) {}

  /** 预占一块即将进入内存的响应字节按 base64 放大后的额度。 */
  reserveEncoded(rawBytes: number): boolean {
    const cost = Math.ceil(rawBytes / 3) * 4;
    if (cost <= 0) return true;
    if (this.committed + this.reserved + cost > this.limit) return false;
    this.reserved += cost;
    return true;
  }

  /** 释放一笔预占额度（下载失败/取消时回收）。 */
  release(reservedCost: number): void {
    this.reserved = Math.max(0, this.reserved - reservedCost);
  }

  /** 用真实最终 data URL 开销替换预占额度；超出上限返回 false 并释放预占。 */
  settle(reservedCost: number, finalCost: number): boolean {
    this.reserved = Math.max(0, this.reserved - reservedCost);
    if (finalCost <= 0 || this.committed + finalCost > this.limit) return false;
    this.committed += finalCost;
    return true;
  }

  get used(): number {
    return this.committed;
  }

  get inFlight(): number {
    return this.reserved;
  }
}

interface BoundedReadResult {
  bytes?: Uint8Array;
  /** 本次已向共享预算预占的 base64 额度；成功时必须由调用方 settle/release。 */
  reservedCost?: number;
  tooLarge?: boolean;
  budgetExceeded?: boolean;
  readError?: boolean;
}

function encodedCost(rawBytes: number): number {
  return Math.ceil(rawBytes / 3) * 4;
}

/** 流式读取响应正文：只保留已读块，累计超限或预算不足立刻 cancel 流，绝不读完整个大响应。 */
async function readResponseBytesBounded(
  res: Response,
  maxRawBytes: number,
  budget: InFlightByteBudget,
): Promise<BoundedReadResult> {
  const body = res.body;
  if (!body || typeof body.getReader !== 'function') {
    // 极端运行时无流：仍按硬上限判断，避免无界 arrayBuffer。
    if (typeof res.arrayBuffer !== 'function') return { readError: true };
    try {
      const buf = await res.arrayBuffer();
      if (buf.byteLength > maxRawBytes) return { tooLarge: true };
      if (!budget.reserveEncoded(buf.byteLength)) return { budgetExceeded: true };
      return {
        bytes: new Uint8Array(buf),
        reservedCost: encodedCost(buf.byteLength),
      };
    } catch {
      return { readError: true };
    }
  }
  const reader = body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  let reserved = 0;
  let keepReservation = false;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value || value.byteLength === 0) continue;
      const next = total + value.byteLength;
      if (next > maxRawBytes) {
        try {
          await reader.cancel();
        } catch {
          // ignore
        }
        return { tooLarge: true };
      }
      if (!budget.reserveEncoded(value.byteLength)) {
        try {
          await reader.cancel();
        } catch {
          // ignore
        }
        return { budgetExceeded: true };
      }
      reserved += encodedCost(value.byteLength);
      total = next;
      chunks.push(value);
    }
    if (total === 0) return { bytes: new Uint8Array(0), reservedCost: 0 };
    const merged = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
      merged.set(chunk, offset);
      offset += chunk.byteLength;
    }
    keepReservation = true;
    return { bytes: merged, reservedCost: reserved };
  } catch {
    return { readError: true };
  } finally {
    if (!keepReservation) budget.release(reserved);
    try {
      reader.releaseLock();
    } catch {
      // ignore
    }
  }
}

async function fetchOneImageOutcomeOnce(
  url: string,
  doFetch: typeof fetch,
  transcodeDeps: TranscodeDeps,
  budget: InFlightByteBudget,
  originalOnly = false,
): Promise<FetchOutcome> {
  if (originalOnly && !isImageSiteOriginalUrl(url)) return { kind: 'failed', reason: 'not_original' };
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  try {
    const res = await doFetch(url, {
      credentials: 'include',
      signal: controller.signal,
    });
    if (!res.ok) return { kind: 'failed', reason: `http_${res.status}` };
    if (originalOnly && res.url && !isImageSiteOriginalUrl(res.url)) {
      return { kind: 'failed', reason: 'not_original' };
    }
    // 超 12MB 不读进内存：主图交给桌面端直连下载（保留原图）；降级候选则跳过。
    const declared = Number(res.headers.get('content-length') ?? 0);
    if (Number.isFinite(declared) && declared > MAX_INLINE_IMAGE_BYTES) return { kind: 'too_large' };
    const responseMime = (res.headers.get('content-type') || '').toLowerCase();
    if (responseMime.includes('text/html') || responseMime.includes('application/json')) {
      return { kind: 'failed', reason: 'not_image' };
    }
    const bounded = await readResponseBytesBounded(res, MAX_INLINE_IMAGE_BYTES, budget);
    if (bounded.tooLarge) return { kind: 'too_large' };
    if (bounded.budgetExceeded) return { kind: 'failed', reason: 'budget_exceeded' };
    if (bounded.readError || !bounded.bytes) return { kind: 'failed', reason: 'network_error' };
    if (bounded.bytes.byteLength === 0) return { kind: 'failed', reason: 'empty_body' };
    const reservedCost = bounded.reservedCost ?? 0;
    const mime = responseMime.split(';')[0]!.trim().toLowerCase();
    const blob = new Blob([bounded.bytes as BlobPart], {
      type: mime || 'application/octet-stream',
    });
    try {
      // Content-Type 不可信（AVIF 常被写成 octet-stream）：再嗅一次文件头。
      const head = await readMagicBytes(blob);
      const detected = sniffImageFormat(head);
      let data: FetchedImageData;
      if (shouldTranscodeImage(mime, head)) {
        const preview = await transcodeImageBlob(blob, transcodeDeps);
        if (!preview || preview.size === 0 || preview.size > MAX_INLINE_IMAGE_BYTES) {
          // 浏览器无法为现代格式生成独立预览：不能覆盖原图或谎报成功，交给上层降级/如实失败。
          return { kind: 'failed', reason: 'preview_unavailable' };
        }
        const originalMime =
          modernMimeFor(mime, detected) ||
          (mime.startsWith('image/') ? mime : 'image/avif');
        const previewMime = preview.type.startsWith('image/') ? preview.type : undefined;
        data = {
          dataUrl: await blobToDataUrl(blob, originalMime),
          previewDataUrl: await blobToDataUrl(preview, previewMime),
        };
      } else {
        data = { dataUrl: await blobToDataUrl(blob) };
      }
      const finalCost = data.dataUrl.length + (data.previewDataUrl?.length ?? 0);
      if (!budget.settle(reservedCost, finalCost)) {
        return { kind: 'failed', reason: 'budget_exceeded' };
      }
      return { kind: 'data', data };
    } catch {
      budget.release(reservedCost);
      return { kind: 'failed', reason: 'network_error' };
    }
  } catch {
    return { kind: 'failed', reason: 'network_error' };
  } finally {
    clearTimeout(timer);
  }
}

async function fetchOneImageOutcome(
  url: string,
  fallbackUrls: readonly string[],
  doFetch: typeof fetch,
  transcodeDeps: TranscodeDeps,
  budget: InFlightByteBudget,
  originalOnly = false,
): Promise<LocalizedOutcome> {
  const primary = await fetchOneImageOutcomeOnce(url, doFetch, transcodeDeps, budget, originalOnly);
  if (primary.kind === 'data') {
    return { kind: 'data', data: primary.data };
  }
  // 主图超 12MB 时留给桌面端直连原图（通常能完整保存），不静默换成较小候选。
  if (primary.kind === 'too_large') return { kind: 'too_large', reason: 'too_large' };
  if (originalOnly) return { kind: 'failed', reason: primary.reason };
  for (const fallback of fallbackImageUrlCandidates(url, fallbackUrls)) {
    const retry = await fetchOneImageOutcomeOnce(fallback, doFetch, transcodeDeps, budget);
    if (retry.kind === 'data') {
      return {
        kind: 'data',
        data: retry.data,
        usedFallbackUrl: fallback,
        primaryReason: primary.reason,
      };
    }
  }
  return { kind: 'failed', reason: primary.reason };
}

/** 弹窗预览用的常驻 Referer 规则：仅扩展自身请求（tabIds [-1]），普通网页零影响。 */
export async function installPreviewRefererRules(): Promise<void> {
  if (typeof chrome === 'undefined' || !chrome.declarativeNetRequest?.updateSessionRules) return;
  const targets: Array<[string, string]> = [
    ['hdslb.com', 'https://www.bilibili.com/'],
    ['biliimg.com', 'https://www.bilibili.com/'],
    ['xhscdn.com', 'https://www.xiaohongshu.com/'],
    ['xiaohongshu.com', 'https://www.xiaohongshu.com/'],
    ['sinaimg.cn', 'https://weibo.com/'],
    ['pinimg.com', 'https://www.pinterest.com/'],
    ['byteimg.com', 'https://juejin.cn/'],
    ['csdnimg.cn', 'https://blog.csdn.net/'],
    ['sspai.com', 'https://sspai.com/'],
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

export interface EnrichPayloadOptions {
  /** 测试可注入 fetch；默认使用全局 fetch。 */
  fetch?: typeof fetch;
  /** 测试可注入现代格式转码解码/编码器。 */
  transcode?: TranscodeDeps;
  originalOnly?: boolean;
}

export interface ImageEnrichmentFallback {
  url: string;
  usedUrl: string;
  reason?: string;
}

export interface EnrichPayloadResult<T> {
  payload: T;
  localized: number;
  total: number;
  /** 主原图不可用而改用较小候选的张数（用于如实提示降级）。 */
  fallbackCount: number;
  fallbacks: ImageEnrichmentFallback[];
  failed: Array<{ url: string; reason: string }>;
}

/** 抓取实况伴生短视频字节（继承浏览器登录态/Cookie），转 data URL 随载荷提交。 */
export async function fetchLiveVideoDataUrl(
  url: string,
  doFetch: typeof fetch,
  budget: InFlightByteBudget = new InFlightByteBudget(),
): Promise<string | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), LIVE_VIDEO_FETCH_TIMEOUT_MS);
  try {
    const res = await doFetch(url, { credentials: 'include', signal: controller.signal });
    if (!res.ok) return null;
    const declared = Number(res.headers.get('content-length') ?? 0);
    if (Number.isFinite(declared) && declared > MAX_LIVE_VIDEO_BYTES) return null;
    const declaredMime = (res.headers.get('content-type') || '')
      .split(';')[0]!
      .trim()
      .toLowerCase();
    if (declaredMime.includes('text/html') || declaredMime.includes('application/json')) {
      return null;
    }
    const bounded = await readResponseBytesBounded(res, MAX_LIVE_VIDEO_BYTES, budget);
    const reservedCost = bounded.reservedCost ?? 0;
    if (!bounded.bytes || bounded.bytes.byteLength === 0) return null;
    const mime = await (async (): Promise<string> => {
      // blobToDataUrl 默认把非图片 MIME 写成 image/png；实况视频必须保留真实视频 MIME，
      // 否则桌面端会按错误扩展名落盘。拿不到视频 MIME 时按 URL 后缀兜底。
      if (declaredMime.startsWith('video/')) return declaredMime;
      const path = url.split(/[?#]/)[0]!.toLowerCase();
      if (path.endsWith('.mov')) return 'video/quicktime';
      if (path.endsWith('.webm')) return 'video/webm';
      return 'video/mp4';
    })();
    try {
      const blob = new Blob([bounded.bytes as BlobPart], { type: mime });
      const dataUrl = await blobToDataUrl(blob, mime);
      if (!budget.settle(reservedCost, dataUrl.length)) return null;
      return dataUrl;
    } catch {
      budget.release(reservedCost);
      return null;
    }
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/**
 * 在浏览器上下文内（继承代理、登录 Cookie 与动态 Referer）抓取载荷中的全部图片，
 * 填进 `data_base64` 交给本地 Fullfold 直接落盘，彻底规避桌面端 403/防盗链/代理超时。
 *
 * - 普通原图：字节原样填入 `data_base64`；
 * - AVIF/HEIC 等现代原图：`data_base64` 保留原始字节，另把转码预览放进
 *   `preview_data_base64`（由新桌面端分开落盘；旧桌面端在投递时降级为预览并提示）；
 * - 主原图失败：按页面候选 + 站点规则降级到下一可用版本，并记录 fallbackCount 供界面提示。
 */
export async function enrichPayloadWithImageBytes<T extends CapturePayload>(
  payload: T,
  pageUrl: string,
  onProgress?: (done: number, total: number) => void,
  options: EnrichPayloadOptions = {},
): Promise<EnrichPayloadResult<T>> {
  const images = payload.images;
  const total = images.length;
  if (total === 0) {
    return { payload, localized: 0, total: 0, fallbackCount: 0, fallbacks: [], failed: [] };
  }

  const doFetch =
    options.fetch ?? (typeof fetch === 'function' ? fetch.bind(globalThis) : null);
  if (!doFetch) {
    return {
      payload,
      localized: 0,
      total,
      fallbackCount: 0,
      fallbacks: [],
      failed: images.map((img) => ({ url: img.url, reason: 'network_error' })),
    };
  }
  const fetchImpl: typeof fetch = doFetch;
  const transcodeDeps = options.transcode ?? {};
  const fallbackByUrl = new Map<string, string[]>();
  for (const image of images) {
    if (fallbackByUrl.has(image.url)) continue;
    fallbackByUrl.set(
      image.url,
      options.originalOnly ? [] : Array.from(new Set([...(image.fallback_urls ?? []), ...fallbackImageUrlCandidates(image.url)])),
    );
  }
  const urls = images.map((img) => img.url);
  const ruleUrls = Array.from(
    new Set([
      ...urls,
      ...Array.from(fallbackByUrl.values()).flatMap((list) => list),
    ]),
  );
  const ruleIds = await installRefererRules(ruleUrls, pageUrl);
  const cache = new Map<string, LocalizedOutcome | null>();
  const budget = new InFlightByteBudget();
  let localized = 0;
  let done = 0;
  let cursor = 0;

  const uniqueUrls = Array.from(new Set(urls));

  async function worker(): Promise<void> {
    while (cursor < uniqueUrls.length) {
      const index = cursor;
      cursor += 1;
      const url = uniqueUrls[index]!;
      const outcome = await fetchOneImageOutcome(
        url,
        fallbackByUrl.get(url) ?? [],
        fetchImpl,
        transcodeDeps,
        budget,
        options.originalOnly,
      );
      if (outcome.kind === 'data') {
        cache.set(url, outcome);
      } else if (outcome.kind === 'too_large') {
        cache.set(url, outcome);
      } else {
        // budget_exceeded 与其它失败明确记录原因，不伪装成成功或静默丢弃。
        cache.set(url, outcome);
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

  let fallbackCount = 0;
  const fallbacks: ImageEnrichmentFallback[] = [];
  const failed: Array<{ url: string; reason: string }> = [];
  const nextImages = images.flatMap((source) => {
    const img = options.originalOnly ? { ...source, fallback_urls: undefined } : source;
    const outcome = cache.get(img.url);
    if (!outcome) {
      failed.push({ url: img.url, reason: 'budget_exceeded' });
      return img;
    }
    if (outcome.kind !== 'data') {
      failed.push({ url: img.url, reason: outcome.reason ?? outcome.kind });
      if (options.originalOnly && outcome.reason === 'not_original') return [];
      return img;
    }
    localized += 1;
    let fallbackUrls = img.fallback_urls;
    if (outcome.usedFallbackUrl && outcome.usedFallbackUrl !== img.url) {
      fallbackCount += 1;
      fallbacks.push({
        url: img.url,
        usedUrl: outcome.usedFallbackUrl,
        ...(outcome.primaryReason ? { reason: outcome.primaryReason } : {}),
      });
      fallbackUrls = Array.from(new Set([...(fallbackUrls ?? []), outcome.usedFallbackUrl]));
    }
    return {
      ...img,
      data_base64: outcome.data.dataUrl,
      ...(outcome.data.previewDataUrl
        ? { preview_data_base64: outcome.data.previewDataUrl }
        : {}),
      ...(fallbackUrls && fallbackUrls.length > 0 ? { fallback_urls: fallbackUrls } : {}),
    };
  });

  // 实况笔记/网页实况：抓取每张图对应的伴生短视频字节；同样走流式上限与共享预算。
  // 失败则保留直链交给桌面端；桌面端仍失败时会作为部分失败可见并保留重试能力。
  for (let i = 0; i < nextImages.length; i += 1) {
    const img = nextImages[i]!;
    const liveUrl = img.live_video_url;
    if (!liveUrl || img.live_video_data_base64 || !/^https?:\/\//i.test(liveUrl)) continue;
    const liveData = await fetchLiveVideoDataUrl(liveUrl, fetchImpl, budget);
    if (liveData) {
      nextImages[i] = { ...img, live_video_data_base64: liveData };
    }
  }

  return {
    payload: { ...payload, images: nextImages } as T,
    localized,
    total,
    fallbackCount,
    fallbacks,
    failed,
  };
}

const PREVIEW_FETCH_TIMEOUT_MS = 15_000;

/** 弹窗缩略图抓取依赖；单测可注入假 fetch / objectURL。 */
export interface PreviewThumbnailDeps {
  fetch?: typeof fetch;
  createObjectUrl?: (blob: Blob) => string;
}

async function fetchOnePreviewBlob(
  doFetch: typeof fetch,
  url: string,
): Promise<Blob | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), PREVIEW_FETCH_TIMEOUT_MS);
  try {
    const res = await doFetch(url, { credentials: 'include', signal: controller.signal });
    if (!res.ok) return null;
    const declared = Number(res.headers.get('content-length') ?? 0);
    if (Number.isFinite(declared) && declared > MAX_INLINE_IMAGE_BYTES) return null;
    const blob = await res.blob();
    if (blob.size === 0 || blob.size > MAX_INLINE_IMAGE_BYTES) return null;
    const mime = (blob.type || '').toLowerCase();
    if (mime.includes('text/html') || mime.includes('application/json')) return null;
    return blob;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/**
 * 批量抓取弹窗缩略图：在扩展上下文里带 Referer（含未知站点的页面地址）取回后转 objectURL，
 * 同一批只安装一次会话规则。失败项回调 null，界面显示中性占位而不是破图。
 */
export async function fetchPreviewThumbnails(
  urls: string[],
  pageUrl: string,
  deps: PreviewThumbnailDeps = {},
  onLoaded?: (url: string, objectUrl: string | null) => void,
): Promise<Map<string, string>> {
  const out = new Map<string, string>();
  const unique = Array.from(new Set(urls.filter((url) => /^https?:/i.test(url))));
  if (unique.length === 0) return out;
  const doFetch = deps.fetch ?? (typeof fetch === 'function' ? fetch : null);
  const createObjectUrl =
    deps.createObjectUrl ??
    (typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function'
      ? URL.createObjectURL.bind(URL)
      : null);
  if (!doFetch || !createObjectUrl) {
    for (const url of unique) onLoaded?.(url, null);
    return out;
  }

  const ruleIds = await installRefererRules(unique, pageUrl);
  let cursor = 0;
  try {
    const worker = async (): Promise<void> => {
      while (cursor < unique.length) {
        const index = cursor;
        cursor += 1;
        const url = unique[index];
        const blob = await fetchOnePreviewBlob(doFetch, url);
        let objectUrl: string | null = null;
        if (blob) {
          try {
            objectUrl = createObjectUrl(blob);
          } catch {
            // 某些环境（如跨 realm 的测试沙箱）会拒绝此 Blob，按失败处理即可。
            objectUrl = null;
          }
        }
        if (objectUrl) out.set(url, objectUrl);
        onLoaded?.(url, objectUrl);
      }
    };
    await Promise.all(
      Array.from({ length: Math.min(CONCURRENCY, unique.length) }, () => worker()),
    );
  } finally {
    await clearRefererRules(ruleIds);
  }
  return out;
}
