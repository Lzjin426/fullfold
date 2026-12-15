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
import type { CollectedPageImage } from '../collect';
import type { ExtractedVideo } from '../inlineVideo';
import { isHttpMediaUrl, videoTag } from '../inlineVideo';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildXhsSnapshotDocument } from './xhsSnapshot';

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
  publishedAt: string | null;
  tags: string[];
  images: string[];
  isVideo: boolean;
  /** 视频笔记的原位视频；图文笔记为 null。 */
  video: XhsVideo | null;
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

export function upgradeXiaohongshuImageUrl(raw: string): string {
  try {
    const normalized = raw.startsWith('//') ? `https:${raw}` : raw;
    const u = new URL(normalized);
    u.protocol = 'https:';
    // 明确带水印参数的老路径才清洗；WB_DFT 的 !nd_... 后缀暴力删除会 403。
    if (/imageView2|watermark|(?:^|[?&])wm=/i.test(u.href)) {
      u.search = '';
    }
    return u.href;
  } catch {
    return raw;
  }
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function cleanDesc(desc: string): string {
  return desc
    .replace(/#([^#\s]+)\[话题\]#/g, '#$1')
    .replace(/\r\n/g, '\n')
    .trim();
}

function dateFromMs(value: unknown): string | null {
  const ms = Number(value);
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return null;
  return date.toISOString().slice(0, 10);
}

function imagesFromState(note: Record<string, unknown>): string[] {
  const list = Array.isArray(note.imageList) ? note.imageList : [];
  const out: string[] = [];
  for (const raw of list) {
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
    if (typeof url === 'string' && url.trim()) out.push(upgradeXiaohongshuImageUrl(url.trim()));
  }
  return Array.from(new Set(out));
}

function tagsFromState(note: Record<string, unknown>): string[] {
  const list = Array.isArray(note.tagList) ? note.tagList : [];
  const out: string[] = [];
  for (const raw of list) {
    const name = (raw as Record<string, unknown>)?.name;
    if (typeof name === 'string' && name.trim()) out.push(name.trim());
  }
  if (out.length === 0) {
    for (const match of String(note.desc ?? '').matchAll(/#([^#\s[\]()]+)\[话题\]#/g)) {
      if (match[1]) out.push(match[1]);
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
  if (!title && !desc && rawImages.length === 0) return null;
  const isVideo = String(entry.type ?? '').toLowerCase() === 'video' || Boolean(entry.video);
  const video = isVideo ? videoFromMainWorld(mainWorld, entry, rawImages[0] ?? null) : null;
  return {
    noteId: urlNoteId,
    title,
    desc,
    author: String((entry.user as Record<string, unknown>)?.nickname ?? '').trim() || null,
    publishedAt: dateFromMs(entry.time),
    tags: tagsFromState(entry),
    // 视频笔记的 cover 帧不再冒充轮播图，原位交给 `<video poster>`；
    // 图文笔记仍按原样输出全部高清轮播图。
    images: isVideo ? [] : rawImages,
    isVideo,
    video,
  };
}

function noteScope(doc: Document): Element | null {
  return (
    doc.querySelector('.note-container, #noteContainer, .note-detail-mask, .note-detail') ??
    null
  );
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

function domFallbackNote(doc: Document, pageUrl: string): XhsNote | null {
  const noteId = xhsNoteId(pageUrl);
  const scope = noteScope(doc);
  if (!noteId || !scope) return null;
  const title = textOutside(scope, '#detail-title, .title, .note-title');
  const desc = cleanDesc(
    textOutside(scope, '#detail-desc .note-text, #detail-desc, .note-text, .desc'),
  );
  const author = textOutside(
    scope,
    '.author-wrapper .username, .author .username, .username',
  );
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
    if (width && width < 120) continue;
    const url = upgradeXiaohongshuImageUrl(raw);
    if (!seen.has(url)) {
      seen.add(url);
      images.push(url);
    }
  }
  const tags = Array.from(scope.querySelectorAll('a#hash-tag, a.tag'))
    .filter((a) => !insideExcluded(a))
    .map((a) => textOf(a).replace(/^#/, '').trim())
    .filter(Boolean);
  if (!title && !desc && images.length === 0) return null;
  // 视频笔记：播放器容器或 <video> 本身就是视频信号，封面优先 <video poster>。
  const videoEl = Array.from(scope.querySelectorAll('video')).find((node) => !insideExcluded(node)) ?? null;
  const isVideo = Boolean(
    videoEl ?? scope.querySelector('.player-container, .video-player, .xg-video-container'),
  );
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
    publishedAt = new Date().toISOString().slice(0, 10);
  }
  return {
    noteId,
    title,
    desc,
    author: author || null,
    publishedAt,
    tags: Array.from(new Set(tags)),
    images: isVideo ? [] : images,
    isVideo,
    video,
  };
}

export function parseXhsNote(
  doc: Document,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): XhsNote | null {
  return noteFromMainWorld(pageUrl, mainWorld) ?? domFallbackNote(doc, pageUrl);
}

function cleanSourceUrl(raw: string): string {
  try {
    const u = new URL(raw);
    for (const key of Array.from(u.searchParams.keys())) {
      if (/^(xsec_source|utm_|share_|appuid|apptime|feature)/i.test(key)) u.searchParams.delete(key);
    }
    return u.href;
  } catch {
    return raw;
  }
}

function renderNote(note: XhsNote, sourceUrl: string): ExtractedArticle {
  const parts: string[] = [];
  if (note.desc) parts.push(note.desc, '');
  const images = note.images;
  // 视频原位输出：封面走 `<video poster>`，绝不再冒充普通轮播图。
  const videoTagMarkdown = note.video ? videoTag({ id: 'v1', poster: note.video.poster }) : '';
  if (videoTagMarkdown) parts.push(videoTagMarkdown, '');
  for (const url of images) parts.push(`![](${url})`, '');
  if (note.tags.length > 0) parts.push(note.tags.map((tag) => `#${tag}`).join(' '));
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
  return {
    title: note.title || note.desc.slice(0, 40) || t('小红书笔记'),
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
    try {
      attachSiteSnapshot(article, buildXhsSnapshotDocument(doc, url, note));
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
    }));
    return {
      pageUrl: url,
      pageTitle: note.title || doc.title,
      author: note.author,
      sourceUrl: cleanSourceUrl(url),
      images,
    };
  },
};
