/** 站点适配器注册表：按 URL 找唯一适配器，未命中回退 Defuddle 通用路径。 */
import { bilibiliSiteAdapter } from './bilibili';
import { csdnSiteAdapter } from './csdn';
import { mdnSiteAdapter, twentyFirstSiteAdapter } from './devSites';
import { feishuSiteAdapter } from './feishu';
import { githubSiteAdapter } from './github';
import { jikeSiteAdapter } from './jike';
import { juejinSiteAdapter } from './juejin';
import { pinterestSiteAdapter } from './pinterest';
import { mediumSiteAdapter, substackSiteAdapter } from './publishingSites';
import {
  arxivSiteAdapter,
  natureSiteAdapter,
  nlrSiteAdapter,
  wikipediaSiteAdapter,
} from './researchSites';
import { sspaiSiteAdapter } from './sspai';
import { telegramSiteAdapter } from './telegram';
import { unsplashSiteAdapter } from './unsplash';
import { wechatSiteAdapter } from './wechat';
import { weiboSiteAdapter } from './weibo';
import { xSiteAdapter } from './x';
import { xiaohongshuSiteAdapter } from './xiaohongshu';
import { zhihuSiteAdapter } from './zhihu';
import { isSubstackCustomDomainArticle } from './substackDetect';
import type { SiteAdapter } from './types';

export const SITE_ADAPTERS: SiteAdapter[] = [
  unsplashSiteAdapter,
  xiaohongshuSiteAdapter,
  bilibiliSiteAdapter,
  xSiteAdapter,
  wechatSiteAdapter,
  zhihuSiteAdapter,
  weiboSiteAdapter,
  pinterestSiteAdapter,
  feishuSiteAdapter,
  sspaiSiteAdapter,
  juejinSiteAdapter,
  csdnSiteAdapter,
  nlrSiteAdapter,
  arxivSiteAdapter,
  natureSiteAdapter,
  wikipediaSiteAdapter,
  mdnSiteAdapter,
  substackSiteAdapter,
  mediumSiteAdapter,
  twentyFirstSiteAdapter,
  githubSiteAdapter,
  jikeSiteAdapter,
  telegramSiteAdapter,
];

export function findAdapter(url: string): SiteAdapter | null {
  for (const adapter of SITE_ADAPTERS) {
    try {
      if (adapter.matchUrl(url)) return adapter;
    } catch {
      // 单个适配器对畸形 URL 抛错时跳过，继续尝试其它站点，绝不拖垮探测/提取。
    }
  }
  return null;
}

/** 先按 URL 找适配器；未命中时仅对 Substack 自定义域名用可靠页面特征兜底。 */
export function findAdapterForDocument(url: string, doc: Document): SiteAdapter | null {
  const direct = findAdapter(url);
  if (direct) return direct;
  if (isSubstackCustomDomainArticle(doc, url)) return substackSiteAdapter;
  return null;
}

export function siteLabelFor(url: string): string | null {
  return findAdapter(url)?.siteLabel ?? null;
}
