import { t, tf } from './i18n';
import { canonicalPageUrl } from './canonicalUrl';
/**
 * 整页文章提取（对齐 Obsidian Web Clipper 的活 DOM 架构）：
 * 1. 在目标标签页内直接基于真实渲染的 `document` + `window.getComputedStyle` 构造无副作用克隆 DOM：
 *    - 还原微信/知乎等站点的懒加载图片属性（data-src / data-actualsrc / data-original 等）；
 *    - 把 `display: flex / grid` 容器直属子节点的隐形 `<br>` 还原为空格/无缝连接（防止 Flex 布局 + 浏览器翻译炸碎段落）；
 *    - 用真实计算样式标记隐藏/折叠容器（display:none / visibility:hidden / opacity:0 / max-height:0）；
 *    - 补充图片真实渲染尺寸，让 Defuddle 的小图过滤准确生效；
 *    - 把大尺寸 CSS 背景图提升为 <img>（Defuddle 不解析背景图）；页首主视觉候选刻意不插入克隆，
 *      Defuddle 后正文无图时再补到开头，避免把顶部假界面容器带进正文。
 *    - 剔除营销页的假界面 mockup 容器（类名含 mock 的产品界面）及其产品截图，
 *      占位文案与装饰截图都不是正文。
 *    - 落地页形态（多个 section 拼装、没有 article/main 语义容器）上，Defuddle 的
 *      partial selector 会按类名子串误删 hero / tabs 区块；首次结果偏少时关掉
 *      partial selectors 重跑一次，把被误删的正常文案救回来（见 shouldRelaxPartialSelectors）。
 *    - 挂载原页面 `styleSheets`，恢复 Defuddle 移动端布局识别能力。
 * 2. 对 X / Twitter 推文与长推走专用提取器（完整保留正文、外链与高清配图）。
 * 3. 其余网页交给浏览器原生版 `defuddle/full` 提取干净 HTML + Markdown + 元数据。
 */

import Defuddle from 'defuddle/full';
import {
  BG_IMAGE_ALWAYS_BLOCKING_SELECTOR,
  BG_IMAGE_AREA_SELECTOR,
  BG_IMAGE_MEDIA_MIN_AREA,
  BG_IMAGE_MEDIA_SELECTOR,
  BG_IMAGE_SKIP_SELECTOR,
  BG_IMAGE_URL_RE,
  pickHeroBackgroundImage,
  pickPromotableBackgroundImage,
  type BgImagePromotion,
} from './bgImage';
import { LIVE_SVG_INDEX_ATTR, rasterizeInlineSvgs, type SvgRasterizer } from './inlineSvg';
import { upgradeImageUrl } from './imageFetch';
import {
  collectOriginalImageCandidates,
  linkedOriginalUrl,
  resolveOriginalImageUrl,
} from './imageResolve';
import { isJunkImageUrl } from './imageJunk';
import {
  extractClipTemplate,
  templateImageUrls,
  validateTemplateLimits,
  type ClipTemplate,
} from './templates';
import {
  MAX_ARTICLE_VIDEOS,
  isHttpMediaUrl,
  isPosterDataUrl,
  videoTag,
  type ExtractedVideo,
} from './inlineVideo';
import { LAZY_IMAGE_ATTRS } from './lazyAttrs';
import { platformFromUrl } from './video';
import { buildSnapshotDocument } from './snapshot';
import { warmPageForSnapshot } from './snapshotSweep';
import { extractArticleMeta, mergeArticleMeta, type ArticleMeta } from './articleMeta';
import { applyArticleMeta, enhanceSnapshotHtml } from './articleMetaFormat';
import { findAdapterForDocument } from './sites/registry';
import { hasPendingZhihuMath } from './sites/zhihu';
import {
  X_MAX_THREAD,
  attachXMediaViewerImages,
  buildXThreadArticle,
  collectXThreadLive,
  extractXFromDocument,
  isXArticleDocument,
  isXArticleUrl,
  isXDetailUrl,
  isXNonContentImageUrl,
  isXUrl,
  orderXThread,
  parseXTweet,
  xEmptyStateMessage,
  xStatusIdFromUrl,
  xTweetKey,
  xTweetArticles,
  type XMeta,
  type XPageKind,
  type XProgress,
  type XScrollEnv,
  type XTweet,
} from './x';
import {
  buildXSnapshotDocument,
  captureXArticleSlice,
  captureXTweetSlice,
  orderXSnapshots,
  type XTweetSlice,
} from './sites/xSnapshot';

/* ------------------------------------------------------------------ */
/* 反爬 / Cloudflare 拦截页识别（不把拦截页保存成假文章）               */
/* ------------------------------------------------------------------ */

const CHALLENGE_TITLE_RE =
  /^(?:attention required!?\s*\|?\s*cloudflare|just a moment\.{0,3}|please wait\.{0,3}|sorry, you have been blocked(?:\s*\|\s*cloudflare)?|access denied\s*\|.*(?:used cloudflare|cloudflare)|checking your browser.*|web page blocked|ddos-guard.*)$/i;

const CHALLENGE_TEXT_RE =
  /(?:sorry, you have been blocked|you are unable to access|attention required!?\s*\|?\s*cloudflare|checking if the site connection is secure|verify you are human|enable javascript and cookies to continue|please enable cookies|performance(?:\s*&| and) security by cloudflare|cloudflare ray id|error 1020|just a moment\.{0,3})/i;

const CHALLENGE_NODE_SELECTOR = [
  '#challenge-form',
  '#challenge-error-text',
  '#challenge-running',
  '#challenge-stage',
  '#cf-challenge-running',
  '#cf-error-details',
  '.cf-error-details',
  '#cf-please-wait',
  '#cf-wrapper',
  '[id^="cf-chl-widget"]',
  '[class*="cf-challenge"]',
  'form[action*="cdn-cgi/challenge-platform"]',
  'script[src*="challenges.cloudflare.com"]',
  'script[src*="cdn-cgi/challenge-platform"]',
  'iframe[src*="challenges.cloudflare.com"]',
].join(',');

/**
 * 仅识别明确的 Cloudflare / 反爬挑战与拦截页（标题命中、挑战节点 + 文案或强拦截文案，
 * 且页面本身很短），正常 Cloudflare 托管的长文章不会命中。
 */
export function isBlockedChallengePage(doc: Document): boolean {
  const title = (doc.title ?? '').replace(/\s+/g, ' ').trim();
  const bodyText = (doc.body?.textContent ?? '').replace(/\s+/g, ' ').trim();
  // 正常文章页通常正文较长；拦截页只有提示文案。
  if (bodyText.length > 6000) return false;
  if (CHALLENGE_TITLE_RE.test(title)) return true;
  let challengeScript = false;
  for (const script of Array.from(doc.querySelectorAll('script'))) {
    const source = `${script.getAttribute('src') ?? ''} ${script.textContent ?? ''}`;
    if (/_cf_chl_opt|challenges\.cloudflare\.com|cdn-cgi\/challenge-platform|cf-browser-verification/i.test(source)) {
      challengeScript = true;
      break;
    }
  }
  const challengeNode =
    challengeScript || doc.querySelector(CHALLENGE_NODE_SELECTOR) !== null;
  if (!challengeNode) return false;
  return CHALLENGE_TEXT_RE.test(bodyText) || bodyText.length <= 1200;
}

export function blockedChallengeError(): string {
  return t('当前页面被网站的反爬/安全验证（Cloudflare）拦截，没有保存任何内容；请在浏览器中完成验证或稍后重试。');
}

export interface ExtractedArticle {
  title: string;
  author: string | null;
  published_at: string | null;
  excerpt: string | null;
  site: string;
  cover: string | null;
  markdown: string;
  html: string;
  text: string;
  inlineImages: string[];
  wordCount: number;
  /** 仅由快照样式表背景引出的装饰图；随载荷下载，失败不计入「正文未本地化」。 */
  snapshotBackgroundImages?: string[];
  /** 高保真离线快照（完整文档，保留 head/style/类名）。 */
  snapshotHtml?: string;
  /** X 专项提取的识别结果（长文章 / 长串 / 单帖与截断提示）。 */
  xMeta?: XMeta;
  /** 正文原位视频（与 Markdown 里的 `<video data-ff-id>` 一一对应）。 */
  videos?: ExtractedVideo[];
  /** 站点适配器给出的干净规范链接（去 tracking / 回跳参数），用于查重与来源展示。 */
  sourceUrl?: string;
  /** 仅本机私有打开链接（小红书分享最小 xsec_token）；绝不进公开来源/正文/快照。 */
  privateSourceUrl?: string;
  /** 作者头像远程地址（http/https）；由后台单独本地化为 `files/avatar.png`，不进正文配图。 */
  authorAvatarUrl?: string | null;
  /** X 引用作者的小图清单，按正文头像标记的编号保存，独立于正文图片。 */
  quoteAvatarUrls?: string[];
  /** 每张正文/封面图（按主 URL 索引）的原图失败后可用候选（仍只允许 http/https）。 */
  imageFallbacks?: Record<string, string[]>;
  /** 每张正文/封面图（按主 URL 索引）的单图元数据：作者/原页/EXIF/实况伴生视频。 */
  imageMeta?: Record<
    string,
    {
      author?: string | null;
      sourceUrl?: string | null;
      publishedAt?: string | null;
      exif?: import('./types').CaptureExif | null;
      liveVideoUrl?: string | null;
    }
  >;
  /** 可选三类网页模板（购物 / 选型 / 表格）；缺证据时不设置。 */
  template?: ClipTemplate;
}

/** 整页提取失败归类：与 tabExtract.ts 的错误文案一一对应。 */
export type ExtractFailureKind =
  | 'restricted-page'
  | 'injection-rejected'
  | 'context-lost'
  | 'empty-result'
  | 'unknown-error';

export type ArticleExtraction =
  | { ok: true; article: ExtractedArticle }
  | { ok: false; error: string; failureKind?: ExtractFailureKind };

const LAZY_SRC_ATTRS = LAZY_IMAGE_ATTRS;
const FLEX_OR_GRID_RE = /^(?:inline-)?(?:flex|grid)$/i;
const CJK_TRAILING_PUNCT_RE = /^[、，。；：！？）》】」』]/;
const CJK_LEADING_PUNCT_RE = /[、，。（《【「『]$/;

/**
 * 营销页的「假界面 / 产品截图」装饰容器：营销页常用 div + CSS 画一个桌面 App 界面来演示产品，
 * 里面的 "Type a message…"、"Introduce yourself" 等只是占位文案，不是正文。
 * 这类容器通常没有 aria-hidden / inert / pointer-events:none 信号，唯一可靠特征是类名含 mock
 * （如 desktop-mock、MockPanel），按类名大小写不敏感匹配。
 */
export const DECORATIVE_MOCK_SELECTOR = '[class*="mock" i]';

/**
 * 假界面产品截图的文件名特征：营销页给产品演示截图起名常带 mock
 * （如 desktop-mock-en-Bp--WSqP.png）。这类 `<img>` 是 mock 树的兄弟节点（同属
 * desktop-window 外壳），删掉 mock 树后它会留下来被当成正文配图，需要一并剔除。
 */
export const DECORATIVE_MOCK_IMAGE_SELECTOR = 'img[src*="mock" i]';

/**
 * 预处理页面 HTML 字符串：把微信/知乎等站点的懒加载属性还原到 `src`，
 * 避免提取正文后丢图或保留空白 svg 占位。
 */
export function hydrateLazyImagesInHtml(pageHtml: string, pageUrl: string): string {
  if (typeof DOMParser === 'undefined') return pageHtml;
  try {
    const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
    hydrateLazyImagesInRoot(doc, pageUrl);
    return '<!doctype html>\n' + doc.documentElement.outerHTML;
  } catch {
    return pageHtml;
  }
}

function hydrateLazyImagesInRoot(root: Document | Element, pageUrl: string): void {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    hydrateSingleImage(img, pageUrl);
  }
}

function hydrateSingleImage(img: Element, pageUrl: string, live?: Element | null): void {
  const picture = img.closest('picture');
  const pictureSrcsets = picture
    ? Array.from(picture.querySelectorAll('source')).map((source) => source.getAttribute('srcset'))
    : [];
  const lazySources: string[] = [];
  for (const attr of LAZY_SRC_ATTRS) {
    const value = img.getAttribute(attr);
    if (value && value.trim()) lazySources.push(value.trim());
  }
  const candidates = collectOriginalImageCandidates({
    baseUrl: pageUrl,
    currentSrc: (live as HTMLImageElement | null)?.currentSrc,
    src: img.getAttribute('src'),
    srcset: img.getAttribute('srcset'),
    pictureSrcsets,
    lazySources,
    preferred: linkedOriginalUrl(img, pageUrl),
  });
  const chosen = candidates[0] ?? '';
  if (chosen) img.setAttribute('src', chosen);
  // 原图候选（可能是链接包裹的 4000px 原图）已写入 src，清掉克隆/占位文档里残留的
  // srcset/source 候选，防止 Defuddle 再按较小的 srcset 规格覆盖回缩略图。
  img.removeAttribute('srcset');
  img.removeAttribute('sizes');
  if (picture) {
    for (const source of Array.from(picture.querySelectorAll('source'))) {
      source.removeAttribute('srcset');
      source.removeAttribute('sizes');
    }
  }
}

interface DocumentImageCandidates {
  primary: string;
  candidates: string[];
}

/** 扫描活文档/归一化文档里的图片，按与拖拽/批量相同的规则记下主候选和降级候选。 */
function collectDocumentImageCandidates(root: Document, pageUrl: string): DocumentImageCandidates[] {
  const records: DocumentImageCandidates[] = [];
  for (const raw of Array.from(root.querySelectorAll('img'))) {
    const img = raw as HTMLImageElement;
    const picture = img.closest('picture');
    const pictureSrcsets = picture
      ? Array.from(picture.querySelectorAll('source')).map((source) => source.getAttribute('srcset'))
      : [];
    const lazySources: string[] = [];
    for (const attr of LAZY_SRC_ATTRS) {
      const value = img.getAttribute(attr);
      if (value && value.trim()) lazySources.push(value.trim());
    }
    const candidates = collectOriginalImageCandidates({
      baseUrl: pageUrl,
      currentSrc: typeof img.currentSrc === 'string' ? img.currentSrc : '',
      src: img.getAttribute('src'),
      srcset: img.getAttribute('srcset'),
      pictureSrcsets,
      lazySources,
      preferred: linkedOriginalUrl(img, pageUrl),
    });
    if (candidates.length > 0) records.push({ primary: candidates[0]!, candidates });
  }
  return records;
}

/**
 * 把文章封面/正文图对齐到共享的原图候选：若正文引用了同一张图的小规格地址，
 * 主地址改用最高质量候选，其余候选记入 imageFallbacks 供保存期失败降级与正文映射。
 */
function applyOriginalImageFallbacks(
  article: ExtractedArticle,
  records: readonly DocumentImageCandidates[],
  pageUrl: string,
): void {
  if (records.length === 0) return;
  const byCandidate = new Map<string, DocumentImageCandidates>();
  for (const record of records) {
    for (const candidate of record.candidates) {
      if (!byCandidate.has(candidate)) byCandidate.set(candidate, record);
    }
  }
  const lookupKey = (raw: string): string => {
    const value = raw.trim();
    if (!value || /^(data|blob|javascript|about):/i.test(value)) return value;
    return resolveOriginalImageUrl(value, pageUrl) || value;
  };
  const fallbackMap: Record<string, string[]> = {};
  for (const [url, list] of Object.entries(article.imageFallbacks ?? {})) {
    const target = lookupKey(url);
    if (!target) continue;
    fallbackMap[target] = Array.from(new Set([...(fallbackMap[target] ?? []), ...list]));
  }
  const mergeFallback = (target: string, values: string[]): void => {
    const cleaned = values
      .map((value) => lookupKey(value))
      .filter((value) => value && value !== target && /^https?:/i.test(value));
    if (cleaned.length === 0) return;
    fallbackMap[target] = Array.from(new Set([...(fallbackMap[target] ?? []), ...cleaned]));
  };
  const normalize = (raw: string | null): string | null => {
    if (!raw) return null;
    const key = lookupKey(raw);
    const record = byCandidate.get(key);
    if (!record) return raw;
    mergeFallback(record.primary, [...record.candidates, raw]);
    return record.primary;
  };
  const cover = normalize(article.cover);
  if (cover) article.cover = cover;
  const seen = new Set<string>();
  const inline: string[] = [];
  for (const raw of article.inlineImages) {
    const normalized = normalize(raw) ?? raw;
    if (!normalized || seen.has(normalized)) continue;
    seen.add(normalized);
    inline.push(normalized);
  }
  article.inlineImages = inline;
  if (Object.keys(fallbackMap).length > 0) {
    article.imageFallbacks = fallbackMap;
  }
}

/**
 * 在不改动真实页面 DOM 的前提下，基于活 `document` 与 `window.getComputedStyle`
 * 构造一份保留浏览器真实渲染语义的克隆 Document 供 Defuddle 解析。
 */
export function prepareLiveDocumentClone(
  liveDoc: Document,
  win: Window,
  pageUrl: string,
): Document {
  return prepareLiveDocument(liveDoc, win, pageUrl).doc;
}

/**
 * 预处理结果：克隆文档 + 背景图候选（含尺寸与是否已插入）+ 正文视频候选。
 * `heroImage` 是刻意不插入克隆文档的页首主视觉，Defuddle 后正文无图时补到开头。
 */
export interface PreparedLiveDocument {
  doc: Document;
  bgImages: BgImagePromotion[];
  heroImage: BgImagePromotion | null;
  /** 正文主容器里的 `<video>`：真实元数据留在扩展侧，克隆里只放占位地址过 Defuddle。 */
  videos: InlineVideoCandidate[];
}

/**
 * 普通网页正文视频候选：克隆 DOM 里写一个 `.invalid` 占位直链，
 * Defuddle 原样保留 `<video>`（会洗掉 poster 与自定义属性），转换后再精准还原。
 */
export interface InlineVideoCandidate {
  /** `https://fullfold.invalid/inline-video/N`；只在本地流转，绝不进载荷。 */
  placeholder: string;
  video: Omit<ExtractedVideo, 'id'>;
}

/** 正文视频占位主机：保留 TLD `.invalid`，永远不会被真正请求。 */
const INLINE_VIDEO_PLACEHOLDER_BASE = 'https://fullfold.invalid/inline-video';
/**
 * 明显不是正文的容器：侧栏、广告、推荐、登录弹窗等里的视频一律不采。
 * 评论区必须用**精确选择器**：GitHub Issue/PR 主帖就是 `.comment-body.markdown-body`，
 * 绝不能因为类名含 comment 就把正文主帖的视频误杀。
 */
const INLINE_VIDEO_NOISE_SELECTOR = [
  'nav',
  'aside',
  'footer',
  'header',
  '[role="navigation"]',
  '[role="banner"]',
  '[role="complementary"]',
  '[class*="sidebar"]',
  '[class*="advert"]',
  '[class*="ads-"]',
  '[class*="ad-slot"]',
  '[class*="adsbygoogle"]',
  '[class*="recommend"]',
  '[class*="related-"]',
  '[class*="cookie"]',
  '[class*="modal"]',
  '[class*="popup"]',
  '#comments',
  '#comment',
  '.comments',
  '.comments-area',
  '.comment',
  '.comment-list',
  '.comment-thread',
  '.comment-item',
  '.comment-replies',
  '.comment-container',
  '.comment-wrapper',
  '.comment-box',
  '.js-comment',
  '.js-comment-container',
  '.timeline-comment',
  '[data-testid*="comment"]',
  '[class*="comment-section"]',
  '[class*="comments-"]',
  '[class*="commentBox"]',
  '[class*="comment-box"]',
].join(',');

function isNoiseVideoContext(el: Element): boolean {
  try {
    return el.closest(INLINE_VIDEO_NOISE_SELECTOR) !== null;
  } catch {
    return false;
  }
}

/** 视频封面截帧：无 poster 但已解码时用 canvas 截首帧（跨域污染静默忽略）。 */
function captureVideoFramePoster(video: HTMLVideoElement): string | null {
  if (video.readyState < 2 || !video.videoWidth || !video.videoHeight) return null;
  try {
    const canvas = document.createElement('canvas');
    const scale = Math.min(1, 1280 / video.videoWidth);
    canvas.width = Math.round(video.videoWidth * scale);
    canvas.height = Math.round(video.videoHeight * scale);
    const context = canvas.getContext('2d');
    if (!context) return null;
    context.drawImage(video, 0, 0, canvas.width, canvas.height);
    const dataUrl = canvas.toDataURL('image/jpeg', 0.8);
    return isPosterDataUrl(dataUrl) ? dataUrl : null;
  } catch {
    // 跨域视频画布被污染：静默放弃，交给页面 poster / 桌面端兜底。
    return null;
  }
}

function firstVideoMediaUrl(video: HTMLVideoElement, pageUrl: string): string | null {
  const candidates: Array<string | null | undefined> = [
    video.currentSrc,
    video.getAttribute('src'),
    ...Array.from(video.querySelectorAll('source')).map((source) => source.getAttribute('src')),
  ];
  for (const raw of candidates) {
    // 相对路径按页面地址补全，GitHub 的无后缀 assets 直链也照常保留。
    const absolute = absolutize(raw, pageUrl);
    if (absolute) return absolute;
  }
  return null;
}

/** 采集一个正文视频的真实元数据；克隆节点改写成占位直链交给 Defuddle。 */
function prepareInlineVideo(
  live: HTMLVideoElement,
  clone: Element,
  pageUrl: string,
  index: number,
): InlineVideoCandidate | null {
  if (isNoiseVideoContext(live)) return null;
  const rect = safeRect(live);
  // 有布局信息时要求真的可见；jsdom 等无布局环境不做面积判断，避免真机/单测分叉。
  if (rect && rect.width > 0 && rect.height > 0 && (rect.width < 80 || rect.height < 45)) {
    return null;
  }
  const mediaUrl = firstVideoMediaUrl(live, pageUrl);
  const rawPoster = absolutize(live.poster, pageUrl);
  const poster = isHttpMediaUrl(rawPoster) ? rawPoster.trim() : null;
  const posterDataBase64 = poster ? null : captureVideoFramePoster(live);
  const duration = Number(live.duration);
  const placeholder = `${INLINE_VIDEO_PLACEHOLDER_BASE}/${index + 1}`;
  const width = Math.round(live.videoWidth || 0);
  const height = Math.round(live.videoHeight || 0);

  // 克隆里只留占位直链：Defuddle 会保留 src，却会洗掉 poster 与自定义属性。
  clone.setAttribute('src', placeholder);
  clone.removeAttribute('poster');
  for (const source of Array.from(clone.querySelectorAll('source'))) source.remove();
  if (width > 0 && height > 0) {
    clone.setAttribute('width', String(width));
    clone.setAttribute('height', String(height));
  }

  return {
    placeholder,
    video: {
      pageUrl,
      ...(mediaUrl ? { mediaUrl } : {}),
      ...(poster ? { poster } : {}),
      ...(posterDataBase64 ? { posterDataBase64 } : {}),
      platform: platformFromUrl(pageUrl),
      ...(Number.isFinite(duration) && duration > 0 ? { durationMs: Math.round(duration * 1000) } : {}),
      ...(width > 0 ? { width } : {}),
      ...(height > 0 ? { height } : {}),
    },
  };
}

/** 同 `prepareLiveDocumentClone`，但额外带出背景图候选与正文视频候选，供无图文章补页首主视觉。 */
export function prepareLiveDocument(
  liveDoc: Document,
  win: Window,
  pageUrl: string,
): PreparedLiveDocument {
  const cloneDoc = liveDoc.cloneNode(true) as Document;
  const origBody = liveDoc.body;
  const cloneBody = cloneDoc.body;
  const bgImages: BgImagePromotion[] = [];
  let heroImage: BgImagePromotion | null = null;
  const videos: InlineVideoCandidate[] = [];

  if (origBody && cloneBody) {
    const origEls = Array.from(origBody.querySelectorAll('*'));
    const cloneEls = Array.from(cloneBody.querySelectorAll('*'));
    const count = Math.min(origEls.length, cloneEls.length);
    const flexGridBrs: Element[] = [];
    const hiddenEls: Element[] = [];
    const bgInsertions: BgImageInsertion[] = [];
    // 克隆阶段会删除隐藏元素；给 SVG 打上活文档序号，栅格化时按序号找回真实布局尺寸。
    let liveSvgIndex = 0;

    for (let i = 0; i < count; i += 1) {
      const origEl = origEls[i];
      const cloneEl = cloneEls[i];
      const tag = origEl.tagName.toLowerCase();

      if (tag === 'svg') {
        cloneEl.setAttribute(LIVE_SVG_INDEX_ATTR, String(liveSvgIndex));
        liveSvgIndex += 1;
      }

      // 1. 懒加载图片还原 + 真实渲染尺寸回填（供 Defuddle removeSmallImages 精准判断）
      if (tag === 'img') {
        hydrateSingleImage(cloneEl, pageUrl, origEl);
        if (!cloneEl.getAttribute('width') && !cloneEl.getAttribute('height')) {
          const imgEl = origEl as HTMLImageElement;
          const rect = safeRect(origEl);
          const w = Math.round(rect?.width || imgEl.naturalWidth || 0);
          const h = Math.round(rect?.height || imgEl.naturalHeight || 0);
          if (w > 0 && h > 0) {
            cloneEl.setAttribute('width', String(w));
            cloneEl.setAttribute('height', String(h));
          }
        }
      }

      // 2. 读取真实计算样式，收集不可见元素与 Flex/Grid 下的隐形 <br>
      const style = safeComputedStyle(win, origEl);
      if (style && isHiddenByComputedStyle(origEl, style)) {
        hiddenEls.push(cloneEl);
        continue;
      }

      // 2.1 正文视频：真实元数据留在扩展侧，克隆里换成占位直链过 Defuddle。
      if (tag === 'video') {
        const candidate = prepareInlineVideo(origEl as HTMLVideoElement, cloneEl, pageUrl, videos.length);
        if (candidate) videos.push(candidate);
      }

      // 3. 收集可提升的大尺寸 CSS 背景图候选：Defuddle 只认 <img>，背景图容器会被整块丢掉。
      //    这里只记录，等懒加载还原与隐藏移除完成后再统一插入，避免丢内容或残留。
      //    假界面 mockup 里的背景图是装饰截图的一部分，跳过，免得被提升成正文配图或页首主视觉。
      if (
        style &&
        BG_IMAGE_URL_RE.test(style.backgroundImage || '') &&
        origEl.closest(DECORATIVE_MOCK_SELECTOR) === null
      ) {
        const rect = safeRect(origEl);
        const bgUrl = pickPromotableBackgroundImage({
          backgroundImage: style.backgroundImage || '',
          backgroundRepeat: style.backgroundRepeat || '',
          backgroundSize: style.backgroundSize || '',
          width: rect?.width ?? 0,
          height: rect?.height ?? 0,
          hasBlockingMedia: hasBlockingMedia(origEl),
          insideSkipRegion: origEl.closest(BG_IMAGE_SKIP_SELECTOR) !== null,
          pageUrl,
        });
        if (bgUrl && rect) {
          const promotion: BgImagePromotion = {
            url: bgUrl,
            width: Math.round(rect.width),
            height: Math.round(rect.height),
            inserted: false,
          };
          bgImages.push(promotion);
          bgInsertions.push({ anchor: cloneEl, image: promotion });
        }
      }

      if (tag === 'br' && origEl.parentElement) {
        const parentStyle = safeComputedStyle(win, origEl.parentElement);
        if (parentStyle && FLEX_OR_GRID_RE.test(parentStyle.display || '')) {
          flexGridBrs.push(cloneEl);
        }
      }
    }

    // 4. 剔除假界面 mockup 容器：营销页拿 div 树画出的产品界面，占位文案不是正文。
    //    querySelectorAll 返回静态列表，逐个 remove 不会打断遍历（含嵌套 mock 的子孙节点）。
    //    产品截图（文件名带 mock，如 desktop-mock-en.png）是 mock 树的兄弟节点，
    //    不剔掉会被当成正文配图下载。
    for (const el of Array.from(cloneBody.querySelectorAll(DECORATIVE_MOCK_SELECTOR))) {
      el.remove();
    }
    for (const img of Array.from(cloneBody.querySelectorAll(DECORATIVE_MOCK_IMAGE_SELECTOR))) {
      img.remove();
    }

    // 5. 把 Flex/Grid 容器下在浏览器中本不换行的 <br> 替换为合理的文本连接（倒序处理避免干扰）
    for (let i = flexGridBrs.length - 1; i >= 0; i -= 1) {
      replaceFlexBrWithText(flexGridBrs[i], cloneDoc);
    }

    // 6. 移除真实计算样式中不可见或折叠收起态的元素
    for (let i = hiddenEls.length - 1; i >= 0; i -= 1) {
      hiddenEls[i].remove();
    }

    // 7. 统一插入背景图 <img>：一律前置插入，保留容器内的文字/链接语义。
    //    但页面主视觉候选例外：它插进克隆 DOM 会让所在容器（如顶部假界面 header）
    //    被 Defuddle 判为正文，把 mockup 界面文案带进正文；所以主视觉不插入，
    //    等 Defuddle 之后正文无图时再补到开头。
    //    隐藏移除后已脱离克隆树的候选作废；与页面封面同款或 ≥3 个容器共用的纹理不插入，
    //    避免计划卡片底纹被当成正文图重复灌入。
    if (bgInsertions.length > 0) {
      const coverUrls = collectCoverImageUrls(liveDoc, pageUrl);
      const sharedTextureUrls = sharedBackgroundUrls(bgImages);
      const existingImgSrcs = new Set<string>();
      for (const img of Array.from(cloneBody.querySelectorAll('img'))) {
        const src = (img.getAttribute('src') ?? '').trim();
        if (src) existingImgSrcs.add(src);
      }
      const insertable = bgInsertions.filter(({ anchor, image }) => {
        if (!anchor.isConnected || existingImgSrcs.has(image.url)) return false;
        return !coverUrls.has(image.url) && !sharedTextureUrls.has(image.url);
      });
      // 页首主视觉在「本可插入」的候选里选面积最大且达标的一张，随后从插入列表移除。
      heroImage = pickHeroBackgroundImage(insertable.map((insertion) => insertion.image));
      for (const insertion of insertable) {
        const { anchor, image } = insertion;
        if (image === heroImage) continue;
        const img = cloneDoc.createElement('img');
        img.setAttribute('src', image.url);
        img.setAttribute('width', String(image.width));
        img.setAttribute('height', String(image.height));
        img.setAttribute('alt', '');
        anchor.before(img);
        image.inserted = true;
      }
    }
  }

  // 8. 挂载原页面 styleSheets，让 Defuddle 的移动端样式分析照常工作
  try {
    if (liveDoc.styleSheets && liveDoc.styleSheets.length > 0) {
      Object.defineProperty(cloneDoc, 'styleSheets', {
        value: liveDoc.styleSheets,
        configurable: true,
      });
    }
  } catch {
    // 某些环境不允许覆盖只读属性，静默跳过即可
  }

  return { doc: cloneDoc, bgImages, heroImage, videos };
}

interface BgImageInsertion {
  /** 克隆树里的背景图容器；插入到它之前 */
  anchor: Element;
  image: BgImagePromotion;
}

/** 页面封面候选（og:image / twitter:image），按页面地址绝对化后与背景图候选比对。 */
function collectCoverImageUrls(doc: Document, pageUrl: string): Set<string> {
  const urls = new Set<string>();
  const metas = doc.querySelectorAll('meta[property="og:image"], meta[name="twitter:image"]');
  for (const meta of Array.from(metas)) {
    const absolute = absolutize(meta.getAttribute('content'), pageUrl);
    if (absolute) urls.add(upgradeImageUrl(absolute));
  }
  return urls;
}

/** 同一 URL 出现在 ≥3 个候选容器时视为共用纹理；1–2 个容器保留（正文 hero 常只出现一次）。 */
function sharedBackgroundUrls(candidates: readonly BgImagePromotion[]): Set<string> {
  const counts = new Map<string, number>();
  for (const candidate of candidates) {
    counts.set(candidate.url, (counts.get(candidate.url) ?? 0) + 1);
  }
  const shared = new Set<string>();
  for (const [url, count] of counts) {
    if (count >= 3) shared.add(url);
  }
  return shared;
}

/**
 * 背景图容器内的媒体否决：iframe/video 是交互内容必拦；
 * 图片类媒体只有渲染面积够大才拦（0×0 占位与 11–14px 界面小图标不能拦下 hero）。
 */
function hasBlockingMedia(el: Element): boolean {
  if (el.matches(BG_IMAGE_MEDIA_SELECTOR)) return true;
  if (el.querySelector(BG_IMAGE_ALWAYS_BLOCKING_SELECTOR) !== null) return true;
  for (const media of Array.from(el.querySelectorAll(BG_IMAGE_AREA_SELECTOR))) {
    const rect = safeRect(media);
    if (rect && rect.width * rect.height >= BG_IMAGE_MEDIA_MIN_AREA) return true;
  }
  return false;
}

function safeComputedStyle(win: Window, el: Element): CSSStyleDeclaration | null {
  try {
    return typeof win.getComputedStyle === 'function' ? win.getComputedStyle(el) : null;
  } catch {
    return null;
  }
}

function safeRect(el: Element): DOMRect | null {
  try {
    return typeof el.getBoundingClientRect === 'function' ? el.getBoundingClientRect() : null;
  } catch {
    return null;
  }
}

function isHiddenByComputedStyle(el: Element, style: CSSStyleDeclaration): boolean {
  // 保留数学公式无障碍节点（与 Defuddle hidden.js 一致）
  const tag = el.tagName.toLowerCase();
  if (tag === 'math' || el.querySelector('math, [data-mathml], .katex-mathml')) {
    return false;
  }
  if (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') {
    return true;
  }
  // 折叠收起态容器（如 max-height: 0; overflow: hidden 且未展开时）
  if (
    (style.overflow === 'hidden' || style.overflow === 'clip' || style.overflowY === 'hidden') &&
    (style.maxHeight === '0px' || style.height === '0px')
  ) {
    const rect = safeRect(el);
    if (!rect || rect.height === 0) {
      return true;
    }
  }
  return false;
}

function replaceFlexBrWithText(br: Element, doc: Document): void {
  const prevNode = br.previousSibling;
  const nextNode = br.nextSibling;
  const prevText = (prevNode?.textContent ?? '').trimEnd();
  const nextText = (nextNode?.textContent ?? '').trimStart();
  const omitSpace =
    CJK_LEADING_PUNCT_RE.test(prevText) ||
    CJK_TRAILING_PUNCT_RE.test(nextText) ||
    (isCjkChar(prevText.slice(-1)) && isCjkChar(nextText.slice(0, 1)));
  if (omitSpace) {
    if (prevNode && prevNode.nodeType === 3) {
      prevNode.textContent = prevText;
    }
    if (nextNode && nextNode.nodeType === 3) {
      nextNode.textContent = nextText;
    }
    br.remove();
  } else {
    br.replaceWith(doc.createTextNode(' '));
  }
}

function isCjkChar(ch: string): boolean {
  return /[\u3400-\u9fff\uf900-\ufaff]/.test(ch);
}

/**
 * X 推文页的静态提取入口（只解析屏幕里已经有的 DOM，不做任何滚动或点击）。
 * 具体解析全部在 `x.ts`，这里保留原有函数名以兼容既有调用与测试。
 */
export function extractXPostFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): ExtractedArticle | null {
  if (typeof DOMParser === 'undefined') return null;
  if (!isXUrl(pageUrl)) return null;
  const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
  return extractXFromDocument(pageUrl, pageTitle, doc);
}

export function extractXPostFromDocument(
  pageUrl: string,
  pageTitle: string,
  doc: Document,
): ExtractedArticle | null {
  return extractXFromDocument(pageUrl, pageTitle, doc);
}

/**
 * 静态路径的快照切片：长文章取读视图主栏，帖子取主帖（长串取当前屏内同作者连续段）。
 * 滚动卸载前的切片由 `collectXThreadLive` 的 captureSlice 负责，这里只服务「不滚动」的路径。
 */
function xStaticSnapshotSlices(
  liveDoc: Document,
  pageUrl: string,
  articlePage: boolean,
): { slices: string[]; kind: XPageKind } {
  if (articlePage) {
    const html = captureXArticleSlice(liveDoc, pageUrl);
    return { slices: html ? [html] : [], kind: 'article' };
  }
  const articles = xTweetArticles(liveDoc);
  if (articles.length === 0) return { slices: [], kind: 'post' };
  const { entries, mainIndex } = orderXThread(articles, xStatusIdFromUrl(pageUrl), X_MAX_THREAD);
  const ordered = isXDetailUrl(pageUrl) ? entries : [articles[Math.max(mainIndex, 0)]];
  const keyOrder = ordered
    .map((entry) => parseXTweet(entry, pageUrl))
    .filter((tweet): tweet is XTweet => tweet !== null)
    .map((tweet) => xTweetKey(tweet));
  const captured = ordered
    .map((entry) => captureXTweetSlice(entry, pageUrl))
    .filter((slice): slice is XTweetSlice => slice !== null);
  return {
    slices: orderXSnapshots(keyOrder, captured),
    kind: ordered.length > 1 ? 'thread' : 'post',
  };
}

/** 把 X 主栏切片组装成离线快照；失败只影响「网页快照」视图。 */
function attachXSnapshot(
  article: ExtractedArticle,
  liveDoc: Document,
  pageUrl: string,
  slices: string[],
  kind: XPageKind,
): void {
  if (slices.length === 0) return;
  try {
    const snapshot = buildXSnapshotDocument(liveDoc, pageUrl, {
      kind,
      slices,
      title: article.title,
      author: article.author,
      publishedAt: article.published_at,
      sourceUrl: article.sourceUrl ?? '',
      notice: article.xMeta?.notice ?? null,
      truncated: article.xMeta?.truncated ?? false,
    });
    if (snapshot) {
      attachSnapshotDocument(article, snapshot.html, snapshot.images, snapshot.backgroundImages, {
        includeMeta: false,
        includeTags: false,
      });
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] X 离线快照生成失败，仅保留纯净阅读：{0}', detail));
  }
}

/** 静态 X 提取的快捷入口：切片 + 快照一次做完。 */
function attachStaticXSnapshot(article: ExtractedArticle, liveDoc: Document, pageUrl: string): void {
  try {
    const { slices, kind } = xStaticSnapshotSlices(
      liveDoc,
      pageUrl,
      isXArticleDocument(liveDoc) || isXArticleUrl(pageUrl),
    );
    attachXSnapshot(article, liveDoc, pageUrl, slices, kind);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] X 静态快照生成失败，仅保留纯净阅读：{0}', detail));
  }
}

/** 活页面里做 X 专项提取时可选的行为（默认开启长帖展开与轻滚补全）。 */
export interface LiveXOptions {
  expandThread?: boolean;
  maxThread?: number;
  /** 站点开关（如 xAutoExpandThread）。 */
  prefs?: Record<string, boolean>;
  /** 主世界只读状态快照（小红书 / B 站 SPA 数据）。 */
  siteMainWorld?: Record<string, unknown> | null;
  /** 测试注入用的内联 SVG 栅格化实现；缺省用 canvas 版默认实现。 */
  rasterizeSvg?: SvgRasterizer;
}

/**
 * 活页面提取：X 页面先尝试展开长帖、轻滚补全长串，再统一按标准 Markdown 输出。
 * 非 X 页面完全走原来的 Defuddle 路径，行为不变。
 */
export async function extractArticleFromLiveDocumentAsync(
  liveDoc: Document,
  win: Window,
  options: LiveXOptions = {},
  onProgress?: (progress: XProgress) => void,
): Promise<ArticleExtraction> {
  const pageUrl = win.location?.href || liveDoc.URL || '';
  if (isBlockedChallengePage(liveDoc)) return { ok: false, error: blockedChallengeError() };
  const siteAdapter = findAdapterForDocument(pageUrl, liveDoc);
  if (siteAdapter && siteAdapter.id !== 'x') {
    // 只有会生成整页快照的公众号长文需要扫页；图片帖/Unsplash/小红书/B 站不扫。
    const probe = siteAdapter.probe(liveDoc, pageUrl, options.siteMainWorld ?? null);
    if (siteAdapter.id === 'wechat' && probe?.pageKind === 'article') {
      await warmPageForSnapshot(liveDoc, win);
    }
    // B 站专栏与图文动态靠懒加载出图，快照前静默扫一遍才能拍到全部配图；
    // 视频页正文只有原位视频标签 + 简介，整页扫页纯属浪费，直接跳过。
    if (siteAdapter.id === 'bilibili' && probe?.pageKind !== 'video') {
      await warmPageForSnapshot(liveDoc, win);
    }
    // Pinterest 图板是无限滚动网格：扫一遍尽量把已进入视口附近的 pin 图补齐。
    if (siteAdapter.id === 'pinterest' && probe?.pageKind === 'board') {
      await warmPageForSnapshot(liveDoc, win);
    }
    // 知乎公式由 MathJax 进入视口后才渲染成内联 SVG：有未渲染公式时先扫一遍，
    // 快照里才不会留下裸 TeX 文本（math-holder 是公式的纯文本兜底）。
    // 公式密集的长文给更长的扫页预算；个别仍未渲染的由快照兜底改回 equation 渲染图。
    if (siteAdapter.id === 'zhihu' && hasPendingZhihuMath(liveDoc)) {
      await warmPageForSnapshot(liveDoc, win, { maxDurationMs: 6000, settleMs: 120 });
    }
    const adapted = await siteAdapter.extractArticle(
      liveDoc,
      win,
      pageUrl,
      { prefs: options.prefs, mainWorld: options.siteMainWorld ?? null },
      onProgress as ((progress: { stage: string; count?: number }) => void) | undefined,
    );
    if (adapted.ok) {
      // 适配器显式给空串表示「当前页不是单作品/规范内容页」，绝不回填列表页；
      // 只有完全未声明的适配器才按页面 canonical 补齐。
      if (adapted.article.sourceUrl === undefined) {
        adapted.article.sourceUrl = canonicalPageUrl(liveDoc, pageUrl);
      }
      applyOriginalImageFallbacks(
        adapted.article,
        collectDocumentImageCandidates(liveDoc, pageUrl),
        pageUrl,
      );
    }
    return adapted;
  }
  if (!isXUrl(pageUrl)) {
    const contentType = liveDoc.contentType || '';
    if (contentType && !/^text\/html|application\/xhtml/i.test(contentType)) {
      return { ok: false, error: tf('不支持的内容类型：{0}', contentType) };
    }
    await warmPageForSnapshot(liveDoc, win);
    const prepared = prepareLiveDocument(liveDoc, win, pageUrl);
    // 内联 <svg> 在 Defuddle 前用 canvas 栅格化成 PNG <img>，
    // 纯净阅读（Markdown → 本地图片）才能看到矢量插图；快照仍保留原始 SVG。
    let replacements: ReadonlyMap<string, string> | undefined;
    try {
      const stats = await rasterizeInlineSvgs(
        prepared.doc,
        liveDoc,
        options.rasterizeSvg,
      );
      if (stats.replaced > 0 || stats.skipped > 0) {
        console.info(
          tf('[fullfold] 内联 SVG 栅格化：替换 {0}，跳过 {1}', stats.replaced, stats.skipped),
        );
      }
      replacements = stats.replacements;
    } catch {
      // 栅格化失败不影响正文提取，保留原始 SVG。
    }
    // 与同步入口一致的兜底：克隆/提取阶段的异常转成可读的失败文案。
    try {
      return extractFromPreparedDocument(
        liveDoc,
        prepared.doc,
        pageUrl,
        liveDoc.title || '',
        replacements,
        prepared.heroImage,
        prepared.videos,
      );
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      return { ok: false, error: tf('正文提取失败：{0}', detail) };
    }
  }

  const pageTitle = liveDoc.title || '';

  const staticSnapshotSlices = (): { slices: string[]; kind: XPageKind } =>
    xStaticSnapshotSlices(liveDoc, pageUrl, articlePage);
  const attachXSnapshotNow = (article: ExtractedArticle, slices: string[], kind: XPageKind): void =>
    attachXSnapshot(article, liveDoc, pageUrl, slices, kind);
  const staticResult = (): ArticleExtraction => {
    const extracted = extractXFromDocument(pageUrl, pageTitle, liveDoc);
    if (!extracted) return { ok: false, error: xEmptyStateMessage(liveDoc, pageUrl) };
    const { slices, kind } = staticSnapshotSlices();
    attachXSnapshotNow(extracted, slices, kind);
    return { ok: true, article: extracted };
  };

  // 长文章页必须先走长文解析：它的外层同样是一个 `article[data-testid="tweet"]`，
  // 如果按「有推文就滚长串」处理，会去滚评论区并丢掉整篇正文。
  const articlePage = isXArticleDocument(liveDoc) || isXArticleUrl(pageUrl);
  const detailPage = isXDetailUrl(pageUrl);
  // 列表页只做静态单帖解析，绝不盲滚；用户关掉开关时同样只做静态解析。
  if (
    articlePage ||
    !detailPage ||
    options.expandThread === false ||
    xTweetArticles(liveDoc).length === 0
  ) {
    return staticResult();
  }

  try {
    const env: XScrollEnv = {
      scrollY: () => win.scrollY,
      // 即时滚动：smooth 会在回程半路被下一个操作打断，停在半路
      scrollTo: (y) => win.scrollTo({ top: y, behavior: 'auto' }),
      viewportHeight: () => win.innerHeight || 800,
      sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    };
    const capturedSlices = new Map<string, XTweetSlice>();
    const collected = await collectXThreadLive(
      liveDoc,
      pageUrl,
      env,
      {
        expandThread: true,
        maxThread: options.maxThread,
        // 虚拟列表卸载前来不及回头：每轮把当屏同作者推文同步切片。
        captureSlice: (element) => {
          const slice = captureXTweetSlice(element, pageUrl);
          if (!slice) return null;
          const existing = capturedSlices.get(slice.key);
          // 正文变长、配图补出或引用后加载时都用更完整的一份覆盖。
          if (
            !existing ||
            slice.chars > existing.chars ||
            (slice.chars === existing.chars && slice.images > existing.images) ||
            (slice.chars === existing.chars && slice.images === existing.images && slice.quote && !existing.quote)
          ) {
            capturedSlices.set(slice.key, slice);
          }
          return { key: slice.key, chars: slice.chars, images: slice.images, quote: slice.quote };
        },
      },
      onProgress,
    );
    const article = buildXThreadArticle(pageUrl, pageTitle, collected.tweets, collected.meta);
    if (article) {
      // 图片查看页的大图在弹层里，正文 article 拿不到；先并入正文/封面再生成快照。
      attachXMediaViewerImages(article, liveDoc, pageUrl);
      const ordered = orderXSnapshots(
        collected.tweets.map((tweet) => xTweetKey(tweet)),
        [...capturedSlices.values()],
      );
      attachXSnapshotNow(article, ordered, collected.tweets.length > 1 ? 'thread' : 'post');
      onProgress?.({ stage: 'save', count: collected.tweets.length, truncated: collected.meta.truncated });
      return { ok: true, article };
    }
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] X 长串增强提取失败，回退静态解析：{0}', detail));
  }
  return staticResult();
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/**
 * 清理 Markdown 中因网页 `<br>` / 浏览器翻译导致的孤立中文标点折行（如行首 `、` / `，` / `。`），
 * 不碰围栏代码块。
 */
/**
 * 正文 Markdown 里的图片目标与 `inlineImages` / 快照 `<img src>` 共用同一归一化入口：
 * 绝对化后走 `upgradeImageUrl`（B 站 `@…avif` 派生图、微信 wx_fmt、X 大图）。
 * 只改 `![alt](dest)` 的目标，代码块、行内代码与普通超链接原样保留。
 */
export function normalizeMarkdownImageUrls(markdown: string, baseUrl: string): string {
  const lines = markdown.split('\n');
  let fence: { ch: string; len: number } | null = null;
  const out = lines.map((rawLine) => {
    const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
    const trimmed = line.trimStart();
    if (fence) {
      if (isFenceClose(trimmed, fence)) fence = null;
      return rawLine;
    }
    const opened = fenceOpen(trimmed);
    if (opened) {
      fence = opened;
      return rawLine;
    }
    const rewritten = rewriteImageDestsInLine(line, baseUrl);
    return rawLine.endsWith('\r') ? `${rewritten}\r` : rewritten;
  });
  return out.join('\n');
}

function fenceOpen(trimmed: string): { ch: string; len: number } | null {
  const ch = trimmed[0];
  if (ch !== '`' && ch !== '~') return null;
  let len = 0;
  while (trimmed[len] === ch) len += 1;
  if (len < 3) return null;
  if (ch === '`' && trimmed.slice(len).includes('`')) return null;
  return { ch, len };
}

function isFenceClose(trimmed: string, fence: { ch: string; len: number }): boolean {
  let len = 0;
  while (trimmed[len] === fence.ch) len += 1;
  return len >= fence.len && trimmed.slice(len).trim() === '';
}

function rewriteImageDestsInLine(line: string, baseUrl: string): string {
  let out = '';
  let i = 0;
  while (i < line.length) {
    const ch = line[i];
    if (ch === '`') {
      let run = 1;
      while (line[i + run] === '`') run += 1;
      const close = findBacktickClose(line, i + run, run);
      if (close !== -1) {
        out += line.slice(i, close);
        i = close;
        continue;
      }
      out += line.slice(i, i + run);
      i += run;
      continue;
    }
    if (ch === '\\' && i + 1 < line.length) {
      out += line.slice(i, i + 2);
      i += 2;
      continue;
    }
    if (ch === '!' && line[i + 1] === '[') {
      const parsed = parseImageDestRange(line, i);
      if (parsed) {
        const original = line.slice(parsed.destStart, parsed.destEnd);
        const normalized = normalizeImageDest(original, baseUrl);
        out += line.slice(i, parsed.destStart) + normalized + line.slice(parsed.destEnd, parsed.end);
        i = parsed.end;
        continue;
      }
    }
    out += ch;
    i += 1;
  }
  return out;
}

function normalizeImageDest(dest: string, baseUrl: string): string {
  const value = dest.trim();
  if (!value) return dest;
  const absolute = absolutize(value, baseUrl);
  if (!absolute) return dest;
  return upgradeImageUrl(absolute);
}

/**
 * 图片地址的可比较形式：绝对化后走 `upgradeImageUrl`，与正文图片归一化同一口径。
 * 只用于全等比较，不做子串/路径前缀匹配。
 */
function comparableImageUrl(raw: string | null | undefined, baseUrl: string): string | null {
  let value = (raw ?? '').trim();
  if (!value) return null;
  if (value.startsWith('<') && value.endsWith('>')) value = value.slice(1, -1).trim();
  const absolute = absolutize(value, baseUrl);
  return absolute ? upgradeImageUrl(absolute) : null;
}

/**
 * 删除正文 HTML 中与指定图片 URL 完全相同的 `<img>`（封面同款图不再重复进正文）。
 * 删空的 `<p>` / `<figure>` 一并清理，避免阅读器里留下空行。
 */
export interface CoverDedupeOptions {
  /** 保留正文里的第一处同款图（阅读器不渲染 item.cover，首图必须留给读者）。 */
  keepFirst?: boolean;
}

export function stripHtmlImagesByUrl(
  html: string,
  url: string,
  baseUrl: string,
  options: CoverDedupeOptions = {},
): string {
  const target = comparableImageUrl(url, baseUrl);
  if (!target) return html;
  let kept = false;
  let out = html.replace(/<img\b[^>]*>/gi, (tag) => {
    if (!htmlImgTagMatches(tag, target, baseUrl)) return tag;
    if (options.keepFirst && !kept) {
      kept = true;
      return tag;
    }
    return '';
  });
  if (out === html) return html;
  for (let i = 0; i < 3; i += 1) {
    const next = out
      .replace(/<p(?:\s[^>]*)?>\s*<\/p>/gi, '')
      .replace(/<figure(?:\s[^>]*)?>\s*<\/figure>/gi, '');
    if (next === out) break;
    out = next;
  }
  return out;
}

function htmlImgTagMatches(tag: string, target: string, baseUrl: string): boolean {
  const match = /\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))/i.exec(tag);
  if (!match) return false;
  const raw = (match[1] ?? match[2] ?? match[3] ?? '').replace(/&amp;/gi, '&');
  return comparableImageUrl(raw, baseUrl) === target;
}

/**
 * 删除正文 Markdown 中目标地址与指定图片 URL 完全相同的图片引用。
 * 围栏代码块与行内代码原样保留；删除后整行变空的直接丢掉。
 */
export function stripMarkdownImagesByUrl(
  markdown: string,
  url: string,
  baseUrl: string,
  options: CoverDedupeOptions = {},
): string {
  const target = comparableImageUrl(url, baseUrl);
  if (!target) return markdown;
  const lines = markdown.split('\n');
  let fence: { ch: string; len: number } | null = null;
  const keptFirst = { keepFirst: options.keepFirst === true, kept: false };
  const out: string[] = [];
  for (const rawLine of lines) {
    const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
    const trimmed = line.trimStart();
    if (fence) {
      if (isFenceClose(trimmed, fence)) fence = null;
      out.push(rawLine);
      continue;
    }
    const opened = fenceOpen(trimmed);
    if (opened) {
      fence = opened;
      out.push(rawLine);
      continue;
    }
    const stripped = stripImageSyntaxInLine(line, target, baseUrl, keptFirst);
    // 只丢弃「本来有内容、删掉图片后空了」的行；原有空行（段落分隔）必须保留。
    if (stripped !== line && stripped.trim() === '') continue;
    out.push(rawLine.endsWith('\r') ? `${stripped}\r` : stripped);
  }
  return out.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

function stripImageSyntaxInLine(
  line: string,
  target: string,
  baseUrl: string,
  keptFirst: { keepFirst: boolean; kept: boolean } = { keepFirst: false, kept: false },
): string {
  let out = '';
  let i = 0;
  while (i < line.length) {
    const ch = line[i];
    if (ch === '`') {
      let run = 1;
      while (line[i + run] === '`') run += 1;
      const close = findBacktickClose(line, i + run, run);
      if (close !== -1) {
        out += line.slice(i, close);
        i = close;
        continue;
      }
      out += line.slice(i, i + run);
      i += run;
      continue;
    }
    if (ch === '\\' && i + 1 < line.length) {
      out += line.slice(i, i + 2);
      i += 2;
      continue;
    }
    if (ch === '!' && line[i + 1] === '[') {
      const parsed = parseImageDestRange(line, i);
      if (parsed) {
        const dest = line.slice(parsed.destStart, parsed.destEnd);
        if (comparableImageUrl(dest, baseUrl) === target) {
          if (keptFirst.keepFirst && !keptFirst.kept) {
            keptFirst.kept = true;
            out += line.slice(i, parsed.end);
          }
          i = parsed.end;
          continue;
        }
      }
    }
    out += ch;
    i += 1;
  }
  return out;
}

/** 返回图片语法里目标地址在行内的区间与图片语法结束位置；不是完整图片语法时返回 null。 */
function parseImageDestRange(
  line: string,
  start: number,
): { destStart: number; destEnd: number; end: number } | null {
  let i = start + 2;
  let depth = 1;
  while (i < line.length) {
    if (line[i] === '\\' && i + 1 < line.length) {
      i += 2;
      continue;
    }
    if (line[i] === '[') depth += 1;
    if (line[i] === ']') {
      depth -= 1;
      if (depth === 0) break;
    }
    i += 1;
  }
  if (depth !== 0 || line[i + 1] !== '(') return null;
  const openParen = i + 1;
  const closeParen = findMatchingParenInLine(line, openParen);
  if (closeParen === -1) return null;
  const innerStart = openParen + 1;
  const inner = line.slice(innerStart, closeParen);
  const leading = inner.length - inner.trimStart().length;
  const destStart = innerStart + leading;
  const destTrimmed = inner.trimStart();
  if (!destTrimmed) return null;
  if (destTrimmed.startsWith('<')) {
    const gt = destTrimmed.indexOf('>');
    if (gt <= 1) return null;
    return { destStart, destEnd: destStart + gt + 1, end: closeParen + 1 };
  }
  // 目标到第一个空白为止；` "title"` / ` 'title'` 是可选标题，不属于目标。
  const space = destTrimmed.search(/[ \t]/);
  const destEnd = space === -1 ? destStart + destTrimmed.length : destStart + space;
  return { destStart, destEnd, end: closeParen + 1 };
}

function findMatchingParenInLine(line: string, openParen: number): number {
  let i = openParen + 1;
  let depth = 1;
  let inAngle = false;
  let quote: string | null = null;
  while (i < line.length) {
    const ch = line[i];
    if (ch === '\\' && i + 1 < line.length) {
      i += 2;
      continue;
    }
    if (quote) {
      if (ch === quote) quote = null;
      i += 1;
      continue;
    }
    if (inAngle) {
      if (ch === '>') inAngle = false;
      i += 1;
      continue;
    }
    if (ch === '<' && line.slice(openParen + 1, i).trim() === '') {
      inAngle = true;
    } else if ((ch === '"' || ch === "'") && i > openParen + 1 && /[ \t]/.test(line[i - 1])) {
      quote = ch;
    } else if (ch === '(') {
      depth += 1;
    } else if (ch === ')') {
      depth -= 1;
      if (depth === 0) return i;
    }
    i += 1;
  }
  return -1;
}

function findBacktickClose(line: string, from: number, count: number): number {
  let i = from;
  while (i < line.length) {
    if (line[i] === '`') {
      let run = 0;
      while (line[i + run] === '`') run += 1;
      if (run === count) return i + run;
      i += run;
    } else {
      i += 1;
    }
  }
  return -1;
}

export function cleanupBrokenMarkdownBreaks(markdown: string): string {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const out: string[] = [];
  let inFence = false;
  let fenceChar = '';

  for (const raw of lines) {
    const trimmed = raw.trimStart();
    if (!inFence && (trimmed.startsWith('```') || trimmed.startsWith('~~~'))) {
      inFence = true;
      fenceChar = trimmed[0];
      out.push(raw);
      continue;
    }
    if (inFence) {
      out.push(raw);
      if (trimmed.startsWith(fenceChar.repeat(3))) {
        inFence = false;
      }
      continue;
    }

    // 如果上一行是 Markdown 硬换行（末尾 >= 2 空格），且当前行以中文标点开头，则无缝拼回上一行
    if (out.length > 0 && / {2,}$/.test(out[out.length - 1]) && CJK_TRAILING_PUNCT_RE.test(trimmed)) {
      const prev = out[out.length - 1].replace(/ +$/, '');
      out[out.length - 1] = `${prev}${trimmed}`;
      continue;
    }
    out.push(raw);
  }

  return out.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

/**
 * 在目标标签页内直接对活的 `document` + `window` 运行 Defuddle 提取文章（与 Obsidian Web Clipper 同架构）。
 */
export function extractArticleFromLiveDocument(
  liveDoc: Document,
  win: Window,
): ArticleExtraction {
  try {
    const contentType = liveDoc.contentType || '';
    if (contentType && !/^text\/html|application\/xhtml/i.test(contentType)) {
      return { ok: false, error: tf('不支持的内容类型：{0}', contentType) };
    }

    const pageUrl = win.location?.href || liveDoc.URL || '';
    const pageTitle = liveDoc.title || '';
    if (isBlockedChallengePage(liveDoc)) return { ok: false, error: blockedChallengeError() };

    // X / Twitter 走专用提取器：拿得到就返回完整 Markdown，拿不到直接给中文兜底提示，
    // 不再退到 Defuddle 生成半截残缺空文。
    if (isXUrl(pageUrl)) {
      const xPost = extractXFromDocument(pageUrl, pageTitle, liveDoc);
      if (xPost) {
        attachStaticXSnapshot(xPost, liveDoc, pageUrl);
        return { ok: true, article: xPost };
      }
      return { ok: false, error: xEmptyStateMessage(liveDoc, pageUrl) };
    }

    const prepared = prepareLiveDocument(liveDoc, win, pageUrl);
    return extractFromPreparedDocument(
      liveDoc,
      prepared.doc,
      pageUrl,
      pageTitle,
      undefined,
      prepared.heroImage,
      prepared.videos,
    );
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: tf('正文提取失败：{0}', detail) };
  }
}

/** 对已准备好的克隆文档运行 Defuddle 并挂上整页快照（快照始终取活文档）。 */
function extractFromPreparedDocument(
  liveDoc: Document,
  preparedDoc: Document,
  pageUrl: string,
  pageTitle: string,
  replacements?: ReadonlyMap<string, string>,
  heroImage?: BgImagePromotion | null,
  videos?: readonly InlineVideoCandidate[],
): ArticleExtraction {
  const pageMeta = extractArticleMeta(liveDoc, {
    title: pageTitle,
    site: hostnameOf(pageUrl),
  });
  const result = runDefuddleOnDocument(
    preparedDoc,
    pageUrl,
    pageTitle,
    replacements,
    heroImage,
    videos,
    pageMeta,
  );
  if (result.ok) {
    // 普通网页与站点适配器统一用 canonical / og:url 规范来源，并剥离 utm 等追踪参数。
    result.article.sourceUrl = canonicalPageUrl(liveDoc, pageUrl);
    applyOriginalImageFallbacks(
      result.article,
      collectDocumentImageCandidates(liveDoc, pageUrl),
      pageUrl,
    );
    attachTemplate(result.article, liveDoc, pageUrl);
    attachSnapshot(result.article, liveDoc, pageUrl);
  }
  return result;
}

type PageMetadata = Pick<ExtractedArticle, 'title' | 'author' | 'published_at' | 'site'>;

/** 整页提取的 Defuddle 元数据映射，统一标题 / 作者 / 发布时间 / 站点口径 */
function metadataFromDefuddle(
  result: ReturnType<Defuddle['parse']>,
  pageUrl: string,
  fallbackTitle: string,
): PageMetadata {
  return {
    title: (result.title || fallbackTitle || '').trim(),
    author: clean(result.author),
    published_at: clean(result.published),
    site: (result.domain || hostnameOf(pageUrl)).trim(),
  };
}

/**
 * 从 HTML 字符串提取正文（用于单元测试或无法注入活 DOM 时的回退）。
 */
export async function extractArticleFromHtml(
  pageUrl: string,
  pageTitle: string,
  pageHtml: string,
): Promise<ArticleExtraction> {
  try {
    if (isXUrl(pageUrl)) {
      const normalizedHtml = hydrateLazyImagesInHtml(pageHtml, pageUrl);
      const xPost = extractXPostFromHtml(pageUrl, pageTitle, normalizedHtml);
      if (xPost) return { ok: true, article: xPost };
      const xDoc = new DOMParser().parseFromString(normalizedHtml, 'text/html');
      return { ok: false, error: xEmptyStateMessage(xDoc, pageUrl) };
    }

    const doc = new DOMParser().parseFromString(pageHtml, 'text/html');
    if (isBlockedChallengePage(doc)) return { ok: false, error: blockedChallengeError() };
    // 先记下原始文档的元素候选（链接原图 / srcset 全列表），再补水懒加载并清掉
    // 冲突的 srcset，保证正文主图与降级候选来自同一套共享规则。
    const records = collectDocumentImageCandidates(doc, pageUrl);
    const pageMeta = extractArticleMeta(doc, {
      title: pageTitle,
      site: hostnameOf(pageUrl),
    });
    hydrateLazyImagesInRoot(doc, pageUrl);
    const result = runDefuddleOnDocument(doc, pageUrl, pageTitle, undefined, null, [], pageMeta);
    if (result.ok) {
      result.article.sourceUrl = canonicalPageUrl(doc, pageUrl);
      applyOriginalImageFallbacks(result.article, records, pageUrl);
      attachTemplate(result.article, doc, pageUrl);
      attachSnapshot(result.article, doc, pageUrl);
    }
    return result;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { ok: false, error: tf('正文提取失败：{0}', detail) };
  }
}

/**
 * 在正文提取成功后尝试识别三类网页模板；任何异常/证据不足都静默回退普通正文。
 * 模板图片并入 inlineImages，由现有图片计划统一下载并在核心入库时就地重写。
 * 最终限额预检失败时整份模板不挂载，普通正文与快照不受影响（也不改写任何字段）。
 */
function attachTemplate(article: ExtractedArticle, doc: Document, pageUrl: string): void {
  try {
    const template = extractClipTemplate(doc, pageUrl);
    if (!template || !validateTemplateLimits(template)) return;
    article.template = template;
    const merged = article.inlineImages.slice();
    for (const url of templateImageUrls(template)) {
      if (url && !merged.includes(url)) merged.push(url);
    }
    article.inlineImages = merged;
  } catch {
    // 模板识别是可选增量：绝不因 DOM 结构异常破坏既有正文提取。
  }
}

/**
 * 在正文提取结果上附加整页快照，并把快照里的图片并入下载清单，
 * 保证快照中的 `<img src>` 与桥下载后写入的本地文件一一对应。
 * 快照失败不影响正文剪藏。
 */
function attachSnapshot(article: ExtractedArticle, liveDoc: Document, pageUrl: string): ExtractedArticle {
  try {
    const snapshot = buildSnapshotDocument(liveDoc, pageUrl);
    attachSnapshotDocument(article, snapshot.html, snapshot.images, snapshot.backgroundImages);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] 离线快照生成失败，回退正文 HTML：{0}', detail));
  }
  return article;
}

/**
 * 把已生成的快照挂到文章上，并把快照图片并入 `inlineImages`。
 * 正文配图 / 主帖配图优先占用 500 张名额，头像与导航图排在后面；
 * 纯样式表背景图单独记入 `snapshotBackgroundImages`，不混进正文图片清单。
 */
export function attachSnapshotDocument(
  article: ExtractedArticle,
  html: string,
  images: string[],
  backgroundImages: string[] = [],
  options: { includeMeta?: boolean; includeTags?: boolean } = {},
): ExtractedArticle {
  if (!html || !html.trim()) return article;
  article.snapshotHtml = enhanceSnapshotHtml(html, article.markdown, {
    includeMeta: options.includeMeta !== false,
    includeTags: options.includeTags !== false,
    existingTagSelector: '.note-tags',
  });
  const merged: string[] = [];
  const mergedBackground: string[] = [];
  const accepted = (url: string): boolean =>
    Boolean(url) &&
    !merged.includes(url) &&
    !mergedBackground.includes(url) &&
    !isXNonContentImageUrl(url) &&
    !isJunkImageUrl(url);
  // 正文/主帖配图永远优先：同一 URL 即使在样式背景里出现，也按内容图计入。
  for (const url of article.inlineImages) {
    if (accepted(url)) merged.push(url);
  }
  const fallbackAliases = new Set<string>();
  for (const url of article.inlineImages) {
    for (const alias of article.imageFallbacks?.[url] ?? []) fallbackAliases.add(alias);
  }
  const backgroundSet = new Set(backgroundImages);
  for (const url of images) {
    // 快照可能仍引用同一张图的小规格地址（或旧快照规则选了 currentSrc）：它已在主图的
    // 降级候选里，核心会按 fallback_urls 把快照地址映射成同一份本地文件，不重复下载。
    if (fallbackAliases.has(url) && !merged.includes(url)) continue;
    if (backgroundSet.has(url)) {
      if (accepted(url)) mergedBackground.push(url);
      continue;
    }
    if (accepted(url)) merged.push(url);
  }
  // 兜底：backgroundImages 里未随 `images` 传进来的条目仍然要下载（快照外观）。
  for (const url of backgroundImages) {
    if (accepted(url)) mergedBackground.push(url);
  }
  article.inlineImages = merged;
  article.snapshotBackgroundImages = mergedBackground;
  return article;
}

/** 正则元字符转义：占位直链里有点号，必须逐字匹配。 */
function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** 正文原位视频标签（契约格式，属性不含换行）。 */
const INLINE_VIDEO_TAG_RE = /<video\b[^>]*><\/video>/gi;

/**
 * 保证每个 `<video data-ff-id>` 在 Markdown 里前后各有空行、独立成段；
 * 原始 HTML 是 `<p>文字 <video> 文字</p>` 时也能拆开。围栏代码块原样保留。
 */
export function ensureVideoBlocks(markdown: string): string {
  if (!markdown || !/<\s*video\b/i.test(markdown)) return markdown;
  const out: string[] = [];
  let fence: string | null = null;
  const pushBlank = (): void => {
    if (out.length > 0 && out[out.length - 1] !== '') out.push('');
  };
  for (const raw of markdown.split('\n')) {
    const trimmed = raw.trimStart();
    if (fence) {
      out.push(raw);
      if (trimmed.startsWith(fence)) fence = null;
      continue;
    }
    if (trimmed.startsWith('```') || trimmed.startsWith('~~~')) {
      fence = trimmed.slice(0, 3);
      out.push(raw);
      continue;
    }
    if (trimmed === '') {
      // 保留原有空行数量，只补视频段落必要的空行，不做无关的排版归一。
      out.push(raw);
      continue;
    }
    if (!/<\s*video\b/i.test(raw)) {
      out.push(raw);
      continue;
    }
    const segments: string[] = [];
    let last = 0;
    INLINE_VIDEO_TAG_RE.lastIndex = 0;
    for (const match of raw.matchAll(INLINE_VIDEO_TAG_RE)) {
      const before = raw.slice(last, match.index).trim();
      if (before) segments.push(before);
      segments.push(match[0]);
      last = (match.index ?? 0) + match[0].length;
    }
    const after = raw.slice(last).trim();
    if (after) segments.push(after);
    for (const segment of segments) {
      pushBlank();
      out.push(segment);
      pushBlank();
    }
  }
  return out.join('\n').trim();
}

/**
 * 把正文里的视频占位标签还原成统一契约：
 * `<video data-ff-id="v1" poster="https://…"></video>`（无 http 封面时省略 poster）。
 * 只有真正留在 Defuddle 结果里的占位才算正文视频，侧栏/推荐里的候选自然被丢弃。
 */
export function restoreInlineVideoPlaceholders(
  html: string,
  markdown: string,
  candidates: readonly InlineVideoCandidate[],
): { html: string; markdown: string; videos: ExtractedVideo[] } {
  if (candidates.length === 0) return { html, markdown, videos: [] };
  const videos: ExtractedVideo[] = [];
  let outHtml = html;
  let outMarkdown = markdown;
  for (const candidate of candidates) {
    const escaped = escapeRegExp(candidate.placeholder);
    const pattern = new RegExp(
      `<video\\b[^>]*\\bsrc="${escaped}"[^>]*>(?:[\\s\\S]*?</video>)?`,
      'gi',
    );
    const inHtml = pattern.test(outHtml);
    pattern.lastIndex = 0;
    const inMarkdown = pattern.test(outMarkdown);
    pattern.lastIndex = 0;
    if (!inHtml && !inMarkdown) continue;
    // 超过单篇上限的占位直接移除，绝不在 Markdown 留下没有 videos[] 条目的孤立标签。
    if (videos.length >= MAX_ARTICLE_VIDEOS) {
      outHtml = outHtml.replace(pattern, '');
      pattern.lastIndex = 0;
      outMarkdown = outMarkdown.replace(pattern, '');
      continue;
    }
    const id = `v${videos.length + 1}`;
    const video: ExtractedVideo = { id, ...candidate.video };
    videos.push(video);
    const tag = videoTag({ id, poster: video.poster });
    // 函数替换：poster URL 里的 `$&` / `$$` / `$'` 绝不能被当成替换模板展开。
    outHtml = outHtml.replace(pattern, () => tag);
    pattern.lastIndex = 0;
    outMarkdown = outMarkdown.replace(pattern, () => tag);
  }
  return { html: outHtml, markdown: ensureVideoBlocks(outMarkdown), videos };
}

/**
 * 语义正文容器：命中任意一个说明页面有真正的文章结构，
 * partial selectors 在这里删的多半是作者块、相关推荐等噪声，不该全部放行。
 */
const SEMANTIC_CONTENT_CONTAINER_SELECTOR =
  'article, main, [role="article"], [role="main"], .post-content, .entry-content, .markdown-body, #content, .article-body';

/** 落地页救援的词数门槛：首次提取内容够多时不让 partial selectors 全部放行。 */
const LANDING_RELAX_MAX_WORDS = 200;

/**
 * 是否是「落地页形态」且首次提取结果偏少：多个 section 拼装、没有语义正文容器、
 * 有页面主标题。这类页面没有真正的文章结构，正文就是 hero / feature / pricing 这些
 * section，Defuddle 的 partial selector 会按类名子串（hero-、tabs- 等）误删正文区块。
 */
function shouldRelaxPartialSelectors(doc: Document, wordCount: number): boolean {
  if (wordCount >= LANDING_RELAX_MAX_WORDS) return false;
  if (doc.querySelector(SEMANTIC_CONTENT_CONTAINER_SELECTOR) !== null) return false;
  return doc.querySelectorAll('section').length >= 3 && doc.querySelector('h1, h2') !== null;
}

/** 正文「大图」面积门槛：面积达标才算正文有内容图，小图标/占位图不算。 */
const CONTENT_IMAGE_MIN_AREA = 60_000;

/**
 * 正文是否已有大图（决定要不要补页首主视觉）。只评估 html 里的 <img>：
 * - 缺 width/height 属性 → 保守视为大图（避免和正文图重复）；
 * - 面积达门槛 → 大图；
 * - 全是小尺寸装饰图（计划卡图标、透明占位图）→ 视为没有内容图；
 * - html 无 <img> 但 markdown 有图片语法 → 保守视为有图。
 */
function hasLargeContentImage(html: string, markdown: string): boolean {
  const tags = html.match(/<img\b[^>]*>/gi) ?? [];
  if (tags.length === 0) {
    return /!\[[^\]]*\]\(/.test(markdown);
  }
  for (const tag of tags) {
    const width = /width\s*=\s*"?(\d+)/i.exec(tag);
    const height = /height\s*=\s*"?(\d+)/i.exec(tag);
    if (!width || !height) return true;
    if (Number(width[1]) * Number(height[1]) >= CONTENT_IMAGE_MIN_AREA) return true;
  }
  return false;
}

/**
 * Defuddle 会无条件把正文里与 og:image 同款的**第一张**图当封面删掉，但阅读器头部
 * 并不渲染 `item.cover`，读者能看到的只有正文：删掉就真的缺了第一张图。
 * 这里在 Defuddle 之前把这张图换成 `.invalid` 占位（保留 srcset 之外的真实尺寸），
 * 解析完成后再换回原地址，既保住正文首图，也不影响封面元数据。
 */
interface CoverImageGuard {
  placeholder: string;
  url: string;
}

const COVER_IMAGE_PLACEHOLDER = 'https://fullfold.invalid/cover-image/1';

function protectCoverImageForDefuddle(doc: Document, pageUrl: string): CoverImageGuard | null {
  const meta =
    doc.querySelector('meta[property="og:image"], meta[property="og:image:url"], meta[name="twitter:image"]')
      ?.getAttribute('content') ?? '';
  const cover = comparableImageUrl(meta, pageUrl);
  if (!cover) return null;
  const findIn = (root: ParentNode): Element | null => {
    for (const img of Array.from(root.querySelectorAll('img'))) {
      const raw = img.getAttribute('src');
      if (!raw || comparableImageUrl(raw, pageUrl) !== cover) continue;
      // Defuddle 对带 figcaption 的 figure 本来就不删，无需替换。
      const figure = img.closest('figure');
      if (figure && figure.querySelector('figcaption')) return null;
      return img;
    }
    return null;
  };
  // 正文容器优先：页头 logo 与 og:image 同址时，不应把保护名额浪费在装饰图上。
  const target =
    (doc.querySelector('main') ? findIn(doc.querySelector('main') as Element) : null) ??
    (doc.querySelector('article') ? findIn(doc.querySelector('article') as Element) : null) ??
    findIn(doc);
  if (!target) return null;
  target.setAttribute('src', COVER_IMAGE_PLACEHOLDER);
  target.removeAttribute('srcset');
  target.removeAttribute('sizes');
  return { placeholder: COVER_IMAGE_PLACEHOLDER, url: cover };
}

function restoreCoverImageGuard(html: string, markdown: string, guard: CoverImageGuard | null): {
  html: string;
  markdown: string;
} {
  if (!guard) return { html, markdown };
  return {
    html: html.split(guard.placeholder).join(guard.url),
    markdown: markdown.split(guard.placeholder).join(guard.url),
  };
}

function runDefuddleOnDocument(
  doc: Document,
  pageUrl: string,
  pageTitle: string,
  replacements?: ReadonlyMap<string, string>,
  pageHeroImage?: BgImagePromotion | null,
  videoCandidates: readonly InlineVideoCandidate[] = [],
  pageMeta: ArticleMeta | null = null,
): ArticleExtraction {
  // 在 Defuddle 之前解析文档基准 URL 并采集 <main> 内紧跟主 </article> 的文末相关推荐/延伸阅读块，
  // 避免 Defuddle 只保留 <article> 时遗漏 “You might also enjoy / 您可能也会喜欢” 等延伸阅读列表。
  const resolvedBaseUrl = resolveDocumentBaseUrl(doc, pageUrl);
  const trailingRelated = extractTrailingRelatedBlock(doc, pageUrl);
  // 正文首图保护必须在 Defuddle 之前：它会把与 og:image 同款的第一张图当封面删掉。
  const coverGuard = protectCoverImageForDefuddle(doc, pageUrl);

  const defuddleOptions = {
    url: pageUrl,
    separateMarkdown: true,
    useAsync: false,
    removeSmallImages: true,
  };
  const defuddle = new Defuddle(doc, defuddleOptions);
  let result = defuddle.parse();
  // 落地页误删救援：Defuddle 的 partial selector 用类名子串匹配删噪声容器，
  // 营销落地页的 hero / tabs 类名常被误伤（kimi 的 kfc-hero-content、tabs-container）。
  // Defuddle 自带的兜底是「首次结果 < 200 词时关掉 partial selectors 重跑，且新结果
  // 超过 2 倍才采用」，但删掉假界面 mockup 后剩下的正文不够 2 倍，误删就再也救不回来
  // （kimi.com/code 真实回归）。这里对落地页形态放宽：关掉 partial selectors 重跑，
  // 词数更多就采用；exact selectors（广告/脚本/表单）仍然生效，噪声不会整块灌进来。
  if (shouldRelaxPartialSelectors(doc, result.wordCount ?? 0)) {
    const relaxed = new Defuddle(doc, { ...defuddleOptions, removePartialSelectors: false }).parse();
    if (relaxed && (relaxed.wordCount ?? 0) > (result.wordCount ?? 0)) {
      result = relaxed;
    }
  }

  let html = (result.content ?? '').trim();
  if (!html) {
    return { ok: false, error: t('未能提取正文（可能是动态页面或不受支持的页面类型）。') };
  }
  let text = htmlToText(html);
  const rawMarkdown = (result.contentMarkdown ?? '').trim() || text;
  let markdown = normalizeMarkdownImageUrls(cleanupBrokenMarkdownBreaks(rawMarkdown), pageUrl);
  // 换回正文首图原地址（Defuddle 不再把它当封面删掉，读者能看到第一张图）。
  const restoredCover = restoreCoverImageGuard(html, markdown, coverGuard);
  html = restoredCover.html;
  markdown = restoredCover.markdown;

  // 内联 SVG 先以占位 URL 过 Defuddle（data URL 会被 removeSmallImages 剔除），
  // 解析完成后换回 PNG data URL，正文与 HTML 都能拿到真实图片。
  if (replacements && replacements.size > 0) {
    for (const [placeholder, dataUrl] of replacements) {
      html = html.split(placeholder).join(dataUrl);
      markdown = markdown.split(placeholder).join(dataUrl);
    }
    text = htmlToText(html);
  }
  let wordCount = typeof result.wordCount === 'number' ? result.wordCount : 0;

  // 正文视频占位还原：Defuddle 保留 `<video src=占位>`，这里换回契约标签并收集载荷条目。
  // 只有真正留在正文里的占位才计入（侧栏/推荐视频的候选自然被淘汰）。
  const restored = restoreInlineVideoPlaceholders(html, markdown, videoCandidates);
  html = restored.html;
  markdown = restored.markdown;
  const videos = restored.videos;

  // 阅读器头部**不渲染** `item.cover`，读者能看到的只有正文里的图：
  // 因此不能仅仅因为 `img.src === og:image` 就把正文首图删掉（文章会缺第一张图）。
  // 这里只清理同一张封面在正文里的**重复**引用（页面变体常把占位/纹理图重复多次），
  // 首图永远保留；封面为空时不删任何图，与封面不同的正常配图原样保留。
  const coverImageUrl = absolutize(result.image, pageUrl);
  if (coverImageUrl) {
    const normalizedCover = upgradeImageUrl(coverImageUrl);
    const filteredHtml = stripHtmlImagesByUrl(html, normalizedCover, pageUrl, { keepFirst: true });
    if (filteredHtml !== html) {
      html = filteredHtml;
      text = htmlToText(html);
    }
    markdown = stripMarkdownImagesByUrl(markdown, normalizedCover, pageUrl, { keepFirst: true });
  }

  if (
    trailingRelated &&
    !isRelatedBlockAlreadyPresent(trailingRelated, html, markdown, text, resolvedBaseUrl)
  ) {
    const rendered = renderTrailingRelatedBlock(trailingRelated, html, markdown);
    html = `${html}\n${rendered.html}`;
    markdown = `${markdown}\n\n${rendered.markdown}`;
    text = htmlToText(html);
    wordCount += countTextWords(rendered.text);
  }

  // 无图文章补页首主视觉：Defuddle 只保留正文区，正文区外的大背景图（如 kimi 首屏横幅）
  // 会随容器一起丢失。页首主视觉刻意不插入克隆文档（否则会把所在容器带进正文），
  // 只在正文没有「大图」时补到正文开头。小尺寸装饰图（计划卡图标、透明占位图）
  // 不算内容图——它们曾挡住 kimi 用户变体的主视觉补位，留下 3 个空框却没有大图。
  let heroImage: BgImagePromotion | null = null;
  if (pageHeroImage && !hasLargeContentImage(html, markdown)) {
    heroImage = pageHeroImage;
    html = `<p><img src="${escapeHtml(heroImage.url)}" width="${heroImage.width}" height="${heroImage.height}" alt=""></p>\n${html}`;
    markdown = `![](${heroImage.url})\n\n${markdown}`;
  }

  const inlineImages = extractInlineImages(html, pageUrl);
  if (heroImage && !inlineImages.includes(heroImage.url)) {
    inlineImages.push(heroImage.url);
  }
  const cover =
    absolutize(result.image, pageUrl) ??
    heroImage?.url ??
    inlineImages[0] ??
    videos.find((video) => video.poster)?.poster ??
    null;

  const baseMeta = metadataFromDefuddle(result, pageUrl, pageTitle);
  let author = baseMeta.author;
  let publishedAt = baseMeta.published_at;
  if (pageMeta) {
    const merged = mergeArticleMeta(pageMeta, {
      author: baseMeta.author,
      publishedAt: baseMeta.published_at,
    });
    const holder = { markdown, text };
    applyArticleMeta(holder, merged, { metaPosition: 'after-heading' });
    markdown = holder.markdown;
    text = holder.text;
    if (merged.authors.length > 0) author = merged.authors.join('、');
    if (merged.publishedAt) publishedAt = merged.publishedAt;
  }

  return {
    ok: true,
    article: {
      ...baseMeta,
      author,
      published_at: publishedAt,
      excerpt: clean(result.description),
      cover,
      markdown,
      html,
      text,
      inlineImages,
      videos,
      wordCount,
    },
  };
}

interface TrailingRelatedItem {
  title: string;
  href: string;
  suffix: string | null;
}

interface TrailingRelatedBlock {
  heading: string | null;
  headingTag: 'p' | 'h2' | 'h3';
  listTag: 'ul' | 'ol';
  items: TrailingRelatedItem[];
}

const DISALLOWED_RELATED_ROOT_TAGS = new Set([
  'footer',
  'nav',
  'aside',
  'header',
  'form',
  'dialog',
  'script',
  'style',
  'noscript',
  'template',
  'iframe',
  'menu',
]);

const DISALLOWED_RELATED_DESCENDANT_SELECTOR =
  'form, input, textarea, select, button, iframe, nav, footer, aside, dialog, menu';

const DISALLOWED_ARIA_ROLES = new Set([
  'navigation',
  'contentinfo',
  'banner',
  'complementary',
  'search',
  'form',
  'dialog',
  'alert',
  'alertdialog',
  'menu',
  'menubar',
  'tablist',
  'toolbar',
]);

const ALLOWED_HEADING_TAGS = new Set([
  'p',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'div',
  'span',
  'strong',
  'b',
]);

const IGNORABLE_SIBLING_TAGS = new Set(['hr', 'br', 'script', 'style', 'noscript', 'template']);

const BLOCK_TEXT_TAGS = new Set([
  'address',
  'article',
  'aside',
  'blockquote',
  'dd',
  'details',
  'div',
  'dl',
  'dt',
  'figcaption',
  'figure',
  'footer',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'header',
  'hr',
  'li',
  'main',
  'nav',
  'ol',
  'p',
  'pre',
  'section',
  'summary',
  'table',
  'td',
  'th',
  'tr',
  'ul',
]);

const NOISE_ATTR_RE =
  /(?:^|[\s_-])(?:comments?|commentlist|commentbox|disqus|utterances|giscus|waline|twikoo|valine|isso|remark42|respond|replies|nav|navbar|navigation|menu|breadcrumbs?|pagination|paginate|pager|page[\s_-]?numbers?|page[\s_-]?links?|postnav|prev[\s_-]?next|toc|sidebar|widgets?|footer|copyright|legal|colophon|newsletter|subscri(?:be|ption)|signup|sign[\s_-]?up|mailing|promo|ads?|advert(?:isement)?|sponsor(?:ed)?|adsense|adslot|share|sharing|socials?|follow|author[\s_-]?bio|author[\s_-]?card|bio|reactions?|claps?|tags?|taglist|categor(?:y|ies)|categorylist|lang(?:uages?)?|locales?|i18n|translations?)(?:$|[\s_-])/i;

const NOISE_HEADING_RE =
  /(?:\b(?:comments?|leave a (?:comment|reply)|discussion|responses?|subscribe|subscription|newsletter|receive my updates|sign ?up|follow(?: me| us)?|share(?: this)?|sponsors?|advertisements?|sponsored|navigation|table of contents|previous|next post|pagination|page\s*\d+|tags?|categor(?:y|ies)|languages?|translations?|available in|other languages|about the author|copyright|legal)\b|^\s*pages?\s*$|评论|留言|发表评论|讨论区|订阅|邮件列表|接收更新|关注我|分享到|分享给|赞助|广告|上一篇|下一篇|分页|页码|目录|标签|分类|类别|其他语言|多语言|翻译|关于作者|版权声明)/i;

const GENERIC_UTILITY_LINK_TEXT_RE =
  /^(?:home|index|about|contact|privacy|terms|subscribe|unsubscribe|rss|feed|atom|login|log ?in|sign ?in|sign ?up|register|prev(?:ious)?|next|back|top|more|menu|search|上一页|下一页|上一篇|下一篇|首页|关于|联系|订阅|登录|注册)$/i;

const PAGINATION_LINK_TEXT_RE = /^(?:page\s*\d+|第\s*\d+\s*页|\d+)$/i;

const SOCIAL_PLATFORM_TEXT_RE =
  /^(?:twitter|x|twitter\s*\/\s*x|x\s*\/\s*twitter|mastodon|bluesky|bsky|github|gitlab|youtube|instagram|facebook|linkedin|threads|tiktok|reddit|substack|discord|telegram|rss|email|mail|weibo|wechat|zhihu|bilibili|微博|微信|微信公众号|知乎|b站|哔哩哔哩|小红书|抖音)$/i;

const UTILITY_PATH_RE =
  /^\/(?:subscribe|unsubscribe|newsletter|rss(?:\.xml)?|feed(?:\.xml)?|atom(?:\.xml)?|login|signin|signup|register|privacy(?:-policy)?|terms(?:-of-service)?|cookies?(?:-policy)?|contact|sitemap(?:\.xml)?)$/i;

const SHARE_URL_RE =
  /(?:\/intent\/|\/sharer(?:\.php)?|\/share\?|addtoany\.com|facebook\.com\/sharer|reddit\.com\/submit|linkedin\.com\/sharing|news\.ycombinator\.com\/submitlink)/i;

const SOCIAL_PROFILE_HOSTS = new Set([
  'twitter.com',
  'x.com',
  'instagram.com',
  'facebook.com',
  'tiktok.com',
  'threads.net',
  'bsky.app',
  'mastodon.social',
  'mastodon.online',
  'mstdn.social',
  'fosstodon.org',
  'hachyderm.io',
  'linkedin.com',
  'pinterest.com',
  't.me',
  'discord.gg',
  'discord.com',
]);

const HANDLE_PROFILE_PATH_RE = /^\/@[^/]+$/;

const TAG_PATH_RE = /\/(?:tags?|topics?|categor(?:y|ies)|labels?)(?:\/|$)/i;

const PAGINATION_PATH_RE = /\/page\/\d+\/?$/i;

function resolveDocumentBaseUrl(doc: Document, pageUrl: string): string {
  const baseHref = doc.querySelector('base[href]')?.getAttribute('href');
  return (baseHref ? absolutize(baseHref, pageUrl) : null) || pageUrl;
}

/**
 * 保守地识别位于 `<main>` 内、紧跟在主 `</article>` 之后的文末相关推荐/延伸阅读列表块。
 * 严格排除 `<footer>`、`<nav>`、`<aside>`、表单、评论区、社交/分享条与标签云等噪声。
 */
export function extractTrailingRelatedBlock(
  doc: Document,
  pageUrl: string,
): TrailingRelatedBlock | null {
  const located = findMainAndPrimaryArticle(doc);
  if (!located) return null;

  const resolvedBaseUrl = resolveDocumentBaseUrl(doc, pageUrl);
  if (!resolvedBaseUrl) return null;

  const { main, article } = located;

  // 若 <article> 被纯布局 wrapper 包裹在 <main> 内部且其后无有效同级节点，向上退到 <main> 内部同级层
  let anchor: Element = article;
  while (anchor.parentElement && anchor.parentElement !== main) {
    if (nextSubstantialSibling(anchor)) break;
    anchor = anchor.parentElement;
  }

  const first = nextSubstantialSibling(anchor);
  if (!first) return null;

  const firstTag = first.tagName.toLowerCase();

  // 情况 1：紧跟 </article> 的独立包装容器（如 <div class="wrap"> / <section class="related">）
  if (firstTag === 'div' || firstTag === 'section') {
    return parseWrappedRelatedBlock(first, resolvedBaseUrl, pageUrl);
  }

  // 情况 2：紧跟 </article> 的裸列表 <ul> / <ol>
  if (firstTag === 'ul' || firstTag === 'ol') {
    if (hasNoiseSignal(first)) return null;
    return parseRelatedList(first, null, resolvedBaseUrl, pageUrl);
  }

  // 情况 3：紧跟 </article> 的短引导标题（如 <p> / <h2> / <h3>）+ 紧随其后的 <ul> / <ol>
  if (ALLOWED_HEADING_TAGS.has(firstTag) && !DISALLOWED_RELATED_ROOT_TAGS.has(firstTag)) {
    const second = nextSubstantialSibling(first);
    if (second) {
      const secondTag = second.tagName.toLowerCase();
      if ((secondTag === 'ul' || secondTag === 'ol') && !hasNoiseSignal(first) && !hasNoiseSignal(second)) {
        const headingInfo = parseHeadingElement(first, resolvedBaseUrl);
        if (!headingInfo) return null;
        return parseRelatedList(second, headingInfo, resolvedBaseUrl, pageUrl);
      }
    }
  }

  return null;
}

function findMainAndPrimaryArticle(doc: Document): { main: Element; article: Element } | null {
  let mains: Element[] = Array.from(doc.querySelectorAll('main')).filter(
    (el) => !isVisiblyHiddenElement(el),
  );
  if (mains.length === 0) {
    mains = Array.from(doc.querySelectorAll('[role="main"]')).filter(
      (el) => !isVisiblyHiddenElement(el),
    );
  }
  if (mains.length === 0) return null;

  let main: Element | null = null;
  let bestLen = -1;
  for (const cand of mains) {
    const len = extractCleanInlineText(cand).length;
    if (len > bestLen) {
      bestLen = len;
      main = cand;
    }
  }
  if (!main) return null;

  // 只统计 <main> 内顶层文章（排除嵌套在 article/aside/nav/footer/header 里的卡片）
  const topArticles = Array.from(main.querySelectorAll('article')).filter((art) => {
    if (isVisiblyHiddenElement(art)) return false;
    let cur = art.parentElement;
    while (cur && cur !== main) {
      const t = cur.tagName.toLowerCase();
      if (t === 'article' || t === 'aside' || t === 'nav' || t === 'footer' || t === 'header') {
        return false;
      }
      cur = cur.parentElement;
    }
    return true;
  });

  if (topArticles.length !== 1) return null;
  const article = topArticles[0];
  if (article === main) return null;
  if (extractCleanInlineText(article).length < 20) return null;

  return { main, article };
}

function nextSubstantialSibling(el: Element): Element | null {
  let cur = el.nextElementSibling;
  while (cur) {
    if (!isIgnorableSibling(cur)) {
      return cur;
    }
    cur = cur.nextElementSibling;
  }
  return null;
}

function isIgnorableSibling(el: Element): boolean {
  const tag = el.tagName.toLowerCase();
  if (IGNORABLE_SIBLING_TAGS.has(tag)) return true;
  if (isVisiblyHiddenElement(el)) return true;
  // 禁止标签、带噪声标识的空容器（如 #comments 挂载点）、或含 iframe/svg/img/a 的块（广告/纯图标分享栏）
  // 必须阻断向后扫描，绝不可越过它们误抓后面的无关区块。
  if (DISALLOWED_RELATED_ROOT_TAGS.has(tag)) return false;
  if (hasNoiseSignal(el)) return false;
  if (tag === 'iframe' || tag === 'svg' || tag === 'img' || tag === 'a') return false;
  if (el.querySelector('iframe, svg, img, a')) return false;
  return extractCleanInlineText(el).length === 0;
}

function parseWrappedRelatedBlock(
  root: Element,
  baseUrl: string,
  pageUrl: string,
): TrailingRelatedBlock | null {
  if (hasNoiseSignal(root)) return null;

  // 逐层剥离单子节点中性布局 wrapper（最多 3 层）
  let el: Element = root;
  for (let depth = 0; depth < 3; depth += 1) {
    if (hasDirectNonWhitespaceText(el)) break;
    const meaningfulChildren = Array.from(el.children).filter((c) => !isIgnorableSibling(c));
    if (meaningfulChildren.length !== 1) break;
    const onlyChild = meaningfulChildren[0];
    const onlyTag = onlyChild.tagName.toLowerCase();
    if (onlyTag !== 'div' && onlyTag !== 'section') break;
    if (hasNoiseSignal(onlyChild)) return null;
    el = onlyChild;
  }

  // 统计顶层列表（排除嵌套列表）
  const lists = Array.from(el.querySelectorAll('ul, ol')).filter((list) => {
    let cur = list.parentElement;
    while (cur && cur !== el) {
      const t = cur.tagName.toLowerCase();
      if (t === 'ul' || t === 'ol') return false;
      cur = cur.parentElement;
    }
    return true;
  });
  if (lists.length !== 1) return null;
  const list = lists[0];
  if (hasNoiseSignal(list)) return null;

  // 容器内不能存在散落的非空白直属文本节点（防止混入段落/版权声明等）
  if (hasDirectNonWhitespaceText(el)) return null;

  const meaningfulChildren = Array.from(el.children).filter((c) => !isIgnorableSibling(c));
  const listBranch = meaningfulChildren.find((c) => c === list || c.contains(list));
  if (!listBranch) return null;

  // 如果列表被包在某个子容器里，该子容器除列表本身外不得携带其它文字
  if (listBranch !== list && !isPureListWrapper(listBranch, list)) {
    return null;
  }

  const nonListChildren = meaningfulChildren.filter((c) => c !== listBranch);
  if (nonListChildren.length > 1) return null;

  let headingInfo: { text: string; tag: 'p' | 'h2' | 'h3' } | null = null;
  if (nonListChildren.length === 1) {
    const headingEl = nonListChildren[0];
    // 引导标题必须位于列表之前
    if (!(headingEl.compareDocumentPosition(listBranch) & 4 /* DOCUMENT_POSITION_FOLLOWING */)) {
      return null;
    }
    if (hasNoiseSignal(headingEl)) return null;
    headingInfo = parseHeadingElement(headingEl, baseUrl);
    if (!headingInfo) return null;
  }

  return parseRelatedList(list, headingInfo, baseUrl, pageUrl);
}

function isPureListWrapper(wrapper: Element, list: Element): boolean {
  let cur: Element | null = list;
  while (cur && cur !== wrapper) {
    const parent: Element | null = cur.parentElement;
    if (!parent) return false;
    if (hasDirectNonWhitespaceText(parent)) return false;
    for (const child of Array.from(parent.children)) {
      if (child !== cur && !isIgnorableSibling(child)) {
        return false;
      }
    }
    cur = parent;
  }
  return cur === wrapper;
}

function parseHeadingElement(
  el: Element,
  baseUrl: string,
): { text: string; tag: 'p' | 'h2' | 'h3' } | null {
  const tag = el.tagName.toLowerCase();
  if (!ALLOWED_HEADING_TAGS.has(tag)) return null;

  const text = extractCleanInlineText(el);
  if (text.length < 1 || text.length > 120) return null;
  if (NOISE_HEADING_RE.test(text)) return null;

  // 引导标题里一般不含链接；即使包含 1 个站内标题链接（兼容翻译拆分成多段同 href），也不得指向工具/社交地址
  const distinctHeadingUrls = new Set<string>();
  for (const a of Array.from(el.querySelectorAll('a[href]'))) {
    const resolved = absolutize(a.getAttribute('href'), baseUrl);
    if (!resolved) continue;
    if (isUtilityOrSocialUrl(resolved)) return null;
    distinctHeadingUrls.add(normalizeComparableUrl(resolved));
  }
  if (distinctHeadingUrls.size > 1) return null;

  let headingTag: 'p' | 'h2' | 'h3' = 'p';
  const innerHeading = /^h[1-6]$/.test(tag) ? el : el.querySelector('h1, h2, h3, h4, h5, h6');
  if (innerHeading) {
    const hTag = innerHeading.tagName.toLowerCase();
    headingTag = hTag === 'h1' || hTag === 'h2' ? 'h2' : 'h3';
  }
  return { text, tag: headingTag };
}

function parseRelatedList(
  list: Element,
  headingInfo: { text: string; tag: 'p' | 'h2' | 'h3' } | null,
  baseUrl: string,
  pageUrl: string,
): TrailingRelatedBlock | null {
  const lis = Array.from(list.children).filter(
    (c) => c.tagName.toLowerCase() === 'li' && !isVisiblyHiddenElement(c),
  );
  if (lis.length < 2 || lis.length > 25) return null;

  const pageComparable = normalizeComparableUrl(pageUrl);
  const items: TrailingRelatedItem[] = [];
  const seenUrls = new Set<string>();
  let tagLikeCount = 0;

  for (const li of lis) {
    if (hasNoiseSignal(li)) continue;

    const liText = extractCleanInlineText(li);
    if (!liText || liText.length > 300) continue;

    const anchors = Array.from(li.querySelectorAll('a[href]'));
    if (anchors.length === 0) continue;

    // 按归一化 URL 聚合同一 <li> 内所有带非空文本的 <a>（兼容 Google 翻译把单个 <a> 拆分为多个同 href <a>）
    const distinctNonEmptyUrls = new Set<string>();
    const groupedByUrl = new Map<
      string,
      { href: string; comparable: string; parts: string[]; isTagLike: boolean }
    >();

    for (const a of anchors) {
      const rawHref = (a.getAttribute('href') ?? '').trim();
      if (!rawHref || rawHref.startsWith('#') || /^(?:mailto|tel|javascript|data|blob):/i.test(rawHref)) {
        continue;
      }

      const resolved = absolutize(rawHref, baseUrl);
      if (!resolved || !/^https?:\/\//i.test(resolved)) continue;

      const chunkText = extractCleanInlineText(a);
      // 忽略空文本链接（如文章卡片缩略图 <a><img/></a>），避免干扰有效 URL 计数或标题拼接
      if (!chunkText) continue;

      const comparable = normalizeComparableUrl(resolved);
      distinctNonEmptyUrls.add(comparable);

      if (a.hasAttribute('hreflang')) continue;
      const rel = (a.getAttribute('rel') ?? '').toLowerCase();
      if (/\b(?:prev|next|tag|me)\b/.test(rel)) continue;

      if (pageComparable && comparable === pageComparable) continue;
      if (isPaginationUrl(resolved, pageUrl)) continue;
      if (isUtilityOrSocialUrl(resolved)) continue;

      const existing = groupedByUrl.get(comparable);
      if (existing) {
        existing.parts.push(chunkText);
      } else {
        groupedByUrl.set(comparable, {
          href: resolved,
          comparable,
          parts: [chunkText],
          isTagLike: TAG_PATH_RE.test(pathnameOf(resolved)),
        });
      }
    }

    // 单个 <li> 含超过 3 个不同 URL 的带文本链接时，视为导航/标签栏而非单篇推荐条目
    if (distinctNonEmptyUrls.size === 0 || distinctNonEmptyUrls.size > 3) continue;

    let primary: { title: string; href: string; comparable: string; isTagLike: boolean } | null = null;
    for (const group of groupedByUrl.values()) {
      const title = joinSplitLinkParts(group.parts);
      if (title.length < 2 || title.length > 200) continue;
      if (GENERIC_UTILITY_LINK_TEXT_RE.test(title)) continue;
      if (PAGINATION_LINK_TEXT_RE.test(title)) continue;
      if (SOCIAL_PLATFORM_TEXT_RE.test(title)) continue;

      if (!primary || title.length > primary.title.length) {
        primary = {
          title,
          href: group.href,
          comparable: group.comparable,
          isTagLike: group.isTagLike || title.startsWith('#'),
        };
      }
    }

    if (!primary) continue;
    if (seenUrls.has(primary.comparable)) continue;

    // 确认该 <li> 以文章链接为主，避免把“作者名 + 长评论”误判成推荐列表
    const ratio = primary.title.length / liText.length;
    const nonLinkLen = Math.max(0, liText.length - primary.title.length);
    if (ratio < 0.45 && !(nonLinkLen <= 40 && ratio >= 0.25)) {
      continue;
    }

    let suffix: string | null = null;
    if (liText.length > primary.title.length && liText.startsWith(primary.title)) {
      const rest = liText.slice(primary.title.length).trim();
      if (rest.length > 0 && rest.length <= 60) {
        suffix = rest;
      }
    }

    if (primary.isTagLike) {
      tagLikeCount += 1;
    }

    seenUrls.add(primary.comparable);
    items.push({ title: primary.title, href: primary.href, suffix });
  }

  if (items.length < 2) return null;
  if (items.length / lis.length < 0.8) return null;
  // 若一半及以上条目属于标签/分类路径，视为标签云或分类列表而非相关文章推荐
  if (tagLikeCount / items.length >= 0.5) return null;

  return {
    heading: headingInfo?.text ?? null,
    headingTag: headingInfo?.tag ?? 'p',
    listTag: list.tagName.toLowerCase() === 'ol' ? 'ol' : 'ul',
    items,
  };
}

function joinSplitLinkParts(parts: string[]): string {
  let out = '';
  for (const raw of parts) {
    const part = raw.trim();
    if (!part) continue;
    if (!out) {
      out = part;
      continue;
    }
    const prevLast = out.slice(-1);
    const nextFirst = part.slice(0, 1);
    const omitSpace =
      CJK_LEADING_PUNCT_RE.test(out) ||
      CJK_TRAILING_PUNCT_RE.test(part) ||
      (isCjkChar(prevLast) && isCjkChar(nextFirst));
    out = omitSpace ? `${out}${part}` : `${out} ${part}`;
  }
  return out.replace(/[\s\u00a0]+/g, ' ').trim();
}

function hasNoiseSignal(root: Element): boolean {
  const rootTag = root.tagName.toLowerCase();
  if (DISALLOWED_RELATED_ROOT_TAGS.has(rootTag)) return true;
  if (isVisiblyHiddenElement(root)) return true;
  if (root.querySelector(DISALLOWED_RELATED_DESCENDANT_SELECTOR)) return true;

  const nodes = [root, ...Array.from(root.querySelectorAll('*'))];
  for (const node of nodes) {
    const role = (node.getAttribute('role') ?? '').trim().toLowerCase();
    if (role && DISALLOWED_ARIA_ROLES.has(role)) return true;

    const tag = node.tagName.toLowerCase();
    if (tag === 'font') continue;

    const attrText = [
      node.getAttribute('id') ?? '',
      node.getAttribute('class') ?? '',
      node.getAttribute('aria-label') ?? '',
      node.getAttribute('data-testid') ?? '',
      node.getAttribute('data-component') ?? '',
    ]
      .join(' ')
      .replace(/([a-z])([A-Z])/g, '$1 $2');

    if (attrText.trim() && NOISE_ATTR_RE.test(attrText)) {
      return true;
    }
  }
  return false;
}

function isVisiblyHiddenElement(el: Element): boolean {
  if (el.hasAttribute('hidden')) return true;
  if ((el.getAttribute('aria-hidden') ?? '').toLowerCase() === 'true') return true;
  const style = (el.getAttribute('style') ?? '').toLowerCase();
  if (/(?:^|;)\s*display\s*:\s*none\b/.test(style)) return true;
  if (/(?:^|;)\s*visibility\s*:\s*hidden\b/.test(style)) return true;
  return false;
}

function hasDirectNonWhitespaceText(el: Element): boolean {
  for (const child of Array.from(el.childNodes)) {
    if (child.nodeType === 3 && (child.textContent ?? '').trim().length > 0) {
      return true;
    }
  }
  return false;
}

function extractCleanInlineText(el: Element): string {
  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === 3 /* TEXT_NODE */) {
      parts.push(node.textContent ?? '');
      return;
    }
    if (node.nodeType !== 1 /* ELEMENT_NODE */) return;
    const elem = node as Element;
    const tag = elem.tagName.toLowerCase();
    if (tag === 'script' || tag === 'style' || tag === 'noscript' || tag === 'template' || tag === 'svg') {
      return;
    }
    if (isVisiblyHiddenElement(elem)) return;
    if (tag === 'br') {
      parts.push(' ');
      return;
    }
    const isBlock = BLOCK_TEXT_TAGS.has(tag);
    if (isBlock) parts.push(' ');
    for (const child of Array.from(elem.childNodes)) {
      walk(child);
    }
    if (isBlock) parts.push(' ');
  };
  walk(el);
  return parts.join('').replace(/[\s\u00a0]+/g, ' ').trim();
}

function matchesHostOrSubdomain(host: string, domains: Set<string>): boolean {
  if (domains.has(host)) return true;
  for (const domain of domains) {
    if (host.endsWith(`.${domain}`)) return true;
  }
  return false;
}

function isUtilityOrSocialUrl(url: string): boolean {
  if (SHARE_URL_RE.test(url)) return true;
  try {
    const parsed = new URL(url);
    const host = parsed.hostname.toLowerCase().replace(/^www\./, '');
    const pathname = parsed.pathname.replace(/\/+$/, '') || '/';
    if (UTILITY_PATH_RE.test(pathname)) return true;
    if (matchesHostOrSubdomain(host, SOCIAL_PROFILE_HOSTS)) {
      return true;
    }
    // 识别自建 Mastodon / Fediverse 等站点的个人主页路径（/@username）
    if (HANDLE_PROFILE_PATH_RE.test(pathname)) {
      return true;
    }
    return false;
  } catch {
    return true;
  }
}

function isPaginationUrl(resolvedUrl: string, pageUrl: string): boolean {
  try {
    const cand = new URL(resolvedUrl);
    if (PAGINATION_PATH_RE.test(cand.pathname)) return true;
    if (!pageUrl) return false;
    const page = new URL(pageUrl);
    if (cand.origin.toLowerCase() !== page.origin.toLowerCase()) return false;
    const candPath = cand.pathname.replace(/\/+$/, '') || '/';
    const pagePath = page.pathname.replace(/\/+$/, '') || '/';
    if (candPath !== pagePath) return false;
    if (!cand.searchParams.has('page') && !cand.searchParams.has('paged')) return false;

    const stripPaging = (params: URLSearchParams): string => {
      const entries = Array.from(params.entries())
        .filter(([k]) => k !== 'page' && k !== 'paged')
        .sort(([a], [b]) => a.localeCompare(b));
      return new URLSearchParams(entries).toString();
    };
    return stripPaging(cand.searchParams) === stripPaging(page.searchParams);
  } catch {
    return false;
  }
}

function pathnameOf(url: string): string {
  try {
    return new URL(url).pathname;
  } catch {
    return '';
  }
}

function normalizeComparableUrl(url: string | null | undefined): string {
  if (!url) return '';
  try {
    const parsed = new URL(url);
    parsed.hash = '';
    const path = parsed.pathname.replace(/\/+$/, '') || '/';
    return `${parsed.origin.toLowerCase()}${path}${parsed.search}`;
  } catch {
    return url.trim().replace(/#.*$/, '').replace(/\/+$/, '').toLowerCase();
  }
}

function isRelatedBlockAlreadyPresent(
  block: TrailingRelatedBlock,
  extractedHtml: string,
  extractedMarkdown: string,
  extractedText: string,
  baseUrl: string,
): boolean {
  const blockUrlSet = new Set(block.items.map((item) => normalizeComparableUrl(item.href)));

  // 1. 优先比对正文已提取的列表结构（<ul> / <ol>），避免正文前部段落顺带引用 2/3 条链接时误吞整个文末推荐块
  if (typeof DOMParser !== 'undefined') {
    const parsed = new DOMParser().parseFromString(extractedHtml, 'text/html');
    for (const list of Array.from(parsed.querySelectorAll('ul, ol'))) {
      const lis = Array.from(list.children).filter((c) => c.tagName.toLowerCase() === 'li');
      if (lis.length === 0) continue;
      const matchedUrlsInList = new Set<string>();
      for (const li of lis) {
        for (const a of Array.from(li.querySelectorAll('a[href]'))) {
          const resolved = absolutize(a.getAttribute('href'), baseUrl);
          if (!resolved) continue;
          const comp = normalizeComparableUrl(resolved);
          if (blockUrlSet.has(comp)) {
            matchedUrlsInList.add(comp);
          }
        }
      }
      if (
        matchedUrlsInList.size >= 2 &&
        matchedUrlsInList.size / block.items.length >= 0.6 &&
        matchedUrlsInList.size / lis.length >= 0.5
      ) {
        return true;
      }
    }
  } else {
    // 无 DOMParser 环境回退：仅统计 Markdown 列表行里的链接
    const mdListUrls = new Set<string>();
    for (const line of extractedMarkdown.split('\n')) {
      if (!/^\s*(?:[-*+]|\d+\.)\s+/.test(line)) continue;
      const mdLinkRe = /\]\(([^)\s]+)\)/g;
      let mdMatch: RegExpExecArray | null;
      while ((mdMatch = mdLinkRe.exec(line)) !== null) {
        const resolved = absolutize(mdMatch[1], baseUrl);
        if (resolved) mdListUrls.add(normalizeComparableUrl(resolved));
      }
    }
    let matchedListLinks = 0;
    for (const comp of blockUrlSet) {
      if (mdListUrls.has(comp)) matchedListLinks += 1;
    }
    if (matchedListLinks >= 2 && matchedListLinks / block.items.length >= 0.6) {
      return true;
    }
  }

  // 2. 结合引导标题与标题后的文本/链接比对
  const normText = extractedText.replace(/[\s\u00a0]+/g, ' ').trim().toLowerCase();
  if (block.heading) {
    const normHeading = block.heading.replace(/[\s\u00a0]+/g, ' ').trim().toLowerCase();
    const headingIdx = normHeading ? normText.lastIndexOf(normHeading) : -1;
    if (headingIdx >= 0) {
      const afterHeading = normText.slice(headingIdx + normHeading.length);
      const matchedTitles = block.items.filter((item) =>
        afterHeading.includes(item.title.toLowerCase()),
      ).length;
      if (matchedTitles / block.items.length >= 0.5) {
        return true;
      }
    }
  }

  // 3. 防御 Defuddle 在正文末尾保留全部纯文本推荐标题但剥离 <ul>/<a> 的场景（按比例取尾部，避免短文命中前部段落）
  const tailLen = Math.min(1500, Math.ceil(normText.length * 0.35));
  const tailText = normText.slice(-tailLen);
  if (
    block.items.every(
      (item) => item.title.length >= 4 && tailText.includes(item.title.toLowerCase()),
    )
  ) {
    return true;
  }

  return false;
}

function escapeMarkdownText(value: string): string {
  return value
    .replace(/\\/g, '\\\\')
    .replace(/([\[\]])/g, '\\$1')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

function escapeMarkdownParagraphLine(value: string): string {
  let escaped = escapeMarkdownText(value);
  if (/^#{1,6}(?:\s|$)/.test(escaped)) {
    escaped = `\\${escaped}`;
  } else if (/^(?:[-*+]\s|[-*_]{3,}\s*$)/.test(escaped)) {
    escaped = `\\${escaped}`;
  } else if (/^\d+[.)]\s/.test(escaped)) {
    escaped = escaped.replace(/^(\d+)([.)])(\s)/, '$1\\$2$3');
  } else if (/^(?:`{3,}|~{3,})/.test(escaped)) {
    escaped = `\\${escaped}`;
  }
  return escaped;
}

function escapeMarkdownUrl(url: string): string {
  return url
    .replace(/\\/g, '%5C')
    .replace(/`/g, '%60')
    .replace(/\(/g, '%28')
    .replace(/\)/g, '%29')
    .replace(/</g, '%3C')
    .replace(/>/g, '%3E')
    .replace(/\s/g, '%20');
}

function renderTrailingRelatedBlock(
  block: TrailingRelatedBlock,
  existingHtml: string,
  existingMarkdown: string,
): { html: string; markdown: string; text: string } {
  const htmlLines: string[] = [];
  const mdLines: string[] = [];
  const textLines: string[] = [];

  const htmlEndsWithHr = /<hr\b[^>]*\/?>(?:\s*<\/(?:article|section|div)>)*\s*$/i.test(existingHtml);
  const mdEndsWithHr = /(?:^|\n)(?:---|\*\*\*|___)\s*$/.test(existingMarkdown.trimEnd());

  if (!htmlEndsWithHr) {
    htmlLines.push('<hr>');
  }
  if (!mdEndsWithHr) {
    mdLines.push('---', '');
  }

  htmlLines.push('<section data-fullfold-related="true">');
  if (block.heading) {
    const escapedHeadingHtml = escapeHtml(block.heading);
    htmlLines.push(`<${block.headingTag}>${escapedHeadingHtml}</${block.headingTag}>`);
    if (block.headingTag === 'h2') {
      mdLines.push(`## ${escapeMarkdownText(block.heading)}`, '');
    } else if (block.headingTag === 'h3') {
      mdLines.push(`### ${escapeMarkdownText(block.heading)}`, '');
    } else {
      mdLines.push(escapeMarkdownParagraphLine(block.heading), '');
    }
    textLines.push(block.heading);
  }

  htmlLines.push(`<${block.listTag}>`);
  block.items.forEach((item, index) => {
    const suffixHtml = item.suffix ? ` ${escapeHtml(item.suffix)}` : '';
    const suffixMd = item.suffix ? ` ${escapeMarkdownText(item.suffix)}` : '';
    htmlLines.push(
      `<li><a href="${escapeHtml(item.href)}">${escapeHtml(item.title)}</a>${suffixHtml}</li>`,
    );
    const marker = block.listTag === 'ol' ? `${index + 1}.` : '-';
    const safeTitle = escapeMarkdownText(item.title);
    const safeHref = escapeMarkdownUrl(item.href);
    mdLines.push(`${marker} [${safeTitle}](${safeHref})${suffixMd}`);
    textLines.push(`${item.title}${item.suffix ? ` ${item.suffix}` : ''}`);
  });
  htmlLines.push(`</${block.listTag}>`, '</section>');

  return {
    html: htmlLines.join('\n'),
    markdown: mdLines.join('\n'),
    text: textLines.join('\n'),
  };
}

function countTextWords(text: string): number {
  const tokens = text.match(/[\u3400-\u9fff\uf900-\ufaff]|[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*/g);
  return tokens ? tokens.length : 0;
}


export function htmlToText(html: string): string {
  if (typeof DOMParser === 'undefined') {
    return html
      .replace(/<script[\s\S]*?<\/script>/gi, ' ')
      .replace(/<style[\s\S]*?<\/style>/gi, ' ')
      .replace(/<[^>]+>/g, ' ')
      .replace(/[ \t\u00a0]+/g, ' ')
      .replace(/\n{3,}/g, '\n\n')
      .trim();
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('script, style, noscript').forEach((node) => node.remove());
  const text = doc.body?.textContent ?? '';
  return text
    .replace(/\r\n/g, '\n')
    .replace(/[ \t\u00a0]+/g, ' ')
    .replace(/ *\n */g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** 统计像素识别已抽到 `imageJunk.ts`（collect/snapshot 共用），这里保留原导出名。 */
export { isJunkImageUrl };

function parsePixelValue(raw: string | null | undefined): number | null {
  const match = /^\s*(\d+(?:\.\d+)?)\s*(?:px)?\s*$/i.exec(raw ?? '');
  if (!match) return null;
  const value = Number.parseFloat(match[1]);
  return Number.isFinite(value) && value > 0 ? value : null;
}

function declaredImageDimension(img: Element): { width: number | null; height: number | null } {
  const style = (img.getAttribute('style') ?? '').toLowerCase();
  return {
    width:
      parsePixelValue(img.getAttribute('width')) ??
      parsePixelValue(/width\s*:\s*([^;]+)/.exec(style)?.[1]),
    height:
      parsePixelValue(img.getAttribute('height')) ??
      parsePixelValue(/height\s*:\s*([^;]+)/.exec(style)?.[1]),
  };
}

/**
 * 1×1（≤2px）统计像素、≤32×32 的 SVG UI 图标都明显不是正文插图；
 * 尺寸未知时一律保留，宁可多下一张也不误杀正常插图。
 */
function isDecorationOrTrackingImage(img: Element, url: string): boolean {
  if (isJunkImageUrl(url)) return true;
  const { width, height } = declaredImageDimension(img);
  if (width !== null && height !== null && width <= 2 && height <= 2) return true;
  if (
    /\.svg(?:[?#]|$)/i.test(url) &&
    width !== null &&
    height !== null &&
    width <= 32 &&
    height <= 32
  ) {
    return true;
  }
  return false;
}

/** 内联 SVG 栅格化产物只认 PNG data URL；其余 data: 地址照旧跳过。 */
const DATA_PNG_PREFIX = 'data:image/png;base64,';
/** 与 inlineSvg 栅格化预算一致：单页 data 图数量与累计字符上限。 */
const MAX_DATA_URL_IMAGES = 20;
const MAX_DATA_URL_CHARS_TOTAL = 600_000;

export function extractInlineImages(html: string, pageUrl: string): string[] {
  const urls: string[] = [];
  const seen = new Set<string>();
  let dataCount = 0;
  let dataChars = 0;
  const push = (url: string | null, img?: Element): void => {
    if (!url || seen.has(url)) return;
    if (url.startsWith('data:')) {
      if (dataCount >= MAX_DATA_URL_IMAGES) return;
      if (dataChars + url.length > MAX_DATA_URL_CHARS_TOTAL) return;
      dataCount += 1;
      dataChars += url.length;
    } else {
      if (img && isDecorationOrTrackingImage(img, url)) return;
      if (isJunkImageUrl(url)) return;
    }
    seen.add(url);
    urls.push(url);
  };
  const collectable = (raw: string | null | undefined): string | null => {
    const value = (raw ?? '').trim();
    if (!value) return null;
    if (value.startsWith('data:')) {
      return value.startsWith(DATA_PNG_PREFIX) ? value : null;
    }
    const resolved = absolutize(value, pageUrl);
    return resolved ? upgradeImageUrl(resolved) : null;
  };
  if (typeof DOMParser === 'undefined') {
    const regex =
      /<img\b[^>]*\b(?:src|data-src|data-actualsrc|data-original|data-lazy-src|data-echo|data-url)=["']([^"']+)["']/gi;
    let m: RegExpExecArray | null;
    while ((m = regex.exec(html)) !== null) {
      push(collectable(m[1]));
    }
    return urls;
  }
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const img of Array.from(doc.querySelectorAll('img'))) {
    let resolved = collectable(img.getAttribute('src'));
    if (!resolved) {
      for (const attr of LAZY_SRC_ATTRS) {
        resolved = collectable(img.getAttribute(attr));
        if (resolved) break;
      }
    }
    push(resolved, img);
  }
  return urls;
}

function absolutize(raw: string | null | undefined, base: string): string | null {
  if (!raw) return null;
  const value = raw.trim();
  if (!value || /^(data|blob|javascript|about):/i.test(value)) return null;
  try {
    return new URL(value, base).href;
  } catch {
    return null;
  }
}

function hostnameOf(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return '';
  }
}

function clean(value: string | null | undefined): string | null {
  const text = (value ?? '').trim();
  return text.length > 0 ? text : null;
}
