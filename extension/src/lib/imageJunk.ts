/**
 * 统计 / 追踪像素识别：明确的统计域名与占位追踪图文件名。
 * collect（图片页签）、snapshot（快照下载清单）与正文提取共用同一规则。
 */

/** 明确的统计 / 追踪像素域名：这些主机上的图片一律不进正文下载清单。 */
export const TRACKING_IMAGE_RE =
  /(?:^|\/\/|\.)(?:google-analytics\.com|googletagmanager\.com|doubleclick\.net|connect\.facebook\.net|facebook\.com\/tr|bat\.bing\.com|px\.ads\.linkedin\.com|ct\.pinterest\.com|analytics\.tiktok\.com|sc-static\.net|pixel\.wp\.com|stats\.wp\.com|hm\.baidu\.com|s\.go-mpulse\.net)\b/i;

/** 常见的 1×1 / 占位追踪图文件名。 */
export const TRACKING_PIXEL_PATH_RE =
  /\/(?:1x1|spacer|beacon|transparent|tracking|pixel)[^/]*\.(?:gif|png|jpe?g|webp|avif)(?:[?#]|$)/i;

/** 明确是统计像素或占位追踪图（只按 URL 判断）。 */
export function isJunkImageUrl(url: string): boolean {
  if (!url) return true;
  return TRACKING_IMAGE_RE.test(url) || TRACKING_PIXEL_PATH_RE.test(url);
}

/**
 * noscript 回退图专用的更严格规则：文件名只认 1×1 / spacer / beacon。
 * `pixel` / `tracking` / `transparent` 这类词开头的文件名可能是正常照片
 * （如 pixels-camera.jpg、tracking-shots.jpg），不能按像素名误杀。
 */
export const NOSCRIPT_PIXEL_PATH_RE =
  /\/(?:1x1|spacer|beacon)[^/]*\.(?:gif|png|jpe?g|webp|avif)(?:[?#]|$)/i;

export function isNoscriptJunkImageUrl(url: string): boolean {
  if (!url) return true;
  return TRACKING_IMAGE_RE.test(url) || NOSCRIPT_PIXEL_PATH_RE.test(url);
}
