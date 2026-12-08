/**
 * 弹窗「视频」面板：查找页面视频（嗅探 + 扫描）、勾选保存、显示任务进度、复制诊断日志。
 * 实际下载/上传在 offscreen 文档里执行，弹窗关闭不影响。
 */
import type { CaptureOptions } from '../lib/payload';
import {
  chromeLocalDiagStore,
  createDiagLogger,
  formatDiagLog,
  loadDiagLog,
  relaySink,
  storeSink,
} from '../lib/diagLog';
import { errorText, formatBytes, formatDuration, type VideoCandidate } from '../lib/video';
import { chromeScanFrames, discoverVideos } from '../lib/videoDiscover';
import {
  jobProgressText,
  parseJobStates,
  VIDEO_JOBS_KEY,
  VIDEO_MSG,
  type VideoJobState,
  type VideoSaveRequest,
  type VideoSaveResponse,
} from '../lib/videoJob';
import { loadSniffedVideos } from '../lib/videoSniff';
import { isCapturablePage } from '../lib/tabExtract';
import { variantLabel, X_UNAVAILABLE_REASON } from '../lib/xVideo';

/** busy = 进行中（带进度条，不自动消失）；其余为一次性提示 */
export type VideoMessageKind = 'busy' | 'info' | 'success' | 'error';

export interface VideoPanelDeps {
  getTab(): chrome.tabs.Tab | null;
  getOptions(): CaptureOptions;
  showMessage(text: string, kind: VideoMessageKind, autoHideMs: number): void;
  /** 弹窗是否处于「保存选中部分」模式：是则只列选区内的视频 */
  isSelectionMode(): boolean;
}

/** 只显示最近半小时内的任务 */
const JOB_VISIBLE_MS = 30 * 60 * 1000;
const MAX_JOBS_SHOWN = 5;

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`missing element #${id}`);
  return node as T;
}

function shortName(url: string): string {
  try {
    const u = new URL(url);
    const file = u.pathname.split('/').filter(Boolean).pop() || '';
    return `${u.hostname}/${decodeURIComponent(file)}`;
  } catch {
    return url;
  }
}

export function initVideoPanel(deps: VideoPanelDeps): { scan(): Promise<void> } {
  const els = {
    count: el<HTMLSpanElement>('video-count'),
    pill: el<HTMLSpanElement>('video-pill'),
    list: el<HTMLDivElement>('video-list'),
    rescanBtn: el<HTMLButtonElement>('video-rescan-btn'),
    copyDiagBtn: el<HTMLButtonElement>('copy-diag-btn'),
    saveBtn: el<HTMLButtonElement>('save-videos-btn'),
    jobs: el<HTMLDivElement>('video-jobs'),
  };
  const logger = createDiagLogger(relaySink(storeSink(chromeLocalDiagStore())));
  let candidates: VideoCandidate[] = [];
  let blobCount = 0;
  let xUnavailable = 0;
  const selected = new Set<string>();
  /** 候选地址 → 用户选的清晰度地址；没选过就用候选自己的地址（最高档） */
  const chosenVariant = new Map<string, string>();
  let scanning = false;
  let saving = false;
  /** 最近一次扫描是否只看选区（决定空列表的提示） */
  let scannedSelection = false;
  /** 每次扫描递增；模式切换会在旧扫描未结束时发起新扫描，只采用最后一次的结果 */
  let scanGeneration = 0;

  const updateControls = (): void => {
    const tab = deps.getTab();
    const canCapture = Boolean(tab?.id && isCapturablePage(tab.url));
    els.rescanBtn.disabled = scanning || !canCapture;
    els.saveBtn.disabled = saving || selected.size === 0;
    els.saveBtn.textContent = selected.size > 0 ? `保存所选视频（${selected.size}）` : '保存所选视频';
    const saveable = candidates.filter((c) => c.status === 'ok').length;
    if (scanning) els.count.textContent = '正在查找页面视频…';
    else if (candidates.length > 0) els.count.textContent = `${saveable}/${candidates.length} 可保存`;
    else els.count.textContent = '没有发现视频';
    els.pill.textContent = String(saveable);
    els.pill.classList.toggle('hidden', saveable === 0);
  };

  const showEmpty = (text: string): void => {
    const p = document.createElement('p');
    p.className = 'empty';
    p.textContent = text;
    els.list.replaceChildren(p);
  };

  const renderItem = (video: VideoCandidate): HTMLElement => {
    const supported = video.status === 'ok';
    const item = document.createElement('label');
    item.className = 'video-item';
    item.classList.toggle('unsupported', !supported);
    item.title = video.url;

    const checkbox = document.createElement('input');
    checkbox.type = 'checkbox';
    checkbox.disabled = !supported;
    checkbox.checked = supported && selected.has(video.url);
    item.classList.toggle('selected', checkbox.checked);
    checkbox.addEventListener('change', () => {
      if (checkbox.checked) selected.add(video.url);
      else selected.delete(video.url);
      item.classList.toggle('selected', checkbox.checked);
      updateControls();
    });

    let thumb: HTMLElement;
    if (video.poster) {
      const img = document.createElement('img');
      img.className = 'video-thumb';
      img.alt = '';
      img.src = video.poster;
      img.addEventListener('error', () => (img.style.visibility = 'hidden'));
      thumb = img;
    } else {
      thumb = document.createElement('div');
      thumb.className = 'video-thumb placeholder';
      thumb.textContent = '▶';
    }

    const info = document.createElement('div');
    info.className = 'video-info';
    const name = document.createElement('span');
    name.className = 'video-name';
    name.textContent = video.title || shortName(video.url);
    const meta = document.createElement('span');
    meta.className = 'video-meta';
    const bits = [
      formatDuration(video.duration),
      video.width > 0 && video.height > 0 ? `${video.width}×${video.height}` : '',
      video.sources.includes('scan') ? '' : '网络嗅探',
    ].filter(Boolean);
    meta.textContent = bits.join(' · ') || '时长/分辨率未知';
    if (!supported) {
      const warn = document.createElement('span');
      warn.className = 'warn';
      warn.textContent = ' · HLS 流暂不支持保存';
      meta.append(warn);
    }
    info.append(name, meta);
    const variants = video.variants ?? [];
    if (variants.length > 0) {
      const quality = document.createElement('select');
      quality.className = 'video-quality';
      quality.title = '清晰度';
      for (const variant of variants) {
        const option = document.createElement('option');
        option.value = variant.url;
        option.textContent = variantLabel(variant, video.duration, formatBytes);
        quality.append(option);
      }
      quality.value = chosenVariant.get(video.url) ?? video.url;
      quality.disabled = variants.length === 1;
      quality.addEventListener('change', () => chosenVariant.set(video.url, quality.value));
      info.append(quality);
    }

    item.append(checkbox, thumb, info);
    return item;
  };

  const emptyText = (): string => {
    const nothingInSelection = scannedSelection && xUnavailable === 0 && blobCount === 0;
    if (nothingInSelection) return '选区内没有发现视频。可点「整页」查看整页的视频。';
    if (xUnavailable > 0) return `发现 ${xUnavailable} 个 X 视频，但无法获取下载地址（${X_UNAVAILABLE_REASON}）。`;
    if (blobCount > 0) return `只发现 ${blobCount} 个 blob: 流视频（MSE），暂不支持保存。可先播放视频再点「重扫」。`;
    return '没有发现视频地址。可先播放视频再点「重扫」。';
  };

  const renderList = (): void => {
    if (candidates.length === 0) {
      showEmpty(emptyText());
      updateControls();
      return;
    }
    const fragment = document.createDocumentFragment();
    for (const video of candidates) fragment.append(renderItem(video));
    if (xUnavailable > 0) {
      const note = document.createElement('p');
      note.className = 'empty';
      note.textContent = `另有 ${xUnavailable} 个 X 视频无法获取下载地址（${X_UNAVAILABLE_REASON}）。`;
      fragment.append(note);
    }
    if (blobCount > 0) {
      const note = document.createElement('p');
      note.className = 'empty';
      note.textContent = `另有 ${blobCount} 个 blob: 流视频（MSE）无法直接保存。`;
      fragment.append(note);
    }
    els.list.replaceChildren(fragment);
    updateControls();
  };

  const scan = async (): Promise<void> => {
    const tab = deps.getTab();
    if (!tab?.id || !isCapturablePage(tab.url)) {
      showEmpty('当前页面不支持查找视频（仅支持 http/https 网页）。');
      updateControls();
      return;
    }
    const generation = ++scanGeneration;
    const selectionOnly = deps.isSelectionMode();
    scanning = true;
    updateControls();
    showEmpty('正在查找页面视频…');
    try {
      const result = await discoverVideos(tab.id, tab.url || '', {
        // 选区模式只列页面上找得到位置的视频：纯嗅探到的地址不知道是否在选区里
        loadSniffed: selectionOnly ? async () => [] : loadSniffedVideos,
        scanFrames: (tabId) => chromeScanFrames(tabId, { selectionOnly }),
        logger,
      });
      if (generation !== scanGeneration) return;
      scannedSelection = selectionOnly;
      candidates = result.candidates;
      blobCount = result.blobs.length;
      xUnavailable = result.xUnavailable ?? 0;
      selected.clear();
      chosenVariant.clear();
      const saveable = candidates.filter((c) => c.status === 'ok');
      // 可保存的视频默认全部勾选，不想要的由用户取消
      for (const video of saveable) selected.add(video.url);
      renderList();
    } finally {
      const isLatestScan = generation === scanGeneration;
      if (isLatestScan) {
        scanning = false;
        updateControls();
      }
    }
  };

  const save = async (): Promise<void> => {
    const tab = deps.getTab();
    const chosen = candidates.filter((c) => c.status === 'ok' && selected.has(c.url));
    if (!tab || chosen.length === 0) return;
    const options = deps.getOptions();
    const requests: VideoSaveRequest[] = chosen.map((c) => ({
      videoUrl: chosenVariant.get(c.url) ?? c.url,
      // 信息流里的视频记到它自己的推文上，而不是「主页」
      pageUrl: c.sourceUrl || tab.url || '',
      pageTitle: c.title || tab.title || '',
      ...options,
    }));
    saving = true;
    updateControls();
    deps.showMessage('正在连接 Fullfold…', 'busy', 0);
    try {
      const res = (await chrome.runtime.sendMessage({ type: VIDEO_MSG.save, requests })) as
        | VideoSaveResponse
        | undefined;
      if (!res) {
        deps.showMessage('后台无响应，请重试。', 'error', 9000);
        return;
      }
      if (!res.ok) {
        deps.showMessage(res.message, 'error', 12000);
        return;
      }
      deps.showMessage(
        `已开始后台下载 ${res.jobIds.length} 个视频，可关闭弹窗，完成后图标会提示。`,
        'success',
        9000,
      );
    } catch (error) {
      deps.showMessage(`保存视频失败：${errorText(error)}`, 'error', 9000);
    } finally {
      saving = false;
      updateControls();
    }
  };

  const renderJobs = (jobs: VideoJobState[]): void => {
    const now = Date.now();
    const visible = jobs.filter((job) => now - job.updatedAt < JOB_VISIBLE_MS).slice(-MAX_JOBS_SHOWN).reverse();
    els.jobs.classList.toggle('hidden', visible.length === 0);
    els.jobs.replaceChildren(
      ...visible.map((job) => {
        const row = document.createElement('div');
        row.className = `video-job ${job.phase}`;
        const title = job.pageTitle ? job.pageTitle.slice(0, 30) : shortName(job.videoUrl);
        const progress = jobProgressText(job);
        row.textContent = `${title}：${progress}`;
        row.title = job.videoUrl;
        return row;
      }),
    );
  };

  const loadJobs = async (): Promise<void> => {
    const data = await chrome.storage.session.get(VIDEO_JOBS_KEY);
    renderJobs(parseJobStates(data[VIDEO_JOBS_KEY]));
  };

  const copyDiagLog = async (): Promise<void> => {
    try {
      await logger.flushed();
      const entries = await loadDiagLog();
      if (entries.length === 0) {
        deps.showMessage('暂无诊断日志。', 'info', 5000);
        return;
      }
      await navigator.clipboard.writeText(formatDiagLog(entries));
      deps.showMessage(`已复制 ${entries.length} 条诊断日志。`, 'success', 5000);
    } catch (error) {
      deps.showMessage(`复制失败：${errorText(error)}`, 'error', 9000);
    }
  };

  els.rescanBtn.addEventListener('click', () => void scan());
  els.saveBtn.addEventListener('click', () => void save());
  els.copyDiagBtn.addEventListener('click', () => void copyDiagLog());
  chrome.storage.onChanged.addListener((changes, areaName) => {
    const jobsChanged = areaName === 'session' && VIDEO_JOBS_KEY in changes;
    if (!jobsChanged) return;
    renderJobs(parseJobStates(changes[VIDEO_JOBS_KEY].newValue));
  });
  void loadJobs();
  updateControls();

  return { scan };
}
