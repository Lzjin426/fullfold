import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  containsLocalUserIdentifier,
  deriveLocalUserIdentifiers,
  evidenceIdentifierFinding,
  localUserIdentifiers,
  privacyIdentifierFinding,
} from './privacy-identifiers.mjs';

function unixRoot(owner: string): string {
  return path.posix.join('/', 'Users', owner, 'orca', 'workspaces', 'repo');
}

function windowsRoot(owner: string): string {
  return path.win32.join('C:\\', 'Users', owner, 'repo');
}

describe('real-entry 隐私审计动态用户标识（离线合成检查）', () => {
  it('从环境变量、主目录、系统用户信息与工作树路径动态提取标识', () => {
    const ids = deriveLocalUserIdentifiers({
      env: {
        USER: '  ToyUser  ',
        LOGNAME: 'logowner',
        USERNAME: 'WinOwner',
        HOME: path.posix.join('/', 'home', 'env-home-owner'),
      },
      homedir: path.posix.join('/', 'home', 'home-owner'),
      userInfo: { username: 'sys-owner' },
      worktreeRoot: unixRoot('sample-owner-42'),
    });
    expect(ids).toEqual([
      'env-home-owner',
      'home-owner',
      'logowner',
      'sample-owner-42',
      'sys-owner',
      'toyuser',
      'winowner',
    ].sort());
  });

  it('安全过滤短标识、空值与控制字符，并支持 Windows 工作树路径', () => {
    const empty = deriveLocalUserIdentifiers({
      env: { USER: 'ab', LOGNAME: ' x ', USERNAME: 'bad\nname' },
      homedir: '/',
      userInfo: { username: '' },
      worktreeRoot: path.posix.join('/tmp', 'repo'),
    });
    expect(empty).toEqual([]);

    const win = deriveLocalUserIdentifiers({
      env: {},
      homedir: path.win32.join('C:\\', 'Users', 'win-owner-7'),
      userInfo: null,
      worktreeRoot: windowsRoot('win-owner-7'),
    });
    expect(win).toEqual(['win-owner-7']);
  });

  it('两处隐私 finding 代码仍可命中动态标识且干净合成证据不误报', () => {
    const ids = deriveLocalUserIdentifiers({
      env: { USER: 'ToyUser99' },
      homedir: '',
      userInfo: null,
      worktreeRoot: '',
    });
    const cleanRaw = JSON.stringify({
      title: '合成文章',
      author: 'Alice',
      source_url: 'http://127.0.0.1:5177/sample',
      tags: ['合成'],
    });
    const leakedRaw = JSON.stringify({ title: '由 TOYUSER99 生成的草稿', author: 'Alice' });

    expect(privacyIdentifierFinding(cleanRaw, ids)).toBeNull();
    expect(privacyIdentifierFinding(leakedRaw, ids)).toBe('private-path:worktree-owner');
    expect(evidenceIdentifierFinding(`clean evidence ${cleanRaw}`, ids)).toBeNull();
    expect(evidenceIdentifierFinding('log owner toyuser99/report', ids)).toBe('local-user-name');
  });

  it('标识含正则元字符时只按字面匹配，不引入通配符误报', () => {
    const ids = deriveLocalUserIdentifiers({
      env: { USER: 'dev.user+tag' },
      homedir: '',
      userInfo: null,
      worktreeRoot: '',
    });
    expect(containsLocalUserIdentifier('owner DEV.USER+TAG', ids)).toBe(true);
    expect(containsLocalUserIdentifier('owner dev.user+tag', ids)).toBe(true);
    expect(containsLocalUserIdentifier('owner devXuser+tag', ids)).toBe(false);
  });

  it('当前运行环境/工作树路径的动态标识可直接驱动合成泄漏检测', () => {
    const ids = localUserIdentifiers(process.cwd());
    expect(Array.isArray(ids)).toBe(true);
    for (const id of ids) {
      expect(evidenceIdentifierFinding(`synthetic leak ${id.toUpperCase()}`, ids)).toBe(
        'local-user-name',
      );
    }
    expect(evidenceIdentifierFinding('synthetic clean evidence for Alice', [])).toBeNull();
  });
});
