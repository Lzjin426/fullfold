/**
 * Pinterest 作品媒体类型判别（图片作品 vs 视频作品）轻量单一真相源：
 * - 只读 DOM meta / video 标记，不依赖快照或提取器，content / popup / background 共用；
 * - 视频作品沿用原有视频/文章类型，不进入图片收原图，也不把视频封面报成图片作品。
 */
export type PinterestMediaKind = 'image' | 'video';

/**
 * Pinterest 图片/视频作品页主图容器单一真相源：
 * - 旧页面是 data-testid=pin-closeup / closeup / closeup-content / closeup-image；
 * - 新版真实图片作品页是 section#closeup-image-container-<pinId>，旧 data-testid 已移除，
 *   只剩 data-testid=closeup-metadata-details-flex 在元数据区。
 */
const PINTEREST_LEGACY_CLOSEUP_SELECTOR = [
  '[data-testid="pin-closeup"]',
  '[data-testid="closeup"]',
  '[data-testid="closeup-content"]',
  '[data-testid="pin-closeup-image"]',
  '[data-testid="closeup-image"]',
].join(', ');

const PINTEREST_NEW_CLOSEUP_SECTION_SELECTOR = 'section[id^="closeup-image-container-"]';
const PINTEREST_NEW_CLOSEUP_MARKER_SELECTOR = `${PINTEREST_NEW_CLOSEUP_SECTION_SELECTOR}, [data-testid="closeup-metadata-details-flex"]`;

/** 兼容旧结构、新版容器与动作栏排除用的完整选择器（不负责按当前 Pin ID 选容器）。 */
export const PINTEREST_CLOSEUP_SELECTOR = `${PINTEREST_LEGACY_CLOSEUP_SELECTOR}, ${PINTEREST_NEW_CLOSEUP_SECTION_SELECTOR}`;

export function pinterestPinId(url: string): string | null {
  const match = url.match(/\/pin\/(\d+)/);
  return match ? match[1] ?? null : null;
}

export function pinterestHasNewCloseupStructure(doc: Document): boolean {
  return Boolean(doc.querySelector(PINTEREST_NEW_CLOSEUP_MARKER_SELECTOR));
}

/**
 * 定位当前作品主容器：新版可识别 ID 时只匹配当前 URL Pin ID（多容器/SPA 预载旧容器
 * 不会取错）；存在新版结构但当前容器尚未装载时返回 null，不退回旧选择器或旧作品；
 * 只有旧结构页面才沿用明确的旧 data-testid 选择器。
 */
export function pinterestCloseupElement(doc: Document, pageUrl?: string): Element | null {
  const pinId = pageUrl ? pinterestPinId(pageUrl) : null;
  if (pinId) {
    const current = doc.querySelector(`section#closeup-image-container-${pinId}`);
    if (current) return current;
    if (pinterestHasNewCloseupStructure(doc)) return null;
    return doc.querySelector(PINTEREST_LEGACY_CLOSEUP_SELECTOR);
  }
  const newSections = doc.querySelectorAll(PINTEREST_NEW_CLOSEUP_SECTION_SELECTOR);
  if (newSections.length === 1) return newSections[0] ?? null;
  if (newSections.length > 1) return null;
  return doc.querySelector(PINTEREST_LEGACY_CLOSEUP_SELECTOR);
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
  const closeup = pinterestCloseupElement(doc, pageUrl);
  if (closeup) return pinterestScopeHasVideo(closeup);
  // 新版结构当前 Pin 容器尚未装载时，不拿 main 里的旧作品/相关推荐视频误判当前作品。
  if (pinterestHasNewCloseupStructure(doc)) return false;
  const main = doc.querySelector('main');
  if (main) return pinterestScopeHasVideo(main);
  return false;
}
