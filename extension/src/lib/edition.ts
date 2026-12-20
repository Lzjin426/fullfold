import { t, tf } from './i18n';
/**
 * 桌面端版本（正式版 / 开发版）的显示名与配对提示。
 * 标签来自 /v1/health 的 edition 字段；老桌面端没有该字段，按未知处理。
 */

import type { BridgeHealth } from './types';

export type BridgeEdition = 'release' | 'dev' | 'unknown';

export function extensionEdition(): BridgeEdition {
  try {
    const manifest = chrome.runtime.getManifest() as { version_name?: unknown };
    return typeof manifest.version_name === 'string' && manifest.version_name.includes('-dev')
      ? 'dev'
      : 'release';
  } catch {
    return 'unknown';
  }
}

export function editionOf(health: Pick<BridgeHealth, 'edition'> | null | undefined): BridgeEdition {
  if (health?.edition === 'dev') return 'dev';
  if (health?.edition === 'release') return 'release';
  return 'unknown';
}

/** 状态区显示的名字：正式版带（正式版），开发版带（开发版），老桌面端只叫 Fullfold。 */
export function editionLabel(edition: BridgeEdition): string {
  if (edition === 'dev') return t('Fullfold Dev（开发版）');
  if (edition === 'release') return t('Fullfold（正式版）');
  return 'Fullfold';
}

/** 未配对时提示已找到哪个版本。 */
export function foundDesktopTitle(edition: BridgeEdition): string {
  if (edition === 'unknown') return t('已找到 Fullfold 桌面端，完成配对即可开始剪藏');
  return tf('已找到 {0}，完成配对即可开始剪藏', editionLabel(edition));
}

/** 配对码不对时，结合当前连到的版本说清原因。 */
export function badCodeMessage(edition: BridgeEdition): string {
  if (edition === 'release') {
    return t('配对码不对。现在连到的是正式版；如果这是开发版的配对码，先退出正式版再试。');
  }
  if (edition === 'dev') {
    return t('配对码不对或已过期，请在开发版设置里重新生成。');
  }
  return t('配对码错误或已过期，请在 Fullfold 设置里重新生成。');
}

/** 配对成功文案：带上版本名。 */
export function pairedMessage(edition: BridgeEdition): string {
  if (edition === 'unknown') return t('已绑定这台电脑上的 Fullfold，可以开始剪藏了。');
  return tf('已绑定 {0}，可以开始剪藏了。', editionLabel(edition));
}
