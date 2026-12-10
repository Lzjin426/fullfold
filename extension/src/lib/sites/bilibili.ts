/**
 * 哔哩哔哩档位 A 适配：视频/番剧只存标准 Markdown 视频卡片 + 元信息 + 简介 + 分 P/章节 + 回跳，
 * 绝不下载视频文件；专栏与图文动态完整离线保存正文与高清配图。评论区与推荐彻底不读。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';
import { attachSiteSnapshot } from './socialSnapshot';
import { buildBiliSnapshotDocument } from './biliSnapshot';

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
    const u = new URL(url);
    const match = u.pathname.match(BV_RE);
    if (match) return match[1];
    // 合集页 /list/...?bvid=BV... 也要能定位到实际视频。
    if (/^\/list\//.test(u.pathname)) {
      const queryBv = u.searchParams.get('bvid') ?? '';
      return /^BV[0-9A-Za-z]+$/i.test(queryBv) ? queryBv : null;
    }
    return null;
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
    // 只接受网页图片协议：data:/blob:/javascript: 都不能写进快照或下载清单。
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return '';
    u.protocol = 'https:';
    u.pathname = u.pathname.replace(/@[^/]*$/, '');
    return u.href;
  } catch {
    return '';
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

/** `2026年11月15日 09:40` / `2026-11-15` / ISO 时间串 → `YYYY-MM-DD`。 */
function normalizeBiliDate(raw: string): string | null {
  const match = raw.match(/(\d{4})\s*(?:[-/.]|年)\s*(\d{1,2})\s*(?:[-/.]|月)\s*(\d{1,2})\s*日?/);
  if (!match) return null;
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) return null;
  return `${match[1]}-${String(month).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

/**
 * 发布日期：优先页面上显示的日期文本（opus 作者模块等），主世界时间戳兜底。
 * 新 opus 布局把日期放在 `.opus-module-author__pub__text`，且用「年月日」中文格式。
 */
export function biliPublishedAt(
  doc: Document,
  mainWorld?: Record<string, unknown> | null,
): string | null {
  for (const selector of [
    '.opus-module-author__pub__text',
    '.opus-module-author__pubdate',
    '.opus-module-author__pub',
    '.pubdate-ip-text',
    '.pubdate',
    '.publish-text',
    '.read-info-pubdate',
  ]) {
    const date = normalizeBiliDate(textOf(doc.querySelector(selector)));
    if (date) return date;
  }
  // 模板类名会变：只在作者信息区整块文本里再找一次中文日期，避免标题里的日期被误当成发布时间。
  for (const selector of ['.opus-module-author', '.opus-module-info', '.read-info']) {
    const date = normalizeBiliDate(textOf(doc.querySelector(selector)));
    if (date) return date;
  }
  const metaDate = normalizeBiliDate(
    doc
      .querySelector('meta[property="article:published_time"], meta[itemprop="datePublished"]')
      ?.getAttribute('content') ?? '',
  );
  if (metaDate) return metaDate;
  return unixDate(mainWorld?.opusPubTs ?? mainWorld?.readPubTs);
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

function pageNumber(url: string): number | null {
  try {
    const raw = new URL(url).searchParams.get('p');
    const p = Number(raw);
    return Number.isInteger(p) && p > 1 ? p : null;
  } catch {
    return null;
  }
}

/** 清掉 query/hash，用于专栏/动态规范地址。 */
function cleanCanonical(url: string): string {
  try {
    const u = new URL(url);
    u.search = '';
    u.hash = '';
    return u.href;
  } catch {
    return url.split('#')[0].split('?')[0];
  }
}

function canonicalVideoUrl(url: string, kind: BiliPageKind, p?: number): string {
  if (kind === 'bangumi') {
    const ep = epId(url);
    return ep ? `https://www.bilibili.com/bangumi/play/ep${ep}` : cleanCanonical(url);
  }
  const bv = biliVideoId(url);
  if (!bv) return cleanCanonical(url);
  const page = p ?? pageNumber(url);
  return `https://www.bilibili.com/video/${bv}${page && page > 1 ? `?p=${page}` : ''}`;
}

/** 分 P 目录和章节必须基于不带 query 的地址重新拼，避免 ?p=2?p=3。 */
function videoBaseUrl(canonical: string): string {
  return cleanCanonical(canonical);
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

function domMeta(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld?: Record<string, unknown> | null,
): BiliMeta | null {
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
  // 联合投稿会在 UP 信息区列出多位作者；第一位作为主作者，其余进 coAuthors。
  const authorNodes = Array.from(
    doc.querySelectorAll(
      '.video-info-container .up-name, .up-info .up-name, .up-info--name, .opus-module-author__name',
    ),
  );
  const authorNames = Array.from(
    new Set(authorNodes.map((node) => textOf(node)).filter(Boolean)),
  );
  const author =
    authorNames[0] ||
    textOf(doc.querySelector('.up-name, .up-info--name, .opus-module-author__name, .bili-dyn-item__author')) ||
    null;
  const desc =
    textOf(doc.querySelector('.basic-desc-info, .desc-info-text, .opus-module-content, #read-article-holder')) || '';
  const cover =
    doc.querySelector('meta[property="og:image"]')?.getAttribute('content')?.trim() ||
    (doc.querySelector('.video-cover img, .bili-album__preview__picture__img') as HTMLImageElement | null)?.src ||
    null;
  return {
    kind,
    title,
    cover: cover ? cleanBiliImage(cover) : null,
    author,
    coAuthors: authorNames.slice(1),
    duration: textOf(doc.querySelector('.bpx-player-ctrl-time-duration, .duration')) || '',
    publishedAt: biliPublishedAt(doc, mainWorld),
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
      canonicalUrl: canonicalVideoUrl(url, kind),
    };
  }
  if (kind === 'bangumi') {
    const urlEp = epId(url);
    const media = state.mediaInfo as Record<string, unknown> | undefined;
    const ep = state.epInfo as Record<string, unknown> | undefined;
    const stateEp = String(state.epId ?? ep?.id ?? '');
    if (!urlEp || stateEp !== urlEp) return null;
    if (!media && !ep) return null;
    const dom = domMeta(doc, url, kind);
    const title =
      [media?.title, ep?.titleFormat ?? ep?.long_title]
        .map((value) => String(value ?? '').trim())
        .filter(Boolean)
        .join(' · ') ||
      dom?.title ||
      doc.title;
    return {
      ...(dom ?? {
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
      currentSec:
        Number.isFinite(Number(state.currentTime)) && Number(state.currentTime) >= 1
          ? Math.floor(Number(state.currentTime))
          : currentTimeFromDom(doc),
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
  return domMeta(doc, url, kind, mainWorld);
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
    const base = videoBaseUrl(canonical);
    for (const page of meta.pages) {
      const suffix = page.page > 1 ? `?p=${page.page}` : '';
      parts.push(`- [P${page.page} · ${page.part || '分 P'}（${page.duration}）](${base}${suffix})`);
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

const BILI_EXCLUDED =
  'bili-comments, .comment, .comment-wrapper, #comment, #commentapp, .rec-list, .recommend-list-v1';

function articleScope(doc: Document, kind: BiliPageKind): Element | null {
  if (kind === 'column') {
    return doc.querySelector('#read-article-holder, .article-content, .opus-module-content');
  }
  // 动态正文与 bili-album 是同级节点，必须拿外层容器，不能只取 .bili-rich-text。
  const dynamic = doc.querySelector('.bili-dyn-item__main');
  if (dynamic) return dynamic;
  return doc.querySelector('.opus-detail, .opus-module-content, .bili-rich-text');
}

/** 正文配图：头像、挂件、表情、评论与过小的装饰图一律不算。 */
function articleImageUrl(img: Element): string | null {
  if (
    img.closest(
      `.avatar, .bili-avatar, .up-info, .opus-module-author, .bili-dyn-item__avatar, ${BILI_EXCLUDED}`,
    )
  ) {
    return null;
  }
  const raw =
    img.getAttribute('data-src') ||
    (img as HTMLImageElement).currentSrc ||
    img.getAttribute('src') ||
    '';
  // `/bfs/face/` 是 B 站头像专用目录：opus 布局的头像类名对不上 `.avatar` 也能拦住。
  if (!raw || /avatar|emoji|\/bfs\/face\//i.test(raw)) return null;
  const width = Number(img.getAttribute('width') ?? 0);
  if (width && width < 120) return null;
  return cleanBiliImage(raw);
}

export function articleImages(doc: Document, kind: BiliPageKind): string[] {
  const scope = articleScope(doc, kind);
  if (!scope) return [];
  const out: string[] = [];
  for (const img of Array.from(scope.querySelectorAll('img'))) {
    const url = articleImageUrl(img);
    if (url && !out.includes(url)) out.push(url);
  }
  return out;
}

function plainTextBlocks(scope: Element): string[] {
  // 老动态/opus 正文可能整体是 div + <br>，没有 p/li 可抓；此时按可见行兜底。
  const clone = scope.cloneNode(true) as Element;
  clone.querySelectorAll(BILI_EXCLUDED).forEach((node) => node.remove());
  clone.querySelectorAll('br').forEach((br) => br.replaceWith('\n'));
  // 没有 p/li 的老正文常是嵌套 div，补行尾换行，避免两段粘成一行。
  clone.querySelectorAll('div, section, article, figure, figcaption').forEach((node) => {
    node.append('\n');
  });
  return (clone.textContent ?? '')
    .split(/\n+/)
    .map((line) => line.replace(/\s+/g, ' ').trim())
    .filter(Boolean);
}

function isTextBlock(el: Element): boolean {
  return /^(?:h1|h2|h3|p|blockquote|li)$/i.test(el.tagName);
}

function textBlockMarkdown(el: Element): string {
  const text = textOf(el);
  if (!text) return '';
  switch (el.tagName.toLowerCase()) {
    case 'h1':
      return `# ${text}`;
    case 'h2':
      return `## ${text}`;
    case 'h3':
      return `### ${text}`;
    // blockquote/li 的文本已由外层节点整体输出，内部 p/li 不能重复。
    case 'li':
      return `- ${text}`;
    case 'blockquote':
      return `> ${text}`;
    default:
      return text;
  }
}

/**
 * 按 DOM 原始顺序输出正文与配图：段落、标题、引用、列表与图片交错，
 * 不再把所有配图抽出来堆到文末，图文对应关系不丢。
 */
function articleMarkdown(scope: Element): { markdown: string; images: string[] } {
  const blocks: string[] = [];
  const images: string[] = [];
  let textBlocks = 0;
  const pushImage = (img: Element): void => {
    const url = articleImageUrl(img);
    if (!url || images.includes(url)) return;
    images.push(url);
    blocks.push(`![](${url})`);
  };
  const visit = (root: Element): void => {
    for (const child of Array.from(root.children)) {
      if (child.closest(BILI_EXCLUDED)) continue;
      const tag = child.tagName.toLowerCase();
      if (tag === 'img') {
        pushImage(child);
        continue;
      }
      // figure 里的说明文字保持原样丢弃，只取图片本身（与原行为一致）。
      if (tag === 'figure') {
        for (const img of Array.from(child.querySelectorAll('img'))) pushImage(img);
        continue;
      }
      if (isTextBlock(child)) {
        const block = textBlockMarkdown(child);
        if (block) {
          blocks.push(block);
          textBlocks += 1;
        }
        // 段落里内嵌的图紧跟在这一段之后。
        for (const img of Array.from(child.querySelectorAll('img'))) pushImage(img);
        continue;
      }
      visit(child);
    }
  };
  visit(scope);
  // 老动态/opus 正文可能整体是 div + <br>，没有 p/li 可抓；此时按可见行兜底，
  // 图片无法可靠定位，仍按收集顺序排在文字后面。
  if (textBlocks === 0) {
    return {
      markdown: [plainTextBlocks(scope).join('\n'), ...blocks].filter(Boolean).join('\n\n').trim(),
      images,
    };
  }
  return { markdown: blocks.join('\n\n').trim(), images };
}

function renderArticlePage(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld?: Record<string, unknown> | null,
): ExtractedArticle | null {
  const scope = articleScope(doc, kind);
  if (!scope) return null;
  const title =
    textOf(doc.querySelector('.opus-module-title, .title-container h1, h1.article-title, h1')) || doc.title;
  const author = textOf(doc.querySelector('.opus-module-author__name, .up-name, .author-name')) || null;
  const { markdown, images } = articleMarkdown(scope);
  if (!markdown) return null;
  const excerpt = markdown.replace(/!\[[^\]]*\]\([^)]*\)/g, ' ').replace(/\s+/g, ' ').trim();
  return {
    title,
    author,
    published_at: biliPublishedAt(doc, mainWorld),
    excerpt: excerpt.slice(0, 120) || null,
    site: 'bilibili.com',
    cover: images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    wordCount: markdown.length,
    sourceUrl: cleanCanonical(url),
  };
}

export function renderBiliArticle(
  doc: Document,
  url: string,
  kind: BiliPageKind,
  mainWorld: Record<string, unknown> | null | undefined,
  saveTimestamp: boolean,
): ArticleExtraction {
  // 快照失败只影响「网页快照」视图，纯净阅读与封面图照旧保存。
  const attachSnapshot = (article: ExtractedArticle, meta: BiliMeta | null): ExtractedArticle => {
    try {
      attachSiteSnapshot(article, buildBiliSnapshotDocument(doc, url, kind, meta));
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(`[fullfold] B 站快照生成失败，仅保留纯净阅读：${detail}`);
    }
    return article;
  };
  if (kind === 'column' || kind === 'opus') {
    const article = renderArticlePage(doc, url, kind, mainWorld);
    if (!article) return { ok: false, error: '没有找到正文，请等待页面加载完成后再保存。' };
    return { ok: true, article: attachSnapshot(article, null) };
  }
  const meta = parseBiliMeta(doc, url, kind, mainWorld);
  if (!meta || !meta.title) {
    return { ok: false, error: '没有读取到视频信息，请等待页面加载完成后再保存。' };
  }
  return { ok: true, article: attachSnapshot(renderVideoCard(meta, url, saveTimestamp), meta) };
}

export const bilibiliSiteAdapter: SiteAdapter = {
  id: 'bilibili',
  siteLabel: '哔哩哔哩',
  matchUrl: (url) => biliPageKind(url) !== null,
  needsMainWorldState: (url) => {
    const kind = biliPageKind(url);
    // 视频/番剧取播放进度；专栏/动态取作者模块的发布时间戳。
    return kind === 'video' || kind === 'bangumi' || kind === 'column' || kind === 'opus';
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
      sourceUrl: cleanCanonical(url),
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: doc.title,
      author,
      sourceUrl: cleanCanonical(url),
      images,
    };
  },
};
