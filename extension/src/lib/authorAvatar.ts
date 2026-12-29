/**
 * 作者头像采集：把适配器给出的远程头像转成 96×96 PNG data URL，随文章载荷上传。
 * 与站点图标完全独立、共用受控小图编码；任何失败（取不到、解码不动、超限）都返回 null，
 * 绝不阻断文章保存，也不占正文配图 / 下载清单 / 500 张名额。
 */

import { captureIconDataUrl, credentialsForPageUrl, type SiteIconDeps } from './siteIcon';

export const AUTHOR_AVATAR_SIZE = 96;
/** 头像 PNG data URL 与原始 PNG 字节上限：与扩展/核心载荷契约同步（256KB）。 */
export const AUTHOR_AVATAR_MAX_BYTES = 256 * 1024;
/** Independent avatar slots in one capture, matching the local bridge and Core. */
export const MAX_QUOTE_AVATARS = 30;

export async function captureQuoteAvatars(urls: string[], pageUrl: string): Promise<Array<string | null>> {
  const avatars: Array<string | null> = [];
  for (let start = 0; start < Math.min(urls.length, MAX_QUOTE_AVATARS); start += 4) {
    avatars.push(...await Promise.all(
      urls.slice(start, Math.min(start + 4, MAX_QUOTE_AVATARS))
        .map((url) => captureAuthorAvatar(url, {}, pageUrl)),
    ));
  }
  return avatars;
}

/**
 * 采集作者头像；返回 `data:image/png;base64,...`，失败返回 null。
 * 默认按 `pageUrl` 区分同源 `include` / 跨源 `omit`，防止页面可控头像地址诱导跨站带 Cookie。
 */
export async function captureAuthorAvatar(
  avatarUrl: string | null | undefined,
  deps: SiteIconDeps = {},
  pageUrlOrCredentials?: string | null,
): Promise<string | null> {
  const url = (avatarUrl ?? '').trim();
  if (!url) return null;
  const credentials: RequestCredentials =
    pageUrlOrCredentials === 'include' ||
    pageUrlOrCredentials === 'omit' ||
    pageUrlOrCredentials === 'same-origin'
      ? pageUrlOrCredentials
      : credentialsForPageUrl(url, pageUrlOrCredentials);
  return captureIconDataUrl(
    url,
    AUTHOR_AVATAR_SIZE,
    AUTHOR_AVATAR_MAX_BYTES,
    deps,
    credentials,
  );
}
