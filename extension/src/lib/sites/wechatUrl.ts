/**
 * 公众号内容页判定（独立小模块，避免 `snapshot.ts` 与 `wechat.ts` 互相引用）。
 * 只认 `mp.weixin.qq.com` 的 `/s/...` 与 `/s?...`：后台 `/cgi-bin/`、`/mp/`、
 * 登录页以及 `open.` / `developers.` 子域都不算内容页。
 */
export const WECHAT_HOST = 'mp.weixin.qq.com';

export function isWechatUrl(url: string): boolean {
  try {
    const u = new URL(url);
    if (u.hostname.toLowerCase() !== WECHAT_HOST) return false;
    const path = u.pathname;
    return path === '/s' || path.startsWith('/s/');
  } catch {
    return false;
  }
}
