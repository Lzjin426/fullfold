/**
 * GitHub URL 分类单一真相源（页内按钮、content script 与站点适配器共用）：
 * - 仓库首页 `/owner/repo` → repo；
 * - Issue `/owner/repo/issues/42` → issue；
 * - PR `/owner/repo/pull/42` → pr（页内按钮按 Issue 讨论页处理）。
 * 纯字符串解析，不依赖 DOM 或站点适配器，避免 content 包被整块提取逻辑拖大。
 */
export type GithubPageKind = 'repo' | 'issue' | 'pr';

const GITHUB_HOSTS = new Set(['github.com', 'www.github.com']);

/** GitHub 顶层保留路由：不是用户名，不能把 /settings/profile 当仓库页。 */
const RESERVED_OWNERS = new Set([
  'about',
  'account',
  'apps',
  'blog',
  'business',
  'codespaces',
  'collections',
  'contact',
  'customer-stories',
  'dashboard',
  'discussions',
  'education',
  'enterprise',
  'events',
  'explore',
  'features',
  'feed',
  'gist',
  'git-guides',
  'github-copilot',
  'issues',
  'join',
  'login',
  'logout',
  'marketplace',
  'mobile',
  'new',
  'notifications',
  'open-source',
  'organizations',
  'orgs',
  'packages',
  'pricing',
  'pulls',
  'readme',
  'resources',
  'search',
  'security',
  'sessions',
  'settings',
  'signup',
  'site',
  'solutions',
  'sponsors',
  'stars',
  'team',
  'topics',
  'trending',
  'users',
  'watching',
]);

/** 仓库名位置上的保留 tab，避免把 /owner/issues 误当仓库。 */
const RESERVED_REPOS = new Set([
  'actions',
  'archive',
  'blame',
  'blob',
  'branches',
  'codespaces',
  'commits',
  'compare',
  'discussions',
  'edit',
  'find',
  'forks',
  'graphs',
  'issues',
  'labels',
  'milestones',
  'network',
  'new',
  'packages',
  'projects',
  'pulse',
  'pulls',
  'raw',
  'releases',
  'security',
  'settings',
  'stargazers',
  'tags',
  'tree',
  'watchers',
  'wiki',
]);

export function isGithubHost(host: string): boolean {
  return GITHUB_HOSTS.has(host.toLowerCase());
}

export function isGithubUrl(url: string): boolean {
  try {
    return isGithubHost(new URL(url).hostname);
  } catch {
    return false;
  }
}

export interface GithubRepoRef {
  owner: string;
  repo: string;
}

/** 解析 `/owner/repo` 形态；保留路由与非法段返回 null。 */
export function githubRepoFromPath(pathname: string): GithubRepoRef | null {
  const segments = pathname.split('/').filter(Boolean);
  if (segments.length !== 2) return null;
  const owner = segments[0]!;
  const repo = segments[1]!;
  if (RESERVED_OWNERS.has(owner.toLowerCase())) return null;
  if (RESERVED_REPOS.has(repo.toLowerCase())) return null;
  if (/[?#]/.test(owner) || /[?#]/.test(repo)) return null;
  return { owner, repo };
}

export function githubRepoFromUrl(url: string): GithubRepoRef | null {
  try {
    const u = new URL(url);
    if (!isGithubHost(u.hostname)) return null;
    return githubRepoFromPath(u.pathname);
  } catch {
    return null;
  }
}

export interface GithubDiscussionRef extends GithubRepoRef {
  kind: 'issue' | 'pr';
  number: string;
}

export function githubDiscussionFromUrl(url: string): GithubDiscussionRef | null {
  try {
    const u = new URL(url);
    if (!isGithubHost(u.hostname)) return null;
    const match = u.pathname.match(/^\/([^/]+)\/([^/]+)\/(issues|pull)\/(\d+)(?:\/|$)/i);
    if (!match) return null;
    const owner = match[1]!;
    const repo = match[2]!;
    if (RESERVED_OWNERS.has(owner.toLowerCase())) return null;
    if (RESERVED_REPOS.has(repo.toLowerCase())) return null;
    return {
      owner,
      repo,
      kind: match[3]!.toLowerCase() === 'pull' ? 'pr' : 'issue',
      number: match[4]!,
    };
  } catch {
    return null;
  }
}

export function githubPageKind(url: string): GithubPageKind | null {
  try {
    const u = new URL(url);
    if (!isGithubHost(u.hostname)) return null;
    const discussion = githubDiscussionFromUrl(url);
    if (discussion) return discussion.kind;
    if (githubRepoFromPath(u.pathname)) return 'repo';
  } catch {
    // 非法 URL 不属于 GitHub 内容页。
  }
  return null;
}

export function githubRepoCanonicalUrl(ref: GithubRepoRef): string {
  return `https://github.com/${ref.owner}/${ref.repo}`;
}

export function githubDiscussionCanonicalUrl(ref: GithubDiscussionRef): string {
  return `https://github.com/${ref.owner}/${ref.repo}/${ref.kind === 'pr' ? 'pull' : 'issues'}/${ref.number}`;
}
