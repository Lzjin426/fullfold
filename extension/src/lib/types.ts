import type { ClipTemplate } from './templates/types';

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
  /** 仅本机私有打开链接（小红书分享最小 xsec_token）；不进入公开来源/导出/快照。 */
  private_url?: string | null;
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
  /** AVIF/HEIC 等现代原图由浏览器单独转码的预览字节；原图仍在 data_base64，互不覆盖。 */
  preview_data_base64?: string;
  /** 原图不可用时按质量顺序尝试的候选 URL（只用于扩展降级与正文映射，不额外下载）。 */
  fallback_urls?: string[];
  /** 单图级作者（如 Unsplash 合集里的摄影师）；为空时后端回退来源作者。 */
  author?: string | null;
  /** 单图级原页链接（如该照片详情页）；为空时后端回退来源链接。 */
  source_url?: string | null;
  /** 单图级发布日期（如 Unsplash 列表每张作品各自的 published_at）。 */
  published_at?: string | null;
  /** 来源页面里读到的拍摄参数；仅在图片站照片页提供。 */
  exif?: CaptureExif | null;
  /** 实况照片伴生短视频直链（与当前图片配成一条实况素材）。 */
  live_video_url?: string;
  /** 扩展在浏览器上下文抓到的伴生短视频字节（data URL 或裸 Base64）。 */
  live_video_data_base64?: string;
}

export interface CaptureArticle {
  markdown: string;
  html: string;
  text: string;
  reading_min: number;
  /** 可选的三类网页模板（购物 / 选型 / 表格）；缺省时按普通正文与快照展示。 */
  template?: ClipTemplate;
  /** AI 对话结构化归档（轮次/角色/块类型/图片 Prompt）；普通文章缺省。 */
  chat?: import('./aiChat/types').ChatArchive;
  /** Dedicated PNG avatar slots. A null slot leaves that quote's placeholder visible. */
  quote_avatars?: Array<string | null>;
  /** A complete capture can require all content images to be stored atomically. */
  require_all_images?: boolean;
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
  /** 图片说明（AI 对话图片可携带 Prompt 摘要）；旧载荷缺省。 */
  caption?: string;
  data_base64?: string;
  preview_data_base64?: string;
  fallback_urls?: string[];
  /** 单图级作者（如 Unsplash 瀑布流卡片/详情页摄影师）。 */
  author?: string | null;
  /** 单图级原页链接（如该照片详情页）。 */
  source_url?: string | null;
  /** 单图级发布日期（Unsplash 等）。 */
  published_at?: string | null;
  /** 来源页面里读到的拍摄参数（Unsplash 等）。 */
  exif?: CaptureExif | null;
  /** 实况照片伴生短视频直链（缺省表示普通图片）。 */
  live_video_url?: string;
  /** 实况照片伴生短视频内联字节（data URL 或裸 Base64）。 */
  live_video_data_base64?: string;
}

/**
 * 正文原位视频条目（契约 #78 `ArticleCapturePayload.videos[]`）。
 * `id` 与正文里的 `<video data-ff-id="v1">` 一一对应；视频字节仍由桌面端按需下载。
 */
export interface AttachedVideoItem {
  /** "v1", "v2", ...（条目内唯一，只负责排版与标签引用）。 */
  id: string;
  /** 稳定来源身份（平台 + 规范化媒体/封面路径）；桌面端重抓按它匹配，不按顺序。 */
  source_key?: string;
  /** 视频所在精确原页（X 长串可精确到对应子推文的 status URL）。 */
  page_url: string;
  /** 有效 http(s) 直链；页面临时地址（blob: 等）一律缺省。 */
  media_url?: string;
  /** 有效 http(s) 封面地址。 */
  poster?: string;
  /** 仅当无 http(s) 封面且 canvas 截首帧成功时提供（data:image/jpeg;base64,...，≤ 512 KiB）。 */
  poster_data_base64?: string;
  platform?: VideoPlatform;
  duration_ms?: number;
  width?: number;
  height?: number;
  expected_bytes?: number;
  is_gif?: boolean;
}

export interface ArticleCapturePayload {
  kind: 'article';
  source: CaptureSource;
  article: CaptureArticle;
  /** 正文原位视频清单；与 Markdown 里的 `<video data-ff-id>` 严格对应。 */
  videos?: AttachedVideoItem[];
  /** 兼容旧桥的单视频字段：`videos[0]` 剥离 `poster_data_base64` 后写入。 */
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
  /** 作者头像（96×96 PNG data URL）；采集失败时缺省，不占正文配图名额。 */
  author_avatar?: string;
  /** 强制覆盖已存在的同来源内容（桌面端就地重抓，不产生重复条目）。 */
  refresh?: boolean;
}

export type CapturePayload = ImagesCapturePayload | ArticleCapturePayload;

export interface CaptureReport {
  accepted: number;
  duplicates: number;
  /** 命中重复但未应用所选标签/文件夹/备注的条目数（如回收站条目）。 */
  duplicate_skipped?: number;
  failed: Array<{ url: string; reason: string }>;
  items: string[];
  /** 已保存但需要明确告知用户的提示（来源留空、字段未合并等）。 */
  warnings?: string[];
}

export interface BridgeHealth {
  app: string;
  protocol: number;
  /** 桌面端身份标签："release"（正式版）或 "dev"（开发版）；老桌面端没有该字段。 */
  edition?: string;
  /** 桌面端内置的最新插件版本；老桌面端没有该字段。 */
  extension_version?: string | null;
  /** 桌面端仍兼容的最低插件版本；低于它才需要提示升级，老桌面端没有该字段。 */
  min_extension_version?: string | null;
  /** 能力位；老桌面端没有该字段（= 不支持）。 */
  capabilities?: BridgeCapabilities | null;
  library: string | null;
  inbox: number;
}

/** 桌面端能力位：缺失的键一律视为不支持。 */
export interface BridgeCapabilities {
  /** 视频捕获（`POST /v1/capture/video`）；只在为 true 时显示「存视频」菜单。 */
  video_capture?: boolean;
  /** 视频捕获可携带 auto_download 并在入库后立即下载；旧桌面端缺失视为不支持。 */
  video_drag_download?: boolean;
  /** 接收「原图 + 独立预览」并原样保留 AVIF/HEIC 原件；旧桌面端缺失时扩展转码并提示降级。 */
  original_preview?: boolean;
  /**
   * 支持方案 A 自动连接（`POST /v1/pair/request`）。老桌面端可能没有该位；
   * 缺失时扩展仍会实际尝试一次端点，只有明确 404 才判断为缺少能力。
   */
  auto_pair?: boolean;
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
  /** 用户明确松手要求立即下载时为 true；旧桌面端忽略，普通剪藏/存视频不设置。 */
  auto_download?: boolean;
  /** 仅本机私有打开链接（小红书分享最小 xsec_token）；不进入公开来源/导出/快照。 */
  private_url?: string;
}

/** `202` 受理结果；`need_session` 表示桌面端下载前需要一次性登录态。 */
export interface VideoSubmitResult {
  jobId: string;
  needSession: string | null;
}

/** 结构化 Cookie（契约 #78）：桌面端按 domain/path/host_only 精确回放登录态。 */
export interface StructuredCookie {
  domain: string;
  host_only: boolean;
  path: string;
  secure: boolean;
  expiration_date?: number;
  name: string;
  value: string;
}

/** 一次性登录态转交载荷（`POST /v1/video/session-cookies`）。 */
export interface VideoSessionPayload {
  platform: VideoPlatform;
  /** 兼容旧桥：`name=value; name=value`，白名单优先，≤ MAX_COOKIE_HEADER_BYTES。 */
  cookie_header?: string;
  /** 结构化 Cookie 清单（≤ 128 条、序列化 ≤ 56 KiB），新桥优先用它。 */
  cookies?: StructuredCookie[];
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
