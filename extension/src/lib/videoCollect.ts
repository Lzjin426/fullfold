/**
 * 页面视频扫描。`collectPageVideos` 会被 chrome.scripting.executeScript（allFrames）序列化后
 * 注入每个 frame 执行，所以函数体内不能引用模块作用域的任何运行时变量（类型除外）。
 */

import type { ScannedVideo, XVideoSpot } from './video';

/** 与 `ScannedVideo` 同形；duration 为四舍五入后的秒数 */
export type CollectedPageVideo = ScannedVideo;

export interface CollectPageVideosResult {
  frameUrl: string;
  pageTitle: string;
  videos: CollectedPageVideo[];
  /** X / Twitter 页面上没有直链的视频位（其他网站为空） */
  xSpots: XVideoSpot[];
}

export interface CollectPageVideosOptions {
  /** 只收与当前选区相交的 `<video>` 与 X 视频位，默认 false；没有选区时一个也不收 */
  selectionOnly?: boolean;
}

// 注意：函数体只能使用全局对象
export function collectPageVideos(options: CollectPageVideosOptions = {}): CollectPageVideosResult {
  const base = document.baseURI || location.href;

  const selectionOnly = options.selectionOnly === true;
  const selection = selectionOnly ? window.getSelection() : null;
  const ranges: Range[] = [];
  for (let i = 0; i < (selection?.rangeCount ?? 0); i += 1) ranges.push(selection!.getRangeAt(i));
  // 播放器常常只被选中一部分（选区边界落在控件里），所以按「相交」而不是「完整包含」判断
  const withinScope = (node: Element): boolean => {
    if (!selectionOnly) return true;
    return ranges.some((range) => range.intersectsNode(node));
  };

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
    if (!withinScope(video)) continue;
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

  const host = location.hostname.toLowerCase();
  const isXPage = host === 'x.com' || host === 'twitter.com' || host.endsWith('.x.com') || host.endsWith('.twitter.com');
  const xSpots: XVideoSpot[] = [];
  if (isXPage) {
    const statusId = (path: string | null | undefined): string => /\/status(?:es)?\/(\d+)/.exec(path || '')?.[1] ?? '';
    // 每条推文是一个 article，时间戳是指向它自己的 /status/<id> 链接；广告没有这个链接，认不出来就跳过。
    // 不在任何 article 里的视频（如全屏播放层）按地址栏的推文 ID 算。
    const tweetIdOf = (node: Element): string => {
      const article = node.closest('article');
      if (!article) return statusId(location.pathname);
      const stamp = article.querySelector('a[href*="/status/"] time')?.closest('a');
      return statusId(stamp?.getAttribute('href'));
    };
    const seenSpots = new Set<string>();
    // 关闭自动播放时只有播放器外壳和封面图，没有 <video>，所以两种节点都看
    const nodes = Array.from(document.querySelectorAll('video, [data-testid="videoPlayer"]'));
    for (const node of nodes) {
      const video = node instanceof HTMLVideoElement ? node : node.querySelector('video');
      const isShellOfListedVideo = video !== null && video !== node;
      if (isShellOfListedVideo) continue;
      // 选中播放器外壳的任何部分（封面、控件）都算选中了这个视频
      const player = node.closest('[data-testid="videoPlayer"]') ?? node;
      if (!withinScope(player)) continue;
      const src = (video?.currentSrc || video?.getAttribute('src') || '').trim();
      const hasDirectUrl = /^https?:/i.test(src);
      if (hasDirectUrl) continue;
      const tweetId = tweetIdOf(node);
      if (!tweetId) continue;
      const thumb = node.querySelector('img[src*="_video_thumb/"]')?.getAttribute('src');
      const poster = resolve(video?.getAttribute('poster') || thumb);
      const key = `${tweetId}|${poster}`;
      if (seenSpots.has(key)) continue;
      seenSpots.add(key);
      xSpots.push({ tweetId, poster, src });
    }
  }

  return { frameUrl: location.href, pageTitle: document.title, videos: out.slice(0, 50), xSpots: xSpots.slice(0, 50) };
}
