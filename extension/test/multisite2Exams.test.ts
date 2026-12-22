// @vitest-environment jsdom
/**
 * 第 5 批多网站深度适配黑盒考卷（方案写死，不删减/不放水）：
 * 1. GitHub 仓库与 Issue 洁净提取；
 * 2. Pinterest 优先高清原图链接升级（悬停按钮 + 单图定向提取，严禁整板）；
 * 3. 分站开关即时隔离生效（关闭 zhihu 不挂载按钮，开启的 github 正常挂载）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import {
  handleInlineStorageChange,
  installInlineButtons,
  uninstallInlineButtons,
} from '../src/content/inlineButtons';
import {
  GITHUB_ISSUE_IMAGE,
  GITHUB_README_IMAGE,
  MULTISITE2_URLS,
  PINTEREST_CARD_B_ORIGINAL,
  PINTEREST_CARD_ORIGINAL,
  PINTEREST_DETAIL_ORIGINAL,
  buildGithubIssuePage,
  buildGithubRepoPage,
  buildPinterestCardsHtml,
  buildPinterestDetailHtml,
  buildZhihuAnswerPage,
} from './capture-quality/multisite2-fixtures';

const sent: Array<Record<string, unknown>> = [];
let stored: Record<string, unknown> = {};
let storageListeners: Set<(...args: unknown[]) => void> = new Set();
let sendReply: (message: Record<string, unknown>) => Record<string, unknown> | Promise<Record<string, unknown>> = () => ({
  ok: true,
  outcome: 'saved',
});

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        return await sendReply(message);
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
        set: async (values: Record<string, unknown>) => {
          Object.assign(stored, values);
        },
      },
      onChanged: {
        addListener: (fn: (...args: unknown[]) => void) => storageListeners.add(fn),
        removeListener: (fn: (...args: unknown[]) => void) => storageListeners.delete(fn),
      },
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

function mark(doc: Document, selector: string): string {
  const target = doc.querySelector(selector);
  if (!target) throw new Error(`missing target ${selector}`);
  target.setAttribute('data-fullfold-inline-target', 'tok');
  return '[data-fullfold-inline-target="tok"]';
}

function hosts(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-fullfold-inline-host]'));
}

function buttonOf(host: Element): HTMLButtonElement {
  const btn = host.shadowRoot?.querySelector<HTMLButtonElement>('.ff-inline-btn');
  if (!btn) throw new Error('missing inline button');
  return btn;
}

beforeEach(() => {
  sent.length = 0;
  stored = {};
  storageListeners = new Set();
  sendReply = () => ({ ok: true, outcome: 'saved' });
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
  document.getElementById('fullfold-content-root')?.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  document.body.className = '';
  document.body.removeAttribute('style');
  delete document.documentElement.dataset.theme;
});

describe('考卷 1：GitHub 仓库与 Issue 洁净提取', () => {
  it('仓库页：标题/简介/Topics/Star/语言与完整 README（代码块语言、配图、结构），无导航侧栏页脚杂讯', async () => {
    const doc = parse(buildGithubRepoPage());
    const result = await runInlineExtraction(doc, window, {
      site: 'github',
      kind: 'github-repo',
      selector: 'main',
      pageUrl: MULTISITE2_URLS.githubRepo,
      pageTitle: 'alice/fullfold-demo: 本地优先的示例剪藏工具',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('fullfold-demo');
    expect(article.author).toBe('alice');
    expect(article.site).toBe('github.com');
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.githubRepo);
    expect(article.excerpt ?? '').toContain('本地优先的示例剪藏工具');
    expect(article.markdown).toContain('本地优先的示例剪藏工具');
    expect(article.markdown).toContain('clipper');
    expect(article.markdown).toContain('rust');
    expect(article.markdown).toContain('12.3k');
    expect(article.markdown).toContain('TypeScript');
    // README 正文结构：标题、段落、列表、引用、代码块语言与配图完整。
    expect(article.markdown).toContain('## 安装');
    expect(article.markdown).toContain('```shell');
    expect(article.markdown).toContain('npm install fullfold-demo');
    expect(article.markdown).toContain('## 用法');
    expect(article.markdown).toContain('```ts');
    expect(article.markdown).toContain('const app = createApp({ local: true });');
    expect(article.markdown).toContain('console.log(app);');
    expect(article.markdown).toContain('- 本地优先');
    expect(article.markdown).toContain('> 不联网也能用。');
    expect(article.markdown).toContain(GITHUB_README_IMAGE);
    expect(article.inlineImages).toContain(GITHUB_README_IMAGE);
    expect(article.inlineImages).not.toContain('https://github.com/social-card.png');
    // 顶部导航、侧栏推荐、页脚杂讯与 README 内复制按钮不得进入正文或快照。
    for (const noise of ['顶部导航', '侧栏推荐内容', 'Report repository', '相关推荐仓库', '页脚杂讯', '复制代码']) {
      expect(article.markdown).not.toContain(noise);
      expect(article.snapshotHtml ?? '').not.toContain(noise);
    }
    expect(article.snapshotHtml ?? '').toContain(GITHUB_README_IMAGE);
  });

  it('Issue 页：主帖与关键评论结构完整、不串楼，无侧栏/顶部导航/页脚杂讯', async () => {
    const doc = parse(buildGithubIssuePage());
    const result = await runInlineExtraction(doc, window, {
      site: 'github',
      kind: 'github-issue',
      selector: 'main',
      pageUrl: MULTISITE2_URLS.githubIssue,
      pageTitle: '示例 Issue：离线快照丢失代码高亮 · Issue #42 · alice/fullfold-demo',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('示例 Issue：离线快照丢失代码高亮');
    expect(article.site).toBe('github.com');
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.githubIssue);
    expect(article.markdown).toContain('主帖第一段：复现步骤。');
    expect(article.markdown).toContain('```bash');
    expect(article.markdown).toContain('fullfold-cli export --format md');
    expect(article.markdown).toContain(GITHUB_ISSUE_IMAGE);
    expect(article.markdown).toContain('评论一：我这边也复现了');
    expect(article.markdown).toContain('```ts');
    expect(article.markdown).toContain('const fixed = true;');
    expect(article.markdown).toContain('评论二：修复已在 PR #43 合并。');
    // 主帖与每条评论的楼层信息按顺序出现，作者与正文不串楼。
    const aliceAt = article.markdown.indexOf('alice');
    const mainAt = article.markdown.indexOf('主帖第一段：复现步骤。');
    const bobAt = article.markdown.indexOf('bob');
    const comment1At = article.markdown.indexOf('评论一：我这边也复现了');
    const carolAt = article.markdown.indexOf('carol');
    const comment2At = article.markdown.indexOf('评论二：修复已在 PR #43 合并。');
    expect(aliceAt).toBeGreaterThanOrEqual(0);
    expect(aliceAt).toBeLessThan(mainAt);
    expect(mainAt).toBeLessThan(bobAt);
    expect(bobAt).toBeLessThan(comment1At);
    expect(comment1At).toBeLessThan(carolAt);
    expect(carolAt).toBeLessThan(comment2At);
    expect(article.inlineImages).toContain(GITHUB_ISSUE_IMAGE);
    for (const noise of [
      '顶部导航',
      '侧栏指派信息',
      '相关推荐 Issue 噪声',
      '页脚噪声',
      '评论编辑器占位',
      'New issue',
      'Subscribe',
    ]) {
      expect(article.markdown).not.toContain(noise);
      expect(article.snapshotHtml ?? '').not.toContain(noise);
    }
    expect(article.snapshotHtml ?? '').toContain('主帖第一段：复现步骤。');
    expect(article.snapshotHtml ?? '').toContain('评论二：修复已在 PR #43 合并。');
  });
});

describe('考卷 2：Pinterest 优先高清原图链接升级', () => {
  it('卡片悬停按钮：从 /236x/、/564x/ 与原图候选中解析最高清 /originals/，保留来源页 URL 且不整板抓取', async () => {
    document.body.innerHTML = buildPinterestCardsHtml();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestBoard });
    const cardA = document.querySelector<HTMLElement>('#pin-card-a')!;
    const cardB = document.querySelector<HTMLElement>('#pin-card-b')!;
    const hostA = cardA.querySelector<HTMLElement>('[data-fullfold-inline-host]');
    expect(hostA).not.toBeNull();
    expect(hostA!.getAttribute('data-fullfold-inline')).toBe('pinterest');
    expect(hostA!.getAttribute('data-ff-visible')).toBe('false');
    expect(cardB.querySelector('[data-fullfold-inline-host]')).not.toBeNull();
    cardA.dispatchEvent(new MouseEvent('mouseenter'));
    expect(hostA!.getAttribute('data-ff-visible')).toBe('true');

    let marked: Element | null = null;
    sendReply = () => {
      marked = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    buttonOf(hostA!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'pinterest',
      kind: 'pinterest-card',
    });
    expect(marked).toBe(cardA);

    const doc = parse(buildPinterestCardsHtml());
    const selector = mark(doc, '#pin-card-a');
    const result = await runInlineExtraction(doc, window, {
      site: 'pinterest',
      kind: 'pinterest-card',
      selector,
      pageUrl: MULTISITE2_URLS.pinterestBoard,
      pageTitle: '家居装饰 | Pinterest',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.inlineImages).toEqual([PINTEREST_CARD_ORIGINAL]);
    expect(article.cover).toBe(PINTEREST_CARD_ORIGINAL);
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.pinterestPin);
    expect(article.markdown).toContain(PINTEREST_CARD_ORIGINAL);
    expect(article.markdown).not.toContain('/236x/');
    expect(article.markdown).not.toContain('/564x/');
    expect(article.markdown).not.toContain('avatar.jpg');
    // 只收被点的那张卡片，绝不把同板其它 pin 一并抓走。
    expect(article.markdown).not.toContain(PINTEREST_CARD_B_ORIGINAL);
    expect(article.inlineImages).not.toContain(PINTEREST_CARD_B_ORIGINAL);
    expect(article.inlineImages).toHaveLength(1);
  });

  it('详情页悬停按钮与定向提取同样升级 originals 并保留来源页 URL，排除相关推荐', async () => {
    document.body.innerHTML = buildPinterestDetailHtml();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestPin });
    const closeup = document.querySelector<HTMLElement>('[data-testid="pin-closeup"]')!;
    const host = closeup.querySelector<HTMLElement>('[data-fullfold-inline-host]');
    expect(host).not.toBeNull();
    expect(host!.getAttribute('data-fullfold-inline-kind')).toBe('pinterest-pin');
    expect(host!.getAttribute('data-ff-visible')).toBe('false');
    closeup.dispatchEvent(new MouseEvent('mouseenter'));
    expect(host!.getAttribute('data-ff-visible')).toBe('true');

    const doc = parse(buildPinterestDetailHtml());
    const result = await runInlineExtraction(doc, window, {
      site: 'pinterest',
      kind: 'pinterest-pin',
      selector: '[data-testid="pin-closeup"]',
      pageUrl: MULTISITE2_URLS.pinterestPin,
      pageTitle: '北欧风客厅灵感 | Pinterest',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.inlineImages).toEqual([PINTEREST_DETAIL_ORIGINAL]);
    expect(article.cover).toBe(PINTEREST_DETAIL_ORIGINAL);
    expect(article.sourceUrl).toBe(MULTISITE2_URLS.pinterestPin);
    expect(article.markdown).toContain('暖色木质与浅灰布艺的组合。');
    expect(article.markdown).not.toContain('related.jpg');
    expect(article.markdown).not.toContain('/236x/');
    expect(article.markdown).not.toContain('顶部导航');
    expect(article.markdown).not.toContain('页脚噪声');
  });
});

describe('考卷 3：分站开关即时隔离生效', () => {
  it('关闭 zhihu 开关后该站不挂载任何 Fullfold 按钮 DOM，而开启的 github 正常挂载', async () => {
    stored['Fullfold.inlineSave.zhihuEnabled'] = false;
    document.body.innerHTML = buildZhihuAnswerPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.zhihuAnswer });
    expect(document.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(0);
    expect(document.querySelectorAll('[data-fullfold-inline-target]')).toHaveLength(0);

    uninstallInlineButtons();
    document.body.innerHTML = buildGithubRepoPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.githubRepo });
    const ghHosts = hosts();
    expect(ghHosts).toHaveLength(1);
    expect(ghHosts[0]!.getAttribute('data-fullfold-inline')).toBe('github');
    expect(ghHosts[0]!.getAttribute('data-fullfold-inline-kind')).toBe('github-repo');
    expect(ghHosts[0]!.closest('.pagehead-actions')).not.toBeNull();

    // 运行中把 zhihu 开关打开/关闭：挂载与彻底移除都必须即时生效。
    uninstallInlineButtons();
    document.body.innerHTML = buildZhihuAnswerPage();
    delete stored['Fullfold.inlineSave.zhihuEnabled'];
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.zhihuAnswer });
    expect(hosts().length).toBeGreaterThan(0);
    expect(hosts().every((host) => host.getAttribute('data-fullfold-inline') === 'zhihu')).toBe(true);
    handleInlineStorageChange(
      { 'Fullfold.inlineSave.zhihuEnabled': { oldValue: true, newValue: false } },
      'local',
    );
    expect(hosts()).toHaveLength(0);
    handleInlineStorageChange(
      { 'Fullfold.inlineSave.zhihuEnabled': { oldValue: false, newValue: true } },
      'local',
    );
    await vi.waitFor(() => expect(hosts().length).toBeGreaterThan(0));
  });
});
