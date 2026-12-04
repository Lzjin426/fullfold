import './popup.css';

import { checkUrl, fetchStatus, pairBridge, probeBridge, sendCapture } from '../lib/bridge';
import type { BridgeFolder, CapturePayload } from '../lib/types';
import {
  buildArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_IMAGES_PER_CAPTURE,
  sourceFromPage,
} from '../lib/payload';
import type { CaptureOptions } from '../lib/payload';
import { collectPageImages } from '../lib/collect';
import type { CollectedPageImage, CollectPageImagesResult } from '../lib/collect';
import { extractArticleFromHtml } from '../lib/article';
import { enrichPayloadWithImageBytes, upgradeImageUrl } from '../lib/imageFetch';
import {
  clearToken,
  enqueueOffline,
  loadLastResult,
  loadOfflineQueue,
  loadToken,
  saveToken,
} from '../lib/session';

type BadgeKind = 'ok' | 'warn' | 'error' | 'muted';
type MessageKind = 'info' | 'success' | 'error';

interface State {
  tab: chrome.tabs.Tab | null;
  token: string | null;
  port: number | null;
  pageUrl: string;
  images: CollectedPageImage[];
  selected: Set<string>;
  folders: BridgeFolder[];
  tags: string[];
  busy: boolean;
}

const state: State = {
  tab: null,
  token: null,
  port: null,
  pageUrl: '',
  images: [],
  selected: new Set(),
  folders: [],
  tags: [],
  busy: false,
};

const MAX_SHOWN = 80;

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing element #${id}`);
  return node as T;
}

const els = {
  badge: el<HTMLSpanElement>('bridge-badge'),
  unpairBtn: el<HTMLButtonElement>('unpair-btn'),
  statusLine: el<HTMLParagraphElement>('status-line'),
  offlineBar: el<HTMLDivElement>('offline-bar'),
  offlineText: el<HTMLSpanElement>('offline-text'),
  flushOfflineBtn: el<HTMLButtonElement>('flush-offline-btn'),
  pairPanel: el<HTMLElement>('pair-panel'),
  pairCode: el<HTMLInputElement>('pair-code'),
  pairBtn: el<HTMLButtonElement>('pair-btn'),
  savedBadge: el<HTMLSpanElement>('saved-badge'),
  folderSelect: el<HTMLSelectElement>('folder-select'),
  tagsInput: el<HTMLInputElement>('tags-input'),
  tagChips: el<HTMLDivElement>('tag-chips'),
  imageCount: el<HTMLSpanElement>('image-count'),
  grid: el<HTMLDivElement>('image-grid'),
  rescanBtn: el<HTMLButtonElement>('rescan-btn'),
  toggleAllBtn: el<HTMLButtonElement>('toggle-all'),
  saveImagesBtn: el<HTMLButtonElement>('save-images-btn'),
  saveArticleBtn: el<HTMLButtonElement>('save-article-btn'),
  message: el<HTMLParagraphElement>('message'),
};

let messageTimer: ReturnType<typeof setTimeout> | undefined;

function showMessage(text: string, kind: MessageKind, autoHideMs = 9000): void {
  els.message.textContent = text;
  els.message.className = `message ${kind}`;
  if (messageTimer !== undefined) clearTimeout(messageTimer);
  if (autoHideMs > 0) {
    messageTimer = setTimeout(() => {
      els.message.classList.add('hidden');
      messageTimer = undefined;
    }, autoHideMs);
  }
}

function setStatus(text: string): void {
  els.statusLine.textContent = text;
}

function setBadge(text: string, kind: BadgeKind): void {
  els.badge.textContent = text;
  els.badge.className = `badge ${kind}`;
}

function showPairPanel(show: boolean): void {
  els.pairPanel.classList.toggle('hidden', !show);
}

function isCapturablePage(url: string | undefined): boolean {
  return typeof url === 'string' && /^https?:\/\//i.test(url);
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function capturable(): boolean {
  return Boolean(state.tab?.id && isCapturablePage(state.tab?.url));
}

function currentCaptureOptions(): CaptureOptions {
  const folderId = els.folderSelect.value.trim();
  const rawTags = els.tagsInput.value
    .split(/[\s,，;；]+/)
    .map((t) => t.trim())
    .filter((t) => t.length > 0);
  const options: CaptureOptions = {};
  if (folderId) options.folders = [folderId];
  if (rawTags.length > 0) options.tags = rawTags;
  return options;
}

function renderFoldersAndTags(): void {
  const prev = els.folderSelect.value;
  els.folderSelect.replaceChildren();
  const defOpt = document.createElement('option');
  defOpt.value = '';
  defOpt.textContent = '默认（未分类）';
  els.folderSelect.append(defOpt);

  // 构建简单层级缩进
  const byId = new Map(state.folders.map((f) => [f.id, f]));
  const depthOf = (id: string): number => {
    let d = 0;
    let cur = byId.get(id)?.parent ?? null;
    while (cur && d < 5) {
      d += 1;
      cur = byId.get(cur)?.parent ?? null;
    }
    return d;
  };
  for (const folder of state.folders) {
    const opt = document.createElement('option');
    opt.value = folder.id;
    const prefix = '　'.repeat(depthOf(folder.id));
    opt.textContent = `${prefix}${folder.name}`;
    els.folderSelect.append(opt);
  }
  if (prev && byId.has(prev)) els.folderSelect.value = prev;

  els.tagChips.replaceChildren();
  const topTags = state.tags.slice(0, 12);
  if (topTags.length === 0) {
    els.tagChips.classList.add('hidden');
    return;
  }
  els.tagChips.classList.remove('hidden');
  for (const tag of topTags) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'tag-chip';
    chip.textContent = `#${tag}`;
    chip.addEventListener('click', () => {
      const existing = els.tagsInput.value
        .split(/[\s,，;；]+/)
        .map((t) => t.trim())
        .filter(Boolean);
      if (!existing.includes(tag)) {
        existing.push(tag);
        els.tagsInput.value = existing.join(' ');
      }
    });
    els.tagChips.append(chip);
  }
}

async function refreshOfflineBar(): Promise<void> {
  const queue = await loadOfflineQueue();
  if (queue.length > 0) {
    els.offlineText.textContent = `离线待同步 ${queue.length} 条`;
    els.offlineBar.classList.remove('hidden');
  } else {
    els.offlineBar.classList.add('hidden');
  }
}

function updateControls(): void {
  const canCapture = capturable();
  els.pairBtn.disabled = state.busy;
  els.pairCode.disabled = state.busy;
  els.unpairBtn.classList.toggle('hidden', !state.token);
  els.unpairBtn.disabled = state.busy;
  els.flushOfflineBtn.disabled = state.busy;
  els.rescanBtn.disabled = state.busy || !canCapture;
  els.toggleAllBtn.disabled = state.busy || !canCapture || state.images.length === 0;
  els.saveArticleBtn.disabled = state.busy || !canCapture;
  els.saveImagesBtn.disabled = state.busy || !canCapture || state.selected.size === 0;

  const selectedCount = state.selected.size;
  els.saveImagesBtn.textContent = selectedCount > 0 ? `保存所选图片（${selectedCount}）` : '保存所选图片';
  const shown = state.images.slice(0, MAX_SHOWN);
  const allSelected = shown.length > 0 && shown.every((img) => state.selected.has(img.url));
  els.toggleAllBtn.textContent = allSelected ? '全不选' : '全选';
  els.imageCount.textContent = state.images.length > 0 ? `${state.images.length} 张` : '';
}

function setBusy(busy: boolean): void {
  state.busy = busy;
  updateControls();
}

function showEmptyGrid(text: string): void {
  const p = document.createElement('p');
  p.className = 'empty';
  p.textContent = text;
  els.grid.replaceChildren(p);
}

function renderGrid(): void {
  if (state.images.length === 0) {
    showEmptyGrid('没有发现可保存的图片（data:/blob: 图片与跟踪像素已忽略）。');
    updateControls();
    return;
  }

  const fragment = document.createDocumentFragment();
  const shown = state.images.slice(0, MAX_SHOWN);
  for (const img of shown) {
    const item = document.createElement('label');
    item.className = 'grid-item';

    const checkbox = document.createElement('input');
    checkbox.type = 'checkbox';
    checkbox.checked = state.selected.has(img.url);
    if (checkbox.checked) item.classList.add('selected');

    const thumb = document.createElement('img');
    thumb.loading = 'lazy';
    thumb.alt = '';
    thumb.src = img.url;
    thumb.addEventListener('error', () => thumb.classList.add('broken'));

    const meta = document.createElement('span');
    meta.className = 'grid-meta';
    const size = img.width > 0 && img.height > 0 ? `${img.width}×${img.height}` : '尺寸未知';
    meta.textContent = size;
    meta.title = [img.caption || img.alt || '', img.url].filter(Boolean).join('\n');

    checkbox.addEventListener('change', () => {
      if (checkbox.checked) state.selected.add(img.url);
      else state.selected.delete(img.url);
      item.classList.toggle('selected', checkbox.checked);
      updateControls();
    });

    item.append(checkbox, thumb, meta);
    fragment.append(item);
  }

  if (state.images.length > MAX_SHOWN) {
    const note = document.createElement('p');
    note.className = 'empty';
    note.textContent = `仅显示前 ${MAX_SHOWN} 张（共 ${state.images.length} 张）。`;
    fragment.append(note);
  }

  els.grid.replaceChildren(fragment);
  updateControls();
}

async function getActiveTab(): Promise<chrome.tabs.Tab | null> {
  const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
  return tabs[0] ?? null;
}

async function refreshBridgeState(): Promise<void> {
  await refreshOfflineBar();
  const probe = await probeBridge();
  if (!probe.ok) {
    state.port = null;
    setBadge('未运行', 'error');
    setStatus('未检测到桌面端（保存的内容会暂存离线队列，打开 Fullfold 后自动同步）。');
    showPairPanel(!state.token);
    updateControls();
    return;
  }
  state.port = probe.port;

  if (!state.token) {
    setBadge('未配对', 'warn');
    setStatus(`已连接 Fullfold（端口 ${probe.port}），输入配对码完成配对。`);
    showPairPanel(true);
    updateControls();
    return;
  }

  const result = await fetchStatus(probe.port, state.token);
  if (!result.ok) {
    if (result.code === 'unauthorized') {
      await clearToken();
      state.token = null;
      setBadge('未配对', 'warn');
      setStatus('配对已失效，请重新输入配对码。');
      showPairPanel(true);
    } else {
      setBadge('异常', 'error');
      setStatus(result.message);
    }
    updateControls();
    return;
  }

  const status = result.status;
  state.folders = status.folders;
  state.tags = status.tags;
  renderFoldersAndTags();

  setBadge('已连接', 'ok');
  if (status.library) {
    setStatus(`图库：${status.library} · 收件箱 ${status.inbox}`);
  } else {
    setStatus('Fullfold 尚未打开图库。');
  }
  showPairPanel(false);
  updateControls();

  // 检查当前页是否已保存
  if (state.pageUrl && isCapturablePage(state.pageUrl)) {
    const check = await checkUrl(probe.port, state.token, state.pageUrl);
    if (check.ok && check.saved) {
      els.savedBadge.classList.remove('hidden');
    } else {
      els.savedBadge.classList.add('hidden');
    }
  }

  // 有离线队列时顺手自动同步
  const queued = await loadOfflineQueue();
  if (queued.length > 0) {
    void chrome.runtime.sendMessage({ type: 'flush-offline' }).then(() => {
      void refreshOfflineBar();
    });
  }
}

async function handlePair(): Promise<void> {
  if (state.busy) return;
  const code = els.pairCode.value.trim();
  if (!/^\d{6}$/.test(code)) {
    showMessage('配对码是 6 位数字。', 'error');
    return;
  }

  setBusy(true);
  try {
    const probe = await probeBridge();
    if (!probe.ok) {
      showMessage(probe.message, 'error');
      return;
    }
    const result = await pairBridge(probe.port, code);
    if (!result.ok) {
      showMessage(result.message, 'error');
      return;
    }
    await saveToken(result.token);
    state.token = result.token;
    els.pairCode.value = '';
    showMessage('配对成功。', 'success');
    await refreshBridgeState();
  } finally {
    setBusy(false);
  }
}

async function handleUnpair(): Promise<void> {
  if (state.busy) return;
  await clearToken();
  state.token = null;
  state.folders = [];
  state.tags = [];
  renderFoldersAndTags();
  showMessage('已解除配对，可输入新配对码连接其他图库。', 'info');
  await refreshBridgeState();
}

async function handleFlushOffline(): Promise<void> {
  if (state.busy) return;
  setBusy(true);
  try {
    const res = (await chrome.runtime.sendMessage({ type: 'flush-offline' })) as
      | { synced: number; remaining: number }
      | undefined;
    await refreshOfflineBar();
    if (res && res.synced > 0) {
      showMessage(`已同步 ${res.synced} 条离线记录。`, 'success');
      void refreshBridgeState();
    } else {
      showMessage('桌面端仍未运行或未配对，暂无法同步。', 'error');
    }
  } finally {
    setBusy(false);
  }
}

async function scanImages(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    showEmptyGrid('当前页面不支持捕获（仅支持 http/https 网页）。');
    return;
  }

  state.images = [];
  state.selected.clear();
  els.grid.replaceChildren();
  els.imageCount.textContent = '扫描中…';
  setBusy(true);
  showEmptyGrid('正在自动滚动页面触发懒加载，然后收集图片…');
  try {
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: collectPageImages,
      args: [{ scroll: true }],
    });
    const result = injection?.result as CollectPageImagesResult | undefined;
    state.images = result?.images ?? [];
    if (result?.pageUrl) state.pageUrl = result.pageUrl;
    state.selected = new Set(state.images.slice(0, MAX_IMAGES_PER_CAPTURE).map((img) => img.url));
    renderGrid();
  } catch (error) {
    state.images = [];
    state.selected.clear();
    renderGrid();
    showMessage(`无法读取当前页面图片：${errorText(error)}`, 'error');
  } finally {
    setBusy(false);
  }
}

async function doCapture(payload: CapturePayload, label: string): Promise<boolean> {
  const token = state.token ?? (await loadToken());
  if (!token) {
    showMessage('扩展尚未配对：请输入 Fullfold 设置里的 6 位配对码。', 'error');
    return false;
  }

  const limitIssue = checkPayloadLimits(payload);
  if (limitIssue) {
    showMessage(limitIssue, 'error');
    return false;
  }

  const probe = await probeBridge();
  if (!probe.ok) {
    const count = await enqueueOffline(payload, label);
    await refreshOfflineBar();
    setBadge('未运行', 'error');
    showMessage(`桌面端未运行，已存入离线队列（共 ${count} 条），打开 Fullfold 后自动同步。`, 'success');
    return true;
  }
  state.port = probe.port;

  showMessage('正在发送到 Fullfold…', 'info', 0);
  const result = await sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await enqueueOffline(payload, label);
      await refreshOfflineBar();
      showMessage(`连接中断，已存入离线队列（共 ${count} 条）。`, 'success');
      return true;
    }
    if (result.code === 'unauthorized') {
      await clearToken();
      state.token = null;
      showPairPanel(true);
      setBadge('未配对', 'warn');
    }
    showMessage(result.message, 'error');
    return false;
  }

  const report = result.report;
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  showMessage(`${label}：${parts.join(' · ')}`, 'success');
  els.savedBadge.classList.remove('hidden');
  void refreshBridgeState();
  return true;
}

async function handleSaveImages(): Promise<void> {
  if (state.busy) return;
  const selected = state.images.filter((img) => state.selected.has(img.url));
  if (selected.length === 0) {
    showMessage('先勾选要保存的图片。', 'error');
    return;
  }

  let list = selected.map((img) => ({ ...img, url: upgradeImageUrl(img.url) }));
  let truncated = false;
  if (list.length > MAX_IMAGES_PER_CAPTURE) {
    list = list.slice(0, MAX_IMAGES_PER_CAPTURE);
    truncated = true;
  }

  const pageUrl = state.pageUrl || state.tab?.url || '';
  const source = sourceFromPage(pageUrl, state.tab?.title ?? '');
  const rawPayload = buildImagesPayload(source, list, 'cover', currentCaptureOptions());

  setBusy(true);
  try {
    showMessage(`正在浏览器内抓取 ${list.length} 张原图（自动携带登录态与防盗链）…`, 'info', 0);
    const { payload } = await enrichPayloadWithImageBytes(rawPayload, pageUrl, (done, total) => {
      showMessage(`正在抓取图片 ${done}/${total}…`, 'info', 0);
    });
    const ok = await doCapture(payload, `已保存 ${list.length} 张图片`);
    if (ok && truncated) {
      showMessage(
        `已保存 ${list.length} 张图片；单次上限 ${MAX_IMAGES_PER_CAPTURE} 张，其余未发送。`,
        'success',
        12000,
      );
    }
  } finally {
    setBusy(false);
  }
}

async function handleSaveArticle(): Promise<void> {
  if (state.busy) return;
  const tab = state.tab;
  if (!tab?.id || !isCapturablePage(tab.url)) {
    showMessage('当前页面不支持保存文章。', 'error');
    return;
  }

  setBusy(true);
  try {
    showMessage('正在读取页面内容…', 'info', 0);
    const [injection] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => ({
        html: '<!doctype html>\n' + document.documentElement.outerHTML,
        url: location.href,
        title: document.title,
        contentType: document.contentType || '',
      }),
    });
    const page = injection?.result;
    if (!page?.html) throw new Error('无法读取页面内容');
    if (page.contentType && !/^text\/html|application\/xhtml/i.test(page.contentType)) {
      throw new Error(`不支持的内容类型：${page.contentType}`);
    }
    if (page.html.length > 10 * 1024 * 1024) {
      throw new Error('页面 HTML 超过 10MB，暂不支持。');
    }

    showMessage('正在提取正文与配图…', 'info', 0);
    const extraction = await extractArticleFromHtml(page.url, page.title, page.html);
    if (!extraction.ok) {
      showMessage(extraction.error, 'error');
      return;
    }

    const article = extraction.article;
    const source = sourceFromPage(page.url, page.title);
    source.title = article.title || source.title;
    source.site = article.site || source.site;
    source.author = article.author;
    source.published_at = article.published_at;
    source.excerpt = article.excerpt;

    const rawPayload = buildArticlePayload(
      source,
      {
        markdown: article.markdown,
        html: article.html,
        text: article.text,
        cover: article.cover,
        inlineImages: article.inlineImages,
      },
      currentCaptureOptions(),
    );

    let finalPayload = rawPayload;
    if (rawPayload.images.length > 0) {
      showMessage(`正在浏览器内本地化 ${rawPayload.images.length} 张配图…`, 'info', 0);
      const enriched = await enrichPayloadWithImageBytes(rawPayload, page.url, (done, total) => {
        showMessage(`正在本地化配图 ${done}/${total}…`, 'info', 0);
      });
      finalPayload = enriched.payload;
    }
    await doCapture(finalPayload, '已保存文章');
  } catch (error) {
    showMessage(`保存文章失败：${errorText(error)}`, 'error');
  } finally {
    setBusy(false);
  }
}

function handleToggleAll(): void {
  const shown = state.images.slice(0, MAX_SHOWN);
  const allSelected = shown.length > 0 && shown.every((img) => state.selected.has(img.url));
  if (allSelected) {
    state.selected.clear();
  } else {
    for (const img of shown) state.selected.add(img.url);
  }
  renderGrid();
}

function bindEvents(): void {
  els.pairBtn.addEventListener('click', () => void handlePair());
  els.pairCode.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') void handlePair();
  });
  els.unpairBtn.addEventListener('click', () => void handleUnpair());
  els.flushOfflineBtn.addEventListener('click', () => void handleFlushOffline());
  els.rescanBtn.addEventListener('click', () => void scanImages());
  els.toggleAllBtn.addEventListener('click', handleToggleAll);
  els.saveImagesBtn.addEventListener('click', () => void handleSaveImages());
  els.saveArticleBtn.addEventListener('click', () => void handleSaveArticle());
}

async function init(): Promise<void> {
  bindEvents();
  state.tab = await getActiveTab();
  state.pageUrl = state.tab?.url ?? '';
  state.token = await loadToken();

  if (!capturable()) {
    setStatus('当前页面不支持捕获（仅支持 http/https 网页）。');
    setBadge('不可用', 'muted');
    showEmptyGrid('当前页面不支持捕获（仅支持 http/https 网页）。');
    updateControls();
  }

  await refreshBridgeState();

  const last = await loadLastResult();
  if (last && Date.now() - last.at < 24 * 60 * 60 * 1000) {
    showMessage(`${last.ok ? '✓' : '✗'} 上次捕获：${last.message}`, last.ok ? 'success' : 'error', 12000);
  }

  if (capturable()) {
    void scanImages();
  }
}

void init();
