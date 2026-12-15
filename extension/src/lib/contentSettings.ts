/** content script 与 popup 共用的本地开关键（单一真相源）。 */

/** 网页内「拖拽存原图 / Alt+右键秒存」开关，默认开启。 */
export const DRAG_SAVE_ENABLED_KEY = 'Fullfold.dragSaveEnabled';

export function dragSaveEnabledFrom(raw: unknown): boolean {
  return raw !== false;
}
