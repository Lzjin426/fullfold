/**
 * 场景 4a：可视化挑图画廊（替代旧版「一键保存全部页面图片」）。
 *
 * - 在页面内弹出轻量 Shadow DOM 画廊，网格缩略图 + 分辨率角标；
 * - 默认「仅高清图（≥400px）」，自动过滤小图标与追踪像素；
 * - 每张图片默认不勾选，支持逐张多选、全选与反选；只保存用户明确勾选的原图。
 * - 部分失败时保留已选图片模型，在原面板明确显示已保存 N / 未保存 M，
 *   仅把可唯一对上的失败项作为下一次重试的输入，已入库图片绝不重提。
 */
import { t, tf } from '../lib/i18n';
import type { CollectedPageImage } from '../lib/collect';
import {
  filterGalleryImages,
  GALLERY_HD_MIN_EDGE,
  invertGallerySelection,
  selectAllGalleryVisible,
  selectedGalleryImages,
  toggleGallerySelection,
} from '../lib/gallery';
import { partialSaveDetail } from '../lib/partialSave';
import { MSG_GALLERY_SAVE, type ActionResult, type OpenGalleryMessage } from '../lib/contentMessages';
import { createBrandIcon, ensureShadowRoot, removeEmptyShadowUi, showToast } from './ui';

export type GalleryPayload = Omit<OpenGalleryMessage, 'type'>;

type GalleryResultState =
  | {
      kind: 'partial';
      savedCount: number;
      unsavedCount: number;
      retryable: boolean;
      retryImages: CollectedPageImage[];
      reason: string;
    }
  | {
      kind: 'unknown';
      savedCount: number;
      detail: string;
    };

let activeClose: (() => void) | null = null;

export function closeActiveGallery(): void {
  activeClose?.();
}

function validRetryImages(raw: unknown): CollectedPageImage[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (item): item is CollectedPageImage =>
      typeof item === 'object' &&
      item !== null &&
      typeof (item as { url?: unknown }).url === 'string' &&
      (item as { url: string }).url.trim().length > 0,
  );
}

function countValue(raw: unknown): number | null {
  return typeof raw === 'number' && Number.isFinite(raw) && raw >= 0
    ? Math.floor(raw)
    : null;
}

export function openGallery(payload: GalleryPayload): { ok: boolean } {
  closeActiveGallery();
  const { container } = ensureShadowRoot();

  const backdrop = document.createElement('div');
  backdrop.className = 'ff-gallery-backdrop';
  const panel = document.createElement('section');
  panel.className = 'ff-gallery';
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-modal', 'true');
  panel.setAttribute('aria-label', t('挑选本页原图'));

  const head = document.createElement('header');
  head.className = 'ff-gallery-head';
  const titleWrap = document.createElement('div');
  titleWrap.className = 'ff-gallery-title-wrap';
  titleWrap.append(createBrandIcon(26));
  const titleText = document.createElement('div');
  const title = document.createElement('div');
  title.className = 'ff-gallery-title';
  title.textContent = t('勾选想要保存的原图');
  const sub = document.createElement('div');
  sub.className = 'ff-gallery-sub';
  sub.textContent = tf('页面共 {0} 张，已自动过滤小图标与追踪像素', payload.images.length);
  titleText.append(title, sub);
  titleWrap.append(titleText);

  const filters = document.createElement('div');
  filters.className = 'ff-gallery-filters';
  const seg = document.createElement('div');
  seg.className = 'ff-seg';
  const hdBtn = document.createElement('button');
  hdBtn.type = 'button';
  hdBtn.dataset.min = String(GALLERY_HD_MIN_EDGE);
  hdBtn.textContent = tf('仅高清图（≥{0}px）', GALLERY_HD_MIN_EDGE);
  const allBtn = document.createElement('button');
  allBtn.type = 'button';
  allBtn.dataset.min = '0';
  allBtn.textContent = t('全部图片');
  seg.append(hdBtn, allBtn);
  const selectAllBtn = document.createElement('button');
  selectAllBtn.type = 'button';
  selectAllBtn.className = 'ff-btn-sec';
  selectAllBtn.dataset.role = 'select-all';
  selectAllBtn.textContent = t('全选');
  const invertBtn = document.createElement('button');
  invertBtn.type = 'button';
  invertBtn.className = 'ff-btn-sec';
  invertBtn.dataset.role = 'invert';
  invertBtn.textContent = t('反选');
  filters.append(seg, selectAllBtn, invertBtn);
  head.append(titleWrap, filters);

  const body = document.createElement('div');
  body.className = 'ff-gallery-body';
  const grid = document.createElement('div');
  grid.className = 'ff-gallery-grid';
  body.append(grid);

  const resultBox = document.createElement('div');
  resultBox.className = 'ff-gallery-result';
  resultBox.hidden = true;
  resultBox.setAttribute('role', 'status');
  resultBox.setAttribute('aria-live', 'polite');
  const resultTitle = document.createElement('div');
  resultTitle.className = 'ff-gallery-result-title';
  const resultDesc = document.createElement('div');
  resultDesc.className = 'ff-gallery-result-desc';
  resultBox.append(resultTitle, resultDesc);

  const foot = document.createElement('footer');
  foot.className = 'ff-gallery-foot';
  const countEl = document.createElement('span');
  countEl.className = 'ff-gallery-count';
  const actions = document.createElement('div');
  actions.className = 'ff-gallery-actions';
  const statusEl = document.createElement('span');
  statusEl.className = 'ff-gallery-status';
  const cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.className = 'ff-btn-sec';
  cancelBtn.textContent = t('取消');
  const saveBtn = document.createElement('button');
  saveBtn.type = 'button';
  saveBtn.className = 'ff-btn-ink';
  saveBtn.dataset.role = 'save';
  actions.append(statusEl, cancelBtn, saveBtn);
  foot.append(countEl, actions);

  panel.append(head, body, resultBox, foot);
  backdrop.append(panel);
  container.append(backdrop);

  let minEdge = GALLERY_HD_MIN_EDGE;
  let selected = new Set<string>();
  let saving = false;
  let resultState: GalleryResultState | null = null;
  let visible: CollectedPageImage[] = [];
  let disposed = false;
  let requestSeq = 0;

  const locked = (): boolean => saving || resultState !== null || disposed;

  const renderResultBox = (): void => {
    if (!resultState) {
      resultBox.hidden = true;
      return;
    }
    resultBox.hidden = false;
    if (resultState.kind === 'partial') {
      resultTitle.textContent = t('图片保存结果');
      resultDesc.textContent = partialSaveDetail(
        resultState.savedCount,
        resultState.unsavedCount,
        resultState.reason,
        resultState.retryable,
      );
    } else {
      resultTitle.textContent = t('保存结果未确认');
      resultDesc.textContent = resultState.detail;
    }
  };

  const updateFooter = (): void => {
    if (resultState) {
      const retryCount =
        resultState.kind === 'partial' && resultState.retryable
          ? resultState.retryImages.length
          : 0;
      countEl.textContent =
        resultState.kind === 'partial'
          ? tf('已保存 {0} 张，未保存 {1} 张', resultState.savedCount, resultState.unsavedCount)
          : t('保存结果未确认');
      cancelBtn.textContent = t('稍后');
      cancelBtn.disabled = saving;
      saveBtn.hidden = retryCount === 0;
      saveBtn.disabled = saving || retryCount === 0;
      saveBtn.textContent = saving
        ? tf('正在重试 {0} 张…', retryCount)
        : tf('重试 {0} 张', retryCount);
      selectAllBtn.disabled = true;
      invertBtn.disabled = true;
      hdBtn.disabled = true;
      allBtn.disabled = true;
      return;
    }
    cancelBtn.textContent = t('取消');
    cancelBtn.disabled = false;
    saveBtn.hidden = false;
    const visibleSelected = visible.filter((image) => selected.has(image.url)).length;
    countEl.textContent = tf('已选 {0} 张原图', visibleSelected);
    saveBtn.textContent = saving
      ? tf('正在保存选中的 {0} 张原图…', visibleSelected)
      : tf('保存选中的 {0} 张原图', visibleSelected);
    saveBtn.disabled = saving || visibleSelected === 0;
    selectAllBtn.disabled = saving || visible.length === 0;
    invertBtn.disabled = saving || visible.length === 0;
    hdBtn.disabled = saving;
    allBtn.disabled = saving;
  };

  const updateSeg = (): void => {
    hdBtn.classList.toggle('active', minEdge === GALLERY_HD_MIN_EDGE);
    allBtn.classList.toggle('active', minEdge === 0);
  };

  const buildItem = (image: CollectedPageImage): HTMLButtonElement => {
    const item = document.createElement('button');
    item.type = 'button';
    item.className = `ff-pk-item${selected.has(image.url) ? ' selected' : ''}`;
    item.dataset.url = image.url;
    item.title = [image.alt || image.caption || '', image.url].filter(Boolean).join('\n');
    item.dataset.emptyLabel = t('无预览');
    item.setAttribute('aria-pressed', String(selected.has(image.url)));
    const thumb = document.createElement('img');
    thumb.loading = 'lazy';
    thumb.alt = image.alt || '';
    thumb.src = image.previewUrl || image.url;
    thumb.draggable = false;
    const check = document.createElement('span');
    check.className = 'ff-pk-check';
    check.textContent = selected.has(image.url) ? '✓' : '';
    const res = document.createElement('span');
    res.className = 'ff-pk-res';
    const resText = (w: number, h: number): string =>
      w > 0 && h > 0 ? `${w}×${h}` : t('尺寸未知');
    res.textContent = resText(image.width, image.height);
    thumb.addEventListener('error', () => item.classList.add('failed'));
    thumb.addEventListener('load', () => {
      if ((image.width || 0) <= 0 || (image.height || 0) <= 0) {
        res.textContent = resText(thumb.naturalWidth, thumb.naturalHeight);
      }
    });
    item.append(thumb, check, res);
    item.addEventListener('click', () => {
      if (locked()) return;
      selected = toggleGallerySelection(selected, image.url);
      const on = selected.has(image.url);
      item.classList.toggle('selected', on);
      item.setAttribute('aria-pressed', String(on));
      check.textContent = on ? '✓' : '';
      updateFooter();
    });
    return item;
  };

  const renderGrid = (): void => {
    visible = filterGalleryImages(payload.images, minEdge);
    grid.replaceChildren();
    if (visible.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'ff-gallery-empty';
      empty.textContent =
        minEdge > 0
          ? t('没有找到符合尺寸的高清图片，可以切到「全部图片」再看看。')
          : t('这个页面没有找到可保存的图片。');
      grid.append(empty);
    } else {
      const fragment = document.createDocumentFragment();
      for (const image of visible) fragment.append(buildItem(image));
      grid.append(fragment);
    }
    updateSeg();
    updateFooter();
  };

  hdBtn.addEventListener('click', () => {
    if (locked()) return;
    minEdge = GALLERY_HD_MIN_EDGE;
    renderGrid();
  });
  allBtn.addEventListener('click', () => {
    if (locked()) return;
    minEdge = 0;
    renderGrid();
  });
  selectAllBtn.addEventListener('click', () => {
    if (locked()) return;
    selected = selectAllGalleryVisible(visible);
    for (const node of grid.querySelectorAll<HTMLButtonElement>('.ff-pk-item')) {
      const on = selected.has(node.dataset.url ?? '');
      node.classList.toggle('selected', on);
      node.setAttribute('aria-pressed', String(on));
      const check = node.querySelector('.ff-pk-check');
      if (check) check.textContent = on ? '✓' : '';
    }
    updateFooter();
  });
  invertBtn.addEventListener('click', () => {
    if (locked()) return;
    selected = invertGallerySelection(selected, visible);
    renderGrid();
  });

  const close = (): void => {
    disposed = true;
    requestSeq += 1;
    document.removeEventListener('keydown', onKeydown, true);
    backdrop.remove();
    removeEmptyShadowUi();
    if (activeClose === close) activeClose = null;
  };
  const onKeydown = (event: KeyboardEvent): void => {
    if (event.key === 'Escape' && !saving) {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  };
  document.addEventListener('keydown', onKeydown, true);
  cancelBtn.addEventListener('click', () => {
    if (!saving) close();
  });
  backdrop.addEventListener('click', (event) => {
    if (event.target === backdrop && !saving) close();
  });

  const applyResult = (
    result: ActionResult | undefined,
    ctx: { isRetry: boolean; baseSaved: number; sentImages: CollectedPageImage[] },
  ): void => {
    const sentCount = ctx.sentImages.length;
    const outcome = result?.outcome;
    if (outcome === 'partial' && result) {
      const rawSaved = countValue(result.savedCount);
      const rawUnsaved = countValue(result.unsavedCount);
      const retryImages = validRetryImages(result.retryImages);
      if (rawSaved !== null && rawUnsaved !== null) {
        const retryable =
          result.retryable === true &&
          retryImages.length > 0 &&
          retryImages.length === rawUnsaved;
        resultState = {
          kind: 'partial',
          savedCount: ctx.baseSaved + rawSaved,
          unsavedCount: rawUnsaved,
          retryable,
          retryImages: retryable ? retryImages : [],
          reason: typeof result.reason === 'string' ? result.reason : '',
        };
        statusEl.textContent = '';
        renderResultBox();
        updateFooter();
        return;
      }
    }
    if (result?.ok) {
      const degradedNote = result.degraded && result.note?.trim() ? result.note.trim() : '';
      if (outcome === 'queued') {
        const message = `${t('已暂存，打开 Fullfold 后自动存入')}${degradedNote ? ` ${degradedNote}` : ''}`;
        showToast(message);
        close();
        return;
      }
      const savedTotal = ctx.isRetry ? ctx.baseSaved + sentCount : sentCount;
      const message = degradedNote || tf('已将选中的 {0} 张原图存入 Fullfold', savedTotal);
      showToast(message);
      close();
      return;
    }
    const detail = result?.detail || result?.message || t('保存失败，请重试');
    if (outcome === 'unknown') {
      resultState = {
        kind: 'unknown',
        savedCount: ctx.baseSaved,
        detail,
      };
      statusEl.textContent = '';
      renderResultBox();
      updateFooter();
      return;
    }
    if (ctx.isRetry) {
      resultState = {
        kind: 'partial',
        savedCount: ctx.baseSaved,
        unsavedCount: sentCount,
        retryable: true,
        retryImages: ctx.sentImages,
        reason: detail,
      };
      statusEl.textContent = '';
      renderResultBox();
      updateFooter();
      return;
    }
    resultState = null;
    renderResultBox();
    statusEl.textContent = detail;
    showToast(detail, { error: true, durationMs: 3200 });
    updateFooter();
  };

  const submitSave = (
    imagesToSave: CollectedPageImage[],
    opts: { isRetry: boolean; baseSaved: number },
  ): void => {
    if (saving || disposed || imagesToSave.length === 0) return;
    const seq = ++requestSeq;
    saving = true;
    statusEl.textContent = '';
    if (!opts.isRetry) {
      resultState = null;
      renderResultBox();
    }
    updateFooter();
    const sentCount = imagesToSave.length;
    void chrome.runtime
      .sendMessage({
        type: MSG_GALLERY_SAVE,
        pageUrl: payload.pageUrl || location.href,
        pageTitle: payload.pageTitle || document.title,
        images: imagesToSave,
        ...(payload.excerpt ? { excerpt: payload.excerpt } : {}),
        options: payload.options,
      })
      .then((result: ActionResult | undefined) => {
        if (disposed || seq !== requestSeq) return;
        saving = false;
        applyResult(result, {
          isRetry: opts.isRetry,
          baseSaved: opts.baseSaved,
          sentImages: imagesToSave,
        });
      })
      .catch(() => {
        if (disposed || seq !== requestSeq) return;
        saving = false;
        if (opts.isRetry) {
          resultState = {
            kind: 'partial',
            savedCount: opts.baseSaved,
            unsavedCount: sentCount,
            retryable: true,
            retryImages: imagesToSave,
            reason: t('保存失败，请重试'),
          };
          statusEl.textContent = '';
          renderResultBox();
        } else {
          resultState = null;
          renderResultBox();
          statusEl.textContent = t('保存失败，请重试');
          showToast(t('保存失败，请重试'), { error: true, durationMs: 3200 });
        }
        updateFooter();
      });
  };

  saveBtn.addEventListener('click', () => {
    if (saving || disposed) return;
    if (resultState) {
      if (
        resultState.kind !== 'partial' ||
        !resultState.retryable ||
        resultState.retryImages.length === 0
      ) {
        return;
      }
      submitSave(resultState.retryImages, {
        isRetry: true,
        baseSaved: resultState.savedCount,
      });
      return;
    }
    const chosen = selectedGalleryImages(visible, selected);
    if (chosen.length === 0) return;
    submitSave(chosen, { isRetry: false, baseSaved: 0 });
  });

  renderGrid();
  activeClose = close;
  return { ok: true };
}
