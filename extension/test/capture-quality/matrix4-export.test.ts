// @vitest-environment jsdom
/**
 * 矩阵 4 真实样本导出：走扩展生产提取 + 快照清洗代码，把原页与 sanitize 快照写到仓库外
 * 临时目录（FULLFOLD_MATRIX4_OUT 指定；未指定时用系统临时目录并清理），供 headless
 * Chromium 同视口布局对照使用。普通 `npm test` 下同样跑完整提取与快照断言。
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';
import { buildSnapshotDocument } from '../../src/lib/snapshot';
import { fakeXWindow, loadPage } from './helpers';
import {
  BILIBILI_VIDEO_MAIN_WORLD,
  MULTISITE_URLS,
  PRINT_LINK_CSS,
  buildBilibiliOpusPage,
  buildBilibiliVideoPage,
  buildCsdnPage,
  buildGenericBlogPage,
  buildJuejinPage,
  buildPrintLinkPage,
  buildSspaiPage,
  buildUnsplashPage,
  buildWechatPage,
  buildWeiboPage,
  buildYoutubePage,
  buildZhihuPage,
} from './multisite-fixtures';

interface SampleSpec {
  id: string;
  platform: string;
  url: string;
  html: string;
  mainWorld?: Record<string, unknown> | null;
  printLink?: boolean;
}

const SAMPLES: SampleSpec[] = [
  {
    id: 'real-generic-blog',
    platform: 'generic',
    url: MULTISITE_URLS.blog,
    html: buildGenericBlogPage(),
  },
  {
    id: 'real-youtube',
    platform: 'generic',
    url: MULTISITE_URLS.youtube,
    html: buildYoutubePage(),
  },
  {
    id: 'real-sspai',
    platform: 'sspai',
    url: MULTISITE_URLS.sspai,
    html: buildSspaiPage(),
  },
  {
    id: 'real-juejin',
    platform: 'juejin',
    url: MULTISITE_URLS.juejin,
    html: buildJuejinPage(),
  },
  {
    id: 'real-csdn',
    platform: 'csdn',
    url: MULTISITE_URLS.csdn,
    html: buildCsdnPage(),
  },
  {
    id: 'real-zhihu',
    platform: 'zhihu',
    url: MULTISITE_URLS.zhihu,
    html: buildZhihuPage(),
  },
  {
    id: 'real-wechat',
    platform: 'wechat',
    url: MULTISITE_URLS.wechat,
    html: buildWechatPage(),
  },
  {
    id: 'real-unsplash',
    platform: 'unsplash',
    url: MULTISITE_URLS.unsplash,
    html: buildUnsplashPage(),
  },
  {
    id: 'real-weibo',
    platform: 'weibo',
    url: MULTISITE_URLS.weibo,
    html: buildWeiboPage(),
  },
  {
    id: 'real-bilibili-video',
    platform: 'bilibili',
    url: MULTISITE_URLS.bilibiliVideo,
    html: buildBilibiliVideoPage(),
    mainWorld: BILIBILI_VIDEO_MAIN_WORLD,
  },
  {
    id: 'real-bilibili-opus',
    platform: 'bilibili',
    url: MULTISITE_URLS.bilibiliOpus,
    html: buildBilibiliOpusPage(),
  },
  {
    id: 'real-link-media-print',
    platform: 'generic',
    url: 'https://example.com/matrix4/print-link-sample',
    html: buildPrintLinkPage(),
    printLink: true,
  },
];

function outDir(): string | null {
  const env = process.env.FULLFOLD_MATRIX4_OUT;
  return env && env.trim() ? resolve(env.trim()) : null;
}

describe('矩阵 4 真实样本 sanitize 导出', () => {
  it('生产提取 + buildSnapshotDocument 输出原页/快照到仓库外目录', async () => {
    const dir = outDir();
    const tempCreated = dir === null;
    const target = dir ?? join(tmpdir(), `fullfold-matrix4-export-${process.pid}`);
    mkdirSync(target, { recursive: true });
    const pairs: Array<Record<string, unknown>> = [];
    try {
      for (const spec of SAMPLES) {
        const doc = loadPage(spec.html);
        if (spec.printLink) {
          // jsdom 不加载外链样式表：按 snapshotMedia 同款替身提供 CSSOM 规则，
          // 但 HTML 本身保留真实 `<link rel="stylesheet" media="print">` 标签。
          const link = doc.querySelector('link[rel="stylesheet"][media="print"]') as HTMLLinkElement | null;
          expect(link).not.toBeNull();
          const href = link?.getAttribute('href') ?? '';
          const inlineSheets = Array.from(doc.styleSheets);
          const printSheet = {
            href,
            media: { mediaText: 'print' },
            disabled: false,
            ownerNode: link,
            cssRules: [{ type: CSSRule.STYLE_RULE, cssText: PRINT_LINK_CSS }],
          } as unknown as CSSStyleSheet;
          Object.defineProperty(doc, 'styleSheets', {
            configurable: true,
            value: [...inlineSheets, printSheet],
          });
          // 直接使用生产快照清洗器验证 link media=print 被收进 @media print；
          // 提取器再对同一页面走真实正文提取路径。
          const direct = buildSnapshotDocument(doc, spec.url);
          expect(direct.html).toContain('@media print');
          expect(direct.html).not.toContain('media="print"');
          expect(direct.blockedStylesheets).toEqual([]);
        }
        const result = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(spec.url), {
          expandThread: false,
          siteMainWorld: spec.mainWorld ?? null,
        });
        expect(result.ok, `${spec.id} 提取失败：${result.ok ? '' : result.error}`).toBe(true);
        if (!result.ok) continue;
        const snapshot = result.article.snapshotHtml ?? '';
        // 纯图片条目（如 Unsplash 单图）只提取图片，不产生整页快照：跳过布局对照，
        // 其余站点样本必须带生产 sanitize 快照。
        if (!snapshot.trim()) {
          if (spec.platform !== 'unsplash') {
            throw new Error(`${spec.id} 快照为空`);
          }
          continue;
        }
        expect(snapshot.length, `${spec.id} 快照过短`).toBeGreaterThan(200);
        expect(snapshot).toContain('data-fullfold-snapshot');
        if (spec.printLink) {
          expect(snapshot).toContain('@media print');
          expect(snapshot).not.toContain('media="print"');
        }
        if (dir !== null) {
          const originalPath = join(target, `${spec.id}.original.html`);
          const snapshotPath = join(target, `${spec.id}.snapshot.html`);
          writeFileSync(originalPath, spec.html, 'utf8');
          writeFileSync(snapshotPath, snapshot, 'utf8');
          pairs.push({
            id: spec.id,
            platform: spec.platform,
            // 平台专用组合快照壳（如知乎/微博的 fullfold-snapshot shell）有意重排为
            // 统一阅读版式，不与原页做同视口几何相等比较；仍导出供 sanitize 抽查。
            layout_comparable: !snapshot.includes('data-fullfold-snapshot-shell'),
            description: `${spec.platform} 真实离线样本（生产提取 + sanitize 快照）`,
            original: originalPath,
            snapshot: snapshotPath,
          });
        }
      }
      if (dir !== null) {
        expect(pairs.length).toBeGreaterThanOrEqual(SAMPLES.length - 1);
        const platforms = new Set(pairs.map((pair) => String(pair.platform)));
        expect(platforms.size).toBeGreaterThanOrEqual(4);
        const comparable = pairs.filter((pair) => pair.layout_comparable === true);
        expect(comparable.length).toBeGreaterThanOrEqual(8);
        expect(comparable.some((pair) => pair.id === 'real-link-media-print')).toBe(true);
        writeFileSync(
          join(target, 'manifest.json'),
          `${JSON.stringify({ schema_version: 1, source: 'extension/test/capture-quality', pairs }, null, 2)}\n`,
          'utf8',
        );
      }
    } finally {
      if (tempCreated) {
        try {
          rmSync(target, { recursive: true, force: true });
        } catch {
          // 临时目录清理失败不影响提取断言。
        }
      }
    }
  });
});
