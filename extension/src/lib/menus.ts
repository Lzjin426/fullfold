/**
 * 右键菜单定义与安装：视频菜单只在桌面端广播 `capabilities.video_capture`
 * 时创建（旧桌面端 / 未启动时不显示）。
 */

import type { BridgeHealth } from './types';

export const MENU_SAVE_IMAGE = 'fullfold-save-image';
export const MENU_SAVE_ARTICLE = 'fullfold-save-article';
export const MENU_SAVE_VIDEO = 'fullfold-save-video';

export type MenuContext = 'image' | 'page' | 'video';

export interface MenuSpec {
  id: string;
  title: string;
  /** chrome 要求非空元组；同时限定本项目只注册这三种场景。 */
  contexts: [MenuContext, ...MenuContext[]];
}

/** 菜单项集合；顺序即右键菜单里的展示顺序。 */
export function menuSpecs(videoCapture: boolean): MenuSpec[] {
  const specs: MenuSpec[] = [
    { id: MENU_SAVE_IMAGE, title: '存入 Fullfold（保存图片）', contexts: ['image'] },
    { id: MENU_SAVE_ARTICLE, title: '存入 Fullfold（保存整页文章）', contexts: ['page'] },
  ];
  if (videoCapture) {
    // video 场景 = 右键点在 <video> 上；page 场景覆盖“页面里有视频但没点中元素”的情况。
    specs.push({ id: MENU_SAVE_VIDEO, title: '存入 Fullfold（存视频）', contexts: ['video', 'page'] });
  }
  return specs;
}

/** 桌面端是否声明支持视频捕获；缺字段一律视为不支持。 */
export function videoCaptureEnabled(health: BridgeHealth | null | undefined): boolean {
  return health?.capabilities?.video_capture === true;
}

/** 菜单安装需要的最小 chrome 面；独立成类型便于单测替换。 */
export interface MenusChrome {
  removeAll: (callback: () => void) => void;
  create: (spec: MenuSpec) => void;
}

export type MenuProbe =
  | { ok: true; health: BridgeHealth }
  | { ok: false };

/**
 * 先探测桌面端能力位，再串行重建全部菜单；返回是否创建了视频菜单。
 * 探测失败按不支持处理（只保留存图 / 存文章）。
 */
export async function installMenus(
  chromeApi: MenusChrome,
  probe: () => Promise<MenuProbe>,
): Promise<boolean> {
  let videoCapture = false;
  try {
    const result = await probe();
    videoCapture = result.ok && videoCaptureEnabled(result.health);
  } catch {
    videoCapture = false;
  }
  const specs = menuSpecs(videoCapture);
  await new Promise<void>((resolve) => {
    chromeApi.removeAll(() => {
      for (const spec of specs) chromeApi.create(spec);
      resolve();
    });
  });
  return videoCapture;
}
