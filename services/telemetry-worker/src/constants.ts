//! 共享常量：客户端、Worker 与脚本的契约只在这里定义一次。

export const COUNTER_KEYS = [
  "app_open",
  "clip_save",
  "image_save",
  "export_quiet",
  "export_obsidian",
  "external_vault_open",
  "search_open",
] as const;

export type CounterKey = (typeof COUNTER_KEYS)[number];

export const ALLOWED_OS = ["windows", "macos", "linux"] as const;
export const ALLOWED_ARCH = [
  "x86_64",
  "aarch64",
  "arm64",
  "armv7",
  "arm",
  "x86",
  "i686",
  "riscv64",
  "s390x",
  "powerpc64",
] as const;

export const MAX_BODY_BYTES = 4096;
export const MAX_COUNTER_VALUE = 1_000_000;

export const GITHUB_REPO_PATH = "Lzjin426/fullfold";
export const GITHUB_RELEASE_URL =
  `https://api.github.com/repos/${GITHUB_REPO_PATH}/releases/latest`;
/// 无 Token 网页回退：`/releases/latest` 302 到 `/releases/tag/<tag>`，
/// `/releases/expanded_assets/<tag>` 返回资产列表 HTML。仅在 API 回退时使用。
export const GITHUB_WEB_RELEASES_URL =
  `https://github.com/${GITHUB_REPO_PATH}/releases`;
export const GITHUB_WEB_LATEST_URL = `${GITHUB_WEB_RELEASES_URL}/latest`;
export const RELAY_USER_AGENT = "Fullfold-Update-Relay";

export function githubExpandedAssetsUrl(tag: string): string {
  return `${GITHUB_WEB_RELEASES_URL}/expanded_assets/${encodeURIComponent(tag)}`;
}

export function githubReleasePageUrl(tag: string): string {
  return `${GITHUB_WEB_RELEASES_URL}/tag/${encodeURIComponent(tag)}`;
}

export function githubAssetDownloadUrl(tag: string, name: string): string {
  return `${GITHUB_WEB_RELEASES_URL}/download/${encodeURIComponent(tag)}/${encodeURIComponent(name)}`;
}

/// 边缘缓存 TTL：10 分钟（契约要求 5–10 分钟）。
export const CACHE_TTL_SECONDS = 600;
export const STATS_WINDOW_DAYS = 30;

export const RELEASE_FIELDS = [
  "tag_name",
  "html_url",
  "body",
  "published_at",
  "assets",
] as const;
