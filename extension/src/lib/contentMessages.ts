/**
 * content script ↔ background ↔ popup 的消息契约（避免多处手写字符串漂移）。
 */
import type { CollectedPageImage } from './collect';
import type { CaptureOptions } from './payload';
import type { InlineCaptureKind, InlineSite } from './inlineClip';

/** popup → content：ping 判断内容脚本是否已就绪。 */
export const MSG_CONTENT_PING = 'fullfold-content-ping';
/** popup → content：启动截图/画廊/开关。 */
export const MSG_FULLFOLD_CAPTURE = 'fullfold-start-capture';
export const MSG_OPEN_GALLERY = 'fullfold-open-gallery';
export const MSG_SET_DRAG_SAVE = 'fullfold-set-drag-save';
/** content → background：抓取当前可见视口（区域截图与快照扫页遮罩共用，返回 dataUrl）。 */
export const MSG_CAPTURE_VISIBLE = 'fullfold-capture-visible';
/** content → background：保存单张网页原图（拖拽 / Alt+右键）。 */
export const MSG_SAVE_PAGE_IMAGE = 'fullfold-save-page-image';
/** content → background：拖拽提交单个网页视频（登记并请求桌面端下载）。 */
export const MSG_SAVE_PAGE_VIDEO = 'fullfold-save-page-video';
/** content → background：批量保存画廊勾选原图（走统一 save-task）。 */
export const MSG_GALLERY_SAVE = 'fullfold-gallery-save';
/** content → background：保存截图 data URL 到图库。 */
export const MSG_SAVE_SCREENSHOT = 'fullfold-save-screenshot';
/** content → background：页内一键按钮触发定向剪藏 / 收原图。 */
export const MSG_INLINE_CAPTURE = 'fullfold-inline-capture';
/** popup → content：探测当前 AI 对话轮次（不保存）。 */
export const MSG_AI_CHAT_PROBE = 'fullfold-ai-chat-probe';
/** popup → content：按粒度保存当前 AI 对话（整场/勾选/单轮/仅回答/片段）。 */
export const MSG_AI_CHAT_SAVE = 'fullfold-ai-chat-save';
/** content → background：提交已抽取的 AI 对话 / 单图归档载荷。 */
export const MSG_AI_CHAT_CAPTURE = 'fullfold-ai-chat-capture';

export type AiChatSaveAction = 'whole' | 'selected' | 'round' | 'answer' | 'clip';

export interface AiChatProbeMessage {
  type: typeof MSG_AI_CHAT_PROBE;
}

export interface AiChatSaveMessage {
  type: typeof MSG_AI_CHAT_SAVE;
  action: AiChatSaveAction;
  rounds?: number[];
  roundIndex?: number;
  clip?: string;
  clipRoundIndex?: number;
  /** 可选分类信息（popup 的文件夹/标签/备注）。 */
  options?: { tags?: string[]; folders?: string[]; note?: string };
}

export interface AiChatCaptureMessage {
  type: typeof MSG_AI_CHAT_CAPTURE;
  action: 'save' | 'image';
  archive: import('./aiChat/types').ChatArchive;
  /** 单图收藏目标（action = image）。 */
  image?: import('./aiChat/extract').ChatImageRef;
  /** 原始图片 URL → 浏览器侧解析出的 data URL（blob/Canvas 兜底）。 */
  imageData?: Record<string, string>;
  options?: { tags?: string[]; folders?: string[]; note?: string };
  pageUrl: string;
  pageTitle: string;
}

/** 页内 AI 对话探测响应（供 popup 渲染勾选面板）。 */
export interface AiChatProbeResponse {
  ok: boolean;
  probe?: import('./aiChat/types').ChatProbe;
  savedRounds?: number[];
  message?: string;
}

export interface InlineCaptureMessage {
  type: typeof MSG_INLINE_CAPTURE;
  site: InlineSite;
  kind: InlineCaptureKind;
  /** 点击瞬间打在目标节点上的短令牌（background 用属性选择器定位同一节点）。 */
  token: string;
  pageUrl?: string;
  pageTitle?: string;
  /** An X Article preview's exact detail URL, captured before the feed can recycle the card. */
  xArticleUrl?: string;
}

export type ScreenshotMode = 'region';

export interface SavePageImageMessage {
  type: typeof MSG_SAVE_PAGE_IMAGE;
  url: string;
  pageUrl: string;
  pageTitle: string;
  /** 原图不可用时按质量顺序继续尝试的候选。 */
  fallbackUrls?: string[];
  alt?: string;
  caption?: string;
  width?: number;
  height?: number;
  /** 图片所属作品页（X 推文 / Unsplash 作品 / Pinterest pin）；拿不到时缺省。 */
  sourceUrl?: string;
  author?: string;
  publishedAt?: string;
}

export interface SavePageVideoMessage {
  type: typeof MSG_SAVE_PAGE_VIDEO;
  /** 该视频所属条目的规范页地址（多视频页为单条详情页，不是信息流地址）。 */
  pageUrl: string;
  pageTitle: string;
  title?: string;
  /** 仅由拖拽目标自身解析出的 http(s) 直链；blob: 等临时地址省略。 */
  mediaUrl?: string;
  /** 同一播放器/视频的封面地址。 */
  poster?: string;
  width?: number;
  height?: number;
}

export interface GallerySaveMessage {
  type: typeof MSG_GALLERY_SAVE;
  pageUrl: string;
  pageTitle: string;
  images: CollectedPageImage[];
  excerpt?: string;
  options?: CaptureOptions;
}

export interface SaveScreenshotMessage {
  type: typeof MSG_SAVE_SCREENSHOT;
  dataUrl: string;
  pageUrl: string;
  pageTitle: string;
  alt: string;
  width: number;
  height: number;
}

export interface OpenGalleryMessage {
  type: typeof MSG_OPEN_GALLERY;
  images: CollectedPageImage[];
  pageUrl: string;
  pageTitle: string;
  excerpt?: string;
  options?: CaptureOptions;
}

export interface StartCaptureMessage {
  type: typeof MSG_FULLFOLD_CAPTURE;
  mode: ScreenshotMode;
}

export interface SetDragSaveMessage {
  type: typeof MSG_SET_DRAG_SAVE;
  enabled: boolean;
}

export interface ActionResult {
  ok: boolean;
  outcome?: 'saved' | 'exists' | 'queued' | 'partial' | 'failed' | 'unknown' | 'cancelled';
  title?: string;
  detail?: string;
  message?: string;
  degraded?: boolean;
  note?: string;
  /** 图片批量保存部分失败：已确认入库数量（新增 + 已在库）。 */
  savedCount?: number;
  /** 未保存数量；仅在 partial 时提供。 */
  unsavedCount?: number;
  /** 仅当每个失败项都能唯一对回原始已选图片时为 true；否则禁止自动重试。 */
  retryable?: boolean;
  /** 仅包含未保存项的原始图片选择模型，可直接作为下一次保存请求的输入。 */
  retryImages?: CollectedPageImage[];
  /** 第一条失败原因（用户可读）；无则空串。 */
  reason?: string;
}
