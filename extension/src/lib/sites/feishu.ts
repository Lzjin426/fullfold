import { t, tf } from '../i18n';
/**
 * 飞书云文档（docx）专项适配：feishu.cn / *.feishu.cn 的云文档页面。
 *
 * - docx 正文按编辑器真实块结构（`data-block-type`）保序转换为标准 Markdown：
 *   标题 / 段落 / 无序、有序、待办列表 / 代码块 / 引用 / 图片 / 提示块 / 分割线；
 * - 知识库（/wiki/）页面背后可能是任意类型：只有真正渲染出 docx 编辑器时按文档处理；
 * - 多维表格 / 电子表格 / 幻灯片 / 思维笔记等非 docx 类型只给「暂不支持」提示，不产出正文；
 * - 图片走 internal-api-drive-stream.feishu.cn 的签名地址，由扩展在浏览器内带登录态抓取；
 * - 输出标准 Markdown 与可离线打开的主栏快照（保留原类名与排版）。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildFeishuSnapshotDocument } from './feishuSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type FeishuPageKind =
  | 'docx'
  | 'docs'
  | 'wiki'
  | 'base'
  | 'sheets'
  | 'mindnotes'
  | 'slides'
  | 'file';

export const FEISHU_KIND_LABEL: Record<FeishuPageKind, string> = {
  docx: t('文档'),
  docs: t('旧版文档'),
  wiki: t('知识库'),
  base: t('多维表格'),
  sheets: t('电子表格'),
  mindnotes: t('思维笔记'),
  slides: t('幻灯片'),
  file: t('云空间文件'),
};

/** 云文档路径前缀；token 是字母数字串（doxcn… / wikcn… / bascn… 等）。 */
const FEISHU_DOC_PATH_RE = /^\/(docx|docs|wiki|base|sheets|mindnotes|slides|file)\/[A-Za-z0-9]+/;

export function isFeishuHost(host: string): boolean {
  const value = host.toLowerCase();
  return value === 'feishu.cn' || value.endsWith('.feishu.cn');
}

/** 只识别云文档路径；首页、搜索、登录域与 open.feishu.cn 文档站一律不接管。 */
export function feishuPageKind(url: string): FeishuPageKind | null {
  try {
    const u = new URL(url);
    if (!isFeishuHost(u.hostname)) return null;
    const match = FEISHU_DOC_PATH_RE.exec(u.pathname);
    return match ? (match[1] as FeishuPageKind) : null;
  } catch {
    return null;
  }
}

export function cleanFeishuUrl(raw: string): string {
  try {
    const u = new URL(raw);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return raw.split('#')[0]!.split('?')[0]!;
  }
}

/** 页面上是否真的渲染出了 docx 编辑器（/wiki/ 背后可能是表格、多维表格等）。 */
export function hasFeishuDocxRoot(doc: Document): boolean {
  return Boolean(doc.querySelector('.docx-page-block'));
}

export function feishuDocxSupported(kind: FeishuPageKind, doc: Document): boolean {
  if (kind === 'docx') return true;
  if (kind === 'wiki') return hasFeishuDocxRoot(doc);
  return false;
}

const ZERO_WIDTH_RE = /[\u200b\u200c\u200d\ufeff]/g;

function stripZw(value: string): string {
  return value.replace(ZERO_WIDTH_RE, '');
}

function textOf(el: Element | null): string {
  return stripZw(el?.textContent ?? '')
    .replace(/\s+/g, ' ')
    .trim();
}

function absoluteUrl(raw: string, base: string): string {
  const value = raw.trim();
  if (!value) return value;
  try {
    return new URL(value, base).href;
  } catch {
    return value;
  }
}

function blockTypeOf(el: Element): string {
  return el.getAttribute('data-block-type') ?? '';
}

function nearestBlockAncestor(el: Element): Element | null {
  let parent = el.parentElement;
  while (parent) {
    if (parent.hasAttribute('data-block-type')) return parent;
    parent = parent.parentElement;
  }
  return null;
}

/** 直属子块：跳过 render-unit / list-content 等包装层，只认最近块祖先是本块的块。 */
function childBlocks(container: Element): Element[] {
  const out: Element[] = [];
  for (const el of Array.from(container.querySelectorAll('[data-block-type]'))) {
    if (nearestBlockAncestor(el) === container) out.push(el);
  }
  return out;
}

function inlineChildren(el: Element, base: string): string {
  let out = '';
  for (const node of Array.from(el.childNodes)) out += inlineMarkdown(node, base);
  return out;
}

/** 行内片段 → Markdown：保留粗体 / 斜体 / 删除线 / 行内代码 / 链接，丢弃零宽占位。 */
function inlineMarkdown(node: Node, base: string): string {
  if (node.nodeType === 3) return stripZw(node.textContent ?? '');
  if (node.nodeType !== 1) return '';
  const el = node as Element;
  const tag = el.tagName.toLowerCase();
  if (tag === 'br') return '\n';
  if (tag === 'svg') return '';
  if (tag === 'img') return el.getAttribute('alt') ?? '';
  if (tag === 'a') {
    const href = absoluteUrl(el.getAttribute('href') ?? '', base);
    const text = inlineChildren(el, base).trim() || href;
    if (!href || !/^https?:/i.test(href)) return text;
    return `[${text.replace(/[[\]]/g, '')}](${href})`;
  }
  const inner = inlineChildren(el, base);
  if (!inner.trim()) return inner;
  const cls = el.getAttribute('class') ?? '';
  if (/\binline-code\b/.test(cls)) return `\`${inner.replace(/\n/g, ' ').trim()}\``;
  const style = (el.getAttribute('style') ?? '').toLowerCase();
  let out = inner;
  if (/font-weight\s*:\s*(?:bold|bolder|[6-9]00)/.test(style)) out = `**${out}**`;
  if (/font-style\s*:\s*italic/.test(style)) out = `*${out}*`;
  if (/line-through/.test(style) || /\bstrike-through\b/.test(cls)) out = `~~${out}~~`;
  return out;
}

function zoneOf(block: Element): Element | null {
  return block.querySelector('.zone-container.text-editor, .zone-container');
}

function zoneLines(zone: Element | null, base: string): string[] {
  if (!zone) return [];
  const lines = Array.from(zone.querySelectorAll('.ace-line'));
  if (lines.length === 0) {
    const text = stripZw(zone.textContent ?? '').trim();
    return text ? [text] : [];
  }
  return lines.map((line) => inlineChildren(line, base).replace(/[ \t]+$/g, ''));
}

/** 代码块按 code-line-wrapper 逐行取文本：保留空行与缩进，只去掉文末空行。 */
function codeBlockLines(block: Element): string[] {
  const zone = block.querySelector('.code-block-zone-container') ?? block;
  const lines = Array.from(zone.querySelectorAll('.ace-line')).map((line) =>
    stripZw(line.textContent ?? ''),
  );
  while (lines.length > 0 && lines[lines.length - 1]!.trim() === '') lines.pop();
  return lines;
}

const CODE_LANG_ALIASES: Record<string, string> = {
  bash: 'bash',
  shell: 'bash',
  sh: 'bash',
  zsh: 'bash',
  console: 'bash',
  javascript: 'javascript',
  js: 'javascript',
  typescript: 'typescript',
  ts: 'typescript',
  python: 'python',
  py: 'python',
  json: 'json',
  go: 'go',
  golang: 'go',
  java: 'java',
  kotlin: 'kotlin',
  rust: 'rust',
  c: 'c',
  'c++': 'cpp',
  cpp: 'cpp',
  csharp: 'csharp',
  sql: 'sql',
  yaml: 'yaml',
  yml: 'yaml',
  xml: 'xml',
  html: 'html',
  css: 'css',
  scss: 'scss',
  php: 'php',
  ruby: 'ruby',
  swift: 'swift',
  dart: 'dart',
  markdown: 'markdown',
  dockerfile: 'dockerfile',
  makefile: 'makefile',
  'plain text': '',
  plaintext: '',
  text: '',
  纯文本: '',
};

function fenceLanguage(block: Element): string {
  const label = textOf(block.querySelector('.code-block-header-btn'));
  if (!label) return '';
  const key = label.toLowerCase();
  if (Object.prototype.hasOwnProperty.call(CODE_LANG_ALIASES, key)) {
    return CODE_LANG_ALIASES[key]!;
  }
  return key.replace(/[^a-z0-9#+.-]+/g, '-');
}

function longestBacktickRun(lines: string[]): number {
  let longest = 0;
  for (const line of lines) {
    for (const run of line.match(/`+/g) ?? []) longest = Math.max(longest, run.length);
  }
  return longest;
}

function codeFence(lines: string[], lang: string): string {
  const fence = '`'.repeat(Math.max(3, longestBacktickRun(lines) + 1));
  return `${fence}${lang}\n${lines.join('\n')}\n${fence}`;
}

export interface FeishuDocImage {
  url: string;
  alt: string;
  width: number;
  height: number;
}

function imageOf(block: Element, base: string): FeishuDocImage | null {
  const img = block.querySelector('img');
  if (!img) return null;
  let src = (img.getAttribute('src') ?? '').trim();
  if (!src || /^(data:|blob:)/i.test(src)) {
    src = (img.getAttribute('data-src') ?? '').trim();
  }
  if (!src || /^(data:|blob:)/i.test(src)) return null;
  const url = absoluteUrl(src, base);
  if (!/^https?:/i.test(url)) return null;
  const width = Math.round(Number(img.getAttribute('width') ?? 0)) || 0;
  const height = Math.round(Number(img.getAttribute('height') ?? 0)) || 0;
  const alt = stripZw(img.getAttribute('alt') ?? '').trim();
  return { url, alt, width, height };
}

const HEADING_RE = /^heading([1-9])$/;
const LIST_TYPES = new Set(['bullet', 'ordered', 'todo']);
const RECURSE_TYPES = new Set(['grid', 'grid_column', 'synced_source', 'synced_reference']);

/** 非 docx 语义块 → 一行占位符；内容型嵌入在快照里仍可见。 */
const PLACEHOLDER_LABEL: Record<string, string> = {
  table: t('表格'),
  whiteboard: t('画板'),
  diagram: t('画板'),
  sheet: t('电子表格'),
  bitable: t('多维表格'),
  mindnote: t('思维笔记'),
  file: t('附件'),
  view: t('附件'),
  bookmark: t('链接卡片'),
  iframe: t('嵌入网页'),
  isv: t('小程序卡片'),
  chat_card: t('群名片'),
  fallback: t('嵌入内容'),
};

function listItemLine(block: Element, type: string, depth: number, base: string): string {
  const zone =
    block.querySelector('.list-content .zone-container.text-editor') ?? zoneOf(block);
  const text = zoneLines(zone, base)
    .map((line) => line.trim())
    .filter(Boolean)
    .join(' ');
  const indent = '  '.repeat(depth);
  if (type === 'ordered') {
    const order = textOf(block.querySelector('.order')) || '1.';
    return `${indent}${order} ${text}`.trimEnd();
  }
  if (type === 'todo') {
    const checked = Boolean(
      block.querySelector(
        '.checkbox.checked, .checkbox-checked, [data-checked="true"], [aria-checked="true"]',
      ),
    );
    return `${indent}- [${checked ? 'x' : ' '}] ${text}`.trimEnd();
  }
  return `${indent}- ${text}`.trimEnd();
}

function renderBlock(
  block: Element,
  depth: number,
  base: string,
  images: FeishuDocImage[],
): string {
  const type = blockTypeOf(block);
  if (!type) return '';
  if (LIST_TYPES.has(type)) {
    const line = listItemLine(block, type, depth, base);
    const nested = childBlocks(block)
      .map((child) => renderBlock(child, depth + 1, base, images))
      .filter(Boolean)
      .join('\n');
    return [line, nested].filter(Boolean).join('\n');
  }
  const heading = HEADING_RE.exec(type);
  if (heading) {
    const text = zoneLines(zoneOf(block), base)
      .map((line) => line.trim())
      .filter(Boolean)
      .join(' ');
    // 真实页面里标题可携带 .heading-children（后续小节挂在标题下），必须递归保序。
    const nested = childBlocks(block)
      .map((child) => renderBlock(child, depth, base, images))
      .filter(Boolean)
      .join('\n\n');
    const headingLine = text ? `${'#'.repeat(Number(heading[1]))} ${text}` : '';
    return [headingLine, nested].filter(Boolean).join('\n\n');
  }
  if (type === 'text') {
    return zoneLines(zoneOf(block), base).join('\n').replace(/\n{3,}/g, '\n\n').trim();
  }
  if (type === 'code') {
    const lines = codeBlockLines(block);
    return lines.length > 0 ? codeFence(lines, fenceLanguage(block)) : '';
  }
  if (type === 'image') {
    const image = imageOf(block, base);
    if (!image) return '';
    images.push(image);
    const alt = image.alt.replace(/[[\]\n]/g, ' ').trim();
    return `![${alt}](${image.url})`;
  }
  if (type === 'divider') return '---';
  if (type === 'quote' || type === 'quote_container') {
    const inner = childBlocks(block)
      .map((child) => renderBlock(child, depth, base, images))
      .filter(Boolean)
      .join('\n\n');
    if (!inner.trim()) return '';
    return inner
      .split('\n')
      .map((line) => (line.trim() ? `> ${line}` : '>'))
      .join('\n');
  }
  if (type === 'callout') {
    const emoji = textOf(block.querySelector('.callout-block-emoji'));
    const inner = childBlocks(block)
      .map((child) => renderBlock(child, depth, base, images))
      .filter(Boolean)
      .join('\n\n');
    if (!inner.trim()) return '';
    const lines = inner.split('\n');
    const first = `> ${emoji ? `${emoji} ` : ''}${(lines[0] ?? '').replace(/^>\s?/, '')}`;
    return [first, ...lines.slice(1).map((line) => (line.trim() ? `> ${line}` : '>'))].join('\n');
  }
  if (RECURSE_TYPES.has(type)) {
    return childBlocks(block)
      .map((child) => renderBlock(child, depth, base, images))
      .filter(Boolean)
      .join('\n\n');
  }
  if (Object.prototype.hasOwnProperty.call(PLACEHOLDER_LABEL, type)) {
    const label = PLACEHOLDER_LABEL[type];
    return label ? `[${label}]` : '';
  }
  const text = textOf(block);
  return text ? text.slice(0, 200) : '';
}

export function feishuDocTitle(doc: Document): string {
  const header = doc.querySelector('.docx-page-block .page-block-header h1');
  const fromHeader = textOf(header);
  if (fromHeader) return fromHeader;
  const fallback = doc.title.replace(/\s*[-–—]\s*飞书云文档\s*$/, '').trim();
  return fallback || t('飞书文档');
}

export interface FeishuDocModel {
  title: string;
  author: string | null;
  authorAvatarUrl: string | null;
  markdown: string;
  text: string;
  blockCount: number;
  images: FeishuDocImage[];
}

/** 文档作者与头像：只认作者元数据/头像命名节点，拿不到时缺省。 */
function feishuAuthorInfo(doc: Document, base: string): {
  author: string | null;
  authorAvatarUrl: string | null;
} {
  const author =
    textOf(
      doc.querySelector(
        '.docx-page-block [data-testid*="user-name"], .docx-page-block .docx-user-name, .docx-page-block .user-info .name',
      ),
    ) ||
    (doc.querySelector('meta[name="author"]')?.getAttribute('content') ?? '').trim() ||
    null;
  let authorAvatarUrl: string | null = null;
  for (const node of Array.from(
    doc.querySelectorAll(
      '.docx-page-block [class*="author" i] img, .docx-page-block [class*="owner" i] img, .docx-page-block .user-info img, .docx-page-block [class*="doc-header" i] img[class*="avatar" i], .docx-page-block img[class*="avatar" i], .docx-page-block [class*="avatar" i] img',
    ),
  )) {
    if (node.closest('[class*="comment" i], [class*="mention" i], .docx-text-block, .docx-bullet-block, .docx-ordered-block')) {
      continue;
    }
    const img = node.tagName.toLowerCase() === 'img' ? node : node.querySelector('img');
    if (!img) continue;
    for (const attr of ['src', 'data-src']) {
      const raw = (img.getAttribute(attr) ?? '').trim();
      if (!raw || /^(data:|blob:)/i.test(raw)) continue;
      const url = absoluteUrl(raw, base);
      if (/^https?:/i.test(url)) {
        authorAvatarUrl = url;
        break;
      }
    }
    if (authorAvatarUrl) break;
  }
  return { author, authorAvatarUrl };
}

/** 解析 docx 正文模型；页面上没有 docx 编辑器时返回 null。 */
export function parseFeishuDoc(doc: Document, pageUrl: string): FeishuDocModel | null {
  const root = doc.querySelector('.docx-page-block');
  if (!root) return null;
  const base = doc.baseURI || pageUrl;
  const title = feishuDocTitle(doc);
  const collected: FeishuDocImage[] = [];
  const parts: string[] = [];
  let blockCount = 0;
  for (const block of childBlocks(root)) {
    blockCount += 1;
    const markdown = renderBlock(block, 0, base, collected).trim();
    if (markdown) parts.push(markdown);
  }
  const seen = new Set<string>();
  const images: FeishuDocImage[] = [];
  for (const image of collected) {
    if (seen.has(image.url)) continue;
    seen.add(image.url);
    images.push(image);
  }
  const authorInfo = feishuAuthorInfo(doc, base);
  const markdown = [`# ${title}`, ...parts].join('\n\n').trim();
  const text = markdown
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[`#>*_~|]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  return {
    title,
    author: authorInfo.author,
    authorAvatarUrl: authorInfo.authorAvatarUrl,
    markdown,
    text,
    blockCount,
    images,
  };
}

function renderFeishuArticle(model: FeishuDocModel, pageUrl: string): ExtractedArticle {
  const sourceUrl = cleanFeishuUrl(pageUrl);
  return {
    title: model.title,
    author: model.author,
    ...(model.authorAvatarUrl ? { authorAvatarUrl: model.authorAvatarUrl } : {}),
    published_at: null,
    excerpt: model.text.slice(0, 120) || null,
    site: 'feishu.cn',
    cover: model.images[0]?.url ?? null,
    markdown: model.markdown,
    html: '',
    text: model.text,
    inlineImages: model.images.map((image) => image.url),
    wordCount: model.markdown.length,
    sourceUrl,
  };
}

export const feishuSiteAdapter: SiteAdapter = {
  id: 'feishu',
  siteLabel: t('飞书'),
  matchUrl: (url) => feishuPageKind(url) !== null,
  probe: (doc, url): SiteProbeResult | null => {
    const kind = feishuPageKind(url);
    if (!kind) return null;
    if (!feishuDocxSupported(kind, doc)) {
      const label = FEISHU_KIND_LABEL[kind];
      return {
        siteId: 'feishu',
        siteLabel: t('飞书'),
        pageKind: kind,
        badgeText: tf('已识别：飞书{0}', label),
        description: tf('当前是飞书{0}页面，暂不支持正文剪藏；支持飞书文档（/docx/）页面。', label),
        preferredTab: 'article',
      };
    }
    const model = parseFeishuDoc(doc, url);
    if (!model || model.blockCount === 0) {
      return {
        siteId: 'feishu',
        siteLabel: t('飞书'),
        pageKind: kind,
        badgeText: t('已识别：飞书文档'),
        description: t('还没读取到飞书文档正文，请等页面加载完成后再剪藏。'),
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'feishu',
      siteLabel: t('飞书'),
      pageKind: kind,
      badgeText: t('已识别：飞书文档'),
      description: t('保存正文、代码块与原图，离线快照保留排版；图片在浏览器内带登录态抓取。'),
      preferredTab: 'article',
      imageCountHint: model.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const kind = feishuPageKind(url);
    if (!kind) return { ok: false, error: t('不是可识别的飞书云文档页面。') };
    if (!feishuDocxSupported(kind, doc)) {
      return {
        ok: false,
        error: tf('飞书{0}页面暂不支持正文剪藏，请打开 docx 文档页后再试。', FEISHU_KIND_LABEL[kind]),
      };
    }
    const model = parseFeishuDoc(doc, url);
    if (!model || model.blockCount === 0) {
      return { ok: false, error: t('没能读取到飞书文档正文，请等页面加载完成后再试。') };
    }
    const article = renderFeishuArticle(model, url);
    try {
      attachSiteSnapshot(article, buildFeishuSnapshotDocument(doc, url, model));
    } catch (error) {
      // 快照失败只影响「网页快照」视图，纯净阅读与存图照旧。
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] 飞书快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const kind = feishuPageKind(url);
    if (!kind || !feishuDocxSupported(kind, doc)) return null;
    const model = parseFeishuDoc(doc, url);
    if (!model || model.images.length === 0) return null;
    const sourceUrl = cleanFeishuUrl(url);
    const images: CollectedPageImage[] = model.images.map((image) => ({
      url: image.url,
      alt: image.alt || model.title,
      caption: '',
      width: image.width,
      height: image.height,
      author: undefined,
      sourceUrl,
      previewUrl: image.url,
    }));
    return {
      pageUrl: url,
      pageTitle: model.title,
      author: model.author,
      sourceUrl,
      images,
    };
  },
};
