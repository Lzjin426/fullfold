/**
 * 网页视频抓取的纯逻辑：URL 分类、嗅探记录、候选合并、错误文案、元数据编码。
 * 不依赖 chrome.* API，方便单元测试。
 */

/** 单个视频上限 1GB，与桌面端 /v1/capture/video 一致 */
export const MAX_VIDEO_BYTES = 1024 * 1024 * 1024;
/** 支持视频上传的最低桥协议版本 */
export const VIDEO_MIN_PROTOCOL = 3;
/** 每个标签页最多记住的嗅探地址数 */
export const SNIFF_MAX_PER_TAB = 30;

export const PROTOCOL_TOO_LOW_MESSAGE = '请升级 Fullfold 桌面端以保存视频';

export const VIDEO_EXTENSIONS = ['mp4', 'm4v', 'mov', 'webm', 'mkv', 'flv', 'avi', '3gp', 'ogv', 'm3u8'];
const AUDIO_EXTENSIONS = ['mp3', 'm4a', 'aac', 'ogg', 'oga', 'wav', 'flac', 'opus'];

const MIME_BY_EXTENSION: Record<string, string> = {
  mp4: 'video/mp4',
  m4v: 'video/x-m4v',
  mov: 'video/quicktime',
  webm: 'video/webm',
  mkv: 'video/x-matroska',
  flv: 'video/x-flv',
  avi: 'video/x-msvideo',
  '3gp': 'video/3gpp',
  ogv: 'video/ogg',
};

/** 把任意抛出值转成可展示的文本 */
export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export type VideoUrlKind = 'ok' | 'blob' | 'hls' | 'invalid';

function extensionOf(url: string): string {
  try {
    const pathname = new URL(url).pathname.toLowerCase();
    const match = /\.([a-z0-9]+)$/.exec(pathname);
    return match ? match[1] : '';
  } catch {
    return '';
  }
}

export function stripHash(url: string): string {
  const hashAt = url.indexOf('#');
  return hashAt >= 0 ? url.slice(0, hashAt) : url;
}

export function hasVideoExtension(url: string): boolean {
  return VIDEO_EXTENSIONS.includes(extensionOf(url));
}

export function classifyVideoUrl(url: string): VideoUrlKind {
  if (/^blob:/i.test(url)) return 'blob';
  let protocol = '';
  try {
    protocol = new URL(url).protocol;
  } catch {
    return 'invalid';
  }
  const isHttp = protocol === 'http:' || protocol === 'https:';
  if (!isHttp) return 'invalid';
  if (extensionOf(url) === 'm3u8') return 'hls';
  return 'ok';
}

export interface SniffRequestInfo {
  type: string;
  url: string;
  tabId: number;
}

/**
 * webRequest 嗅探过滤：media 请求全收（排除明显的音频后缀），
 * xmlhttprequest 只收路径带视频后缀的请求；非标签页请求（tabId < 0）忽略。
 */
export function isSniffCandidate(info: SniffRequestInfo): boolean {
  if (info.tabId < 0) return false;
  if (classifyVideoUrl(info.url) === 'invalid') return false;
  if (info.type === 'media') return !AUDIO_EXTENSIONS.includes(extensionOf(info.url));
  if (info.type === 'xmlhttprequest') return hasVideoExtension(info.url);
  return false;
}

export interface SniffedVideo {
  url: string;
  type: string;
  at: number;
}

export interface SniffRecord {
  /** 记录所属的顶层页面（去掉 hash），空串表示未知 */
  pageUrl: string;
  items: SniffedVideo[];
}

export function addSniffed(
  record: SniffRecord,
  item: SniffedVideo,
  max: number = SNIFF_MAX_PER_TAB,
): { record: SniffRecord; added: boolean } {
  const url = stripHash(item.url);
  const exists = record.items.some((existing) => existing.url === url);
  if (exists) return { record, added: false };
  const items = [...record.items, { ...item, url }].slice(-max);
  return { record: { ...record, items }, added: true };
}

/**
 * 顶层页面 URL 变化（忽略 hash）时清空嗅探记录。
 * 所属页面未知（如扩展安装/更新前已打开的标签页）时：已有条目无法确认属于新页面，一并清空；没有条目则只补记页面地址。
 */
export function applyNavigation(record: SniffRecord, newPageUrl: string): { record: SniffRecord; cleared: boolean } {
  const next = stripHash(newPageUrl);
  const pageUnknown = !record.pageUrl;
  const hasItems = record.items.length > 0;
  if (pageUnknown && !hasItems) return { record: { ...record, pageUrl: next }, cleared: false };
  if (record.pageUrl === next) return { record, cleared: false };
  return { record: { pageUrl: next, items: [] }, cleared: true };
}

export interface ScannedVideo {
  url: string;
  poster: string;
  /** 秒，未知/直播为 0 */
  duration: number;
  width: number;
  height: number;
}

/** X / Twitter 页面上的一个视频位：播放器是 MSE 流，直链要另外按推文 ID 去取（见 xVideo.ts） */
export interface XVideoSpot {
  tweetId: string;
  /** 封面地址，用来在推文的多个视频里认出是哪一个；可能为空 */
  poster: string;
  /** `<video>` 当前的 blob: 地址；播放器还没建好时为空 */
  src: string;
}

export interface FrameScan {
  frameId: number;
  frameUrl: string;
  videos: ScannedVideo[];
  xSpots?: XVideoSpot[];
}

/** 同一个视频的一档清晰度 */
export interface VideoVariant {
  url: string;
  /** 像素，未知为 0 */
  width: number;
  height: number;
  /** bit/s，未知为 0 */
  bitrate: number;
}

export type VideoSource = 'scan' | 'sniff';

export interface VideoCandidate extends ScannedVideo {
  sources: VideoSource[];
  /** ok 可保存；hls 展示但不可保存 */
  status: 'ok' | 'hls';
  /** 可选的清晰度，从高到低；有值时 `url` 是其中最高的一档 */
  variants?: VideoVariant[];
  /** 列表里显示的名称；没有则用地址里的文件名 */
  title?: string;
  /** 来自哪条推文（仅 X 视频） */
  tweetId?: string;
  /** 视频所属的网页；没有则用当前标签页的地址 */
  sourceUrl?: string;
  /** 页面上正在播放这个视频的 `<video>` 的 blob: 地址（仅 X 视频），用来与正文里的 blob: 占位精确配对 */
  blobSrcs?: string[];
}

export interface MergeResult {
  candidates: VideoCandidate[];
  /** 被过滤掉的 blob: 地址（MSE 流，不支持） */
  blobs: string[];
  /** 标记为不支持的 HLS 地址 */
  hls: string[];
  /** 页面上有、但没能取到直链的 X 视频个数 */
  xUnavailable?: number;
  /**
   * 页面上全部 blob: 视频（扫描顺序，去重；不含 X 视频位）：
   * 正文里的 blob: 占位按它是页面第几个流视频，与同样多的嗅探地址按位置配对
   */
  pageBlobs?: string[];
  /** X 视频位的 blob: 地址：这些占位只配对应推文的候选，配不上就不带 */
  xSpotBlobs?: string[];
}

/** 合并嗅探与扫描结果：按 URL（去 hash）去重，扫描结果（带元数据）在前 */
export function mergeVideoCandidates(sniffed: SniffedVideo[], frames: FrameScan[]): MergeResult {
  const candidates: VideoCandidate[] = [];
  const byUrl = new Map<string, VideoCandidate>();
  const blobs = new Set<string>();
  const pageBlobs = new Set<string>();

  const add = (raw: ScannedVideo, source: VideoSource): void => {
    const url = stripHash(raw.url);
    const kind = classifyVideoUrl(url);
    if (kind === 'blob') {
      blobs.add(url);
      if (source === 'scan') pageBlobs.add(url);
      return;
    }
    if (kind === 'invalid') return;
    const existing = byUrl.get(url);
    if (!existing) {
      const candidate: VideoCandidate = { ...raw, url, sources: [source], status: kind };
      byUrl.set(url, candidate);
      candidates.push(candidate);
      return;
    }
    if (!existing.sources.includes(source)) existing.sources.push(source);
    if (!existing.poster && raw.poster) existing.poster = raw.poster;
    if (!existing.duration && raw.duration) existing.duration = raw.duration;
    if (raw.width * raw.height > existing.width * existing.height) {
      existing.width = raw.width;
      existing.height = raw.height;
    }
  };

  for (const frame of frames) {
    for (const video of frame.videos) add(video, 'scan');
  }
  for (const item of sniffed) {
    add({ url: item.url, poster: '', duration: 0, width: 0, height: 0 }, 'sniff');
  }

  const hls = candidates.filter((c) => c.status === 'hls').map((c) => c.url);
  return { candidates, blobs: Array.from(blobs), hls, pageBlobs: Array.from(pageBlobs) };
}

export function protocolSupportsVideo(protocol: number): boolean {
  return protocol >= VIDEO_MIN_PROTOCOL;
}

/**
 * 推断上传用的视频 MIME：响应头是 video/* 时直接用；HTML/JSON/纯文本视为下载到了错误页（返回 null）；
 * 其余（如 application/octet-stream）按 URL 后缀猜测，猜不出默认 video/mp4。
 */
export function guessVideoMime(url: string, contentType: string): string | null {
  const mime = (contentType.split(';')[0] || '').trim().toLowerCase();
  if (mime.startsWith('video/')) return mime;
  const looksLikeErrorPage = mime.startsWith('text/') || mime.includes('json') || mime.includes('xml');
  if (looksLikeErrorPage) return null;
  return MIME_BY_EXTENSION[extensionOf(url)] ?? 'video/mp4';
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '';
  const total = Math.round(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

export type DownloadErrorInfo =
  | { kind: 'http'; status: number }
  | { kind: 'too_large'; bytes: number }
  | { kind: 'not_video'; contentType: string }
  | { kind: 'empty' }
  | { kind: 'network'; message: string };

export function downloadErrorMessage(info: DownloadErrorInfo): string {
  switch (info.kind) {
    case 'http':
      if (info.status === 403) {
        return '视频下载被拒绝（HTTP 403），可能是签名过期，请刷新页面、重新播放后再试。';
      }
      return `视频下载失败（HTTP ${info.status}）。`;
    case 'too_large':
      return `视频超过 1GB 上限（${formatBytes(info.bytes)}），无法保存。`;
    case 'not_video':
      return `下载到的内容不是视频（Content-Type: ${info.contentType || '未知'}），可能是签名过期或需要登录，请刷新页面后重试。`;
    case 'empty':
      return '下载到的视频为空。';
    case 'network':
      return `视频下载失败：${info.message}`;
  }
}

/** 下载失败的诊断提示（写入日志） */
export function downloadErrorHint(info: DownloadErrorInfo): string {
  const isForbidden = info.kind === 'http' && info.status === 403;
  return isForbidden ? '可能是签名过期' : '';
}

/** 把 /v1/capture/video 的失败（HTTP 状态 + 桥错误码）映射为用户可读文案；status 为空表示网络异常 */
export function uploadErrorMessage(status: number | undefined, bridgeError: string | undefined): string {
  if (status === undefined) return '与 Fullfold 的连接中断，请确认桌面端仍在运行后重试。';
  switch (bridgeError) {
    case 'missing_content_length':
      return '上传请求缺少 Content-Length，请重试。';
    case 'bad_meta':
      return '视频元数据（X-Fullfold-Meta）格式错误，请升级扩展或桌面端。';
    case 'bad_token':
      return '扩展尚未配对或令牌已失效，请重新输入配对码。';
    case 'no_library':
      return 'Fullfold 还没有打开图库，请先在桌面端打开一个图库。';
    case 'too_large':
      return '视频超过 1GB 上限，桌面端拒收。';
    case 'not_video':
      return '桌面端检测到下载内容不是视频（可能签名已过期，下载到了错误页），请刷新页面后重试。';
    case 'unsupported_platform':
      return '当前桌面端平台暂不支持保存视频（目前仅支持 macOS）。';
    case 'article_not_found':
      return '要附加视频的文章已不存在（可能已被删除）。';
    default:
      break;
  }
  if (bridgeError === 'video_capture_disabled') {
    return '桌面端已关闭视频收集，请在 Fullfold 设置里开启后再试。';
  }
  switch (status) {
    case 400:
      return '视频上传请求格式有误（HTTP 400）。';
    case 401:
      return '扩展尚未配对或令牌已失效，请重新输入配对码。';
    case 404:
      return `桌面端不支持视频接口（HTTP 404），${PROTOCOL_TOO_LOW_MESSAGE}。`;
    case 409:
      return 'Fullfold 还没有打开图库，请先在桌面端打开一个图库。';
    case 413:
      return '视频超过 1GB 上限，桌面端拒收。';
    default:
      return `Fullfold 保存视频失败（HTTP ${status}${bridgeError ? `，${bridgeError}` : ''}）。`;
  }
}

export interface VideoMeta {
  page_url: string;
  page_title: string;
  video_url: string;
  tags?: string[];
  folders?: string[];
  note?: string;
  /** 契约 v7：要附加进的文章条目 ID */
  attach_to?: string;
  /** 契约 v7：替换文章中第几个视频占位（从 0 起）；缺省表示追加到文末 */
  slot?: number;
  /** 契约 v7：正文里显示的视频文件名 */
  name?: string;
}

/** X-Fullfold-Meta 各字段的长度上限（按码点计），保证整个 header 远小于桥的 64KB 上限 */
export const META_URL_MAX = 4096;
export const META_TITLE_MAX = 1000;
export const META_NOTE_MAX = 4000;
export const META_NAME_MAX = 200;

function clampCodePoints(value: string, max: number): string {
  if (value.length <= max) return value;
  const codePoints = Array.from(value);
  if (codePoints.length <= max) return value;
  return codePoints.slice(0, max).join('');
}

/** 截断超长的 page_url / page_title / video_url / note，其余字段原样保留 */
export function clampVideoMeta(meta: VideoMeta): VideoMeta {
  const clamped: VideoMeta = {
    ...meta,
    page_url: clampCodePoints(meta.page_url, META_URL_MAX),
    page_title: clampCodePoints(meta.page_title, META_TITLE_MAX),
    video_url: clampCodePoints(meta.video_url, META_URL_MAX),
  };
  if (meta.note !== undefined) clamped.note = clampCodePoints(meta.note, META_NOTE_MAX);
  if (meta.name !== undefined) clamped.name = clampCodePoints(cleanVideoName(meta.name), META_NAME_MAX);
  return clamped;
}

/** 视频名会写进 Markdown 链接文字：去掉路径分隔符、换行、`]` 与 `)`，折叠空白 */
export function cleanVideoName(name: string): string {
  return name
    .replace(/[\\/\])]/g, '')
    .replace(/[\r\n\t]+/g, ' ')
    .replace(/ {2,}/g, ' ')
    .trim();
}

/** 先截断超长字段，再 UTF-8 JSON → 标准 base64（不能直接对 JS 字符串 btoa，中文会抛错） */
export function encodeVideoMeta(meta: VideoMeta): string {
  const bytes = new TextEncoder().encode(JSON.stringify(clampVideoMeta(meta)));
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

export function decodeVideoMeta(encoded: string): VideoMeta {
  const binary = atob(encoded);
  const bytes = Uint8Array.from(binary, (ch) => ch.charCodeAt(0));
  return JSON.parse(new TextDecoder().decode(bytes)) as VideoMeta;
}
