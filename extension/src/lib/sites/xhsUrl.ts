/**
 * 小红书 URL 去敏：剥离 xsec_token / xsec_source 等分享令牌与跟踪参数，
 * 保留可识别笔记的规范路径（如 `https://www.xiaohongshu.com/explore/<noteId>`）。
 *
 * 正文提取、瀑布流卡片、快照链接与下载清单共用这一入口，避免同一 token 从不同路径落盘。
 */
const XHS_HOST_RE = /(^|\.)xiaohongshu\.com$/i;
const XHS_NOTE_PATH_RE =
  /^\/(?:explore\/[0-9a-f]{16,32}|discovery\/item\/[0-9a-f]{16,32}|user\/profile\/[^/]+\/[0-9a-f]{16,32})\/?$/i;
const XHS_TRACKING_PARAM_RE =
  /^(?:xsec(?:_[a-z0-9]+)?|utm_[a-z0-9_]+|share.*|appuid|apptime|app_share.*|feature|channel_type|parent_page_channel_type|author_share|red_?id|xhsshare|track_id|source|type|from|token|.*_token)$/i;

/**
 * 返回小红书规范地址：剥离 xsec_token / xsec_source / share_* / utm_* 等分享与
 * 跟踪参数；笔记详情地址进一步收敛为纯路径（query 与 hash 全部去掉），
 * 其它站内链接（如话题 `/search?q=...`）保留非跟踪查询参数。
 * 非小红书地址或解析失败原样返回。
 */
export function cleanXhsUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return value;
  try {
    const url = new URL(value.replace(/&amp;/g, '&'));
    if (!XHS_HOST_RE.test(url.hostname)) return value;
    for (const key of Array.from(url.searchParams.keys())) {
      if (XHS_TRACKING_PARAM_RE.test(key)) url.searchParams.delete(key);
    }
    url.hash = '';
    if (XHS_NOTE_PATH_RE.test(url.pathname)) url.search = '';
    return url.href;
  } catch {
    return value;
  }
}

/** 就地清理子树里可能带 token 的链接与媒体地址（快照克隆/头信息共用）。 */
export function scrubXhsUrlAttributes(root: ParentNode): void {
  for (const el of Array.from(root.querySelectorAll('[href], [src], [poster], meta[content]'))) {
    const tag = el.tagName.toLowerCase();
    for (const attr of ['href', 'src', 'poster', 'content']) {
      if (tag === 'meta' && attr !== 'content') continue;
      if (!el.hasAttribute(attr)) continue;
      const raw = el.getAttribute(attr) ?? '';
      if (!raw) continue;
      if (attr === 'content' && !/^https?:\/\//i.test(raw.trim())) continue;
      const cleaned = cleanXhsUrl(raw);
      if (cleaned !== raw) el.setAttribute(attr, cleaned);
    }
  }
}

/**
 * 小红书本机私有打开地址：仅保留笔记路径与打开来源所需的 `xsec_token`，
 * 剥离 `xsec_source`、utm/share 等其余参数（真实浏览器实测仅 token 即可打开）。
 * 返回值只允许进入 item.json 私有字段或打开动作，绝不用于展示/导出/快照/日志。
 */
export function xhsPrivateOpenUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return '';
  try {
    const url = new URL(value.replace(/&amp;/g, '&'));
    if (!XHS_HOST_RE.test(url.hostname)) return '';
    if (!XHS_NOTE_PATH_RE.test(url.pathname)) return '';
    const token = url.searchParams.get('xsec_token')?.trim() ?? '';
    if (!token) return '';
    const out = new URL(`${url.origin}${url.pathname}`);
    out.searchParams.set('xsec_token', token);
    return out.href;
  } catch {
    return '';
  }
}
