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

import Defuddle, { createMarkdownContent } from 'defuddle/full';
import { upgradeImageUrl } from './imageFetch';
import { detectPageSelection } from './selection';
import { buildSnapshotDocument } from './snapshot';
import { warmPageForSnapshot } from './snapshotSweep';
import { findAdapter } from './sites/registry';
import {
  X_MAX_THREAD,
  buildXThreadArticle,
  collectXThreadLive,
  extractXFromDocument,
  isXArticleDocument,
  isXArticleUrl,
  isXDetailUrl,
  isXUrl,
  orderXThread,
  parseXTweet,
  xEmptyStateMessage,
  xStatusIdFromUrl,
  xTweetKey,
  type XMeta,
  type XPageKind,
  type XProgress,
  type XScrollEnv,
  type XTweet,
} from './x';
import {
  buildXSnapshotDocument,
  captureXArticleSlice,
  captureXTweetSlice,
  orderXSnapshots,
  type XTweetSlice,
} from './sites/xSnapshot';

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
  /** X 专项提取的识别结果（长文章 / 长串 / 单帖与截断提示）。 */
  xMeta?: XMeta;
  /** 站点适配器给出的干净规范链接（去 tracking / 回跳参数），用于查重与来源展示。 */
  sourceUrl?: string;
  /**
   * 开启视频占位时，正文中每个视频占位（按 Markdown 中出现顺序，下标即 slot）对应的原视频地址：
   * 直链为绝对地址，MSE 流保留 `blob:` 字面，取不到地址时为空串。未开启时不存在该字段。
   */
  videoSlots?: ArticleVideoSlot[];
}

export interface ArticleVideoSlot {
  src: string;
}

/** 整页 / 选区提取选项 */
export interface ArticleExtractOptions {
  /** 把正文中的 `<video>` 替换为独占一行的 `[▶ 视频](页面URL)` 占位（是否开启由调用方按桌面端协议决定） */
  videoPlaceholders?: boolean;
  /** 视频标记里的随机串（仅字母数字）；不传则每次提取随机生成，供测试固定 */
  videoMarkerNonce?: string;
}

/** 视频占位链接文字，须与桌面端 `VIDEO_PLACEHOLDER_TEXT` 一致 */
export const VIDEO_PLACEHOLDER_TEXT = '▶ 视频';

export type ArticleExtraction = { ok: true; article: ExtractedArticle } | { ok: false; error: string };

/**
 * 选区提取结果：失败分支用 `noSelection` 区分"页面没有选区"（调用方应退回整页）与"提取失败"。
 */
export type SelectionExtraction =
  | { ok: true; article: ExtractedArticle }
  | { ok: false; noSelection: boolean; error: string };

export const NO_SELECTION_ERROR = '当前页面没有选中内容。';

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
  options: ArticleExtractOptions = {},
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

      // 0. 记下视频真实播放地址（currentSrc 只在活 DOM 上有），供之后替换为占位
      if (tag === 'video' && options.videoPlaceholders) {
        const currentSrc = (origEl as HTMLVideoElement).currentSrc || '';
        if (currentSrc) cloneEl.setAttribute(VIDEO_SRC_ATTR, currentSrc);
      }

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
 * X 推文页的静态提取入口（只解析屏幕里已经有的 DOM，不做任何滚动或点击）。
 * 具体解析全部在 `x.ts`，这里保留原有函数名以兼容既有调用与测试。
 */
export function extractXPostFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): ExtractedArticle | null {
  if (typeof DOMParser === 'undefined') return null;
  if (!isXUrl(pageUrl)) return null;
  const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
  return extractXFromDocument(pageUrl, pageTitle, doc);
}

export function extractXPostFromDocument(
  pageUrl: string,
  pageTitle: string,
  doc: Document,
): ExtractedArticle | null {
  return extractXFromDocument(pageUrl, pageTitle, doc);
}

/**
 * 静态路径的快照切片：长文章取读视图主栏，帖子取主帖（长串取当前屏内同作者连续段）。
 * 滚动卸载前的切片由 `collectXThreadLive` 的 captureSlice 负责，这里只服务「不滚动」的路径。
 */
function xStaticSnapshotSlices(
  liveDoc: Document,
  pageUrl: string,
  articlePage: boolean,
): { slices: string[]; kind: XPageKind } {
  if (articlePage) {
    const html = captureXArticleSlice(liveDoc, pageUrl);
    return { slices: html ? [html] : [], kind: 'article' };
  }
  const articles = Array.from(liveDoc.querySelectorAll('article[data-testid="tweet"]'));
  if (articles.length === 0) return { slices: [], kind: 'post' };
  const { entries, mainIndex } = orderXThread(articles, xStatusIdFromUrl(pageUrl), X_MAX_THREAD);
  const ordered = isXDetailUrl(pageUrl) ? entries : [articles[Math.max(mainIndex, 0)]];
  const keyOrder = ordered
    .map((entry) => parseXTweet(entry, pageUrl))
    .filter((tweet): tweet is XTweet => tweet !== null)
    .map((tweet) => xTweetKey(tweet));
  const captured = ordered
    .map((entry) => captureXTweetSlice(entry, pageUrl))
    .filter((slice): slice is XTweetSlice => slice !== null);
  return {
    slices: orderXSnapshots(keyOrder, captured),
    kind: ordered.length > 1 ? 'thread' : 'post',
  };
}

/** 把 X 主栏切片组装成离线快照；失败只影响「网页快照」视图。 */
function attachXSnapshot(
  article: ExtractedArticle,
  liveDoc: Document,
  pageUrl: string,
  slices: string[],
  kind: XPageKind,
): void {
  if (slices.length === 0) return;
  try {
    const snapshot = buildXSnapshotDocument(liveDoc, pageUrl, {
      kind,
      slices,
      title: article.title,
      author: article.author,
      publishedAt: article.published_at,
      sourceUrl: article.sourceUrl || pageUrl,
      notice: article.xMeta?.notice ?? null,
      truncated: article.xMeta?.truncated ?? false,
    });
    if (snapshot) attachSnapshotDocument(article, snapshot.html, snapshot.images);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[fullfold] X 离线快照生成失败，仅保留纯净阅读：${detail}`);
  }
}

/** 静态 X 提取的快捷入口：切片 + 快照一次做完。 */
function attachStaticXSnapshot(article: ExtractedArticle, liveDoc: Document, pageUrl: string): void {
  try {
    const { slices, kind } = xStaticSnapshotSlices(
      liveDoc,
      pageUrl,
      isXArticleDocument(liveDoc) || isXArticleUrl(pageUrl),
    );
    attachXSnapshot(article, liveDoc, pageUrl, slices, kind);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[fullfold] X 静态快照生成失败，仅保留纯净阅读：${detail}`);
  }
}

/** 活页面里做 X 专项提取时可选的行为（默认开启长帖展开与轻滚补全）。 */
export interface LiveXOptions {
  expandThread?: boolean;
  maxThread?: number;
  /** 是否把正文 `<video>` 换成占位（由桌面端视频开关与协议决定）。 */
  videoPlaceholders?: boolean;
  /** 站点开关（如 biliSaveTimestamp / xAutoExpandThread）。 */
  prefs?: Record<string, boolean>;
  /** 主世界只读状态快照（小红书 / B 站 SPA 数据）。 */
  siteMainWorld?: Record<string, unknown> | null;
}

/**
 * 活页面提取：X 页面先尝试展开长帖、轻滚补全长串，再统一按标准 Markdown 输出。
 * 非 X 页面完全走原来的 Defuddle 路径，行为不变。
 */
export async function extractArticleFromLiveDocumentAsync(
  liveDoc: Document,
  win: Window,
  options: LiveXOptions = {},
  onProgress?: (progress: XProgress) => void,
): Promise<ArticleExtraction> {
  const pageUrl = win.location?.href || liveDoc.URL || '';
  const siteAdapter = findAdapter(pageUrl);
  if (siteAdapter && siteAdapter.id !== 'x') {
    // 只有会生成整页快照的公众号长文需要扫页；图片帖/Unsplash/小红书/B 站不扫。
    const probe = siteAdapter.probe(liveDoc, pageUrl, options.siteMainWorld ?? null);
    if (siteAdapter.id === 'wechat' && probe?.pageKind === 'article') {
      await warmPageForSnapshot(liveDoc, win);
    }
    // B 站专栏与图文动态靠懒加载出图，快照前静默扫一遍才能拍到全部配图；
    // 视频/番剧的快照只用封面卡，不扫页。
    if (
      siteAdapter.id === 'bilibili' &&
      (probe?.pageKind === 'column' || probe?.pageKind === 'opus')
    ) {
      await warmPageForSnapshot(liveDoc, win);
    }
    return siteAdapter.extractArticle(
      liveDoc,
      win,
      pageUrl,
      { prefs: options.prefs, mainWorld: options.siteMainWorld ?? null },
      onProgress as ((progress: { stage: string; count?: number }) => void) | undefined,
    );
  }
  if (!isXUrl(pageUrl)) {
    await warmPageForSnapshot(liveDoc, win);
    return extractArticleFromLiveDocument(liveDoc, win, {
      videoPlaceholders: options.videoPlaceholders,
    });
  }

  const pageTitle = liveDoc.title || '';

  const staticSnapshotSlices = (): { slices: string[]; kind: XPageKind } =>
    xStaticSnapshotSlices(liveDoc, pageUrl, articlePage);
  const attachXSnapshotNow = (article: ExtractedArticle, slices: string[], kind: XPageKind): void =>
    attachXSnapshot(article, liveDoc, pageUrl, slices, kind);
  const staticResult = (): ArticleExtraction => {
    const extracted = extractXFromDocument(pageUrl, pageTitle, liveDoc);
    if (!extracted) return { ok: false, error: xEmptyStateMessage(liveDoc, pageUrl) };
    const { slices, kind } = staticSnapshotSlices();
    attachXSnapshotNow(extracted, slices, kind);
    return { ok: true, article: extracted };
  };

  // 长文章页必须先走长文解析：它的外层同样是一个 `article[data-testid="tweet"]`，
  // 如果按「有推文就滚长串」处理，会去滚评论区并丢掉整篇正文。
  const articlePage = isXArticleDocument(liveDoc) || isXArticleUrl(pageUrl);
  const detailPage = isXDetailUrl(pageUrl);
  // 列表页只做静态单帖解析，绝不盲滚；用户关掉开关时同样只做静态解析。
  if (
    articlePage ||
    !detailPage ||
    options.expandThread === false ||
    !liveDoc.querySelector('article[data-testid="tweet"]')
  ) {
    return staticResult();
  }

  try {
    const env: XScrollEnv = {
      scrollY: () => win.scrollY,
      // 即时滚动：smooth 会在回程半路被下一个操作打断，停在半路
      scrollTo: (y) => win.scrollTo({ top: y, behavior: 'auto' }),
      viewportHeight: () => win.innerHeight || 800,
      sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    };
    const capturedSlices = new Map<string, XTweetSlice>();
    const collected = await collectXThreadLive(
      liveDoc,
      pageUrl,
      env,
      {
        expandThread: true,
        maxThread: options.maxThread,
        // 虚拟列表卸载前来不及回头：每轮把当屏同作者推文同步切片。
        captureSlice: (element) => {
          const slice = captureXTweetSlice(element, pageUrl);
          if (!slice) return null;
          const existing = capturedSlices.get(slice.key);
          // 正文变长、配图补出或引用后加载时都用更完整的一份覆盖。
          if (
            !existing ||
            slice.chars > existing.chars ||
            (slice.chars === existing.chars && slice.images > existing.images) ||
            (slice.chars === existing.chars && slice.images === existing.images && slice.quote && !existing.quote)
          ) {
            capturedSlices.set(slice.key, slice);
          }
          return { key: slice.key, chars: slice.chars, images: slice.images, quote: slice.quote };
        },
      },
      onProgress,
    );
    const article = buildXThreadArticle(pageUrl, pageTitle, collected.tweets, collected.meta);
    if (article) {
      const ordered = orderXSnapshots(
        collected.tweets.map((tweet) => xTweetKey(tweet)),
        [...capturedSlices.values()],
      );
      attachXSnapshotNow(article, ordered, collected.tweets.length > 1 ? 'thread' : 'post');
      onProgress?.({ stage: 'save', count: collected.tweets.length, truncated: collected.meta.truncated });
      return { ok: true, article };
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[fullfold] X 长串增强提取失败，回退静态解析：${detail}`);
  }
  return staticResult();
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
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
export function extractArticleFromLiveDocument(
  liveDoc: Document,
  win: Window,
  options: ArticleExtractOptions = {},
): ArticleExtraction {
  try {
    const contentType = liveDoc.contentType || '';
    if (contentType && !/^text\/html|application\/xhtml/i.test(contentType)) {
      return { ok: false, error: `不支持的内容类型：${contentType}` };
    }

    const pageUrl = win.location?.href || liveDoc.URL || '';
    const pageTitle = liveDoc.title || '';

    // X / Twitter 走专用提取器：拿得到就返回完整 Markdown，拿不到直接给中文兜底提示，
    // 不再退到 Defuddle 生成半截残缺空文。
    if (isXUrl(pageUrl)) {
      const xPost = extractXFromDocument(pageUrl, pageTitle, liveDoc);
      if (xPost) {
        attachStaticXSnapshot(xPost, liveDoc, pageUrl);
        return { ok: true, article: xPost };
      }
      return { ok: false, error: xEmptyStateMessage(liveDoc, pageUrl) };
    }

    const preparedDoc = prepareLiveDocumentClone(liveDoc, win, pageUrl, options);
    const result = runDefuddleOnDocument(preparedDoc, pageUrl, pageTitle, options);
    if (result.ok) attachSnapshot(result.article, liveDoc, pageUrl);
    return result;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: `正文提取失败：${detail}` };
  }
}

/**
 * 在目标标签页内只提取用户选中的部分（保留格式、链接与图片）：
 * - 每个 Range 的 `cloneContents()` 依次拼进同一个容器，不改动真实页面 DOM；
 * - 还原懒加载图片、把 img src / a href 补全为绝对地址；
 * - 用 Defuddle 的 `createMarkdownContent` 转 Markdown；
 * - 标题、作者、发布时间、站点等元数据仍从整页取，正文换成选区内容。
 * X / Twitter 专用提取器只服务整页，这里不走。
 */
export function extractSelectionFromLiveDocument(
  liveDoc: Document,
  win: Window,
  options: ArticleExtractOptions = {},
): SelectionExtraction {
  try {
    const selectionInfo = detectPageSelection(liveDoc, win);
    const selection = win.getSelection();
    if (!selectionInfo.hasSelection || !selection) {
      return { ok: false, noSelection: true, error: NO_SELECTION_ERROR };
    }

    const pageUrl = win.location?.href || liveDoc.URL || '';
    const baseUrl = liveDoc.baseURI || pageUrl;

    // 容器放在无浏览上下文的惰性文档里：后续 hydrate / promote 写 src 时不会让页面真实发起图片请求。
    // URL 补全全部显式使用 baseUrl，不依赖惰性文档自身的 base URL。
    const inertDoc = liveDoc.implementation.createHTMLDocument('');
    const container = inertDoc.createElement('div');
    inertDoc.body.appendChild(container);
    const markers = options.videoPlaceholders ? videoMarkerFormat(options.videoMarkerNonce) : null;
    for (let i = 0; i < selection.rangeCount; i += 1) {
      const range = selection.getRangeAt(i);
      const fragment = inertDoc.importNode(range.cloneContents(), true);
      if (markers) recordSelectedVideoSources(liveDoc, range, fragment);
      container.appendChild(fragment);
    }
    container.querySelectorAll('script, style, noscript, template').forEach((node) => node.remove());
    hydrateLazyImagesInRoot(container, baseUrl);
    promoteSrcsetInRoot(container, baseUrl);
    absolutizeLinksInRoot(container, baseUrl);
    const videoSrcs = markers ? injectVideoMarkers(inertDoc, baseUrl, markers) : [];

    const html = container.innerHTML.trim();
    const text = htmlToText(html);
    const inlineImages = extractInlineImages(html, baseUrl);
    const isBlankSelection = !text && inlineImages.length === 0;
    if (isBlankSelection) {
      return { ok: false, noSelection: true, error: NO_SELECTION_ERROR };
    }

    const rawMarkdown = createMarkdownContent(html, pageUrl).trim() || text;
    const markdown = cleanupBrokenMarkdownBreaks(rawMarkdown);
    const meta = readPageMetadata(liveDoc, pageUrl);
    const body = markers
      ? finalizeVideoMarkers({ markdown, html, text }, videoSrcs, pageUrl, markers)
      : { markdown, html, text };

    return {
      ok: true,
      article: {
        ...meta,
        excerpt: clean(body.text.slice(0, 200)),
        cover: inlineImages[0] ?? null,
        ...body,
        inlineImages,
        wordCount: body.text.replace(/\s+/g, '').length,
      },
    };
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, noSelection: false, error: `选区提取失败：${detail}` };
  }
}

/**
 * 把 img srcset / data-srcset 中最大宽度的候选补全为绝对地址后写回 src，并移除 srcset 与 <picture> 下的 <source>。
 * 否则 `createMarkdownContent` 会优先原样输出 srcset 里的（可能是相对的）地址，与 inlineImages 对不上。
 */
function promoteSrcsetInRoot(root: Element, baseUrl: string): void {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    // srcset 解析不出可用候选（如 data: 懒加载占位）时，再尝试 data-srcset
    const best =
      largestSrcsetCandidate(img.getAttribute('srcset'), baseUrl) ??
      largestSrcsetCandidate(img.getAttribute('data-srcset'), baseUrl);
    if (best) img.setAttribute('src', upgradeImageUrl(best));
    img.removeAttribute('srcset');
    img.removeAttribute('data-srcset');
  }
  root.querySelectorAll('picture source').forEach((source) => source.remove());
}

const SRCSET_WS_RE = /[ \t\n\f\r]/;

/**
 * 按 WHATWG srcset 解析算法拆分候选，兼容 Substack / Cloudinary 等路径里带逗号的 URL 与逗号后无空格的紧凑写法：
 * 1. 跳过前导空白与逗号；
 * 2. URL 一直读到空白为止；URL 以逗号结尾时去掉尾逗号，视为无描述符候选结束（如 `a.jpg, b.jpg 2x`）；
 * 3. 否则描述符一直读到括号外的第一个逗号为止。
 * 描述符原样返回（已 trim），合法性由 `srcsetDescriptorScore` 判断。
 */
export function parseSrcset(input: string): Array<{ url: string; descriptor: string }> {
  const candidates: Array<{ url: string; descriptor: string }> = [];
  const length = input.length;
  let i = 0;

  while (true) {
    // 跳过空白与逗号
    while (i < length && (SRCSET_WS_RE.test(input[i]) || input[i] === ',')) i += 1;
    if (i >= length) return candidates;

    // URL 读到空白
    let start = i;
    while (i < length && !SRCSET_WS_RE.test(input[i])) i += 1;
    let url = input.slice(start, i);
    let descriptor = '';

    if (url.endsWith(',')) {
      // 尾逗号 = 无描述符候选结束
      url = url.replace(/,+$/, '');
    } else {
      // 描述符读到括号外的逗号
      start = i;
      let depth = 0;
      while (i < length && (depth > 0 || input[i] !== ',')) {
        const ch = input[i];
        if (ch === '(') depth += 1;
        else if (ch === ')' && depth > 0) depth -= 1;
        i += 1;
      }
      descriptor = input.slice(start, i).trim();
    }

    if (url) candidates.push({ url, descriptor });
  }
}

/** 从 srcset 里挑宽度（无 w 描述符时按像素密度）最大的候选，返回绝对地址；没有可用候选返回 null */
function largestSrcsetCandidate(srcset: string | null, baseUrl: string): string | null {
  if (!srcset) return null;
  let bestUrl: string | null = null;
  let bestScore = -1;
  for (const { url: rawUrl, descriptor } of parseSrcset(srcset)) {
    const url = absolutize(rawUrl, baseUrl);
    if (!url) continue;
    const score = srcsetDescriptorScore(descriptor);
    if (score === null) continue;
    if (score > bestScore) {
      bestScore = score;
      bestUrl = url;
    }
  }
  return bestUrl;
}

/**
 * 描述符打分：宽度（如 1200w）整体优先于像素密度（如 2x）；空描述符视为隐式 1x；
 * 高度描述符（如 600h）忽略；出现任何无法识别的 token 返回 null（该候选无效）。
 */
function srcsetDescriptorScore(descriptor: string): number | null {
  const tokens = descriptor.split(/\s+/).filter(Boolean);
  let score = 1;
  for (const token of tokens) {
    if (/^\d+h$/.test(token)) continue;
    const width = /^\d+w$/.test(token) ? parseInt(token, 10) : 0;
    if (width > 0) {
      score = 1_000_000 + width;
      continue;
    }
    if (/^(?:\d+(?:\.\d+)?|\.\d+)x$/.test(token)) {
      score = parseFloat(token);
      continue;
    }
    return null;
  }
  return score;
}

function absolutizeLinksInRoot(root: Element, baseUrl: string): void {
  for (const link of Array.from(root.querySelectorAll('a[href]'))) {
    const resolved = absolutize(link.getAttribute('href'), baseUrl);
    if (resolved) link.setAttribute('href', resolved);
  }
}

type PageMetadata = Pick<ExtractedArticle, 'title' | 'author' | 'published_at' | 'site'>;

/**
 * 对整页克隆跑一遍 Defuddle 只取元数据（标题 / 作者 / 发布时间 / 站点），失败时退回 document.title 与域名。
 */
function readPageMetadata(liveDoc: Document, pageUrl: string): PageMetadata {
  const fallback: PageMetadata = {
    title: (liveDoc.title || '').trim(),
    author: null,
    published_at: null,
    site: hostnameOf(pageUrl),
  };
  try {
    const cloneDoc = liveDoc.cloneNode(true) as Document;
    const result = new Defuddle(cloneDoc, { url: pageUrl, useAsync: false }).parse();
    return metadataFromDefuddle(result, pageUrl, fallback.title);
  } catch {
    return fallback;
  }
}

/** 整页与选区提取共用的 Defuddle 元数据映射，保证两条路径的标题 / 作者 / 发布时间 / 站点口径一致 */
function metadataFromDefuddle(
  result: ReturnType<Defuddle['parse']>,
  pageUrl: string,
  fallbackTitle: string,
): PageMetadata {
  return {
    title: (result.title || fallbackTitle || '').trim(),
    author: clean(result.author),
    published_at: clean(result.published),
    site: (result.domain || hostnameOf(pageUrl)).trim(),
  };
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

    if (isXUrl(pageUrl)) {
      const xPost = extractXPostFromHtml(pageUrl, pageTitle, normalizedHtml);
      if (xPost) return { ok: true, article: xPost };
      const xDoc = new DOMParser().parseFromString(normalizedHtml, 'text/html');
      return { ok: false, error: xEmptyStateMessage(xDoc, pageUrl) };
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
    attachSnapshotDocument(article, snapshot.html, snapshot.images);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[fullfold] 离线快照生成失败，回退正文 HTML：${detail}`);
  }
  return article;
}

/**
 * 把已生成的快照挂到文章上，并把快照图片并入 `inlineImages`。
 * 正文配图 / 主帖配图优先占用 200 张名额，头像与导航图排在后面。
 */
export function attachSnapshotDocument(
  article: ExtractedArticle,
  html: string,
  images: string[],
): ExtractedArticle {
  if (!html || !html.trim()) return article;
  article.snapshotHtml = html;
  const merged: string[] = [];
  for (const url of [...article.inlineImages, ...images]) {
    if (url && !merged.includes(url)) merged.push(url);
  }
  article.inlineImages = merged;
  return article;
}

function runDefuddleOnDocument(
  doc: Document,
  pageUrl: string,
  pageTitle: string,
  options: ArticleExtractOptions = {},
): ArticleExtraction {
  // 在 Defuddle 之前解析文档基准 URL 并采集 <main> 内紧跟主 </article> 的文末相关推荐/延伸阅读块，
  // 避免 Defuddle 只保留 <article> 时遗漏 “You might also enjoy / 您可能也会喜欢” 等延伸阅读列表。
  const resolvedBaseUrl = resolveDocumentBaseUrl(doc, pageUrl);
  const trailingRelated = extractTrailingRelatedBlock(doc, pageUrl);

  const markers = options.videoPlaceholders ? videoMarkerFormat(options.videoMarkerNonce) : null;
  const videoSrcs = markers ? injectVideoMarkers(doc, pageUrl, markers) : [];
  const defuddle = new Defuddle(doc, {
    url: pageUrl,
    separateMarkdown: true,
    useAsync: false,
    removeSmallImages: true,
  });
  const result = defuddle.parse();

  let html = (result.content ?? '').trim();
  if (!html) {
    return { ok: false, error: '未能提取正文（可能是动态页面或不受支持的页面类型）。' };
  }
  let text = htmlToText(html);
  const rawMarkdown = (result.contentMarkdown ?? '').trim() || text;
  let markdown = cleanupBrokenMarkdownBreaks(rawMarkdown);
  let wordCount = typeof result.wordCount === 'number' ? result.wordCount : 0;

  if (
    trailingRelated &&
    !isRelatedBlockAlreadyPresent(trailingRelated, html, markdown, text, resolvedBaseUrl)
  ) {
    const rendered = renderTrailingRelatedBlock(trailingRelated, html, markdown);
    html = `${html}\n${rendered.html}`;
    markdown = `${markdown}\n\n${rendered.markdown}`;
    text = htmlToText(html);
    wordCount += countTextWords(rendered.text);
  }

  const inlineImages = extractInlineImages(html, pageUrl);
  const cover = absolutize(result.image, pageUrl) ?? inlineImages[0] ?? null;
  const body = markers
    ? finalizeVideoMarkers({ markdown, html, text }, videoSrcs, pageUrl, markers)
    : { markdown, html, text };

  return {
    ok: true,
    article: {
      ...metadataFromDefuddle(result, pageUrl, pageTitle),
      excerpt: clean(result.description),
      cover,
      ...body,
      inlineImages,
      wordCount,
    },
  };
}

interface TrailingRelatedItem {
  title: string;
  href: string;
  suffix: string | null;
}

interface TrailingRelatedBlock {
  heading: string | null;
  headingTag: 'p' | 'h2' | 'h3';
  listTag: 'ul' | 'ol';
  items: TrailingRelatedItem[];
}

const DISALLOWED_RELATED_ROOT_TAGS = new Set([
  'footer',
  'nav',
  'aside',
  'header',
  'form',
  'dialog',
  'script',
  'style',
  'noscript',
  'template',
  'iframe',
  'menu',
]);

const DISALLOWED_RELATED_DESCENDANT_SELECTOR =
  'form, input, textarea, select, button, iframe, nav, footer, aside, dialog, menu';

const DISALLOWED_ARIA_ROLES = new Set([
  'navigation',
  'contentinfo',
  'banner',
  'complementary',
  'search',
  'form',
  'dialog',
  'alert',
  'alertdialog',
  'menu',
  'menubar',
  'tablist',
  'toolbar',
]);

const ALLOWED_HEADING_TAGS = new Set([
  'p',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'div',
  'span',
  'strong',
  'b',
]);

const IGNORABLE_SIBLING_TAGS = new Set(['hr', 'br', 'script', 'style', 'noscript', 'template']);

const BLOCK_TEXT_TAGS = new Set([
  'address',
  'article',
  'aside',
  'blockquote',
  'dd',
  'details',
  'div',
  'dl',
  'dt',
  'figcaption',
  'figure',
  'footer',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'header',
  'hr',
  'li',
  'main',
  'nav',
  'ol',
  'p',
  'pre',
  'section',
  'summary',
  'table',
  'td',
  'th',
  'tr',
  'ul',
]);

const NOISE_ATTR_RE =
  /(?:^|[\s_-])(?:comments?|commentlist|commentbox|disqus|utterances|giscus|waline|twikoo|valine|isso|remark42|respond|replies|nav|navbar|navigation|menu|breadcrumbs?|pagination|paginate|pager|page[\s_-]?numbers?|page[\s_-]?links?|postnav|prev[\s_-]?next|toc|sidebar|widgets?|footer|copyright|legal|colophon|newsletter|subscri(?:be|ption)|signup|sign[\s_-]?up|mailing|promo|ads?|advert(?:isement)?|sponsor(?:ed)?|adsense|adslot|share|sharing|socials?|follow|author[\s_-]?bio|author[\s_-]?card|bio|reactions?|claps?|tags?|taglist|categor(?:y|ies)|categorylist|lang(?:uages?)?|locales?|i18n|translations?)(?:$|[\s_-])/i;

const NOISE_HEADING_RE =
  /(?:\b(?:comments?|leave a (?:comment|reply)|discussion|responses?|subscribe|subscription|newsletter|receive my updates|sign ?up|follow(?: me| us)?|share(?: this)?|sponsors?|advertisements?|sponsored|navigation|table of contents|previous|next post|pagination|page\s*\d+|tags?|categor(?:y|ies)|languages?|translations?|available in|other languages|about the author|copyright|legal)\b|^\s*pages?\s*$|评论|留言|发表评论|讨论区|订阅|邮件列表|接收更新|关注我|分享到|分享给|赞助|广告|上一篇|下一篇|分页|页码|目录|标签|分类|类别|其他语言|多语言|翻译|关于作者|版权声明)/i;

const GENERIC_UTILITY_LINK_TEXT_RE =
  /^(?:home|index|about|contact|privacy|terms|subscribe|unsubscribe|rss|feed|atom|login|log ?in|sign ?in|sign ?up|register|prev(?:ious)?|next|back|top|more|menu|search|上一页|下一页|上一篇|下一篇|首页|关于|联系|订阅|登录|注册)$/i;

const PAGINATION_LINK_TEXT_RE = /^(?:page\s*\d+|第\s*\d+\s*页|\d+)$/i;

const SOCIAL_PLATFORM_TEXT_RE =
  /^(?:twitter|x|twitter\s*\/\s*x|x\s*\/\s*twitter|mastodon|bluesky|bsky|github|gitlab|youtube|instagram|facebook|linkedin|threads|tiktok|reddit|substack|discord|telegram|rss|email|mail|weibo|wechat|zhihu|bilibili|微博|微信|微信公众号|知乎|b站|哔哩哔哩|小红书|抖音)$/i;

const UTILITY_PATH_RE =
  /^\/(?:subscribe|unsubscribe|newsletter|rss(?:\.xml)?|feed(?:\.xml)?|atom(?:\.xml)?|login|signin|signup|register|privacy(?:-policy)?|terms(?:-of-service)?|cookies?(?:-policy)?|contact|sitemap(?:\.xml)?)$/i;

const SHARE_URL_RE =
  /(?:\/intent\/|\/sharer(?:\.php)?|\/share\?|addtoany\.com|facebook\.com\/sharer|reddit\.com\/submit|linkedin\.com\/sharing|news\.ycombinator\.com\/submitlink)/i;

const SOCIAL_PROFILE_HOSTS = new Set([
  'twitter.com',
  'x.com',
  'instagram.com',
  'facebook.com',
  'tiktok.com',
  'threads.net',
  'bsky.app',
  'mastodon.social',
  'mastodon.online',
  'mstdn.social',
  'fosstodon.org',
  'hachyderm.io',
  'linkedin.com',
  'pinterest.com',
  't.me',
  'discord.gg',
  'discord.com',
]);

const HANDLE_PROFILE_PATH_RE = /^\/@[^/]+$/;

const TAG_PATH_RE = /\/(?:tags?|topics?|categor(?:y|ies)|labels?)(?:\/|$)/i;

const PAGINATION_PATH_RE = /\/page\/\d+\/?$/i;

function resolveDocumentBaseUrl(doc: Document, pageUrl: string): string {
  const baseHref = doc.querySelector('base[href]')?.getAttribute('href');
  return (baseHref ? absolutize(baseHref, pageUrl) : null) || pageUrl;
}

/**
 * 保守地识别位于 `<main>` 内、紧跟在主 `</article>` 之后的文末相关推荐/延伸阅读列表块。
 * 严格排除 `<footer>`、`<nav>`、`<aside>`、表单、评论区、社交/分享条与标签云等噪声。
 */
export function extractTrailingRelatedBlock(
  doc: Document,
  pageUrl: string,
): TrailingRelatedBlock | null {
  const located = findMainAndPrimaryArticle(doc);
  if (!located) return null;

  const resolvedBaseUrl = resolveDocumentBaseUrl(doc, pageUrl);
  if (!resolvedBaseUrl) return null;

  const { main, article } = located;

  // 若 <article> 被纯布局 wrapper 包裹在 <main> 内部且其后无有效同级节点，向上退到 <main> 内部同级层
  let anchor: Element = article;
  while (anchor.parentElement && anchor.parentElement !== main) {
    if (nextSubstantialSibling(anchor)) break;
    anchor = anchor.parentElement;
  }

  const first = nextSubstantialSibling(anchor);
  if (!first) return null;

  const firstTag = first.tagName.toLowerCase();

  // 情况 1：紧跟 </article> 的独立包装容器（如 <div class="wrap"> / <section class="related">）
  if (firstTag === 'div' || firstTag === 'section') {
    return parseWrappedRelatedBlock(first, resolvedBaseUrl, pageUrl);
  }

  // 情况 2：紧跟 </article> 的裸列表 <ul> / <ol>
  if (firstTag === 'ul' || firstTag === 'ol') {
    if (hasNoiseSignal(first)) return null;
    return parseRelatedList(first, null, resolvedBaseUrl, pageUrl);
  }

  // 情况 3：紧跟 </article> 的短引导标题（如 <p> / <h2> / <h3>）+ 紧随其后的 <ul> / <ol>
  if (ALLOWED_HEADING_TAGS.has(firstTag) && !DISALLOWED_RELATED_ROOT_TAGS.has(firstTag)) {
    const second = nextSubstantialSibling(first);
    if (second) {
      const secondTag = second.tagName.toLowerCase();
      if ((secondTag === 'ul' || secondTag === 'ol') && !hasNoiseSignal(first) && !hasNoiseSignal(second)) {
        const headingInfo = parseHeadingElement(first, resolvedBaseUrl);
        if (!headingInfo) return null;
        return parseRelatedList(second, headingInfo, resolvedBaseUrl, pageUrl);
      }
    }
  }

  return null;
}

function findMainAndPrimaryArticle(doc: Document): { main: Element; article: Element } | null {
  let mains: Element[] = Array.from(doc.querySelectorAll('main')).filter(
    (el) => !isVisiblyHiddenElement(el),
  );
  if (mains.length === 0) {
    mains = Array.from(doc.querySelectorAll('[role="main"]')).filter(
      (el) => !isVisiblyHiddenElement(el),
    );
  }
  if (mains.length === 0) return null;

  let main: Element | null = null;
  let bestLen = -1;
  for (const cand of mains) {
    const len = extractCleanInlineText(cand).length;
    if (len > bestLen) {
      bestLen = len;
      main = cand;
    }
  }
  if (!main) return null;

  // 只统计 <main> 内顶层文章（排除嵌套在 article/aside/nav/footer/header 里的卡片）
  const topArticles = Array.from(main.querySelectorAll('article')).filter((art) => {
    if (isVisiblyHiddenElement(art)) return false;
    let cur = art.parentElement;
    while (cur && cur !== main) {
      const t = cur.tagName.toLowerCase();
      if (t === 'article' || t === 'aside' || t === 'nav' || t === 'footer' || t === 'header') {
        return false;
      }
      cur = cur.parentElement;
    }
    return true;
  });

  if (topArticles.length !== 1) return null;
  const article = topArticles[0];
  if (article === main) return null;
  if (extractCleanInlineText(article).length < 20) return null;

  return { main, article };
}

function nextSubstantialSibling(el: Element): Element | null {
  let cur = el.nextElementSibling;
  while (cur) {
    if (!isIgnorableSibling(cur)) {
      return cur;
    }
    cur = cur.nextElementSibling;
  }
  return null;
}

function isIgnorableSibling(el: Element): boolean {
  const tag = el.tagName.toLowerCase();
  if (IGNORABLE_SIBLING_TAGS.has(tag)) return true;
  if (isVisiblyHiddenElement(el)) return true;
  // 禁止标签、带噪声标识的空容器（如 #comments 挂载点）、或含 iframe/svg/img/a 的块（广告/纯图标分享栏）
  // 必须阻断向后扫描，绝不可越过它们误抓后面的无关区块。
  if (DISALLOWED_RELATED_ROOT_TAGS.has(tag)) return false;
  if (hasNoiseSignal(el)) return false;
  if (tag === 'iframe' || tag === 'svg' || tag === 'img' || tag === 'a') return false;
  if (el.querySelector('iframe, svg, img, a')) return false;
  return extractCleanInlineText(el).length === 0;
}

function parseWrappedRelatedBlock(
  root: Element,
  baseUrl: string,
  pageUrl: string,
): TrailingRelatedBlock | null {
  if (hasNoiseSignal(root)) return null;

  // 逐层剥离单子节点中性布局 wrapper（最多 3 层）
  let el: Element = root;
  for (let depth = 0; depth < 3; depth += 1) {
    if (hasDirectNonWhitespaceText(el)) break;
    const meaningfulChildren = Array.from(el.children).filter((c) => !isIgnorableSibling(c));
    if (meaningfulChildren.length !== 1) break;
    const onlyChild = meaningfulChildren[0];
    const onlyTag = onlyChild.tagName.toLowerCase();
    if (onlyTag !== 'div' && onlyTag !== 'section') break;
    if (hasNoiseSignal(onlyChild)) return null;
    el = onlyChild;
  }

  // 统计顶层列表（排除嵌套列表）
  const lists = Array.from(el.querySelectorAll('ul, ol')).filter((list) => {
    let cur = list.parentElement;
    while (cur && cur !== el) {
      const t = cur.tagName.toLowerCase();
      if (t === 'ul' || t === 'ol') return false;
      cur = cur.parentElement;
    }
    return true;
  });
  if (lists.length !== 1) return null;
  const list = lists[0];
  if (hasNoiseSignal(list)) return null;

  // 容器内不能存在散落的非空白直属文本节点（防止混入段落/版权声明等）
  if (hasDirectNonWhitespaceText(el)) return null;

  const meaningfulChildren = Array.from(el.children).filter((c) => !isIgnorableSibling(c));
  const listBranch = meaningfulChildren.find((c) => c === list || c.contains(list));
  if (!listBranch) return null;

  // 如果列表被包在某个子容器里，该子容器除列表本身外不得携带其它文字
  if (listBranch !== list && !isPureListWrapper(listBranch, list)) {
    return null;
  }

  const nonListChildren = meaningfulChildren.filter((c) => c !== listBranch);
  if (nonListChildren.length > 1) return null;

  let headingInfo: { text: string; tag: 'p' | 'h2' | 'h3' } | null = null;
  if (nonListChildren.length === 1) {
    const headingEl = nonListChildren[0];
    // 引导标题必须位于列表之前
    if (!(headingEl.compareDocumentPosition(listBranch) & 4 /* DOCUMENT_POSITION_FOLLOWING */)) {
      return null;
    }
    if (hasNoiseSignal(headingEl)) return null;
    headingInfo = parseHeadingElement(headingEl, baseUrl);
    if (!headingInfo) return null;
  }

  return parseRelatedList(list, headingInfo, baseUrl, pageUrl);
}

function isPureListWrapper(wrapper: Element, list: Element): boolean {
  let cur: Element | null = list;
  while (cur && cur !== wrapper) {
    const parent: Element | null = cur.parentElement;
    if (!parent) return false;
    if (hasDirectNonWhitespaceText(parent)) return false;
    for (const child of Array.from(parent.children)) {
      if (child !== cur && !isIgnorableSibling(child)) {
        return false;
      }
    }
    cur = parent;
  }
  return cur === wrapper;
}

function parseHeadingElement(
  el: Element,
  baseUrl: string,
): { text: string; tag: 'p' | 'h2' | 'h3' } | null {
  const tag = el.tagName.toLowerCase();
  if (!ALLOWED_HEADING_TAGS.has(tag)) return null;

  const text = extractCleanInlineText(el);
  if (text.length < 1 || text.length > 120) return null;
  if (NOISE_HEADING_RE.test(text)) return null;

  // 引导标题里一般不含链接；即使包含 1 个站内标题链接（兼容翻译拆分成多段同 href），也不得指向工具/社交地址
  const distinctHeadingUrls = new Set<string>();
  for (const a of Array.from(el.querySelectorAll('a[href]'))) {
    const resolved = absolutize(a.getAttribute('href'), baseUrl);
    if (!resolved) continue;
    if (isUtilityOrSocialUrl(resolved)) return null;
    distinctHeadingUrls.add(normalizeComparableUrl(resolved));
  }
  if (distinctHeadingUrls.size > 1) return null;

  let headingTag: 'p' | 'h2' | 'h3' = 'p';
  const innerHeading = /^h[1-6]$/.test(tag) ? el : el.querySelector('h1, h2, h3, h4, h5, h6');
  if (innerHeading) {
    const hTag = innerHeading.tagName.toLowerCase();
    headingTag = hTag === 'h1' || hTag === 'h2' ? 'h2' : 'h3';
  }
  return { text, tag: headingTag };
}

function parseRelatedList(
  list: Element,
  headingInfo: { text: string; tag: 'p' | 'h2' | 'h3' } | null,
  baseUrl: string,
  pageUrl: string,
): TrailingRelatedBlock | null {
  const lis = Array.from(list.children).filter(
    (c) => c.tagName.toLowerCase() === 'li' && !isVisiblyHiddenElement(c),
  );
  if (lis.length < 2 || lis.length > 25) return null;

  const pageComparable = normalizeComparableUrl(pageUrl);
  const items: TrailingRelatedItem[] = [];
  const seenUrls = new Set<string>();
  let tagLikeCount = 0;

  for (const li of lis) {
    if (hasNoiseSignal(li)) continue;

    const liText = extractCleanInlineText(li);
    if (!liText || liText.length > 300) continue;

    const anchors = Array.from(li.querySelectorAll('a[href]'));
    if (anchors.length === 0) continue;

    // 按归一化 URL 聚合同一 <li> 内所有带非空文本的 <a>（兼容 Google 翻译把单个 <a> 拆分为多个同 href <a>）
    const distinctNonEmptyUrls = new Set<string>();
    const groupedByUrl = new Map<
      string,
      { href: string; comparable: string; parts: string[]; isTagLike: boolean }
    >();

    for (const a of anchors) {
      const rawHref = (a.getAttribute('href') ?? '').trim();
      if (!rawHref || rawHref.startsWith('#') || /^(?:mailto|tel|javascript|data|blob):/i.test(rawHref)) {
        continue;
      }

      const resolved = absolutize(rawHref, baseUrl);
      if (!resolved || !/^https?:\/\//i.test(resolved)) continue;

      const chunkText = extractCleanInlineText(a);
      // 忽略空文本链接（如文章卡片缩略图 <a><img/></a>），避免干扰有效 URL 计数或标题拼接
      if (!chunkText) continue;

      const comparable = normalizeComparableUrl(resolved);
      distinctNonEmptyUrls.add(comparable);

      if (a.hasAttribute('hreflang')) continue;
      const rel = (a.getAttribute('rel') ?? '').toLowerCase();
      if (/\b(?:prev|next|tag|me)\b/.test(rel)) continue;

      if (pageComparable && comparable === pageComparable) continue;
      if (isPaginationUrl(resolved, pageUrl)) continue;
      if (isUtilityOrSocialUrl(resolved)) continue;

      const existing = groupedByUrl.get(comparable);
      if (existing) {
        existing.parts.push(chunkText);
      } else {
        groupedByUrl.set(comparable, {
          href: resolved,
          comparable,
          parts: [chunkText],
          isTagLike: TAG_PATH_RE.test(pathnameOf(resolved)),
        });
      }
    }

    // 单个 <li> 含超过 3 个不同 URL 的带文本链接时，视为导航/标签栏而非单篇推荐条目
    if (distinctNonEmptyUrls.size === 0 || distinctNonEmptyUrls.size > 3) continue;

    let primary: { title: string; href: string; comparable: string; isTagLike: boolean } | null = null;
    for (const group of groupedByUrl.values()) {
      const title = joinSplitLinkParts(group.parts);
      if (title.length < 2 || title.length > 200) continue;
      if (GENERIC_UTILITY_LINK_TEXT_RE.test(title)) continue;
      if (PAGINATION_LINK_TEXT_RE.test(title)) continue;
      if (SOCIAL_PLATFORM_TEXT_RE.test(title)) continue;

      if (!primary || title.length > primary.title.length) {
        primary = {
          title,
          href: group.href,
          comparable: group.comparable,
          isTagLike: group.isTagLike || title.startsWith('#'),
        };
      }
    }

    if (!primary) continue;
    if (seenUrls.has(primary.comparable)) continue;

    // 确认该 <li> 以文章链接为主，避免把“作者名 + 长评论”误判成推荐列表
    const ratio = primary.title.length / liText.length;
    const nonLinkLen = Math.max(0, liText.length - primary.title.length);
    if (ratio < 0.45 && !(nonLinkLen <= 40 && ratio >= 0.25)) {
      continue;
    }

    let suffix: string | null = null;
    if (liText.length > primary.title.length && liText.startsWith(primary.title)) {
      const rest = liText.slice(primary.title.length).trim();
      if (rest.length > 0 && rest.length <= 60) {
        suffix = rest;
      }
    }

    if (primary.isTagLike) {
      tagLikeCount += 1;
    }

    seenUrls.add(primary.comparable);
    items.push({ title: primary.title, href: primary.href, suffix });
  }

  if (items.length < 2) return null;
  if (items.length / lis.length < 0.8) return null;
  // 若一半及以上条目属于标签/分类路径，视为标签云或分类列表而非相关文章推荐
  if (tagLikeCount / items.length >= 0.5) return null;

  return {
    heading: headingInfo?.text ?? null,
    headingTag: headingInfo?.tag ?? 'p',
    listTag: list.tagName.toLowerCase() === 'ol' ? 'ol' : 'ul',
    items,
  };
}

function joinSplitLinkParts(parts: string[]): string {
  let out = '';
  for (const raw of parts) {
    const part = raw.trim();
    if (!part) continue;
    if (!out) {
      out = part;
      continue;
    }
    const prevLast = out.slice(-1);
    const nextFirst = part.slice(0, 1);
    const omitSpace =
      CJK_LEADING_PUNCT_RE.test(out) ||
      CJK_TRAILING_PUNCT_RE.test(part) ||
      (isCjkChar(prevLast) && isCjkChar(nextFirst));
    out = omitSpace ? `${out}${part}` : `${out} ${part}`;
  }
  return out.replace(/[\s\u00a0]+/g, ' ').trim();
}

function hasNoiseSignal(root: Element): boolean {
  const rootTag = root.tagName.toLowerCase();
  if (DISALLOWED_RELATED_ROOT_TAGS.has(rootTag)) return true;
  if (isVisiblyHiddenElement(root)) return true;
  if (root.querySelector(DISALLOWED_RELATED_DESCENDANT_SELECTOR)) return true;

  const nodes = [root, ...Array.from(root.querySelectorAll('*'))];
  for (const node of nodes) {
    const role = (node.getAttribute('role') ?? '').trim().toLowerCase();
    if (role && DISALLOWED_ARIA_ROLES.has(role)) return true;

    const tag = node.tagName.toLowerCase();
    if (tag === 'font') continue;

    const attrText = [
      node.getAttribute('id') ?? '',
      node.getAttribute('class') ?? '',
      node.getAttribute('aria-label') ?? '',
      node.getAttribute('data-testid') ?? '',
      node.getAttribute('data-component') ?? '',
    ]
      .join(' ')
      .replace(/([a-z])([A-Z])/g, '$1 $2');

    if (attrText.trim() && NOISE_ATTR_RE.test(attrText)) {
      return true;
    }
  }
  return false;
}

function isVisiblyHiddenElement(el: Element): boolean {
  if (el.hasAttribute('hidden')) return true;
  if ((el.getAttribute('aria-hidden') ?? '').toLowerCase() === 'true') return true;
  const style = (el.getAttribute('style') ?? '').toLowerCase();
  if (/(?:^|;)\s*display\s*:\s*none\b/.test(style)) return true;
  if (/(?:^|;)\s*visibility\s*:\s*hidden\b/.test(style)) return true;
  return false;
}

function hasDirectNonWhitespaceText(el: Element): boolean {
  for (const child of Array.from(el.childNodes)) {
    if (child.nodeType === 3 && (child.textContent ?? '').trim().length > 0) {
      return true;
    }
  }
  return false;
}

function extractCleanInlineText(el: Element): string {
  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === 3 /* TEXT_NODE */) {
      parts.push(node.textContent ?? '');
      return;
    }
    if (node.nodeType !== 1 /* ELEMENT_NODE */) return;
    const elem = node as Element;
    const tag = elem.tagName.toLowerCase();
    if (tag === 'script' || tag === 'style' || tag === 'noscript' || tag === 'template' || tag === 'svg') {
      return;
    }
    if (isVisiblyHiddenElement(elem)) return;
    if (tag === 'br') {
      parts.push(' ');
      return;
    }
    const isBlock = BLOCK_TEXT_TAGS.has(tag);
    if (isBlock) parts.push(' ');
    for (const child of Array.from(elem.childNodes)) {
      walk(child);
    }
    if (isBlock) parts.push(' ');
  };
  walk(el);
  return parts.join('').replace(/[\s\u00a0]+/g, ' ').trim();
}

function matchesHostOrSubdomain(host: string, domains: Set<string>): boolean {
  if (domains.has(host)) return true;
  for (const domain of domains) {
    if (host.endsWith(`.${domain}`)) return true;
  }
  return false;
}

function isUtilityOrSocialUrl(url: string): boolean {
  if (SHARE_URL_RE.test(url)) return true;
  try {
    const parsed = new URL(url);
    const host = parsed.hostname.toLowerCase().replace(/^www\./, '');
    const pathname = parsed.pathname.replace(/\/+$/, '') || '/';
    if (UTILITY_PATH_RE.test(pathname)) return true;
    if (matchesHostOrSubdomain(host, SOCIAL_PROFILE_HOSTS)) {
      return true;
    }
    // 识别自建 Mastodon / Fediverse 等站点的个人主页路径（/@username）
    if (HANDLE_PROFILE_PATH_RE.test(pathname)) {
      return true;
    }
    return false;
  } catch {
    return true;
  }
}

function isPaginationUrl(resolvedUrl: string, pageUrl: string): boolean {
  try {
    const cand = new URL(resolvedUrl);
    if (PAGINATION_PATH_RE.test(cand.pathname)) return true;
    if (!pageUrl) return false;
    const page = new URL(pageUrl);
    if (cand.origin.toLowerCase() !== page.origin.toLowerCase()) return false;
    const candPath = cand.pathname.replace(/\/+$/, '') || '/';
    const pagePath = page.pathname.replace(/\/+$/, '') || '/';
    if (candPath !== pagePath) return false;
    if (!cand.searchParams.has('page') && !cand.searchParams.has('paged')) return false;

    const stripPaging = (params: URLSearchParams): string => {
      const entries = Array.from(params.entries())
        .filter(([k]) => k !== 'page' && k !== 'paged')
        .sort(([a], [b]) => a.localeCompare(b));
      return new URLSearchParams(entries).toString();
    };
    return stripPaging(cand.searchParams) === stripPaging(page.searchParams);
  } catch {
    return false;
  }
}

function pathnameOf(url: string): string {
  try {
    return new URL(url).pathname;
  } catch {
    return '';
  }
}

function normalizeComparableUrl(url: string | null | undefined): string {
  if (!url) return '';
  try {
    const parsed = new URL(url);
    parsed.hash = '';
    const path = parsed.pathname.replace(/\/+$/, '') || '/';
    return `${parsed.origin.toLowerCase()}${path}${parsed.search}`;
  } catch {
    return url.trim().replace(/#.*$/, '').replace(/\/+$/, '').toLowerCase();
  }
}

function isRelatedBlockAlreadyPresent(
  block: TrailingRelatedBlock,
  extractedHtml: string,
  extractedMarkdown: string,
  extractedText: string,
  baseUrl: string,
): boolean {
  const blockUrlSet = new Set(block.items.map((item) => normalizeComparableUrl(item.href)));

  // 1. 优先比对正文已提取的列表结构（<ul> / <ol>），避免正文前部段落顺带引用 2/3 条链接时误吞整个文末推荐块
  if (typeof DOMParser !== 'undefined') {
    const parsed = new DOMParser().parseFromString(extractedHtml, 'text/html');
    for (const list of Array.from(parsed.querySelectorAll('ul, ol'))) {
      const lis = Array.from(list.children).filter((c) => c.tagName.toLowerCase() === 'li');
      if (lis.length === 0) continue;
      const matchedUrlsInList = new Set<string>();
      for (const li of lis) {
        for (const a of Array.from(li.querySelectorAll('a[href]'))) {
          const resolved = absolutize(a.getAttribute('href'), baseUrl);
          if (!resolved) continue;
          const comp = normalizeComparableUrl(resolved);
          if (blockUrlSet.has(comp)) {
            matchedUrlsInList.add(comp);
          }
        }
      }
      if (
        matchedUrlsInList.size >= 2 &&
        matchedUrlsInList.size / block.items.length >= 0.6 &&
        matchedUrlsInList.size / lis.length >= 0.5
      ) {
        return true;
      }
    }
  } else {
    // 无 DOMParser 环境回退：仅统计 Markdown 列表行里的链接
    const mdListUrls = new Set<string>();
    for (const line of extractedMarkdown.split('\n')) {
      if (!/^\s*(?:[-*+]|\d+\.)\s+/.test(line)) continue;
      const mdLinkRe = /\]\(([^)\s]+)\)/g;
      let mdMatch: RegExpExecArray | null;
      while ((mdMatch = mdLinkRe.exec(line)) !== null) {
        const resolved = absolutize(mdMatch[1], baseUrl);
        if (resolved) mdListUrls.add(normalizeComparableUrl(resolved));
      }
    }
    let matchedListLinks = 0;
    for (const comp of blockUrlSet) {
      if (mdListUrls.has(comp)) matchedListLinks += 1;
    }
    if (matchedListLinks >= 2 && matchedListLinks / block.items.length >= 0.6) {
      return true;
    }
  }

  // 2. 结合引导标题与标题后的文本/链接比对
  const normText = extractedText.replace(/[\s\u00a0]+/g, ' ').trim().toLowerCase();
  if (block.heading) {
    const normHeading = block.heading.replace(/[\s\u00a0]+/g, ' ').trim().toLowerCase();
    const headingIdx = normHeading ? normText.lastIndexOf(normHeading) : -1;
    if (headingIdx >= 0) {
      const afterHeading = normText.slice(headingIdx + normHeading.length);
      const matchedTitles = block.items.filter((item) =>
        afterHeading.includes(item.title.toLowerCase()),
      ).length;
      if (matchedTitles / block.items.length >= 0.5) {
        return true;
      }
    }
  }

  // 3. 防御 Defuddle 在正文末尾保留全部纯文本推荐标题但剥离 <ul>/<a> 的场景（按比例取尾部，避免短文命中前部段落）
  const tailLen = Math.min(1500, Math.ceil(normText.length * 0.35));
  const tailText = normText.slice(-tailLen);
  if (
    block.items.every(
      (item) => item.title.length >= 4 && tailText.includes(item.title.toLowerCase()),
    )
  ) {
    return true;
  }

  return false;
}

function escapeMarkdownText(value: string): string {
  return value
    .replace(/\\/g, '\\\\')
    .replace(/([\[\]])/g, '\\$1')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

function escapeMarkdownParagraphLine(value: string): string {
  let escaped = escapeMarkdownText(value);
  if (/^#{1,6}(?:\s|$)/.test(escaped)) {
    escaped = `\\${escaped}`;
  } else if (/^(?:[-*+]\s|[-*_]{3,}\s*$)/.test(escaped)) {
    escaped = `\\${escaped}`;
  } else if (/^\d+[.)]\s/.test(escaped)) {
    escaped = escaped.replace(/^(\d+)([.)])(\s)/, '$1\\$2$3');
  } else if (/^(?:`{3,}|~{3,})/.test(escaped)) {
    escaped = `\\${escaped}`;
  }
  return escaped;
}

function escapeMarkdownUrl(url: string): string {
  return url
    .replace(/\\/g, '%5C')
    .replace(/`/g, '%60')
    .replace(/\(/g, '%28')
    .replace(/\)/g, '%29')
    .replace(/</g, '%3C')
    .replace(/>/g, '%3E')
    .replace(/\s/g, '%20');
}

function renderTrailingRelatedBlock(
  block: TrailingRelatedBlock,
  existingHtml: string,
  existingMarkdown: string,
): { html: string; markdown: string; text: string } {
  const htmlLines: string[] = [];
  const mdLines: string[] = [];
  const textLines: string[] = [];

  const htmlEndsWithHr = /<hr\b[^>]*\/?>(?:\s*<\/(?:article|section|div)>)*\s*$/i.test(existingHtml);
  const mdEndsWithHr = /(?:^|\n)(?:---|\*\*\*|___)\s*$/.test(existingMarkdown.trimEnd());

  if (!htmlEndsWithHr) {
    htmlLines.push('<hr>');
  }
  if (!mdEndsWithHr) {
    mdLines.push('---', '');
  }

  htmlLines.push('<section data-fullfold-related="true">');
  if (block.heading) {
    const escapedHeadingHtml = escapeHtml(block.heading);
    htmlLines.push(`<${block.headingTag}>${escapedHeadingHtml}</${block.headingTag}>`);
    if (block.headingTag === 'h2') {
      mdLines.push(`## ${escapeMarkdownText(block.heading)}`, '');
    } else if (block.headingTag === 'h3') {
      mdLines.push(`### ${escapeMarkdownText(block.heading)}`, '');
    } else {
      mdLines.push(escapeMarkdownParagraphLine(block.heading), '');
    }
    textLines.push(block.heading);
  }

  htmlLines.push(`<${block.listTag}>`);
  block.items.forEach((item, index) => {
    const suffixHtml = item.suffix ? ` ${escapeHtml(item.suffix)}` : '';
    const suffixMd = item.suffix ? ` ${escapeMarkdownText(item.suffix)}` : '';
    htmlLines.push(
      `<li><a href="${escapeHtml(item.href)}">${escapeHtml(item.title)}</a>${suffixHtml}</li>`,
    );
    const marker = block.listTag === 'ol' ? `${index + 1}.` : '-';
    const safeTitle = escapeMarkdownText(item.title);
    const safeHref = escapeMarkdownUrl(item.href);
    mdLines.push(`${marker} [${safeTitle}](${safeHref})${suffixMd}`);
    textLines.push(`${item.title}${item.suffix ? ` ${item.suffix}` : ''}`);
  });
  htmlLines.push(`</${block.listTag}>`, '</section>');

  return {
    html: htmlLines.join('\n'),
    markdown: mdLines.join('\n'),
    text: textLines.join('\n'),
  };
}

function countTextWords(text: string): number {
  const tokens = text.match(/[\u3400-\u9fff\uf900-\ufaff]|[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*/g);
  return tokens ? tokens.length : 0;
}


const VIDEO_SRC_ATTR = 'data-fullfold-video-src';
const VIDEO_MARKER_NONCE_RE = /^[A-Za-z0-9]+$/;
const MARKDOWN_LINK_TAIL = String.raw`\]\((?:<[^>]*>|[^()\s]*(?:\([^()\s]*\)[^()\s]*)*)(?:\s+"[^"]*")?\)`;

interface VideoMarkerFormat {
  prefix: string;
  marker(index: number): string;
  bare: RegExp;
  bareFirst: RegExp;
  markdown: RegExp;
}

function randomVideoMarkerNonce(): string {
  const bytes = new Uint8Array(8);
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i += 1) bytes[i] = Math.floor(Math.random() * 256);
  }
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function videoMarkerFormat(nonce?: string): VideoMarkerFormat {
  const usable = typeof nonce === 'string' && VIDEO_MARKER_NONCE_RE.test(nonce);
  const prefix = `FULLFOLDVIDEO${usable ? nonce : randomVideoMarkerNonce()}SLOT`;
  const bare = `${prefix}(\\d+)END`;
  return {
    prefix,
    marker: (index) => `${prefix}${index}END`,
    bare: new RegExp(bare, 'g'),
    bareFirst: new RegExp(bare),
    markdown: new RegExp(`\\[${bare}${MARKDOWN_LINK_TAIL}|${bare}`, 'g'),
  };
}

/** 把正文里的每个 `<video>` 换成只含唯一标记的段落（纯 ASCII，穿过 Defuddle 不变形）。 */
function injectVideoMarkers(doc: Document, pageUrl: string, markers: VideoMarkerFormat): string[] {
  const srcs: string[] = [];
  for (const video of Array.from(doc.body?.querySelectorAll('video') ?? [])) {
    const index = srcs.length;
    srcs.push(resolveVideoSrc(video, pageUrl));
    const paragraph = doc.createElement('p');
    paragraph.textContent = markers.marker(index);
    video.replaceWith(paragraph);
  }
  return srcs;
}

function resolveVideoSrc(video: Element, pageUrl: string): string {
  const raw =
    video.getAttribute(VIDEO_SRC_ATTR) ||
    video.getAttribute('src') ||
    video.querySelector('source[src]')?.getAttribute('src') ||
    '';
  const value = raw.trim();
  if (!value) return '';
  if (/^blob:/i.test(value)) return value;
  try {
    return new URL(value, pageUrl).href;
  } catch {
    return '';
  }
}

function videoPlaceholderLine(pageUrl: string): string {
  const needsAngle = /[\s()<>]/.test(pageUrl);
  const dest = needsAngle ? `<${pageUrl.replace(/[<>]/g, encodeURIComponent)}>` : pageUrl;
  return `[${VIDEO_PLACEHOLDER_TEXT}](${dest})`;
}

interface CodeFence {
  char: string;
  length: number;
}

function openingFence(line: string): CodeFence | null {
  const match = /^ {0,3}(`{3,}|~{3,})([\s\S]*)$/.exec(line);
  if (!match) return null;
  const [, run, rest] = match;
  const char = run[0];
  if (char === '`' && rest.includes('`')) return null;
  return { char, length: run.length };
}

function isClosingFence(line: string, fence: CodeFence): boolean {
  const indent = /^ {0,3}/.exec(line)?.[0].length ?? 0;
  let count = 0;
  while (line[indent + count] === fence.char) count += 1;
  return count >= fence.length && line.slice(indent + count).trim() === '';
}

/**
 * Defuddle 之后把标记换成最终占位：Markdown 每个标记独占一行，代码块内不处理；
 * 只按 Markdown 中幸存标记的出现顺序编号，HTML / 纯文本保持同样数量。
 */
function finalizeVideoMarkers(
  body: { markdown: string; html: string; text: string },
  srcs: string[],
  pageUrl: string,
  markers: VideoMarkerFormat,
): { markdown: string; html: string; text: string; videoSlots: ArticleVideoSlot[] } {
  const placeholder = videoPlaceholderLine(pageUrl);
  const seen = new Set<number>();
  const videoSlots: ArticleVideoSlot[] = [];
  const out: string[] = [];
  let fence: CodeFence | null = null;
  let needsBlankAfter = false;

  for (const line of body.markdown.split('\n')) {
    if (needsBlankAfter && line.trim() !== '') out.push('');
    needsBlankAfter = false;
    if (fence) {
      if (isClosingFence(line, fence)) fence = null;
      out.push(line);
      continue;
    }
    const opened = openingFence(line);
    if (opened) {
      fence = opened;
      out.push(line);
      continue;
    }
    if (!line.includes(markers.prefix)) {
      out.push(line);
      continue;
    }
    const parts: string[] = [];
    let last = 0;
    for (const match of line.matchAll(markers.markdown)) {
      const start = match.index ?? 0;
      parts.push(line.slice(last, start));
      last = start + match[0].length;
      const index = Number(match[1] ?? match[2]);
      const isNewSlot = !seen.has(index) && index < srcs.length;
      if (!isNewSlot) continue;
      seen.add(index);
      videoSlots.push({ src: srcs[index] });
      parts.push(`\u0000${placeholder}`);
    }
    parts.push(line.slice(last));
    const blocks = parts
      .map((part) => (part.startsWith('\u0000') ? part.slice(1) : part.trim()))
      .filter(Boolean);
    if (blocks.length === 0) continue;
    if (out.length > 0 && out[out.length - 1].trim() !== '') out.push('');
    out.push(blocks.join('\n\n'));
    needsBlankAfter = true;
  }

  return {
    markdown: out.join('\n').trim(),
    html: replaceAcceptedMarkersInHtml(body.html, markers, seen, pageUrl),
    text: replaceAcceptedMarkers(body.text, markers, seen, VIDEO_PLACEHOLDER_TEXT),
    videoSlots,
  };
}

function replaceAcceptedMarkersInHtml(
  html: string,
  markers: VideoMarkerFormat,
  accepted: ReadonlySet<number>,
  pageUrl: string,
): string {
  if (!html.includes(markers.prefix)) return html;
  const fallback = `<a href="${escapeHtml(pageUrl)}">${VIDEO_PLACEHOLDER_TEXT}</a>`;
  if (typeof DOMParser === 'undefined') {
    return replaceAcceptedMarkers(html, markers, accepted, fallback);
  }
  const doc = new DOMParser().parseFromString(`<!doctype html><body>${html}`, 'text/html');
  const root = doc.body;
  for (const el of Array.from(root.querySelectorAll('*'))) {
    for (const attr of Array.from(el.attributes)) {
      if (attr.value.includes(markers.prefix)) el.setAttribute(attr.name, attr.value.replace(markers.bare, ''));
    }
  }
  const textNodes: Text[] = [];
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if ((node as Text).data.includes(markers.prefix)) textNodes.push(node as Text);
  }
  const replaced = new Set<number>();
  const splitLinks = new Set<Element>();
  for (const textNode of textNodes) {
    let current = textNode;
    for (;;) {
      const match = markers.bareFirst.exec(current.data);
      if (!match) break;
      const index = Number(match[1]);
      const isFirstAccepted = accepted.has(index) && !replaced.has(index);
      if (!isFirstAccepted) {
        current.deleteData(match.index, match[0].length);
        continue;
      }
      replaced.add(index);
      const placeholder = doc.createElement('a');
      placeholder.setAttribute('href', pageUrl);
      placeholder.textContent = VIDEO_PLACEHOLDER_TEXT;
      const link = outermostLink(current, root);
      if (!link) {
        const rest = current.splitText(match.index);
        rest.before(placeholder);
        rest.deleteData(0, match[0].length);
        current = rest;
        continue;
      }
      const head = link.cloneNode(false) as Element;
      const range = doc.createRange();
      range.setStart(link, 0);
      range.setEnd(current, match.index);
      head.append(range.extractContents());
      link.before(head, placeholder);
      current.deleteData(0, match[0].length);
      splitLinks.add(head);
      splitLinks.add(link);
    }
  }
  for (const link of splitLinks) {
    if ((link.textContent ?? '').trim() === '' && !link.querySelector('img, picture, video, audio, iframe, svg, canvas')) {
      link.remove();
    }
  }
  return root.innerHTML;
}

function outermostLink(node: Node, root: Element): Element | null {
  let found: Element | null = null;
  for (let el = node.parentElement; el && el !== root; el = el.parentElement) {
    if (el.tagName === 'A') found = el;
  }
  return found;
}

function replaceAcceptedMarkers(
  value: string,
  markers: VideoMarkerFormat,
  accepted: ReadonlySet<number>,
  replacement: string,
): string {
  const replaced = new Set<number>();
  return value.replace(markers.bare, (_match, digits: string) => {
    const index = Number(digits);
    if (!(accepted.has(index) && !replaced.has(index))) return '';
    replaced.add(index);
    return replacement;
  });
}

/** 选区里活 `<video>` 的真实播放地址记到克隆节点上（按文档顺序一一对应）。 */
function recordSelectedVideoSources(liveDoc: Document, range: Range, fragment: DocumentFragment): void {
  const cloned = Array.from(fragment.querySelectorAll('video'));
  if (cloned.length === 0) return;
  const live = Array.from(liveDoc.querySelectorAll('video')).filter((video) => range.intersectsNode(video));
  if (live.length !== cloned.length) return;
  live.forEach((video, index) => {
    const currentSrc = video.currentSrc || '';
    if (currentSrc) cloned[index].setAttribute(VIDEO_SRC_ATTR, currentSrc);
  });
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
