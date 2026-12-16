/** 官方 Fullfold 应用图标（public/icons/48.png）的内联 data URL，供页面内 Shadow DOM 浮层共用。
 * 内联后不依赖 chrome-extension:// 资源加载、web_accessible_resources 或扩展上下文是否仍有效；
 * 单测会校验该常量解码后与 public/icons/48.png 字节一致。 */
export const BRAND_ICON_DATA_URL =
  'data:image/png;base64,' +
  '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';


/** 官方 32px 图标：主图解码失败时的第一层降级，仍保持品牌图标而非破图。 */
export const BRAND_ICON_FALLBACK_DATA_URL =
  'data:image/png;base64,' +
  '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';

const FALLBACK_BOUND = 'ffFallbackBound';
const FALLBACK_STAGE = 'ffFallbackStage';
const THUMB_FLAG = 'ffThumb';

/** 给任意图标 img 挂稳妥降级：缩略图失败→官方图标；官方图标失败→32px 图标→中性占位，不留破图。 */
export function installBrandIconFallback(img: HTMLImageElement): void {
  if (img.dataset[FALLBACK_BOUND] === '1') return;
  img.dataset[FALLBACK_BOUND] = '1';
  img.dataset[FALLBACK_STAGE] = '0';
  img.addEventListener('error', () => {
    if (img.dataset[THUMB_FLAG] === '1') {
      delete img.dataset[THUMB_FLAG];
      img.dataset[FALLBACK_STAGE] = '0';
      img.classList.remove('ff-brand-icon-missing');
      img.src = BRAND_ICON_DATA_URL;
      return;
    }
    if (img.dataset[FALLBACK_STAGE] !== '1') {
      img.dataset[FALLBACK_STAGE] = '1';
      img.src = BRAND_ICON_FALLBACK_DATA_URL;
      return;
    }
    img.classList.add('ff-brand-icon-missing');
    img.alt = '';
    img.removeAttribute('src');
  });
}

/** 设置缩略图来源：失败时由同一个降级监听回退到官方图标。 */
export function setBrandThumbSource(img: HTMLImageElement, src: string): void {
  if (img.dataset[THUMB_FLAG] === '1' && img.getAttribute('src') === src) return;
  img.dataset[THUMB_FLAG] = '1';
  img.dataset[FALLBACK_STAGE] = '0';
  img.classList.remove('ff-brand-icon-missing');
  img.src = src;
}

/** 设置回官方图标并重置降级阶段。 */
export function setBrandIconSource(img: HTMLImageElement): void {
  delete img.dataset[THUMB_FLAG];
  img.dataset[FALLBACK_STAGE] = '0';
  img.classList.remove('ff-brand-icon-missing');
  if (img.getAttribute('src') !== BRAND_ICON_DATA_URL) img.src = BRAND_ICON_DATA_URL;
}
