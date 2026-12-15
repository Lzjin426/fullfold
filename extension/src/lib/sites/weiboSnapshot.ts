/**
 * 微博离线网页快照：只重组单条主帖（文字 + 图集），评论区、转发区与推荐流整段剔除。
 * 视频帖的视频位置直接留空，与 X 的决策一致：不留封面、播放器或提示。
 */

import { t, tf } from '../i18n';
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { WeiboPost } from './weibo';
import { upgradeWeiboImageUrl, weiboImageUrl } from './weibo';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotLinks,
  buildSnapshotShell,
  escapeSnapshotHtml,
  removeSnapshotNodes,
  replaceSnapshotVideoPlayers,
} from './socialSnapshot';

const WEIBO_SNAPSHOT_NOISE = [
  '.m-comment',
  '.card-comment',
  '[class*="comment"]',
  '.m-detail-ft',
  '[class*="toolbar"]',
  '[class*="feed_action"]',
  '.woo-like',
  '[class*="recommend"]',
  '[class*="ad-"]',
  '.m-ad',
  '.follow-btn',
  '[class*="followBtn"]',
  'noscript',
];

/** 视频播放器容器：统一换成高清封面卡，不删成空白。 */
const WEIBO_PLAYER_SELECTORS = [
  '[class*="m-video"]',
  '[class*="videoPlayer"]',
  '[class*="video-container"]',
  '[class*="wbpro-video"]',
  '[class*="player-container"]',
];

const WEIBO_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot .weibo-text{font-size:17px;line-height:1.75;white-space:pre-wrap}
.fullfold-snapshot .m-img-box,
.fullfold-snapshot .media-main,
.fullfold-snapshot [class*="picture"]{display:block;margin:12px 0}
.fullfold-snapshot .m-img-box img,
.fullfold-snapshot .media-main img,
.fullfold-snapshot [class*="picture"] img{display:block;width:100%;max-width:100%;height:auto;border-radius:12px;margin:8px 0}
.fullfold-snapshot .fullfold-weibo-gallery{display:flex;flex-direction:column;gap:10px;margin:12px 0}
.fullfold-snapshot .fullfold-weibo-gallery img{display:block;width:100%;border-radius:12px}
.fullfold-snapshot .time,
.fullfold-snapshot [class*="time_"]{font-size:13px;color:var(--ff-muted)}
`;

function galleryHtml(images: string[]): string {
  const figures = images
    .map(
      (url, index) =>
        `<img src="${escapeSnapshotHtml(url)}" alt="${escapeSnapshotHtml(tf('图片 {0} / {1}', index + 1, images.length))}" loading="eager">`,
    )
    .join('');
  return `<div class="fullfold-weibo-gallery" data-fullfold-gallery="1">${figures}</div>`;
}

/** 生成微博离线快照。`post.scope` 缺失时用文字 + 图集合成。 */
export function buildWeiboSnapshotDocument(
  doc: Document,
  pageUrl: string,
  post: WeiboPost,
): SnapshotDocument | null {
  if (!post.text && post.images.length === 0 && post.videos.length === 0) return null;
  const base = doc.baseURI || pageUrl;
  let bodyInner = '';

  if (post.scope) {
    const clone = post.scope.cloneNode(true) as Element;
    removeSnapshotNodes(clone, WEIBO_SNAPSHOT_NOISE);
    // 视频播放器换高清封面卡（封面取容器内大图或 <video poster>），并清掉撑高留白。
    replaceSnapshotVideoPlayers(clone, base, upgradeWeiboImageUrl, {
      caption: t('原微博视频（可在纯净阅读中下载播放）'),
      href: pageUrl,
      extraSelectors: WEIBO_PLAYER_SELECTORS,
      // 一条微博最多一个视频：播放器 + 裸 <video> 只留一张封面卡。
      limit: 1,
    });
    // 图集逐张换成 orj 原图；页面自带的懒加载壳属性一并去掉。
    for (const img of Array.from(clone.querySelectorAll('img'))) {
      // 视频封面卡里的封面图已按高清地址写好，绝不能再走图集清洗（weibocdn 封面会被误删）。
      if (img.closest('figure[data-fullfold-video]')) continue;
      const url = weiboImageUrl(img, base);
      if (!url) {
        img.remove();
        continue;
      }
      img.setAttribute('src', url);
      for (const attr of ['srcset', 'sizes', 'loading', 'data-src', 'data-original']) {
        img.removeAttribute(attr);
      }
      if (!img.getAttribute('alt')) img.setAttribute('alt', '');
    }
    // 图集被虚拟滚动/懒加载漏掉的图，用解析结果兜底补齐。
    if (post.images.length > 0) {
      const missing = post.images.filter(
        (url) => !Array.from(clone.querySelectorAll('img')).some((img) => img.getAttribute('src') === url),
      );
      if (missing.length > 0) {
        clone.insertAdjacentHTML(
          'beforeend',
          `<div class="fullfold-weibo-gallery" data-fullfold-gallery="1">${missing
            .map(
              (url, index) =>
                `<img src="${escapeSnapshotHtml(upgradeWeiboImageUrl(url))}" alt="${escapeSnapshotHtml(tf('图片 {0} / {1}', index + 1, missing.length))}" loading="eager">`,
            )
            .join('')}</div>`,
        );
      }
    }
    if (!clone.querySelector('.weibo-text, [class*="detail_wbtext"], .WB_text') && post.text) {
      clone.insertAdjacentHTML(
        'afterbegin',
        `<div class="weibo-text">${escapeSnapshotHtml(post.text).replace(/\n/g, '<br>')}</div>`,
      );
    }
    absolutizeSnapshotLinks(clone, base);
    bodyInner = clone.outerHTML;
  }

  if (!bodyInner.trim()) {
    const textHtml = post.text
      ? `<div class="weibo-text">${escapeSnapshotHtml(post.text).replace(/\n/g, '<br>')}</div>`
      : '';
    bodyInner = `<div class="card9">${textHtml}${galleryHtml(post.images)}</div>`;
  }

  const bodyHtml = buildSnapshotShell({
    site: t('微博'),
    title: post.text.slice(0, 40) || t('微博'),
    author: post.author,
    publishedAt: post.publishedAt,
    sourceUrl: pageUrl,
    bodyHtml: bodyInner,
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
    minimal: true,
  });

  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: post.text.slice(0, 40) || t('微博'),
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${WEIBO_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
