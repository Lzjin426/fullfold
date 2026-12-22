/** content script 与 popup 共用的本地开关键（单一真相源）。 */
import type { InlineSite } from './inlineClip';

/** 网页内「拖拽存原图 / Alt+右键秒存」开关，默认开启。 */
export const DRAG_SAVE_ENABLED_KEY = 'Fullfold.dragSaveEnabled';

/** 页内一键按钮总开关 + 三站分站开关，默认全部开启。 */
export const INLINE_SAVE_ENABLED_KEY = 'Fullfold.inlineSaveEnabled';
export const INLINE_SITE_ENABLED_KEYS: Record<InlineSite, string> = {
  x: 'Fullfold.inlineSave.xEnabled',
  unsplash: 'Fullfold.inlineSave.unsplashEnabled',
  xiaohongshu: 'Fullfold.inlineSave.xiaohongshuEnabled',
};
export const INLINE_SETTING_KEYS = [
  INLINE_SAVE_ENABLED_KEY,
  INLINE_SITE_ENABLED_KEYS.x,
  INLINE_SITE_ENABLED_KEYS.unsplash,
  INLINE_SITE_ENABLED_KEYS.xiaohongshu,
] as const;

export interface InlineSettings {
  enabled: boolean;
  sites: Record<InlineSite, boolean>;
}

export function dragSaveEnabledFrom(raw: unknown): boolean {
  return raw !== false;
}

/** 把 chrome.storage.local 读到的原始记录收口成默认开启的强类型设置。 */
export function inlineSettingsFrom(raw: Record<string, unknown> | null | undefined): InlineSettings {
  const record = raw ?? {};
  return {
    enabled: record[INLINE_SAVE_ENABLED_KEY] !== false,
    sites: {
      x: record[INLINE_SITE_ENABLED_KEYS.x] !== false,
      unsplash: record[INLINE_SITE_ENABLED_KEYS.unsplash] !== false,
      xiaohongshu: record[INLINE_SITE_ENABLED_KEYS.xiaohongshu] !== false,
    },
  };
}

export function inlineSiteEnabled(settings: InlineSettings, site: InlineSite): boolean {
  return settings.enabled && settings.sites[site] === true;
}

/** 页内保存与拖拽保存共用的硬超时：后台/桌面端无响应时绝不永久悬空。 */
export const SAVE_REQUEST_TIMEOUT_MS = 28_000;
