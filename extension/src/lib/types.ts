/**
 * 与 Fullfold 本地桥对应的载荷与响应类型。
 */

export interface CaptureSource {
  url: string;
  title: string;
  site: string;
  author: string | null;
  published_at: string | null;
  excerpt: string | null;
}

/**
 * 图片角色：`cover` 封面、`inline` 正文/快照内容图、`snapshot` 仅快照样式背景图
 * （下载试保留快照外观，失败不进入「正文未本地化」提示）。
 */
export type ImageRole = 'cover' | 'inline' | 'snapshot';

/** 来源页面提取的拍摄参数（如 Unsplash 照片页），原图被剥离 EXIF 时由桌面端兜底展示。 */
export interface CaptureExif {
  camera?: string | null;
  lens?: string | null;
  taken_at?: string | null;
  iso?: number | null;
  aperture?: string | null;
  shutter?: string | null;
  focal?: string | null;
}

export interface CaptureImage {
  url: string;
  alt: string;
  caption: string;
  width: number;
  height: number;
  role: ImageRole;
  data_base64?: string;
  /** 单图级作者（如 Unsplash 合集里的摄影师）；为空时后端回退来源作者。 */
  author?: string | null;
  /** 单图级原页链接（如该照片详情页）；为空时后端回退来源链接。 */
  source_url?: string | null;
  /** 来源页面里读到的拍摄参数；仅在图片站照片页提供。 */
  exif?: CaptureExif | null;
}

export interface CaptureArticle {
  markdown: string;
  html: string;
  text: string;
  reading_min: number;
}

export interface ImagesCapturePayload {
  kind: 'images';
  source: CaptureSource;
  images: CaptureImage[];
  tags?: string[];
  folders?: string[];
  note?: string;
  /** 强制覆盖已存在的同来源内容（桌面端就地重抓，不产生重复条目）。 */
  refresh?: boolean;
}

export interface ArticlePayloadImage {
  url: string;
  role: ImageRole;
  data_base64?: string;
}

export interface ArticleCapturePayload {
  kind: 'article';
  source: CaptureSource;
  article: CaptureArticle;
  /** 附带视频的元信息；视频文件由桌面端按需下载。 */
  video?: {
    page_url: string;
    media_url?: string;
    poster?: string;
    platform?: VideoPlatform;
    duration_ms?: number;
    expected_bytes?: number;
  };
  images: ArticlePayloadImage[];
  tags?: string[];
  folders?: string[];
  note?: string;
  /** 站点图标（64×64 PNG data URL）；采集失败时缺省。 */
  site_icon?: string;
  /** 强制覆盖已存在的同来源内容（桌面端就地重抓，不产生重复条目）。 */
  refresh?: boolean;
}

export type CapturePayload = ImagesCapturePayload | ArticleCapturePayload;

export interface CaptureReport {
  accepted: number;
  duplicates: number;
  failed: Array<{ url: string; reason: string }>;
  items: string[];
}

export interface BridgeHealth {
  app: string;
  protocol: number;
  /** 桌面端身份标签："release"（正式版）或 "dev"（开发版）；老桌面端没有该字段。 */
  edition?: string;
  /** 桌面端内置的最新插件版本；用来提示当前插件是否落后，老桌面端没有该字段。 */
  extension_version?: string | null;
  /** 能力位；老桌面端没有该字段（= 不支持）。 */
  capabilities?: BridgeCapabilities | null;
  library: string | null;
  inbox: number;
}

/** 桌面端能力位：缺失的键一律视为不支持。 */
export interface BridgeCapabilities {
  /** 视频捕获（`POST /v1/capture/video`）；只在为 true 时显示「存视频」菜单。 */
  video_capture?: boolean;
}

/** 视频来源平台；与桌面端 `video_session_for` 支持列表保持一致。 */
export type VideoPlatform = 'x' | 'weibo' | 'xiaohongshu' | 'bilibili' | 'generic';

/** 下载前可能需要一次性登录态的平台；与桌面端桥的 `VideoPlatform::needs_session` 对齐。 */
export const VIDEO_SESSION_PLATFORMS: readonly VideoPlatform[] = ['x', 'weibo', 'xiaohongshu', 'bilibili'];

/**
 * 视频捕获载荷：只有元数据，绝不包含视频字节。
 * 契约见 `crates/bridge/src/video.rs`（`POST /v1/capture/video`，<16KB）。
 */
export interface VideoCapturePayload {
  page_url: string;
  /** 页面里读到的 http(s) 视频直链；页面临时地址（blob: 等）一律丢弃后缺省。 */
  media_url?: string;
  title: string;
  /** 封面地址（http/https）。 */
  poster?: string;
  platform: VideoPlatform;
  captured_at: string;
  /** 入库时的文件夹 id（可选，随桥 4 协议透传）。 */
  folders?: string[];
  /** 入库时的标签（可选，随桥 4 协议透传）。 */
  tags?: string[];
}

/** `202` 受理结果；`need_session` 表示桌面端下载前需要一次性登录态。 */
export interface VideoSubmitResult {
  jobId: string;
  needSession: string | null;
}

/** 一次性登录态转交载荷（`POST /v1/video/session-cookies`）。 */
export interface VideoSessionPayload {
  platform: VideoPlatform;
  cookie_header: string;
  expires_at: string;
}

export interface BridgeFolder {
  id: string;
  name: string;
  parent: string | null;
}

export interface BridgeStatus {
  library: string | null;
  inbox: number;
  version: string;
  folders: BridgeFolder[];
  tags: string[];
}

export interface CheckUrlResult {
  saved: boolean;
  id: string | null;
}
