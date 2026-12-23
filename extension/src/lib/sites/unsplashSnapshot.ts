/**
 * Unsplash 单图页离线快照：保留原页排版与照片信息，避免 Related 瀑布流 / 头像 /
 * 广告图混进下载清单，且主图只引用当前未裁切原图地址。
 */
import type { ExtractedArticle } from '../article';
import { buildSnapshotDocument, type SnapshotDocument } from '../snapshot';
import { attachSiteSnapshot, removeSnapshotNodes } from './socialSnapshot';
import { unsplashPhotoToken } from './unsplashUrl';

/** 单图页快照噪音：导航、推荐瀑布流、广告与分享浮层。 */
const UNSPLASH_SNAPSHOT_NOISE = [
  'nav',
  'footer',
  '[data-testid="asset-grid-masonry-figure"]',
  '[data-testid="asset-grid-masonry-img"]',
  '[data-masonryposition]',
  '[data-testid*="related" i]',
  '[data-testid*="sponsored" i]',
  'a[href*="istockphoto.com"]',
  'a[href*="gettyimages"]',
];

/** 只留下当前作品主图（同 photo token 的变体统一改写成未裁切原图 URL），其余图片剔除。 */
function sanitizeUnsplashSnapshot(clone: Document, photoUrl: string): void {
  removeSnapshotNodes(clone, UNSPLASH_SNAPSHOT_NOISE);
  const mainToken = unsplashPhotoToken(photoUrl);
  for (const raw of Array.from(clone.querySelectorAll('img'))) {
    const src = (raw.getAttribute('src') ?? '').trim();
    const token = src ? unsplashPhotoToken(src) : null;
    const isMain = src === photoUrl || Boolean(mainToken && token === mainToken);
    if (!isMain) {
      raw.remove();
      continue;
    }
    raw.setAttribute('src', photoUrl);
    raw.removeAttribute('srcset');
    raw.removeAttribute('sizes');
    raw.removeAttribute('loading');
  }
}

export function buildUnsplashSnapshotDocument(
  doc: Document,
  pageUrl: string,
  photoUrl: string,
): SnapshotDocument | null {
  try {
    const snapshot = buildSnapshotDocument(doc, pageUrl, {
      includeCssBackgrounds: false,
      includeLiveBackgrounds: false,
      sanitize: (clone) => sanitizeUnsplashSnapshot(clone, photoUrl),
    });
    if (!snapshot.html.trim()) return null;
    // 下载清单与净化后的 DOM 一一对齐：主图只保留一份未裁切原图地址。
    snapshot.images = snapshot.images.length > 0 ? [photoUrl] : [];
    snapshot.backgroundImages = [];
    return snapshot;
  } catch {
    return null;
  }
}

/** 把单图页快照挂到文章上；失败只影响网页快照视图，原图与正文照旧保存。 */
export function attachUnsplashSnapshot(
  article: ExtractedArticle,
  doc: Document,
  pageUrl: string,
  photoUrl: string,
): void {
  const snapshot = buildUnsplashSnapshotDocument(doc, pageUrl, photoUrl);
  if (snapshot) attachSiteSnapshot(article, snapshot);
}
