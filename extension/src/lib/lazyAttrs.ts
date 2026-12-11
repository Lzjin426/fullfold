/**
 * 懒加载图片真实地址的 data-* 属性清单（按优先级排序）。
 *
 * 注释：`data-src` 是最高频写法；`data-original` / `data-actualsrc` 是 WordPress
 * lazyload、知乎等老站点的原图字段；`data-echo` / `data-lazyload` 等来自第三方
 * 懒加载库。不要在 `collect.ts` 里 import 本清单——那个函数会被序列化注入页面，
 * 清单必须在函数体内内联一份（两处保持一致即可）。
 */
export const LAZY_IMAGE_ATTRS = [
  'data-src',
  'data-actualsrc',
  'data-original',
  'data-lazy-src',
  'data-url',
  'data-echo',
  'data-lazyload',
  'data-original-src',
  'data-full-src',
  'data-hi-res-src',
] as const;
