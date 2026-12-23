// @vitest-environment jsdom
/**
 * Cloudflare / 反爬挑战页识别回归：
 * - 明确拦截页必须失败且不生成 article；
 * - 正常托管在 Cloudflare 的文章（含正常标题与长正文）不误判。
 */
import { describe, expect, it } from 'vitest';
import {
  extractArticleFromHtml,
  extractArticleFromLiveDocument,
  extractArticleFromLiveDocumentAsync,
  isBlockedChallengePage,
} from '../src/lib/article';
import { fakeXWindow, loadPage } from './capture-quality/helpers';

const ATTENTION_REQUIRED_HTML = `<!doctype html>
<html lang="en-US"><head><meta charset="utf-8"><title>Attention Required! | Cloudflare</title></head>
<body>
  <div class="cf-error-details cf-error-1020">
    <h1>Sorry, you have been blocked</h1>
    <p>You are unable to access example.com</p>
    <p>This website is using a security service to protect itself from online attacks.</p>
    <p>Cloudflare Ray ID: 0000000000000000</p>
  </div>
</body></html>`;

const JUST_A_MOMENT_HTML = `<!doctype html>
<html lang="en-US"><head><meta charset="utf-8"><title>Just a moment...</title>
<script>window._cf_chl_opt = { cvId: '3', cZone: 'medium.com' };</script>
<script src="https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/b/orchestrate/chl_page/v1"></script>
</head><body>
  <div class="main-wrapper"><div class="main-content">
    <h2 id="challenge-error-text">Enable JavaScript and cookies to continue</h2>
  </div></div>
</body></html>`;

const NORMAL_CF_HOSTED_HTML = `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>How Cloudflare Workers Work | Example Blog</title>
<script>window.__CF$cv$params = { r: '0000000000000000', t: 'MTcz' };</script></head>
<body>
  <header class="site-header"><nav><a href="/">Home</a><a href="/blog">Blog</a></nav></header>
  <main><article>
    <h1>How Cloudflare Workers Work</h1>
    <p>Cloudflare Workers run JavaScript at the edge, close to the people who make requests to your site.</p>
    <p>This normal article explains how requests are routed, cached and served without mentioning any block page.</p>
    <p>It is long enough to be a genuine article and must be saved successfully.</p>
  </article></main>
  <footer class="site-footer">Example Blog 页脚</footer>
</body></html>`;

const NORMAL_ARTICLE_QUOTING_BLOCK_TITLE_HTML = `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Understanding Browser Error Pages</title></head>
<body><main><article>
  <h1>Understanding Browser Error Pages</h1>
  ${Array.from({ length: 40 })
    .map(
      (_, index) =>
        `<p>Paragraph ${index + 1}: a normal article discussing what users see when a request is blocked, including pages titled Attention Required! | Cloudflare and Just a moment..., with plenty of explanatory text.</p>`,
    )
    .join('\n')}
</article></main></body></html>`;

describe('Cloudflare / 反爬挑战页：提取阶段明确拒绝', () => {
  it('Attention Required! 拦截页（Cloudflare 1020）返回明确错误且不生成 article', async () => {
    expect(isBlockedChallengePage(new DOMParser().parseFromString(ATTENTION_REQUIRED_HTML, 'text/html'))).toBe(true);
    const result = await extractArticleFromHtml(
      'https://medium.com/about',
      'Attention Required! | Cloudflare',
      ATTENTION_REQUIRED_HTML,
    );
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.error).toContain('Cloudflare');
    expect(result.error).toContain('拦截');
    expect(result.error).not.toContain('Attention Required');
  });

  it('Just a moment... 挑战页在 HTML / 活 DOM 同步与异步提取均失败', async () => {
    const doc = loadPage(JUST_A_MOMENT_HTML);
    expect(isBlockedChallengePage(doc)).toBe(true);
    const url = 'https://medium.com/about';
    const htmlResult = await extractArticleFromHtml(url, 'Just a moment...', JUST_A_MOMENT_HTML);
    expect(htmlResult.ok).toBe(false);
    const syncResult = extractArticleFromLiveDocument(doc, fakeXWindow(url));
    expect(syncResult.ok).toBe(false);
    const asyncResult = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), {
      expandThread: false,
    });
    expect(asyncResult.ok).toBe(false);
    for (const result of [htmlResult, syncResult, asyncResult]) {
      if (result.ok) continue;
      expect(result.error).toContain('Cloudflare');
    }
  });

  it('正常 Cloudflare 托管文章不误判，正常提取标题与正文', async () => {
    const doc = loadPage(NORMAL_CF_HOSTED_HTML);
    expect(isBlockedChallengePage(doc)).toBe(false);
    const result = await extractArticleFromHtml(
      'https://example.com/blog/cloudflare-workers',
      'How Cloudflare Workers Work | Example Blog',
      NORMAL_CF_HOSTED_HTML,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('How Cloudflare Workers Work');
    expect(result.article.markdown).toContain('Cloudflare Workers run JavaScript at the edge');
    expect(result.article.markdown).toContain('must be saved successfully');
  });

  it('正常长文引用拦截页标题文案时不误判为挑战页', async () => {
    const doc = loadPage(NORMAL_ARTICLE_QUOTING_BLOCK_TITLE_HTML);
    expect(isBlockedChallengePage(doc)).toBe(false);
    const result = await extractArticleFromHtml(
      'https://example.com/blog/error-pages',
      'Understanding Browser Error Pages | Example Blog',
      NORMAL_ARTICLE_QUOTING_BLOCK_TITLE_HTML,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('Paragraph 40');
  });
});
