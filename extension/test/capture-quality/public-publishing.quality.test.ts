// @vitest-environment jsdom
/**
 * 技术 / 海外 / 灵感图库高频站离线质量检查（去隐私化最小样本 + 真实适配器，不联网）：
 * GitHub README、MDN、Substack、Medium、21st.dev。
 */
import { describe, expect, it } from 'vitest';
import {
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  fakeXWindow,
  loadPage,
  markdownImageTargets,
} from './helpers';
import {
  GITHUB_AUTHOR,
  GITHUB_IMAGE,
  GITHUB_PUBLISHED,
  GITHUB_TITLE,
  MDN_IMAGE,
  MDN_PUBLISHED,
  MDN_TITLE,
  MEDIUM_AUTHOR,
  MEDIUM_IMAGE,
  MEDIUM_PUBLISHED,
  MEDIUM_TITLE,
  PUBLISHING_URLS,
  SUBSTACK_AUTHOR,
  SUBSTACK_IMAGE,
  SUBSTACK_PUBLISHED,
  SUBSTACK_TITLE,
  TWENTYFIRST_AUTHOR,
  TWENTYFIRST_PREVIEW,
  TWENTYFIRST_PUBLISHED,
  TWENTYFIRST_TITLE,
  buildGithubPage,
  buildMdnPage,
  buildMediumPage,
  buildSubstackPage,
  buildTwentyFirstPage,
} from './public-publishing-fixtures';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';

async function extractPublishing(html: string, url: string) {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false });
}

function snapshotOf(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

describe('技术站：GitHub README', () => {
  it('标题/作者/日期/代码缩进/表格/引用/图片齐全，站点导航、侧栏与页脚隔离', async () => {
    const article = expectArticle(await extractPublishing(buildGithubPage(), PUBLISHING_URLS.github));
    expect(article.title).toBe(GITHUB_TITLE);
    expect(article.author).toBe(GITHUB_AUTHOR);
    expect(article.published_at).toBe(GITHUB_PUBLISHED);
    expect(article.markdown).toContain('这是一个用于离线样本校验的合成仓库说明。');
    expect(article.markdown).toContain('要点一：保留 README 标题');
    expect(article.markdown).toContain('export function add(a: number, b: number) {\n  return a + b;\n}');
    expect(article.markdown).toContain('npm test');
    expect(article.markdown).toContain('运行测试');
    expect(article.markdown).toContain('引用说明：README 里的引用块应保留。');
    expect(article.markdown).toContain(GITHUB_IMAGE);
    expectAbsent(article.markdown, [
      'Pull requests',
      'Issues',
      'About',
      'Stars 12',
      'GitHub footer',
    ]);
    expect(article.inlineImages).toEqual([GITHUB_IMAGE]);
    expect(article.sourceUrl).toBe(PUBLISHING_URLS.github);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(GITHUB_TITLE);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.AppHeader')).toBeNull();
    expect(body.querySelector('.Layout-sidebar')).toBeNull();
    expect(body.querySelector('.footer')).toBeNull();
    expectAbsent(body.textContent ?? '', ['Pull requests', 'Stars 12']);
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('技术文档：MDN', () => {
  it('标题/日期/正文/代码/表格/图片与规范段齐全，页头、侧栏、翻页与页脚隔离', async () => {
    const article = expectArticle(await extractPublishing(buildMdnPage(), PUBLISHING_URLS.mdn));
    expect(article.title).toBe(MDN_TITLE);
    expect(article.published_at).toBe(MDN_PUBLISHED);
    expect(article.markdown).toContain('The Fetch API provides an interface for fetching resources');
    expect(article.markdown).toContain('const response = await fetch(url);\nconst data = await response.json();');
    expect(article.markdown).toContain('Note: 示例提示');
    expect(article.markdown).toContain('Request data');
    expect(article.markdown).toContain('Send data');
    expect(article.markdown).toContain(MDN_IMAGE);
    expect(article.markdown).toContain('Fetch Standard');
    expectAbsent(article.markdown, [
      'References',
      'JavaScript',
      'Previous',
      'Next',
      'Was this page helpful?',
    ]);
    expect(article.inlineImages).toEqual([MDN_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(MDN_TITLE);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.page-header')).toBeNull();
    expect(body.querySelector('.sidebar')).toBeNull();
    expect(body.querySelector('.prev-next')).toBeNull();
    expect(body.querySelector('.page-footer')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('海外通讯：Substack', () => {
  it('标题/作者/日期/代码/表格/引用/图片齐全，订阅组件、评论与页脚隔离', async () => {
    const article = expectArticle(
      await extractPublishing(buildSubstackPage(), PUBLISHING_URLS.substack),
    );
    expect(article.title).toBe(SUBSTACK_TITLE);
    expect(article.author).toBe(SUBSTACK_AUTHOR);
    expect(article.published_at).toBe(SUBSTACK_PUBLISHED);
    expect(article.markdown).toContain('第一段正文，含');
    expect(article.markdown).toContain('引用链接');
    expect(article.markdown).toContain('## 小节标题');
    expect(article.markdown).toContain('def greet(name):\n    return f"hi {name}"');
    expect(article.markdown).toContain('引用段落：保留通讯原文。');
    expect(article.markdown).toContain('版本');
    expect(article.markdown).toContain(SUBSTACK_IMAGE);
    expectOrder(article.markdown, [
      '第一段正文',
      SUBSTACK_IMAGE,
      '示例图注',
      '## 小节标题',
      'def greet(name):',
      '引用段落',
      '版本',
    ]);
    expectAbsent(article.markdown, [
      'Subscribe to Alice',
      '分享与点赞',
      '评论噪音不应进入通讯正文',
      'Substack footer',
    ]);
    expect(article.inlineImages).toEqual([SUBSTACK_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(SUBSTACK_TITLE);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.subscribe-widget')).toBeNull();
    expect(body.querySelector('.comments')).toBeNull();
    expect(body.querySelector('.footer')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('海外长文：Medium', () => {
  it('标题/作者/日期/富文本/代码/表格/图片齐全，分享条、相关推荐与站点头隔离', async () => {
    const article = expectArticle(await extractPublishing(buildMediumPage(), PUBLISHING_URLS.medium));
    expect(article.title).toBe(MEDIUM_TITLE);
    expect(article.author).toBe(MEDIUM_AUTHOR);
    expect(article.published_at).toBe(MEDIUM_PUBLISHED);
    expect(article.markdown).toContain('第一段正文：把网页保存为可离线阅读的条目。');
    expect(article.markdown).toContain(MEDIUM_IMAGE);
    expect(article.markdown).toContain('图注：合成配图。');
    expect(article.markdown).toContain('## 示例小节');
    expect(article.markdown).toContain('强调');
    expect(article.markdown).toContain('加粗');
    expect(article.markdown).toContain('const cached = await cache.get(key);\nreturn cached ?? null;');
    expect(article.markdown).toContain('本地缓存');
    expectOrder(article.markdown, [
      '第一段正文',
      MEDIUM_IMAGE,
      '图注：合成配图',
      '## 示例小节',
      '强调',
      'const cached',
      '本地缓存',
    ]);
    expectAbsent(article.markdown, [
      'Claps 12',
      'Share',
      'More from Alice',
      '相关推荐噪音',
      'Medium',
    ]);
    expect(article.inlineImages).toEqual([MEDIUM_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(MEDIUM_TITLE);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.site-header')).toBeNull();
    expect(body.querySelector('.story-footer')).toBeNull();
    expect(body.querySelector('.post-actions')).toBeNull();
    expect(body.querySelector('.related-stories')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('灵感组件站：21st.dev', () => {
  it('标题/作者/日期/描述/关键词/代码/安装命令/图片齐全，站点头侧栏相关推荐隔离', async () => {
    const article = expectArticle(
      await extractPublishing(buildTwentyFirstPage(), PUBLISHING_URLS.twentyfirst),
    );
    expect(article.title).toBe(TWENTYFIRST_TITLE);
    expect(article.author).toBe(TWENTYFIRST_AUTHOR);
    expect(article.published_at).toBe(TWENTYFIRST_PUBLISHED);
    expect(article.markdown).toContain('一个用于展示发光卡片效果的示例组件。');
    expect(article.markdown).toContain('React');
    expect(article.markdown).toContain('Tailwind');
    expect(article.markdown).toContain('TypeScript');
    expect(article.markdown).toContain('## Preview');
    expect(article.markdown).toContain(TWENTYFIRST_PREVIEW);
    expect(article.markdown).toContain('export function GlowCard()');
    expect(article.markdown).toContain('npx shadcn@latest add glow-card');
    expect(article.markdown).toContain('使用提示：保留发光边框与暗色背景');
    expectAbsent(article.markdown, [
      'Categories: Hero',
      '相关组件推荐噪音',
      '21st.dev footer',
    ]);
    expect(article.inlineImages).toEqual([TWENTYFIRST_PREVIEW]);
    expect(markdownImageTargets(article.markdown)).toEqual([TWENTYFIRST_PREVIEW]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(TWENTYFIRST_TITLE);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.site-header')).toBeNull();
    expect(body.querySelector('.sidebar')).toBeNull();
    expect(body.querySelector('.related-components')).toBeNull();
    expect(body.querySelector('.site-footer')).toBeNull();
    expect(body.querySelector('.component-author')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});
