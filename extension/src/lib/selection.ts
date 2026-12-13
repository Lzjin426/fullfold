/**
 * 站点面板与文章专用开关的可见性判定。插件只保留整页剪藏，
 * 这里不再包含任何选区检测或选区模式状态。
 */

/** 识别到站点适配结果时显示站点识别卡（文章页与图片页都可见）。 */
export function shouldShowSitePanel(state: { hasSite: boolean }): boolean {
  return state.hasSite;
}

/** 图片页签不需要「展开长串」这类文章专用开关，避免误导。 */
export function shouldShowSiteToggle(state: {
  hasToggle: boolean;
  tabView: 'article' | 'images' | 'video';
}): boolean {
  return state.hasToggle && state.tabView === 'article';
}
