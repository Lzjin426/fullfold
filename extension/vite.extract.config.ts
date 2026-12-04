import { defineConfig } from 'vite';

/**
 * 单独把 `src/extract-page.ts` 打包成 100% 自包含、无外部 chunk import 的 IIFE 文件 `dist/extract-page.js`，
 * 供 Chrome MV3 `chrome.scripting.executeScript({ files: ['extract-page.js'] })` 在活标签页隔离世界直接执行。
 */
export default defineConfig({
  build: {
    outDir: 'dist',
    emptyOutDir: false,
    target: 'chrome110',
    lib: {
      entry: 'src/extract-page.ts',
      name: '__FULLFOLD_EXTRACTOR__',
      formats: ['iife'],
      fileName: () => 'extract-page.js',
    },
  },
});
