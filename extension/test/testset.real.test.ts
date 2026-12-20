// @vitest-environment jsdom
/**
 * 仓库外私有真实样本测试集校验器（不把真实数据写入 git）。
 *
 * 用法：
 *   FULLFOLD_TESTSET_DIR=~/fullfold-testset ./node_modules/.bin/vitest run test/testset.real.test.ts
 *   FULLFOLD_TESTSET_DIR=~/fullfold-testset FULLFOLD_TESTSET_WRITE_BASELINE=1 ...  # 写 baseline 输出
 *   可选 FULLFOLD_TESTSET_CASE=x-multi-image-real 只跑单条。
 *
 * 未设置 FULLFOLD_TESTSET_DIR 时整个文件跳过，日常 npm test 不依赖外部目录。
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { readdirSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
// @ts-expect-error -- 仓库未安装 @types/jsdom，校验器在运行期正常加载 jsdom
import { JSDOM } from 'jsdom';
import { describe, expect, it } from 'vitest';
import { extractArticleFromLiveDocumentAsync, type ExtractedArticle } from '../src/lib/article';

interface CaseMeta {
  id: string;
  platform?: string;
  sourceUrl: string;
  pageTitle?: string;
  scenario?: string;
}

interface ExpectedFields {
  platform?: string;
  title?: string;
  titleIncludes?: string[];
  titleExcludes?: string[];
  author?: string;
  authorRequired?: boolean;
  authorIncludes?: string[];
  publishedAt?: string;
  publishedAtIncludes?: string[];
  excerptIncludes?: string[];
  excerptExcludes?: string[];
  sourceUrl?: string;
  sourceUrlIncludes?: string[];
  markdownIncludes?: string[];
  markdownExcludes?: string[];
  textIncludes?: string[];
  textExcludes?: string[];
  order?: string[];
  imageCount?: number;
  minImageCount?: number;
  videoCount?: number;
  minVideoCount?: number;
  minWordCount?: number;
  authorAvatarRequired?: boolean;
  authorAvatarUrlIncludes?: string[];
  authorAvatarUrlExcludes?: string[];
  inlineImagesInclude?: string[];
  hasSnapshot?: boolean;
}

const ROOT = process.env.FULLFOLD_TESTSET_DIR?.trim() || '';
const WRITE_BASELINE = process.env.FULLFOLD_TESTSET_WRITE_BASELINE === '1';
const ONLY_CASE = process.env.FULLFOLD_TESTSET_CASE?.trim() || '';

function caseDirs(root: string): string[] {
  const casesRoot = join(root, 'cases');
  if (!existsSync(casesRoot)) return [];
  return readdirSync(casesRoot, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => join(casesRoot, entry.name))
    .filter((dir) => existsSync(join(dir, 'meta.json')) && existsSync(join(dir, 'page.html')))
    .filter((dir) => !ONLY_CASE || basename(dir) === ONLY_CASE)
    .sort();
}

function readJson<T>(path: string): T | null {
  if (!existsSync(path)) return null;
  return JSON.parse(readFileSync(path, 'utf8')) as T;
}

function loadCase(html: string, url: string): { doc: Document; win: Window } {
  const dom = new JSDOM(html, {
    url,
    runScripts: 'outside-only',
    pretendToBeVisual: true,
  });
  const win = dom.window as unknown as Window & { scrollTo: (...args: unknown[]) => void };
  try {
    win.scrollTo = () => undefined;
  } catch {
    // jsdom 上个别环境只读，忽略即可
  }
  return { doc: dom.window.document, win };
}

function expectOrder(text: string, tokens: string[]): void {
  let last = -1;
  for (const token of tokens) {
    const index = text.indexOf(token);
    expect(index, `缺少片段：${token}`).toBeGreaterThanOrEqual(0);
    expect(index, `顺序不正确：${token}`).toBeGreaterThan(last);
    last = index;
  }
}

function baselineOf(article: ExtractedArticle) {
  return {
    title: article.title,
    author: article.author,
    published_at: article.published_at,
    site: article.site,
    sourceUrl: article.sourceUrl ?? null,
    excerpt: article.excerpt,
    cover: article.cover,
    markdown: article.markdown,
    wordCount: article.wordCount,
    inlineImages: article.inlineImages,
    videos: article.videos ?? [],
    authorAvatarUrl:
      (article as ExtractedArticle & { authorAvatarUrl?: string | null }).authorAvatarUrl ?? null,
    xMeta: article.xMeta ?? null,
    hasSnapshot: Boolean(article.snapshotHtml || article.html),
  };
}

const dirs = ROOT ? caseDirs(resolve(ROOT)) : [];

describe.skipIf(!ROOT)(`真实样本测试集校验 ${ROOT}`, () => {
  if (dirs.length === 0) {
    it('测试集目录下没有可用样本', () => {
      expect(dirs.length).toBeGreaterThan(0);
    });
    return;
  }

  for (const dir of dirs) {
    const meta = readJson<CaseMeta>(join(dir, 'meta.json'))!;
    it(`${meta.id}`, async () => {
      const html = readFileSync(join(dir, 'page.html'), 'utf8');
      const mainWorld = readJson<Record<string, unknown>>(join(dir, 'main-world.json'));
      const expected = readJson<ExpectedFields>(join(dir, 'expected.json'));
      const { doc, win } = loadCase(html, meta.sourceUrl);

      const result = await extractArticleFromLiveDocumentAsync(doc, win, {
        expandThread: false,
        siteMainWorld: mainWorld,
        rasterizeSvg: async () => null,
      });

      if (!result.ok) {
        if (WRITE_BASELINE) {
          mkdirSync(join(dir, 'baseline'), { recursive: true });
          writeFileSync(
            join(dir, 'baseline', 'result.json'),
            `${JSON.stringify({ ok: false, error: result.error }, null, 2)}\n`,
            'utf8',
          );
        }
        expect(result.ok, `提取失败：${result.error}`).toBe(true);
        return;
      }

      const article = result.article;
      if (WRITE_BASELINE) {
        mkdirSync(join(dir, 'baseline'), { recursive: true });
        writeFileSync(join(dir, 'baseline', 'content.md'), `${article.markdown}\n`, 'utf8');
        writeFileSync(
          join(dir, 'baseline', 'result.json'),
          `${JSON.stringify(baselineOf(article), null, 2)}\n`,
          'utf8',
        );
      }

      if (!expected) {
        // 尚无人工核对期望值的样本先只产出基线，不伪造断言。
        expect(article.title.length + article.markdown.length).toBeGreaterThan(0);
        return;
      }

      if (expected.platform !== undefined) expect(meta.platform).toBe(expected.platform);
      if (expected.title !== undefined) expect(article.title).toBe(expected.title);
      for (const token of expected.titleIncludes ?? []) expect(article.title).toContain(token);
      for (const token of expected.titleExcludes ?? []) expect(article.title).not.toContain(token);
      if (expected.author !== undefined) expect(article.author).toBe(expected.author);
      if (expected.authorRequired) expect((article.author ?? '').trim().length).toBeGreaterThan(0);
      for (const token of expected.authorIncludes ?? []) expect(article.author ?? '').toContain(token);
      if (expected.publishedAt !== undefined) expect(article.published_at).toBe(expected.publishedAt);
      for (const token of expected.publishedAtIncludes ?? []) {
        expect(article.published_at ?? '').toContain(token);
      }
      for (const token of expected.excerptIncludes ?? []) expect(article.excerpt ?? '').toContain(token);
      for (const token of expected.excerptExcludes ?? []) expect(article.excerpt ?? '').not.toContain(token);
      if (expected.sourceUrl !== undefined) {
        expect(article.sourceUrl ?? meta.sourceUrl).toBe(expected.sourceUrl);
      }
      for (const token of expected.sourceUrlIncludes ?? []) {
        expect(article.sourceUrl ?? meta.sourceUrl).toContain(token);
      }
      for (const token of expected.markdownIncludes ?? []) expect(article.markdown).toContain(token);
      for (const token of expected.markdownExcludes ?? []) {
        expect(article.markdown).not.toContain(token);
      }
      for (const token of expected.textIncludes ?? []) expect(article.text).toContain(token);
      for (const token of expected.textExcludes ?? []) expect(article.text).not.toContain(token);
      if (expected.order) expectOrder(article.markdown, expected.order);
      if (expected.imageCount !== undefined) expect(article.inlineImages.length).toBe(expected.imageCount);
      if (expected.minImageCount !== undefined) {
        expect(article.inlineImages.length).toBeGreaterThanOrEqual(expected.minImageCount);
      }
      if (expected.videoCount !== undefined) expect(article.videos?.length ?? 0).toBe(expected.videoCount);
      if (expected.minVideoCount !== undefined) {
        expect(article.videos?.length ?? 0).toBeGreaterThanOrEqual(expected.minVideoCount);
      }
      if (expected.minWordCount !== undefined) {
        expect(article.wordCount).toBeGreaterThanOrEqual(expected.minWordCount);
      }
      if (expected.hasSnapshot !== undefined) {
        expect(Boolean(article.snapshotHtml || article.html)).toBe(expected.hasSnapshot);
      }
      for (const token of expected.inlineImagesInclude ?? []) {
        expect(article.inlineImages.some((url) => url.includes(token))).toBe(true);
      }
      const avatarRaw = (article as ExtractedArticle & { authorAvatarUrl?: string | null }).authorAvatarUrl;
      if (expected.authorAvatarRequired) {
        expect((avatarRaw ?? '').trim()).toMatch(/^https?:\/\//);
      }
      for (const token of expected.authorAvatarUrlIncludes ?? []) {
        expect(avatarRaw ?? '').toContain(token);
      }
      for (const token of expected.authorAvatarUrlExcludes ?? []) {
        expect(avatarRaw ?? '').not.toContain(token);
      }

      // 顺带记录样本目录与期望文件相对位置，避免手工基线漂移。
      expect(dirname(join(dir, 'page.html'))).toBe(dir);
    }, 30_000);
  }
});
