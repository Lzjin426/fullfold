/**
 * 大尺寸 CSS 背景图提升：Defuddle 只认 <img>，挂在 div 上的背景图（如 kimi 首屏主视觉）
 * 会随容器一起被丢掉。这里把够大的背景图判定为正文图片，交给克隆阶段在容器前插入 <img>。
 */
import { upgradeImageUrl } from './imageFetch';
import { isJunkImageUrl } from './imageJunk';

/** 体积门槛（按渲染尺寸）：太小的背景图多是图标/装饰，提升进正文只会添乱。 */
export const BG_IMAGE_MIN_WIDTH = 240;
export const BG_IMAGE_MIN_HEIGHT = 140;
export const BG_IMAGE_MIN_AREA = 60_000;

/** 候选自身就是媒体元素（带背景的 svg/canvas 等）时不提升。 */
export const BG_IMAGE_MEDIA_SELECTOR = 'iframe, video, img, picture, svg, canvas';
/** iframe / video 是交互内容，任意尺寸都否决。 */
export const BG_IMAGE_ALWAYS_BLOCKING_SELECTOR = 'iframe, video';
/** 图片类媒体只有渲染面积够大才否决：0×0 占位与 11–14px 小图标是界面装饰，不能拦下 hero。 */
export const BG_IMAGE_AREA_SELECTOR = 'img, picture, svg, canvas';
export const BG_IMAGE_MEDIA_MIN_AREA = 4_000;

/** 导航/操作类容器里的背景图是控件装饰，不提升；header 常承载主视觉，刻意不跳过。 */
export const BG_IMAGE_SKIP_SELECTOR =
  'nav, footer, aside, button, form, [role="navigation"], [role="dialog"], [role="menu"]';

/** 快速预筛：只有计算样式里出现 url(...) 的元素才值得继续判定。 */
export const BG_IMAGE_URL_RE = /url\(/i;

/** 无图文章补页首主视觉的最小渲染面积（约 534×375）：低于此值多是横幅装饰，不补。 */
export const HERO_BG_IMAGE_MIN_AREA = 200_000;

/** 背景图提升结果：带出渲染尺寸与是否已插入，供无图文章补页首主视觉。 */
export interface BgImagePromotion {
  url: string;
  width: number;
  height: number;
  /** 是否已作为 <img> 插入克隆正文；被封面同款/共用纹理规则过滤的候选为 false。 */
  inserted: boolean;
}

/**
 * 从已插入的背景图候选里挑渲染面积最大的一张作页首主视觉：
 * 面积必须达标，且同一 URL 未出现在正文里（避免与内容图重复）。
 */
export function pickHeroBackgroundImage(
  candidates: readonly BgImagePromotion[],
  content: string,
): BgImagePromotion | null {
  let best: BgImagePromotion | null = null;
  for (const candidate of candidates) {
    if (!candidate.inserted) continue;
    if (candidate.width * candidate.height < HERO_BG_IMAGE_MIN_AREA) continue;
    if (content.includes(candidate.url)) continue;
    if (!best || candidate.width * candidate.height > best.width * best.height) {
      best = candidate;
    }
  }
  return best;
}

export interface BgImageCandidate {
  backgroundImage: string;
  backgroundRepeat: string;
  backgroundSize: string;
  width: number;
  height: number;
  hasBlockingMedia: boolean;
  insideSkipRegion: boolean;
  pageUrl: string;
}

/** 判定元素能否提升为正文图片；返回绝对 http(s) 地址，null 表示不提升。 */
export function pickPromotableBackgroundImage(candidate: BgImageCandidate): string | null {
  if (candidate.hasBlockingMedia || candidate.insideSkipRegion) return null;
  if (
    candidate.width < BG_IMAGE_MIN_WIDTH ||
    candidate.height < BG_IMAGE_MIN_HEIGHT ||
    candidate.width * candidate.height < BG_IMAGE_MIN_AREA
  ) {
    return null;
  }
  // repeat + auto 尺寸的平铺通常是底纹/噪点纹理，不是内容图（no-repeat 不算平铺）
  const tiles = candidate.backgroundRepeat
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .some((token) => token !== 'no-repeat' && token.includes('repeat'));
  if (tiles && /^auto(?:\s+auto)?$/i.test(candidate.backgroundSize.trim())) {
    return null;
  }
  return backgroundImageUrl(candidate.backgroundImage, candidate.pageUrl);
}

/**
 * 从计算样式 background-image 的全部 url(...) 层里取第一个合法 http(s)：
 * 跳过 data:/blob:/about:/javascript: 层与统计像素，相对路径按 pageUrl 绝对化并升级。
 * 首层常是 data: 纹理，真实内容图可能排在后面。
 */
export function backgroundImageUrl(backgroundImage: string, pageUrl: string): string | null {
  const layers = (backgroundImage || '').matchAll(/url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\)/gi);
  for (const match of layers) {
    const raw = (match[1] ?? match[2] ?? match[3] ?? '').trim();
    if (!raw || /^(?:data|blob|about|javascript):/i.test(raw)) continue;
    let absolute: string;
    try {
      absolute = new URL(raw, pageUrl).href;
    } catch {
      continue;
    }
    if (!/^https?:/i.test(absolute)) continue;
    const upgraded = upgradeImageUrl(absolute);
    if (isJunkImageUrl(upgraded)) continue;
    return upgraded;
  }
  return null;
}
