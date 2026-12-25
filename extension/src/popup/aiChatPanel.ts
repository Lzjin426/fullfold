/**
 * 插件 Popup 的 AI 对话归档面板（345px 原型）：
 * 识别当前标签页的 AI 对话 → 整场（自动续存）/ 勾选指定轮次 / 仅选当前片段 →
 * 附带按站点开关（控制页内快捷按钮，不打扰）。提取与保存全部在 content/background 完成。
 */
import './aiChatPanel.css';
import {
  AI_CHAT_MASTER_KEY,
  aiChatEnabledFrom,
  aiChatSiteEnabledKey,
  detectAiChatSite,
  type AiChatSiteConfig,
} from '../lib/aiChat/sites';
import type { ChatProbe } from '../lib/aiChat/types';
import {
  MSG_AI_CHAT_PROBE,
  MSG_AI_CHAT_SAVE,
  type ActionResult,
  type AiChatProbeResponse,
  type AiChatSaveAction,
  type AiChatSaveMessage,
} from '../lib/contentMessages';

type ScopeChoice = 'whole' | 'selected' | 'clip';

interface PanelState {
  tabId: number;
  site: AiChatSiteConfig;
  probe: ChatProbe;
  savedRounds: number[];
  scope: ScopeChoice;
  selected: Set<number>;
  saving: boolean;
  message: string;
  messageKind: 'ok' | 'err' | '';
}

let state: PanelState | null = null;
let host: HTMLElement | null = null;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function sendToTab<T>(tabId: number, message: unknown): Promise<T | null> {
  return new Promise((resolve) => {
    try {
      chrome.tabs.sendMessage(tabId, message, (response: T | undefined) => {
        if (chrome.runtime.lastError) {
          resolve(null);
          return;
        }
        resolve(response ?? null);
      });
    } catch {
      resolve(null);
    }
  });
}

function optionsFromPopup(): { folders?: string[]; tags?: string[] } {
  const options: { folders?: string[]; tags?: string[] } = {};
  const folder = document.getElementById('folder-select') as HTMLSelectElement | null;
  if (folder?.value) options.folders = [folder.value];
  const tagsInput = document.getElementById('tags-input') as HTMLInputElement | null;
  const tags = (tagsInput?.value ?? '')
    .split(/[\s,，;；]+/)
    .map((tag) => tag.trim())
    .filter(Boolean);
  if (tags.length > 0) options.tags = tags;
  return options;
}

function scopeAction(scope: ScopeChoice): AiChatSaveAction {
  return scope === 'whole' ? 'whole' : scope === 'selected' ? 'selected' : 'clip';
}

async function readInlineEnabled(site: AiChatSiteConfig): Promise<{ master: boolean; siteOn: boolean }> {
  try {
    const stored = (await chrome.storage.local.get([AI_CHAT_MASTER_KEY, aiChatSiteEnabledKey(site.id)])) as Record<
      string,
      unknown
    >;
    return {
      master: stored[AI_CHAT_MASTER_KEY] !== false,
      siteOn: aiChatEnabledFrom(stored, site.id),
    };
  } catch {
    return { master: true, siteOn: true };
  }
}

async function saveCurrent(): Promise<void> {
  if (!state || state.saving) return;
  const { scope, probe } = state;
  const clip = (probe.selection ?? '').trim();
  if (scope === 'clip' && !clip) {
    state.message = '请先在 AI 回答正文里划选要保存的文字';
    state.messageKind = 'err';
    render();
    return;
  }
  if (scope === 'selected' && state.selected.size === 0) {
    state.message = '请至少勾选一轮对话';
    state.messageKind = 'err';
    render();
    return;
  }
  state.saving = true;
  state.message = '正在保存…';
  state.messageKind = '';
  render();
  const message: AiChatSaveMessage = {
    type: MSG_AI_CHAT_SAVE,
    action: scopeAction(scope),
    ...(scope === 'selected' ? { rounds: [...state.selected].sort((a, b) => a - b) } : {}),
    ...(scope === 'clip' ? { clip } : {}),
    options: optionsFromPopup(),
  };
  const result = await sendToTab<ActionResult>(state.tabId, message);
  if (!state) return;
  state.saving = false;
  if (!result) {
    state.message = '页面连接已断开，请刷新页面后重试';
    state.messageKind = 'err';
  } else if (result.ok && result.outcome !== 'failed' && result.outcome !== 'unknown') {
    const indices =
      scope === 'whole'
        ? probe.rounds.map((round) => round.index)
        : scope === 'selected'
          ? [...state.selected]
          : [];
    if (indices.length > 0) {
      state.savedRounds = [...new Set([...state.savedRounds, ...indices])].sort((a, b) => a - b);
    }
    state.message =
      result.outcome === 'queued'
        ? '桌面端暂未连接，已进入离线队列'
        : result.outcome === 'exists'
          ? '已是最新，没有新轮次需要追加'
          : scope === 'whole'
            ? `已保存整场对话（${probe.rounds.length} 轮）至 Fullfold`
            : scope === 'selected'
              ? `已保存所选 ${state.selected.size} 轮问答`
              : '已保存所选片段与来源链接';
    state.messageKind = 'ok';
  } else {
    state.message = result.detail || result.message || '保存失败，请重试';
    state.messageKind = 'err';
  }
  render();
}

function render(): void {
  if (!host || !state) return;
  const { site, probe, scope, selected, savedRounds } = state;
  host.replaceChildren();
  const card = el('section', 'ff-ai-panel');

  const head = el('div', 'ff-ai-head');
  head.append(el('strong', '', `${site.label} · AI 对话`));
  const status = el(
    'span',
    'ff-ai-status',
    `已识别 ${probe.rounds.length} 轮 · ${probe.imageCount} 张图片${probe.model ? ` · ${probe.model}` : ''}`,
  );
  head.append(status);
  card.append(head);

  if (probe.title) card.append(el('div', 'ff-ai-title', probe.title));

  const scopeList = el('div', 'ff-ai-scopes');
  const newRoundCount = probe.rounds.filter((round) => !savedRounds.includes(round.index)).length;
  const wholeLabel =
    savedRounds.length > 0 && newRoundCount > 0
      ? `整场对话（更新已有对话 +${newRoundCount} 轮）`
      : '整场对话（自动续存）';
  const options: Array<{ key: ScopeChoice; label: string }> = [
    { key: 'whole', label: wholeLabel },
    { key: 'selected', label: '勾选指定轮次' },
    { key: 'clip', label: '仅选当前片段' },
  ];
  for (const option of options) {
    const row = el('label', 'ff-ai-scope');
    const radio = el('input');
    radio.type = 'radio';
    radio.name = 'ff-ai-scope';
    radio.checked = scope === option.key;
    radio.addEventListener('change', () => {
      if (!state) return;
      state.scope = option.key;
      state.message = '';
      state.messageKind = '';
      render();
    });
    row.append(radio, el('span', '', option.label));
    if (option.key === 'selected') {
      row.append(el('small', '', `已选 ${selected.size}/${probe.rounds.length} 轮`));
    }
    scopeList.append(row);
    if (scope === 'selected' && option.key === 'selected') {
      const choices = el('div', 'ff-ai-choices');
      for (const round of probe.rounds) {
        const item = el('label', 'ff-ai-choice');
        const box = el('input');
        box.type = 'checkbox';
        box.checked = selected.has(round.index);
        box.addEventListener('change', () => {
          if (!state) return;
          if (box.checked) state.selected.add(round.index);
          else state.selected.delete(round.index);
          render();
        });
        const text = el('span', '', round.question || `第 ${round.index + 1} 轮回答`);
        const flags = [
          round.hasImage ? '图' : '',
          round.hasCode ? '代码' : '',
          round.hasTable ? '表格' : '',
          round.hasThinking ? '思考' : '',
        ]
          .filter(Boolean)
          .join(' ');
        item.append(box, text, el('small', '', flags));
        choices.append(item);
      }
      scopeList.append(choices);
    }
    if (scope === 'clip' && option.key === 'clip') {
      const clipBox = el(
        'div',
        'ff-ai-clip',
        probe.selection?.trim() || '请先在网页的 AI 回答正文中划选一段文字',
      );
      scopeList.append(clipBox);
    }
  }
  card.append(scopeList);

  const toggleRow = el('label', 'ff-ai-toggle');
  const toggleText = el('span', '', '页内显示 Fullfold 快捷按钮');
  const toggle = el('button', 'ff-ai-switch');
  toggle.type = 'button';
  toggle.setAttribute('role', 'switch');
  toggle.setAttribute('aria-checked', 'true');
  toggleRow.append(toggleText, toggle);
  card.append(toggleRow);
  void readInlineEnabled(site).then(({ siteOn }) => {
    if (!toggle.isConnected) return;
    toggle.classList.toggle('on', siteOn);
    toggle.setAttribute('aria-checked', String(siteOn));
  });
  toggle.addEventListener('click', () => {
    void (async () => {
      const current = await readInlineEnabled(site);
      const next = !current.siteOn;
      await chrome.storage.local.set({ [AI_CHAT_MASTER_KEY]: true, [aiChatSiteEnabledKey(site.id)]: next }).catch(() => undefined);
      toggle.classList.toggle('on', next);
      toggle.setAttribute('aria-checked', String(next));
    })();
  });

  if (state.message) card.append(el('div', `ff-ai-msg${state.messageKind ? ` ${state.messageKind}` : ''}`, state.message));

  const saveButton = el('button', 'ff-ai-save');
  saveButton.type = 'button';
  saveButton.disabled = state.saving;
  saveButton.textContent = state.saving
    ? '正在保存…'
    : scope === 'selected'
      ? `保存所选轮次（${selected.size}）`
      : scope === 'clip'
        ? '保存片段到 Fullfold'
        : savedRounds.length > 0 && newRoundCount > 0
          ? `更新已有对话（+${newRoundCount} 轮）`
          : '保存到 Fullfold';
  saveButton.addEventListener('click', () => void saveCurrent());
  card.append(saveButton);

  host.append(card);
}

export async function installAiChatPanel(): Promise<void> {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true }).catch(() => []);
  if (!tab?.id || !tab.url) return;
  const site = detectAiChatSite(tab.url);
  if (!site) return;
  const response = await sendToTab<AiChatProbeResponse>(tab.id, { type: MSG_AI_CHAT_PROBE });
  if (!response?.ok || !response.probe || response.probe.rounds.length === 0) return;
  const anchor = document.getElementById('article-view');
  if (!anchor?.parentElement) return;
  host = document.getElementById('ff-ai-chat-panel');
  if (!host) {
    host = el('div');
    host.id = 'ff-ai-chat-panel';
    anchor.parentElement.insertBefore(host, anchor);
  }
  state = {
    tabId: tab.id,
    site,
    probe: response.probe,
    savedRounds: response.savedRounds ?? [],
    scope: 'whole',
    selected: new Set(response.probe.rounds.slice(0, 2).map((round) => round.index)),
    saving: false,
    message: '',
    messageKind: '',
  };
  render();
}
