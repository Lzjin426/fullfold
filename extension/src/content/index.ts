/**
 * Fullfold content script 入口（IIFE，由 manifest 注入所有 http/https 页面）。
 *
 * 职责：
 * - 场景 2：网页图片拖拽投递胶囊；
 * - 场景 3：区域自由框选截图；
 * - 场景 4：可视化挑图画廊 + Alt+右键秒存原图。
 *
 * 所有浮层都在独立 Shadow DOM 中，未激活时页面上零节点残留。
 */
import { closeActiveGallery, openGallery, type GalleryPayload } from './gallery';
import {
  handleDragSaveStorageChange,
  installDragSave,
  setDragSaveEnabled,
  uninstallDragSave,
} from './dragSave';
import {
  handleInlineStorageChange,
  installInlineButtons,
  uninstallInlineButtons,
} from './inlineButtons';
import { CONTENT_DOCUMENT_TOKEN } from './documentToken';
import { handleAiChatMessage, handleAiChatStorageChange, installAiChat, teardownAiChat } from './aiChat';
import { startRegionCapture, type RegionCaptureHandle } from './screenshot';
import {
  MSG_CONTENT_PING,
  MSG_FULLFOLD_CAPTURE,
  MSG_OPEN_GALLERY,
  MSG_SET_DRAG_SAVE,
  type OpenGalleryMessage,
  type SetDragSaveMessage,
  type StartCaptureMessage,
} from '../lib/contentMessages';

interface FullfoldWindow extends Window {
  __FULLFOLD_CONTENT_LOADED__?: boolean;
  __FULLFOLD_CONTENT_LIVE__?: () => boolean;
  __FULLFOLD_CONTENT_TEARDOWN__?: () => void;
}

let regionHandle: RegionCaptureHandle | null = null;

function closeRegion(): void {
  regionHandle?.close();
  regionHandle = null;
}

function installMessageListener(): () => void {
  const listener = (message: unknown, _sender: chrome.runtime.MessageSender, sendResponse: (value: unknown) => void): boolean => {
    if (typeof message !== 'object' || message === null) return false;
    if (handleAiChatMessage(message, _sender, sendResponse)) return true;
    const type = (message as { type?: string }).type;
    if (type === MSG_CONTENT_PING) {
      sendResponse({ ok: true, ready: true, token: CONTENT_DOCUMENT_TOKEN });
      return false;
    }
    if (type === MSG_OPEN_GALLERY) {
      const payload = message as OpenGalleryMessage;
      closeRegion();
      sendResponse(openGallery({ images: payload.images ?? [], pageUrl: payload.pageUrl, pageTitle: payload.pageTitle } as GalleryPayload));
      return false;
    }
    if (type === MSG_SET_DRAG_SAVE) {
      const enabled = Boolean((message as SetDragSaveMessage).enabled);
      setDragSaveEnabled(enabled);
      sendResponse({ ok: true });
      return false;
    }
    if (type === MSG_FULLFOLD_CAPTURE) {
      const mode = (message as StartCaptureMessage).mode;
      if (mode === 'region') {
        closeRegion();
        closeActiveGallery();
        regionHandle = startRegionCapture();
        sendResponse({ ok: true });
        return false;
      }
      sendResponse({ ok: false, message: 'unsupported capture mode' });
      return false;
    }
    return false;
  };
  chrome.runtime.onMessage.addListener(listener);
  return () => {
    try {
      chrome.runtime.onMessage.removeListener?.(listener);
    } catch {
      // 旧上下文失效时移除监听可能抛错，忽略即可。
    }
  };
}

function contentAlive(): boolean {
  try {
    return Boolean(chrome.runtime?.id);
  } catch {
    return false;
  }
}

function bootstrap(): void {
  const win = window as FullfoldWindow;
  // 同一扩展上下文里只装一次；扩展更新/重载后旧内容脚本上下文失效，需允许重新注入接管。
  if (win.__FULLFOLD_CONTENT_LOADED__) {
    try {
      if (win.__FULLFOLD_CONTENT_LIVE__?.()) return;
    } catch {
      // 旧上下文已失效：继续重新安装。
    }
  }
  // 同一页面里若还留着上一份已失效脚本的拦网，先执行它登记的清理函数，避免旧监听叠加。
  try {
    win.__FULLFOLD_CONTENT_TEARDOWN__?.();
  } catch {
    // 旧清理函数失效不影响新脚本接管。
  }
  win.__FULLFOLD_CONTENT_LOADED__ = true;
  win.__FULLFOLD_CONTENT_LIVE__ = contentAlive;
  // 清掉旧版本内容脚本可能遗留的遮罩/浮层，避免新旧 UI 重叠。
  document.getElementById('fullfold-content-root')?.remove();
  const onStorageChanged = (
    changes: Record<string, chrome.storage.StorageChange>,
    area: string,
  ): void => {
    handleDragSaveStorageChange(changes, area);
    handleInlineStorageChange(changes, area);
    handleAiChatStorageChange(changes, area);
  };
  installDragSave({ listenStorage: false });
  void installInlineButtons({ listenStorage: false });
  installAiChat({ listenStorage: false });
  try {
    chrome.storage.onChanged?.addListener?.(onStorageChanged);
  } catch {
    // 存储监听挂不上时不影响既有拖拽/画廊能力。
  }
  const removeMessageListener = installMessageListener();
  win.__FULLFOLD_CONTENT_TEARDOWN__ = () => {
    try {
      removeMessageListener();
    } catch {
      // 忽略旧上下文移除失败。
    }
    try {
      chrome.storage.onChanged?.removeListener?.(onStorageChanged);
    } catch {
      // 旧上下文失效时忽略。
    }
    try {
      closeRegion();
    } catch {
      // 忽略旧遮罩句柄失效。
    }
    try {
      closeActiveGallery();
    } catch {
      // 忽略旧画廊句柄失效。
    }
    try {
      uninstallDragSave();
    } catch {
      // 忽略旧拖拽监听清理失败。
    }
    try {
      uninstallInlineButtons();
    } catch {
      // 忽略旧页内按钮清理失败。
    }
    try {
      teardownAiChat();
    } catch {
      // 忽略旧 AI 对话入口清理失败。
    }
    document.getElementById('fullfold-content-root')?.remove();
    win.__FULLFOLD_CONTENT_LOADED__ = false;
    win.__FULLFOLD_CONTENT_LIVE__ = () => false;
    delete win.__FULLFOLD_CONTENT_TEARDOWN__;
  };
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', bootstrap, { once: true });
} else {
  bootstrap();
}
