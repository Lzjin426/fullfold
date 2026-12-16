import { describe, expect, it } from 'vitest';
import { classifyCaptureError } from '../src/lib/captureThrottle';
import { regionCaptureErrorMessage } from '../src/content/screenshot';

describe('区域截图失败分类与可执行指引', () => {
  it('区分权限、上下文失效、限频、标签切换/不活跃与其他错误', () => {
    expect(
      classifyCaptureError("Either the '<all_urls>' or 'activeTab' permission is required."),
    ).toBe('permission');
    expect(classifyCaptureError('Extension context invalidated.')).toBe('context');
    expect(
      classifyCaptureError(
        "Failed to execute 'captureVisibleTab' on 'Tabs': This request exceeds the MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND quota.",
      ),
    ).toBe('rate-limit');
    expect(classifyCaptureError('Unknown error', 'inactive-tab')).toBe('inactive-tab');
    expect(classifyCaptureError('', 'tab-switched')).toBe('tab-switched');
    expect(classifyCaptureError('', 'unsupported')).toBe('unsupported');
    expect(classifyCaptureError('', 'viewport-changed')).toBe('viewport-changed');
    expect(classifyCaptureError('The message port closed before a response was received.')).toBe(
      'port-closed',
    );
    expect(
      classifyCaptureError(
        'A listener indicated an asynchronous response by returning true, but the message channel closed before a response was received.',
      ),
    ).toBe('port-closed');
    expect(
      classifyCaptureError('Could not establish connection. Receiving end does not exist.'),
    ).toBe('port-closed');
    expect(classifyCaptureError('', 'port-closed')).toBe('port-closed');
    expect(classifyCaptureError('Something odd happened')).toBe('unknown');
  });

  it('文案给出真实下一步，不把权限/上下文/切换一律误报为“置于前台”', () => {
    const permission = regionCaptureErrorMessage('permission');
    expect(permission).toContain('工具栏');
    expect(permission).toContain('选区会保留');
    expect(permission).not.toContain('前台');

    const context = regionCaptureErrorMessage('context');
    expect(context).toContain('刷新页面');
    expect(context).toContain('更新');
    const portClosed = regionCaptureErrorMessage('port-closed');
    expect(portClosed).toContain('连接中断');
    expect(portClosed).not.toContain('更新');

    const inactive = regionCaptureErrorMessage('inactive-tab');
    expect(inactive).toContain('原标签页');

    const switched = regionCaptureErrorMessage('tab-switched');
    expect(switched).toContain('丢弃');
    expect(switched).toContain('选区会保留');

    expect(regionCaptureErrorMessage('unknown')).toContain('选区会保留');
    expect(regionCaptureErrorMessage('rate-limit')).toBe('截图请求太频繁，请稍后重试。');
    const viewportChanged = regionCaptureErrorMessage('viewport-changed');
    expect(viewportChanged).toContain('重新框选');
    expect(viewportChanged).not.toContain('选区会保留');
  });
});
