// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { collectPageVideo } from '../src/lib/video';

afterEach(() => { vi.restoreAllMocks(); document.head.innerHTML = ''; document.body.innerHTML = ''; });

describe('网页视频封面', () => {
  function loadedVideo(): void {
    document.body.innerHTML = '<video src="https://example.com/video.mp4"></video>';
    const video = document.querySelector('video')!;
    Object.defineProperties(video, {
      videoWidth: { value: 1920 }, videoHeight: { value: 1080 },
      readyState: { value: 2 }, duration: { value: 5 },
    });
  }

  it('没有 poster 时优先保存已加载的视频帧', () => {
    loadedVideo();
    document.head.innerHTML = '<meta property="og:image" content="https://example.com/og.jpg">';
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
    vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockReturnValue('data:image/jpeg;base64,YQ==');
    const info = collectPageVideo();
    expect(info.hasVideo).toBe(true);
    expect(info.durationMs).toBe(5000);
    expect(info.poster).toBe('data:image/jpeg;base64,YQ==');
    expect(drawImage).toHaveBeenCalledOnce();
  });

  it('跨域截帧失败时回退页面图片，普通图片页不误判视频', () => {
    loadedVideo();
    document.head.innerHTML = '<meta property="og:image" content="https://example.com/og.jpg">';
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage() { throw new Error('tainted'); } } as unknown as CanvasRenderingContext2D);
    expect(collectPageVideo().poster).toBe('https://example.com/og.jpg');
    document.body.innerHTML = '';
    expect(collectPageVideo().hasVideo).toBe(false);
  });
});
