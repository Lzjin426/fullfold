import { describe, expect, it } from 'vitest';
import {
  badCodeMessage,
  editionLabel,
  editionOf,
  foundDesktopTitle,
  pairedMessage,
} from '../src/lib/edition';

describe('桌面端版本标签', () => {
  it('release / dev 映射到带版本名的显示名', () => {
    expect(editionOf({ edition: 'release' })).toBe('release');
    expect(editionOf({ edition: 'dev' })).toBe('dev');
    expect(editionLabel('release')).toBe('Fullfold（正式版）');
    expect(editionLabel('dev')).toBe('Fullfold Dev（开发版）');
  });

  it('老桌面端没有 edition 字段时退回 Fullfold', () => {
    expect(editionOf({})).toBe('unknown');
    expect(editionOf(null)).toBe('unknown');
    expect(editionOf(undefined)).toBe('unknown');
    expect(editionOf({ edition: 'something-new' })).toBe('unknown');
    expect(editionLabel('unknown')).toBe('Fullfold');
    expect(foundDesktopTitle('unknown')).toBe('已找到 Fullfold 桌面端，完成配对即可开始剪藏');
  });

  it('配对码错误提示按当前连到的版本分支', () => {
    expect(badCodeMessage('release')).toContain('现在连到的是正式版');
    expect(badCodeMessage('release')).toContain('先退出正式版再试');
    expect(badCodeMessage('dev')).toBe('配对码不对或已过期，请在开发版设置里重新生成。');
    expect(badCodeMessage('unknown')).toBe('配对码错误或已过期，请在 Fullfold 设置里重新生成。');
  });

  it('配对成功文案带上版本名', () => {
    expect(pairedMessage('release')).toBe('已绑定 Fullfold（正式版），可以开始剪藏了。');
    expect(pairedMessage('dev')).toBe('已绑定 Fullfold Dev（开发版），可以开始剪藏了。');
    expect(pairedMessage('unknown')).toBe('已绑定这台电脑上的 Fullfold，可以开始剪藏了。');
  });
});
