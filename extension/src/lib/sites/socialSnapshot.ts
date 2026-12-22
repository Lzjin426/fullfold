/**
 * 社交平台（X / 小红书 / B 站）离线快照的公共件。
 *
 * 这些站点的页面都靠脚本渲染、虚拟滚动或 MSE 播放器维持「活」的状态，整页克隆到离线
 * 环境里只会剩下导航、登录提示和黑块播放器。因此三家统一走「主栏重组」：
 * - 正文节点从活页面切片（保留原类名，样式由原页 CSSOM 打包提供）；
 * - 导航、侧栏、评论、登录浮层在切片或克隆阶段剔除；
 * - 小红书的视频位置直接留空；X 与 B 站专栏内嵌视频换成封面卡，离线不留黑块；
 * - 追加一份浅/深色兜底排版，外链样式表全部读不到时也不散架。
 *
 * 这里只放三家共用的纯函数，具体平台的选择器与结构在各自模块里。
 */

import { t, tf } from '../i18n';
import type { SnapshotDocument } from '../snapshot';
import type { ExtractedArticle } from '../article';
import { LAZY_IMAGE_ATTRS } from '../lazyAttrs';
import { enhanceSnapshotHtml } from '../articleMetaFormat';

/** 兜底排版：只在原页样式缺失时兜底，类名全部带 fullfold- 前缀避免和站点样式打架。 */
export const SOCIAL_SNAPSHOT_FALLBACK_CSS = `
:root{color-scheme:light dark;--ff-bg:#ffffff;--ff-fg:#1f2328;--ff-muted:#667085;--ff-border:#e6e8eb}
@media (prefers-color-scheme:dark){:root{--ff-bg:#161b22;--ff-fg:#e6edf3;--ff-muted:#8b949e;--ff-border:#30363d}}
html,body{margin:0;padding:0;overflow:auto;height:auto;position:static;width:auto}
body{background:var(--ff-bg);color:var(--ff-fg);font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Hiragino Sans GB","Microsoft YaHei",sans-serif;font-size:16px;line-height:1.65;-webkit-font-smoothing:antialiased;text-rendering:optimizeLegibility}
.fullfold-snapshot{max-width:680px;margin:0 auto;padding:28px 20px 72px;box-sizing:border-box}
.fullfold-snapshot *{max-width:100%;box-sizing:border-box}
.fullfold-snapshot img{max-width:100%;height:auto}
.fullfold-snapshot a{color:inherit;text-decoration:underline;text-underline-offset:2px;overflow-wrap:anywhere}
.fullfold-snapshot__header{border-bottom:1px solid var(--ff-border);padding-bottom:16px;margin-bottom:20px}
.fullfold-snapshot__site{margin:0 0 8px;font-size:12px;letter-spacing:.08em;text-transform:uppercase;color:var(--ff-muted)}
.fullfold-snapshot__title{margin:0 0 8px;font-size:22px;line-height:1.35;font-weight:700}
.fullfold-snapshot__meta{margin:0;font-size:13px;color:var(--ff-muted)}
.fullfold-snapshot__body{overflow-wrap:anywhere}
.fullfold-snapshot__item{padding:16px 0;border-top:1px solid var(--ff-border)}
.fullfold-snapshot__item:first-child{border-top:0;padding-top:0}
.fullfold-snapshot__footer{margin-top:32px;padding-top:16px;border-top:1px solid var(--ff-border);font-size:12px;color:var(--ff-muted)}
.fullfold-video-poster{margin:16px 0;padding:0}
.fullfold-video-poster img{display:block;width:100%;border-radius:12px}
.fullfold-video-poster figcaption{margin-top:8px;font-size:13px;color:var(--ff-muted)}
.fullfold-xhs-gallery{display:flex;flex-direction:column;gap:12px}
.fullfold-xhs-gallery img{display:block;width:100%;border-radius:12px}
.fullfold-bili-cover{display:block;width:100%;border-radius:12px}
`;

/** 先做实体转义再做结构拼接：标题、作者、简介都是网页文本，不能直接拼进 HTML。 */
export function escapeSnapshotHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/** 只接受 http(s)；`javascript:` / `data:` / `blob:` 一律不写进快照。 */
export function safeSnapshotUrl(raw: string | null | undefined, base: string): string | null {
  const value = (raw ?? '').trim();
  if (!value) return null;
  try {
    const url = new URL(value, base);
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

/** 图片懒加载属性，按优先级从真实地址排到占位地址。 */
const IMAGE_SOURCE_ATTRS: readonly string[] = ['src', ...LAZY_IMAGE_ATTRS];

/**
 * 依次尝试 src 与常见懒加载属性，取第一个可用的 http(s) 地址。
 * 站点常把 `src` 写成 1×1 `data:` 占位图，不能让它短路掉真正的 `data-src`。
 */
export function firstSnapshotImageUrl(
  get: (attr: string) => string | null | undefined,
  base: string,
): string | null {
  for (const attr of IMAGE_SOURCE_ATTRS) {
    const raw = (get(attr) ?? '').trim();
    if (!raw || /^(data|blob):/i.test(raw)) continue;
    const resolved = safeSnapshotUrl(raw, base);
    if (resolved) return resolved;
  }
  return null;
}

/**
 * 把节点里的图片改成绝对地址并升级：
 * - 优先 `src`，占位 `data:` 时回退 `data-src` 一类的懒加载属性；
 * - 去掉 `srcset/sizes/loading` 与懒加载属性，离线不再触发换图；
 * - 返回收集到的绝对地址（文档顺序、去重前）。
 */
export function absolutizeSnapshotImages(
  root: ParentNode,
  base: string,
  upgrade: (url: string) => string,
): string[] {
  const out: string[] = [];
  for (const img of Array.from(root.querySelectorAll('img'))) {
    const resolved = firstSnapshotImageUrl((attr) => img.getAttribute(attr), base);
    img.removeAttribute('srcset');
    img.removeAttribute('sizes');
    img.removeAttribute('loading');
    for (const attr of LAZY_IMAGE_ATTRS) {
      img.removeAttribute(attr);
    }
    if (!resolved) {
      // 没有可下载的真实地址时，内联 data:image 仍可离线显示，保留它；其余占位图删掉。
      const placeholder = (img.getAttribute('src') ?? '').trim();
      if (/^data:image\//i.test(placeholder)) img.setAttribute('src', placeholder);
      else img.removeAttribute('src');
      continue;
    }
    const upgraded = upgrade(resolved);
    img.setAttribute('src', upgraded);
    if (!img.getAttribute('alt')) img.setAttribute('alt', '');
    out.push(upgraded);
  }
  return out;
}

/** 正文里的相对链接统一改成绝对地址；`#` 锚点保留，危险协议直接去掉 href。 */
export function absolutizeSnapshotLinks(root: ParentNode, base: string): void {
  for (const anchor of Array.from(root.querySelectorAll('a[href]'))) {
    const raw = (anchor.getAttribute('href') ?? '').trim();
    if (!raw || raw.startsWith('#')) continue;
    const href = safeSnapshotUrl(raw, base);
    if (href) anchor.setAttribute('href', href);
    else anchor.removeAttribute('href');
  }
}

/** 从播放器/视频元素里找一张可用封面：优先真实封面图，其次 `<video poster>`。 */
export function posterFromMedia(
  root: Element,
  base: string,
  upgrade: (url: string) => string,
): string | null {
  const selfTag = root.tagName.toLowerCase();
  if (selfTag === 'video') {
    const ownPoster = safeSnapshotUrl(root.getAttribute('poster'), base);
    if (ownPoster) return upgrade(ownPoster);
    const own = firstSnapshotImageUrl((attr) => root.getAttribute(attr), base);
    if (own) return upgrade(own);
  }
  if (selfTag === 'img') {
    const own = firstSnapshotImageUrl((attr) => root.getAttribute(attr), base);
    if (own) return upgrade(own);
  }
  const images = Array.from(root.querySelectorAll('img'))
    .map((img) => firstSnapshotImageUrl((attr) => img.getAttribute(attr), base))
    .filter((url): url is string => Boolean(url));
  // 视频缩略图优先：X 的播放器里常先放一张模糊背景图，直接取第一张会拿到糊图。
  const thumb = images.find((url) => /(?:amplify|ext_tw)_video_thumb|hdslb\.com\/bfs\/(?:archive|bangumi)/i.test(url));
  if (thumb) return upgrade(thumb);
  if (images[0]) return upgrade(images[0]);
  for (const video of Array.from(root.querySelectorAll('video'))) {
    const resolved =
      safeSnapshotUrl(video.getAttribute('poster'), base) ??
      firstSnapshotImageUrl((attr) => video.getAttribute(attr), base);
    if (resolved) return upgrade(resolved);
  }
  return null;
}

/** 播放器占位：封面图 + 一句「原视频请打开原链接查看」，绝不保留黑块。 */
export function videoPosterFigure(
  poster: string | null,
  options: { caption: string; href?: string | null; className?: string },
): string {
  const caption = escapeSnapshotHtml(options.caption);
  const href = /^https?:\/\//i.test(options.href ?? '') ? (options.href as string) : null;
  const note = href
    ? `<figcaption>${caption} · <a href="${escapeSnapshotHtml(href)}">${escapeSnapshotHtml(t('打开原链接'))}</a></figcaption>`
    : `<figcaption>${caption}</figcaption>`;
  const image = poster
    ? `<img src="${escapeSnapshotHtml(poster)}" alt="${escapeSnapshotHtml(t('视频封面'))}" loading="eager">`
    : '';
  return `<figure class="${escapeSnapshotHtml(
    options.className ?? 'fullfold-video-poster',
  )}" data-fullfold-video="1">${image}${note}</figure>`;
}

/** 只保留最外层元素：videoPlayer 包 videoComponent 包 video 时只替换一次。 */
function topmostElements(elements: Element[]): Element[] {
  return elements.filter((el) => !elements.some((other) => other !== el && other.contains(el)));
}

/**
 * 播放器壳层常靠 `padding-bottom` / `aspect-ratio` 撑高；播放器换成封面卡（或被移除）后
 * 这些内联样式会留下一条空白，必须按「只含播放器/封面卡的空壳」逐层清掉。
 */
function clearPlayerShellSpacing(start: Element | null, root: ParentNode): void {
  let node: Element | null = start;
  for (let depth = 0; depth < 5 && node; depth += 1) {
    if (node === root || node === root.parentNode) break;
    const tag = node.tagName.toLowerCase();
    if (tag === 'body' || tag === 'html' || tag === 'main' || tag === 'article') break;
    const style = node.getAttribute('style') ?? '';
    if (!/padding-(?:bottom|top)|aspect-ratio/i.test(style)) break;
    const probe = node.cloneNode(true) as Element;
    for (const el of Array.from(
      probe.querySelectorAll('figure[data-fullfold-video], video, [data-testid="videoPlayer"], [data-testid="videoComponent"]'),
    )) {
      el.remove();
    }
    if ((probe.textContent ?? '').trim() !== '' || probe.querySelector('img, a')) break;
    const next = style
      .replace(/(?:^|;)\s*(?:padding-bottom|padding-top|aspect-ratio)\s*:[^;]*/gi, '')
      .replace(/;;+/g, ';')
      .trim();
    if (next) node.setAttribute('style', next);
    else node.removeAttribute('style');
    node = node.parentElement;
  }
}

/** 媒体播放器默认选择器（X 的 videoPlayer / videoComponent 与通用 video）。 */
const SNAPSHOT_PLAYER_SELECTORS = [
  'video',
  '[data-testid="videoPlayer"]',
  '[data-testid="videoComponent"]',
];

/**
 * 把快照里的播放器容器统一换成高清封面卡：
 * - 封面优先容器内的视频缩略图 / `<video poster>`，拿不到时保留提示卡（不删成空白）；
 * - 替换后清掉播放器壳层残留的撑高留白；
 * - 返回替换数量，便于单测断言。
 */
export function replaceSnapshotVideoPlayers(
  root: ParentNode,
  base: string,
  upgrade: (url: string) => string,
  options: { caption: string; href?: string | null; extraSelectors?: string[]; limit?: number },
): number {
  const selectors = [...SNAPSHOT_PLAYER_SELECTORS, ...(options.extraSelectors ?? [])];
  const candidates: Element[] = [];
  for (const selector of selectors) {
    try {
      candidates.push(...Array.from(root.querySelectorAll(selector)));
    } catch {
      // 单个选择器写错不影响其它选择器。
    }
  }
  let replaced = 0;
  for (const player of topmostElements(candidates)) {
    // 单视频平台（微博）只保留一张封面卡，其余播放器壳直接移除，绝不重复占位。
    if (options.limit !== undefined && replaced >= options.limit) {
      const parent = player.parentElement;
      player.remove();
      clearPlayerShellSpacing(parent, root);
      continue;
    }
    const poster = posterFromMedia(player, base, upgrade);
    const doc = player.ownerDocument;
    const holder = doc.createElement('div');
    holder.innerHTML = videoPosterFigure(poster, { caption: options.caption, href: options.href });
    const figure = holder.firstElementChild;
    if (!figure) continue;
    const parent = player.parentElement;
    player.replaceWith(figure);
    clearPlayerShellSpacing(figure.parentElement ?? parent, root);
    replaced += 1;
  }
  return replaced;
}

/**
 * 主栏外壳：标题 / 作者 / 时间 / 原链接 + 正文插槽 + 版权脚注。
 * 外壳只负责结构，排版交给原页 CSS 与兜底样式。
 */
export function buildSnapshotShell(input: {
  site: string;
  title: string;
  author?: string | null;
  publishedAt?: string | null;
  sourceUrl: string;
  bodyHtml: string;
  footNote: string;
  /** 正文自带标题/作者（如小红书笔记主体）时只保留站点与来源行，避免重复。 */
  minimal?: boolean;
}): string {
  const source = safeSnapshotUrl(input.sourceUrl, 'https://example.invalid');
  const sourceLine = source
    ? `<p class="fullfold-snapshot__meta"><a href="${escapeSnapshotHtml(source)}">${escapeSnapshotHtml(t('在原站打开'))}</a></p>`
    : '';
  if (input.minimal) {
    return [
      `<div class="fullfold-snapshot" data-fullfold-snapshot-shell="1">`,
      `<header class="fullfold-snapshot__header">`,
      `<p class="fullfold-snapshot__site">${tf('{0} · 离线网页快照', escapeSnapshotHtml(input.site))}</p>`,
      sourceLine,
      `</header>`,
      `<main class="fullfold-snapshot__body">${input.bodyHtml}</main>`,
      `<footer class="fullfold-snapshot__footer">${escapeSnapshotHtml(input.footNote)}</footer>`,
      `</div>`,
    ]
      .filter(Boolean)
      .join('');
  }
  const metaParts = [input.author, input.publishedAt]
    .map((value) => (value ?? '').trim())
    .filter(Boolean)
    .map(escapeSnapshotHtml);
  const meta = metaParts.length > 0 ? `<p class="fullfold-snapshot__meta">${metaParts.join(' · ')}</p>` : '';
  return [
    `<div class="fullfold-snapshot" data-fullfold-snapshot-shell="1">`,
    `<header class="fullfold-snapshot__header">`,
    `<p class="fullfold-snapshot__site">${tf('{0} · 离线网页快照', escapeSnapshotHtml(input.site))}</p>`,
    `<h1 class="fullfold-snapshot__title">${escapeSnapshotHtml(input.title)}</h1>`,
    meta,
    sourceLine,
    `</header>`,
    `<main class="fullfold-snapshot__body">${input.bodyHtml}</main>`,
    `<footer class="fullfold-snapshot__footer">${escapeSnapshotHtml(input.footNote)}</footer>`,
    `</div>`,
  ]
    .filter(Boolean)
    .join('');
}

/**
 * 按选择器批量剔除噪音节点；返回实际删掉的节点数（便于测试断言「导航/评论确实没了」）。
 * 选择器用数组而不是逗号串，某个选择器写错也不会拖垮整批删除。
 */
export function removeSnapshotNodes(root: ParentNode, selectors: string[]): number {
  let removed = 0;
  for (const selector of selectors) {
    let nodes: Element[];
    try {
      nodes = Array.from(root.querySelectorAll(selector));
    } catch {
      continue;
    }
    for (const node of nodes) {
      node.remove();
      removed += 1;
    }
  }
  return removed;
}

/**
 * 把站点快照挂到文章上，并把快照图片并入下载清单。
 * 正文/主帖配图排在前面，先占满 500 张文章图片名额，头像等辅助图排后面；
 * 纯样式表背景图单独记入 `snapshotBackgroundImages`，失败不算正文缺图。
 */
export function attachSiteSnapshot(
  article: ExtractedArticle,
  snapshot: SnapshotDocument | null | undefined,
): ExtractedArticle {
  if (!snapshot || !snapshot.html || !snapshot.html.trim()) return article;
  article.snapshotHtml = enhanceSnapshotHtml(snapshot.html, article.markdown, {
    includeMeta: false,
    existingTagSelector: '.note-tags',
  });
  const backgroundSet = new Set(snapshot.backgroundImages ?? []);
  const merged: string[] = [];
  const mergedBackground: string[] = [];
  const push = (url: string, into: string[]): void => {
    if (url && !merged.includes(url) && !mergedBackground.includes(url)) into.push(url);
  };
  for (const url of article.inlineImages) push(url, merged);
  for (const url of snapshot.images) {
    if (backgroundSet.has(url)) {
      push(url, mergedBackground);
      continue;
    }
    push(url, merged);
  }
  for (const url of snapshot.backgroundImages ?? []) push(url, mergedBackground);
  article.inlineImages = merged;
  article.snapshotBackgroundImages = mergedBackground;
  return article;
}
