/**
 * 页面图片收集。`collectPageImages` 会被 chrome.scripting.executeScript 序列化后
 * 注入页面执行，所以函数体内不能引用模块作用域的任何运行时变量（类型除外）。
 */

// 注意：下面的函数体由 executeScript 序列化后注入页面，只能引用全局对象，
// 模块作用域的常量/函数一律不能出现在函数体内。
export interface CollectedPageImage {
  url: string;
  alt: string;
  caption: string;
  width: number;
  height: number;
  /** 单图级作者（站点适配器精确收图时填写）。 */
  author?: string;
  /** 单图级原页链接（站点适配器精确收图时填写）。 */
  sourceUrl?: string;
  /** 弹窗缩略图地址（不参与下载），默认回退到 url。 */
  previewUrl?: string;
  /** 来源页面里读到的拍摄参数（如图片站照片页）。 */
  exif?: import('./types').CaptureExif;
}

export interface CollectPageImagesResult {
  pageUrl: string;
  pageTitle: string;
  images: CollectedPageImage[];
}

export interface CollectOptions {
  /**
   * 是否先滚动一遍页面触发懒加载图片。
   * 默认 false：用户只是打开插件或切换标签页时，绝不擅自滚动正在阅读的网页。
   * 只有用户明确点击「滚动扫更多图」时，才传 true。
   */
  scroll?: boolean;
}

export async function collectPageImages(options: CollectOptions = {}): Promise<CollectPageImagesResult> {
  const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

  const shouldScroll = options.scroll === true;
  if (shouldScroll) {
    const viewport = window.innerHeight || 800;
    const step = Math.max(240, Math.floor(viewport * 0.85));
    const originalY = window.scrollY || 0;
    for (let i = 0; i < 40; i += 1) {
      const maxY = Math.max(0, document.documentElement.scrollHeight - viewport);
      if ((window.scrollY || 0) >= maxY - 2) break;
      window.scrollTo(0, Math.min(maxY, (window.scrollY || 0) + step));
      await sleep(120);
    }
    // 让底部懒加载内容落定，然后回到用户原来的位置
    await sleep(180);
    window.scrollTo(0, Math.min(originalY, Math.max(0, document.documentElement.scrollHeight - viewport)));
    await sleep(120);
  }

  const base = document.baseURI || location.href;

  const out: CollectedPageImage[] = [];
  const seen = new Map<string, number>();

  const absolute = (raw: string | null | undefined): string => {
    if (!raw) return '';
    const value = raw.trim();
    if (!value) return '';
    if (/^(data|blob|javascript|about):/i.test(value)) return '';
    try {
      return new URL(value, base).href;
    } catch {
      return '';
    }
  };

  const stripHash = (url: string): string => {
    const hashAt = url.indexOf('#');
    return hashAt >= 0 ? url.slice(0, hashAt) : url;
  };

  const add = (rawUrl: string, alt: string, caption: string, width: number, height: number): void => {
    const url = stripHash(rawUrl);
    if (!url) return;
    const existing = seen.get(url);
    if (existing !== undefined) {
      const prev = out[existing];
      if (!prev.alt && alt) prev.alt = alt;
      if (!prev.caption && caption) prev.caption = caption;
      if (width * height > prev.width * prev.height) {
        prev.width = width;
        prev.height = height;
      }
      return;
    }
    if (out.length >= 300) return;
    seen.set(url, out.length);
    out.push({ url, alt, caption, width, height });
  };

  // 从 srcset 里挑分辨率最高的候选；返回 null 表示没有可用候选
  const largestFromSrcset = (srcset: string | null): { url: string; score: number } | null => {
    if (!srcset) return null;
    const candidates: Array<{ url: string; w: number; x: number }> = [];
    for (const part of srcset.split(',')) {
      const bits = part.trim().split(/\s+/);
      if (!bits[0]) continue;
      const url = absolute(bits[0]);
      if (!url) continue;
      const descriptor = bits[1] || '';
      if (/^\d+w$/i.test(descriptor)) {
        candidates.push({ url, w: parseFloat(descriptor), x: 0 });
      } else if (/^\d+(?:\.\d+)?x$/i.test(descriptor)) {
        candidates.push({ url, w: 0, x: parseFloat(descriptor) });
      } else {
        candidates.push({ url, w: 0, x: 0 });
      }
    }
    if (candidates.length === 0) return null;
    const withWidth = candidates.filter((c) => c.w > 0);
    const pool = withWidth.length > 0 ? withWidth : candidates;
    const key = withWidth.length > 0 ? 'w' : 'x';
    let best = pool[0];
    for (const cand of pool) {
      if (cand[key] > best[key]) best = cand;
    }
    return { url: best.url, score: key === 'w' ? best.w : best.x };
  };

  const captionOf = (img: Element): string => {
    const fig = img.closest('figure');
    const cap = fig ? fig.querySelector('figcaption') : null;
    const text = cap && cap.textContent ? cap.textContent.replace(/\s+/g, ' ').trim() : '';
    return text.slice(0, 500);
  };

  // 必须与 lib/lazyAttrs.ts 的 LAZY_IMAGE_ATTRS、lib/imageJunk.ts 的追踪像素规则
  // 保持一致（本函数会被序列化注入页面，只能在函数体内内联）。
  const LAZY_ATTRS = [
    'data-src',
    'data-actualsrc',
    'data-original',
    'data-lazy-src',
    'data-url',
    'data-echo',
    'data-lazyload',
    'data-original-src',
    'data-full-src',
    'data-hi-res-src',
  ];
  const TRACKING_HOST_RE =
    /(?:^|\/\/|\.)(?:google-analytics\.com|googletagmanager\.com|doubleclick\.net|connect\.facebook\.net|facebook\.com\/tr|bat\.bing\.com|px\.ads\.linkedin\.com|ct\.pinterest\.com|analytics\.tiktok\.com|sc-static\.net|pixel\.wp\.com|stats\.wp\.com|hm\.baidu\.com|s\.go-mpulse\.net)\b/i;
  // 与 lib/imageJunk.ts 的 NOSCRIPT_PIXEL_PATH_RE 一致：只认 1×1 / spacer / beacon，
  // pixels-camera.jpg 一类正常照片名不能被当成像素。
  const TRACKING_PATH_RE =
    /\/(?:1x1|spacer|beacon)[^/]*\.(?:gif|png|jpe?g|webp|avif)(?:[?#]|$)/i;

  const isJunk = (url: string): boolean => TRACKING_HOST_RE.test(url) || TRACKING_PATH_RE.test(url);

  // URL 级统计像素规则只作用于 noscript 回退图：普通页面图是用户眼前可见的内容，
  // 文件名里带 pixel/tracking/transparent 字样的正常照片不能被静默漏收。
  const adopt = (img: Element, fromNoscript = false): void => {
    const image = img as HTMLImageElement;
    const rect = img.getBoundingClientRect();
    const width = Math.round(image.naturalWidth || rect.width || 0);
    const height = Math.round(image.naturalHeight || rect.height || 0);
    // 过滤 1×1 跟踪像素
    if (width > 0 && height > 0 && width <= 2 && height <= 2) return;
    // noscript 里的回退图在分离文档中拿不到渲染尺寸：按声明尺寸再拦一次 1×1 像素。
    const attrW = parseInt(img.getAttribute('width') ?? '', 10);
    const attrH = parseInt(img.getAttribute('height') ?? '', 10);
    if (attrW > 0 && attrH > 0 && attrW <= 2 && attrH <= 2) return;

    let best = largestFromSrcset(img.getAttribute('srcset'));
    const picture = img.closest('picture');
    if (picture) {
      for (const source of Array.from(picture.querySelectorAll('source'))) {
        const cand = largestFromSrcset(source.getAttribute('srcset'));
        if (cand && (!best || cand.score > best.score)) best = cand;
      }
    }

    const current = absolute(image.currentSrc || img.getAttribute('src'));
    let dataSrc = '';
    for (const attr of LAZY_ATTRS) {
      dataSrc = absolute(img.getAttribute(attr));
      if (dataSrc) break;
    }

    let chosen = '';
    if (best) chosen = best.url;
    else if (!current && dataSrc) chosen = dataSrc;
    else chosen = current || dataSrc;

    if (!chosen) return;
    if (fromNoscript && isJunk(chosen)) return;
    add(chosen, (image.alt || '').trim(), captionOf(img), width, height);
  };

  for (const img of Array.from(document.images)) adopt(img);

  /**
   * `<noscript><img src="真实地址"></noscript>` 是许多懒加载站点的原图回退。
   * 浏览器启用脚本时 noscript 内容只是文本节点：原始标签形态下 textContent
   * 直接就是 `<img …>`；少数页面把标签写成实体（`&lt;img`），先解码再解析。
   * jsdom 等环境可能已解析成真实节点，直接取即可。
   */
  const readNoscriptImages = (noscript: Element): Element[] => {
    const direct = Array.from(noscript.querySelectorAll('img'));
    if (direct.length > 0) return direct;
    let markup = (noscript.textContent || '').trim();
    if (!markup) return [];
    if (!/<img[\s>]/i.test(markup) && /&lt;img[\s>]/i.test(markup)) {
      markup = markup
        .replace(/&lt;/gi, '<')
        .replace(/&gt;/gi, '>')
        .replace(/&quot;/gi, '"')
        .replace(/&#39;/g, "'")
        .replace(/&amp;/gi, '&');
    }
    if (!/<img[\s>]/i.test(markup)) return [];
    try {
      const holder = document.implementation.createHTMLDocument('');
      holder.body.innerHTML = markup;
      return Array.from(holder.body.querySelectorAll('img'));
    } catch {
      return [];
    }
  };
  for (const noscript of Array.from(document.querySelectorAll('noscript'))) {
    for (const inner of readNoscriptImages(noscript)) adopt(inner, true);
  }

  // background-image 收集
  const all = document.querySelectorAll('*');
  const limit = Math.min(all.length, 20000);
  for (let i = 0; i < limit; i += 1) {
    const el = all[i] as Element;
    const computed = getComputedStyle(el).backgroundImage;
    const inline = (el as HTMLElement).style ? (el as HTMLElement).style.backgroundImage : '';
    const bg = computed && computed !== 'none' ? computed : inline;
    if (!bg || bg === 'none' || bg.indexOf('url(') < 0) continue;
    const match = bg.match(/url\((['"]?)(.*?)\1\)/);
    if (!match) continue;
    const url = absolute(match[2]);
    if (!url) continue;
    const rect = el.getBoundingClientRect();
    const width = Math.round(rect.width || 0);
    const height = Math.round(rect.height || 0);
    if (width <= 2 || height <= 2) continue;
    add(url, '', '', width, height);
  }

  return { pageUrl: location.href, pageTitle: document.title, images: out };
}
