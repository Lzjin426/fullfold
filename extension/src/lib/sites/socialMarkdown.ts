/**
 * 轻量 Markdown 工具：给站点适配器生成离线快照 HTML 与纯文本摘录。
 * 只处理常见块级/行内语法且全程转义，绝不把页面原样 HTML 直接拼进快照。
 */

export function escapeHtmlText(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function escapeAttr(value: string): string {
  return escapeHtmlText(value).replace(/`/g, '&#96;');
}

function safeHref(raw: string): string | null {
  const value = raw.trim();
  if (!value || /^(?:javascript|data|blob|vbscript):/i.test(value)) return null;
  try {
    const parsed = new URL(value, 'https://example.invalid');
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'mailto:'
      ? value
      : null;
  } catch {
    return null;
  }
}

function inlineHtml(text: string): string {
  const slots: string[] = [];
  const stash = (html: string): string => {
    const token = `\u0000${slots.length}\u0000`;
    slots.push(html);
    return token;
  };
  let out = text.replace(/`([^`\n]+)`/g, (_match, code: string) =>
    stash(`<code>${escapeHtmlText(code)}</code>`),
  );
  out = out.replace(/!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g, (_match, alt: string, url: string) => {
    const href = safeHref(url);
    return href ? stash(`<img src="${escapeAttr(href)}" alt="${escapeAttr(alt)}" loading="eager">`) : _match;
  });
  out = out.replace(/\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g, (_match, label: string, url: string) => {
    const href = safeHref(url);
    return href
      ? stash(`<a href="${escapeAttr(href)}">${escapeHtmlText(label)}</a>`)
      : escapeHtmlText(label);
  });
  out = out.replace(
    /(\bhttps?:\/\/[^\s<）)】]+)/g,
    (url: string) => stash(`<a href="${escapeAttr(url)}">${escapeHtmlText(url)}</a>`),
  );
  out = escapeHtmlText(out);
  out = out.replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, '$1<em>$2</em>');
  out = out.replace(/~~([^~\n]+)~~/g, '<del>$1</del>');
  out = out.replace(/\n/g, '<br>');
  return out.replace(/\u0000(\d+)\u0000/g, (_match, index: string) => slots[Number(index)] ?? '');
}

/** 把常见 Markdown 子集转成安全 HTML（快照正文用）；不支持的语法按纯文本转义保留。 */
export function renderSimpleMarkdownHtml(markdown: string): string {
  const lines = markdown.replace(/\r\n?/g, '\n').split('\n');
  const out: string[] = [];
  let paragraph: string[] = [];
  let quote: string[] = [];
  let list: string[] = [];
  let code: { lang: string; lines: string[] } | null = null;

  const flushParagraph = (): void => {
    if (!paragraph.length) return;
    out.push(`<p>${inlineHtml(paragraph.join('\n'))}</p>`);
    paragraph = [];
  };
  const flushQuote = (): void => {
    if (!quote.length) return;
    out.push(`<blockquote><p>${inlineHtml(quote.join('\n'))}</p></blockquote>`);
    quote = [];
  };
  const flushList = (): void => {
    if (!list.length) return;
    out.push(`<ul>${list.map((item) => `<li>${inlineHtml(item)}</li>`).join('')}</ul>`);
    list = [];
  };
  const flushAll = (): void => {
    flushParagraph();
    flushQuote();
    flushList();
  };

  for (const raw of lines) {
    if (code) {
      if (/^```/.test(raw.trim())) {
        out.push(
          `<pre><code${code.lang ? ` class="language-${escapeAttr(code.lang)}"` : ''}>${escapeHtmlText(
            code.lines.join('\n'),
          )}</code></pre>`,
        );
        code = null;
      } else {
        code.lines.push(raw);
      }
      continue;
    }
    const fence = raw.trim().match(/^```([A-Za-z0-9_+#.-]*)\s*$/);
    if (fence) {
      flushAll();
      code = { lang: fence[1] ?? '', lines: [] };
      continue;
    }
    const trimmed = raw.trim();
    if (!trimmed) {
      flushAll();
      continue;
    }
    const heading = trimmed.match(/^(#{1,6})\s+(.+)$/);
    if (heading) {
      flushAll();
      const level = heading[1]!.length;
      out.push(`<h${level}>${inlineHtml(heading[2]!)}</h${level}>`);
      continue;
    }
    const quoted = trimmed.match(/^>\s?(.*)$/);
    if (quoted) {
      flushParagraph();
      flushList();
      quote.push(quoted[1]!);
      continue;
    }
    const item = trimmed.match(/^[-*+]\s+(.+)$/);
    if (item) {
      flushParagraph();
      flushQuote();
      list.push(item[1]!);
      continue;
    }
    flushQuote();
    flushList();
    const imageOnly = trimmed.match(/^!\[([^\]]*)\]\(([^)\s]+)\)$/);
    if (imageOnly) {
      flushParagraph();
      const href = safeHref(imageOnly[2]!);
      if (href) {
        out.push(
          `<figure><img src="${escapeAttr(href)}" alt="${escapeAttr(imageOnly[1] ?? '')}" loading="eager"></figure>`,
        );
      }
      continue;
    }
    paragraph.push(trimmed);
  }
  if (code) {
    out.push(`<pre><code>${escapeHtmlText(code.lines.join('\n'))}</code></pre>`);
  }
  flushAll();
  return out.join('\n');
}

export function markdownPlainText(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/^#{1,6}\s+/gm, '')
    .replace(/^>\s?/gm, '')
    .replace(/[*_`~]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}
