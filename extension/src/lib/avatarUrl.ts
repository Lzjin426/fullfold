/**
 * 作者头像地址升级（纯函数，供扩展采集、站点头像与单测共用）。
 *
 * 只处理已核实的站点头像 URL 规则；未确认站点/不匹配的地址原样返回，
 * 仍可享受扩展端 192×192 主头像输出，不冒险改签名或防盗链参数。
 * 每次升级都保留原始地址作为抓取失败后的回退候选，绝不因升级失败丢头像。
 */
import {
  isXiaohongshuImageHost,
  upgradeXiaohongshuImageUrl,
} from './imageResolve';

function normalizePairUrl(raw: string): URL | null {
  try {
    return new URL(raw.startsWith('//') ? `https:${raw}` : raw);
  } catch {
    return null;
  }
}

function hostMatches(host: string, domain: string): boolean {
  const value = host.toLowerCase();
  return value === domain || value.endsWith(`.${domain}`);
}

/* ------------------------------------------------------------------ */
/* X / Twitter                                                         */
/* ------------------------------------------------------------------ */

const X_AVATAR_SUFFIX_RE = /_(normal|bigger|mini|x96|200x200|400x400)(\.[A-Za-z0-9]+)?$/i;

/**
 * X 头像升级：`pbs.twimg.com` 且 path 含 `/profile_images/` 时，把文件尾部的
 * `_normal` / `_bigger` / `_mini` / `_x96` / `_200x200` / `_400x400` 统一换成
 * `_400x400`；保留扩展名、query 与 hash；无尺寸后缀的原图保持不变。
 * 只认 `/profile_images/`，绝不误伤 `/media/` 与 `/card_img/` 规则。
 */
export function upgradeXAuthorAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u) return raw;
  if (u.hostname.toLowerCase() !== 'pbs.twimg.com') return raw;
  if (!u.pathname.includes('/profile_images/')) return raw;
  const slash = u.pathname.lastIndexOf('/');
  const filename = u.pathname.slice(slash + 1);
  const match = filename.match(X_AVATAR_SUFFIX_RE);
  if (!match || match.index === undefined) return raw;
  const nextName = `${filename.slice(0, match.index)}_400x400${match[2] ?? ''}`;
  if (nextName === filename) return raw;
  u.pathname = `${u.pathname.slice(0, slash + 1)}${nextName}`;
  return u.href;
}

function xAuthorAvatarFallbackUrls(raw: string): string[] {
  const u = normalizePairUrl(raw);
  if (!u || u.hostname.toLowerCase() !== 'pbs.twimg.com') return [];
  if (!u.pathname.includes('/profile_images/')) return [];
  const slash = u.pathname.lastIndexOf('/');
  const filename = u.pathname.slice(slash + 1);
  const match = filename.match(/_400x400(\.[A-Za-z0-9]+)?$/i);
  if (!match || match.index === undefined) return [];
  const prefix = filename.slice(0, match.index);
  const ext = match[1] ?? '';
  const out: string[] = [];
  for (const suffix of ['normal', 'bigger', 'mini', 'x96', '200x200']) {
    const copy = new URL(u.href);
    copy.pathname = `${u.pathname.slice(0, slash + 1)}${prefix}_${suffix}${ext}`;
    out.push(copy.href);
  }
  return out;
}

/* ------------------------------------------------------------------ */
/* Substack                                                            */
/* ------------------------------------------------------------------ */

const SUBSTACK_AVATAR_EDGE = 256;

function upgradeSubstackAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u || !hostMatches(u.hostname, 'substackcdn.com')) return raw;
  const prefix = '/image/fetch/';
  if (!u.pathname.startsWith(prefix)) return raw;
  const rest = u.pathname.slice(prefix.length);
  const slash = rest.indexOf('/');
  const transform = slash < 0 ? rest : rest.slice(0, slash);
  const tail = slash < 0 ? '' : rest.slice(slash);
  let changed = false;
  const nextTransform = transform
    .split(',')
    .map((token) => {
      const match = token.match(/^([wh])_(\d+)$/i);
      if (!match) return token;
      const edge = Number(match[2]);
      if (!Number.isFinite(edge) || edge >= SUBSTACK_AVATAR_EDGE) return token;
      changed = true;
      return `${match[1]}_${SUBSTACK_AVATAR_EDGE}`;
    })
    .join(',');
  if (!changed) return raw;
  u.pathname = `${prefix}${nextTransform}${tail}`;
  return u.href;
}

/* ------------------------------------------------------------------ */
/* Unsplash                                                            */
/* ------------------------------------------------------------------ */

const UNSPLASH_AVATAR_EDGE = 256;

function upgradeUnsplashAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u || u.hostname.toLowerCase() !== 'images.unsplash.com') return raw;
  if (!/(?:\/profile-|\/avatar)/i.test(u.pathname)) return raw;
  // 带 s= 的签名地址与 plus 域不动，避免破坏签名。
  if (u.searchParams.has('s')) return raw;
  let changed = false;
  for (const key of ['w', 'h']) {
    const rawEdge = u.searchParams.get(key);
    if (!rawEdge || !/^\d+$/.test(rawEdge)) continue;
    const edge = Number(rawEdge);
    if (!Number.isFinite(edge) || edge <= 0 || edge >= UNSPLASH_AVATAR_EDGE) continue;
    u.searchParams.set(key, String(UNSPLASH_AVATAR_EDGE));
    changed = true;
  }
  return changed ? u.href : raw;
}

/* ------------------------------------------------------------------ */
/* 掘金                                                                */
/* ------------------------------------------------------------------ */

const JUEJIN_AVATAR_EDGE = 300;

function upgradeJuejinAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u || !hostMatches(u.hostname, 'byteacctimg.com')) return raw;
  const match = u.pathname.match(/~(\d+)x(\d+)(\.[A-Za-z0-9]+)$/);
  if (!match || match.index === undefined) return raw;
  const width = Number(match[1]);
  const height = Number(match[2]);
  if (!Number.isFinite(width) || !Number.isFinite(height)) return raw;
  if (width >= JUEJIN_AVATAR_EDGE && height >= JUEJIN_AVATAR_EDGE) return raw;
  u.pathname = `${u.pathname.slice(0, match.index)}~${JUEJIN_AVATAR_EDGE}x${JUEJIN_AVATAR_EDGE}${match[3]}`;
  return u.href;
}

/* ------------------------------------------------------------------ */
/* Pinterest                                                           */
/* ------------------------------------------------------------------ */

const PINTEREST_SMALL_EDGE = 256;

function upgradePinterestAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u || !hostMatches(u.hostname, 'pinimg.com')) return raw;
  const parts = u.pathname.split('/');
  if (parts.length < 3) return raw;
  const match = (parts[1] ?? '').match(/^(\d+)x(\d+)(?:_RS)?$/i);
  if (!match) return raw;
  if (Number(match[1]) >= PINTEREST_SMALL_EDGE && Number(match[2]) >= PINTEREST_SMALL_EDGE) return raw;
  parts[1] = 'originals';
  u.pathname = parts.join('/');
  return u.href;
}

/* ------------------------------------------------------------------ */
/* 少数派                                                              */
/* ------------------------------------------------------------------ */

function upgradeSspaiAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u) return raw;
  const host = u.hostname.toLowerCase();
  if (host !== 'cdnfile.sspai.com' && host !== 'cdn.sspai.com') return raw;
  if (!u.search) return raw;
  const parts = u.search.slice(1).split('&');
  const kept: string[] = [];
  let changed = false;
  for (const part of parts) {
    const lower = part.toLowerCase();
    const isMogr = /^imagemogr2(?:\/|=|$)/.test(lower);
    if (isMogr && /thumbnail(?:\/|=|%2f)/.test(lower)) {
      changed = true;
      // 只摘掉确认的小尺寸缩略段；同一处理链上的其它参数（如 format/webp）尽量保留。
      if (part.includes('=')) continue;
      const stripped = part.replace(/\/?thumbnail\/!\d+x\d+r/gi, '');
      if (!stripped || /^imagemogr2\/?$/i.test(stripped)) continue;
      kept.push(stripped);
      continue;
    }
    kept.push(part);
  }
  if (!changed) return raw;
  u.search = kept.length > 0 ? `?${kept.join('&')}` : '';
  return u.href;
}

/* ------------------------------------------------------------------ */
/* B 站                                                                */
/* ------------------------------------------------------------------ */

function upgradeBilibiliAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u) return raw;
  if (!hostMatches(u.hostname, 'hdslb.com') && !hostMatches(u.hostname, 'biliimg.com')) return raw;
  const nextPath = u.pathname.replace(/@[^/]*$/, '');
  if (nextPath === u.pathname) return raw;
  u.protocol = 'https:';
  u.pathname = nextPath;
  return u.href;
}

/* ------------------------------------------------------------------ */
/* CSDN                                                                */
/* ------------------------------------------------------------------ */

function upgradeCsdnAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  const u = normalizePairUrl(value);
  if (!u) return raw;
  const host = u.hostname.toLowerCase();
  if (host !== 'profile-avatar.csdnimg.cn' && host !== 'i-avatar.csdnimg.cn') return raw;
  // 实测 CSDN `!1`=200×200、`!2`=100、`!3`=75、`!4`=50；小尺寸统一升到 `!1`。
  if (!/![234]$/.test(u.pathname)) return raw;
  u.pathname = u.pathname.replace(/![234]$/, '!1');
  return u.href;
}

/* ------------------------------------------------------------------ */
/* 统一入口与回退候选                                                  */
/* ------------------------------------------------------------------ */

/** 按已核实白名单升级头像 URL；不匹配或不确定的地址原样返回。 */
export function upgradeAuthorAvatarUrl(raw: string): string {
  const value = (raw ?? '').trim();
  if (!value) return raw;
  let out = value;
  out = upgradeXAuthorAvatarUrl(out);
  out = upgradeSubstackAvatarUrl(out);
  out = upgradeUnsplashAvatarUrl(out);
  out = upgradeJuejinAvatarUrl(out);
  out = upgradePinterestAvatarUrl(out);
  out = upgradeSspaiAvatarUrl(out);
  out = upgradeBilibiliAvatarUrl(out);
  out = upgradeCsdnAvatarUrl(out);
  try {
    const host = new URL(out.startsWith('//') ? `https:${out}` : out).hostname;
    if (isXiaohongshuImageHost(host)) out = upgradeXiaohongshuImageUrl(out);
  } catch {
    // 非法 URL 保持原样
  }
  return out;
}

/**
 * 抓取候选顺序：优先升级后的大图地址；升级地址失败（404/403/超时/解码失败等）
 * 再回退原始地址；X 已经升级成 `_400x400` 时再兜底常见尺寸变体，仍失败返回空列表。
 */
export function authorAvatarFetchCandidates(raw: string): string[] {
  const value = (raw ?? '').trim();
  if (!value) return [];
  const upgraded = upgradeAuthorAvatarUrl(value);
  const out: string[] = [];
  const push = (url: string | null | undefined): void => {
    const trimmed = (url ?? '').trim();
    if (trimmed && !out.includes(trimmed)) out.push(trimmed);
  };
  push(upgraded);
  push(value);
  if (upgraded === value) {
    for (const fallback of xAuthorAvatarFallbackUrls(value)) push(fallback);
  }
  return out;
}
