/**
 * GitHub README / Issue 正文的 DOM → Markdown 转换：
 * 保留标题层级、列表、引用、表格、图片与**带语言的代码块**（GitHub 现网用
 * `highlight-source-*` / `language-*` / `pre[lang]` 多种形态标记语言），
 * 剔除锚点链接、复制按钮、行号与图标等界面噪音。
 */
import { githubRepoFromUrl } from './githubUrl';

export interface GithubMarkdownResult {
  markdown: string;
  html: string;
  images: string[];
}

const SKIP_SELECTOR =
  '.anchor, .zeroclipboard-container, clipboard-copy, button, svg, script, style, noscript, .octicon, .clipboard-copy, [hidden], .AnimatedImagePlayer, [data-target="animated-image.player"], [data-target="animated-image.replacedImage"], [data-target="animated-image.openButton"]';

const BLOCK_TAGS = new Set([
  'p',
  'div',
  'section',
  'article',
  'details',
  'summary',
  'ul',
  'ol',
  'blockquote',
  'pre',
  'table',
  'figure',
  'hr',
  'dl',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  // GitHub 新 Markdown 渲染在表格外包一层自定义元素（<markdown-accessiblity-table>），
  // 旧评论外壳也会用 <task-lists>; 不按块容器处理会把整张表压平成一行。
  'markdown-accessiblity-table',
  'task-lists',
]);

/** 未知自定义元素里若包着块级内容，也必须按块容器递归渲染（否则表格会被 inline 压平）。 */
function containsBlockElement(el: Element): boolean {
  for (const child of Array.from(el.children)) {
    const tag = child.tagName.toLowerCase();
    if (BLOCK_TAGS.has(tag) || tag === 'li' || tag === 'summary') return true;
    if (containsBlockElement(child)) return true;
  }
  return false;
}

function resolveLinkUrl(raw: string | null | undefined, base: string): string | null {
  const value = (raw ?? '').trim();
  if (!value || value.startsWith('#') || /^(javascript|data|blob):/i.test(value)) return null;
  try {
    const url = new URL(value, base);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    return url.href;
  } catch {
    return null;
  }
}

/** README 相对图片按仓库 raw 地址补全，避免离线或桌面端拿不到相对路径。 */
export function resolveGithubImageUrl(raw: string | null | undefined, base: string): string | null {
  const value = (raw ?? '').trim();
  if (!value || /^(data:|blob:|javascript:)/i.test(value)) return null;
  if (value.startsWith('//')) return `https:${value}`;
  if (/^https?:\/\//i.test(value)) return value;
  if (value.startsWith('/')) {
    try {
      return new URL(value, 'https://github.com').href;
    } catch {
      return null;
    }
  }
  const repo = githubRepoFromUrl(base);
  if (repo) {
    const cleaned = value.replace(/^\.\//, '').replace(/^\//, '');
    return `https://raw.githubusercontent.com/${repo.owner}/${repo.repo}/HEAD/${cleaned}`;
  }
  try {
    return new URL(value, base).href;
  } catch {
    return null;
  }
}

function pickImageUrl(img: Element, base: string): string | null {
  for (const attr of ['src', 'data-src', 'data-original', 'data-canonical-src']) {
    const resolved = resolveGithubImageUrl(img.getAttribute(attr), base);
    if (resolved) return resolved;
  }
  return null;
}

/* ------------------------------------------------------------------ */
/* 图片显示元信息（徽章尺寸 / 原链接关系）                              */
/* ------------------------------------------------------------------ */

/** 图片显示元信息载体前缀（U+E001 私有区，与行内 HTML 的 U+E000 载体区分）。 */
const IMAGE_META_MARK = '\uE001';

type ImageLength = { unit: 'px' | 'pct'; value: number };

interface ImageDisplayMeta {
  width?: ImageLength;
  height?: ImageLength;
  linked?: boolean;
}

function styleDeclaration(style: string, property: string): string | null {
  for (const part of style.split(';')) {
    const colon = part.indexOf(':');
    if (colon < 0) continue;
    if (part.slice(0, colon).trim().toLowerCase() === property) {
      return part.slice(colon + 1).trim();
    }
  }
  return null;
}

function parseImageLength(raw: string | null | undefined): ImageLength | null {
  const value = (raw ?? '').trim().toLowerCase();
  if (!value) return null;
  const match = value.match(/^([0-9]+(?:\.[0-9]+)?)\s*(px|em|rem|%)?$/);
  if (!match?.[1]) return null;
  const amount = Number(match[1]);
  if (!Number.isFinite(amount) || amount <= 0) return null;
  const unit = match[2] ?? 'px';
  if (unit === '%') {
    return amount <= 100 ? { unit: 'pct', value: amount } : null;
  }
  if (unit === 'em' || unit === 'rem') {
    return { unit: 'px', value: amount * 16 };
  }
  return { unit: 'px', value: amount };
}

/** 活页面图片的固有像素尺寸（SVG 徽章按 SVG 自报 CSS 尺寸，而不是栅格化后的 1024 宽）。 */
function imageNaturalSize(el: Element): ImageDisplayMeta {
  const img = el as HTMLImageElement;
  const width = Number(img.naturalWidth ?? 0);
  const height = Number(img.naturalHeight ?? 0);
  if (Number.isFinite(width) && width > 0 && Number.isFinite(height) && height > 0) {
    return {
      width: { unit: 'px', value: width },
      height: { unit: 'px', value: height },
    };
  }
  return {};
}

/** 未加载/失败的图片（如失效徽章）按浏览器实际占位尺寸记录，避免阅读器用大占位图撑满整行。 */
function imageRenderedSize(el: Element): ImageDisplayMeta {
  const rect = el.getBoundingClientRect();
  const width = Math.round(rect.width * 100) / 100;
  const height = Math.round(rect.height * 100) / 100;
  if (Number.isFinite(width) && width >= 1 && Number.isFinite(height) && height >= 1) {
    return {
      width: { unit: 'px', value: width },
      height: { unit: 'px', value: height },
    };
  }
  return {};
}

/** 读取 <img> 的显示尺寸：style 优先于 width/height 属性；都没有时保留页面固有尺寸。 */
function imageDisplayMeta(el: Element): ImageDisplayMeta {
  const style = el.getAttribute('style') ?? '';
  let width =
    parseImageLength(styleDeclaration(style, 'width')) ??
    parseImageLength(el.getAttribute('width'));
  let height =
    parseImageLength(styleDeclaration(style, 'height')) ??
    parseImageLength(el.getAttribute('height'));
  // GitHub 动画图外层 <animated-image style="width: 52%"> 承载原始宽度，img 自身只剩 max-width。
  if (!width && !height) {
    const wrapper = el.closest('animated-image');
    if (wrapper) {
      const wrapperStyle = wrapper.getAttribute('style') ?? '';
      width =
        parseImageLength(styleDeclaration(wrapperStyle, 'width')) ??
        parseImageLength(wrapper.getAttribute('width'));
      height =
        parseImageLength(styleDeclaration(wrapperStyle, 'height')) ??
        parseImageLength(wrapper.getAttribute('height'));
    }
  }
  const natural = imageNaturalSize(el);
  if (!natural.width) {
    const rendered = imageRenderedSize(el);
    if (rendered.width) return rendered;
  }
  if (!width && !height) return natural;
  return { width: width ?? undefined, height: height ?? undefined };
}

function encodeUtf8Hex(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let out = '';
  for (const byte of bytes) out += byte.toString(16).padStart(2, '0');
  return out;
}

/**
 * 把显示尺寸与「图片是否在链接内」编码进 Markdown 图片 alt 载体：
 * 普通 Markdown/核心改写只改 dest，alt 原样保留，阅读器据此还原紧凑尺寸与原链接行为。
 */
function encodeImageAlt(alt: string, meta: ImageDisplayMeta): string {
  const payload: Record<string, string | number> = { alt };
  if (meta.width) payload[meta.width.unit === 'pct' ? 'wp' : 'w'] = meta.width.value;
  if (meta.height) payload[meta.height.unit === 'pct' ? 'hp' : 'h'] = meta.height.value;
  if (meta.linked) payload.l = 1;
  if (Object.keys(payload).length <= 1) return alt;
  return `${IMAGE_META_MARK}${encodeUtf8Hex(JSON.stringify(payload))}`;
}

/** 从 pre/code 与祖先容器推断代码块语言（ts / shell / python 等）。 */
export function githubCodeLanguage(pre: Element): string {
  const code = pre.querySelector('code');
  const direct = [
    pre.getAttribute('lang'),
    pre.getAttribute('data-lang'),
    code?.getAttribute('lang'),
    code?.getAttribute('data-lang'),
  ].find((value) => value && value.trim());
  if (direct) return direct.trim().toLowerCase();
  for (const el of [code, pre, pre.parentElement].filter(Boolean) as Element[]) {
    const match = (el.getAttribute('class') ?? '').match(/\blanguage-([a-z0-9+#_-]+)/i);
    if (match?.[1]) return match[1].toLowerCase();
  }
  const highlight = pre.closest('[class*="highlight-source-"]');
  const match = (highlight?.getAttribute('class') ?? '').match(/highlight-source-([a-z0-9+#_-]+)/i);
  if (match?.[1]) return match[1].toLowerCase();
  return '';
}

/** 读取代码块文本：优先保留换行与缩进，剔除复制按钮与行号列。 */
function codeBlockText(pre: Element): string {
  const clone = pre.cloneNode(true) as Element;
  for (const noise of Array.from(clone.querySelectorAll(SKIP_SELECTOR))) noise.remove();
  const lines = Array.from(clone.querySelectorAll('.blob-code-inner'));
  let text = '';
  if (lines.length > 0) {
    text = lines.map((line) => line.textContent ?? '').join('\n');
  } else {
    for (const br of Array.from(clone.querySelectorAll('br'))) br.replaceWith('\n');
    const code = clone.querySelector('code') ?? clone;
    text = code.textContent ?? '';
  }
  return text.replace(/\r\n?/g, '\n').replace(/\n+$/, '');
}

function inlineMarkdown(
  node: Node,
  base: string,
  images: string[],
  linked = false,
): string {
  if (node.nodeType === 3) return (node.textContent ?? '').replace(/\s+/g, ' ');
  if (node.nodeType !== 1) return '';
  const el = node as Element;
  if (el.matches(SKIP_SELECTOR)) return '';
  const tag = el.tagName.toLowerCase();
  if (tag === 'br') return '\n';
  if (tag === 'img') {
    const url = pickImageUrl(el, base);
    if (!url) return '';
    if (!images.includes(url)) images.push(url);
    const alt = (el.getAttribute('alt') ?? '').replace(/[\r\n]+/g, ' ').trim();
    const display = imageDisplayMeta(el);
    const encoded = encodeImageAlt(alt, { ...display, linked });
    return `![${encoded}](${url})`;
  }
  const anchorSkipped =
    tag === 'a' &&
    (el.classList.contains('anchor') || el.getAttribute('aria-label') === 'Permalink');
  const anchorHref =
    tag === 'a' && !anchorSkipped
      ? resolveLinkUrl(el.getAttribute('href'), base)
      : null;
  const childLinked = tag === 'a' ? Boolean(anchorHref) : linked;
  const inner = Array.from(el.childNodes)
    .map((child) => inlineMarkdown(child, base, images, childLinked))
    .join('');
  if (anchorSkipped) return '';
  switch (tag) {
    case 'strong':
    case 'b': {
      const value = inner.trim();
      return value ? `**${value}**` : '';
    }
    case 'em':
    case 'i': {
      const value = inner.trim();
      return value ? `*${value}*` : '';
    }
    case 'del':
    case 's': {
      const value = inner.trim();
      return value ? `~~${value}~~` : '';
    }
    case 'code':
    case 'kbd': {
      const value = inner.trim();
      return value ? `\`${value}\`` : '';
    }
    case 'a': {
      const href = anchorHref;
      const label = inner.trim();
      if (!href) return label;
      return `[${label || href}](${href})`;
    }
    default:
      return inner;
  }
}

function trimBlankLines(lines: string[]): string {
  return lines
    .join('\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** 同一段落/单元格内的行内节点必须直接拼接（<p>a<strong>b</strong>c</p> → abc），不能逐节点换行。 */
function inlineChildren(nodes: Node[], base: string, images: string[]): string {
  return nodes
    .map((node) => inlineMarkdown(node, base, images))
    .join('')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function indentLines(text: string, prefix: string): string {
  return text
    .split('\n')
    .map((line) => (line ? `${prefix}${line}` : prefix.trimEnd()))
    .join('\n');
}

function listMarkdown(list: Element, base: string, images: string[]): string {
  const ordered = list.tagName.toLowerCase() === 'ol';
  const items = Array.from(list.children).filter((child) => child.tagName.toLowerCase() === 'li');
  const lines: string[] = [];
  items.forEach((li, index) => {
    if (li.matches(SKIP_SELECTOR)) return;
    const checkbox = li.querySelector('input[type="checkbox"]');
    const marker = ordered ? `${index + 1}. ` : '- ';
    const check = checkbox ? (checkbox.hasAttribute('checked') ? '[x] ' : '[ ] ') : '';
    const clone = li.cloneNode(true) as Element;
    const nested = Array.from(clone.children).filter((child) =>
      /^(ul|ol)$/i.test(child.tagName),
    );
    for (const nestedList of nested) nestedList.remove();
    const body = trimBlankLines(
      renderBlocks(clone, base, images).split('\n').map((line) => line.trim()),
    ).replace(/\n+/g, ' ');
    lines.push(`${marker}${check}${body}`);
    for (const nestedList of nested) {
      const nestedText = listMarkdown(nestedList, base, images);
      if (nestedText) lines.push(indentLines(nestedText, '  '));
    }
  });
  return lines.join('\n');
}

function tableMarkdown(table: Element, base: string, images: string[]): string {
  const rows = Array.from(table.querySelectorAll('tr'));
  if (rows.length === 0) return '';
  const cells = (row: Element): string[] =>
    Array.from(row.querySelectorAll('th, td')).map((cell) =>
      inlineChildren(Array.from(cell.childNodes), base, images).replace(/\n+/g, ' '),
    );
  const header = cells(rows[0]!);
  const body = rows.slice(1).map(cells);
  const width = Math.max(header.length, ...body.map((row) => row.length), 1);
  const pad = (row: string[]): string[] =>
    Array.from({ length: width }, (_, i) => row[i] ?? '');
  const lines = [
    `| ${pad(header).join(' | ')} |`,
    `| ${Array.from({ length: width }, () => '---').join(' | ')} |`,
    ...body.map((row) => `| ${pad(row).join(' | ')} |`),
  ];
  return lines.join('\n');
}

function renderElement(el: Element, base: string, images: string[]): string {
  if (el.matches(SKIP_SELECTOR)) return '';
  const tag = el.tagName.toLowerCase();
  if (/^h[1-6]$/.test(tag)) {
    const level = Number(tag[1]);
    const text = inlineChildren(Array.from(el.childNodes), base, images).replace(/\n+/g, ' ');
    return text ? `${'#'.repeat(level)} ${text}` : '';
  }
  if (tag === 'pre') {
    const lang = githubCodeLanguage(el);
    const code = codeBlockText(el);
    if (!code.trim()) return '';
    return `\`\`\`${lang}\n${code}\n\`\`\``;
  }
  if (tag === 'blockquote') {
    const inner = renderBlocks(el, base, images);
    return inner ? indentLines(inner, '> ') : '';
  }
  if (tag === 'ul' || tag === 'ol') return listMarkdown(el, base, images);
  if (tag === 'table') return tableMarkdown(el, base, images);
  if (tag === 'hr') return '---';
  if (tag === 'figure') {
    const parts: string[] = [];
    for (const child of Array.from(el.children)) {
      if (child.tagName.toLowerCase() === 'figcaption') {
        const caption = inlineChildren(Array.from(child.childNodes), base, images);
        if (caption) parts.push(`*${caption.replace(/\n+/g, ' ')}*`);
      } else {
        const rendered = renderElement(child, base, images);
        if (rendered) parts.push(rendered);
      }
    }
    return parts.join('\n\n');
  }
  if (tag === 'div' || tag === 'section' || tag === 'article' || tag === 'details') {
    // 代码高亮外壳 div.highlight 里常有复制按钮兄弟节点：只渲染正文/代码块。
    const hasBlockChild = Array.from(el.children).some((child) =>
      BLOCK_TAGS.has(child.tagName.toLowerCase()),
    );
    if (hasBlockChild || tag === 'details') return renderBlocks(el, base, images);
  }
  if (tag === 'p' || tag === 'summary' || tag === 'li' || tag === 'dd' || tag === 'dt') {
    return inlineChildren(Array.from(el.childNodes), base, images);
  }
  if (tag === 'img') {
    return inlineMarkdown(el, base, images);
  }
  return renderBlocks(el, base, images);
}

function renderBlocks(root: Element, base: string, images: string[]): string {
  const blocks: string[] = [];
  let inlineBuffer: Node[] = [];
  const flushInline = (): void => {
    if (inlineBuffer.length === 0) return;
    const text = inlineChildren(inlineBuffer, base, images);
    inlineBuffer = [];
    if (text) blocks.push(text);
  };
  for (const node of Array.from(root.childNodes)) {
    if (node.nodeType === 1) {
      const el = node as Element;
      if (el.matches(SKIP_SELECTOR)) continue;
      const tag = el.tagName.toLowerCase();
      if (
        BLOCK_TAGS.has(tag) ||
        tag === 'li' ||
        tag === 'summary' ||
        tag === 'img' ||
        (tag.includes('-') && containsBlockElement(el))
      ) {
        if (tag === 'img') {
          inlineBuffer.push(el);
          continue;
        }
        flushInline();
        const rendered = renderElement(el, base, images);
        if (rendered) blocks.push(rendered);
        continue;
      }
      inlineBuffer.push(el);
      continue;
    }
    if (node.nodeType === 3) {
      if ((node.textContent ?? '').trim() || inlineBuffer.length > 0) inlineBuffer.push(node);
    }
  }
  flushInline();
  return blocks.filter((block) => block.trim().length > 0).join('\n\n');
}

function cloneCleanHtml(root: Element, base: string): string {
  const clone = root.cloneNode(true) as Element;
  for (const noise of Array.from(clone.querySelectorAll(SKIP_SELECTOR))) noise.remove();
  // GitHub 深/浅色 <picture> 的 <source srcset> 指向远端，离线快照若保留会盖过已本地化的
  // <img src>，导致断网重开缺图；只留 img 兜底一份可离线显示的图。
  for (const source of Array.from(clone.querySelectorAll('picture source'))) source.remove();
  for (const img of Array.from(clone.querySelectorAll('img'))) {
    const url = pickImageUrl(img, base);
    for (const attr of ['srcset', 'sizes', 'loading', 'data-src', 'data-original', 'data-canonical-src']) {
      img.removeAttribute(attr);
    }
    if (url) img.setAttribute('src', url);
    else img.remove();
  }
  for (const anchor of Array.from(clone.querySelectorAll('a[href]'))) {
    const href = resolveLinkUrl(anchor.getAttribute('href'), base);
    if (href) anchor.setAttribute('href', href);
    else if (anchor.getAttribute('href')?.startsWith('#')) anchor.removeAttribute('href');
    else anchor.removeAttribute('href');
  }
  return clone.innerHTML;
}

/** 转换 GitHub 正文根节点；不修改活 DOM。 */
export function githubDomToMarkdown(root: Element, base: string): GithubMarkdownResult {
  const images: string[] = [];
  const markdown = renderBlocks(root, base, images);
  const html = cloneCleanHtml(root, base);
  return { markdown, html, images };
}
