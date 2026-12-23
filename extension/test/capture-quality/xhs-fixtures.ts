/**
 * 小红书剪藏质量最小样本（全部合成、去隐私化，不访问网络）。
 * DOM 结构与主世界状态均为最小字段，预期值集中导出供定向检查复用。
 */

const AUTHOR = 'Alice';
const PUBLISHED_MS = 1725600000000; // 2024-09-06
const PUBLISHED_DATE = '2024-09-06';

function escapeAttr(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

function escapeText(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

export interface XhsSlideSpec {
  index?: number;
  src?: string;
  duplicate?: boolean;
}

export interface XhsPageOptions {
  title?: string | null;
  desc?: string;
  author?: string;
  date?: string;
  tags?: string[];
  slides?: XhsSlideSpec[];
  isVideo?: boolean;
  videoPoster?: string;
  videoSrc?: string;
}

function slidesHtml(slides: XhsSlideSpec[]): string {
  return slides
    .map((slide) => {
      const classes = slide.duplicate ? 'swiper-slide swiper-slide-duplicate' : 'swiper-slide';
      const index = slide.index === undefined ? '' : ` data-swiper-slide-index="${slide.index}"`;
      const src = slide.src ? ` src="${escapeAttr(slide.src)}"` : '';
      return `<div class="${classes}"${index}><img${src} alt=""></div>`;
    })
    .join('');
}

export function buildXhsNotePage(options: XhsPageOptions): string {
  const slides = options.slides ?? [];
  const tags = options.tags ?? [];
  const titleHtml =
    options.title === null
      ? ''
      : `<h1 id="detail-title">${escapeText(options.title ?? '')}</h1>`;
  const videoHtml =
    options.isVideo
      ? `<div class="player-container" style="padding-bottom: 75%"><video poster="${escapeAttr(
          options.videoPoster ?? '',
        )}" src="${escapeAttr(options.videoSrc ?? 'blob:https://www.xiaohongshu.com/placeholder')}"></video></div>`
      : '';
  return `<!doctype html>
<html lang="zh"><head>
<meta charset="utf-8">
<title>小红书笔记</title>
<style>.note-container{max-width:960px;margin:0 auto} #detail-title{font-size:22px}</style>
</head><body>
<div id="app">
  <div class="side-bar">侧边导航噪音</div>
  <div id="noteContainer">
    <div class="note-container">
      <div class="media-container" style="padding-bottom: 75%">
        <div class="swiper"><div class="swiper-wrapper">${slidesHtml(slides)}${videoHtml}</div></div>
      </div>
      <div class="author-wrapper">
        <span class="username">${escapeText(options.author ?? AUTHOR)}</span>
      </div>
      ${titleHtml}
      <div id="detail-desc"><span class="note-text">${escapeText(options.desc ?? '')}</span></div>
      ${tags.map((tag) => `<a class="tag" href="#">#${escapeText(tag)}</a>`).join('')}
      <div class="bottom-container">
        <span class="date">${escapeText(options.date ?? PUBLISHED_DATE)}</span>
        <span class="count">1.2 万赞</span>
      </div>
      <div class="interact-container"><span>点赞按钮</span></div>
      <div id="note-comments">
        <div class="comment-item">
          <span>评论区噪音</span>
          <img src="https://sns-webpic-qc.xhscdn.com/comment-noise.jpg" alt="">
        </div>
      </div>
    </div>
  </div>
  <div class="feeds-container">推荐流噪音</div>
  <div class="login-modal">登录弹窗噪音</div>
</div>
</body></html>`;
}

function mainWorld(
  noteId: string,
  entry: Record<string, unknown>,
): Record<string, unknown> {
  return {
    noteId,
    entry: {
      user: { nickname: AUTHOR },
      time: PUBLISHED_MS,
      ...entry,
    },
  };
}

/* ------------------------------------------------------------------ */
/* 场景一：单图                                                          */
/* ------------------------------------------------------------------ */

const SINGLE_ID = '6710a1b2c3d4e5f60718293a';
export const XHS_SINGLE_URL = `https://www.xiaohongshu.com/explore/${SINGLE_ID}?xsec_source=pc_search&xsec_token=abc`;
export const XHS_SINGLE_SOURCE_URL = `https://www.xiaohongshu.com/explore/${SINGLE_ID}`;
export const XHS_SINGLE_PAGE_TITLE = '单图笔记 / 小红书';
export const XHS_SINGLE_TITLE = '单图笔记：周末散步';
export const XHS_SINGLE_DESC = '第一段正文，单图也要保留完整。\n#散步[话题]# 很简单';
export const XHS_SINGLE_CLEAN_DESC = '第一段正文，单图也要保留完整。\n很简单';
export const XHS_SINGLE_AUTHOR = AUTHOR;
export const XHS_SINGLE_TAGS = ['散步'] as const;
export const XHS_SINGLE_IMAGES = ['https://sns-webpic-qc.xhscdn.com/single-one.jpg'] as const;

export function buildXhsSingleMainWorld(): Record<string, unknown> {
  return mainWorld(SINGLE_ID, {
    title: XHS_SINGLE_TITLE,
    desc: XHS_SINGLE_DESC,
    tagList: [{ name: '散步' }],
    imageList: [{ urlDefault: XHS_SINGLE_IMAGES[0] }],
  });
}

export function buildXhsSinglePage(): string {
  return buildXhsNotePage({
    title: XHS_SINGLE_TITLE,
    desc: XHS_SINGLE_CLEAN_DESC,
    tags: [...XHS_SINGLE_TAGS],
    slides: [
      { index: 0, src: XHS_SINGLE_IMAGES[0] },
      { index: 0, src: XHS_SINGLE_IMAGES[0], duplicate: true },
    ],
  });
}

/* ------------------------------------------------------------------ */
/* 场景二：多图顺序与缺图                                                */
/* ------------------------------------------------------------------ */

const MULTI_ID = '6710a1b2c3d4e5f60718293b';
export const XHS_MULTI_URL = `https://www.xiaohongshu.com/explore/${MULTI_ID}?xsec_token=multi`;
export const XHS_MULTI_SOURCE_URL = `https://www.xiaohongshu.com/explore/${MULTI_ID}`;
export const XHS_MULTI_PAGE_TITLE = '多图顺序 / 小红书';
export const XHS_MULTI_TITLE = '多图顺序与缺图';
export const XHS_MULTI_DESC = '四张有效图按序保留，缺图与重复不占位。\n#样例[话题]#';
export const XHS_MULTI_CLEAN_DESC = '四张有效图按序保留，缺图与重复不占位。';
export const XHS_MULTI_IMAGES = [
  'https://sns-webpic-qc.xhscdn.com/order-one.jpg',
  'https://sns-webpic-qc.xhscdn.com/order-two-dft.jpg!nd_dft_wlteh_webp_3',
  'https://sns-webpic-qc.xhscdn.com/order-three.jpg',
  'https://sns-webpic-qc.xhscdn.com/order-four-pre.jpg',
] as const;
export const XHS_MULTI_SKIPPED_TOKENS = ['order-prv-only-ignored', 'order-two-low'] as const;

export function buildXhsMultiMainWorld(): Record<string, unknown> {
  return mainWorld(MULTI_ID, {
    title: XHS_MULTI_TITLE,
    desc: XHS_MULTI_DESC,
    tagList: [{ name: '样例' }],
    imageList: [
      { urlDefault: 'http://sns-webpic-qc.xhscdn.com/order-one.jpg' },
      {
        infoList: [
          { imageScene: 'WB_PRV', url: 'https://sns-webpic-qc.xhscdn.com/order-two-low.jpg' },
          {
            imageScene: 'WB_DFT',
            url: 'https://sns-webpic-qc.xhscdn.com/order-two-dft.jpg!nd_dft_wlteh_webp_3',
          },
        ],
      },
      {
        // 缺少 WB_DFT / urlDefault：应跳过，不产生空图也不打乱后续顺序。
        infoList: [{ imageScene: 'WB_PRV', url: 'https://sns-webpic-qc.xhscdn.com/order-prv-only-ignored.jpg' }],
      },
      { urlDefault: 'http://sns-webpic-qc.xhscdn.com/order-one.jpg' },
      { urlPre: 'https://sns-webpic-qc.xhscdn.com/order-three.jpg?imageView2/2/w/1080&watermark=1' },
      { urlDefault: '//sns-webpic-qc.xhscdn.com/order-four-pre.jpg' },
    ],
  });
}

/** 主世界齐全、DOM 只渲染了部分乱序 slide 且带缺图占位。 */
export function buildXhsMultiMainWorldPage(): string {
  return buildXhsNotePage({
    title: XHS_MULTI_TITLE,
    desc: XHS_MULTI_CLEAN_DESC,
    tags: ['样例'],
    slides: [
      { index: 2, src: 'https://sns-webpic-qc.xhscdn.com/order-three.jpg?imageView2/2/w/1080&watermark=1' },
      { index: 0, src: XHS_MULTI_IMAGES[0] },
      { index: 0, src: XHS_MULTI_IMAGES[0], duplicate: true },
      { index: 1 },
    ],
  });
}

export const XHS_DOM_FALLBACK_IMAGES = [
  'https://sns-webpic-qc.xhscdn.com/dom-first.jpg',
  'https://sns-webpic-qc.xhscdn.com/dom-third.jpg',
] as const;

/** 无主世界状态时的 DOM 降级：乱序索引、缺图 slide、复制 slide 与评论图。 */
export function buildXhsMultiDomFallbackPage(): string {
  return buildXhsNotePage({
    title: 'DOM 降级多图',
    desc: '缺图 slide 不影响其余图片顺序。',
    tags: ['降级'],
    slides: [
      { index: 2, src: XHS_DOM_FALLBACK_IMAGES[1] },
      { index: 0, src: XHS_DOM_FALLBACK_IMAGES[0] },
      { index: 0, src: XHS_DOM_FALLBACK_IMAGES[0], duplicate: true },
      { index: 1 },
    ],
  });
}

/* ------------------------------------------------------------------ */
/* 场景三：无标题                                                        */
/* ------------------------------------------------------------------ */

const UNTITLED_ID = '6710a1b2c3d4e5f60718293c';
export const XHS_UNTITLED_URL = `https://www.xiaohongshu.com/explore/${UNTITLED_ID}?xsec_token=untitled`;
export const XHS_UNTITLED_SOURCE_URL = `https://www.xiaohongshu.com/explore/${UNTITLED_ID}`;
export const XHS_UNTITLED_PAGE_TITLE = '无标题笔记 / 小红书';
export const XHS_UNTITLED_DESC =
  '没有标题的笔记，第一行就是开头，也会作为条目标题。\n第二段补充细节，仍留在正文里。\n#无题[话题]#';
export const XHS_UNTITLED_CLEAN_DESC =
  '没有标题的笔记，第一行就是开头，也会作为条目标题。\n第二段补充细节，仍留在正文里。';
export const XHS_UNTITLED_TITLE_FALLBACK = '没有标题的笔记，第一行就是开头，也会作为条目标题。';
export const XHS_UNTITLED_IMAGE = 'https://sns-webpic-qc.xhscdn.com/untitled-one.jpg';

export function buildXhsUntitledMainWorld(): Record<string, unknown> {
  return mainWorld(UNTITLED_ID, {
    title: '',
    desc: XHS_UNTITLED_DESC,
    tagList: [{ name: '无题' }],
    imageList: [{ urlDefault: XHS_UNTITLED_IMAGE }],
  });
}

export function buildXhsUntitledPage(): string {
  return buildXhsNotePage({
    title: null,
    desc: XHS_UNTITLED_CLEAN_DESC,
    tags: ['无题'],
    slides: [{ index: 0, src: XHS_UNTITLED_IMAGE }],
  });
}

/* ------------------------------------------------------------------ */
/* 场景四：视频（DOM 降级）                                              */
/* ------------------------------------------------------------------ */

const VIDEO_ID = '6710a1b2c3d4e5f60718293d';
export const XHS_VIDEO_URL = `https://www.xiaohongshu.com/explore/${VIDEO_ID}?xsec_source=pc_search&xsec_token=video`;
export const XHS_VIDEO_SOURCE_URL = `https://www.xiaohongshu.com/explore/${VIDEO_ID}`;
export const XHS_VIDEO_PAGE_TITLE = '视频笔记 / 小红书';
export const XHS_VIDEO_TITLE = '视频笔记：现场记录';
export const XHS_VIDEO_DESC = '视频文案保留，临时播放直链不外传。';
export const XHS_VIDEO_POSTER = 'https://sns-webpic-qc.xhscdn.com/video-dom-poster.jpg';
export const XHS_VIDEO_BLOB = 'blob:https://www.xiaohongshu.com/video-sample';

export function buildXhsVideoPage(): string {
  return buildXhsNotePage({
    title: XHS_VIDEO_TITLE,
    desc: XHS_VIDEO_DESC,
    date: '2024-09-07',
    tags: ['视频'],
    slides: [],
    isVideo: true,
    videoPoster: XHS_VIDEO_POSTER,
    videoSrc: XHS_VIDEO_BLOB,
  });
}

/* ------------------------------------------------------------------ */
/* 场景五：登录受限                                                      */
/* ------------------------------------------------------------------ */

const LOGIN_ID = '6710a1b2c3d4e5f60718293e';
export const XHS_LOGIN_URL = `https://www.xiaohongshu.com/explore/${LOGIN_ID}?xsec_token=login`;
export const XHS_LOGIN_ERROR = '请先登录小红书并打开具体笔记后再剪藏。';
export const XHS_LOGIN_PROBE_HINT = '还没读取到笔记正文，请先登录并等待笔记加载完成后再剪藏。';
export const XHS_STALE_TITLE = '旧笔记标题不应泄露';
export const XHS_STALE_IMAGE = 'https://sns-webpic-qc.xhscdn.com/stale-old-note.jpg';

export function buildXhsLoginWallPage(): string {
  return `<!doctype html>
<html lang="zh"><head><meta charset="utf-8"><title>小红书</title></head><body>
<div id="app">
  <div class="login-modal">登录后查看完整笔记</div>
  <div id="noteContainer">
    <div class="note-container">
      <div class="login-tip">请先登录小红书</div>
    </div>
  </div>
  <div class="feeds-container">推荐流噪音</div>
</div>
</body></html>`;
}

/** 模拟 SPA 残留：主世界状态还停在上一篇笔记，ID 与当前 URL 不匹配。 */
export function buildXhsStaleMainWorld(): Record<string, unknown> {
  return {
    noteId: 'ffffffffffffffffffffffff',
    entry: {
      title: XHS_STALE_TITLE,
      desc: '上一篇笔记正文',
      user: { nickname: AUTHOR },
      imageList: [{ urlDefault: XHS_STALE_IMAGE }],
    },
  };
}
