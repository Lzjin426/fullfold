import { describe, expect, it } from 'vitest';
import { describeFailure } from '../src/lib/errors';

describe('describeFailure：给用户看的大白话失败原因', () => {
  it('体积超限时建议改存精选图片', () => {
    const copy = describeFailure('内容超过大小限制，请减少图片数量或换更短的页面。');
    expect(copy.message).toContain('单次上限');
    expect(copy.message).toContain('本次没有保存');
    expect(copy.suggestImages).toBe(true);
  });

  it('403 拒绝给出可操作建议，且不出现技术黑话', () => {
    const copy = describeFailure('API error: 403 Forbidden');
    expect(copy.message).toContain('拒绝');
    expect(copy.message).not.toContain('防盗链');
    expect(copy.suggestImages).toBe(true);
  });

  it('网络中断与超时区分提示', () => {
    expect(describeFailure('TypeError: Failed to fetch').message).toContain('网络');
    expect(describeFailure('Error: request timeout').message).toContain('超时');
  });

  it('不把英文堆栈原文丢给用户', () => {
    const copy = describeFailure(
      'TypeError: Cannot read properties of undefined\n    at extract (content.js:42:13)\n    at main (content.js:9:1)',
    );
    expect(copy.message).not.toContain('TypeError');
    expect(copy.message).not.toContain('at extract');
    expect(copy.message).toMatch(/[\u3400-\u9fff]/);
  });

  it('空错误也有兜底文案', () => {
    expect(describeFailure('').message.length).toBeGreaterThan(0);
    expect(describeFailure(undefined).message.length).toBeGreaterThan(0);
  });
});
