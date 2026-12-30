/**
 * 图片素材站（Unsplash / Pinterest）统一策略与载荷转换单一真相源：
 * - 页面类型 → 保存模式：单图作品页直接进「图像」，列表页进入挑图；
 * - 页内定向提取 / 站点适配器提取 → 标准图片载荷的来源与单图元数据；
 * - 不生成文章、不把预览图当原图，供后台、弹窗与页内路由共用。
 */
import type { ExtractedArticle } from './article';
import type { CollectedPageImage } from './collect';
import type { CaptureSource } from './types';
import { isUsablePerImageSourceUrl, normalizeShareUrl } from './canonicalUrl';
import { withPrivateSourceUrl } from './payload';

export type ImageSiteId = 'unsplash' | 'pinterest';
export type ImageSiteSaveMode = 'detail' | 'list';

/** 页内一键收图类 kind（与 inlineClip 的 InlineCaptureKind 子集一致）。 */
export type ImageSiteCaptureKind =
  | 'unsplash-photo'
  | 'unsplash-card'
  | 'pinterest-pin'
  | 'pinterest-card';

const IMAGE_SITE_CAPTURE_KINDS: ReadonlySet<string> = new Set<ImageSiteCaptureKind>([
  'unsplash-photo',
  'unsplash-card',
  'pinterest-pin',
  'pinterest-card',
]);

export function isImageSiteId(siteId: string | null | undefined): siteId is ImageSiteId {
  return siteId === 'unsplash' || siteId === 'pinterest';
}

export function isImageSiteSource(raw: string): boolean {
  try {
    return /(?:^|\.)(?:unsplash\.com|pinterest\.[a-z]{2,3}(?:\.[a-z]{2})?)$/i.test(new URL(raw).hostname);
  } catch {
    return false;
  }
}

/** Only CDN URLs whose requested image is full-size and uncropped can be sent as originals. */
export function isImageSiteOriginalUrl(raw: string): boolean {
  try {
    const { protocol, hostname, pathname, searchParams } = new URL(raw);
    if (protocol !== 'https:') return false;
    const host = hostname.toLowerCase();
    // Unsplash+ 签名链接（plus.unsplash.com 的 premium_photo-/premium_vector-）签名覆盖
    // w/fit 等参数，不能删参数校验；只要是作品路径就按可取得的最高质量地址接受，
    // 让真实网络错误（403/404/超限）如实上报，而不是误报「没有找到原图」。
    if (host === 'plus.unsplash.com') {
      return /^\/(?:premium_photo|premium_vector)-[^/]+/i.test(pathname);
    }
    if (['w', 'h', 'ar', 'rect', 'crop', 'fit', 'dpr', 'trim'].some((key) => searchParams.has(key))) {
      return false;
    }
    if (host === 'images.unsplash.com') {
      return /^\/(?:(?:premium_)?photo-|premium_(?:photo|vector)-)/i.test(pathname);
    }
    return /(?:^|\.)pinimg\.com$/i.test(host) && pathname.startsWith('/originals/');
  } catch {
    return false;
  }
}

export function isImageSiteCaptureKind(kind: string): kind is ImageSiteCaptureKind {
  return IMAGE_SITE_CAPTURE_KINDS.has(kind);
}

/**
 * 图片来源站保存模式：
 * - Unsplash photo / Pinterest pin 是明确的单图作品 → detail；
 * - Unsplash gallery/collection、Pinterest board 没有唯一目标 → list（进入挑图）；
 * - 其它页面返回 null，沿用原有文章/视频语义。
 */
export function imageSiteSaveMode(
  siteId: string | null | undefined,
  pageKind: string | null | undefined,
  mediaKind?: string | null,
): ImageSiteSaveMode | null {
  if (siteId === 'unsplash') {
    if (pageKind === 'photo') return 'detail';
    if (pageKind === 'gallery' || pageKind === 'collection') return 'list';
    return null;
  }
  if (siteId === 'pinterest') {
    if (pageKind === 'pin') return mediaKind === 'video' ? null : 'detail';
    if (pageKind === 'board' || pageKind === 'list') return 'list';
    return null;
  }
  return null;
}

/** 单图元数据（作者 / 原页 / EXIF）在载荷里的来源页覆盖。 */
export interface ImageTaskSourceMeta {
  url?: string;
  title?: string;
  site?: string;
  author?: string | null;
  published_at?: string | null;
  excerpt?: string | null;
  private_url?: string | null;
}

export function sourceFromExtractedArticle(
  article: ExtractedArticle,
  pageUrl: string,
  pageTitle = '',
): CaptureSource {
  const rawUrl = (article.sourceUrl !== undefined ? article.sourceUrl : pageUrl || '').trim();
  const url = normalizeShareUrl(rawUrl);
  let host = '';
  try {
    host = new URL(url).hostname;
  } catch {
    host = '';
  }
  return withPrivateSourceUrl({
    url,
    title: article.title || pageTitle || host,
    site: article.site || host,
    author: article.author ?? null,
    published_at: article.published_at ?? null,
    excerpt: article.excerpt ?? null,
  }, article.privateSourceUrl);
}

function httpUrl(value: string | null | undefined): string | null {
  const raw = (value ?? '').trim();
  return /^https?:\/\//i.test(raw) ? raw : null;
}

/**
 * 把站点提取出的文章结构（页内卡片/详情/站点适配器）转成图像入库模型：
 * 主图无裁切地址 + 标题 + 作者 + 作品原页 + 拍摄参数；不携带正文与快照。
 */
export function imagesFromExtractedArticle(
  article: ExtractedArticle,
  pageUrl: string,
): CollectedPageImage[] {
  const urls: string[] = [];
  const add = (raw: string | null | undefined): void => {
    const url = httpUrl(raw);
    if (!url || urls.includes(url)) return;
    urls.push(url);
  };
  add(article.cover);
  for (const raw of article.inlineImages ?? []) add(raw);
  const title = (article.title ?? '').trim();
  const fallbackSource = (article.sourceUrl ?? pageUrl ?? '').trim();
  const usableFallback = isUsablePerImageSourceUrl(fallbackSource)
    ? normalizeShareUrl(fallbackSource)
    : undefined;
  return urls.map((url) => {
    const meta = article.imageMeta?.[url];
    const author = (meta?.author ?? article.author ?? '').trim() || undefined;
    const publishedAt =
      (meta?.publishedAt ?? article.published_at ?? '').trim() || undefined;
    const metaSource = normalizeShareUrl(meta?.sourceUrl ?? '');
    // 单图来源必须是该作品自己的原页；图片站的首页/搜索/作者/列表/图板页绝不兜底写入。
    const sourceUrl =
      metaSource && isUsablePerImageSourceUrl(metaSource) ? metaSource : usableFallback;
    return {
      url,
      alt: title,
      caption: '',
      width: 0,
      height: 0,
      ...(author ? { author } : {}),
      ...(sourceUrl ? { sourceUrl } : {}),
      ...(publishedAt ? { publishedAt } : {}),
      ...(meta?.exif ? { exif: meta.exif } : {}),
    };
  });
}

/** 图片任务来源元数据兜底合并：只覆盖显式提供的字段。 */
export function applyImageTaskSourceMeta(
  source: CaptureSource,
  meta: ImageTaskSourceMeta | null | undefined,
): CaptureSource {
  if (!meta) return source;
  let base = source;
  const url = normalizeShareUrl(meta.url ?? '');
  if (url && url !== source.url) {
    let host = '';
    try {
      host = new URL(url).hostname;
    } catch {
      host = source.site;
    }
    base = { ...source, url, site: host || source.site };
  }
  return {
    ...base,
    ...(meta.title?.trim() ? { title: meta.title.trim() } : {}),
    ...(meta.site?.trim() ? { site: meta.site.trim() } : {}),
    ...(meta.author !== undefined ? { author: meta.author } : {}),
    ...(meta.published_at !== undefined ? { published_at: meta.published_at } : {}),
    ...(meta.excerpt !== undefined ? { excerpt: meta.excerpt } : {}),
    ...(meta.private_url !== undefined ? { private_url: meta.private_url } : {}),
  };
}
