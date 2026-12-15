/** 从页面元素提取可保存的高清原图信息（供拖拽 / Alt+右键 / Alt 菜单共用）。 */
import { chooseOriginalImageUrl, LAZY_IMAGE_ATTRS, resolveOriginalImageUrl } from '../lib/imageResolve';

export interface ExtractedImageInfo {
  url: string;
  alt: string;
  caption: string;
  width: number;
  height: number;
  element: Element;
}

const IMAGE_LINK_RE = /\.(?:png|jpe?g|webp|gif|avif|bmp)(?:[?#]|$)/i;

function captionOf(element: Element): string {
  const figure = element.closest('figure');
  const node = figure ? figure.querySelector('figcaption') : null;
  return (node?.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 500);
}

function linkedOriginalOf(img: HTMLImageElement): string | null {
  const anchor = img.closest('a');
  const href = anchor?.getAttribute('href') ?? '';
  if (!href || !IMAGE_LINK_RE.test(href)) return null;
  // MediaWiki 的 /wiki/File:xxx.jpg 是文件描述 HTML 页面，不是图片直链；继续走 srcset 取真实原图。
  if (/\/wiki\/File:/i.test(href)) return null;
  try {
    const url = new URL(href, document.baseURI || location.href).href;
    return url === img.currentSrc || url === img.src ? null : url;
  } catch {
    return null;
  }
}

/** 从事件目标（图片、图片内子节点或带背景图的元素）解析原图信息。 */
export function extractImageInfo(target: EventTarget | null): ExtractedImageInfo | null {
  const el = target instanceof Element ? target : null;
  if (!el) return null;
  const baseUrl = document.baseURI || location.href;
  const img =
    el instanceof HTMLImageElement
      ? el
      : (el.closest('img') as HTMLImageElement | null) ??
        // 链接包裹图片（<a><img></a>）在部分浏览器会以 <a> 作为 dragstart target。
        (el.querySelector('img') as HTMLImageElement | null);
  if (img) {
    const picture = img.closest('picture');
    const pictureSrcsets = picture
      ? Array.from(picture.querySelectorAll('source')).map((source) => source.getAttribute('srcset'))
      : [];
    const lazySources: string[] = [];
    for (const attr of LAZY_IMAGE_ATTRS) {
      const value = img.getAttribute(attr);
      if (value && value.trim()) lazySources.push(value.trim());
    }
    const url = chooseOriginalImageUrl({
      baseUrl,
      currentSrc: img.currentSrc,
      src: img.getAttribute('src'),
      srcset: img.getAttribute('srcset'),
      pictureSrcsets,
      lazySources,
      preferred: linkedOriginalOf(img),
    });
    if (!url) return null;
    const rect = img.getBoundingClientRect();
    const width = Math.round(img.naturalWidth || rect.width || 0);
    const height = Math.round(img.naturalHeight || rect.height || 0);
    return {
      url,
      alt: (img.alt || img.getAttribute('aria-label') || '').trim(),
      caption: captionOf(img),
      width,
      height,
      element: img,
    };
  }
  // 背景图元素：CSS background-image 也允许拖拽/Alt+右键保存。
  const style = getComputedStyle(el);
  const bg = style.backgroundImage || '';
  const match = bg.match(/url\((['"]?)(.*?)\1\)/i);
  if (!match?.[2]) return null;
  const raw = match[2].trim();
  if (!raw) return null;
  const url = resolveOriginalImageUrl(raw, baseUrl);
  if (!url) return null;
  const rect = el.getBoundingClientRect();
  if (rect.width < 24 && rect.height < 24) return null;
  return {
    url,
    alt: (el.getAttribute('aria-label') || el.getAttribute('title') || '').trim(),
    caption: captionOf(el),
    width: Math.round(rect.width || 0),
    height: Math.round(rect.height || 0),
    element: el,
  };
}
