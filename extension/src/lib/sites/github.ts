import { t, tf } from '../i18n';
/**
 * GitHub 专项适配：仓库首页（/owner/repo）与 Issue / PR 讨论页。
 *
 * - 仓库页：仓库标题、简介、Topics、Star / 语言元信息 + 完整 README（代码块语言、
 *   配图、列表、引用、表格保留），剔除顶部导航、侧栏 About / 推荐与 footer；
 * - Issue / PR 页：只取主帖与讨论区评论，逐楼保留作者/时间/正文，不串楼，
 *   剔除侧栏、推荐、评论编辑器与页面外壳；
 * - 离线快照用主栏重组，不把整页导航和侧栏带进快照。
 */
import type { ArticleExtraction, ExtractedArticle } from '../article';
import type { CollectedPageImage } from '../collect';
import { buildSnapshotDocument, type SnapshotDocument } from '../snapshot';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  buildSnapshotShell,
  escapeSnapshotHtml,
} from './socialSnapshot';
import {
  githubDiscussionCanonicalUrl,
  githubDiscussionFromUrl,
  githubPageKind,
  githubRepoCanonicalUrl,
  githubRepoFromUrl,
  type GithubDiscussionRef,
  type GithubRepoRef,
} from './githubUrl';
import { githubDomToMarkdown, type GithubMarkdownResult } from './githubMarkdown';
import type { SiteAdapter, SiteCollectedImages, SiteProbeResult } from './types';

export { githubPageKind, isGithubUrl, githubRepoFromUrl } from './githubUrl';
export type { GithubPageKind } from './githubUrl';

const GITHUB_SNAPSHOT_CSS = `
.fullfold-snapshot .fullfold-github-meta{margin:0 0 18px;padding:12px 14px;border:1px solid var(--ff-border);border-radius:8px;font-size:13px;color:var(--ff-muted)}
.fullfold-snapshot .fullfold-github-meta p{margin:4px 0}
.fullfold-snapshot .fullfold-github-topic{display:inline-block;margin:0 6px 4px 0;padding:1px 8px;border-radius:999px;background:rgba(127,127,127,.14);font-size:12px}
.fullfold-snapshot .fullfold-github-section{margin:0 0 20px}
.fullfold-snapshot .fullfold-github-comment{padding:14px 0;border-top:1px solid var(--ff-border)}
.fullfold-snapshot .fullfold-github-comment:first-of-type{border-top:0}
.fullfold-snapshot .fullfold-github-author{margin:0 0 8px;font-size:13px;font-weight:600}
.fullfold-snapshot .fullfold-github-time{margin-left:8px;font-weight:400;color:var(--ff-muted)}
.fullfold-snapshot .markdown-body pre{margin:12px 0;padding:12px;overflow:auto;border-radius:8px;background:rgba(127,127,127,.08);font-size:13px}
.fullfold-snapshot .markdown-body code{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
.fullfold-snapshot .markdown-body table{border-collapse:collapse;width:100%;margin:12px 0}
.fullfold-snapshot .markdown-body th,.fullfold-snapshot .markdown-body td{border:1px solid var(--ff-border);padding:6px 10px;text-align:left}
.fullfold-snapshot .markdown-body blockquote{margin:12px 0;padding:4px 14px;border-left:3px solid var(--ff-border);color:var(--ff-muted)}
`;

function textOf(el: Element | null | undefined): string {
  return (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
}

function metaContent(doc: Document, selector: string): string {
  return (doc.querySelector(selector)?.getAttribute('content') ?? '').trim();
}

function dedupe(values: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const value of values) {
    if (!value || seen.has(value)) continue;
    seen.add(value);
    out.push(value);
  }
  return out;
}

const MONTHS: Record<string, string> = {
  jan: '01',
  feb: '02',
  mar: '03',
  apr: '04',
  may: '05',
  jun: '06',
  jul: '07',
  aug: '08',
  sep: '09',
  oct: '10',
  nov: '11',
  dec: '12',
};

function dateOnly(raw: string | null | undefined): string | null {
  const value = (raw ?? '').trim();
  if (!value) return null;
  const iso = value.match(/(\d{4})[-/](\d{1,2})[-/](\d{1,2})/);
  if (iso) return `${iso[1]}-${iso[2]!.padStart(2, '0')}-${iso[3]!.padStart(2, '0')}`;
  const mdy = value.match(/\b([A-Za-z]{3,})[a-z]*\.?\s+(\d{1,2}),?\s+(\d{4})\b/);
  if (mdy) {
    const month = MONTHS[mdy[1]!.slice(0, 3).toLowerCase()];
    if (month) return `${mdy[3]}-${month}-${mdy[2]!.padStart(2, '0')}`;
  }
  const dmy = value.match(/\b(\d{1,2})\s+([A-Za-z]{3,})[a-z]*\.?\s+(\d{4})\b/);
  if (dmy) {
    const month = MONTHS[dmy[2]!.slice(0, 3).toLowerCase()];
    if (month) return `${dmy[3]}-${month}-${dmy[1]!.padStart(2, '0')}`;
  }
  return null;
}

function stripIssueTitleSuffix(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return '';
  // OG 标题形态：`<title> by <display-author> · Pull Request #42 · owner/repo`
  // 只去掉末尾整段作者/编号后缀，正文主题里的普通 " by " 保持原样。
  const withAuthor = value.match(
    /^(.*\S)\s+by\s+[^·]+?\s*·\s*(?:Pull Request|Issue)\s*#\d+(?:\s*·\s*.*)?$/i,
  );
  if (withAuthor?.[1]) return withAuthor[1].trim();
  return value
    .replace(/\s*·\s*(?:alice|bob|[A-Za-z0-9_.-]+)\/[A-Za-z0-9_.-]+\s*$/i, '')
    .replace(/\s*·\s*(?:Issue|Pull Request)\s*#\d+\s*$/i, '')
    .trim();
}

/* ------------------------------------------------------------------ */
/* 仓库页                                                              */
/* ------------------------------------------------------------------ */

export interface GithubRepoContent {
  kind: 'repo';
  ref: GithubRepoRef;
  title: string;
  author: string;
  description: string;
  topics: string[];
  stars: string | null;
  language: string | null;
  readme: GithubMarkdownResult | null;
  sourceUrl: string;
}

function repoTitle(doc: Document, ref: GithubRepoRef): string {
  for (const selector of [
    '[data-testid="repo-name-link"]',
    '#repo-title-component [itemprop="name"] a',
    '#repository-container-header strong[itemprop="name"] a',
    'strong[itemprop="name"] a',
    '[itemprop="name"] a',
    '#repository-container-header strong[itemprop="name"]',
  ]) {
    const value = textOf(doc.querySelector(selector));
    if (value) return value.replace(/^[^/]+\/\s*/, '').trim() || value;
  }
  return ref.repo;
}

function ownerFromRepoHref(href: string | null | undefined): string | null {
  const match = (href ?? '').match(/^\/([^/]+)\/[^/]+/);
  if (!match?.[1]) return null;
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return match[1];
  }
}

function repoOwner(doc: Document, ref: GithubRepoRef): string {
  // 仓库 owner 以标题链接/URL 为准，绝不从提交记录里抓第一个用户链接（那是最新提交 bot）。
  const titleLink = doc.querySelector(
    '[data-testid="repo-name-link"], #repo-title-component [itemprop="name"] a, #repository-container-header strong[itemprop="name"] a',
  );
  const fromTitle = ownerFromRepoHref(titleLink?.getAttribute('href'));
  if (fromTitle) return fromTitle;
  for (const selector of [
    '#repository-container-header [itemprop="author"] a',
    '#repository-container-header [itemprop="author"]',
    '#repo-title-component img[alt]',
  ]) {
    const el = doc.querySelector(selector);
    const raw = selector.endsWith('img[alt]') ? (el?.getAttribute('alt') ?? '') : textOf(el);
    const value = raw.replace(/^@/, '').trim();
    if (value && !value.includes('/')) return value;
  }
  return ref.owner;
}

function repoDescription(doc: Document): string {
  for (const selector of [
    '[itemprop="about"]',
    '.repo-description',
    '#repository-container-header p.f4',
    'p.f4.my-3',
    '[class*="sidebarSection"] p[class*="description"]',
    'p[class*="description__"]',
  ]) {
    const value = textOf(doc.querySelector(selector));
    if (value) return value;
  }
  const og = metaContent(doc, 'meta[property="og:description"]');
  return og
    .replace(/\s*Contribute to .* development by creating an account on GitHub\.?$/i, '')
    .replace(/\s+-\s+[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\s*$/, '')
    .trim();
}

function repoTopics(doc: Document): string[] {
  const topics: string[] = [];
  for (const el of Array.from(
    doc.querySelectorAll(
      '[data-component="TopicTag"], a[href^="/topics/"], a.topic-tag, [data-testid="topic-tag"], .topic-tag, .Topics a, [data-octo-dimensions="topic"]',
    ),
  )) {
    const value = textOf(el).replace(/^#/, '');
    if (value && !topics.includes(value)) topics.push(value);
  }
  return topics;
}

function repoStars(doc: Document): string | null {
  const newCounter = doc.querySelector(
    '[data-testid="star-button"] [data-component="CounterLabel"], [data-testid="star-button"] [class*="CounterLabel"]',
  );
  const newText = textOf(newCounter);
  if (newText) return newText;
  const el = doc.querySelector(
    '#repo-stars-counter-star, [data-testid="repository-star-button"] .Counter, a[href$="/stargazers"] .Counter',
  );
  const text = textOf(el);
  if (text) return text;
  const title = el?.getAttribute('title')?.trim();
  return title || null;
}

function repoLanguage(doc: Document): string | null {
  for (const selector of [
    '[class*="languageList"] [itemprop="keywords"]',
    '[class*="languageList"] [class*="languageName"]',
    'ul[class*="languageList"] a',
    '[itemprop="programmingLanguage"]',
    '.repo-language-color + span',
    '.BorderGrid-cell .repo-language-color + span',
    'span[itemprop="programmingLanguage"]',
  ]) {
    const value = textOf(doc.querySelector(selector)).replace(/\s+[\d.]+%$/, '');
    if (value) return value;
  }
  return null;
}

function repoReadmeElement(doc: Document): Element | null {
  for (const selector of [
    '#readme article.markdown-body',
    '#readme .markdown-body',
    'article.markdown-body[itemprop="text"]',
    '.readme .markdown-body',
    'article.markdown-body',
  ]) {
    const el = doc.querySelector(selector);
    if (el && !el.closest('aside, .Layout-sidebar, header, footer')) return el;
  }
  return null;
}

export function parseGithubRepoContent(doc: Document, pageUrl: string): GithubRepoContent | null {
  const ref = githubRepoFromUrl(pageUrl);
  if (!ref) return null;
  const base = doc.baseURI && doc.baseURI !== 'about:blank' ? doc.baseURI : pageUrl;
  const title = repoTitle(doc, ref);
  const readmeEl = repoReadmeElement(doc);
  const readme = readmeEl ? githubDomToMarkdown(readmeEl, base) : null;
  const description = repoDescription(doc);
  if (!title && !description && !readme?.markdown) return null;
  return {
    kind: 'repo',
    ref,
    title: title || ref.repo,
    author: repoOwner(doc, ref),
    description,
    topics: repoTopics(doc),
    stars: repoStars(doc),
    language: repoLanguage(doc),
    readme,
    sourceUrl: githubRepoCanonicalUrl(ref),
  };
}

function renderRepoMarkdown(content: GithubRepoContent): string {
  const lines: string[] = [`# ${content.title}`, ''];
  const meta: string[] = [`仓库：${content.ref.owner}/${content.ref.repo}`];
  if (content.author) meta.push(`作者：${content.author}`);
  if (content.stars) meta.push(`Stars：${content.stars}`);
  if (content.language) meta.push(`语言：${content.language}`);
  if (content.topics.length > 0) meta.push(`Topics：${content.topics.join(', ')}`);
  for (const line of meta) lines.push(`- ${line}`);
  lines.push('');
  if (content.description) lines.push(content.description, '');
  lines.push(tf('[在 GitHub 查看仓库]({0})', content.sourceUrl), '');
  if (content.readme?.markdown) lines.push(content.readme.markdown);
  return lines.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

function renderRepoSnapshot(
  doc: Document,
  pageUrl: string,
  content: GithubRepoContent,
): SnapshotDocument | null {
  const metaParts: string[] = [];
  const repoLine = `<p><strong>仓库</strong>：${escapeSnapshotHtml(
    `${content.ref.owner}/${content.ref.repo}`,
  )}</p>`;
  metaParts.push(repoLine);
  const statParts: string[] = [];
  if (content.stars) statParts.push(`Stars ${content.stars}`);
  if (content.language) statParts.push(`语言 ${content.language}`);
  if (statParts.length > 0) metaParts.push(`<p>${escapeSnapshotHtml(statParts.join(' · '))}</p>`);
  if (content.topics.length > 0) {
    metaParts.push(
      `<p>${content.topics
        .map((topic) => `<span class="fullfold-github-topic">${escapeSnapshotHtml(topic)}</span>`)
        .join('')}</p>`,
    );
  }
  if (content.description) metaParts.push(`<p>${escapeSnapshotHtml(content.description)}</p>`);
  const bodyHtml = buildSnapshotShell({
    site: 'GitHub',
    title: content.title,
    author: content.author,
    sourceUrl: content.sourceUrl,
    bodyHtml: [
      `<div class="fullfold-github-meta">${metaParts.join('')}</div>`,
      content.readme?.html
        ? `<div class="markdown-body fullfold-github-section">${content.readme.html}</div>`
        : '',
    ].join(''),
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
    minimal: true,
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: content.title,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${GITHUB_SNAPSHOT_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}

/* ------------------------------------------------------------------ */
/* Issue / PR                                                          */
/* ------------------------------------------------------------------ */

export interface GithubIssueComment {
  author: string | null;
  publishedAt: string | null;
  body: GithubMarkdownResult;
  isMain: boolean;
}

export interface GithubIssueContent {
  kind: 'issue';
  ref: GithubDiscussionRef;
  title: string;
  author: string | null;
  publishedAt: string | null;
  state: string | null;
  labels: string[];
  main: GithubIssueComment | null;
  comments: GithubIssueComment[];
  sourceUrl: string;
}

const GITHUB_ISSUE_NOISE =
  '#partial-discussion-sidebar, .Layout-sidebar, aside, header, nav, footer, ' +
  '.js-recommended-issues, [data-testid="related-issues"], [data-testid*="recommend" i], ' +
  '.timeline-comment-box, .js-comment-form, [data-testid="comment-composer"], ' +
  '.review-comment-form, .gh-header-actions, .AppHeader';

function issueTitle(doc: Document, ref: GithubDiscussionRef): string {
  for (const selector of [
    '[data-testid="issue-title"]',
    '[data-testid="pull-request-title"]',
    '[data-telemetry-action="pull_requests.header.region"] h1 [class*="markdownTitle"]',
    '[data-telemetry-action="pull_requests.header.region"] h1 [data-component="Text"]',
    '[data-component="PageHeader"] h1 [class*="markdownTitle"]',
    '[data-component="PageHeader"] h1 [data-component="Text"]',
    'bdi.js-issue-title',
    '.js-issue-title',
    '.gh-header-title bdi',
  ]) {
    const value = stripIssueTitleSuffix(textOf(doc.querySelector(selector)));
    if (value) return value;
  }
  const header = textOf(doc.querySelector('.gh-header-title'));
  if (header) {
    const cleaned = stripIssueTitleSuffix(header.replace(/\s*#\d+\s*$/, ''));
    if (cleaned) return cleaned;
  }
  const og = stripIssueTitleSuffix(metaContent(doc, 'meta[property="og:title"]'));
  if (og) return og;
  return stripIssueTitleSuffix(doc.title ?? '') || `${ref.kind === 'pr' ? 'PR' : 'Issue'} #${ref.number}`;
}

function commentBodyRoot(candidate: Element): Element | null {
  if (
    candidate.matches('[data-testid="comment-body"], .comment-body, .markdown-body') &&
    !candidate.closest('.timeline-comment-box, .js-comment-form, [data-testid="comment-composer"]')
  ) {
    return candidate;
  }
  for (const selector of [
    '[data-testid="comment-body"]',
    '[data-testid="issue-body"] .comment-body',
    '.comment-body',
    '[data-testid="markdown-body"]',
    '.markdown-body',
  ]) {
    const found = candidate.querySelector(selector);
    if (found && !found.closest('.timeline-comment-box, .js-comment-form, [data-testid="comment-composer"]')) {
      return found;
    }
  }
  return null;
}

function authorHasBotBadge(el: Element): boolean {
  if (/\[bot\]/i.test(el.textContent ?? '')) return true;
  const href = el.getAttribute('href') ?? '';
  if (/^(?:https?:\/\/github\.com)?\/apps\//i.test(href)) return true;
  let scope: Element | null = el.parentElement;
  for (let depth = 0; scope && depth < 2; depth += 1, scope = scope.parentElement) {
    for (const label of Array.from(scope.querySelectorAll('.Label, [data-component="Label"], [class*="Label"]'))) {
      if (label === el || el.contains(label) || label.contains(el)) continue;
      if (/^bot$/i.test(textOf(label))) return true;
    }
  }
  return false;
}

function normalizeAuthor(el: Element, raw: string): string {
  const value = raw.replace(/\s+/g, ' ').trim().replace(/^@/, '');
  if (!value) return '';
  if (/\[bot\]$/i.test(value)) return value;
  if (authorHasBotBadge(el)) return `${value}[bot]`;
  const href = el.getAttribute('href') ?? el.closest('a[href]')?.getAttribute('href') ?? '';
  try {
    const url = new URL(href, 'https://github.com');
    if (url.hostname === 'github.com') {
      const match = url.pathname.match(/^\/([^/]+)\/?$/);
      if (match?.[1] && !/^apps$/i.test(match[1]) && /\([^()]+\)\s*$/.test(value)) {
        // React 作者头部显示 "显示名 (login)"，落盘统一取 login；旧 DOM 的 .author 本身就是 login。
        return match[1];
      }
    }
  } catch {
    // 非绝对路径等异常忽略，回退显示名。
  }
  return value;
}

function commentAuthor(candidate: Element, body: Element): string | null {
  const header =
    candidate.querySelector(
      '.timeline-comment-header, .comment-header, [data-testid="comment-header"], header',
    ) ?? candidate;
  for (const selector of [
    '[data-testid="issue-body-header-author"]',
    '[data-testid="issue-author"]',
    '[data-testid="comment-author"]',
    '[data-testid="comment-subject-author"]',
    'a[class*="AuthorName"]',
    '.AuthorName',
    'a.author',
    '.author',
    '[data-rel="author"]',
    '.author-name',
  ]) {
    for (const el of Array.from(header.querySelectorAll(selector))) {
      if (body.contains(el)) continue;
      const raw = textOf(el);
      if (!raw) continue;
      const anchor = el.tagName === 'A' ? el : el.closest('a[href]');
      const value = normalizeAuthor(anchor ?? el, raw);
      if (value) return value;
    }
  }
  return null;
}

function commentDate(candidate: Element): string | null {
  const time = candidate.querySelector('relative-time[datetime], time[datetime], relative-time, time');
  return dateOnly(time?.getAttribute('datetime') ?? textOf(time));
}

function issueCommentCandidates(doc: Document): Element[] {
  const scope =
    doc.querySelector('#discussion_bucket .js-discussion') ??
    doc.querySelector('#discussion_bucket') ??
    doc.querySelector('[data-testid="issue-viewer"]') ??
    doc.querySelector('#issue-viewer') ??
    doc.querySelector('main') ??
    doc;
  const all = Array.from(
    scope.querySelectorAll(
      '.js-comment-container, .timeline-comment, [data-testid="issue-body"], [data-testid="issue-comment"], [data-testid^="comment-viewer-outer-box-"]',
    ),
  ).filter((el) => {
    if (el.closest(GITHUB_ISSUE_NOISE)) return false;
    if (el.matches('.timeline-comment-box, .js-comment-form, [data-testid="comment-composer"]')) return false;
    return Boolean(commentBodyRoot(el));
  });
  // 结构化楼层容器优先（同时包住作者头部与正文）；只有没有楼层容器时才退回 data-testid。
  const containers = all.filter((el) =>
    el.matches(
      '.js-comment-container, .timeline-comment, [data-testid="issue-body"], [data-testid^="comment-viewer-outer-box-"]',
    ),
  );
  const raw = containers.length > 0 ? containers : all;
  // 外层容器包内层时保留外层，避免丢掉作者头部或把同一楼拆成两条。
  return raw.filter((el) => !raw.some((other) => other !== el && other.contains(el)));
}

function issueState(doc: Document): string | null {
  for (const selector of [
    '[data-testid="issue-state"]',
    '.gh-header-meta .State',
    '.State--open',
    '.State--closed',
    '.State--merged',
  ]) {
    const value = textOf(doc.querySelector(selector));
    if (value) return value;
  }
  return null;
}

function issueLabels(doc: Document): string[] {
  const labels: string[] = [];
  for (const el of Array.from(
    doc.querySelectorAll('[data-testid="issue-label"], .IssueLabel, a.IssueLabel'),
  )) {
    if (el.closest('#partial-discussion-sidebar, .Layout-sidebar, aside')) continue;
    const value = textOf(el);
    if (value && !labels.includes(value)) labels.push(value);
  }
  return labels;
}

export function parseGithubIssueContent(doc: Document, pageUrl: string): GithubIssueContent | null {
  const ref = githubDiscussionFromUrl(pageUrl);
  if (!ref) return null;
  const base = doc.baseURI && doc.baseURI !== 'about:blank' ? doc.baseURI : pageUrl;
  const title = issueTitle(doc, ref);
  const parsed: GithubIssueComment[] = [];
  for (const candidate of issueCommentCandidates(doc)) {
    const bodyRoot = commentBodyRoot(candidate);
    if (!bodyRoot) continue;
    const body = githubDomToMarkdown(bodyRoot, base);
    if (!body.markdown && body.images.length === 0) continue;
    parsed.push({
      author: commentAuthor(candidate, bodyRoot),
      publishedAt: commentDate(candidate),
      body,
      isMain: false,
    });
  }
  const mainIndex = parsed.findIndex((comment) =>
    Boolean(comment.author) || Boolean(comment.publishedAt),
  );
  const main = mainIndex >= 0 ? parsed[mainIndex]! : parsed[0] ?? null;
  if (main) main.isMain = true;
  const comments = parsed.filter((comment) => comment !== main);
  if (!title && !main) return null;
  return {
    kind: 'issue',
    ref,
    title,
    author: main?.author ?? null,
    publishedAt: main?.publishedAt ?? null,
    state: issueState(doc),
    labels: issueLabels(doc),
    main,
    comments,
    sourceUrl: githubDiscussionCanonicalUrl(ref),
  };
}

function commentHeading(comment: GithubIssueComment, level: '##' | '###'): string {
  const author = comment.author ? `**${comment.author}**` : '匿名';
  return comment.publishedAt ? `${level} ${author} · ${comment.publishedAt}` : `${level} ${author}`;
}

function renderIssueMarkdown(content: GithubIssueContent): string {
  const lines: string[] = [`# ${content.title}`, ''];
  const kindLabel = content.ref.kind === 'pr' ? 'PR' : 'Issue';
  lines.push(`- 仓库：${content.ref.owner}/${content.ref.repo}`);
  lines.push(`- ${kindLabel}：#${content.ref.number}`);
  if (content.author) lines.push(`- 作者：${content.author}`);
  if (content.state) lines.push(`- 状态：${content.state}`);
  if (content.labels.length > 0) lines.push(`- 标签：${content.labels.join(', ')}`);
  lines.push('');
  lines.push(tf('[在 GitHub 查看讨论]({0})', content.sourceUrl), '');
  if (content.main) {
    lines.push('## 主帖', '');
    lines.push(commentHeading(content.main, '###'), '');
    lines.push(content.main.body.markdown);
    lines.push('');
  }
  if (content.comments.length > 0) {
    lines.push('## 评论', '');
    for (const comment of content.comments) {
      lines.push(commentHeading(comment, '###'), '');
      lines.push(comment.body.markdown, '');
    }
  }
  return lines.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

function renderIssueSnapshot(
  doc: Document,
  pageUrl: string,
  content: GithubIssueContent,
): SnapshotDocument | null {
  const metaParts: string[] = [
    `<p><strong>仓库</strong>：${escapeSnapshotHtml(`${content.ref.owner}/${content.ref.repo}`)}</p>`,
    `<p><strong>${content.ref.kind === 'pr' ? 'PR' : 'Issue'}</strong>：#${escapeSnapshotHtml(
      content.ref.number,
    )}${content.state ? ` · ${escapeSnapshotHtml(content.state)}` : ''}</p>`,
  ];
  if (content.labels.length > 0) {
    metaParts.push(
      `<p>${content.labels
        .map((label) => `<span class="fullfold-github-topic">${escapeSnapshotHtml(label)}</span>`)
        .join('')}</p>`,
    );
  }
  const commentHtml = (comment: GithubIssueComment): string =>
    `<div class="fullfold-github-comment"><p class="fullfold-github-author">${escapeSnapshotHtml(
      comment.author ?? '匿名',
    )}${
      comment.publishedAt
        ? `<span class="fullfold-github-time">${escapeSnapshotHtml(comment.publishedAt)}</span>`
        : ''
    }</p><div class="markdown-body">${comment.body.html}</div></div>`;
  const bodyHtml = buildSnapshotShell({
    site: 'GitHub',
    title: content.title,
    author: content.author,
    publishedAt: content.publishedAt,
    sourceUrl: content.sourceUrl,
    bodyHtml: [
      `<div class="fullfold-github-meta">${metaParts.join('')}</div>`,
      content.main
        ? `<section class="fullfold-github-section"><h2>主帖</h2>${commentHtml(content.main)}</section>`
        : '',
      content.comments.length > 0
        ? `<section class="fullfold-github-section"><h2>评论</h2>${content.comments
            .map(commentHtml)
            .join('')}</section>`
        : '',
    ].join(''),
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
    minimal: true,
  });
  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: content.title,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${GITHUB_SNAPSHOT_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}

/* ------------------------------------------------------------------ */
/* 文章渲染与适配器                                                    */
/* ------------------------------------------------------------------ */

function attachGithubSnapshot(article: ExtractedArticle, snapshot: SnapshotDocument | null): void {
  if (!snapshot || !snapshot.html) return;
  article.snapshotHtml = snapshot.html;
  const seen = new Set(article.inlineImages);
  for (const url of snapshot.images) {
    if (url && !seen.has(url)) {
      seen.add(url);
      article.inlineImages.push(url);
    }
  }
}

export function renderGithubArticle(
  doc: Document,
  pageUrl: string,
): ArticleExtraction {
  const kind = githubPageKind(pageUrl);
  if (!kind) return { ok: false, error: t('不是可识别的 GitHub 仓库或 Issue 页面。') };
  if (kind === 'repo') {
    const content = parseGithubRepoContent(doc, pageUrl);
    if (!content) {
      return { ok: false, error: t('没能读取到 GitHub 仓库内容，请等页面加载完成后再试。') };
    }
    const markdown = renderRepoMarkdown(content);
    const images = content.readme?.images ?? [];
    const article: ExtractedArticle = {
      title: content.title,
      author: content.author,
      published_at: null,
      excerpt: content.description.slice(0, 120) || null,
      site: 'github.com',
      cover: images[0] ?? null,
      markdown,
      html: '',
      text: markdown,
      inlineImages: [...images],
      wordCount: markdown.length,
      sourceUrl: content.sourceUrl,
    };
    try {
      attachGithubSnapshot(article, renderRepoSnapshot(doc, pageUrl, content));
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.warn(tf('[fullfold] GitHub 快照生成失败，仅保留纯净阅读：{0}', detail));
    }
    return { ok: true, article };
  }
  const content = parseGithubIssueContent(doc, pageUrl);
  if (!content) {
    return { ok: false, error: t('没能读取到 GitHub Issue 内容，请等页面加载完成后再试。') };
  }
  const markdown = renderIssueMarkdown(content);
  const images = dedupe([
    ...(content.main?.body.images ?? []),
    ...content.comments.flatMap((comment) => comment.body.images),
  ]);
  const mainText = (content.main?.body.markdown ?? '')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/[#>*_`]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  const article: ExtractedArticle = {
    title: content.title,
    author: content.author,
    published_at: content.publishedAt,
    excerpt: mainText.slice(0, 120) || null,
    site: 'github.com',
    cover: images[0] ?? null,
    markdown,
    html: '',
    text: markdown,
    inlineImages: images,
    wordCount: markdown.length,
    sourceUrl: content.sourceUrl,
  };
  try {
    attachGithubSnapshot(article, renderIssueSnapshot(doc, pageUrl, content));
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(tf('[fullfold] GitHub 快照生成失败，仅保留纯净阅读：{0}', detail));
  }
  return { ok: true, article };
}

function githubCollectedImages(doc: Document, pageUrl: string): string[] {
  const kind = githubPageKind(pageUrl);
  if (kind === 'repo') return parseGithubRepoContent(doc, pageUrl)?.readme?.images ?? [];
  const content = parseGithubIssueContent(doc, pageUrl);
  if (!content) return [];
  return dedupe([
    ...(content.main?.body.images ?? []),
    ...content.comments.flatMap((comment) => comment.body.images),
  ]);
}

export const githubSiteAdapter: SiteAdapter = {
  id: 'github',
  siteLabel: 'GitHub',
  matchUrl: (url) => githubPageKind(url) !== null,
  probe: (_doc, url): SiteProbeResult | null => {
    const kind = githubPageKind(url);
    if (!kind) return null;
    const pageKind = kind;
    const badge =
      kind === 'repo'
        ? t('已识别：GitHub 仓库')
        : kind === 'pr'
          ? t('已识别：GitHub PR')
          : t('已识别：GitHub Issue');
    return {
      siteId: 'github',
      siteLabel: 'GitHub',
      pageKind,
      badgeText: badge,
      description: t('仓库元信息、Topics 与 README（保留代码块语言）或 Issue 主帖与评论干净保存。'),
      preferredTab: 'article',
    };
  },
  extractArticle: async (doc, _win, url): Promise<ArticleExtraction> => {
    return renderGithubArticle(doc, url);
  },
  collectImages: async (doc, _win, url): Promise<SiteCollectedImages | null> => {
    const images = githubCollectedImages(doc, url);
    if (images.length === 0) return null;
    const collected: CollectedPageImage[] = images.map((imageUrl) => ({
      url: imageUrl,
      alt: doc.title ?? '',
      caption: '',
      width: 0,
      height: 0,
      sourceUrl: githubPageKind(url) === 'repo' ? githubRepoCanonicalUrl(githubRepoFromUrl(url)!) : url,
      previewUrl: imageUrl,
    }));
    return {
      pageUrl: url,
      pageTitle: doc.title ?? '',
      author: null,
      sourceUrl: githubPageKind(url) === 'repo' ? githubRepoCanonicalUrl(githubRepoFromUrl(url)!) : url,
      images: collected,
    };
  },
};
