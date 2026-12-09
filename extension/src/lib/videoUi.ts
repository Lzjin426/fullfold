/** 轻量视频 UI 的纯函数：流媒体边界、清晰度选项与混排摘要（无 chrome 依赖）。 */
import { formatBytes, type VideoCandidate, type VideoVariant } from './video';
import { isWechatUrl } from './sites/wechatUrl';

const STREAMING_HOSTS = [
  'youtube.com',
  'youtu.be',
  'bilibili.com',
  'b23.tv',
  'vimeo.com',
  'iqiyi.com',
  'v.qq.com',
  'youku.com',
  'netflix.com',
];

function hostMatches(host: string, domain: string): boolean {
  return host === domain || host.endsWith(`.${domain}`);
}

/**
 * 保存文章时跳过视频发现与前置下载：
 * DRM 流媒体站点拉不到 MP4；公众号内嵌的是视频号 blob/m3u8，同样拉不到，
 * 强行走视频流程只会拖慢甚至阻断整篇保存。
 */
export function skipsArticleVideos(url: string): boolean {
  return isStreamingSite(url) || isWechatUrl(url);
}

/** 已知需要 DRM/流媒体、不能直接拉取 MP4 的站点。 */
export function isStreamingSite(url: string): boolean {
  try {
    const host = new URL(url).hostname.toLowerCase();
    return STREAMING_HOSTS.some((domain) => hostMatches(host, domain));
  } catch {
    return false;
  }
}

export function highestVariant(video: VideoCandidate): VideoVariant | null {
  return video.variants?.[0] ?? null;
}

export function variantResolution(variant: VideoVariant | null): string {
  if (!variant) return 'MP4 视频';
  if (variant.height > 0) return `${variant.height}p`;
  if (variant.width > 0) return `${variant.width}px`;
  return 'MP4 视频';
}

/** 码率 × 时长估算体积；未知时返回 0。 */
export function estimatedVariantBytes(variant: VideoVariant | null, duration: number): number {
  if (!variant || !(variant.bitrate > 0) || !(duration > 0)) return 0;
  return Math.round((variant.bitrate * duration) / 8);
}

export function variantOptionLabel(variant: VideoVariant, duration: number): string {
  const bytes = estimatedVariantBytes(variant, duration);
  const resolution = variantResolution(variant);
  return bytes > 0 ? `${resolution} · 约 ${formatBytes(bytes)}` : resolution;
}

/** 选择离目标清晰度最近的档位：先按高度差，其次按码率；目标为空时取最高。 */
export function nearestVariant(variants: VideoVariant[], targetHeight?: number | null): VideoVariant | null {
  if (variants.length === 0) return null;
  if (!targetHeight || targetHeight <= 0) return variants[0] ?? null;
  let best = variants[0]!;
  let bestGap = Math.abs(best.height - targetHeight);
  for (const variant of variants.slice(1)) {
    const gap = Math.abs(variant.height - targetHeight);
    if (gap < bestGap || (gap === bestGap && variant.bitrate > best.bitrate)) {
      best = variant;
      bestGap = gap;
    }
  }
  return best;
}

export function chosenVariant(video: VideoCandidate, targetHeight?: number | null): VideoVariant | null {
  return nearestVariant(video.variants ?? [], targetHeight);
}

/** 混排选择摘要：「已选 2 项（1 视频 · 1 图片）」；0 项返回空串。 */
export function mediaSummary(videos: number, images: number): string {
  const total = videos + images;
  if (total === 0) return '';
  const parts: string[] = [];
  if (videos > 0) parts.push(`${videos} 视频`);
  if (images > 0) parts.push(`${images} 图片`);
  return `已选 ${total} 项（${parts.join(' · ')}）`;
}
