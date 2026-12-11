import { describe, expect, it } from 'vitest';
import { classifyBrowser } from '../src/lib/browser';

const CHROME = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';
const EDGE = `${CHROME} Edg/131.0.0.0`;
const FIREFOX = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0';
const SAFARI = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15';

describe('浏览器标识识别', () => {
  it('识别常见浏览器', () => {
    expect(classifyBrowser(CHROME)).toBe('chrome');
    expect(classifyBrowser(EDGE)).toBe('edge');
    expect(classifyBrowser(FIREFOX)).toBe('firefox');
    expect(classifyBrowser(SAFARI, 'Apple Computer, Inc.')).toBe('safari');
  });

  it('Edge / Opera 带 Chrome/ 也不能归成 Chrome', () => {
    expect(classifyBrowser('Mozilla/5.0 Chrome/131.0.0.0 Safari/537.36 OPR/117.0.0.0')).toBe('opera');
    expect(classifyBrowser('Mozilla/5.0 Chrome/131.0.0.0 Safari/537.36 EdgA/131.0.0.0')).toBe('edge');
  });

  it('ego 优先识别，unknown UA 归为 other', () => {
    expect(classifyBrowser('Mozilla/5.0 (Windows NT 10.0) Ego/1.2 Chrome/131.0.0.0')).toBe('ego');
    expect(classifyBrowser('curl/8.0')).toBe('other');
    expect(classifyBrowser('')).toBe('other');
    expect(classifyBrowser(undefined)).toBe('other');
  });
});
