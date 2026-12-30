/**
 * Unsplash URL 分类单一真相源（页内按钮、content script 与站点适配器共用）：
 * - 搜索 / 作者 / 话题页（含 `/zh/` 本地化前缀）→ gallery；
 * - 合集页 → collection；
 * - 照片详情页（`/photos/`、`/zh/photos/`、`/premium_photo/` 等）→ photo。
 * 纯字符串解析，不依赖 DOM 或站点适配器，避免 content 包被整块提取逻辑拖大。
 */
export type UnsplashPageKind = 'photo' | 'collection' | 'gallery';

const GALLERY_S_PHOTOS_RE = /(?:^|\/)s\/photos(?:\/|$)/i;
const GALLERY_TOPIC_RE = /(?:^|\/)t(?:\/|$)/i;
const GALLERY_PROFILE_RE = /(?:^|\/)@[^/]+/;
/** 首页与本地化首页（`/`、`/zh`、`/zh/`、`/pt-BR/`）同样属于作品列表。 */
const GALLERY_HOME_RE = /^\/(?:[a-z]{2}(?:-[a-z]{2})?)?\/?$/i;
const COLLECTION_RE = /(?:^|\/)collections(?:\/|$)/i;
const PHOTO_PATH_RE = /(?:^|\/)(?:photos|premium_photo|premium_photos|premium_vector|premium_vectors)\/[^/]+/i;
const PREMIUM_FLAT_RE = /(?:^|\/)premium_(?:photo|vector)(?:s)?[-_][^/]+/i;

/** 照片/Unsplash+ 插画作品 token（`photo-...` / `premium_photo-...` / `premium_vector-...`），用于跨 URL/尺寸变体识别同一张作品。 */
const PHOTO_TOKEN_RE = /(?:premium_(?:photo|vector)|photo)-[A-Za-z0-9]+-[A-Za-z0-9]+/;

export function unsplashPhotoToken(url: string): string | null {
  return url.match(PHOTO_TOKEN_RE)?.[0] ?? null;
}

export function unsplashPageKind(url: string): UnsplashPageKind | null {
  try {
    const u = new URL(url);
    if (!/(?:^|\.)unsplash\.com$/i.test(u.hostname)) return null;
    const path = u.pathname;
    // 顺序重要：/s/photos/ 与 /@name/photos 先归图集，不能被 /photos/ 详情规则抢走。
    if (
      GALLERY_S_PHOTOS_RE.test(path) ||
      GALLERY_TOPIC_RE.test(path) ||
      GALLERY_PROFILE_RE.test(path) ||
      GALLERY_HOME_RE.test(path)
    ) {
      return 'gallery';
    }
    if (COLLECTION_RE.test(path)) return 'collection';
    if (PHOTO_PATH_RE.test(path) || PREMIUM_FLAT_RE.test(path)) return 'photo';
  } catch {
    // 非法 URL 不属于 Unsplash。
  }
  return null;
}
