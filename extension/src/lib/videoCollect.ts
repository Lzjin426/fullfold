/**
 * 页面视频扫描。`collectPageVideos` 会被 chrome.scripting.executeScript（allFrames）序列化后
 * 注入每个 frame 执行，所以函数体内不能引用模块作用域的任何运行时变量（类型除外）。
 */

import type { ScannedVideo } from './video';

/** 与 `ScannedVideo` 同形；duration 为四舍五入后的秒数 */
export type CollectedPageVideo = ScannedVideo;

export interface CollectPageVideosResult {
  frameUrl: string;
  pageTitle: string;
  videos: CollectedPageVideo[];
}

// 注意：函数体只能使用全局对象
export function collectPageVideos(): CollectPageVideosResult {
  const base = document.baseURI || location.href;

  // blob: 原样保留（合并阶段会标记为不支持并记日志），data:/javascript: 等忽略
  const resolve = (raw: string | null | undefined): string => {
    const value = (raw || '').trim();
    if (!value) return '';
    if (/^blob:/i.test(value)) return value;
    if (/^(data|javascript|about):/i.test(value)) return '';
    try {
      const url = new URL(value, base).href;
      const hashAt = url.indexOf('#');
      return hashAt >= 0 ? url.slice(0, hashAt) : url;
    } catch {
      return '';
    }
  };

  const out: CollectedPageVideo[] = [];
  const seen = new Set<string>();

  for (const video of Array.from(document.querySelectorAll('video'))) {
    const rawDuration = Number(video.duration);
    const duration = Number.isFinite(rawDuration) && rawDuration > 0 ? Math.round(rawDuration) : 0;
    const width = Math.round(video.videoWidth || Number(video.getAttribute('width')) || 0);
    const height = Math.round(video.videoHeight || Number(video.getAttribute('height')) || 0);
    const poster = resolve(video.getAttribute('poster'));

    const urls = [video.currentSrc, video.getAttribute('src')];
    for (const source of Array.from(video.querySelectorAll('source'))) {
      urls.push(source.getAttribute('src'));
    }

    for (const raw of urls) {
      const url = resolve(raw);
      if (!url || seen.has(url)) continue;
      seen.add(url);
      out.push({ url, poster, duration, width, height });
    }
  }

  return { frameUrl: location.href, pageTitle: document.title, videos: out.slice(0, 50) };
}
