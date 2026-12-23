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
  '.anchor, .zeroclipboard-container, clipboard-copy, button, svg, script, style, noscript, .octicon, .clipboard-copy';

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

function inlineMarkdown(node: Node, base: string, images: string[]): string {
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
    return `![${alt}](${url})`;
  }
  const inner = Array.from(el.childNodes)
    .map((child) => inlineMarkdown(child, base, images))
    .join('');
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
      if (el.classList.contains('anchor') || el.getAttribute('aria-label') === 'Permalink') return '';
      const href = resolveLinkUrl(el.getAttribute('href'), base);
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
