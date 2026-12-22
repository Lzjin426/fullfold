import { t, tf } from '../i18n';
/**
 * 知乎专项适配：问题页 / 回答页（zhihu.com/question/…）与专栏（zhuanlan.zhihu.com/p/…）。
 *
 * - 正文懒加载图优先取 `data-original` / `data-actualsrc` 里的原图地址，
 *   `src` 常是 svg 占位，不能当真；zhimg 图床统一升级到 `_r` 原图；
 * - 公式已从渲染图（旧式 `img.eeimg` / `equation?tex=`）切换为
 *   `span.ztext-math[data-tex]` + MathJax 内联 SVG：纯净阅读的 Markdown 在
 *   Defuddle 之前把公式换成纯字母数字占位符、解析完成后回填带定界的
 *   `$…$` / `$$…$$`（Defuddle 会把 `$…$` 里的 `_` 转义成 `\_`，不能直接塞文本）；
 *   快照保留原 DOM（MathJax SVG），由保存前的扫页预热保证全部公式已渲染；
 * - 头像（`_s` / `_xl` 等尺寸后缀）与图标类小图一律不进正文、快照与下载清单；
 * - 输出标准 Markdown（问题标题 + 描述 + 各回答主体）与可离线打开的整栏快照。
 */
import Defuddle from 'defuddle/full';
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { extractArticleMeta } from '../articleMeta';
import { applyArticleMeta } from '../articleMetaFormat';
import type { CollectedPageImage } from '../collect';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildZhihuSnapshotDocument } from './zhihuSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type ZhihuPageKind = 'question' | 'answer' | 'column';

/** 单页最多收的回答数：问题页回答无限，超出会让 Markdown / 快照失控。 */
export const MAX_ZHIHU_ANSWERS = 30;

/** 知乎正文懒加载真实地址属性（在通用 data-* 之上再给 data-original 最高优先级）。 */
const ZHIHU_LAZY_ATTRS = ['data-original', 'data-actualsrc', 'data-src', 'data-original-src'];

const ZHIHU_IMG_DROP_ATTRS = [
  'srcset',
  'sizes',
  'loading',
  'data-original',
  'data-actualsrc',
  'data-src',
  'data-original-src',
  'data-original-token',
  'data-default-watermark-src',
  'data-rawwidth',
  'data-rawheight',
  'data-size',
  'data-watermark',
  'data-thumbnail',
  'data-pin',
];

/** 头像 / 操作条 / 推荐流的容器：这些区域里的图片不是正文配图。 */
const ZHIHU_JUNK_CONTAINERS = [
  '.Avatar',
  '.AuthorInfo',
  '.UserLink',
  '.ContentItem-actions',
  '.RichContent-actions',
  '.Comments-container',
  '.Comment',
  '.Recommendations',
  '.Recommendation',
  '.Pc-feedAd',
  '.Question-sideColumn',
  '.GlobalSideBar',
  '.AppHeader',
  '.Sticky',
  '.MoreAnswers',
].join(', ');

function textOf(el: Element | null): string {
  return (el?.textContent ?? '')
    .replace(/[\u200b-\u200f\ufeff]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

function metaContent(doc: Document, selector: string): string {
  return (doc.querySelector(selector)?.getAttribute('content') ?? '').trim();
}

/**
 * 文档标题可能带登录态通知前缀（如「(1 封私信 / 34 条消息) 」），
 * 它不属于文章标题；元数据缺失时作为兜底前必须剥掉。
 */
export function cleanZhihuDocTitle(raw: string): string {
  return (raw ?? '')
    .replace(/\s*-\s*知乎\s*$/i, '')
    .replace(/^\(\s*\d+\s*封私信(?:\s*\/\s*\d+\s*条消息)?\s*\)\s*/, '')
    .replace(/^\(\s*\d+\s*条消息\s*\)\s*/, '')
    .trim();
}

/** 页面里的结构化标题优先于 document.title（后者会被通知角标污染）。 */
function zhihuTitle(doc: Document, fallback: string): string {
  for (const selector of ['.QuestionHeader-title', 'h1.Post-Title']) {
    const value = textOf(doc.querySelector(selector));
    if (value) return value;
  }
  for (const selector of ['meta[itemprop="name"]', 'meta[property="og:title"]']) {
    const value = cleanZhihuDocTitle(metaContent(doc, selector));
    if (value) return value;
  }
  return cleanZhihuDocTitle(doc.title ?? '') || fallback;
}

function absoluteUrl(raw: string, base: string): string {
  const value = raw.trim();
  if (!value) return value;
  if (/^(data:|blob:|javascript:)/i.test(value)) return value;
  try {
    return new URL(value, base).href;
  } catch {
    return value;
  }
}

function dedupe(values: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const value of values) {
    if (!value || seen.has(value)) continue;
    seen.add(value);
    out.push(value);
  }
  return out;
}

/** 没有正文且页面出现登录弹窗/登录提示时，给用户明确的登录指引而不是泛化空文。 */
export function zhihuLoginRestricted(doc: Document): boolean {
  if (doc.querySelector('.signFlowModal, .Modal-backdrop, .LoginGuide, #ModalWrapper')) return true;
  if (doc.querySelector('.RichText.ztext, .Post-RichText')) return false;
  const text = (doc.body?.textContent ?? '').replace(/\s+/g, ' ');
  return /登录后查看全部内容|请先登录知乎|登录后继续浏览/.test(text);
}

export function isZhihuUrl(url: string): boolean {
  try {
    return /(^|\.)zhihu\.com$/i.test(new URL(url).hostname);
  } catch {
    return false;
  }
}

/** 只接管内容页：问题 / 回答 / 专栏；首页、搜索与个人页回退通用提取。 */
export function zhihuPageKind(url: string): ZhihuPageKind | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 'zhuanlan.zhihu.com') {
      return /^\/p\/\d+/.test(u.pathname) ? 'column' : null;
    }
    if (host !== 'www.zhihu.com') return null;
    if (!/^\/question\/\d+/.test(u.pathname)) return null;
    return /\/answer\/\d+/.test(u.pathname) ? 'answer' : 'question';
  } catch {
    return null;
  }
}

/**
 * 公式渲染图：`/equation?tex=` 地址或带 eeimg 类/属性。
 * 它们普遍很小，必须优先于小图标过滤判定。
 */
export function isZhihuFormulaImage(img: Element): boolean {
  if (img.getAttribute('eeimg') !== null) return true;
  if (/\beeimg\b/.test(img.getAttribute('class') ?? '')) return true;
  const src = `${img.getAttribute('src') ?? ''} ${img.getAttribute('data-original') ?? ''}`;
  return /\/equation\?/i.test(src);
}

/**
 * 知乎图床升级：把 `_720w` / `_b` / `_l` 等尺寸后缀统一换成 `_r` 原图；
 * 公式与其它域名原样返回。
 */
export function upgradeZhihuImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    if (/(^|\.)zhimg\.com$/i.test(u.hostname)) {
      u.protocol = 'https:';
      u.pathname = u.pathname.replace(/_(?:\d+w|[lbsm]|xl|xs|is|hd)\.(jpe?g|png|gif|webp)$/i, '_r.$1');
    }
    return u.href;
  } catch {
    return raw;
  }
}

function isZhihuAvatarUrl(url: string): boolean {
  // 头像尺寸后缀（_s / _xs / _xl / _is）只出现在个人头像路径上；正文图是 _r / 数字w。
  // 只看 pathname：头像地址常带 `?x-oss-process=` / `#…` 之类尾巴，按整串锚点会漏判。
  let path = url;
  try {
    path = new URL(url).pathname;
  } catch {
    path = url.split(/[?#]/, 1)[0] ?? url;
  }
  return /(?:^|\/)v2-[0-9a-f]+_(?:s|xs|xl|is)\.[a-z]+$/i.test(path) || /\/(?:avatar|icon)\//i.test(path);
}

/** 头像 / 操作区 / 图标类小图：不是正文配图（公式提前放行）。 */
export function isZhihuJunkImage(img: Element): boolean {
  if (isZhihuFormulaImage(img)) return false;
  if (img.closest(ZHIHU_JUNK_CONTAINERS)) return true;
  // 逐个 URL 判定，不能把多个属性拼成一个字符串（尾部空格会破坏后缀锚点）。
  for (const attr of ['src', 'data-original', 'data-actualsrc']) {
    const value = (img.getAttribute(attr) ?? '').trim();
    if (value && isZhihuAvatarUrl(value)) return true;
  }
  const width = Number(img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('height') ?? 0);
  // 仅当两个尺寸都明确且都很小（≤32px）时才当图标；未知尺寸一律保留。
  if (width > 0 && height > 0 && width <= 32 && height <= 32) return true;
  return false;
}

/** 单张图片取真实地址：data-original 原图 > data-actualsrc > data-src > src。 */
export function zhihuImageUrl(img: Element, base: string): string | null {
  if (isZhihuFormulaImage(img)) {
    const src = absoluteUrl(img.getAttribute('src') ?? '', base);
    return /^https?:/i.test(src) ? upgradeZhihuImageUrl(src) : null;
  }
  for (const attr of ZHIHU_LAZY_ATTRS) {
    const value = (img.getAttribute(attr) ?? '').trim();
    if (!value || /^(data:|blob:)/i.test(value)) continue;
    return upgradeZhihuImageUrl(absoluteUrl(value, base));
  }
  const src = (img.getAttribute('src') ?? '').trim();
  if (!src || /^(data:|blob:)/i.test(src)) return null;
  return upgradeZhihuImageUrl(absoluteUrl(src, base));
}

/** 正文图片绝对化 + 去噪；返回收集到的图片地址（文档顺序、去重）。 */
export function hydrateZhihuImages(root: Element, base: string): string[] {
  const out: string[] = [];
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (isZhihuJunkImage(img)) {
      img.remove();
      continue;
    }
    const url = zhihuImageUrl(img, base);
    if (!url || !/^https?:/i.test(url)) {
      img.remove();
      continue;
    }
    img.setAttribute('src', url);
    for (const attr of ZHIHU_IMG_DROP_ATTRS) img.removeAttribute(attr);
    if (!img.getAttribute('alt')) img.setAttribute('alt', '');
    out.push(url);
  }
  return dedupe(out);
}

/** 纯净阅读的公式条目：占位符 + 定界回填所需的 LaTeX 源。 */
export interface ZhihuFormula {
  token: string;
  latex: string;
  display: boolean;
}

/** 公式占位符：Defuddle 的 Markdown 转换会把 `$…$` 里的 `_`、`*` 等转义成 `\_`，
 *  所以公式先换成纯字母数字占位符，解析完成后再回填带定界的 LaTeX。 */
function formulaToken(index: number, display: boolean): string {
  return `FFMATH${display ? 'D' : 'I'}${index}FF`;
}

/** 从公式节点提取 LaTeX：data-tex > math/tex 脚本 > math-holder > equation?tex=。 */
export function zhihuFormulaLatex(el: Element): string | null {
  const dataTex = (el.getAttribute('data-tex') ?? '').trim();
  if (dataTex) return dataTex;
  const scriptTex = (el.querySelector('script[type^="math/tex"]')?.textContent ?? '').trim();
  if (scriptTex) return scriptTex;
  const holderTex = (el.querySelector('.math-holder')?.textContent ?? '').trim();
  if (holderTex) return holderTex;
  const src = el.getAttribute('src') ?? '';
  const match = /[?&]tex=([^&#]+)/i.exec(src.startsWith('//') ? `https:${src}` : src);
  if (match) {
    try {
      const decoded = (new URLSearchParams(`tex=${match[1]}`).get('tex') ?? '').trim();
      if (decoded) return decoded;
    } catch {
      // 解码失败按无公式处理，节点整体剔除，不留裸 TeX。
    }
  }
  return null;
}

/** 行内 / 块级判定：`data-eeimg="2"` 与 `mode=display` 是站方标记；旧式公式图按长度与换行启发。 */
export function isZhihuDisplayFormula(el: Element, latex: string): boolean {
  if (el.getAttribute('data-eeimg') === '2') return true;
  const scriptType = el.querySelector('script[type^="math/tex"]')?.getAttribute('type') ?? '';
  if (/mode\s*=\s*display/i.test(scriptType)) return true;
  if (/mode\s*=\s*inline/i.test(scriptType)) return false;
  return latex.includes('\n') || latex.length > 60;
}

/** 段落里只有这一个公式节点（忽略空白与 `<br>`）：块级公式独占一段。 */
function isStandaloneFormulaParent(parent: Element | null, formula: Element): boolean {
  if (!parent) return false;
  const tag = parent.tagName.toLowerCase();
  if (tag !== 'p' && tag !== 'div' && tag !== 'li') return false;
  for (const child of Array.from(parent.childNodes)) {
    if (child === formula) continue;
    if (child.nodeType === 3 && !(child.textContent ?? '').trim()) continue;
    if (child.nodeType === 1) {
      const el = child as Element;
      if (el.tagName.toLowerCase() === 'br') continue;
      // MathJax 的空壳预览节点放行，其余任何有内容/媒体的兄弟节点都算混排。
      if (!(el.textContent ?? '').trim() && !el.querySelector('img, svg, .ztext-math, mjx-container')) continue;
    }
    return false;
  }
  return true;
}

/**
 * Defuddle 之前把知乎公式换成占位符：纯净阅读靠回填的 `$…$` / `$$…$$` 渲染，
 * 不再依赖公式渲染图和图片下载。快照路径不调用本函数，保留 MathJax SVG 原样。
 */
export function replaceZhihuFormulasWithTokens(root: Element, startIndex = 0): ZhihuFormula[] {
  const formulas: ZhihuFormula[] = [];
  const candidates = Array.from(root.querySelectorAll('span.ztext-math, img')).filter(
    (el) => el.tagName.toLowerCase() === 'span' || isZhihuFormulaImage(el),
  );
  // 问题页/多回答是多块分别转换后统一回填：编号必须跨块递增，否则同序号占位符互相覆盖。
  let index = startIndex;
  for (const node of candidates) {
    const latex = zhihuFormulaLatex(node);
    if (!latex) {
      // 取不到 LaTeX 的公式节点整体剔除：裸 TeX / 空壳都不该漏进正文。
      node.remove();
      continue;
    }
    const display = isZhihuDisplayFormula(node, latex);
    const token = formulaToken(index, display);
    index += 1;
    formulas.push({ token, latex, display });
    const doc = node.ownerDocument ?? document;
    const tokenNode = doc.createTextNode(token);
    const parent = node.parentElement;
    if (display && parent && isStandaloneFormulaParent(parent, node)) {
      while (parent.firstChild) parent.removeChild(parent.firstChild);
      parent.appendChild(tokenNode);
    } else {
      node.replaceWith(tokenNode);
    }
  }
  return formulas;
}

/** 把提取结果里的占位符回填为定界 LaTeX（Markdown 供纯净阅读，HTML 供快照兜底）。 */
export function applyZhihuFormulaTokens(
  text: string,
  formulas: readonly ZhihuFormula[],
  mode: 'markdown' | 'html',
): string {
  if (!text || formulas.length === 0) return text;
  let out = text;
  for (const formula of formulas) {
    const tex = formula.latex;
    let replacement: string;
    if (mode === 'html') {
      const delimited = formula.display ? `$$${tex}$$` : `$${tex}$`;
      replacement = delimited
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;');
    } else if (formula.display) {
      replacement = tex.includes('\n') ? `$$\n${tex}\n$$` : `$$${tex}$$`;
    } else {
      replacement = `$${tex}$`;
    }
    out = out.split(formula.token).join(replacement);
  }
  return out;
}

/** 快照前是否需要扫页：知乎公式由 MathJax 在进入视口后逐步渲染成内联 SVG。 */
export function hasPendingZhihuMath(doc: Document): boolean {
  return Array.from(doc.querySelectorAll('span.ztext-math')).some(
    (node) => !isZhihuFormulaRendered(node),
  );
}

/** 公式是否已渲染：MathJax v2 用 `.MathJax_SVG`，v3 用 `<mjx-container>`；两种都算完成。 */
export function isZhihuFormulaRendered(span: Element): boolean {
  return span.querySelector('.MathJax_SVG, mjx-container') !== null;
}

/**
 * 快照兜底：MathJax 尚未渲染的公式（后台标签页 rAF 冻结、扫页超时）改回
 * `equation?tex=` 渲染图，随快照一起下载、离线可看；已渲染的 SVG 原样保留。
 * 必须在 `hydrateZhihuImages` 之前调用，新插入的 img 才会进下载清单。
 */
export function renderPendingZhihuFormulasAsImages(root: Element): number {
  let converted = 0;
  for (const span of Array.from(root.querySelectorAll('span.ztext-math'))) {
    if (isZhihuFormulaRendered(span)) continue;
    const latex = zhihuFormulaLatex(span);
    if (!latex) continue;
    const doc = span.ownerDocument ?? document;
    const img = doc.createElement('img');
    img.setAttribute('class', 'eeimg');
    img.setAttribute('eeimg', '1');
    img.setAttribute('alt', '');
    img.setAttribute('src', `https://www.zhihu.com/equation?tex=${encodeURIComponent(latex)}`);
    // 保留外层 span 的 data-eeimg：块级公式的居中/独占样式挂在它身上。
    while (span.firstChild) span.removeChild(span.firstChild);
    span.appendChild(img);
    converted += 1;
  }
  return converted;
}

/** `发布于 2024-05-01 12:00` / `编辑于 2024 年 5 月 1 日` → `YYYY-MM-DD`。 */
export function zhihuDate(raw: string): string | null {
  const match = raw.match(/(\d{4})\s*(?:[-/.年])\s*(\d{1,2})\s*(?:[-/.月])\s*(\d{1,2})/);
  if (!match) return null;
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  return `${match[1]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

export function cleanZhihuUrl(raw: string): string {
  try {
    const u = new URL(raw);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return raw.split('#')[0]!.split('?')[0]!;
  }
}

export interface ZhihuAnswerBlock {
  author: string | null;
  authorAvatarUrl?: string | null;
  publishedAt: string | null;
  /** 回答 RichText 主体（活 DOM 节点，克隆由调用方负责）。 */
  content: Element;
}

export interface ZhihuContent {
  kind: ZhihuPageKind;
  title: string;
  author: string | null;
  authorAvatarUrl?: string | null;
  publishedAt: string | null;
  /** 问题描述（.QuestionRichText）。 */
  detail: Element | null;
  answers: ZhihuAnswerBlock[];
  /** 问题 / 专栏话题标签（页面上可见的 Tag 文本）。 */
  topics: string[];
  /** 专栏名（专栏页或回答所属专栏）。 */
  columnName: string | null;
}

function zhihuAvatarUrl(scope: Element | null, base: string): string | null {
  if (!scope) return null;
  for (const img of Array.from(
    scope.querySelectorAll('img.Avatar, img[class*="Avatar"], .AuthorInfo-avatar img, .Post-Author img'),
  )) {
    for (const attr of ['src', 'data-src']) {
      const raw = (img.getAttribute(attr) ?? '').trim();
      if (!raw || /^(data:|blob:)/i.test(raw)) continue;
      const url = absoluteUrl(raw, base);
      if (/^https?:/i.test(url)) return url;
    }
  }
  return null;
}

function answerIdFromUrl(url: string): string | null {
  const match = url.match(/\/answer\/(\d+)/);
  return match ? match[1] : null;
}

function normalizeZhihuAnswerId(raw: string | null): string | null {
  const value = (raw ?? '').trim();
  if (!value) return null;
  const match = value.match(/^(?:answer[-_]?)?(\d+)$/i);
  return match ? match[1] : null;
}

/** 回答容器的稳定身份：itemid / name(answer_123) / data-answer-id / data-aid / data-id / id。 */
function zhihuAnswerItemId(item: Element): string | null {
  for (const attr of ['itemid', 'data-answer-id', 'data-aid', 'data-id', 'name', 'id']) {
    const id = normalizeZhihuAnswerId(item.getAttribute(attr));
    if (id) return id;
  }
  return null;
}

/** 正文回答 RichText 候选：排除问题描述、评论与推荐流。 */
function answerRichTextCandidates(doc: Document): Element[] {
  return Array.from(
    doc.querySelectorAll(
      '.AnswerItem .RichText, .QuestionAnswer-content .RichText, main .RichText',
    ),
  ).filter(
    (el) =>
      !el.closest('.QuestionRichText, .Comments-container, .Comment, .Recommendations, .Recommendation, .Post-RichTextContainer'),
  );
}

/** 话题标签：只读问题/专栏头部的话题区，避免把推荐流里的标签一起收进来。 */
export function zhihuTopics(doc: Document): string[] {
  const out: string[] = [];
  const scopes = Array.from(
    doc.querySelectorAll('.Post-Topics, .QuestionHeader-topics, .QuestionTopic, .TopicList'),
  );
  for (const scope of scopes) {
    for (const el of Array.from(
      scope.querySelectorAll('.Tag-content, .Tag, a[href*="/topic/"]'),
    )) {
      const value = textOf(el).replace(/^#/, '').trim();
      if (value && !out.includes(value)) out.push(value);
    }
  }
  return out;
}

/** 专栏名：只认主栏专栏头部/专栏信息区，排除侧栏与推荐流，缺失返回 null。 */
export function zhihuColumnName(doc: Document, scope?: Element | null): string | null {
  const mainScope = doc.querySelector('.Post-Header, .Post-Main, .QuestionHeader, main');
  for (const root of [scope ?? null, mainScope].filter(Boolean) as Element[]) {
    for (const selector of [
      '.ColumnInfo-title',
      '.Post-ColumnInfo .ColumnInfo-title',
      '.ColumnHeader-title',
      '.Post-Header .ColumnInfo-title',
    ]) {
      for (const el of Array.from(root.querySelectorAll(selector))) {
        if (el.closest('.Recommendations, .Recommendation, .Question-sideColumn, .GlobalSideBar, aside')) {
          continue;
        }
        const value = textOf(el);
        if (value) return value;
      }
    }
  }
  return null;
}

/** 解析问题页 / 回答页 / 专栏正文模型；找不到正文或单条回答无法确认身份返回 null。 */
export function parseZhihuContent(doc: Document, pageUrl: string): ZhihuContent | null {
  const kind = zhihuPageKind(pageUrl);
  if (!kind) return null;
  if (kind === 'column') {
    const content = doc.querySelector(
      '.Post-RichTextContainer .RichText, .Post-RichText, article .RichText',
    );
    if (!content) return null;
    const title = zhihuTitle(doc, t('知乎专栏'));
    const author =
      textOf(doc.querySelector('.Post-Author .AuthorInfo-name')) ||
      textOf(doc.querySelector('.AuthorInfo-name')) ||
      null;
    const base = doc.baseURI || pageUrl;
    const authorAvatarUrl = zhihuAvatarUrl(
      doc.querySelector('.Post-Author, .AuthorInfo, .Post-Header') ??
        doc.querySelector('.Post-RichTextContainer'),
      base,
    );
    const publishedAt = zhihuDate(textOf(doc.querySelector('.ContentItem-time')));
    return {
      kind,
      title: title || t('知乎专栏'),
      author,
      authorAvatarUrl,
      publishedAt,
      detail: null,
      answers: [{ author, authorAvatarUrl, publishedAt, content }],
      topics: zhihuTopics(doc),
      columnName: zhihuColumnName(doc),
    };
  }

  const targetId = kind === 'answer' ? answerIdFromUrl(pageUrl) : null;
  const items = Array.from(doc.querySelectorAll('.List-item.AnswerItem, .AnswerItem'));
  const answers: ZhihuAnswerBlock[] = [];
  if (targetId) {
    // 单条回答页：只接受稳定身份与 URL 目标一致的容器；无身份或别人的候选一律不猜。
    for (const item of items) {
      if (zhihuAnswerItemId(item) !== targetId) continue;
      const content = item.querySelector('.RichText');
      if (!content) continue;
      answers.push({
        author: textOf(item.querySelector('.AuthorInfo-name')) || null,
        authorAvatarUrl: zhihuAvatarUrl(
          item.querySelector('.AuthorInfo') ?? item,
          doc.baseURI || pageUrl,
        ),
        publishedAt: zhihuDate(textOf(item.querySelector('.ContentItem-time'))),
        content,
      });
      break;
    }
    if (answers.length === 0) {
      // 兜底只适用于确实只有一个回答正文且不存在其它带身份回答的页面；多回答绝不取第一个。
      const candidates = answerRichTextCandidates(doc);
      const otherIdentified = items.some((item) => {
        const id = zhihuAnswerItemId(item);
        return id !== null && id !== targetId;
      });
      if (candidates.length === 1 && !otherIdentified) {
        const single = candidates[0]!;
        answers.push({
          author: textOf(doc.querySelector('.AnswerItem .AuthorInfo-name, .AuthorInfo-name')) || null,
          authorAvatarUrl: zhihuAvatarUrl(
            doc.querySelector('.AnswerItem .AuthorInfo, .AuthorInfo') ?? single,
            doc.baseURI || pageUrl,
          ),
          publishedAt: zhihuDate(textOf(doc.querySelector('.AnswerItem .ContentItem-time, .ContentItem-time'))),
          content: single,
        });
      }
    }
  } else {
    for (const item of items) {
      const content = item.querySelector('.RichText');
      if (!content) continue;
      answers.push({
        author: textOf(item.querySelector('.AuthorInfo-name')) || null,
        authorAvatarUrl: zhihuAvatarUrl(
          item.querySelector('.AuthorInfo') ?? item,
          doc.baseURI || pageUrl,
        ),
        publishedAt: zhihuDate(textOf(item.querySelector('.ContentItem-time'))),
        content,
      });
      if (answers.length >= MAX_ZHIHU_ANSWERS) break;
    }
    if (answers.length === 0) {
      // 改版后个别问题页不再套 AnswerItem：只有整页唯一回答正文时才兜底。
      const candidates = answerRichTextCandidates(doc);
      if (candidates.length === 1) {
        const single = candidates[0]!;
        answers.push({
          author: textOf(doc.querySelector('.AuthorInfo-name')) || null,
          authorAvatarUrl: zhihuAvatarUrl(
            doc.querySelector('.AuthorInfo') ?? single,
            doc.baseURI || pageUrl,
          ),
          publishedAt: null,
          content: single,
        });
      }
    }
  }
  const title = zhihuTitle(doc, t('知乎'));
  if (!title && answers.length === 0) return null;
  return {
    kind,
    title: title || t('知乎'),
    author: answers[0]?.author ?? null,
    authorAvatarUrl: answers[0]?.authorAvatarUrl ?? null,
    publishedAt: answers[0]?.publishedAt ?? null,
    detail: doc.querySelector('.QuestionRichText .RichText, .QuestionRichText'),
    answers,
    topics: zhihuTopics(doc),
    columnName: zhihuColumnName(doc),
  };
}

/**
 * 页内一键按钮定向解析：回答页只取被点击的那条回答（含问题标题/描述/话题），
 * 专栏页复用整篇专栏解析；绝不把相邻回答或推荐流混进来。
 */
export function parseZhihuInlineContent(
  doc: Document,
  pageUrl: string,
  target: Element | null,
): ZhihuContent | null {
  const kind = zhihuPageKind(pageUrl);
  if (!kind) return null;
  if (kind === 'column') return parseZhihuContent(doc, pageUrl);
  const container =
    (target?.closest('.AnswerItem, [itemid]') as Element | null) ?? target;
  if (!container) return null;
  const content = container.matches('.RichText')
    ? container
    : container.querySelector('.RichText');
  if (!content) return null;
  if (
    content.closest(
      '.QuestionRichText, .Comments-container, .Comment, .Recommendations, .Recommendation, .Pc-feedAd',
    )
  ) {
    return null;
  }
  const base = doc.baseURI || pageUrl;
  const author = textOf(container.querySelector('.AuthorInfo-name')) || null;
  const authorAvatarUrl = zhihuAvatarUrl(container.querySelector('.AuthorInfo') ?? container, base);
  const publishedAt = zhihuDate(textOf(container.querySelector('.ContentItem-time')));
  const title = zhihuTitle(doc, t('知乎'));
  return {
    kind: kind === 'question' ? 'question' : 'answer',
    title: title || t('知乎'),
    author,
    authorAvatarUrl,
    publishedAt,
    detail: doc.querySelector('.QuestionRichText .RichText, .QuestionRichText'),
    answers: [{ author, authorAvatarUrl, publishedAt, content }],
    topics: zhihuTopics(doc),
    columnName: zhihuColumnName(doc, container),
  };
}

/**
 * 把问题/回答主体装进独立文档交给 Defuddle：每个块先克隆、清洗、图片绝对化，
 * 不直接改活页面；`removeSmallImages: false` 保住公式图。
 */
function defuddleContent(
  doc: Document,
  base: string,
  content: ZhihuContent,
): { markdown: string; html: string; images: string[] } {
  const holder = doc.implementation.createHTMLDocument('知乎');
  const baseEl = holder.createElement('base');
  baseEl.setAttribute('href', base);
  holder.head.appendChild(baseEl);
  const wrap = holder.createElement('div');
  wrap.setAttribute('id', 'fullfold-zhihu-content');
  holder.body.appendChild(wrap);

  const images: string[] = [];
  const formulas: ZhihuFormula[] = [];
  const adoptBlock = (live: Element, containerClass: string): Element => {
    const clone = live.cloneNode(true) as Element;
    // 公式先换成占位符：Defuddle 会把 $…$ 文本里的 `_` 转义，不能直接塞定界文本。
    formulas.push(...replaceZhihuFormulasWithTokens(clone, formulas.length));
    images.push(...hydrateZhihuImages(clone, base));
    const section = holder.createElement('div');
    section.setAttribute('class', containerClass);
    section.appendChild(holder.adoptNode(clone));
    wrap.appendChild(section);
    return section;
  };

  if (content.kind === 'column') {
    if (content.title) {
      const h1 = holder.createElement('h1');
      h1.setAttribute('class', 'Post-Title');
      h1.textContent = content.title;
      wrap.appendChild(h1);
    }
    for (const answer of content.answers) adoptBlock(answer.content, 'Post-RichText');
  } else {
    if (content.title) {
      const h1 = holder.createElement('h1');
      h1.setAttribute('class', 'QuestionHeader-title');
      h1.textContent = content.title;
      wrap.appendChild(h1);
    }
    if (content.detail) adoptBlock(content.detail, 'QuestionRichText');
    for (const answer of content.answers) {
      if (answer.author) {
        const line = holder.createElement('p');
        line.setAttribute('class', 'fullfold-zhihu-author');
        line.textContent = `${answer.author}${answer.publishedAt ? ` · ${answer.publishedAt}` : ''}`;
        wrap.appendChild(line);
      }
      adoptBlock(answer.content, 'RichText AnswerItem');
    }
  }

  try {
    const defuddle = new Defuddle(holder, {
      url: pageUrlOf(base),
      contentSelector: '#fullfold-zhihu-content',
      separateMarkdown: true,
      useAsync: false,
      removeHiddenElements: false,
      removeSmallImages: false,
      removeContentPatterns: false,
      standardize: true,
    });
    const result = defuddle.parse();
    return {
      markdown: applyZhihuFormulaTokens((result.contentMarkdown ?? '').trim(), formulas, 'markdown'),
      html: applyZhihuFormulaTokens((result.content ?? '').trim(), formulas, 'html'),
      images: dedupe(images),
    };
  } catch {
    return { markdown: '', html: '', images: dedupe(images) };
  }
}

function pageUrlOf(base: string): string {
  try {
    const u = new URL(base);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return base;
  }
}

/** Markdown 兜底：Defuddle 失败时按块输出纯文本，标题仍保留；公式回填成定界 LaTeX。 */
function plainMarkdown(content: ZhihuContent): string {
  const parts: string[] = [];
  const blockText = (el: Element): string => {
    const clone = el.cloneNode(true) as Element;
    const formulas = replaceZhihuFormulasWithTokens(clone);
    return applyZhihuFormulaTokens(textOf(clone), formulas, 'markdown');
  };
  if (content.title) parts.push(`# ${content.title}`, '');
  if (content.detail) {
    const detail = blockText(content.detail);
    if (detail) parts.push(detail, '');
  }
  for (const answer of content.answers) {
    if (answer.author) parts.push(`## ${answer.author}`);
    parts.push(blockText(answer.content), '');
  }
  return parts.join('\n').trim();
}

export function renderZhihuArticle(
  doc: Document,
  pageUrl: string,
  content: ZhihuContent,
): ExtractedArticle {
  const base = doc.baseURI || pageUrl;
  const built = defuddleContent(doc, base, content);
  let markdown = built.markdown;
  if (!markdown) markdown = plainMarkdown(content);
  const text = markdown.replace(/!\[[^\]]*\]\([^)]*\)/g, ' ').replace(/[#>*_`]/g, ' ').replace(/\s+/g, ' ').trim();
  const publishedAt =
    content.kind === 'column' ? content.publishedAt : content.answers[0]?.publishedAt ?? null;
  const article: ExtractedArticle = {
    title: content.title || t('知乎'),
    author: content.author,
    ...(content.authorAvatarUrl ? { authorAvatarUrl: content.authorAvatarUrl } : {}),
    published_at: publishedAt ?? null,
    excerpt: text.slice(0, 120) || null,
    site: 'zhihu.com',
    cover: built.images[0] ?? null,
    markdown,
    html: built.html,
    text,
    inlineImages: built.images,
    wordCount: markdown.length,
    sourceUrl: cleanZhihuUrl(pageUrl),
  };
  // 作者 / 专栏 / 话题全部复用 parseZhihuContent 中 zhihuTopics 等单一真相源，
  // 只经 applyArticleMeta 落盘一次：标题下轻元信息行 + 文末 #话题。
  const standardMeta = extractArticleMeta(doc, {
    title: content.title,
    site: 'zhihu.com',
    author: content.author,
    publishedAt,
    columnName: content.columnName,
    topics: content.topics,
    includeKeywords: false,
    includeCitation: false,
    includeRelTags: false,
  });
  applyArticleMeta(article, standardMeta, {
    metaPosition: 'after-heading',
    includeKeywords: false,
    includeCitation: false,
  });
  return article;
}

function collectZhihuImageUrls(doc: Document, pageUrl: string, content: ZhihuContent): string[] {
  const base = doc.baseURI || pageUrl;
  const urls: string[] = [];
  if (content.detail) {
    const detail = content.detail.cloneNode(true) as Element;
    urls.push(...hydrateZhihuImages(detail, base));
  }
  for (const answer of content.answers) {
    const clone = answer.content.cloneNode(true) as Element;
    urls.push(...hydrateZhihuImages(clone, base));
  }
  return dedupe(urls);
}

export const zhihuSiteAdapter: SiteAdapter = {
  id: 'zhihu',
  siteLabel: t('知乎'),
  matchUrl: (url) => zhihuPageKind(url) !== null,
  probe: (doc, url): SiteProbeResult | null => {
    const kind = zhihuPageKind(url);
    if (!kind) return null;
    const content = parseZhihuContent(doc, url);
    if (!content || content.answers.length === 0) {
      return {
        siteId: 'zhihu',
        siteLabel: t('知乎'),
        pageKind: kind,
        badgeText: t('已识别：知乎'),
        description: zhihuLoginRestricted(doc)
          ? t('还没读取到知乎正文，请先登录并等待页面加载完成后再剪藏。')
          : t('还没读取到正文，请等页面加载完成后再剪藏。'),
        preferredTab: 'article',
      };
    }
    const badge =
      kind === 'column'
        ? t('已识别：知乎专栏文章')
        : kind === 'answer'
          ? t('已识别：知乎回答')
          : tf('已识别：知乎问题（{0} 个回答）', content.answers.length);
    return {
      siteId: 'zhihu',
      siteLabel: t('知乎'),
      pageKind: kind,
      badgeText: badge,
      description: t('正文原图与公式一起保存，头像与推荐流不进正文；切到「页面图片」可单独收图。'),
      preferredTab: 'article',
      imageCountHint: collectZhihuImageUrls(doc, url, content).length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const kind = zhihuPageKind(url);
    if (!kind) return { ok: false, error: t('不是可识别的知乎内容页。') };
    const content = parseZhihuContent(doc, url);
    if (!content || content.answers.length === 0) {
      if (zhihuLoginRestricted(doc)) {
        return {
          ok: false,
          error: t('请先登录知乎并打开具体问题或回答后再剪藏。'),
        };
      }
      return {
        ok: false,
        error:
          kind === 'answer'
            ? t('没能确认目标回答的身份（可能页面结构变化或回答未加载），请稍后重试。')
            : t('没能读取到知乎正文，请等页面加载完成后再试。'),
      };
    }
    const article = renderZhihuArticle(doc, url, content);
    try {
      attachSiteSnapshot(article, buildZhihuSnapshotDocument(doc, url, content));
    } catch (error) {
      // 快照失败只影响「网页快照」视图，纯净阅读与存图照旧。
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] 知乎快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const content = parseZhihuContent(doc, url);
    if (!content) return null;
    const images = collectZhihuImageUrls(doc, url, content);
    if (images.length === 0) return null;
    const collected: CollectedPageImage[] = images.map((imageUrl) => ({
      url: imageUrl,
      alt: content.title,
      caption: content.author ? tf('作者：{0}', content.author) : '',
      width: 0,
      height: 0,
      author: content.author ?? undefined,
      sourceUrl: cleanZhihuUrl(url),
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: content.title,
      author: content.author,
      sourceUrl: cleanZhihuUrl(url),
      images: collected,
    };
  },
};
