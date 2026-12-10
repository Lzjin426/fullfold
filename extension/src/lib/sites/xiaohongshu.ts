/**
 * 小红书专项适配：
 * - 主数据源是主世界实时 __INITIAL_STATE__.note.noteDetailMap[noteId]，必须校验 ID 防 SPA 串页；
 * - ID 不匹配 / 状态缺失时降级到笔记主体活 DOM，绝不读评论区与推荐流；
 * - 轮播图优先 WB_DFT / urlDefault，保留原始签名路径，只有明确水印参数才清洗；
 * - 图文笔记输出正文 + 全套高清图 + 话题，html 为空（不生成残缺快照）；
 * - 视频笔记的视频位置直接留空：不输出封面占位与提示，只保留标题、文案与话题。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildXhsSnapshotDocument } from './xhsSnapshot';

export type XhsPageKind = 'note' | 'list';

export interface XhsNote {
  noteId: string;
  title: string;
  desc: string;
  author: string | null;
  publishedAt: string | null;
  tags: string[];
  images: string[];
  isVideo: boolean;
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
  if (!title && !desc && imagesFromState(entry).length === 0) return null;
  return {
    noteId: urlNoteId,
    title,
    desc,
    author: String((entry.user as Record<string, unknown>)?.nickname ?? '').trim() || null,
    publishedAt: dateFromMs(entry.time),
    tags: tagsFromState(entry),
    images: imagesFromState(entry),
    isVideo: String(entry.type ?? '').toLowerCase() === 'video',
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
    images,
    isVideo: false,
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
  // 视频笔记的视频位置直接留空：封面帧也是视频占位，不进正文。
  const images = note.isVideo ? [] : note.images;
  for (const url of images) parts.push(`![](${url})`, '');
  if (note.tags.length > 0) parts.push(note.tags.map((tag) => `#${tag}`).join(' '));
  const markdown = parts.join('\n').trim();
  return {
    title: note.title || note.desc.slice(0, 40) || '小红书笔记',
    author: note.author,
    published_at: note.publishedAt,
    excerpt: note.desc.slice(0, 120) || null,
    site: 'xiaohongshu.com',
    cover: images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    wordCount: markdown.length,
    sourceUrl: cleanSourceUrl(sourceUrl),
  };
}

export const xiaohongshuSiteAdapter: SiteAdapter = {
  id: 'xiaohongshu',
  siteLabel: '小红书',
  matchUrl: isXhsUrl,
  needsMainWorldState: (url) => xhsNoteId(url) !== null,
  probe: (doc, url, mainWorld): SiteProbeResult | null => {
    if (!isXhsUrl(url)) return null;
    const noteId = xhsNoteId(url);
    if (!noteId) {
      return {
        siteId: 'xiaohongshu',
        siteLabel: '小红书',
        pageKind: 'list',
        badgeText: '已识别：小红书列表页',
        description: '请点开具体笔记后再保存，才能收齐正文与全套无水印轮播图。',
        preferredTab: 'article',
      };
    }
    const note = parseXhsNote(doc, url, mainWorld);
    if (!note) {
      return {
        siteId: 'xiaohongshu',
        siteLabel: '小红书',
        pageKind: 'note',
        badgeText: '已识别：小红书笔记',
        description: '还没读取到笔记正文，请先登录并等待笔记加载完成后再剪藏。',
        preferredTab: 'article',
      };
    }
    return {
      siteId: 'xiaohongshu',
      siteLabel: '小红书',
      pageKind: 'note',
      badgeText: note.isVideo ? '已识别：小红书视频笔记' : '已识别：小红书图文笔记',
      description: '正文、话题与全套无水印轮播图一起保存；切到「页面图片」可单独收图。',
      preferredTab: 'article',
      imageCountHint: note.images.length,
    };
  },
  extractArticle: async (doc, _win, url, options): Promise<ArticleExtraction> => {
    const note = parseXhsNote(doc, url, options.mainWorld);
    if (!note) {
      if (!xhsNoteId(url)) {
        return { ok: false, error: '请点开具体笔记后再保存，才能收齐正文与全套无水印轮播图。' };
      }
      return { ok: false, error: '请先登录小红书并打开具体笔记后再剪藏。' };
    }
    const article = renderNote(note, url);
    try {
      attachSiteSnapshot(article, buildXhsSnapshotDocument(doc, url, note));
    } catch (error) {
      // 快照失败只影响「网页快照」视图，纯净阅读与存图照旧。
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(`[fullfold] 小红书快照生成失败，仅保留纯净阅读：${detail}`);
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
      caption: note.author ? `作者：${note.author}` : '',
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
