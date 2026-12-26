// @vitest-environment jsdom
/**
 * Popup AI 对话面板进度回归：勾选轮次/片段保存后不得把整场选项和整场保存按钮
 * 误显示为「更新已有对话 +N 轮」；只有整场选项保存才计入整场已保存轮次。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChatProbe } from '../src/lib/aiChat/types';
import {
  MSG_AI_CHAT_PROBE,
  MSG_AI_CHAT_SAVE,
  type ActionResult,
  type AiChatProbeResponse,
  type AiChatSaveMessage,
} from '../src/lib/contentMessages';

const SITE_URL = 'https://chat.deepseek.com/a/chat/s/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1';

const probe: ChatProbe = {
  site: 'deepseek',
  siteLabel: 'DeepSeek',
  title: '合成三轮回合',
  url: SITE_URL,
  model: 'DeepSeek V3',
  imageCount: 0,
  rounds: [0, 1, 2].map((index) => ({
    index,
    question: `合成第 ${index + 1} 问`,
    answer: `合成第 ${index + 1} 答`,
    hasImage: false,
    hasCode: false,
    hasTable: false,
    hasThinking: false,
  })),
};

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function waitFor(predicate: () => boolean, timeout = 2000): Promise<void> {
  const started = Date.now();
  while (!predicate()) {
    if (Date.now() - started > timeout) throw new Error('等待条件超时');
    await flush();
  }
}

describe('Popup AI 对话面板：选轮保存不冒充整场更新', () => {
  let sentSaves: AiChatSaveMessage[];
  let saveResult: ActionResult;

  beforeEach(() => {
    sentSaves = [];
    saveResult = { ok: true, outcome: 'saved' };
    document.body.innerHTML = '<div id="panel-host"><div id="article-view"></div></div>';
    const response: AiChatProbeResponse = { ok: true, probe, savedRounds: [] };
    vi.stubGlobal('chrome', {
      runtime: {
        getURL: (path: string) => path,
        lastError: undefined,
      },
      tabs: {
        query: async () => [{ id: 7, url: SITE_URL }],
        sendMessage: (
          _tabId: number,
          message: AiChatSaveMessage | { type: string },
          callback: (response: unknown) => void,
        ) => {
          if (message.type === MSG_AI_CHAT_PROBE) {
            callback(response);
            return;
          }
          if (message.type === MSG_AI_CHAT_SAVE) {
            sentSaves.push(message as AiChatSaveMessage);
            callback(saveResult);
            return;
          }
          callback(undefined);
        },
      },
      storage: {
        local: {
          get: async () => ({}),
          set: async () => undefined,
        },
      },
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    vi.resetModules();
    document.body.innerHTML = '';
  });

  it('勾选轮次保存后整场仍为自动续存；整场保存才计入整场进度', async () => {
    const mod = await import('../src/popup/aiChatPanel');
    await mod.installAiChatPanel();
    const host = document.getElementById('ff-ai-chat-panel');
    expect(host).toBeTruthy();

    const scopeRadios = (): HTMLInputElement[] =>
      Array.from(host!.querySelectorAll<HTMLInputElement>('input[name="ff-ai-scope"]'));
    const scopeLabels = (): string[] =>
      Array.from(host!.querySelectorAll('.ff-ai-scope span')).map((node) => node.textContent ?? '');
    expect(scopeLabels()[0]).toBe('整场对话（自动续存）');

    // 切到「勾选指定轮次」并保存（默认勾选前两轮）。
    const selectedRadio = scopeRadios()[1]!;
    selectedRadio.checked = true;
    selectedRadio.dispatchEvent(new Event('change', { bubbles: true }));
    const saveButton = host!.querySelector<HTMLButtonElement>('.ff-ai-save')!;
    expect(saveButton.textContent).toBe('保存所选轮次（2）');
    saveButton.click();
    await waitFor(() => sentSaves.length === 1);
    expect(sentSaves[0]).toMatchObject({ type: MSG_AI_CHAT_SAVE, action: 'selected', rounds: [0, 1] });
    await waitFor(() => (host!.querySelector('.ff-ai-msg')?.textContent ?? '').includes('已保存所选 2 轮问答'));

    // 选轮保存不代表整场已存：整场选项和按钮不得显示追加/更新整场。
    expect(scopeLabels()[0]).toBe('整场对话（自动续存）');
    const wholeRadio = scopeRadios()[0]!;
    wholeRadio.checked = true;
    wholeRadio.dispatchEvent(new Event('change', { bubbles: true }));
    expect(host!.querySelector('.ff-ai-save')?.textContent).toBe('保存到 Fullfold');

    // 整场保存后仍保持整场续存语义（不因已存完整而误报）。
    host!.querySelector<HTMLButtonElement>('.ff-ai-save')!.click();
    await waitFor(() => sentSaves.length === 2);
    expect(sentSaves[1]).toMatchObject({ type: MSG_AI_CHAT_SAVE, action: 'whole' });
    await waitFor(() => (host!.querySelector('.ff-ai-msg')?.textContent ?? '').includes('已保存整场对话（3 轮）'));
    expect(scopeLabels()[0]).toBe('整场对话（自动续存）');
  });
});
