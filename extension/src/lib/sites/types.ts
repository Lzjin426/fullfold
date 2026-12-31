/**
 * 多站点统一适配协议：URL 识别、弹窗识别条、整页提取与精准收图共用一套轻接口。
 * 适配器只吃传入的 Document / 主世界纯 JSON，方便 jsdom 单测。
 */
import type { ArticleExtraction } from '../article';
import type { CollectedPageImage, CollectOptions } from '../collect';

export type SiteId =
  | 'x'
  | 'unsplash'
  | 'xiaohongshu'
  | 'bilibili'
  | 'wechat'
  | 'zhihu'
  | 'weibo'
  | 'pinterest'
  | 'feishu'
  | 'sspai'
  | 'juejin'
  | 'csdn'
  | 'github'
  | 'nlr'
  | 'arxiv'
  | 'nature'
  | 'wikipedia'
  | 'mdn'
  | 'jike'
  | 'telegram'
  | 'substack'
  | 'medium'
  | 'twentyfirst';

export interface SiteToggleSpec {
  prefKey: string;
  defaultValue: boolean;
  label: string;
  hint: string;
}

export interface SiteProbeResult {
  siteId: SiteId;
  siteLabel: string;
  pageKind: string;
  /** 作品媒体类型（Pinterest 区分图片/视频 pin；视频沿用原有文章/视频类型）。 */
  mediaKind?: 'image' | 'video';
  badgeText: string;
  description: string;
  preferredTab?: 'article' | 'images';
  toggle?: SiteToggleSpec;
  imageCountHint?: number;
}

export interface SiteExtractOptions {
  prefs?: Record<string, boolean>;
  mainWorld?: Record<string, unknown> | null;
}

export interface SiteCollectedImages {
  pageUrl: string;
  pageTitle: string;
  author?: string | null;
  sourceUrl?: string | null;
  /** 作品详情页摘要/描述；与 inline 提取入口保持同一摘要口径。 */
  excerpt?: string | null;
  /** 仅本机私有打开链接（小红书分享最小参数）；不用于公开来源/展示。 */
  privateUrl?: string | null;
  images: CollectedPageImage[];
}

export interface SiteAdapter {
  id: SiteId;
  siteLabel: string;
  matchUrl(url: string): boolean;
  needsMainWorldState?(url: string): boolean;
  probe(doc: Document, url: string, mainWorld?: Record<string, unknown> | null): SiteProbeResult | null;
  extractArticle(
    doc: Document,
    win: Window,
    url: string,
    options: SiteExtractOptions,
    onProgress?: (progress: { stage: string; count?: number }) => void,
  ): Promise<ArticleExtraction>;
  collectImages?(
    doc: Document,
    win: Window,
    url: string,
    options: CollectOptions & { mainWorld?: Record<string, unknown> | null },
  ): Promise<SiteCollectedImages | null>;
}
