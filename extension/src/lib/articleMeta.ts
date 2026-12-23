/**
 * 通用标准层元数据提取（v0.1.9）：schema.org JSON-LD（Dataset / ScholarlyArticle /
 * Article）、`<meta name="keywords">`、`article:tag`、`rel="tag"`、语义关键词区块，
 * 以及作者 / 机构 / 提交与发布 / 修改日期 / DOI / 引用信息与站点话题。
 *
 * 只读 DOM，不改动页面；所有结果仅用于剪藏正文 Markdown 与快照展示，绝不写入侧栏标签系统。
 */
import type { SiteTopicSource } from './articleMetaTypes';

export interface CitationMeta {
  /** 展示用标签，如「引用此数据集」「引用本文」。 */
  label: string;
  /** 纯文本引用正文（含 DOI，可直接复制）。 */
  text: string;
}

export interface ArticleMeta {
  authors: string[];
  organizations: string[];
  /** 站点专栏 / 栏目名（如知乎专栏），可选。 */
  columnName: string | null;
  publishedAt: string | null;
  submittedAt: string | null;
  modifiedAt: string | null;
  keywords: string[];
  topics: string[];
  doi: string | null;
  citation: CitationMeta | null;
}

export interface ArticleMetaOptions {
  title?: string;
  site?: string;
  author?: string | null;
  publishedAt?: string | null;
  /** 站点适配器显式给定的专栏 / 栏目名。 */
  columnName?: string | null;
  /** 站点适配器显式给定的标签（已归一化）。 */
  topics?: string[];
  /** 站点适配器额外的话题选择器（可选）。 */
  topicSelectors?: string[];
  /** 站点适配器自定义话题提取（优先于选择器）。 */
  topicSource?: SiteTopicSource;
  /** 是否解析 rel="tag"（通用层默认 true）。 */
  includeRelTags?: boolean;
  /** 是否提取关键词（站点适配器只要话题/作者时可关闭）。 */
  includeKeywords?: boolean;
  /** 是否提取可见引用区块（站点适配器不需要时可关闭）。 */
  includeCitation?: boolean;
}

export function emptyArticleMeta(): ArticleMeta {
  return {
    authors: [],
    organizations: [],
    columnName: null,
    publishedAt: null,
    submittedAt: null,
    modifiedAt: null,
    keywords: [],
    topics: [],
    doi: null,
    citation: null,
  };
}

const MAX_AUTHORS = 8;
const MAX_ORGS = 4;
const MAX_KEYWORDS = 30;
const MAX_TOPICS = 30;

/** 明显属于导航 / 推荐 / 侧栏 / 评论的容器，其中的链接与文字一律不当作元数据。 */
const META_NOISE_SELECTOR = [
  'nav',
  'footer',
  '[role="navigation"]',
  '[role="contentinfo"]',
  '[role="complementary"]',
  '[class*="sidebar" i]',
  '[class*="recommend" i]',
  '[class*="related" i]',
  '[class*="comment" i]',
  '[class*="advert" i]',
  '[class*="ads-" i]',
  '[class*="ad-slot" i]',
  '[class*="promo" i]',
  '[class*="share" i]',
  '[class*="newsletter" i]',
  '[class*="cookie" i]',
].join(',');

function collapse(value: string): string {
  return value.replace(/[​-‏﻿]/g, '').replace(/\s+/g, ' ').trim();
}

function inNoise(el: Element): boolean {
  try {
    return el.closest(META_NOISE_SELECTOR) !== null;
  } catch {
    return false;
  }
}

function dedupeStrings(values: string[], limit: number): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of values) {
    const value = collapse(raw);
    if (!value) continue;
    const key = value.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(value);
    if (out.length >= limit) break;
  }
  return out;
}

/** 去掉变音符号并小写，供作者姓名归一化比较（不改变展示文本）。 */
function stripDiacritics(value: string): string {
  return value.normalize('NFKD').replace(/[\u0300-\u036f]/g, '');
}

/**
 * 单个作者姓名的比较键：
 * - 统一大小写 / 音调 / 标点与空白差异（`Aidan N. Gomez` == `Gomez, Aidan N.`）；
 * - `Last, First [Middle]` 互换为 `First Middle Last`；
 * - 仅用于去重判断，展示始终保留原始写法。
 */
function authorNameKey(raw: string): string {
  let value = stripDiacritics(collapse(raw)).toLowerCase();
  const parts = value.split(',').map((part) => part.trim()).filter(Boolean);
  if (parts.length === 2) value = `${parts[1]} ${parts[0]}`;
  return value.replace(/[^\p{L}\p{N}]+/gu, ' ').replace(/\s+/g, ' ').trim();
}

/**
 * 把作者列表串拆成单个姓名：
 * - `;` / `；` / `、` / 换行 / ` and ` / `&` 是明确分隔符；
 * - 逗号串若每段都是单个词（`Vaswani, Ashish, Shazeer, Noam`）按 `Last, First` 成对拆分；
 * - 若每段都含名与姓（`Ashish Vaswani, Noam Shazeer`）则每段独立；
 * - 两段且第二段是名（`Gomez, Aidan N.`）按 `Last, First` 还原。
 */
function splitAuthorList(raw: string): string[] {
  const text = collapse(raw);
  if (!text) return [];
  let pieces: string[];
  if (/[;；、\n]/.test(text)) pieces = text.split(/[;；、\n]+/);
  else if (/\s+(?:and|&)\s+/i.test(text)) pieces = text.split(/\s+(?:and|&)\s+/i);
  else pieces = [text];
  const out: string[] = [];
  for (const piece of pieces) {
    const trimmed = piece.trim();
    if (!trimmed) continue;
    const commaParts = trimmed.split(',').map((part) => part.trim()).filter(Boolean);
    if (commaParts.length <= 1) {
      out.push(trimmed);
      continue;
    }
    const wordCounts = commaParts.map((part) => part.split(/\s+/).filter(Boolean).length);
    if (commaParts.length % 2 === 0 && wordCounts.every((count) => count <= 1)) {
      for (let i = 0; i < commaParts.length; i += 2) {
        out.push(`${commaParts[i + 1]} ${commaParts[i]}`);
      }
    } else if (wordCounts.every((count) => count >= 2)) {
      out.push(...commaParts);
    } else if (commaParts.length === 2) {
      out.push(`${commaParts[1]} ${commaParts[0]}`);
    } else {
      out.push(...commaParts);
    }
  }
  return out;
}

/**
 * 作者合并去重：规范化姓名后去重并保持首次出现顺序；组合作者串（适配器给出的
 * 完整作者名单）登记其包含的每个姓名，后续 `Last, First` 等同人不再重复追加。
 * 等价姓名优先保留信息更完整的展示形式（无逗号的正常姓名略优先）。
 */
function dedupeAuthorNames(values: string[], limit: number): string[] {
  const out: string[] = [];
  const indexByKey = new Map<string, number>();
  const coveredKeys = new Set<string>();
  for (const raw of values) {
    if (out.length >= limit) break;
    const value = collapse(raw);
    if (!value) continue;
    const parts = splitAuthorList(value);
    const partKeys = parts.map((part) => authorNameKey(part)).filter(Boolean);
    const composite = parts.length > 1;
    if (composite) {
      if (partKeys.every((key) => coveredKeys.has(key) || indexByKey.has(key))) continue;
      const index = out.length;
      out.push(value);
      for (const key of partKeys) {
        if (coveredKeys.has(key)) continue;
        coveredKeys.add(key);
        if (!indexByKey.has(key)) indexByKey.set(key, index);
      }
      continue;
    }
    const key = partKeys[0] ?? authorNameKey(value);
    if (!key || coveredKeys.has(key)) continue;
    const existing = indexByKey.get(key);
    if (existing !== undefined) {
      const score = (item: string): number => item.length - (item.includes(',') ? 3 : 0);
      if (score(value) > score(out[existing] ?? '')) out[existing] = value;
      continue;
    }
    indexByKey.set(key, out.length);
    out.push(value);
  }
  return out;
}

function cleanKeyword(raw: string): string {
  return collapse(raw)
    .replace(/^#+/, '')
    .replace(/^["'“”‘’]+|["'“”‘’]+$/g, '')
    .replace(/[.,;，。；、]+$/g, '')
    .trim()
    .slice(0, 60);
}

function splitKeywordString(raw: string): string[] {
  return raw
    .split(/[,，;；、\n\r]+/)
    .map(cleanKeyword)
    .filter(Boolean);
}

function pad2(value: string): string {
  return value.padStart(2, '0');
}

export function normalizeMetaDate(raw: unknown): string | null {
  if (typeof raw === 'number' && Number.isFinite(raw)) {
    const date = new Date(raw);
    if (!Number.isNaN(date.getTime())) return date.toISOString().slice(0, 10);
    return null;
  }
  if (typeof raw !== 'string') return null;
  const value = raw.trim();
  if (!value) return null;
  const match = value.match(/(\d{4})\s*(?:[-/.年])\s*(\d{1,2})\s*(?:[-/.月])\s*(\d{1,2})/);
  if (match) {
    const month = Number(match[2]);
    const day = Number(match[3]);
    if (month < 1 || month > 12 || day < 1 || day > 31) return null;
    return `${match[1]}-${pad2(String(month))}-${pad2(String(day))}`;
  }
  // 只有年月（如参考页「已提交 02 2016」/「2016 年 2 月」）。
  const monthOnly = value.match(/(\d{4})\s*(?:[-/.年])\s*(\d{1,2})\s*月?/);
  if (monthOnly) {
    const month = Number(monthOnly[2]);
    if (month >= 1 && month <= 12) return `${monthOnly[1]}-${pad2(String(month))}`;
  }
  return null;
}

const DOI_RE = /10\.\d{4,9}\/[^\s"'<>]+/i;

function cleanDoi(raw: string): string | null {
  const match = raw.match(DOI_RE);
  if (!match) return null;
  return match[0].replace(/[.,;，。；、)\]}]+$/g, '');
}

export function extractDoi(raw: unknown): string | null {
  if (typeof raw === 'string') return cleanDoi(raw);
  if (Array.isArray(raw)) {
    for (const item of raw) {
      const doi = extractDoi(item);
      if (doi) return doi;
    }
    return null;
  }
  if (!raw || typeof raw !== 'object') return null;
  const record = raw as Record<string, unknown>;
  for (const key of ['doi', 'value', 'identifier', '@id', 'url', 'sameAs', 'name', 'propertyID']) {
    const value = record[key];
    if (key === 'propertyID' || key === 'name') {
      // 仅当另一个字段或值里明确出现 DOI 形态时，由 value/下方字段提取。
      if (typeof value === 'string' && /^doi$/i.test(value.trim())) continue;
    }
    const doi = extractDoi(value);
    if (doi) return doi;
  }
  return null;
}

/* ------------------------------------------------------------------ */
/* JSON-LD                                                              */
/* ------------------------------------------------------------------ */

type JsonRecord = Record<string, unknown>;

function asRecord(value: unknown): JsonRecord | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as JsonRecord)
    : null;
}

function collectJsonObjects(value: unknown, out: JsonRecord[], depth = 0): void {
  if (depth > 12 || out.length >= 400) return;
  if (Array.isArray(value)) {
    for (const item of value) collectJsonObjects(item, out, depth + 1);
    return;
  }
  const record = asRecord(value);
  if (!record) return;
  out.push(record);
  for (const child of Object.values(record)) {
    if (child && typeof child === 'object') collectJsonObjects(child, out, depth + 1);
  }
}

function parseJsonLdDocument(doc: Document): JsonRecord[] {
  const out: JsonRecord[] = [];
  for (const script of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    let raw = (script.textContent ?? '').trim();
    if (!raw) continue;
    raw = raw.replace(/^<!--/, '').replace(/-->$/, '').trim();
    if (!raw) continue;
    try {
      collectJsonObjects(JSON.parse(raw) as unknown, out);
    } catch {
      // 单个损坏的 JSON-LD 块不影响其它块与 meta 回退。
    }
  }
  return out;
}

function nodeTypeNames(node: JsonRecord): string[] {
  const raw = node['@type'] ?? node.type;
  const values = Array.isArray(raw) ? raw : [raw];
  return values
    .filter((value): value is string => typeof value === 'string')
    .map((value) => value.trim().toLowerCase());
}

const TYPE_PRIORITY = [
  'dataset',
  'scholarlyarticle',
  'article',
  'newsarticle',
  'blogposting',
  'techarticle',
  'report',
  'digitaldocument',
];

function priorityOf(node: JsonRecord): number {
  const types = nodeTypeNames(node);
  for (let i = 0; i < TYPE_PRIORITY.length; i += 1) {
    if (types.includes(TYPE_PRIORITY[i]!)) return i;
  }
  return -1;
}

function isDatasetNode(node: JsonRecord): boolean {
  return nodeTypeNames(node).includes('dataset');
}

function entityName(raw: unknown): string | null {
  if (typeof raw === 'string') {
    const value = collapse(raw);
    if (!value || /^https?:\/\//i.test(value) || /^mailto:/i.test(value)) return null;
    return value.slice(0, 80);
  }
  const record = asRecord(raw);
  if (!record) return null;
  const direct = record.name ?? record.legalName ?? record.alternateName ?? record['@value'];
  if (typeof direct === 'string') return entityName(direct);
  const given = typeof record.givenName === 'string' ? record.givenName : '';
  const family = typeof record.familyName === 'string' ? record.familyName : '';
  const combined = collapse(`${given} ${family}`);
  return combined || null;
}

function collectOrganizationNames(value: unknown, out: string[]): void {
  if (Array.isArray(value)) {
    for (const item of value) collectOrganizationNames(item, out);
    return;
  }
  const record = asRecord(value);
  if (!record) {
    const name = entityName(value);
    if (name) out.push(name);
    return;
  }
  const types = nodeTypeNames(record);
  if (types.length === 0 || types.some((t) => /(?:organization|college|corporation|government)/.test(t))) {
    const name = entityName(record);
    if (name) out.push(name);
  } else {
    const name = entityName(record);
    if (name) out.push(name);
  }
}

function collectPeopleAndOrgs(value: unknown, authors: string[], organizations: string[]): void {
  if (Array.isArray(value)) {
    for (const item of value) collectPeopleAndOrgs(item, authors, organizations);
    return;
  }
  if (typeof value === 'string') {
    const name = entityName(value);
    if (name) authors.push(name);
    return;
  }
  const record = asRecord(value);
  if (!record) return;
  const types = nodeTypeNames(record);
  const name = entityName(record);
  if (name) {
    if (types.some((t) => /organization|college|university|laboratory|institute|company|corporation|publisher/.test(t))) {
      organizations.push(name);
    } else {
      authors.push(name);
    }
  }
  if (record.affiliation) collectOrganizationNames(record.affiliation, organizations);
}

function collectKeywordsValue(value: unknown, out: string[]): void {
  if (Array.isArray(value)) {
    for (const item of value) collectKeywordsValue(item, out);
    return;
  }
  if (typeof value === 'string') {
    out.push(...splitKeywordString(value));
    return;
  }
  const record = asRecord(value);
  if (!record) return;
  const name = record.name ?? record.value ?? record.text ?? record['@value'];
  if (typeof name === 'string') out.push(...splitKeywordString(name));
}

function collectDates(node: JsonRecord): {
  publishedAt: string | null;
  submittedAt: string | null;
  modifiedAt: string | null;
} {
  const pick = (keys: string[]): string | null => {
    for (const key of keys) {
      const date = normalizeMetaDate(node[key]);
      if (date) return date;
    }
    return null;
  };
  return {
    publishedAt: pick(['datePublished', 'dateCreated', 'uploadDate', 'dateAccepted', 'dateAvailable']),
    submittedAt: pick(['dateSubmitted', 'dateReceived']),
    modifiedAt: pick(['dateModified', 'dateUpdated']),
  };
}

function citationTextFromValue(value: unknown): string | null {
  if (typeof value === 'string') {
    const text = collapse(value);
    return text.length >= 8 ? text.slice(0, 1200) : null;
  }
  if (Array.isArray(value)) {
    for (const item of value) {
      const text = citationTextFromValue(item);
      if (text) return text;
    }
    return null;
  }
  const record = asRecord(value);
  if (!record) return null;
  for (const key of ['citation', 'text', 'name', 'headline', 'description']) {
    const text = citationTextFromValue(record[key]);
    if (text) return text;
  }
  return null;
}

/* ------------------------------------------------------------------ */
/* DOM 可见区块                                                         */
/* ------------------------------------------------------------------ */

const KEYWORD_LABEL_RE = /^(关键词|关键字|keywords?|key\s*words?|topics?|tags?|标签|话题)$/i;
const CITATION_LABEL_RE =
  /^(引用此数据集|引用本文|引用此作品|引用|如何引用|cite\s+this(?:\s+(?:dataset|article|item))?|how\s+to\s+cite|citation|citations?)$/i;
const AUTHOR_LABEL_RE = /^(作者信息|作者|authors?|author\s+information)$/i;
const DATE_LABEL_RE =
  /^(已提交|提交日期|提交|发布日期|发布时间|发布|更新日期|最后更新|更新|published|published\s+at|updated|updated\s+at|submitted|modified)$/i;

function labelText(el: Element): string {
  return collapse((el.textContent ?? '').replace(/[：:]\s*$/, '').replace(/\s*[：:]$/, ''));
}

/** 代码高亮 token 的 class / id 前缀：绝不能把 hljs-keyword 等当成关键词容器或关键词。 */
const CODE_TOKEN_PREFIX_RE = /^(?:hljs|language|lang|tok|token|syntax|prism|shiki|chroma|highlight|code)(?:$|[-_])/i;

function elementMarkerTokens(el: Element): string[] {
  return `${el.getAttribute('class') ?? ''} ${el.getAttribute('id') ?? ''}`
    .split(/\s+/)
    .map((token) => token.trim())
    .filter(Boolean);
}

/** 元素自身或祖先是否属于代码块 / 代码高亮 token。 */
function isCodeLikeElement(el: Element): boolean {
  try {
    if (el.closest('pre, code')) return true;
  } catch {
    // 忽略非标准 DOM 的 closest 异常，继续按自身 class/id 判断。
  }
  return elementMarkerTokens(el).some((token) => CODE_TOKEN_PREFIX_RE.test(token));
}

/**
 * 语义关键词区块的完整 class / id token 匹配（不做 `-` 后缀泛匹配，
 * 避免语法高亮 class 或正文类名误命中）。允许常见站点前缀与后缀容器词。
 */
const KEYWORD_CONTAINER_TOKEN_RE =
  /^(?:(?:article|post|entry|news|page|content|meta|item|dataset|paper)[-_])?(?:keywords?|key[-_]?words?|tag[-_]?list|taglist|tags|topics?)(?:[-_](?:list|wrap|wrapper|container|box|cloud|bar|section|block))?$/i;

function isKeywordContainer(el: Element): boolean {
  if (isCodeLikeElement(el)) return false;
  return elementMarkerTokens(el).some(
    (token) => !CODE_TOKEN_PREFIX_RE.test(token) && KEYWORD_CONTAINER_TOKEN_RE.test(token),
  );
}

/** 取区块内排除代码节点后的可见文本，防止关键词区块里夹带的代码被当作标签。 */
function nonCodeText(root: Element): string {
  const clone = root.cloneNode(true) as Element;
  for (const node of Array.from(clone.querySelectorAll('pre, code, script, style'))) {
    node.remove();
  }
  for (const node of Array.from(clone.querySelectorAll('[class], [id]'))) {
    if (isCodeLikeElement(node)) node.remove();
  }
  return clone.textContent ?? '';
}

function collectInlineTokens(root: Element): string[] {
  if (isCodeLikeElement(root)) return [];
  const anchors = Array.from(root.querySelectorAll('a')).filter((a) => !isCodeLikeElement(a));
  if (anchors.length > 0) {
    return anchors.map((a) => cleanKeyword(a.textContent ?? '')).filter(Boolean);
  }
  const listItems = Array.from(root.querySelectorAll('li')).filter((li) => !isCodeLikeElement(li));
  if (listItems.length > 0) {
    return listItems.map((li) => cleanKeyword(li.textContent ?? '')).filter(Boolean);
  }
  const text = collapse(nonCodeText(root));
  if (!text) return [];
  // 关键词胶囊常由 span 组成、中间无标点；按空白或常见分隔符切分。
  const parts = text
    .split(/[,，;；、\n\r|/]+|\s{2,}/)
    .map(cleanKeyword)
    .filter(Boolean);
  if (parts.length > 1) return parts;
  const spans = Array.from(root.querySelectorAll('span, strong, em, li, dd')).filter(
    (node) => !isCodeLikeElement(node) && !node.querySelector('span, strong, em, li, dd'),
  );
  const spanTokens = spans.map((node) => cleanKeyword(node.textContent ?? '')).filter(Boolean);
  if (spanTokens.length > 1) return spanTokens;
  return text.split(/\s+/).map(cleanKeyword).filter(Boolean);
}

function nearbyContent(root: Element): Element | null {
  let sibling = root.nextElementSibling;
  let guard = 0;
  while (sibling && guard < 3) {
    if (collapse(sibling.textContent ?? '')) return sibling;
    sibling = sibling.nextElementSibling;
    guard += 1;
  }
  const parent = root.parentElement;
  if (!parent) return null;
  const parentText = collapse(parent.textContent ?? '');
  const own = collapse(root.textContent ?? '');
  if (parentText !== own && parentText.length <= 500) return parent;
  return null;
}

function extractLabeledBlocks(doc: Document, labelRe: RegExp, maxItems: number): string[] {
  const out: string[] = [];
  const candidates = Array.from(
    doc.querySelectorAll('h1, h2, h3, h4, h5, h6, dt, th, strong, b, label, p, div'),
  );
  let scanned = 0;
  for (const el of candidates) {
    if (out.length >= maxItems || scanned >= 4000) break;
    scanned += 1;
    if (inNoise(el) || isCodeLikeElement(el)) continue;
    const raw = collapse(el.textContent ?? '');
    if (!raw || raw.length > 80) continue;
    // 跳过包含块级子元素的容器，避免把整块正文误当标签。
    if (el.querySelector('p, div, section, article, ul, ol, li, table, blockquote, h1, h2, h3, h4, h5, h6')) {
      continue;
    }
    const inlineMatch = raw.match(/^([^：:]{1,30})[：:]\s*(.+)$/);
    if (inlineMatch && labelRe.test(inlineMatch[1]!.trim())) {
      const content = inlineMatch[2]!.trim();
      if (el.tagName.toLowerCase() === 'meta') continue;
      const tokens = content
        .split(/[,，;；、\n\r]+/)
        .map(cleanKeyword)
        .filter(Boolean);
      out.push(...tokens);
      continue;
    }
    const label = labelText(el);
    if (!labelRe.test(label)) continue;
    const content = nearbyContent(el);
    if (!content) continue;
    if (content.querySelector('article, main, h1')) continue;
    out.push(...collectInlineTokens(content));
  }
  return out;
}

function extractRelTags(doc: Document): string[] {
  const out: string[] = [];
  let scanned = 0;
  for (const anchor of Array.from(doc.querySelectorAll('a[rel~="tag"]'))) {
    if (out.length >= MAX_KEYWORDS || scanned >= 4000) break;
    scanned += 1;
    if (inNoise(anchor) || isCodeLikeElement(anchor)) continue;
    const text = cleanKeyword(anchor.textContent ?? '');
    if (text) out.push(text);
    if (out.length >= MAX_KEYWORDS) break;
  }
  return out;
}

function extractSemanticKeywords(doc: Document, includeRelTags: boolean): string[] {
  const out: string[] = [];
  if (includeRelTags) out.push(...extractRelTags(doc));
  out.push(...extractLabeledBlocks(doc, KEYWORD_LABEL_RE, MAX_KEYWORDS));
  // 关键字 class / id 的语义容器（排除导航/推荐/评论、代码高亮与正文大段容器）。
  let scanned = 0;
  for (const el of Array.from(doc.querySelectorAll('[class], [id]'))) {
    if (out.length >= MAX_KEYWORDS || scanned >= 4000) break;
    scanned += 1;
    if (inNoise(el) || !isKeywordContainer(el)) continue;
    if (el.querySelector('p, article, main, section, h1, h2, h3, blockquote')) continue;
    if (collapse(el.textContent ?? '').length > 600) continue;
    out.push(...collectInlineTokens(el));
  }
  // GitHub 仓库 topics 深色/浅色两套 DOM 都可能出现。
  let githubScanned = 0;
  for (const anchor of Array.from(
    doc.querySelectorAll('a.topic-tag, .topic-tag, a[data-testid="topic-tag"], a[href^="/topics/"]'),
  )) {
    if (out.length >= MAX_KEYWORDS || githubScanned >= 4000) break;
    githubScanned += 1;
    if (inNoise(anchor) || isCodeLikeElement(anchor)) continue;
    if (anchor.closest('nav, header, footer')) continue;
    const text = cleanKeyword(anchor.textContent ?? '');
    if (text) out.push(text);
  }
  return dedupeStrings(out, MAX_KEYWORDS);
}

function extractVisibleCitation(doc: Document): CitationMeta | null {
  const candidates: Array<{ label: string; text: string }> = [];
  const nodes = Array.from(
    doc.querySelectorAll('h1, h2, h3, h4, h5, h6, dt, strong, b, label, p, div, span'),
  );
  let scanned = 0;
  for (const el of nodes) {
    if (scanned >= 4000 || candidates.length >= 6) break;
    scanned += 1;
    if (inNoise(el)) continue;
    const raw = collapse(el.textContent ?? '');
    if (!raw || raw.length > 60) continue;
    if (el.querySelector('p, div, section, article, ul, ol, li, table, blockquote, h1, h2, h3, h4, h5, h6')) {
      continue;
    }
    let label = '';
    let inlineText = '';
    const inlineMatch = raw.match(/^([^：:]{1,30})[：:]\s*(.+)$/);
    if (inlineMatch && CITATION_LABEL_RE.test(inlineMatch[1]!.trim())) {
      label = inlineMatch[1]!.trim();
      inlineText = inlineMatch[2]!.trim();
    } else {
      const plain = labelText(el);
      if (!CITATION_LABEL_RE.test(plain)) continue;
      label = plain;
    }
    let text = inlineText;
    if (!text) {
      const content = nearbyContent(el);
      if (content && !content.querySelector('article, main, h1')) {
        text = collapse(content.textContent ?? '');
      }
    }
    if (text.length < 12 || text.length > 1600) continue;
    candidates.push({ label, text });
  }
  // 引用容器 class/id（如 .citation / .dataset-citation）兜底。
  if (candidates.length === 0) {
    for (const el of Array.from(doc.querySelectorAll('[class], [id]'))) {
      if (inNoise(el)) continue;
      const marker = `${el.getAttribute('class') ?? ''} ${el.getAttribute('id') ?? ''}`;
      if (!/(?:^|[\s_-])(?:citation|citation-text|cite-this|citation-block)(?:$|[\s_-])/i.test(marker)) {
        continue;
      }
      const text = collapse(el.textContent ?? '');
      if (text.length < 12 || text.length > 1600) continue;
      const labelMatch = text.match(/^(引用此数据集|引用本文|引用此作品|引用|cite\s+this[^：:]{0,20})[：:]?\s*/i);
      candidates.push({
        label: labelMatch ? labelMatch[1]!.trim() : '引用',
        text: labelMatch ? text.slice(labelMatch[0].length).trim() : text,
      });
      break;
    }
  }
  const best = candidates.find((item) => extractDoi(item.text) !== null) ?? candidates[0];
  if (!best) return null;
  return { label: best.label, text: best.text };
}

function extractVisibleDates(doc: Document): {
  publishedAt: string | null;
  submittedAt: string | null;
  modifiedAt: string | null;
} {
  const out = {
    publishedAt: null as string | null,
    submittedAt: null as string | null,
    modifiedAt: null as string | null,
  };
  let scanned = 0;
  for (const el of Array.from(doc.querySelectorAll('h1, h2, h3, h4, h5, h6, dt, th, strong, b, label, p, div'))) {
    if (scanned >= 4000) break;
    scanned += 1;
    if (out.publishedAt && out.submittedAt && out.modifiedAt) break;
    if (inNoise(el) || isCodeLikeElement(el)) continue;
    const raw = collapse(el.textContent ?? '');
    if (!raw || raw.length > 80) continue;
    if (el.querySelector('p, div, section, article, ul, ol, li, table, blockquote, h1, h2, h3, h4, h5, h6')) {
      continue;
    }
    let label = '';
    let valueText = '';
    const inlineMatch = raw.match(/^([^：:]{1,20})[：:]\s*(.+)$/);
    if (inlineMatch && DATE_LABEL_RE.test(inlineMatch[1]!.trim())) {
      label = inlineMatch[1]!.trim();
      valueText = inlineMatch[2]!.trim();
    } else {
      const plain = labelText(el);
      if (!DATE_LABEL_RE.test(plain)) continue;
      label = plain;
      const content = nearbyContent(el);
      if (content) valueText = collapse(content.textContent ?? '').slice(0, 80);
    }
    const date = normalizeMetaDate(valueText);
    if (!date) continue;
    const key = label.toLowerCase();
    if (/提交|submitted/.test(key)) {
      if (!out.submittedAt) out.submittedAt = date;
    } else if (/更新|updated|modified/.test(key)) {
      if (!out.modifiedAt) out.modifiedAt = date;
    } else if (!out.publishedAt) {
      out.publishedAt = date;
    }
  }
  return out;
}

function extractVisibleAuthors(doc: Document): { authors: string[]; organizations: string[] } {
  const authors: string[] = [];
  const organizations: string[] = [];
  let scanned = 0;
  for (const el of Array.from(doc.querySelectorAll('h1, h2, h3, h4, h5, h6, dt, strong, b, label, p, div'))) {
    if (scanned >= 4000) break;
    scanned += 1;
    if (inNoise(el) || isCodeLikeElement(el)) continue;
    const raw = collapse(el.textContent ?? '');
    if (!raw || raw.length > 40) continue;
    if (el.querySelector('p, div, section, article, ul, ol, li, table, blockquote')) continue;
    if (!AUTHOR_LABEL_RE.test(labelText(el))) continue;
    // 作者信息通常由多个相邻段落给出（每个作者一行），收集同一层级的后续兄弟块。
    const chunks: string[] = [];
    const first = nearbyContent(el);
    if (first) chunks.push(collapse(first.textContent ?? ''));
    let sibling = el.nextElementSibling;
    let guard = 0;
    while (sibling && guard < 8 && chunks.length < 8) {
      const tag = sibling.tagName.toLowerCase();
      if (/^(h[1-6]|section|article|main|aside|footer|nav)$/.test(tag)) break;
      const text = collapse(sibling.textContent ?? '');
      if (text && text.length <= 200 && !chunks.includes(text)) chunks.push(text);
      sibling = sibling.nextElementSibling;
      guard += 1;
    }
    for (const chunk of chunks) {
      const lines = chunk
        .split(/\n+|[;；]|\s{2,}/)
        .map(collapse)
        .filter(Boolean);
      for (const line of lines) {
        const parts = line.split(/[，,]/).map(collapse).filter(Boolean);
        if (parts[0]) authors.push(parts[0].slice(0, 60));
        for (const org of parts.slice(1)) {
          if (org && org.length <= 60) organizations.push(org);
        }
      }
    }
  }
  return { authors, organizations };
}

/* ------------------------------------------------------------------ */
/* 主入口                                                               */
/* ------------------------------------------------------------------ */

function buildCitation(input: {
  primaryIsDataset: boolean;
  domainCitation: string | null;
  visible: CitationMeta | null;
  doi: string | null;
  authors: string[];
  title: string;
  publisher: string | null;
  site: string | null;
  publishedAt: string | null;
}): CitationMeta | null {
  const defaultLabel = input.primaryIsDataset ? '引用此数据集' : '引用本文';
  if (input.visible) {
    return {
      label: input.visible.label || defaultLabel,
      text: input.visible.text,
    };
  }
  if (input.domainCitation) {
    return { label: defaultLabel, text: input.domainCitation };
  }
  if (!input.doi) return null;
  const parts: string[] = [];
  if (input.authors.length > 0) parts.push(`${input.authors.slice(0, 6).join('、')}.`);
  const year = input.publishedAt?.slice(0, 4) ?? '';
  if (year) parts.push(`${year}.`);
  if (input.title.trim()) parts.push(`“${input.title.trim()}”.`);
  const venue = input.publisher || input.site;
  if (venue) parts.push(`${venue}.`);
  parts.push(`DOI：${input.doi}.`);
  return { label: defaultLabel, text: parts.join(' ') };
}

export function extractArticleMeta(doc: Document, options: ArticleMetaOptions = {}): ArticleMeta {
  const meta = emptyArticleMeta();
  const jsonNodes = parseJsonLdDocument(doc);
  const matched = jsonNodes
    .map((node, index) => ({ node, index, priority: priorityOf(node) }))
    .filter((entry) => entry.priority >= 0)
    .sort((a, b) => a.priority - b.priority || a.index - b.index)
    .map((entry) => entry.node);

  const authors: string[] = [];
  const organizations: string[] = [];
  const keywords: string[] = [];
  let publishedAt: string | null = null;
  let submittedAt: string | null = null;
  let modifiedAt: string | null = null;
  let doi: string | null = null;
  let domainCitation: string | null = null;
  let ldTitle = '';
  let publisher: string | null = null;

  const extractKeywords = options.includeKeywords !== false;
  const extractCitation = options.includeCitation !== false;
  for (let i = 0; i < matched.length; i += 1) {
    const node = matched[i]!;
    if (i === 0) {
      const titleValue = node.headline ?? node.name ?? node.title;
      if (typeof titleValue === 'string') ldTitle = collapse(titleValue);
    }
    collectPeopleAndOrgs(node.author, authors, organizations);
    collectPeopleAndOrgs(node.creator, authors, organizations);
    collectPeopleAndOrgs(node.contributor, authors, organizations);
    collectOrganizationNames(node.affiliation, organizations);
    collectOrganizationNames(node.publisher, organizations);
    collectOrganizationNames(node.sourceOrganization, organizations);
    collectOrganizationNames(node.provider, organizations);
    collectOrganizationNames(node.workspace, organizations);
    if (!publisher) {
      const pub = entityName(node.publisher) ?? entityName(node.sourceOrganization) ?? entityName(node.provider);
      if (pub) publisher = pub;
    }
    if (extractKeywords) {
      collectKeywordsValue(node.keywords, keywords);
      collectKeywordsValue(node.keyword, keywords);
    }
    const dates = collectDates(node);
    if (!publishedAt) publishedAt = dates.publishedAt;
    if (!submittedAt) submittedAt = dates.submittedAt;
    if (!modifiedAt) modifiedAt = dates.modifiedAt;
    if (!doi) {
      for (const key of ['doi', 'identifier', 'sameAs', 'url']) {
        const found = extractDoi(node[key]);
        if (found) {
          doi = found;
          break;
        }
      }
    }
    if (extractCitation && !domainCitation) {
      domainCitation = citationTextFromValue(node.citation);
    }
    if (extractCitation && !domainCitation && Array.isArray(node.citation)) {
      for (const item of node.citation) {
        const doiInCitation = extractDoi(item);
        if (doiInCitation && !doi) doi = doiInCitation;
      }
    }
  }

  const primaryIsDataset = matched.some((node) => isDatasetNode(node));

  // meta 标签：keywords / article:tag / author / dates / citation_* / DOI
  const metaAuthors: string[] = [];
  const metaKeywords: string[] = [];
  for (const el of Array.from(doc.querySelectorAll('meta'))) {
    const key = (
      el.getAttribute('name') ||
      el.getAttribute('property') ||
      el.getAttribute('itemprop') ||
      ''
    )
      .trim()
      .toLowerCase();
    const content = (el.getAttribute('content') ?? '').trim();
    if (!key || !content) continue;
    if (extractKeywords && (key === 'keywords' || key === 'news_keywords' || key === 'citation_keywords')) {
      metaKeywords.push(...splitKeywordString(content));
    } else if (extractKeywords && (key === 'article:tag' || key === 'og:article:tag' || key === 'citation_keyword')) {
      const tag = cleanKeyword(content);
      if (tag) metaKeywords.push(tag);
    } else if (key === 'author' || key === 'article:author' || key === 'og:article:author' || key === 'citation_author') {
      if (!/^https?:\/\//i.test(content)) {
        const name = entityName(content);
        if (name) metaAuthors.push(name);
      }
    } else if (key === 'citation_doi' || key === 'dc.identifier' || key === 'dcterms.identifier') {
      const found = extractDoi(content);
      if (found && !doi) doi = found;
    } else if (
      key === 'article:published_time' ||
      key === 'og:article:published_time' ||
      key === 'citation_publication_date' ||
      key === 'citation_date' ||
      key === 'datepublished' ||
      key === 'date'
    ) {
      const date = normalizeMetaDate(content);
      if (date && !publishedAt) publishedAt = date;
    } else if (key === 'article:modified_time' || key === 'og:article:updated_time' || key === 'datemodified') {
      const date = normalizeMetaDate(content);
      if (date && !modifiedAt) modifiedAt = date;
    } else if (key === 'citation_submitted_date') {
      const date = normalizeMetaDate(content);
      if (date && !submittedAt) submittedAt = date;
    }
  }

  const visibleAuthors = extractVisibleAuthors(doc);
  const visibleDates = extractVisibleDates(doc);
  if (!publishedAt && visibleDates.publishedAt) publishedAt = visibleDates.publishedAt;
  if (!submittedAt && visibleDates.submittedAt) submittedAt = visibleDates.submittedAt;
  if (!modifiedAt && visibleDates.modifiedAt) modifiedAt = visibleDates.modifiedAt;
  const semanticKeywords = extractKeywords
    ? extractSemanticKeywords(doc, options.includeRelTags !== false)
    : [];
  const visibleCitation = extractCitation ? extractVisibleCitation(doc) : null;
  if (visibleCitation) {
    const found = extractDoi(visibleCitation.text);
    if (found && !doi) doi = found;
  }
  if (doi) meta.doi = doi;

  let authorList = [
    ...authors,
    ...metaAuthors,
    ...visibleAuthors.authors,
  ];
  if (options.author) {
    const explicit = collapse(options.author);
    if (explicit) {
      // 站点给的完整作者（如公众号「张三 · 测试公众号」）优先，去掉被它包含的短名。
      authorList = authorList.filter(
        (item) => item !== explicit && !explicit.includes(item),
      );
      authorList.unshift(explicit);
    }
  }
  const mergedAuthors = dedupeAuthorNames(authorList, MAX_AUTHORS);
  const mergedOrgs = dedupeStrings([...organizations, ...visibleAuthors.organizations], MAX_ORGS);
  const mergedKeywords = dedupeStrings([...keywords, ...metaKeywords, ...semanticKeywords], MAX_KEYWORDS);

  const title = ldTitle || options.title || doc.title || '';
  const site =
    options.site ||
    (() => {
      try {
        return new URL(doc.baseURI || 'https://example.invalid').hostname;
      } catch {
        return '';
      }
    })();

  meta.authors = mergedAuthors;
  meta.organizations = mergedOrgs;
  meta.columnName = options.columnName ? collapse(options.columnName).slice(0, 80) || null : null;
  meta.keywords = mergedKeywords;
  // 适配器已解析出的发布日期优先：DOM 其它区域/脚本里的日期不能覆盖它。
  meta.publishedAt =
    (options.publishedAt ? publishableDate(options.publishedAt) ?? options.publishedAt : null) ??
    publishableDate(publishedAt) ??
    null;
  meta.submittedAt = submittedAt;
  meta.modifiedAt = modifiedAt;
  meta.citation = extractCitation
    ? buildCitation({
        primaryIsDataset,
        domainCitation,
        visible: visibleCitation,
        doi,
        authors: mergedAuthors,
        title,
        publisher,
        site,
        publishedAt: meta.publishedAt,
      })
    : null;

  meta.topics = dedupeStrings(
    [
      ...(options.topics ?? []),
      ...extractSiteTopics(doc, options.topicSelectors, options.topicSource),
    ],
    MAX_TOPICS,
  );
  return meta;
}

function publishableDate(value: string | null): string | null {
  return value ? normalizeMetaDate(value) ?? value : null;
}

function extractSiteTopics(
  doc: Document,
  selectors: string[] | undefined,
  source: SiteTopicSource | undefined,
): string[] {
  if (source) {
    try {
      const values = source(doc);
      return values.map(cleanKeyword).filter(Boolean).slice(0, MAX_TOPICS);
    } catch {
      return [];
    }
  }
  if (!selectors || selectors.length === 0) return [];
  const out: string[] = [];
  for (const selector of selectors) {
    let nodes: Element[] = [];
    try {
      nodes = Array.from(doc.querySelectorAll(selector));
    } catch {
      continue;
    }
    for (const node of nodes) {
      if (inNoise(node)) continue;
      const text = collapse(node.textContent ?? '');
      if (!text || text.length > 80) continue;
      const tag = cleanKeyword(text);
      if (tag) out.push(tag);
      if (out.length >= MAX_TOPICS) return out;
    }
  }
  return out;
}

/** 合并 Defuddle 抽出的作者 / 日期到已有元数据（保留 JSON-LD / meta 的丰富字段）。 */
export function mergeArticleMeta(meta: ArticleMeta, patch: {
  author?: string | null;
  publishedAt?: string | null;
}): ArticleMeta {
  const next: ArticleMeta = {
    ...meta,
    authors: [...meta.authors],
    organizations: [...meta.organizations],
    keywords: [...meta.keywords],
    topics: [...meta.topics],
  };
  if (patch.author) {
    const author = collapse(patch.author);
    if (author && !next.authors.some((item) => item.toLowerCase() === author.toLowerCase())) {
      if (next.authors.length === 0) next.authors = [author];
    }
  }
  if (!next.publishedAt && patch.publishedAt) {
    next.publishedAt = normalizeMetaDate(patch.publishedAt) ?? patch.publishedAt;
  }
  return next;
}
