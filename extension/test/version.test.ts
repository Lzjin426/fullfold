import { describe, expect, it } from 'vitest';
import { compareVersions, isOlder, parseVersion } from '../src/lib/version';

describe('插件版本比较', () => {
  it('解析三段式数字，允许首尾空白', () => {
    expect(parseVersion('0.2.1')).toEqual({ major: 0, minor: 2, patch: 1 });
    expect(parseVersion(' 10.20.30 ')).toEqual({ major: 10, minor: 20, patch: 30 });
  });

  it('非三段式版本一律不解析（绝不误报）', () => {
    expect(parseVersion('0.2')).toBeNull();
    expect(parseVersion('0.2.1.4')).toBeNull();
    expect(parseVersion('v0.2.1')).toBeNull();
    expect(parseVersion('latest')).toBeNull();
    expect(parseVersion('')).toBeNull();
    expect(parseVersion(null)).toBeNull();
    expect(parseVersion(undefined)).toBeNull();
  });

  it('逐段比较大小', () => {
    expect(compareVersions('0.2.0', '0.2.1')).toBe(-1);
    expect(compareVersions('0.2.1', '0.2.1')).toBe(0);
    expect(compareVersions('0.2.2', '0.2.1')).toBe(1);
    expect(compareVersions('0.1.9', '0.2.0')).toBe(-1);
    expect(compareVersions('1.0.0', '0.9.9')).toBe(1);
    expect(compareVersions('10.0.0', '9.9.9')).toBe(1);
    // 数字比较而不是字符串比较：0.10 > 0.9。
    expect(compareVersions('0.10.0', '0.9.0')).toBe(1);
    expect(compareVersions('0.2.0', 'latest')).toBeNull();
    expect(compareVersions(null, '0.2.1')).toBeNull();
  });

  it('只有当前版本落后才提示', () => {
    expect(isOlder('0.2.0', '0.2.1')).toBe(true);
    expect(isOlder('0.1.9', '0.2.0')).toBe(true);
    expect(isOlder('0.2.1', '0.2.1')).toBe(false);
    expect(isOlder('0.2.2', '0.2.1')).toBe(false);
    // 任一侧缺失/非法都不提示。
    expect(isOlder(undefined, '0.2.1')).toBe(false);
    expect(isOlder('0.2.0', undefined)).toBe(false);
    expect(isOlder('0.2.0', null)).toBe(false);
    expect(isOlder('0.2.0', 'latest')).toBe(false);
  });
});
