/**
 * 小红书（xiaohongshu.com）离线网页快照。
 *
 * 小红书笔记是弹层结构：真正的内容在 `.note-container` 里，外层是推荐流、侧边导航和
 * 登录弹窗。这个地方只取笔记主体，剔除弹层外的所有噪音；轮播在离线无脚本时只会
 * 停在第 1 张，所以用主世界 `__INITIAL_STATE__`（或 DOM）里已提取的完整高清图列表
 * 把图片区改写成竖排全图，配齐标题、正文、话题与作者。
 *
 * 视频笔记的视频位置直接留空：不留播放器、封面占位与提示，只保留文案与话题。
 */

import { t, tf } from '../i18n';
import { ALL_HOSTS } from '../inlineHost';
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { XhsNote } from './xiaohongshu';
import { upgradeXiaohongshuImageUrl } from './xiaohongshu';
import { cleanXhsUrl, scrubXhsUrlAttributes } from './xhsUrl';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotLinks,
  buildSnapshotShell,
  escapeSnapshotHtml,
  removeSnapshotNodes,
  replaceSnapshotVideoPlayers,
  videoPosterFigure,
} from './socialSnapshot';

/** 笔记主体之外的噪音：登录弹窗、侧栏、推荐流、评论、底部互动条。 */
export const XHS_SNAPSHOT_NOISE = [
  '.login-container',
  '.login-modal',
  '.login-popup',
  '#loginModal',
  '.reds-mask',
  '.side-bar',
  '.sidebar',
  '.header-container',
  '.top-bar',
  '.feeds-container',
  '.recommend-container',
  '.recommend-list',
  '.note-recommend',
  '#note-comments',
  '.comments-container',
  '.comment-item',
  '.comment-list',
  '.note-comments',
  '.interact-container',
  '.engage-bar',
  '.like-wrapper',
  '.collect-wrapper',
  '.chat-wrapper',
  '.share-wrapper',
  '#noteContainer .bottom-container .buttons',
  '.ad-container',
  '.advertise',
  '.swiper-slide-duplicate',
  ALL_HOSTS,
];

/** 视频笔记的播放器容器：不直接删，统一换成高清视频封面卡，避免视频位置留白。 */
const XHS_PLAYER_SELECTORS = [
  '.player-container',
  '.video-player',
  '.xg-video-container',
];

/** 轮播容器：优先整个媒体区替换，找不到时退回 swiper 本体。 */
const XHS_CAROUSEL_SELECTORS = [
  '.media-container',
  '.swiper-container',
  '.swiper',
  '.note-slider',
  '.note-slide',
];

function firstCarousel(root: ParentNode): Element | null {
  for (const selector of XHS_CAROUSEL_SELECTORS) {
    const found = root.querySelector(selector);
    if (found) return found;
  }
  return null;
}

function galleryHtml(images: string[]): string {
  const figures = images
    .map(
      (url, index) =>
        `<img src="${escapeSnapshotHtml(url)}" alt="${escapeSnapshotHtml(tf('图片 {0} / {1}', index + 1, images.length))}" loading="eager">`,
    )
    .join('');
  return `<div class="media-container fullfold-xhs-gallery" data-fullfold-gallery="1">${figures}</div>`;
}

/** 标题 / 正文 / 作者 / 话题：笔记主体里缺哪块就补哪块，绝不丢内容。 */
function noteTextHtml(note: XhsNote): string {
  const title = note.title
    ? `<h1 id="detail-title" class="title">${escapeSnapshotHtml(note.title)}</h1>`
    : '';
  const author = note.author
    ? `<div class="author-wrapper"><span class="username">${escapeSnapshotHtml(note.author)}</span></div>`
    : '';
  const desc = note.desc
    ? `<div id="detail-desc"><span class="note-text">${escapeSnapshotHtml(note.desc).replace(
        /\n/g,
        '<br>',
      )}</span></div>`
    : '';
  const tags = note.tags.length
    ? `<div class="note-tags">${note.tags
        .map((tag) => `<a class="tag" href="#">#${escapeSnapshotHtml(tag)}</a>`)
        .join(' ')}</div>`
    : '';
  return `${title}${author}${desc}${tags}`;
}

/** 标题 / 作者 / 正文 / 话题缺哪块补哪块：站点改版把某块搬到容器外时也不丢内容。 */
function ensureNoteText(clone: Element, note: XhsNote): void {
  const hasTitle = Boolean(clone.querySelector('#detail-title, .title'));
  if (!hasTitle && note.title) {
    clone.insertAdjacentHTML(
      'afterbegin',
      `<h1 id="detail-title" class="title">${escapeSnapshotHtml(note.title)}</h1>`,
    );
  }
  const hasAuthor = Boolean(clone.querySelector('.username, .author-wrapper, .author-name'));
  if (!hasAuthor && note.author) {
    const anchor = clone.querySelector('#detail-title, .title') ?? clone.firstElementChild;
    const html = `<div class="author-wrapper"><span class="username">${escapeSnapshotHtml(
      note.author,
    )}</span></div>`;
    if (anchor) anchor.insertAdjacentHTML('afterend', html);
    else clone.insertAdjacentHTML('afterbegin', html);
  }
  const hasDesc = Boolean(clone.querySelector('#detail-desc, .note-text, .desc'));
  if (!hasDesc && note.desc) {
    const html = `<div id="detail-desc"><span class="note-text">${escapeSnapshotHtml(
      note.desc,
    ).replace(/\n/g, '<br>')}</span></div>`;
    const gallery = clone.querySelector('[data-fullfold-gallery="1"]');
    if (gallery) gallery.insertAdjacentHTML('afterend', html);
    else clone.insertAdjacentHTML('beforeend', html);
  }
  const hasTags = Boolean(clone.querySelector('.tag'));
  if (!hasTags && note.tags.length > 0) {
    clone.insertAdjacentHTML(
      'beforeend',
      `<div class="note-tags">${note.tags
        .map((tag) => `<a class="tag" href="#">#${escapeSnapshotHtml(tag)}</a>`)
        .join(' ')}</div>`,
    );
  }
}

const XHS_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot .note-container{max-width:100%;margin:0 auto;padding:0}
.fullfold-snapshot #detail-title{font-size:21px;line-height:1.4;font-weight:700;margin:0 0 10px}
.fullfold-snapshot #detail-desc{font-size:16px;line-height:1.75;margin:12px 0}
.fullfold-snapshot .author-wrapper{display:flex;align-items:center;gap:10px;margin:14px 0}
.fullfold-snapshot .author-wrapper img{width:40px;height:40px;border-radius:50%}
.fullfold-snapshot .username{font-weight:600}
.fullfold-snapshot .note-tags{display:flex;flex-wrap:wrap;gap:8px;margin:12px 0 0}
.fullfold-snapshot .note-tags .tag{display:inline-block;padding:4px 10px;border:1px solid var(--ff-border);border-radius:999px;font-size:13px;text-decoration:none}
.fullfold-snapshot .fullfold-xhs-gallery{margin:0 0 16px}
`;

/**
 * 生成小红书笔记快照。
 *
 * `note.images` 必须来自主世界状态或已排序的 DOM（`parseXhsNote` 已去重升级），
 * 这里只负责把它们竖排展开，不再二次猜测顺序。
 */
export function buildXhsSnapshotDocument(
  doc: Document,
  pageUrl: string,
  note: XhsNote,
): SnapshotDocument | null {
  if (!note.title && !note.desc && note.images.length === 0 && !note.video) return null;
  // 快照里的来源链接、作者主页等一律去掉 xsec_token 等分享令牌。
  const cleanUrl = cleanXhsUrl(pageUrl);
  // 详情页的笔记主体优先；列表页的 .note-container 卡片绝不能拿来冒充当前笔记。
  const scope =
    doc.querySelector(
      '.note-detail-mask .note-container, #noteContainer .note-container, .note-detail .note-container',
    ) ??
    doc.querySelector('#noteContainer') ??
    doc.querySelector('.note-container, .note-detail, .note-detail-mask');
  let bodyInner = '';
  const images = note.images.slice();

  if (scope) {
    const clone = scope.cloneNode(true) as Element;
    removeSnapshotNodes(clone, XHS_SNAPSHOT_NOISE);
    // 作者头像（常为 120×120 webp）不是笔记正文配图：快照保留作者名，不保留该噪音图。
    for (const avatar of Array.from(
      clone.querySelectorAll(
        'img.avatar-item, .author-wrapper img, .avatar img, .avatar-container img, .avatar-click img',
      ),
    )) {
      avatar.remove();
    }
    // 视频笔记：先把播放器换成高清封面卡（含壳层撑高清理），再决定轮播区去留。
    if (note.video) {
      replaceSnapshotVideoPlayers(clone, cleanUrl, upgradeXiaohongshuImageUrl, {
        caption: t('视频笔记为在线播放，请打开原链接查看'),
        href: cleanUrl,
        extraSelectors: XHS_PLAYER_SELECTORS,
      });
    }
    const carousel = firstCarousel(clone);
    const gallery = images.length > 0 ? galleryHtml(images) : '';
    const videoFigure = note.video
      ? videoPosterFigure(note.video.poster, { caption: t('视频笔记为在线播放，请打开原链接查看'), href: cleanUrl })
      : '';
    if (carousel) {
      if (note.video) {
        // 视频笔记的轮播区整段换成高清封面卡：封面帧绝不冒充普通轮播图。
        carousel.outerHTML = videoFigure;
      } else if (gallery) {
        carousel.outerHTML = gallery;
      } else {
        carousel.remove();
      }
    } else if (note.video) {
      if (!clone.querySelector('figure[data-fullfold-video]')) {
        const host = clone.querySelector('#detail-title, #detail-desc, .author-wrapper') ?? clone;
        if (host === clone) host.insertAdjacentHTML('afterbegin', videoFigure);
        else host.insertAdjacentHTML('beforebegin', videoFigure);
      }
    } else if (gallery) {
      // 没有轮播容器（老版页面 / 已渲染成单图）时把全图插在正文之前。
      // 注意必须插在 host 之前而不是内部：塞进 .author-wrapper 会套用 40×40 圆头像样式，
      // 塞进 <h1> 会得到非法结构，整组大图都会被压坏。
      const host = clone.querySelector('#detail-title, #detail-desc, .author-wrapper') ?? clone;
      if (host === clone) host.insertAdjacentHTML('afterbegin', gallery);
      else host.insertAdjacentHTML('beforebegin', gallery);
    }
    // 视频笔记只保留一张封面卡：播放器壳与轮播帧可能各留下一张，统一去重。
    if (note.video) {
      const figures = Array.from(clone.querySelectorAll('figure[data-fullfold-video]'));
      for (const extra of figures.slice(1)) extra.remove();
    }
    // 站点原 DOM 可能给每个话题都写了同一个 id；id 只保留给 CSS 时用 class 就够。
    for (const tag of Array.from(clone.querySelectorAll('a#hash-tag'))) tag.removeAttribute('id');
    // 小红书会把点赞/收藏数留在 bottom-container；数字离线无意义，但日期要留。
    for (const counts of Array.from(clone.querySelectorAll('.count, .like-count, .collect-count'))) {
      counts.remove();
    }
    // 缺哪块补哪块，然后统一绝对化正文链接；不要拿活文档当临时容器。
    ensureNoteText(clone, note);
    absolutizeSnapshotLinks(clone, cleanUrl);
    scrubXhsUrlAttributes(clone);
    bodyInner = clone.outerHTML;
  }

  if (!bodyInner.trim()) {
    const videoBlock = note.video
      ? videoPosterFigure(note.video.poster, { caption: t('视频笔记为在线播放，请打开原链接查看'), href: cleanUrl })
      : '';
    bodyInner = `<div class="note-container">${noteTextHtml(note)}${videoBlock}${
      images.length > 0 ? galleryHtml(images) : ''
    }</div>`;
  }

  const bodyHtml = buildSnapshotShell({
    site: t('小红书'),
    title: note.title || t('小红书笔记'),
    author: note.author,
    publishedAt: note.publishedAt,
    sourceUrl: cleanUrl,
    bodyHtml: bodyInner,
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
    minimal: true,
  });

  return buildSnapshotDocument(doc, cleanUrl, {
    bodyHtml,
    documentTitle: note.title || t('小红书笔记'),
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${XHS_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
    // 整页克隆的 head/link/meta 也可能带分享 token，统一在快照净化阶段去敏。
    sanitize: (clone) => scrubXhsUrlAttributes(clone),
  });
}
