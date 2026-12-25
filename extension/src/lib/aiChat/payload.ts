/**
 * AI 对话归档 → 本地桥 `article`/`images` 载荷（复用现有采集与图片本地化链路）。
 */
import type { ArticleCapturePayload, ImagesCapturePayload } from '../types';
import { buildImagesPayload, readMinutes, sourceFromPage, type CaptureOptions } from '../payload';
import { collectChatImages, type ChatImageRef } from './extract';
import { promptNoteOf } from './images';
import { chatPlainText, renderChatMarkdown } from './render';
import type { ChatArchive } from './types';

export interface BuiltChatPayload {
  payload: ArticleCapturePayload;
  markdown: string;
  text: string;
}

/** 整场/勾选/单轮/单回答/片段归档 → 文章载荷（结构化 `chat` 随 article 提交）。 */
export function buildAiChatPayload(archive: ChatArchive, options: CaptureOptions = {}): BuiltChatPayload {
  const markdown = renderChatMarkdown(archive);
  const text = chatPlainText(archive);
  const source = sourceFromPage(archive.source_url, archive.title);
  source.title = archive.title.trim() || archive.title || source.title;
  source.excerpt = text.replace(/\s+/g, ' ').trim().slice(0, 200) || null;
  const images = collectChatImages(archive).map((image) => ({
    url: image.url,
    role: 'inline' as const,
    ...(image.alt ? { alt: image.alt } : {}),
    ...(image.prompt ? { caption: `Prompt：${image.prompt}` } : {}),
  }));
  const payload: ArticleCapturePayload = {
    kind: 'article',
    source,
    article: {
      markdown,
      html: '',
      text,
      reading_min: readMinutes(text),
      chat: archive,
    },
    images,
  };
  if (options.tags && options.tags.length > 0) payload.tags = options.tags;
  if (options.folders && options.folders.length > 0) payload.folders = options.folders;
  if (options.note && options.note.trim()) payload.note = options.note.trim();
  if (options.siteIcon) payload.site_icon = options.siteIcon;
  return { payload, markdown, text };
}

/** 单张 AI 生成图/对话配图 → 图库图片载荷；Prompt 写入备注（复用现有图库备注能力）。 */
export function buildAiChatImagePayload(
  archive: ChatArchive,
  image: ChatImageRef,
  options: CaptureOptions = {},
): ImagesCapturePayload {
  const source = sourceFromPage(archive.source_url, archive.title || archive.platform_label);
  const promptNote = promptNoteOf(image);
  const mergedOptions: CaptureOptions = {
    ...options,
    ...(promptNote
      ? { note: options.note && options.note.trim() ? `${promptNote}\n${options.note.trim()}` : promptNote }
      : {}),
  };
  return buildImagesPayload(
    source,
    [
      {
        url: image.url,
        alt: image.alt,
        caption: image.prompt ? `Prompt：${image.prompt}` : '',
        width: image.width,
        height: image.height,
      },
    ],
    'inline',
    mergedOptions,
  );
}
