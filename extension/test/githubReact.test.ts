// @vitest-environment jsdom
/**
 * GitHub 当前 React 页面（仓库 / Issue / PR）专项回归：
 * - 仓库：owner 取仓库作者而非最新提交 bot，Stars/主要语言/Topics 进入 content.md 与 snapshot；
 * - Issue：按钮挂在头部操作区（不回退页尾），作者取真实链接，aria 为「剪藏 Issue」；
 * - PR：按钮挂在 PR 头部且 aria 区分「剪藏 PR」，标题去作者/编号后缀，作者保留 [bot]，
 *   主帖依赖表保留 Markdown 表格（<markdown-accessiblity-table> 包装不压平）；
 * - 旧 DOM 结构（.pagehead-actions / .gh-header-actions）与无头部容器时不误注入页尾。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import { inlineButtonLabel } from '../src/lib/inlineClip';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import {
  installInlineButtons,
  uninstallInlineButtons,
} from '../src/content/inlineButtons';
import { parseGithubIssueContent } from '../src/lib/sites/github';

const REPO_URL = 'https://github.com/alice/fullfold-demo';
const ISSUE_URL = 'https://github.com/alice/fullfold-demo/issues/42';
const PR_URL = 'https://github.com/alice/fullfold-demo/pull/43';

const sent: Array<Record<string, unknown>> = [];
let stored: Record<string, unknown> = {};

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        return { ok: true, outcome: 'saved' };
      },
      onMessage: { addListener: () => undefined, removeListener: () => undefined },
    },
    storage: {
      local: {
        get: async (keys?: unknown) => {
          if (Array.isArray(keys)) {
            const picked: Record<string, unknown> = {};
            for (const key of keys) if (key in stored) picked[String(key)] = stored[String(key)];
            return picked;
          }
          return { ...stored };
        },
        set: async (values: Record<string, unknown>) => Object.assign(stored, values),
      },
      onChanged: { addListener: () => undefined, removeListener: () => undefined },
    },
  });
}

function rafPolyfill(): void {
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(Date.now()), 0);
    return 1;
  });
}

function parse(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function page(title: string, head: string, body: string): string {
  return `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>${title}</title>${head}</head><body>${body}</body></html>`;
}

function hosts(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-fullfold-inline-host]'));
}

function buttonOf(host: Element): HTMLButtonElement {
  const btn = host.shadowRoot?.querySelector<HTMLButtonElement>('.ff-inline-btn');
  if (!btn) throw new Error('missing inline button');
  return btn;
}

function buildReactRepoPage(): string {
  return page(
    'GitHub - alice/fullfold-demo: 本地优先的示例剪藏工具',
    `<meta property="og:description" content="本地优先的示例剪藏工具 - alice/fullfold-demo">`,
    `
    <header class="AppHeader"><nav>顶部导航噪音</nav></header>
    <div data-component="SplitPageLayout">
      <header data-component="SplitPageLayout.Header">
        <div id="repo-title-component">
          <div class="d-flex flex-items-center">
            <img data-component="Avatar" alt="alice" data-testid="github-avatar" />
            <div itemProp="name" data-testid="repo-name-wrapper" title="fullfold-demo">
              <strong><a data-testid="repo-name-link" href="/alice/fullfold-demo">fullfold-demo</a></strong>
            </div>
            <span data-testid="repo-visibility-label">Public</span>
          </div>
        </div>
        <div>
          <ul class="list-style-none d-flex Actions__zFJ2t2" data-testid="repo-header-actions">
            <li><a href="/login">Notifications</a></li>
            <li><a data-testid="fork-button" href="/login">Fork<span data-component="CounterLabel"><span>7.3k</span></span></a></li>
            <li><a data-testid="star-button" href="/login"><span data-component="text">Star<span data-component="CounterLabel"><span>12.3k</span></span><span class="prc-VisuallyHidden"> (12.3k)</span></span></a></li>
          </ul>
        </div>
      </header>
      <main>
        <div class="latest-commit">
          Latest commit
          <a data-hovercard-type="user" href="/apps/alice-automation">alice-automation[bot]</a>
        </div>
        <div class="sidebarSection__oqw6Y8">
          <h2>About</h2>
          <p class="description__ej4leF" data-component="Text">本地优先的示例剪藏工具。</p>
          <div data-component="TopicTag.Group">
            <a data-component="TopicTag" href="/topics/clipper">clipper</a>
            <a data-component="TopicTag" href="/topics/rust">rust</a>
          </div>
          <ul class="languageList__0mbjU5">
            <li class="languageListItem__Y9dtVH">
              <a class="languageLink__V8hWIO" href="/alice/fullfold-demo/search?l=typescript">
                <span class="languageName__OweiHW" itemprop="keywords">TypeScript</span>
                <span>93.2%</span>
              </a>
            </li>
            <li class="languageListItem__Y9dtVH">
              <a class="languageLink__V8hWIO" href="/alice/fullfold-demo/search?l=html">
                <span class="languageName__OweiHW" itemprop="keywords">HTML</span>
                <span>6.8%</span>
              </a>
            </li>
          </ul>
        </div>
        <article class="markdown-body entry-content">
          <h1>fullfold-demo</h1>
          <p>本地优先的<strong>示例</strong>剪藏工具。</p>
          <h2>安装</h2>
          <div class="highlight highlight-source-shell"><pre><span>npm</span> install fullfold-demo</pre></div>
          <pre lang="ts"><code class="language-ts">const app = createApp({ local: true });</code></pre>
          <p><img src="https://raw.githubusercontent.com/alice/fullfold-demo/main/docs/demo.png" alt="演示截图" /></p>
          <ul><li>本地优先</li><li>可离线快照</li></ul>
          <blockquote><p>不联网也能用。</p></blockquote>
        </article>
      </main>
      <footer>页脚噪音</footer>
    </div>`,
  );
}

function buildReactIssuePage(): string {
  return page(
    '示例 Issue：头部操作区 · Issue #42 · alice/fullfold-demo',
    `<meta property="og:title" content="示例 Issue：头部操作区 · Issue #42 · alice/fullfold-demo">`,
    `
    <header class="AppHeader"><nav>顶部导航噪音</nav></header>
    <main>
      <div aria-label="Header" role="region" data-testid="issue-header" class="headerRegion__itTtan">
        <div data-component="PageHeader" class="prc-PageHeader-PageHeader-YLwBQ">
          <div data-component="TitleArea">
            <h1 data-component="PH_Title">
              <bdi class="markdown-title issueTitle__zprx8E" data-testid="issue-title">示例 Issue：头部操作区</bdi>
              <span class="issueNumberText__ZPJKLj"> #42</span>
            </h1>
          </div>
          <div data-component="PageHeader.ContextAreaActions" data-hidden-regular="true">
            <div class="menuActionsContainer__S_GMw3">Responsive 占位</div>
          </div>
          <div data-component="PH_Actions" class="PageHeader_Actions_viewport__Z5e1u6">
            <div class="menuActionsContainer__S_GMw3">
              <div class="buttonContainer__vr9aLP"><a href="/login">New issue</a></div>
              <button type="button" aria-label="Copy link">copy</button>
            </div>
          </div>
        </div>
      </div>
      <div data-testid="issue-viewer-issue-container">
        <div data-testid="issue-body" class="react-issue-body">
          <div class="headerRow__U6n1NK">
            <div class="activityHeader__V45NcJ">
              <a class="authorLoginLink__51Riy1" href="https://github.com/bob" data-testid="issue-body-header-author">Bob Builder (bob)</a>
              <a href="/alice/fullfold-demo/issues/42#issue-1" data-testid="issue-body-header-link">
                <relative-time class="RelativeTime__isT-DQ">on Dec 23, 2026</relative-time>
              </a>
            </div>
          </div>
          <div data-testid="markdown-body" class="markdown-body">
            <div class="markdown-body safe-html-box__Uwc6Al">
              <h3 dir="auto">Feature Request</h3>
              <p>主帖第一段：复现步骤。</p>
              <ul><li>列表一</li><li>列表二</li></ul>
            </div>
          </div>
        </div>
      </div>
      <div data-testid="issue-viewer-comments-container" class="react-comments-container">
        <ol id="issue-timeline" data-testid="issue-timeline-container">
          <li>
            <div data-testid="comment-viewer-outer-box-IC_test" class="IssueCommentContent__ViXx9n">
              <div data-testid="comment-header" class="ActivityHeaderContainer__sf0_ID">
                <div class="CommentHeaderContentContainer__qvr9Sa">
                  <div class="TitleContainer__9rC_Bh">
                    <a class="AuthorName__V4JPE4 AuthorLink__aW5AQQ" href="/carol">Carol C (carol)</a>
                  </div>
                  <relative-time datetime="2026-12-23T10:00:00Z">on Dec 23, 2026</relative-time>
                </div>
              </div>
              <div class="Body__scgEjp IssueCommentBody__DGWd7U">
                <div data-testid="markdown-body" class="markdown-body">
                  <p>React 评论内容保留。</p>
                </div>
              </div>
            </div>
          </li>
        </ol>
      </div>
      <div class="page-tail-noise">页尾占位</div>
    </main>`,
  );
}

function buildReactPrPage(): string {
  return page(
    'chore(deps): bump dependencies by alice-automation[bot] · Pull Request #43 · alice/fullfold-demo',
    `<meta property="og:title" content="chore(deps): bump dependencies by alice-automation[bot] · Pull Request #43 · alice/fullfold-demo">`,
    `
    <header class="AppHeader"><nav>顶部导航噪音</nav></header>
    <main>
      <div data-telemetry-action="pull_requests.header.region">
        <div data-component="PageHeader" class="prc-PageHeader-PageHeader-YLwBQ">
          <div data-component="TitleArea">
            <div class="titleWithAction__ouGvRe">
              <h1 data-component="Heading">
                <span class="markdownTitle__jQX53G" data-component="Text">chore(deps): bump dependencies</span>
                <span class="sr-only"> - #43</span>
              </h1>
              <span class="titleSuffix__ZhvAF5"><span>#43</span></span>
            </div>
          </div>
          <div class="prc-PageHeader-Actions-wawWm d-none" data-component="PH_Actions"></div>
          <div data-component="PageHeader.Description">
            <div class="d-flex width-full flex-items-start">
              <span data-component="StateLabel">Open</span>
              <div class="flex-1">
                <a class="text-bold prc-Link-Link-9ZwDx" href="/alice-automation[bot]">alice-automation[bot]</a>
                wants to merge 1 commit into main
              </div>
            </div>
          </div>
          <div data-component="PH_Navigation" class="prc-PageHeader-Navigation--uLav">
            <div class="rightContentWrapper__DE7XPN">
              <div class="d-flex"><span>+3</span><span>-3</span></div>
            </div>
            <nav aria-label="Pull request navigation">Conversation</nav>
          </div>
        </div>
      </div>
      <div class="pull-discussion-timeline js-pull-discussion-timeline">
        <div class="TimelineItem js-comment-container">
          <div class="timeline-comment-group">
            <div class="timeline-comment">
              <div class="timeline-comment-header">
                <strong>
                  <a class="author Link--primary" href="/apps/alice-automation">alice-automation</a>
                  <span class="Label Label--secondary">Bot</span>
                </strong>
                commented
                <relative-time datetime="2026-12-23T09:02:07Z">Dec 23, 2026</relative-time>
              </div>
              <div class="comment-body markdown-body js-comment-body">
                <markdown-accessiblity-table>
                  <table role="table">
                    <thead>
                      <tr><th>Package</th><th>Old</th><th>New</th><th>Published</th><th>Downloads, last 7 days</th><th>Reason</th></tr>
                    </thead>
                    <tbody>
                      <tr><td>hono</td><td>4.13.16</td><td>4.13.27</td><td>2026-12-14</td><td>25,393,176</td><td>low: <a href="https://github.com/advisories/GHSA-example">GHSA-example</a></td></tr>
                    </tbody>
                  </table>
                </markdown-accessiblity-table>
              </div>
            </div>
          </div>
        </div>
        <div class="TimelineItem js-comment-container">
          <div class="timeline-comment">
            <div class="timeline-comment-header">
              <a class="author" href="/bob">bob</a>
              commented
              <relative-time datetime="2026-12-23T10:00:00Z">Dec 23, 2026</relative-time>
            </div>
            <div class="comment-body markdown-body js-comment-body">
              <p>评论保留：24145 passed, 755 skipped。</p>
            </div>
          </div>
        </div>
      </div>
      <div class="page-tail-noise">页尾占位</div>
    </main>`,
  );
}

beforeEach(() => {
  sent.length = 0;
  stored = {};
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  document.body.className = '';
  document.body.removeAttribute('style');
  delete document.documentElement.dataset.theme;
  installChrome();
  rafPolyfill();
});

afterEach(() => {
  uninstallInlineButtons();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.head.innerHTML = '';
  document.body.innerHTML = '';
});

describe('GitHub 当前 React 页面适配', () => {
  it('仓库页：owner 取仓库作者，Stars/语言/Topics 同时进入 content.md 与 snapshot', async () => {
    const result = await runInlineExtraction(parse(buildReactRepoPage()), window, {
      site: 'github',
      kind: 'github-repo',
      selector: 'main',
      pageUrl: REPO_URL,
      pageTitle: 'GitHub - alice/fullfold-demo: 本地优先的示例剪藏工具',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('fullfold-demo');
    expect(article.author).toBe('alice');
    expect(article.markdown).toContain('作者：alice');
    expect(article.markdown).toContain('Stars：12.3k');
    expect(article.markdown).toContain('语言：TypeScript');
    expect(article.markdown).toContain('Topics：clipper, rust');
    expect(article.markdown).toContain('## 安装');
    expect(article.markdown).toContain('```shell');
    expect(article.markdown).toContain('```ts');
    expect(article.markdown).toContain('本地优先的**示例**剪藏工具');
    expect(article.markdown).not.toContain('alice-automation[bot]');
    expect(article.snapshotHtml ?? '').toContain('alice');
    expect(article.snapshotHtml ?? '').toContain('Stars 12.3k');
    expect(article.snapshotHtml ?? '').toContain('语言 TypeScript');
    expect(article.snapshotHtml ?? '').toContain('>clipper<');
    expect(article.snapshotHtml ?? '').toContain('>rust<');
    for (const noise of ['顶部导航噪音', '页尾噪音', 'alice-automation[bot]']) {
      expect(article.markdown).not.toContain(noise);
      expect(article.snapshotHtml ?? '').not.toContain(noise);
    }
  });

  it('Issue 新 React DOM：按钮挂头部操作区（不落 main 页尾），作者/日期/评论正确，aria 为剪藏 Issue', async () => {
    document.body.innerHTML = buildReactIssuePage();
    await installInlineButtons({ listenStorage: false, url: ISSUE_URL });
    const list = hosts();
    expect(list).toHaveLength(1);
    const host = list[0]!;
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('github-issue');
    expect(host.closest('[data-testid="issue-header"]')).not.toBeNull();
    expect(host.closest('[data-component="PH_Actions"]')).not.toBeNull();
    expect(host.closest('.page-tail-noise')).toBeNull();
    expect(buttonOf(host).getAttribute('aria-label')).toBe('剪藏 Issue 到 Fullfold');

    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'github',
      kind: 'github-issue',
    });

    const parsed = parseGithubIssueContent(parse(buildReactIssuePage()), ISSUE_URL)!;
    expect(parsed.title).toBe('示例 Issue：头部操作区');
    expect(parsed.author).toBe('bob');
    expect(parsed.publishedAt).toBe('2026-12-23');
    expect(parsed.main?.body.markdown).toContain('主帖第一段：复现步骤。');
    expect(parsed.main?.body.markdown).not.toContain('New issue');
    expect(parsed.comments).toHaveLength(1);
    expect(parsed.comments[0]?.author).toBe('carol');
    const ogOnlyIssue = buildReactIssuePage().replace(
      /<bdi[^>]*data-testid="issue-title"[^>]*>[\s\S]*?<\/bdi>/,
      '',
    );
    expect(parseGithubIssueContent(parse(ogOnlyIssue), ISSUE_URL)?.title).toBe(
      '示例 Issue：头部操作区',
    );
    expect(parsed.comments[0]?.publishedAt).toBe('2026-12-23');
    expect(parsed.comments[0]?.body.markdown).toContain('React 评论内容保留。');
  });

  it('PR 新 React DOM：头部按钮 + 剪藏 PR aria，标题清洗、[bot] 作者与依赖表表格保留', async () => {
    const doc = parse(buildReactPrPage());
    const parsed = parseGithubIssueContent(doc, PR_URL)!;
    expect(parsed.ref.kind).toBe('pr');
    expect(parsed.title).toBe('chore(deps): bump dependencies');
    expect(parsed.author).toBe('alice-automation[bot]');
    expect(parsed.publishedAt).toBe('2026-12-23');
    expect(parsed.main?.body.markdown).toContain('| Package | Old | New | Published | Downloads, last 7 days | Reason |');
    expect(parsed.main?.body.markdown).toContain('| --- | --- | --- | --- | --- | --- |');
    expect(parsed.main?.body.markdown).toContain('| hono | 4.13.16 | 4.13.27 | 2026-12-14 | 25,393,176 | low: [GHSA-example](https://github.com/advisories/GHSA-example) |');
    expect(parsed.comments).toHaveLength(1);
    expect(parsed.comments[0]?.author).toBe('bob');
    expect(parsed.comments[0]?.body.markdown).toContain('评论保留：24145 passed, 755 skipped。');

    const result = await runInlineExtraction(parse(buildReactPrPage()), window, {
      site: 'github',
      kind: 'github-pr',
      selector: 'main',
      pageUrl: PR_URL,
      pageTitle: 'PR',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('chore(deps): bump dependencies');
    expect(result.article.author).toBe('alice-automation[bot]');
    expect(result.article.markdown).toContain('# chore(deps): bump dependencies');
    expect(result.article.markdown).not.toContain('Pull Request #43');
    expect(result.article.markdown).toContain('## 评论');
    expect(result.article.snapshotHtml ?? '').toContain(
      '<title>chore(deps): bump dependencies</title>',
    );
    expect(result.article.snapshotHtml ?? '').not.toContain(
      '>chore(deps): bump dependencies by',
    );

    // 无标题节点时从 og:title 清洗 "by 作者 · Pull Request #43" 后缀。
    const ogOnly = buildReactPrPage().replace(/<h1[\s\S]*?<\/h1>/, '');
    const ogParsed = parseGithubIssueContent(parse(ogOnly), PR_URL)!;
    expect(ogParsed.title).toBe('chore(deps): bump dependencies');

    document.body.innerHTML = buildReactPrPage();
    await installInlineButtons({ listenStorage: false, url: PR_URL });
    const list = hosts();
    expect(list).toHaveLength(1);
    const host = list[0]!;
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('github-pr');
    expect(host.closest('[data-telemetry-action="pull_requests.header.region"]')).not.toBeNull();
    expect(host.closest('[data-component="PH_Navigation"]')).not.toBeNull();
    expect(host.closest('.page-tail-noise')).toBeNull();
    expect(buttonOf(host).getAttribute('aria-label')).toBe('剪藏 PR 到 Fullfold');
    expect(inlineButtonLabel('github', 'github-pr', 'idle')).toBe('剪藏 PR 到 Fullfold');
    expect(inlineButtonLabel('github', 'github-issue', 'idle')).toBe('剪藏 Issue 到 Fullfold');
    expect(inlineButtonLabel('github', 'github-repo', 'idle')).toBe('剪藏仓库到 Fullfold');
  });

  it('旧结构兼容：.gh-header-actions 仍可挂载，且 PR 区分说明；无头部操作容器时不注入页尾', async () => {
    document.body.innerHTML = page(
      'Old PR',
      '',
      `<div id="partial-discussion-header"><h1 class="gh-header-title"><bdi class="js-issue-title">旧结构 PR</bdi></h1><div class="gh-header-actions"><button>Subscribe</button></div></div><main><div class="page-tail-noise">页尾</div></main>`,
    );
    await installInlineButtons({ listenStorage: false, url: PR_URL });
    const oldHosts = hosts();
    expect(oldHosts).toHaveLength(1);
    expect(oldHosts[0]!.closest('.gh-header-actions')).not.toBeNull();
    expect(oldHosts[0]!.getAttribute('data-fullfold-inline-kind')).toBe('github-pr');
    expect(buttonOf(oldHosts[0]!).getAttribute('aria-label')).toBe('剪藏 PR 到 Fullfold');

    uninstallInlineButtons();
    document.body.innerHTML = page(
      'No actions',
      '',
      `<div class="gh-header"><h1>没有操作栏</h1></div><main><div data-testid="issue-body"><div class="markdown-body"><p>正文</p></div></div><div class="page-tail-noise">页尾</div></main>`,
    );
    await installInlineButtons({ listenStorage: false, url: ISSUE_URL });
    expect(hosts()).toHaveLength(0);
  });
});
