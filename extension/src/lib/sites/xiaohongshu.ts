import { t, tf } from '../i18n';
/**
 * 小红书专项适配：
 * - 主数据源是主世界实时 __INITIAL_STATE__.note.noteDetailMap[noteId]，必须校验 ID 防 SPA 串页；
 * - ID 不匹配 / 状态缺失时降级到笔记主体活 DOM，绝不读评论区与推荐流；
 * - 轮播图优先 WB_DFT / urlDefault，保留原始签名路径，只有明确水印参数才清洗；
 * - 图文笔记输出正文 + 全套高清图 + 话题，html 为空（不生成残缺快照）；
 * - 视频笔记保留标题、文案、话题和图片，视频交由附件处理。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { extractArticleMeta } from '../articleMeta';
import { applyArticleMeta } from '../articleMetaFormat';
import type { CollectedPageImage } from '../collect';
import type { ExtractedVideo } from '../inlineVideo';
import { isHttpMediaUrl, videoTag } from '../inlineVideo';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildXhsSnapshotDocument } from './xhsSnapshot';
import { upgradeXiaohongshuImageUrl } from '../imageResolve';
import { cleanXhsUrl, xhsPrivateOpenUrl } from './xhsUrl';

export { upgradeXiaohongshuImageUrl };

export type XhsPageKind = 'note' | 'list';

/** 小红书视频笔记（主世界 `note.video` 或活 DOM 播放器）。 */
export interface XhsVideo {
  /** H.264 无水印 `masterUrl` 等 http(s) 直链；拿不到时缺省。 */
  mediaUrl: string | null;
  /** 高清封面（`imageList[0]` 或 `<video poster>`）。 */
  poster: string | null;
  durationMs: number | null;
  width: number | null;
  height: number | null;
}

export interface XhsNote {
  noteId: string;
  title: string;
  desc: string;
  author: string | null;
  /** 作者头像（主世界 `user.avatar` 或作者区头像）；拿不到或缺省为 null。 */
  authorAvatarUrl?: string | null;
  publishedAt: string | null;
  tags: string[];
  images: string[];
  isVideo: boolean;
  /** 视频笔记的原位视频；图文笔记为 null。 */
  video: XhsVideo | null;
  /** 实况笔记：轮播图原图 URL → 该图对应的伴生短视频直链。 */
  liveVideos?: Record<string, string>;
}

const NOTE_ID_RE = /(?:explore|discovery\/item)\/([0-9a-f]{16,32})|\/user\/profile\/[^/]+\/([0-9a-f]{16,32})/i;

export function xhsNoteId(url: string): string | null {
  try {
    const u = new URL(url);
    if (!/(^|\.)xiaohongshu\.com$/i.test(u.hostname)) return null;
    const match = u.pathname.match(NOTE_ID_RE);
    return match ? match[1] || match[2] || null : null;
  } catch {
    return null;
  }
}

export function isXhsUrl(url: string): boolean {
  try {
    return /(^|\.)xiaohongshu\.com$/i.test(new URL(url).hostname);
  } catch {
    return false;
  }
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

const XHS_INLINE_TAG_RE = /#([^#\n\[\]]+)\[话题\]#/g;

function cleanDesc(desc: string): string {
  // 话题统一收进独立末行，正文里不再保留重复的 `#话题[话题]#` 标记。
  return desc
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]*#[^#\n\[\]]+\[话题\]#[ \t]*/g, ' ')
    .split('\n')
    .map((line) => line.replace(/[ \t\u00a0]+/g, ' ').trim())
    .filter((line, index, lines) => line.length > 0 || (index > 0 && index < lines.length - 1 && lines[index - 1].length > 0))
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** 小红书页面与笔记时间行都按北京时间（UTC+08:00）展示日期。 */
const XHS_UTC_OFFSET_MS = 8 * 60 * 60 * 1000;

function xhsDateFromMs(ms: number): string {
  return new Date(ms + XHS_UTC_OFFSET_MS).toISOString().slice(0, 10);
}

function dateFromMs(value: unknown): string | null {
  const ms = Number(value);
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return null;
  // 不能按 UTC 切日期：北京时间 00:00–08:00 发布的笔记会因此早一天。
  return xhsDateFromMs(ms);
}

function imageUrlFromStateEntry(raw: unknown): string | null {
  const image = (raw ?? {}) as Record<string, unknown>;
  const info = Array.isArray(image.infoList) ? image.infoList : [];
  const dft = info.find((candidate) => {
    const scene = (candidate as Record<string, unknown>).imageScene;
    return typeof scene === 'string' && scene.toUpperCase() === 'WB_DFT';
  }) as Record<string, unknown> | undefined;
  const url =
    dft?.url ??
    image.urlDefault ??
    image.urlPre ??
    (image.url as string | undefined) ??
    '';
  return typeof url === 'string' && url.trim() ? upgradeXiaohongshuImageUrl(url.trim()) : null;
}

/** 120×120 这类小方图是页面头像/装饰资源，不是笔记正文轮播图。 */
function isTinyStateImageEntry(raw: unknown): boolean {
  const image = (raw ?? {}) as Record<string, unknown>;
  const infoList = Array.isArray(image.infoList) ? image.infoList : [];
  const dft = infoList.find((candidate) => {
    const scene = (candidate as Record<string, unknown>).imageScene;
    return typeof scene === 'string' && scene.toUpperCase() === 'WB_DFT';
  }) as Record<string, unknown> | undefined;
  const width = Number(image.width ?? dft?.width ?? 0);
  const height = Number(image.height ?? dft?.height ?? 0);
  return width > 0 && height > 0 && width <= 120 && height <= 120;
}

function imagesFromState(note: Record<string, unknown>): string[] {
  const list = Array.isArray(note.imageList) ? note.imageList : [];
  const out: string[] = [];
  for (const raw of list) {
    if (isTinyStateImageEntry(raw)) continue;
    const url = imageUrlFromStateEntry(raw);
    if (url) out.push(url);
  }
  return Array.from(new Set(out));
}

/** 小红书实况图（livePhoto）伴生短视频：从 imageList 条目的 stream / video 树取 H.264 直链。 */
function liveVideoUrlFromStateEntry(raw: unknown): string | null {
  const image = (raw ?? {}) as Record<string, unknown>;
  const isLive =
    image.livePhoto === true ||
    image.isLivePhoto === true ||
    (typeof image.livePhoto === 'object' && image.livePhoto !== null) ||
    image.livePhotoInfo != null ||
    image.livePhotoVideo != null;
  if (!isLive) return null;
  const videoContainers: Array<Record<string, unknown>> = [
    image.livePhoto,
    image.livePhotoInfo,
    image.livePhotoVideo,
    image.liveVideo,
    image.video,
  ].filter((item): item is Record<string, unknown> => typeof item === 'object' && item !== null);
  // 顶层 stream 可能是真实视频流字段；但顶层 `url` / `urlDefault` 是静态图地址，
  // 绝不能在流缺失时回退当成实况伴生视频。
  for (const container of [...videoContainers, image]) {
    const media = container.media as Record<string, unknown> | undefined;
    const streams = [container.stream, media?.stream].filter(
      (item): item is Record<string, unknown> => typeof item === 'object' && item !== null,
    );
    for (const stream of streams) {
      for (const codec of ['h264', 'h265', 'h266', 'av1']) {
        const list = stream[codec];
        const first = Array.isArray(list)
          ? (list[0] as Record<string, unknown> | undefined)
          : undefined;
        const url = first?.masterUrl ?? first?.url ?? first?.backupUrl;
        if (isHttpMediaUrl(url)) return String(url).trim();
      }
    }
  }
  for (const container of videoContainers) {
    for (const key of ['masterUrl', 'videoUrl']) {
      const url = container[key];
      if (isHttpMediaUrl(url)) return String(url).trim();
    }
  }
  return null;
}

function liveVideosFromState(note: Record<string, unknown>): Record<string, string> {
  const list = Array.isArray(note.imageList) ? note.imageList : [];
  const out: Record<string, string> = {};
  for (const raw of list) {
    const imageUrl = imageUrlFromStateEntry(raw);
    const videoUrl = liveVideoUrlFromStateEntry(raw);
    if (imageUrl && videoUrl && !out[imageUrl]) out[imageUrl] = videoUrl;
  }
  return out;
}

function cleanAvatarUrl(raw: string | null | undefined): string | null {
  const value = (raw ?? '').trim();
  if (!value || /^(data|blob|javascript):/i.test(value)) return null;
  let absolute = value;
  if (value.startsWith('//')) absolute = `https:${value}`;
  if (!/^https?:/i.test(absolute)) return null;
  return upgradeXiaohongshuImageUrl(absolute);
}

function avatarFromState(entry: Record<string, unknown>): string | null {
  const user = entry.user as Record<string, unknown> | undefined;
  const raw = user?.avatar ?? user?.avatarUrl ?? user?.avatar_url ?? null;
  return typeof raw === 'string' ? cleanAvatarUrl(raw) : null;
}

function normalizeXhsTag(raw: unknown): string {
  return typeof raw === 'string' ? raw.trim().replace(/^#+/, '').trim() : '';
}

function tagsFromState(note: Record<string, unknown>): string[] {
  const list = Array.isArray(note.tagList) ? note.tagList : [];
  const out: string[] = [];
  for (const raw of list) {
    const name = normalizeXhsTag((raw as Record<string, unknown>)?.name);
    if (name) out.push(name);
  }
  if (out.length === 0) {
    for (const match of String(note.desc ?? '').matchAll(XHS_INLINE_TAG_RE)) {
      const tag = normalizeXhsTag(match[1]);
      if (tag) out.push(tag);
    }
  }
  return Array.from(new Set(out));
}

/** 主世界采样出的简化视频信息（见 `mainWorld.ts` 的 `readMainWorldState`）。 */
function videoFromMainWorld(
  mainWorld: Record<string, unknown> | null | undefined,
  note: Record<string, unknown>,
  cover: string | null,
): XhsVideo | null {
  const compact = mainWorld?.video as Record<string, unknown> | undefined;
  const rawVideo = note.video as Record<string, unknown> | undefined;
  // 主世界没给简化结构时（旧页面 / 单测直接注入 note.video），退到原始字段。
  const media = rawVideo?.media as Record<string, unknown> | undefined;
  const stream = media?.stream as Record<string, unknown> | undefined;
  const h264 = Array.isArray(stream?.h264) ? (stream?.h264[0] as Record<string, unknown>) : undefined;
  const direct = media?.video as Record<string, unknown> | undefined;
  const capa = rawVideo?.capa as Record<string, unknown> | undefined;
  const masterUrl =
    compact?.masterUrl ?? h264?.masterUrl ?? direct?.masterUrl ?? null;
  const durationSeconds = Number(compact?.duration ?? capa?.duration ?? direct?.duration ?? h264?.duration);
  const width = Number(compact?.width ?? direct?.width ?? h264?.width ?? 0);
  const height = Number(compact?.height ?? direct?.height ?? h264?.height ?? 0);
  return {
    mediaUrl: isHttpMediaUrl(masterUrl) ? masterUrl.trim() : null,
    poster: cover,
    durationMs: Number.isFinite(durationSeconds) && durationSeconds > 0
      ? Math.round(durationSeconds * 1000)
      : null,
    width: width > 0 ? Math.round(width) : null,
    height: height > 0 ? Math.round(height) : null,
  };
}

/** 解析主世界状态；ID 不匹配返回 null，调用方降级 DOM。 */
export function noteFromMainWorld(
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): XhsNote | null {
  const urlNoteId = xhsNoteId(pageUrl);
  if (!urlNoteId || !mainWorld) return null;
  if (String(mainWorld.noteId ?? '') !== urlNoteId) return null;
  const entry = mainWorld.entry as Record<string, unknown> | null | undefined;
  if (!entry || typeof entry !== 'object') return null;
  const entryNoteId = String(entry.noteId ?? '').trim();
  if (entryNoteId && entryNoteId !== urlNoteId) return null;
  const title = String(entry.title ?? '').trim();
  const desc = cleanDesc(String(entry.desc ?? ''));
  const rawImages = imagesFromState(entry);
  const isVideo = String(entry.type ?? '').toLowerCase() === 'video' || Boolean(entry.video);
  const video = isVideo ? videoFromMainWorld(mainWorld, entry, rawImages[0] ?? null) : null;
  if (!title && !desc && rawImages.length === 0 && !isVideo) return null;
  return {
    noteId: urlNoteId,
    title,
    desc,
    author: String((entry.user as Record<string, unknown>)?.nickname ?? '').trim() || null,
    authorAvatarUrl: avatarFromState(entry),
    publishedAt: dateFromMs(entry.time),
    tags: tagsFromState(entry),
    // 视频笔记的 cover 帧不再冒充轮播图，原位交给 `<video poster>`；
    // 图文笔记仍按原样输出全部高清轮播图。
    images: isVideo ? [] : rawImages,
    isVideo,
    video,
    liveVideos: isVideo ? {} : liveVideosFromState(entry),
  };
}

function noteScope(doc: Document): Element | null {
  return doc.querySelector('#noteContainer, .note-container') ??
    doc.querySelector('.note-detail-mask, .note-detail');
}

const XHS_EXCLUDED =
  '.swiper-slide-duplicate, .feeds-container, .recommend-container, #note-comments, .comments-container, .comment-item';

function insideExcluded(el: Element): boolean {
  return Boolean(el.closest(XHS_EXCLUDED));
}

function textOutside(scope: Element, selector: string): string {
  for (const el of Array.from(scope.querySelectorAll(selector))) {
    if (insideExcluded(el)) continue;
    const text = textOf(el);
    if (text) return text;
  }
  return '';
}

const XHS_EXPAND_NOISE_TEXT_RE = /^(?:展开|展开全文|收起|展开更多|阅读全文|查看全文|\.\.\.|…)$/;

/** 正文文本节点：保留原始换行，剔除「展开/收起」按钮与话题链接（话题统一收进末行），不误删展开态正文容器。 */
function descTextOf(el: Element | null): string {
  if (!el) return '';
  const clone = el.cloneNode(true) as Element;
  for (const br of Array.from(clone.querySelectorAll('br'))) br.replaceWith('\n');
  for (const node of Array.from(
    clone.querySelectorAll(
      'button, [role="button"], .expand-btn, .show-more, .ellipsis, .note-expand, a#hash-tag, a.tag',
    ),
  )) {
    node.remove();
  }
  for (const node of Array.from(clone.querySelectorAll('span, div, a'))) {
    if (node.children.length === 0 && XHS_EXPAND_NOISE_TEXT_RE.test(textOf(node))) node.remove();
  }
  return (clone.textContent ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/[ \t\u00a0]+/g, ' ').trim())
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

const XHS_AUTHOR_IMAGE = '.author-wrapper img, .author img, .author-container img, .author-avatar img, .avatar-wrapper img, img.author-avatar';

/** 只在指定作品内查找头像，跳过懒加载占位与评论作者。 */
export function xhsAuthorAvatar(scope: Element, card = false): string | null {
  for (const img of Array.from(
    scope.querySelectorAll(card ? XHS_AUTHOR_IMAGE : `${XHS_AUTHOR_IMAGE}, .avatar img, img.avatar`),
  )) {
    const excluded = img.closest(XHS_EXCLUDED);
    if (excluded && excluded !== scope && scope.contains(excluded)) continue;
    for (const raw of [img.getAttribute('data-src'), img.getAttribute('data-original'), (img as HTMLImageElement).currentSrc, img.getAttribute('src')]) {
      const avatar = cleanAvatarUrl(raw);
      if (avatar) return avatar;
    }
  }
  return null;
}

function domAuthorAvatar(doc: Document): string | null {
  const scope = noteScope(doc);
  return scope ? xhsAuthorAvatar(scope) : null;
}

function domFallbackNote(doc: Document, pageUrl: string): XhsNote | null {
  const noteId = xhsNoteId(pageUrl);
  const scope = noteScope(doc);
  if (!noteId || !scope) return null;
  const title = textOutside(scope, '#detail-title, .title, .note-title');
  let rawDesc = '';
  for (const selector of [
    '#detail-desc .note-text',
    '#detail-desc .desc',
    '#detail-desc',
    '.note-text',
    '.desc',
  ]) {
    const el = Array.from(scope.querySelectorAll(selector)).find((node) => !insideExcluded(node));
    if (el) {
      rawDesc = descTextOf(el);
      if (rawDesc.trim()) break;
    }
  }
  const desc = cleanDesc(rawDesc);
  const author = textOutside(
    scope,
    '.author-wrapper .username, .author .username, .username',
  );
  const authorAvatarUrl = domAuthorAvatar(doc);
  const dateText = textOutside(scope, '.bottom-container .date, .date');
  const images: string[] = [];
  const seen = new Set<string>();
  // 必须先限定未复制的轮播 slide；media-container 兜底会同时命中 duplicate，
  // 放在同一个并集选择器里会让复制图排到封面之前。
  const primary = Array.from(
    scope.querySelectorAll('.swiper-slide:not(.swiper-slide-duplicate) img'),
  );
  const nodes = primary.length > 0 ? primary : Array.from(scope.querySelectorAll('.media-container img'));
  const ordered = nodes
    .map((img, order) => {
      const slide = img.closest('[data-swiper-slide-index]');
      const index = Number(slide?.getAttribute('data-swiper-slide-index') ?? NaN);
      // 没有索引的节点用 DOM 顺序占位，保证混合场景也不会把封面排到最后。
      return { img, order, index: Number.isFinite(index) ? index : order };
    })
    .sort((a, b) => a.index - b.index || a.order - b.order);
  for (const { img } of ordered) {
    if (insideExcluded(img)) continue;
    if (img.closest('.avatar, .author-wrapper')) continue;
    const raw = (img as HTMLImageElement).currentSrc || img.getAttribute('src') || '';
    if (!raw || /avatar/i.test(raw)) continue;
    const width = Number(img.getAttribute('width') ?? 0);
    const height = Number(img.getAttribute('height') ?? 0);
    if (width && width < 120) continue;
    if (width > 0 && width <= 120 && height > 0 && height <= 120) continue;
    const url = upgradeXiaohongshuImageUrl(raw);
    if (!seen.has(url)) {
      seen.add(url);
      images.push(url);
    }
  }
  const tags = Array.from(scope.querySelectorAll('a#hash-tag, a.tag'))
    .filter((a) => !insideExcluded(a))
    .map((a) => normalizeXhsTag(textOf(a)))
    .filter(Boolean);
  if (tags.length === 0) {
    for (const match of rawDesc.matchAll(XHS_INLINE_TAG_RE)) {
      const tag = normalizeXhsTag(match[1]);
      if (tag) tags.push(tag);
    }
  }
  // 视频笔记：播放器容器或 <video> 本身就是视频信号，封面优先 <video poster>。
  const videoEl = Array.from(scope.querySelectorAll('video')).find((node) => !insideExcluded(node)) ?? null;
  const isVideo = Boolean(
    videoEl ?? scope.querySelector('.player-container, .video-player, .xg-video-container'),
  );
  if (!title && !desc && images.length === 0 && !isVideo) return null;
  let video: XhsVideo | null = null;
  if (isVideo) {
    const rawPoster = videoEl?.getAttribute('poster') ?? '';
    const poster = isHttpMediaUrl(rawPoster)
      ? upgradeXiaohongshuImageUrl(rawPoster)
      : images[0] ?? null;
    const rawMedia = (videoEl as HTMLVideoElement | null)?.currentSrc || videoEl?.getAttribute('src') || '';
    const duration = Number((videoEl as HTMLVideoElement | null)?.duration);
    const width = Number((videoEl as HTMLVideoElement | null)?.videoWidth ?? 0);
    const height = Number((videoEl as HTMLVideoElement | null)?.videoHeight ?? 0);
    video = {
      mediaUrl: isHttpMediaUrl(rawMedia) ? rawMedia.trim() : null,
      poster,
      durationMs: Number.isFinite(duration) && duration > 0 ? Math.round(duration * 1000) : null,
      width: width > 0 ? Math.round(width) : null,
      height: height > 0 ? Math.round(height) : null,
    };
  }
  let publishedAt: string | null = null;
  const dateMatch = dateText.match(/(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})/);
  if (dateMatch) {
    publishedAt = `${dateMatch[1]}-${dateMatch[2].padStart(2, '0')}-${dateMatch[3].padStart(2, '0')}`;
  } else if (/今天/.test(dateText)) {
    publishedAt = xhsDateFromMs(Date.now());
  }
  return {
    noteId,
    title,
    desc,
    author: author || null,
    authorAvatarUrl,
    publishedAt,
    tags: Array.from(new Set(tags)),
    images: isVideo ? [] : images,
    isVideo,
    video,
    liveVideos: {},
  };
}

export function parseXhsNote(
  doc: Document,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): XhsNote | null {
  const note = noteFromMainWorld(pageUrl, mainWorld) ?? domFallbackNote(doc, pageUrl);
  if (!note) return null;
  // 主世界常不含或漏带头像字段时，用同一条笔记的作者区头像兜底（不碰评论/推荐）。
  if (!note.authorAvatarUrl) {
    const avatar = domAuthorAvatar(doc);
    if (avatar) note.authorAvatarUrl = avatar;
  }
  return note;
}

export function cleanSourceUrl(raw: string): string {
  return cleanXhsUrl(raw);
}

/** 原文单换行保留为 Markdown 硬换行（行尾两个空格）；空行前不附多余空格。 */
function markdownHardBreaks(text: string): string {
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  return lines
    .map((line, index) => {
      const trimmed = line.trimEnd();
      if (!trimmed || index === lines.length - 1) return trimmed;
      return lines[index + 1].trim().length > 0 ? `${trimmed}  ` : trimmed;
    })
    .join('\n');
}

function stripDuplicateLeadingTitle(title: string, desc: string): string {
  const cleanTitle = title.replace(/\s+/g, ' ').trim();
  if (!cleanTitle || !desc) return desc;
  const lines = desc.replace(/\r\n?/g, '\n').split('\n');
  if (lines[0]?.replace(/\s+/g, ' ').trim() === cleanTitle) {
    return lines.slice(1).join('\n').trim();
  }
  return desc;
}

function renderNote(note: XhsNote, sourceUrl: string): ExtractedArticle {
  const parts: string[] = [];
  const images = note.images;
  const normalizedTitle = note.title.replace(/\s+/g, ' ').trim();
  const bodyDesc = normalizedTitle ? stripDuplicateLeadingTitle(normalizedTitle, note.desc) : note.desc;
  // 视频封面卡先于文案：视频是笔记主内容，文案在其后；封面帧不再冒充轮播图。
  const videoTagMarkdown = note.video ? videoTag({ id: 'v1', poster: note.video.poster }) : '';
  if (videoTagMarkdown) parts.push(videoTagMarkdown, '');
  if (bodyDesc) parts.push(markdownHardBreaks(bodyDesc), '');
  for (const url of images) parts.push(`![](${url})`, '');
  if (note.tags.length > 0) {
    const cleanTags = note.tags.map((tag) => normalizeXhsTag(tag)).filter(Boolean);
    if (cleanTags.length > 0) parts.push(cleanTags.map((tag) => `#${tag}`).join(' '));
  }
  const markdown = parts.join('\n').trim();
  const videos: ExtractedVideo[] | undefined = note.video
    ? [
        {
          id: 'v1',
          pageUrl: cleanSourceUrl(sourceUrl),
          ...(note.video.mediaUrl ? { mediaUrl: note.video.mediaUrl } : {}),
          ...(note.video.poster ? { poster: note.video.poster } : {}),
          platform: 'xiaohongshu',
          ...(note.video.durationMs ? { durationMs: note.video.durationMs } : {}),
          ...(note.video.width ? { width: note.video.width } : {}),
          ...(note.video.height ? { height: note.video.height } : {}),
        },
      ]
    : undefined;
  const fallbackTitle = note.desc
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/\s+/g, ' ').trim())
    .find(Boolean)
    ?.slice(0, 40);
  return {
    title: normalizedTitle || fallbackTitle || t('小红书笔记'),
    author: note.author,
    published_at: note.publishedAt,
    excerpt: note.desc.slice(0, 120) || null,
    site: 'xiaohongshu.com',
    // 图文笔记封面仍取第一张轮播图；纯视频笔记用视频封面兜底。
    cover: images[0] ?? note.video?.poster ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    ...(videos ? { videos } : {}),
    wordCount: markdown.length,
    sourceUrl: cleanSourceUrl(sourceUrl),
    ...(note.authorAvatarUrl ? { authorAvatarUrl: note.authorAvatarUrl } : {}),
  };
}

export const xiaohongshuSiteAdapter: SiteAdapter = {
  id: 'xiaohongshu',
  siteLabel: t('小红书'),
  matchUrl: isXhsUrl,
  needsMainWorldState: (url) => xhsNoteId(url) !== null,
  probe: (doc, url, mainWorld): SiteProbeResult | null => {
    if (!isXhsUrl(url)) return null;
    const noteId = xhsNoteId(url);
    if (!noteId) {
      return {
        siteId: 'xiaohongshu',
        siteLabel: t('小红书'),
        pageKind: 'list',
        badgeText: t('已识别：小红书列表页'),
        description: t('请点开具体笔记后再保存，才能收齐正文与全套无水印轮播图。'),
        preferredTab: 'article',
      };
    }
    const note = parseXhsNote(doc, url, mainWorld);
    if (!note) {
      return {
        siteId: 'xiaohongshu',
        siteLabel: t('小红书'),
        pageKind: 'note',
        badgeText: t('已识别：小红书笔记'),
        description: t('还没读取到笔记正文，请先登录并等待笔记加载完成后再剪藏。'),
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'xiaohongshu',
      siteLabel: t('小红书'),
      pageKind: 'note',
      badgeText: note.isVideo ? t('已识别：小红书视频笔记') : t('已识别：小红书图文笔记'),
      description: t('正文、话题与全套无水印轮播图一起保存；切到「页面图片」可单独收图。'),
      preferredTab: 'article',
      imageCountHint: note.images.length,
    };
  },
  extractArticle: async (doc, _win, url, options): Promise<ArticleExtraction> => {
    const note = parseXhsNote(doc, url, options.mainWorld);
    if (!note) {
      if (!xhsNoteId(url)) {
        return { ok: false, error: t('请点开具体笔记后再保存，才能收齐正文与全套无水印轮播图。') };
      }
      return { ok: false, error: t('请先登录小红书并打开具体笔记后再剪藏。') };
    }
    const article = renderNote(note, url);
    const privateUrl = xhsPrivateOpenUrl(url);
    if (privateUrl) article.privateSourceUrl = privateUrl;
    const meta = extractArticleMeta(doc, {
      title: note.title,
      site: 'xiaohongshu.com',
      author: note.author,
      publishedAt: note.publishedAt,
      includeKeywords: false,
      includeCitation: false,
      includeRelTags: false,
    });
    // content.md 头部日期必须与 item.published_at / 快照真实发布日期一致，
    // 不允许页面其它区域的日期或抓取当天兜底覆盖已解析的笔记发布日期。
    meta.publishedAt = note.publishedAt;
    // 小红书笔记没有可信的更新日期：页面/JSON-LD 的 dateModified 常是采集当天或渲染日，
    // 不写「更新」字段，避免把采集日伪装成编辑日期。
    meta.modifiedAt = null;
    applyArticleMeta(article, meta, {
      metaPosition: 'prepend',
      includeKeywords: false,
      includeCitation: false,
      includeTags: false,
    });
    const cleanUrl = cleanSourceUrl(url);
    try {
      attachSiteSnapshot(article, buildXhsSnapshotDocument(doc, cleanUrl, note));
      // 只保留正文/封面所需图片（按笔记轮播原顺序）；快照里的头像/120×120 噪音图不落盘。
      const allowed = new Set<string>(note.images);
      if (note.video?.poster) allowed.add(note.video.poster);
      article.inlineImages = article.inlineImages.filter((imageUrl) => allowed.has(imageUrl));
    } catch (error) {
      // 快照失败只影响「网页快照」视图，纯净阅读与存图照旧。
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] 小红书快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url, options): Promise<SiteCollectedImages | null> => {
    if (!isXhsUrl(url)) return null;
    const note = parseXhsNote(doc, url, options.mainWorld);
    if (!note) return null;
    const images: CollectedPageImage[] = note.images.map((imageUrl) => ({
      url: imageUrl,
      alt: note.title,
      caption: note.author ? tf('作者：{0}', note.author) : '',
      width: 0,
      height: 0,
      author: note.author ?? undefined,
      sourceUrl: cleanSourceUrl(url),
      previewUrl: imageUrl,
      ...(note.liveVideos?.[imageUrl] ? { liveVideoUrl: note.liveVideos[imageUrl] } : {}),
    }));
    const privateUrl = xhsPrivateOpenUrl(url);
    return {
      pageUrl: url,
      pageTitle: note.title || doc.title,
      author: note.author,
      sourceUrl: cleanSourceUrl(url),
      ...(privateUrl ? { privateUrl } : {}),
      images,
    };
  },
};
