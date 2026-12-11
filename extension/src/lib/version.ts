/**
 * 插件版本号比较（三段式数字，与桌面端 `extension_version.rs` 同一口径）。
 *
 * 只在「当前版本 < 内置最新版本」时提示；任何一段解析失败都不提示，绝不误报。
 */

export interface ParsedVersion {
  major: number;
  minor: number;
  patch: number;
}

/** 解析 `数字.数字.数字`；带空白会被去掉，其余写法返回 null。 */
export function parseVersion(raw: string | null | undefined): ParsedVersion | null {
  if (typeof raw !== 'string') return null;
  const match = /^\s*(\d+)\.(\d+)\.(\d+)\s*$/.exec(raw);
  if (!match) return null;
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
  };
}

/** 比较两个版本：a 旧于 b 返回 -1，相同返回 0，a 新于 b 返回 1；解析失败返回 null。 */
export function compareVersions(a: string | null | undefined, b: string | null | undefined): number | null {
  const left = parseVersion(a);
  const right = parseVersion(b);
  if (!left || !right) return null;
  if (left.major !== right.major) return left.major < right.major ? -1 : 1;
  if (left.minor !== right.minor) return left.minor < right.minor ? -1 : 1;
  if (left.patch !== right.patch) return left.patch < right.patch ? -1 : 1;
  return 0;
}

/** 当前插件是否落后于桌面端内置的最新版本。 */
export function isOlder(current: string | null | undefined, latest: string | null | undefined): boolean {
  return compareVersions(current, latest) === -1;
}
