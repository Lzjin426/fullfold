import { describe, expect, it } from 'vitest';
import { classifyCaptureReport } from '../src/lib/report';

describe('capture report 结果判定', () => {
  it('有新增才是 saved；重复、失败、全 0 与畸形报告分别归类', () => {
    expect(
      classifyCaptureReport({ accepted: 1, duplicates: 0, failed: [], items: ['a'] }),
    ).toBe('saved');
    expect(
      classifyCaptureReport({
        accepted: 1,
        duplicates: 2,
        failed: [{ url: 'u', reason: 'r' }],
        items: ['a'],
      }),
    ).toBe('saved');
    expect(
      classifyCaptureReport({ accepted: 0, duplicates: 1, failed: [], items: [] }),
    ).toBe('exists');
    expect(
      classifyCaptureReport({
        accepted: 0,
        duplicates: 0,
        failed: [{ url: 'u', reason: 'r' }],
        items: [],
      }),
    ).toBe('failed');
    expect(
      classifyCaptureReport({ accepted: 0, duplicates: 0, failed: [], items: [] }),
    ).toBe('unknown');
    expect(
      classifyCaptureReport({
        accepted: 0,
        duplicates: 1,
        failed: [{ url: 'u', reason: 'r' }],
        items: [],
      }),
    ).toBe('failed');
    expect(classifyCaptureReport(null)).toBe('unknown');
    expect(classifyCaptureReport({ accepted: -1, duplicates: 0, failed: [], items: [] })).toBe(
      'unknown',
    );
    expect(
      classifyCaptureReport({
        accepted: Number.NaN,
        duplicates: 0,
        failed: [],
        items: [],
      }),
    ).toBe('unknown');
  });
});
