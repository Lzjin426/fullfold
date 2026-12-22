/**
 * 高保真离线快照：把活页面序列化成一份可断网打开的独立 HTML。
 *
 * 与 `article.ts` 的正文提取不同，这里不做白名单重建，而是：
 * 1. 克隆整页 DOM（保留 `<head>`、类名、行内样式与完整版面）；
 * 2. 把可访问的样式表（含内联 `<style>`）按 CSSOM 规则打包进单个 `<style>`，
 *    相对 `url()` 改写为绝对地址；跨域不可读的样式表保留 `<link>` 作为在线回退；
 * 3. 剔除 `<script>`、`on*` 事件属性、`javascript:` 协议、iframe/广告嵌入与 1×1 追踪像素；
 * 4. 把懒加载图片还原为绝对 URL，去掉 `srcset`/`sizes`，交给本地桥下载并改写成相对路径。
 */

import { upgradeImageUrl } from './imageFetch';
import { isNoscriptJunkImageUrl } from './imageJunk';
import { LAZY_IMAGE_ATTRS } from './lazyAttrs';
import { SWEEP_OVERLAY_ATTR } from './snapshotSweep';
import { isWechatUiAsset, sanitizeWechatSnapshot } from './sites/wechatSnapshot';
import { isWechatUrl } from './sites/wechatUrl';

export interface SnapshotDocument {
  html: string;
  /** 快照中出现的图片绝对地址（文档顺序、去重），用于本地桥下载映射。 */
  images: string[];
  /**
   * `images` 中纯由样式表 `background-image` 引出的装饰图（不是任何 `<img>`/海报）。
   * 下载仍然尝试，只为快照外观；失败时不计入「正文未本地化」提示。
   */
  backgroundImages: string[];
  /** 跨域不可读、只能保留 `<link>` 的样式表地址。 */
  blockedStylesheets: string[];
}

/** 社交平台快照：只保留主栏，用平台自己的净化规则替代整页克隆。 */
export interface SnapshotOptions {
  /** 自定义正文 HTML。传入后整页 `<body>` 被替换，不再做活页面元素配对（X 长串拼接走这里）。 */
  bodyHtml?: string;
  /** 离线兜底样式，追加在打包样式之后，保证外链样式表全部失败时排版不散架。 */
  fallbackCss?: string;
  /** 覆盖离线快照的 <title>（组合式快照用文章标题，避免标签页仍是站点原题）。 */
  documentTitle?: string;
  /** 是否收录样式表里的 background-image，默认 true；社交平台关闭以守住 500 张图片上限。 */
  includeCssBackgrounds?: boolean;
  /** 是否补收活页面元素的计算背景图，默认 true；社交平台关闭。 */
  includeLiveBackgrounds?: boolean;
  /** 图片配对之后的平台净化钩子：可删除导航/评论/浮层，或就地替换播放器。 */
  sanitize?: (clone: Document, base: string) => void;
  /** 打包样式文本的总字节上限（默认 8MB）。超出后跳过后续样式表，绝不截断半条规则。 */
  maxCssBytes?: number;
}

const DEFAULT_MAX_CSS_BYTES = 8 * 1024 * 1024;

const LAZY_ATTRS = LAZY_IMAGE_ATTRS;
const URL_ATTRIBUTES = new Set([
  'href',
  'src',
  'xlink:href',
  'action',
  'formaction',
  'poster',
  'data',
  'background',
  'cite',
]);
const DROP_LINK_RELS = new Set([
  'preload',
  'prefetch',
  'preconnect',
  'dns-prefetch',
  'modulepreload',
  'prerender',
  'manifest',
  'icon',
  'apple-touch-icon',
  'mask-icon',
  'alternate',
  'search',
]);

function absoluteUrl(value: string | null | undefined, base: string): string | null {
  const raw = (value ?? '').trim();
  if (!raw || raw.startsWith('data:') || raw.startsWith('blob:')) return raw || null;
  try {
    return new URL(raw, base).href;
  } catch {
    return raw;
  }
}

/** 懒加载占位图：微信未进入视口时 `src/currentSrc` 就是这类 data: 占位，不能盖掉真实 `data-src`。 */
const PLACEHOLDER_SRC_RE = /^(data:image\/(svg|gif|png)|about:blank)/i;

function lazySource(img: Element): string {
  const current = (img.getAttribute('src') ?? '').trim();
  if (current && !PLACEHOLDER_SRC_RE.test(current)) return current;
  for (const attr of LAZY_ATTRS) {
    const candidate = (img.getAttribute(attr) ?? '').trim();
    if (candidate) return candidate;
  }
  return current;
}

/**
 * 解析 `<noscript>` 里的回退图片。浏览器启用脚本时 noscript 内容只是文本节点：
 * 原始标签形态下 `textContent` 直接就是 `<img …>`；少数页面写成实体（`&lt;img`），
 * 先解码再解析（`innerHTML` 取回来是转义形式，不能直接当标签解析）。jsdom 等环境
 * 可能已解析成真实节点，直接取。返回节点挂在独立惰性文档里，不参与活页面配对。
 */
function noscriptImages(noscript: Element, doc: Document): Element[] {
  const direct = Array.from(noscript.querySelectorAll('img'));
  if (direct.length > 0) return direct;
  let markup = (noscript.textContent ?? '').trim();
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
    const holder = doc.implementation.createHTMLDocument('');
    holder.body.innerHTML = markup;
    return Array.from(holder.body.querySelectorAll('img'));
  } catch {
    return [];
  }
}

/** 与 img 相邻（前后兄弟或同父）的 noscript 回退图里可用的真实地址。 */
function noscriptSource(img: Element): string {
  const doc = img.ownerDocument;
  if (!doc) return '';
  const inner: Element[] = [];
  for (const sibling of [img.previousElementSibling, img.nextElementSibling]) {
    if (sibling && sibling.tagName.toLowerCase() === 'noscript') {
      inner.push(...noscriptImages(sibling, doc));
    }
  }
  const parent = img.parentElement;
  if (parent) {
    for (const node of Array.from(parent.children)) {
      if (node.tagName.toLowerCase() === 'noscript') inner.push(...noscriptImages(node, doc));
    }
  }
  for (const candidate of inner) {
    const url = srcsetSource(candidate) || lazySource(candidate);
    if (!url || PLACEHOLDER_SRC_RE.test(url)) continue;
    // 追踪像素常藏在 noscript 回退里（如 Meta Pixel 的 1×1），不能进快照下载清单。
    if (isNoscriptJunkImageUrl(url) || isTinyElement(candidate)) continue;
    return url;
  }
  return '';
}

/**
 * srcset 候选：按 HTML 规范扫描，URL 取到空白为止（允许查询串内含逗号，如 `?resize=300,200`），
 * 候选分隔只认 URL 或描述符末尾的逗号；data: 候选不参与下载。
 */
function srcsetCandidates(value: string): Array<{ url: string; weight: number }> {
  const out: Array<{ url: string; weight: number }> = [];
  let i = 0;
  while (i < value.length) {
    while (i < value.length && /[\s,]/.test(value[i])) i += 1;
    if (i >= value.length) break;
    const start = i;
    while (i < value.length && !/\s/.test(value[i])) i += 1;
    let url = value.slice(start, i);
    let weight = 1;
    if (url.endsWith(',')) {
      url = url.replace(/,+$/, '');
    } else {
      while (i < value.length) {
        while (i < value.length && /\s/.test(value[i])) i += 1;
        if (i >= value.length) break;
        const tokenStart = i;
        while (i < value.length && !/\s/.test(value[i])) i += 1;
        let token = value.slice(tokenStart, i);
        const ends = token.endsWith(',');
        if (ends) token = token.replace(/,+$/, '');
        const match = /^(\d+(?:\.\d+)?)(w|x)$/.exec(token);
        if (match) weight = match[2] === 'w' ? Number(match[1]) : Number(match[1]) * 10000;
        if (ends) break;
      }
    }
    if (!url || /^data:/i.test(url)) continue;
    out.push({ url, weight });
  }
  return out;
}

/** img 自身与所在 picture>source 的最大 srcset 候选：未滚动到的懒加载图常常只留 srcset。 */
function srcsetSource(img: Element): string {
  const picture = img.closest('picture');
  const entries = [
    ...srcsetCandidates(img.getAttribute('srcset') ?? ''),
    ...Array.from(picture?.querySelectorAll('source') ?? []).flatMap((source) =>
      srcsetCandidates(source.getAttribute('srcset') ?? ''),
    ),
  ];
  if (entries.length === 0) return '';
  entries.sort((a, b) => b.weight - a.weight);
  return entries[0].url;
}

/**
 * 图片地址优先级：已真实加载的 currentSrc 优先；其次 src / data-* 懒加载属性；
 * 再从 img srcset 与 picture>source srcset 里取最大候选；最后才看相邻
 * `<noscript><img>` 的回退地址。
 * data: 占位（含 1×1 PNG/JPEG）只有在该图没有真实 srcset 候选时才保留。
 */
function preferredImageSource(img: Element, live?: Element | null): string {
  const currentSrc = ((live as HTMLImageElement | null)?.currentSrc ?? '').trim();
  if (currentSrc && !PLACEHOLDER_SRC_RE.test(currentSrc)) return currentSrc;
  const lazy = lazySource(live ?? img);
  const srcset = srcsetSource(img);
  const lazyUsable = !!lazy && !PLACEHOLDER_SRC_RE.test(lazy);
  if (lazyUsable && (!/^data:/i.test(lazy) || !srcset)) return lazy;
  return srcset || noscriptSource(img) || lazy;
}

/** 把 CSS 里的相对 url() 解析成绝对地址，并和下载清单共用同一升级结果。 */
function rewriteCssUrls(css: string, base: string): string {
  return css.replace(
    /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"\s]*))\s*\)/gi,
    (match, dq: string | undefined, sq: string | undefined, bare: string | undefined) => {
      const raw = dq ?? sq ?? bare ?? '';
      if (!raw || /^(data:|blob:|about:|#)/i.test(raw)) return match;
      try {
        const absolute = new URL(raw.startsWith('//') ? `https:${raw}` : raw, base).href;
        // 快照 HTML/CSS 必须写入升级后的地址，否则与 images[] 下载清单失配。
        return `url("${upgradeImageUrl(absolute)}")`;
      } catch {
        return match;
      }
    },
  );
}

/**
 * 只取 CSS 背景声明里的 url()，不把字体等无关资源塞进图片下载。
 *
 * 按「声明」扫描而不是按分号正则截断，data:image/svg+xml;base64,…
 * 里的分号不会把同一 `background` 后面的真实 https URL 一起截掉。
 */
function backgroundUrls(css: string, base: string): string[] {
  const out: string[] = [];
  const lower = css.toLowerCase();
  let cursor = 0;
  while (cursor < css.length) {
    const match = /background(?:-image)?\s*:/i.exec(css.slice(cursor));
    if (!match || match.index === undefined) break;
    const start = cursor + match.index + match[0].length;
    let i = start;
    let quote: string | null = null;
    let depth = 0;
    while (i < css.length) {
      const ch = css[i];
      if (quote) {
        if (ch === '\\') i += 1;
        else if (ch === quote) quote = null;
      } else if (ch === '"' || ch === "'") {
        quote = ch;
      } else if (ch === '(') {
        depth += 1;
      } else if (ch === ')') {
        depth = Math.max(0, depth - 1);
      } else if ((ch === ';' || ch === '}') && depth === 0) {
        break;
      }
      i += 1;
    }
    const value = css.slice(start, i);
    for (const url of value.matchAll(/url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"\s]*))\s*\)/gi)) {
      const raw = (url[1] ?? url[2] ?? url[3] ?? '').trim();
      if (!raw || /^(data:|blob:|about:|#)/i.test(raw)) continue;
      try {
        const absolute = new URL(raw.startsWith('//') ? `https:${raw}` : raw, base).href;
        out.push(upgradeImageUrl(absolute));
      } catch {
        // 畸形 url() 不阻断快照。
      }
    }
    cursor = Math.max(i + 1, start);
    if (lower.slice(cursor).length === 0) break;
  }
  return out;
}

/** 1×1 / 2×2 的追踪像素，背景图与 poster 都不能进下载清单。 */
function isTinyElement(el: Element): boolean {
  try {
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0 && rect.width <= 2 && rect.height <= 2) return true;
    const html = el as HTMLElement;
    const width = Number.parseFloat(html.style?.width ?? '');
    const height = Number.parseFloat(html.style?.height ?? '');
    if (width > 0 && height > 0 && width <= 2 && height <= 2) return true;
    const attrW = Number.parseInt(el.getAttribute('width') ?? '', 10);
    const attrH = Number.parseInt(el.getAttribute('height') ?? '', 10);
    return attrW > 0 && attrH > 0 && attrW <= 2 && attrH <= 2;
  } catch {
    return false;
  }
}

/** 元素内联/计算样式的背景图绝对地址。 */
function elementBackgroundUrls(el: Element, base: string): string[] {
  if (isTinyElement(el)) return [];
  const inline = (el as HTMLElement).getAttribute?.('style') ?? '';
  const urls = backgroundUrls(inline, base);
  const view = el.ownerDocument?.defaultView;
  if (!view) return urls;
  try {
    const computed = view.getComputedStyle(el).backgroundImage;
    if (computed && computed !== 'none') urls.push(...backgroundUrls(`background-image:${computed}`, base));
  } catch {
    // jsdom/已销毁文档没有计算样式，保留内联结果即可。
  }
  return urls;
}

function mediaTextOf(media: MediaList | string | null | undefined): string {
  const text = typeof media === 'string' ? media : (media?.mediaText ?? '');
  return text.trim();
}

/** 空、`all`、`screen` 对屏幕无条件生效；其余（含 `print`、条件查询）必须进 `@media`。 */
function isUnconditionalMedia(mediaText: string): boolean {
  const normalized = mediaText.trim().toLowerCase();
  return normalized === '' || normalized === 'all' || normalized === 'screen';
}

function wrapMedia(mediaText: string, css: string): string {
  if (!css.trim()) return '';
  if (isUnconditionalMedia(mediaText)) return css;
  return `@media ${mediaText} {\n${css}\n}`;
}

function rulesOf(sheet: CSSStyleSheet, base: string, depth: number): string | null {
  if (sheet.disabled === true) return '';
  let rules: CSSRuleList;
  try {
    rules = sheet.cssRules;
  } catch {
    return null;
  }
  if (!rules) return null;
  const parts: string[] = [];
  for (const rule of Array.from(rules)) {
    if (rule.type === CSSRule.IMPORT_RULE && depth < 4) {
      const importRule = rule as CSSImportRule;
      const imported = importRule.styleSheet;
      if (imported) {
        const inner = rulesOf(imported, imported.href || base, depth + 1);
        if (inner !== null) {
          // 导入规则自己的媒体条件与导入样式表自身的 media 都要保留。
          const wrapped = wrapMedia(mediaTextOf(importRule.media), inner);
          if (wrapped) parts.push(wrapped);
          continue;
        }
      }
      // 无法读取的 @import 直接丢弃：离线打开时也不该产生远程请求。
      continue;
    }
    const text = rule.cssText;
    // 其它扩展注入的样式（如 WebClipper）随对应节点一起丢掉。
    if (/webclipper/i.test(text)) continue;
    // 内联 base64 大字体基本来自扩展注入的图标集（真实网页多走独立 woff2 文件），
    // 既撑大快照又对正文版面无贡献，直接丢弃。
    if (/@font-face/i.test(text) && text.length > 2048 && /data:/i.test(text)) continue;
    parts.push(rewriteCssUrls(text, base));
  }
  return wrapMedia(mediaTextOf(sheet.media), parts.join('\n'));
}

/**
 * 其它浏览器扩展注入的悬浮 UI（如 WebClipper 的保存按钮/评论面板）不是网页内容：
 * 特征是自定义元素 + `position: fixed` 且 z-index 接近 32 位上限。整段剔除。
 */
function isInjectedOverlay(el: Element): boolean {
  const tag = el.tagName.toLowerCase();
  const id = (el.id || '').toLowerCase();
  const classes = (el.getAttribute('class') || '').toLowerCase();
  if (
    tag.startsWith('webclipper-') ||
    id.startsWith('webclipper-') ||
    classes.includes('webclipper')
  ) {
    return true;
  }
  for (const attr of Array.from(el.attributes)) {
    const name = attr.name.toLowerCase();
    if (name.startsWith('data-wxt-') || name.startsWith('data-web-clipper')) return true;
  }
  const style = (el.getAttribute('style') || '').toLowerCase();
  if (!/position:\s*fixed/.test(style)) return false;
  const z = /z-index:\s*(\d+)/.exec(style);
  return z !== null && Number(z[1]) >= 2_000_000_000;
}

/** 解码 HTML 实体、去掉空白/C0 控制符后的小写方案串，用于识别混淆协议。 */
function normalizeScheme(value: string): string {
  const named: Record<string, string> = {
    amp: '&',
    lt: '<',
    gt: '>',
    quot: '"',
    apos: "'",
    colon: ':',
    tab: '\t',
    newline: '\n',
    sol: '/',
  };
  const codePoint = (cp: number): string =>
    Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff ? String.fromCodePoint(cp) : '\uFFFD';
  return value
    .replace(/&#x([0-9a-f]+);?/gi, (_, hex: string) => codePoint(Number.parseInt(hex, 16)))
    .replace(/&#(\d+);?/g, (_, dec: string) => codePoint(Number.parseInt(dec, 10)))
    .replace(/&([a-z]+);/gi, (match, name: string) => named[name.toLowerCase()] ?? match)
    .replace(/[\u0000-\u0020\u007f]/g, '')
    .toLowerCase();
}

function isDangerousUrl(value: string): boolean {
  const normalized = normalizeScheme(value);
  return (
    normalized.startsWith('javascript:') ||
    normalized.startsWith('vbscript:') ||
    normalized.startsWith('data:text/html') ||
    normalized.startsWith('data:application/xhtml') ||
    normalized.startsWith('data:image/svg+xml')
  );
}

function baseStyleFallback(doc: Document): string {
  const view = doc.defaultView;
  if (!view) return '';
  // jsdom 等无媒体查询能力的测试环境里 getComputedStyle 会把 `@media print` 规则当成屏幕样式，
  // 把打印态底色/字号烘焙成无条件 body/html 规则；真实浏览器才有 matchMedia，跳过可避免伪造屏幕样式。
  if (typeof view.matchMedia !== 'function') return '';
  const grab = (el: Element | null): string => {
    if (!el) return '';
    const style = view.getComputedStyle(el);
    const props = [
      ['background-color', style.backgroundColor],
      ['color', style.color],
      ['font-family', style.fontFamily],
      ['font-size', style.fontSize],
      ['line-height', style.lineHeight],
    ]
      .filter(([, value]) => value && value !== 'normal' && value !== 'auto')
      .map(([name, value]) => `${name}:${value}`);
    return props.join(';');
  };
  const html = grab(doc.documentElement);
  const body = grab(doc.body);
  let css = '';
  if (html) css += `html{${html}}\n`;
  if (body) css += `body{${body}}\n`;
  return css;
}

/** 与适配器共用同一内容页判定：`/cgi-bin`、`/mp` 等后台页面不做微信净化。 */
function isWechatSnapshotPage(pageUrl: string): boolean {
  return isWechatUrl(pageUrl);
}

/** 生成高保真离线快照。 */
export function buildSnapshotDocument(
  doc: Document,
  pageUrl: string,
  options: SnapshotOptions = {},
): SnapshotDocument {
  const base = doc.baseURI || pageUrl;
  const clone = doc.cloneNode(true) as Document;
  const blockedStylesheets: string[] = [];
  const composed = typeof options.bodyHtml === 'string';
  // 微信页面样式表里带整套评论表情雪碧图（.we-emoji__*，128×128），
  // 它们是隐藏 UI 装饰，不是文章配图：既不进下载清单，也不该占用 500 张名额。
  const skipImage = isWechatSnapshotPage(pageUrl) ? isWechatUiAsset : () => false;
  // 克隆节点与活页面的对应关系：净化后只给仍保留的节点补算背景图。
  const liveByClone = new Map<Element, Element>();
  if (!composed) {
    const walk = (live: Element, copy: Element): void => {
      if (liveByClone.size >= 30000) return;
      liveByClone.set(copy, live);
      const liveChildren = live.children;
      const copyChildren = copy.children;
      const count = Math.min(liveChildren.length, copyChildren.length);
      for (let i = 0; i < count; i += 1) walk(liveChildren[i], copyChildren[i]);
    };
    if (doc.documentElement && clone.documentElement) {
      walk(doc.documentElement, clone.documentElement);
    }
  }
  const maxCssBytes = options.maxCssBytes ?? DEFAULT_MAX_CSS_BYTES;
  let cssBytes = 0;
  // 扫页定格遮罩绝不能进入快照；即使调用方忘了撤罩，也在克隆后立刻剔除。
  for (const node of Array.from(clone.querySelectorAll(`[${SWEEP_OVERLAY_ATTR}]`))) {
    node.remove();
  }

  // ---------- 样式：CSSOM 打包 ----------
  const cssParts: string[] = [];
  const extraImages: string[] = [];
  const cssSeen = new Set<string>();
  // 样式表里的背景图只作为最低优先级补充；活页面可见元素/内联样式/poster 优先，
  // 避免未使用的图标雪碧图挤占 500 张名额。
  const cssBackgroundImages: string[] = [];
  const bundledHrefs = new Set<string>();
  const bundledInlineNodes = new Set<Node>();
  let unattributedInlineSheets = 0;
  const pushCss = (text: string): void => {
    const trimmed = text.trim();
    if (!trimmed || cssSeen.has(trimmed)) return;
    // 超过预算就整张跳过：截断半条规则会让整段样式失效。
    if (cssBytes + text.length > maxCssBytes) return;
    cssSeen.add(trimmed);
    cssBytes += text.length;
    cssParts.push(text);
    if (options.includeCssBackgrounds !== false) {
      for (const url of backgroundUrls(text, base)) {
        if (!skipImage(url)) cssBackgroundImages.push(url);
      }
    }
  };
  for (const sheet of Array.from(doc.styleSheets)) {
    // 禁用样式表不参与渲染：不合并、不记入任何“已打包”计数，克隆节点原样保留。
    if (sheet.disabled === true) continue;
    const text = rulesOf(sheet, sheet.href || base, 0);
    if (text === null) {
      if (sheet.href) blockedStylesheets.push(sheet.href);
      continue;
    }
    const readable = text.trim().length > 0;
    if (sheet.href) {
      // 空规则表可能只是「还没加载完」：留在 <link> 里当在线回退，
      // 否则离线快照会连带丢失整张样式表。
      if (readable) bundledHrefs.add(sheet.href);
    } else if (sheet.ownerNode) {
      bundledInlineNodes.add(sheet.ownerNode);
    } else {
      unattributedInlineSheets += 1;
    }
    pushCss(text);
  }
  // 组合式快照由平台兜底样式统一控制浅/深色排版；整页快照若自带兜底样式，
  // 也不再掺入活页面的 body 计算色，否则会把深浅色兜底顶掉。
  if (!composed && !options.fallbackCss) {
    const fallback = baseStyleFallback(doc);
    if (fallback.trim()) pushCss(fallback);
  }

  const cloneHead = clone.head ?? clone.querySelector('head');
  // 已打包的内联样式从克隆里移除，避免重复。按活页面节点身份精确匹配，
  // 避免被跳过的 disabled <style> 被按顺序误删；缺失 ownerNode 的引擎/测试替身
  // 退回按「可读内联样式表数量」顺序消费。限定在克隆建立时的子树内精确移除，
  // 同时兼容组合式快照（未建立 liveByClone 时按文档顺序对齐）。
  const cloneStyles = Array.from(clone.querySelectorAll('style'));
  const liveStyles = Array.from(doc.querySelectorAll('style')).filter(
    (el) => !el.closest(`[${SWEEP_OVERLAY_ATTR}]`),
  );
  const alignedStyles = cloneStyles.length === liveStyles.length;
  let inlineBudget = unattributedInlineSheets;
  for (let i = 0; i < cloneStyles.length; i += 1) {
    const node = cloneStyles[i];
    const live = liveByClone.get(node) ?? (alignedStyles ? liveStyles[i] : undefined);
    if (live && bundledInlineNodes.has(live)) {
      node.remove();
      continue;
    }
    // 样式表缺少 ownerNode（旧引擎/测试替身）时无法按身份匹配，退回按数量顺序
    // 消费；disabled 样式不消费，避免误删被跳过的禁用样式表。
    if (inlineBudget > 0 && !(live && (live as HTMLStyleElement).sheet?.disabled)) {
      node.remove();
      inlineBudget -= 1;
    }
  }
  for (const link of Array.from(clone.querySelectorAll('link'))) {
    const rel = (link.getAttribute('rel') ?? '').toLowerCase().split(/\s+/).filter(Boolean);
    if (rel.includes('stylesheet')) {
      const href = absoluteUrl(link.getAttribute('href'), base);
      if (href && bundledHrefs.has(href)) {
        link.remove();
        continue;
      }
      if (href) link.setAttribute('href', href);
      continue;
    }
    if (rel.some((token) => DROP_LINK_RELS.has(token))) {
      link.remove();
    }
  }

  // 组合式正文（X 长串）：整页 body 换成已捕获的主栏切片，后续图片直接从切片里取，
  // 不再和活页面对下标，避免虚拟滚动卸载后配图错位。
  const cloneBody = clone.body ?? clone.querySelector('body');
  if (composed && cloneBody) {
    // 主栏重组不能继承原页的 html/body 主题：X 会把整页刷成纯黑或纯白、小红书用
    // overflow:hidden + position:fixed 锁滚，B 站皮肤还会把背景图画到 body 上。
    // 这里清掉样式属性，只保留 lang/dir 等语义属性，配色交给下方兜底样式。
    for (const root of [clone.documentElement, cloneBody]) {
      if (!root) continue;
      for (const attr of [
        'class',
        'style',
        'data-theme',
        'data-color-mode',
        'data-scheme',
        'data-darkreader-mode',
        'data-darkreader-scheme',
      ]) {
        root.removeAttribute(attr);
      }
    }
    cloneBody.innerHTML = options.bodyHtml as string;
  }

  if (cloneHead) {
    if (options.documentTitle && options.documentTitle.trim()) {
      const titleEl = cloneHead.querySelector('title');
      if (titleEl) titleEl.textContent = options.documentTitle.trim();
      else {
        const title = clone.createElement('title');
        title.textContent = options.documentTitle.trim();
        cloneHead.insertBefore(title, cloneHead.firstChild);
      }
    }
    const style = clone.createElement('style');
    style.setAttribute('data-fullfold-snapshot', '1');
    style.textContent = cssParts.join('\n');
    cloneHead.appendChild(style);
    // 离线兜底排版：外链样式表跨域读不到时也不能散架。
    if (options.fallbackCss && options.fallbackCss.trim()) {
      const fallbackStyle = clone.createElement('style');
      fallbackStyle.setAttribute('data-fullfold-fallback', '1');
      fallbackStyle.textContent = options.fallbackCss;
      if (composed) {
        // 主栏重组没有可继承的站点排版，兜底放最后，保证可读性优先。
        cloneHead.appendChild(fallbackStyle);
      } else {
        // 整页快照保留站点自身排版：兜底放在原页样式之前，原页规则优先，
        // 避免深色系统下全局 body 规则把浅色专栏压成黑底黑字。
        // 插到第一张样式表之前（而不是 meta 之前），保证 charset 仍尽早出现。
        const firstSheet = cloneHead.querySelector('style, link[rel~="stylesheet"]');
        cloneHead.insertBefore(fallbackStyle, firstSheet ?? cloneHead.firstChild);
      }
    }
    // charset 必须尽早出现，保证离线打开时中文不乱码。
    if (!cloneHead.querySelector('meta[charset]')) {
      const meta = clone.createElement('meta');
      meta.setAttribute('charset', 'utf-8');
      cloneHead.insertBefore(meta, cloneHead.firstChild);
    }
  }

  // 图片配对必须先于任何节点删除：删掉的浮层/object 里也可能含 <img>，
  // 先删再按下标对齐会让后续正文配图整体错位。危险节点在图片处理之后再清理。
  const imageCandidates: Array<{ el: Element; url: string }> = [];


  // ---------- 图片：绝对地址 + 去 srcset ----------
  if (composed) {
    // 组合式正文里的图片已经是切片/平台模块写入的绝对地址，直接收进下载清单。
    for (const el of Array.from(clone.querySelectorAll('img'))) {
      const raw = absoluteUrl(preferredImageSource(el), base);
      const resolved = raw ? upgradeImageUrl(raw) : null;
      if (!resolved) continue;
      if (skipImage(resolved)) {
        el.remove();
        continue;
      }
      if (resolved.startsWith('data:')) {
        if (resolved.startsWith('data:image/')) el.setAttribute('src', resolved);
        el.removeAttribute('srcset');
        el.removeAttribute('sizes');
        continue;
      }
      el.setAttribute('src', resolved);
      el.removeAttribute('srcset');
      el.removeAttribute('sizes');
      el.removeAttribute('loading');
      for (const attr of LAZY_ATTRS) el.removeAttribute(attr);
      if (!el.getAttribute('alt')) el.setAttribute('alt', '');
      imageCandidates.push({ el, url: resolved });
    }
  } else {
    // 定格遮罩被移除后，活页面里的截图 img 不能再参与配对，否则后续正文图会整体错位。
    const liveImages = Array.from(doc.images).filter(
      (img) => !img.closest(`[${SWEEP_OVERLAY_ATTR}]`),
    );
    const cloneImages = Array.from(clone.querySelectorAll('img'));
    for (let i = 0; i < cloneImages.length; i += 1) {
      const el = cloneImages[i];
      const live = liveImages[i];
      // 关键修复：未滚到视口的微信图片 `currentSrc` 是 data: 占位图，
      // 优先级必须让给真实 `data-src`，否则快照里全是灰块/占位。
      const liveSrc = (live?.currentSrc ?? '').trim();
      // 未滚入视口时 currentSrc 是 1×1 data: 占位，不能当成「已加载的真实图」。
      const usingLive = !!liveSrc && !PLACEHOLDER_SRC_RE.test(liveSrc);
      // currentSrc 为空时继续看 data-*，最后从 srcset / picture>source 还原懒加载图。
      const preferred = preferredImageSource(el, live ?? null);
      const raw = absoluteUrl(preferred, base);
      const resolved = raw ? upgradeImageUrl(raw) : null;
      if (skipImage(resolved ?? '')) {
        el.remove();
        continue;
      }
      if (!resolved || resolved.startsWith('data:')) {
        if (resolved?.startsWith('data:image/')) {
          el.setAttribute('src', resolved);
        }
        el.removeAttribute('srcset');
        el.removeAttribute('sizes');
        continue;
      }
      // 1×1 追踪像素：直接丢弃，避免离线打开时也发请求。
      const declaredW = Number.parseInt(el.getAttribute('width') ?? live?.getAttribute('width') ?? '', 10);
      const declaredH = Number.parseInt(el.getAttribute('height') ?? live?.getAttribute('height') ?? '', 10);
      // 只有最终选用的就是已加载的真实图时才信 naturalWidth：占位回退到 data-src 的
      // 图片在真实浏览器里 naturalWidth 仍是 1×1，按它判追踪像素会误删正文图。
      const naturalTiny =
        usingLive &&
        !!live &&
        live.naturalWidth > 0 &&
        live.naturalWidth <= 2 &&
        live.naturalHeight > 0 &&
        live.naturalHeight <= 2;
      const declaredTiny = declaredW > 0 && declaredW <= 2 && declaredH > 0 && declaredH <= 2;
      if ((naturalTiny || declaredTiny) && !el.closest('figure') && !el.closest('picture')) {
        el.remove();
        continue;
      }
      el.setAttribute('src', resolved);
      el.removeAttribute('srcset');
      el.removeAttribute('sizes');
      el.removeAttribute('loading');
      // 懒加载壳对离线展示没有意义，留着只会在换图时干扰。
      for (const attr of LAZY_ATTRS) el.removeAttribute(attr);
      if (!el.getAttribute('alt')) el.setAttribute('alt', '');
      imageCandidates.push({ el, url: resolved });
    }
  }
  // 微信：解除脚本显隐、剔除底部推广/评论/二维码（放在图片配对之后，避免下标错位）。
  if (isWechatSnapshotPage(pageUrl)) sanitizeWechatSnapshot(clone);

  // 平台净化（X / 小红书 / B 站）：在图片配对之后剔除导航、侧栏、评论、登录浮层，
  // 或把 MSE 播放器换成封面卡；删掉的节点里的图会因 !isConnected 自动退出下载清单。
  options.sanitize?.(clone, base);

  // 背景图必须等平台净化之后再收集：被删掉的推荐/广告/评论节点里的背景图不能
  // 混进下载清单，否则会白占 500 张名额。内联样式统一改成绝对地址。
  for (const el of Array.from(clone.querySelectorAll('[style]'))) {
    if (!el.isConnected) continue;
    const style = el.getAttribute('style') ?? '';
    const rewritten = rewriteCssUrls(style, base);
    if (rewritten !== style) el.setAttribute('style', rewritten);
    for (const url of elementBackgroundUrls(el, base)) {
      if (!skipImage(url)) extraImages.push(url);
    }
  }
  // 活页面计算样式只补克隆里仍存在的节点（净化后已删的节点不再参与）。
  const view = doc.defaultView;
  if (view && !composed && options.includeLiveBackgrounds !== false) {
    for (const copy of Array.from(clone.querySelectorAll('*')).slice(0, 20000)) {
      if (!copy.isConnected) continue;
      const live = liveByClone.get(copy);
      if (!live) continue;
      try {
        if (live.closest(`[${SWEEP_OVERLAY_ATTR}]`)) continue;
        if (isTinyElement(live)) continue;
        const rect = live.getBoundingClientRect();
        if (rect.width <= 2 || rect.height <= 2) continue;
        const computed = view.getComputedStyle(live);
        if (computed.display === 'none' || computed.visibility === 'hidden') continue;
        const bg = computed.backgroundImage;
        if (!bg || bg === 'none') continue;
        for (const url of backgroundUrls(`background-image:${bg}`, base)) {
          if (!skipImage(url)) extraImages.push(url);
        }
      } catch {
        // 页面中途销毁节点时跳过，不让快照生成失败。
      }
    }
  }

  // 净化钩子可能插入新图（小红书轮播展开、B 站封面卡），补进下载清单。
  const knownImageNodes = new Set(imageCandidates.map((item) => item.el));
  for (const el of Array.from(clone.querySelectorAll('img'))) {
    if (knownImageNodes.has(el)) continue;
    const raw = absoluteUrl(preferredImageSource(el), base);
    const resolved = raw ? upgradeImageUrl(raw) : null;
    if (!resolved || resolved.startsWith('data:')) continue;
    if (skipImage(resolved)) {
      el.remove();
      continue;
    }
    el.setAttribute('src', resolved);
    el.removeAttribute('srcset');
    el.removeAttribute('sizes');
    el.removeAttribute('loading');
    for (const attr of LAZY_ATTRS) el.removeAttribute(attr);
    if (!el.getAttribute('alt')) el.setAttribute('alt', '');
    imageCandidates.push({ el, url: resolved });
  }

  // `<noscript><img>` 回退里的真实地址也补进下载清单：正文占位图已按上面规则
  // 换成正图时通常是同一 URL（自动去重）；页面只在 noscript 里保留高清版时也能一并入库。
  // noscript 回退里最常见的杂图是统计像素（Meta Pixel 等 1×1），一律剔除。
  for (const noscript of Array.from(clone.querySelectorAll('noscript'))) {
    if (!noscript.isConnected) continue;
    for (const inner of noscriptImages(noscript, clone)) {
      if (isTinyElement(inner)) continue;
      const raw = srcsetSource(inner) || lazySource(inner);
      const resolved = raw ? absoluteUrl(raw, base) : null;
      const upgraded = resolved ? upgradeImageUrl(resolved) : null;
      if (!upgraded || upgraded.startsWith('data:') || skipImage(upgraded)) continue;
      if (isNoscriptJunkImageUrl(upgraded)) continue;
      extraImages.push(upgraded);
    }
  }

  for (const video of Array.from(clone.querySelectorAll('video'))) {
    const poster = video.getAttribute('poster');
    if (poster && !isTinyElement(video)) {
      const resolved = absoluteUrl(poster, base);
      if (resolved && !/^(data:|blob:)/i.test(resolved)) {
        const upgraded = upgradeImageUrl(resolved);
        video.setAttribute('poster', upgraded);
        extraImages.push(upgraded);
      }
    }
  }

  // ---------- 其它扩展注入的悬浮 UI ----------
  // 注入节点可能被浏览器挂到 </body> 之后，必须从整个文档根扫描。
  for (const node of Array.from(clone.querySelectorAll('*'))) {
    if (isInjectedOverlay(node)) node.remove();
  }

  // ---------- 危险节点与预算 ----------
  for (const el of Array.from(
    clone.querySelectorAll(
      'script,base,iframe,object,embed,applet,frame,frameset,noframes,template,meta[http-equiv]',
    ),
  )) {
    el.remove();
  }
  for (const source of Array.from(clone.querySelectorAll('picture source'))) {
    source.remove();
  }
  // 先剔除被删节点里的图片，再按 URL 去重；否则浮层图与正文同 URL 时会把正文图误去重。
  const seenImages = new Set<string>();
  const images: string[] = [];
  for (const item of imageCandidates) {
    if (!item.el.isConnected || seenImages.has(item.url)) continue;
    seenImages.add(item.url);
    images.push(item.url);
  }
  // 纯样式表背景图单独标记：仍随 `images` 下载（快照外观），但失败只算快照装饰缺失。
  const backgroundImages: string[] = [];
  for (const url of extraImages) {
    const resolved = upgradeImageUrl(url);
    if (!resolved || /^(data:|blob:)/i.test(resolved) || seenImages.has(resolved)) continue;
    if (skipImage(resolved)) continue;
    seenImages.add(resolved);
    images.push(resolved);
  }
  for (const url of cssBackgroundImages) {
    const resolved = upgradeImageUrl(url);
    if (!resolved || /^(data:|blob:)/i.test(resolved) || seenImages.has(resolved)) continue;
    if (skipImage(resolved)) continue;
    seenImages.add(resolved);
    images.push(resolved);
    backgroundImages.push(resolved);
  }

  // ---------- 属性清洗：事件 / 协议 / 行内表达式 ----------
  for (const el of Array.from(clone.querySelectorAll('*'))) {
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on')) {
        el.removeAttribute(attr.name);
        continue;
      }
      if (name === 'srcdoc' || name === 'nonce' || name === 'integrity') {
        el.removeAttribute(attr.name);
        continue;
      }
      if (URL_ATTRIBUTES.has(name)) {
        if (isDangerousUrl(attr.value)) {
          el.removeAttribute(attr.name);
        }
        continue;
      }
      if (name === 'style') {
        const style = normalizeScheme(attr.value);
        if (
          style.includes('expression(') ||
          style.includes('javascript:') ||
          style.includes('vbscript:') ||
          style.includes('behavior:') ||
          style.includes('-moz-binding')
        ) {
          el.removeAttribute(attr.name);
        }
      }
    }
  }

  const html = `<!doctype html>\n${clone.documentElement.outerHTML}`;
  return { html, images, backgroundImages, blockedStylesheets };
}
