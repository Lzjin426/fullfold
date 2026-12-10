/**
 * X（x.com / twitter.com）离线网页快照。
 *
 * X 的时间线与详情页都是虚拟滚动：一条推文滚出视口就从 DOM 卸载，所以「整页克隆」
 * 永远只能拍到半屏。这里改为在 `collectXThreadLive` 滚动过程中，对每条同作者推文
 * 在被卸载前同步切片（保留原类名、图片升级成 orig），滚完后按 statusId 去重、按原序
 * 拼进居中主栏，再套上原页 CSSOM，产出完整不缺前半段的离线快照。
 *
 * 播放器是 blob/MSE 流，离线不可播，一律替换为封面帧 + 「原视频请打开原链接查看」。
 */

import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import { parseXTweet, upgradeXImageUrl, xTweetKey, type XPageKind, type XTweet } from '../x';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotImages,
  buildSnapshotShell,
  escapeSnapshotHtml,
  firstSnapshotImageUrl,
  posterFromMedia,
  removeSnapshotNodes,
  safeSnapshotUrl,
  videoPosterFigure,
} from './socialSnapshot';

/** 滚动过程中捕获的一条推文 DOM 切片。 */
export interface XTweetSlice {
  /** 与 `xTweetKey` 一致的去重键。 */
  key: string;
  statusId: string | null;
  html: string;
  /** 切片时正文长度，用来判断后一轮的「展开显示更多」是否值得覆盖。 */
  chars: number;
  /** 切片时的配图数量；正文长度不变但补出配图时也值得重新切片。 */
  images: number;
  /** 切片时是否带引用推；引用是后加载的，正文长度不变也要重新切片。 */
  quote: boolean;
}

export interface XSnapshotInput {
  kind: XPageKind;
  /** 按原序排列的推文切片 HTML（长文章页只放一条长文主栏）。 */
  slices: string[];
  title: string;
  author?: string | null;
  publishedAt?: string | null;
  sourceUrl: string;
  /** 长串截断提示，来自 `XMeta.notice`。 */
  notice?: string | null;
  truncated?: boolean;
}

const X_SLICE_SELECTORS = [
  // 「显示更多」链接本身：正文已经展开，再留一个跳转链接只会让人误点。
  '[data-testid="tweet-text-show-more-link"]',
  // 互动条：回复 / 转帖 / 喜欢 / 书签 / 分享 / 浏览量
  '[data-testid="reply"]',
  '[data-testid="retweet"]',
  '[data-testid="unretweet"]',
  '[data-testid="like"]',
  '[data-testid="unlike"]',
  '[data-testid="bookmark"]',
  '[data-testid="removeBookmark"]',
  '[data-testid="share"]',
  '[data-testid="analytics"]',
  'a[href$="/analytics"]',
  '[data-testid="caret"]',
  '[data-testid="userActions"]',
  '[data-testid="placementTracking"]',
  '[data-testid="socialContext"]',
  // 关注 / 订阅按钮：离线点了也没用。
  '[data-testid$="-follow"]',
  '[data-testid$="-unfollow"]',
  '[data-testid="subscribe"]',
  '[data-testid="premium-cta"]',
  // 音频播放条：离线放不出声，留着只会显示失效控件。
  '[data-testid="audioPlayer"]',
  '[data-testid="audioSpace"]',
];

/** 播放器容器：X 用 videoPlayer 包 videoComponent，取最外层替换一次即可。 */
const X_VIDEO_SELECTORS = '[data-testid="videoPlayer"], [data-testid="videoComponent"]';

/**
 * X 的头像（`profile_images`）与表情图是页面装饰，不是正文配图：
 * 一律从快照切片里剔除，避免进入 `inlineImages` 与下载清单。
 * 正文真实配图（`/media/`）、视频封面（`*_video_thumb`）与卡片图（`/card_img/`）不受影响。
 */
function dropNonContentImages(root: ParentNode): void {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    const src = `${img.getAttribute('src') ?? ''} ${img.getAttribute('data-src') ?? ''}`;
    if (/\/profile_images\//i.test(src) || /\/emoji\//i.test(src)) img.remove();
  }
}

function topmost(elements: Element[]): Element[] {
  return elements.filter((el) => !elements.some((other) => other !== el && other.contains(el)));
}

/** 子推文里的视频回跳应指向该推文自身，而不是长串首条。 */
function tweetStatusUrl(article: Element, tweet: XTweet, base: string): string {
  const time = article.querySelector('time[datetime]');
  const link = time?.closest('a[href*="/status/"]') ?? null;
  const fromDom = safeSnapshotUrl(link?.getAttribute('href'), base);
  if (fromDom) return fromDom;
  if (tweet.handle && tweet.id) return `https://x.com/${tweet.handle}/status/${tweet.id}`;
  return base;
}

/**
 * X 的配图容器同时用 `<img>` 和 `background-image` 指向同一张图。
 * 两处都升级成 orig，后面的清单去重才能只下载一份，不会把 200 张名额腰斩。
 */
function upgradeXBackgrounds(root: ParentNode, base: string): void {
  for (const el of Array.from(root.querySelectorAll('[style]'))) {
    const style = el.getAttribute('style') ?? '';
    if (!/background/i.test(style)) continue;
    const next = style.replace(/url\(\s*(['"]?)([^'")]+)\1\s*\)/gi, (match, _quote, raw: string) => {
      const resolved = safeSnapshotUrl(raw, base);
      if (!resolved) return match;
      return `url("${upgradeXImageUrl(resolved)}")`;
    });
    if (next !== style) el.setAttribute('style', next);
  }
}

/** 播放器替换成封面帧；没有封面就只留一句提示，绝不留黑块。 */
function replaceVideoPlayers(root: ParentNode, base: string, tweetUrl: string): void {
  const players = topmost(Array.from(root.querySelectorAll(X_VIDEO_SELECTORS)));
  for (const player of players) {
    const poster = posterFromMedia(player, base, upgradeXImageUrl);
    player.outerHTML = videoPosterFigure(poster, {
      caption: '原视频请打开原链接查看',
      href: tweetUrl,
    });
  }
  // GIF / 文章内嵌视频不走 videoPlayer 容器：把残余 <video> 也换成封面帧。
  for (const video of Array.from(root.querySelectorAll('video'))) {
    const poster =
      safeSnapshotUrl(video.getAttribute('poster'), base) ??
      firstSnapshotImageUrl((attr) => video.getAttribute(attr), base);
    const figure = videoPosterFigure(poster ? upgradeXImageUrl(poster) : null, {
      caption: '原视频请打开原链接查看',
      href: tweetUrl,
    });
    video.outerHTML = figure;
  }
}

/** 去掉互动条后剩下的空壳分组（没有文字也没有图）一并清掉。 */
function dropEmptyActionGroups(root: ParentNode): void {
  for (const group of Array.from(root.querySelectorAll('div[role="group"]'))) {
    if (group.querySelector('img, video, [data-testid="tweetPhoto"]')) continue;
    if ((group.textContent ?? '').trim()) continue;
    if (group.querySelector('a[href]')) continue;
    group.remove();
  }
}

/** 绝对化链接，保留指向原帖/原作者的跳转，丢掉 javascript: 之类的危险协议。 */
function absolutizeAnchors(root: ParentNode, base: string): void {
  for (const anchor of Array.from(root.querySelectorAll('a[href]'))) {
    const href = safeSnapshotUrl(anchor.getAttribute('href'), base);
    if (href) anchor.setAttribute('href', href);
    else anchor.removeAttribute('href');
  }
}

/**
 * 捕获一条推文的 DOM 切片。
 *
 * 返回 null 表示这条节点已经不可解析（例如被虚拟列表回收成空壳），调用方跳过即可。
 * 切片里保留作者行、正文、引用推、外链卡与配图，只删互动条和跳转按钮。
 */
export function captureXTweetSlice(article: Element, baseUrl: string): XTweetSlice | null {
  const tweet = parseXTweet(article, baseUrl);
  if (!tweet) return null;
  const clone = article.cloneNode(true) as Element;
  removeSnapshotNodes(clone, X_SLICE_SELECTORS);
  replaceVideoPlayers(clone, baseUrl, tweetStatusUrl(article, tweet, baseUrl));
  dropEmptyActionGroups(clone);
  dropNonContentImages(clone);
  upgradeXBackgrounds(clone, baseUrl);
  absolutizeSnapshotImages(clone, baseUrl, upgradeXImageUrl);
  absolutizeAnchors(clone, baseUrl);
  for (const node of Array.from(clone.querySelectorAll('script, iframe, object, embed'))) node.remove();
  return {
    key: xTweetKey(tweet),
    statusId: tweet.id,
    html: clone.outerHTML,
    chars: tweet.text.length,
    images: tweet.images.length,
    quote: tweet.quote !== null,
  };
}

/** 捕获 X 长文章主栏（`twitterArticleReadView`），保留标题、封面与正文插图。 */
export function captureXArticleSlice(doc: Document, baseUrl: string): string | null {
  const root = doc.querySelector(
    '[data-testid="twitterArticleReadView"], [data-testid="longformRichTextComponent"]',
  );
  if (!root) return null;
  // 优先整块读视图：标题、作者与封面都在里面；只有正文组件时退回正文本身。
  const scope =
    doc.querySelector('[data-testid="twitterArticleReadView"]') ??
    root.closest('article') ??
    root;
  const clone = scope.cloneNode(true) as Element;
  removeSnapshotNodes(clone, X_SLICE_SELECTORS);
  replaceVideoPlayers(clone, baseUrl, baseUrl);
  dropNonContentImages(clone);
  upgradeXBackgrounds(clone, baseUrl);
  absolutizeSnapshotImages(clone, baseUrl, upgradeXImageUrl);
  absolutizeAnchors(clone, baseUrl);
  for (const node of Array.from(clone.querySelectorAll('script, iframe, object, embed'))) node.remove();
  return clone.outerHTML;
}

/** 按推文顺序把切片对齐：缺切片的条目直接跳过，绝不补空壳。 */
export function orderXSnapshots(order: string[], slices: XTweetSlice[]): string[] {
  const byKey = new Map(slices.map((slice) => [slice.key, slice]));
  const out: string[] = [];
  const used = new Set<string>();
  for (const key of order) {
    const slice = byKey.get(key);
    if (!slice || used.has(key)) continue;
    used.add(key);
    out.push(slice.html);
  }
  // 一条 key 都没对上（作者锁定失败等极端情况）时宁可全留，也不要交出空快照；
  // 否则只按推文列表顺序输出，绝不把超出 30 条上限的游离切片塞回来。
  if (out.length === 0) {
    for (const slice of slices) {
      if (used.has(slice.key)) continue;
      used.add(slice.key);
      out.push(slice.html);
    }
  }
  return out;
}

const X_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot [data-testid="tweetText"],
.fullfold-snapshot [data-testid="tweetText"] *{color:inherit}
.fullfold-snapshot [data-testid="tweetText"]{font-size:17px;line-height:1.6;white-space:pre-wrap}
.fullfold-snapshot article[data-testid="tweet"]{margin:0;max-width:100%;background:transparent}
.fullfold-snapshot [data-testid="User-Name"]{font-size:15px}
.fullfold-snapshot [data-testid="card.wrapper"]{margin-top:12px;border:1px solid var(--ff-border);border-radius:12px;overflow:hidden}
.fullfold-snapshot [data-testid="tweetPhoto"] img{border-radius:12px}
.fullfold-snapshot .fullfold-snapshot__notice{margin:0 0 16px;padding:10px 12px;border:1px solid var(--ff-border);border-radius:10px;font-size:13px;color:var(--ff-muted)}
`;

/**
 * 把捕获的主栏切片组装成完整离线快照。
 *
 * 返回 null 表示没有可用的切片（调用方保留不含快照的纯净阅读结果）。
 */
export function buildXSnapshotDocument(
  doc: Document,
  pageUrl: string,
  input: XSnapshotInput,
): SnapshotDocument | null {
  const slices = input.slices.filter((html) => html && html.trim());
  if (slices.length === 0) return null;
  const notice = input.notice && input.notice.trim()
    ? `<p class="fullfold-snapshot__notice">${escapeSnapshotHtml(input.notice)}</p>`
    : '';
  const body = slices
    .map(
      (html, index) =>
        slices.length > 1
          ? `<section class="fullfold-snapshot__item" data-fullfold-tweet-index="${index + 1}">${html}</section>`
          : html,
    )
    .join('');
  // 长文章读视图自带大标题与作者行，外壳只留站点与来源，避免同一标题出现两次。
  const selfTitled = input.kind === 'article' && slices.some((html) => /twitter-article-title/.test(html));
  const bodyHtml = buildSnapshotShell({
    site: input.kind === 'article' ? 'X 长文章' : 'X',
    title: input.title || 'X 推文',
    author: input.author,
    publishedAt: input.publishedAt,
    sourceUrl: input.sourceUrl,
    bodyHtml: notice + body,
    footNote: '由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有',
    minimal: selfTitled,
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: input.title || 'X 推文',
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${X_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
