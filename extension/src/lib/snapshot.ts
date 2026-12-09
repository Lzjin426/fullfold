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
import { SWEEP_OVERLAY_ATTR } from './snapshotSweep';
import { sanitizeWechatSnapshot } from './sites/wechatSnapshot';
import { isWechatUrl } from './sites/wechatUrl';

export interface SnapshotDocument {
  html: string;
  /** 快照中出现的图片绝对地址（文档顺序、去重），用于本地桥下载映射。 */
  images: string[];
  /** 跨域不可读、只能保留 `<link>` 的样式表地址。 */
  blockedStylesheets: string[];
}

const LAZY_ATTRS = ['data-src', 'data-actualsrc', 'data-original', 'data-lazy-src', 'data-url'];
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
const PLACEHOLDER_SRC_RE = /^(data:image\/(svg|gif)|about:blank)/i;

function lazySource(img: Element): string {
  const current = (img.getAttribute('src') ?? '').trim();
  if (current && !PLACEHOLDER_SRC_RE.test(current)) return current;
  for (const attr of LAZY_ATTRS) {
    const candidate = (img.getAttribute(attr) ?? '').trim();
    if (candidate) return candidate;
  }
  return current;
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

function rulesOf(sheet: CSSStyleSheet, base: string, depth: number): string | null {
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
      const imported = (rule as CSSImportRule).styleSheet;
      if (imported) {
        const inner = rulesOf(imported, imported.href || base, depth + 1);
        if (inner !== null) {
          parts.push(inner);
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
  return parts.join('\n');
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
export function buildSnapshotDocument(doc: Document, pageUrl: string): SnapshotDocument {
  const base = doc.baseURI || pageUrl;
  const clone = doc.cloneNode(true) as Document;
  const blockedStylesheets: string[] = [];
  // 扫页定格遮罩绝不能进入快照；即使调用方忘了撤罩，也在克隆后立刻剔除。
  for (const node of Array.from(clone.querySelectorAll(`[${SWEEP_OVERLAY_ATTR}]`))) {
    node.remove();
  }

  // ---------- 样式：CSSOM 打包 ----------
  const cssParts: string[] = [];
  const extraImages: string[] = [];
  const cssSeen = new Set<string>();
  // 样式表里的背景图只作为最低优先级补充；活页面可见元素/内联样式/poster 优先，
  // 避免未使用的图标雪碧图挤占 200 张名额。
  const cssBackgroundImages: string[] = [];
  const bundledHrefs = new Set<string>();
  let readableInlineSheets = 0;
  const pushCss = (text: string): void => {
    const trimmed = text.trim();
    if (!trimmed || cssSeen.has(trimmed)) return;
    cssSeen.add(trimmed);
    cssParts.push(text);
    for (const url of backgroundUrls(text, base)) cssBackgroundImages.push(url);
  };
  for (const sheet of Array.from(doc.styleSheets)) {
    const text = rulesOf(sheet, sheet.href || base, 0);
    if (text === null) {
      if (sheet.href) blockedStylesheets.push(sheet.href);
      continue;
    }
    if (sheet.href) {
      bundledHrefs.add(sheet.href);
    } else {
      readableInlineSheets += 1;
    }
    pushCss(text);
  }
  const fallback = baseStyleFallback(doc);
  if (fallback.trim()) pushCss(fallback);

  const cloneHead = clone.head ?? clone.querySelector('head');
  // 已打包的内联样式从克隆里移除，避免重复；jsdom 等环境下无法按节点身份匹配，
  // 因此按「可读内联样式表数量」顺序消费 `<style>` 节点。
  let inlineBudget = readableInlineSheets;
  for (const node of Array.from(clone.querySelectorAll('style'))) {
    if (inlineBudget > 0) {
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

  if (cloneHead) {
    const style = clone.createElement('style');
    style.setAttribute('data-fullfold-snapshot', '1');
    style.textContent = cssParts.join('\n');
    cloneHead.appendChild(style);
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

  // CSS background-image：先把克隆里的内联样式改写成绝对地址并收集，
  // 再补活页面可见元素的计算样式。
  for (const el of Array.from(clone.querySelectorAll('[style]'))) {
    const style = el.getAttribute('style') ?? '';
    const rewritten = rewriteCssUrls(style, base);
    if (rewritten !== style) el.setAttribute('style', rewritten);
    for (const url of elementBackgroundUrls(el, base)) extraImages.push(url);
  }
  const view = doc.defaultView;
  if (view) {
    const liveAll = Array.from(doc.querySelectorAll('*')).slice(0, 20000);
    for (const live of liveAll) {
      try {
        if (live.closest(`[${SWEEP_OVERLAY_ATTR}]`)) continue;
        if (isTinyElement(live)) continue;
        const rect = live.getBoundingClientRect();
        if (rect.width <= 2 || rect.height <= 2) continue;
        const computed = view.getComputedStyle(live);
        if (computed.display === 'none' || computed.visibility === 'hidden') continue;
        const bg = computed.backgroundImage;
        if (!bg || bg === 'none') continue;
        for (const url of backgroundUrls(`background-image:${bg}`, base)) extraImages.push(url);
      } catch {
        // 页面中途销毁节点时跳过，不让快照生成失败。
      }
    }
  }

  // ---------- 图片：绝对地址 + 去 srcset ----------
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
    const preferred = usingLive ? liveSrc : lazySource(live ?? el);
    const raw = absoluteUrl(preferred, base);
    const resolved = raw ? upgradeImageUrl(raw) : null;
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
  // 微信：解除脚本显隐、剔除底部推广/评论/二维码（放在图片配对之后，避免下标错位）。
  if (isWechatSnapshotPage(pageUrl)) sanitizeWechatSnapshot(clone);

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
  for (const url of [...extraImages, ...cssBackgroundImages]) {
    const resolved = upgradeImageUrl(url);
    if (!resolved || /^(data:|blob:)/i.test(resolved) || seenImages.has(resolved)) continue;
    seenImages.add(resolved);
    images.push(resolved);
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
  return { html, images, blockedStylesheets };
}
