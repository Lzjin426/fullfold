/**
 * Telegram 公开网页适配器：频道预览 t.me/s/<channel> 与公开单帖 t.me/<channel>/<id>?embed=1。
 *
 * - 一条消息一份剪藏：频道预览也只解析被点击的那条消息，绝不带聊天列表、推荐频道或其它消息；
 * - 沿用 X 短帖阅读样式：频道名、头像、时间、正文、原序媒体与链接预览；
 * - 普通 t.me/<channel>/<id> 只是唤起 Telegram 的应用壳，明确拒绝保存。
 */
import { t, tf } from '../i18n';
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { buildSnapshotDocument } from '../snapshot';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  attachSiteSnapshot,
  buildSnapshotShell,
  escapeSnapshotHtml,
} from './socialSnapshot';
import {
  parseTelegramDataPost,
  parseTelegramUrl,
  telegramMessageElements,
} from './telegramDetect';
import { textOf, absoluteHttpUrl } from './articleSite';
import { markdownPlainText } from './socialMarkdown';
import type { SiteAdapter, SiteProbeResult } from './types';

export interface TelegramMessage {
  channel: string;
  id: string;
  channelName: string | null;
  author: string | null;
  authorAvatarUrl: string | null;
  publishedAt: string | null;
  title: string;
  markdown: string;
  text: string;
  textHtml: string;
  mediaHtml: string;
  excerpt: string | null;
  images: string[];
  sourceUrl: string;
}

function styleBackgroundUrl(el: Element | null): string | null {
  if (!el) return null;
  const style = el.getAttribute('style') ?? '';
  const match = style.match(/background-image\s*:\s*url\(\s*(['"]?)(.*?)\1\s*\)/i);
  return match?.[2]?.trim() || null;
}

function absoluteUrl(raw: string | null | undefined, base: string): string | null {
  return absoluteHttpUrl(raw ?? '', base);
}

function escapeInlineMarkdown(value: string): string {
  return value.replace(/([\\`*_{}\[\]<>])/g, '\\$1');
}

function telegramInlineMarkdown(root: Element, base: string): string {
  const walk = (node: Node): string => {
    if (node.nodeType === 3) return escapeInlineMarkdown(node.textContent ?? '');
    if (node.nodeType !== 1) return '';
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (tag === 'br') return '\n';
    if (tag === 'script' || tag === 'style' || tag === 'svg' || tag === 'button') return '';
    if (tag === 'img') return (el.getAttribute('alt') ?? '').trim();
    const inner = Array.from(el.childNodes).map(walk).join('');
    if (tag === 'pre') {
      const code = (el.textContent ?? '').replace(/\r\n?/g, '\n').replace(/\n+$/, '');
      return `\n\`\`\`\n${code}\n\`\`\`\n`;
    }
    if (tag === 'code') {
      const value = (el.textContent ?? '').trim();
      return value ? `\`${value}\`` : '';
    }
    if (tag === 'b' || tag === 'strong') {
      const value = inner.trim();
      return value ? `**${value}**` : '';
    }
    if (tag === 'i' || tag === 'em') {
      const value = inner.trim();
      return value ? `*${value}*` : '';
    }
    if (tag === 's' || tag === 'del' || tag === 'strike') {
      const value = inner.trim();
      return value ? `~~${value}~~` : '';
    }
    if (tag === 'a') {
      const href = absoluteUrl(el.getAttribute('href'), base);
      const label = inner.trim() || (href ? escapeInlineMarkdown(href) : '');
      if (!href || !label) return inner;
      return `[${label}](${href})`;
    }
    if (tag === 'blockquote') {
      const value = inner
        .split('\n')
        .map((line) => `> ${line}`.trimEnd())
        .join('\n');
      return `\n${value}\n`;
    }
    return inner;
  };
  return Array.from(root.childNodes)
    .map(walk)
    .join('')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** 文本 DOM 的安全快照 HTML：去掉脚本/事件/内联样式，链接绝对化。 */
function sanitizeTelegramTextHtml(root: Element, base: string): string {
  const clone = root.cloneNode(true) as Element;
  for (const el of Array.from(clone.querySelectorAll('script, style, svg, button, form, input, textarea'))) {
    el.remove();
  }
  for (const el of Array.from(clone.querySelectorAll('*'))) {
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on') || name === 'style' || name === 'target' || name === 'id') {
        el.removeAttribute(attr.name);
      }
    }
    if (el.tagName.toLowerCase() === 'a') {
      const href = absoluteUrl(el.getAttribute('href'), base);
      if (href) el.setAttribute('href', href);
      else el.removeAttribute('href');
    }
  }
  return clone.innerHTML;
}

interface TelegramMedia {
  images: string[];
  markdownBlocks: string[];
  htmlBlocks: string[];
}

const TELEGRAM_MEDIA_SELECTOR = [
  '.tgme_widget_message_photo_wrap',
  '.tgme_widget_message_video_player',
  '.tgme_widget_message_roundvideo_player',
  '.tgme_widget_message_sticker',
  '.tgme_widget_message_document_wrap',
  '.tgme_widget_message_location_wrap',
  '.tgme_widget_message_poll',
].join(', ');

function collectTelegramMedia(
  messageEl: Element,
  base: string,
  canonicalUrl: string,
): TelegramMedia {
  const images: string[] = [];
  const markdownBlocks: string[] = [];
  const htmlBlocks: string[] = [];
  const mediaEls = Array.from(messageEl.querySelectorAll(TELEGRAM_MEDIA_SELECTOR)).filter(
    (el) => !el.closest('.tgme_widget_message_link_preview, .tgme_widget_message_reply'),
  );
  let imageIndex = 0;
  for (const media of mediaEls) {
    if (media.matches('.tgme_widget_message_photo_wrap')) {
      const raw =
        styleBackgroundUrl(media) ??
        media.querySelector('img')?.getAttribute('src') ??
        '';
      const url = absoluteUrl(raw, base);
      if (!url) continue;
      images.push(url);
      imageIndex += 1;
      markdownBlocks.push(`![图片 ${imageIndex}](${url})`);
      htmlBlocks.push(
        `<figure><img src="${escapeSnapshotHtml(url)}" alt="${escapeSnapshotHtml(
          tf('图片 {0}', imageIndex),
        )}" loading="eager"></figure>`,
      );
      continue;
    }
    if (
      media.matches(
        '.tgme_widget_message_video_player, .tgme_widget_message_roundvideo_player',
      )
    ) {
      const thumb = media.querySelector('.tgme_widget_message_video_thumb, .tgme_widget_message_roundvideo_thumb');
      const poster = absoluteUrl(styleBackgroundUrl(thumb) ?? styleBackgroundUrl(media), base);
      const href =
        absoluteUrl(media.getAttribute('href'), base) ??
        (media.matches('a[href]') ? absoluteUrl(media.getAttribute('href'), base) : null) ??
        canonicalUrl;
      if (poster) {
        images.push(poster);
        imageIndex += 1;
        markdownBlocks.push(`![${tf('视频封面 {0}', imageIndex)}](${poster})`);
        htmlBlocks.push(
          `<figure><img src="${escapeSnapshotHtml(poster)}" alt="${escapeSnapshotHtml(
            tf('视频封面 {0}', imageIndex),
          )}" loading="eager"><figcaption><a href="${escapeSnapshotHtml(href ?? canonicalUrl)}">${escapeSnapshotHtml(
            t('查看原视频'),
          )}</a></figcaption></figure>`,
        );
      } else {
        htmlBlocks.push(
          `<figure><figcaption><a href="${escapeSnapshotHtml(href ?? canonicalUrl)}">${escapeSnapshotHtml(
            t('查看原视频'),
          )}</a></figcaption></figure>`,
        );
      }
      markdownBlocks.push(`[${t('查看原视频')}](${href ?? canonicalUrl})`);
      continue;
    }
    const link =
      absoluteUrl(media.getAttribute('href'), base) ??
      absoluteUrl(media.querySelector('a[href]')?.getAttribute('href'), base) ??
      canonicalUrl;
    markdownBlocks.push(`[${t('查看原媒体')}](${link})`);
    htmlBlocks.push(
      `<p><a href="${escapeSnapshotHtml(link)}">${escapeSnapshotHtml(t('查看原媒体'))}</a></p>`,
    );
  }
  return { images, markdownBlocks, htmlBlocks };
}

function parseLinkPreview(
  messageEl: Element,
  base: string,
  canonicalUrl: string,
): { markdown: string; html: string; image: string | null } | null {
  const preview = messageEl.querySelector('.tgme_widget_message_link_preview');
  if (!preview) return null;
  const href = absoluteUrl(preview.getAttribute('href'), base) ?? canonicalUrl;
  const siteName = textOf(preview.querySelector('.link_preview_site_name'));
  const title = textOf(preview.querySelector('.link_preview_title'));
  const description = textOf(preview.querySelector('.link_preview_description'));
  const imageEl = preview.querySelector('.link_preview_image');
  const image = absoluteUrl(styleBackgroundUrl(imageEl), base);
  const label = title || siteName || href;
  const lines: string[] = [];
  const head = siteName ? `**${siteName.replace(/([\\`*_{}\[\]<>])/g, '\\$1')}**` : `**${t('链接预览')}**`;
  lines.push(head);
  if (title) lines.push(`[${title.replace(/([\\`*_{}\[\]<>])/g, '\\$1')}](${href})`);
  else lines.push(`[${href}](${href})`);
  if (description) lines.push(description.replace(/([\\`*_{}\[\]<>])/g, '\\$1'));
  if (image) lines.push(`![${label.replace(/([\\`*_{}\[\]<>])/g, '\\$1')}](${image})`);
  const markdown = lines
    .map((line) => `> ${line}`)
    .join('\n>\n');
  const htmlParts = [
    siteName ? `<strong>${escapeSnapshotHtml(siteName)}</strong>` : `<strong>${escapeSnapshotHtml(t('链接预览'))}</strong>`,
    `<p><a href="${escapeSnapshotHtml(href)}">${escapeSnapshotHtml(title || href)}</a></p>`,
    description ? `<p>${escapeSnapshotHtml(description)}</p>` : '',
    image
      ? `<img src="${escapeSnapshotHtml(image)}" alt="${escapeSnapshotHtml(title || siteName)}" loading="eager">`
      : '',
  ].filter(Boolean);
  return {
    markdown,
    html: `<blockquote>${htmlParts.join('')}</blockquote>`,
    image,
  };
}

function parseReplyQuote(
  messageEl: Element,
): { markdown: string; html: string } | null {
  const reply = messageEl.querySelector('.tgme_widget_message_reply');
  if (!reply) return null;
  const author = textOf(reply.querySelector('.tgme_widget_message_author, .tgme_widget_message_owner_name'));
  const text = textOf(reply.querySelector('.tgme_widget_message_text, .tgme_widget_message_metatext'));
  if (!author && !text) return null;
  const head = author ? `**${t('回复')} ${author.replace(/([\\`*_{}\[\]<>])/g, '\\$1')}**` : `**${t('回复')}**`;
  const lines = [head];
  if (text) lines.push(text.replace(/([\\`*_{}\[\]<>])/g, '\\$1'));
  const markdown = lines.map((line) => `> ${line}`).join('\n>\n');
  const html = `<blockquote>${lines
    .map((line) => `<p>${escapeSnapshotHtml(line.replace(/^\*\*(.*)\*\*$/, '$1'))}</p>`)
    .join('')}</blockquote>`;
  return { markdown, html };
}

/** 解析单条 Telegram 公开消息节点（不读取相邻消息/聊天列表）。 */
export function parseTelegramMessage(
  messageEl: Element,
  doc: Document,
  pageUrl: string,
): TelegramMessage | null {
  if (!messageEl.matches('.tgme_widget_message[data-post]')) return null;
  const dataPost = parseTelegramDataPost(messageEl.getAttribute('data-post'));
  if (!dataPost) return null;
  const base = doc.baseURI || pageUrl;
  const channelName = textOf(doc.querySelector('.tgme_channel_info_header_title')) || null;
  const author =
    textOf(messageEl.querySelector('.tgme_widget_message_owner_name')) ||
    channelName ||
    dataPost.channel;
  const avatarImg =
    messageEl.querySelector('.tgme_widget_message_user_photo img') ??
    doc.querySelector('.tgme_channel_info_header img');
  const authorAvatarUrl = absoluteUrl(avatarImg?.getAttribute('src'), base);
  const timeEl =
    messageEl.querySelector('.tgme_widget_message_date time[datetime]') ??
    messageEl.querySelector('time[datetime]');
  const publishedAt = timeEl?.getAttribute('datetime')?.trim() || textOf(timeEl) || null;
  const textEl = messageEl.querySelector('.tgme_widget_message_text, .tgme_widget_message_metatext');
  const textMarkdown = textEl ? telegramInlineMarkdown(textEl, base) : '';
  const textHtml = textEl ? sanitizeTelegramTextHtml(textEl, base) : '';
  const canonicalUrl = `https://t.me/${dataPost.channel}/${dataPost.id}`;
  const media = collectTelegramMedia(messageEl, base, canonicalUrl);
  const preview = parseLinkPreview(messageEl, base, canonicalUrl);
  const reply = parseReplyQuote(messageEl);
  if (!textMarkdown && media.markdownBlocks.length === 0 && !preview) return null;
  const parts: string[] = [];
  if (reply) parts.push(reply.markdown);
  if (textMarkdown) parts.push(textMarkdown);
  if (media.markdownBlocks.length > 0) parts.push(media.markdownBlocks.join('\n\n'));
  if (preview) parts.push(preview.markdown);
  const markdown = parts.join('\n\n').trim();
  const plain = markdownPlainText(markdown);
  const plainTitle = markdownPlainText(textMarkdown).slice(0, 120);
  const title = (plainTitle || `${author} · ${dataPost.id}`).trim();
  const images = [...media.images];
  if (preview?.image && !images.includes(preview.image)) images.push(preview.image);
  const mediaHtmlParts = [
    textHtml ? `<div class="fullfold-telegram-text">${textHtml}</div>` : '',
    ...media.htmlBlocks,
    preview?.html ?? '',
  ].filter(Boolean);
  return {
    channel: dataPost.channel,
    id: dataPost.id,
    channelName,
    author,
    authorAvatarUrl,
    publishedAt,
    title,
    markdown,
    text: plain,
    textHtml,
    mediaHtml: `${reply?.html ?? ''}${mediaHtmlParts.join('\n')}`,
    excerpt: plain.slice(0, 160) || null,
    images,
    sourceUrl: canonicalUrl,
  };
}

export function buildTelegramSnapshotDocument(
  doc: Document,
  pageUrl: string,
  message: TelegramMessage,
): ReturnType<typeof buildSnapshotDocument> {
  const bodyHtml = `<div class="fullfold-telegram-message" data-fullfold-telegram-post="${escapeSnapshotHtml(
    `${message.channel}/${message.id}`,
  )}">${message.mediaHtml}</div>`;
  const shell = buildSnapshotShell({
    site: 'Telegram',
    title: message.channelName ?? message.author ?? message.channel,
    author: message.author,
    publishedAt: message.publishedAt,
    sourceUrl: message.sourceUrl,
    bodyHtml,
    footNote: t('仅保存这一条公开消息，聊天列表与推荐频道未收录。'),
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml: shell,
    fallbackCss: SOCIAL_SNAPSHOT_FALLBACK_CSS,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
    documentTitle: message.title,
  });
}

export function renderTelegramArticle(
  doc: Document,
  pageUrl: string,
  message: TelegramMessage,
): ExtractedArticle {
  const article: ExtractedArticle = {
    title: message.title,
    author: message.author,
    published_at: message.publishedAt,
    excerpt: message.excerpt,
    site: 't.me',
    cover: message.images[0] ?? null,
    markdown: message.markdown,
    html: message.mediaHtml,
    text: message.text,
    inlineImages: message.images,
    wordCount: message.text.length,
    sourceUrl: message.sourceUrl,
    ...(message.authorAvatarUrl ? { authorAvatarUrl: message.authorAvatarUrl } : {}),
  };
  try {
    attachSiteSnapshot(article, buildTelegramSnapshotDocument(doc, pageUrl, message));
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] Telegram 快照生成失败，仅保留纯净阅读：{0}', detail));
  }
  return article;
}

/** 只解析指定单条消息（页内按钮目标 / 嵌入单帖）。 */
export function parseTelegramInlineMessage(
  doc: Document,
  pageUrl: string,
  target: Element | null,
): TelegramMessage | null {
  const messageEl =
    target?.matches('.tgme_widget_message[data-post]')
      ? target
      : target?.querySelector('.tgme_widget_message[data-post]') ??
        target?.closest('.tgme_widget_message[data-post]') ??
        null;
  if (!messageEl || !messageEl.isConnected) return null;
  return parseTelegramMessage(messageEl, doc, pageUrl);
}

export const telegramSiteAdapter: SiteAdapter = {
  id: 'telegram',
  siteLabel: 'Telegram',
  matchUrl: (url) => parseTelegramUrl(url) !== null,
  probe: (doc, url): SiteProbeResult | null => {
    const info = parseTelegramUrl(url);
    if (!info) return null;
    if (info.kind === 'shell') {
      return {
        siteId: 'telegram',
        siteLabel: 'Telegram',
        pageKind: 'shell',
        badgeText: t('已识别：Telegram 唤起页'),
        description: t('这是 Telegram 唤起页，不保存；请使用公开单帖嵌入链接或频道预览页的页内按钮。'),
        preferredTab: 'article',
      };
    }
    const messages = telegramMessageElements(doc, url);
    if (messages.length === 0) {
      return {
        siteId: 'telegram',
        siteLabel: 'Telegram',
        pageKind: info.kind === 'preview' ? 'preview' : 'post',
        badgeText: t('已识别：Telegram'),
        description: t('没有找到可保存的 Telegram 公开消息，请刷新页面后重试。'),
        preferredTab: 'article',
      };
    }
    if (info.kind === 'preview' && !info.postId) {
      return {
        siteId: 'telegram',
        siteLabel: 'Telegram',
        pageKind: 'preview',
        badgeText: t('已识别：Telegram 频道预览'),
        description: t('频道预览请在具体消息上点页内保存按钮，一次只保存这一条。'),
        preferredTab: 'article',
        imageCountHint: messages.length,
      };
    }
    const message = parseTelegramMessage(messages[0]!, doc, url);
    if (!message) {
      return {
        siteId: 'telegram',
        siteLabel: 'Telegram',
        pageKind: 'post',
        badgeText: t('已识别：Telegram'),
        description: t('没有找到可保存的 Telegram 公开消息，请刷新页面后重试。'),
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'telegram',
      siteLabel: 'Telegram',
      pageKind: 'post',
      badgeText: t('已识别：Telegram 公开单帖'),
      description: t('只保存这条公开消息的频道、时间、正文、媒体与链接；聊天列表与推荐频道不进正文。'),
      preferredTab: 'article',
      imageCountHint: message.images.length,
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    const info = parseTelegramUrl(url);
    if (!info) return { ok: false, error: t('不是可识别的 Telegram 页面。') };
    if (info.kind === 'shell') {
      return {
        ok: false,
        error: t('这是 Telegram 唤起页，不保存；请使用公开单帖嵌入链接或频道预览页的页内按钮。'),
      };
    }
    if (info.kind === 'preview' && !info.postId) {
      return { ok: false, error: t('频道预览请在具体消息上点页内保存按钮，一次只保存这一条。') };
    }
    const messages = telegramMessageElements(doc, url);
    const message = messages[0] ? parseTelegramMessage(messages[0], doc, url) : null;
    if (!message) {
      return { ok: false, error: t('没有找到可保存的 Telegram 公开消息，请刷新页面后重试。') };
    }
    return { ok: true, article: renderTelegramArticle(doc, url, message) };
  },
};
