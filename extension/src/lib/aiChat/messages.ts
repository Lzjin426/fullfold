/**
 * AI 对话保存结果的统一提示文案（页内浮条与 Popup 共用）。
 *
 * 结果类型来自桌面端真实 CaptureReport（saved / exists / queued / failed / unknown），
 * 提示必须与保存范围一致：整场续存、选轮、单轮问答、仅回答、划选片段各自独立。
 */
import { t, tf } from '../i18n';
import type { ActionResult } from '../contentMessages';

export type AiChatResultKind = 'whole' | 'selected' | 'round' | 'answer' | 'clip' | 'image';

/** 同范围去重（结果已存在）时的提示：必须与保存范围一致，不能把单答/片段说成没有新轮次。 */
export function aiChatDuplicateMessage(kind: AiChatResultKind): string {
  switch (kind) {
    case 'whole':
      return t('已是最新，没有新轮次需要追加');
    case 'round':
      return t('已是最新，本轮问答已在库中');
    case 'selected':
      return t('已是最新，所选轮次已在库中');
    case 'answer':
      return t('已是最新，这条 AI 回答已在库中');
    case 'clip':
      return t('已是最新，所选片段已在库中');
    case 'image':
      return t('已是最新，图片已在库中');
  }
}

/** 页内按钮/浮条保存结果提示（与 `saveSlice` / `saveArchiveWith` 的 kind 对应）。 */
export function aiChatContentResultMessage(
  result: ActionResult,
  kind: AiChatResultKind,
  count: number,
): string {
  if (!result.ok) return result.detail || result.message || t('保存失败，请重试');
  if (result.outcome === 'queued') return t('连接中断，已先暂存到离线队列');
  if (kind === 'image') {
    if (result.outcome === 'exists') return aiChatDuplicateMessage(kind);
    return t('已存入图像库并附带生成提示词');
  }
  if (result.outcome === 'exists') return aiChatDuplicateMessage(kind);
  switch (kind) {
    case 'whole':
      return tf('已存整场对话（{0} 轮）至 Fullfold', count);
    case 'round':
    case 'selected':
      return tf('已存 {0} 轮问答至 Fullfold', count);
    case 'answer':
      return t('已存 AI 回答至 Fullfold');
    case 'clip':
      return t('片段与来源已保存');
    default:
      return t('已保存到 Fullfold');
  }
}

/** Popup 面板保存结果提示（scope 为面板选项：整场 / 勾选轮次 / 仅选片段）。 */
export function aiChatPopupResultMessage(
  result: ActionResult,
  scope: 'whole' | 'selected' | 'clip',
  wholeRoundCount: number,
  selectedCount: number,
): string {
  if (result.ok && result.outcome !== 'failed' && result.outcome !== 'unknown') {
    if (result.outcome === 'queued') return '桌面端暂未连接，已进入离线队列';
    if (result.outcome === 'exists') return aiChatDuplicateMessage(scope);
    if (scope === 'whole') return `已保存整场对话（${wholeRoundCount} 轮）至 Fullfold`;
    if (scope === 'selected') return `已保存所选 ${selectedCount} 轮问答`;
    return '已保存所选片段与来源链接';
  }
  return result.detail || result.message || '保存失败，请重试';
}
