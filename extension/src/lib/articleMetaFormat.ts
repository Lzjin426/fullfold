/**
 * 元数据的 Markdown 落盘与快照注入（v0.1.9）。
 *
 * Markdown 契约（纯文本可读、可搜索、可导出、可复制给 Agent）：
 * - 标题下方轻元信息行：`*作者：… · 机构：… · 发布：… · 更新：…*`
 * - 文末「来源信息」区：`## 来源信息` + `**关键词：** a · b` + 引用块 `> **引用此数据集**`
 * - 社媒 / 文章站文末话题行：`#话题1 #话题2`
 *
 * 快照注入只补结构与中性色样式，不改写网站原文，也不引入任何脚本或事件属性。
 */
import type { ArticleMeta, CitationMeta } from './articleMeta';

export interface ApplyArticleMetaOptions {
  /** 元信息行位置：正文标题下（默认）/ 正文开头 / 正文末尾 / 不写。 */
  metaPosition?: 'after-heading' | 'prepend' | 'append' | 'none';
  includeMeta?: boolean;
  includeKeywords?: boolean;
  includeCitation?: boolean;
  includeTags?: boolean;
}

export interface SnapshotEnhanceOptions {
  /** 是否把元信息行也注入快照（社媒快照头部已有作者/日期时关闭）。 */
  includeMeta?: boolean;
  includeKeywords?: boolean;
  includeCitation?: boolean;
  includeTags?: boolean;
  /** 已有平台标签区（如小红书 .note-tags）时不重复追加话题胶囊。 */
  existingTagSelector?: string;
}

function collapse(value: string): string {
  return value.replace(/\s+/g, ' ').trim();
}

/** 元数据写进 Markdown 前转义行内特殊字符，避免变成可执行 HTML、链接或强调语法。 */
export function escapeMarkdownText(raw: string): string {
  return collapse(raw).replace(/([\\`*_\[\]<>#|~])/g, '\\$1');
}

/** 从最终 Markdown 还原被转义的元数据纯文本（快照注入与阅读器显示前使用）。 */
export function unescapeMarkdownText(raw: string): string {
  return raw.replace(/\\([\\`*_\[\]<>#|~])/g, '$1');
}

export function normalizeTopicTag(raw: string): string {
  return collapse(raw).replace(/^#+/, '').replace(/[.,;，。；、]+$/g, '').trim().slice(0, 60);
}

export function normalizeTopicList(topics: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of topics) {
    const tag = normalizeTopicTag(raw);
    if (!tag) continue;
    const key = tag.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(tag);
  }
  return out;
}

function metaLineSegments(meta: ArticleMeta): Array<{ label: string; value: string }> {
  const segments: Array<{ label: string; value: string }> = [];
  const authors = meta.authors.map(collapse).filter(Boolean);
  const orgs = meta.organizations.map(collapse).filter(Boolean);
  const columnName = meta.columnName ? collapse(meta.columnName) : '';
  if (authors.length > 0) segments.push({ label: '作者', value: authors.join('、') });
  if (columnName) segments.push({ label: '专栏', value: columnName });
  if (orgs.length > 0) segments.push({ label: '机构', value: orgs.join('、') });
  if (meta.submittedAt) segments.push({ label: '提交', value: meta.submittedAt });
  if (meta.publishedAt && meta.publishedAt !== meta.submittedAt) {
    segments.push({ label: '发布', value: meta.publishedAt });
  }
  if (
    meta.modifiedAt &&
    meta.modifiedAt !== meta.publishedAt &&
    meta.modifiedAt !== meta.submittedAt
  ) {
    segments.push({ label: '更新', value: meta.modifiedAt });
  }
  return segments;
}

export function formatMetaLine(meta: ArticleMeta): string {
  const segments = metaLineSegments(meta);
  if (segments.length === 0) return '';
  return `*${segments
    .map((segment) => `${segment.label}：${escapeMarkdownText(segment.value)}`)
    .join(' · ')}*`;
}

function metaPlainLine(meta: ArticleMeta): string {
  return metaLineSegments(meta)
    .map((segment) => `${segment.label}：${segment.value}`)
    .join(' · ');
}

export function formatKeywordsLine(keywords: readonly string[]): string {
  const items: string[] = [];
  const seen = new Set<string>();
  for (const raw of keywords) {
    const keyword = collapse(raw.replace(/\s*·\s*/g, '·')).slice(0, 60);
    if (!keyword) continue;
    const key = keyword.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    items.push(escapeMarkdownText(keyword));
  }
  if (items.length === 0) return '';
  return `**关键词：** ${items.join(' · ')}`;
}

export function formatCitationBlock(citation: CitationMeta): string {
  const labelRaw = collapse(citation.label).slice(0, 40) || '引用';
  const textRaw = collapse(citation.text).slice(0, 1600);
  if (!textRaw) return '';
  const label = escapeMarkdownText(labelRaw.replace(/[*`_\[\]<>#\\]/g, ''));
  const text = escapeMarkdownText(textRaw);
  return `> **${label}**\n>\n> ${text}`;
}

export function formatTopicLine(topics: readonly string[]): string {
  const tags = normalizeTopicList(topics);
  if (tags.length === 0) return '';
  return tags.map((tag) => `#${escapeMarkdownText(tag)}`).join(' ');
}

function insertMetaLine(
  markdown: string,
  line: string,
  position: NonNullable<ApplyArticleMetaOptions['metaPosition']>,
): string {
  if (!line || !markdown.trim()) return line;
  if (markdown.includes(line)) return markdown;
  const trimmed = markdown.trim();
  if (position === 'prepend') return `${line}\n\n${trimmed}`;
  if (position === 'append') return `${trimmed}\n\n${line}`;
  // after-heading：标题下轻元信息行（Defuddle 会把 h1 降为 h2 保留在开头）。
  const lines = trimmed.split('\n');
  const first = lines[0]?.trim() ?? '';
  if (/^#{1,6}\s+/.test(first)) {
    const rest = lines.slice(1).join('\n').trim();
    return rest ? `${lines[0]}\n\n${line}\n\n${rest}` : `${lines[0]}\n\n${line}`;
  }
  return `${line}\n\n${trimmed}`;
}

function hasTrailingTagLine(markdown: string): boolean {
  const lines = markdown
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
  const last = lines[lines.length - 1] ?? '';
  if (!last || !last.includes('#')) return false;
  return last
    .split(/\s+/)
    .every((token) => token.startsWith('#') && token.length > 1);
}

export function appendSourceInfoSection(
  markdown: string,
  meta: Pick<ArticleMeta, 'keywords' | 'citation'>,
): string {
  const keywordLine = formatKeywordsLine(meta.keywords);
  const citationBlock = meta.citation ? formatCitationBlock(meta.citation) : '';
  if (!keywordLine && !citationBlock) return markdown;
  if (/^##\s+来源信息\s*$/m.test(markdown)) return markdown;
  const parts = ['## 来源信息'];
  if (keywordLine) parts.push(keywordLine);
  if (citationBlock) parts.push(citationBlock);
  return `${markdown.trimEnd()}\n\n${parts.join('\n\n')}`.trim();
}

function metaPlainLines(meta: ArticleMeta, includeTags: boolean): string[] {
  const out: string[] = [];
  const metaLine = metaPlainLine(meta);
  if (metaLine) out.push(metaLine);
  const keywords = meta.keywords.map(collapse).filter(Boolean);
  if (keywords.length > 0) out.push(`关键词：${keywords.join(' · ')}`);
  if (meta.citation) {
    const text = collapse(meta.citation.text);
    if (text) out.push(`${collapse(meta.citation.label)}：${text}`);
  }
  if (includeTags) {
    const tags = normalizeTopicList(meta.topics);
    if (tags.length > 0) out.push(tags.map((tag) => `#${tag}`).join(' '));
  }
  return out;
}

/** 把元数据写进文章 Markdown 与纯文本；只改正文，不碰侧栏标签与条目字段。 */
export function applyArticleMeta(
  article: { markdown: string; text: string },
  meta: ArticleMeta,
  options: ApplyArticleMetaOptions = {},
): void {
  const opts = {
    metaPosition: 'after-heading' as const,
    includeMeta: true,
    includeKeywords: true,
    includeCitation: true,
    includeTags: true,
    ...options,
  };
  let markdown = article.markdown;
  if (opts.includeMeta && opts.metaPosition !== 'none') {
    const line = formatMetaLine(meta);
    if (line) markdown = insertMetaLine(markdown, line, opts.metaPosition);
  }
  if (opts.includeKeywords || opts.includeCitation) {
    markdown = appendSourceInfoSection(markdown, {
      keywords: opts.includeKeywords ? meta.keywords : [],
      citation: opts.includeCitation ? meta.citation : null,
    });
  }
  if (opts.includeTags) {
    const tagLine = formatTopicLine(meta.topics);
    if (tagLine && !hasTrailingTagLine(markdown)) {
      markdown = `${markdown.trimEnd()}\n\n${tagLine}`.trim();
    }
  }
  article.markdown = markdown;

  const plainParts = metaPlainLines(
    {
      ...meta,
      keywords: opts.includeKeywords ? meta.keywords : [],
      citation: opts.includeCitation ? meta.citation : null,
      topics: opts.includeTags ? meta.topics : [],
    },
    opts.includeTags,
  );
  if (plainParts.length > 0) {
    const base = article.text.trim();
    const suffix = plainParts.join('\n');
    if (!base.includes(suffix)) {
      article.text = base ? `${base}\n${suffix}` : suffix;
    }
  }
}

/* ------------------------------------------------------------------ */
/* 从最终 Markdown 解析出快照要展示的结构                                */
/* ------------------------------------------------------------------ */

interface ParsedMarkdownMeta {
  metaLine: string;
  keywords: string[];
  citation: { label: string; text: string } | null;
  tags: string[];
}

const META_SEGMENT_LABEL_RE = /^(?:作者|专栏|机构|提交|发布|更新)[：:]/;

export function parseMetaLineText(line: string): string | null {
  const trimmed = line.trim();
  const inner = trimmed.startsWith('*') && trimmed.endsWith('*') && !trimmed.startsWith('**')
    ? trimmed.slice(1, -1).trim()
    : trimmed;
  if (!inner) return null;
  const segments = inner.split(' · ').map((part) => part.trim()).filter(Boolean);
  if (segments.length === 0) return null;
  if (!META_SEGMENT_LABEL_RE.test(segments[0]!)) return null;
  // 允许值内自带 ` · `（如公众号「作者 · 公众号」），只要求至少一个已知标签开头。
  return unescapeMarkdownText(inner);
}

function parseKeywordsFromMarkdown(markdown: string): string[] {
  for (const raw of markdown.split('\n')) {
    const line = raw.trim();
    const match =
      line.match(/^\*\*(?:关键词|Keywords?)[：:]\*\*\s*(.+)$/i) ??
      line.match(/^(?:关键词|Keywords?)[：:]\s*(.+)$/i);
    if (!match) continue;
    return match[1]!
      .split(/\s+·\s+/)
      .map((item) => unescapeMarkdownText(collapse(item)))
      .filter(Boolean);
  }
  return [];
}

function parseCitationFromMarkdown(markdown: string): { label: string; text: string } | null {
  const lines = markdown.split('\n');
  for (let i = 0; i < lines.length; i += 1) {
    const first = lines[i]?.trim() ?? '';
    if (!first.startsWith('>')) continue;
    const labelMatch = first.match(/^>\s*\*\*([^*]+)\*\*\s*$/);
    if (!labelMatch) continue;
    const label = unescapeMarkdownText(labelMatch[1]!.trim());
    if (!/^(?:引用|cite|citation)/i.test(label)) continue;
    const body: string[] = [];
    let j = i + 1;
    for (; j < lines.length; j += 1) {
      const line = lines[j]!.trim();
      if (!line.startsWith('>')) break;
      const content = line.replace(/^>\s?/, '').trim();
      if (content) body.push(content);
    }
    if (body.length > 0) return { label, text: body.map(unescapeMarkdownText).join(' ') };
    i = j - 1;
  }
  return null;
}

function parseTrailingTagsFromMarkdown(markdown: string): string[] {
  const lines = markdown
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean);
  const last = lines[lines.length - 1];
  if (!last) return [];
  const tokens = last.split(/\s+/);
  if (tokens.length === 0 || !tokens.every((token) => token.startsWith('#') && token.length > 1)) {
    return [];
  }
  return tokens.map((token) => unescapeMarkdownText(token.slice(1)));
}

function parseMarkdownMeta(markdown: string): ParsedMarkdownMeta {
  let metaLine = '';
  for (const raw of markdown.split('\n')) {
    const parsed = parseMetaLineText(raw);
    if (parsed) {
      metaLine = parsed;
      break;
    }
  }
  return {
    metaLine,
    keywords: parseKeywordsFromMarkdown(markdown),
    citation: parseCitationFromMarkdown(markdown),
    tags: parseTrailingTagsFromMarkdown(markdown),
  };
}

/* ------------------------------------------------------------------ */
/* 快照注入                                                             */
/* ------------------------------------------------------------------ */

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/** 中性色微胶囊 / 引用块样式：只用灰度与透明度，自动兼容浅深色快照。 */
export const SOURCE_INFO_CSS = `
.fullfold-source-info{max-width:720px;margin:28px auto 48px;padding:16px 20px 0;border-top:1px solid rgba(127,127,127,.18);font-size:13px;line-height:1.65;color:inherit;opacity:.92}
.fullfold-meta-line{margin:0 0 10px;font-size:12.5px;color:rgba(127,127,127,.95);line-height:1.6}
.fullfold-keywords{display:flex;flex-wrap:wrap;align-items:center;gap:6px;margin:8px 0 0}
.fullfold-keyword{display:inline-block;padding:2px 10px;border-radius:999px;border:1px solid rgba(127,127,127,.2);background:rgba(127,127,127,.08);font-size:12.5px;line-height:1.6}
.fullfold-citation{position:relative;margin:12px 0 0;padding:12px 14px;border-radius:12px;border:1px solid rgba(127,127,127,.16);background:rgba(127,127,127,.07);line-height:1.65}
.fullfold-citation__label{display:block;margin:0 0 4px;font-size:12px;font-weight:600;color:rgba(127,127,127,.95)}
.fullfold-citation__text{margin:0;font-size:13px;line-height:1.65}
.fullfold-tag-pills{display:flex;flex-wrap:wrap;gap:6px;margin:16px 0 0}
.fullfold-tag{display:inline-block;padding:2px 10px;border-radius:999px;border:1px solid rgba(127,127,127,.18);background:rgba(127,127,127,.07);font-size:12.5px;line-height:1.6;color:rgba(110,118,129,.95)}
.fullfold-snapshot .note-tags .tag{display:inline-block;padding:2px 10px;border-radius:999px;border:1px solid rgba(127,127,127,.18);background:rgba(127,127,127,.07);font-size:12.5px;line-height:1.6;text-decoration:none}
`;

function buildSourceInfoHtml(parsed: ParsedMarkdownMeta, options: SnapshotEnhanceOptions): string {
  const includeMeta = options.includeMeta !== false;
  const includeKeywords = options.includeKeywords !== false;
  const includeCitation = options.includeCitation !== false;
  const includeTags = options.includeTags !== false;
  const parts: string[] = [];
  if (includeMeta && parsed.metaLine) {
    parts.push(`<p class="fullfold-meta-line">${escapeHtml(parsed.metaLine)}</p>`);
  }
  if (includeKeywords && parsed.keywords.length > 0) {
    const pills = parsed.keywords
      .map((keyword) => `<span class="fullfold-keyword">${escapeHtml(keyword)}</span>`)
      .join('');
    parts.push(`<div class="fullfold-keywords" role="list">${pills}</div>`);
  }
  if (includeCitation && parsed.citation) {
    const text = parsed.citation.text
      .split(/\n+/)
      .map((line) => escapeHtml(line))
      .join('<br>');
    parts.push(
      `<blockquote class="fullfold-citation"><span class="fullfold-citation__label">${escapeHtml(
        parsed.citation.label,
      )}</span><p class="fullfold-citation__text">${text}</p></blockquote>`,
    );
  }
  if (includeTags && parsed.tags.length > 0) {
    const pills = parsed.tags
      .map((tag) => `<span class="fullfold-tag">#${escapeHtml(tag)}</span>`)
      .join('');
    parts.push(`<div class="fullfold-tag-pills" data-fullfold-tag-pills="1">${pills}</div>`);
  }
  if (parts.length === 0) return '';
  return `<section class="fullfold-source-info" data-fullfold-source-info="1">${parts.join('')}</section>`;
}

function injectStyle(html: string): string {
  const style = `<style data-fullfold-source-info="1">${SOURCE_INFO_CSS}</style>`;
  const headMatch = /<\/head>/i.exec(html);
  if (headMatch && headMatch.index !== undefined) {
    return `${html.slice(0, headMatch.index)}${style}${html.slice(headMatch.index)}`;
  }
  const bodyMatch = /<body\b/i.exec(html);
  if (bodyMatch && bodyMatch.index !== undefined) {
    return `${html.slice(0, bodyMatch.index)}${style}${html.slice(bodyMatch.index)}`;
  }
  return `${style}${html}`;
}

function injectBeforeBodyEnd(html: string, fragment: string): string {
  // 直接在原串上用大小写不敏感正则定位最后一个 </body>，避免 toLowerCase 改变
  // Unicode 字符长度（如 İ）导致索引切位错乱。
  const re = /<\/body\s*>/gi;
  let index = -1;
  let match: RegExpExecArray | null = null;
  while ((match = re.exec(html)) !== null) index = match.index;
  if (index >= 0) return `${html.slice(0, index)}${fragment}${html.slice(index)}`;
  return `${html}${fragment}`;
}

function decodeBasicHtmlEntities(value: string): string {
  return value
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#39;/g, "'");
}

function visibleHtmlText(html: string): string {
  return decodeBasicHtmlEntities(
    html
      .replace(/<head\b[\s\S]*?<\/head>/gi, ' ')
      .replace(/<script\b[\s\S]*?<\/script>/gi, ' ')
      .replace(/<style\b[\s\S]*?<\/style>/gi, ' ')
      .replace(/<!--[\s\S]*?-->/g, ' ')
      .replace(/<[^>]*>/g, ' '),
  )
    .replace(/\s+/g, ' ')
    .trim();
}

function keywordAlreadyVisible(keyword: string, text: string): boolean {
  return text.toLowerCase().includes(keyword.toLowerCase());
}

function citationAlreadyVisible(citation: { label: string; text: string }, text: string): boolean {
  const lower = text.toLowerCase();
  const doi = citation.text.match(/10\.\d{4,9}\/[^\s"'<>]+/i)?.[0]?.replace(/[.,;，。；、)\]}]+$/g, '');
  if (doi && lower.includes(doi.toLowerCase())) return true;
  const snippet = collapse(citation.text).slice(0, 40);
  return snippet.length >= 12 && lower.includes(snippet.toLowerCase());
}

/** 按最终 Markdown 给快照补齐来源信息 / 话题微胶囊与中性样式。 */
export function enhanceSnapshotHtml(
  html: string,
  markdown: string,
  options: SnapshotEnhanceOptions = {},
): string {
  if (!html || !html.trim()) return html;
  if (/data-fullfold-source-info="1"/.test(html)) return html;
  const parsed = parseMarkdownMeta(markdown);
  const hasExistingTags = Boolean(
    options.existingTagSelector &&
      parsed.tags.length > 0 &&
      parsed.tags.every((tag) => html.includes(`#${tag}`)) &&
      html.includes(options.existingTagSelector),
  );
  const visibleText = visibleHtmlText(html);
  const includeKeywords = options.includeKeywords !== false;
  const includeCitation = options.includeCitation !== false;
  const skipCitation =
    includeCitation && parsed.citation !== null && citationAlreadyVisible(parsed.citation, visibleText);
  const tagsAlreadyVisible =
    parsed.tags.length > 0 && parsed.tags.every((tag) => visibleText.includes(`#${tag}`));
  const effective: ParsedMarkdownMeta = {
    metaLine: parsed.metaLine,
    // 原文已可见的关键词不重复追加，只补 Markdown 中尚未出现的关键词。
    keywords: includeKeywords
      ? parsed.keywords.filter((keyword) => !keywordAlreadyVisible(keyword, visibleText))
      : [],
    citation: includeCitation && !skipCitation ? parsed.citation : null,
    tags:
      options.includeTags !== false && !hasExistingTags && !tagsAlreadyVisible ? parsed.tags : [],
  };
  const section = buildSourceInfoHtml(effective, options);
  if (!section && !hasExistingTags) return html;
  let out = injectStyle(html);
  if (section) out = injectBeforeBodyEnd(out, section);
  return out;
}
