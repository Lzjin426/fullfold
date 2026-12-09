/** 站点适配器注册表：按 URL 找唯一适配器，未命中回退 Defuddle 通用路径。 */
import { bilibiliSiteAdapter } from './bilibili';
import { unsplashSiteAdapter } from './unsplash';
import { xSiteAdapter } from './x';
import { wechatSiteAdapter } from './wechat';
import { xiaohongshuSiteAdapter } from './xiaohongshu';
import type { SiteAdapter } from './types';

export const SITE_ADAPTERS: SiteAdapter[] = [
  unsplashSiteAdapter,
  xiaohongshuSiteAdapter,
  bilibiliSiteAdapter,
  xSiteAdapter,
  wechatSiteAdapter,
];

export function findAdapter(url: string): SiteAdapter | null {
  return SITE_ADAPTERS.find((adapter) => adapter.matchUrl(url)) ?? null;
}

export function siteLabelFor(url: string): string | null {
  return findAdapter(url)?.siteLabel ?? null;
}
