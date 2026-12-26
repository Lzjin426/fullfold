/**
 * AI 对话结构化归档 → 稳定 Markdown（与 `crates/core/src/chat.rs` 的 `render_markdown` 同规则）。
 *
 * 同对话续存时核心会用同一规则重渲染合并后的归档，旧轮次文本逐字一致，
 * 高亮/批注锚点因此可原样保留（无需靠猜测重定位）。
 */
import type { ChatArchive, ChatBlock, ChatRound } from './types';

const THINKING_SUMMARY = '思考过程 · 点击展开';

const BLOB_URL_PATTERN = String.raw`blob:(?:[a-z][a-z\d+.-]*:\/\/|null\/)[^\s()[\]<>"']+`;
const BLOB_IMAGE_RE = new RegExp(String.raw`!\[([^\]]*)\]\(\s*<?${BLOB_URL_PATTERN}>?\s*\)`, 'gi');
const BLOB_URL_RE = new RegExp(String.raw`<${BLOB_URL_PATTERN}>|\b${BLOB_URL_PATTERN}`, 'gi');

/** 摘要与预览隐藏页面临时地址，保留图片替代文字和正文格式。 */
export function redactBlobPreview(text: string): string {
  return text
    .replace(BLOB_IMAGE_RE, (_match, alt: string) => alt.trim() || '[图片]')
    .replace(BLOB_URL_RE, '')
    .trim();
}

function renderQuote(text: string): string {
  // 与核心 chat.rs render_quote 同规则：只剥行首空白后的 `>` 与紧跟空白，其余行原样加 `> `。
  return text
    .split('\n')
    .map((line) => {
      const trimmedStart = line.trimStart();
      const stripped = trimmedStart.startsWith('>') ? trimmedStart.slice(1).trimStart() : line;
      return `> ${stripped}`.trimEnd();
    })
    .join('\n');
}

export function renderChatBlock(block: ChatBlock): string {
  switch (block.kind) {
    case 'paragraph':
      return block.text.trim();
    case 'code': {
      const lang = block.lang ?? '';
      return `\`\`\`${lang}\n${block.text.replace(/\n+$/, '')}\n\`\`\``;
    }
    case 'formula':
      return `$$\n${block.text.trim()}\n$$`;
    case 'table':
      return block.text.trim();
    case 'quote':
      return renderQuote(block.text.trim());
    case 'source': {
      const url = block.url ?? '';
      if (url.trim()) {
        const rawTitle = block.title ?? '';
        const rawText = block.text ?? '';
        const title = rawTitle.trim() ? rawTitle : rawText.trim() ? rawText : url;
        return `- [${title}](${url})`;
      }
      return `- ${(block.text ?? '').trim()}`;
    }
    case 'thinking':
      return `<details>\n<summary>${THINKING_SUMMARY}</summary>\n\n${block.text.trim()}\n\n</details>`;
    case 'image': {
      const target = block.local_path || block.url || '';
      if (!target) return '';
      const image = `![${block.alt ?? ''}](${target})`;
      return block.prompt ? `${image}\n\n${renderQuote(`生成 Prompt：${block.prompt}`)}` : image;
    }
    default:
      return '';
  }
}

function renderRound(round: ChatRound): string {
  const parts: string[] = [`## 第 ${round.index + 1} 轮`];
  if (round.question.trim()) {
    parts.push('**我的提问**');
    parts.push(round.question.trim());
  }
  const blocks = round.answer.map(renderChatBlock).filter((part) => part.trim().length > 0);
  if (blocks.length > 0) {
    if (round.question.trim()) parts.push('**AI 回答**');
    parts.push(blocks.join('\n\n'));
  }
  return parts.join('\n\n');
}

/** 渲染归档为 Markdown；`scope = clip` 时只输出片段引用。 */
export function renderChatMarkdown(archive: ChatArchive): string {
  const title = archive.title.trim() || 'AI 对话';
  const parts: string[] = [`# ${title}`];
  if (archive.scope === 'clip') {
    const clip = (archive.clip ?? archive.rounds[0]?.answer[0]?.text ?? '').trim();
    if (clip) parts.push(renderQuote(clip));
    return parts.join('\n\n');
  }
  for (const round of archive.rounds) parts.push(renderRound(round));
  return parts.join('\n\n');
}

/** 归档纯文本（搜索/摘要用）：不含 Markdown 标记的对话正文。 */
export function chatPlainText(archive: ChatArchive): string {
  const chunks: string[] = [];
  if (archive.scope === 'clip') {
    const clip = (archive.clip ?? archive.rounds[0]?.answer[0]?.text ?? '').trim();
    if (clip) chunks.push(clip);
    return redactBlobPreview(chunks.join('\n'));
  }
  for (const round of archive.rounds) {
    if (round.question.trim()) chunks.push(round.question.trim());
    for (const block of round.answer) {
      if (block.kind === 'image') {
        if (block.alt) chunks.push(block.alt);
        if (block.prompt) chunks.push(`生成 Prompt：${block.prompt}`);
      } else if (block.text.trim()) {
        chunks.push(block.text.trim());
      }
    }
  }
  return redactBlobPreview(chunks.join('\n\n'));
}
