/**
 * saveTasks 页内一键分支接线回归：
 * - inline 任务必须走 extractInlineArticleFromTab 并原样透传定向 selector/站点/类型；
 * - 普通文章任务仍走整页 extractArticleFromTab，互不串线；
 * - 折叠提示等提取失败原样进入 save-finish，不误报成功。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ArticleSaveTask } from '../src/lib/saveTasks';

const mocks = vi.hoisted(() => ({
  extractInlineArticleFromTab: vi.fn(),
  extractArticleFromTab: vi.fn(),
}));

vi.mock('../src/lib/tabExtract', () => ({
  extractInlineArticleFromTab: mocks.extractInlineArticleFromTab,
  extractArticleFromTab: mocks.extractArticleFromTab,
}));

import { noopHooks, runSaveTask } from '../src/lib/saveTasks';

function baseTask(overrides: Partial<ArticleSaveTask> = {}): ArticleSaveTask {
  return {
    taskId: 'inline-task-1',
    kind: 'article',
    tabId: 7,
    pageUrl: 'https://x.com/home',
    pageTitle: 'Home / X',
    label: '已保存推文',
    options: {},
    expandThread: false,
    prefs: {},
    silentNotice: true,
    ...overrides,
  };
}

const failure = {
  url: 'https://x.com/alice/status/1',
  title: 'Home / X',
  iconCandidates: [],
  extraction: { ok: false as const, error: '内容已折叠，请点进原帖后一键收全' },
};

beforeEach(() => {
  mocks.extractInlineArticleFromTab.mockReset();
  mocks.extractArticleFromTab.mockReset();
});

afterEach(() => {
  vi.clearAllMocks();
});

describe('saveTasks inline 页内定向提取分支', () => {
  it('inline 文章任务走定向提取并把 selector / site / kind 透传给提取器', async () => {
    mocks.extractInlineArticleFromTab.mockResolvedValue(failure);
    const task = baseTask({
      inline: {
        site: 'x',
        kind: 'x-tweet',
        selector: '[data-fullfold-inline-target="ff-abc-1"]',
      },
    });
    const result = await runSaveTask(task, noopHooks());
    expect(mocks.extractInlineArticleFromTab).toHaveBeenCalledTimes(1);
    expect(mocks.extractInlineArticleFromTab).toHaveBeenCalledWith(7, {
      site: 'x',
      kind: 'x-tweet',
      selector: '[data-fullfold-inline-target="ff-abc-1"]',
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    });
    expect(mocks.extractArticleFromTab).not.toHaveBeenCalled();
    expect(result).toMatchObject({
      type: 'save-finish',
      taskId: 'inline-task-1',
      outcome: 'failed',
      detail: '内容已折叠，请点进原帖后一键收全',
    });
  });

  it('普通文章任务仍走整页提取，不会误触 inline 提取', async () => {
    mocks.extractArticleFromTab.mockResolvedValue(failure);
    const result = await runSaveTask(baseTask({ taskId: 'normal-task-1' }), noopHooks());
    expect(mocks.extractInlineArticleFromTab).not.toHaveBeenCalled();
    expect(mocks.extractArticleFromTab).toHaveBeenCalledTimes(1);
    expect(mocks.extractArticleFromTab.mock.calls[0]?.[0]).toBe(7);
    expect(mocks.extractArticleFromTab.mock.calls[0]?.[1]).toMatchObject({
      expandThread: false,
      pageUrl: 'https://x.com/home',
      prefs: {},
    });
    expect(result).toMatchObject({ taskId: 'normal-task-1', outcome: 'failed' });
  });
});
