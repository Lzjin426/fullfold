import { t, tf } from './i18n';
import { normalizeShareUrl } from './canonicalUrl';
import { xhsPrivateOpenUrl } from './sites/xhsUrl';
import type {
  ArticleCapturePayload,
  ArticlePayloadImage,
  AttachedVideoItem,
  CapturePayload,
  CaptureSource,
  ImageRole,
  ImagesCapturePayload,
} from './types';
import type { CollectedPageImage } from './collect';
import type { ExtractedArticle as PageArticle } from './article';
import type { ExtractedVideo } from './inlineVideo';
import { validateTemplateLimits, type ClipTemplate } from './templates';
import { MAX_ARTICLE_VIDEOS, isHttpMediaUrl, toAttachedVideoItems } from './inlineVideo';

export const MAX_PAGE_IMAGES = 50;
export const MAX_ARTICLE_IMAGES = 500;
/** @deprecated 旧名称仅用于页面批量存图；文章图片请用 MAX_ARTICLE_IMAGES。 */
export const MAX_IMAGES_PER_CAPTURE = MAX_PAGE_IMAGES;
export const MAX_BODY_BYTES = 64 * 1024 * 1024;
export const MAX_MARKDOWN_BYTES = 1024 * 1024;
export const MAX_HTML_BYTES = 16 * 1024 * 1024;

export interface CaptureOptions {
  tags?: string[];
  folders?: string[];
  note?: string;
  /** 文章捕获时随载荷上传的站点图标（64×64 PNG data URL）；为空表示不采集。 */
  siteIcon?: string | null;
  /** 文章捕获时随载荷上传的作者头像（96×96 PNG data URL）；为空表示不采集。 */
  authorAvatar?: string | null;
}

/** 仅在能提取到小红书笔记最小打开参数时附加私有字段；其它站点/普通网页绝不携带。 */
export function withPrivateSourceUrl(
  source: CaptureSource,
  ...candidates: Array<string | null | undefined>
): CaptureSource {
  const privateUrl = candidates
    .map((candidate) => xhsPrivateOpenUrl(candidate ?? ''))
    .find(Boolean);
  return privateUrl ? { ...source, private_url: privateUrl } : source;
}

export function sourceFromPage(
  pageUrl: string,
  pageTitle: string,
  privateSourceRaw?: string | null,
): CaptureSource {
  const normalizedUrl = normalizeShareUrl(pageUrl) || pageUrl.trim();
  let site = '';
  try {
    site = new URL(normalizedUrl).hostname;
  } catch {
    site = '';
  }
  return withPrivateSourceUrl({
    url: normalizedUrl,
    title: pageTitle || site,
    site,
    author: null,
    published_at: null,
    excerpt: null,
  }, privateSourceRaw);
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
    images: images.slice(0, MAX_PAGE_IMAGES).map((img) => ({
      url: img.url,
      alt: img.alt ?? '',
      caption: img.caption ?? '',
      width: Math.max(0, Math.round(img.width || 0)),
      height: Math.max(0, Math.round(img.height || 0)),
      role,
      ...(img.fallbackUrls && img.fallbackUrls.length > 0
        ? { fallback_urls: Array.from(new Set(img.fallbackUrls.filter((url) => url && url !== img.url))) }
        : {}),
      ...(img.author?.trim() ? { author: img.author.trim() } : {}),
      ...(img.sourceUrl?.trim() ? { source_url: img.sourceUrl.trim() } : {}),
      ...(img.publishedAt?.trim() ? { published_at: img.publishedAt.trim() } : {}),
      ...(img.exif ? { exif: img.exif } : {}),
      ...(img.liveVideoUrl && /^https?:\/\//i.test(img.liveVideoUrl.trim())
        ? { live_video_url: img.liveVideoUrl.trim() }
        : {}),
      ...(img.liveVideoDataBase64 ? { live_video_data_base64: img.liveVideoDataBase64 } : {}),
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
  /** 快照样式背景装饰图；随载荷尝试下载，失败不计入正文缺图。 */
  snapshotBackgroundImages?: string[];
  /** 正文原位视频；封面（http(s)）会并入载荷图片，供浏览器登录态本地化。 */
  videos?: ExtractedVideo[];
  /** 每张图片主 URL 对应的降级候选（按质量顺序）。 */
  imageFallbacks?: Record<string, string[]>;
  /** 每张图片主 URL 对应的单图元数据（作者 / 原页 / EXIF / 实况伴生视频）。 */
  imageMeta?: Record<
    string,
    {
      author?: string | null;
      sourceUrl?: string | null;
      publishedAt?: string | null;
      exif?: import('./types').CaptureExif | null;
      liveVideoUrl?: string | null;
    }
  >;
  /** 仅本机私有打开链接（小红书最小 token）；不进公开来源/快照。 */
  privateSourceUrl?: string;
  /** 可选三类模板；缺省保持普通正文。 */
  template?: ClipTemplate;
}

/** 文章图片候选计划：先封面后正文图，去重后截断到单篇上限。 */
export interface ArticleImagePlan {
  /** 去重后的全部候选（截断前）。 */
  all: Array<{ url: string; role: ImageRole }>;
  /** 实际进入载荷的前 N 张。 */
  kept: Array<{ url: string; role: ImageRole }>;
}

/** 载荷边界再预检一次：任何超限/非法模板都不发送，正文、快照与配图保持原样。 */
export function validTemplateForPayload(template: ClipTemplate | null | undefined): ClipTemplate | undefined {
  if (!template) return undefined;
  try {
    return validateTemplateLimits(template) ? template : undefined;
  } catch {
    return undefined;
  }
}

export function planArticleImages(extracted: ExtractedArticle): ArticleImagePlan {
  const all: Array<{ url: string; role: ImageRole }> = [];
  const seen = new Set<string>();
  const add = (rawUrl: string, role: ImageRole): void => {
    const hashAt = rawUrl.indexOf('#');
    const url = hashAt >= 0 ? rawUrl.slice(0, hashAt) : rawUrl;
    if (!url || seen.has(url)) return;
    seen.add(url);
    all.push({ url, role });
  };

  const template = validTemplateForPayload(extracted.template);
  if (extracted.cover) add(extracted.cover, 'cover');
  for (const url of extracted.inlineImages) add(url, 'inline');
  // 模板图片与正文同队列本地化；即使调用方未预先把它们并入 inlineImages 也不漏下。
  if (template?.kind === 'product') {
    for (const image of template.images) add(image.url, 'inline');
  }
  // 视频封面按正文内联图下载：浏览器登录态直拉字节，后端落盘后重写 `<video poster>`。
  // 纯视频无配图时第一张封面就是条目封面；已经有配图文章绝不被视频封面顶替。
  for (const video of extracted.videos ?? []) {
    if (isHttpMediaUrl(video.poster)) add(video.poster, 'inline');
  }
  // 快照样式背景图排最后：需要时留给快照视图保真，失败只算快照装饰缺失。
  for (const url of extracted.snapshotBackgroundImages ?? []) add(url, 'snapshot');
  return { all, kept: all.slice(0, MAX_ARTICLE_IMAGES) };
}

/** 单篇候选图片与上限：`total` 为去重后总数，`kept` 为实际保留数。 */
export function articleImageStats(extracted: ExtractedArticle): { total: number; kept: number } {
  const plan = planArticleImages(extracted);
  return { total: plan.all.length, kept: plan.kept.length };
}

/** 图片超出单篇上限的提示文案；未超限返回空串。与「下载失败」是不同原因。 */
export function articleImageOverflowNotice(total: number, kept: number): string {
  if (total <= kept) return '';
  return tf('本页共 {0} 张图片，超出单篇 {1} 张上限，已保存 {2} 张', total, MAX_ARTICLE_IMAGES, kept);
}

/** 超出单篇上限且进入离线队列时的提示文案；未超限返回空串。 */
export function articleImageQueuedNotice(total: number, kept: number): string {
  if (total <= kept) return '';
  return tf('本页共 {0} 张图片，超出单篇 {1} 张上限，仅前 {2} 张进入待同步队列', total, MAX_ARTICLE_IMAGES, kept);
}

export function buildArticlePayload(
  sourceInput: CaptureSource,
  extracted: ExtractedArticle,
  options?: CaptureOptions,
): ArticleCapturePayload {
  const source = withPrivateSourceUrl(sourceInput, extracted.privateSourceUrl);
  const template = validTemplateForPayload(extracted.template);
  const images: ArticlePayloadImage[] = planArticleImages({ ...extracted, template }).kept.map(({ url, role }) => {
    const fallbacks = Array.from(
      new Set((extracted.imageFallbacks?.[url] ?? []).filter((item) => item && item !== url)),
    );
    const meta = extracted.imageMeta?.[url];
    const liveVideoUrl =
      typeof meta?.liveVideoUrl === 'string' && /^https?:\/\//i.test(meta.liveVideoUrl.trim())
        ? meta.liveVideoUrl.trim()
        : undefined;
    const author = typeof meta?.author === 'string' && meta.author.trim() ? meta.author.trim() : undefined;
    const sourceUrl =
      typeof meta?.sourceUrl === 'string' && meta.sourceUrl.trim() ? meta.sourceUrl.trim() : undefined;
    return {
      url,
      role,
      ...(fallbacks.length > 0 ? { fallback_urls: fallbacks } : {}),
      ...(author ? { author } : {}),
      ...(sourceUrl ? { source_url: sourceUrl } : {}),
      ...(typeof meta?.publishedAt === 'string' && meta.publishedAt.trim()
        ? { published_at: meta.publishedAt.trim() }
        : {}),
      ...(meta?.exif ? { exif: meta.exif } : {}),
      ...(liveVideoUrl ? { live_video_url: liveVideoUrl } : {}),
    };
  });

  const payload: ArticleCapturePayload = {
    kind: 'article',
    source,
    article: {
      markdown: extracted.markdown,
      html: extracted.html,
      text: extracted.text,
      reading_min: readMinutes(extracted.text),
      ...(template ? { template } : {}),
    },
    images,
  };
  const videos: AttachedVideoItem[] = toAttachedVideoItems(extracted.videos ?? []);
  if (videos.length > 0) {
    payload.videos = videos;
    // 兼容旧桥与既有测试：`videos[0]` 剥离 canvas 截帧后写进单视频字段。
    const first = videos[0];
    payload.video = {
      page_url: first.page_url,
      ...(first.media_url ? { media_url: first.media_url } : {}),
      ...(first.poster ? { poster: first.poster } : {}),
      ...(first.platform ? { platform: first.platform } : {}),
      ...(first.duration_ms ? { duration_ms: first.duration_ms } : {}),
      ...(first.expected_bytes ? { expected_bytes: first.expected_bytes } : {}),
    };
  }
  applyOptions(payload, options);
  return payload;
}

/**
 * 把提取好的整页文章构建为文章载荷：页面地址 / 标题优先取提取结果，缺失时退回标签页信息；
 * 标题、站点、作者、发布时间、摘要用文章元数据覆盖。载荷的 `source.url` 即本地化配图时的页面地址。
 */
export function buildExtractedArticlePayload(
  article: PageArticle,
  page: { url: string; title: string },
  tab: { url?: string; title?: string },
  options?: CaptureOptions,
): ArticleCapturePayload {
  // 显式 sourceUrl 为空串时保持为空（如 X 拿不到规范链接），绝不回退到列表页/首页。
  const rawSourceUrl =
    article.sourceUrl !== undefined ? article.sourceUrl : page.url || tab.url || '';
  const source = sourceFromPage(
    rawSourceUrl,
    page.title || tab.title || '',
    article.privateSourceUrl ?? page.url ?? tab.url ?? '',
  );
  source.title = article.title || source.title;
  source.site = article.site || source.site;
  source.author = article.author;
  source.published_at = article.published_at;
  source.excerpt = article.excerpt;
  // 优先使用整页高保真快照；旧页面或快照失败时退回正文片段。
  const html = article.snapshotHtml || article.html;
  return buildArticlePayload(source, { ...article, html }, options);
}

function applyOptions(payload: CapturePayload, options?: CaptureOptions): void {
  if (!options) return;
  if (options.tags && options.tags.length > 0) payload.tags = options.tags;
  if (options.folders && options.folders.length > 0) payload.folders = options.folders;
  if (options.note && options.note.trim().length > 0) payload.note = options.note.trim();
  if (options.siteIcon && payload.kind === 'article') payload.site_icon = options.siteIcon;
  if (options.authorAvatar && payload.kind === 'article') payload.author_avatar = options.authorAvatar;
}

function utf8Bytes(value: string): number {
  return new TextEncoder().encode(value).byteLength;
}

/** 按契约 §1.1 的限制做本地预检；返回中文错误说明，通过则返回 null。 */
export function checkPayloadLimits(payload: CapturePayload): string | null {
  if (payload.kind === 'images' && payload.images.length > MAX_PAGE_IMAGES) {
    return tf('单次最多 {0} 张图片。', MAX_PAGE_IMAGES);
  }
  if (payload.kind === 'article' && payload.images.length > MAX_ARTICLE_IMAGES) {
    return tf('单篇最多 {0} 张图片。', MAX_ARTICLE_IMAGES);
  }
  if (payload.kind === 'article' && (payload.videos?.length ?? 0) > MAX_ARTICLE_VIDEOS) {
    return tf('单篇最多 {0} 个视频。', MAX_ARTICLE_VIDEOS);
  }
  if (payload.kind === 'article') {
    if (utf8Bytes(payload.article.markdown) > MAX_MARKDOWN_BYTES) {
      return t('文章 Markdown 超过 1MB，已停止发送。');
    }
    if (utf8Bytes(payload.article.html) > MAX_HTML_BYTES) {
      return t('文章 HTML 超过 16MB，已停止发送。');
    }
  }
  if (utf8Bytes(JSON.stringify(payload)) > MAX_BODY_BYTES) {
    return t('请求体超过 64MB，已停止发送。');
  }
  return null;
}
