import {
  GITHUB_API_BASE,
  GITHUB_API_VERSION,
  WORKER_USER_AGENT,
} from "./constants.ts";
import type { Runtime } from "./types.ts";

export interface GithubIssue {
  number: number;
  title: string;
  body: string;
  labels: string[];
  created_at: string | null;
}

export interface GithubComment {
  body: string;
  created_at: string | null;
  author_association: string | null;
  user_type: string | null;
}

export type GithubResult<T> =
  | { ok: true; value: T }
  | { ok: false; status: number };

function githubHeaders(token: string): Record<string, string> {
  return {
    Authorization: `Bearer ${token}`,
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": GITHUB_API_VERSION,
    "User-Agent": WORKER_USER_AGENT,
  };
}

function parseLabels(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  const labels: string[] = [];
  for (const entry of raw) {
    if (typeof entry === "string") {
      labels.push(entry);
    } else if (typeof entry === "object" && entry !== null) {
      const name = (entry as Record<string, unknown>).name;
      if (typeof name === "string") labels.push(name);
    }
  }
  return labels;
}

function parseIssue(raw: unknown): GithubIssue | null {
  if (typeof raw !== "object" || raw === null) return null;
  const source = raw as Record<string, unknown>;
  if (typeof source.number !== "number" || !Number.isInteger(source.number)) return null;
  return {
    number: source.number,
    title: typeof source.title === "string" ? source.title : "",
    body: typeof source.body === "string" ? source.body : "",
    labels: parseLabels(source.labels),
    created_at: typeof source.created_at === "string" ? source.created_at : null,
  };
}

export async function createGithubIssue(
  runtime: Runtime,
  repo: string,
  token: string,
  payload: { title: string; body: string; labels: string[] },
): Promise<GithubResult<{ number: number }>> {
  try {
    const response = await runtime.fetchImpl(`${GITHUB_API_BASE}/repos/${repo}/issues`, {
      method: "POST",
      headers: { ...githubHeaders(token), "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!response.ok) return { ok: false, status: response.status };
    const body = (await response.json()) as unknown;
    const issue = parseIssue(body);
    if (!issue) return { ok: false, status: 502 };
    return { ok: true, value: { number: issue.number } };
  } catch {
    return { ok: false, status: 0 };
  }
}

export async function fetchGithubIssue(
  runtime: Runtime,
  repo: string,
  token: string,
  number: number,
): Promise<GithubResult<GithubIssue>> {
  try {
    const response = await runtime.fetchImpl(`${GITHUB_API_BASE}/repos/${repo}/issues/${number}`, {
      method: "GET",
      headers: githubHeaders(token),
    });
    if (!response.ok) return { ok: false, status: response.status };
    const issue = parseIssue(await response.json());
    if (!issue) return { ok: false, status: 502 };
    return { ok: true, value: issue };
  } catch {
    return { ok: false, status: 0 };
  }
}

export async function fetchGithubComments(
  runtime: Runtime,
  repo: string,
  token: string,
  number: number,
): Promise<GithubResult<GithubComment[]>> {
  try {
    const response = await runtime.fetchImpl(
      `${GITHUB_API_BASE}/repos/${repo}/issues/${number}/comments?per_page=100&page=1`,
      { method: "GET", headers: githubHeaders(token) },
    );
    if (!response.ok) return { ok: false, status: response.status };
    const raw = (await response.json()) as unknown;
    if (!Array.isArray(raw)) return { ok: false, status: 502 };
    const comments: GithubComment[] = [];
    for (const entry of raw) {
      if (typeof entry !== "object" || entry === null) continue;
      const source = entry as Record<string, unknown>;
      if (typeof source.body !== "string") continue;
      const user = typeof source.user === "object" && source.user !== null
        ? source.user as Record<string, unknown>
        : null;
      comments.push({
        body: source.body,
        created_at: typeof source.created_at === "string" ? source.created_at : null,
        author_association: typeof source.author_association === "string"
          ? source.author_association
          : null,
        user_type: typeof user?.type === "string" ? user.type : null,
      });
    }
    return { ok: true, value: comments };
  } catch {
    return { ok: false, status: 0 };
  }
}
