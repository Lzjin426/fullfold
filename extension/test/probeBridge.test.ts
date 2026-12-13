import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { probeBridge } from '../src/lib/bridge';

/**
 * probeBridge 的多实例回归网：
 * - 选端口只看固定优先级（入参顺序），绝不看谁先应答；
 * - 选中后必须二次确认，确认失败回退下一候选；
 * - 全失败时错误里带逐端口明细。
 */

type PortScript = (call: number) => Promise<Response> | Response;

const scripts = new Map<number, PortScript>();
const calls = new Map<number, number>();

function health(protocol = 4): Response {
  return new Response(
    JSON.stringify({ app: 'fullfold', protocol, edition: 'release', library: 'lib-test' }),
    { status: 200, headers: { 'Content-Type': 'application/json' } },
  );
}

function unreachable(): never {
  throw Object.assign(new Error('fetch failed'), { name: 'TypeError' });
}

function timedOut(): never {
  throw Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' });
}

function fetchMock(input: unknown): Promise<Response> {
  const url = String(input);
  const port = Number(new URL(url).port);
  const script = scripts.get(port);
  const call = (calls.get(port) ?? 0) + 1;
  calls.set(port, call);
  if (!script) return Promise.reject(Object.assign(new Error('ECONNREFUSED'), { name: 'TypeError' }));
  return Promise.resolve(script(call));
}

beforeEach(() => {
  scripts.clear();
  calls.clear();
  vi.stubGlobal('fetch', vi.fn(fetchMock));
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('probeBridge 端口选择', () => {
  it('乱序应答：后端口先回也按入参优先级选端口', async () => {
    let releaseSlow: (() => void) | null = null;
    const slow = new Promise<void>((resolve) => {
      releaseSlow = resolve;
    });
    // 47801 立即应答；47800 拖后应答。旧实现/朴素的“先到先得”会选 47801。
    scripts.set(47800, async () => {
      await slow;
      return health(4);
    });
    scripts.set(47801, () => health(4));

    const pending = probeBridge([47800, 47801]);
    await Promise.resolve();
    releaseSlow?.();
    const result = await pending;

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.port).toBe(47800);
  });

  it('首探成功但二次确认失败：回退到下一个健康端口', async () => {
    // 47810 只在第一次请求应答（模拟实例恰好退出），确认请求全部失败。
    scripts.set(47810, (call) => {
      if (call === 1) return health(4);
      return Promise.reject(Object.assign(new Error('fetch failed'), { name: 'TypeError' }));
    });
    scripts.set(47811, () => health(4));

    const result = await probeBridge([47810, 47811]);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.port).toBe(47811);
    expect(calls.get(47811)).toBe(2);
  });

  it('确认阶段的瞬时失败会重试一次后再定案', async () => {
    let second = true;
    scripts.set(47812, (call) => {
      if (call === 1) return health(1);
      if (call === 2) {
        second = false;
        return Promise.reject(Object.assign(new Error('fetch failed'), { name: 'TypeError' }));
      }
      return health(4);
    });

    const result = await probeBridge([47812]);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(second).toBe(false);
    expect(result.port).toBe(47812);
    // 二次确认的响应是权威载荷（协议号以确认那次为准）。
    expect(result.health.protocol).toBe(4);
  });
});

describe('probeBridge 失败明细', () => {
  it('全部失败时返回逐端口明细与可读原因', async () => {
    scripts.set(49100, () => Promise.reject(Object.assign(new Error('fetch failed'), { name: 'TypeError' })));
    scripts.set(49101, () => new Response(JSON.stringify({ hello: 'x' }), { status: 200 }));
    scripts.set(49102, () => new Response('', { status: 503 }));
    scripts.set(49103, () => timedOut());

    const result = await probeBridge([49100, 49101, 49102, 49103]);

    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('not_running');
    expect(result.ports).toEqual([
      { port: 49100, state: 'unreachable' },
      { port: 49101, state: 'bad_payload' },
      { port: 49102, state: 'http_error', status: 503 },
      { port: 49103, state: 'timeout' },
    ]);
    for (const port of [49100, 49101, 49102, 49103]) {
      expect(result.message).toContain(String(port));
    }
  });

  it('健康载荷必须标识 Fullfold 协议', async () => {
    scripts.set(49110, () => new Response(JSON.stringify({ app: 'other', protocol: 4 }), { status: 200 }));
    scripts.set(49111, () => health(4));

    const result = await probeBridge([49110, 49111]);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.port).toBe(49111);
  });

  it('空端口列表直接失败且不带端口明细', async () => {
    const result = await probeBridge([]);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('not_running');
    expect(result.ports).toEqual([]);
  });
});
