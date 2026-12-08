/**
 * 轻量视频总开关：桌面端是唯一真相源，扩展只镜像到 chrome.storage.local。
 * 关闭态（默认）不探测、不扫描、不请求 X syndication，后台同步卸载 webRequest 监听。
 */
export const VIDEO_CAPTURE_KEY = 'Fullfold.videoCaptureEnabled';

export interface VideoHealthLike {
  protocol?: number;
  video_capture_enabled?: boolean;
}

/** 老协议（< 3）或缺少字段一律按关闭处理。 */
export function videoEnabledFromHealth(health: VideoHealthLike | null | undefined): boolean {
  return Boolean(
    health &&
      typeof health.protocol === 'number' &&
      health.protocol >= 3 &&
      health.video_capture_enabled === true,
  );
}

export async function loadVideoCaptureFlag(): Promise<boolean> {
  try {
    const stored = await chrome.storage.local.get(VIDEO_CAPTURE_KEY);
    return stored[VIDEO_CAPTURE_KEY] === true;
  } catch {
    return false;
  }
}

/** 写入本地镜像并通知 Service Worker 立即挂/卸监听；失败不影响用户继续剪藏。 */
export async function syncVideoCaptureFlag(enabled: boolean): Promise<void> {
  try {
    await chrome.storage.local.set({ [VIDEO_CAPTURE_KEY]: enabled });
  } catch {
    return;
  }
  try {
    await chrome.runtime.sendMessage({ type: 'video-gate-sync', enabled });
  } catch {
    // 后台尚未唤醒或测试环境没有监听，下次冷启动会再读镜像
  }
}
