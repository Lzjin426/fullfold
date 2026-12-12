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
  images: ArticlePayloadImage[];
  tags?: string[];
  folders?: string[];
  note?: string;
  /** 站点图标（64×64 PNG data URL）；采集失败时缺省。 */
  site_icon?: string;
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
  library: string | null;
  inbox: number;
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
