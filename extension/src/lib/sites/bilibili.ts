/**
 * 哔哩哔哩档位 A 适配：视频/番剧只存标准 Markdown 视频卡片 + 元信息 + 简介 + 分 P/章节 + 回跳，
 * 绝不下载视频文件；专栏与图文动态完整离线保存正文与高清配图。评论区与推荐彻底不读。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export type BiliPageKind = 'video' | 'bangumi' | 'column' | 'opus';
export const BILI_TIMESTAMP_PREF_KEY = 'biliSaveTimestamp';

export interface BiliPage {
  page: number;
  part: string;
  duration: string;
}

export interface BiliMeta {
  kind: BiliPageKind;
  title: string;
  cover: string | null;
  author: string | null;
  coAuthors: string[];
  duration: string;
  publishedAt: string | null;
  desc: string;
  pages: BiliPage[];
  chapters: Array<{ time: string; label: string }>;
  tags: string[];
  currentSec: number | null;
  canonicalUrl: string;
}

const BV_RE = /\/video\/(BV[0-9A-Za-z]+)/i;
const AV_RE = /\/video\/av(\d+)/i;
const EP_RE = /\/bangumi\/play\/ep(\d+)/i;
const SS_RE = /\/bangumi\/play\/ss(\d+)/i;

export function biliPageKind(url: string): BiliPageKind | null {
  try {
    const u = new URL(url);
    const host = u.hostname.toLowerCase();
    if (host === 't.bilibili.com') return 'opus';
    if (!/(^|\.)bilibili\.com$/.test(host)) return null;
    if (BV_RE.test(u.pathname) || AV_RE.test(u.pathname) || /^\/list\//.test(u.pathname)) return 'video';
    if (EP_RE.test(u.pathname) || SS_RE.test(u.pathname)) return 'bangumi';
    if (/^\/read\/cv\d+/i.test(u.pathname)) return 'column';
    if (/^\/opus\//.test(u.pathname)) return 'opus';
  } catch {
    // ignore
  }
  return null;
}

export function biliVideoId(url: string): string | null {
  try {
    const match = new URL(url).pathname.match(BV_RE);
    return match ? match[1] : null;
  } catch {
    return null;
  }
}

function epId(url: string): string | null {
  try {
    const match = new URL(url).pathname.match(EP_RE);
    return match ? match[1] : null;
  } catch {
    return null;
  }
}

/** 去掉 B 站 CDN 的 @...w_...h / @...q / @progressive 压缩后缀，补全 https。 */
export function cleanBiliImage(raw: string): string {
  if (!raw) return '';
  try {
    const u = new URL(raw, 'https://www.bilibili.com/');
    u.protocol = 'https:';
    u.pathname = u.pathname.replace(/@[^/]*$/, '');
    return u.href;
  } catch {
    return raw;
  }
}

export function parseClock(text: string): number | null {
  const match = text.match(/(\d{1,2}):(\d{2})(?::(\d{2}))?/);
  if (!match) return null;
  const a = Number(match[1]);
  const b = Number(match[2]);
  const c = match[3] ? Number(match[3]) : null;
  return c === null ? a * 60 + b : a * 3600 + b * 60 + c;
}

export function formatClock(sec: number): string {
  const value = Math.max(0, Math.floor(sec));
  const h = Math.floor(value / 3600);
  const m = Math.floor((value % 3600) / 60);
  const s = value % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
    : `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

function unixDate(value: unknown): string | null {
  const sec = Number(value);
  if (!Number.isFinite(sec) || sec <= 0) return null;
  return new Date(sec * 1000).toISOString().slice(0, 10);
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function currentTimeFromDom(doc: Document): number | null {
  const video = doc.querySelector('video') as HTMLVideoElement | null;
  if (video && Number.isFinite(video.currentTime) && video.currentTime >= 1) {
    return Math.floor(video.currentTime);
  }
  const label = textOf(doc.querySelector('.bpx-player-ctrl-time-current'));
  return label ? parseClock(label) : null;
}

function canonicalVideoUrl(url: string, kind: BiliPageKind, p?: number): string {
  if (kind === 'bangumi') {
    const ep = epId(url);
    return ep ? `https://www.bilibili.com/bangumi/play/ep${ep}` : url.split('?')[0];
  }
  const bv = biliVideoId(url);
  if (!bv) return url.split('?')[0];
  return `https://www.bilibili.com/video/${bv}${p && p > 1 ? `?p=${p}` : ''}`;
}

function parseChapters(doc: Document, desc: string): Array<{ time: string; label: string }> {
  const chapters: Array<{ time: string; label: string }> = [];
  for (const item of Array.from(doc.querySelectorAll('.bpx-player-viewpoint-item'))) {
    const text = textOf(item);
    const clock = text.match(/\d{1,2}:\d{2}(?::\d{2})?/)?.[0];
    if (!clock) continue;
    const label = text.replace(clock, '').replace(/^[\s·-]+/, '').trim();
    chapters.push({ time: clock, label });
  }
  if (chapters.length > 0) return chapters;
  for (const line of desc.split('\n')) {
    const match = line.trim().match(/^(\d{1,2}:\d{2}(?::\d{2})?)\s+(.+)$/);
    if (match) chapters.push({ time: match[1], label: match[2].trim() });
  }
  return chapters;
}

function domMeta(doc: Document, url: string, kind: BiliPageKind): BiliMeta | null {
  const scope =
    kind === 'column'
      ? doc.querySelector('#read-article-holder, .article-content')
      : kind === 'opus'
        ? doc.querySelector('.opus-detail, .bili-dyn-item__main, .opus-module-content')
        : doc.querySelector('.video-info-container, #viewbox_report, .video-info');
  if (!scope && kind !== 'video' && kind !== 'bangumi') return null;
  const title =
    textOf(doc.querySelector('h1.video-title, .video-title, .opus-module-title, .title-container h1, h1')) ||
    doc.title;
  const author =
    textOf(doc.querySelector('.up-name, .up-info--name, .opus-module-author__name, .bili-dyn-item__author')) || null;
  const desc =
    textOf(doc.querySelector('.basic-desc-info, .desc-info-text, .opus-module-content, #read-article-holder')) || '';
  const cover =
    doc.querySelector('meta[property="og:image"]')?.getAttribute('content')?.trim() ||
    (doc.querySelector('.video-cover img, .bili-album__preview__picture__img') as HTMLImageElement | null)?.src ||
    null;
  const pubText = textOf(doc.querySelector('.pubdate-ip-text, .pubdate, .opus-module-author__pubdate'));
  const dateMatch = pubText.match(/(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})/);
  return {
    kind,
    title,
    cover: cover ? cleanBiliImage(cover) : null,
    author,
    coAuthors: [],
    duration: textOf(doc.querySelector('.bpx-player-ctrl-time-duration, .duration')) || '',
    publishedAt: dateMatch ? `${dateMatch[1]}-${dateMatch[2].padStart(2, '0')}-${dateMatch[3].padStart(2, '0')}` : null,
    desc,
    pages: [],
    chapters: parseChapters(doc, desc),
    tags: Array.from(doc.querySelectorAll('.tag-link, .video-tag a'))
      .map((a) => textOf(a).replace(/^#/, '').trim())
      .filter(Boolean),
    currentSec: currentTimeFromDom(doc),
    canonicalUrl: canonicalVideoUrl(url, kind),
  };
}

function metaFromState(
  state: Record<string, unknown>,
  doc: Document,
  url: string,
  kind: BiliPageKind,
): BiliMeta | null {
  if (kind === 'video') {
    const urlBv = biliVideoId(url);
    if (!urlBv || String(state.bvid ?? '') !== urlBv) return null;
    const video = state.videoData as Record<string, unknown> | undefined;
    if (!video) return null;
    const owner = video.owner as Record<string, unknown> | undefined;
    const staff = Array.isArray(video.staff) ? video.staff : [];
    const pages = Array.isArray(video.pages)
      ? (video.pages as Array<Record<string, unknown>>).map((page) => ({
          page: Number(page.page ?? 0),
          part: String(page.part ?? ''),
          duration: formatClock(Number(page.duration ?? 0)),
        }))
      : [];
    const descV2 = Array.isArray(video.desc_v2)
      ? (video.desc_v2 as Array<Record<string, unknown>>)
          .map((item) => String(item.raw_text ?? ''))
          .join('\n')
      : '';
    const desc = String(video.desc || descV2 || '');
    const tags = Array.isArray(state.tags)
      ? (state.tags as Array<Record<string, unknown>>)
          .map((tag) => String(tag.tag_name ?? ''))
          .filter(Boolean)
      : [];
    return {
      kind,
      title: String(video.title ?? ''),
      cover: video.pic ? cleanBiliImage(String(video.pic)) : null,
      author: owner?.name ? String(owner.name) : null,
      coAuthors: staff
        .map((member) => String((member as Record<string, unknown>).name ?? ''))
        .filter(Boolean),
      duration: formatClock(Number(video.duration ?? 0)),
      publishedAt: unixDate(video.pubdate),
      desc,
      pages,
      chapters: parseChapters(doc, desc),
      tags,
      currentSec:
        Number.isFinite(Number(state.currentTime)) && Number(state.currentTime) >= 1
          ? Math.floor(Number(state.currentTime))
          : currentTimeFromDom(doc),
      canonicalUrl: canonicalVideoUrl(url, kind, pages.find((page) => page.page > 0)?.page),
    };
  }
  if (kind === 'bangumi') {
    const urlEp = epId(url);
    if (!urlEp || String(state.epId ?? '') !== urlEp) return null;
    const media = state.mediaInfo as Record<string, unknown> | undefined;
    const ep = state.epInfo as Record<string, unknown> | undefined;
    if (!media && !ep) return null;
    const title = [media?.title, ep?.titleFormat ?? ep?.long_title]
      .map((value) => String(value ?? '').trim())
      .filter(Boolean)
      .join(' · ');
    return {
      ...(domMeta(doc, url, kind) ?? {
        kind,
        title,
        cover: null,
        author: null,
        coAuthors: [],
        duration: '',
        publishedAt: null,
        desc: '',
        pages: [],
        chapters: [],
        tags: [],
        currentSec: null,
        canonicalUrl: canonicalVideoUrl(url, kind),
      }),
      title,
      cover: ep?.cover ? cleanBiliImage(String(ep.cover)) : media?.cover ? cleanBiliImage(String(media.cover)) : null,
      desc: String(media?.evaluate ?? ''),
    };
  }
  return null;
}

export function parseBiliMeta(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld?: Record<string, unknown> | null,
): BiliMeta | null {
  if (mainWorld) {
    const fromState = metaFromState(mainWorld, doc, url, kind);
    if (fromState) return fromState;
  }
  return domMeta(doc, url, kind);
}

function renderVideoCard(meta: BiliMeta, url: string, saveTimestamp: boolean): ExtractedArticle {
  const canonical = meta.canonicalUrl || canonicalVideoUrl(url, meta.kind);
  const sec = saveTimestamp ? meta.currentSec : null;
  const jump = sec && sec >= 1 ? `${canonical}${canonical.includes('?') ? '&' : '?'}t=${sec}` : null;
  const people = [meta.author, ...meta.coAuthors.filter((name) => name !== meta.author)]
    .filter(Boolean)
    .join('、');
  const metaLine = [
    meta.kind === 'bangumi' ? '**哔哩哔哩番剧**' : '**哔哩哔哩视频**',
    people ? `UP 主：${people}` : '',
    meta.duration ? `时长 ${meta.duration}` : '',
    meta.publishedAt ? `发布于 ${meta.publishedAt}` : '',
  ]
    .filter(Boolean)
    .join(' · ');
  const links = [`[▶ 打开原视频](${canonical})`];
  if (jump) links.push(`[⏱ 从 ${formatClock(sec as number)} 继续观看](${jump})`);
  const parts: string[] = [];
  if (meta.cover) parts.push(`![视频封面](${meta.cover})`, '');
  parts.push(`> ${metaLine}`, '>', `> ${links.join(' · ')}`, '');
  if (meta.desc.trim()) parts.push('## 视频简介', '', meta.desc.trim(), '');
  if (meta.pages.length > 0) {
    parts.push('## 分 P 目录', '');
    for (const page of meta.pages) {
      const suffix = page.page > 1 ? `?p=${page.page}` : '';
      parts.push(`- [P${page.page} · ${page.part || '分 P'}（${page.duration}）](${canonical}${suffix})`);
    }
    parts.push('');
  }
  if (meta.chapters.length > 0) {
    parts.push('## 章节目录', '');
    for (const chapter of meta.chapters) {
      const chapterSec = parseClock(chapter.time);
      const link = chapterSec !== null ? `${canonical}${canonical.includes('?') ? '&' : '?'}t=${chapterSec}` : canonical;
      parts.push(`- [${chapter.time} ${chapter.label}](${link})`);
    }
    parts.push('');
  }
  if (meta.tags.length > 0) parts.push(`**标签**：${meta.tags.map((tag) => `\`#${tag}\``).join(' ')}`);
  const markdown = parts.join('\n').trim();
  return {
    title: meta.title,
    author: people || null,
    published_at: meta.publishedAt,
    excerpt: meta.desc.slice(0, 120) || null,
    site: 'bilibili.com',
    cover: meta.cover,
    markdown,
    html: '',
    text: markdown,
    inlineImages: meta.cover ? [meta.cover] : [],
    wordCount: markdown.length,
    sourceUrl: canonical,
  };
}

function articleScope(doc: Document, kind: BiliPageKind): Element | null {
  if (kind === 'column') {
    return doc.querySelector('#read-article-holder, .article-content, .opus-module-content');
  }
  return doc.querySelector('.opus-module-content, .bili-rich-text, .opus-detail');
}

export function articleImages(doc: Document, kind: BiliPageKind): string[] {
  const scope = articleScope(doc, kind);
  if (!scope) return [];
  const out: string[] = [];
  for (const img of Array.from(scope.querySelectorAll('img'))) {
    if (img.closest('.avatar, .up-info, .comment, bili-comments, .rec-list')) continue;
    const raw = (img as HTMLImageElement).currentSrc || img.getAttribute('src') || '';
    if (!raw || /avatar|emoji/i.test(raw)) continue;
    const width = Number(img.getAttribute('width') ?? 0);
    if (width && width < 120) continue;
    const clean = cleanBiliImage(raw);
    if (clean && !out.includes(clean)) out.push(clean);
  }
  return out;
}

function blocksToMarkdown(scope: Element): string {
  const lines: string[] = [];
  for (const node of Array.from(scope.querySelectorAll('h1, h2, h3, p, blockquote, li, img'))) {
    if (node.closest('figure') && node.tagName.toLowerCase() !== 'img' && node.tagName.toLowerCase() !== 'figcaption') {
      continue;
    }
    const tag = node.tagName.toLowerCase();
    if (tag === 'img') continue;
    const text = textOf(node);
    if (!text) continue;
    if (tag === 'h1') lines.push(`# ${text}`, '');
    else if (tag === 'h2') lines.push(`## ${text}`, '');
    else if (tag === 'h3') lines.push(`### ${text}`, '');
    else if (tag === 'li') lines.push(`- ${text}`);
    else if (tag === 'blockquote') lines.push(`> ${text}`, '');
    else lines.push(text, '');
  }
  return lines.join('\n').trim();
}

function renderArticlePage(doc: Document, url: string, kind: BiliPageKind): ExtractedArticle | null {
  const scope = articleScope(doc, kind);
  if (!scope) return null;
  const title =
    textOf(doc.querySelector('.opus-module-title, .title-container h1, h1.article-title, h1')) || doc.title;
  const author = textOf(doc.querySelector('.opus-module-author__name, .up-name, .author-name')) || null;
  const body = blocksToMarkdown(scope);
  const images = articleImages(doc, kind);
  const parts = [body, ...images.map((image) => `![](${image})`)].filter(Boolean);
  const markdown = parts.join('\n\n').trim();
  if (!markdown) return null;
  return {
    title,
    author,
    published_at: null,
    excerpt: body.slice(0, 120) || null,
    site: 'bilibili.com',
    cover: images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    wordCount: markdown.length,
    sourceUrl: url.split('?')[0],
  };
}

export function renderBiliArticle(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld: Record<string, unknown> | null | undefined,
  saveTimestamp: boolean,
): ArticleExtraction {
  if (kind === 'column' || kind === 'opus') {
    const article = renderArticlePage(doc, url, kind);
    return article
      ? { ok: true, article }
      : { ok: false, error: '没有找到正文，请等待页面加载完成后再保存。' };
  }
  const meta = parseBiliMeta(doc, url, kind, mainWorld);
  if (!meta || !meta.title) {
    return { ok: false, error: '没有读取到视频信息，请等待页面加载完成后再保存。' };
  }
  return { ok: true, article: renderVideoCard(meta, url, saveTimestamp) };
}

export const bilibiliSiteAdapter: SiteAdapter = {
  id: 'bilibili',
  siteLabel: '哔哩哔哩',
  matchUrl: (url) => biliPageKind(url) !== null,
  needsMainWorldState: (url) => {
    const kind = biliPageKind(url);
    return kind === 'video' || kind === 'bangumi';
  },
  probe: (doc, url, mainWorld): SiteProbeResult | null => {
    const kind = biliPageKind(url);
    if (!kind) return null;
    if (kind === 'column' || kind === 'opus') {
      return {
        siteId: 'bilibili',
        siteLabel: '哔哩哔哩',
        pageKind: kind,
        badgeText: '已识别：哔哩哔哩专栏 / 动态',
        description: '完整离线保存正文与高清配图，已屏蔽评论区与推荐。',
        preferredTab: 'article',
      };
    }
    const meta = parseBiliMeta(doc, url, kind, mainWorld);
    const sec = meta?.currentSec ?? null;
    const hasTime = typeof sec === 'number' && sec >= 1;
    return {
      siteId: 'bilibili',
      siteLabel: '哔哩哔哩',
      pageKind: kind,
      badgeText: kind === 'bangumi' ? '已识别：哔哩哔哩番剧' : '已识别：哔哩哔哩视频',
      description: '保存高清封面、简介、分 P/章节与回跳链接（不下载视频文件）。',
      preferredTab: 'article',
      imageCountHint: meta?.cover ? 1 : 0,
      mediaTimestampSec: hasTime ? sec : null,
      toggle: {
        prefKey: BILI_TIMESTAMP_PREF_KEY,
        defaultValue: true,
        label: '记下当前播放时间点',
        hint: hasTime ? `生成一键回跳 ${formatClock(sec as number)} 的链接` : '播放视频后可记录当前进度',
      },
    };
  },
  extractArticle: async (doc, _win, url, options): Promise<ArticleExtraction> => {
    const kind = biliPageKind(url);
    if (!kind) return { ok: false, error: '不是可识别的哔哩哔哩页面。' };
    const saveTimestamp = options.prefs?.biliSaveTimestamp !== false;
    return renderBiliArticle(doc, url, kind, options.mainWorld, saveTimestamp);
  },
  collectImages: async (doc, _win, url, options): Promise<SiteCollectedImages | null> => {
    const kind = biliPageKind(url);
    if (!kind) return null;
    const author =
      textOf(doc.querySelector('.up-name, .opus-module-author__name, .bili-dyn-item__author')) || null;
    if (kind === 'video' || kind === 'bangumi') {
      const meta = parseBiliMeta(doc, url, kind, options.mainWorld);
      if (!meta?.cover) return null;
      const image: CollectedPageImage = {
        url: meta.cover,
        alt: meta.title,
        caption: meta.author ? `UP 主：${meta.author}` : '',
        width: 0,
        height: 0,
        author: meta.author ?? undefined,
        sourceUrl: meta.canonicalUrl,
        previewUrl: meta.cover,
      };
      return {
        pageUrl: url,
        pageTitle: meta.title,
        author: meta.author,
        sourceUrl: meta.canonicalUrl,
        images: [image],
      };
    }
    const images: CollectedPageImage[] = articleImages(doc, kind).map((imageUrl) => ({
      url: imageUrl,
      alt: doc.title,
      caption: author ? `作者：${author}` : '',
      width: 0,
      height: 0,
      author: author ?? undefined,
      sourceUrl: url,
      previewUrl: imageUrl,
    }));
    return { pageUrl: url, pageTitle: doc.title, author, sourceUrl: url, images };
  },
};
