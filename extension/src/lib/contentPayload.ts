/**
 * content script 消息载荷的纯构造/清洗逻辑（后台与单测共用）。
 */
import { t, tf } from './i18n';
import type { CollectedPageImage } from './collect';
import { resolveOriginalImageUrl } from './imageResolve';
import type { CaptureOptions } from './payload';
import type { ImagesCapturePayload } from './types';

export function cleanDimension(value: unknown): number {
  const num = Number(value);
  return Number.isFinite(num) && num > 0 ? Math.round(num) : 0;
}

export function cleanText(value: unknown, max = 500): string {
  return typeof value === 'string' ? value.replace(/\s+/g, ' ').trim().slice(0, max) : '';
}

export function sanitizeCaptureOptions(raw: unknown): CaptureOptions {
  if (typeof raw !== 'object' || raw === null) return {};
  const value = raw as { tags?: unknown; folders?: unknown; note?: unknown };
  const options: CaptureOptions = {};
  if (Array.isArray(value.tags)) {
    const tags = value.tags.filter((tag): tag is string => typeof tag === 'string' && tag.trim().length > 0);
    if (tags.length > 0) options.tags = tags;
  }
  if (Array.isArray(value.folders)) {
    const folders = value.folders.filter(
      (folder): folder is string => typeof folder === 'string' && folder.trim().length > 0,
    );
    if (folders.length > 0) options.folders = folders;
  }
  if (typeof value.note === 'string' && value.note.trim().length > 0) options.note = value.note;
  return options;
}

/** 清理消息里的降级候选：只留 http/https、去重、排除主 URL，按原顺序保留。 */
function cleanFallbackUrls(raw: unknown, primary: string, pageUrl: string): string[] {
  if (!Array.isArray(raw)) return [];
  const out: string[] = [];
  for (const item of raw) {
    if (typeof item !== 'string' || !item.trim()) continue;
    const resolved = resolveOriginalImageUrl(item.trim(), pageUrl);
    if (!/^https?:\/\//i.test(resolved) || resolved === primary || out.includes(resolved)) continue;
    out.push(resolved);
    if (out.length >= 16) break;
  }
  return out;
}

/** 画廊勾选列表：升级原图规则、跳过非法地址、按升级后 URL 去重，保留站点元数据与降级候选。 */
export function collectGalleryImages(rawList: unknown[], pageUrl: string): CollectedPageImage[] {
  const byUrl = new Map<string, CollectedPageImage>();
  for (const raw of rawList) {
    if (typeof raw !== 'object' || raw === null) continue;
    const record = raw as Record<string, unknown>;
    if (typeof record.url !== 'string' || !record.url.trim()) continue;
    const upgraded = resolveOriginalImageUrl(record.url, pageUrl);
    if (!/^https?:\/\//i.test(upgraded)) continue;
    const fallbackUrls = cleanFallbackUrls(record.fallbackUrls, upgraded, pageUrl);
    const existing = byUrl.get(upgraded);
    if (existing) {
      if (fallbackUrls.length > 0) {
        existing.fallbackUrls = Array.from(new Set([...(existing.fallbackUrls ?? []), ...fallbackUrls]));
      }
      if (!existing.previewUrl && typeof record.previewUrl === 'string' && record.previewUrl.trim()) {
        existing.previewUrl = record.previewUrl.trim();
      }
      continue;
    }
    const image: CollectedPageImage = {
      url: upgraded,
      ...(fallbackUrls.length > 0 ? { fallbackUrls } : {}),
      alt: cleanText(record.alt, 300),
      caption: cleanText(record.caption, 500),
      width: cleanDimension(record.width),
      height: cleanDimension(record.height),
    };
    if (typeof record.author === 'string' && record.author.trim()) image.author = record.author.trim();
    if (typeof record.sourceUrl === 'string' && record.sourceUrl.trim()) image.sourceUrl = record.sourceUrl.trim();
    const publishedAt = record.publishedAt ?? record.published_at;
    if (typeof publishedAt === 'string' && publishedAt.trim()) image.publishedAt = publishedAt.trim();
    if (record.exif && typeof record.exif === 'object') {
      image.exif = record.exif as CollectedPageImage['exif'];
    }
    if (typeof record.previewUrl === 'string' && record.previewUrl.trim()) {
      image.previewUrl = record.previewUrl.trim();
    }
    const liveVideo = record.liveVideoUrl ?? record.live_video_url;
    if (typeof liveVideo === 'string' && liveVideo.trim()) {
      image.liveVideoUrl = liveVideo.trim();
    }
    if (typeof record.liveVideoDataBase64 === 'string' && record.liveVideoDataBase64.trim()) {
      image.liveVideoDataBase64 = record.liveVideoDataBase64.trim();
    }
    byUrl.set(upgraded, image);
  }
  return [...byUrl.values()];
}

const SCREENSHOT_DATA_URL_RE = /^data:image\/(png|jpe?g|webp);base64,/i;
export const MAX_SCREENSHOT_DATA_URL_CHARS = 48 * 1024 * 1024;

export interface ScreenshotPayloadInput {
  dataUrl: unknown;
  pageUrl: string;
  pageTitle: string;
  alt: unknown;
  width: unknown;
  height: unknown;
}

export function buildScreenshotPayload(
  input: ScreenshotPayloadInput,
): { payload?: ImagesCapturePayload; error?: string } {
  const dataUrl = typeof input.dataUrl === 'string' ? input.dataUrl.trim() : '';
  const match = SCREENSHOT_DATA_URL_RE.exec(dataUrl);
  if (!match) return { error: t('截图数据无效，请重试。') };
  if (dataUrl.length > MAX_SCREENSHOT_DATA_URL_CHARS) {
    return { error: t('截图体积过大，请缩小选区后重试。') };
  }
  const rawKind = match[1]!.toLowerCase();
  const ext = rawKind === 'png' ? 'png' : rawKind === 'webp' ? 'webp' : 'jpg';
  const pageTitle = input.pageTitle || '';
  const alt = cleanText(input.alt, 300) || tf('{0} · 网页截图', pageTitle || t('网页截图'));
  const filename = `fullfold-screenshot-${Date.now()}.${ext}`;
  const syntheticUrl = `https://fullfold.local/screenshots/${filename}`;
  const site = (() => {
    try {
      return new URL(input.pageUrl).hostname;
    } catch {
      return '';
    }
  })();
  return {
    payload: {
      kind: 'images',
      source: {
        url: input.pageUrl,
        title: pageTitle || site,
        site,
        author: null,
        published_at: null,
        excerpt: null,
      },
      images: [
        {
          url: syntheticUrl,
          alt,
          caption: '',
          width: cleanDimension(input.width),
          height: cleanDimension(input.height),
          role: 'cover',
          data_base64: dataUrl,
        },
      ],
    },
  };
}
