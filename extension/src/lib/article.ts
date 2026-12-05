/**
 * 整页文章提取（对齐 Obsidian Web Clipper 的活 DOM 架构）：
 * 1. 在目标标签页内直接基于真实渲染的 `document` + `window.getComputedStyle` 构造无副作用克隆 DOM：
 *    - 还原微信/知乎等站点的懒加载图片属性（data-src / data-actualsrc / data-original 等）；
 *    - 把 `display: flex / grid` 容器直属子节点的隐形 `<br>` 还原为空格/无缝连接（防止 Flex 布局 + 浏览器翻译炸碎段落）；
 *    - 用真实计算样式标记隐藏/折叠容器（display:none / visibility:hidden / opacity:0 / max-height:0）；
 *    - 补充图片真实渲染尺寸，让 Defuddle 的小图过滤准确生效；
 *    - 挂载原页面 `styleSheets`，恢复 Defuddle 移动端布局识别能力。
 * 2. 对 X / Twitter 推文与长推走专用提取器（完整保留正文、外链与高清配图）。
 * 3. 其余网页交给浏览器原生版 `defuddle/full` 提取干净 HTML + Markdown + 元数据。
 */

import Defuddle from 'defuddle/full';
import { upgradeImageUrl } from './imageFetch';
import { buildSnapshotDocument } from './snapshot';

export interface ExtractedArticle {
  title: string;
  author: string | null;
  published_at: string | null;
  excerpt: string | null;
  site: string;
  cover: string | null;
  markdown: string;
  html: string;
  text: string;
  inlineImages: string[];
  wordCount: number;
  /** 高保真离线快照（完整文档，保留 head/style/类名）。 */
  snapshotHtml?: string;
}

export type ArticleExtraction = { ok: true; article: ExtractedArticle } | { ok: false; error: string };

const LAZY_SRC_ATTRS = ['data-src', 'data-actualsrc', 'data-original', 'data-lazy-src', 'data-url'];
const FLEX_OR_GRID_RE = /^(?:inline-)?(?:flex|grid)$/i;
const CJK_TRAILING_PUNCT_RE = /^[、，。；：！？）》】」』]/;
const CJK_LEADING_PUNCT_RE = /[、，。（《【「『]$/;

/**
 * 预处理页面 HTML 字符串：把微信/知乎等站点的懒加载属性还原到 `src`，
 * 避免提取正文后丢图或保留空白 svg 占位。
 */
export function hydrateLazyImagesInHtml(pageHtml: string, pageUrl: string): string {
  if (typeof DOMParser === 'undefined') return pageHtml;
  try {
    const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
    hydrateLazyImagesInRoot(doc, pageUrl);
    return '<!doctype html>\n' + doc.documentElement.outerHTML;
  } catch {
    return pageHtml;
  }
}

function hydrateLazyImagesInRoot(root: Document | Element, pageUrl: string): void {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    hydrateSingleImage(img, pageUrl);
  }
}

function hydrateSingleImage(img: Element, pageUrl: string): void {
  const current = (img.getAttribute('src') ?? '').trim();
  const isPlaceholder =
    !current ||
    current.startsWith('data:image/svg') ||
    current.startsWith('data:image/gif') ||
    current.startsWith('blob:') ||
    current === 'about:blank';
  let chosen: string | null = null;
  if (isPlaceholder) {
    for (const attr of LAZY_SRC_ATTRS) {
      const cand = absolutize(img.getAttribute(attr), pageUrl);
      if (cand) {
        chosen = cand;
        break;
      }
    }
  } else {
    chosen = absolutize(current, pageUrl);
  }
  if (chosen) {
    img.setAttribute('src', upgradeImageUrl(chosen));
  }
}

/**
 * 在不改动真实页面 DOM 的前提下，基于活 `document` 与 `window.getComputedStyle`
 * 构造一份保留浏览器真实渲染语义的克隆 Document 供 Defuddle 解析。
 */
export function prepareLiveDocumentClone(
  liveDoc: Document,
  win: Window,
  pageUrl: string,
): Document {
  const cloneDoc = liveDoc.cloneNode(true) as Document;
  const origBody = liveDoc.body;
  const cloneBody = cloneDoc.body;

  if (origBody && cloneBody) {
    const origEls = Array.from(origBody.querySelectorAll('*'));
    const cloneEls = Array.from(cloneBody.querySelectorAll('*'));
    const count = Math.min(origEls.length, cloneEls.length);
    const flexGridBrs: Element[] = [];
    const hiddenEls: Element[] = [];

    for (let i = 0; i < count; i += 1) {
      const origEl = origEls[i];
      const cloneEl = cloneEls[i];
      const tag = origEl.tagName.toLowerCase();

      // 1. 懒加载图片还原 + 真实渲染尺寸回填（供 Defuddle removeSmallImages 精准判断）
      if (tag === 'img') {
        hydrateSingleImage(cloneEl, pageUrl);
        if (!cloneEl.getAttribute('width') && !cloneEl.getAttribute('height')) {
          const imgEl = origEl as HTMLImageElement;
          const rect = safeRect(origEl);
          const w = Math.round(rect?.width || imgEl.naturalWidth || 0);
          const h = Math.round(rect?.height || imgEl.naturalHeight || 0);
          if (w > 0 && h > 0) {
            cloneEl.setAttribute('width', String(w));
            cloneEl.setAttribute('height', String(h));
          }
        }
      }

      // 2. 读取真实计算样式，收集不可见元素与 Flex/Grid 下的隐形 <br>
      const style = safeComputedStyle(win, origEl);
      if (style && isHiddenByComputedStyle(origEl, style)) {
        hiddenEls.push(cloneEl);
        continue;
      }

      if (tag === 'br' && origEl.parentElement) {
        const parentStyle = safeComputedStyle(win, origEl.parentElement);
        if (parentStyle && FLEX_OR_GRID_RE.test(parentStyle.display || '')) {
          flexGridBrs.push(cloneEl);
        }
      }
    }

    // 3. 把 Flex/Grid 容器下在浏览器中本不换行的 <br> 替换为合理的文本连接（倒序处理避免干扰）
    for (let i = flexGridBrs.length - 1; i >= 0; i -= 1) {
      replaceFlexBrWithText(flexGridBrs[i], cloneDoc);
    }

    // 4. 移除真实计算样式中不可见或折叠收起态的元素
    for (let i = hiddenEls.length - 1; i >= 0; i -= 1) {
      hiddenEls[i].remove();
    }
  }

  // 4. 挂载原页面 styleSheets，让 Defuddle 的移动端样式分析照常工作
  try {
    if (liveDoc.styleSheets && liveDoc.styleSheets.length > 0) {
      Object.defineProperty(cloneDoc, 'styleSheets', {
        value: liveDoc.styleSheets,
        configurable: true,
      });
    }
  } catch {
    // 某些环境不允许覆盖只读属性，静默跳过即可
  }

  return cloneDoc;
}

function safeComputedStyle(win: Window, el: Element): CSSStyleDeclaration | null {
  try {
    return typeof win.getComputedStyle === 'function' ? win.getComputedStyle(el) : null;
  } catch {
    return null;
  }
}

function safeRect(el: Element): DOMRect | null {
  try {
    return typeof el.getBoundingClientRect === 'function' ? el.getBoundingClientRect() : null;
  } catch {
    return null;
  }
}

function isHiddenByComputedStyle(el: Element, style: CSSStyleDeclaration): boolean {
  // 保留数学公式无障碍节点（与 Defuddle hidden.js 一致）
  const tag = el.tagName.toLowerCase();
  if (tag === 'math' || el.querySelector('math, [data-mathml], .katex-mathml')) {
    return false;
  }
  if (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') {
    return true;
  }
  // 折叠收起态容器（如 max-height: 0; overflow: hidden 且未展开时）
  if (
    (style.overflow === 'hidden' || style.overflow === 'clip' || style.overflowY === 'hidden') &&
    (style.maxHeight === '0px' || style.height === '0px')
  ) {
    const rect = safeRect(el);
    if (!rect || rect.height === 0) {
      return true;
    }
  }
  return false;
}

function replaceFlexBrWithText(br: Element, doc: Document): void {
  const prevNode = br.previousSibling;
  const nextNode = br.nextSibling;
  const prevText = (prevNode?.textContent ?? '').trimEnd();
  const nextText = (nextNode?.textContent ?? '').trimStart();
  const omitSpace =
    CJK_LEADING_PUNCT_RE.test(prevText) ||
    CJK_TRAILING_PUNCT_RE.test(nextText) ||
    (isCjkChar(prevText.slice(-1)) && isCjkChar(nextText.slice(0, 1)));
  if (omitSpace) {
    if (prevNode && prevNode.nodeType === 3) {
      prevNode.textContent = prevText;
    }
    if (nextNode && nextNode.nodeType === 3) {
      nextNode.textContent = nextText;
    }
    br.remove();
  } else {
    br.replaceWith(doc.createTextNode(' '));
  }
}

function isCjkChar(ch: string): boolean {
  return /[\u3400-\u9fff\uf900-\ufaff]/.test(ch);
}

/**
 * 专门针对 x.com / twitter.com 推文页提取主推文（及同作者连续长推）、链接与高清配图。
 */
export function extractXPostFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): ExtractedArticle | null {
  if (typeof DOMParser === 'undefined') return null;
  const host = hostnameOf(pageUrl).toLowerCase();
  if (host !== 'x.com' && host !== 'twitter.com' && !host.endsWith('.x.com')) {
    return null;
  }
  const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
  return extractXPostFromDocument(pageUrl, pageTitle, doc);
}

export function extractXPostFromDocument(
  pageUrl: string,
  pageTitle: string,
  doc: Document,
): ExtractedArticle | null {
  const host = hostnameOf(pageUrl).toLowerCase();
  if (host !== 'x.com' && host !== 'twitter.com' && !host.endsWith('.x.com')) {
    return null;
  }

  const articles = Array.from(doc.querySelectorAll('article[data-testid="tweet"]'));
  if (articles.length === 0) return null;

  const statusIdMatch = pageUrl.match(/\/status\/(\d+)/);
  const statusId = statusIdMatch?.[1] ?? null;

  let mainIndex = 0;
  if (statusId) {
    const found = articles.findIndex((art) =>
      Array.from(art.querySelectorAll('a[href]')).some((a) =>
        (a.getAttribute('href') ?? '').includes(`/status/${statusId}`),
      ),
    );
    if (found >= 0) mainIndex = found;
  }

  const mainArt = articles[mainIndex];
  const mainAuthor = parseXAuthor(mainArt);

  const thread: Element[] = [mainArt];
  if (mainAuthor.handle) {
    for (let i = mainIndex + 1; i < articles.length; i += 1) {
      const nextAuthor = parseXAuthor(articles[i]);
      if (nextAuthor.handle && nextAuthor.handle.toLowerCase() === mainAuthor.handle.toLowerCase()) {
        thread.push(articles[i]);
      } else {
        break;
      }
    }
  }

  const mdBlocks: string[] = [];
  const htmlBlocks: string[] = [];
  const allImages: string[] = [];
  const seenImages = new Set<string>();
  let publishedAt: string | null = null;

  for (const node of thread) {
    if (!publishedAt) {
      const timeEl = node.querySelector('time[datetime]');
      publishedAt = clean(timeEl?.getAttribute('datetime'));
    }

    const textNodes = Array.from(node.querySelectorAll('[data-testid="tweetText"]'));
    for (const tn of textNodes) {
      const { md, html } = serializeXTextNode(tn, pageUrl);
      if (md) mdBlocks.push(md);
      if (html) htmlBlocks.push(`<p>${html}</p>`);
    }

    for (const img of Array.from(node.querySelectorAll('img[src]'))) {
      const raw = absolutize(img.getAttribute('src'), pageUrl);
      if (!raw) continue;
      if (!raw.includes('pbs.twimg.com/media/') && !raw.includes('pbs.twimg.com/card_img/')) {
        continue;
      }
      const upgraded = upgradeImageUrl(raw);
      if (seenImages.has(upgraded)) continue;
      seenImages.add(upgraded);
      allImages.push(upgraded);
      const alt = (img.getAttribute('alt') ?? '').replace(/[\r\n]+/g, ' ').trim();
      mdBlocks.push(`![${alt}](${upgraded})`);
      htmlBlocks.push(`<p><img src="${escapeHtml(upgraded)}" alt="${escapeHtml(alt)}"></p>`);
    }
  }

  if (mdBlocks.length === 0 && allImages.length === 0) {
    return null;
  }

  const firstText = mdBlocks.find((b) => !b.startsWith('![')) ?? '';
  const cleanFirstLine = firstText.split('\n')[0].replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').trim();
  const title =
    (cleanFirstLine.length > 0 ? cleanFirstLine.slice(0, 80) : '') ||
    pageTitle.replace(/\s*\/\s*X$/, '').trim() ||
    'X 推文';
  const markdown = mdBlocks.join('\n\n');
  const html = `<article>${htmlBlocks.join('\n')}</article>`;
  const text = htmlToText(html);
  const author = mainAuthor.display || mainAuthor.handle || null;

  return {
    title,
    author,
    published_at: publishedAt,
    excerpt: clean(text.slice(0, 200)),
    site: 'x.com',
    cover: allImages[0] ?? null,
    markdown,
    html,
    text,
    inlineImages: allImages,
    wordCount: text.length,
  };
}

function parseXAuthor(article: Element): { display: string | null; handle: string | null } {
  const userEl = article.querySelector('[data-testid="User-Name"]');
  if (!userEl) return { display: null, handle: null };
  const text = (userEl.textContent ?? '').replace(/\s+/g, ' ').trim();
  const handleMatch = text.match(/@([A-Za-z0-9_]+)/);
  const handle = handleMatch ? `@${handleMatch[1]}` : null;
  const firstSpan = userEl.querySelector('span')?.textContent?.trim() ?? '';
  const display = firstSpan && firstSpan !== handle ? `${firstSpan}${handle ? ` (${handle})` : ''}` : handle;
  return { display: clean(display), handle };
}

function serializeXTextNode(node: Element, baseUrl: string): { md: string; html: string } {
  let md = '';
  let html = '';
  for (const child of Array.from(node.childNodes)) {
    if (child.nodeType === 3 /* TEXT_NODE */) {
      const value = child.textContent ?? '';
      md += value;
      html += escapeHtml(value);
    } else if (child.nodeType === 1 /* ELEMENT_NODE */) {
      const el = child as Element;
      const tag = el.tagName.toLowerCase();
      if (tag === 'br') {
        md += '\n';
        html += '<br/>';
      } else if (tag === 'a') {
        const rawHref = el.getAttribute('href') ?? '';
        const href = absolutize(rawHref, baseUrl) ?? rawHref;
        const label = (el.textContent ?? '').trim() || href;
        if (href && /^https?:\/\//i.test(href)) {
          md += `[${label}](${href})`;
          html += `<a href="${escapeHtml(href)}">${escapeHtml(label)}</a>`;
        } else {
          md += label;
          html += escapeHtml(label);
        }
      } else if (tag === 'img') {
        const alt = el.getAttribute('alt') ?? '';
        md += alt;
        html += escapeHtml(alt);
      } else {
        const nested = serializeXTextNode(el, baseUrl);
        md += nested.md;
        html += nested.html;
      }
    }
  }
  return { md: md.trim(), html: html.trim() };
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

/**
 * 清理 Markdown 中因网页 `<br>` / 浏览器翻译导致的孤立中文标点折行（如行首 `、` / `，` / `。`），
 * 不碰围栏代码块。
 */
export function cleanupBrokenMarkdownBreaks(markdown: string): string {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const out: string[] = [];
  let inFence = false;
  let fenceChar = '';

  for (const raw of lines) {
    const trimmed = raw.trimStart();
    if (!inFence && (trimmed.startsWith('```') || trimmed.startsWith('~~~'))) {
      inFence = true;
      fenceChar = trimmed[0];
      out.push(raw);
      continue;
    }
    if (inFence) {
      out.push(raw);
      if (trimmed.startsWith(fenceChar.repeat(3))) {
        inFence = false;
      }
      continue;
    }

    // 如果上一行是 Markdown 硬换行（末尾 >= 2 空格），且当前行以中文标点开头，则无缝拼回上一行
    if (out.length > 0 && / {2,}$/.test(out[out.length - 1]) && CJK_TRAILING_PUNCT_RE.test(trimmed)) {
      const prev = out[out.length - 1].replace(/ +$/, '');
      out[out.length - 1] = `${prev}${trimmed}`;
      continue;
    }
    out.push(raw);
  }

  return out.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

/**
 * 在目标标签页内直接对活的 `document` + `window` 运行 Defuddle 提取文章（与 Obsidian Web Clipper 同架构）。
 */
export function extractArticleFromLiveDocument(liveDoc: Document, win: Window): ArticleExtraction {
  try {
    const contentType = liveDoc.contentType || '';
    if (contentType && !/^text\/html|application\/xhtml/i.test(contentType)) {
      return { ok: false, error: `不支持的内容类型：${contentType}` };
    }

    const pageUrl = win.location?.href || liveDoc.URL || '';
    const pageTitle = liveDoc.title || '';

    // X / Twitter 优先走专用提取器，完整捕获推文流与高清配图
    const xPost = extractXPostFromDocument(pageUrl, pageTitle, liveDoc);
    if (xPost) {
      return { ok: true, article: attachSnapshot(xPost, liveDoc, pageUrl) };
    }

    const preparedDoc = prepareLiveDocumentClone(liveDoc, win, pageUrl);
    const result = runDefuddleOnDocument(preparedDoc, pageUrl, pageTitle);
    if (result.ok) attachSnapshot(result.article, liveDoc, pageUrl);
    return result;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: `正文提取失败：${detail}` };
  }
}

/**
 * 从 HTML 字符串提取正文（用于单元测试或无法注入活 DOM 时的回退）。
 */
export async function extractArticleFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): Promise<ArticleExtraction> {
  try {
    const normalizedHtml = hydrateLazyImagesInHtml(pageHtml, pageUrl);

    const xPost = extractXPostFromHtml(pageUrl, pageTitle, normalizedHtml);
    if (xPost) {
      return { ok: true, article: xPost };
    }

    const doc = new DOMParser().parseFromString(normalizedHtml, 'text/html');
    const result = runDefuddleOnDocument(doc, pageUrl, pageTitle);
    if (result.ok) attachSnapshot(result.article, doc, pageUrl);
    return result;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: `正文提取失败：${detail}` };
  }
}

/**
 * 在正文提取结果上附加整页快照，并把快照里的图片并入下载清单，
 * 保证快照中的 `<img src>` 与桥下载后写入的本地文件一一对应。
 * 快照失败不影响正文剪藏。
 */
function attachSnapshot(article: ExtractedArticle, liveDoc: Document, pageUrl: string): ExtractedArticle {
  try {
    const snapshot = buildSnapshotDocument(liveDoc, pageUrl);
    article.snapshotHtml = snapshot.html;
    const merged: string[] = [];
    // 正文配图优先占用 50 张下载名额，导航/头像图不能把正文图挤掉。
    for (const url of [...article.inlineImages, ...snapshot.images]) {
      if (url && !merged.includes(url)) merged.push(url);
    }
    article.inlineImages = merged;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[fullfold] 离线快照生成失败，回退正文 HTML：${detail}`);
  }
  return article;
}

function runDefuddleOnDocument(
  doc: Document,
  pageUrl: string,
  pageTitle: string,
): ArticleExtraction {
  const defuddle = new Defuddle(doc, {
    url: pageUrl,
    separateMarkdown: true,
    useAsync: false,
    removeSmallImages: true,
  });
  const result = defuddle.parse();

  const html = (result.content ?? '').trim();
  if (!html) {
    return { ok: false, error: '未能提取正文（可能是动态页面或不受支持的页面类型）。' };
  }
  const text = htmlToText(html);
  const rawMarkdown = (result.contentMarkdown ?? '').trim() || text;
  const markdown = cleanupBrokenMarkdownBreaks(rawMarkdown);
  const inlineImages = extractInlineImages(html, pageUrl);
  const cover = absolutize(result.image, pageUrl) ?? inlineImages[0] ?? null;

  return {
    ok: true,
    article: {
      title: (result.title || pageTitle || '').trim(),
      author: clean(result.author),
      published_at: clean(result.published),
      excerpt: clean(result.description),
      site: (result.domain || hostnameOf(pageUrl)).trim(),
      cover,
      markdown,
      html,
      text,
      inlineImages,
      wordCount: typeof result.wordCount === 'number' ? result.wordCount : 0,
    },
  };
}

export function htmlToText(html: string): string {
  if (typeof DOMParser === 'undefined') {
    return html
      .replace(/<script[\s\S]*?<\/script>/gi, ' ')
      .replace(/<style[\s\S]*?<\/style>/gi, ' ')
      .replace(/<[^>]+>/g, ' ')
      .replace(/[ \t\u00a0]+/g, ' ')
      .replace(/\n{3,}/g, '\n\n')
      .trim();
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('script, style, noscript').forEach((node) => node.remove());
  const text = doc.body?.textContent ?? '';
  return text
    .replace(/\r\n/g, '\n')
    .replace(/[ \t\u00a0]+/g, ' ')
    .replace(/ *\n */g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export function extractInlineImages(html: string, pageUrl: string): string[] {
  const urls: string[] = [];
  const seen = new Set<string>();
  if (typeof DOMParser === 'undefined') {
    const regex = /<img\b[^>]*\b(?:src|data-src|data-actualsrc|data-original)=["']([^"']+)["']/gi;
    let m: RegExpExecArray | null;
    while ((m = regex.exec(html)) !== null) {
      const resolved = absolutize(m[1], pageUrl);
      if (!resolved) continue;
      const upgraded = upgradeImageUrl(resolved);
      if (seen.has(upgraded)) continue;
      seen.add(upgraded);
      urls.push(upgraded);
    }
    return urls;
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const img of Array.from(doc.querySelectorAll('img'))) {
    let resolved = absolutize(img.getAttribute('src'), pageUrl);
    if (!resolved) {
      for (const attr of LAZY_SRC_ATTRS) {
        resolved = absolutize(img.getAttribute(attr), pageUrl);
        if (resolved) break;
      }
    }
    if (!resolved) continue;
    const upgraded = upgradeImageUrl(resolved);
    if (seen.has(upgraded)) continue;
    seen.add(upgraded);
    urls.push(upgraded);
  }
  return urls;
}

function absolutize(raw: string | null | undefined, base: string): string | null {
  if (!raw) return null;
  const value = raw.trim();
  if (!value || /^(data|blob|javascript|about):/i.test(value)) return null;
  try {
    return new URL(value, base).href;
  } catch {
    return null;
  }
}

function hostnameOf(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return '';
  }
}

function clean(value: string | null | undefined): string | null {
  const text = (value ?? '').trim();
  return text.length > 0 ? text : null;
}
