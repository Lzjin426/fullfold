/**
 * Telegram 公开网页轻量识别（提取器与页内按钮共用）。
 *
 * 仅支持两种可准确定位公开内容的形态：
 * - `t.me/s/<channel>`（频道公开预览，每条消息可独立定位）；
 * - `t.me/<channel>/<id>?embed=1`（公开单条嵌入）。
 * 普通 `t.me/<channel>/<id>` 只是唤起 Telegram 的壳，不保存、不挂按钮。
 */

export type TelegramUrlKind = 'preview' | 'embed' | 'shell';

export interface TelegramUrlInfo {
  kind: TelegramUrlKind;
  channel: string;
  postId: string | null;
}

const RESERVED_CHANNELS = new Set([
  's',
  'c',
  'joinchat',
  'addstickers',
  'addemoji',
  'addlist',
  'proxy',
  'share',
  'iv',
  'socks',
  'login',
  'setlanguage',
  'confirmphone',
  'bg',
  'apps',
  'blog',
  'faq',
  'contact',
]);

function parse(url: string): URL | null {
  try {
    return new URL(url);
  } catch {
    return null;
  }
}

export function parseTelegramUrl(url: string): TelegramUrlInfo | null {
  const u = parse(url);
  if (!u) return null;
  const host = u.hostname.toLowerCase();
  if (host !== 't.me' && host !== 'telegram.me' && host !== 'telegram.dog') return null;
  const parts = u.pathname.split('/').filter(Boolean).map((part) => decodeURIComponent(part));
  if (parts.length === 0) return null;
  if (parts[0] === 's') {
    const channel = parts[1] ?? '';
    if (!/^[A-Za-z0-9_]{3,64}$/.test(channel)) return null;
    if (parts.length >= 3 && /^\d+$/.test(parts[2] ?? '')) {
      return { kind: 'preview', channel, postId: parts[2]! };
    }
    return { kind: 'preview', channel, postId: null };
  }
  const channel = parts[0] ?? '';
  if (RESERVED_CHANNELS.has(channel.toLowerCase())) return null;
  if (!/^[A-Za-z0-9_]{3,64}$/.test(channel)) return null;
  if (parts.length === 1) return { kind: 'shell', channel, postId: null };
  if (!/^\d+$/.test(parts[1] ?? '')) return null;
  if (parts.length > 2) return null;
  const postId = parts[1]!;
  const embed = u.searchParams.get('embed');
  if (embed === '1') return { kind: 'embed', channel, postId };
  return { kind: 'shell', channel, postId };
}

export function isTelegramPreviewUrl(url: string): boolean {
  return parseTelegramUrl(url)?.kind === 'preview';
}

export function isTelegramEmbedUrl(url: string): boolean {
  return parseTelegramUrl(url)?.kind === 'embed';
}

export function isTelegramPublicMessageUrl(url: string): boolean {
  const info = parseTelegramUrl(url);
  return info?.kind === 'preview' || info?.kind === 'embed';
}

export function isTelegramShellUrl(url: string): boolean {
  return parseTelegramUrl(url)?.kind === 'shell';
}

/** 单条消息元素上的 `data-post="channel/id"` 解析。 */
export function parseTelegramDataPost(raw: string | null | undefined): { channel: string; id: string } | null {
  const match = (raw ?? '').trim().match(/^([A-Za-z0-9_]+)\/(\d+)$/);
  if (!match) return null;
  return { channel: match[1]!, id: match[2]! };
}

/** 当前页面可直接定位的消息节点（预览页全部消息或精确匹配的带 ID 消息，嵌入页唯一匹配消息）。 */
export function telegramMessageElements(doc: Document, url: string): Element[] {
  const info = parseTelegramUrl(url);
  if (!info || info.kind === 'shell') return [];
  const matchesPost = (el: Element): boolean => {
    const parsed = parseTelegramDataPost(el.getAttribute('data-post'));
    if (!parsed || !info.postId) return false;
    return (
      parsed.channel.toLowerCase() === info.channel.toLowerCase() && parsed.id === info.postId
    );
  };
  if (info.kind === 'embed') {
    return Array.from(doc.querySelectorAll('.tgme_widget_message[data-post]')).filter(matchesPost);
  }
  const scoped = Array.from(
    doc.querySelectorAll(
      '.tgme_channel_history .tgme_widget_message[data-post], ' +
        '.js-message_history .tgme_widget_message[data-post], ' +
        'main .tgme_widget_message[data-post]',
    ),
  );
  const all =
    scoped.length > 0
      ? scoped
      : Array.from(doc.querySelectorAll('.tgme_widget_message[data-post]'));
  if (!info.postId) return all;
  return all.filter(matchesPost);
}
