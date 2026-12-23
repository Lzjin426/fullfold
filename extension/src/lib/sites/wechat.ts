import { t, tf } from '../i18n';
/**
 * 微信公众号专项适配（长文 + 小绿书图片帖）。
 *
 * - 只认 `mp.weixin.qq.com` 的 `/s/...` 与 `/s?...` 内容页；管理后台、登录页、
 *   `open.weixin.qq.com` / `developers.weixin.qq.com` 一律不匹配；
 * - 长文：`#js_content` 干净 Markdown + 全套高清正文图 + 高保真离线快照（html）；
 * - 小绿书（`item_show_type === 8`）：主世界 `picture_page_info_list` 保序取全套高清图，
 *   DOM 兜底，不生成空白快照；
 * - 图片统一走 `normalizeWechatImageUrl`：去掉锚点与追踪参数、只在有明确 `wx_fmt` 时
 *   去掉强制 webp；正文 Markdown、inlineImages 与下载映射共用同一地址，失败可回退原始压缩地址。
 */
import Defuddle from 'defuddle/full';
import type { ArticleExtraction, ExtractedArticle } from '../article';
import { extractArticleMeta } from '../articleMeta';
import { applyArticleMeta, enhanceSnapshotHtml } from '../articleMetaFormat';
import type { CollectedPageImage } from '../collect';
import { isWechatImageHost, upgradeImageUrl } from '../imageFetch';
import { buildSnapshotDocument } from '../snapshot';
import { unhideWechatContainer } from './wechatSnapshot';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

type AnyRecord = Record<string, unknown>;

import { isWechatUrl } from './wechatUrl';

export { isWechatUrl };

const LAZY_ATTRS = ['data-src', 'data-actualsrc', 'data-original', 'data-backsrc', 'data-lazy-src'];
const PLACEHOLDER_SRC_RE = /^(data:image\/(svg|gif)|about:blank)/i;

/** 微信图片的一次性追踪参数：同一张图在封面/正文里形式不同，留着会让去重与本地映射失配。 */
const WECHAT_IMAGE_TRACKING_PARAMS = ['wxfrom', 'wx_lazy', 'wxtype', 'from'];

/**
 * 微信图片地址归一化：去掉 `#imgIndex=0` 锚点与 `wxfrom` / `wx_lazy` 等追踪参数，
 * 保留 `wx_fmt`（决定服务端返回格式）与签名参数。封面、正文 Markdown 与
 * inlineImages 共用同一形式，桌面端才能把同一张图的 `/0` 与 `/640` 变体
 * 映射到同一个本地文件。
 */
export function normalizeWechatImageUrl(raw: string): string {
  const upgraded = upgradeImageUrl(raw);
  try {
    const url = new URL(upgraded.startsWith('//') ? `https:${upgraded}` : upgraded);
    if (!isWechatImageHost(url.hostname)) return upgraded;
    url.hash = '';
    for (const key of WECHAT_IMAGE_TRACKING_PARAMS) url.searchParams.delete(key);
    return url.href;
  } catch {
    return upgraded;
  }
}

/** 活页面正文的实际字号；取不到（后台页 / jsdom）时返回 0，退回固定字号阈值。 */
function liveWechatBodyFontSize(doc: Document): number {
  const content = doc.querySelector('#js_content');
  const view = doc.defaultView;
  if (!content || !view) return 0;
  try {
    const size = Number.parseFloat(view.getComputedStyle(content).fontSize);
    return Number.isFinite(size) && size > 0 ? size : 0;
  } catch {
    return 0;
  }
}

/** 底部推广 / 评论 / 赞赏 / 二维码 / 推荐阅读等与正文无关的区块。 */
const NOISE_SELECTORS = [
  '#js_pc_qr_code',
  '.qr_code_pc_outer',
  '.qr_code_pc',
  '#js_bottom_ad_area',
  '#js_cmt_container',
  '#js_comment_container',
  '#content_bottom_area',
  '#js_toobar3',
  '.rich_media_tool',
  '.more_read_box',
  '.reward_area',
  '.reward_qrcode_area',
  '.wx_follow_context',
  '#js_tags',
  '#js_article_comment',
  '.discuss_container',
  '.js_ad_link',
  '.rich_media_area_extra',
  '.page_share',
  '.share_notice',
  '#js_article_bottom_bar',
];

/** 一次性追踪参数：清理掉不影响文章定位。 */
const TRACKING_PARAMS = new Set([
  'chksm',
  'scene',
  'mpshare',
  'from',
  'isappinstalled',
  'exportkey',
  'pass_ticket',
  'ascene',
  'devicetype',
  'version',
  'nettype',
  'abtest_cookie',
  'key',
  'lang',
  'sessionid',
  'enterid',
  'subscene',
  'session_us',
  'wx_header',
  'sharer_sharetime',
  'sharer_shareid',
  'share_source',
  'share_medium',
  'fontscale',
  'color_scheme',
  'realreporttime',
  'poc_token',
  'acctmode',
  'platform',
  'srcid',
  'comment_id',
  'clicktime',
]);

function asRecord(value: unknown): AnyRecord | null {
  return value && typeof value === 'object' ? (value as AnyRecord) : null;
}

function textOf(el: Element | null): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function metaContent(doc: Document, selector: string): string {
  return (doc.querySelector(selector)?.getAttribute('content') ?? '').trim();
}

function baseOf(doc: Document, pageUrl: string): string {
  const base = (doc.baseURI ?? '').trim();
  if (!base || base === 'about:blank') return pageUrl;
  return base;
}

function absoluteUrl(raw: string, base: string): string {
  const value = raw.trim();
  if (!value) return value;
  if (/^(data:|blob:|javascript:)/i.test(value)) return value;
  try {
    return new URL(value, base).href;
  } catch {
    return value;
  }
}

function dedupe(values: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const value of values) {
    if (!value || seen.has(value)) continue;
    seen.add(value);
    out.push(value);
  }
  return out;
}

/** 文章身份键：长参用 `__biz + mid + idx`，短链用 `/s/<slug>`。 */
export function wechatArticleKey(url: string): string | null {
  if (!isWechatUrl(url)) return null;
  try {
    const u = new URL(url);
    const biz = u.searchParams.get('__biz');
    const mid = u.searchParams.get('mid');
    if (biz && mid) {
      return `long:${biz}:${mid}:${u.searchParams.get('idx') ?? ''}`;
    }
    const slug = u.pathname.match(/^\/s\/([A-Za-z0-9_-]+)/);
    if (slug?.[1]) return `short:${slug[1]}`;
    return null;
  } catch {
    return null;
  }
}

/** 主世界里的链接偶尔是 `&amp;` 转义文本，先还原再解析。 */
function decodeWechatLink(raw: string): string {
  return (raw ?? '').replace(/&amp;/g, '&').trim();
}

function normalizeWechatTitle(raw: string | null | undefined): string {
  return (raw ?? '').replace(/\s+/g, ' ').trim();
}

export interface WechatIdentityContext {
  /** `og:url` / `link[rel=canonical]`，常是长参链接，用来补齐短链与长参的比对。 */
  canonicalUrl?: string | null;
  /** 页面 DOM 标题（`#activity-name`）。 */
  title?: string | null;
  /** 主世界 `msg_title`。 */
  worldTitle?: string | null;
}

/**
 * 页面 URL 与主世界 `msg_link` 是否明显不是同一篇。
 *
 * 地址栏常见短链 `/s/<slug>`，而 `msg_link` 常是长参 `/s?__biz=…&mid=…`；
 * 两侧形态不同时先看 canonical / `og:url` 的长参 key，再退回标题冲突判定。
 * 实在无法判定时返回 false：宁可照用主世界数据，也不把正常页面误判成串篇。
 */
export function wechatIdentityMismatch(
  pageUrl: string,
  msgLink: string | null,
  context: WechatIdentityContext = {},
): boolean {
  const link = decodeWechatLink(msgLink ?? '');
  if (!link) return false;
  const pageKey = wechatArticleKey(pageUrl);
  const linkKey = wechatArticleKey(link);
  if (!pageKey || !linkKey) return false;
  const pageKind = pageKey.slice(0, pageKey.indexOf(':'));
  const linkKind = linkKey.slice(0, linkKey.indexOf(':'));
  if (pageKind === linkKind) return pageKey !== linkKey;

  const canonicalKey = wechatArticleKey(decodeWechatLink(context.canonicalUrl ?? ''));
  if (canonicalKey?.startsWith('long:')) {
    if (linkKind === 'long') return canonicalKey !== linkKey;
    if (pageKind === 'long') return canonicalKey !== pageKey;
  }

  const domTitle = normalizeWechatTitle(context.title);
  const worldTitle = normalizeWechatTitle(context.worldTitle);
  if (domTitle && worldTitle && domTitle !== worldTitle) {
    // 允许一侧带后缀（如「标题 - 公众号名」），完全对不上才判串篇。
    return !(domTitle.includes(worldTitle) || worldTitle.includes(domTitle));
  }
  return false;
}

/** 收集防串篇判定需要的 canonical 与两侧标题。 */
export function wechatIdentityContext(
  doc: Document,
  mainWorld?: Record<string, unknown> | null,
): WechatIdentityContext {
  return {
    canonicalUrl:
      metaContent(doc, 'meta[property="og:url"]') ||
      absoluteUrl(doc.querySelector('link[rel="canonical"]')?.getAttribute('href') ?? '', doc.baseURI),
    title: textOf(doc.querySelector('#activity-name')),
    worldTitle: String(asRecord(mainWorld)?.msg_title ?? '').trim(),
  };
}

/** 清洗一次性追踪参数，保留 `__biz/mid/idx/sn` 或短路径。 */
export function cleanWechatUrl(raw: string): string {
  try {
    const u = new URL(raw);
    for (const key of Array.from(u.searchParams.keys())) {
      if (TRACKING_PARAMS.has(key.toLowerCase())) u.searchParams.delete(key);
    }
    u.hash = '';
    return u.href;
  } catch {
    return raw;
  }
}

/** `#publish_time` 文本或 `ct` 秒级时间戳 → `YYYY-MM-DD`。 */
export function wechatPublishedDate(publishText: string, ct: unknown): string | null {
  const match = publishText.match(/(\d{4})\s*[-年/.]\s*(\d{1,2})\s*[-月/.]\s*(\d{1,2})/);
  if (match) {
    const [, year, month, day] = match;
    return `${year}-${month!.padStart(2, '0')}-${day!.padStart(2, '0')}`;
  }
  // 部分模板直接给 `2020-04-11 18:00` 这样的字符串。
  const ctText = typeof ct === 'string' ? ct : '';
  const textMatch = ctText.match(/(\d{4})-(\d{1,2})-(\d{1,2})/);
  if (textMatch) {
    return `${textMatch[1]}-${textMatch[2]!.padStart(2, '0')}-${textMatch[3]!.padStart(2, '0')}`;
  }
  const seconds = Number(ct);
  if (Number.isFinite(seconds) && seconds > 0) {
    const date = new Date(seconds * 1000);
    if (!Number.isNaN(date.getTime())) return date.toISOString().slice(0, 10);
  }
  return null;
}

export interface WechatMeta {
  title: string;
  account: string;
  author: string | null;
  authorAvatarUrl: string | null;
  publishedAt: string | null;
  cover: string | null;
  sourceUrl: string;
}

/** 公众号作者/账号头像：只认作者信息区，不读正文配图与二维码。 */
function wechatAuthorAvatar(doc: Document, base: string): string | null {
  for (const selector of [
    '#js_author_avatar img',
    '#js_author_avatar',
    '.rich_media_meta_list .rich_media_thumb_wrp img',
    '.rich_media_meta_list img.avatar',
    '.rich_media_meta_list img[src*="qlogo"]',
    '.author_avatar img',
    '.profile_container img',
  ]) {
    for (const node of Array.from(doc.querySelectorAll(selector))) {
      const img = node.tagName.toLowerCase() === 'img' ? node : node.querySelector('img');
      if (!img) continue;
      for (const attr of ['data-src', 'src']) {
        const raw = (img.getAttribute(attr) ?? '').trim();
        if (!raw || PLACEHOLDER_SRC_RE.test(raw) || raw.startsWith('data:')) continue;
        const resolved = absoluteUrl(raw, base);
        if (!resolved || resolved.startsWith('data:')) continue;
        return normalizeWechatImageUrl(resolved);
      }
    }
  }
  return null;
}

/** 标题 / 公众号 / 作者 / 发布时间 / 封面 / 规范链接，主世界优先、DOM 兜底。 */
export function wechatArticleMeta(
  doc: Document,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): WechatMeta {
  const world = asRecord(mainWorld);
  const title =
    textOf(doc.querySelector('#activity-name')) ||
    // 图片帖把标题放在图集头部，且常常没有 #activity-name。
    textOf(doc.querySelector('#js_image_content .rich_media_title, #js_image_content h1')) ||
    metaContent(doc, 'meta[property="og:title"]') ||
    String(world?.msg_title ?? '').trim() ||
    doc.title.replace(/[-_|]\s*微信公众平台\s*$/i, '').trim();
  const account =
    textOf(doc.querySelector('#js_name')) ||
    String(world?.nickname ?? '').trim() ||
    metaContent(doc, 'meta[property="og:site_name"]');
  const authorName =
    textOf(doc.querySelector('#js_author_name')) ||
    metaContent(doc, 'meta[name="author"]') ||
    String(world?.author ?? '').trim();
  const author =
    authorName && account && authorName !== account ? `${authorName} · ${account}` : authorName || account || null;
  const publishedAt = wechatPublishedDate(textOf(doc.querySelector('#publish_time')), world?.ct);
  const coverRaw =
    String(world?.msg_cdn_url ?? '').trim() ||
    metaContent(doc, 'meta[property="og:image"]') ||
    (doc.querySelector('#js_content img[data-src], #js_content img')?.getAttribute('data-src') ?? '') ||
    '';
  const cover = coverRaw ? normalizeWechatImageUrl(absoluteUrl(coverRaw, baseOf(doc, pageUrl))) : null;
  return {
    title: title || t('微信公众号文章'),
    account,
    author,
    authorAvatarUrl: wechatAuthorAvatar(doc, baseOf(doc, pageUrl)),
    publishedAt,
    cover: cover && !cover.startsWith('data:') ? cover : null,
    sourceUrl: cleanWechatUrl(pageUrl),
  };
}

function pictureList(mainWorld?: Record<string, unknown> | null): string[] {
  const world = asRecord(mainWorld);
  const list = world?.picture_page_info_list;
  if (!Array.isArray(list)) return [];
  const out: string[] = [];
  for (const raw of list) {
    const item = asRecord(raw);
    if (!item) continue;
    const url = item.cdn_url ?? item.cdnUrl ?? item.url ?? item.src ?? item.thumb_url;
    // 主世界拿到的链接偶尔是 `&amp;` 转义文本，先还原再升级。
    if (typeof url === 'string' && url.trim()) out.push(normalizeWechatImageUrl(url.trim().replace(/&amp;/g, '&')));
  }
  return dedupe(out);
}

/** 图片帖把轮播清单嵌在 `<script type="application/json" id="wechat-picture-state">` 里。 */
function pictureStateFromDom(doc: Document): AnyRecord | null {
  const el = doc.querySelector('script#wechat-picture-state, script[type="application/json"][id*="picture-state"]');
  const raw = (el?.textContent ?? '').trim();
  if (!raw) return null;
  try {
    return asRecord(JSON.parse(raw));
  } catch {
    return null;
  }
}

function backgroundImageUrls(el: Element, base: string): string[] {
  const style = el.getAttribute('style') ?? '';
  const out: string[] = [];
  for (const match of style.matchAll(/background(?:-image)?\s*:[^;]*url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"\s]*))\s*\)/gi)) {
    const raw = (match[1] ?? match[2] ?? match[3] ?? '').trim();
    if (!raw || PLACEHOLDER_SRC_RE.test(raw) || raw.startsWith('data:')) continue;
    const resolved = absoluteUrl(raw, base);
    if (resolved && !resolved.startsWith('data:')) out.push(normalizeWechatImageUrl(resolved));
  }
  return out;
}

const PICTURE_EXCLUDED =
  '#js_cmt_container, #js_comment_container, .discuss_container, .more_read_box, .rich_media_area_extra, .interaction_bar, .qr_code_pc, #js_pc_qr_code, .swiper-slide-duplicate';

function domPictureImages(doc: Document, pageUrl: string): string[] {
  const base = baseOf(doc, pageUrl);
  // 真实图片帖的图集（.img_swiper_area > #img_list）在 #js_content 之前、与正文同级。
  const scope = doc.querySelector('#js_article') ?? doc.querySelector('#img-content') ?? doc.body;
  if (!scope) return [];
  const out: string[] = [];
  const ordered = Array.from(
    scope.querySelectorAll('#img_list img, .img_swiper_area img, #js_image_content img, .swiper_item, .swiper-slide'),
  );
  const withIndex = ordered.map((el, order) => {
    const slide = el.closest('[data-swiper-slide-index]');
    const index = Number(slide?.getAttribute('data-swiper-slide-index') ?? NaN);
    return { el, order, index: Number.isFinite(index) ? index : order };
  });
  withIndex.sort((a, b) => a.index - b.index || a.order - b.order);
  for (const { el } of withIndex) {
    if (el.closest(PICTURE_EXCLUDED)) continue;
    const img = el.tagName.toLowerCase() === 'img' ? el : el.querySelector('img');
    if (img) {
      const raw =
        img.getAttribute('data-src') ||
        img.getAttribute('data-actualsrc') ||
        img.getAttribute('data-original') ||
        img.getAttribute('src') ||
        '';
      if (raw && !PLACEHOLDER_SRC_RE.test(raw)) out.push(normalizeWechatImageUrl(absoluteUrl(raw, base)));
    }
    for (const url of backgroundImageUrls(el, base)) out.push(url);
  }
  return dedupe(out);
}

/**
 * 小绿书判定：只认明确信号，绝不因为「页面数据里带图片清单」就把长文误判成图片帖。
 *
 * - `item_show_type === 8`（小绿书明确类型）或 `#js_image_content` 图集 → 图片帖；
 * - `#js_content` 有实质长正文（≥ 200 字）→ 一律按普通长文完整提取；
 * - 普通公众号长文同样会带 `picture_page_info_list`（相册/配图预览），因此主世界轮播
 *   列表只在「类型缺失且没有长正文」时兜底；明确是普通图文（如 `"0"`）不据此改判。
 */
export function wechatPageKind(
  doc: Document,
  mainWorld?: Record<string, unknown> | null,
): 'article' | 'picture' {
  const world = asRecord(mainWorld);
  const showType = String(world?.item_show_type ?? '').trim();
  if (showType === '8') return 'picture';
  if (doc.querySelector('#js_image_content')) return 'picture';
  const bodyText = textOf(doc.querySelector('#js_content'));
  if (bodyText.length >= 200) return 'article';
  if (!showType && pictureList(mainWorld).length > 0) return 'picture';
  const slides = doc.querySelectorAll('#js_content .swiper_item, #js_content .swiper-slide');
  if (slides.length >= 2) return 'picture';
  return 'article';
}

/** 去掉 `visibility:hidden` / `opacity:0` 这类靠脚本解除的隐藏样式。 */
export function unhideWechatElement(root: Element): void {
  // 只解除传入容器自身的脚本显隐；正文内部本来隐藏的浮层/控件保持原样。
  unhideWechatContainer(root);
}

function removeNoise(root: Element): void {
  for (const selector of NOISE_SELECTORS) {
    for (const el of Array.from(root.querySelectorAll(selector))) el.remove();
  }
}

/** 微信代码块左侧独立行号列：必须整列删掉，否则每行前面会多一串数字。 */
function stripCodeLineNumbers(root: Element): void {
  for (const el of Array.from(
    root.querySelectorAll('.code-snippet__line-index, ul.code-snippet__line-index, .code-snippet__line-index.code-snippet__js'),
  )) {
    el.remove();
  }
}

const HIDDEN_STYLE_RE =
  /(?:^|;)\s*(?:display\s*:\s*none|visibility\s*:\s*hidden|opacity\s*:\s*0(?:\.0+)?)(?:\s*!important)?\s*(?:;|$)/i;

/** 图片自身或正文内部祖先是否被页面隐藏（作者头像、划线引导、弹层预览等 UI 图）。 */
function hiddenInsideContent(img: Element, root: Element | null): boolean {
  let node: Element | null = img;
  while (node && node !== root) {
    if (node.hasAttribute('hidden')) return true;
    if ((node.getAttribute('aria-hidden') ?? '').trim().toLowerCase() === 'true') return true;
    if (HIDDEN_STYLE_RE.test(node.getAttribute('style') ?? '')) return true;
    node = node.parentElement;
  }
  return false;
}

function isDecorativeImage(img: Element): boolean {
  if (img.closest(NOISE_SELECTORS.join(','))) return true;
  if (img.closest('#js_author_avatar, .rich_media_meta_list, .profile_container, .author_avatar')) return true;
  // 只检查正文容器内部（不含 #js_content 自身，页面脚本常给正文根节点挂初始隐藏样式）。
  if (hiddenInsideContent(img, img.closest('#js_content'))) return true;
  const width = Number(img.getAttribute('data-w') ?? img.getAttribute('width') ?? 0);
  const height = Number(img.getAttribute('data-h') ?? img.getAttribute('height') ?? 0);
  if (width > 0 && width <= 2) return true;
  if (height > 0 && height <= 2) return true;
  const raw = `${img.getAttribute('src') ?? ''} ${img.getAttribute('data-src') ?? ''}`;
  if (/emoji|icon/i.test(img.getAttribute('class') ?? '')) return true;
  if (width > 0 && width < 48 && /wx_fmt=gif/i.test(raw)) return true;
  return false;
}

function hydrateImages(root: Element, base: string): void {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    if (isDecorativeImage(img)) {
      img.remove();
      continue;
    }
    let chosen = '';
    for (const candidate of [
      img.getAttribute('src') ?? '',
      ...LAZY_ATTRS.map((attr) => img.getAttribute(attr) ?? ''),
    ]) {
      const value = candidate.trim();
      if (!value || PLACEHOLDER_SRC_RE.test(value)) continue;
      chosen = absoluteUrl(value, base);
      break;
    }
    if (!chosen || chosen.startsWith('data:')) {
      img.remove();
      continue;
    }
    const width = Number(img.getAttribute('data-w') ?? 0);
    const height = Number(img.getAttribute('data-h') ?? 0);
    if (width > 0) img.setAttribute('width', String(width));
    if (height > 0) img.setAttribute('height', String(height));
    img.setAttribute('src', normalizeWechatImageUrl(chosen));
    for (const attr of LAZY_ATTRS) img.removeAttribute(attr);
    for (const attr of ['srcset', 'sizes', 'loading', 'data-ratio', 'data-w', 'data-h', 'data-type']) {
      img.removeAttribute(attr);
    }
    if (!img.getAttribute('alt')) img.setAttribute('alt', '');
  }
}

interface MediaKind {
  label: string;
  emoji: string;
}

function mediaKindOf(el: Element): MediaKind | null {
  const tag = el.tagName.toLowerCase();
  const classes = el.getAttribute('class') ?? '';
  const src = `${el.getAttribute('data-src') ?? ''} ${el.getAttribute('src') ?? ''}`;
  if (tag === 'mpvoice' || tag === 'mp-common-mpaudio' || /(^|\s)js_audio(\s|$)/.test(classes)) {
    return { label: t('微信音频'), emoji: '🎧' };
  }
  if (tag === 'qqmusic' || /(^|\s)js_qqmusic(\s|$)/.test(classes)) {
    return { label: t('QQ 音乐'), emoji: '🎵' };
  }
  if (tag === 'weapp_card' || tag === 'mp-miniprogram' || /weapp_card|mp_card/.test(classes)) {
    return { label: t('小程序卡片'), emoji: '🧩' };
  }
  if (/js_tx_video|tx_video/i.test(classes) || /v\.qq\.com/i.test(src)) {
    return { label: t('腾讯视频'), emoji: '🎬' };
  }
  if (
    tag === 'mp-common-videosnap' ||
    tag === 'mpvideosnap' ||
    /video_iframe/i.test(classes) ||
    /videosnap|mpvideosnap/i.test(src)
  ) {
    return { label: t('微信视频号'), emoji: '🎬' };
  }
  return null;
}

function formatDuration(raw: string): string {
  const seconds = Number(raw);
  if (!Number.isFinite(seconds) || seconds <= 0) return '';
  const total = Math.round(seconds);
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  return `${minutes}:${String(rest).padStart(2, '0')}`;
}

/** 内嵌视频号 / 腾讯视频 / 音频 / 小程序：转成带标题、时长与回跳链接的占位卡片。 */
function replaceMediaCards(root: Element, pageUrl: string): void {
  const candidates = Array.from(
    root.querySelectorAll(
      '.video_iframe, iframe.video_iframe, mp-common-videosnap, mpvideosnap, .js_tx_video_container, .js_tx_video, mpvoice, mp-common-mpaudio, .js_audio, qqmusic, .js_qqmusic, weapp_card, mp-miniprogram, .weapp_card, .mp_card',
    ),
  );
  const doc = root.ownerDocument;
  for (const el of candidates) {
    if (!el.isConnected) continue;
    const kind = mediaKindOf(el);
    if (!kind) continue;
    const title = (
      el.getAttribute('data-title') ??
      el.getAttribute('data-nickname') ??
      el.getAttribute('data-desc') ??
      el.getAttribute('aria-label') ??
      ''
    ).trim();
    const duration = formatDuration(
      el.getAttribute('data-duration') ?? el.getAttribute('data-time') ?? el.getAttribute('duration') ?? '',
    );
    const coverRaw =
      el.getAttribute('data-cover') ??
      el.getAttribute('data-coverurl') ??
      el.getAttribute('data-thumb') ??
      el.getAttribute('data-poster') ??
      '';
    const parts: string[] = [];
    const card = doc.createElement('p');
    card.setAttribute('data-fullfold-media', 'wechat');
    const label = doc.createElement('strong');
    label.textContent = `${kind.emoji} ${kind.label}`;
    card.appendChild(label);
    if (title) parts.push(`《${title}》`);
    if (duration) parts.push(tf('时长 {0}', duration));
    if (parts.length > 0) card.appendChild(doc.createTextNode(`（${parts.join(' · ')}）`));
    card.appendChild(doc.createTextNode(t('：内嵌内容无法离线保存，')));
    const link = doc.createElement('a');
    link.setAttribute('href', pageUrl);
    link.textContent = t('在原网页查看');
    card.appendChild(link);
    const cover = coverRaw ? normalizeWechatImageUrl(absoluteUrl(coverRaw, pageUrl)) : '';
    if (cover && !cover.startsWith('data:')) {
      const figure = doc.createElement('p');
      const img = doc.createElement('img');
      img.setAttribute('src', cover);
      img.setAttribute('alt', tf('{0}封面', kind.label));
      figure.appendChild(img);
      el.replaceWith(figure);
      figure.after(card);
    } else {
      el.replaceWith(card);
    }
  }
  // 兜底：没识别出类型的嵌入框也不能留空白（快照里另有 iframe 清理）。
  for (const frame of Array.from(root.querySelectorAll('iframe'))) {
    const replacement = root.ownerDocument.createElement('p');
    replacement.textContent = tf('内嵌内容无法离线保存，请前往原网页查看：{0}', pageUrl);
    frame.replaceWith(replacement);
  }
}

function tidyMarkdown(markdown: string): string {
  return markdown
    .replace(/[\u200b-\u200d\ufeff]/g, '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+$/gm, '')
    .replace(/!\[\]\(data:[^)]*\)/g, '')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

export interface WechatLongContent {
  markdown: string;
  html: string;
  images: string[];
}

/** 秀米/135 常见假标题：序号装饰块（01 / 1. / 一、）或大字号加粗短行。 */
const WECHAT_HEADING_NUMBER_RE =
  /^\s*(?:\d{1,2}\s*[.、]?|[一二三四五六七八九十百]{1,5}\s*[、.]?|第[一二三四五六七八九十百]+[章节])\s*$/;

/** 标题候选人绝不能在这些块级/媒体容器内部。 */
const FAKE_HEADING_BLOCKED_ANCESTOR =
  'h1,h2,h3,h4,h5,h6,ul,ol,li,table,tbody,tr,td,th,blockquote,pre,code,figure';

/** 自身或后代是否含真实媒体（纯 linear-gradient 装饰背景不算）。 */
function hasVisualMedia(el: Element): boolean {
  if (el.querySelector('img,picture,video,svg,canvas')) return true;
  const nodes = [el, ...Array.from(el.querySelectorAll('[style]'))];
  return nodes.some((node) => {
    const style = (node.getAttribute('style') ?? '').toLowerCase();
    return style.includes('url(');
  });
}

function cleanHeadingText(el: Element): string {
  return textOf(el).replace(/\s+/g, ' ').trim();
}

function isShortHeadingText(value: string): boolean {
  return (
    value.length > 0 &&
    value.length <= 28 &&
    !/[\n。！？!?；;]/.test(value) &&
    !/^[-*+]\s/.test(value)
  );
}

/** 纯装饰空块：没有文字、没有媒体、没有换行/分隔线（用于秀米序号+空线+标题模板）。 */
function isDecorationEmpty(el: Element): boolean {
  return !cleanHeadingText(el) && !hasVisualMedia(el) && !el.querySelector('br,hr');
}

function canBeFakeHeading(el: Element): boolean {
  if (el.closest(FAKE_HEADING_BLOCKED_ANCESTOR)) return false;
  if (hasVisualMedia(el)) return false;
  return true;
}

/** 只接受类名/ID 的完整 token，避免 img-title / card-subtitle 这类图注误升级。 */
function hasFakeHeadingHint(el: Element): boolean {
  const tokens = `${el.getAttribute('class') ?? ''} ${el.id ?? ''}`
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
  return tokens.some((token) =>
    /^(?:(?:fake|section|article)-)?title$|^heading$|^subtitle$/.test(token),
  );
}

/** 图片/卡片图注即使字号很大也不能升级成标题。 */
function isCaptionLike(el: Element): boolean {
  const value = `${el.getAttribute('class') ?? ''} ${el.id ?? ''}`.toLowerCase();
  return /(?:^|[-_\s])(?:img|image|figure|photo|card)[-_](?:title|subtitle|caption)(?:$|[-_\s])|(?:^|[-_\s])caption(?:$|[-_\s])/.test(value);
}

/** 从自身或内层单个 span/strong 里取字号，兼容排版器把字号挂在内层的情况。 */
function headingFontSize(el: Element): number {
  const own = Number.parseFloat(/font-size\s*:\s*([\d.]+)px/i.exec(el.getAttribute('style') ?? '')?.[1] ?? '0');
  if (own > 0) return own;
  const inner = el.querySelector('span,strong,b');
  return Number.parseFloat(/font-size\s*:\s*([\d.]+)px/i.exec(inner?.getAttribute('style') ?? '')?.[1] ?? '0');
}

function makeWechatHeading(doc: Document, text: string): HTMLElement {
  const h2 = doc.createElement('h2');
  h2.textContent = text;
  h2.setAttribute('data-fullfold-wechat-heading', '1');
  return h2;
}

/** 双列数据卡/卡片网格：结构与假标题相似，必须整体排除。 */
function isMultiColumnContainer(el: Element): boolean {
  const className = (el.getAttribute('class') ?? '').toLowerCase();
  const style = (el.getAttribute('style') ?? '').toLowerCase();
  return (
    /(?:^|[-_\s])(?:two-col|columns?|cards?|grid|flex|stats?|metrics?)(?:$|[-_\s])/.test(className) ||
    /display\s*:\s*(?:flex|grid)|column-count|grid-template/.test(style)
  );
}

/** 两兄弟必须独占一个块级容器，且后半段不能藏复杂块级结构。 */
function siblingsOwnContainer(first: Element, second: Element): boolean {
  const parent = first.parentElement;
  if (!parent || second.parentElement !== parent) return false;
  if (first.tagName.toLowerCase() === 'span' || second.tagName.toLowerCase() === 'span') return false;
  if (isMultiColumnContainer(parent)) return false;
  const siblings = Array.from(parent.children).filter(
    (child) => !/^(br|hr|script|style|noscript)$/i.test(child.tagName) && !isDecorationEmpty(child),
  );
  if (siblings.length !== 2 || siblings[0] !== first || siblings[1] !== second) return false;
  return !second.querySelector('p,div,section,article,ul,ol,li,table,pre,blockquote,figure');
}

/**
 * 把公众号排版器拆成两个横排装饰块的假标题还原成正规 h2。
 *
 * 只处理短文本、无图片的容器；带图、长句、句号/问号结尾、引用、列表、
 * 表格、双列数据卡与既有正规标题一律不动。
 * 返回实际还原数量，便于单测与后续排查。
 */
export function restoreWechatFakeHeadings(content: Element, bodySize = 0): number {
  const doc = content.ownerDocument;
  if (!doc) return 0;
  let restored = 0;

  // 第一层：同一行容器里「序号块 + [空分隔线块] + 短标题块」，直接合成 h2。
  for (const row of Array.from(content.querySelectorAll('section,div,p'))) {
    if (!row.isConnected || !canBeFakeHeading(row) || isMultiColumnContainer(row)) continue;
    const rawChildren = Array.from(row.children).filter(
      (child) => !/^(br|hr|script|style|noscript)$/i.test(child.tagName),
    );
    const children = rawChildren.filter((child) => !isDecorationEmpty(child));
    if (children.length !== 2 || rawChildren.length > 3) continue;
    const number = cleanHeadingText(children[0]!);
    const title = cleanHeadingText(children[1]!);
    if (!WECHAT_HEADING_NUMBER_RE.test(number) || !isShortHeadingText(title)) continue;
    if (hasVisualMedia(children[0]!) || hasVisualMedia(children[1]!)) continue;
    const combined = `${number} ${title}`;
    const rowText = cleanHeadingText(row);
    if (rowText.replace(/\s+/g, '') !== combined.replace(/\s+/g, '')) continue;
    row.replaceWith(makeWechatHeading(doc, combined));
    restored += 1;
  }

  // 第二层：序号和标题拆成两个独占容器的相邻兄弟块；不匹配段落内普通行内 span。
  for (const el of Array.from(content.querySelectorAll('p,div,section'))) {
    if (!canBeFakeHeading(el) || !el.isConnected) continue;
    const number = cleanHeadingText(el);
    if (!WECHAT_HEADING_NUMBER_RE.test(number)) continue;
    let next = el.nextElementSibling;
    while (next && isDecorationEmpty(next)) next = next.nextElementSibling;
    if (!next || !canBeFakeHeading(next) || !siblingsOwnContainer(el, next)) continue;
    const title = cleanHeadingText(next);
    if (!isShortHeadingText(title) || hasVisualMedia(next)) continue;
    el.replaceWith(makeWechatHeading(doc, `${number} ${title}`));
    next.remove();
    restored += 1;
  }

  // 第三层：明显大字号/加粗的独立短行，或排版器明确标成标题的块。
  for (const el of Array.from(content.querySelectorAll('p,div,section,article'))) {
    if (!canBeFakeHeading(el) || !el.isConnected || isCaptionLike(el)) continue;
    const value = cleanHeadingText(el);
    if (!isShortHeadingText(value)) continue;
    if (el.querySelector('p,div,section,article,ul,ol,li,table,pre,blockquote,figure')) continue;
    const meaningfulChildren = Array.from(el.children).filter(
      (child) => !isDecorationEmpty(child) && !/^(br|span|strong|b)$/i.test(child.tagName),
    );
    if (meaningfulChildren.length > 0) continue;
    const fontSize = headingFontSize(el);
    const style = (el.getAttribute('style') ?? '').toLowerCase();
    const innerStyle = (
      el.querySelector('span,strong,b')?.getAttribute('style') ?? ''
    ).toLowerCase();
    const bold =
      /font-weight\s*:\s*(?:bold|[6-9]00)/.test(style) ||
      /font-weight\s*:\s*(?:bold|[6-9]00)/.test(innerStyle) ||
      Boolean(el.querySelector('strong,b'));
    // 正文 17px 左右的公众号里，20px 已明显是大字标题；排版器带正规标题类名时
    // 不受字号限制。18px 仍要求加粗，避免普通大号正文被误升级。
    const sizable =
      fontSize >= 20 ||
      (fontSize >= 18 && bold) ||
      (bodySize > 0 && fontSize >= bodySize * 1.15);
    if (!hasFakeHeadingHint(el) && !sizable) continue;
    // 纯单行文本：不要 innerHTML/<br>，否则标题会被拆成多行。
    el.replaceWith(makeWechatHeading(doc, value));
    restored += 1;
  }

  return restored;
}

/** `#js_content` → 干净 Markdown + 正文 HTML + 高清正文图（文档顺序）。 */
export function wechatLongContent(doc: Document, pageUrl: string): WechatLongContent {
  const base = baseOf(doc, pageUrl);
  const source = doc.querySelector('#js_content');
  if (!source) return { markdown: '', html: '', images: [] };
  const clone = doc.cloneNode(true) as Document;
  const content = clone.querySelector('#js_content');
  if (!content) return { markdown: '', html: '', images: [] };
  unhideWechatElement(content);
  removeNoise(content);
  stripCodeLineNumbers(content);
  restoreWechatFakeHeadings(content, liveWechatBodyFontSize(doc));
  hydrateImages(content, base);
  replaceMediaCards(content, cleanWechatUrl(pageUrl));

  const domImages = dedupe(
    Array.from(content.querySelectorAll('img'))
      .map((img) => (img.getAttribute('src') ?? '').trim())
      .filter((url) => url && !url.startsWith('data:')),
  );

  const holder = clone.implementation.createHTMLDocument('微信公众号');
  const baseEl = holder.createElement('base');
  baseEl.setAttribute('href', base);
  holder.head.appendChild(baseEl);
  holder.body.appendChild(holder.adoptNode(content));

  let markdown = '';
  let html = '';
  let defuddleOk = false;
  try {
    const defuddle = new Defuddle(holder, {
      url: pageUrl,
      contentSelector: '#js_content',
      separateMarkdown: true,
      useAsync: false,
      removeHiddenElements: false,
      removeSmallImages: false,
      removeContentPatterns: false,
      standardize: true,
    });
    const result = defuddle.parse();
    html = (result.content ?? '').trim();
    markdown = tidyMarkdown((result.contentMarkdown ?? '').trim() || textOf(holder.querySelector('#js_content')));
    defuddleOk = true;
  } catch {
    markdown = tidyMarkdown(textOf(holder.querySelector('#js_content')));
    html = holder.body.innerHTML;
  }
  if (!markdown) markdown = tidyMarkdown(textOf(holder.querySelector('#js_content')));
  if (!html) html = holder.body.innerHTML;
  // inline_images 只收正文 Markdown 实际引用的图（顺序以 Markdown 为准），
  // 隐藏 UI/引导图与封面即使出现在 DOM/快照里也不混入正文配图清单。
  const domSet = new Set(domImages);
  const images = defuddleOk
    ? markdownWechatImageUrls(markdown).filter((url) => domSet.has(url))
    : domImages;
  return { markdown, html, images };
}

/** 从最终 Markdown 按出现顺序提取图片地址并归一化（跳过 data: 与重复项）。 */
function markdownWechatImageUrls(markdown: string): string[] {
  const out: string[] = [];
  for (const match of markdown.matchAll(/!\[[^\]]*\]\(\s*(?:<([^>\n]+)>|((?:\\.|[^\s)])+))\s*(?:"[^"]*")?\s*\)/g)) {
    const raw = (match[1] ?? match[2] ?? '').trim();
    if (!raw) continue;
    const url = normalizeWechatImageUrl(
      raw.replace(/^<|>$/g, '').replace(/&amp;/g, '&').replace(/\\([()\\])/g, '$1'),
    );
    if (!url || url.startsWith('data:')) continue;
    out.push(url);
  }
  return dedupe(out);
}

export interface WechatPicturePost {
  title: string;
  author: string | null;
  authorAvatarUrl?: string | null;
  publishedAt: string | null;
  desc: string;
  tags: string[];
  images: string[];
}

function pictureTags(doc: Document, desc: string): string[] {
  const tags: string[] = [];
  for (const el of Array.from(doc.querySelectorAll('#js_tags a, .js_tag, #js_content a.js_tag'))) {
    const value = textOf(el).replace(/^#/, '').trim();
    if (value) tags.push(value);
  }
  for (const match of desc.matchAll(/#([^#\s[\]()]{1,24})/g)) {
    if (match[1]) tags.push(match[1]);
  }
  return dedupe(tags);
}

/** 小绿书：主世界高清轮播图保序优先，DOM 兜底；评论与推荐区永不进入。 */
export function wechatPicturePost(
  doc: Document,
  pageUrl: string,
  mainWorld?: Record<string, unknown> | null,
): WechatPicturePost {
  const meta = wechatArticleMeta(doc, pageUrl, mainWorld);
  const fromWorld = pictureList(mainWorld);
  const fromScript = pictureList(pictureStateFromDom(doc));
  const images =
    fromWorld.length > 0
      ? fromWorld
      : fromScript.length > 0
        ? fromScript
        : domPictureImages(doc, pageUrl);
  const world = asRecord(mainWorld);
  const desc = (
    String(world?.msg_desc ?? '').trim() ||
    textOf(doc.querySelector('#js_image_desc')) ||
    textOf(doc.querySelector('#js_content')) ||
    textOf(doc.querySelector('.rich_media_content'))
  )
    .replace(/\s*\n\s*/g, '\n')
    .trim();
  return {
    title: meta.title,
    author: meta.author,
    authorAvatarUrl: meta.authorAvatarUrl,
    publishedAt: meta.publishedAt,
    desc,
    tags: pictureTags(doc, desc),
    images,
  };
}

function renderPicturePost(post: WechatPicturePost, sourceUrl: string): ExtractedArticle {
  const parts: string[] = [];
  if (post.desc) parts.push(post.desc, '');
  for (const url of post.images) parts.push(`![](${url})`, '');
  if (post.tags.length > 0) parts.push(post.tags.map((tag) => `#${tag}`).join(' '));
  const markdown = parts.join('\n').trim();
  return {
    title: post.title || post.desc.slice(0, 40) || t('微信公众号图片帖'),
    author: post.author,
    ...(post.authorAvatarUrl ? { authorAvatarUrl: post.authorAvatarUrl } : {}),
    published_at: post.publishedAt,
    excerpt: post.desc.slice(0, 120) || null,
    site: 'mp.weixin.qq.com',
    cover: post.images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: post.images,
    wordCount: markdown.length,
    sourceUrl,
  };
}

/** 正文摘要：去掉图片/链接目标与 Markdown 标记，避免摘要里出现长图床 URL。 */
export function wechatMarkdownExcerpt(markdown: string): string {
  return markdown
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/https?:\/\/\S+/g, ' ')
    .replace(/[#>*_`[\]()~]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function renderLongArticle(
  meta: WechatMeta,
  content: WechatLongContent,
  snapshotHtml: string,
): ExtractedArticle {
  // 只把正文 Markdown 实际引用的图片交给下载清单；快照里的隐藏 UI/引导图不落盘。
  const inlineImages = content.images;
  return {
    title: meta.title,
    author: meta.author,
    ...(meta.authorAvatarUrl ? { authorAvatarUrl: meta.authorAvatarUrl } : {}),
    published_at: meta.publishedAt,
    excerpt: wechatMarkdownExcerpt(content.markdown).slice(0, 120) || null,
    site: 'mp.weixin.qq.com',
    cover: meta.cover ?? content.images[0] ?? null,
    markdown: content.markdown,
    html: content.html,
    text: content.markdown,
    inlineImages,
    wordCount: content.markdown.length,
    sourceUrl: meta.sourceUrl,
    snapshotHtml,
  };
}

/** 正文图收集：只认 `#js_content`，排除二维码、头像、赞赏与推荐区。 */
function collectContentImages(doc: Document, pageUrl: string): string[] {
  const content = doc.querySelector('#js_content');
  if (!content) return [];
  const base = baseOf(doc, pageUrl);
  const out: string[] = [];
  for (const img of Array.from(content.querySelectorAll('img'))) {
    if (isDecorativeImage(img)) continue;
    let chosen = '';
    for (const candidate of [
      ...LAZY_ATTRS.map((attr) => img.getAttribute(attr) ?? ''),
      img.getAttribute('src') ?? '',
    ]) {
      const value = candidate.trim();
      if (!value || PLACEHOLDER_SRC_RE.test(value)) continue;
      chosen = absoluteUrl(value, base);
      break;
    }
    if (!chosen || chosen.startsWith('data:')) continue;
    out.push(normalizeWechatImageUrl(chosen));
  }
  return dedupe(out);
}

export const wechatSiteAdapter: SiteAdapter = {
  id: 'wechat',
  siteLabel: t('微信公众号'),
  matchUrl: isWechatUrl,
  needsMainWorldState: (url) => isWechatUrl(url),
  probe: (doc, url, mainWorld): SiteProbeResult | null => {
    if (!isWechatUrl(url)) return null;
    const world = mainWorld ?? null;
    // 与提取路径共用同一防串篇校验：识别条不能拿串篇的主世界数据算张数。
    const safeWorld = wechatIdentityMismatch(
      url,
      String(asRecord(world)?.msg_link ?? ''),
      wechatIdentityContext(doc, world),
    )
      ? null
      : world;
    const kind = wechatPageKind(doc, safeWorld);
    if (kind === 'picture') {
      const post = wechatPicturePost(doc, url, safeWorld);
      return {
        siteId: 'wechat',
        siteLabel: t('微信公众号'),
        pageKind: 'picture',
        badgeText: tf('已识别：微信公众号 · 图片帖（{0} 张）', post.images.length),
        description: t('全套高清轮播图可一键收齐，标题、描述与话题一起保存。'),
        preferredTab: 'images',
        imageCountHint: post.images.length,
      };
    }
    return {
      siteId: 'wechat',
      siteLabel: t('微信公众号'),
      pageKind: 'article',
      badgeText: t('已识别：微信公众号 · 长文'),
      description: t('保存干净正文、高清配图与离线原排版快照；切到「页面图片」可单独收图。'),
      preferredTab: 'article',
    };
  },
  extractArticle: async (doc, _win, url, options): Promise<ArticleExtraction> => {
    if (!isWechatUrl(url)) {
      return { ok: false, error: t('请打开公众号文章或图片帖后再保存。') };
    }
    const world = options.mainWorld ?? null;
    const safeWorld = wechatIdentityMismatch(
      url,
      String(asRecord(world)?.msg_link ?? ''),
      wechatIdentityContext(doc, world),
    )
      ? null
      : world;
    const kind = wechatPageKind(doc, safeWorld);
    const meta = wechatArticleMeta(doc, url, safeWorld);
    if (kind === 'picture') {
      const post = wechatPicturePost(doc, url, safeWorld);
      if (post.images.length === 0 && !post.desc) {
        return { ok: false, error: t('没能读取到图片帖内容，请等页面加载完成后再试。') };
      }
      const article = renderPicturePost(post, meta.sourceUrl);
      const pageMeta = extractArticleMeta(doc, {
        title: article.title,
        site: 'mp.weixin.qq.com',
        author: post.author ?? meta.author,
        publishedAt: post.publishedAt ?? meta.publishedAt,
        includeKeywords: false,
        includeCitation: false,
        includeRelTags: false,
      });
      applyArticleMeta(article, pageMeta, {
        metaPosition: 'prepend',
        includeKeywords: false,
        includeCitation: false,
        includeTags: false,
      });
      return { ok: true, article };
    }
    if (!doc.querySelector('#js_content')) {
      return { ok: false, error: t('没能读取到公众号正文，请等页面加载完成后再试。') };
    }
    const content = wechatLongContent(doc, url);
    if (!content.markdown && !content.images.length) {
      return { ok: false, error: t('没能读取到公众号正文，请等页面加载完成后再试。') };
    }
    let snapshotHtml = '';
    try {
      const snapshot = buildSnapshotDocument(doc, url);
      snapshotHtml = snapshot.html;
    } catch {
      // 快照失败不影响正文剪藏（与通用路径一致）。
    }
    const article = renderLongArticle(meta, content, snapshotHtml);
    const pageMeta = extractArticleMeta(doc, {
      title: meta.title,
      site: 'mp.weixin.qq.com',
      author: meta.author,
      publishedAt: meta.publishedAt,
      includeKeywords: false,
      includeCitation: false,
      includeRelTags: false,
      topicSelectors: ['#js_tags a', '.js_tag', '#js_content a.js_tag'],
    });
    applyArticleMeta(article, pageMeta, {
      metaPosition: 'prepend',
      includeKeywords: false,
      includeCitation: false,
    });
    if (article.snapshotHtml) {
      article.snapshotHtml = enhanceSnapshotHtml(article.snapshotHtml, article.markdown, {
        includeMeta: false,
        existingTagSelector: '.note-tags',
      });
    }
    return { ok: true, article };
  },
  collectImages: async (doc, _win, url, options): Promise<SiteCollectedImages | null> => {
    if (!isWechatUrl(url)) return null;
    const world = options.mainWorld ?? null;
    const safeWorld = wechatIdentityMismatch(
      url,
      String(asRecord(world)?.msg_link ?? ''),
      wechatIdentityContext(doc, world),
    )
      ? null
      : world;
    const kind = wechatPageKind(doc, safeWorld);
    const meta = wechatArticleMeta(doc, url, safeWorld);
    const images =
      kind === 'picture' ? wechatPicturePost(doc, url, safeWorld).images : collectContentImages(doc, url);
    if (images.length === 0) return null;
    const collected: CollectedPageImage[] = images.map((imageUrl) => ({
      url: imageUrl,
      alt: meta.title,
      caption: meta.account ? tf('公众号：{0}', meta.account) : '',
      width: 0,
      height: 0,
      author: meta.account || undefined,
      sourceUrl: meta.sourceUrl,
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: meta.title,
      author: meta.author,
      sourceUrl: meta.sourceUrl,
      images: collected,
    };
  },
};
