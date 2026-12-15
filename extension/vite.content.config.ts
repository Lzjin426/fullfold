import { defineConfig } from 'vite';

/**
 * 把 `src/content/index.ts` 打包成自包含 IIFE `dist/content.js`，
 * 供 manifest content_scripts 与 `chrome.scripting.executeScript({ files: ['content.js'] })` 使用。
 */
export default defineConfig({
  build: {
    outDir: 'dist',
    emptyOutDir: false,
    target: 'chrome110',
    lib: {
      entry: 'src/content/index.ts',
      name: '__FULLFOLD_CONTENT__',
      formats: ['iife'],
      fileName: () => 'content.js',
    },
  },
});
