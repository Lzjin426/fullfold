// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://chat.deepseek.com/a/chat/s/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1"}
/**
 * 页内 AI 对话进度回归：只有整场保存计入「整场已保存轮次」；
 * 选轮 / 单轮 / 单答 / 划选是独立条目，保存后不得把页内顶部误显示成整场已存/可追加。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  MSG_AI_CHAT_CAPTURE,
  MSG_AI_CHAT_PROBE,
  MSG_AI_CHAT_SAVE,
  type ActionResult,
  type AiChatProbeResponse,
  type AiChatSaveMessage,
} from '../src/lib/contentMessages';

const CONV_URL = 'https://chat.deepseek.com/a/chat/s/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1';
const STORAGE_KEY = 'Fullfold.aiChat.saved.deepseek';

const fixtureBody = `
  <div class="app" data-site="deepseek">
    <main class="conversation">
      <header>
        <div class="ds-chat-title">合成三轮回合</div>
        <span class="ds-model-label">DeepSeek V3</span>
      </header>
      <div class="thread">
        <section class="ds-chat-item"><div class="ds-message" data-role="user"><p>合成第一问</p></div><div class="ds-message" data-role="assistant"><p>合成第一答</p></div></section>
        <section class="ds-chat-item"><div class="ds-message" data-role="user"><p>合成第二问</p></div><div class="ds-message" data-role="assistant"><p>合成第二答</p></div></section>
        <section class="ds-chat-item"><div class="ds-message" data-role="user"><p>合成第三问</p></div><div class="ds-message" data-role="assistant"><p>合成第三答</p></div></section>
      </div>
    </main>
  </div>`;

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

describe('页内已保存轮次：选轮不冒充整场', () => {
  let store: Record<string, unknown>;
  let captureBodies: Array<Record<string, unknown>>;

  beforeEach(() => {
    store = {};
    captureBodies = [];
    document.body.innerHTML = fixtureBody;
    document.title = '合成三轮回合 - deepseek';
    vi.stubGlobal('chrome', {
      runtime: {
        id: 'ext-ai-chat-saved-rounds',
        getURL: (path: string) => path,
        sendMessage: async (message: Record<string, unknown>) => {
          if (message.type === MSG_AI_CHAT_CAPTURE) {
            captureBodies.push(message);
            return { ok: true, outcome: 'saved', items: ['cap-1'], accepted: 1, duplicates: 0, failed: [] };
          }
          return undefined;
        },
        onMessage: { addListener: () => undefined, removeListener: () => undefined },
      },
      storage: {
        local: {
          get: async (keys?: string | string[]) => {
            if (Array.isArray(keys)) {
              const out: Record<string, unknown> = {};
              for (const key of keys) if (key in store) out[key] = store[key];
              return out;
            }
            if (typeof keys === 'string') return { [keys]: store[keys] };
            return { ...store };
          },
          set: async (items: Record<string, unknown>) => {
            Object.assign(store, items);
          },
        },
        onChanged: { addListener: () => undefined, removeListener: () => undefined },
      },
    });
    vi.stubGlobal('fetch', async () => {
      throw new Error('测试不访问外网');
    });
  });

  afterEach(async () => {
    const mod = await import('../src/content/aiChat');
    mod.teardownAiChat({ removeMessageListener: true });
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    vi.resetModules();
    document.body.innerHTML = '';
  });

  it('勾选轮次/单轮/单答/片段保存后保持未存整场；整场保存后才更新页内进度与提示', async () => {
    const mod = await import('../src/content/aiChat');
    mod.installAiChat({ listenStorage: false });
    await waitFor(() => mod.currentAiChatState() !== null);

    const root = document.getElementById('fullfold-ai-chat-root')?.shadowRoot;
    expect(root).toBeTruthy();
    const topLabel = (): string => root!.querySelector('.top .label')?.textContent ?? '';
    expect(topLabel()).toBe('存对话');
    expect(mod.currentAiChatState()?.savedRounds).toEqual([]);

    const sendAction = (message: Omit<AiChatSaveMessage, 'type'>): Promise<ActionResult> =>
      new Promise((resolve, reject) => {
        const handled = mod.handleAiChatMessage(
          { type: MSG_AI_CHAT_SAVE, ...message },
          {},
          (value) => resolve(value as ActionResult),
        );
        if (!handled) reject(new Error('保存消息未被处理'));
      });
    const probe = (): AiChatProbeResponse => {
      let response: AiChatProbeResponse | undefined;
      mod.handleAiChatMessage({ type: MSG_AI_CHAT_PROBE }, {}, (value) => {
        response = value as AiChatProbeResponse;
      });
      if (!response) throw new Error('探测消息未同步返回');
      return response;
    };

    // 1) 先保存勾选轮次：产品真实消息链只产出 selected 条目，不得计入整场已保存进度。
    const selectedResult = await sendAction({ action: 'selected', rounds: [0] });
    expect(selectedResult.ok).toBe(true);
    expect(captureBodies.at(-1)?.archive).toMatchObject({ scope: 'selected' });
    expect(mod.currentAiChatState()?.savedRounds).toEqual([]);
    expect(topLabel()).toBe('存对话');
    expect(probe().savedRounds).toEqual([]);
    expect(store[STORAGE_KEY]).toBeUndefined();

    // 2) 单轮问答、单答、划选片段同样不代表整场已保存。
    expect((await sendAction({ action: 'round', roundIndex: 0 })).ok).toBe(true);
    expect((await sendAction({ action: 'answer', roundIndex: 1 })).ok).toBe(true);
    expect((await sendAction({ action: 'clip', clip: '合成第一答', clipRoundIndex: 0 })).ok).toBe(true);
    expect(mod.currentAiChatState()?.savedRounds).toEqual([]);
    expect(topLabel()).toBe('存对话');
    expect(probe().savedRounds).toEqual([]);
    expect(store[STORAGE_KEY]).toBeUndefined();

    // 3) 整场保存成功后进度才更新，存储协议保持既有「站点 → 规范化 URL → 轮次数组」结构。
    const wholeResult = await sendAction({ action: 'whole' });
    expect(wholeResult.ok).toBe(true);
    expect(captureBodies.at(-1)?.archive).toMatchObject({ scope: 'whole' });
    expect(mod.currentAiChatState()?.savedRounds).toEqual([0, 1, 2]);
    expect(topLabel()).toBe('已存 3 轮');
    expect(probe().savedRounds).toEqual([0, 1, 2]);
    expect(store[STORAGE_KEY]).toEqual({ [CONV_URL]: [0, 1, 2] });

    // 4) 整场已存后再保存勾选轮次，不改写整场进度与存储。
    expect((await sendAction({ action: 'selected', rounds: [1] })).ok).toBe(true);
    expect(mod.currentAiChatState()?.savedRounds).toEqual([0, 1, 2]);
    expect(topLabel()).toBe('已存 3 轮');
    expect(store[STORAGE_KEY]).toEqual({ [CONV_URL]: [0, 1, 2] });
  });
});
