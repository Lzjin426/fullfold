// @vitest-environment jsdom
/**
 * 第三批站点深度适配回归（即刻 / Telegram / Substack）：
 * 夹具按真实公开页面 DOM 结构与公开示例内容最小化整理，不含登录态、私人数据或媒体令牌。
 */
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { extractArticleFromLiveDocumentAsync } from '../src/lib/article';
import { findAdapter, findAdapterForDocument } from '../src/lib/sites/registry';
import { isSubstackCustomDomainArticle } from '../src/lib/sites/substackDetect';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import { detectInlineSite } from '../src/lib/inlineClip';
import { inlineSettingsFrom, inlineSiteEnabled } from '../src/lib/contentSettings';
import {
  installInlineButtons,
  uninstallInlineButtons,
} from '../src/content/inlineButtons';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import {
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  fakeXWindow,
  loadPage,
  markdownImageTargets,
} from './capture-quality/helpers';

const JIKE_SHORT_URL = 'https://m.okjike.com/originalPosts/647dc4dc9bf20065766d2fba';
const JIKE_LONG_URL = 'https://m.okjike.com/originalPosts/6b11374c545a6a39a80dc86b';
const JIKE_WEB_URL = 'https://web.okjike.com/originalPost/647dc4dc9bf20065766d2fba';
const TG_PREVIEW_URL = 'https://t.me/s/telegram';
const TG_PREVIEW_POST_URL = 'https://t.me/s/telegram/442';
const TG_PREVIEW_MISSING_URL = 'https://t.me/s/telegram/999';
const TG_EMBED_URL = 'https://t.me/telegram/400?embed=1';
const TG_SHELL_URL = 'https://t.me/telegram/400';
const SUBSTACK_URL = 'https://simonw.substack.com/p/how-i-use-llms-to-help-me-write-code';
const CUSTOM_SUBSTACK_URL = 'https://notes.example.com/p/how-i-use-llms';

function fixture(name: string): string {
  const root = existsSync(resolve(process.cwd(), 'test/fixtures/sites3'))
    ? process.cwd()
    : resolve(process.cwd(), 'extension');
  return readFileSync(resolve(root, 'test/fixtures/sites3', name), 'utf8');
}

async function extractFixture(html: string, url: string) {
  const doc = loadPage(html);
  return {
    doc,
    result: await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false }),
  };
}

const sent: Array<Record<string, unknown>> = [];
let stored: Record<string, unknown> = {};

function installChrome(): void {
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(Date.now()), 0);
    return 1;
  });
  const noop = (): void => undefined;
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        return { ok: true, outcome: 'saved' };
      },
      onMessage: { addListener: noop, removeListener: noop },
    },
    storage: {
      local: {
        get: async (keys?: unknown) => {
          if (Array.isArray(keys)) {
            const out: Record<string, unknown> = {};
            for (const key of keys) if (key in stored) out[String(key)] = stored[key];
            return out;
          }
          return { ...stored };
        },
        set: async (values: Record<string, unknown>) => {
          Object.assign(stored, values);
        },
      },
      onChanged: { addListener: noop, removeListener: noop },
    },
  });
}

function hosts(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-fullfold-inline-host]'));
}

beforeEach(() => {
  sent.length = 0;
  stored = {};
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  installChrome();
});

afterEach(() => {
  uninstallInlineButtons();
  vi.unstubAllGlobals();
  document.getElementById('fullfold-content-root')?.remove();
  document.head.innerHTML = '';
  document.body.innerHTML = '';
});

describe('第三批站点：URL 识别与适配器注册', () => {
  it('注册即刻 / Telegram / Substack，普通唤起壳与 Substack 自定义域名有清晰边界', () => {
    expect(findAdapter(JIKE_SHORT_URL)?.id).toBe('jike');
    expect(findAdapter(JIKE_LONG_URL)?.id).toBe('jike');
    expect(findAdapter(JIKE_WEB_URL)?.id).toBe('jike');
    expect(findAdapter(TG_PREVIEW_URL)?.id).toBe('telegram');
    expect(findAdapter(TG_EMBED_URL)?.id).toBe('telegram');
    expect(findAdapter(TG_SHELL_URL)?.id).toBe('telegram');
    expect(findAdapter(SUBSTACK_URL)?.id).toBe('substack');
    expect(findAdapter(CUSTOM_SUBSTACK_URL)).toBeNull();

    const custom = loadPage(fixture('substack-article.html'));
    expect(isSubstackCustomDomainArticle(custom, CUSTOM_SUBSTACK_URL)).toBe(true);
    expect(findAdapterForDocument(CUSTOM_SUBSTACK_URL, custom)?.id).toBe('substack');
    expect(detectInlineSite(CUSTOM_SUBSTACK_URL, custom)).toBe('substack');
    expect(detectInlineSite(SUBSTACK_URL)).toBe('substack');
    expect(detectInlineSite('https://example.com/p/x')).toBeNull();

    const plain = loadPage(
      '<!doctype html><html><body><article class="post"><h1>Blog</h1><p>Mentioning substackcdn.com only.</p></article></body></html>',
    );
    expect(findAdapterForDocument('https://blog.example.com/post', plain)).toBeNull();
  });
});

describe('即刻公开分享页', () => {
  it('短帖：作者/时间/正文/配图/圈子话题齐全，不夹带下载条与圈子加入噪声', async () => {
    const { result } = await extractFixture(fixture('jike-short.html'), JIKE_SHORT_URL);
    const article = expectArticle(result);
    expect(article.title).toBe('从 Xmind 收购 ChatMind 是不是就验证了我之前的说法，没爱迪尔没关系，去找别人已经验证过的爱迪尔，再做一个产品。');
    expect(article.author).toBe('哥飞');
    expect(article.published_at).toBe('2023-06-05T11:19:56.803Z');
    expect(article.sourceUrl).toBe(JIKE_SHORT_URL);
    expect(article.site).toBe('okjike.com');
    expect(article.authorAvatarUrl).toContain('cdnv2.ruguoapp.com/FmtFwMFIUO0CYLI8CiVN1DhVr9Cvv3.jpg');
    expect(article.markdown).not.toContain('fullfold-jike-article');
    expect(article.markdown).toContain('没爱迪尔没关系');
    expect(article.markdown).toContain('然后，等着别人收购你。');
    expect(article.markdown).toContain('#一个想法不一定对');
    const images = markdownImageTargets(article.markdown);
    expect(images).toEqual([
      'https://cdnv2.ruguoapp.com/FtoSvm1rAWYuqpM_Ob_PHO8nrPW8v3.png?imageMogr2/auto-orient',
    ]);
    expect(article.inlineImages).toEqual(images);
    expectAbsent(article.markdown, ['即刻App', '年轻人的同好社区', '下载', '来自圈子', '加入', '123757']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('没爱迪尔没关系');
    expect(snapshot).toContain(images[0]);
    expectAbsent(snapshot, ['加入', 'App内打开', '123757']);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('长文：标题从 Markdown 一级标题提取，保留二级标题/引用/代码块/链接/图片顺序与话题', async () => {
    const { result } = await extractFixture(fixture('jike-long.html'), JIKE_LONG_URL);
    const article = expectArticle(result);
    expect(article.title).toBe('如何掌握高手的「隐性知识」｜万字长文');
    expect(article.author).toBe('参考答案阅览室');
    expect(article.published_at).toBe('2026-12-03T09:20:00.000Z');
    expect(article.markdown.startsWith('<!--fullfold-jike-article-->')).toBe(true);
    expect(article.markdown).toContain('## 树根旁的记号');
    expect(article.markdown).toContain('> 观察、模仿、复盘，是获得隐性知识的三条路径。');
    expect(article.markdown).toContain('```text\nobserve -> imitate -> review\n```');
    expect(article.markdown).toContain('[Nintil 原文](https://nintil.com/example-tacit-knowledge)');
    expect(article.markdown).toContain('#一起来学习');
    expectOrder(article.markdown, [
      '## 树根旁的记号',
      '> 观察、模仿、复盘',
      'observe -> imitate -> review',
      'Nintil 原文',
      'FhLOrHbOsMMDmbIYxWtQvZIST99Tv3.png',
      'Fs7psaa1CuXG7Csszib5BcCKtLkyv3.png',
    ]);
    expect(article.inlineImages).toHaveLength(2);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('<h2>树根旁的记号</h2>');
    expect(snapshot).toContain('<blockquote>');
    expect(snapshot).toContain('<pre><code');
    expect(snapshot).toContain('nintil.com/example-tacit-knowledge');
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('web.okjike.com 登录外壳不保存，不挂页内按钮；公开页短帖/长文按准确位置挂载', async () => {
    const login = loadPage(fixture('jike-login.html'));
    const blocked = await extractArticleFromLiveDocumentAsync(
      login,
      fakeXWindow(JIKE_WEB_URL),
      { expandThread: false },
    );
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) expect(blocked.error).toContain('登录');

    document.body.innerHTML = fixture('jike-short.html');
    await installInlineButtons({ listenStorage: false, url: JIKE_WEB_URL });
    expect(hosts()).toHaveLength(0);
    uninstallInlineButtons();

    document.body.innerHTML = fixture('jike-short.html');
    await installInlineButtons({ listenStorage: false, url: JIKE_SHORT_URL });
    expect(hosts()).toHaveLength(1);
    const actionRow = document.querySelector('.like-count')!.parentElement!;
    expect(hosts()[0]!.parentElement).toBe(actionRow);
    expect(hosts()[0]!.getAttribute('data-fullfold-inline')).toBe('jike');
    expect(hosts()[0]!.getAttribute('data-fullfold-inline-kind')).toBe('jike-post');
    uninstallInlineButtons();

    document.body.innerHTML = fixture('jike-long.html');
    await installInlineButtons({ listenStorage: false, url: JIKE_LONG_URL });
    expect(hosts()).toHaveLength(1);
    const authorRow = document.querySelector('.info')!.parentElement!;
    expect(hosts()[0]!.parentElement).toBe(authorRow);
    expect(hosts()[0]!.getAttribute('data-fullfold-inline-kind')).toBe('jike-article');
  });
});

describe('Telegram 公开频道预览与单帖', () => {
  it('频道预览每条消息独立挂载，点中间一条只解析该条消息', async () => {
    document.body.innerHTML = fixture('telegram-preview.html');
    await installInlineButtons({ listenStorage: false, url: TG_PREVIEW_URL });
    const messages = Array.from(document.querySelectorAll('.tgme_widget_message[data-post]'));
    expect(messages).toHaveLength(2);
    expect(hosts()).toHaveLength(2);
    for (const message of messages) {
      const footer = message.querySelector('.tgme_widget_message_footer')!;
      expect(footer.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
      expect(message.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    }
    expect(hosts().map((h) => h.getAttribute('data-fullfold-inline'))).toEqual([
      'telegram',
      'telegram',
    ]);

    const second = messages[1]!;
    const token = 'ff-test-token-2';
    second.setAttribute('data-fullfold-inline-target', token);
    const result = await runInlineExtraction(document, window, {
      site: 'telegram',
      kind: 'telegram-post',
      selector: `[data-fullfold-inline-target="${token}"]`,
      pageUrl: TG_PREVIEW_URL,
      pageTitle: 'Telegram News – Telegram',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.author).toBe('Telegram News');
    expect(article.published_at).toBe('2026-05-14T16:09:50+00:00');
    expect(article.sourceUrl).toBe('https://t.me/telegram/442');
    expect(article.markdown).toContain('July Features');
    expect(article.markdown).toContain('https://t.me/telegram/450');
    expect(article.markdown).toContain('**Telegram**');
    expect(article.markdown).toContain('[July Features: Public Post Search and More](https://telegram.org/blog/july-features)');
    expect(article.markdown).toContain('Explore public posts, story albums and gift collections.');
    expect(article.markdown).toContain('photo-442.jpg');
    expect(article.markdown).toContain('preview-442.jpg');
    expect(article.inlineImages).toEqual([
      'https://cdn1.telesco.pe/file/photo-442.jpg',
      'https://cdn4.telesco.pe/file/preview-442.jpg',
    ]);
    expectAbsent(article.markdown, ['Bot-to-Bot', '1.91M', '3.36M', 'subscribers', 'Download Telegram']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('July Features');
    expectAbsent(snapshot, ['Bot-to-Bot', 'Download Telegram', 'subscribers']);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('频道预览带帖子 ID 时按 data-post 精确选中该条，ID 不存在时安全拒绝不回退首条', async () => {
    const selected = await extractFixture(fixture('telegram-preview.html'), TG_PREVIEW_POST_URL);
    const article = expectArticle(selected.result);
    expect(article.sourceUrl).toBe('https://t.me/telegram/442');
    expect(article.markdown).toContain('July Features');
    expect(article.markdown).not.toContain('Bot-to-Bot');

    const missing = await extractFixture(fixture('telegram-preview.html'), TG_PREVIEW_MISSING_URL);
    expect(missing.result.ok).toBe(false);
    if (!missing.result.ok) expect(missing.result.error).toContain('没有找到可保存的 Telegram 公开消息');
  });

  it('公开单帖嵌入页：正文/加粗/链接/视频封面/时间完整，不泄露视频 token 与播放器噪点', async () => {
    const { result } = await extractFixture(fixture('telegram-embed.html'), TG_EMBED_URL);
    const article = expectArticle(result);
    expect(article.author).toBe('Telegram News');
    expect(article.published_at).toBe('2025-08-18T13:34:04+00:00');
    expect(article.sourceUrl).toBe('https://t.me/telegram/400');
    expect(article.title.startsWith('Profile Ratings. Profiles now show a numerical rating')).toBe(true);
    expect(article.markdown).toContain('**Profile Ratings.**');
    expect(article.markdown).toContain('**numerical rating**');
    expect(article.markdown).toContain('[1](https://t.me/telegram/392)');
    expect(article.markdown).toContain('[More](https://t.me/telegram/401)');
    expect(article.markdown).toContain('[查看原视频](https://t.me/telegram/400)');
    expect(article.markdown).toContain('video-poster-400.jpg');
    expectAbsent(article.markdown, ['sample-token-400', 'This media is not supported', '2.75M']);
    expect(article.inlineImages).toEqual(['https://cdn1.telesco.pe/file/video-poster-400.jpg']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('Profile Ratings');
    expect(snapshot).toContain('video-poster-400.jpg');
    expectAbsent(snapshot, ['sample-token-400', 'This media is not supported']);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('普通唤起壳与频道预览整页不保存；嵌入单帖可挂一个页内按钮', async () => {
    const shell = await extractFixture(fixture('telegram-embed.html'), TG_SHELL_URL);
    expect(shell.result.ok).toBe(false);
    if (!shell.result.ok) expect(shell.result.error).toContain('唤起页');

    const preview = await extractFixture(fixture('telegram-preview.html'), TG_PREVIEW_URL);
    expect(preview.result.ok).toBe(false);
    if (!preview.result.ok) expect(preview.result.error).toContain('具体消息');

    document.body.innerHTML = fixture('telegram-embed.html');
    await installInlineButtons({ listenStorage: false, url: TG_EMBED_URL });
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]!.parentElement).toBe(
      document.querySelector('.tgme_widget_message_footer')!,
    );
    uninstallInlineButtons();

    document.body.innerHTML = fixture('telegram-embed.html');
    await installInlineButtons({ listenStorage: false, url: TG_SHELL_URL });
    expect(hosts()).toHaveLength(0);
  });
});

describe('Substack 公开文章与自定义域名', () => {
  it('标题/副标题/作者/日期/段落/图片/引用/代码/链接完整，订阅组件、分享条、评论与页脚剔除', async () => {
    const { result } = await extractFixture(fixture('substack-article.html'), SUBSTACK_URL);
    const article = expectArticle(result);
    expect(article.title).toBe('How I use LLMs to help me write code');
    expect(article.author).toBe('Simon Willison');
    expect(article.published_at).toBe('2025-03-11');
    expect(article.markdown).toContain('Plus CSS view transitions and a major update to llm-openrouter');
    expect(article.markdown).toContain("Here's how I use LLMs to help me write code");
    expect(article.markdown).toContain('[the link to the slides](https://example.com/slides)');
    expect(article.markdown).toContain('> Write code is a great use of LLMs, but you have to review every line.');
    expect(article.markdown).toContain('def add(a, b):\n    return a + b');
    expect(article.markdown).toContain('substack-post-media.s3.amazonaws.com');
    expect(article.markdown).toContain('The rest of the article continues with real content and no paywall.');
    expectOrder(article.markdown, [
      'Plus CSS view transitions',
      "Here's how I use LLMs",
      'the link to the slides',
      'Slides screenshot from the talk.',
      'Write code is a great use of LLMs',
      'def add(a, b):',
      'The rest of the article continues',
    ]);
    expectAbsent(article.markdown, [
      'Thanks for reading Simon Willison',
      'Subscribe to keep reading',
      'Comments noise',
      'Substack footer sample',
    ]);
    expect(article.inlineImages).toContain(
      'https://substackcdn.com/image/fetch/w_1456,c_limit,f_auto,q_auto:good/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fexample-figure.png',
    );
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('How I use LLMs to help me write code');
    expect(snapshot).toContain('Plus CSS view transitions');
    expect(snapshot).not.toContain('subscription-widget-wrap');
    expect(snapshot).not.toContain('subscribe-widget');
    expectAbsent(snapshot, ['Comments noise', 'Substack footer sample', 'post-ufi']);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('自定义域名仅在文章结构 + 平台资源双信号时识别并提取', async () => {
    const { result } = await extractFixture(fixture('substack-article.html'), CUSTOM_SUBSTACK_URL);
    const article = expectArticle(result);
    expect(article.title).toBe('How I use LLMs to help me write code');
    expect(article.author).toBe('Simon Willison');
    expect(article.published_at).toBe('2025-03-11');
    expect(article.markdown).toContain('Plus CSS view transitions');
  });

  it('页内按钮挂在文章头部 Share 左侧；付费墙不挂载也不保存', async () => {
    document.body.innerHTML = fixture('substack-article.html');
    await installInlineButtons({ listenStorage: false, url: SUBSTACK_URL });
    expect(hosts()).toHaveLength(1);
    const host = hosts()[0]!;
    expect(host.getAttribute('data-fullfold-inline')).toBe('substack');
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('substack-article');
    const headerUfi = document.querySelector('.post-header .post-ufi')!;
    const share = Array.from(headerUfi.querySelectorAll('button')).find((b) =>
      /share/i.test(b.textContent ?? ''),
    )!;
    expect(host.parentElement).toBe(share.parentElement);
    expect(host.nextElementSibling).toBe(share);
    expect(document.querySelector('.post-footer .post-ufi [data-fullfold-inline-host]')).toBeNull();
    uninstallInlineButtons();

    // 自定义域名同样挂载。
    document.body.innerHTML = fixture('substack-article.html');
    await installInlineButtons({ listenStorage: false, url: CUSTOM_SUBSTACK_URL });
    expect(hosts()).toHaveLength(1);
    uninstallInlineButtons();

    // 付费墙：不挂载、探测为 restricted、提取失败。
    document.body.innerHTML = fixture('substack-paywall.html');
    const paywallUrl = 'https://alice.substack.com/p/paid-post';
    const adapter = findAdapter(paywallUrl)!;
    const probe = adapter.probe(document, paywallUrl, null);
    expect(probe?.pageKind).toBe('restricted');
    expect(probe?.description).toContain('付费墙');
    const extraction = await adapter.extractArticle(document, window, paywallUrl, {});
    expect(extraction.ok).toBe(false);
    await installInlineButtons({ listenStorage: false, url: paywallUrl });
    expect(hosts()).toHaveLength(0);
  });

  it('分站开关关闭后不挂载任何 Fullfold 元素，且新站开关默认开启', async () => {
    const defaults = inlineSettingsFrom({});
    expect(inlineSiteEnabled(defaults, 'jike')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'telegram')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'substack')).toBe(true);

    const off = inlineSettingsFrom({ 'Fullfold.inlineSave.substackEnabled': false });
    expect(inlineSiteEnabled(off, 'substack')).toBe(false);
    stored = { 'Fullfold.inlineSave.substackEnabled': false };
    document.body.innerHTML = fixture('substack-article.html');
    await installInlineButtons({ listenStorage: false, url: SUBSTACK_URL });
    expect(hosts()).toHaveLength(0);
    expect(document.querySelector('[data-fullfold-inline-host]')).toBeNull();
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    uninstallInlineButtons();
    stored = {};
    document.body.innerHTML = fixture('substack-article.html');
    await installInlineButtons({ listenStorage: false, url: SUBSTACK_URL });
    const host = hosts()[0]!;
    const button = host.shadowRoot?.querySelector<HTMLButtonElement>('.ff-inline-btn');
    expect(button).not.toBeNull();
    button!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(sent.some((message) => message.type === MSG_INLINE_CAPTURE && message.site === 'substack')).toBe(true);
  });
});
