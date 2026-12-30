/**
 * Pinterest 作品媒体类型判别（图片作品 vs 视频作品）轻量单一真相源：
 * - 只读 DOM meta / video 标记，不依赖快照或提取器，content / popup / background 共用；
 * - 视频作品沿用原有视频/文章类型，不进入图片收原图，也不把视频封面报成图片作品。
 */
export type PinterestMediaKind = 'image' | 'video';

/**
 * Pinterest 图片/视频作品页主图容器单一真相源：
 * - 旧页面是 data-testid=pin-closeup / closeup / closeup-image；
 * - 新版真实图片作品页是 section#closeup-image-container-<pinId>，旧 data-testid 已移除，
 *   只剩 data-testid=closeup-metadata-details-flex 在元数据区。
 */
export const PINTEREST_CLOSEUP_SELECTOR = [
  '[data-testid="pin-closeup"]',
  '[data-testid="closeup"]',
  '[data-testid="pin-closeup-image"]',
  '[data-testid="closeup-image"]',
  'section[id^="closeup-image-container-"]',
].join(', ');

export function pinterestCloseupElement(doc: Document): Element | null {
  return doc.querySelector(PINTEREST_CLOSEUP_SELECTOR);
}

const VIDEO_NODE_SELECTOR = [
  'video',
  'video source',
  '[data-testid="video-player"]',
  '[data-testid*="video-pin" i]',
  '[data-testid*="videopin" i]',
  '[data-testid="pin-closeup-video"]',
  '[data-testid="pin-video"]',
].join(', ');

/** 容器内是否存在视频播放器 / 视频元素。 */
export function pinterestDocumentHasVideoMeta(doc: Document): boolean {
  try {
    if (
      doc.querySelector(
        'meta[property="og:video"], meta[property="og:video:url"], meta[property="og:video:secure_url"]',
      )
    ) {
      return true;
    }
    const ogType = doc.querySelector('meta[property="og:type"]')?.getAttribute('content') ?? '';
    return /video/i.test(ogType);
  } catch {
    return false;
  }
}

export function pinterestScopeHasVideo(scope: ParentNode | null | undefined): boolean {
  if (!scope) return false;
  try {
    if (scope.querySelector(VIDEO_NODE_SELECTOR)) return true;
    // 视频 aria 标签只认明确的播放/视频语义，避免把「video 拍摄」之类普通文案误判。
    for (const el of Array.from(scope.querySelectorAll('[aria-label]'))) {
      const label = (el.getAttribute('aria-label') ?? '').trim();
      if (/^(?:play|pause|video|视频|播放|暫停|播放视频|video pin)/i.test(label)) return true;
    }
  } catch {
    // 非 DOM 环境或异常结构按图片处理。
  }
  return false;
}

/** 单张 pin 卡片是否视频作品（卡片内 video / 视频标记）。 */
export function pinterestCardIsVideo(card: Element): boolean {
  return pinterestScopeHasVideo(card);
}

/**
 * 当前 Pinterest 页面是否为视频作品：
 * pin 详情页看 closeup / 主容器与页面 og:video；图板页整页混合，只在卡片级判断。
 */
export function pinterestPinIsVideo(doc: Document, pageUrl: string): boolean {
  let kind: string | null = null;
  try {
    const u = new URL(pageUrl);
    if (/^\/pin\/\d+/.test(u.pathname)) kind = 'pin';
  } catch {
    return false;
  }
  if (kind !== 'pin') return false;
  if (pinterestDocumentHasVideoMeta(doc)) return true;
  const closeup = pinterestCloseupElement(doc);
  if (closeup) return pinterestScopeHasVideo(closeup);
  const main = doc.querySelector('main');
  if (main) return pinterestScopeHasVideo(main);
  return false;
}
