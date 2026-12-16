import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { BRAND_ICON_DATA_URL, BRAND_ICON_FALLBACK_DATA_URL } from '../src/content/brandIcon';

describe('页面内官方品牌图标', () => {
  it('内联 data URL 与 public/icons/48.png 字节完全一致，不依赖 chrome-extension 资源', () => {
    expect(BRAND_ICON_DATA_URL.startsWith('data:image/png;base64,')).toBe(true);
    const encoded = BRAND_ICON_DATA_URL.slice('data:image/png;base64,'.length);
    const file = readFileSync(resolve(process.cwd(), 'public/icons/48.png'));
    expect(Buffer.from(encoded, 'base64').equals(file)).toBe(true);
  });

  it('32px 降级图标同样内联且与 public/icons/32.png 字节一致', () => {
    expect(BRAND_ICON_FALLBACK_DATA_URL.startsWith('data:image/png;base64,')).toBe(true);
    const encoded = BRAND_ICON_FALLBACK_DATA_URL.slice('data:image/png;base64,'.length);
    const file = readFileSync(resolve(process.cwd(), 'public/icons/32.png'));
    expect(Buffer.from(encoded, 'base64').equals(file)).toBe(true);
  });
});
