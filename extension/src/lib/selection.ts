/**
 * 页面选区检测。`detectPageSelection` 会被 chrome.scripting.executeScript 序列化后
 * 注入页面执行（弹窗打开时判断模式、显示"约 N 字"），所以函数体内不能引用模块作用域的任何运行时变量（类型除外）。
 * 页面内的选区提取（extract-page.ts）也直接复用它判断"是否有选区"，保证两处口径一致。
 */

export interface PageSelectionInfo {
  /** 是否存在可剪藏的选区（非折叠、非纯空白、不在 input/textarea/iframe 内） */
  hasSelection: boolean;
  /** 选区去掉空白后的字符数 */
  chars: number;
}

// 注意：下面的函数体由 executeScript 序列化后注入页面，只能引用全局对象与参数。
export function detectPageSelection(
  doc: Document = document,
  win: Window = window,
): PageSelectionInfo {
  const none: PageSelectionInfo = { hasSelection: false, chars: 0 };

  // input/textarea 内的选区不属于文档选区，按"无选区"处理
  const activeTag = doc.activeElement ? doc.activeElement.tagName.toLowerCase() : '';
  const isEditingField = activeTag === 'input' || activeTag === 'textarea';
  if (isEditingField) return none;
  // 焦点在 iframe/frame 内时，顶层文档可能残留旧选区，不能当作用户当前的选区
  const isFocusInSubframe = activeTag === 'iframe' || activeTag === 'frame';
  if (isFocusInSubframe) return none;

  const selection = win.getSelection();
  if (!selection) return none;
  const hasExpandedRange = selection.rangeCount > 0 && !selection.isCollapsed;
  if (!hasExpandedRange) return none;

  const chars = selection.toString().replace(/\s+/g, '').length;
  return { hasSelection: chars > 0, chars };
}


/** 选区模式下收起 X 面板：X 识别可能先于选区检测完成，必须由状态统一判定。 */
export function shouldShowXPanel(state: {
  xKind: string | null;
  tabView: 'article' | 'images';
  mode: 'selection' | 'page';
}): boolean {
  return Boolean(state.xKind) && state.tabView === 'article' && state.mode !== 'selection';
}

/** 站点面板只在整页模式、文章页签且识别到站点时显示；选区模式一律收起。 */
export function shouldShowSitePanel(state: {
  hasSite: boolean;
  tabView: 'article' | 'images';
  mode: 'selection' | 'page';
}): boolean {
  return state.hasSite && state.mode !== 'selection';
}

/** 图片页签不需要「记时间点 / 展开长串」这类文章专用开关，避免误导。 */
export function shouldShowSiteToggle(state: {
  hasToggle: boolean;
  tabView: 'article' | 'images';
}): boolean {
  return state.hasToggle && state.tabView === 'article';
}

/** 只有空白字符的「选区」不算选区，保存流程应直接跳过（右键空白处常出现）。 */
export function hasUsableSelectionText(text: string | null | undefined): boolean {
  return typeof text === 'string' && text.trim().length > 0;
}
