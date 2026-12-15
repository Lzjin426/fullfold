/**
 * Fullfold content script 入口（IIFE，由 manifest 注入所有 http/https 页面）。
 *
 * 职责：
 * - 场景 2：网页图片拖拽投递胶囊；
 * - 场景 3：区域 / 可视区域 / 整页长截图；
 * - 场景 4：可视化挑图画廊 + Alt+右键秒存原图。
 *
 * 所有浮层都在独立 Shadow DOM 中，未激活时页面上零节点残留。
 */
import { closeActiveGallery, openGallery, type GalleryPayload } from './gallery';
import { installDragSave, setDragSaveEnabled } from './dragSave';
import { captureViewportScreenshot, startRegionCapture, type RegionCaptureHandle } from './screenshot';
import { captureFullPageScreenshot } from './fullPageCapture';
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
}

let regionHandle: RegionCaptureHandle | null = null;

function closeRegion(): void {
  regionHandle?.close();
  regionHandle = null;
}

function installMessageListener(): void {
  chrome.runtime.onMessage.addListener((message: unknown, _sender, sendResponse) => {
    if (typeof message !== 'object' || message === null) return false;
    const type = (message as { type?: string }).type;
    if (type === MSG_CONTENT_PING) {
      sendResponse({ ok: true, ready: true });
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
      if (mode === 'viewport') {
        void captureViewportScreenshot().then((result) => sendResponse(result));
        return true;
      }
      if (mode === 'fullpage') {
        closeRegion();
        closeActiveGallery();
        void captureFullPageScreenshot().then((result) => sendResponse(result));
        return true;
      }
      sendResponse({ ok: false, message: 'unsupported capture mode' });
      return false;
    }
    return false;
  });
}

function bootstrap(): void {
  const win = window as FullfoldWindow;
  if (win.__FULLFOLD_CONTENT_LOADED__) return;
  win.__FULLFOLD_CONTENT_LOADED__ = true;
  installDragSave();
  installMessageListener();
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', bootstrap, { once: true });
} else {
  bootstrap();
}
