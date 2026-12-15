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

export const GITHUB_RELEASE_URL =
  "https://api.github.com/repos/Lzjin426/fullfold/releases/latest";
export const RELAY_USER_AGENT = "Fullfold-Update-Relay";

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
