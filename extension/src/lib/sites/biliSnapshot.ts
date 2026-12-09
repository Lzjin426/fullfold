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
  buildSnapshotShell,
  escapeSnapshotHtml,
  removeSnapshotNodes,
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

/** 专栏 / 动态的就地净化，交给 `buildSnapshotDocument` 的 sanitize 钩子调用。 */
export function sanitizeBiliSnapshot(clone: Document): void {
  removeSnapshotNodes(clone, BILI_SNAPSHOT_NOISE);
  keepSingleDynamicItem(clone);
  // 顶栏被删后页面顶部常留一条空白占位，影响阅读。
  for (const spacer of Array.from(clone.querySelectorAll('.bili-header__spacer, .header-spacer'))) {
    spacer.remove();
  }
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
    parts.push(
      `<figure class="fullfold-video-poster" data-fullfold-video="1"><img class="fullfold-bili-cover" src="${escapeSnapshotHtml(
        meta.cover,
      )}" alt="视频封面" loading="eager"><figcaption>原视频为在线流媒体，离线快照保留高清封面与完整信息。</figcaption></figure>`,
    );
  } else {
    parts.push(
      `<p class="fullfold-snapshot__notice">原视频为在线流媒体，离线快照保留完整信息，播放请打开原链接。</p>`,
    );
  }
  const info: string[] = [];
  if (meta.author) info.push(`UP 主：${escapeSnapshotHtml(meta.author)}`);
  if (meta.duration) info.push(`时长 ${escapeSnapshotHtml(meta.duration)}`);
  if (meta.publishedAt) info.push(`发布于 ${escapeSnapshotHtml(meta.publishedAt)}`);
  if (info.length > 0) {
    parts.push(`<div class="video-info-container"><p class="video-info-meta">${info.join(' · ')}</p></div>`);
  }
  parts.push(
    `<p class="fullfold-snapshot__notice">MSE 播放器无法离线播放，已替换为封面。原视频：<a href="${escapeSnapshotHtml(
      canonical,
    )}">打开原链接</a></p>`,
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
      fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${BILI_SNAPSHOT_EXTRA_CSS}`,
      includeCssBackgrounds: false,
      includeLiveBackgrounds: false,
      sanitize: (clone) => sanitizeBiliSnapshot(clone),
    });
  }
  if (!meta || !meta.title) return null;
  const bodyHtml = buildSnapshotShell({
    site: kind === 'bangumi' ? '哔哩哔哩番剧' : '哔哩哔哩',
    title: meta.title,
    author: peopleLine(meta) || null,
    publishedAt: meta.publishedAt,
    sourceUrl: meta.canonicalUrl || pageUrl,
    bodyHtml: videoInfoBody(meta, pageUrl),
    footNote: '由 Fullfold 保存的离线网页快照 · 内容版权归原作者与 UP 主所有',
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${BILI_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
