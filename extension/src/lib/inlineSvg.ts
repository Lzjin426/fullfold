/**
 * 内联 <svg> 栅格化：正文里的矢量插图在 Defuddle 提取前用 canvas 转成 PNG <img>，
 * 让纯净阅读（Markdown → 本地图片）也能看到；整页快照仍保留原始 SVG，由 WebView 原生渲染。
 *
 * 处理对象是克隆文档（prepareLiveDocumentClone 的产物），绝不改动用户正在看的真实页面。
 * 渲染尺寸优先取活元素的真实布局，其次声明宽高，最后 viewBox；≤32px 的图标直接跳过。
 */

/** 单页栅格化预算：与桌面端内联 data 图上限（20 张 / 单张 2MB）对齐，并给 Markdown 留余量。 */
export interface InlineSvgLimits {
  /** 单页最多栅格化几个内联 SVG。 */
  maxCount: number;
  /** 单个 PNG data URL 的最大字符数。 */
  maxDataUrlChars: number;
  /** 单页 PNG data URL 的累计字符上限。 */
  maxTotalDataUrlChars: number;
}

export const INLINE_SVG_LIMITS: InlineSvgLimits = {
  maxCount: 20,
  maxDataUrlChars: 400_000,
  maxTotalDataUrlChars: 600_000,
};

/** 短边/长边都 ≤32px 的 SVG 视为 UI 图标，不当正文插图。 */
const MIN_CONTENT_EDGE = 33;
/** 栅格化长边上限，避免超大插画把 data URL 撑爆。 */
const MAX_RASTER_EDGE = 1600;

export interface RasterizedSvg {
  dataUrl: string;
  width: number;
  height: number;
}

export type SvgRasterizer = (
  svg: Element,
  liveSvg: Element | null,
  doc: Document,
) => Promise<RasterizedSvg | null>;

export interface InlineSvgStats {
  /** 成功替换为 <img> 的个数。 */
  replaced: number;
  /** 因尺寸未知、过小、超限或渲染失败跳过的个数。 */
  skipped: number;
  /**
   * 占位 URL → PNG data URL。Defuddle 的 removeSmallImages 会剔除 data URL 图片，
   * 所以克隆文档里先写占位 URL 过解析，解析完成后再把正文/HTML 里的占位换回 data URL。
   */
  replacements: Map<string, string>;
}

/** 过 Defuddle 用的占位地址：保留 .invalid 保留域，永远不会被真正请求。 */
const PLACEHOLDER_BASE = 'https://inline-svg.fullfold.invalid/';

/**
 * 克隆文档里每张 SVG 携带的活文档序号：prepareLiveDocumentClone 按活文档顺序写，
 * 克隆阶段删除隐藏元素后仍能精确找回对应的活元素（布局尺寸不串位）。
 */
export const LIVE_SVG_INDEX_ATTR = 'data-fullfold-live-svg';

function parsePixelValue(raw: string | null | undefined): number | null {
  const match = /^\s*(\d+(?:\.\d+)?)\s*(?:px)?\s*$/i.exec(raw ?? '');
  if (!match) return null;
  const value = Number.parseFloat(match[1]);
  return Number.isFinite(value) && value > 0 ? value : null;
}

/** 估算 SVG 的展示尺寸：活元素布局 > width/height 属性 > viewBox。 */
export function renderedSvgSize(
  liveSvg: Element | null,
  svg: Element,
): { width: number; height: number } | null {
  if (liveSvg) {
    try {
      const rect =
        typeof liveSvg.getBoundingClientRect === 'function'
          ? liveSvg.getBoundingClientRect()
          : null;
      if (rect && rect.width > 0 && rect.height > 0) {
        return { width: rect.width, height: rect.height };
      }
    } catch {
      // 某些环境不允许读取布局，退回声明尺寸。
    }
  }
  const width = parsePixelValue(svg.getAttribute('width'));
  const height = parsePixelValue(svg.getAttribute('height'));
  if (width && height) return { width, height };
  const viewBox = (svg.getAttribute('viewBox') ?? '')
    .trim()
    .split(/[\s,]+/)
    .map(Number);
  if (
    viewBox.length === 4 &&
    viewBox.every((value) => Number.isFinite(value)) &&
    viewBox[2] > 0 &&
    viewBox[3] > 0
  ) {
    return { width: viewBox[2], height: viewBox[3] };
  }
  return null;
}

/**
 * 默认栅格化实现：序列化 SVG → blob URL 载入 <img> → 画到 canvas → PNG data URL。
 * 环境缺少 canvas / Image / XMLSerializer（如 jsdom）时返回 null，调用方优雅跳过。
 */
export async function defaultRasterizeSvg(
  svg: Element,
  liveSvg: Element | null,
  doc: Document,
): Promise<RasterizedSvg | null> {
  const size = renderedSvgSize(liveSvg, svg);
  if (!size) return null;
  const scale = Math.min(1, MAX_RASTER_EDGE / Math.max(size.width, size.height));
  const width = Math.max(1, Math.round(size.width * scale));
  const height = Math.max(1, Math.round(size.height * scale));
  if (
    typeof Image === 'undefined' ||
    typeof XMLSerializer === 'undefined' ||
    typeof URL === 'undefined' ||
    typeof URL.createObjectURL !== 'function'
  ) {
    return null;
  }
  // 补显式宽高与命名空间，脱离页面样式也能按目标尺寸渲染。
  const clone = svg.cloneNode(true) as Element;
  clone.setAttribute('width', String(width));
  clone.setAttribute('height', String(height));
  if (!clone.getAttribute('xmlns')) {
    clone.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  }
  let url: string | null = null;
  try {
    const xml = new XMLSerializer().serializeToString(clone);
    url = URL.createObjectURL(new Blob([xml], { type: 'image/svg+xml' }));
    const image = new Image();
    await new Promise<void>((resolve, reject) => {
      image.onload = () => resolve();
      image.onerror = () => reject(new Error('svg image load failed'));
      image.src = url as string;
    });
    const canvas = doc.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = typeof canvas.getContext === 'function' ? canvas.getContext('2d') : null;
    if (!ctx) return null;
    ctx.drawImage(image, 0, 0, width, height);
    return { dataUrl: canvas.toDataURL('image/png'), width, height };
  } catch {
    return null;
  } finally {
    if (url) {
      try {
        URL.revokeObjectURL(url);
      } catch {
        // 环境不支持 revoke 时忽略。
      }
    }
  }
}

/**
 * 把克隆文档里的内联 <svg> 替换成栅格化后的 <img>（PNG data URL）。
 * 返回替换与跳过数量，供调用方记录日志；任何单个 SVG 失败都不影响其余节点。
 */
export async function rasterizeInlineSvgs(
  cloneDoc: Document,
  liveDoc: Document | null,
  rasterize: SvgRasterizer = defaultRasterizeSvg,
  limits: InlineSvgLimits = INLINE_SVG_LIMITS,
): Promise<InlineSvgStats> {
  const cloneRoot = cloneDoc.body ?? cloneDoc;
  const cloneSvgs = Array.from(cloneRoot.querySelectorAll('svg'));
  const replacements = new Map<string, string>();
  if (cloneSvgs.length === 0) return { replaced: 0, skipped: 0, replacements };
  const liveRoot = liveDoc ? (liveDoc.body ?? liveDoc) : null;
  const liveSvgs = liveRoot ? Array.from(liveRoot.querySelectorAll('svg')) : [];
  let replaced = 0;
  let skipped = 0;
  let totalChars = 0;
  for (let i = 0; i < cloneSvgs.length; i += 1) {
    const cloneSvg = cloneSvgs[i];
    // 克隆阶段会删除隐藏元素，按下标配对会串位；以克隆节点上的活序号为准。
    const liveIndex = Number.parseInt(cloneSvg.getAttribute(LIVE_SVG_INDEX_ATTR) ?? '', 10);
    const liveSvg = Number.isInteger(liveIndex) ? (liveSvgs[liveIndex] ?? null) : null;
    if (replaced >= limits.maxCount || totalChars >= limits.maxTotalDataUrlChars) {
      skipped += 1;
      continue;
    }
    const size = renderedSvgSize(liveSvg, cloneSvg);
    if (!size || Math.max(size.width, size.height) < MIN_CONTENT_EDGE) {
      skipped += 1;
      continue;
    }
    let raster: RasterizedSvg | null = null;
    try {
      raster = await rasterize(cloneSvg, liveSvg, cloneDoc);
    } catch {
      raster = null;
    }
    if (
      !raster ||
      !raster.dataUrl.startsWith('data:image/png;base64,') ||
      raster.dataUrl.length > limits.maxDataUrlChars ||
      totalChars + raster.dataUrl.length > limits.maxTotalDataUrlChars
    ) {
      skipped += 1;
      continue;
    }
    const placeholder = `${PLACEHOLDER_BASE}svg-${replaced}.png`;
    const img = cloneDoc.createElement('img');
    img.setAttribute('src', placeholder);
    img.setAttribute('width', String(raster.width));
    img.setAttribute('height', String(raster.height));
    const alt = (
      cloneSvg.getAttribute('aria-label') ??
      cloneSvg.querySelector('title')?.textContent ??
      ''
    )
      .replace(/\s+/g, ' ')
      .trim();
    if (alt) img.setAttribute('alt', alt);
    cloneSvg.replaceWith(img);
    replacements.set(placeholder, raster.dataUrl);
    totalChars += raster.dataUrl.length;
    replaced += 1;
  }
  return { replaced, skipped, replacements };
}
