/**
 * 哔哩哔哩离线网页快照。
 *
 * - 专栏 / 图文动态：保留原页 CSSOM 与正文主容器，剔除顶栏导航、侧栏推荐、评论区、
 *   登录弹窗与浮层；配图来自原页 `<img>`（懒加载属性会还原成绝对地址）。
 * - 视频 / 番剧：播放器是 MSE 流，离线只会留下黑块。这里直接重组成「封面 + 标题 /
 *   UP 主 / 发布时间 / 标签 / 简介 / 原链接」信息卡，沿用原站类名与视觉风格，
 *   右侧推荐、弹幕栏、评论、广告一概不进快照。
 */

import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { BiliMeta, BiliPageKind } from './bilibili';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotLinks,
  buildSnapshotShell,
  escapeSnapshotHtml,
  posterFromMedia,
  removeSnapshotNodes,
  videoPosterFigure,
} from './socialSnapshot';

/** 全站噪音：顶栏、侧栏、推荐、评论、登录、悬浮层、页脚。 */
export const BILI_SNAPSHOT_NOISE = [
  '#biliMainHeader',
  '.bili-header',
  '.international-header',
  '.mini-header',
  '#internationalHeader',
  '.bili-header__banner',
  '.header-banner__inner',
  '.m-navbar',
  '.nav-mask',
  '.bili-header__bar',
  '.header-channel',
  '.launch-app-btn',
  '.bili-app-guide',
  '.right-container',
  '.recommend-list',
  '.recommend-list-v1',
  '.rec-list',
  '#reco_list',
  '.bili-reco',
  '.bili-video-card',
  '.video-page-special-card',
  '.ad-report',
  '.ad-floor',
  '.ad-container',
  '.bili-dyn-sidebar',
  '.opus-module-right',
  '.fixed-danmaku',
  '.bili-danmaku',
  '#danmukuBox',
  '.danmaku-wrap',
  'bili-comments',
  '#comment',
  '#commentapp',
  '.comment-container',
  '.comment-wrapper',
  '.comment-list',
  '.reply-box',
  '.bb-comment',
  '.bili-comment-container',
  '.bili-dyn-comment',
  '.bili-login-card',
  '.login-panel',
  '.bili-mini-login',
  '.bili-login-dialog',
  '.login-scan',
  '.bili-footer',
  '.international-footer',
  '.bili-dyn-card-video__banner',
  '.float-nav',
  '.bili-guide',
  '.bili-dyn-up-list',
  '.bili-dyn-my-info',
  '.bili-dyn-topic-panel',
  '.bili-dyn-item__footer',
  '.side-toolbar',
  '.bili-opus-view__right',
  '.unlogin-popover',
  // 专栏浮动目录：正文兄弟节点，position:fixed 会盖住内容；阅读辅助不是正文，直接删。
  '.opus-toc',
  '.opus-toc--expanded',
  '.opus-toc__panel',
  '.opus-toc__entry',
];

/** 专栏 / 动态留一个正文主容器；其余动态条目（信息流）全部剔除。 */
function keepSingleDynamicItem(clone: Document): void {
  const items = Array.from(clone.querySelectorAll('.bili-dyn-list__item'));
  if (items.length <= 1) return;
  const keep =
    items.find((item) => item.querySelector('.bili-dyn-item__main, .bili-rich-text')) ?? items[0];
  for (const item of items) {
    if (item !== keep) item.remove();
  }
}

/** 专栏 / 动态里内嵌的视频同样没有可离线播放的源，换成封面或提示，绝不留黑块。 */
function replaceEmbeddedBiliVideos(clone: Document, base: string): void {
  for (const video of Array.from(clone.querySelectorAll('video'))) {
    const poster = posterFromMedia(video, base, (url) => url);
    video.outerHTML = videoPosterFigure(poster, {
      caption: '内嵌视频为在线播放，请打开原链接查看',
      href: base,
    });
  }
}

/**
 * UP 主头像、头像挂件与装饰图标不是正文配图：从快照里一并剔除，
 * 避免它们被当作正文图进入下载清单（`/bfs/face/` 是头像专用目录）。
 */
function removeAuthorDecorations(clone: Document): void {
  for (const img of Array.from(clone.querySelectorAll('img'))) {
    const raw = `${img.getAttribute('src') ?? ''} ${img.getAttribute('data-src') ?? ''}`;
    if (
      img.closest('.opus-module-author, .bili-avatar, .up-info, .avatar, .bili-dyn-item__avatar') ||
      /\/bfs\/face\//i.test(raw)
    ) {
      img.remove();
    }
  }
}

/** 专栏 / 动态的就地净化，交给 `buildSnapshotDocument` 的 sanitize 钩子调用。 */
export function sanitizeBiliSnapshot(clone: Document, base: string): void {
  removeSnapshotNodes(clone, BILI_SNAPSHOT_NOISE);
  keepSingleDynamicItem(clone);
  removeAuthorDecorations(clone);
  // 顶栏被删后页面顶部常留一条空白占位，影响阅读。
  for (const spacer of Array.from(clone.querySelectorAll('.bili-header__spacer, .header-spacer'))) {
    spacer.remove();
  }
  replaceEmbeddedBiliVideos(clone, base);
  absolutizeSnapshotLinks(clone, base);
}

function peopleLine(meta: BiliMeta): string {
  const people = [meta.author, ...meta.coAuthors.filter((name) => name !== meta.author)]
    .filter(Boolean)
    .join('、');
  return people;
}

function videoInfoBody(meta: BiliMeta, pageUrl: string): string {
  const canonical = meta.canonicalUrl || pageUrl;
  const parts: string[] = [];
  if (meta.cover) {
    // 封面只出现一次；说明文字统一放在下方 notice，避免同一件事说三遍。
    parts.push(
      `<figure class="fullfold-video-poster" data-fullfold-video="1"><img class="fullfold-bili-cover" src="${escapeSnapshotHtml(
        meta.cover,
      )}" alt="视频封面" loading="eager"></figure>`,
    );
  }
  const people = peopleLine(meta);
  const info: string[] = [];
  if (people) info.push(`UP 主：${escapeSnapshotHtml(people)}`);
  if (meta.duration) info.push(`时长 ${escapeSnapshotHtml(meta.duration)}`);
  if (meta.publishedAt) info.push(`发布于 ${escapeSnapshotHtml(meta.publishedAt)}`);
  if (info.length > 0) {
    parts.push(`<div class="video-info-container"><p class="video-info-meta">${info.join(' · ')}</p></div>`);
  }
  parts.push(
    `<p class="fullfold-snapshot__notice">${
      meta.cover
        ? 'MSE 播放器无法离线播放，已替换为高清封面。'
        : '原视频为在线流媒体，离线快照保留完整信息。'
    }原视频：<a href="${escapeSnapshotHtml(canonical)}">打开原链接</a></p>`,
  );
  const desc = meta.desc.trim();
  if (desc) {
    parts.push(
      `<section class="video-desc"><h2 class="video-desc-title">视频简介</h2><div class="basic-desc-info">${escapeSnapshotHtml(
        desc,
      ).replace(/\n/g, '<br>')}</div></section>`,
    );
  }
  if (meta.tags.length > 0) {
    parts.push(
      `<div class="video-tag-container">${meta.tags
        .map((tag) => `<span class="video-tag">#${escapeSnapshotHtml(tag)}</span>`)
        .join(' ')}</div>`,
    );
  }
  if (meta.pages.length > 0) {
    const base = canonical.split('?')[0];
    parts.push(
      `<section class="fullfold-snapshot__pages"><h2>分 P 目录</h2><ul>${meta.pages
        .map(
          (page) =>
            `<li><a href="${escapeSnapshotHtml(
              `${base}${page.page > 1 ? `?p=${page.page}` : ''}`,
            )}">P${page.page} · ${escapeSnapshotHtml(page.part || '分 P')}（${escapeSnapshotHtml(
              page.duration,
            )}）</a></li>`,
        )
        .join('')}</ul></section>`,
    );
  }
  if (meta.chapters.length > 0) {
    parts.push(
      `<section class="fullfold-snapshot__chapters"><h2>章节目录</h2><ul>${meta.chapters
        .map(
          (chapter) =>
            `<li><span class="chapter-time">${escapeSnapshotHtml(chapter.time)}</span> ${escapeSnapshotHtml(
              chapter.label,
            )}</li>`,
        )
        .join('')}</ul></section>`,
    );
  }
  return parts.join('');
}

/** 专栏 / 动态是浅色站点：兜底只给浅色基础排版，不跟着系统深色切 body，避免黑底黑字。 */
const BILI_ARTICLE_FALLBACK_CSS = `
html,body{margin:0;padding:0;overflow:auto;height:auto;position:static;width:auto}
body{background:#fff;color:#1f2328;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Hiragino Sans GB","Microsoft YaHei",sans-serif;font-size:16px;line-height:1.65}
img{max-width:100%;height:auto}
a{color:#0b65c2;text-decoration:underline;text-underline-offset:2px}
#read-article-holder, .article-content, .opus-module-content, .bili-dyn-item__main{max-width:100%;overflow-wrap:anywhere}
#read-article-holder img, .article-content img, .opus-module-content img, .bili-dyn-item__main img{max-width:100%;height:auto}
#read-article-holder a, .article-content a, .opus-module-content a, .bili-dyn-item__main a{overflow-wrap:anywhere}
`;

const BILI_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot .video-title{font-size:22px;line-height:1.4;margin:0 0 12px}
.fullfold-snapshot .video-info-container{margin:12px 0;color:var(--ff-muted);font-size:13px}
.fullfold-snapshot .video-desc{margin:20px 0}
.fullfold-snapshot .video-desc-title{font-size:16px;font-weight:700;margin:0 0 8px}
.fullfold-snapshot .basic-desc-info{font-size:15px;line-height:1.75;white-space:pre-wrap}
.fullfold-snapshot .video-tag-container{display:flex;flex-wrap:wrap;gap:8px;margin:12px 0}
.fullfold-snapshot .video-tag{padding:4px 10px;border:1px solid var(--ff-border);border-radius:999px;font-size:13px;color:var(--ff-muted)}
.fullfold-snapshot .fullfold-snapshot__pages ul,.fullfold-snapshot .fullfold-snapshot__chapters ul{margin:8px 0;padding-left:22px}
.fullfold-snapshot .fullfold-snapshot__pages h2,.fullfold-snapshot .fullfold-snapshot__chapters h2{font-size:16px;margin:24px 0 8px}
.fullfold-snapshot .chapter-time{display:inline-block;min-width:56px;color:var(--ff-muted);font-variant-numeric:tabular-nums}
.fullfold-snapshot .fullfold-bili-cover{display:block;width:100%;border-radius:12px}
`;

/**
 * 生成 B 站快照：专栏 / 动态走整页净化，视频 / 番剧走信息卡重组。
 */
export function buildBiliSnapshotDocument(
  doc: Document,
  pageUrl: string,
  kind: BiliPageKind,
  meta: BiliMeta | null,
): SnapshotDocument | null {
  if (kind === 'column' || kind === 'opus') {
    return buildSnapshotDocument(doc, pageUrl, {
      fallbackCss: BILI_ARTICLE_FALLBACK_CSS,
      includeCssBackgrounds: false,
      includeLiveBackgrounds: false,
      sanitize: (clone, base) => sanitizeBiliSnapshot(clone, base),
    });
  }
  if (!meta || !meta.title) return null;
  const bodyHtml = buildSnapshotShell({
    site: kind === 'bangumi' ? '哔哩哔哩番剧' : '哔哩哔哩',
    title: meta.title,
    // UP 主与时间放在正文信息区，外壳不再重复。
    author: null,
    publishedAt: null,
    sourceUrl: meta.canonicalUrl || pageUrl,
    bodyHtml: videoInfoBody(meta, pageUrl),
    footNote: '由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有',
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: meta.title,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${BILI_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
