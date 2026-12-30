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

/**
 * 扫描任意字符串（属性值/CSS `url(...)`/`style`/`srcset`/Markdown/HTML 文本）中的
 * 小红书公开链接并去掉分享与追踪参数；先还原 `&amp;` 再解析，避免实体编码绕过。
 */
export function scrubXhsUrlText(raw: string): string {
  if (!raw) return raw;
  const lower = raw.toLowerCase();
  let out = '';
  let cursor = 0;
  const delimiter = /[\s"'<>()\[\]{}`\\,，。；）】》]/;
  while (cursor < raw.length) {
    const rest = lower.slice(cursor);
    const a = rest.indexOf('http://');
    const b = rest.indexOf('https://');
    const rel = a < 0 ? b : b < 0 ? a : Math.min(a, b);
    if (rel < 0) break;
    const start = cursor + rel;
    out += raw.slice(cursor, start);
    let i = start;
    while (i < raw.length) {
      const ch = raw[i]!;
      if (i > start && delimiter.test(ch)) break;
      if (i > start && ch === '&') {
        const tail = lower.slice(i);
        if (
          tail.startsWith('&quot;') ||
          tail.startsWith('&apos;') ||
          tail.startsWith('&lt;') ||
          tail.startsWith('&gt;') ||
          tail.startsWith('&#34') ||
          tail.startsWith('&#39')
        ) {
          break;
        }
      }
      i += 1;
    }
    const candidate = raw.slice(start, i);
    const decoded = candidate.replace(/&amp;/gi, '&');
    const cleaned = cleanXhsUrl(decoded);
    if (cleaned !== decoded) {
      out += candidate.toLowerCase().includes('&amp;') ? cleaned.replace(/&/g, '&amp;') : cleaned;
    } else {
      out += candidate;
    }
    cursor = i;
  }
  if (cursor < raw.length) out += raw.slice(cursor);
  return out;
}

/** 就地清理子树里可能带 token 的链接、媒体地址、所有属性、内联 style 与 `<style>` 文本。 */
export function scrubXhsUrlAttributes(root: ParentNode): void {
  const elements: Element[] = [];
  if (root instanceof Element) elements.push(root);
  elements.push(...Array.from(root.querySelectorAll('*')));
  for (const el of elements) {
    if (el.tagName.toLowerCase() === 'style') {
      const css = el.textContent ?? '';
      const cleaned = scrubXhsUrlText(css);
      if (cleaned !== css) el.textContent = cleaned;
    }
    for (const attr of Array.from(el.attributes)) {
      const raw = attr.value;
      if (!raw) continue;
      const cleaned = scrubXhsUrlText(raw);
      if (cleaned !== raw) el.setAttribute(attr.name, cleaned);
    }
  }
  const doc = (root instanceof Document ? root : root.ownerDocument) ?? document;
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const raw = node.nodeValue ?? '';
    const cleaned = scrubXhsUrlText(raw);
    if (cleaned !== raw) node.nodeValue = cleaned;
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
