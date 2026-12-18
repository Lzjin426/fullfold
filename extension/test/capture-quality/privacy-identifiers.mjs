// 动态本机用户标识：只从运行环境与工作树路径提取，供离线隐私审计复用。
// 不硬编码任何用户名；标识统一小写并用字面包含匹配（不编译成正则，避免元字符误伤）。

import os from 'node:os';

const MIN_IDENTIFIER_LENGTH = 3;
const ENV_USER_KEYS = ['USER', 'LOGNAME', 'USERNAME'];
const ENV_HOME_KEYS = ['HOME', 'USERPROFILE'];
const CONTROL_CHARS = /[\u0000-\u001f\u007f]/;
const WORKTREE_OWNER = /(?:^|[\\/])(?:Users|home)[\\/]([^/\\]+)(?:[\\/]|$)/i;

function cleanIdentifier(value) {
  if (typeof value !== 'string') return '';
  const trimmed = value.trim();
  if (trimmed.length < MIN_IDENTIFIER_LENGTH) return '';
  if (CONTROL_CHARS.test(trimmed)) return '';
  return trimmed.toLowerCase();
}

function baseName(value) {
  if (typeof value !== 'string') return '';
  const normalized = value.replace(/\\/g, '/');
  const parts = normalized.split('/').filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : '';
}

function worktreeOwner(pathValue) {
  if (typeof pathValue !== 'string' || !pathValue) return '';
  const normalized = pathValue.replace(/\\/g, '/');
  const match = normalized.match(WORKTREE_OWNER);
  return match ? match[1] : '';
}

function safeHomedir() {
  try {
    return os.homedir();
  } catch {
    return '';
  }
}

function safeUserInfo() {
  try {
    return os.userInfo();
  } catch {
    return null;
  }
}

/**
 * 汇总当前环境可得到的本机用户标识（已去重、排序并小写化）。
 * 测试可显式传入 env/homedir/userInfo/worktreeRoot 以验证离线合成场景。
 */
export function deriveLocalUserIdentifiers({
  env = process.env ?? {},
  homedir,
  userInfo,
  worktreeRoot = '',
} = {}) {
  const identifiers = new Set();
  const add = (value) => {
    const cleaned = cleanIdentifier(value);
    if (cleaned) identifiers.add(cleaned);
  };
  for (const key of ENV_USER_KEYS) add(env?.[key]);
  const home = homedir === undefined ? safeHomedir() : homedir;
  add(baseName(home));
  for (const key of ENV_HOME_KEYS) add(baseName(env?.[key]));
  const info = userInfo === undefined ? safeUserInfo() : userInfo;
  add(info?.username);
  add(worktreeOwner(worktreeRoot));
  return [...identifiers].sort();
}

/** 从当前运行环境与指定工作树路径动态取得本机用户标识。 */
export function localUserIdentifiers(worktreeRoot = '') {
  return deriveLocalUserIdentifiers({ worktreeRoot });
}

/** 文本是否包含任一动态本机用户标识（大小写不敏感、字面匹配）。 */
export function containsLocalUserIdentifier(text, identifiers = localUserIdentifiers()) {
  if (typeof text !== 'string' || !text) return false;
  const haystack = text.toLowerCase();
  for (const value of identifiers ?? []) {
    const needle = cleanIdentifier(value);
    if (needle && haystack.includes(needle)) return true;
  }
  return false;
}

/** 落盘 item.json 隐私审计使用的 finding 代码；未命中返回 null。 */
export function privacyIdentifierFinding(raw, identifiers = localUserIdentifiers()) {
  return containsLocalUserIdentifier(raw, identifiers) ? 'private-path:worktree-owner' : null;
}

/** 证据文本隐私扫描使用的 finding 代码；未命中返回 null。 */
export function evidenceIdentifierFinding(text, identifiers = localUserIdentifiers()) {
  return containsLocalUserIdentifier(text, identifiers) ? 'local-user-name' : null;
}
