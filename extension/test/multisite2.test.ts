// @vitest-environment jsdom
/**
 * 第 5 批多网站深度适配回归：
 * - 站点 URL 识别与适配器注册（GitHub / Pinterest / B 站 / 公众号 / 知乎）；
 * - 5 站页内一键按钮挂载位置、原生风格变体与定向提取（含 B 站按需视频、公众号懒加载原图、
 *   知乎专栏话题/专栏名/作者与回答单楼隔离）；
 * - Pinterest 单图卡片升级 /originals/，严禁整板批量。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import { detectInlineSite } from '../src/lib/inlineClip';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import { findAdapter } from '../src/lib/sites/registry';
import { parsePinterestCard, upgradePinterestImageUrl } from '../src/lib/sites/pinterest';
import {
  handleInlineStorageChange,
  installInlineButtons,
  uninstallInlineButtons,
} from '../src/content/inlineButtons';
import {
  BILI2_VIDEO_AVATAR,
  BILI2_VIDEO_COVER,
  BILI2_VIDEO_MAIN_WORLD,
  GITHUB_README_IMAGE,
  MULTISITE2_URLS,
  WECHAT2_BODY_IMAGE,
  ZHIHU2_ANSWER_IMAGE,
  ZHIHU2_COLUMN_IMAGE,
  buildBilibiliVideoPage,
  buildGithubIssuePage,
  buildGithubRepoPage,
  buildPinterestCardsHtml,
  buildWechatArticlePage,
  buildZhihuAnswerPage,
  buildZhihuColumnPage,
} from './capture-quality/multisite2-fixtures';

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

describe('第 5 批站点识别与适配器注册', () => {
  it('GitHub 仓库 / Issue / PR 与保留路由；Pinterest / B 站 / 公众号 / 知乎内容页', () => {
    expect(detectInlineSite('https://github.com/alice/fullfold-demo')).toBe('github');
    expect(detectInlineSite('https://github.com/alice/fullfold-demo/issues/42')).toBe('github');
    expect(detectInlineSite('https://github.com/alice/fullfold-demo/pull/43')).toBe('github');
    expect(detectInlineSite('https://github.com/settings/profile')).toBeNull();
    expect(detectInlineSite('https://github.com/alice/fullfold-demo/issues')).toBeNull();
    expect(findAdapter(MULTISITE2_URLS.githubRepo)?.id).toBe('github');
    expect(findAdapter(MULTISITE2_URLS.githubIssue)?.id).toBe('github');

    expect(detectInlineSite(MULTISITE2_URLS.pinterestPin)).toBe('pinterest');
    expect(detectInlineSite(MULTISITE2_URLS.pinterestBoard)).toBe('pinterest');
    expect(detectInlineSite('https://www.pinterest.co.uk/alice/board/')).toBe('pinterest');

    expect(detectInlineSite(MULTISITE2_URLS.bilibiliVideo)).toBe('bilibili');
    expect(detectInlineSite('https://www.bilibili.com/read/cv123')).toBeNull();
    expect(detectInlineSite('https://www.bilibili.com/opus/123')).toBeNull();

    expect(detectInlineSite(MULTISITE2_URLS.wechatArticle)).toBe('wechat');
    expect(detectInlineSite('https://mp.weixin.qq.com/cgi-bin/home')).toBeNull();

    expect(detectInlineSite(MULTISITE2_URLS.zhihuColumn)).toBe('zhihu');
    expect(detectInlineSite(MULTISITE2_URLS.zhihuAnswer)).toBe('zhihu');
    expect(detectInlineSite('https://www.zhihu.com/people/alice')).toBeNull();
  });
});

describe('GitHub 页内按钮与适配器', () => {
  it('适配器整页提取与精准收图：仓库 README 代码语言/配图与 Issue 楼层洁净保留', async () => {
    const repoAdapter = findAdapter(MULTISITE2_URLS.githubRepo)!;
    const repoDoc = parse(buildGithubRepoPage());
    expect(repoAdapter.probe(repoDoc, MULTISITE2_URLS.githubRepo)?.siteId).toBe('github');
    expect(repoAdapter.probe(repoDoc, MULTISITE2_URLS.githubRepo)?.badgeText).toContain('GitHub 仓库');
    const repoResult = await repoAdapter.extractArticle(repoDoc, window, MULTISITE2_URLS.githubRepo, {});
    expect(repoResult.ok).toBe(true);
    if (!repoResult.ok) return;
    expect(repoResult.article.title).toBe('fullfold-demo');
    expect(repoResult.article.markdown).toContain('```ts');
    expect(repoResult.article.markdown).not.toContain('顶部导航');
    const collected = await repoAdapter.collectImages?.(repoDoc, window, MULTISITE2_URLS.githubRepo, {});
    expect(collected?.images.map((img) => img.url)).toContain(GITHUB_README_IMAGE);

    const issueAdapter = findAdapter(MULTISITE2_URLS.githubIssue)!;
    const issueResult = await issueAdapter.extractArticle(
      parse(buildGithubIssuePage()),
      window,
      MULTISITE2_URLS.githubIssue,
      {},
    );
    expect(issueResult.ok).toBe(true);
    if (!issueResult.ok) return;
    expect(issueResult.article.markdown).toContain('主帖第一段：复现步骤。');
    expect(issueResult.article.markdown).toContain('评论二：修复已在 PR #43 合并。');
    expect(issueResult.article.markdown).not.toContain('相关推荐 Issue 噪声');
  });

  it('仓库页原生风格按钮挂在 pagehead-actions；Issue 页挂在 gh-header-actions', async () => {
    document.body.innerHTML = buildGithubRepoPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.githubRepo });
    const repoHosts = hosts();
    expect(repoHosts).toHaveLength(1);
    expect(repoHosts[0]!.getAttribute('data-fullfold-inline')).toBe('github');
    expect(repoHosts[0]!.getAttribute('data-ff-variant')).toBe('github-action');
    expect(repoHosts[0]!.closest('.pagehead-actions')).not.toBeNull();
    buttonOf(repoHosts[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'github',
      kind: 'github-repo',
    });

    uninstallInlineButtons();
    sent.length = 0;
    document.body.innerHTML = buildGithubIssuePage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.githubIssue });
    const issueHosts = hosts();
    expect(issueHosts).toHaveLength(1);
    expect(issueHosts[0]!.getAttribute('data-fullfold-inline-kind')).toBe('github-issue');
    expect(issueHosts[0]!.closest('.gh-header-actions')).not.toBeNull();
    buttonOf(issueHosts[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'github',
      kind: 'github-issue',
    });
  });
});

describe('Pinterest 单图悬停收原图', () => {
  it('只升级 pinimg 尺寸目录到 originals；头像与 75x75 不进候选', () => {
    const doc = parse(`
      <div data-testid="pin" id="card">
        <a href="/pin/777/"><img src="https://i.pinimg.com/564x/aa/bb/cc/pin.jpg" alt="单图"></a>
        <img src="https://i.pinimg.com/75x75_RS/aa/bb/cc/avatar.jpg">
      </div>`);
    const candidate = parsePinterestCard(doc.querySelector('#card')!, MULTISITE2_URLS.pinterestBoard);
    expect(candidate?.image).toBe('https://i.pinimg.com/originals/aa/bb/cc/pin.jpg');
    expect(candidate?.sourceUrl).toBe('https://www.pinterest.com/pin/777/');
    expect(upgradePinterestImageUrl('https://i.pinimg.com/474x/aa/bb/cc/pin.jpg')).toBe(
      'https://i.pinimg.com/originals/aa/bb/cc/pin.jpg',
    );
  });

  it('卡片悬停显示、离开隐藏；点击只发单卡消息，不触发整板抓取', async () => {
    document.body.innerHTML = buildPinterestCardsHtml();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestBoard });
    const cardA = document.querySelector<HTMLElement>('#pin-card-a')!;
    const host = cardA.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
    expect(host.getAttribute('data-ff-visible')).toBe('false');
    cardA.dispatchEvent(new MouseEvent('mouseenter'));
    expect(host.getAttribute('data-ff-visible')).toBe('true');
    cardA.dispatchEvent(new MouseEvent('mouseleave'));
    expect(host.getAttribute('data-ff-visible')).toBe('false');
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'pinterest',
      kind: 'pinterest-card',
    });
  });
});

describe('B 站视频页一键剪藏', () => {
  it('视频操作栏挂载单色轻量按钮；提取标题/UP 主/封面/简介并按需登记视频（不强拖）', async () => {
    document.body.innerHTML = buildBilibiliVideoPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.bilibiliVideo });
    const list = hosts();
    expect(list).toHaveLength(1);
    expect(list[0]!.getAttribute('data-fullfold-inline')).toBe('bilibili');
    expect(list[0]!.getAttribute('data-ff-variant')).toBe('bili-action');
    expect(list[0]!.closest('.video-toolbar-left')).not.toBeNull();
    expect(list[0]!.shadowRoot!.textContent).toContain('剪藏');
    buttonOf(list[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'bilibili',
      kind: 'bili-video',
    });

    const doc = parse(buildBilibiliVideoPage());
    const result = await runInlineExtraction(doc, window, {
      site: 'bilibili',
      kind: 'bili-video',
      selector: '.video-toolbar-left',
      pageUrl: MULTISITE2_URLS.bilibiliVideo,
      pageTitle: '示例视频标题_哔哩哔哩_bilibili',
      siteMainWorld: BILI2_VIDEO_MAIN_WORLD,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('示例视频标题');
    expect(article.author).toBe('alice');
    expect(article.cover).toBe(BILI2_VIDEO_COVER);
    expect(article.authorAvatarUrl).toBe(BILI2_VIDEO_AVATAR);
    expect(article.markdown).toContain('示例视频简介正文');
    expect(article.markdown).not.toContain('评论噪音');
    expect(article.videos).toHaveLength(1);
    expect(article.videos?.[0]).toMatchObject({
      id: 'v1',
      pageUrl: MULTISITE2_URLS.bilibiliVideo,
      platform: 'bilibili',
      poster: BILI2_VIDEO_COVER,
    });
    // 不默认整视频强拖：视频只带元数据/封面，没有直链 mediaUrl。
    expect(article.videos?.[0]?.mediaUrl).toBeUndefined();
  });

  it('专栏与动态页不注入 B 站视频按钮', async () => {
    document.body.innerHTML = '<div class="opus-module-content"><p>专栏正文</p></div>';
    await installInlineButtons({ listenStorage: false, url: 'https://www.bilibili.com/read/cv123' });
    expect(hosts()).toHaveLength(0);
  });
});

describe('微信公众号文章页一键剪藏', () => {
  it('文章头部低调挂载；提取保留公众号作者、发布时间与懒加载原图', async () => {
    document.body.innerHTML = buildWechatArticlePage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.wechatArticle });
    const list = hosts();
    expect(list).toHaveLength(1);
    expect(list[0]!.getAttribute('data-fullfold-inline')).toBe('wechat');
    expect(list[0]!.getAttribute('data-ff-variant')).toBe('wechat-meta');
    expect(list[0]!.closest('.rich_media_meta_list')).not.toBeNull();
    buttonOf(list[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'wechat',
      kind: 'wechat-article',
    });

    const doc = parse(buildWechatArticlePage());
    const result = await runInlineExtraction(doc, window, {
      site: 'wechat',
      kind: 'wechat-article',
      selector: '.rich_media_meta_list',
      pageUrl: MULTISITE2_URLS.wechatArticle,
      pageTitle: '示例公众号文章标题 - 微信公众平台',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('示例公众号文章标题');
    expect(article.author ?? '').toContain('alice');
    expect(article.author ?? '').toContain('示例公众号');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.markdown).toContain('第一段示例正文');
    expect(article.markdown).toContain('第二段示例正文');
    // 懒加载 data-src 原图必须完整进入正文与下载清单（src 只是 svg 占位）。
    expect(article.markdown).toContain(WECHAT2_BODY_IMAGE);
    expect(article.inlineImages).toContain(WECHAT2_BODY_IMAGE);
    expect(article.markdown).not.toContain('data:image/svg');
    expect(article.markdown).not.toContain('广告区');
    expect(article.markdown).not.toContain('留言区噪音');
    expect(article.snapshotHtml ?? '').toContain(WECHAT2_BODY_IMAGE);
  });
});

describe('知乎专栏与回答页一键剪藏', () => {
  it('专栏页挂载并保留话题标签、专栏名、作者与正文原图，不含推荐流/评论噪音', async () => {
    document.body.innerHTML = buildZhihuColumnPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.zhihuColumn });
    const list = hosts();
    expect(list).toHaveLength(1);
    expect(list[0]!.getAttribute('data-fullfold-inline')).toBe('zhihu');
    expect(list[0]!.getAttribute('data-ff-variant')).toBe('zhihu-action');
    expect(list[0]!.closest('.Post-Author')).not.toBeNull();
    buttonOf(list[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'zhihu',
      kind: 'zhihu-article',
    });

    const doc = parse(buildZhihuColumnPage());
    const result = await runInlineExtraction(doc, window, {
      site: 'zhihu',
      kind: 'zhihu-article',
      selector: '.Post-Header',
      pageUrl: MULTISITE2_URLS.zhihuColumn,
      pageTitle: '示例专栏文章标题 - 知乎',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('示例专栏文章标题');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-02');
    expect(article.markdown).toContain('专栏：示例专栏');
    expect(article.markdown).toContain('剪藏工具');
    expect(article.markdown).toContain('知识管理');
    expect(article.markdown).toContain('作者：alice');
    expect(article.markdown).toContain('专栏第一段正文内容');
    expect(article.markdown).toContain(ZHIHU2_COLUMN_IMAGE);
    expect(article.inlineImages).toContain(ZHIHU2_COLUMN_IMAGE);
    expect(article.markdown).not.toContain('无关推荐流内容');
    expect(article.markdown).not.toContain('评论区噪音');
    expect(article.markdown).not.toContain('知乎顶部导航');
    expect(article.snapshotHtml ?? '').not.toContain('无关推荐流内容');
  });

  it('回答页只给 URL 指向的回答挂载按钮，只提取该楼回答与问题话题，不串楼/不混推荐', async () => {
    document.body.innerHTML = buildZhihuAnswerPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.zhihuAnswer });
    const list = hosts();
    expect(list).toHaveLength(1);
    expect(list[0]!.closest('#answer-target')).not.toBeNull();
    expect(document.querySelector('#other-answer [data-fullfold-inline-host]')).toBeNull();
    expect(list[0]!.closest('.ContentItem-actions')).not.toBeNull();

    const doc = parse(buildZhihuAnswerPage());
    const selector = mark(doc, '#answer-target');
    const result = await runInlineExtraction(doc, window, {
      site: 'zhihu',
      kind: 'zhihu-article',
      selector,
      pageUrl: MULTISITE2_URLS.zhihuAnswer,
      pageTitle: '如何评价示例产品？ - 知乎',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('如何评价示例产品？');
    expect(article.author).toBe('bob');
    expect(article.published_at).toBe('2026-12-03');
    expect(article.markdown).toContain('回答第一段正文内容，只应保存这条回答。');
    expect(article.markdown).toContain(ZHIHU2_ANSWER_IMAGE);
    expect(article.inlineImages).toContain(ZHIHU2_ANSWER_IMAGE);
    expect(article.markdown).toContain('效率工具');
    expect(article.markdown).toContain('本地优先');
    expect(article.markdown).toContain('作者：bob');
    expect(article.markdown).not.toContain('另一条无关回答内容');
    expect(article.markdown).not.toContain('无关推荐流内容');
    expect(article.markdown).not.toContain('知乎顶部导航');
    expect(article.snapshotHtml ?? '').not.toContain('另一条无关回答内容');
    expect(article.snapshotHtml ?? '').not.toContain('无关推荐流内容');
  });

  it('运行中关闭知乎开关立即移除已挂载按钮，其它站开关不受影响', async () => {
    document.body.innerHTML = buildZhihuColumnPage();
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.zhihuColumn });
    expect(hosts()).toHaveLength(1);
    handleInlineStorageChange(
      { 'Fullfold.inlineSave.zhihuEnabled': { oldValue: true, newValue: false } },
      'local',
    );
    expect(hosts()).toHaveLength(0);
    handleInlineStorageChange(
      { 'Fullfold.inlineSave.zhihuEnabled': { oldValue: false, newValue: true } },
      'local',
    );
    await vi.waitFor(() => expect(hosts()).toHaveLength(1));
  });
});
