/**
 * 正文原位视频（契约 #78）：提取层内部表示 + Markdown 标签 + 载荷映射。
 *
 * 全站统一约定：
 * - 视频原本出现的位置输出独立段落 `<video data-ff-id="vN" poster="https://…"></video>`；
 *   只有 http(s) 封面才写进 `poster`，canvas 截帧（base64）只走载荷的 `poster_data_base64`；
 * - `id` 在一条剪藏条目内唯一（v1、v2……），与载荷 `videos[].id` 严格一一对应；
 * - 视频字节绝不经过扩展，桌面端按 `media_url` / 页面地址自行下载。
 */
import type { AttachedVideoItem, VideoPlatform } from './types';

/** canvas 截帧封面上限：512 KiB（按 data URL 字符数近似，base64 无多字节问题）。 */
export const MAX_POSTER_DATA_CHARS = 512 * 1024;

/**
 * 单篇正文原位视频上限：超过 24 个的视频不再生成标签、也不进载荷，
 * 保证 Markdown 里的 `<video data-ff-id>` 与 `videos[]` 永远一一对应。
 */
export const MAX_ARTICLE_VIDEOS = 24;

/** 去掉会破坏 Markdown/HTML 属性与日志的控制字符（\0、CR、LF）。 */
export function stripControlChars(value: string): string {
  return value.replace(/[\0\r\n]/g, '');
}

/** 提取层内部表示（camelCase）；写载荷时映射为 `AttachedVideoItem`（snake_case）。 */
export interface ExtractedVideo {
  /** 条目内唯一编号：v1、v2…… */
  id: string;
  /** 视频所在精确原页。 */
  pageUrl: string;
  mediaUrl?: string;
  poster?: string;
  posterDataBase64?: string;
  platform?: VideoPlatform;
  durationMs?: number;
  width?: number;
  height?: number;
  expectedBytes?: number;
  isGif?: boolean;
}

/** 只认 http(s)：blob:/data:/javascript: 一律不算可下载直链或封面。 */
export function isHttpMediaUrl(value: unknown): value is string {
  return typeof value === 'string' && /^https?:\/\//i.test(value.trim());
}

/** canvas 截帧：必须是 JPEG data URL 且不超过 512 KiB。 */
export function isPosterDataUrl(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    /^data:image\/jpeg;base64,/i.test(value) &&
    value.length <= MAX_POSTER_DATA_CHARS
  );
}

function escapeTagAttr(value: string): string {
  return stripControlChars(value).replace(/"/g, '%22').replace(/</g, '%3C').replace(/>/g, '%3E');
}

/** 生成正文原位标签：封面只在是 http(s) 时才写进 poster。 */
export function videoTag(video: { id: string; poster?: string | null }): string {
  const poster = isHttpMediaUrl(video.poster)
    ? ` poster="${escapeTagAttr(video.poster.trim())}"`
    : '';
  return `<video data-ff-id="${escapeTagAttr(video.id)}"${poster}></video>`;
}

/**
 * 稳定来源身份：取平台 + 媒体/封面 URL 的 origin+pathname（丢弃会轮换的签名查询串）。
 * 认不出可稳定定位的地址时返回 undefined，绝不用出场顺序冒充身份。
 */
export function videoSourceKey(video: {
  mediaUrl?: string;
  poster?: string;
  platform?: VideoPlatform;
}): string | undefined {
  const raw = isHttpMediaUrl(video.mediaUrl)
    ? video.mediaUrl.trim()
    : isHttpMediaUrl(video.poster)
      ? video.poster.trim()
      : '';
  if (!raw) return undefined;
  try {
    const url = new URL(raw);
    return `${video.platform ?? ''}:${url.origin}${url.pathname}`;
  } catch {
    return undefined;
  }
}

/** 提取层 → 载荷：非 http(s) 直链/封面与超大 base64 封面一律剥离，最多 24 条。 */
export function toAttachedVideoItems(videos: readonly ExtractedVideo[]): AttachedVideoItem[] {
  return videos.slice(0, MAX_ARTICLE_VIDEOS).map((video) => {
    const sourceKey = videoSourceKey(video);
    return {
      id: stripControlChars(video.id),
      ...(sourceKey ? { source_key: stripControlChars(sourceKey) } : {}),
      page_url: stripControlChars(video.pageUrl),
    ...(isHttpMediaUrl(video.mediaUrl)
      ? { media_url: stripControlChars(video.mediaUrl.trim()) }
      : {}),
    ...(isHttpMediaUrl(video.poster) ? { poster: stripControlChars(video.poster.trim()) } : {}),
    ...(isPosterDataUrl(video.posterDataBase64)
      ? { poster_data_base64: video.posterDataBase64 }
      : {}),
    ...(video.platform ? { platform: video.platform } : {}),
    ...(Number.isFinite(video.durationMs) && (video.durationMs ?? 0) > 0
      ? { duration_ms: Math.round(video.durationMs as number) }
      : {}),
    ...(Number.isFinite(video.width) && (video.width ?? 0) > 0
      ? { width: Math.round(video.width as number) }
      : {}),
    ...(Number.isFinite(video.height) && (video.height ?? 0) > 0
      ? { height: Math.round(video.height as number) }
      : {}),
    ...(Number.isFinite(video.expectedBytes) && (video.expectedBytes ?? 0) > 0
      ? { expected_bytes: Math.round(video.expectedBytes as number) }
      : {}),
      ...(video.isGif ? { is_gif: true } : {}),
    };
  });
}
