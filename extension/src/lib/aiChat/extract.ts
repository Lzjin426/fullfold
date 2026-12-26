/**
 * AI 对话 DOM 抽取（9 站共用）：角色有序配对 → 结构化块（段落/代码/公式/表格/引用/思考/图片+Prompt）。
 *
 * 设计要点：
 * - 适配器只给选择器；抽取逻辑统一在此，站点改版时回退通用结构启发式，不静默丢内容；
 * - 侧栏历史、输入框、操作按钮等杂讯在遍历前剔除；
 * - 思考块一律落为 `kind: 'thinking'` 且 `collapsed: true`，阅读器默认收起。
 */
import {
  aiChatSiteConfig,
  detectAiChatSite,
  normalizeAiChatUrl,
  type AiChatSiteConfig,
} from './sites';
import type {
  AiChatSiteId,
  ChatArchive,
  ChatBlock,
  ChatProbe,
  ChatRound,
  ChatRoundPreview,
  ChatSaveScope,
} from './types';
import { redactBlobPreview, renderChatMarkdown } from './render';

const NOISE_SELECTORS = [
  'svg',
  'script',
  'style',
  'noscript',
  'textarea',
  'input',
  'select',
  'option',
  '[role="button"]',
  '[role="toolbar"]',
  '[aria-hidden="true"]',
  '[hidden]',
  '[data-fullfold-ai-chat]',
  '[data-testid*="copy"]',
  '[data-testid*="feedback"]',
  '[data-testid*="thumbs"]',
  '[data-testid*="action"]',
  '.sr-only',
  '.copy-button',
  '.code-header button',
  '.action-bar',
  '.toolbar',
];
const NOISE_SELECTOR = ['button', ...NOISE_SELECTORS].join(',');
// ChatGPT 用按钮承载用户正文和附件。
const CHATGPT_QUESTION_NOISE_SELECTOR = ['button:not([data-user-message-bubble])', ...NOISE_SELECTORS].join(',');
const PROMPT_NOISE_SELECTOR = NOISE_SELECTOR + ',[role="alert"]';

const ROLE_NOISE_SELECTOR = [
  'nav',
  'aside',
  '[role="navigation"]',
  '[data-testid*="sidebar"]',
  '[class*="sidebar"]',
  '[class*="history-panel"]',
  'form',
  '[contenteditable="true"]',
].join(',');

const GENERIC_USER_SELECTORS = [
  '[data-message-role="user"]',
  '[data-message-author-role="user"]',
  '[data-role="user"]',
  '[data-testid="user-message"]',
  'user-query',
  '.user-message',
  '.segment-user',
  '[data-testid="send_message"]',
];
const GENERIC_ASSISTANT_SELECTORS = [
  '[data-message-role="assistant"]',
  '[data-message-author-role="assistant"]',
  '[data-role="assistant"]',
  '[data-testid="assistant-message"]',
  'model-response',
  '[data-testid="answer"]',
  '.assistant-message',
  '.segment-assistant',
  '[data-testid="receive_message"]',
];

const THINKING_RE = /思考|thinking|thought|reasoning|推理/i;
/** DeepSeek / ChatGPT 实站思考块的独立标题文案（思考正文在同级折叠容器里）。 */
const THINKING_LABEL_RE = /^(?:已思考(?:（用时[^）]{0,24}）)?|思考过程(?:\s*·.*)?|Thought for .{0,40}|Thinking for .{0,40}|Reasoned for .{0,40})$/i;
const PROMPT_PREFIX_RE = /^(?:生成)?(?:提示词|Prompt|Prompt 词)\s*[:：]\s*/i;

export function cleanInlineText(value: string): string {
  return value.replace(/ /g, ' ').replace(/[ \t　]+/g, ' ').replace(/ *\n */g, '\n').trim();
}

function elementText(el: Element | null): string {
  return cleanInlineText(el?.textContent ?? '').replace(/\s+/g, ' ');
}

function isHidden(el: Element): boolean {
  if (el.hasAttribute('hidden')) return true;
  if (el.getAttribute('aria-hidden') === 'true') return true;
  const style = el.getAttribute('style') ?? '';
  return /display\s*:\s*none|visibility\s*:\s*hidden/i.test(style);
}

function safeResolveUrl(raw: string | null | undefined, base: string): string {
  const value = (raw ?? '').trim();
  if (!value) return '';
  if (/^(?:data:|blob:)/i.test(value)) return value;
  try {
    return new URL(value, base).href;
  } catch {
    return value;
  }
}

/* ------------------------------------------------------------------ */
/* 角色元素顺序采集                                                     */
/* ------------------------------------------------------------------ */

interface Turn {
  role: 'user' | 'assistant';
  el: Element;
}

function matchRole(el: Element, selectors: string[]): boolean {
  for (const selector of selectors) {
    try {
      if (el.matches(selector)) return true;
    } catch {
      // 忽略非法选择器（适配器配置错误不应拖垮整页抽取）。
    }
  }
  return false;
}

function collectBySelectors(
  doc: Document,
  userSelectors: string[],
  assistantSelectors: string[],
): Turn[] {
  const found: Turn[] = [];
  const seen = new Set<Element>();
  const consider = (selector: string): void => {
    let list: Element[];
    try {
      list = Array.from(doc.querySelectorAll(selector));
    } catch {
      return;
    }
    for (const el of list) {
      if (seen.has(el)) continue;
      if (isHidden(el)) continue;
      if (el.closest(ROLE_NOISE_SELECTOR)) continue;
      seen.add(el);
      const isUser = matchRole(el, userSelectors);
      const isAssistant = matchRole(el, assistantSelectors);
      if (!isUser && !isAssistant) continue;
      found.push({ role: isUser ? 'user' : 'assistant', el });
    }
  };
  for (const selector of userSelectors) consider(selector);
  for (const selector of assistantSelectors) consider(selector);
  // 按文档顺序排列并去嵌套：外层容器（含角色标记）优先。
  found.sort((a, b) => {
    if (a.el === b.el) return 0;
    return a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1;
  });
  const kept: Turn[] = [];
  for (const turn of found) {
    if (kept.some((prev) => prev.el !== turn.el && prev.el.contains(turn.el))) continue;
    kept.push(turn);
  }
  return kept;
}

function guessRoleFromAttributes(el: Element): 'user' | 'assistant' | null {
  const haystack = [
    el.getAttribute('data-role'),
    el.getAttribute('data-message-author-role'),
    el.getAttribute('data-message-role'),
    el.getAttribute('data-testid'),
    el.getAttribute('class'),
  ]
    .filter(Boolean)
    .join(' ');
  if (/\b(user|human|question|send_message|segment-user)\b/i.test(haystack)) return 'user';
  if (/\b(assistant|bot|answer|receive_message|segment-assistant|model)\b/i.test(haystack)) {
    return 'assistant';
  }
  return null;
}

function collectGenericTurns(doc: Document): Turn[] {
  const candidates = Array.from(
    doc.querySelectorAll(
      [
        '[data-message-role]',
        '[data-message-author-role]',
        '[data-role]',
        'user-query',
        'model-response',
        '[data-testid="user-message"]',
        '[data-testid="assistant-message"]',
        '[data-testid="answer"]',
        '[data-testid="send_message"]',
        '[data-testid="receive_message"]',
        '.user-message',
        '.assistant-message',
        '.segment-user',
        '.segment-assistant',
        'main [class*="message"]',
        'main [class*="turn"]',
        'main [class*="chat-item"]',
      ].join(','),
    ),
  );
  const found: Turn[] = [];
  for (const el of candidates) {
    if (isHidden(el) || el.closest(ROLE_NOISE_SELECTOR)) continue;
    const role = guessRoleFromAttributes(el);
    if (!role) continue;
    found.push({ role, el });
  }
  found.sort((a, b) =>
    a.el === b.el ? 0 : a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1,
  );
  const kept: Turn[] = [];
  for (const turn of found) {
    if (kept.some((prev) => prev.el !== turn.el && prev.el.contains(turn.el))) continue;
    kept.push(turn);
  }
  return kept;
}

function hasBothRoles(turns: Turn[]): boolean {
  let user = false;
  let assistant = false;
  for (const turn of turns) {
    if (turn.role === 'user') user = true;
    else assistant = true;
  }
  return user && assistant;
}

function collectTurns(doc: Document, site: AiChatSiteConfig | null): Turn[] {
  const siteTurns = site
    ? collectBySelectors(doc, site.userSelectors, site.assistantSelectors)
    : [];
  const genericTurns = collectBySelectors(doc, GENERIC_USER_SELECTORS, GENERIC_ASSISTANT_SELECTORS);
  const fallbackTurns = genericTurns.length > 0 ? genericTurns : collectGenericTurns(doc);
  if (siteTurns.length === 0) return fallbackTurns;
  // 站点改版后专属选择器可能只命中一侧（如只剩用户气泡）；通用结构能补齐另一侧时改用通用结果。
  if (hasBothRoles(siteTurns) || !hasBothRoles(fallbackTurns) || siteTurns.length >= fallbackTurns.length) {
    return siteTurns;
  }
  return fallbackTurns;
}

/* ------------------------------------------------------------------ */
/* 行内与块级序列化                                                     */
/* ------------------------------------------------------------------ */

function texFromMath(el: Element): string {
  const annotation =
    el.querySelector('annotation[encoding="application/x-tex"]') ?? el.querySelector('annotation');
  const fromAnnotation = annotation?.textContent?.trim();
  if (fromAnnotation) return fromAnnotation;
  const dataLatex = el.getAttribute('data-latex') ?? el.querySelector('[data-latex]')?.getAttribute('data-latex');
  if (dataLatex?.trim()) return dataLatex.trim();
  const alttext = el.getAttribute('alttext') ?? el.getAttribute('aria-label');
  if (alttext?.trim()) return alttext.trim();
  const mathml = el.querySelector('.katex-mathml')?.textContent?.trim();
  if (mathml) return mathml;
  return (el.textContent ?? '').trim();
}

function isMathElement(el: Element): boolean {
  const tag = el.tagName.toLowerCase();
  if (tag === 'math' || tag === 'mjx-container') return true;
  const cls = el.getAttribute('class') ?? '';
  return /\bkatex\b|\bmath-inline\b|\bmath-display\b/.test(cls) || el.hasAttribute('data-latex');
}

function isDisplayMath(el: Element): boolean {
  const display = el.getAttribute('display');
  // MathJax 用 display="true" 表示块级公式；MathML 常用 display="block"。
  if (display === 'block' || display === 'true') return true;
  const cls = el.getAttribute('class') ?? '';
  if (/katex-display|math-display|formula-block/.test(cls)) return true;
  return el.matches('.formula, [data-formula], .math-block');
}

function serializeInline(node: Node, baseUrl: string, skipTags: Set<Element> = new Set()): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? '').replace(/ /g, ' ');
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return '';
  const el = node as Element;
  if (skipTags.has(el) || isHidden(el)) return '';
  if (el.matches(NOISE_SELECTOR)) return '';
  const tag = el.tagName.toLowerCase();
  if (tag === 'br') return '\n';
  if (tag === 'img') {
    const src = safeResolveUrl(
      el.getAttribute('src') || el.getAttribute('data-src') || el.getAttribute('data-original'),
      baseUrl,
    );
    const alt = (el.getAttribute('alt') ?? '').replace(/[\[\]]/g, '');
    return src ? `![${alt}](${src})` : '';
  }
  if (isMathElement(el) && !isDisplayMath(el)) {
    const tex = texFromMath(el).replace(/\s+/g, ' ').trim();
    return tex ? `$${tex}$` : '';
  }
  if (tag === 'code') {
    const code = (el.textContent ?? '').replace(/\n/g, ' ').trim();
    return code ? `\`${code}\`` : '';
  }
  if (tag === 'a') {
    const href = el.getAttribute('href') ?? '';
    const text = Array.from(el.childNodes)
      .map((child) => serializeInline(child, baseUrl, skipTags))
      .join('')
      .replace(/\s+/g, ' ')
      .trim();
    if (/^https?:\/\//i.test(href)) {
      const absolute = safeResolveUrl(href, baseUrl);
      return text ? `[${text}](${absolute})` : absolute;
    }
    return text;
  }
  let out = '';
  for (const child of Array.from(el.childNodes)) out += serializeInline(child, baseUrl, skipTags);
  return out;
}

function inlineText(el: Element, baseUrl: string): string {
  const raw = serializeInline(el, baseUrl);
  return raw
    .split('\n')
    .map((line) => line.replace(/[ \t]+/g, ' ').trim())
    .filter((line) => line.length > 0)
    .join('\n')
    .trim();
}

function tableToMarkdown(table: Element, baseUrl: string): string {
  const rows = Array.from(table.querySelectorAll('tr')).filter(
    (tr) => tr.closest('table') === table && !isHidden(tr),
  );
  const lines: string[] = [];
  let columns = 0;
  for (const row of rows) {
    const cells = Array.from(row.children).filter((cell) =>
      /^(?:td|th)$/i.test(cell.tagName),
    );
    if (cells.length === 0) continue;
    const values = cells.map((cell) => inlineText(cell, baseUrl).replace(/\n+/g, ' ').replace(/\|/g, '\\|'));
    columns = Math.max(columns, values.length);
    lines.push(`| ${values.join(' | ')} |`);
    if (lines.length === 1) {
      lines.push(`| ${Array.from({ length: columns }, () => '---').join(' | ')} |`);
    }
  }
  return lines.join('\n');
}

const KNOWN_LANG_NAMES: Record<string, string> = {
  py: 'python',
  python: 'python',
  python3: 'python',
  rs: 'rust',
  rust: 'rust',
  js: 'javascript',
  javascript: 'javascript',
  ts: 'typescript',
  typescript: 'typescript',
  sh: 'bash',
  shell: 'bash',
  bash: 'bash',
  zsh: 'bash',
  go: 'go',
  golang: 'go',
  java: 'java',
  cpp: 'cpp',
  'c++': 'cpp',
  c: 'c',
  cs: 'csharp',
  csharp: 'csharp',
  sql: 'sql',
  json: 'json',
  yaml: 'yaml',
  yml: 'yaml',
  html: 'html',
  css: 'css',
  md: 'markdown',
  markdown: 'markdown',
  tex: 'latex',
  latex: 'latex',
};

function normalizeLang(raw: string | null | undefined): string | undefined {
  const value = (raw ?? '').trim().toLowerCase().replace(/^language-|^lang-/, '');
  if (!value || value.length > 24 || /\s/.test(value)) return undefined;
  return KNOWN_LANG_NAMES[value] ?? value;
}

function detectCodeLang(pre: Element, code: Element | null): string | undefined {
  const candidates: Array<string | null | undefined> = [
    pre.getAttribute('data-language'),
    pre.getAttribute('data-lang'),
    pre.getAttribute('data-code-language'),
    code?.getAttribute('data-language'),
    code?.getAttribute('data-lang'),
    code?.getAttribute('data-code-language'),
    code?.getAttribute('class'),
    pre.getAttribute('class'),
  ];
  for (const candidate of candidates) {
    if (!candidate) continue;
    const match = /(?:language|lang)[-_ ]([a-z0-9+#]+)/i.exec(candidate);
    if (match) return normalizeLang(match[1]);
    const bare = normalizeLang(candidate.split(/\s+/)[0]);
    if (bare && KNOWN_LANG_NAMES[bare]) return bare;
  }
  // 代码块头部（语言标签）兜底：上一兄弟或块内 `.code-lang`，只接受已知语言名。
  // 实站头部的按钮文字与语言名在 textContent 里可能无空格拼接（如「html复制下载运行」）：
  // 同时按完整 token 与已知语言前缀匹配。
  const header = pre.previousElementSibling;
  const headerText = header && !header.querySelector('pre') ? elementText(header) : '';
  if (headerText && headerText.length <= 40) {
    const lower = headerText.toLowerCase();
    const token = lower.split(/\s+/)[0] ?? '';
    if (KNOWN_LANG_NAMES[token]) return KNOWN_LANG_NAMES[token];
    for (const [key, value] of Object.entries(KNOWN_LANG_NAMES)) {
      if (lower.startsWith(key) && !/[a-z0-9+#]/.test(lower.charAt(key.length))) return value;
    }
  }
  const innerLabel = pre.querySelector('.code-lang, [data-lang]')?.textContent ?? '';
  if (innerLabel.trim()) {
    const token = innerLabel.trim().split(/\s+/)[0]?.toLowerCase() ?? '';
    if (KNOWN_LANG_NAMES[token]) return KNOWN_LANG_NAMES[token];
  }
  return undefined;
}

function codeTextOf(pre: Element): string {
  const clone = pre.cloneNode(true) as Element;
  for (const noise of Array.from(clone.querySelectorAll('button, .copy-button, .code-header, .code-lang, [aria-hidden="true"]'))) {
    noise.remove();
  }
  const code = clone.querySelector('code') ?? clone;
  return (code.textContent ?? '').replace(/\r\n?/g, '\n').replace(/^\n+|\n+$/g, '');
}

/** DeepSeek 网页引用的小站点图标不属于用户/正文图片；只按站点+显式图标特征过滤，不泛化过滤 CDN。 */
function isCitationSiteIcon(img: Element, src: string, site: AiChatSiteConfig | null): boolean {
  return site?.id === 'deepseek' && (
    img.matches('.site_logo_img, .site_logo_back img') ||
    /^https?:\/\/cdn\.deepseek\.com\/site-icons\//i.test(src)
  );
}

function isPromptNoise(el: Element): boolean {
  return isHidden(el) || el.matches(PROMPT_NOISE_SELECTOR);
}

/** 取图片说明时跳过隐藏节点和下载提示，保留行内元素间的原始文字。 */
function promptTextOf(el: Element | null): string {
  if (!el) return '';
  for (let ancestor: Element | null = el; ancestor; ancestor = ancestor.parentElement) {
    if (isPromptNoise(ancestor)) return '';
  }
  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === Node.TEXT_NODE) {
      parts.push(node.textContent ?? '');
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE || isPromptNoise(node as Element)) return;
    if ((node as Element).tagName === 'BR') parts.push(' ');
    for (const child of node.childNodes) walk(child);
  };
  for (const child of el.childNodes) walk(child);
  return cleanInlineText(parts.join('')).replace(/\s+/g, ' ');
}

function findImagePrompt(img: Element, container: Element): string {
  const direct =
    img.getAttribute('data-prompt') ??
    img.closest('[data-prompt]')?.getAttribute('data-prompt') ??
    img.getAttribute('data-generation-prompt');
  if (direct?.trim()) return direct.trim().replace(PROMPT_PREFIX_RE, '');
  const scope = img.closest('figure, [class*="art"], [class*="image"], [class*="generated"], [data-testid*="image"]') ?? container;
  const promptSelectors = [
    '[data-role="prompt"]',
    '[data-prompt]',
    '.image-prompt',
    '.prompt',
    'figcaption',
    '[data-testid*="prompt"]',
  ];
  for (const selector of promptSelectors) {
    const nodes = Array.from(scope.querySelectorAll(selector));
    for (const node of nodes) {
      const text = promptTextOf(node);
      if (text && (PROMPT_PREFIX_RE.test(text) || selector !== 'figcaption')) {
        return text.replace(PROMPT_PREFIX_RE, '').trim();
      }
    }
  }
  const alt = (img.getAttribute('alt') ?? '').trim();
  const altMatch = PROMPT_PREFIX_RE.exec(alt);
  if (altMatch) return alt.slice(altMatch[0].length).trim();
  return '';
}

function imageBlockOf(
  img: Element,
  container: Element,
  baseUrl: string,
  site: AiChatSiteConfig | null,
): ChatBlock | null {
  const src = safeResolveUrl(
    img.getAttribute('src') ||
      img.getAttribute('data-src') ||
      img.getAttribute('data-original') ||
      img.getAttribute('srcset')?.split(/[\s,]+/)[0],
    baseUrl,
  );
  if (!src || src.startsWith('about:') || isCitationSiteIcon(img, src, site)) return null;
  const width = Number.parseInt(img.getAttribute('width') ?? '', 10);
  const height = Number.parseInt(img.getAttribute('height') ?? '', 10);
  const prompt = findImagePrompt(img, container);
  const alt = cleanInlineText(img.getAttribute('alt') ?? '');
  return {
    kind: 'image',
    text: '',
    url: src,
    alt: alt || undefined,
    prompt: prompt || undefined,
    width: Number.isFinite(width) && width > 0 ? width : undefined,
    height: Number.isFinite(height) && height > 0 ? height : undefined,
  };
}

function isThinkingNode(el: Element, site: AiChatSiteConfig | null): boolean {
  const tag = el.tagName.toLowerCase();
  // 明确标记的思考容器（含思考里嵌套代码块的情况）直接识别。
  if (el.hasAttribute('data-cot') || el.matches('.ds-think-content')) return true;
  if (
    el.hasAttribute('data-thinking') ||
    el.matches(
      '.thinking, .thinking-block, .ds-think, .thoughts-block, model-thoughts, .segment-think, .thought-block, [data-testid*="thinking"], [data-testid*="reasoning"]',
    )
  ) {
    if (!el.querySelector('pre, table')) return true;
  }
  if (site?.thinkingSelectors?.some((sel) => {
    try {
      return el.matches(sel);
    } catch {
      return false;
    }
  })) {
    return true;
  }
  if (tag === 'details') {
    const summary = el.querySelector(':scope > summary');
    const summaryText = elementText(summary);
    return THINKING_RE.test(summaryText) || !summaryText ? true : false;
  }
  return false;
}

function thinkingTextOf(el: Element): string {
  const clone = el.cloneNode(true) as Element;
  for (const noise of Array.from(
    clone.querySelectorAll(
      'summary, button, svg, [aria-hidden="true"], .ds-think-title, .thinking-title, [class*="think-title"]',
    ),
  )) {
    noise.remove();
  }
  return cleanInlineText(clone.textContent ?? '');
}

/* ------------------------------------------------------------------ */
/* 答案块抽取（按 DOM 顺序，段落缓冲 + 块边界冲刷）                      */
/* ------------------------------------------------------------------ */

interface WalkContext {
  baseUrl: string;
  site: AiChatSiteConfig | null;
  answerRoot: Element;
  blocks: ChatBlock[];
  buffer: string;
  /** 代码块语言/复制/下载横幅（`pre` 的前兄弟）不是回答正文，遍历时跳过。 */
  skip: Set<Element>;
}

function flushParagraph(ctx: WalkContext): void {
  const text = cleanInlineText(ctx.buffer);
  ctx.buffer = '';
  if (text) ctx.blocks.push({ kind: 'paragraph', text });
}

function walkNode(node: Node, ctx: WalkContext): void {
  if (node.nodeType === Node.TEXT_NODE) {
    ctx.buffer += (node.textContent ?? '').replace(/ /g, ' ');
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  const el = node as Element;
  if (isHidden(el) || el.matches(NOISE_SELECTOR) || ctx.skip.has(el)) return;

  if (isThinkingNode(el, ctx.site)) {
    flushParagraph(ctx);
    const text = thinkingTextOf(el);
    if (text) ctx.blocks.push({ kind: 'thinking', text, collapsed: true });
    return;
  }

  // 实站思考块的独立标题（如 DeepSeek「已思考（用时 8 秒）」）不属于回答正文；
  // 真正的思考正文由同级 `.ds-think-content` 落为折叠块。只跳过叶子级标题，
  // 避免把仅含标题文本的外层容器（内部还挂思考/回答节点）整段跳过。
  if (
    !el.querySelector('div, p, pre, table, img, ul, ol, li, section, article, [data-cot], .ds-think-content') &&
    THINKING_LABEL_RE.test(elementText(el))
  ) {
    return;
  }

  const tag = el.tagName.toLowerCase();

  if (tag === 'pre') {
    flushParagraph(ctx);
    const code = codeTextOf(el);
    if (code) {
      const lang = detectCodeLang(el, el.querySelector('code'));
      ctx.blocks.push({ kind: 'code', text: code, ...(lang ? { lang } : {}) });
    }
    return;
  }

  if (tag === 'table') {
    flushParagraph(ctx);
    const md = tableToMarkdown(el, ctx.baseUrl);
    if (md) ctx.blocks.push({ kind: 'table', text: md });
    return;
  }

  if (tag === 'blockquote') {
    flushParagraph(ctx);
    const text = inlineText(el, ctx.baseUrl);
    if (text) ctx.blocks.push({ kind: 'quote', text });
    return;
  }

  if (tag === 'figure') {
    const images = el.querySelectorAll('img');
    for (const img of images) {
      const block = imageBlockOf(img, ctx.answerRoot, ctx.baseUrl, ctx.site);
      if (!block) continue;
      if (!block.prompt) {
        const caption = promptTextOf(el.querySelector('figcaption'));
        if (caption) block.prompt = caption.replace(PROMPT_PREFIX_RE, '').trim() || undefined;
      }
      flushParagraph(ctx);
      ctx.blocks.push(block);
      break;
    }
    if (images.length) return;
  }

  if (tag === 'img') {
    const block = imageBlockOf(el, ctx.answerRoot, ctx.baseUrl, ctx.site);
    if (block) {
      flushParagraph(ctx);
      ctx.blocks.push(block);
    }
    return;
  }

  if (isMathElement(el)) {
    if (isDisplayMath(el) || el.matches('.formula, [data-formula], .math-block')) {
      flushParagraph(ctx);
      const tex = texFromMath(el).trim();
      if (tex) ctx.blocks.push({ kind: 'formula', text: tex });
      return;
    }
    const tex = texFromMath(el).replace(/\s+/g, ' ').trim();
    if (tex) ctx.buffer += `$${tex}$`;
    return;
  }

  if (el.matches('.formula, [data-formula], .math-block')) {
    flushParagraph(ctx);
    const tex = texFromMath(el).trim();
    if (tex) ctx.blocks.push({ kind: 'formula', text: tex });
    return;
  }

  if (tag === 'ul' || tag === 'ol') {
    flushParagraph(ctx);
    const items = Array.from(el.children).filter((child) => child.tagName.toLowerCase() === 'li');
    const lines = items
      .map((li, i) => {
        const text = inlineText(li, ctx.baseUrl).replace(/\n+/g, ' ');
        if (!text) return '';
        return tag === 'ol' ? `${i + 1}. ${text}` : `- ${text}`;
      })
      .filter(Boolean);
    if (lines.length > 0) ctx.blocks.push({ kind: 'paragraph', text: lines.join('\n') });
    return;
  }

  if (tag === 'code') {
    const code = (el.textContent ?? '').replace(/\n/g, ' ').trim();
    if (code) ctx.buffer += `\`${code}\``;
    return;
  }

  if (tag === 'a') {
    ctx.buffer += serializeInline(el, ctx.baseUrl);
    return;
  }

  const isBlock = /^(?:p|div|section|article|main|header|footer|h[1-6]|li|dd|dt|dl|tr|td|th)$/.test(tag);
  if (isBlock) {
    for (const child of Array.from(el.childNodes)) walkNode(child, ctx);
    // 行内元素包裹的块级内容也可能在缓冲里，统一在块边界冲刷，保证段落稳定。
    flushParagraph(ctx);
    return;
  }
  for (const child of Array.from(el.childNodes)) walkNode(child, ctx);
}

function headerLooksLikeLangLabel(text: string): boolean {
  const lower = text.trim().toLowerCase();
  if (!lower || lower.length > 40) return false;
  const token = lower.split(/\s+/)[0] ?? '';
  if (KNOWN_LANG_NAMES[token]) return true;
  return Object.keys(KNOWN_LANG_NAMES).some(
    (key) => lower.startsWith(key) && !/[a-z0-9+#]/.test(lower.charAt(key.length)),
  );
}

function codeHeaderEls(answerEl: Element): Set<Element> {
  const skip = new Set<Element>();
  for (const pre of Array.from(answerEl.querySelectorAll('pre'))) {
    const prev = pre.previousElementSibling;
    if (!prev) continue;
    if (prev.matches('.formula, [data-formula], .math-block')) continue;
    if (prev.querySelector('pre, p, table, img, figure, ul, ol, blockquote, .katex, mjx-container, .formula, [data-formula], .math-block')) {
      continue;
    }
    if (prev.matches('[class*="code-block-banner"], [class*="code-header"], .md-code-block-banner-wrap')) {
      skip.add(prev);
      continue;
    }
    const text = elementText(prev);
    // ChatGPT 实站代码头是哈希类名 div（单个语言名 span）；或带复制按钮的短横幅。
    if (text.length > 0 && text.length <= 40 && (headerLooksLikeLangLabel(text) || prev.querySelector('button, [role="button"]'))) {
      skip.add(prev);
    }
  }
  return skip;
}

function extractAnswerBlocks(answerEl: Element, site: AiChatSiteConfig | null, baseUrl: string): ChatBlock[] {
  const blocks: ChatBlock[] = [];
  const ctx: WalkContext = {
    baseUrl,
    site,
    answerRoot: answerEl,
    blocks,
    buffer: '',
    skip: codeHeaderEls(answerEl),
  };
  for (const child of Array.from(answerEl.childNodes)) walkNode(child, ctx);
  flushParagraph(ctx);
  if (blocks.length === 0) {
    const text = cleanInlineText(answerEl.textContent ?? '');
    if (text) blocks.push({ kind: 'paragraph', text });
  }
  return blocks;
}

/* ------------------------------------------------------------------ */
/* 对话级抽取                                                           */
/* ------------------------------------------------------------------ */

function stripTitleSuffix(raw: string): string {
  return raw
    .replace(/\s*[-–—|·]\s*(?:ChatGPT|DeepSeek|Claude|Gemini|豆包|Kimi|Grok|Perplexity|通义千问|Qwen)\s*$/i, '')
    .trim();
}

function extractTitle(doc: Document, site: AiChatSiteConfig | null): string {
  for (const selector of site?.titleSelectors ?? []) {
    if (selector === 'title') continue;
    const text = elementText(doc.querySelector(selector));
    if (text) return stripTitleSuffix(text);
  }
  const og = doc.querySelector('meta[property="og:title"]')?.getAttribute('content')?.trim();
  if (og) return stripTitleSuffix(og);
  const h1 = elementText(doc.querySelector('main h1, h1'));
  if (h1) return stripTitleSuffix(h1);
  const title = stripTitleSuffix(doc.title ?? '');
  return title || 'AI 对话';
}

function extractModel(doc: Document, site: AiChatSiteConfig | null): string | null {
  for (const selector of site?.modelAttrSelectors ?? []) {
    const el = doc.querySelector(selector);
    const value = el?.getAttribute('data-model')?.trim();
    if (value) return value;
  }
  for (const selector of site?.modelSelectors ?? []) {
    const el = doc.querySelector(selector);
    const value = elementText(el);
    if (value && value.length <= 80) return value;
  }
  return null;
}

function questionWithImages(el: Element, baseUrl: string, site: AiChatSiteConfig | null): string {
  const noiseSelector = site?.id === 'chatgpt' ? CHATGPT_QUESTION_NOISE_SELECTOR : NOISE_SELECTOR;
  const clone = el.cloneNode(true) as Element;
  for (const noise of clone.querySelectorAll(noiseSelector)) noise.remove();
  const text = cleanInlineText(clone.textContent ?? '');
  const images = Array.from(el.querySelectorAll('img'))
    .filter((img) => !isHidden(img) && !img.closest(noiseSelector))
    .map((img) => {
      const src = safeResolveUrl(
        img.getAttribute('src') || img.getAttribute('data-src') || img.getAttribute('data-original'),
        baseUrl,
      );
      if (!src || src.startsWith('about:') || isCitationSiteIcon(img, src, site)) return '';
      const alt = cleanInlineText(img.getAttribute('alt') ?? '').replace(/[\[\]]/g, '');
      return `![${alt}](${src})`;
    })
    .filter(Boolean);
  return [text, ...images].filter(Boolean).join('\n');
}

interface PairedTurns {
  rounds: ChatRound[];
  /** 有效回答/提问元素 → 归档轮次序号（跳过空 user turn 与空回答，与归档完全同口径）。 */
  roundOf: Map<Element, number>;
}

/** 角色配对唯一实现：整场抽取、页内按钮、划选归属全部共用，空 turn 不会造成 index 错位。 */
function pairTurns(turns: Turn[], site: AiChatSiteConfig | null, baseUrl: string): PairedTurns {
  const rounds: ChatRound[] = [];
  const roundOf = new Map<Element, number>();
  let current: ChatRound | null = null;
  for (const turn of turns) {
    if (turn.role === 'user') {
      const question = questionWithImages(turn.el, baseUrl, site);
      if (!question) {
        current = null;
        continue;
      }
      current = { index: rounds.length, question, answer: [] };
      rounds.push(current);
      roundOf.set(turn.el, current.index);
      continue;
    }
    const blocks = extractAnswerBlocks(turn.el, site, baseUrl);
    if (!blocks.length) continue;
    if (!current) {
      current = { index: rounds.length, question: '', answer: [] };
      rounds.push(current);
    }
    current.answer.push(...blocks);
    roundOf.set(turn.el, current.index);
  }
  return { rounds, roundOf };
}

function extractRoundsFromTurns(turns: Turn[], site: AiChatSiteConfig | null, baseUrl: string): ChatRound[] {
  return pairTurns(turns, site, baseUrl).rounds;
}

export interface ExtractChatOptions {
  /** 固定时间（测试用）；缺省取当前 UTC ISO 时间。 */
  now?: string;
}

export interface ExtractedChat {
  site: AiChatSiteConfig;
  archive: ChatArchive;
}

/** 从当前网页 DOM 抽取整场 AI 对话；非 AI 对话页返回 null。 */
export function extractChatArchive(
  doc: Document,
  url: string,
  options: ExtractChatOptions = {},
): ExtractedChat | null {
  const site = detectAiChatSite(url);
  if (!site) return null;
  const turns = collectTurns(doc, site);
  const rounds = extractRoundsFromTurns(turns, site, url);
  if (rounds.length === 0) return null;
  const now = options.now ?? new Date().toISOString();
  return {
    site,
    archive: {
      platform: site.id,
      platform_label: site.label,
      model: extractModel(doc, site),
      title: extractTitle(doc, site),
      source_url: normalizeAiChatUrl(url),
      scope: 'whole',
      rounds,
      captured_at: now,
      updated_at: now,
    },
  };
}

/** 页内探测（Popup 勾选列表 / 页内按钮状态）：只读 DOM，不触发保存。 */
export function probeChatPage(doc: Document, url: string): ChatProbe | null {
  const site = detectAiChatSite(url);
  if (!site) return null;
  const turns = collectTurns(doc, site);
  const rounds = extractRoundsFromTurns(turns, site, url);
  const previews: ChatRoundPreview[] = rounds.map((round) => {
    const answerText = round.answer
      .map((block) => (block.kind === 'image' ? block.prompt ?? block.alt ?? '[图片]' : block.text))
      .join(' ');
    return {
      index: round.index,
      question: redactBlobPreview(round.question).replace(/\s+/g, ' ').slice(0, 120),
      answer: redactBlobPreview(answerText).replace(/\s+/g, ' ').slice(0, 120),
      hasImage: round.answer.some((block) => block.kind === 'image') || /!\[[^\]]*\]\(/.test(round.question),
      hasCode: round.answer.some((block) => block.kind === 'code'),
      hasTable: round.answer.some((block) => block.kind === 'table'),
      hasThinking: round.answer.some((block) => block.kind === 'thinking'),
    };
  });
  let selection = '';
  try {
    selection = (doc.defaultView?.getSelection?.()?.toString() ?? '').trim();
  } catch {
    selection = '';
  }
  return {
    site: site.id,
    siteLabel: site.label,
    title: extractTitle(doc, site),
    url: normalizeAiChatUrl(url),
    model: extractModel(doc, site),
    rounds: previews,
    imageCount: collectChatImages({
      platform: site.id,
      platform_label: site.label,
      title: '',
      source_url: normalizeAiChatUrl(url),
      scope: 'whole',
      rounds,
      captured_at: '',
      updated_at: '',
    }).length,
    ...(selection ? { selection } : {}),
  };
}

/* ------------------------------------------------------------------ */
/* 粒度切片与图片清单                                                   */
/* ------------------------------------------------------------------ */

export interface SliceChatInput {
  scope: ChatSaveScope;
  /** selected：勾选的轮次序号列表。 */
  rounds?: number[];
  /** round / answer：单轮序号。 */
  roundIndex?: number;
  /** clip：划选文本（answer 块仅含该片段）。 */
  clip?: string;
  /** 划选所属轮次（用于保留轮次序号与来源上下文）。 */
  clipRoundIndex?: number;
}

function cloneBlock(block: ChatBlock): ChatBlock {
  return { ...block };
}

function cloneRound(round: ChatRound): ChatRound {
  return { ...round, answer: round.answer.map(cloneBlock) };
}

/** 按保存粒度生成提交给核心的归档（保留原轮次序号，续存时可对齐）。 */
export function sliceChatArchive(archive: ChatArchive, input: SliceChatInput): ChatArchive {
  const base: ChatArchive = {
    ...archive,
    rounds: archive.rounds.map(cloneRound),
    scope: input.scope,
  };
  const pick = (index: number | undefined): ChatRound | null =>
    archive.rounds.find((r) => r.index === index) ?? null;
  switch (input.scope) {
    case 'whole':
      return base;
    case 'selected': {
      const wanted = new Set(input.rounds ?? []);
      return { ...base, rounds: archive.rounds.filter((r) => wanted.has(r.index)).map(cloneRound) };
    }
    case 'round': {
      const round = pick(input.roundIndex);
      return { ...base, rounds: round ? [cloneRound(round)] : [] };
    }
    case 'answer': {
      const round = pick(input.roundIndex);
      if (!round) return { ...base, rounds: [] };
      const copy = cloneRound(round);
      copy.question = '';
      return { ...base, rounds: [copy] };
    }
    case 'clip': {
      const clip = (input.clip ?? '').trim();
      const round = pick(input.clipRoundIndex ?? 0);
      return {
        ...base,
        clip,
        rounds: [
          {
            index: round?.index ?? 0,
            question: '',
            answer: clip ? [{ kind: 'paragraph', text: clip }] : [],
          },
        ],
      };
    }
    default:
      return base;
  }
}

export interface ChatImageRef {
  url: string;
  alt: string;
  prompt: string;
  width: number;
  height: number;
}

const MD_IMAGE_RE = /!\[([^\]]*)\]\(([^)\s]+)\)/g;

/** 收集归档内全部图片（AI 生成图 + 用户提问配图），按 URL 去重并保留首个 Prompt。 */
export function collectChatImages(archive: ChatArchive): ChatImageRef[] {
  const byUrl = new Map<string, ChatImageRef>();
  const add = (url: string, alt: string, prompt: string, width = 0, height = 0): void => {
    if (!url || byUrl.has(url)) {
      if (url && prompt && byUrl.has(url) && !byUrl.get(url)!.prompt) {
        byUrl.get(url)!.prompt = prompt;
      }
      return;
    }
    byUrl.set(url, { url, alt, prompt, width, height });
  };
  for (const round of archive.rounds) {
    for (const block of round.answer) {
      if (block.kind === 'image' && block.url) {
        add(block.url, block.alt ?? '', block.prompt ?? '', block.width ?? 0, block.height ?? 0);
      }
    }
    for (const match of round.question.matchAll(MD_IMAGE_RE)) {
      add(match[2]!, match[1] ?? '', '');
    }
  }
  return [...byUrl.values()];
}

/** 生成用于提交的整场/切片 Markdown（与核心 `chat::render_markdown` 规则一致）。 */
export function chatMarkdownFor(archive: ChatArchive): string {
  return renderChatMarkdown(archive);
}

export function isAiChatSiteId(value: string): value is AiChatSiteId {
  try {
    aiChatSiteConfig(value as AiChatSiteId);
    return true;
  } catch {
    return false;
  }
}

/** 按轮次序号列出当前页面的 AI 回答容器（页内按钮/划选归属定位复用同一角色配对规则）。 */
export function assistantTurnsWithIndex(
  doc: Document,
  url: string,
): Array<{ el: Element; roundIndex: number }> {
  const site = detectAiChatSite(url);
  const turns = collectTurns(doc, site);
  const { roundOf } = pairTurns(turns, site, url);
  return turns
    .filter((turn) => turn.role === 'assistant' && roundOf.has(turn.el))
    .map((turn) => ({ el: turn.el, roundIndex: roundOf.get(turn.el)! }));
}

const STREAMING_STOP_SELECTORS = [
  'button[data-testid="stop-button"]',
  'button[aria-label*="停止"]',
  'button[aria-label*="Stop"]',
  '.stop-generating',
  '[data-testid="stop-generating"]',
  '.ds-stop-button',
  '.ds-loading',
  '[data-streaming="true"]',
  '[data-generating="true"]',
].join(',');

/** 当前页面是否仍在流式生成回答（用于保存前等待/提示，避免存下半截）。 */
export function isStreamingDocument(doc: Document): boolean {
  const stop = doc.querySelector(STREAMING_STOP_SELECTORS);
  if (stop && !isHidden(stop)) return true;
  const status = doc.querySelector('[role="status"], [aria-live="polite"]');
  if (status && /(?:正在生成|正在思考|生成中|thinking|generating)/i.test(status.textContent ?? '')) {
    return true;
  }
  return false;
}
