/**
 * 浏览器标识：请求头 `X-Fullfold-Browser` 的取值。
 *
 * 扩展在 MV3 里拿不到浏览器的可靠厂商标识，只能按 UA 特征归类；桌面桥在请求头
 * 缺失时也会用 User-Agent 兜底，两边规则保持同一优先级：先匹配各浏览器特征，
 * 再落到 Chrome / Safari，最后 `other`。
 */

export type BrowserId = 'chrome' | 'edge' | 'firefox' | 'safari' | 'ego' | 'opera' | 'other';

/** 纯函数：按 UA（和可选的 vendor）归类浏览器；测试与运行期共用。 */
export function classifyBrowser(userAgent: string | null | undefined, vendor?: string | null): BrowserId {
  const ua = (userAgent ?? '').toLowerCase();
  const ven = (vendor ?? '').toLowerCase();
  if (ua.includes('ego/')) return 'ego';
  // Edge / Opera 的 UA 也含 Chrome/，必须先匹配各自特征。
  if (ua.includes('edg/') || ua.includes('edga/') || ua.includes('edgios/')) return 'edge';
  if (ua.includes('firefox/')) return 'firefox';
  if (ua.includes('opr/')) return 'opera';
  if (ua.includes('chrome/') || ua.includes('chromium/')) return 'chrome';
  if (ua.includes('crios/')) return 'chrome';
  if (ua.includes('safari/')) return 'safari';
  if (ven.includes('apple') && ua.length > 0) return 'safari';
  return 'other';
}

/** 运行期读取当前浏览器的标识；非浏览器环境（测试 / 后台线程）安全返回 other。 */
export function detectBrowser(): BrowserId {
  const nav = typeof navigator === 'undefined' ? undefined : navigator;
  return classifyBrowser(nav?.userAgent, nav?.vendor);
}
