/**
 * 大尺寸 CSS 背景图提升：Defuddle 只认 <img>，挂在 div 上的背景图（如 kimi 首屏主视觉）
 * 会随容器一起被丢掉。这里把够大的背景图判定为正文图片，交给克隆阶段替换成 <img>。
 */
import { upgradeImageUrl } from './imageFetch';
import { isJunkImageUrl } from './imageJunk';

/** 体积门槛（按渲染尺寸）：太小的背景图多是图标/装饰，提升进正文只会添乱。 */
export const BG_IMAGE_MIN_WIDTH = 240;
export const BG_IMAGE_MIN_HEIGHT = 140;
export const BG_IMAGE_MIN_AREA = 60_000;

/** 元素自身或后代已有真实媒体时不提升，避免和已有 <img> 重复。 */
export const BG_IMAGE_MEDIA_SELECTOR = 'img, picture, video, canvas, iframe, svg';
/** 导航/操作类容器里的背景图是控件装饰，不提升；header 常承载主视觉，刻意不跳过。 */
export const BG_IMAGE_SKIP_SELECTOR = 'nav, footer, aside, button, form';

/** 快速预筛：只有计算样式里出现 url(...) 的元素才值得继续判定。 */
export const BG_IMAGE_URL_RE = /url\(/i;

export interface BgImageCandidate {
  backgroundImage: string;
  backgroundRepeat: string;
  backgroundSize: string;
  width: number;
  height: number;
  hasMediaDescendant: boolean;
  insideSkipRegion: boolean;
  pageUrl: string;
}

/** 判定元素能否提升为正文图片；返回绝对 http(s) 地址，null 表示不提升。 */
export function pickPromotableBackgroundImage(candidate: BgImageCandidate): string | null {
  if (candidate.hasMediaDescendant || candidate.insideSkipRegion) return null;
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

/** 从计算样式 background-image 里取第一个 url(...)，绝对化并升级。 */
export function backgroundImageUrl(backgroundImage: string, pageUrl: string): string | null {
  const match = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\)/i.exec(backgroundImage || '');
  if (!match) return null;
  const raw = (match[1] ?? match[2] ?? match[3] ?? '').trim();
  if (!raw || /^(?:data|blob|about|javascript):/i.test(raw)) return null;
  let absolute: string;
  try {
    absolute = new URL(raw, pageUrl).href;
  } catch {
    return null;
  }
  if (!/^https?:/i.test(absolute)) return null;
  const upgraded = upgradeImageUrl(absolute);
  return isJunkImageUrl(upgraded) ? null : upgraded;
}
