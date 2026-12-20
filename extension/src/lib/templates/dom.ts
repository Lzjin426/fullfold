/**
 * 模板提取共用的只读 DOM 工具：文本归一、可见性过滤、图片地址、元数据与相邻原文。
 * 不依赖站点、不修改传入文档。
 */
import { parseSrcset, resolveOriginalImageUrl } from '../imageResolve';
import { LAZY_IMAGE_ATTRS } from '../lazyAttrs';
import { isJunkImageUrl } from '../imageJunk';
import { MAX_TEMPLATE_IMAGES, MAX_TEMPLATE_TEXT, type TemplateImage } from './types';

const NOISE_TAGS = new Set([
  'script',
  'style',
  'noscript',
  'template',
  'svg',
  'canvas',
  'nav',
  'aside',
  'footer',
  'header',
]);

const INLINE_SKIP_TAGS = new Set(['script', 'style', 'noscript', 'template', 'svg', 'canvas']);

export function cleanText(value: string | null | undefined): string {
  // 半角空白归一成单空格；保留全角空格（如「表 3　标题」）这一常见东亚排版分隔。
  return (value ?? '')
    .replace(/\u00a0/g, ' ')
    .replace(/[^\S\u3000]+/g, ' ')
    .trim();
}

export function clampText(value: string, max = MAX_TEMPLATE_TEXT): string {
  if (value.length <= max) return value;
  return value.slice(0, max).trimEnd();
}

/** 保留块级换行与 `<br>` 的文本，用于多段落容器和地址/规格说明。 */
export function blockText(el: Element | null | undefined): string {
  if (!el) return '';
  const raw = rawTextWithBreaks(el);
  const lines = raw
    .split('\n')
    .map((line) => line.replace(/[ \t ]+/g, ' ').trim())
    .filter((line) => line.length > 0);
  return clampText(lines.join('\n'));
}

function rawTextWithBreaks(node: Node): string {
  if (node.nodeType === 3) return node.nodeValue ?? '';
  if (node.nodeType !== 1) return '';
  const el = node as Element;
  const tag = el.tagName.toLowerCase();
  if (INLINE_SKIP_TAGS.has(tag)) return '';
  if (tag === 'br') return '\n';
  const inner = Array.from(el.childNodes).map(rawTextWithBreaks).join('');
  if (
    tag === 'p' ||
    tag === 'div' ||
    tag === 'li' ||
    tag === 'dd' ||
    tag === 'dt' ||
    tag === 'tr' ||
    tag === 'h1' ||
    tag === 'h2' ||
    tag === 'h3' ||
    tag === 'h4' ||
    tag === 'h5' ||
    tag === 'h6' ||
    tag === 'blockquote' ||
    tag === 'details' ||
    tag === 'summary' ||
    tag === 'figcaption'
  ) {
    return `${inner}\n`;
  }
  return inner;
}

export function elementText(el: Element | null | undefined): string {
  return cleanText(el?.textContent ?? '');
}

export function tagOf(el: Element): string {
  return el.tagName.toLowerCase();
}

export function isElementHidden(el: Element): boolean {
  let cur: Element | null = el;
  while (cur) {
    if (cur.hasAttribute('hidden') || cur.hasAttribute('inert')) return true;
    const style = cur.getAttribute('style') ?? '';
    if (/(?:^|;)\s*(?:display\s*:\s*none|visibility\s*:\s*hidden)\b/i.test(style)) return true;
    cur = cur.parentElement;
  }
  return false;
}

export function closestNoise(el: Element): Element | null {
  try {
    return el.closest(
      'nav, aside, footer, [role="navigation"], [role="complementary"], [role="banner"], [aria-hidden="true"]',
    );
  } catch {
    return null;
  }
}

export function matchesAny(el: Element, selector: string): boolean {
  try {
    return el.matches(selector);
  } catch {
    return false;
  }
}

export function queryAllSafe(root: ParentNode, selector: string): Element[] {
  try {
    return Array.from(root.querySelectorAll(selector));
  } catch {
    return [];
  }
}

export function classIdHint(el: Element): string {
  return `${el.getAttribute('class') ?? ''} ${el.getAttribute('id') ?? ''}`.toLowerCase();
}

export function getMeta(doc: Document, key: string): string {
  const wanted = key.toLowerCase();
  for (const meta of Array.from(doc.querySelectorAll('meta'))) {
    const name = (meta.getAttribute('property') || meta.getAttribute('name') || '').toLowerCase();
    if (name === wanted) {
      const content = cleanText(meta.getAttribute('content'));
      if (content) return content;
    }
  }
  return '';
}

/** 按 schema/OG 名称查找 meta，多个同名属性合并返回（图片等可能多个）。 */
export function getMetaAll(doc: Document, key: string): string[] {
  const wanted = key.toLowerCase();
  const out: string[] = [];
  for (const meta of Array.from(doc.querySelectorAll('meta'))) {
    const name = (meta.getAttribute('property') || meta.getAttribute('name') || '').toLowerCase();
    if (name !== wanted) continue;
    const content = cleanText(meta.getAttribute('content'));
    if (content && !out.includes(content)) out.push(content);
  }
  return out;
}

export function absolutizeUrl(raw: string | null | undefined, baseUrl: string): string {
  const trimmed = cleanText(raw);
  if (!trimmed) return '';
  if (/^(?:data|blob|javascript|about|mailto|tel):/i.test(trimmed)) return '';
  try {
    return new URL(trimmed, baseUrl || undefined).href;
  } catch {
    return '';
  }
}

function isPlaceholderImageSrc(src: string): boolean {
  return !src || /^(?:data|blob|javascript|about):/i.test(src);
}

/**
 * 读取 `<img>` 当前最可能的主图地址：与共享原图候选同序
 * （picture/srcset 最大候选 -> 懒加载属性 -> currentSrc -> src），
 * 并使用共享 `parseSrcset` 解析（URL 里的逗号不会被切断）。
 */
export function imageRawSource(img: Element, baseUrl = ''): string {
  const candidates: string[] = [];
  const push = (raw: string | null | undefined): void => {
    const value = cleanText(raw);
    if (value && !candidates.includes(value)) candidates.push(value);
  };
  const picture = img.closest('picture');
  const srcsets = [
    ...(picture
      ? Array.from(picture.querySelectorAll('source')).map(
          (source) => source.getAttribute('srcset') || source.getAttribute('data-srcset'),
        )
      : []),
    img.getAttribute('srcset') || img.getAttribute('data-srcset'),
  ];
  const picks = srcsets.flatMap((srcset) => parseSrcset(srcset, baseUrl));
  picks.sort((a, b) => {
    if (a.unit === b.unit) return b.score - a.score;
    if (a.unit === 'w') return -1;
    if (b.unit === 'w') return 1;
    if (a.unit === 'x') return -1;
    if (b.unit === 'x') return 1;
    return 0;
  });
  for (const pick of picks) push(pick.url);
  for (const attr of LAZY_IMAGE_ATTRS) push(img.getAttribute(attr));
  const currentSrc =
    typeof (img as HTMLImageElement).currentSrc === 'string'
      ? (img as HTMLImageElement).currentSrc
      : '';
  push(currentSrc);
  push(img.getAttribute('src'));
  const usable = candidates.find((value) => !isPlaceholderImageSrc(value));
  return usable ?? cleanText(img.getAttribute('src'));
}

/** 模板里的图片地址归一：仅清理无 query/hash 的静态路径重复斜杠，签名/带参地址原样保留。 */
export function normalizeTemplateImageUrl(url: string): string {
  try {
    const parsed = new URL(url);
    // 签名 URL 的路径与参数共同参与签名，任何改写都可能让链接失效。
    if (parsed.search || parsed.hash) return url;
    const cleanedPath = parsed.pathname.replace(/\/{2,}/g, '/');
    if (cleanedPath === parsed.pathname) return url;
    parsed.pathname = cleanedPath;
    return parsed.href;
  } catch {
    return url;
  }
}

interface TemplateImageAddress {
  url: string;
  host: string;
  pathname: string;
  basePath: string;
  ext: string;
  searchKey: string;
  hash: string;
  size: number | null;
}

/** 渲染变换参数可从去重键里忽略；签名参数、裸 hash 查询与片段必须保留。 */
function templateImageSearchKey(parsed: URL): string {
  const search = parsed.search;
  if (!search) return '';
  const keys = Array.from(parsed.searchParams.keys());
  const hasBareHash = !search.includes('=');
  const hasSigned = hasBareHash || keys.some((key) => IMAGE_SIGNED_PARAM_RE.test(key));
  const transformOnly =
    !hasSigned &&
    keys.length > 0 &&
    keys.every((key) => IMAGE_TRANSFORM_PARAM_RE.test(key));
  return transformOnly ? '' : search;
}

function parseTemplateImageAddress(rawUrl: string): TemplateImageAddress | null {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
    const pathname = parsed.pathname.replace(/\/{2,}/g, '/');
    const filename = pathname.slice(pathname.lastIndexOf('/') + 1);
    if (!filename) return null;
    const dot = filename.lastIndexOf('.');
    const stem = dot > 0 ? filename.slice(0, dot) : filename;
    const ext = dot > 0 ? filename.slice(dot).toLowerCase() : '';
    let base = stem;
    let size: number | null = null;
    const dimension = /^(.*?)([._-])(\d{2,4})(?:x(\d{2,4}))?$/.exec(stem);
    if (dimension) {
      const separator = dimension[2] ?? '';
      const width = Number.parseInt(dimension[3] ?? '', 10);
      const height = dimension[4] ? Number.parseInt(dimension[4], 10) : null;
      const plausible =
        height !== null
          ? width >= 50 && height >= 50 && width <= 10000 && height <= 10000
          : isPlausibleBareImageSize(width, separator);
      if (plausible) {
        base = dimension[1] || stem;
        size = Math.max(width, height ?? width);
      }
    }
    const dir = pathname.slice(0, pathname.length - filename.length);
    return {
      url: rawUrl,
      host: parsed.host.toLowerCase(),
      pathname,
      basePath: `${dir}${base}${ext}`,
      ext,
      searchKey: templateImageSearchKey(parsed),
      hash: parsed.hash,
      size,
    };
  } catch {
    return null;
  }
}

/**
 * 裸数字后缀只有在像展示尺寸时才当作变体（点号分隔如 `0J2213.220`，或整百宽度）；
 * `IMG_1001`/`IMG_1002`、`photo-123`/`photo-124` 这类序号保留为不同图片。
 */
function isPlausibleBareImageSize(value: number, separator: string): boolean {
  if (value < 50 || value > 10000 || value % 10 !== 0) return false;
  return separator === '.' || value % 100 === 0;
}

/** 同一张图片的尺寸变体（如 0J2213.220 / 0J2213.1200）才视为同一归属。 */
function sameTemplateImageFamily(a: TemplateImageAddress, b: TemplateImageAddress): boolean {
  if (
    a.host !== b.host ||
    a.basePath !== b.basePath ||
    a.ext !== b.ext ||
    a.searchKey !== b.searchKey ||
    a.hash !== b.hash
  ) {
    return false;
  }
  if (a.pathname === b.pathname) return true;
  return a.size !== null && b.size !== null;
}

/** 保留 query 签名与 hash 片段，仅交给既有站点规则做原图升级。 */
function resolveTemplateUpgradeUrl(raw: string, baseUrl: string): string {
  const absolute = absolutizeUrl(raw, baseUrl);
  if (!absolute) return '';
  let body = absolute;
  let hash = '';
  const hashAt = absolute.indexOf('#');
  if (hashAt >= 0) {
    body = absolute.slice(0, hashAt);
    hash = absolute.slice(hashAt);
  }
  const upgraded = resolveOriginalImageUrl(body, baseUrl);
  if (!upgraded) return '';
  return normalizeTemplateImageUrl(`${upgraded}${hash}`);
}

/** 从同图元素的 data-gallery-pictures（原页图库清单）找匹配这张图的原图候选。 */
function galleryOriginalCandidates(
  img: Element,
  current: TemplateImageAddress,
  baseUrl: string,
): string[] {
  const raw =
    img.getAttribute('data-gallery-pictures') ??
    img.closest('[data-gallery-pictures]')?.getAttribute('data-gallery-pictures') ??
    '';
  if (!raw) return [];
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return [];
  }
  const list: unknown[] = Array.isArray(parsed)
    ? parsed
    : parsed && typeof parsed === 'object'
      ? [parsed]
      : [];
  const pictureId = cleanText(
    img.getAttribute('data-picture-id') ??
      img.closest('[data-picture-id]')?.getAttribute('data-picture-id') ??
      '',
  );
  const out: string[] = [];
  for (const entry of list) {
    if (!entry || typeof entry !== 'object') continue;
    const item = entry as Record<string, unknown>;
    let matches = pictureId !== '' && cleanText(String(item.id ?? '')) === pictureId;
    if (!matches) {
      for (const key of ['url_full', 'url_medium', 'url_tiny', 'url_large', 'url_original', 'url']) {
        const value = item[key];
        if (typeof value !== 'string') continue;
        const resolved = resolveTemplateUpgradeUrl(value, baseUrl);
        const address = parseTemplateImageAddress(resolved);
        if (address && sameTemplateImageFamily(address, current)) {
          matches = true;
          break;
        }
      }
    }
    if (!matches) continue;
    for (const key of ['url_full', 'url_large', 'url_original', 'url_medium', 'url_tiny', 'url']) {
      const value = item[key];
      if (typeof value === 'string' && value.trim()) out.push(value.trim());
    }
  }
  return out;
}

export function resolveTemplateImageUrl(img: Element, baseUrl: string): string {
  const raw = imageRawSource(img, baseUrl);
  if (!raw) return '';
  const resolvedCurrent = resolveTemplateUpgradeUrl(raw, baseUrl);
  if (!resolvedCurrent || isJunkImageUrl(resolvedCurrent)) return '';
  const current = parseTemplateImageAddress(resolvedCurrent);
  if (!current) return resolvedCurrent;
  const candidates: string[] = [];
  const pushCandidate = (rawCandidate: string | null | undefined): void => {
    const value = cleanText(rawCandidate);
    if (value && !candidates.includes(value)) candidates.push(value);
  };
  for (const candidate of galleryOriginalCandidates(img, current, baseUrl)) pushCandidate(candidate);
  const anchor = img.closest('a[href]');
  if (anchor && anchor.querySelectorAll('img').length === 1) {
    pushCandidate(anchor.getAttribute('href'));
  }
  for (const rawCandidate of candidates) {
    const resolved = resolveTemplateUpgradeUrl(rawCandidate, baseUrl);
    if (!resolved || isJunkImageUrl(resolved)) continue;
    const address = parseTemplateImageAddress(resolved);
    if (!address || !sameTemplateImageFamily(address, current)) continue;
    if ((address.size ?? 0) < (current.size ?? 0)) continue;
    return resolved;
  }
  // 原图候选不可解析/不归属这张图/更小时，降级保留当前页面实际展示的干净地址。
  return resolvedCurrent;
}

const DECORATIVE_CLASS_RE =
  /(?:^|[-_\s/])(?:logo|icon|icons|sprite|avatar|emoji|badge|flag|star|rating|pixel|tracker|spinner|loading|rohs|compliant|compare|share|social|payment|shipping|wishlist|secure)(?:[-_\s/0-9]|$)/i;
/** 文件名词级强装饰词：只用于 URL，不含 star/share/payment 这类普通商品文件名用词。 */
const DECORATIVE_FILENAME_TOKEN_RE =
  /^(?:logo|icon|icons|sprite|avatar|emoji|pixel|tracker|spinner|loading|placeholder)$/i;

function isDecorativeImageFilename(url: string): boolean {
  if (!url) return false;
  let pathname = url;
  try {
    pathname = new URL(url, 'https://template.invalid/').pathname;
  } catch {
    // 保持原样
  }
  const filename = pathname.slice(pathname.lastIndexOf('/') + 1);
  if (!filename) return false;
  const stem = filename.replace(/\.[a-z0-9]+$/i, '');
  return stem.split(/[-_@.\s]+/).some((token) => DECORATIVE_FILENAME_TOKEN_RE.test(token));
}

export function isDecorativeImage(img: Element): boolean {
  // 类名/ID 代表站点明确的装饰语义；alt 可描述真实商品（如 "Star Wars 手办"），不参与判定。
  if (DECORATIVE_CLASS_RE.test(classIdHint(img))) return true;
  if (isDecorativeImageFilename(imageRawSource(img))) return true;
  const width = Number.parseInt(img.getAttribute('width') ?? '', 10);
  const height = Number.parseInt(img.getAttribute('height') ?? '', 10);
  if (Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0 && width <= 60 && height <= 60) {
    return true;
  }
  return img.closest('nav, aside, footer, [role="navigation"], [role="complementary"]') !== null;
}

const IMAGE_TRANSFORM_PARAM_RE =
  /^(?:w|h|width|height|quality|q|fit|bounds|canvas|optimize|auto|format|fm|crop|resize|bg-color|bg|dpr|scale|size)$/i;
const IMAGE_SIGNED_PARAM_RE =
  /^(?:sig|signature|token|key|auth|expires|exp|policy|hash|x-amz-|x-goog-|x-cdn-)/i;

/**
 * 同一张商品图的尺寸/压缩参数变体只保留首个。
 * 只忽略纯渲染变换参数；签名参数、裸 hash 查询与无扩展名的动态图片地址都按键保留，
 * 避免把两张不同图片或不同签名的地址错误合并。
 */
function templateImageDedupeKey(url: string): string {
  try {
    const parsed = new URL(url);
    const pathname = parsed.pathname.replace(/\/{2,}/g, '/');
    const base = `${parsed.protocol}//${parsed.host}${pathname}`;
    return `${base}${templateImageSearchKey(parsed)}${parsed.hash}`;
  } catch {
    return url;
  }
}

export type TemplateImagePushResult = 'ignored' | 'added' | 'upgraded' | 'duplicate' | 'overflow';

/** 同一张图的结构化地址与 DOM 地址只保留分辨率更高的一份，避免重复图与失败计数翻倍。 */
function addTemplateImage(
  out: TemplateImage[],
  seen: Set<string>,
  url: string,
  rawAlt: string,
): TemplateImagePushResult {
  const key = templateImageDedupeKey(url);
  if (seen.has(key)) return 'duplicate';
  const parsed = parseTemplateImageAddress(url);
  if (parsed) {
    for (let i = 0; i < out.length; i += 1) {
      const existing = out[i];
      if (!existing) continue;
      const existingParsed = parseTemplateImageAddress(existing.url);
      if (!existingParsed || !sameTemplateImageFamily(existingParsed, parsed)) continue;
      const candidateScore = parsed.size ?? 0;
      const existingScore = existingParsed.size ?? 0;
      if (candidateScore > existingScore) {
        seen.delete(templateImageDedupeKey(existing.url));
        const candidateAlt = cleanText(rawAlt);
        const alt = candidateAlt || existing.alt;
        out[i] = alt ? { url, alt } : { url };
        seen.add(key);
        return 'upgraded';
      }
      return 'duplicate';
    }
  }
  if (out.length >= MAX_TEMPLATE_IMAGES) return 'overflow';
  const cleanedAlt = cleanText(rawAlt);
  out.push(cleanedAlt ? { url, alt: cleanedAlt } : { url });
  seen.add(key);
  return 'added';
}

export function pushTemplateImage(
  out: TemplateImage[],
  seen: Set<string>,
  img: Element,
  baseUrl: string,
): TemplateImagePushResult {
  const url = resolveTemplateImageUrl(img, baseUrl);
  if (!url) return 'ignored';
  return addTemplateImage(out, seen, url, img.getAttribute('alt') ?? '');
}

export function pushTemplateImageUrl(
  out: TemplateImage[],
  seen: Set<string>,
  raw: string,
  baseUrl: string,
  alt = '',
): TemplateImagePushResult {
  const url = resolveTemplateUpgradeUrl(raw, baseUrl);
  if (!url || isJunkImageUrl(url)) return 'ignored';
  return addTemplateImage(out, seen, url, alt);
}

export interface MainHeading {
  el: Element | null;
  text: string;
}

/** 页面主标题：优先主内容区里的第一个可见 `h1`，其次全页第一个。 */
export function findMainHeading(doc: Document): MainHeading {
  const roots = [
    doc.querySelector('main'),
    doc.querySelector('article'),
    doc.querySelector('[role="main"]'),
    doc.body,
  ].filter((root): root is Element => root !== null);
  for (const root of roots) {
    for (const h1 of queryAllSafe(root, 'h1')) {
      if (isElementHidden(h1) || closestNoise(h1)) continue;
      const text = elementText(h1);
      if (text) return { el: h1, text };
    }
  }
  for (const h1 of queryAllSafe(doc, 'h1')) {
    if (isElementHidden(h1) || closestNoise(h1)) continue;
    const text = elementText(h1);
    if (text) return { el: h1, text };
  }
  return { el: null, text: '' };
}

/** 页面标题回退：主 h1 -> og:title -> document.title。 */
export function pageTitleText(doc: Document, explicitTitle = ''): string {
  const main = findMainHeading(doc);
  if (main.text) return main.text;
  const cleanExplicit = cleanText(explicitTitle);
  if (cleanExplicit) return cleanExplicit;
  const ogTitle = getMeta(doc, 'og:title');
  if (ogTitle) return ogTitle;
  return cleanText(doc.title);
}

export function siteLine(doc: Document): string {
  const site = getMeta(doc, 'og:site_name') || getMeta(doc, 'application-name');
  return clampText(site.trim(), 300);
}

/** 文本块是否只是 UI 控件/表单工具栏，不该被当成原文段落。 */
export function isControlLikeBlock(el: Element): boolean {
  if (el.querySelector('input, select, textarea, button, [role="button"]')) return true;
  const tag = tagOf(el);
  if (tag === 'form' || tag === 'button' || tag === 'label' || tag === 'input' || tag === 'select' || tag === 'textarea') {
    return true;
  }
  const hint = classIdHint(el);
  if (/(?:table-?actions?|toolbar|controls?|filter|sort|pagination|share|social)/i.test(hint)) return true;
  return false;
}

export function isFootnoteLikeElement(el: Element): boolean {
  const tag = tagOf(el);
  if (tag === 'small' || tag === 'tfoot') return true;
  if (tag === 'figcaption') return false;
  const hint = classIdHint(el);
  return /(?:footnote|table-?note|note|source|provenance|condition|caption|annotation|legend|comment|注释|注记|说明|出处|来源|备注)/i.test(hint);
}

/**
 * 把一个相邻元素展开成若干原文文本块。
 * 段落本身保持完整；容器里的多个段落/列表项分别返回，便于折叠区逐段展示。
 */
export function collectProseBlocks(el: Element): string[] {
  if (isElementHidden(el)) return [];
  const tag = tagOf(el);
  if (NOISE_TAGS.has(tag) || tag === 'table' || tag === 'form' || isControlLikeBlock(el)) return [];
  if (el.querySelector('table')) return [];
  if (tag === 'p' || tag === 'blockquote' || tag === 'figcaption' || tag === 'small' || tag === 'summary') {
    const text = blockText(el);
    return text ? [text] : [];
  }
  if (tag === 'details') {
    const summary = el.querySelector(':scope > summary');
    const cloneChildren = Array.from(el.children).filter((child) => child !== summary);
    const inner = cloneChildren.flatMap((child) => collectProseBlocks(child));
    if (inner.length > 0) return inner;
    const full = blockText(el);
    const summaryText = blockText(summary);
    const body = summaryText && full.startsWith(summaryText) ? full.slice(summaryText.length).trim() : full;
    return body ? [body] : [];
  }
  const blockChildren = Array.from(el.children).filter((child) => {
    const t = tagOf(child);
    return (
      t === 'p' ||
      t === 'li' ||
      t === 'blockquote' ||
      t === 'div' ||
      t === 'section' ||
      t === 'details' ||
      t === 'small' ||
      t === 'ul' ||
      t === 'ol' ||
      t === 'figure'
    );
  });
  if (blockChildren.length > 0) {
    if (tag === 'ul' || tag === 'ol') {
      const items = Array.from(el.children)
        .filter((child) => tagOf(child) === 'li')
        .map((child) => blockText(child))
        .filter(Boolean);
      if (items.length > 0) return items;
    }
    const nested = blockChildren.flatMap((child) => collectProseBlocks(child));
    if (nested.length > 0) return nested;
  }
  const text = blockText(el);
  if (!text) return [];
  if (tag === 'ul' || tag === 'ol') {
    return text
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean);
  }
  return [text];
}

/** 找紧邻表格的包裹层：仅向上穿过没有兄弟内容的单子 `div` 包裹。 */
export function tableAnchorNode(table: Element): Element {
  let node: Element = table;
  for (let depth = 0; depth < 3; depth += 1) {
    const parent = node.parentElement;
    if (!parent) break;
    if (tagOf(parent) !== 'div' && tagOf(parent) !== 'figure') break;
    const elementChildren = Array.from(parent.children).filter((child) => !['script', 'style', 'noscript'].includes(tagOf(child)));
    if (elementChildren.length !== 1 || elementChildren[0] !== node) break;
    node = parent;
  }
  return node;
}

export interface NearbyTableContext {
  heading: string;
  caption: string;
  notes: string[];
  before: string[];
  after: string[];
}

function pushUnique(out: string[], value: string): void {
  const clean = cleanText(value);
  if (!clean || out.includes(clean)) return;
  out.push(clean);
}

function tableCaptionText(table: Element): string {
  for (const child of Array.from(table.children)) {
    if (tagOf(child) === 'caption') return blockText(child);
  }
  const caption = table.querySelector('caption');
  return caption ? blockText(caption) : '';
}

function tfootTexts(table: Element): string[] {
  const out: string[] = [];
  for (const foot of queryAllSafe(table, 'tfoot')) {
    for (const row of Array.from(foot.children)) {
      if (tagOf(row) !== 'tr') continue;
      const cells = Array.from(row.children).map((cell) => blockText(cell)).filter(Boolean);
      if (cells.length > 0) out.push(cells.join(' · '));
    }
  }
  return out;
}

/**
 * 收集主表周围的标题、题注、脚注/注记与前后原文块。
 * 只沿表格所在父级与紧邻包裹层取相邻块，绝不扫全页正文。
 */
export function collectTableContext(table: Element, doc: Document): NearbyTableContext {
  const anchor = tableAnchorNode(table);
  let parent: Element | null = anchor.parentElement;
  if (!parent) {
    return { heading: '', caption: '', notes: [], before: [], after: [] };
  }
  let foundHeading = '';
  const caption = tableCaptionText(table);
  const notes: string[] = [];
  for (const text of tfootTexts(table)) pushUnique(notes, text);
  const describedBy = cleanText(table.getAttribute('aria-describedby'));
  for (const id of describedBy.split(/\s+/).filter(Boolean)) {
    const target = doc.getElementById(id);
    if (target) {
      for (const block of collectProseBlocks(target)) pushUnique(notes, block);
    }
  }

  const before: string[] = [];
  const after: string[] = [];
  let node: Element = anchor;
  for (let level = 0; level < 4 && parent; level += 1) {
    const siblings = Array.from(parent.children);
    const index = siblings.indexOf(node);
    if (index < 0) break;
    if (level > 0 && (before.length === 0 || foundHeading === '') && index >= 0) {
      // 包裹层里的空位继续向上找，但要避免跨过 main/article/body。
    }
    // 向前：先按从近到远收集，再按原文档顺序拼回（多段前文不能倒序）。
    let pendingBefore: string[] = [];
    for (let i = index - 1; i >= 0 && pendingBefore.length < 4; i -= 1) {
      const sib = siblings[i] as Element;
      if (isElementHidden(sib)) continue;
      const tag = tagOf(sib);
      if (NOISE_TAGS.has(tag)) continue;
      if (tag === 'h1' || tag === 'h2' || tag === 'h3' || tag === 'h4' || tag === 'h5' || tag === 'h6') {
        if (!foundHeading) foundHeading = elementText(sib);
        break;
      }
      if (tag === 'table' || sib.querySelector('table')) break;
      if (isControlLikeBlock(sib)) continue;
      const blocks = collectProseBlocks(sib);
      if (blocks.length === 0) continue;
      const isNote = isFootnoteLikeElement(sib);
      if (isNote) {
        for (const block of blocks) pushUnique(notes, block);
      } else {
        // 同一容器内的多段/多列表项必须整批前置，保持容器内部原顺序不反转。
        pendingBefore = [...blocks, ...pendingBefore];
        if (pendingBefore.length > 4) pendingBefore = pendingBefore.slice(-4);
      }
    }
    if (pendingBefore.length > 4) pendingBefore = pendingBefore.slice(-4);
    for (const block of pendingBefore) pushUnique(before, block);
    // 向后：脚注/注记与后续原文块；遇到新标题或另一张表停止。
    for (let i = index + 1; i < siblings.length && after.length < 4; i += 1) {
      const sib = siblings[i] as Element;
      if (isElementHidden(sib)) continue;
      const tag = tagOf(sib);
      if (NOISE_TAGS.has(tag)) continue;
      if (/^h[1-6]$/.test(tag)) break;
      if (tag === 'table' || sib.querySelector('table')) break;
      if (isControlLikeBlock(sib)) continue;
      const blocks = collectProseBlocks(sib);
      if (blocks.length === 0) continue;
      const isNote = isFootnoteLikeElement(sib);
      for (const block of blocks) {
        if (isNote) pushUnique(notes, block);
        else pushUnique(after, block);
      }
    }
    // 已到页面主内容边界就不再往上扫，避免拿到无关文章段落。
    if (
      parent.matches('main, article, body, section, [role="main"]') ||
      tagOf(parent) === 'body'
    ) {
      break;
    }
    const nextParent: Element | null = parent.parentElement;
    if (!nextParent) break;
    node = parent;
    parent = nextParent;
    // 只在当前层没找到任何标题和正文时继续向上；已有邻近块就以最近的为准。
    if (foundHeading || before.length > 0 || after.length > 0 || notes.length > 1) break;
  }
  const finalHeading = cleanText(foundHeading);
  const finalCaption = cleanText(caption);
  return {
    heading: finalHeading,
    caption: finalCaption,
    notes,
    before,
    after,
  };
}

/** 找到元素在视口/文档中的顺序距离（用 DOM 文档序，jsdom 无布局也稳定）。 */
export function documentOrder(a: Element, b: Element): number {
  if (a === b) return 0;
  const pos = a.compareDocumentPosition(b);
  return pos & Node.DOCUMENT_POSITION_FOLLOWING ? 1 : -1;
}

export function collectMetaKeywords(doc: Document): string {
  return [
    pageTitleText(doc),
    doc.title,
    getMeta(doc, 'og:title'),
    getMeta(doc, 'description'),
    getMeta(doc, 'og:description'),
  ]
    .map(cleanText)
    .filter(Boolean)
    .join(' ');
}
