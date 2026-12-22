/** 站点适配器注册表：按 URL 找唯一适配器，未命中回退 Defuddle 通用路径。 */
import { bilibiliSiteAdapter } from './bilibili';
import { csdnSiteAdapter } from './csdn';
import { githubSiteAdapter, mdnSiteAdapter, twentyFirstSiteAdapter } from './devSites';
import { feishuSiteAdapter } from './feishu';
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
import { unsplashSiteAdapter } from './unsplash';
import { wechatSiteAdapter } from './wechat';
import { weiboSiteAdapter } from './weibo';
import { xSiteAdapter } from './x';
import { xiaohongshuSiteAdapter } from './xiaohongshu';
import { zhihuSiteAdapter } from './zhihu';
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
  githubSiteAdapter,
  mdnSiteAdapter,
  substackSiteAdapter,
  mediumSiteAdapter,
  twentyFirstSiteAdapter,
];

export function findAdapter(url: string): SiteAdapter | null {
  return SITE_ADAPTERS.find((adapter) => adapter.matchUrl(url)) ?? null;
}

export function siteLabelFor(url: string): string | null {
  return findAdapter(url)?.siteLabel ?? null;
}
