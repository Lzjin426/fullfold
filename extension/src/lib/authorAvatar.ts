/**
 * 作者头像采集：把适配器给出的远程头像转成受控 PNG data URL，随文章载荷上传。
 * 主头像输出 192×192；引用头像保持 96×96（避免 30 张引用头像一起膨胀）。
 * 与站点图标共用受控小图编码；任何失败（取不到、解码不动、超限）都返回 null，
 * 绝不阻断文章保存，也不占正文配图 / 下载清单 / 500 张名额。
 */

import { authorAvatarFetchCandidates } from './avatarUrl';
import { captureIconDataUrl, credentialsForPageUrl, type SiteIconDeps } from './siteIcon';

export const AUTHOR_AVATAR_SIZE = 192;
export const QUOTE_AVATAR_SIZE = 96;
/** 头像 PNG data URL 与原始 PNG 字节上限：与扩展/核心载荷契约同步（256KB）。 */
export const AUTHOR_AVATAR_MAX_BYTES = 256 * 1024;
/** Independent avatar slots in one capture, matching the local bridge and Core. */
export const MAX_QUOTE_AVATARS = 30;

function resolveCredentials(
  candidateUrl: string,
  pageUrlOrCredentials: string | null | undefined,
): RequestCredentials {
  return pageUrlOrCredentials === 'include' ||
    pageUrlOrCredentials === 'omit' ||
    pageUrlOrCredentials === 'same-origin'
    ? pageUrlOrCredentials
    : credentialsForPageUrl(candidateUrl, pageUrlOrCredentials);
}

async function captureAvatarAtSize(
  avatarUrl: string | null | undefined,
  size: number,
  deps: SiteIconDeps,
  pageUrlOrCredentials?: string | null,
): Promise<string | null> {
  const url = (avatarUrl ?? '').trim();
  if (!url) return null;
  for (const candidate of authorAvatarFetchCandidates(url)) {
    const avatar = await captureIconDataUrl(
      candidate,
      size,
      AUTHOR_AVATAR_MAX_BYTES,
      deps,
      resolveCredentials(candidate, pageUrlOrCredentials),
    );
    if (avatar) return avatar;
  }
  return null;
}

export async function captureQuoteAvatars(
  urls: string[],
  pageUrl: string,
  deps: SiteIconDeps = {},
): Promise<Array<string | null>> {
  const avatars: Array<string | null> = [];
  for (let start = 0; start < Math.min(urls.length, MAX_QUOTE_AVATARS); start += 4) {
    avatars.push(...await Promise.all(
      urls.slice(start, Math.min(start + 4, MAX_QUOTE_AVATARS))
        .map((url) => captureAvatarAtSize(url, QUOTE_AVATAR_SIZE, deps, pageUrl)),
    ));
  }
  return avatars;
}

/**
 * 采集作者头像；返回 `data:image/png;base64,...`，失败返回 null。
 * 优先尝试站点升级后的大图地址，失败再回退原始地址；默认按 `pageUrl` 区分
 * 同源 `include` / 跨源 `omit`，防止页面可控头像地址诱导跨站带 Cookie。
 */
export async function captureAuthorAvatar(
  avatarUrl: string | null | undefined,
  deps: SiteIconDeps = {},
  pageUrlOrCredentials?: string | null,
): Promise<string | null> {
  return captureAvatarAtSize(avatarUrl, AUTHOR_AVATAR_SIZE, deps, pageUrlOrCredentials);
}
