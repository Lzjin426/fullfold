import { describe, expect, it } from 'vitest';
import { isStreamingSite, mediaSummary, nearestVariant, variantOptionLabel } from '../src/lib/videoUi';
import type { VideoVariant } from '../src/lib/video';

const variants: VideoVariant[] = [
  { url: '1080.mp4', width: 1920, height: 1080, bitrate: 4_000_000 },
  { url: '720.mp4', width: 1280, height: 720, bitrate: 2_000_000 },
  { url: '480.mp4', width: 854, height: 480, bitrate: 1_000_000 },
];

describe('视频 UI 纯函数', () => {
  it('流媒体域名按点边界识别，不误伤普通网页', () => {
    expect(isStreamingSite('https://www.youtube.com/watch?v=1')).toBe(true);
    expect(isStreamingSite('https://youtu.be/abc')).toBe(true);
    expect(isStreamingSite('https://www.bilibili.com/video/BV1')).toBe(true);
    expect(isStreamingSite('https://notyoutube.com/watch')).toBe(false);
    expect(isStreamingSite('https://vimeo.com/1')).toBe(true);
    expect(isStreamingSite('https://example.com/video.mp4')).toBe(false);
  });

  it('清晰度选择默认最高，切换到 720 后按高度最近邻匹配', () => {
    expect(nearestVariant(variants, null)?.url).toBe('1080.mp4');
    expect(nearestVariant(variants, 720)?.url).toBe('720.mp4');
    expect(nearestVariant(variants, 900)?.url).toBe('1080.mp4');
    expect(variantOptionLabel(variants[0]!, 60)).toContain('1080p');
    expect(variantOptionLabel(variants[0]!, 60)).toContain('约 28.6 MB');
  });

  it('混排摘要按视频/图片分别计数，0 项返回空串', () => {
    expect(mediaSummary(1, 1)).toBe('已选 2 项（1 视频 · 1 图片）');
    expect(mediaSummary(2, 0)).toBe('已选 2 项（2 视频）');
    expect(mediaSummary(0, 0)).toBe('');
  });
});
