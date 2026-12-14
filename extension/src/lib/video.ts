/**
 * 视频封面登记（M1）：纯函数 + 注入页面执行的采集/隐私说明。
 *
 * 只做元数据：视频字节一律不经过扩展；`blob:` / `data:` 直链直接丢弃，
 * 由桌面端（video-core）在用户手动下载时自行解析。
 */

import type { VideoCapturePayload, VideoPlatform } from './types';

/**
 * 视频元数据请求体上限 16KB。
 * 与 `crates/bridge/src/video.rs` 的 `MAX_VIDEO_BYTES` 保持一致；
 * 不属于 `scripts/payload_limits.py` 的五组共享限额（那五组一律不动）。
 */
export const MAX_VIDEO_BYTES = 16 * 1024;
/** 一次性 Cookie header 上限，与桥侧一致。 */
export const MAX_COOKIE_HEADER_BYTES = 8 * 1024;
/** 同意一次性转交小红书登录态的本地标记（chrome.storage.local）。 */
export const VIDEO_COOKIE_CONSENT_KEY = 'Fullfold.videoCookieConsent';

const PLATFORM_DOMAINS: ReadonlyArray<readonly [VideoPlatform, readonly string[]]> = [
  ['x', ['x.com', 'twitter.com']],
  ['weibo', ['weibo.com', 'weibo.cn']],
  ['xiaohongshu', ['xiaohongshu.com', 'xhslink.com']],
  ['bilibili', ['bilibili.com', 'b23.tv']],
];

/** 按页面 hostname 判别平台；未列出的域名归 `generic`。 */
export function platformFromUrl(rawUrl: string): VideoPlatform {
  let host = '';
  try {
    host = new URL(rawUrl).hostname.toLowerCase();
  } catch {
    return 'generic';
  }
  for (const [platform, domains] of PLATFORM_DOMAINS) {
    if (domains.some((domain) => host === domain || host.endsWith(`.${domain}`))) {
      return platform;
    }
  }
  return 'generic';
}

/** 只认 http/https；页面临时地址与相对地址一律不算视频直链。 */
export function isHttpUrl(value: unknown): value is string {
  return typeof value === 'string' && /^https?:\/\//i.test(value.trim());
}

export interface VideoInput {
  pageUrl: string;
  mediaUrl?: string | null;
  poster?: string | null;
  title?: string | null;
  platform: VideoPlatform;
  capturedAt?: Date;
  folders?: string[];
  tags?: string[];
}

/** 组装视频元数据载荷：非 http(s) 直链与封面被丢弃，标题为空时退回站点名。 */
export function buildVideoPayload(input: VideoInput): VideoCapturePayload {
  const pageUrl = input.pageUrl.trim();
  const media = isHttpUrl(input.mediaUrl) ? input.mediaUrl.trim() : '';
  const poster = isHttpUrl(input.poster) ? input.poster.trim() : '';
  let title = (input.title ?? '').trim();
  if (!title) {
    try {
      title = new URL(pageUrl).hostname;
    } catch {
      title = '';
    }
  }
  return {
    page_url: pageUrl,
    title,
    platform: input.platform,
    captured_at: (input.capturedAt ?? new Date()).toISOString(),
    ...(media ? { media_url: media } : {}),
    ...(poster ? { poster } : {}),
    ...(input.folders && input.folders.length > 0 ? { folders: input.folders } : {}),
    ...(input.tags && input.tags.length > 0 ? { tags: input.tags } : {}),
  };
}

/** 本地预检：请求体超过 16KB 返回中文说明，通过返回 null。 */
export function checkVideoPayloadSize(payload: VideoCapturePayload): string | null {
  if (new TextEncoder().encode(JSON.stringify(payload)).byteLength > MAX_VIDEO_BYTES) {
    return `视频元数据超过 ${MAX_VIDEO_BYTES / 1024}KB，已停止发送。`;
  }
  return null;
}

/** 当前站点 Cookie → `name=value; name=value`；超过上限即截断，空名跳过。 */
export function buildCookieHeader(cookies: Array<{ name?: string; value?: string }>): string {
  const parts: string[] = [];
  let bytes = 0;
  for (const cookie of cookies) {
    if (typeof cookie.name !== 'string' || cookie.name.length === 0) continue;
    if (typeof cookie.value !== 'string') continue;
    const part = `${cookie.name}=${cookie.value}`;
    const size = new TextEncoder().encode(part).byteLength + (parts.length > 0 ? 2 : 0);
    if (bytes + size > MAX_COOKIE_HEADER_BYTES) break;
    parts.push(part);
    bytes += size;
  }
  return parts.join('; ');
}

export interface PageVideoInfo {
  hasVideo: boolean;
  durationMs: number | null;
  mediaUrl: string | null;
  poster: string | null;
  pageUrl: string;
  pageTitle: string;
}

/**
 * 在页面里执行（chrome.scripting.executeScript）：挑面积最大的 `<video>`，
 * 直链只认 http(s)；封面依次取 video.poster → og:image / twitter:image。
 * 必须自包含：函数体内不能引用模块作用域的运行时变量。
 */
export function collectPageVideo(): PageVideoInfo {
  const isHttp = (value: string | null | undefined): value is string =>
    typeof value === 'string' && /^https?:\/\//i.test(value.trim());
  const area = (video: HTMLVideoElement): number => {
    const rect = video.getBoundingClientRect();
    const rendered = Math.max(0, rect.width) * Math.max(0, rect.height);
    return rendered || (video.videoWidth || 0) * (video.videoHeight || 0);
  };
  const videos = Array.from(document.querySelectorAll('video')).sort((a, b) => area(b) - area(a));
  let mediaUrl: string | null = null;
  let poster: string | null = null;
  for (const video of videos) {
    const current = video.currentSrc || video.src || '';
    if (isHttp(current)) {
      mediaUrl = current.trim();
      if (isHttp(video.poster)) poster = video.poster.trim();
      break;
    }
  }
  if (!poster) {
    const withPoster = videos.find((video) => isHttp(video.poster));
    if (withPoster) poster = withPoster.poster.trim();
  }
  if (!poster) {
    for (const video of videos) {
      if (!video.videoWidth || !video.videoHeight || video.readyState < 2) continue;
      try {
        const canvas = document.createElement('canvas');
        const scale = Math.min(1, 1280 / video.videoWidth);
        canvas.width = Math.round(video.videoWidth * scale);
        canvas.height = Math.round(video.videoHeight * scale);
        const context = canvas.getContext('2d');
        if (!context) continue;
        context.drawImage(video, 0, 0, canvas.width, canvas.height);
        poster = canvas.toDataURL('image/jpeg', 0.8);
        break;
      } catch {
        // 跨域限制时继续尝试页面元数据。
      }
    }
  }
  const metaContent = (selector: string): string | null => {
    const content = document.querySelector(selector)?.getAttribute('content') ?? '';
    return isHttp(content) ? content.trim() : null;
  };
  if (!mediaUrl) {
    mediaUrl = metaContent(
      'meta[property="og:video"],meta[property="og:video:url"],meta[property="og:video:secure_url"],meta[name="twitter:player:stream"]',
    );
  }
  if (!poster) {
    poster = metaContent('meta[property="og:image"],meta[name="twitter:image"]');
  }
  return {
    hasVideo: videos.length > 0 || Boolean(mediaUrl) || Boolean(document.querySelector('[data-testid="videoPlayer"], [class*="video-player"], [class*="videoPlayer"], meta[property="og:type"][content^="video"]')),
    durationMs: Number.isFinite(videos[0]?.duration) && videos[0].duration > 0
      ? Math.round(videos[0].duration * 1000) : null,
    mediaUrl,
    poster,
    pageUrl: location.href,
    pageTitle: document.title,
  };
}

/**
 * 首次保存小红书视频前的一次性隐私说明（注入页面执行）。
 * 用户点「同意并继续」resolve true；点「取消」、按 Esc 或 30 秒未操作 resolve false。
 * 必须自包含：函数体内不能引用模块作用域的运行时变量。
 */
export function showVideoCookieConsent(): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    const hostId = 'fullfold-video-consent';
    document.getElementById(hostId)?.remove();
    const host = document.createElement('div');
    host.id = hostId;
    host.style.cssText =
      'all: initial; position: fixed; inset: 0; z-index: 2147483001; display: flex; align-items: center; justify-content: center; background: rgba(10,10,12,0.42);';
    const root = host.attachShadow({ mode: 'open' });
    root.innerHTML =
      '<style>' +
      ':host{all:initial}' +
      '.ff-card{width:352px;max-width:calc(100vw - 48px);box-sizing:border-box;padding:18px 18px 14px;' +
      'border-radius:14px;background:#FFFFFF;color:#1D1D1F;border:1px solid rgba(0,0,0,0.08);' +
      'box-shadow:0 24px 60px rgba(0,0,0,0.28);font:13px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif}' +
      '@media (prefers-color-scheme: dark){.ff-card{background:#252528;color:#F5F5F7;border-color:rgba(255,255,255,0.14)}}' +
      '.ff-title{font-size:14px;font-weight:600;margin:0 0 8px}' +
      '.ff-body{margin:0;color:inherit;opacity:0.78;font-size:12.5px}' +
      '.ff-actions{display:flex;justify-content:flex-end;gap:8px;margin-top:14px}' +
      '.ff-btn{border:0;border-radius:8px;padding:7px 14px;font:inherit;font-size:12.5px;cursor:pointer}' +
      '.ff-cancel{background:rgba(127,127,127,0.14);color:inherit}' +
      '.ff-agree{background:#2F7CF6;color:#FFFFFF;font-weight:600}' +
      '</style>' +
      '<div class="ff-card" role="dialog" aria-modal="true" aria-label="Fullfold 视频登录态说明">' +
      '<p class="ff-title">把当前网站的登录状态借给 Fullfold？</p>' +
      '<p class="ff-body">部分网站的视频只有趁登录状态才能下载。点「同意并继续」后，扩展只读取<b>当前网站</b>的登录标记，' +
      '一次性交给桌面端并在内存中使用：不写入磁盘、不上传网络、不记录日志。' +
      '你可以随时取消；桌面端仍会保存视频条目，但下载可能失败。</p>' +
      '<div class="ff-actions">' +
      '<button type="button" class="ff-btn ff-cancel" data-action="cancel">取消</button>' +
      '<button type="button" class="ff-btn ff-agree" data-action="agree">同意并继续</button>' +
      '</div></div>';
    let timer = 0;
    let done = false;
    const finish = (value: boolean): void => {
      if (done) return;
      done = true;
      window.clearTimeout(timer);
      document.removeEventListener('keydown', onKey, true);
      host.remove();
      resolve(value);
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') finish(false);
    };
    timer = window.setTimeout(() => finish(false), 30_000);
    root.querySelector('[data-action="agree"]')?.addEventListener('click', () => finish(true));
    root.querySelector('[data-action="cancel"]')?.addEventListener('click', () => finish(false));
    root.querySelector('.ff-card')?.addEventListener('click', (event) => event.stopPropagation());
    document.addEventListener('keydown', onKey, true);
    host.addEventListener('click', () => finish(false));
    document.documentElement.appendChild(host);
  });
}
