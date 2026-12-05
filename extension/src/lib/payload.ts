import type {
  ArticleCapturePayload,
  ArticlePayloadImage,
  CapturePayload,
  CaptureSource,
  ImageRole,
  ImagesCapturePayload,
} from './types';
import type { CollectedPageImage } from './collect';

export const MAX_IMAGES_PER_CAPTURE = 50;
export const MAX_BODY_BYTES = 64 * 1024 * 1024;
export const MAX_MARKDOWN_BYTES = 1024 * 1024;
export const MAX_HTML_BYTES = 16 * 1024 * 1024;

export interface CaptureOptions {
  tags?: string[];
  folders?: string[];
  note?: string;
}

export function sourceFromPage(pageUrl: string, pageTitle: string): CaptureSource {
  let site = '';
  try {
    site = new URL(pageUrl).hostname;
  } catch {
    site = '';
  }
  return {
    url: pageUrl,
    title: pageTitle || site,
    site,
    author: null,
    published_at: null,
    excerpt: null,
  };
}

export function buildImagesPayload(
  source: CaptureSource,
  images: CollectedPageImage[],
  role: ImageRole = 'cover',
  options?: CaptureOptions,
): ImagesCapturePayload {
  const payload: ImagesCapturePayload = {
    kind: 'images',
    source,
    images: images.slice(0, MAX_IMAGES_PER_CAPTURE).map((img) => ({
      url: img.url,
      alt: img.alt ?? '',
      caption: img.caption ?? '',
      width: Math.max(0, Math.round(img.width || 0)),
      height: Math.max(0, Math.round(img.height || 0)),
      role,
    })),
  };
  applyOptions(payload, options);
  return payload;
}

/** 中英混排的粗估：中文约 400 字/分钟，英文约 220 词/分钟，向上取整且至少 1 分钟。 */
export function readMinutes(text: string): number {
  const cjk = (text.match(/[\u3400-\u9fff\uf900-\ufaff]/g) ?? []).length;
  const words = (text.match(/[A-Za-z0-9_]+/g) ?? []).length;
  const minutes = cjk / 400 + words / 220;
  return Math.max(1, Math.ceil(minutes));
}

export interface ExtractedArticle {
  markdown: string;
  html: string;
  text: string;
  cover: string | null;
  inlineImages: string[];
}

export function buildArticlePayload(
  source: CaptureSource,
  extracted: ExtractedArticle,
  options?: CaptureOptions,
): ArticleCapturePayload {
  const images: ArticlePayloadImage[] = [];
  const seen = new Set<string>();
  const add = (rawUrl: string, role: ImageRole): void => {
    const hashAt = rawUrl.indexOf('#');
    const url = hashAt >= 0 ? rawUrl.slice(0, hashAt) : rawUrl;
    if (!url || seen.has(url) || images.length >= MAX_IMAGES_PER_CAPTURE) return;
    seen.add(url);
    images.push({ url, role });
  };

  if (extracted.cover) add(extracted.cover, 'cover');
  for (const url of extracted.inlineImages) add(url, 'inline');

  const payload: ArticleCapturePayload = {
    kind: 'article',
    source,
    article: {
      markdown: extracted.markdown,
      html: extracted.html,
      text: extracted.text,
      reading_min: readMinutes(extracted.text),
    },
    images,
  };
  applyOptions(payload, options);
  return payload;
}

function applyOptions(payload: CapturePayload, options?: CaptureOptions): void {
  if (!options) return;
  if (options.tags && options.tags.length > 0) payload.tags = options.tags;
  if (options.folders && options.folders.length > 0) payload.folders = options.folders;
  if (options.note && options.note.trim().length > 0) payload.note = options.note.trim();
}

function utf8Bytes(value: string): number {
  return new TextEncoder().encode(value).byteLength;
}

/** 按契约 §1.1 的限制做本地预检；返回中文错误说明，通过则返回 null。 */
export function checkPayloadLimits(payload: CapturePayload): string | null {
  if (payload.kind === 'images' && payload.images.length > MAX_IMAGES_PER_CAPTURE) {
    return `单次最多 ${MAX_IMAGES_PER_CAPTURE} 张图片。`;
  }
  if (payload.kind === 'article') {
    if (utf8Bytes(payload.article.markdown) > MAX_MARKDOWN_BYTES) {
      return '文章 Markdown 超过 1MB，已停止发送。';
    }
    if (utf8Bytes(payload.article.html) > MAX_HTML_BYTES) {
      return '文章 HTML 超过 16MB，已停止发送。';
    }
  }
  if (utf8Bytes(JSON.stringify(payload)) > MAX_BODY_BYTES) {
    return '请求体超过 64MB，已停止发送。';
  }
  return null;
}
