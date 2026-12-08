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

export type ImageRole = 'cover' | 'inline';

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
  library: string | null;
  inbox: number;
  /** 桌面端轻量视频总开关；旧协议缺省按 false。 */
  video_capture_enabled?: boolean;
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
  /** 桌面端轻量视频总开关；旧协议缺省按 false。 */
  video_capture_enabled?: boolean;
}

export interface CheckUrlResult {
  saved: boolean;
  id: string | null;
}
