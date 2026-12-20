#!/usr/bin/env node
import { cpSync, rmSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const variant = process.argv[2];
if (variant !== 'dev' && variant !== 'release') {
  throw new Error('用法：node scripts/snapshot-dist.mjs <dev|release>');
}
const source = path.join(root, 'dist');
const target = path.join(root, `dist-${variant}`);
// 产物文件名带内容哈希：先清空再复制，避免旧哈希文件与 .DS_Store 残留累积。
rmSync(target, { recursive: true, force: true });
cpSync(source, target, {
  recursive: true,
  force: true,
  filter: (src) => path.basename(src) !== '.DS_Store',
});
console.log(`extension artifact: dist-${variant}`);
