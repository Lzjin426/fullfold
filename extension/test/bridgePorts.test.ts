import { describe, expect, it } from 'vitest';
import { BRIDGE_PORTS, DEV_BRIDGE_PORTS, RELEASE_BRIDGE_PORTS } from '../src/lib/bridge';

describe('本地桥端口探测顺序', () => {
  it('正式版端口段仍是 47800–47809，且排在探测列表最前面', () => {
    expect(RELEASE_BRIDGE_PORTS).toEqual([47800, 47801, 47802, 47803, 47804, 47805, 47806, 47807, 47808, 47809]);
    expect(BRIDGE_PORTS.slice(0, RELEASE_BRIDGE_PORTS.length)).toEqual([...RELEASE_BRIDGE_PORTS]);
  });

  it('开发版端口段 47810–47819 与正式版完全不重叠', () => {
    expect(DEV_BRIDGE_PORTS).toEqual([47810, 47811, 47812, 47813, 47814, 47815, 47816, 47817, 47818, 47819]);
    const release = new Set(RELEASE_BRIDGE_PORTS);
    expect(DEV_BRIDGE_PORTS.some((port) => release.has(port))).toBe(false);
    expect(new Set(BRIDGE_PORTS).size).toBe(BRIDGE_PORTS.length);
  });

  it('正式版没开时才轮到开发版：开发版端口全部排在正式版之后', () => {
    const lastRelease = Math.max(...RELEASE_BRIDGE_PORTS);
    const firstDev = Math.min(...DEV_BRIDGE_PORTS);
    expect(firstDev).toBeGreaterThan(lastRelease);
    expect(BRIDGE_PORTS.indexOf(firstDev)).toBe(RELEASE_BRIDGE_PORTS.length);
  });
});
