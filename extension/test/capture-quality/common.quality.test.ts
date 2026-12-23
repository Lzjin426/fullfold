// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { deliverCaptureWithReport, type DeliverDeps } from '../../src/lib/captureFlow';
import type { CaptureReport } from '../../src/lib/types';
import {
  buildPayload,
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  extractXhs,
  extractXLive,
  httpImageSources,
  markdownImageTargets,
} from './helpers';
import { CAPTURE_QUALITY_SCENARIOS } from './scenarios';
import {
  X_SINGLE_AUTHOR,
  X_SINGLE_IMAGES,
  X_SINGLE_PAGE_TITLE,
  X_SINGLE_PUBLISHED,
  X_SINGLE_TEXT,
  X_SINGLE_URL,
  buildXSingleMultiImagePage,
} from './x-fixtures';
import {
  XHS_MULTI_IMAGES,
  XHS_MULTI_PAGE_TITLE,
  XHS_MULTI_SOURCE_URL,
  XHS_MULTI_TITLE,
  XHS_MULTI_URL,
  buildXhsMultiMainWorld,
  buildXhsMultiMainWorldPage,
} from './xhs-fixtures';

interface Announced {
  notice: { kind?: string; title?: string; sub?: string };
  message: string;
  ok: boolean;
  tabId: number | null;
}

function makeDeps(report: CaptureReport): {
  deps: DeliverDeps;
  announced: Announced[];
  enqueueOffline: ReturnType<typeof vi.fn>;
} {
  const announced: Announced[] = [];
  const enqueueOffline = vi.fn(async () => 1);
  const deps: DeliverDeps = {
    loadToken: async () => 'token-1',
    probeBridge: async () => ({ ok: true, port: 47800 }),
    sendCapture: async () => ({ ok: true, report }),
    enqueueOffline,
    afterQueue: async () => undefined,
    clearToken: async () => undefined,
    checkLimits: () => null,
    announce: async (notice, message, ok, tabId) => {
      announced.push({
        notice: { kind: notice.kind, title: notice.title, sub: notice.sub },
        message,
        ok,
        tabId,
      });
    },
  };
  return { deps, announced, enqueueOffline };
}

describe('剪藏质量共同约定：实网样本与离线结果隔离', () => {
  it('场景清单显式区分离线自动检查与待实网核对，实网授权清单独立维护', () => {
    const ids = CAPTURE_QUALITY_SCENARIOS.map((scenario) => scenario.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const scenario of CAPTURE_QUALITY_SCENARIOS) {
      expect(scenario.offlineCheck).toBe('automated-vitest');
      expect(scenario.realWebCheck).toBe('pending-authorization');
      expect(scenario.network).toBe(false);
      expect(scenario.testFile).toMatch(/\.quality\.test\.ts$/);
    }

    const listPath = resolve(process.cwd(), 'test/capture-quality/real-network-authorized.json');
    const list = JSON.parse(readFileSync(listPath, 'utf8')) as {
      schemaVersion: number;
      kind: string;
      enabled: boolean;
      offlineResults: boolean;
      policy: string;
      samples: Array<Record<string, unknown>>;
    };
    expect(list.schemaVersion).toBe(1);
    expect(list.kind).toBe('real-network-authorization-list');
    expect(list.offlineResults).toBe(false);
    expect(typeof list.enabled).toBe('boolean');
    expect(list.policy).toContain('离线');
    expect(Array.isArray(list.samples)).toBe(true);
    for (const sample of list.samples) {
      const authorization = sample.authorization as
        | { approved?: boolean; authorizedBy?: string; authorizedAt?: string; scope?: string }
        | undefined;
      expect(authorization?.approved).toBe(true);
      expect(authorization?.authorizedBy).toBeTruthy();
      expect(authorization?.authorizedAt).toBeTruthy();
      expect(authorization?.scope).toBeTruthy();
      expect(sample.privacyReview).toBeTruthy();
      expect(sample.screenshotLocationOutsideGit).toBeTruthy();
    }
  });
});

describe('剪藏质量共同约定：正文/作者/媒体顺序/快照/载荷', () => {
  it('X 与小红书代表样本走同一套提取与载荷契约，快照图片全部可下载且顺序一致', async () => {
    const xArticle = expectArticle(
      await extractXLive(buildXSingleMultiImagePage(), X_SINGLE_URL),
    );
    const xhsArticle = expectArticle(
      await extractXhs(buildXhsMultiMainWorldPage(), XHS_MULTI_URL, buildXhsMultiMainWorld()),
    );

    const cases = [
      {
        name: 'X 四图单帖',
        article: xArticle,
        url: X_SINGLE_URL,
        pageTitle: X_SINGLE_PAGE_TITLE,
        expectedSourceUrl: X_SINGLE_URL,
        expectedTitle: X_SINGLE_TEXT,
        expectedAuthor: X_SINGLE_AUTHOR,
        expectedPublished: X_SINGLE_PUBLISHED,
        expectedImages: [...X_SINGLE_IMAGES],
        expectedBody: X_SINGLE_TEXT,
        excluded: ['X 顶栏导航', '侧栏推荐内容', '单帖下的网友评论不应进入正文'],
      },
      {
        name: '小红书多图笔记',
        article: xhsArticle,
        url: XHS_MULTI_URL,
        pageTitle: XHS_MULTI_PAGE_TITLE,
        expectedSourceUrl: XHS_MULTI_SOURCE_URL,
        expectedTitle: XHS_MULTI_TITLE,
        expectedAuthor: 'Alice',
        expectedPublished: '2024-09-06',
        expectedImages: [...XHS_MULTI_IMAGES],
        expectedBody: '四张有效图按序保留',
        excluded: ['评论区噪音', '推荐流噪音', '登录弹窗噪音'],
      },
    ];

    for (const item of cases) {
      const { article } = item;
      expect(article.author, item.name).toBe(item.expectedAuthor);
      expect(article.published_at, item.name).toBe(item.expectedPublished);
      expect(article.markdown, item.name).toContain(item.expectedBody);
      expect(article.text.length, item.name).toBeGreaterThan(0);
      expectAbsent(article.markdown, item.excluded);
      expectOrder(article.markdown, item.expectedImages);
      expect(markdownImageTargets(article.markdown), item.name).toEqual(item.expectedImages);
      expect(article.cover, item.name).toBe(item.expectedImages[0]);

      const snapshot = article.snapshotHtml ?? '';
      expect(snapshot, item.name).toContain('data-fullfold-snapshot-shell="1"');
      expect(snapshot, item.name).toContain(item.expectedBody);
      expect(httpImageSources(snapshot), item.name).toEqual(item.expectedImages);
      expectImagesListed(snapshot, article.inlineImages);
      expectAbsent(snapshot, item.excluded);

      const payload = buildPayload(article, item.url, item.pageTitle);
      expect(payload.source, item.name).toMatchObject({
        url: item.expectedSourceUrl,
        title: item.expectedTitle,
        author: item.expectedAuthor,
        published_at: item.expectedPublished,
      });
      expect(payload.article.markdown, item.name).toBe(article.markdown);
      expect(payload.article.html, item.name).toBe(snapshot);
      expect(payload.article.text, item.name).toBe(article.text);
      expect(payload.article.reading_min, item.name).toBeGreaterThanOrEqual(1);
      expect(payload.images.map((image) => image.url), item.name).toEqual(item.expectedImages);
      expect(payload.images.map((image) => image.role), item.name).toEqual([
        'cover',
        ...item.expectedImages.slice(1).map(() => 'inline'),
      ]);
      for (const image of payload.images) {
        expect(article.inlineImages, item.name).toContain(image.url);
      }
    }
  });
});

describe('剪藏质量共同约定：部分成功', () => {
  it('X 部分图片失败但已有新增：判 saved，计数与失败明细保留，不整条入离线队列', async () => {
    const article = expectArticle(
      await extractXLive(buildXSingleMultiImagePage(), X_SINGLE_URL),
    );
    const payload = buildPayload(article, X_SINGLE_URL, X_SINGLE_PAGE_TITLE);
    const report: CaptureReport = {
      accepted: 1,
      duplicates: 1,
      failed: [{ url: X_SINGLE_IMAGES[1], reason: '原网页拒绝访问' }],
      items: ['x-item-1'],
    };
    const { deps, announced, enqueueOffline } = makeDeps(report);

    const result = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, deps);

    expect(result.outcome).toBe('saved');
    expect(result.error).toBeUndefined();
    expect(result.report).toEqual(report);
    expect(enqueueOffline).not.toHaveBeenCalled();
    expect(announced).toHaveLength(1);
    const [entry] = announced;
    expect(entry.notice).toMatchObject({ kind: 'ok' });
    expect(entry.message).toBe('已存入 Fullfold：新增 1，重复 1，失败 1。');
    expect(entry.notice.sub).toBe('新增 1 · 重复 1 · 失败 1，可在桌面端收件箱查看。');
    expect(entry.ok).toBe(true);
    expect(entry.tabId).toBe(42);
  });

  it('小红书部分图片失败但已有新增：判 saved，保留失败项并给出真实计数', async () => {
    const article = expectArticle(
      await extractXhs(buildXhsMultiMainWorldPage(), XHS_MULTI_URL, buildXhsMultiMainWorld()),
    );
    const payload = buildPayload(article, XHS_MULTI_URL, XHS_MULTI_PAGE_TITLE);
    const report: CaptureReport = {
      accepted: 1,
      duplicates: 0,
      failed: [{ url: XHS_MULTI_IMAGES[2], reason: 'http_404' }],
      items: ['xhs-item-1'],
    };
    const { deps, announced, enqueueOffline } = makeDeps(report);

    const result = await deliverCaptureWithReport(payload, '已保存文章', 7, deps);

    expect(result.outcome).toBe('saved');
    expect(result.error).toBeUndefined();
    expect(result.report).toEqual(report);
    expect(enqueueOffline).not.toHaveBeenCalled();
    expect(announced).toHaveLength(1);
    const [entry] = announced;
    expect(entry.notice).toMatchObject({ kind: 'ok' });
    expect(entry.message).toBe('已保存文章：新增 1，失败 1。');
    expect(entry.notice.sub).toBe('新增 1 · 失败 1，可在桌面端收件箱查看。');
    expect(entry.ok).toBe(true);
    expect(entry.tabId).toBe(7);
  });
});
