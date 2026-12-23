/**
 * 哔哩哔哩离线网页快照（专栏 / 图文动态）。
 *
 * 保留原页 CSSOM 与正文主容器，剔除顶栏导航、侧栏推荐、评论区、
 * 登录弹窗与浮层；配图来自原页 `<img>`（懒加载属性会还原成绝对地址）。
 * 正文里内嵌的视频没有可离线播放的源，换成封面卡，绝不留黑块。
 */

import { t } from '../i18n';
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import {
  absolutizeSnapshotLinks,
  removeSnapshotNodes,
  replaceSnapshotVideoPlayers,
} from './socialSnapshot';

/** 全站噪音：顶栏、侧栏、推荐、评论、登录、悬浮层、页脚。 */
export const BILI_SNAPSHOT_NOISE = [
  // 现网顶栏外壳：新布局用 <header id="bili-header-container"> 包住 .bili-header，
  // 只删内层会留下 64px 空白占位，必须连外壳一起删。
  '#bili-header-container',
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
  // 话题改由文末微胶囊统一呈现，避免原页话题块与注入胶囊重复。
  '.opus-module-topic',
  '.bili-dyn-item__footer',
  '.side-toolbar',
  '.bili-opus-view__right',
  '.unlogin-popover',
  // 专栏浮动目录：正文兄弟节点，position:fixed 会盖住内容；阅读辅助不是正文，直接删。
  '.opus-toc',
  '.opus-toc--expanded',
  '.opus-toc__panel',
  '.opus-toc__entry',
  // 隐藏分享浮层/分享图与页面共用视频封面：留着会把同一张封面重复下载进正文。
  '#wxwork-share-pic',
  '.video-share-popover',
  '.video-share-dropdown',
  '.video-capture',
  '.video-capture-img',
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

/** 专栏 / 动态 / 视频页里内嵌的视频换成封面卡（播放器壳的撑高留白一并清掉）。 */
function replaceEmbeddedBiliVideos(clone: Document, base: string): void {
  replaceSnapshotVideoPlayers(clone, base, (url) => url, {
    caption: t('内嵌视频为在线播放，请打开原链接查看'),
    href: base,
    extraSelectors: [
      '#bilibili-player',
      '.bpx-player-container',
      '.bilibili-player',
      '.bpx-player-video-area',
    ],
  });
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

/**
 * 生成 B 站专栏 / 图文动态快照：整页净化，保留正文主容器与原页样式。
 */
export function buildBiliSnapshotDocument(doc: Document, pageUrl: string): SnapshotDocument | null {
  return buildSnapshotDocument(doc, pageUrl, {
    fallbackCss: BILI_ARTICLE_FALLBACK_CSS,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
    sanitize: (clone, base) => sanitizeBiliSnapshot(clone, base),
  });
}
