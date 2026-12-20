#!/usr/bin/env node
// 构建期给 extension/dist/manifest.json 盖版本戳。
//
// - 源 extension/public/manifest.json 与 package.json 的 version 永远是纯数字
//   已发布/待发布版本；开发标记只写进构建产物的 version_name。
// - 开发构建（默认）：version_name = `<version>-dev+[g<短 sha>[.dirty].]c<短指纹>`；
//   工作区脏树加 .dirty；拿不到 git（源码压缩包等）仍带 `c<短指纹>`。
//   内容指纹按 dist 相对路径排序计算，计算前剔除注入的 version_name，
//   不包含时间戳或绝对路径，相同输入复打结果稳定。
// - 正式构建（--release 或 FULLFOLD_EXTENSION_RELEASE=1）：删除 version_name，
//   产物不带任何开发标记。
//
// 用法：
//   node scripts/stamp-manifest.mjs [--release] [--no-git] [--dist DIR] [--root DIR]
//   node scripts/stamp-manifest.mjs --self-test

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  mkdtempSync,
  mkdirSync,
  copyFileSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
export const DEFAULT_ROOT = path.resolve(SCRIPT_DIR, '../..');
const SEMVER_RE = /^\d+\.\d+\.\d+$/;
const CONTENT_FINGERPRINT_LENGTH = 8;
const CONTENT_FINGERPRINT_RE = /^[0-9a-f]{8}$/;
const TRUTHY = new Set(['1', 'true', 'yes', 'on', 'dev']);
const FALSY = new Set(['0', 'false', 'no', 'off', 'release']);
const DEV_PUBLIC_KEY_PATH = path.join(SCRIPT_DIR, '../config/dev-public-key.b64');
const DEV_NAMES = {
  zh_CN: 'Fullfold捕获（开发版）',
  en: 'Fullfold Capture (Dev)',
};
const ICON_SIZES = [16, 32, 48, 128];

function readJson(file, label) {
  let text;
  try {
    text = readFileSync(file, 'utf8');
  } catch {
    throw new Error(`读取失败：${label}（${file}）`);
  }
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Error(`${label} 不是合法 JSON：${error.message}`);
  }
}

function writeJson(file, data) {
  writeFileSync(file, `${JSON.stringify(data, null, 2)}\n`, 'utf8');
}

function devPublicKey() {
  const key = readFileSync(DEV_PUBLIC_KEY_PATH, 'utf8').trim();
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(key) || key.length < 300) {
    throw new Error(`开发扩展公钥无效：${DEV_PUBLIC_KEY_PATH}`);
  }
  return key;
}

function setDistEdition(root, distDir, edition) {
  const distManifestPath = path.join(distDir, 'manifest.json');
  const manifest = readJson(distManifestPath, 'extension/dist/manifest.json');
  const localeRoot = path.join(distDir, '_locales');
  for (const [locale, name] of Object.entries(DEV_NAMES)) {
    const source = path.join(root, 'extension/public/_locales', locale, 'messages.json');
    const target = path.join(localeRoot, locale, 'messages.json');
    if (edition === 'release') {
      copyFileSync(source, target);
      continue;
    }
    const messages = readJson(target, `extension/dist/_locales/${locale}/messages.json`);
    messages.appName = { ...messages.appName, message: name };
    writeJson(target, messages);
  }
  for (const size of ICON_SIZES) {
    const file = `${size}.png`;
    const source = edition === 'release'
      ? path.join(root, 'extension/public/icons', file)
      : path.join(root, 'extension/config/dev-icons', file);
    copyFileSync(source, path.join(distDir, 'icons', file));
  }
  if (edition === 'release') {
    delete manifest.key;
    delete manifest.version_name;
  } else {
    manifest.key = devPublicKey();
  }
  writeJson(distManifestPath, manifest);
}

export function parseSemver(version) {
  if (typeof version !== 'string' || !SEMVER_RE.test(version)) return null;
  return version.split('.').map(Number);
}

function nextPatch(published) {
  const parts = parseSemver(published);
  if (!parts) return null;
  return `${parts[0]}.${parts[1]}.${parts[2] + 1}`;
}

export function checkPolicyVersion(version, published) {
  const next = nextPatch(published);
  if (!next) {
    throw new Error(`已发布扩展版本不是纯数字三段式：${JSON.stringify(published)}`);
  }
  if (!parseSemver(version)) {
    throw new Error(`扩展版本 ${JSON.stringify(version)} 不是纯数字三段式`);
  }
  if (version === published) return { state: 'published', next };
  if (version === next) return { state: 'pending-release', next };
  throw new Error(
    `扩展版本 ${version} 不合规：已发布基线 ${published}；` +
      `只有明确正式发版才可 patch +1 到 ${next}（禁止跳号/降级/改主次版本）`,
  );
}

export function formatDevVersionName(version, buildId, fingerprint) {
  if (typeof fingerprint !== 'string' || !CONTENT_FINGERPRINT_RE.test(fingerprint)) {
    throw new Error(`开发版本缺少合法的产物内容指纹：${JSON.stringify(fingerprint)}`);
  }
  return buildId
    ? `${version}-dev+${buildId}.c${fingerprint}`
    : `${version}-dev+c${fingerprint}`;
}

/** 递归收集 dist 内文件相对路径（统一 `/` 分隔）；跳过 macOS Finder 垃圾文件。 */
function collectDistFiles(distDir, prefix = '', out = []) {
  const dir = prefix ? path.join(distDir, ...prefix.split('/')) : distDir;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === '.DS_Store') continue;
    const relative = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) collectDistFiles(distDir, relative, out);
    else if (entry.isFile()) out.push(relative);
  }
  return out;
}

function canonicalJson(value) {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`;
  if (value && typeof value === 'object') {
    return `{${Object.keys(value)
      .sort()
      .map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`)
      .join(',')}}`;
  }
  return JSON.stringify(value);
}

/**
 * 计算构建产物内容的稳定短指纹：按相对路径排序，逐个混入路径与内容；
 * manifest.json 先剔除 stamp 自己注入的 version_name 并规范化 JSON，
 * 因此同输入复打、是否已盖过戳都不影响结果；不含时间戳与绝对路径。
 */
export function contentFingerprint(distDir) {
  const files = collectDistFiles(distDir).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  const hash = createHash('sha256');
  for (const relative of files) {
    const file = path.join(distDir, ...relative.split('/'));
    let content = readFileSync(file);
    if (relative === 'manifest.json') {
      const manifest = JSON.parse(content.toString('utf8'));
      delete manifest.version_name;
      content = Buffer.from(canonicalJson(manifest), 'utf8');
    }
    hash.update(relative, 'utf8');
    hash.update('\0');
    hash.update(String(content.length), 'utf8');
    hash.update('\0');
    hash.update(content);
    hash.update('\0');
  }
  return hash.digest('hex').slice(0, CONTENT_FINGERPRINT_LENGTH);
}

function gitOutput(root, args) {
  try {
    return execFileSync('git', ['-C', root, ...args], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    });
  } catch {
    return null;
  }
}

/** 返回 `g<短 sha>[.dirty]`；不在 git 仓库、git 不可用或被要求禁用时返回 null。 */
export function buildIdentifier(root, { noGit = false } = {}) {
  if (noGit) return null;
  const sha = gitOutput(root, ['rev-parse', '--short', 'HEAD'])?.trim();
  if (!sha) return null;
  const status = gitOutput(root, ['status', '--porcelain', '--untracked-files=normal']);
  // 拿不到状态时保守标脏，避免把「不确定」当成干净（与桌面端 build.rs 一致）。
  const dirty = status === null ? true : status.trim().length > 0;
  return `g${sha}${dirty ? '.dirty' : ''}`;
}

export function loadSourceState(root) {
  const manifestPath = path.join(root, 'extension/public/manifest.json');
  const packagePath = path.join(root, 'extension/package.json');
  const lockPath = path.join(root, 'extension/package-lock.json');
  const policyPath = path.join(root, 'release/extension-version.json');

  const manifest = readJson(manifestPath, 'extension/public/manifest.json');
  const packageJson = readJson(packagePath, 'extension/package.json');
  const lock = readJson(lockPath, 'extension/package-lock.json');
  const policy = readJson(policyPath, 'release/extension-version.json');

  if (Object.prototype.hasOwnProperty.call(manifest, 'version_name')) {
    throw new Error(
      'extension/public/manifest.json 不得包含 version_name：开发标记只注入构建产物 dist/manifest.json',
    );
  }
  const version = manifest.version;
  if (!parseSemver(version)) {
    throw new Error(`extension/public/manifest.json 的 version 不是纯数字三段式：${JSON.stringify(version)}`);
  }
  if (packageJson.version !== version) {
    throw new Error(
      `扩展版本不一致：manifest.json=${JSON.stringify(version)}，package.json=${JSON.stringify(packageJson.version)}`,
    );
  }
  const lockVersion = lock.version;
  const lockRootVersion = lock.packages?.['']?.version;
  if (lockVersion !== version || (lockRootVersion !== undefined && lockRootVersion !== version)) {
    throw new Error(
      `扩展版本不一致：package-lock.json=${JSON.stringify(lockVersion)}/${JSON.stringify(lockRootVersion)}，manifest.json=${JSON.stringify(version)}`,
    );
  }
  const published = policy.published_version;
  const { state, next } = checkPolicyVersion(version, published);
  return { manifest, packageJson, lock, policy, version, published, next, state };
}

export function stampManifest({
  root = DEFAULT_ROOT,
  distDir = path.join(root, 'extension/dist'),
  release = false,
  noGit = false,
  log = console.log,
} = {}) {
  const source = loadSourceState(root);
  const distManifestPath = path.join(distDir, 'manifest.json');
  const distManifest = readJson(distManifestPath, 'extension/dist/manifest.json');
  if (distManifest.version !== source.version) {
    throw new Error(
      `extension/dist/manifest.json 版本 ${JSON.stringify(distManifest.version)} 与源清单 ${JSON.stringify(source.version)} 不一致，请重新构建`,
    );
  }
  if (release) {
    delete distManifest.version_name;
    setDistEdition(root, distDir, 'release');
    log(`extension manifest: release ${source.version} (no dev marker)`);
    return {
      version: source.version,
      versionName: undefined,
      release: true,
      buildId: null,
      fingerprint: null,
    };
  }
  const buildId = buildIdentifier(root, { noGit });
  setDistEdition(root, distDir, 'dev');
  const fingerprint = contentFingerprint(distDir);
  const versionName = formatDevVersionName(source.version, buildId, fingerprint);
  const stamped = readJson(distManifestPath, 'extension/dist/manifest.json');
  stamped.version_name = versionName;
  writeJson(distManifestPath, stamped);
  log(
    `extension manifest: dev ${source.version} (version_name=${versionName}, ` +
      `git=${buildId ?? 'unavailable'}, fingerprint=c${fingerprint})`,
  );
  return { version: source.version, versionName, release: false, buildId, fingerprint };
}

function envFlag(name) {
  const raw = process.env[name];
  if (raw === undefined) return false;
  const value = raw.trim().toLowerCase();
  if (TRUTHY.has(value)) return true;
  if (FALSY.has(value)) return false;
  return false;
}

function selfTest() {
  const failures = [];
  const expect = (name, ok, detail = '') => {
    if (!ok) failures.push(detail ? `${name}：${detail}` : name);
  };
  expect(
    '干净构建带短 sha 与内容指纹',
    formatDevVersionName('0.2.7', 'gabc1234', '1234abcd') === '0.2.7-dev+gabc1234.c1234abcd',
  );
  expect(
    '脏树带 .dirty 与内容指纹',
    formatDevVersionName('0.2.7', 'gabc1234.dirty', '1234abcd') ===
      '0.2.7-dev+gabc1234.dirty.c1234abcd',
  );
  expect(
    '无 git 仍带内容指纹',
    formatDevVersionName('0.2.7', null, '1234abcd') === '0.2.7-dev+c1234abcd',
  );
  let missingFingerprintRejected = false;
  try {
    formatDevVersionName('0.2.7', 'gabc1234');
  } catch {
    missingFingerprintRejected = true;
  }
  expect('缺少内容指纹被拦截', missingFingerprintRejected);
  expect(
    '已发布版本通过',
    checkPolicyVersion('0.2.7', '0.2.7').state === 'published',
  );
  expect(
    '正式发版 +1 通过',
    checkPolicyVersion('0.2.8', '0.2.7').state === 'pending-release',
  );
  for (const bad of ['0.2.9', '0.2.10', '0.2.6', '0.3.0', '0.2.7-dev+gabc']) {
    let rejected = false;
    try {
      checkPolicyVersion(bad, '0.2.7');
    } catch {
      rejected = true;
    }
    expect(`非法版本被拦截 ${bad}`, rejected);
  }

  const tmp = mkdtempSync(path.join(os.tmpdir(), 'fullfold-extension-stamp-'));
  try {
    mkdirSync(path.join(tmp, 'extension/public'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/dist'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/public/_locales/zh_CN'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/public/_locales/en'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/dist/_locales/zh_CN'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/dist/_locales/en'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/dist/icons'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/public/icons'), { recursive: true });
    mkdirSync(path.join(tmp, 'extension/config/dev-icons'), { recursive: true });
    mkdirSync(path.join(tmp, 'release'), { recursive: true });
    const manifest = { manifest_version: 3, name: 'x', version: '0.2.7' };
    writeJson(path.join(tmp, 'extension/public/manifest.json'), manifest);
    writeJson(path.join(tmp, 'extension/package.json'), { name: 'x', version: '0.2.7' });
    writeJson(path.join(tmp, 'extension/package-lock.json'), {
      name: 'x',
      version: '0.2.7',
      packages: { '': { name: 'x', version: '0.2.7' } },
    });
    writeJson(path.join(tmp, 'release/extension-version.json'), { published_version: '0.2.7' });
    writeJson(path.join(tmp, 'extension/dist/manifest.json'), { ...manifest });
    for (const locale of ['zh_CN', 'en']) {
      const messages = { appName: { message: 'Fullfold' } };
      writeJson(path.join(tmp, `extension/public/_locales/${locale}/messages.json`), messages);
      writeJson(path.join(tmp, `extension/dist/_locales/${locale}/messages.json`), messages);
    }
    for (const size of ICON_SIZES) {
      const file = `${size}.png`;
      copyFileSync(path.join(DEFAULT_ROOT, 'extension/public/icons', file), path.join(tmp, 'extension/public/icons', file));
      copyFileSync(path.join(DEFAULT_ROOT, 'extension/config/dev-icons', file), path.join(tmp, 'extension/config/dev-icons', file));
      copyFileSync(path.join(DEFAULT_ROOT, 'extension/config/dev-icons', file), path.join(tmp, 'extension/dist/icons', file));
    }

    const noGit = stampManifest({ root: tmp, noGit: true, log: () => {} });
    expect(
      '无 git 开发构建带内容指纹',
      /^0\.2\.7-dev\+c[0-9a-f]{8}$/.test(noGit.versionName ?? ''),
    );
    const stampedDev = readJson(path.join(tmp, 'extension/dist/manifest.json'), 'dist');
    expect('version 保持纯数字', stampedDev.version === '0.2.7');
    expect('version_name 写入开发标记', stampedDev.version_name === noGit.versionName);

    const noGitRepeat = stampManifest({ root: tmp, noGit: true, log: () => {} });
    expect(
      '同输入复打指纹稳定（排除注入的 version_name）',
      noGitRepeat.versionName === noGit.versionName,
    );
    expect(
      '内容指纹长度为 8 位十六进制',
      /^[0-9a-f]{8}$/.test(noGitRepeat.fingerprint ?? ''),
    );

    writeFileSync(path.join(tmp, 'extension/dist/extra.txt'), 'alpha\n', 'utf8');
    const changed = stampManifest({ root: tmp, noGit: true, log: () => {} });
    expect(
      '改动一处产物内容指纹变化',
      changed.versionName !== noGit.versionName && changed.fingerprint !== noGit.fingerprint,
    );
    const changedRepeat = stampManifest({ root: tmp, noGit: true, log: () => {} });
    expect('改动后复打指纹稳定', changedRepeat.versionName === changed.versionName);

    const released = stampManifest({ root: tmp, release: true, log: () => {} });
    expect(
      '正式构建返回 release 且无开发指纹',
      released.release === true && released.versionName === undefined && released.fingerprint === null,
    );
    const stampedRelease = readJson(path.join(tmp, 'extension/dist/manifest.json'), 'dist');
    expect('正式产物无 version_name', !('version_name' in stampedRelease));

    // git 可用时区分同提交干净/脏树；无 git 环境跳过这两条。
    const git = gitOutput(tmp, ['--version']);
    if (git) {
      gitOutput(tmp, ['init', '-q']);
      gitOutput(tmp, ['config', 'user.email', 'alice@example.com']);
      gitOutput(tmp, ['config', 'user.name', 'alice']);
      gitOutput(tmp, ['add', '.']);
      gitOutput(tmp, ['commit', '-q', '-m', 'init']);
      writeJson(path.join(tmp, 'extension/dist/manifest.json'), { ...manifest });
      const clean = stampManifest({ root: tmp, log: () => {} });
      expect(
        '干净 git 树带 +g<sha> 与内容指纹',
        /^0\.2\.7-dev\+g[0-9a-f]+\.c[0-9a-f]{8}$/.test(clean.versionName ?? ''),
      );
      writeFileSync(path.join(tmp, 'dirty.txt'), 'dirty\n', 'utf8');
      const dirty = stampManifest({ root: tmp, log: () => {} });
      expect(
        '同提交脏树带 .dirty 与内容指纹',
        /^0\.2\.7-dev\+g[0-9a-f]+\.dirty\.c[0-9a-f]{8}$/.test(dirty.versionName ?? ''),
      );
    }

    writeJson(path.join(tmp, 'extension/public/manifest.json'), {
      manifest_version: 3,
      name: 'x',
      version: '0.2.10',
    });
    writeJson(path.join(tmp, 'extension/package.json'), { name: 'x', version: '0.2.10' });
    writeJson(path.join(tmp, 'extension/package-lock.json'), {
      name: 'x',
      version: '0.2.10',
      packages: { '': { name: 'x', version: '0.2.10' } },
    });
    let skipped = false;
    try {
      loadSourceState(tmp);
    } catch {
      skipped = true;
    }
    expect('跳号 0.2.10 被拦截', skipped);

    writeJson(path.join(tmp, 'extension/public/manifest.json'), {
      manifest_version: 3,
      name: 'x',
      version: '0.2.7',
      version_name: '0.2.7-dev+gabc',
    });
    writeJson(path.join(tmp, 'extension/package.json'), { name: 'x', version: '0.2.7' });
    writeJson(path.join(tmp, 'extension/package-lock.json'), {
      name: 'x',
      version: '0.2.7',
      packages: { '': { name: 'x', version: '0.2.7' } },
    });
    let leaked = false;
    try {
      loadSourceState(tmp);
    } catch {
      leaked = true;
    }
    expect('源清单 version_name 被拦截', leaked);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }

  if (failures.length > 0) {
    console.error('✗ 扩展构建版本标记自测失败：');
    for (const failure of failures) console.error(`  - ${failure}`);
    return 1;
  }
  console.log('✅ 扩展构建版本标记自测通过');
  return 0;
}

function main(argv) {
  if (argv.includes('--self-test')) return selfTest();
  let root = DEFAULT_ROOT;
  let distDir = null;
  let release = envFlag('FULLFOLD_EXTENSION_RELEASE');
  let noGit = envFlag('FULLFOLD_EXTENSION_NO_GIT');
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--release') release = true;
    else if (arg === '--no-git') noGit = true;
    else if (arg === '--dist') {
      distDir = argv[i + 1];
      if (!distDir) throw new Error('--dist 需要目录参数');
      i += 1;
    } else if (arg === '--root') {
      root = argv[i + 1];
      if (!root) throw new Error('--root 需要目录参数');
      i += 1;
    } else {
      throw new Error(`未知参数：${arg}`);
    }
  }
  if (root !== DEFAULT_ROOT) root = path.resolve(root);
  const resolvedDist = distDir ? path.resolve(root, distDir) : path.join(root, 'extension/dist');
  stampManifest({ root, distDir: resolvedDist, release, noGit });
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`✗ ${error.message}`);
    process.exitCode = 1;
  }
}
