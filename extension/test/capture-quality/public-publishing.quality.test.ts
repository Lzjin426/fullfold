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
  SUBSTACK_REAL_AUTHOR,
  SUBSTACK_REAL_PUBLISHED,
  SUBSTACK_REAL_TITLE,
  SUBSTACK_TITLE,
  TWENTYFIRST_AUTHOR,
  TWENTYFIRST_PREVIEW,
  TWENTYFIRST_PUBLISHED,
  TWENTYFIRST_TITLE,
  buildMdnModernPage,
  buildMdnPage,
  buildMediumPage,
  buildSubstackPage,
  buildSubstackRealPage,
  buildTwentyFirstPage,
} from './public-publishing-fixtures';
import {
  GITHUB_README_IMAGE,
  MULTISITE2_URLS,
  buildGithubIssuePage,
  buildGithubRepoPage,
} from './multisite2-fixtures';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';

async function extractPublishing(html: string, url: string) {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false });
}

function snapshotOf(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

describe('技术站：GitHub 仓库 README（复用 main githubSiteAdapter 与真实页结构）', () => {
  it('标题/作者/Topics/Star/语言与 README 代码/表格/引用/图片完整，导航、侧栏与页脚隔离', async () => {
    const article = expectArticle(
      await extractPublishing(buildGithubRepoPage(), MULTISITE2_URLS.githubRepo),
    );
    expect(article.title).toBe('fullfold-demo');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBeNull();
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.githubRepo);
    expect(article.excerpt ?? '').toContain('本地优先的示例剪藏工具');
    expect(article.markdown).toContain('仓库：alice/fullfold-demo');
    expect(article.markdown).toContain('Topics：clipper, rust');
    expect(article.markdown).toContain('Stars：12.3k');
    expect(article.markdown).toContain('语言：TypeScript');
    expect(article.markdown).toContain('本地优先的示例剪藏工具');
    expect(article.markdown).toContain('## 安装');
    expect(article.markdown).toContain('```shell');
    expect(article.markdown).toContain('npm install fullfold-demo');
    expect(article.markdown).toContain('```ts');
    expect(article.markdown).toContain('const app = createApp({ local: true });');
    expect(article.markdown).toContain('console.log(app);');
    expect(article.markdown).toContain('- 本地优先');
    expect(article.markdown).toContain('> 不联网也能用。');
    expect(article.markdown).toContain(GITHUB_README_IMAGE);
    expectAbsent(article.markdown, [
      '顶部导航',
      '侧栏推荐内容',
      'Report repository',
      '相关推荐仓库',
      '页脚杂讯',
      '复制代码',
    ]);
    expect(article.inlineImages).toContain(GITHUB_README_IMAGE);
    expect(article.inlineImages).not.toContain('https://github.com/social-card.png');
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('fullfold-demo');
    expect(snapshot).toContain(GITHUB_README_IMAGE);
    expectAbsent(snapshot, ['顶部导航', '侧栏推荐内容', '相关推荐仓库', '页脚杂讯']);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('GitHub Issue 页：主帖与评论按楼层保留，不串楼且隔离侧栏/页脚/发布操作（main 真实结构）', async () => {
    const article = expectArticle(
      await extractPublishing(buildGithubIssuePage(), MULTISITE2_URLS.githubIssue),
    );
    expect(article.title).toBe('示例 Issue：离线快照丢失代码高亮');
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.githubIssue);
    expect(article.markdown).toContain('主帖第一段：复现步骤。');
    expect(article.markdown).toContain('```bash');
    expect(article.markdown).toContain('fullfold-cli export --format md');
    expect(article.markdown).toContain('评论一：我这边也复现了');
    expect(article.markdown).toContain('评论二：修复已在 PR #43 合并。');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-01');
    expectAbsent(article.markdown, [
      '顶部导航',
      '侧栏指派信息',
      '相关推荐 Issue 噪声',
      '页脚噪声',
      '评论编辑器占位',
      'New issue',
      'Subscribe',
    ]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('主帖第一段：复现步骤。');
    expect(snapshot).toContain('评论二：修复已在 PR #43 合并。');
    expectAbsent(snapshot, ['顶部导航', '侧栏指派信息', '页脚噪声']);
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

describe('技术文档：MDN（真实 `main#content.layout__content` 结构）', () => {
  it('正文/代码/表格/链接/图片完整，右侧 TOC、调查条、懒加载兼容表与页脚隔离', async () => {
    const article = expectArticle(await extractPublishing(buildMdnModernPage(), PUBLISHING_URLS.mdn));
    expect(article.title).toBe(MDN_TITLE);
    expect(article.published_at).toBe(MDN_PUBLISHED);
    expect(article.markdown).toContain('The Fetch API provides an interface for fetching resources across the network.');
    expect(article.markdown).toContain('Concepts and usage');
    expect(article.markdown).toContain('Request');
    expect(article.markdown).toContain('Response');
    expect(article.markdown).toContain('const response = await fetch(url);\nconst data = await response.json();');
    expect(article.markdown).toContain(MDN_IMAGE);
    expect(article.markdown).toContain('请求与响应流程示意。');
    expect(article.markdown).toContain('Interfaces');
    expect(article.markdown).toContain('Window.fetch()');
    expect(article.markdown).toContain('Specifications');
    expect(article.markdown).toContain('Fetch Standard');
    expectOrder(article.markdown, [
      'The Fetch API provides an interface',
      'Concepts and usage',
      'const response = await fetch(url);',
      MDN_IMAGE,
      'Interfaces',
      'Window.fetch()',
      'Specifications',
      'Fetch Standard',
    ]);
    expectAbsent(article.markdown, [
      '调查问卷噪声',
      '目录噪声',
      '侧栏推广噪声',
      'In this article',
      'Was this page helpful?',
      'Enable JavaScript to view this browser compatibility table.',
      'MDN 页脚噪声',
      'References',
      'Get to know MDN better',
      'HTML 站点菜单噪声',
      '面包屑导航噪声',
      '左侧导航噪声',
      'Using the Fetch API',
      'Mozilla careers',
      'Portions of this content',
    ]);
    expect(article.inlineImages).toEqual([MDN_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(MDN_TITLE);
    expect(snapshot).toContain('Fetch Standard');
    expect(snapshot).toContain('const response = await fetch(url);');
    expect(snapshot).toContain('Window.fetch()');
    expectAbsent(snapshot, [
      'Get to know MDN better',
      'HTML 站点菜单噪声',
      '面包屑导航噪声',
      '左侧导航噪声',
      'Using the Fetch API',
      'Mozilla careers',
      'Portions of this content',
    ]);
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('main#content')).not.toBeNull();
    expect(body.querySelector('main#content table.standard-table')).not.toBeNull();
    expect(body.querySelector('main#content .heading-anchor')).not.toBeNull();
    // 真实页站点外壳：顶部横幅、header 巨菜单、左侧导航、面包屑、页脚全部剔除。
    expect(body.querySelector('.page-layout__banner')).toBeNull();
    expect(body.querySelector('mdn-placement-top')).toBeNull();
    expect(body.querySelector('.page-layout__header')).toBeNull();
    expect(body.querySelector('nav.navigation')).toBeNull();
    expect(body.querySelector('.navigation__menu')).toBeNull();
    expect(body.querySelector('nav.menu')).toBeNull();
    expect(body.querySelector('mdn-search-modal')).toBeNull();
    expect(body.querySelector('.breadcrumbs-bar')).toBeNull();
    expect(body.querySelector('mdn-toggle-sidebar')).toBeNull();
    expect(body.querySelector('aside.layout__left-sidebar')).toBeNull();
    expect(body.querySelector('#main-sidebar')).toBeNull();
    expect(body.querySelector('nav.left-sidebar')).toBeNull();
    expect(body.querySelector('.page-layout__footer')).toBeNull();
    expect(body.querySelector('footer.footer')).toBeNull();
    expect(body.querySelector('mdn-placement-bottom')).toBeNull();
    expect(body.querySelector('.layout__right-sidebar')).toBeNull();
    expect(body.querySelector('mdn-survey')).toBeNull();
    expect(body.querySelector('mdn-compat-table-lazy')).toBeNull();
    expect(body.querySelector('.article-footer')).toBeNull();
    expect(body.querySelector('.page-footer')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('真实页站点外壳（header 巨菜单/左侧栏/页脚）不进快照，正文/表格/链接/代码保留', async () => {
    const html = buildMdnModernPage();
    // 真实 MDN DOM 为 `header.page-layout__header` + `.navigation/.menu`、
    // `aside.layout__left-sidebar#main-sidebar`、`footer.footer` 外层。
    expect(html).toContain('<header class="page-layout__header">');
    expect(html).toContain('<nav class="navigation"');
    expect(html).toContain('<nav class="menu">');
    expect(html).toContain('<aside class="layout__left-sidebar" id="main-sidebar">');
    expect(html).toContain('<footer class="footer">');
    const article = expectArticle(await extractPublishing(html, PUBLISHING_URLS.mdn));
    const snapshot = article.snapshotHtml ?? '';
    const body = snapshotOf(snapshot).body;
    for (const chrome of [
      '.page-layout__header',
      'nav.navigation',
      '.navigation__menu',
      'nav.menu',
      '.breadcrumbs-bar',
      'aside.layout__left-sidebar',
      '#main-sidebar',
      'nav.left-sidebar',
      '.page-layout__footer',
      'footer.footer',
      '.page-layout__banner',
    ]) {
      expect(body.querySelector(chrome), chrome).toBeNull();
    }
    const main = body.querySelector('main#content');
    expect(main).not.toBeNull();
    expect(main?.querySelector('h1')?.textContent).toContain(MDN_TITLE);
    expect(main?.querySelector('h2#concepts_and_usage')?.textContent).toContain(
      'Concepts and usage',
    );
    expect(main?.querySelector('pre code')?.textContent).toContain(
      'const response = await fetch(url);',
    );
    expect(main?.querySelector('table.standard-table')).not.toBeNull();
    expect(main?.querySelector('a[href="/en-US/docs/Web/API/Request"]')?.textContent).toContain(
      'Request',
    );
    expect(main?.querySelector('a[href="https://fetch.spec.whatwg.org/"]')?.textContent).toContain(
      'Fetch Standard',
    );
    expect(article.markdown).toContain('Concepts and usage');
    expect(article.markdown).toContain('const response = await fetch(url);');
    expect(article.markdown).toContain('Fetch Standard');
    expect(article.markdown).toContain('/en-US/docs/Web/API/Request');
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

  it('真实哈希类名页面：无 .post-author 时从 meta author 取作者，正文/日期/快照不受影响', async () => {
    const article = expectArticle(
      await extractPublishing(buildSubstackRealPage('meta'), PUBLISHING_URLS.substack),
    );
    expect(article.title).toBe(SUBSTACK_REAL_TITLE);
    expect(article.author).toBe(SUBSTACK_REAL_AUTHOR);
    expect(article.published_at).toBe(SUBSTACK_REAL_PUBLISHED);
    expect(article.markdown).toContain('真实 Substack 页面把作者放在 meta 标签');
    expect(article.markdown).toContain('第二段正文应保持可读');
    expectAbsent(article.markdown, ['Subscribe to On Substack', '分享与点赞']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(SUBSTACK_REAL_TITLE);
    expect(snapshotOf(snapshot).body.querySelector('.subscribe-widget')).toBeNull();
  });

  it('无 meta author 时回退 JSON-LD author，不把订阅组件当作者', async () => {
    const article = expectArticle(
      await extractPublishing(buildSubstackRealPage('jsonld'), PUBLISHING_URLS.substack),
    );
    expect(article.author).toBe(SUBSTACK_REAL_AUTHOR);
    expect(article.published_at).toBe(SUBSTACK_REAL_PUBLISHED);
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
