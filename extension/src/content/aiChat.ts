/**
 * AI 对话页内交互（ChatGPT / DeepSeek 及 9 站适配器通用）：
 * - 右上角「存对话」：一键整场保存；已存过则原地追加新轮次；
 * - 每条 AI 回答底部 Fullfold 线稿按钮：存这一轮（问+答）/ 仅存这条 AI 回答；
 * - 划选回答片段浮条：保存到 Fullfold（仅此片段）；
 * - 悬停 AI 生成图：收原图（含 Prompt）。
 *
 * 所有浮层都在独立 Shadow DOM 内，关闭开关或非对话页零残留。
 */
import { t, tf } from '../lib/i18n';
import {
  AI_CHAT_MASTER_KEY,
  AI_CHAT_SITE_IDS,
  aiChatEnabledFrom,
  aiChatSiteEnabledKey,
  detectAiChatSite,
  normalizeAiChatUrl,
  type AiChatSiteConfig,
} from '../lib/aiChat/sites';
import {
  assistantTurnsWithIndex,
  collectChatImages,
  extractChatArchive,
  isStreamingDocument,
  probeChatPage,
  sliceChatArchive,
} from '../lib/aiChat/extract';
import { resolveChatImageDataUrl } from '../lib/aiChat/images';
import type { ChatImageRef } from '../lib/aiChat/extract';
import type { ChatArchive, ChatProbe } from '../lib/aiChat/types';
import {
  MSG_AI_CHAT_CAPTURE,
  MSG_AI_CHAT_PROBE,
  MSG_AI_CHAT_SAVE,
  type ActionResult,
  type AiChatCaptureMessage,
  type AiChatProbeResponse,
  type AiChatSaveMessage,
} from '../lib/contentMessages';

const ROOT_ID = 'fullfold-ai-chat-root';
const SAVED_KEY_PREFIX = 'Fullfold.aiChat.saved.';
const BRAND_SVG =
  '<svg class="brand" viewBox="56 56 400 400" aria-hidden="true"><path d="M94 350V163C94 120 130 87 174 91L340 108Q358 109 370 125L410 182Q417 192 406 202C398 214 394 232 395 245C395 255 416 264 418 281V351C418 390 387 421 349 421H163C124 421 94 390 94 350Z"/><path class="crease" d="M97 369C110 338 158 326 196 311C269 283 346 237 406 202C398 214 394 232 395 245C395 255 410 261 416 273C342 285 260 295 196 311"/></svg>';
const ICON_SAVE =
  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M19 21l-7-5-7 5V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/></svg>';
const ICON_CHAT =
  '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/></svg>';

const PAGE_CSS = `
.ff-answer-btn{display:inline-flex;align-items:center;justify-content:center;width:26px;height:26px;margin-left:4px;border-radius:7px;border:0;background:transparent;color:inherit;cursor:pointer;vertical-align:middle;opacity:.62}
.ff-answer-btn:hover{background:#8888881f;opacity:1}
.ff-answer-btn svg{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round}
.ff-answer-btn svg .sheet{fill:none;stroke:currentColor;stroke-width:29.167;stroke-linejoin:round}
.ff-answer-btn svg .crease{fill:currentColor;stroke-width:24}
`;
const PAGE_STYLE_ID = 'fullfold-ai-chat-page-style';

const UI_CSS = `
:host{all:initial}
*{box-sizing:border-box}
.root{position:fixed;inset:0;pointer-events:none;z-index:2147483640;font:12px/1.45 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;color:var(--fg);--fg:#1d1d1f;--sub:#707078;--bg:#fff;--soft:#0000000d;--line:#00000018;--q:#f5f5f7;--card:#fff;--shadow:0 6px 24px #0000001f;--blue:#2f7cf6}
.root.dark{--fg:#f5f5f7;--sub:#a6a6ad;--bg:#1c1c1e;--soft:#ffffff1a;--line:#ffffff1f;--q:#202125;--card:#252528;--shadow:0 6px 24px #00000066;--blue:#409cff}
button{font:inherit;color:inherit;border:0;background:none;cursor:pointer;display:inline-flex;align-items:center;gap:6px;border-radius:8px;padding:5px 8px;white-space:nowrap;transition:background .16s,color .16s;pointer-events:auto}
button:hover{background:var(--soft)}
button:active{opacity:.7}
button:disabled{opacity:.55;cursor:default}
svg{width:15px;height:15px;flex:none;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round}
.brand .sheet{fill:none;stroke:currentColor;stroke-width:29.167;stroke-linejoin:round}
.brand .crease{fill:currentColor;stroke-width:24}
.cap{padding:6px 11px;border-radius:22px;border:1px solid var(--line);background:var(--card);box-shadow:0 1px 4px #0000000d;font-weight:500}
.top{position:fixed;top:62px;right:18px;display:flex;align-items:center;gap:6px;pointer-events:auto}
.top .count{color:var(--sub);font-size:11px;background:var(--card);border-radius:12px;padding:3px 8px;border:1px solid var(--line)}
.menu{position:fixed;pointer-events:auto;background:var(--card);border:1px solid var(--line);border-radius:11px;box-shadow:var(--shadow);padding:5px;min-width:210px;pointer-events:auto}
.menu button{width:100%;justify-content:flex-start;padding:7px 9px;font-size:12px}
.menu .hint{color:var(--sub);font-size:11px;padding:3px 9px}
.panel{position:fixed;pointer-events:auto;background:var(--card);border:1px solid var(--line);border-radius:12px;box-shadow:var(--shadow);padding:8px;width:290px;max-height:60vh;overflow:auto;pointer-events:auto}
.panel h4{margin:2px 4px 6px;font-size:12px;font-weight:600}
.panel .row{display:flex;align-items:flex-start;gap:7px;padding:6px 5px;border-radius:8px;cursor:pointer;font-size:12px}
.panel .row:hover{background:var(--soft)}
.panel .row input{margin:2px 0 0;accent-color:var(--blue)}
.panel .row span{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical}
.panel .row small{color:var(--sub);flex:none}
.panel .foot{display:flex;gap:6px;justify-content:flex-end;margin-top:6px;padding-top:6px;border-top:1px solid var(--line)}
.panel .foot .primary{background:var(--blue);color:#fff;border-radius:8px;padding:6px 12px}
.panel .foot .primary:hover{filter:brightness(1.06);background:var(--blue)}
.toast{position:fixed;bottom:24px;left:50%;transform:translateX(-50%);display:flex;align-items:center;gap:8px;background:var(--card);color:var(--fg);border:1px solid var(--line);border-radius:11px;box-shadow:var(--shadow);padding:8px 12px;max-width:min(520px,90vw);pointer-events:auto}
.toast .brand{width:16px;height:16px}
.toast .msg{flex:1;min-width:0}
.toast .act{color:var(--blue);font-weight:500}
.ff-answer-btn{display:inline-flex;align-items:center;justify-content:center;width:26px;height:26px;margin-left:4px;border-radius:7px;border:0;background:transparent;color:inherit;cursor:pointer;vertical-align:middle;opacity:.62}
.ff-answer-btn:hover{background:var(--soft);opacity:1}
.ff-answer-btn svg{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round}
.ff-answer-btn .sheet{fill:none;stroke:currentColor;stroke-width:29.167;stroke-linejoin:round}
.ff-answer-btn .crease{fill:currentColor;stroke-width:24}
.img-hover{display:inline-flex;align-items:center;gap:6px;background:var(--card);border:1px solid var(--line);border-radius:18px;box-shadow:var(--shadow);padding:6px 11px;font-size:12px;pointer-events:auto}
`;

interface UiState {
  site: AiChatSiteConfig;
  url: string;
  enabled: boolean;
  root: ShadowRoot;
  wrap: HTMLDivElement;
  savedRounds: number[];
  probe: ChatProbe | null;
  pendingStream?: { run: () => void; timer: number; watcher: number };
  markers: Element[];
}

let state: UiState | null = null;
let docListeners: Array<() => void> = [];

function esc(value: string): string {
  return value.replace(/[&<>"']/g, (ch) =>
    ch === '&' ? '&amp;' : ch === '<' ? '&lt;' : ch === '>' ? '&gt;' : ch === '"' ? '&quot;' : '&#39;',
  );
}

function savedStorageKey(site: AiChatSiteConfig): string {
  return `${SAVED_KEY_PREFIX}${site.id}`;
}

async function readSavedRounds(site: AiChatSiteConfig, url: string): Promise<number[]> {
  try {
    const key = savedStorageKey(site);
    const stored = await chrome.storage.local.get(key);
    const map = (stored as Record<string, unknown>)[key];
    if (!map || typeof map !== 'object') return [];
    const list = (map as Record<string, unknown>)[normalizeAiChatUrl(url)];
    return Array.isArray(list) ? list.filter((n): n is number => typeof n === 'number') : [];
  } catch {
    return [];
  }
}

async function writeSavedRounds(site: AiChatSiteConfig, url: string, rounds: number[]): Promise<void> {
  try {
    const key = savedStorageKey(site);
    const stored = await chrome.storage.local.get(key);
    const map =
      (stored as Record<string, unknown>)[key] && typeof (stored as Record<string, unknown>)[key] === 'object'
        ? { ...((stored as Record<string, unknown>)[key] as Record<string, number[]>) }
        : {};
    map[normalizeAiChatUrl(url)] = rounds;
    await chrome.storage.local.set({ [key]: map });
  } catch {
    // 存储失败不影响保存本身；下次探测时显示为未记录。
  }
}

function currentEnabled(site: AiChatSiteConfig): Promise<boolean> {
  try {
    return chrome.storage.local.get([AI_CHAT_MASTER_KEY, aiChatSiteEnabledKey(site.id)]).then((stored) =>
      aiChatEnabledFrom(stored as Record<string, unknown>, site.id),
    );
  } catch {
    return Promise.resolve(true);
  }
}

/* ------------------------------------------------------------------ */
/* 保存流程                                                             */
/* ------------------------------------------------------------------ */

async function resolveImagesForArchive(archive: ChatArchive): Promise<Record<string, string>> {
  const images = collectChatImages(archive);
  const data: Record<string, string> = {};
  await Promise.all(
    images.map(async (image) => {
      const resolved = await resolveChatImageDataUrl(image.url);
      if (resolved) data[image.url] = resolved.dataUrl;
    }),
  );
  return data;
}

async function sendChatCapture(message: AiChatCaptureMessage): Promise<ActionResult> {
  try {
    const result = (await chrome.runtime.sendMessage(message)) as ActionResult | undefined;
    return result ?? { ok: false, outcome: 'failed', message: t('后台没有响应，请重试') };
  } catch {
    return { ok: false, outcome: 'failed', message: t('后台没有响应，请重试') };
  }
}

function resultMessage(result: ActionResult, kind: 'whole' | 'round' | 'answer' | 'clip' | 'image', count: number): string {
  if (!result.ok) return result.detail || result.message || t('保存失败，请重试');
  if (result.outcome === 'queued') return t('连接中断，已先暂存到离线队列');
  if (kind === 'image') return t('已存入图像库并附带生成提示词');
  if (result.outcome === 'exists') return t('已是最新，没有新轮次需要追加');
  switch (kind) {
    case 'whole':
      return tf('已存整场对话（{0} 轮）至 Fullfold', count);
    case 'round':
      return tf('已存 {0} 轮问答至 Fullfold', count);
    case 'answer':
      return t('已存 AI 回答至 Fullfold');
    case 'clip':
      return t('片段与来源已保存');
    default:
      return t('已保存到 Fullfold');
  }
}

async function saveArchiveWith(
  archive: ChatArchive,
  kind: 'whole' | 'round' | 'answer' | 'clip' | 'image',
  options?: { tags?: string[]; folders?: string[]; note?: string },
): Promise<ActionResult> {
  if (!state) return { ok: false, outcome: 'failed', message: t('当前页面不支持 AI 对话归档') };
  const imageData = await resolveImagesForArchive(archive);
  const message: AiChatCaptureMessage = {
    type: MSG_AI_CHAT_CAPTURE,
    action: 'save',
    archive,
    imageData,
    ...(options ? { options } : {}),
    pageUrl: location.href,
    pageTitle: document.title,
  };
  const result = await sendChatCapture(message);
  if (result.ok && result.outcome !== 'failed' && result.outcome !== 'unknown') {
    const rounds = archive.rounds.map((r) => r.index);
    const merged = kind === 'whole' || archive.scope === 'selected'
      ? Array.from(new Set([...state.savedRounds, ...rounds])).sort((a, b) => a - b)
      : state.savedRounds;
    state.savedRounds = merged;
    await writeSavedRounds(state.site, location.href, merged);
    refreshTop();
  }
  return result;
}

async function saveSlice(
  input: Parameters<typeof sliceChatArchive>[1],
  kind: 'whole' | 'round' | 'answer' | 'clip',
  options?: { tags?: string[]; folders?: string[]; note?: string },
): Promise<ActionResult> {
  const url = location.href;
  const extracted = extractChatArchive(document, url);
  if (!extracted) return { ok: false, outcome: 'failed', message: t('没有识别到可保存的 AI 对话') };
  const sliced = sliceChatArchive(extracted.archive, input);
  if (sliced.rounds.length === 0) return { ok: false, outcome: 'failed', message: t('没有可保存的对话内容') };
  const result = await saveArchiveWith(sliced, kind, options);
  showToast(resultMessage(result, kind, sliced.rounds.length));
  return result;
}

async function saveSingleImage(image: ChatImageRef, options?: { tags?: string[]; folders?: string[]; note?: string }): Promise<ActionResult> {
  if (!state) return { ok: false, outcome: 'failed', message: t('当前页面不支持 AI 对话归档') };
  const extracted = extractChatArchive(document, location.href);
  if (!extracted) return { ok: false, outcome: 'failed', message: t('没有识别到可保存的 AI 对话') };
  let prompt = image.prompt;
  if (!prompt) {
    for (const round of extracted.archive.rounds) {
      const block = round.answer.find((b) => b.kind === 'image' && b.url === image.url);
      if (block?.prompt) {
        prompt = block.prompt;
        break;
      }
    }
  }
  const resolved = await resolveChatImageDataUrl(image.url);
  const message: AiChatCaptureMessage = {
    type: MSG_AI_CHAT_CAPTURE,
    action: 'image',
    archive: extracted.archive,
    image: { ...image, prompt },
    ...(resolved ? { imageData: { [image.url]: resolved.dataUrl } } : {}),
    ...(options ? { options } : {}),
    pageUrl: location.href,
    pageTitle: document.title,
  };
  const result = await sendChatCapture(message);
  showToast(resultMessage(result, 'image', 1));
  return result;
}

function streamingWait(forceLabel: string, run: () => void): void {
  if (!state) return;
  if (!isStreamingDocument(document)) {
    run();
    return;
  }
  if (state.pendingStream) {
    state.pendingStream.run = run;
    return;
  }
  const pending = {
    run,
    timer: 0,
    watcher: 0,
  };
  const finish = (): void => {
    window.clearInterval(pending.watcher);
    window.clearTimeout(pending.timer);
    state!.pendingStream = undefined;
    pending.run();
  };
  showToast(t('等待当前回答生成完成后自动保存'), forceLabel, () => {
    window.clearInterval(pending.watcher);
    window.clearTimeout(pending.timer);
    state!.pendingStream = undefined;
    pending.run();
  });
  pending.watcher = window.setInterval(() => {
    if (!isStreamingDocument(document)) finish();
  }, 600);
  // 最长等待 90 秒；超时按当前内容保存并如实提示。
  pending.timer = window.setTimeout(() => {
    finish();
  }, 90_000);
  state.pendingStream = pending;
}

/* ------------------------------------------------------------------ */
/* 浮层渲染                                                             */
/* ------------------------------------------------------------------ */

interface ToastAction {
  label: string;
  run: () => void;
}

function showToast(message: string, actionLabel = '', actionRun?: () => void, action?: ToastAction): void {
  if (!state) return;
  const existing = state.root.querySelector('.toast');
  existing?.remove();
  const toast = document.createElement('div');
  toast.className = 'toast';
  toast.setAttribute('role', 'status');
  toast.innerHTML = `${BRAND_SVG}<span class="msg">${esc(message)}</span>`;
  const label = actionLabel || action?.label || '';
  const run = actionRun ?? action?.run;
  if (label && run) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'act';
    btn.textContent = label;
    btn.addEventListener('click', () => {
      toast.remove();
      run();
    });
    toast.append(btn);
  }
  state.wrap.append(toast);
  const hideAfter = label ? 60_000 : 4600;
  window.setTimeout(() => toast.remove(), hideAfter);
}

function closeOverlays(except?: Element | null): void {
  if (!state) return;
  for (const node of Array.from(state.root.querySelectorAll('.menu, .panel'))) {
    if (node !== except) node.remove();
  }
}

function placeNear(panel: HTMLElement, anchor: Element, prefer: 'below' | 'above' = 'below'): void {
  const rect = anchor.getBoundingClientRect();
  const width = panel.offsetWidth || 220;
  const height = panel.offsetHeight || 120;
  const left = Math.max(8, Math.min(window.innerWidth - width - 8, rect.left));
  const top =
    prefer === 'below'
      ? rect.bottom + height + 10 < window.innerHeight
        ? rect.bottom + 6
        : Math.max(8, rect.top - height - 6)
      : Math.max(8, rect.top - height - 6);
  panel.style.left = `${left}px`;
  panel.style.top = `${top}px`;
}

function openAnswerMenu(anchor: Element, roundIndex: number): void {
  if (!state) return;
  closeOverlays();
  const menu = document.createElement('div');
  menu.className = 'menu';
  menu.setAttribute('role', 'menu');
  menu.innerHTML = `
    <button type="button" data-act="round">${ICON_CHAT}存这一轮（问 + 答）</button>
    <button type="button" data-act="answer">${ICON_CHAT}仅存这条 AI 回答</button>`;
  menu.addEventListener('click', (event) => {
    const button = (event.target as Element).closest('button[data-act]');
    if (!button) return;
    const act = button.getAttribute('data-act');
    closeOverlays();
    const run = (): void => {
      void saveSlice(
        act === 'round'
          ? { scope: 'round', roundIndex }
          : { scope: 'answer', roundIndex },
        act === 'round' ? 'round' : 'answer',
      );
    };
    streamingWait(t('立即保存'), run);
  });
  state.wrap.append(menu);
  placeNear(menu, anchor, 'below');
  (menu.querySelector('button') as HTMLElement | null)?.focus({ preventScroll: true });
}

function openWholeMenu(anchor: Element): void {
  if (!state) return;
  closeOverlays();
  const probe = probeChatPage(document, location.href) ?? state.probe;
  const total = probe?.rounds.length ?? 0;
  const imageCount = probe?.imageCount ?? 0;
  const menu = document.createElement('div');
  menu.className = 'menu';
  menu.setAttribute('role', 'menu');
  menu.innerHTML = `
    <button type="button" data-act="whole">${BRAND_SVG}${esc(`一键存整场对话（${total} 轮 · 含 ${imageCount} 张图片）`)}</button>
    <button type="button" data-act="pick">${ICON_CHAT}勾选部分轮次保存…</button>`;
  menu.addEventListener('click', (event) => {
    const button = (event.target as Element).closest('button[data-act]');
    if (!button) return;
    const act = button.getAttribute('data-act');
    closeOverlays();
    if (act === 'pick') {
      openRoundPicker(anchor);
      return;
    }
    streamingWait(t('立即保存'), () => {
      void saveSlice({ scope: 'whole' }, 'whole');
    });
  });
  state.wrap.append(menu);
  placeNear(menu, anchor, 'below');
  (menu.querySelector('button') as HTMLElement | null)?.focus({ preventScroll: true });
}

function openRoundPicker(anchor: Element): void {
  if (!state) return;
  closeOverlays();
  const probe = probeChatPage(document, location.href) ?? state.probe;
  if (!probe || probe.rounds.length === 0) {
    showToast(t('没有识别到可保存的 AI 对话'));
    return;
  }
  const selected = new Set<number>(probe.rounds.map((r) => r.index));
  const panel = document.createElement('div');
  panel.className = 'panel';
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-label', '选择要保存的对话轮次');
  const render = (): void => {
    panel.innerHTML = `
      <h4>${esc(`${probe.siteLabel} · 勾选要保存的轮次`)}</h4>
      ${probe.rounds
        .map(
          (round) => `<label class="row"><input type="checkbox" data-round="${round.index}" ${selected.has(round.index) ? 'checked' : ''}><span>${esc(round.question || `第 ${round.index + 1} 轮回答`)}</span><small>${[
            round.hasImage ? '图' : '',
            round.hasCode ? '代码' : '',
            round.hasTable ? '表格' : '',
          ]
            .filter(Boolean)
            .join(' ')}</small></label>`,
        )
        .join('')}
      <div class="foot"><button type="button" data-act="cancel">取消</button><button type="button" class="primary" data-act="save">保存所选${selected.size ? `（${selected.size}）` : ''}</button></div>`;
  };
  render();
  panel.addEventListener('change', (event) => {
    const input = event.target as HTMLInputElement;
    if (input.dataset.round === undefined) return;
    const index = Number(input.dataset.round);
    if (input.checked) selected.add(index);
    else selected.delete(index);
    render();
  });
  panel.addEventListener('click', (event) => {
    const button = (event.target as Element).closest('button[data-act]');
    if (!button) return;
    const act = button.getAttribute('data-act');
    if (act === 'cancel') {
      panel.remove();
      return;
    }
    if (selected.size === 0) {
      showToast(t('请至少勾选一轮'));
      return;
    }
    const rounds = Array.from(selected).sort((a, b) => a - b);
    panel.remove();
    streamingWait(t('立即保存'), () => {
      void saveSlice({ scope: 'selected', rounds }, 'round');
    });
  });
  state.wrap.append(panel);
  placeNear(panel, anchor, 'below');
}

function refreshTop(): void {
  if (!state) return;
  const probe = probeChatPage(document, location.href) ?? state.probe;
  state.probe = probe;
  const total = probe?.rounds.length ?? 0;
  const saved = state.savedRounds;
  const hasNew = saved.length > 0 && probe?.rounds.some((r) => !saved.includes(r.index));
  const label = saved.length > 0 ? (hasNew ? `追加新轮次` : `已存 ${saved.length} 轮`) : '存对话';
  let top = state.root.querySelector<HTMLElement>('.top');
  if (!top) {
    top = document.createElement('div');
    top.className = 'top';
    top.innerHTML = `<span class="count"></span><button type="button" class="cap" data-act="whole">${ICON_SAVE}<span class="label"></span></button>`;
    state.wrap.append(top);
    top.querySelector('button')!.addEventListener('click', () => {
      const current = state;
      if (!current) return;
      const currentProbe = probeChatPage(document, location.href) ?? current.probe;
      // 有未保存的新轮次：与定稿原型一致，点一下直接原地续存。
      if (current.savedRounds.length > 0 && currentProbe?.rounds.some((r) => !current.savedRounds.includes(r.index))) {
        streamingWait(t('立即保存'), () => {
          void saveSlice({ scope: 'whole' }, 'whole');
        });
        return;
      }
      openWholeMenu(top!);
    });
  }
  const count = top.querySelector<HTMLElement>('.count');
  const labelEl = top.querySelector<HTMLElement>('.label');
  if (count) count.textContent = total > 0 ? `${total} 轮` : '';
  if (labelEl) labelEl.textContent = label;
}

function installAnswerButtons(): void {
  if (!state) return;
  state.root.querySelectorAll('.ff-answer-btn').forEach((btn) => btn.remove());
  const turns = assistantTurnsWithIndex(document, location.href);
  turns.forEach(({ el, roundIndex }, order) => {
    if (el.querySelector('.ff-answer-btn')) return;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'ff-answer-btn';
    button.title = '保存到 Fullfold';
    button.setAttribute('aria-label', '保存到 Fullfold');
    button.innerHTML = BRAND_SVG;
    button.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      openAnswerMenu(button, roundIndex);
    });
    // 优先挂到回答底部操作栏；找不到时追加在回答容器末尾（流式布局仍可见）。
    const bar =
      el.querySelector('[class*="action-bar"], [class*="actions"], [data-testid*="action"]') ??
      el.querySelector('footer');
    if (bar) {
      (bar as HTMLElement).style.display ||= 'flex';
      bar.appendChild(button);
    } else {
      el.appendChild(button);
    }
    state!.markers.push(button);
    void order;
  });
}

let selectionBar: HTMLDivElement | null = null;
let hoverBar: HTMLDivElement | null = null;
let hoverTimer = 0;

function clearSelectionBar(): void {
  selectionBar?.remove();
  selectionBar = null;
}

function clearHoverBar(): void {
  hoverBar?.remove();
  hoverBar = null;
}

function showSelectionBar(range: Range, roundIndex: number, clip: string): void {
  if (!state) return;
  clearSelectionBar();
  const bar = document.createElement('div');
  bar.className = 'menu';
  bar.setAttribute('role', 'toolbar');
  bar.innerHTML = `<button type="button">${BRAND_SVG}保存到 Fullfold（仅此片段）</button>`;
  bar.querySelector('button')!.addEventListener('mousedown', (event) => event.preventDefault());
  bar.querySelector('button')!.addEventListener('click', () => {
    const text = clip.trim();
    clearSelectionBar();
    if (!text) return;
    streamingWait(t('立即保存'), () => {
      void saveSlice({ scope: 'clip', clip: text, clipRoundIndex: roundIndex }, 'clip');
    });
  });
  state.wrap.append(bar);
  const rect = range.getBoundingClientRect();
  const width = bar.offsetWidth || 220;
  const left = Math.max(8, Math.min(window.innerWidth - width - 8, rect.left + rect.width / 2 - width / 2));
  const top = rect.top - (bar.offsetHeight || 36) - 8 > 8 ? rect.top - (bar.offsetHeight || 36) - 8 : rect.bottom + 8;
  bar.style.left = `${left}px`;
  bar.style.top = `${top}px`;
  selectionBar = bar;
}

function findSelectionRound(node: Node): number | null {
  if (!state) return null;
  const turns = assistantTurnsWithIndex(document, location.href);
  const element = node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement;
  if (!element) return null;
  for (const turn of turns) {
    if (turn.el.contains(element)) return turn.roundIndex;
  }
  return null;
}

function onSelectionMouseUp(event: MouseEvent): void {
  if (!state) return;
  const target = event.target as Element | null;
  if (target?.closest(`#${ROOT_ID}`)) return;
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
    clearSelectionBar();
    return;
  }
  const clip = selection.toString();
  if (!clip.trim()) {
    clearSelectionBar();
    return;
  }
  const range = selection.getRangeAt(0);
  const roundIndex = findSelectionRound(range.commonAncestorContainer);
  if (roundIndex === null) {
    clearSelectionBar();
    return;
  }
  showSelectionBar(range, roundIndex, clip);
}

function onMouseOver(event: MouseEvent): void {
  if (!state) return;
  const target = event.target as Element | null;
  if (!target || target.tagName.toLowerCase() !== 'img') {
    if (hoverBar && !(target?.closest?.('.img-hover'))) {
      window.clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => clearHoverBar(), 260);
    }
    return;
  }
  const img = target;
  if (img.closest(`#${ROOT_ID}`)) return;
  const roundIndex = findSelectionRound(img);
  if (roundIndex === null) return;
  window.clearTimeout(hoverTimer);
  clearHoverBar();
  const turn = assistantTurnsWithIndex(document, location.href).find((t) => t.roundIndex === roundIndex);
  if (!turn || !turn.el.contains(img)) return;
  const src = (img as HTMLImageElement).currentSrc || img.getAttribute('src') || '';
  if (!src) return;
  const prompt = img.getAttribute('data-prompt') ?? '';
  const bar = document.createElement('div');
  bar.className = 'img-hover';
  bar.innerHTML = `<button type="button">${BRAND_SVG}收原图（含 Prompt）</button>`;
  bar.addEventListener('mouseenter', () => window.clearTimeout(hoverTimer));
  bar.addEventListener('mouseleave', () => {
    hoverTimer = window.setTimeout(() => clearHoverBar(), 260);
  });
  bar.querySelector('button')!.addEventListener('click', () => {
    clearHoverBar();
    const image: ChatImageRef = { url: src, alt: img.getAttribute('alt') ?? '', prompt, width: 0, height: 0 };
    void saveSingleImage(image);
  });
  state.wrap.append(bar);
  const rect = img.getBoundingClientRect();
  const width = bar.offsetWidth || 160;
  bar.style.left = `${Math.max(8, Math.min(window.innerWidth - width - 8, rect.left + Math.max(0, rect.width - width - 8)))}px`;
  bar.style.top = `${Math.max(8, rect.top + 8)}px`;
  hoverBar = bar;
}

function composeProbeResponse(): AiChatProbeResponse {
  const probe = probeChatPage(document, location.href);
  if (!probe) return { ok: false, message: t('当前页面不是 AI 对话页') };
  return { ok: true, probe, savedRounds: state?.savedRounds ?? [] };
}

async function waitForStreamingIdle(maxMs = 20_000): Promise<boolean> {
  if (!isStreamingDocument(document)) return true;
  const started = Date.now();
  while (Date.now() - started < maxMs) {
    await new Promise((resolve) => window.setTimeout(resolve, 500));
    if (!isStreamingDocument(document)) return true;
  }
  return false;
}

async function handlePopupSave(msg: AiChatSaveMessage): Promise<ActionResult> {
  if (!state) return { ok: false, outcome: 'failed', message: t('当前页面不支持 AI 对话归档') };
  if (!(await waitForStreamingIdle())) {
    return {
      ok: false,
      outcome: 'failed',
      message: t('回答仍在生成中，请等待完成后重试，或点页内「立即保存」保存当前内容'),
    };
  }
  const extracted = extractChatArchive(document, location.href);
  if (!extracted) return { ok: false, outcome: 'failed', message: t('没有识别到可保存的 AI 对话') };
  const sliced = sliceChatArchive(extracted.archive, {
    scope: msg.action,
    rounds: msg.rounds,
    roundIndex: msg.roundIndex,
    clip: msg.clip,
    clipRoundIndex:
      msg.clipRoundIndex ??
      (msg.action === 'clip'
        ? (findSelectionRound(window.getSelection()?.anchorNode ?? document.body) ?? 0)
        : undefined),
  });
  if (sliced.rounds.length === 0) {
    return { ok: false, outcome: 'failed', message: t('没有可保存的对话内容') };
  }
  const kind = msg.action === 'whole' ? 'whole' : msg.action === 'answer' ? 'answer' : msg.action === 'clip' ? 'clip' : 'round';
  return saveArchiveWith(sliced, kind, msg.options);
}

export function handleAiChatMessage(
  message: unknown,
  _sender: unknown,
  sendResponse: (value: unknown) => void,
): boolean {
  if (typeof message !== 'object' || message === null) return false;
  const type = (message as { type?: string }).type;
  if (type === MSG_AI_CHAT_PROBE) {
    sendResponse(composeProbeResponse());
    return false;
  }
  if (type === MSG_AI_CHAT_SAVE) {
    void handlePopupSave(message as AiChatSaveMessage)
      .then((result) => sendResponse(result))
      .catch(() => sendResponse({ ok: false, outcome: 'failed', message: t('保存失败，请重试') }));
    return true;
  }
  return false;
}

/* ------------------------------------------------------------------ */
/* 安装 / 卸载 / 存储监听                                                */
/* ------------------------------------------------------------------ */

export function uninstallAiChat(): void {
  document.getElementById(PAGE_STYLE_ID)?.remove();
  for (const off of docListeners) {
    try {
      off();
    } catch {
      // 旧监听清理失败忽略。
    }
  }
  docListeners = [];
  if (state?.pendingStream) {
    window.clearInterval(state.pendingStream.watcher);
    window.clearTimeout(state.pendingStream.timer);
  }
  window.clearTimeout(hoverTimer);
  selectionBar = null;
  hoverBar = null;
  state?.markers.forEach((el) => el.remove());
  document.getElementById(ROOT_ID)?.remove();
  state = null;
}

function activeSite(): AiChatSiteConfig | null {
  try {
    return detectAiChatSite(location.href);
  } catch {
    return null;
  }
}

async function mountIfNeeded(): Promise<void> {
  const site = activeSite();
  if (!site) {
    uninstallAiChat();
    return;
  }
  const enabled = await currentEnabled(site);
  if (!enabled) {
    uninstallAiChat();
    return;
  }
  if (state) {
    if (state.site.id !== site.id || state.url !== normalizeAiChatUrl(location.href)) {
      uninstallAiChat();
    } else {
      state.probe = probeChatPage(document, location.href) ?? state.probe;
      refreshTop();
      return;
    }
  }
  const host = document.createElement('div');
  host.id = ROOT_ID;
  host.setAttribute('data-fullfold-ai-chat', 'true');
  const shadow = host.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = UI_CSS;
  const wrap = document.createElement('div');
  wrap.className = 'root';
  shadow.append(style, wrap);
  (document.documentElement || document.body).append(host);
  const savedRounds = await readSavedRounds(site, location.href);
  if (!document.getElementById(PAGE_STYLE_ID)) {
    const pageStyle = document.createElement('style');
    pageStyle.id = PAGE_STYLE_ID;
    pageStyle.textContent = PAGE_CSS;
    (document.head || document.documentElement).append(pageStyle);
  }
  state = {
    site,
    url: normalizeAiChatUrl(location.href),
    enabled,
    root: shadow,
    wrap,
    savedRounds,
    probe: probeChatPage(document, location.href),
    markers: [],
  };
  refreshTop();
  installAnswerButtons();

  const onMouseUp = (event: MouseEvent): void => onSelectionMouseUp(event);
  const onMouseDown = (event: MouseEvent): void => {
    const target = event.target as Element | null;
    if (target?.closest?.(`#${ROOT_ID}`)) return;
    clearSelectionBar();
    clearHoverBar();
  };
  const onKeyDown = (event: KeyboardEvent): void => {
    if (event.key === 'Escape') {
      clearSelectionBar();
      clearHoverBar();
      closeOverlays();
    }
  };
  const onScroll = (): void => {
    clearSelectionBar();
    clearHoverBar();
    closeOverlays();
  };
  const onOver = (event: MouseEvent): void => onMouseOver(event);
  document.addEventListener('mouseup', onMouseUp, true);
  document.addEventListener('mousedown', onMouseDown, true);
  document.addEventListener('keydown', onKeyDown, true);
  document.addEventListener('mouseover', onOver, true);
  window.addEventListener('scroll', onScroll, true);
  docListeners.push(
    () => document.removeEventListener('mouseup', onMouseUp, true),
    () => document.removeEventListener('mousedown', onMouseDown, true),
    () => document.removeEventListener('keydown', onKeyDown, true),
    () => document.removeEventListener('mouseover', onOver, true),
    () => window.removeEventListener('scroll', onScroll, true),
  );
  // 流式生成结束后自动补挂新回答的按钮与轮次计数：仅尾部新增节点触发，并合并 260ms 内的突变，
  // 避免流式期间每次 token 变动都对整场对话重抽取。
  let refreshTimer = 0;
  const scheduleRefresh = (): void => {
    if (refreshTimer) return;
    refreshTimer = window.setTimeout(() => {
      refreshTimer = 0;
      if (!state || state.root.querySelector('.menu, .panel')) return;
      installAnswerButtons();
      refreshTop();
    }, 260);
  };
  const observer = new MutationObserver((records) => {
    if (!state) return;
    const hasAdded = records.some(
      (record) => record.type === 'childList' && record.addedNodes.length > 0,
    );
    if (!hasAdded) return;
    scheduleRefresh();
  });
  observer.observe(document.body, { childList: true, subtree: true });
  docListeners.push(() => {
    observer.disconnect();
    if (refreshTimer) window.clearTimeout(refreshTimer);
  });
}

export function handleAiChatStorageChange(
  changes: Record<string, chrome.storage.StorageChange>,
  area: string,
): void {
  if (area !== 'local') return;
  if (changes[AI_CHAT_MASTER_KEY] || AI_CHAT_SITE_IDS.some((id) => changes[aiChatSiteEnabledKey(id)])) {
    void mountIfNeeded();
  }
}

let installed = false;
let storageListener: ((changes: Record<string, chrome.storage.StorageChange>, area: string) => void) | null = null;

export function installAiChat(options: { listenStorage?: boolean } = {}): void {
  if (installed) return;
  installed = true;
  storageListener = (changes, area) => {
    handleAiChatStorageChange(changes, area);
  };
  if (options.listenStorage !== false) {
    try {
      chrome.storage.onChanged?.addListener?.(storageListener);
    } catch {
      // 存储监听挂不上不影响当前页内入口。
    }
  }
  void mountIfNeeded();
}

export function teardownAiChat(options: { removeMessageListener?: boolean } = {}): void {
  if (!installed) return;
  installed = false;
  if (storageListener) {
    try {
      chrome.storage.onChanged?.removeListener?.(storageListener);
    } catch {
      // 忽略旧上下文移除失败。
    }
    storageListener = null;
  }
  void options;
  uninstallAiChat();
}

// 供单测/诊断读取当前页内状态（无副作用）。
export function currentAiChatState(): { site: string; savedRounds: number[] } | null {
  return state ? { site: state.site.id, savedRounds: [...state.savedRounds] } : null;
}
