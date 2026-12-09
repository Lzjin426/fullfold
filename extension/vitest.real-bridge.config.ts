import { defineConfig } from 'vitest/config';

/**
 * 「扩展 ↔ 真桌面桥」联调专用配置。
 * 默认 `npm test` 只跑不需要 Rust 的纯单元/假桥测试；这条用例会先
 * `cargo build --example bridge_harness`，再由 `scripts/check.py` 或
 * `npm run test:real-bridge` 显式触发。
 */
export default defineConfig({
  test: {
    include: ['test/realBridge.e2e.ts'],
    environment: 'node',
    testTimeout: 120_000,
    hookTimeout: 900_000,
  },
});
