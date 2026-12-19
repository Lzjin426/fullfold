/**
 * 弹窗顶部页面预览的轻量探测与展示辅助。
 *
 * `collectPagePreview` 会被 `chrome.scripting.executeScript` 序列化进当前标签页，
 * 因此必须完全自包含（不引用模块作用域），只读现有 DOM 元信息，不滚动、不点击、
 * 不发网络请求；取不到的字段一律留空，由弹窗回退通用占位与已有字段。
 */
import { tf } from './i18n';

export interface PagePreviewInfo {
  coverUrl?: string;
  author?: string;
  durationMs?: number;
  siteName?: string;
}

export function collectPagePreview(): PagePreviewInfo {
  const out: PagePreviewInfo = {};
  try {
    const absHttp = (raw: string | null | undefined): string | null => {
      const text = (raw ?? '').trim();
      if (!text) return null;
      try {
        const url = new URL(text, location.href);
        return /^https?:$/i.test(url.protocol) ? url.href : null;
      } catch {
        return null;
      }
    };
    const metaContent = (selector: string): string => {
      const node = document.querySelector(selector);
      return (node?.getAttribute('content') ?? '').trim();
    };

    let cover: string | null = null;
    for (const selector of [
      'meta[property="og:image:secure_url"]',
      'meta[property="og:image"]',
      'meta[name="og:image"]',
      'meta[name="twitter:image"]',
      'meta[property="twitter:image"]',
      'link[rel="image_src"]',
    ]) {
      const node = document.querySelector(selector);
      const url = absHttp(node?.getAttribute('content') ?? node?.getAttribute('href'));
      if (url) {
        cover = url;
        break;
      }
    }
    if (!cover) {
      const poster = document.querySelector('video[poster]')?.getAttribute('poster');
      cover = absHttp(poster);
    }
    if (!cover) {
      let best: { url: string; area: number } | null = null;
      const images = Array.from(document.images ?? []).slice(0, 80);
      for (const img of images) {
        const url = absHttp(img.currentSrc || img.getAttribute('src') || img.src);
        if (!url) continue;
        const width = img.naturalWidth || img.width || 0;
        const height = img.naturalHeight || img.height || 0;
        if (width > 0 && height > 0 && Math.max(width, height) < 96) continue;
        const area = width * height;
        if (!best || area > best.area) best = { url, area };
      }
      cover = best?.url ?? null;
    }
    if (cover) out.coverUrl = cover;

    const rawAuthor =
      metaContent('meta[name="author"]') ||
      metaContent('meta[property="article:author"]') ||
      metaContent('meta[property="og:article:author"]');
    const author = rawAuthor.replace(/\s+/g, ' ').trim();
    if (author && author.length <= 80 && !/^https?:\/\//i.test(author)) out.author = author;

    const durationRaw =
      metaContent('meta[property="video:duration"]') ||
      metaContent('meta[property="og:video:duration"]') ||
      metaContent('meta[itemprop="duration"]');
    const durationSeconds = Number(durationRaw);
    if (durationRaw && Number.isFinite(durationSeconds) && durationSeconds > 0) {
      out.durationMs = Math.round(durationSeconds * 1000);
    } else {
      const video = document.querySelector('video');
      const seconds = video && Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0;
      if (seconds > 0) out.durationMs = Math.round(seconds * 1000);
    }

    const siteName = metaContent('meta[property="og:site_name"]');
    if (siteName && siteName.length <= 60) out.siteName = siteName;
  } catch {
    // 受保护页面或受限 DOM：安静返回已读到的字段，由弹窗回退。
  }
  return out;
}

/** 把真实视频时长格式化成「2 分钟 / 35 秒」；不可用时返回空串，不编造阅读时长。 */
export function formatDurationLabel(durationMs: number | null | undefined): string {
  if (typeof durationMs !== 'number' || !Number.isFinite(durationMs) || durationMs <= 0) return '';
  const totalSeconds = Math.max(1, Math.round(durationMs / 1000));
  if (totalSeconds < 60) return tf('{0} 秒', totalSeconds);
  return tf('{0} 分钟', Math.max(1, Math.round(totalSeconds / 60)));
}
