// @vitest-environment jsdom
// 回归样本：zhanghaowg.com/cat/13（2026-12-12 真实剪藏缺陷）。
// 该站 layui 主题的样式表引用站点自身都缺失的背景图（404 的 loading/icon），
// 它们被快照收进下载清单后，失败曾全部计入「正文未本地化」失败清单，
// 让阅读器误报「有 6 张外链图片未能本地化（正文以占位图显示）」。
// 本文件断言：样式背景图独立成 snapshot 角色，不混入正文图片清单。
import { describe, expect, it } from 'vitest';
import { attachSnapshotDocument } from '../src/lib/article';
import { planArticleImages } from '../src/lib/payload';
import { buildSnapshotDocument } from '../src/lib/snapshot';

const MISSING_LOADING = 'https://zhanghaowg.com/assets/common/css/loading-1.gif';
const MISSING_ICON = 'https://zhanghaowg.com/assets/common/css/icon.png';
const MISSING_BG = 'https://zhanghaowg.com/assets/user/images/bg.jpg';
const CONTENT_IMG = 'https://imgurloss.xqd.cn/imgurloss/20260905/1788606360/photo.png';
const BODY_AND_BG = 'https://zhanghaowg.com/assets/user/images/hero.png';

const PAGE = `<!doctype html>
<html><head><meta charset="utf-8"><title>货架页样本</title>
<style>
.layui-layer-load { background: url("${MISSING_LOADING}") center center no-repeat #eee; }
.layui-layer-ico { background: url("${MISSING_ICON}") no-repeat; }
.update-window-shadow { background: url("${MISSING_BG}") 0 0 / cover no-repeat; }
.hero-shadow { background: url("${BODY_AND_BG}") 0 0 / cover no-repeat; }
</style></head>
<body>
<p>公告文案墙</p>
<p><img src="${CONTENT_IMG}" width="600" height="400" alt="公告图"></p>
<p><img src="${BODY_AND_BG}" width="800" height="300" alt="正文里的主视觉"></p>
</body></html>`;

function loadPage(): Document {
  document.open();
  document.write(PAGE);
  document.close();
  return document;
}

describe('快照样式背景图与正文图片分流', () => {
  it('buildSnapshotDocument 把纯 CSS 背景图标记为 backgroundImages', () => {
    const snapshot = buildSnapshotDocument(loadPage(), 'https://zhanghaowg.com/cat/13');
    // 背景图仍然进入下载清单（快照外观需要），但单独成表。
    for (const url of [MISSING_LOADING, MISSING_ICON, MISSING_BG]) {
      expect(snapshot.images).toContain(url);
      expect(snapshot.backgroundImages).toContain(url);
    }
    // 同一 URL 既是正文 <img> 又是样式背景：按内容图对待。
    expect(snapshot.images).toContain(CONTENT_IMG);
    expect(snapshot.backgroundImages).not.toContain(CONTENT_IMG);
    expect(snapshot.backgroundImages).not.toContain(BODY_AND_BG);
  });

  it('attachSnapshotDocument 不把背景图混进 inlineImages', () => {
    const snapshot = buildSnapshotDocument(loadPage(), 'https://zhanghaowg.com/cat/13');
    const article = attachSnapshotDocument(
      {
        title: 't',
        author: null,
        published_at: null,
        excerpt: null,
        site: 'zhanghaowg.com',
        cover: null,
        markdown: '公告文案墙',
        html: '<p>公告文案墙</p>',
        text: '公告文案墙',
        inlineImages: [CONTENT_IMG],
        wordCount: 10,
      },
      snapshot.html,
      snapshot.images,
      snapshot.backgroundImages,
    );
    expect(article.inlineImages).toContain(CONTENT_IMG);
    // 正文也引用过的背景图保持内容图身份。
    expect(article.inlineImages).toContain(BODY_AND_BG);
    for (const url of [MISSING_LOADING, MISSING_ICON, MISSING_BG]) {
      expect(article.inlineImages).not.toContain(url);
      expect(article.snapshotBackgroundImages).toContain(url);
    }
  });

  it('planArticleImages 以 snapshot 角色排在内容图之后', () => {
    const plan = planArticleImages({
      markdown: '',
      html: '',
      text: '',
      cover: 'https://example.com/cover.jpg',
      inlineImages: [CONTENT_IMG],
      snapshotBackgroundImages: [MISSING_LOADING, MISSING_ICON],
    });
    expect(plan.all.map((img) => img.role)).toEqual([
      'cover',
      'inline',
      'snapshot',
      'snapshot',
    ]);
    expect(plan.all[2].url).toBe(MISSING_LOADING);
  });

  it('未提供背景清单时行为与旧版一致（向后兼容）', () => {
    const article = attachSnapshotDocument(
      {
        title: 't',
        author: null,
        published_at: null,
        excerpt: null,
        site: 'example.com',
        cover: null,
        markdown: '',
        html: '',
        text: '',
        inlineImages: [],
        wordCount: 0,
      },
      '<html><body><img src="https://example.com/a.png"></body></html>',
      ['https://example.com/a.png', 'https://example.com/b.png'],
    );
    expect(article.inlineImages).toEqual([
      'https://example.com/a.png',
      'https://example.com/b.png',
    ]);
    expect(article.snapshotBackgroundImages).toEqual([]);
  });
});
